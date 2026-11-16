@echo off
setlocal
rem 双击即可：自动找 PowerShell（优先 pwsh 7），用 Bypass 执行策略跑脚本；
rem 脚本自身会请求管理员权限（UAC）。
set "SCRIPT=%~dp0deploy_tsf_unify.ps1"
set "PS="

if exist "%ProgramFiles%\PowerShell\7\pwsh.exe" set "PS=%ProgramFiles%\PowerShell\7\pwsh.exe"
if not defined PS if exist "%ProgramFiles%\PowerShell\7-preview\pwsh.exe" set "PS=%ProgramFiles%\PowerShell\7-preview\pwsh.exe"
if not defined PS if exist "%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" set "PS=%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"
if not defined PS for %%X in (pwsh.exe powershell.exe) do if not defined PS set "PS=%%~$PATH:X"

if not defined PS (
    echo 找不到 PowerShell。请打开“以管理员身份运行的终端”，手动执行：
    echo   powershell -NoProfile -ExecutionPolicy Bypass -File "%SCRIPT%"
    pause
    exit /b 1
)

"%PS%" -NoProfile -ExecutionPolicy Bypass -File "%SCRIPT%" %*
if errorlevel 1 (
    echo.
    echo 脚本返回错误，请看上面的 FAIL 行与 deploy_tsf_unify.log
    pause
)
