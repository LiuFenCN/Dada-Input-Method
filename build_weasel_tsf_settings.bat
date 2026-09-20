@echo off
setlocal
call "D:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvarsall.bat" x64
if errorlevel 1 goto error
set WEASEL_ROOT=f:\work\vswin\dadashurufa\weasel
cd /d %WEASEL_ROOT%
call env.bat
msbuild.exe weasel.sln /t:WeaselTSF /p:Configuration=Release /p:Platform=x64 /fl2
if errorlevel 1 goto error
msbuild.exe weasel.sln /t:DadaSettings /p:Configuration=Release /p:Platform=x64 /fl2
if errorlevel 1 goto error
echo === BUILD DONE ===
dir /b output\weaselx64.dll output\ime_settings.exe
exit /b 0
:error
echo === BUILD ERROR ===
exit /b 1
