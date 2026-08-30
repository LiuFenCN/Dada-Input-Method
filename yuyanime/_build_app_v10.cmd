@echo off
cd /d F:\work\vswin\dadashurufa\yuyanime
call gradlew.bat --no-daemon -D"kotlin.compiler.execution.strategy=in-process" :app:assembleDebug --console=plain
set EC=%ERRORLEVEL%
echo APP_BUILD_V10_EXIT=%EC%
exit /b %EC%
