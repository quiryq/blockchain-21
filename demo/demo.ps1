# Пошаговое демо работы блокчейна из консоли.
# Запуск из корня проекта:
#   powershell -ExecutionPolicy Bypass -File demo\demo.ps1
# Перед каждым шагом скрипт показывает команду и ждёт Enter.
# С ключом -Auto выполняет всё подряд без пауз (для репетиции).
param([switch]$Auto)

$root = Split-Path $PSScriptRoot -Parent
$exe = Join-Path $root 'target\release\blockchain.exe'
if (-not (Test-Path $exe)) { cargo build --release --manifest-path (Join-Path $root 'Cargo.toml') }

# Каждый запуск начинается с чистой цепочки.
$work = Join-Path $PSScriptRoot 'run'
Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
New-Item -ItemType Directory $work | Out-Null
Set-Location $work

function bc { & $exe @args }

function Pause-Demo([string]$prompt = 'Enter — выполнить') {
    if (-not $Auto) { Read-Host $prompt | Out-Null }
}

function Step([string]$title, [scriptblock]$cmd) {
    Write-Host ''
    Write-Host "=== $title" -ForegroundColor Cyan
    Write-Host ('> ' + $cmd.ToString().Trim()) -ForegroundColor DarkGray
    Pause-Demo
    & $cmd
}

Step 'Создаём два кошелька: пара ключей Ed25519, адрес — публичный ключ' {
    bc --wallet alice.json wallet new
    bc --wallet bob.json wallet new
}
$alice = bc --wallet alice.json wallet address
$bob = bc --wallet bob.json wallet address

Step 'У обоих пока 0 монет' {
    bc balance $alice
    bc balance $bob
}

Step 'Алиса майнит блок: перебор nonce, пока хеш не начнётся с 6 нулей. Награда — 50 монет' {
    bc --wallet alice.json mine
}

Step 'Алиса переводит Бобу 20 монет: перевод подписан и стоит в очереди' {
    bc --wallet alice.json send $bob 20
    bc --wallet alice.json balance
}

Step 'Майним следующий блок: в него попадает перевод и новая награда' {
    bc --wallet alice.json mine
}

Step 'Балансы пересчитываются проходом по цепочке: 50 + 50 - 20 = 80 и 20' {
    bc balance $alice
    bc balance $bob
}

Step 'Вся цепочка: каждый блок хранит хеш предыдущего' {
    bc chain show
}

Step 'Боб пытается перевести больше, чем у него есть' {
    bc --wallet bob.json send $alice 1000
}

Step 'Проверяем цепочку целиком от genesis' {
    bc chain validate
}

# ---------- подделка ----------
Copy-Item chain.json chain.backup.json
$before = Get-Content chain.json -Raw
Write-Host ''
Write-Host '=== Подделка: меняем сумму перевода прямо в chain.json' -ForegroundColor Cyan
if ($Auto) {
    [IO.File]::WriteAllText((Join-Path $work 'chain.json'), ($before -replace '"amount": 20', '"amount": 2000'))
} else {
    Write-Host 'Сейчас откроется chain.json. Найдите "amount": 20 и замените на 2000, сохраните файл.' -ForegroundColor Yellow
    Pause-Demo 'Enter — открыть файл'
    Start-Process notepad.exe (Join-Path $work 'chain.json')
    Pause-Demo 'Сохранили? Enter — продолжить'
    if ((Get-Content chain.json -Raw) -eq $before) {
        Write-Host 'Файл не изменился — меняю сумму автоматически.' -ForegroundColor Yellow
        [IO.File]::WriteAllText((Join-Path $work 'chain.json'), ($before -replace '"amount": 20', '"amount": 2000'))
    }
}

Step 'Проверка находит испорченный блок: его хеш больше не совпадает' {
    bc chain validate
}

Step 'С испорченной цепочкой программа отказывается работать' {
    bc --wallet alice.json mine
}

Step 'Возвращаем исходный файл — цепочка снова корректна' {
    Copy-Item chain.backup.json chain.json -Force
    bc chain validate
}

Write-Host ''
Write-Host "Готово. Файлы демо лежат в $work" -ForegroundColor Green
