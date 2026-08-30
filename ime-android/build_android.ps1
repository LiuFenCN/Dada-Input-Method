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
    $dst = "F:\work\vswin\dadashurufa\yuyanime\yuyansdk\src\main\jniLibs\arm64-v8a\libime_android.so"
    Copy-Item $so $dst -Force
    Write-Host "=== copied to jniLibs: $((Get-Item $dst).Length) bytes ==="
} else {
    Write-Host "=== .so NOT FOUND at $so ==="
}
