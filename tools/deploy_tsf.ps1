# 部署 dada_tsf.dll（PC 版 TSF 输入法）
#
# 为什么必须只有**一个文件名**：
#   2026-11-17 真机踩坑 —— 历史上每次发布都复制成 `dada_tsf_v3xx.dll` 再改 HKCU 的
#   CLSID 默认值，但 HKLM（以及 WOW6432Node）里的同一 CLSID 一直指着最早的
#   `dada_tsf.dll`（v286）。不同宿主按不同注册视图解析，于是一部分窗口跑 v286、
#   一部分跑新版：用户打 `jix` 首位永远是 机械（v286 没有 v325 的修复），
#   日志里同时出现 ver=v286 与 ver=v325 两种 ActivateEx。
#
# 现在统一：所有注册项都指向 `dada_tsf.dll`，每次发布直接覆盖这一份。
# 正在使用该文件的进程会锁住它 —— 先 STOP 宿主，仍锁就"改名腾位"（已映射的
# DLL 允许 rename，不允许覆盖/删除），新文件照常占用原名。
#
# 用法：pwsh -File tools\deploy_tsf.ps1
#       pwsh -File tools\deploy_tsf.ps1 -InstallDir "D:\Program Files\DadaIME"

param(
    [string]$InstallDir = "D:\Program Files\DadaIME",
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"
$repo = Split-Path -Parent $PSScriptRoot
$clsid = "F9A5D8C2-E8B3-4D71-9F2A-1C6B5E4D3F2A"

if (-not $SkipBuild) {
    Push-Location $repo
    $env:PATH = "D:\Users\<user>\.cargo\bin;$env:PATH"
    cargo build --release -p dada-tsf
    if ($LASTEXITCODE -ne 0) { throw "cargo build 失败" }
    Pop-Location
}

$built = Join-Path $repo "target\release\dada_tsf.dll"
if (-not (Test-Path -LiteralPath $built)) { throw "找不到构建产物 $built" }

$target = Join-Path $InstallDir "dada_tsf.dll"
Stop-Process -Name TextInputHost,ctfmon -Force -ErrorAction SilentlyContinue
Start-Sleep -Seconds 2

try {
    Copy-Item -LiteralPath $built -Destination $target -Force -ErrorAction Stop
} catch {
    # 被宿主映射着：改名腾位（rename 对已映射的 DLL 是允许的）
    $stamp = Get-Date -Format "yyyyMMdd_HHmmss"
    Rename-Item -LiteralPath $target -NewName "dada_tsf_locked_$stamp.dll" -Force
    Copy-Item -LiteralPath $built -Destination $target -Force
    Write-Host "旧文件被占用，已改名为 dada_tsf_locked_$stamp.dll"
}

# 三处注册全部指向同一个文件名（HKCU 可写；HKLM 需管理员，失败只提示不中断）
$hkcu = "HKCU:\Software\Classes\CLSID\{$clsid}\InprocServer32"
Set-ItemProperty -LiteralPath $hkcu -Name "(default)" -Value $target
foreach ($root in @("HKLM:\SOFTWARE\Classes\CLSID",
                    "HKLM:\SOFTWARE\WOW6432Node\Classes\CLSID")) {
    $p = "$root\{$clsid}\InprocServer32"
    if (Test-Path -LiteralPath $p) {
        try {
            Set-ItemProperty -LiteralPath $p -Name "(default)" -Value $target -ErrorAction Stop
        } catch {
            Write-Host "跳过 $p（需要管理员）"
        }
    }
}

# 校验：三处必须是同一个路径
$hrefs = @(
    (Get-ItemProperty -LiteralPath $hkcu)."(default)"
)
foreach ($root in @("HKLM:\SOFTWARE\Classes\CLSID",
                    "HKLM:\SOFTWARE\WOW6432Node\Classes\CLSID")) {
    $p = "$root\{$clsid}\InprocServer32"
    if (Test-Path -LiteralPath $p) { $hrefs += (Get-ItemProperty -LiteralPath $p)."(default)" }
}
$hrefs | ForEach-Object { Write-Host "注册指向: $_" }
$bad = $hrefs | Where-Object { $_ -ne $target }
if ($bad) { Write-Host "警告：仍有注册项指向别处，宿主可能加载旧版" -ForegroundColor Yellow }

Get-Item -LiteralPath $target | Select-Object Name, Length, LastWriteTime | Format-Table -AutoSize

# 拉回输入法宿主
Start-Sleep -Seconds 1
Write-Host "部署完成。已打开的记事本/浏览器/Obsidian 等需要重启一次才会重新加载新 DLL。"
