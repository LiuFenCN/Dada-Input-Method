@echo off
setlocal

call "D:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvarsall.bat" x64
if errorlevel 1 goto error

set WEASEL_ROOT=f:\work\vswin\dadashurufa\weasel
cd /d %WEASEL_ROOT%

rem Load env.bat for BOOST_ROOT and PLATFORM_TOOLSET
call env.bat

rem Version info
set VERSION_MAJOR=0
set VERSION_MINOR=17
set VERSION_PATCH=4
set WEASEL_VERSION=%VERSION_MAJOR%.%VERSION_MINOR%.%VERSION_PATCH%
set WEASEL_BUILD=0
set PRODUCT_VERSION=%WEASEL_VERSION%.%WEASEL_BUILD%
set FILE_VERSION=%WEASEL_VERSION%.%WEASEL_BUILD%

echo === generating weasel.props ===
set WEASEL_PROJECT_PROPERTIES=BOOST_ROOT PLATFORM_TOOLSET VERSION_MAJOR VERSION_MINOR VERSION_PATCH PRODUCT_VERSION FILE_VERSION
cscript.exe render.js weasel.props %WEASEL_PROJECT_PROPERTIES%
if errorlevel 1 goto error

echo === building weasel.sln x64 Release ===
msbuild.exe weasel.sln /t:Build /p:Configuration=Release /p:Platform=x64 /fl2
if errorlevel 1 goto error

echo === weasel x64 build done ===
dir /b output\WeaselServer.exe
dir /b output\weasel.ime
exit /b 0

:error
echo ERROR building weasel x64
exit /b 1
