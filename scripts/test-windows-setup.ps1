# Installs what scripts/package-windows.ps1 built, updates it while it runs, and removes it.
# Run by the "Platforms" workflow; it replaces the RustyCrew of whoever runs it. $Folder is a
# place other than the usual one.
param([Parameter(Mandatory)][string]$Setup, [int]$Port = 45772, [string]$Pictures = 'pictures', [string]$Folder = '')

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$Setup = (Resolve-Path $Setup).Path
$place = @(if ($Folder) { "/DIR=`"$Folder`"" })
if (-not $Folder) { $Folder = Join-Path $env:LOCALAPPDATA 'Programs\RustyCrew' }
$program = Join-Path $folder 'rustycrew.exe'
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'RustyCrew.lnk'
# Two runs in one shell share nothing.
$run = [IO.Path]::GetRandomFileName()
$log = Join-Path $env:TEMP "rustycrew setup $run.log"
$data = Join-Path $env:TEMP "rustycrew setup data $run"
$env:RUSTYCREW_HOME = $data
New-Item $Pictures -ItemType Directory -Force | Out-Null
$Pictures = (Resolve-Path $Pictures).Path
. (Join-Path $PSScriptRoot 'windows-screen.ps1')

function Assert([string]$What, [bool]$Holds) {
    if (-not $Holds) {
        Get-Content $log -Tail 60 -ErrorAction SilentlyContinue
        throw "not true: $What"
    }
    Write-Host "ok   $What"
}

function Invoke-Quietly([string]$File) {
    $options = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER', "/LOG=`"$log`"") + $place
    $run = Start-Process $File $options -PassThru
    if (-not $run.WaitForExit(120000)) { Stop-Process $run -Force; throw "$File hangs" }
    $run.ExitCode
}

function Get-Added {
    $path = (Get-Item 'HKCU:\Environment').GetValue('Path', '', 'DoNotExpandEnvironmentNames')
    @($path -split ';' | Where-Object { $_ -eq $folder }).Count
}

function Get-Uninstaller { Join-Path $folder 'unins000.exe' }

$server = $null
try {
    Assert 'it installs' ((Invoke-Quietly $Setup) -eq 0)
    & $program --version
    Assert 'the program runs' ($LASTEXITCODE -eq 0)
    Assert 'the window is there' (Test-Path (Join-Path $folder 'rustycrew-desktop.exe'))
    Assert 'the Start menu has it' (Test-Path $menu)
    Assert 'the PATH has the folder once' ((Get-Added) -eq 1)
    $about = (Get-Item $program).VersionInfo
    Assert 'the program names itself' ($about.ProductName -eq 'RustyCrew' -and $about.FileVersion)

    Invoke-Item $menu
    $app = Wait-App
    Save-Picture 'app-installed'
    Assert 'it installs over an open window' ((Invoke-Quietly $Setup) -eq 0)
    # Windows asks it to close, but does not wait for its server.
    Assert 'which closes' $app.WaitForExit(10000)
    Assert 'with its server' (-not (Test-Path (Join-Path $data 'server.json')))
    Assert 'the page ran' (Test-PageRan)

    & $program service install --port $Port
    Assert 'the server runs in the background' ($LASTEXITCODE -eq 0)
    Assert 'it installs over a server that runs' ((Invoke-Quietly $Setup) -eq 0)
    & $program --version
    Assert 'the program still runs' ($LASTEXITCODE -eq 0)
    Assert 'the PATH still has the folder once' ((Get-Added) -eq 1)
    & $program service install --port $Port
    Assert 'the new server takes over' ($LASTEXITCODE -eq 0)

    $server = Start-Process $program 'serve', '--no-open', '--port', ($Port + 1), '--home', "`"$data-2`"" -PassThru -WindowStyle Hidden
    Start-Sleep 3
    [void](Invoke-Quietly (Get-Uninstaller))
    Assert 'it is not removed under a server that somebody started' ((Test-Path $program) -and -not $server.HasExited)
    Stop-Process $server -Force
    $server.WaitForExit()

    & $program service install --port $Port
    Assert 'the background server is back' ($LASTEXITCODE -eq 0)
    Assert 'it is removed' ((Invoke-Quietly (Get-Uninstaller)) -eq 0)
    # The uninstaller goes on for a moment in a copy of itself.
    foreach ($try in 1..60) { if (Test-Path $folder) { Start-Sleep -Milliseconds 500 } }
    Get-ChildItem $folder -ErrorAction SilentlyContinue
    Assert 'its folder is gone' (-not (Test-Path $folder))
    Assert 'the Start menu forgot it' (-not (Test-Path $menu))
    Assert 'the PATH forgot it' ((Get-Added) -eq 0)
    Assert 'the server was stopped' (-not (Get-Process rustycrew -ErrorAction SilentlyContinue))
    Assert 'the data is kept' (Test-Path (Join-Path $data 'rustycrew.sqlite'))
}
finally {
    Stop-Process -Name rustycrew-desktop -Force -ErrorAction SilentlyContinue
    if ($server -and -not $server.HasExited) { Stop-Process $server -Force }
    if (Test-Path $program) { & $program service uninstall }
    Get-ChildItem (Join-Path $data 'logs') -ErrorAction SilentlyContinue | Get-Content -Tail 30
    Remove-Item $data, "$data-2", $log -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host 'The installer works.'
