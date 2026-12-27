# Opens the window of a built rustycrew-desktop.exe, looks at the page in it, and closes it
# the ways a user and Windows do. Run by the "Platforms" workflow.
param([Parameter(Mandatory)][string]$Program, [string]$Pictures = 'pictures')

$ErrorActionPreference = 'Stop'
$Program = (Resolve-Path $Program).Path
New-Item $Pictures -ItemType Directory -Force | Out-Null
$Pictures = (Resolve-Path $Pictures).Path
$data = Join-Path $env:TEMP "rustycrew app é $PID"
$env:RUSTYCREW_HOME = $data
# Lets this script talk to the page in the window. For a program that runs as administrator, as
# all do on a runner, the web view ignores the variable and only takes the policy of the machine.
$debug = Get-Random -Minimum 20000 -Maximum 40000
$policy = 'HKLM:\Software\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'
$exe = Split-Path $Program -Leaf
$user = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
$elevated = $user.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $elevated) { $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=$debug" }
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

# The value of a script, run in the page. $Pressed: as if the user had just pressed something.
function Invoke-Page([string]$Script, [bool]$Pressed = $false) {
    $page = Wait-For 'the page to take scripts' 20 {
        $pages = Invoke-RestMethod "http://127.0.0.1:$debug/json"
        $pages | Where-Object { $_.type -eq 'page' -and $_.url -like 'http://127.0.0.1:*' } | Select-Object -First 1
    }
    $limit = [Threading.CancellationTokenSource]::new(20000)
    $socket = [Net.WebSockets.ClientWebSocket]::new()
    try {
        [void]$socket.ConnectAsync($page.webSocketDebuggerUrl, $limit.Token).GetAwaiter().GetResult()
        $ask = @{ id = 1; method = 'Runtime.evaluate'; params = @{ expression = $Script; awaitPromise = $true; returnByValue = $true; userGesture = $Pressed } }
        $bytes = [Text.Encoding]::UTF8.GetBytes(($ask | ConvertTo-Json -Compress -Depth 5))
        [void]$socket.SendAsync([ArraySegment[byte]]::new($bytes), [Net.WebSockets.WebSocketMessageType]::Text, $true, $limit.Token).GetAwaiter().GetResult()
        $answer = [IO.MemoryStream]::new()
        $buffer = [byte[]]::new(65536)
        do {
            $part = $socket.ReceiveAsync([ArraySegment[byte]]::new($buffer), $limit.Token).GetAwaiter().GetResult()
            $answer.Write($buffer, 0, $part.Count)
        } until ($part.EndOfMessage)
        $said = [Text.Encoding]::UTF8.GetString($answer.ToArray())
        $result = ($said | ConvertFrom-Json).result
        if ($result.PSObject.Properties['exceptionDetails']) { Write-Host "the page says: $said" }
        $result.result.value
    }
    finally {
        $socket.Dispose()
        $limit.Dispose()
    }
}

# Files that the page makes, two in a row, and the clipboard for the terminal.
function Test-PageRights {
    Set-Clipboard "pasted $PID"
    # Says why when it does not work: refused, without an answer, or another text.
    $read = @'
(async () => {
    const wait = new Promise((done) => setTimeout(done, 3000, 'no answer'));
    const text = navigator.clipboard.readText().then((text) => 'read ' + text, (error) => 'refused: ' + error);
    const said = await Promise.race([text, wait]);
    const asked = await navigator.permissions.query({ name: 'clipboard-read' }).then((is) => is.state, String);
    return [said, 'permission ' + asked, 'focus ' + document.hasFocus(), document.visibilityState].join(', ');
})()
'@
    [void](Wait-For 'the page to read the clipboard' 10 {
        $said = Invoke-Page $read
        if ($said -like "read pasted $PID,*") { return $true }
        Write-Host "the clipboard: $said; after a click: $(Invoke-Page $read $true)"
    })
    Write-Host 'ok   the page reads the clipboard'

    $downloads = (New-Object -ComObject Shell.Application).Namespace('shell:Downloads').Self.Path
    $names = "rustycrew $PID one é.txt", "rustycrew $PID two é.txt"
    [void](Invoke-Page @"
for (const name of $(ConvertTo-Json $names -Compress)) {
    const link = document.createElement('a');
    link.href = URL.createObjectURL(new Blob(['made ' + name]));
    link.download = name;
    link.click();
}
"@)
    foreach ($name in $names) {
        $file = Join-Path $downloads $name
        [void](Wait-For "the download of $name" 20 { (Get-Content $file -Raw) -eq "made $name" })
        Write-Host "ok   the page saves $name"
        Remove-Item $file
    }
}

$app = $null
try {
    if ($elevated) {
        if (-not (Test-Path $policy)) { [void](New-Item $policy -Force) }
        [void](New-ItemProperty $policy -Name $exe -Value "--remote-debugging-port=$debug" -Force)
    }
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

    Test-PageRights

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
    if ($elevated) { Remove-ItemProperty $policy -Name $exe -ErrorAction SilentlyContinue }
    Get-ChildItem (Join-Path $data 'logs') -ErrorAction SilentlyContinue | Get-Content -Tail 30
    Start-Sleep 1
    Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host 'The window works.'
