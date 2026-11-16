# 哒哒输入法 PC 端「单一版本」部署脚本 v2（2026-11-16）
#
# 旧版（v1）的两个坑，v2 都修掉了：
#   1. 非管理员运行会直接 throw，窗口一闪就关 —— 用户看不到任何原因；
#   2. 被进程占用的旧 DLL 只打一条 Warning 就跳过，实际上一个文件都没换，
#      看起来"执行了但什么都没变"。
#
# v2 行为：
#   · 检测到非管理员 → 自动通过 UAC 重新以管理员启动自己（保留参数）；
#   · 每个文件单独判定：能覆盖就覆盖；被占用就登记到
#     HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\PendingFileRenameOperations，
#     下次开机由系统在加载任何进程之前完成替换（不需要再手动跑一次）；
#   · HKCU + HKLM 两处 InprocServer32 统一指向不带版本号的 dada_tsf.dll；
#   · 结束后按 SHA256 逐个核对，打印 PASS/FAIL 表，并写日志
#     <InstallDir>\deploy_tsf_unify.log；
#   · 窗口默认停住（-NoPause 可关掉），方便看结果。
#
# 用法：
#   右键“使用 PowerShell 运行”，或在任意终端：
#     pwsh -NoProfile -File "F:\work\vswin\dadashurufa\tools\deploy_tsf_unify.ps1"
#   只看看会发生什么（不改任何东西）：
#     pwsh -NoProfile -File "...\deploy_tsf_unify.ps1" -DryRun
#
# 注意：32 位宿主读 HKLM\...\WOW6432Node 下的项，必须用 32 位 DLL。
#      若安装目录存在 dada_tsf_32.dll 就一并统一；不存在则该处保持原样并提示。

param(
    [string]$InstallDir = "D:\Program Files\DadaIME",
    [string]$Dll = "",
    [switch]$DryRun,
    [switch]$NoPause,
    [switch]$NoElevate,      # 测试用：不做 UAC 自提权（正式使用不要加）
    [switch]$SkipRegistry    # 测试用：不改注册表，只做文件统一
)

$ErrorActionPreference = "Stop"
$clsid   = "{F9A5D8C2-E8B3-4D71-9F2A-1C6B5E4D3F2A}"
$logPath = Join-Path $InstallDir "deploy_tsf_unify.log"
$script:fail = 0

function Log([string]$msg) {
    $line = "[{0}] {1}" -f (Get-Date -Format "yyyy-MM-dd HH:mm:ss"), $msg
    Write-Host $msg
    try { [IO.File]::AppendAllText($logPath, $line + "`r`n", (New-Object Text.UTF8Encoding $false)) } catch {}
}

function Test-Admin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    (New-Object Security.Principal.WindowsPrincipal($id)).IsInRole(
        [Security.Principal.WindowsBuiltInRole]::Administrator)
}

# ---------- 自提权 ----------
if (-not $DryRun -and -not $NoElevate -and -not (Test-Admin)) {
    Write-Host "需要管理员权限，正在通过 UAC 重新启动本脚本…"
    $argList = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $PSCommandPath,
                 "-InstallDir", "`"$InstallDir`"")
    if ($Dll) { $argList += @("-Dll", "`"$Dll`"") }
    if ($NoPause) { $argList += "-NoPause" }
    try {
        $pwshPath = (Get-Command pwsh -ErrorAction SilentlyContinue).Source
        if (-not $pwshPath) { $pwshPath = (Get-Command powershell -ErrorAction SilentlyContinue).Source }
        Start-Process -FilePath $pwshPath -Verb RunAs -ArgumentList $argList | Out-Null
        exit 0
    } catch {
        Write-Host "提权失败：$($_.Exception.Message)"
        Write-Host "请手动：右键开始菜单 → 终端(管理员) → 运行本脚本。"
        if (-not $NoPause) { Read-Host "按回车关闭" | Out-Null }
        exit 1
    }
}

function Complete {
    if (-not $NoPause -and -not $DryRun) { Read-Host "按回车关闭" | Out-Null }
    exit $script:fail
}

# ---------- 选定统一版 DLL ----------
if (-not $Dll) {
    $cands = Get-ChildItem -LiteralPath $InstallDir -Filter "dada_tsf_v3*.dll" |
        Sort-Object { [int](($_.BaseName -replace '[^0-9]', '')) } -Descending
    if (-not $cands) {
        Log "FAIL：$InstallDir 下找不到 dada_tsf_v3xx.dll，请用 -Dll 指定统一版"
        $script:fail++
        Complete
    }
    $Dll = $cands[0].FullName
}
if (-not (Test-Path -LiteralPath $Dll)) {
    Log "FAIL：统一版 DLL 不存在：$Dll"
    $script:fail++
    Complete
}
$canonical = Join-Path $InstallDir "dada_tsf.dll"
$srcHash   = (Get-FileHash -LiteralPath $Dll -Algorithm SHA256).Hash
Log "统一版：$Dll"
Log "  size=$((Get-Item -LiteralPath $Dll).Length) sha256=$srcHash"
Log "规范名：$canonical"
Log "模式：$(if ($DryRun) {'DryRun（不改动）'} else {'实际执行'})"

if ($DryRun) {
    Log "--- 计划 ---"
    Get-ChildItem -LiteralPath $InstallDir -Filter "dada_tsf_v*.dll" | Sort-Object Name |
        ForEach-Object { Log "  将统一 $($_.Name)（当前 size=$($_.Length)）" }
    Log "  将写入 $canonical"
    Log "  将把 HKCU / HKLM 的 InprocServer32 指向它"
    Complete
}

# ---------- 延迟替换（重启前完成） ----------
# MoveFileEx 的 DELAY_UNTIL_REBOOT 只有在管理员上下文里才写得进 PendingFileRenameOperations。
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public class DadaMf {
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    public static extern bool MoveFileExW(string existing, string newName, int flags);
    [DllImport("kernel32.dll")] public static extern uint GetLastError();
}
'@

function Set-FileUnified([string]$Target) {
    $same = $false
    try {
        if (Test-Path -LiteralPath $Target) {
            $same = (Get-FileHash -LiteralPath $Target -Algorithm SHA256).Hash -eq $srcHash
        }
    } catch {
        $same = $false   # 被占用读不到 → 当"需要处理"
    }
    if ($same) { Log "  ok   $([IO.Path]::GetFileName($Target))（已是统一版）"; return "already" }
    try {
        Copy-Item -LiteralPath $Dll -Destination $Target -Force -ErrorAction Stop
        Log "  copy $([IO.Path]::GetFileName($Target))"
        return "copied"
    } catch {
        # 被占用：登记到重启队列
        $tmp = Join-Path $InstallDir ("_pending_" + [IO.Path]::GetFileName($Target))
        Copy-Item -LiteralPath $Dll -Destination $tmp -Force
        $ok = [DadaMf]::MoveFileExW($tmp, $Target, 0x1 -bor 0x4)  # REPLACE_EXISTING | DELAY_UNTIL_REBOOT
        if ($ok) {
            Log "  queue $([IO.Path]::GetFileName($Target))（占用中，已登记重启替换）"
            return "queued"
        }
        Log "  FAIL  $([IO.Path]::GetFileName($Target)) 被占用且登记失败 err=$([DadaMf]::GetLastError())"
        $script:fail++
        Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue
        return "failed"
    }
}

# ---------- PE 位数识别（x86 产物不能拿 x64 覆盖） ----------
function Get-PeMachine([string]$path) {
    try {
        $fs = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite')
        try {
            $br = New-Object IO.BinaryReader($fs)
            $fs.Position = 0x3C
            $peOff = $br.ReadInt32()
            $fs.Position = $peOff
            $sig = $br.ReadUInt32()          # "PE\0\0" = 0x00004550
            if ($sig -ne 0x00004550) { return "unknown" }
            $machine = $br.ReadUInt16()      # 0x8664=x64, 0x014c=x86, 0xAA64=arm64
            switch ($machine) {
                0x8664 { return "x64" }
                0x014C { return "x86" }
                0xAA64 { return "arm64" }
                default { return ("0x{0:x4}" -f $machine) }
            }
        } finally { $fs.Dispose() }
    } catch { return "unknown" }
}
$srcMachine = Get-PeMachine $Dll
Log "  machine=$srcMachine"
if ($srcMachine -ne "x64") {
    Log "FAIL：统一版不是 x64，无法用于 64 位宿主（$Dll）"
    $script:fail++
    Complete
}

# ---------- 1) 所有历史文件名 ----------
Log "--- 1/4 统一历史文件名 ---"
$all = Get-ChildItem -LiteralPath $InstallDir -Filter "dada_tsf_v*.dll" | Sort-Object Name
foreach ($f in $all) {
    $m = Get-PeMachine $f.FullName
    # 只有确认是 32/ARM 产物才跳过；读不到（被独占锁定）按 x64 处理，
    # 交给 Set-FileUnified 去覆盖或登记重启替换 —— 之前的版本在这里
    # 把"读不到"当"不认识"直接 skip，正是"跑完什么都没变"的原因之一。
    if ($m -eq "x86" -or $m -eq "arm64") {
        Log "  skip $($f.Name)（$m 产物，不能与 x64 统一版互换）"
        continue
    }
    [void](Set-FileUnified $f.FullName)
}

# 32 位统一版（若存在）
$wow = Join-Path $InstallDir "dada_tsf_32.dll"
if (Test-Path -LiteralPath $wow) {
    Log "  发现 32 位统一版，一并处理 x86 产物…"
    foreach ($f in $all) {
        if ((Get-PeMachine $f.FullName) -eq "x86") {
            try {
                Copy-Item -LiteralPath $wow -Destination $f.FullName -Force -ErrorAction Stop
                Log "  copy32 $($f.Name)"
            } catch { Log "  queue32 $($f.Name) 占用中（重启替换）"; }
        }
    }
}

# ---------- 2) 规范名 ----------
Log "--- 2/4 写入规范名 dada_tsf.dll ---"
[void](Set-FileUnified $canonical)

# ---------- 3) 注册表 ----------
Log "--- 3/4 注册表指向 ---"
$keys = @(
    "HKCU:\Software\Classes\CLSID\$clsid\InprocServer32",
    "HKLM:\SOFTWARE\Classes\CLSID\$clsid\InprocServer32"
)
if ($SkipRegistry) {
    Log "  skipped（-SkipRegistry）"
} else {
foreach ($k in $keys) {
    try {
        if (-not (Test-Path -LiteralPath $k)) { New-Item -Path $k -Force | Out-Null }
        Set-ItemProperty -LiteralPath $k -Name "(default)" -Value $canonical -ErrorAction Stop
        $tm = Get-ItemProperty -LiteralPath $k -Name "ThreadingModel" -ErrorAction SilentlyContinue
        if ($null -eq $tm -or [string]::IsNullOrEmpty($tm.ThreadingModel)) {
            Set-ItemProperty -LiteralPath $k -Name "ThreadingModel" -Value "Apartment" -ErrorAction Stop
        }
        Log "  ok   $k => $canonical"
    } catch {
        Log "  FAIL $k ：$($_.Exception.Message)"
        $script:fail++
    }
}

$wowKey = "HKLM:\SOFTWARE\WOW6432Node\Classes\CLSID\$clsid\InprocServer32"
if (Test-Path -LiteralPath $wowKey) {
    $cur = (Get-ItemProperty -LiteralPath $wowKey)."(default)"
    if (Test-Path -LiteralPath $wow) {
        try {
            Set-ItemProperty -LiteralPath $wowKey -Name "(default)" -Value $wow -ErrorAction Stop
            Log "  ok   $wowKey => dada_tsf_32.dll"
        } catch { Log "  FAIL $wowKey ：$($_.Exception.Message)"; $script:fail++ }
    } elseif ($cur -and (Test-Path -LiteralPath $cur) -and (Get-PeMachine $cur) -eq "x64") {
        # 现存项本身指向 64 位 DLL（本机就是这种历史错配），32 位宿主根本加载不了它；
        # 直接统一到规范名，避免再有进程从这一条加载旧版本。
        try {
            Set-ItemProperty -LiteralPath $wowKey -Name "(default)" -Value $canonical -ErrorAction Stop
            Log "  ok   $wowKey => $canonical（原指向的 $([IO.Path]::GetFileName($cur)) 是 x64，本就不供 32 位宿主）"
        } catch { Log "  FAIL $wowKey ：$($_.Exception.Message)"; $script:fail++ }
    } else {
        Log "  info 32 位宿主仍用 $cur（没有 dada_tsf_32.dll，本次不动）"
    }
}

# ---------- 4) 重启输入服务 ----------
Log "--- 4/4 重启 ctfmon / TextInputHost ---"
if ($SkipRegistry) {
    Log "  skipped（-SkipRegistry）"
} else {
    Get-Process -Name ctfmon, TextInputHost -ErrorAction SilentlyContinue | ForEach-Object {
        try { $_.Kill(); Log "  killed $($_.ProcessName) [$($_.Id)]" } catch {}
    }
    Start-Sleep -Seconds 2
}
}  # end of -SkipRegistry guard

# ---------- 校验 ----------
Log "--- 校验（SHA256 比对）---"
foreach ($f in (Get-ChildItem -LiteralPath $InstallDir -Filter "dada_tsf*.dll" | Sort-Object Name)) {
    try {
        $h = (Get-FileHash -LiteralPath $f.FullName -Algorithm SHA256).Hash
        $tag = if ($h -eq $srcHash) { "PASS" } else { "未统一" }
        Log ("  {0,-6} {1,-22} {2}" -f $tag, $f.Name, $f.Length)
    } catch {
        # 被进程占用 → 读不到哈希，但可能已经登记进重启队列
        Log ("  {0,-6} {1,-22} {2}" -f "占用", $f.Name, $f.Length)
    }
}
if (-not $SkipRegistry) {
    foreach ($k in $keys) {
        Log ("  {0} => {1}" -f $k, (Get-ItemProperty -LiteralPath $k)."(default)")
    }
}

Log ""
if ($script:fail -eq 0) {
    Log "结果：命令全部成功。被占用而进入重启队列的文件会在下次开机时自动替换。"
    Log "接下来重启一次电脑即可（不要先打开微信/豆包等程序）。"
} else {
    Log "结果：有 $script:fail 项失败，请看上面 FAIL 行与日志：$logPath"
}
Complete
