# Opens the window of a built rustycrew-desktop.exe, looks at the page in it, and closes it
# the ways a user and Windows do. Run by the "Platforms" workflow.
param([Parameter(Mandatory)][string]$Program, [string]$Pictures = 'pictures')

$ErrorActionPreference = 'Stop'
$Program = (Resolve-Path $Program).Path
New-Item $Pictures -ItemType Directory -Force | Out-Null
$Pictures = (Resolve-Path $Pictures).Path
$data = Join-Path $env:TEMP "rustycrew app é $PID"
$env:RUSTYCREW_HOME = $data
$debugging = 45773
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=$debugging"

Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class Native {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr window, uint message, IntPtr w, IntPtr l, uint flags, uint wait, out IntPtr result);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window, int how);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr window);
}
'@

function Assert([string]$What, [bool]$Holds) {
    if (-not $Holds) { throw "not true: $What" }
    Write-Host "ok   $What"
}

function Wait-For([string]$What, [int]$Seconds, [scriptblock]$Look) {
    $end = (Get-Date).AddSeconds($Seconds)
    while ($true) {
        $found = try { & $Look } catch { $null }
        if ($found) { return $found }
        if ((Get-Date) -gt $end) { Save-Picture 'app-failed'; throw "waited too long for $What" }
        Start-Sleep -Milliseconds 300
    }
}

function Save-Picture([string]$Name) {
    $screen = [Windows.Forms.SystemInformation]::VirtualScreen
    $picture = New-Object Drawing.Bitmap $screen.Width, $screen.Height
    $graphics = [Drawing.Graphics]::FromImage($picture)
    $graphics.CopyFromScreen($screen.Location, [Drawing.Point]::Empty, $screen.Size)
    $picture.Save((Join-Path $Pictures "$Name.png"))
    $graphics.Dispose()
    $picture.Dispose()
}

# The window, once it shows the client of its own server.
function Open-App {
    $app = Start-Process $Program -PassThru
    $script:page = Wait-For 'the page of the server' 60 {
        $pages = Invoke-RestMethod "http://127.0.0.1:$debugging/json/list"
        $pages | Where-Object { $_.url -match '^http://127\.0\.0\.1:\d+/' -and $_.title -match 'RustyCrew' }
    }
    [void](Wait-For 'the window' 20 { $app.Refresh(); $app.MainWindowHandle -ne 0 })
    $app
}

function Wait-End($App, [string]$What) {
    if (-not $App.WaitForExit(30000)) { throw "$What does not end the program" }
    Assert "$What ends the program" $true
    Assert 'its server ended politely' (-not (Test-Path (Join-Path $data 'server.json')))
    Assert 'no process of it is left' (-not (Get-Process rustycrew-desktop -ErrorAction SilentlyContinue))
}

$app = $null
try {
    $app = Open-App
    Write-Host "the window shows $($page.url), $($page.title)"
    Assert 'the server answers' (Test-Path (Join-Path $data 'server.json'))
    Start-Sleep 3
    Save-Picture 'app'
    $rect = New-Object Native+Rect
    [void][Native]::GetWindowRect($app.MainWindowHandle, [ref]$rect)
    Write-Host "the window is at $($rect.Left),$($rect.Top) to $($rect.Right),$($rect.Bottom)"

    [void][Native]::ShowWindow($app.MainWindowHandle, 6)
    $second = Start-Process $Program -PassThru
    Assert 'a second start ends' ($second.WaitForExit(20000) -and $second.ExitCode -eq 0)
    [void](Wait-For 'the first window to come back' 10 { -not [Native]::IsIconic($app.MainWindowHandle) })
    [void](Wait-For 'it to have the focus' 10 { [Native]::GetForegroundWindow() -eq $app.MainWindowHandle })

    # What Alt does, through the page.
    [Windows.Forms.SendKeys]::SendWait('%')
    Start-Sleep 1
    Save-Picture 'app-menu'

    Assert 'it takes the request to close' $app.CloseMainWindow()
    Wait-End $app 'closing the window'

    $app = Open-App
    $again = New-Object Native+Rect
    [void][Native]::GetWindowRect($app.MainWindowHandle, [ref]$again)
    Assert 'the window opens where it was' ("$($again.Left) $($again.Top) $($again.Right)" -eq "$($rect.Left) $($rect.Top) $($rect.Right)")
    # WM_ENDSESSION, as when the user logs off.
    $result = [IntPtr]::Zero
    [void][Native]::SendMessageTimeout($app.MainWindowHandle, 0x16, [IntPtr]1, [IntPtr]::Zero, 2, 10000, [ref]$result)
    Wait-End $app 'logging off'
}
finally {
    if ($app -and -not $app.HasExited) { Stop-Process $app -Force }
    Get-ChildItem (Join-Path $data 'logs') -ErrorAction SilentlyContinue | Get-Content -Tail 30
    Start-Sleep 1
    Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host 'The window works.'
