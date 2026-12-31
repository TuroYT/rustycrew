# Tests scripts/install.ps1 in the PowerShell that runs this, against a local fake release
# server. Starts with a byte order mark, else Windows PowerShell misreads the letters that
# are not ASCII. Needs python for the server. It changes the PATH of the user, and puts it back.
#   powershell -ExecutionPolicy Bypass -File scripts/test-install.ps1
$ErrorActionPreference = 'Stop'
$script = Join-Path $PSScriptRoot 'install.ps1'
$shell = (Get-Process -Id $PID).Path
# A space and a letter that is not ASCII, as in the name of a user.
$root = Join-Path $env:TEMP "install test $PID é"
$target = 'x86_64-pc-windows-msvc'
$tag = 'v1.2.3'
$site = Join-Path $root 'site'
$dest = Join-Path $root 'local\Programs\RustyCrew'
$program = Join-Path $dest 'rustycrew.exe'
$failures = 0

function Assert([string]$What, [bool]$Holds) {
    if ($Holds) { Write-Host "ok   $What" } else { Write-Host "FAIL $What"; $script:failures++ }
}

# A program that says its version, or waits when it is asked to serve.
function New-Program([string]$File, [string]$Number) {
    $code = "class P { static void Main(string[] a) { if (a.Length > 0 && a[0] == `"serve`") System.Threading.Thread.Sleep(600000); System.Console.WriteLine(`"rustycrew $Number`"); } }"
    # Only Windows PowerShell makes programs.
    $make = "`$ProgressPreference = 'SilentlyContinue'; Add-Type -TypeDefinition '$code' -OutputAssembly '$File' -OutputType ConsoleApplication"
    # Encoded, because Windows PowerShell loses the quotes of what it passes on.
    powershell -NoProfile -EncodedCommand ([Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($make)))
    if (-not (Test-Path $File)) { throw 'no test program' }
}

function New-Release {
    Remove-Item $site -Recurse -Force -ErrorAction SilentlyContinue
    $release = Join-Path $site "dl\$tag"
    New-Item $release, (Join-Path $site 'api') -ItemType Directory -Force | Out-Null
    $sums = foreach ($name in 'rustycrew', 'rustycrew-desktop') {
        $archive = "$name-$tag-$target"
        $stage = Join-Path $root "stage\$archive"
        New-Item $stage -ItemType Directory -Force | Out-Null
        Copy-Item (Join-Path $root 'new.exe') (Join-Path $stage "$name.exe") -Force
        Compress-Archive $stage (Join-Path $release "$archive.zip")
        "$((Get-FileHash (Join-Path $release "$archive.zip")).Hash.ToLower())  $archive.zip"
    }
    [IO.File]::WriteAllText((Join-Path $release 'SHA256SUMS'), ($sums -join "`n") + "`n")
    [IO.File]::WriteAllText((Join-Path $site 'api\latest'), "{`n  `"tag_name`": `"$tag`"`n}`n")
}

# Runs the script and checks its exit code and a part of what it says.
function Test-Install([string]$What, [int]$Code, [string]$Says, [string[]]$Options = @()) {
    $ErrorActionPreference = 'Continue'
    $said = & $shell -NoProfile -ExecutionPolicy Bypass -File $script @Options 2>&1 | Out-String
    # Long lines are cut to the width of a window that is not there.
    $flat = $said -replace '\s+', ' '
    $right = $LASTEXITCODE -eq $Code -and $flat.Contains($Says)
    Assert $What $right
    if (-not $right) { Write-Host "     code $LASTEXITCODE instead of $Code, wanted '$Says':`n$said" }
}

function Get-UserPath {
    (Get-Item 'HKCU:\Environment').GetValue('Path', '', 'DoNotExpandEnvironmentNames')
}

# A fake GitHub CLI, first in the PATH: the real one of this machine must not be asked.
function Set-FakeGh([string]$Help, [int]$Auth, [int]$Verify) {
    $lines = '@echo off', "if `"%1`"==`"auth`" exit /b $Auth", "if `"%3`"==`"--help`" (echo $Help& exit /b 0)",
        'echo HTTP 404: Not Found 1>&2', "exit /b $Verify"
    [IO.File]::WriteAllText((Join-Path $root 'gh\gh.cmd'), ($lines -join "`r`n") + "`r`n")
}

$keptPath = $env:Path
$kept = Get-UserPath
$server = $null
$running = $null
try {
    New-Item $root, (Join-Path $root 'gh') -ItemType Directory | Out-Null
    $env:Path = "$(Join-Path $root 'gh');$env:Path"
    Set-FakeGh '--source-ref' 1 1
    New-Program (Join-Path $root 'new.exe') '1.2.3'
    New-Program (Join-Path $root 'old.exe') '1.0.0'
    New-Release
    $port = Get-Random -Minimum 20000 -Maximum 40000
    $server = Start-Process python "-m http.server $port --bind 127.0.0.1" -WorkingDirectory $site -PassThru -WindowStyle Hidden
    $base = "http://127.0.0.1:$port"
    foreach ($try in 1..40) {
        try { Invoke-WebRequest "$base/api/latest" -UseBasicParsing | Out-Null; break } catch { Start-Sleep -Milliseconds 250 }
    }
    $env:LOCALAPPDATA = Join-Path $root 'local'
    $env:RUSTYCREW_DOWNLOAD_URL = "$base/dl"
    Set-ItemProperty 'HKCU:\Environment' Path '%USERPROFILE%\my tools;C:\é;' -Type ExpandString

    $env:RUSTYCREW_API_URL = "$base/api/nothing"
    Test-Install 'no release yet' 1 'there is no release yet'
    $env:RUSTYCREW_API_URL = 'http://127.0.0.1:1/latest'
    Test-Install 'server unreachable' 1 'cannot reach'
    Assert 'nothing installed without a release' (-not (Test-Path $program))

    $env:RUSTYCREW_API_URL = "$base/api/latest"
    Test-Install 'installs the latest release' 0 'Installed RustyCrew v1.2.3'
    Assert 'the installed program runs' ((& $program) -eq 'rustycrew 1.2.3')
    $added = "%USERPROFILE%\my tools;C:\é;$dest"
    Assert 'the PATH has the folder, and the rest as it was' ((Get-UserPath) -ceq $added)
    Assert 'no window comes along' (-not (Test-Path (Join-Path $dest 'rustycrew-desktop.exe')))
    Test-Install 'already newest' 0 'already installed'
    Test-Install 'force installs again' 0 'Installed RustyCrew v1.2.3' @('-Force')
    Assert 'the PATH has the folder once' ((Get-UserPath) -ceq $added)

    Test-Install 'an unknown version' 1 'has no file' @('-Version', 'v9.9.9', '-Force')
    Test-Install 'a version that is no tag' 1 'is not a release tag' @('-Version', 'v1/../x')
    Test-Install 'an unknown option' 1 'Fly' @('-Fly')
    Test-Install 'a version without v' 0 'Installed RustyCrew v1.2.3' @('-Version', '1.2.3', '-Force')

    # An older program is replaced while it runs, and goes on.
    Remove-Item $dest -Recurse
    New-Item $dest -ItemType Directory | Out-Null
    Copy-Item (Join-Path $root 'old.exe') $program
    Copy-Item (Join-Path $root 'old.exe') (Join-Path $dest 'rustycrew-desktop.exe')
    $running = Start-Process $program serve -PassThru -WindowStyle Hidden
    Test-Install 'updates a program that runs' 0 'goes on with the old version'
    Assert 'the new program is there' ((& $program) -eq 'rustycrew 1.2.3')
    Assert 'the window is of the same version' ((& (Join-Path $dest 'rustycrew-desktop.exe')) -eq 'rustycrew 1.2.3')
    Assert 'the old one still runs' (-not $running.HasExited)
    Stop-Process $running -Force
    $running.WaitForExit()
    Test-Install 'an update after it ended' 0 'Installed RustyCrew' @('-Force')
    Assert 'nothing old is left' (-not (Get-ChildItem $dest -Filter '*.old'))

    # As the README says, in the window of the user.
    Remove-Item $dest -Recurse
    Copy-Item $script (Join-Path $site 'install.ps1')
    $line = "irm $base/install.ps1 | iex; 'after: ' + `$LASTEXITCODE + ', ' + `$ErrorActionPreference + ', ' + (Test-Path Function:Install-RustyCrew)"
    $said = & $shell -NoProfile -Command $line | Out-String
    Assert 'the line of the README installs' ((Test-Path $program) -and $said.Contains('Installed RustyCrew'))
    Assert 'and leaves the window as it was' ($said.Contains('Continue, False'))
    $env:RUSTYCREW_API_URL = "$base/api/nothing"
    $said = & $shell -NoProfile -Command $line | Out-String
    Assert 'a failure leaves the window open' ($said.Contains('no release yet') -and $said.Contains('after: 1'))
    $env:RUSTYCREW_API_URL = "$base/api/latest"

    # What does not fit its checksum is not installed.
    Remove-Item $dest -Recurse
    $archive = Join-Path $site "dl\$tag\rustycrew-$tag-$target.zip"
    [IO.File]::AppendAllText($archive, 'x')
    Test-Install 'checksum mismatch' 1 'checksum mismatch'
    Assert 'nothing installed after a mismatch' (-not (Test-Path $program))
    [IO.File]::WriteAllText((Join-Path $site "dl\$tag\SHA256SUMS"), '')
    Test-Install 'an archive missing from SHA256SUMS' 1 'does not list'

    # Who built the archive, asked for through the GitHub CLI.
    New-Release
    Set-FakeGh '--source-ref' 0 1
    Test-Install 'an archive nobody attested' 1 'GitHub does not confirm'
    Assert 'nothing installed without the attestation' (-not (Test-Path $program))
    $env:RUSTYCREW_SKIP_ATTESTATION = '1'
    Test-Install 'the check left out' 0 'Installed RustyCrew v1.2.3'
    $env:RUSTYCREW_SKIP_ATTESTATION = $null
    Set-FakeGh '--source-ref' 0 0
    Test-Install 'an attested archive' 0 'GitHub confirms that it built' @('-Force')
    Set-FakeGh '--repo' 0 1
    Test-Install 'an old GitHub CLI' 0 'too old' @('-Force')
    Set-FakeGh '--source-ref' 1 1
    Test-Install 'a GitHub CLI that is not signed in' 0 'is not signed in' @('-Force')
    $env:RUSTYCREW_INSTALL_DIR = Join-Path $root 'my place'
    New-Item $env:RUSTYCREW_INSTALL_DIR -ItemType Directory | Out-Null
    $foreign = Join-Path $env:RUSTYCREW_INSTALL_DIR 'notes.old'
    Set-Content $foreign 'kept'
    Test-Install 'a folder of ones own' 0 'my place'
    Assert 'it is there' (Test-Path (Join-Path $root 'my place\rustycrew.exe'))
    Test-Install 'and again' 0 'Installed RustyCrew' @('-Force')
    Assert 'files of others are left alone' (Test-Path $foreign)
    Assert 'its own old one is not' (@(Get-ChildItem $env:RUSTYCREW_INSTALL_DIR -Filter '*.old').Count -eq 1)
    Copy-Item $script (Join-Path $site 'install.ps1')
    $said = & $shell -NoProfile -Command "`$env:PROCESSOR_ARCHITECTURE = 'x86'; irm $base/install.ps1 | iex" | Out-String
    Assert 'a processor without a release' ($said.Contains("unsupported processor 'x86'"))
}
finally {
    foreach ($one in $server, $running) {
        if ($one -and -not $one.HasExited) { Stop-Process $one -Force; $one.WaitForExit() }
    }
    Set-ItemProperty 'HKCU:\Environment' Path $kept -Type ExpandString
    $env:Path = $keptPath
    Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue
}
if ($failures) { Write-Host "$failures test(s) failed"; exit 1 }
Write-Host 'all install tests passed'
