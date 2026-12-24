# 多端同步构建：Windows 三件套 + 安卓 .so/APK + Linux dada-ibus
#
# 为什么要有这个脚本：v326/v327/v328 的修复都落在**共享 core**
# （`src/decoder/engine.rs`、`src/decoder/session.rs`、`src/tsf_proto.rs`），
# 一次改完必须三端一起重出产物，否则就会出现「PC 好了、安卓还是老行为」。
#
# 用法：
#   powershell -File tools\build_all_ends.ps1                # 全部（含 APK）
#   powershell -File tools\build_all_ends.ps1 -SkipApk       # 只出 .so（快）
#   powershell -File tools\build_all_ends.ps1 -Only win      # 只部署 Windows
#
# 已知坑（都在这台机器上踩过）：
#   · 安卓 .so 必须走 ime-android\build_android.ps1（它设了 NDK 的 CC/AR 和
#     16KB page 对齐；直接 cargo build --target 会失败或生成 4KB 对齐的库）；
#   · Gradle 打包吃内存，LM Studio（llama-server 5GB+）/ 游戏开着时 daemon 会被
#     OOM 杀掉，报的是「daemon disappeared unexpectedly」而不是 OutOfMemory ——
#     脚本会先把 jvmargs 临时降到 1024m，跑完还原；
#   · Linux 端在 WSL 里编（Windows 上没有 gnu 目标），并发高会 OOM，固定 -j 2。

param(
    [ValidateSet("all", "win", "android", "linux")]
    [string]$Only = "all",
    [switch]$SkipApk
)

$ErrorActionPreference = "Stop"
$repo = "F:\work\vswin\dadashurufa"
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"

function Build-Windows {
    Write-Host "=== [1/3] Windows 三件套 ==="
    & "$repo\tools\deploy_tsf.ps1"
}

function Build-Android {
    Write-Host "=== [2/3] 安卓 arm64 .so ==="
    & "$repo\ime-android\build_android.ps1"

    if ($SkipApk) {
        Write-Host "跳过 APK（-SkipApk）"
        return
    }
    Write-Host "=== 安卓 APK ==="
    $props = "$repo\yuyanime\gradle.properties"
    $bak = "$env:TEMP\gradle.properties.bak"
    Copy-Item $props $bak -Force
    try {
        $c = [IO.File]::ReadAllText($props, [Text.Encoding]::UTF8)
        $c = $c -replace 'org\.gradle\.jvmargs=.*', 'org.gradle.jvmargs=-Xmx1024m -XX:MaxMetaspaceSize=384m -Dfile.encoding=UTF-8'
        $c = $c.TrimEnd() + "`norg.gradle.workers.max=1`nkotlin.compiler.execution.strategy=in-process`n"
        [IO.File]::WriteAllText($props, $c, (New-Object Text.UTF8Encoding $false))

        Push-Location "$repo\yuyanime"
        $env:GRADLE_USER_HOME = "$repo\gradle_home"
        & ".\gradlew.bat" assembleRelease --offline --no-daemon
        Pop-Location
    } finally {
        Copy-Item $bak $props -Force
        Write-Host "gradle.properties 已还原"
    }
    Get-ChildItem "$repo\yuyanime\app\build\outputs\apk\release" -Filter *.apk |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1 Name, Length, LastWriteTime
}

function Build-Linux {
    Write-Host "=== [3/3] Linux dada-ibus + dada-panel + dada-keyviz（WSL）==="
    wsl -d Ubuntu-24.04 -- bash -lc "cd /mnt/f/work/vswin/dadashurufa && CARGO_TARGET_DIR=/mnt/f/work/vswin/dadashurufa/target-linux cargo build --release -p ime-linux -j 2 2>&1 | tail -3"
    foreach ($name in @("dada-ibus", "dada-panel", "dada-keyviz")) {
        $bin = "$repo\target-linux\release\$name"
        if (Test-Path -LiteralPath $bin) {
            Get-Item -LiteralPath $bin | Select-Object Name, Length, LastWriteTime
        } else {
            Write-Warning "没有找到 $bin"
        }
    }
    # 按键显示两端的键帽宽度规则必须一致：顺手跑一遍 Linux 版自测（不需要 X 会话）。
    # WSL 里没有 CJK 字体，借用 Windows 的 msyh.ttc 才能量出真实字宽。
    $kv = "$repo\target-linux\release\dada-keyviz"
    if (Test-Path -LiteralPath $kv) {
        Write-Host "=== dada-keyviz --selftest（键帽宽度是否容得下长组合）==="
        wsl -d Ubuntu-24.04 -- bash -lc "cd /mnt/f/work/vswin/dadashurufa && DADA_KEYVIZ_FONT=/mnt/c/Windows/Fonts/msyh.ttc ./target-linux/release/dada-keyviz --selftest"
    }
}

switch ($Only) {
    "win"     { Build-Windows }
    "android" { Build-Android }
    "linux"   { Build-Linux }
    default   {
        Build-Windows
        Build-Android
        Build-Linux
    }
}

Write-Host "=== 完成。验证一律用协议探针，不需要真机：python tools\probe_engine.py mssha duoge jix obsi ==="
