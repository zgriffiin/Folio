$ErrorActionPreference = 'Stop'
# Draws the Folio icon: a page with a folded corner in the accent color of src/theme.rs.
# Writes assets/folio.ico (16, 24, 32, 48 and 256 pixels, PNG frames) for folio.exe, and
# assets/folio.png (64 pixels, cheap to decode at start) for the window. Run it again after changing the drawing.
Add-Type -AssemblyName System.Drawing
$root = Split-Path $PSScriptRoot -Parent
$assets = Join-Path $root 'assets'
New-Item -ItemType Directory -Force $assets | Out-Null

$accent = [System.Drawing.Color]::FromArgb(37, 99, 235)
$fold = [System.Drawing.Color]::FromArgb(191, 210, 250)
$ink = [System.Drawing.Color]::White

function New-Frame([int]$size) {
    $bitmap = New-Object System.Drawing.Bitmap $size, $size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bitmap)
    $g.SmoothingMode = 'AntiAlias'
    $g.PixelOffsetMode = 'HighQuality'
    $g.Clear([System.Drawing.Color]::Transparent)
    $s = $size / 256.0
    $pt = { param($x, $y) New-Object System.Drawing.PointF ([single]($x * $s)), ([single]($y * $s)) }
    # The page, with its top right corner cut off.
    $page = [System.Drawing.PointF[]]@(
        (& $pt 52 16), (& $pt 160 16), (& $pt 212 68), (& $pt 212 232), (& $pt 52 232))
    $g.FillPolygon((New-Object System.Drawing.SolidBrush $accent), $page)
    # The folded corner.
    $corner = [System.Drawing.PointF[]]@((& $pt 160 16), (& $pt 212 68), (& $pt 160 68))
    $g.FillPolygon((New-Object System.Drawing.SolidBrush $fold), $corner)
    # Lines of text. They are left out at 16 pixels, where they would only blur.
    if ($size -ge 24) {
        $brush = New-Object System.Drawing.SolidBrush $ink
        foreach ($line in @(@(104, 108), @(142, 108), @(180, 76))) {
            $x = 82 * $s; $y = $line[0] * $s; $w = $line[1] * $s; $h = 16 * $s
            $g.FillRectangle($brush, [single]$x, [single]$y, [single]$w, [single]$h)
        }
    }
    $g.Dispose()
    $stream = New-Object System.IO.MemoryStream
    $bitmap.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
    $bitmap.Dispose()
    , $stream.ToArray()
}

$sizes = 16, 24, 32, 48, 256
$frames = foreach ($size in $sizes) { , (New-Frame $size) }

$out = New-Object System.IO.MemoryStream
$w = New-Object System.IO.BinaryWriter $out
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $size = $sizes[$i]
    $w.Write([byte]($size % 256)); $w.Write([byte]($size % 256))  # 256 is stored as 0
    $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]$frames[$i].Length); $w.Write([uint32]$offset)
    $offset += $frames[$i].Length
}
foreach ($frame in $frames) { $w.Write($frame) }
$w.Flush()
[System.IO.File]::WriteAllBytes((Join-Path $assets 'folio.ico'), $out.ToArray())
[System.IO.File]::WriteAllBytes((Join-Path $assets 'folio.png'), (New-Frame 64))
Write-Host "Wrote $assets\folio.ico and folio.png"
