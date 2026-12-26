# What the tests of the window and of the installer share: waiting, looking at the window
# and taking pictures of the screen. The caller sets $Pictures.

Add-Type -AssemblyName System.Drawing, System.Windows.Forms, UIAutomationClient, UIAutomationTypes

function Save-Picture([string]$Name) {
    $screen = [Windows.Forms.SystemInformation]::VirtualScreen
    $picture = New-Object Drawing.Bitmap $screen.Width, $screen.Height
    $graphics = [Drawing.Graphics]::FromImage($picture)
    $graphics.CopyFromScreen($screen.Location, [Drawing.Point]::Empty, $screen.Size)
    $picture.Save((Join-Path $Pictures "$Name.png"))
    $graphics.Dispose()
    $picture.Dispose()
}

function Wait-For([string]$What, [int]$Seconds, [scriptblock]$Look) {
    $end = (Get-Date).AddSeconds($Seconds)
    while ($true) {
        $found = try { & $Look } catch { $null }
        if ($found) { return $found }
        if ((Get-Date) -gt $end) { Save-Picture 'failed'; throw "waited too long for $What" }
        Start-Sleep -Milliseconds 300
    }
}

# What a screen reader finds in the window, page included.
function Find-InWindow([IntPtr]$Window, [string]$Text) {
    $named = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty), $Text
    $top = [Windows.Automation.AutomationElement]::FromHandle($Window)
    $top.FindFirst([Windows.Automation.TreeScope]::Descendants, $named)
}

# The program, once its window shows the first page of its own server.
function Wait-App {
    $app = Wait-For 'the window' 60 {
        Get-Process rustycrew-desktop -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 }
    }
    [void](Wait-For 'the first page' 60 { Find-InWindow $app.MainWindowHandle 'Start without an agent' })
    # Holds the process open, or its end could not be waited for.
    [void]$app.Handle
    $app
}
