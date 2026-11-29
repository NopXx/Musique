# Generates the Tauri icon set for the Windows port.
# Run from anywhere:  powershell -ExecutionPolicy Bypass -File scripts\make-icons.ps1
Add-Type -AssemblyName System.Drawing

$out = Join-Path $PSScriptRoot "..\src-tauri\icons"
New-Item -ItemType Directory -Force -Path $out | Out-Null

function New-RoundedPath([float]$x, [float]$y, [float]$w, [float]$h, [float]$r) {
    $p = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = $r * 2
    $p.AddArc($x, $y, $d, $d, 180, 90)
    $p.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $p.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90)
    $p.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $p.CloseFigure()
    return $p
}

function New-IconPng([int]$size) {
    $bmp = New-Object System.Drawing.Bitmap($size, $size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAliasGridFit
    $g.Clear([System.Drawing.Color]::Transparent)

    $pad = [float]($size * 0.055)
    $rect = New-Object System.Drawing.RectangleF($pad, $pad, ($size - 2 * $pad), ($size - 2 * $pad))
    $path = New-RoundedPath $rect.X $rect.Y $rect.Width $rect.Height ([float]($size * 0.22))
    $brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
        $rect,
        [System.Drawing.Color]::FromArgb(255, 44, 32, 74),
        [System.Drawing.Color]::FromArgb(255, 168, 92, 240),
        45.0)
    $g.FillPath($brush, $path)

    # Soft highlight in the top-left corner.
    $glow = New-Object System.Drawing.Drawing2D.GraphicsPath
    $glow.AddEllipse(-$size * 0.25, -$size * 0.35, $size * 0.95, $size * 0.95)
    $glowBrush = New-Object System.Drawing.Drawing2D.PathGradientBrush($glow)
    $glowBrush.CenterColor = [System.Drawing.Color]::FromArgb(70, 255, 255, 255)
    $glowBrush.SurroundColors = @([System.Drawing.Color]::FromArgb(0, 255, 255, 255))
    $g.FillPath($glowBrush, $glow)

    $font = New-Object System.Drawing.Font("Segoe UI Symbol", [float]($size * 0.56), [System.Drawing.FontStyle]::Bold, [System.Drawing.GraphicsUnit]::Pixel)
    $fmt = New-Object System.Drawing.StringFormat
    $fmt.Alignment = [System.Drawing.StringAlignment]::Center
    $fmt.LineAlignment = [System.Drawing.StringAlignment]::Center
    $noteRect = New-Object System.Drawing.RectangleF(0, [float](-$size * 0.02), $size, $size)
    $white = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(255, 255, 255, 255))
    $g.DrawString([string][char]0x266A, $font, $white, $noteRect, $fmt)

    $file = Join-Path $out ("icon-{0}.png" -f $size)
    $bmp.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)

    $g.Dispose(); $bmp.Dispose(); $brush.Dispose(); $glowBrush.Dispose(); $glow.Dispose()
    $font.Dispose(); $white.Dispose(); $fmt.Dispose(); $path.Dispose()
    return $file
}

foreach ($size in 16, 24, 32, 48, 64, 128, 256, 512) {
    [void](New-IconPng $size)
}

Copy-Item (Join-Path $out "icon-256.png") (Join-Path $out "128x128@2x.png") -Force
Copy-Item (Join-Path $out "icon-128.png") (Join-Path $out "128x128.png") -Force
Copy-Item (Join-Path $out "icon-32.png")  (Join-Path $out "32x32.png") -Force
Copy-Item (Join-Path $out "icon-512.png") (Join-Path $out "icon.png") -Force

# ICO with a single 256px PNG entry (Windows 10+ accepts PNG-compressed icons).
$png = [System.IO.File]::ReadAllBytes((Join-Path $out "icon-256.png"))
$ms = New-Object System.IO.MemoryStream
$bw = New-Object System.IO.BinaryWriter($ms)
$bw.Write([UInt16]0)      # reserved
$bw.Write([UInt16]1)      # type: icon
$bw.Write([UInt16]1)      # count
$bw.Write([Byte]0)        # width 0 = 256
$bw.Write([Byte]0)        # height 0 = 256
$bw.Write([Byte]0)        # palette
$bw.Write([Byte]0)        # reserved
$bw.Write([UInt16]1)      # planes
$bw.Write([UInt16]32)     # bpp
$bw.Write([UInt32]$png.Length)
$bw.Write([UInt32]22)     # offset
$bw.Write($png)
$bw.Flush()
[System.IO.File]::WriteAllBytes((Join-Path $out "icon.ico"), $ms.ToArray())
$bw.Dispose(); $ms.Dispose()

Write-Host "Icons written to $out"
