# Generates the Microsoft Store / Start menu images (store\Assets\*.png) from assets\app.png.
param([string]$Source = "$PSScriptRoot\..\assets\app.png", [string]$OutDir = "$PSScriptRoot\..\store\Assets")
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
New-Item -ItemType Directory -Force $OutDir | Out-Null
$src = [System.Drawing.Image]::FromFile((Resolve-Path $Source))

function Save-Tile([string]$name, [int]$w, [int]$h, [double]$iconFraction) {
    $bmp = New-Object System.Drawing.Bitmap $w, $h, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.InterpolationMode = 'HighQualityBicubic'; $g.SmoothingMode = 'AntiAlias'; $g.PixelOffsetMode = 'HighQuality'
    $g.Clear([System.Drawing.Color]::Transparent)
    $size = [int][Math]::Round([Math]::Min($w, $h) * $iconFraction)
    $g.DrawImage($src, [int](($w - $size) / 2), [int](($h - $size) / 2), $size, $size)
    $bmp.Save((Join-Path $OutDir $name), [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
}

# App list / taskbar icon (Square44x44): scale variants + target sizes (plated and unplated)
foreach ($s in @{100 = 44; 125 = 55; 150 = 66; 200 = 88; 400 = 176}.GetEnumerator()) { Save-Tile "Square44x44Logo.scale-$($s.Key).png" $s.Value $s.Value 1.0 }
foreach ($t in 16, 20, 24, 30, 32, 36, 40, 48, 60, 64, 72, 80, 96, 256) {
    Save-Tile "Square44x44Logo.targetsize-$t.png" $t $t 1.0
    Save-Tile "Square44x44Logo.targetsize-${t}_altform-unplated.png" $t $t 1.0
    Save-Tile "Square44x44Logo.targetsize-${t}_altform-lightunplated.png" $t $t 1.0
}
# Start menu tiles
foreach ($s in @{100 = 1; 200 = 2; 400 = 4}.GetEnumerator()) {
    $k = $s.Value
    Save-Tile "Square150x150Logo.scale-$($s.Key).png" (150 * $k) (150 * $k) 0.66
    Save-Tile "Wide310x150Logo.scale-$($s.Key).png" (310 * $k) (150 * $k) 0.66
    Save-Tile "Square71x71Logo.scale-$($s.Key).png" (71 * $k) (71 * $k) 0.8
    Save-Tile "Square310x310Logo.scale-$($s.Key).png" (310 * $k) (310 * $k) 0.6
    Save-Tile "StoreLogo.scale-$($s.Key).png" (50 * $k) (50 * $k) 1.0
}
$src.Dispose()
"Wrote {0} images to {1}" -f (Get-ChildItem $OutDir -Filter *.png).Count, (Resolve-Path $OutDir)
