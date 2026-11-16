# Build ime-android .so for aarch64-linux-android with correct NDK toolchain env
$ndk = "D:/Users/<user>/AppData/Local/Android/Sdk/ndk/26.1.10909125/toolchains/llvm/prebuilt/windows-x86_64/bin"
$env:CC_aarch64_linux_android = "$ndk/aarch64-linux-android24-clang.cmd"
$env:CXX_aarch64_linux_android = "$ndk/aarch64-linux-android24-clang++.cmd"
$env:AR_aarch64_linux_android = "$ndk/llvm-ar.exe"
$env:CC = "$ndk/aarch64-linux-android24-clang.cmd"
$env:CXX = "$ndk/aarch64-linux-android24-clang++.cmd"
$env:AR = "$ndk/llvm-ar.exe"
# ring prefers these
$env:CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = "$ndk/aarch64-linux-android24-clang.cmd"

Set-Location "F:\work\vswin\dadashurufa\ime-android"
cargo build --release --target aarch64-linux-android 2>&1
$exitCode = $LASTEXITCODE
Write-Host "=== Build exit code: $exitCode ==="
# NOTE: ime-android is a workspace member of F:\work\vswin\dadashurufa,
# so cargo writes the real artifact to the WORKSPACE ROOT target dir,
# not the stale standalone target dir under ime-android.
$so = "F:\work\vswin\dadashurufa\target\aarch64-linux-android\release\libime_android.so"
if (($exitCode -eq 0) -and (Test-Path $so)) {
    Write-Host "=== .so built: $((Get-Item $so).Length) bytes ==="
    # 【踩过】工程里有**两份** jniLibs，打包合并时以 app 模块那份为准：
    #   yuyanime\yuyansdk\src\main\jniLibs\arm64-v8a\   （库模块）
    #   yuyanime\app\src\main\jniLibs\arm64-v8a\        （app 模块，优先级更高）
    # 只更新第一份时，APK 里装的仍是 app 目录里那份旧库 —— 表现是「版本号新、行为旧」，
    # 和 Windows 那次"只换 DLL 不换 engine"是同一类坑。两份必须一起写。
    $targets = @(
        "F:\work\vswin\dadashurufa\yuyanime\yuyansdk\src\main\jniLibs\arm64-v8a\libime_android.so",
        "F:\work\vswin\dadashurufa\yuyanime\app\src\main\jniLibs\arm64-v8a\libime_android.so"
    )
    foreach ($dst in $targets) {
        $dir = Split-Path -Parent $dst
        if (-not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
        Copy-Item $so $dst -Force
        Write-Host "=== copied: $dst ($((Get-Item $dst).Length) bytes) ==="
    }
} else {
    Write-Host "=== .so NOT FOUND at $so ==="
}
