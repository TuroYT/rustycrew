# Installs the background service of a built rustycrew.exe, kills its server, waits for
# Windows to start it again, and removes everything. Run by the "Platforms" workflow; it
# replaces the service of whoever runs it.
param([Parameter(Mandatory)][string]$Program, [int]$Port = 45771)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$data = Join-Path $env:TEMP "rustycrew service test $PID é"
$env:RUSTYCREW_HOME = $data
# Tasks do not get the variables of this window: the folder has to be in the task itself.

function Invoke-Crew([int]$Expected, [string[]]$Words) {
    & $Program @Words
    if ($LASTEXITCODE -ne $Expected) {
        throw "rustycrew $Words ended with $LASTEXITCODE instead of $Expected"
    }
}

function Get-Server {
    $file = Join-Path $data 'server.json'
    if (-not (Test-Path $file)) { return $null }
    $id = (Get-Content $file -Raw | ConvertFrom-Json).pid
    Get-Process -Id $id -ErrorAction SilentlyContinue
}

function Wait-For([string]$What, [int]$Seconds, [scriptblock]$Look) {
    $end = (Get-Date).AddSeconds($Seconds)
    while (-not (& $Look)) {
        if ((Get-Date) -gt $end) { throw "waited too long for $What" }
        Start-Sleep -Milliseconds 500
    }
}

try {
    Invoke-Crew 0 @('service', 'install', '--dry-run', '--port', $Port)
    Invoke-Crew 3 @('service', 'status')
    Invoke-Crew 0 @('service', 'install', '--port', $Port)
    Invoke-Crew 0 @('service', 'status')
    Invoke-Crew 0 @('status')
    $first = Get-Server
    if ($first.MainWindowHandle -ne 0) { throw 'the server has a window' }

    Write-Output '--- installed again while it runs'
    Invoke-Crew 0 @('service', 'install', '--port', $Port)
    $second = Get-Server
    if ($second.Id -eq $first.Id) { throw 'the old server still runs' }

    # Windows tries to start it each minute, which must not hide that it runs.
    Write-Output '--- after the minute'
    Start-Sleep -Seconds (63 - (Get-Date).Second)
    schtasks /Query /V /FO LIST /TN "RustyCrew $env:USERDOMAIN $env:USERNAME"
    Invoke-Crew 0 @('service', 'status')
    Invoke-Crew 0 @('service', 'install', '--port', $Port)
    $third = Get-Server
    if ($third.Id -eq $second.Id) { throw 'the old server still runs after a minute' }
    $second = $third

    Write-Output '--- killed'
    Stop-Process -Id $second.Id -Force
    Wait-For 'the server to come back' 100 { $now = Get-Server; $now -and $now.Id -ne $second.Id }
    Wait-For 'it to answer' 30 { & $Program status | Out-Null; $LASTEXITCODE -eq 0 }

    Write-Output '--- removed'
    Invoke-Crew 0 @('service', 'uninstall')
    Invoke-Crew 3 @('service', 'status')
    Invoke-Crew 3 @('status')
    if (Test-Path (Join-Path $data 'server.json')) { throw 'the server was not stopped politely' }
    Invoke-Crew 0 @('service', 'uninstall')
}
finally {
    schtasks /Query /V /FO LIST /TN "RustyCrew $env:USERDOMAIN $env:USERNAME"
    & $Program service uninstall | Out-Null
    Get-ChildItem (Join-Path $data 'logs') -ErrorAction SilentlyContinue | Get-Content -Tail 20
    Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Output 'The service works.'
