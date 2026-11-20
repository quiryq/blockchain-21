# Демо сети: три узла в отдельных окнах приходят к одной цепочке.
# Запуск из корня проекта:
#   powershell -ExecutionPolicy Bypass -File demo\nodes.ps1
# Узел A майнит, узлы B и C стартуют позже и догоняют его.
# Окна узлов закрываются вручную (или Ctrl+C в каждом).

$root = Split-Path $PSScriptRoot -Parent
$exe = Join-Path $root 'target\release\blockchain.exe'
if (-not (Test-Path $exe)) { cargo build --release --manifest-path (Join-Path $root 'Cargo.toml') }

$work = Join-Path $PSScriptRoot 'net'
Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
New-Item -ItemType Directory $work | Out-Null
Set-Location $work
& $exe --wallet miner.json wallet new | Out-Null

function Open-Node([string]$title, [string]$nodeArgs) {
    $command = "`$Host.UI.RawUI.WindowTitle = '$title'; & '$exe' $nodeArgs"
    Start-Process powershell -WorkingDirectory $work -ArgumentList '-NoExit', '-Command', $command
}

function Show-Tips {
    foreach ($port in 3001, 3002, 3003) {
        try {
            $chain = Invoke-RestMethod "http://127.0.0.1:$port/chain" -TimeoutSec 2
            '{0}: блоков {1,3}, вершина {2}' -f $port, $chain.Count, $chain[-1].hash
        } catch {
            '{0}: узел не отвечает' -f $port
        }
    }
}

Write-Host 'Запускаю узел A (порт 3001, майнит)...' -ForegroundColor Cyan
Open-Node 'Узел A :3001 (майнер)' '--data-dir nodes/a --wallet miner.json node run --port 3001 --peers 127.0.0.1:3002,127.0.0.1:3003 --mine'
Start-Sleep 8

Write-Host 'Запускаю узлы B и C: при старте они заберут цепочку у A...' -ForegroundColor Cyan
Open-Node 'Узел B :3002' '--data-dir nodes/b node run --port 3002 --peers 127.0.0.1:3001,127.0.0.1:3003'
Open-Node 'Узел C :3003' '--data-dir nodes/c node run --port 3003 --peers 127.0.0.1:3001,127.0.0.1:3002'
Start-Sleep 3

Write-Host ''
Write-Host 'Вершины цепочек на всех узлах (Ctrl+C — выход):' -ForegroundColor Cyan
while ($true) {
    Write-Host ("--- " + (Get-Date -Format 'HH:mm:ss'))
    Show-Tips
    Start-Sleep 5
}
