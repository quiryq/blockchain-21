# Демо UniCoin: два узла Proof of Authority на одном ноутбуке.
#
# Запуск из корня проекта:
#   powershell -ExecutionPolicy Bypass -File demo\unicoin.ps1
#   powershell -ExecutionPolicy Bypass -File demo\unicoin.ps1 -Keep
#   powershell -ExecutionPolicy Bypass -File demo\unicoin.ps1 -NgrokDomain my-name.ngrok-free.app
#
# Скрипт создаёт ключи, genesis.json и shop.json в demo\unicoin, поднимает
# HTTPS-туннель cloudflared (телефону нужен HTTPS), запускает в отдельных
# окнах узлы «Деканат» (порт 3001, с панелью преподавателя) и «Школа» (3002)
# и открывает панель преподавателя.
#
# -Keep        продолжить с уже созданной сетью (ключи и цепочки сохраняются).
#              Перед этим закройте окна узлов.
# -NgrokDomain постоянный домен ngrok (например, my-name.ngrok-free.app).
#              Запоминается в demo\ngrok-domain.txt: дальше скрипт сам
#              поднимает ngrok, и адрес не меняется между запусками.
# -NoTunnel    не поднимать туннель (показ только на ноутбуке).
# -PublicUrl   свой HTTPS-адрес вместо туннеля.
# -Password    пароль панели преподавателя (по умолчанию demo). Через туннель
#              панель доступна из интернета — задайте свой.
param(
    [switch]$Keep,
    [switch]$NoTunnel,
    [string]$NgrokDomain = '',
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
    Write-Host '=== Ключи валидаторов и преподавателей' -ForegroundColor Cyan
    foreach ($n in $nodes) { uc keygen --name $n.Name --out "keys/$($n.Key).json" | Out-Null }
    uc keygen --name 'Преподаватель' --out keys/teacher.json | Out-Null
    uc keygen --name 'Второй преподаватель' --out keys/teacher2.json | Out-Null
    uc keygen --name 'Учебная часть' --out keys/dean.json | Out-Null

    Write-Host '=== genesis.json и shop.json' -ForegroundColor Cyan
    # Панель работает от имени первого преподавателя (PP1, Algorithms, DB).
    # BIS и AndroidDev ведёт второй: оценку по ним сеть с панели не примет.
    uc genesis --validator keys/dekanat.json --validator keys/school.json `
        --teacher 'keys/teacher.json=pp1,algorithms,db' --teacher 'keys/teacher2.json=bis,androiddev' `
        --dean keys/dean.json `
        --subject 'pp1=PP1:5' --subject 'algorithms=Algorithms:5' --subject 'bis=BIS:5' `
        --subject 'db=DB:5' --subject 'androiddev=AndroidDev:5' `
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
            # В демо деканат подписывает с того же ноутбука; в реальности — со своего.
            $lines += 'dean_key = "keys/dean.json"'
            $lines += "admin_password = `"$Password`""
        }
        [IO.File]::WriteAllText((Join-Path $work "node-$($n.Id).toml"), ($lines -join "`n") + "`n")
    }
}

# Постоянный адрес через ngrok: домен запоминается, чтобы не вводить его каждый раз.
$domainFile = Join-Path $PSScriptRoot 'ngrok-domain.txt'
if ($NgrokDomain) {
    $NgrokDomain = $NgrokDomain.Trim() -replace '^https?://', '' -replace '/+$', ''
    [IO.File]::WriteAllText($domainFile, $NgrokDomain)
} elseif (-not $PublicUrl -and -not $NoTunnel -and (Test-Path $domainFile)) {
    $NgrokDomain = (Get-Content $domainFile -Raw).Trim()
    Write-Host "=== Домен ngrok из demo\ngrok-domain.txt: $NgrokDomain" -ForegroundColor Cyan
}
if ($NgrokDomain -and -not $PublicUrl -and -not $NoTunnel) {
    # Терминал, открытый до установки ngrok, не видит обновлённый PATH:
    # тогда ищем ngrok там, куда его ставит winget.
    $ngPath = (Get-Command ngrok -ErrorAction SilentlyContinue).Source
    if (-not $ngPath) {
        $ngPath = Get-ChildItem (Join-Path $env:LOCALAPPDATA 'Microsoft\WinGet\Packages') -Directory -Filter 'Ngrok.Ngrok*' -ErrorAction SilentlyContinue |
            ForEach-Object { Join-Path $_.FullName 'ngrok.exe' } | Where-Object { Test-Path $_ } | Select-Object -First 1
    }
    $configured = $false
    if ($ngPath) {
        & $ngPath config check *> $null
        $configured = $LASTEXITCODE -eq 0
    }
    if (-not $ngPath) {
        Write-Host 'ngrok не найден. Установите его: winget install --id Ngrok.Ngrok' -ForegroundColor Yellow
        Write-Host 'Пока поднимаю временный туннель cloudflared.' -ForegroundColor Yellow
    } elseif (-not $configured) {
        Write-Host 'У ngrok нет токена. Скопируйте токен из кабинета ngrok (Your Authtoken) и выполните:' -ForegroundColor Yellow
        Write-Host "  & '$ngPath' config add-authtoken <токен>"
        Write-Host 'Пока поднимаю временный туннель cloudflared.' -ForegroundColor Yellow
    } else {
        $PublicUrl = "https://$NgrokDomain"
        if (Get-Process ngrok -ErrorAction SilentlyContinue) {
            Write-Host "=== ngrok уже работает: $PublicUrl" -ForegroundColor Cyan
        } else {
            Write-Host "=== Поднимаю ngrok (окно «туннель»): $PublicUrl" -ForegroundColor Cyan
            $cmd = "`$Host.UI.RawUI.WindowTitle = 'UniCoin: туннель ngrok (не закрывать)'; & '$ngPath' http 3001 --url $PublicUrl"
            Start-Process powershell -ArgumentList '-NoExit', '-Command', $cmd
        }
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
    if ($PublicUrl -like '*.trycloudflare.com') {
        Write-Host '  Окно туннеля не закрывайте: при новом туннеле адрес сменится и телефонам придётся'
        Write-Host '  регистрироваться заново. Постоянный адрес: параметр -NgrokDomain (см. README).'
    }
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
Write-Host "Пример прошлых семестров для профиля студента: $PSScriptRoot\sample-transcript.csv"
