# 重新生成 Windows 语言栏「中 / 英」图标（透明底纯文字，按任务栏明暗选色）。
# 用法： pwsh -File scripts\regen_langbar_icons.ps1
#   _light.ico = 浅色任务栏用 = 黑色字（白底黑字，避免白字消失在白色高亮底上）
#   _dark.ico  = 深色任务栏用 = 白色字
# 说明：ICO 内嵌多尺寸 PNG（16~256），与 dada-tsf/src/lang_bar.rs 的 LoadImageW 逻辑匹配。
Add-Type -AssemblyName System.Drawing

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$assets = Join-Path $root 'assets'
$sizes = @(16, 20, 24, 32, 40, 48, 64, 128, 256)

function New-GlyphPngBytes {
    param([string]$Text, [int]$Size, [System.Drawing.Color]$Color)
    $bmp = New-Object System.Drawing.Bitmap($Size, $Size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.Clear([System.Drawing.Color]::Transparent)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAlias
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality

    $family = New-Object System.Drawing.FontFamily('Microsoft YaHei UI')
    if (-not $family.IsStyleAvailable([System.Drawing.FontStyle]::Bold)) {
        $family = New-Object System.Drawing.FontFamily('Microsoft YaHei')
    }
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $style = [System.Drawing.FontStyle]::Bold
    $em = [single]($Size * 0.86)
    $path.AddString($Text, $family, [int]$style, $em, (New-Object System.Drawing.PointF(0, 0)), [System.Drawing.StringFormat]::GenericTypographic)
    $b = $path.GetBounds()
    # 视觉居中：把字形外框移到画布中心，并留极小边距防止贴边裁切
    $tx = ($Size - $b.Width) / 2 - $b.X
    $ty = ($Size - $b.Height) / 2 - $b.Y
    $m = New-Object System.Drawing.Drawing2D.Matrix
    $m.Translate([single]$tx, [single]$ty)
    $path.Transform($m)
    $brush = New-Object System.Drawing.SolidBrush($Color)
    $g.FillPath($brush, $path)
    $brush.Dispose(); $m.Dispose(); $path.Dispose(); $family.Dispose(); $g.Dispose()

    $ms = New-Object System.IO.MemoryStream
    $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    $bytes = $ms.ToArray()
    $ms.Dispose(); $bmp.Dispose()
    return ,$bytes
}

function Write-Ico {
    param([string]$OutPath, [string]$Text, [System.Drawing.Color]$Color)
    $pngs = @()
    foreach ($s in $sizes) {
        $pngs += ,(New-GlyphPngBytes -Text $Text -Size $s -Color $Color)
    }
    $fs = [System.IO.File]::Create($OutPath)
    $bw = New-Object System.IO.BinaryWriter($fs)
    $bw.Write([uint16]0); $bw.Write([uint16]1); $bw.Write([uint16]$pngs.Count)
    $offset = 6 + 16 * $pngs.Count
    for ($i = 0; $i -lt $sizes.Count; $i++) {
        $s = $sizes[$i]
        $bw.Write([byte]$(if ($s -ge 256) { 0 } else { $s }))
        $bw.Write([byte]$(if ($s -ge 256) { 0 } else { $s }))
        $bw.Write([byte]0)
        $bw.Write([byte]0)
        $bw.Write([uint16]1)
        $bw.Write([uint16]32)
        $bw.Write([uint32]$pngs[$i].Length)
        $bw.Write([uint32]$offset)
        $offset += $pngs[$i].Length
    }
    foreach ($png in $pngs) { $bw.Write($png) }
    $bw.Flush(); $bw.Dispose(); $fs.Dispose()
    Write-Output ("wrote {0} ({1} bytes)" -f (Split-Path -Leaf $OutPath), (Get-Item $OutPath).Length)
}

$black = [System.Drawing.Color]::FromArgb(255, 20, 22, 28)
$white = [System.Drawing.Color]::FromArgb(255, 245, 247, 250)

Write-Ico (Join-Path $assets 'dada_zh_light.ico') '中' $black
Write-Ico (Join-Path $assets 'dada_en_light.ico') '英' $black
Write-Ico (Join-Path $assets 'dada_zh_dark.ico')  '中' $white
Write-Ico (Join-Path $assets 'dada_en_dark.ico')  '英' $white
# 无后缀回退版与浅色一致（黑字）
Write-Ico (Join-Path $assets 'dada_zh.ico')       '中' $black
Write-Ico (Join-Path $assets 'dada_en.ico')       '英' $black