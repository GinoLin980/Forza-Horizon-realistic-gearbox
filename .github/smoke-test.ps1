# Starts the app with a simulated drive, makes sure that it stays up and draws
# something, and closes it the way a person would.
param([string]$Exe, [string]$Out)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms

New-Item -ItemType Directory -Force $Out | Out-Null
$env:RUST_LOG = 'info'
$app = Start-Process $Exe -ArgumentList '--demo' -PassThru -RedirectStandardError "$Out/log.txt"
$null = $app.Handle  # keeps the exit code available
Start-Sleep 20

$area = [System.Windows.Forms.SystemInformation]::VirtualScreen
$picture = New-Object System.Drawing.Bitmap $area.Width, $area.Height
$graphics = [System.Drawing.Graphics]::FromImage($picture)
$graphics.CopyFromScreen($area.Location, [System.Drawing.Point]::Empty, $area.Size)
$picture.Save("$PWD/$Out/screen.png")
Get-Content "$Out/log.txt"
if (Select-String -Quiet 'failed to load font.*"Barlow' "$Out/log.txt") { throw 'A font of ours is missing' }

$app.Refresh()
if ($app.HasExited) { throw "The app ended with code $($app.ExitCode)" }
if ($app.MainWindowTitle -ne 'Realistic Gearbox') { throw "No window, but '$($app.MainWindowTitle)'" }

# The ground colour of the page has to be somewhere in the middle.
$found = $false
foreach ($x in 0..63) {
    foreach ($y in 0..63) {
        $c = $picture.GetPixel([int]($area.Width * $x / 64), [int]($area.Height * $y / 64))
        if ([Math]::Abs($c.R - 0x0e) + [Math]::Abs($c.G - 0x2e) + [Math]::Abs($c.B - 0x25) -lt 6) { $found = $true }
    }
}
if (-not $found) { throw 'The window shows nothing' }

$null = $app.CloseMainWindow()
if (-not $app.WaitForExit(10000)) { $app.Kill(); throw 'The app does not close' }
if ($app.ExitCode -ne 0) { throw "The app closed with code $($app.ExitCode)" }
