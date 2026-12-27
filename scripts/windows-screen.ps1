# What the tests of the window and of the installer share: waiting for the window and
# taking pictures of the screen. The caller sets $Pictures and $data.

Add-Type -AssemblyName System.Drawing, System.Windows.Forms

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

# The program, once the page in its window talks to the server that it started in $data.
function Wait-App {
    $app = Wait-For 'the window' 60 {
        # At first Windows may name the window that only takes messages, which has no title.
        Get-Process rustycrew-desktop -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowTitle -like '*RustyCrew*' }
    }
    [void](Wait-For 'the page to connect' 60 {
        $port = Get-Content (Join-Path $data 'desktop/port.json')
        Get-NetTCPConnection -State Established -RemotePort $port |
            Where-Object { (Get-Process -Id $_.OwningProcess).Name -eq 'msedgewebview2' }
    })
    # Connected is not loaded: a program that Windows sees for the first time can be slow.
    [void](Wait-For 'the page to run' 60 { Test-PageRan })
    # Holds the process open, or its end could not be waited for.
    [void]$app.Handle
    Start-Sleep 3
    $app
}

# Whether the page of the web client was loaded: only it tells the window its colour.
function Test-PageRan {
    [bool](Get-Content (Join-Path $data 'desktop/window.json') -Raw | ConvertFrom-Json).background
}
