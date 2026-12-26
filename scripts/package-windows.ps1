# Makes the files of a release from the built programs: an archive for each, and the
# installer. Run by the "Release" and "Platforms" workflows. Needs Inno Setup 6.
#   ./scripts/package-windows.ps1 -Version v0.1.0 -Built target/release -Output dist
param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Built,
    [Parameter(Mandatory)][string]$Output
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$root = Split-Path $PSScriptRoot
$target = 'x86_64-pc-windows-msvc'
$number = (Select-String -Path "$root/Cargo.toml" -Pattern '^version = "(\d+\.\d+\.\d+)').Matches[0].Groups[1].Value
New-Item $Output -ItemType Directory -Force | Out-Null
$Output = (Resolve-Path $Output).Path
$work = Join-Path $env:TEMP "rustycrew package $PID"

# The licences of the crates are written by another job, for a release.
$texts = @('LICENSE', 'NOTICE', 'THIRD_PARTY_LICENSES.txt') |
    ForEach-Object { Join-Path $root $_ } | Where-Object { Test-Path $_ }

try {
    $all = Join-Path $work 'all'
    New-Item $all -ItemType Directory | Out-Null
    Copy-Item $texts $all
    foreach ($program in 'rustycrew', 'rustycrew-desktop') {
        $exe = Join-Path $Built "$program.exe"
        # A program that needs the C runtime of Visual Studio would not start on many machines.
        $text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe))
        if ($text -match 'vcruntime\d+\.dll') { throw "$exe needs $($Matches[0])" }
        $name = "$program-$Version-$target"
        $folder = Join-Path $work $name
        New-Item $folder -ItemType Directory | Out-Null
        Copy-Item $texts $folder
        Copy-Item $exe $folder
        Copy-Item $exe $all
        Compress-Archive $folder (Join-Path $Output "$name.zip") -Force
    }
    $compiler = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'
    if (-not (Test-Path $compiler)) { throw "Inno Setup 6 is not installed ($compiler)" }
    & $compiler /Q "/DVersion=$number" "/DPrograms=$all" "/DOutput=$Output" `
        "/DName=rustycrew-$Version-windows-x86_64-setup" "$root/crates/desktop/windows/installer.iss"
    if ($LASTEXITCODE -ne 0) { throw "the installer could not be built (code $LASTEXITCODE)" }
}
finally {
    Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}
Get-ChildItem $Output | Format-Table Name, Length
