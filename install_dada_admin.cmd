@echo off
setlocal
rem ============================================================
rem  DadaIME - install / update system deployment (needs admin)
rem  Copies freshly built binaries from weasel\output into
rem  C:\Program Files\DadaIME and re-registers the TSF frontend.
rem  Just double-click: it self-elevates via UAC.
rem ============================================================

net session >nul 2>&1
if errorlevel 1 (
  echo Requesting administrator privileges ...
  powershell -NoProfile -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
  exit /b
)

set "SRC=F:\work\vswin\dadashurufa\weasel\output"
set "DST=C:\Program Files\DadaIME"

echo ============================================================
echo   SRC = %SRC%
echo   DST = %DST%
echo ============================================================
echo.

if not exist "%SRC%\WeaselServer.exe" (
  echo [ERROR] Build output not found: %SRC%\WeaselServer.exe
  pause & exit /b 1
)

echo [1/6] Stopping WeaselServer ...
taskkill /F /IM WeaselServer.exe >nul 2>&1
timeout /t 2 /nobreak >nul

if not exist "%DST%" mkdir "%DST%"

echo [2/6] Copying binaries ...
for %%F in (WeaselServer.exe weasel.dll weaselx64.dll ime_core.dll WeaselDeployer.exe WeaselSetup.exe DadaHelper.dll start_service.bat) do (
  if exist "%SRC%\%%F" (
    copy /Y "%SRC%\%%F" "%DST%\%%F" >nul && echo     ok    %%F || echo     FAIL  %%F
  )
)
if exist "%SRC%\Win32\WinSparkle.dll" copy /Y "%SRC%\Win32\WinSparkle.dll" "%DST%\WinSparkle.dll" >nul

echo [3/6] Ensuring start_service.bat exists (TSF uses it to auto-launch backend) ...
if not exist "%DST%\start_service.bat" (
  > "%DST%\start_service.bat" echo @echo off
  >>"%DST%\start_service.bat" echo cd /d "%%~dp0"
  >>"%DST%\start_service.bat" echo start "" "%%~dp0WeaselServer.exe"
)
echo     ok

echo [4/6] Copying data (decoder dicts + dada_*.schema.yaml) ...
robocopy "%SRC%\data" "%DST%\data" /E /NFL /NDL /NJH /NJS /NP >nul
echo     ok

echo [5/6] Registering TSF frontend + registry ...
regsvr32 /s "%DST%\weaselx64.dll"
rem WeaselTSF reads Software\Dadashurufa\DadaIME first, then Software\Rime\Weasel.
reg add "HKLM\Software\Dadashurufa\DadaIME" /v WeaselRoot /t REG_SZ /d "%DST%" /f >nul
reg add "HKLM\Software\Dadashurufa\DadaIME" /v ServerExecutable /t REG_SZ /d "WeaselServer.exe" /f >nul
reg add "HKLM\Software\Rime\Weasel" /v WeaselRoot /t REG_SZ /d "%DST%" /f >nul
reg add "HKLM\Software\Rime\Weasel" /v ServerExecutable /t REG_SZ /d "WeaselServer.exe" /f >nul
echo     ok

echo [6/6] Starting WeaselServer ...
start "" /D "%DST%" "%DST%\WeaselServer.exe"
timeout /t 3 /nobreak >nul
tasklist /FI "IMAGENAME eq WeaselServer.exe" | find /I "WeaselServer.exe" >nul && (echo     running) || (echo     [WARN] not running)

echo.
echo ============================================================
echo   Done. Press Win+Space and pick "DadaIME" to start typing.
echo     full pinyin : nihao            -^> 你好
echo     double pinyin/wubi/english : Ctrl+` cycles the schema
echo     T9 (digits) : 64426            -^> 你好
echo     strokes     : 12  (1=h 2=s 3=p 4=n 5=z) -^> 十
echo ============================================================
pause
