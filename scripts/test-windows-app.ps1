# Opens the window of a built rustycrew-desktop.exe, looks at the page in it, and closes it
# the ways a user and Windows do. Run by the "Platforms" workflow.
param([Parameter(Mandatory)][string]$Program, [string]$Pictures = 'pictures')

$ErrorActionPreference = 'Stop'
$Program = (Resolve-Path $Program).Path
New-Item $Pictures -ItemType Directory -Force | Out-Null
$Pictures = (Resolve-Path $Pictures).Path
$data = Join-Path $env:TEMP "rustycrew app é $PID"
$env:RUSTYCREW_HOME = $data
. (Join-Path $PSScriptRoot 'windows-screen.ps1')

Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class Native {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr window, uint message, IntPtr w, IntPtr l, uint flags, uint wait, out IntPtr result);
    [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr window, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect rect);
    delegate bool Visit(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(Visit visit, IntPtr data);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    // Hidden ones too.
    public static List<IntPtr> WindowsOf(uint wanted) {
        var all = new List<IntPtr>();
        EnumWindows((window, data) => {
            uint process;
            GetWindowThreadProcessId(window, out process);
            if (process == wanted) all.Add(window);
            return true;
        }, IntPtr.Zero);
        return all;
    }
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window, int how);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr window);
    [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr window);
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr window, int x, int y, int width, int height, bool draw);
}
'@

function Assert([string]$What, [bool]$Holds) {
    if (-not $Holds) { throw "not true: $What" }
    Write-Host "ok   $What"
}

function Open-App {
    [void](Start-Process $Program)
    Wait-App
}

function Get-Place($App) {
    $rect = New-Object Native+Rect
    [void][Native]::GetWindowRect($App.MainWindowHandle, [ref]$rect)
    "$($rect.Left),$($rect.Top) to $($rect.Right),$($rect.Bottom)"
}

function Wait-End($App, [string]$What) {
    if (-not $App.WaitForExit(30000)) { Save-Picture 'failed'; throw "$What does not end the program" }
    Assert "$What ends the program" $true
    Assert 'its server ended politely' (-not (Test-Path (Join-Path $data 'server.json')))
    Assert 'no process of it is left' (-not (Get-Process rustycrew-desktop -ErrorAction SilentlyContinue))
}

$app = $null
try {
    $app = Open-App
    Assert 'the server answers' (Test-Path (Join-Path $data 'server.json'))
    Save-Picture 'app'
    foreach ($size in 0, 1) {
        $icon = [Native]::SendMessage($app.MainWindowHandle, 0x7F, [IntPtr]$size, [IntPtr]::Zero)
        Assert "the window has icon $size" ($icon -ne [IntPtr]::Zero)
    }
    # The screen of the runner is 1024 wide, less than the window wants.
    Write-Host "the window is at $(Get-Place $app)"
    Assert 'a window too large for the screen fills it' ([Native]::IsZoomed($app.MainWindowHandle))
    [void][Native]::ShowWindow($app.MainWindowHandle, 9)
    [void][Native]::MoveWindow($app.MainWindowHandle, 60, 40, 800, 600, $true)
    Start-Sleep 1
    $place = Get-Place $app
    Assert "it goes where it is moved: $place" ($place -eq '60,40 to 860,640')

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
    Assert 'the page ran' (Test-PageRan)

    $app = Open-App
    Assert 'the window opens where it was' ((Get-Place $app) -eq $place)
    Save-Picture 'app-again'
    # WM_QUERYENDSESSION and WM_ENDSESSION, to every window, as when the user logs off.
    foreach ($message in 0x11, 0x16) {
        foreach ($window in [Native]::WindowsOf($app.Id)) {
            $result = [IntPtr]::Zero
            [void][Native]::SendMessageTimeout($window, $message, [IntPtr]1, [IntPtr]::Zero, 2, 10000, [ref]$result)
        }
    }
    Wait-End $app 'logging off'
}
finally {
    if ($app -and -not $app.HasExited) { Stop-Process $app -Force }
    Get-ChildItem (Join-Path $data 'logs') -ErrorAction SilentlyContinue | Get-Content -Tail 30
    Start-Sleep 1
    Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host 'The window works.'
