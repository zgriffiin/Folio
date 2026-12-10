$ErrorActionPreference = 'Stop'
# Draws the Folio icon: a blue page with a folded corner and "PDF" on it.
# Writes assets/folio.ico (16, 24, 32, 48 and 256 pixels, PNG frames) for folio.exe, and
# assets/folio.png (64 pixels, cheap to decode at start) for the window. Run it again after changing the drawing.
Add-Type -AssemblyName System.Drawing
$root = Split-Path $PSScriptRoot -Parent
$assets = Join-Path $root 'assets'
New-Item -ItemType Directory -Force $assets | Out-Null

$accent = [System.Drawing.Color]::FromArgb(1, 91, 244)
$fold = [System.Drawing.Color]::FromArgb(119, 180, 250)
$ink = [System.Drawing.Color]::White

function New-Frame([int]$size) {
    $bitmap = New-Object System.Drawing.Bitmap $size, $size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bitmap)
    $g.SmoothingMode = 'AntiAlias'
    $g.PixelOffsetMode = 'HighQuality'
    $g.Clear([System.Drawing.Color]::Transparent)
    # Draw on a 256-unit grid, scaled to the frame size.
    $g.ScaleTransform([single]($size / 256.0), [single]($size / 256.0))
    # The page: rounded corners, with its top right corner cut off.
    $r = 26  # corner diameter
    $page = New-Object System.Drawing.Drawing2D.GraphicsPath
    $page.AddArc(36, 16, $r, $r, 180, 90)
    $page.AddLine(158, 16, 220, 78)
    $page.AddArc(220 - $r, 240 - $r, $r, $r, 0, 90)
    $page.AddArc(36, 240 - $r, $r, $r, 90, 90)
    $page.CloseFigure()
    $g.FillPath((New-Object System.Drawing.SolidBrush $accent), $page)
    # The folded corner, rounded where it meets the page.
    $corner = New-Object System.Drawing.Drawing2D.GraphicsPath
    $corner.AddLine(158, 16, 158, 65)
    $corner.AddArc(158, 78 - $r, $r, $r, 180, -90)
    $corner.AddLine(171, 78, 220, 78)
    $corner.CloseFigure()
    $g.FillPath((New-Object System.Drawing.SolidBrush $fold), $corner)
    # "PDF", fitted into a box below the fold. Left out under 32 pixels, where it would only blur.
    if ($size -ge 32) {
        $text = New-Object System.Drawing.Drawing2D.GraphicsPath
        $font = New-Object System.Drawing.FontFamily 'Segoe UI Black'
        $text.AddString('PDF', $font, [int][System.Drawing.FontStyle]::Regular, 100, (New-Object System.Drawing.PointF 0, 0), [System.Drawing.StringFormat]::GenericTypographic)
        $bounds = $text.GetBounds()
        $box = New-Object System.Drawing.RectangleF 57, 105, 142, 72
        # As wide as the box, and stretched to be 12% taller than the font draws them.
        $kx = $box.Width / $bounds.Width
        $ky = [Math]::Min($kx * 1.12, $box.Height / $bounds.Height)
        $fit = New-Object System.Drawing.Drawing2D.Matrix
        $fit.Translate($box.X, [single]($box.Y + ($box.Height - $bounds.Height * $ky) / 2))
        $fit.Scale([single]$kx, [single]$ky)
        $fit.Translate(-$bounds.X, -$bounds.Y)
        $text.Transform($fit)
        $g.FillPath((New-Object System.Drawing.SolidBrush $ink), $text)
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
