# Демо UniCoin: учебная модель цифрового тенге и смарт-контрактов,
# два узла Proof of Authority на одном ноутбуке.
#
# Запуск из корня проекта:
#   powershell -ExecutionPolicy Bypass -File demo\unicoin.ps1
#   powershell -ExecutionPolicy Bypass -File demo\unicoin.ps1 -Keep
#   powershell -ExecutionPolicy Bypass -File demo\unicoin.ps1 -NgrokDomain my-name.ngrok-free.app
#
# Скрипт создаёт ключи, genesis.json и shop.json в demo\unicoin, поднимает
# HTTPS-туннель cloudflared (телефону нужен HTTPS), запускает в отдельных
# окнах узлы «Деканат» (порт 3001, с кабинетами сотрудников) и «Школа» (3002),
# разворачивает смарт-контракты и открывает выбор кабинета.
#
# -Keep        продолжить с уже созданной сетью (ключи и цепочки сохраняются).
#              Перед этим закройте окна узлов. Без -Keep создаётся новая сеть,
#              а прежняя папка переименовывается в demo\unicoin-backup-<дата>.
# -NgrokDomain постоянный домен ngrok (например, my-name.ngrok-free.app).
#              Запоминается в demo\ngrok-domain.txt: дальше скрипт сам
#              поднимает ngrok, и адрес не меняется между запусками.
# -NoTunnel    не поднимать туннель (показ только на ноутбуке).
# -PublicUrl   свой HTTPS-адрес вместо туннеля.
# -Password    пароль всех кабинетов (по умолчанию demo). Вместе с -Keep меняет
#              пароли прежней сети. Разные пароли можно задать в node-a.toml.
# -RemoteCabinets
#              пускать в кабинеты через туннель. По умолчанию они открываются
#              только на этом ноутбуке. Вместе с этим ключом задайте -Password:
#              туннель виден всему интернету.
param(
    [switch]$Keep,
    [switch]$NoTunnel,
    [switch]$RemoteCabinets,
    [string]$NgrokDomain = '',
    [string]$PublicUrl = '',
    [string]$Password = 'demo'
)

if ($Password -match '["\\]') {
    Write-Host 'В пароле не должно быть кавычек и обратной косой черты.' -ForegroundColor Red
    exit 1
}

if ($RemoteCabinets -and -not $Keep -and $Password -eq 'demo') {
    Write-Host 'С -RemoteCabinets кабинеты видны всему интернету: задайте свой пароль через -Password.' -ForegroundColor Red
    exit 1
}

$root = Split-Path $PSScriptRoot -Parent
$exe = Join-Path $root 'target\release\unicoin.exe'
cargo build --release --manifest-path (Join-Path $root 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { Write-Host 'Сборка не удалась' -ForegroundColor Red; exit 1 }

$work = Join-Path $PSScriptRoot 'unicoin'
$fresh = -not ($Keep -and (Test-Path (Join-Path $work 'genesis.json')))
if (-not $fresh -and -not (Select-String -LiteralPath (Join-Path $work 'genesis.json') -Pattern 'tenge_per_point' -Quiet)) {
    Write-Host 'Эта сеть создана до появления цифрового тенге, новая версия её не прочитает.' -ForegroundColor Yellow
    Write-Host 'Запустите скрипт без -Keep: он создаст новую сеть, а старая папка останется рядом.'
    exit 1
}
if ($fresh) {
    if (Test-Path $work) {
        $old = "$work-backup-$(Get-Date -Format 'yyyyMMdd-HHmmss')"
        try {
            Move-Item -LiteralPath $work -Destination $old -ErrorAction Stop
            Write-Host "=== Прежняя сеть сохранена в $old" -ForegroundColor Cyan
        } catch {
            Write-Host 'Не удалось убрать прежнюю сеть: закройте окна узлов и запустите скрипт ещё раз.' -ForegroundColor Red
            exit 1
        }
    }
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

# Кабинеты: у каждого свой вход и свой ключ. Login — он же имя файла ключа.
$cabinets = @(
    @{ Login = 'teacher';    Name = 'Преподаватель' },
    @{ Login = 'teacher2';   Name = 'Второй преподаватель' },
    @{ Login = 'dean';       Name = 'Офис регистратора' },
    @{ Login = 'rector';     Name = 'Ректорат' },
    @{ Login = 'accountant'; Name = 'Бухгалтерия' },
    @{ Login = 'issuer';     Name = 'Нацбанк (учебная модель)' },
    @{ Login = 'merchant';   Name = 'Кафе и магазин' },
    @{ Login = 'dorm';       Name = 'Комендант общежития' },
    @{ Login = 'library';    Name = 'Библиотека' },
    @{ Login = 'military';   Name = 'Военно-учётный стол' },
    @{ Login = 'election';   Name = 'Избирательная комиссия' }
)

if ($fresh) {
    Write-Host '=== Ключи валидаторов и кабинетов' -ForegroundColor Cyan
    foreach ($n in $nodes) { uc keygen --name $n.Name --out "keys/$($n.Key).json" | Out-Null }
    foreach ($c in $cabinets) { uc keygen --name $c.Name --out "keys/$($c.Login).json" | Out-Null }

    Write-Host '=== genesis.json и shop.json' -ForegroundColor Cyan
    # Первый преподаватель ведёт PP1, Algorithms и DB, второй — BIS и AndroidDev:
    # чужую оценку сеть не примет.
    $roles = @('rector', 'accountant', 'issuer', 'merchant', 'dorm', 'library', 'military', 'election') |
        ForEach-Object { '--role'; "$_=keys/$_.json" }
    uc genesis --validator keys/dekanat.json --validator keys/school.json `
        --teacher 'keys/teacher.json=pp1,algorithms,db' --teacher 'keys/teacher2.json=bis,androiddev' `
        --dean keys/dean.json @roles `
        --subject 'pp1=PP1:5' --subject 'algorithms=Algorithms:5' --subject 'bis=BIS:5' `
        --subject 'db=DB:5' --subject 'androiddev=AndroidDev:5' `
        --semester-start 2026-09-01 --tenge-per-point 20 --initial-issue 5000000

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
            # В демо все кабинеты на одном ноутбуке, в жизни — у каждого отдела свой узел.
            foreach ($c in $cabinets) {
                $lines += @('', '[[cabinet]]', "login = `"$($c.Login)`"", "password = `"$Password`"", "key = `"keys/$($c.Login).json`"")
            }
        }
        [IO.File]::WriteAllText((Join-Path $work "node-$($n.Id).toml"), ($lines -join "`n") + "`n")
    }
}

# Доступ к кабинетам через туннель решается при каждом запуске.
$panelToml = Join-Path $work 'node-a.toml'
$toml = [IO.File]::ReadAllText($panelToml) -replace '(?m)^remote_cabinets = .*\n', ''
if ($PSBoundParameters.ContainsKey('Password')) {
    $toml = $toml -replace '(?m)^password = ".*"', "password = `"$($Password.Replace('$', '$$'))`""
}
if ($RemoteCabinets -and $toml -match '(?m)^password = "demo"') {
    Write-Host 'С -RemoteCabinets кабинеты видны всему интернету, а пароль у них — demo. Задайте свой: -Password …' -ForegroundColor Red
    exit 1
}
if ($RemoteCabinets) { $toml = "remote_cabinets = true`n" + $toml }
[IO.File]::WriteAllText($panelToml, $toml)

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

if ($fresh) {
    Write-Host '=== Смарт-контракты (подписывает ректорат)' -ForegroundColor Cyan
    $auth = @{ Authorization = 'Basic ' + [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes("rector:$Password")) }
    # Для показа сроки короче настоящих: стипендия приходит раз в 2 минуты,
    # а на заявку в общежитие без ответа залог возвращается через 5 минут.
    $params = '{"params":{"scholarship":{"every_minutes":"2","retry_minutes":"1"},"dormitory":{"review_minutes":"5"}}}'
    try {
        $r = Invoke-RestMethod "$base/api/admin/contracts/standard" -Method Post -Headers $auth -ContentType 'application/json' -Body $params
        Write-Host "  развёрнуто контрактов: $($r.deployed.Count)"
        Invoke-RestMethod "$base/api/admin/contracts/scholarship/fund" -Method Post -Headers $auth -ContentType 'application/json' -Body '{"amount":1000000}' | Out-Null
        Write-Host '  в стипендиальный фонд переведено 1 000 000 тенге'
    } catch {
        Write-Host "  не получилось: $($_.ErrorDetails.Message)$($_.Exception.Message)" -ForegroundColor Yellow
        Write-Host '  Контракты можно развернуть в кабинете «Ректорат», вкладка «Контракты».'
    }
}

Write-Host ''
Write-Host 'Готово. Узлы работают в отдельных окнах.' -ForegroundColor Green
if ($fresh) {
    Write-Host "  Кабинеты:             $base/admin  (пароль каждого: $Password)"
} else {
    Write-Host "  Кабинеты:             $base/admin  (пароли в $panelToml)"
}
Write-Host '  Обозреватели блоков:  http://127.0.0.1:3001/explorer  http://127.0.0.1:3002/explorer'
Write-Host ''
if ($PublicUrl) {
    Write-Host "Адрес для телефона: $PublicUrl" -ForegroundColor Green
    Write-Host "  QR-коды в кабинетах ведут на него. Проверка телефона: $PublicUrl/selftest"
    if ($PublicUrl -like '*.trycloudflare.com') {
        Write-Host '  Окно туннеля не закрывайте: при новом туннеле адрес сменится и телефонам придётся'
        Write-Host '  регистрироваться заново. Постоянный адрес: параметр -NgrokDomain (см. README).'
    }
} else {
    Write-Host 'Туннеля нет: QR-коды ведут на 127.0.0.1 и с телефона не откроются.' -ForegroundColor Yellow
}
Start-Process "$base/admin"
Write-Host ''
Write-Host 'Запустить узел заново (шаг 7 демо):'
foreach ($n in $nodes) {
    $extra = if ($n.Panel -and $PublicUrl) { " --public-url $PublicUrl" } else { '' }
    Write-Host "  $($n.Name): cd '$work'; & '$exe' node run --config node-$($n.Id).toml$extra"
}
Write-Host 'Проверить цепочку узла (шаг 8 демо):'
Write-Host "  & '$exe' chain validate --config '$work\node-b.toml'"
Write-Host "Пример прошлых семестров для профиля студента: $PSScriptRoot\sample-transcript.csv"
