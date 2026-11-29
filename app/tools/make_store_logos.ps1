# Makes the optional Microsoft Store listing images (store\logos\*.png) from the app icon and the Aurora loop.
#   box-art-2160.png     1:1 box art (2160x2160)  - search results, collections, listing
#   poster-1440x2160.png 2:3 poster art           - featured spots
#   tile-icon-300.png    1:1 app tile icon (300x300)
#   hero-3840x2160.png   16:9 hero art, no text (the Store overlays the title)
param([double]$FrameSeconds = 9)
$ErrorActionPreference = "Stop"
$root = Resolve-Path "$PSScriptRoot\.."
$out = "$root\store\logos"; New-Item -ItemType Directory -Force $out | Out-Null
$tmp = Join-Path ([IO.Path]::GetTempPath()) "looppaper_logo_frame.png"
ffmpeg -v error -y -ss $FrameSeconds -i "$root\assets\builtin\video.mp4" -frames:v 1 $tmp
if (-not (Test-Path $tmp)) { throw "ffmpeg could not extract a frame" }

Add-Type -AssemblyName System.Drawing
$frame = [System.Drawing.Image]::FromFile($tmp)
$icon = [System.Drawing.Image]::FromFile("$root\assets\app.png")

function New-Art([int]$W, [int]$H, [double]$iconFrac, [bool]$withName, [string]$file, [double]$iconY = 0.42) {
    $bmp = New-Object System.Drawing.Bitmap $W, $H
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.InterpolationMode = 'HighQualityBicubic'; $g.SmoothingMode = 'AntiAlias'; $g.PixelOffsetMode = 'HighQuality'; $g.TextRenderingHint = 'AntiAliasGridFit'
    # Background: the Aurora frame, cropped to the target aspect ratio (cover).
    $s = [Math]::Max($W / $frame.Width, $H / $frame.Height)
    $cw = $W / $s; $ch = $H / $s
    $src = New-Object System.Drawing.RectangleF (($frame.Width - $cw) / 2), (($frame.Height - $ch) / 2), $cw, $ch
    $g.DrawImage($frame, (New-Object System.Drawing.RectangleF 0, 0, $W, $H), $src, [System.Drawing.GraphicsUnit]::Pixel)
    # Gentle vignette so the icon stands out.
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath; $path.AddEllipse(-$W * 0.35, -$H * 0.35, $W * 1.7, $H * 1.7)
    $vig = New-Object System.Drawing.Drawing2D.PathGradientBrush $path
    $vig.CenterColor = [System.Drawing.Color]::FromArgb(0, 7, 10, 31); $vig.SurroundColors = @([System.Drawing.Color]::FromArgb(150, 7, 10, 31))
    $g.FillRectangle($vig, 0, 0, $W, $H)
    # Icon
    $size = [int]([Math]::Min($W, $H) * $iconFrac)
    $x = [int](($W - $size) / 2); $y = [int]($H * $iconY - $size / 2)
    $g.DrawImage($icon, $x, $y, $size, $size)
    if ($withName) {
        $font = New-Object System.Drawing.Font("Segoe UI Semibold", [float]([Math]::Min($W, $H) * 0.085), [System.Drawing.FontStyle]::Regular, [System.Drawing.GraphicsUnit]::Pixel)
        $fmt = New-Object System.Drawing.StringFormat; $fmt.Alignment = 'Center'
        $ty = [float]($y + $size + [Math]::Min($W, $H) * 0.05)
        $th = [float]($font.Size * 1.6)
        $shadowRect = New-Object System.Drawing.RectangleF 0, ([float]($ty + $font.Size * 0.04)), $W, $th
        $textRect = New-Object System.Drawing.RectangleF 0, $ty, $W, $th
        $g.DrawString("LoopPaper", $font, (New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(110, 0, 0, 0))), $shadowRect, $fmt)
        $g.DrawString("LoopPaper", $font, [System.Drawing.Brushes]::White, $textRect, $fmt)
    }
    $bmp.Save("$out\$file", [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
}

New-Art 2160 2160 0.36 $true  "box-art-2160.png" 0.42
New-Art 1440 2160 0.48 $true  "poster-1440x2160.png" 0.40
New-Art 3840 2160 0.30 $false "hero-3840x2160.png" 0.5

# Tile icon: just the icon, slightly padded, transparent background
$t = New-Object System.Drawing.Bitmap 300, 300; $g = [System.Drawing.Graphics]::FromImage($t)
$g.InterpolationMode = 'HighQualityBicubic'; $g.Clear([System.Drawing.Color]::Transparent); $g.DrawImage($icon, 12, 12, 276, 276)
$t.Save("$out\tile-icon-300.png", [System.Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $t.Dispose()

$frame.Dispose(); $icon.Dispose(); Remove-Item $tmp
Get-ChildItem $out | ForEach-Object { $i = [System.Drawing.Image]::FromFile($_.FullName); "{0}: {1}x{2}, {3:N0} KB" -f $_.Name, $i.Width, $i.Height, ($_.Length / 1KB); $i.Dispose() }
