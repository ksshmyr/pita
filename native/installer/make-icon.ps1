# pita native インストーラー用 icon.ico の生成。
#
# 注意: NSIS コンパイル時のアイコン復元は icon.ico.b64 + certutil 方式
# （pita-native.nsi 参照。PowerShell 生成は CI Run #39 で ParserError）。
# このスクリプトは絵柄変更時に icon.ico を作り直すためのもの。
# 作り直したら certutil -encode icon.ico icon.ico.b64 で更新すること。
#
# src-tauri/icons/icon.ico はバイナリのためリポジトリに置かず、
# Tauri ジョブが app-icon.svg から生成する。native ジョブには
# その生成ステップが無く、pita-native.nsi が参照して CI が
# 落ちたため、同じ絵柄 (app-icon.svg) をここで描いて
# icon.ico を作る。絵柄を変える場合は app-icon.svg と揃えること。
#
# 形式は Tauri 生成の icon.ico と同じ PNG エントリ
# (16/24/32/48/64/256)。NSIS 3 が受け付けることを Tauri ジョブで
# 確認済みの形式に合わせる。
#
# 使い方: powershell -File make-icon.ps1 [-OutPath <path>]
# 既定の出力先はこのスクリプトと同じフォルダの icon.ico。
param(
    [string]$OutPath = (Join-Path $PSScriptRoot 'icon.ico')
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

# app-icon.svg と同じ図形 (1024x1024 座標系): x, y, w, h, rx, 色
$shapes = @(
    @(112, 112, 800, 800, 176, '#1f2430'),
    @(312, 232, 400, 560, 48, '#f4f6fb'),
    @(432, 176, 160, 112, 40, '#e8590c'),
    @(392, 400, 240, 36, 18, '#1f2430'),
    @(392, 496, 240, 36, 18, '#868e9c'),
    @(392, 592, 160, 36, 18, '#868e9c')
)

function New-RoundedRectPath([float]$x, [float]$y, [float]$w, [float]$h, [float]$r) {
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = $r * 2
    $path.AddArc($x, $y, $d, $d, 180, 90)
    $path.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $path.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90)
    $path.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $path.CloseFigure()
    return $path
}

function New-IconPng([int]$size) {
    $bmp = New-Object System.Drawing.Bitmap(
        $size, $size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    try {
        $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
        $g.Clear([System.Drawing.Color]::Transparent)
        $scale = [float]$size / [float]1024
        $g.ScaleTransform($scale, $scale)
        foreach ($s in $shapes) {
            $brush = New-Object System.Drawing.SolidBrush(
                [System.Drawing.ColorTranslator]::FromHtml($s[5]))
            $path = New-RoundedRectPath $s[0] $s[1] $s[2] $s[3] $s[4]
            try {
                $g.FillPath($brush, $path)
            } finally {
                $path.Dispose()
                $brush.Dispose()
            }
        }
        $ms = New-Object System.IO.MemoryStream
        try {
            $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
            # byte[] がパイプラインで分解されないよう , で包む
            return , $ms.ToArray()
        } finally {
            $ms.Dispose()
        }
    } finally {
        $g.Dispose()
        $bmp.Dispose()
    }
}

$sizes = @(16, 24, 32, 48, 64, 256)
# byte[] がパイプラインで分解されないよう , で包む
$pngs = @($sizes | ForEach-Object { , (New-IconPng $_) })

$fs = [System.IO.File]::Create($OutPath)
$bw = New-Object System.IO.BinaryWriter($fs)
try {
    $bw.Write([uint16]0)              # reserved
    $bw.Write([uint16]1)              # type: icon
    $bw.Write([uint16]$sizes.Count)
    $offset = 6 + 16 * $sizes.Count
    for ($i = 0; $i -lt $sizes.Count; $i++) {
        $dim = $sizes[$i]
        if ($dim -ge 256) { $dim = 0 }  # 256 は 0 で表す
        $bw.Write([byte]$dim)         # width
        $bw.Write([byte]$dim)         # height
        $bw.Write([byte]0)            # palette colors
        $bw.Write([byte]0)            # reserved
        $bw.Write([uint16]0)          # planes (Tauri 生成 icon.ico と同じ)
        $bw.Write([uint16]32)         # bits per pixel
        $bw.Write([uint32]$pngs[$i].Length)
        $bw.Write([uint32]$offset)
        $offset += $pngs[$i].Length
    }
    foreach ($png in $pngs) { $bw.Write($png) }
} finally {
    $bw.Dispose()
}
Write-Host "icon written: $OutPath"
