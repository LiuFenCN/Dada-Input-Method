@echo off
cd /d F:\work\vswin\dadashurufa\yuyanime
REM 不加-D参数避免PowerShell解析问题，之前yuyansdk:assembleDebug成功过
call gradlew.bat :app:assembleDebug --console=plain
set EC=%ERRORLEVEL%
echo APP_BUILD_V11_EXIT=%EC%
exit /b %EC%
