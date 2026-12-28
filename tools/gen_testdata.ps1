# 生成第一阶段的实测/截图用测试图（自建目录内，不触碰用户既有项目文件）。
Add-Type -AssemblyName System.Drawing
$out = 'E:\0Projects\rust_projects\picviewer\testdata'
New-Item -ItemType Directory -Force -Path $out | Out-Null

function Save-Jpeg($bmp, $path, $quality) {
    $enc = [System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object { $_.MimeType -eq 'image/jpeg' }
    $ps = New-Object System.Drawing.Imaging.EncoderParameters(1)
    $ps.Param[0] = New-Object System.Drawing.Imaging.EncoderParameter([System.Drawing.Imaging.Encoder]::Quality, [int64]$quality)
    $bmp.Save($path, $enc, $ps)
}

function New-TestImage($path, $w, $h, $hue, $text, $quality = 88) {
    $bmp = New-Object System.Drawing.Bitmap($w, $h, [System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $rect = New-Object System.Drawing.Rectangle(0, 0, $w, $h)
    $c1 = [System.Drawing.Color]::FromArgb(255, [int]($hue * 0.35), [int]($hue * 0.55), [int]($hue * 0.85))
    $c2 = [System.Drawing.Color]::FromArgb(255, [int](255 - $hue * 0.5), [int](120 + $hue * 0.3), [int](60 + $hue * 0.2))
    $brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush($rect, $c1, $c2, 35.0)
    $g.FillRectangle($brush, $rect)

    $step = [Math]::Max(120, [int]($w / 16))
    $pen = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(70, 255, 255, 255), [single]([Math]::Max(1, $w / 1600)))
    for ($x = 0; $x -lt $w; $x += $step) { $g.DrawLine($pen, $x, 0, $x, $h) }
    for ($y = 0; $y -lt $h; $y += $step) { $g.DrawLine($pen, 0, $y, $w, $y) }

    $rnd = New-Object System.Random 42
    $rbrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(120, 255, 255, 255))
    for ($i = 0; $i -lt 400; $i++) {
        $x = $rnd.Next(0, $w); $y = $rnd.Next(0, $h)
        $r = $rnd.Next(8, [int]([Math]::Max(16, $w / 50)))
        $g.FillEllipse($rbrush, $x, $y, $r, $r)
    }

    $fs = [single]([Math]::Max(24, $w / 18))
    $font = New-Object System.Drawing.Font('Segoe UI', $fs, [System.Drawing.FontStyle]::Bold)
    $g.DrawString($text, $font, [System.Drawing.Brushes]::White, [single]($w * 0.05), [single]($h * 0.05))
    $fs2 = [single]([Math]::Max(16, $w / 40))
    $font2 = New-Object System.Drawing.Font('Segoe UI', $fs2, [System.Drawing.FontStyle]::Regular)
    $g.DrawString("$w x $h  ·  picviewer test", $font2, [System.Drawing.Brushes]::White, [single]($w * 0.05), [single]($h * 0.05 + $fs * 1.3))
    $g.Dispose()

    Save-Jpeg $bmp $path $quality
    $bmp.Dispose()
    $len = (Get-Item $path).Length
    "{0}  {1}x{2}  {3:N1} MB" -f (Split-Path $path -Leaf), $w, $h, ($len / 1MB)
}

# 小图（缩略图浮层用）
$names = @('雪山', '海岸', '森林', '城市', '沙漠', '极光', '湖泊', '峡谷', '星空', '花海', '港口', '公路')
for ($i = 0; $i -lt $names.Count; $i++) {
    $p = Join-Path $out ("{0:D2}_{1}.jpg" -f ($i + 1), $names[$i])
    New-TestImage $p 1600 1000 (30 + $i * 20) $names[$i] 90 | Out-Null
}
# 大图
New-TestImage (Join-Path $out 'big_8000x8000.jpg') 8000 8000 40 '8000 x 8000' 88
New-TestImage (Join-Path $out 'huge_10000x10000.jpg') 10000 10000 200 '10000 x 10000' 86

Get-ChildItem $out | Sort-Object Length -Descending | Select-Object Name, @{n = 'MB'; e = { [math]::Round($_.Length / 1MB, 1) } }