#requires -Version 5.1
<#
.SYNOPSIS
  清理「哒哒输入法」仓库根目录的运行期垃圾（CEF 配置缓存 / 一次性日志 / 临时目录）。

.DESCRIPTION
  仓库根目前混着 900+ 个文件与 100+ 个 _cef_profile_* 目录（设置程序每次启动都会生成一份
  WebView/CEF 用户目录，正常退出不清理）。这些都不是源码，但会吃掉数 GB 磁盘，
  并让 `git status` / 目录浏览充满噪音。

  本脚本只删「明确属于运行期产物」的项，采用**白名单式列举**，不使用通配符批量删除，
  并显式保护 models/（本机唯一副本）、_dict_backup/、data/ 等用户数据。

.PARAMETER Root
  仓库根目录，默认取脚本所在目录的上一级。

.PARAMETER Apply
  真正执行删除。不加该开关时只预览（默认行为）。

.EXAMPLE
  pwsh scripts/clean_workspace.ps1
  预览：列出将要删除的内容与可回收空间。

.EXAMPLE
  pwsh scripts/clean_workspace.ps1 -Apply
  执行清理。

.NOTES
  target/（约 15 GB）不在此列：它是增量编译缓存，删掉要重新编译，请按需自行 cargo clean。
#>
[CmdletBinding()]
param(
    [string]$Root = (Split-Path -Parent $PSScriptRoot),
    [switch]$Apply
)

$ErrorActionPreference = 'Stop'

# ---- 白名单：只处理这些名字 ----
# 目录：CEF/WebView 用户目录、一次性构建与解包临时目录、诊断数据库
$DirPatterns = @(
    '_cef_profile_*',
    '_cef_junk_*',
    '_build_tmp',
    'clip_test_tmp',
    '.tmp_clip',
    '.tmp_extract',
    '.diag_db'
)
# 根目录一次性日志
$FilePatterns = @('*.log', '*.out', '*.err')

# ---- 绝对保护名单：即使名字命中也不动 ----
$Protected = @(
    '.git', 'src', 'docs', 'scripts', 'tools', 'data', 'models', 'publish',
    '_dict_backup', 'dada-tsf', 'ime-settings', 'ime-win', 'ime-android',
    'ime-linux', 'yuyanime', 'keyviz-rust', 'packaging-win', 'target', 'licenses'
)

function Get-TreeSizeMB {
    param([string]$Path)
    $sum = (Get-ChildItem -LiteralPath $Path -Recurse -Force -File -ErrorAction SilentlyContinue |
        Measure-Object -Property Length -Sum).Sum
    if ($null -eq $sum) { return 0 }
    return [math]::Round($sum / 1MB, 1)
}

$rootFull = (Resolve-Path -LiteralPath $Root).ProviderPath
if (-not (Test-Path -LiteralPath (Join-Path $rootFull 'Cargo.toml'))) {
    throw "这不是仓库根目录（找不到 Cargo.toml）：$rootFull"
}

Write-Host "仓库：$rootFull"
Write-Host ("模式：{0}" -f $(if ($Apply) { '执行删除' } else { '仅预览（加 -Apply 才删除）' }))
Write-Host ''

$targets = New-Object System.Collections.Generic.List[object]

# 目录候选
foreach ($pattern in $DirPatterns) {
    $items = Get-ChildItem -LiteralPath $rootFull -Directory -Filter $pattern -Force -ErrorAction SilentlyContinue
    foreach ($item in $items) {
        $parent = Split-Path -Parent $item.FullName
        if ($parent -ne $rootFull) { continue }                       # 必须直接挂在仓库根
        if ($Protected -contains $item.Name) { continue }            # 保护名单
        $targets.Add([pscustomobject]@{
                Kind  = 'dir'
                Path  = $item.FullName
                Name  = $item.Name
                SizeMB = Get-TreeSizeMB -Path $item.FullName
            })
    }
}

# 文件候选
foreach ($pattern in $FilePatterns) {
    $items = Get-ChildItem -LiteralPath $rootFull -File -Filter $pattern -Force -ErrorAction SilentlyContinue
    foreach ($item in $items) {
        if ($Protected -contains $item.Name) { continue }
        $targets.Add([pscustomobject]@{
                Kind   = 'file'
                Path   = $item.FullName
                Name   = $item.Name
                SizeMB = [math]::Round($item.Length / 1MB, 2)
            })
    }
}

if ($targets.Count -eq 0) {
    Write-Host '没有需要清理的内容。'
    exit 0
}

$targets | Sort-Object -Property SizeMB -Descending |
    Select-Object -First 25 @{ n = '类型'; e = { $_.Kind } }, @{ n = '名称'; e = { $_.Name } }, @{ n = 'MB'; e = { $_.SizeMB } } |
    Format-Table -AutoSize

$totalMB = ($targets | Measure-Object -Property SizeMB -Sum).Sum
Write-Host ("共 {0} 项，可回收 {1} MB（{2} GB）" -f $targets.Count, [math]::Round($totalMB, 1), [math]::Round($totalMB / 1024, 2))

if (-not $Apply) {
    Write-Host ''
    Write-Host '这是预览。确认无误后执行： pwsh scripts/clean_workspace.ps1 -Apply'
    exit 0
}

$removed = 0
$failed = @()
foreach ($t in $targets) {
    try {
        Remove-Item -LiteralPath $t.Path -Recurse -Force -ErrorAction Stop
        $removed++
    }
    catch {
        $failed += $t.Path
    }
}

Write-Host ''
Write-Host ("已删除 {0} 项，回收约 {1} MB" -f $removed, [math]::Round($totalMB, 1))
if ($failed.Count -gt 0) {
    Write-Host ("{0} 项删除失败（多为进程仍占用 CEF 目录，关掉设置程序后重试）：" -f $failed.Count)
    $failed | Select-Object -First 10 | ForEach-Object { Write-Host "  $_" }
}
