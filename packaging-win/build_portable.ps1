# 哒哒输入法 Windows 免安装便携版打包脚本
# 输出： publish/dadashurufa-win-<版本号>-<时间戳>-portable/ 与同名 .zip
# 说明：不含管理员安装步骤；不写 HKLM、不写开机自启 Run 项。
#       双击「启用哒哒输入法.cmd」只写当前用户 HKCU（CLSID/TIP/User Profile/Assemblies）并启动引擎，
#       所有程序、词库、模型都留在便携目录内；卸载请运行「卸载哒哒输入法.cmd」。
param(
    [string]$SourceDir = 'D:\Program Files\DadaIME',
    [string]$DllPath = 'F:\work\vswin\dadashurufa\target\release\dada_tsf.dll',
    [string]$OutRoot = 'F:\work\vswin\dadashurufa\publish'
)
$ErrorActionPreference = 'Stop'
$cs = '{F9A5D8C2-E8B3-4D71-9F2A-1C6B5E4D3F2A}'
$pg = '{B7C3E4F1-92D8-4A6B-85E2-7F1A3C5D9E6B}'

$tsfSrc = 'F:\work\vswin\dadashurufa\dada-tsf\src\tsf.rs'
$m = [regex]::Match((Get-Content $tsfSrc -Raw -Encoding UTF8), 'DLL_VERSION[^\r\n]*concat!\("v(\d+)')
if (-not $m.Success) { throw '无法从 tsf.rs 读取版本号' }
$ver = 'v' + $m.Groups[1].Value
$stamp = Get-Date -Format 'yyyyMMddHHmm'
$name = "dadashurufa-win-${ver}-${stamp}-portable"
$out = Join-Path $OutRoot $name
if (Test-Path $out) { Remove-Item $out -Recurse -Force }
New-Item -ItemType Directory -Path $out -Force | Out-Null
New-Item -ItemType Directory -Path (Join-Path $out 'data\decoder') -Force | Out-Null
New-Item -ItemType Directory -Path (Join-Path $out 'models') -Force | Out-Null

# 1) 程序与运行库
$dllName = "dada_tsf_${ver}.dll"
Copy-Item $DllPath (Join-Path $out $dllName) -Force
foreach ($f in 'dada_engine.exe','dada_ui.exe','dada_sync.exe','dada_keyviz.exe','ime_settings.exe',
               'vcruntime140.dll','vcruntime140_1.dll','LICENSE.txt','THIRD_PARTY.txt',
               'dada_zh.ico','dada_zh_dark.ico','dada_zh_light.ico','dada_en.ico','dada_en_dark.ico','dada_en_light.ico','dada_ime.ico') {
    $src = Join-Path $SourceDir $f
    if (Test-Path $src) { Copy-Item $src (Join-Path $out $f) -Force }
}

# 2) 静态词库 / 模型 / 音效（不带个人 user_dict、日志、主题、备份）
Copy-Item (Join-Path $SourceDir 'data\decoder\*') (Join-Path $out 'data\decoder') -Force -Exclude '*.bak*'
Set-Content -Path (Join-Path $out 'data\decoder\custom_phrases.dict.yaml') -Encoding UTF8 -Value @(
    '# 自定义短语：编码 -> 短语（每行一条，Tab 分隔）'
)
foreach ($f in 'manifest.txt','install_version.txt','key_tick.wav','weasel.yaml') {
    $src = Join-Path $SourceDir "data\$f"
    if (Test-Path $src) { Copy-Item $src (Join-Path $out "data\$f") -Force }
}
Copy-Item (Join-Path $SourceDir 'models\*') (Join-Path $out 'models') -Recurse -Force

# 3) TIP 分类/语言档案模板：从本机 HKLM 导出转成 HKCU（无需管理员）
$tmpReg = Join-Path $env:TEMP "dada_tip_$stamp.reg"
& reg.exe export "HKLM\SOFTWARE\Microsoft\CTF\TIP\$cs" $tmpReg /y | Out-Null
if (Test-Path $tmpReg) {
    $regText = Get-Content $tmpReg -Raw -Encoding Unicode
    $regText = $regText -replace 'HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\CTF\\TIP\\', 'HKEY_CURRENT_USER\Software\Microsoft\CTF\TIP\'
    Set-Content -Path (Join-Path $out 'portable_tip.reg') -Value $regText -Encoding Unicode
    Remove-Item $tmpReg -Force
}

# 4) 启用脚本（当前用户注册 + 通知 TSF + 启动引擎；绝不写 HKLM/Run）
$enableCmd = @"
@echo off
chcp 65001 >nul
setlocal EnableExtensions
set "DIR=%~dp0"
set "CS=$cs"
set "PG=$pg"
set "DLL=%DIR%$dllName"
if not exist "%DLL%" ( echo 找不到 $dllName，请先把压缩包完整解压后再运行。 & pause & exit /b 1 )
reg add "HKCU\Software\Classes\CLSID\%CS%" /ve /d "哒哒输入法" /f >nul
reg add "HKCU\Software\Classes\CLSID\%CS%\InprocServer32" /ve /d "%DLL%" /f >nul
reg add "HKCU\Software\Classes\CLSID\%CS%\InprocServer32" /v ThreadingModel /d "Apartment" /f >nul
if exist "%DIR%portable_tip.reg" reg import "%DIR%portable_tip.reg" >nul
reg add "HKCU\Software\Microsoft\CTF\TIP\%CS%\LanguageProfile\0x00000804\%PG%" /v Description /d "Dada IME" /f >nul
reg add "HKCU\Software\Microsoft\CTF\TIP\%CS%\LanguageProfile\0x00000804\%PG%" /v IconFile /d "%DIR%dada_ime.ico" /f >nul
reg add "HKCU\Software\Microsoft\CTF\TIP\%CS%\LanguageProfile\0x00000804\%PG%" /v IconIndex /t REG_DWORD /d 0 /f >nul
reg add "HKCU\Software\Microsoft\CTF\TIP\%CS%\LanguageProfile\0x00000804\%PG%" /v Enable /t REG_DWORD /d 1 /f >nul
reg add "HKCU\Software\Microsoft\CTF\Assemblies\0x00000804\%CS%" /ve /d "%PG%" /f >nul
reg add "HKCU\Software\Microsoft\CTF\Assemblies\0x00000804\%CS%" /v Profile /d "%PG%" /f >nul
reg add "HKCU\Software\Microsoft\CTF\Assemblies\0x00000804\%CS%" /v KeyboardLayout /t REG_DWORD /d 134481924 /f >nul
reg add "HKCU\Software\Microsoft\CTF\Assemblies\0x00000804\{34745C63-B2F0-4784-8B67-5E12C8701A31}" /v Profile /d "%PG%" /f >nul
reg add "HKCU\Control Panel\International\User Profile\zh-Hans-CN" /v "0804:%CS%%PG%" /t REG_DWORD /d 1 /f >nul
reg add "HKCU\Software\Dadashurufa\DadaIME" /v WeaselRoot /d "%DIR%." /f >nul
reg add "HKCU\Software\Dadashurufa\DadaIME" /v ServerExecutable /d "dada_engine.exe" /f >nul
powershell -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -Command "Add-Type -Namespace DadaPortable -Name Native -MemberDefinition '[DllImport(\"input.dll\", CharSet=CharSet.Unicode)] public static extern int InstallLayoutOrTip(string psz, uint flags);'; [void][DadaPortable.Native]::InstallLayoutOrTip('0804:%CS%%PG%',0)" >nul 2>nul
start "" /D "%DIR%." "%DIR%dada_engine.exe"
echo 哒哒输入法 $ver 便携版已为当前用户启用，引擎已启动。
echo 若任务栏未立即出现，请按 Win+Space 切换，或注销/重开资源管理器后再试。
timeout /t 4 >nul
"@
Set-Content -Path (Join-Path $out '启用哒哒输入法.cmd') -Value $enableCmd -Encoding UTF8

# 5) 卸载脚本（只清 HKCU 当前用户注册）
$disableCmd = @"
@echo off
chcp 65001 >nul
setlocal
set "CS=$cs"
set "PG=$pg"
reg delete "HKCU\Software\Classes\CLSID\%CS%" /f >nul 2>nul
reg delete "HKCU\Software\Microsoft\CTF\TIP\%CS%" /f >nul 2>nul
reg delete "HKCU\Control Panel\International\User Profile\zh-Hans-CN" /v "0804:%CS%%PG%" /f >nul 2>nul
reg delete "HKCU\Software\Microsoft\CTF\Assemblies\0x00000804\%CS%" /f >nul 2>nul
reg delete "HKCU\Software\Microsoft\CTF\Assemblies\0x00000804\{34745C63-B2F0-4784-8B67-5E12C8701A31}" /v Profile /f >nul 2>nul
echo 已移除哒哒输入法 $ver 便携版的当前用户注册；可关闭输入法后删除整个文件夹。
timeout /t 4 >nul
"@
Set-Content -Path (Join-Path $out '卸载哒哒输入法.cmd') -Value $disableCmd -Encoding UTF8

# 6) 说明
$readme = @"
哒哒输入法 Windows 便携版（$ver）
====================================
1. 将整个压缩包解压到任意有写权限的文件夹（不要直接在压缩包里双击）。
2. 双击「启用哒哒输入法.cmd」：只写入当前用户 HKCU，无需管理员权限/安装 exe。
   - 不写 HKLM，不写开机自启项（Run），不影响系统开机。
   - 输入法注册后，重启电脑第一次打字时 TSF DLL 会自动从本目录拉起 dada_engine.exe，
     无需为了使用输入法而手动启动；也可以再次双击启用脚本。
3. 若列表里没出现：按 Win+Space 切换，或注销/重启一次后再试。
4. 不再使用：先切回系统其它输入法，运行「卸载哒哒输入法.cmd」，再删除本文件夹。
注意：如果电脑之前装过旧版哒哒输入法（存在计划任务 DadaIME Engine），TSF 可能仍会连接旧目录引擎；
      公司电脑建议全新使用便携版；如装过旧版，需先卸载旧版或联系管理员清理计划任务。
"@
Set-Content -Path (Join-Path $out '使用说明.txt') -Value $readme -Encoding UTF8

# 7) 压缩
$zip = Join-Path $OutRoot "$name.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path $out -DestinationPath $zip -CompressionLevel Optimal
Write-Output "PORTABLE_DIR=$out"
Write-Output "PORTABLE_ZIP=$zip"
Write-Output "PORTABLE_SIZE=$((Get-Item $zip).Length)"