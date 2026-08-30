@echo off
setlocal
cd /d %~dp0

REM =====================================================================
REM  dadashurufa Windows 端构建脚本（阶段二 B1 + B4 部署）
REM  1) 用 cargo 编译 ime-win crate，产出 ime_core.dll（cdylib）
REM  2) 把 ime_core.dll 与 5 个解码词库拷到 WeaselServer 输出目录，
REM     使其运行时能在 <dll 目录>/data/decoder 找到词库（见 DadaWithWeasel::ResolveDictDir）
REM
REM  注意：本脚本只负责 Rust 侧与词库部署；C++ 侧（DadaWithWeasel.vcxproj、
REM  WeaselServer 去 Rime）请在 Weasel 的 MSVC 工具链里用 Visual Studio 打开
REM  weasel/weasel.sln 编译（cargo 的 MSVC 目标需本机已装 VS + 对应工具集）。
REM =====================================================================

REM --- 定位 cargo：优先用 PATH 里的，否则回退到已知 managed 安装 ---
set CARGO=cargo
where cargo >nul 2>nul || set "CARGO=D:\Users\<user>\.cargo\bin\cargo.exe"

echo [1/3] 编译 ime-win (ime_core.dll) ...
%CARGO% build -p ime-win --release
if errorlevel 1 (
  echo [build] cargo build FAILED
  pause
  exit /b 1
)

REM --- 定位产物（兼容 workspace 根 target / crate 内 target / 显式 --target 三种输出路径）---
set "DLL="
if exist "target\release\ime_core.dll" ^
  set "DLL=target\release\ime_core.dll"
if not defined DLL if exist "ime-win\target\release\ime_core.dll" ^
  set "DLL=ime-win\target\release\ime_core.dll"
if not defined DLL if exist "target\x86_64-pc-windows-msvc\release\ime_core.dll" ^
  set "DLL=target\x86_64-pc-windows-msvc\release\ime_core.dll"
if not defined DLL (
  echo [build] 编译成功但未找到 ime_core.dll
  pause
  exit /b 1
)

REM --- 部署到 x64 (output) 与 Win32 (output\Win32) 两个输出目录 ---
set "SRC=yuyanime\yuyansdk\src\main\assets\decoder"
for %%D in (weasel\output weasel\output\Win32) do (
  if not exist "%%D" mkdir "%%D"
  copy /Y "%DLL%" "%%D\ime_core.dll"
  if not exist "%%D\data\decoder" mkdir "%%D\data\decoder"
  for %%f in (8105 base stroke en en_ext wubi86 idiom place name net poem tech) do (
    copy /Y "%SRC%\%%f.dict.yaml" "%%D\data\decoder\%%f.dict.yaml"
  )
)

echo [done] ime_core.dll + 12 个解码词库已部署到 weasel\output( 含 Win32 子目录)。
endlocal
