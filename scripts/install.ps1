# Installs the latest RustyCrew release for the current user, without an administrator.
# For Windows 10 (1809) and 11, with Windows PowerShell 5.1 or PowerShell 7.
#
#   irm https://raw.githubusercontent.com/TuroYT/rustycrew/main/scripts/install.ps1 | iex
#
# Options, for the downloaded script or after
# & ([scriptblock]::Create((irm https://raw.githubusercontent.com/TuroYT/rustycrew/main/scripts/install.ps1)))
#   -Version vX.Y.Z   install this release instead of the latest one
#   -Force            install even if the same version is already there
#
# Environment:
#   RUSTYCREW_INSTALL_DIR   where to put the program (default: %LOCALAPPDATA%\Programs\RustyCrew)
#   RUSTYCREW_SKIP_ATTESTATION=1  do not ask GitHub who built the archive
#   RUSTYCREW_API_URL       where the latest release is looked up
#   RUSTYCREW_DOWNLOAD_URL  where the release files are downloaded from
# The last two exist for the tests, which use a local server.
[CmdletBinding()]
param([string]$Version = '', [switch]$Force)

# In a function of its own: `iex` runs this text in the window of the user, whose settings
# must not change and which `exit` would close.
function Install-RustyCrew([string]$Version, [bool]$Force) {
    $ErrorActionPreference = 'Stop'
    # The progress bar of Windows PowerShell makes a download many times slower.
    $ProgressPreference = 'SilentlyContinue'
    Set-StrictMode -Version Latest

    $repo = 'TuroYT/rustycrew'
    $releases = "https://github.com/$repo/releases"
    $api = if ($env:RUSTYCREW_API_URL) { $env:RUSTYCREW_API_URL } else { "https://api.github.com/repos/$repo/releases/latest" }
    $downloads = if ($env:RUSTYCREW_DOWNLOAD_URL) { $env:RUSTYCREW_DOWNLOAD_URL } else { "$releases/download" }
    $target = 'x86_64-pc-windows-msvc'

    function Test-System {
        if ($env:OS -ne 'Windows_NT') {
            throw "this script is for Windows. On Linux and macOS use scripts/install.sh, see $releases."
        }
        $build = [Environment]::OSVersion.Version.Build
        if ($build -lt 17763) {
            throw "this Windows is too old (build $build). RustyCrew needs Windows 10 version 1809 (build 17763) or newer."
        }
        # Of the system, also when this PowerShell is a 32-bit one.
        $processor = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
        # Windows 11 runs x86_64 programs on ARM, Windows 10 does not.
        if ($processor -ne 'AMD64' -and -not ($processor -eq 'ARM64' -and $build -ge 22000)) {
            throw "unsupported processor '$processor'. Releases for Windows exist for x86_64, see $releases."
        }
    }

    # The HTTP status of a failed request, 0 when nothing answered.
    function Get-Status($Failure) {
        $response = $Failure.Exception.PSObject.Properties['Response']
        if ($response -and $response.Value) { [int]$response.Value.StatusCode } else { 0 }
    }

    function Get-LatestTag {
        try {
            $answer = Invoke-WebRequest $api -UseBasicParsing
        }
        catch {
            $status = Get-Status $_
            switch ($status) {
                404 { throw 'there is no release yet. Build from source for now, see the README.' }
                0 { throw "cannot reach $api. Check your network, or choose a version with -Version vX.Y.Z." }
                { $_ -in 403, 429 } { throw "GitHub refused the request (HTTP $status), probably a rate limit. Wait a while, or choose a version with -Version vX.Y.Z." }
                default { throw "looking up the latest release failed (HTTP $status at $api)." }
            }
        }
        $text = $answer.Content
        # Bytes when the server names no text type.
        if ($text -is [byte[]]) { $text = [Text.Encoding]::UTF8.GetString($text) }
        if ($text -notmatch '"tag_name"\s*:\s*"([^"]+)"') { throw "the answer of $api has no release tag." }
        $Matches[1]
    }

    function Save-File([string]$Name) {
        try {
            Invoke-WebRequest "$downloads/$tag/$Name" -OutFile (Join-Path $work $Name) -UseBasicParsing
        }
        catch {
            $status = Get-Status $_
            switch ($status) {
                404 { throw "release $tag has no file $Name. It may not be built for this system, see $releases." }
                0 { throw "cannot download $Name from ${downloads}: $($_.Exception.Message)" }
                default { throw "downloading $Name failed (HTTP $status)." }
            }
        }
    }

    function Test-Checksum([string]$Name) {
        $line = Get-Content (Join-Path $work 'SHA256SUMS') |
            Where-Object { $_ -match '^([0-9a-fA-F]{64}) [ *](.+)$' -and $Matches[2] -ceq $Name } |
            Select-Object -First 1
        if (-not $line) { throw "SHA256SUMS of $tag does not list $Name." }
        $expected = $line.Substring(0, 64)
        $actual = (Get-FileHash (Join-Path $work $Name) -Algorithm SHA256).Hash
        if ($actual -ne $expected) {
            throw "checksum mismatch for ${Name}: expected $expected, got $actual. Nothing was installed."
        }
    }

    # SHA256SUMS comes from the same place as the archive: who can change one can change both.
    # The attestation says that GitHub built the archive from this tag. Asking for it takes a
    # GitHub CLI that is signed in, which few have: without one the checksum has to do.
    function Test-Attestation([string]$Name) {
        # What a program writes to its error output must not end the script.
        $ErrorActionPreference = 'Continue'
        if ($env:RUSTYCREW_SKIP_ATTESTATION -eq '1') { return }
        $gh = Get-Command gh -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        if (-not $gh) { return }
        $help = & $gh.Source attestation verify --help 2>&1 | Out-String
        if (-not $help.Contains('--source-ref')) {
            Write-Host 'This GitHub CLI is too old to check who built the archive. Going on with its checksum.'
            return
        }
        & $gh.Source auth status --hostname github.com 2>&1 | Out-Null
        if ($LASTEXITCODE -ne 0) {
            Write-Host 'The GitHub CLI is not signed in, so who built the archive is not checked. Going on with its checksum.'
            return
        }
        $said = & $gh.Source attestation verify (Join-Path $work $Name) --hostname github.com --repo $repo `
            --signer-workflow "$repo/.github/workflows/release.yml" --source-ref "refs/tags/$tag" 2>&1 | Out-String
        if ($LASTEXITCODE -ne 0) {
            Write-Host $said.Trim()
            throw "GitHub does not confirm that it built $Name from $tag. Nothing was installed. If only the connection to GitHub failed, run this again, or set RUSTYCREW_SKIP_ATTESTATION=1 to go by the checksum alone."
        }
        Write-Host "GitHub confirms that it built $Name from $tag"
    }

    # Programs that an update put aside. The folder may hold files of others.
    function Get-Replaced {
        Get-ChildItem -LiteralPath $folder -File |
            Where-Object { $_.Name -match '^rustycrew(-desktop)?\.exe\.[0-9a-f]+\.old$' }
    }

    # Windows does not replace a program that runs, but renames it: it goes on with its file.
    function Set-Program([string]$New, [string]$Place) {
        $aside = "$Place.$([Guid]::NewGuid().ToString('N')).old"
        $had = Test-Path -LiteralPath $Place
        if ($had) { Move-Item -LiteralPath $Place $aside }
        try {
            Copy-Item -LiteralPath $New $Place
        }
        catch {
            if ($had) { Move-Item -LiteralPath $aside $Place -Force }
            throw
        }
    }

    # Returns whether the PATH of the user had to change.
    function Add-ToPath([string]$Folder) {
        $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
        try {
            # As written: reading it the usual way would replace every %NAME% in it for good.
            $path = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
            $known = $path -split ';' | ForEach-Object { [Environment]::ExpandEnvironmentVariables($_).TrimEnd('\') }
            if ($known -contains $Folder.TrimEnd('\')) { return $false }
            $key.SetValue('Path', (@($path.TrimEnd(';'), $Folder) -ne '' -join ';'), 'ExpandString')
        }
        finally {
            $key.Close()
        }
        # Setting any variable this way tells the other programs, so new terminals know.
        [Environment]::SetEnvironmentVariable('RUSTYCREW_PATH_CHANGED', $null, 'User')
        $true
    }

    Test-System
    # Windows PowerShell may still start with protocols that GitHub refuses.
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $tag = if ($Version) { $Version } else { Get-LatestTag }
    if ($tag -match '^\d') { $tag = "v$tag" }
    if ($tag -notmatch '\Av\d[A-Za-z0-9._-]*\z') { throw "'$tag' is not a release tag such as v0.1.0." }

    $folder = $env:RUSTYCREW_INSTALL_DIR
    if (-not $folder) {
        if (-not $env:LOCALAPPDATA) { throw 'LOCALAPPDATA is not set. Set RUSTYCREW_INSTALL_DIR to choose a folder.' }
        $folder = Join-Path $env:LOCALAPPDATA 'Programs\RustyCrew'
    }
    $folder = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($folder)
    $program = Join-Path $folder 'rustycrew.exe'

    $current = ''
    if (Test-Path -LiteralPath $program) {
        try { $current = "$(& $program --version)" -replace '^\S+ ', '' } catch { $current = '' }
    }
    if ($current -eq $tag.Substring(1) -and -not $Force) {
        Write-Host "RustyCrew $current is already installed in $folder. Nothing to do (use -Force to install it again)."
        return
    }

    # The window of an installation made by the installer has to be of the same version.
    $names = @('rustycrew')
    if (Test-Path -LiteralPath (Join-Path $folder 'rustycrew-desktop.exe')) { $names += 'rustycrew-desktop' }

    $work = Join-Path ([IO.Path]::GetTempPath()) "rustycrew-$([Guid]::NewGuid().ToString('N'))"
    New-Item $work -ItemType Directory | Out-Null
    try {
        Write-Host "Downloading RustyCrew $tag for $target"
        Save-File 'SHA256SUMS'
        foreach ($name in $names) {
            $archive = "$name-$tag-$target.zip"
            Save-File $archive
            Test-Checksum $archive
            Test-Attestation $archive
            Expand-Archive -LiteralPath (Join-Path $work $archive) $work
            if (-not (Test-Path -LiteralPath (Join-Path $work "$name-$tag-$target\$name.exe"))) {
                throw "$archive does not contain $name.exe."
            }
        }
        New-Item $folder -ItemType Directory -Force | Out-Null
        # Of an earlier update. One that still runs stays.
        Get-Replaced | Remove-Item -Force -ErrorAction SilentlyContinue
        foreach ($name in $names) {
            Set-Program (Join-Path $work "$name-$tag-$target\$name.exe") (Join-Path $folder "$name.exe")
        }
    }
    finally {
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
    }

    Write-Host "Installed RustyCrew $tag in $program"
    # What runs is still the renamed file, under the name it was started with.
    Get-Replaced | Remove-Item -Force -ErrorAction SilentlyContinue
    if (Get-Replaced) {
        Write-Host 'RustyCrew is running, and goes on with the old version. Close it and start it again to use the new one.'
    }
    if (Add-ToPath $folder) {
        Write-Host "Added $folder to your PATH. Terminals that are already open do not know it yet."
    }
    if (($env:Path -split ';') -notcontains $folder) { $env:Path = "$env:Path;$folder" }
    if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
        Write-Host 'Git was not found. RustyCrew and Claude Code need Git for Windows: https://git-scm.com'
    }
    Write-Host "Run 'rustycrew' to start."
}

try {
    Install-RustyCrew $Version $Force
}
catch {
    # One line, instead of the red block that hides it. A script that calls this one still
    # sees the failure.
    Write-Host "error: $($_.Exception.Message)" -ForegroundColor Red
    if ($PSCommandPath) { exit 1 }
    $global:LASTEXITCODE = 1
}
finally {
    Remove-Item Function:Install-RustyCrew -ErrorAction SilentlyContinue
}
