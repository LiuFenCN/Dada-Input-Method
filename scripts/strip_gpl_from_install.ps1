# 从安装目录剥离已被自研替代的 GPL 组件（移入 _gpl_removed 备份，不直接删）
# 目标：发行包不再携带 weasel / librime / WinSparkle 等 GPL 文件
param(
    [string]$Dir = "D:\Program Files\DadaIME",
    [string]$Backup = "D:\Program Files\DadaIME\_gpl_removed"
)
$ErrorActionPreference = "Continue"
New-Item -ItemType Directory -Force -Path $Backup | Out-Null

# 已由 dada_tsf + dada_engine 自研替代，可移除
$patterns = @(
    "weasel*",
    "Weasel*",
    "rime.dll",
    "WinSparkle.dll",
    "weasel_exit.log"
)

$moved = 0
foreach ($pat in $patterns) {
    Get-ChildItem -Path $Dir -Filter $pat -File -ErrorAction SilentlyContinue | ForEach-Object {
        $dst = Join-Path $Backup $_.Name
        try {
            Move-Item -LiteralPath $_.FullName -Destination $dst -Force
            Write-Host "moved $($_.Name)"
            $moved++
        } catch {
            Write-Host "skip locked $($_.Name): $($_.Exception.Message)"
        }
    }
}

# 作废 GPL 版 LICENSE_DADA.txt（与禁止商用冲突）
$gplLic = Join-Path $Dir "LICENSE_DADA.txt"
if (Test-Path $gplLic) {
    Move-Item -LiteralPath $gplLic -Destination (Join-Path $Backup "LICENSE_DADA.txt") -Force
    Write-Host "moved LICENSE_DADA.txt (GPL)"
}
# 放入统一许可（AGPL-3.0 全文，2026-10-13 换约）
$srcLic = Join-Path (Split-Path $PSScriptRoot -Parent) "LICENSE"
if (Test-Path $srcLic) {
    Copy-Item $srcLic (Join-Path $Dir "LICENSE.txt") -Force
    Write-Host "installed LICENSE.txt (AGPL-3.0)"
}

Write-Host "DONE moved=$moved  backup=$Backup"
Write-Host "NOTE: data/decoder 词库若来自 rime-ice(GPL) 仍需换源，本脚本不删词库。"
