# 打包时排除 GPL 对照目录，只带走自研与 MIT 词库/数据
# 用法: .\scripts\package_exclude_gpl.ps1 -OutZip dist\dada-ime-setup-src.zip
param(
    [string]$Repo = (Split-Path $PSScriptRoot -Parent),
    [string]$OutZip = ""
)
$ErrorActionPreference = "Stop"
$excludeDirs = @(
    "weasel", "rime-ice", "rime_assets_backup",
    "_keyviz_ref", "_keyviz_ref2", "_ref", "yuyanime"
)
$excludeNames = @("*.old", "*.bak", "*_gpl_removed*")

$staging = Join-Path $env:TEMP ("dada_pack_" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $staging | Out-Null

# robocopy mirror with exclusions
$xd = $excludeDirs | ForEach-Object { Join-Path $Repo $_ }
robocopy $Repo $staging /E /NFL /NDL /NJH /NJS `
    /XD @($xd) `
    /XF *.old *.bak *.log LICENSE_DADA.txt | Out-Null

# 确保主 LICENSE 在包内
Copy-Item (Join-Path $Repo "LICENSE") (Join-Path $staging "LICENSE") -Force
Copy-Item (Join-Path $Repo "docs\THIRD_PARTY.md") (Join-Path $staging "THIRD_PARTY.md") -Force

if (-not $OutZip) {
    $OutZip = Join-Path $Repo "dist\dada-ime-compliant.zip"
}
New-Item -ItemType Directory -Force -Path (Split-Path $OutZip) | Out-Null
if (Test-Path $OutZip) { Remove-Item $OutZip -Force }
Compress-Archive -Path (Join-Path $staging "*") -DestinationPath $OutZip
Remove-Item $staging -Recurse -Force
Write-Host "packaged $OutZip (excluded: $($excludeDirs -join ', '))"
