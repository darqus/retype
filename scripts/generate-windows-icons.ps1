# Generates packaging\windows\retype.ico (the application/installer icon).
#
# The tray/menu icon sources are the monochrome outline SVGs in
# crates\retype-windows\assets\icons\; this script only renders the matching
# multi-size application icon from the outline "R" design.
#
# Usage (from the repository root):
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\generate-windows-icons.ps1
param(
    [string]$IcoOut = ""
)
Add-Type -AssemblyName System.Drawing
$repo = Split-Path -Parent $PSScriptRoot
if (-not $IcoOut) { $IcoOut = Join-Path $repo "packaging\windows\retype.ico" }

Add-Type -ReferencedAssemblies System.Drawing @"
using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;

public class RetypeAppIcon {
    static float S(float value, float scale) { return value * scale; }

    public static void Render(string path, int size, Color color) {
        float scale = size / 32.0f;
        using (var bmp = new Bitmap(size, size, PixelFormat.Format32bppArgb)) {
            using (var g = Graphics.FromImage(bmp)) {
                g.Clear(Color.Transparent);
                g.SmoothingMode = SmoothingMode.AntiAlias;
                g.PixelOffsetMode = PixelOffsetMode.HighQuality;
                using (var pen = new Pen(color, Math.Max(1.0f, 2.4f * scale))) {
                    pen.StartCap = LineCap.Round;
                    pen.EndCap = LineCap.Round;
                    pen.LineJoin = LineJoin.Round;
                    using (var box = new GraphicsPath()) {
                        float x = S(3, scale), y = S(3, scale), w = S(26, scale), h = S(26, scale), r = S(7, scale);
                        box.AddArc(x, y, r * 2, r * 2, 180, 90);
                        box.AddArc(x + w - r * 2, y, r * 2, r * 2, 270, 90);
                        box.AddArc(x + w - r * 2, y + h - r * 2, r * 2, r * 2, 0, 90);
                        box.AddArc(x, y + h - r * 2, r * 2, r * 2, 90, 90);
                        box.CloseFigure();
                        g.DrawPath(pen, box);
                    }
                    using (var r = new GraphicsPath()) {
                        r.AddLine(S(12, scale), S(23, scale), S(12, scale), S(9, scale));
                        r.AddLine(S(12, scale), S(9, scale), S(17.5f, scale), S(9, scale));
                        r.AddBezier(
                            S(17.5f, scale), S(9, scale),
                            S(20.5f, scale), S(9, scale),
                            S(22, scale), S(10.8f, scale),
                            S(22, scale), S(13, scale));
                        r.AddBezier(
                            S(22, scale), S(13, scale),
                            S(22, scale), S(15.2f, scale),
                            S(20.5f, scale), S(17, scale),
                            S(17.5f, scale), S(17, scale));
                        r.AddLine(S(17.5f, scale), S(17, scale), S(12, scale), S(17, scale));
                        r.AddLine(S(17, scale), S(17, scale), S(21.5f, scale), S(23, scale));
                        g.DrawPath(pen, r);
                    }
                }
            }
            bmp.Save(path, ImageFormat.Png);
        }
    }
}
"@

# Multi-size installer icon: 16, 32, 48, and 256 PNG-compressed entries.
$icoTmp = Join-Path ([System.IO.Path]::GetTempPath()) ("retype-ico-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $icoTmp | Out-Null
$sizes = @(16, 32, 48, 256)
$pngData = @()
$color = [System.Drawing.Color]::FromArgb(76, 111, 255)
foreach ($size in $sizes) {
    $path = Join-Path $icoTmp ("icon-$size.png")
    [RetypeAppIcon]::Render($path, $size, $color)
    $pngData += ,([System.IO.File]::ReadAllBytes($path))
}

$stream = [System.IO.File]::Create($IcoOut)
$writer = New-Object System.IO.BinaryWriter($stream)
$writer.Write([UInt16]0)
$writer.Write([UInt16]1)
$writer.Write([UInt16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $size = $sizes[$i]
    $dimension = if ($size -ge 256) { 0 } else { $size }
    $writer.Write([Byte]$dimension)
    $writer.Write([Byte]$dimension)
    $writer.Write([Byte]0)
    $writer.Write([Byte]0)
    $writer.Write([UInt16]1)
    $writer.Write([UInt16]32)
    $writer.Write([UInt32]$pngData[$i].Length)
    $writer.Write([UInt32]$offset)
    $offset += $pngData[$i].Length
}
foreach ($data in $pngData) { $writer.Write($data) }
$writer.Close()
$stream.Close()
Remove-Item -Recurse -Force $icoTmp

Write-Output "generated installer icon $IcoOut"
