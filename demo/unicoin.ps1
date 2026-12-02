# Демо UniCoin: два узла Proof of Authority на одном ноутбуке.
#
# Запуск из корня проекта:
#   powershell -ExecutionPolicy Bypass -File demo\unicoin.ps1
#   powershell -ExecutionPolicy Bypass -File demo\unicoin.ps1 -PublicUrl https://xxxx.trycloudflare.com
#
# Скрипт создаёт ключи, genesis.json и shop.json в demo\unicoin, поднимает
# HTTPS-туннель cloudflared (телефону нужен HTTPS), запускает в отдельных
# окнах узлы «Деканат» (порт 3001, с панелью преподавателя) и «Школа» (3002)
# и открывает панель преподавателя.
#
# -Keep      продолжить с уже созданной сетью (ключи и цепочки сохраняются).
#            Перед этим закройте окна узлов и туннеля.
# -NoTunnel  не поднимать туннель (показ только на ноутбуке).
# -PublicUrl свой HTTPS-адрес вместо туннеля cloudflared.
# -Password  пароль панели преподавателя (по умолчанию demo). Через туннель
#            панель доступна из интернета — задайте свой.
param(
    [switch]$Keep,
    [switch]$NoTunnel,
    [string]$PublicUrl = '',
    [string]$Password = 'demo'
)

$root = Split-Path $PSScriptRoot -Parent
$exe = Join-Path $root 'target\release\unicoin.exe'
cargo build --release --manifest-path (Join-Path $root 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { Write-Host 'Сборка не удалась' -ForegroundColor Red; exit 1 }

$work = Join-Path $PSScriptRoot 'unicoin'
$fresh = -not ($Keep -and (Test-Path (Join-Path $work 'genesis.json')))
if ($fresh) {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
    New-Item -ItemType Directory $work | Out-Null
}
Set-Location $work

function uc {
    & $exe @args
    if ($LASTEXITCODE -ne 0) { throw "команда unicoin $($args -join ' ') завершилась с ошибкой" }
}

$nodes = @(
    @{ Id = 'a'; Port = 3001; Key = 'dekanat'; Name = 'Деканат'; Panel = $true },
    @{ Id = 'b'; Port = 3002; Key = 'school';  Name = 'Школа';   Panel = $false }
)

if ($fresh) {
    Write-Host '=== Ключи валидаторов и преподавателя' -ForegroundColor Cyan
    foreach ($n in $nodes) { uc keygen --name $n.Name --out "keys/$($n.Key).json" | Out-Null }
    uc keygen --name 'Преподаватель' --out keys/teacher.json | Out-Null

    Write-Host '=== genesis.json и shop.json' -ForegroundColor Cyan
    uc genesis --validator keys/dekanat.json --validator keys/school.json `
        --teacher keys/teacher.json `
        --subject 'pp1=PP1' --subject 'algorithms=Algorithms' --subject 'bis=BIS' `
        --subject 'db=DB' --subject 'androiddev=AndroidDev' `
        --semester-start 2026-09-01

    foreach ($n in $nodes) {
        $peers = ($nodes | Where-Object { $_.Id -ne $n.Id } | ForEach-Object { '"127.0.0.1:{0}"' -f $_.Port }) -join ', '
        $lines = @(
            "port = $($n.Port)",
            "data_dir = `"nodes/$($n.Id)`"",
            'genesis = "genesis.json"',
            'shop = "shop.json"',
            "validator_key = `"keys/$($n.Key).json`"",
            "peers = [$peers]"
        )
        if ($n.Panel) {
            $lines += 'teacher_key = "keys/teacher.json"'
            $lines += "admin_password = `"$Password`""
        }
        [IO.File]::WriteAllText((Join-Path $work "node-$($n.Id).toml"), ($lines -join "`n") + "`n")
    }
}

# С -Keep переиспользуем уже работающий туннель: браузер хранит ключ студента
# отдельно для каждого адреса, и с новым адресом телефоны «забыли» бы свои ключи.
$tunnelLog = Join-Path $work 'tunnel.log'
if ($Keep -and -not $PublicUrl -and -not $NoTunnel -and (Test-Path $tunnelLog) -and
    (Get-Process cloudflared -ErrorAction SilentlyContinue)) {
    $m = Select-String -LiteralPath $tunnelLog -Pattern 'https://(?!api\.)[a-z0-9-]+\.trycloudflare\.com' | Select-Object -First 1
    if ($m) {
        $PublicUrl = $m.Matches[0].Value
        Write-Host "=== Туннель уже работает, адрес прежний: $PublicUrl" -ForegroundColor Cyan
    }
}

if (-not $PublicUrl -and -not $NoTunnel) {
    $cf = Get-Command cloudflared -ErrorAction SilentlyContinue
    if (-not $cf) {
        Write-Host 'cloudflared не найден: телефон не сможет открыть страницу. Установите его:' -ForegroundColor Yellow
        Write-Host '  winget install --id Cloudflare.cloudflared'
    } else {
        Write-Host '=== Поднимаю HTTPS-туннель cloudflared (окно «туннель»)' -ForegroundColor Cyan
        $log = Join-Path $work 'tunnel.log'
        Remove-Item $log -ErrorAction SilentlyContinue
        # Окно туннеля показывает вывод cloudflared и пишет его в tunnel.log,
        # откуда скрипт берёт выданный адрес.
        $tunnelScript = @"
`$Host.UI.RawUI.WindowTitle = 'UniCoin: туннель cloudflared (не закрывать)'
& '$($cf.Source)' tunnel --url http://127.0.0.1:3001 2>&1 | ForEach-Object { `$line = "`$_"; `$line; Add-Content -LiteralPath '$log' -Value `$line -Encoding UTF8 }
"@
        $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($tunnelScript))
        Start-Process powershell -ArgumentList '-NoExit', '-EncodedCommand', $encoded
        for ($i = 0; $i -lt 60 -and -not $PublicUrl; $i++) {
            Start-Sleep -Milliseconds 500
            if (Test-Path $log) {
                $m = Select-String -LiteralPath $log -Pattern 'https://(?!api\.)[a-z0-9-]+\.trycloudflare\.com' | Select-Object -First 1
                if ($m) { $PublicUrl = $m.Matches[0].Value }
            }
        }
        if ($PublicUrl) {
            Write-Host "  адрес туннеля: $PublicUrl" -ForegroundColor Green
        } else {
            Write-Host '  туннель не выдал адрес за 30 с (нет интернета или trycloudflare.com заблокирован).' -ForegroundColor Yellow
            Write-Host '  Посмотрите окно туннеля. Без него показ работает только на ноутбуке.' -ForegroundColor Yellow
        }
    }
}

Write-Host '=== Запускаю узлы' -ForegroundColor Cyan
foreach ($n in $nodes) {
    $extra = if ($n.Panel -and $PublicUrl) { "--public-url '$PublicUrl'" } else { '' }
    $cmd = "`$Host.UI.RawUI.WindowTitle = 'UniCoin: $($n.Name) :$($n.Port)'; & '$exe' node run --config node-$($n.Id).toml $extra"
    Start-Process powershell -WorkingDirectory $work -ArgumentList '-NoExit', '-Command', $cmd
}
$base = 'http://127.0.0.1:3001'
for ($i = 0; $i -lt 40; $i++) {
    try { Invoke-RestMethod "$base/api/status" -TimeoutSec 1 | Out-Null; break } catch { Start-Sleep -Milliseconds 250 }
}

Write-Host ''
Write-Host 'Готово. Узлы работают в отдельных окнах.' -ForegroundColor Green
Write-Host "  Панель преподавателя: $base/admin  (имя любое, пароль: $Password)"
Write-Host '  Обозреватели блоков:  http://127.0.0.1:3001/explorer  http://127.0.0.1:3002/explorer'
Write-Host ''
if ($PublicUrl) {
    Write-Host "Адрес для телефона: $PublicUrl" -ForegroundColor Green
    Write-Host "  QR-коды в панели ведут на него. Проверка телефона: $PublicUrl/selftest"
    Write-Host '  Окно туннеля не закрывайте: при перезапуске адрес сменится.'
    Start-Process "$base/admin"
} else {
    Write-Host 'Туннеля нет: QR-коды ведут на 127.0.0.1 и с телефона не откроются.' -ForegroundColor Yellow
}
Write-Host ''
Write-Host 'Запустить узел заново (шаг 7 демо):'
foreach ($n in $nodes) {
    $extra = if ($n.Panel -and $PublicUrl) { " --public-url $PublicUrl" } else { '' }
    Write-Host "  $($n.Name): cd '$work'; & '$exe' node run --config node-$($n.Id).toml$extra"
}
Write-Host 'Проверить цепочку узла (шаг 8 демо):'
Write-Host "  & '$exe' chain validate --config '$work\node-b.toml'"
