Unicode true
!include "MUI2.nsh"
!include "x64.nsh"
!include "WinMessages.nsh"
!include "LogicLib.nsh"

; ===================== 哒哒输入法 Windows 安装包（纯 Rust 架构） =====================
; 组件（全部来自本仓 cargo 构建，见 build_setup.sh）：
;   dada_tsf.dll     TSF 前端（每进程常驻，DllCanUnloadNow 恒 S_FALSE → 文件被锁）
;   dada_engine.exe  解码后端（127.0.0.1:5557，由 TSF 按需拉起）
;   ime_settings.exe 设置界面
;   data/decoder/    词库（dictgen 产物）；data/key_tick.wav 按键音
;   assets/*.ico     语言栏/托盘图标（DLL 与 exe 按自身所在目录解析，装哪都行）
;
; 版本化前端：TSF DLL 被所有进程加载且拒绝卸载，升级时不能覆盖文件名。
;   全新安装   → dada_tsf.dll
;   升级       → dada_tsf_v${BUILD_STAMP}.dll + regsvr32 重指向（老进程用旧版无感）
;   （与 deploy_tsf.py 的免重启部署同一机制）
;
; 注册要点（历史实测教训，别删）：
;   1) regsvr32 只写 HKLM\...\Classes；dev 期的 HKCU\Classes\CLSID\{CLSID} 会把它
;      遮住（HKCR 合并时 HKCU 优先）→ 装完必须删 HKCU 侧残留。
;   2) InstallLayoutOrTip 只把 TIP 加进"已启用输入法"且默认=已禁用 → 必须再写
;      User Profile\zh-Hans-CN 的 0804:{CLSID}{GUID}=1（注意 CLSID 与 GUID 之间无冒号）。
;   3) 提权安装时 HKCU 指向管理员 hive → Enable/Assemblies 必须遍历 HKEY_USERS。
!define DADA_CLSID "{F9A5D8C2-E8B3-4D71-9F2A-1C6B5E4D3F2A}"
!define DADA_PROFILE "{B7C3E4F1-92D8-4A6B-85E2-7F1A3C5D9E6B}"
!define DADA_LANGID "0x00000804"

!define /date BUILD_STAMP_STANDBY "0"
!ifndef BUILD_STAMP
  !define BUILD_STAMP ${BUILD_STAMP_STANDBY}
!endif

!define MUI_ABORTWARNING
!define MUI_ICON "${SRCDIR}\dada_ime.ico"
!define MUI_UNICON "${SRCDIR}\dada_ime.ico"

Name "哒哒输入法 (Dada Input Method)"
OutFile "${OUTFILE}"
InstallDir "$PROGRAMFILES64\DadaIME"
RequestExecutionLevel admin
SetCompressor /SOLID lzma

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TEXT "安装完成。$\n$\n按 Win+空格 选择「哒哒输入法」；全拼 nihao → 你好，Ctrl+` 切换 全拼/双拼/英文。$\n正在运行的程序在重新聚焦后加载新版本，无需重启系统。"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_LANGUAGE "SimpChinese"

; ---- 杀后端进程（前端 DLL 不杀不反注册：版本化共存，老进程继续用旧版）----
Function StopBackends
  ExecWait 'taskkill /F /IM dada_engine.exe'
  ; 【v386】单例 UI 进程（Ctrl+Alt+H 热键 + 手写窗）：引擎停掉后它不再被看护重拉
  ExecWait 'taskkill /F /IM dada_ui.exe'
  ExecWait 'taskkill /F /IM ime_settings.exe'
  ExecWait 'taskkill /F /IM dada_keyviz.exe'
  ExecWait 'taskkill /F /IM dada_sync.exe'
FunctionEnd

; ---- 遍历真实用户 hive 写 TIP Enable / Assemblies ----
!macro PerUserHiveEnable
  StrCpy $R1 0
  hive_loop:
    EnumRegKey $R2 HKEY_USERS "" $R1
    StrCmp $R2 "" hive_done
    WriteRegDWORD HKEY_USERS "$R2\Software\Microsoft\CTF\TIP\${DADA_CLSID}\LanguageProfile\${DADA_LANGID}\${DADA_PROFILE}" "Enable" 1
    WriteRegStr HKEY_USERS "$R2\Software\Microsoft\CTF\TIP\${DADA_CLSID}\LanguageProfile\${DADA_LANGID}\${DADA_PROFILE}" "IconFile" "$INSTDIR\dada_tsf.dll"
    WriteRegDWORD HKEY_USERS "$R2\Software\Microsoft\CTF\TIP\${DADA_CLSID}\LanguageProfile\${DADA_LANGID}\${DADA_PROFILE}" "IconIndex" 0
    WriteRegStr HKEY_USERS "$R2\Software\Microsoft\CTF\Assemblies\0x00000804\${DADA_CLSID}" "" "${DADA_PROFILE}"
    WriteRegStr HKEY_USERS "$R2\Software\Microsoft\CTF\Assemblies\0x00000804\${DADA_CLSID}" "Profile" "${DADA_PROFILE}"
    WriteRegDWORD HKEY_USERS "$R2\Software\Microsoft\CTF\Assemblies\0x00000804\${DADA_CLSID}" "KeyboardLayout" 134481924
    WriteRegDWORD HKEY_USERS "$R2\Control Panel\International\User Profile\zh-Hans-CN" "0804:${DADA_CLSID}${DADA_PROFILE}" 1
    IntOp $R1 $R1 + 1
    Goto hive_loop
  hive_done:
!macroend

Function .onInit
  SetRegView 64
  ReadRegStr $R1 HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME" "InstallLocation"
  ${If} $R1 != ""
    StrCpy $INSTDIR $R1
  ${EndIf}
FunctionEnd

Section "哒哒输入法" SecMain
  SetRegView 64
  Call StopBackends

  CreateDirectory "$INSTDIR"
  CreateDirectory "$INSTDIR\data\decoder"
  SetOutPath "$INSTDIR"

  ; ---- 后端 / 设置 ----
  ; 引擎：TSF 会在 taskkill 后 ~150ms 内把它重拉（每个按键进程都会自愈），
  ; 直接覆盖必被锁。改投 dada_engine.new.exe，由引擎自带 watchdog 完成
  ; rename 换件 + 重启（见 src/bin/dada_engine.rs::self_update_watchdog）。
  ClearErrors
  IfFileExists "$INSTDIR\dada_engine.exe" 0 engine_direct
    File "/oname=$INSTDIR\dada_engine.new.exe" "${SRCDIR}\dada_engine.exe"
    Goto engine_done
  engine_direct:
    File "${SRCDIR}\dada_engine.exe"
  engine_done:
  ; 【v386】单例 UI 进程（全局热键 + 手写悬浮窗），由引擎看护拉起
  File "${SRCDIR}\dada_ui.exe"
  ; 跨设备同步守护进程（剪贴板 / 词库同步 + 设备配对 HTTP 服务）
  File "${SRCDIR}\dada_sync.exe"
  ; 按键可视化（Keyviz）。运行中会锁文件 → 先改名挪开再落新件（同设置程序做法）。
  ClearErrors
  Rename "$INSTDIR\dada_keyviz.exe" "$INSTDIR\dada_keyviz.old.exe"
  File "${SRCDIR}\dada_keyviz.exe"
  ${If} ${FileExists} "$INSTDIR\dada_keyviz.old.exe"
    Delete "$INSTDIR\dada_keyviz.old.exe"
  ${EndIf}
  ; 设置程序：开着会锁文件 → 先把在跑的旧文件改名挪开（Windows 允许重命名
  ; 运行中 exe），再落新文件；旧名残留由卸载器清理。
  ClearErrors
  Rename "$INSTDIR\ime_settings.exe" "$INSTDIR\ime_settings.old.exe"
  File "${SRCDIR}\ime_settings.exe"
  ${If} ${FileExists} "$INSTDIR\ime_settings.old.exe"
    Delete "$INSTDIR\ime_settings.old.exe"
  ${EndIf}

  ; ---- TSF 前端：全新安装写固定名；升级写版本化新名（老文件被进程锁住不覆盖）----
  ClearErrors
  IfFileExists "$INSTDIR\dada_tsf.dll" fe_upgrade fe_fresh
  fe_fresh:
    File "/oname=$INSTDIR\dada_tsf.dll" "${SRCDIR}\dada_tsf.dll"
    StrCpy $R5 "$INSTDIR\dada_tsf.dll"
    Goto fe_registered
  fe_upgrade:
    File "/oname=$INSTDIR\dada_tsf_v${BUILD_STAMP}.dll" "${SRCDIR}\dada_tsf.dll"
    StrCpy $R5 "$INSTDIR\dada_tsf_v${BUILD_STAMP}.dll"
  fe_registered:
  DetailPrint "TSF 前端：$R5"

  ; 注册（DllRegisterServer 写 HKCR CLSID + TIP 分类 + Profile）
  ${DisableX64FSRedirection}
  ExecWait 'regsvr32 /s "$R5"'
  ${EnableX64FSRedirection}
  ; HKCU 侧残留（dev 部署期写入）会遮住 HKLM 注册，必须清掉
  DeleteRegKey HKCU "Software\Classes\CLSID\${DADA_CLSID}"
  ; regsvr32 走 COM 在部分环境不落真实 HKLM，键盘分类直接补写
  WriteRegStr HKLM "Software\Microsoft\CTF\Categories\{054AAE20-4BEA-4347-8A35-4BD6B12B8A2C}\${DADA_CLSID}" "" ""

  ; ---- 图标 / 音效 / 词库 / 许可 ----
  File "${SRCDIR}\dada_zh.ico"
  File "${SRCDIR}\dada_zh_dark.ico"
  File "${SRCDIR}\dada_zh_light.ico"
  File "${SRCDIR}\dada_en.ico"
  File "${SRCDIR}\dada_en_dark.ico"
  File "${SRCDIR}\dada_en_light.ico"
  File "/oname=$INSTDIR\data\key_tick.wav" "${SRCDIR}\data\key_tick.wav"
  ; VC 运行库：系统级可再分发组件，被在跑进程锁住是常态；存在即跳过
  ; （Rust 只要求 vcruntime140 ABI 向后兼容，旧版能用）。
  ClearErrors
  IfFileExists "$INSTDIR\vcruntime140.dll" +3 0
    File "${SRCDIR}\vcruntime140.dll"
  ClearErrors
  IfFileExists "$INSTDIR\vcruntime140_1.dll" +2 0
    File "${SRCDIR}\vcruntime140_1.dll"
  File "/oname=$INSTDIR\LICENSE.txt" "${SRCDIR}\LICENSE.txt"
  File "/oname=$INSTDIR\THIRD_PARTY.txt" "${SRCDIR}\THIRD_PARTY.txt"

  File "/oname=$INSTDIR\data\decoder\core.dict" "${SRCDIR}\data\decoder\core.dict"
  File "/oname=$INSTDIR\data\decoder\core_rare.dict" "${SRCDIR}\data\decoder\core_rare.dict"
  File "/oname=$INSTDIR\data\decoder\idiom.dict" "${SRCDIR}\data\decoder\idiom.dict"
  File "/oname=$INSTDIR\data\decoder\name.dict" "${SRCDIR}\data\decoder\name.dict"
  File "/oname=$INSTDIR\data\decoder\place.dict" "${SRCDIR}\data\decoder\place.dict"
  File "/oname=$INSTDIR\data\decoder\poem.dict" "${SRCDIR}\data\decoder\poem.dict"
  File "/oname=$INSTDIR\data\decoder\tech.dict" "${SRCDIR}\data\decoder\tech.dict"
  File "/oname=$INSTDIR\data\decoder\net.dict" "${SRCDIR}\data\decoder\net.dict"
  ; 五笔 86 / 英文自建 / 网络流行语 / 扩展自定义表（engine 按固定文件名加载）
  File "/oname=$INSTDIR\data\decoder\wubi86.dict.yaml" "${SRCDIR}\data\decoder\wubi86.dict.yaml"
  File "/oname=$INSTDIR\data\decoder\en_builtin.dict.yaml" "${SRCDIR}\data\decoder\en_builtin.dict.yaml"
  File "/oname=$INSTDIR\data\decoder\net.dict.yaml" "${SRCDIR}\data\decoder\net.dict.yaml"
  File "/oname=$INSTDIR\data\decoder\slang.dict.yaml" "${SRCDIR}\data\decoder\slang.dict.yaml"
  File "/oname=$INSTDIR\data\decoder\custom_core_extra.dict.yaml" "${SRCDIR}\data\decoder\custom_core_extra.dict.yaml"
  ; 【v385】资源清单 + 安装版本标记（引擎启动时校验 md5 / 记录版本）
  File "/oname=$INSTDIR\data\manifest.txt" "${SRCDIR}\data\manifest.txt"
  File "/oname=$INSTDIR\data\install_version.txt" "${SRCDIR}\data\install_version.txt"
  ; 手写 int8 模型（hw_window.rs 探测 install_dir/models）
  CreateDirectory "$INSTDIR\models\handwritten-ncnn"
  File "/oname=$INSTDIR\models\hw_mbv2_int8.json" "${SRCDIR}\models\hw_mbv2_int8.json"
  File "/oname=$INSTDIR\models\hw_mbv2_int8.bin" "${SRCDIR}\models\hw_mbv2_int8.bin"
  File "/oname=$INSTDIR\models\handwritten-ncnn\charset.json" "${SRCDIR}\models\handwritten-ncnn\charset.json"
  CreateDirectory "$INSTDIR\models\lm"
  File "/oname=$INSTDIR\models\lm\sentence-model.safetensors" "${SRCDIR}\models\lm\sentence-model.safetensors"
  File "/oname=$INSTDIR\models\lm\NOTICE.chinese-ime-lm.txt" "${SRCDIR}\models\lm\NOTICE.chinese-ime-lm.txt"
  ; 自定义短语是用户数据：升级时不覆盖
  ClearErrors
  IfFileExists "$INSTDIR\data\decoder\custom_phrases.dict.yaml" +2 0
    File "/oname=$INSTDIR\data\decoder\custom_phrases.dict.yaml" "${SRCDIR}\data\decoder\custom_phrases.dict.yaml"

  ; ---- 注册表：安装根 / 启用 TIP ----
  WriteRegStr HKLM "Software\Dadashurufa\DadaIME" "WeaselRoot" "$INSTDIR"
  WriteRegStr HKLM "Software\Dadashurufa\DadaIME" "ServerExecutable" "dada_engine.exe"

  System::Call 'input::InstallLayoutOrTip(w "0804:${DADA_CLSID}${DADA_PROFILE}", i 0) i .r0'
  WriteRegDWORD HKCU "Control Panel\International\User Profile\zh-Hans-CN" "0804:${DADA_CLSID}${DADA_PROFILE}" 1
  !insertmacro PerUserHiveEnable

  ; 登录自启后端（TSF 侧另有管道断线自动拉起，双保险）
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "DadaIMEEngine" '"$INSTDIR\dada_engine.exe"'
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "DadaIMESync" '"$INSTDIR\dada_sync.exe"'
  ; 清理 weasel 时代的残留自启
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "DadaIMEServer"

  ; ---- 卸载入口 ----
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME" "DisplayName" "哒哒输入法 (Dada Input Method)"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME" "DisplayIcon" "$INSTDIR\dada_ime.ico"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME" "Publisher" "LiuFenCN"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME" "DisplayVersion" "0.1.0"
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME" "NoModify" 1
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME" "NoRepair" 1

  ; 降权拉起后端（安装程序是管理员，直接 Exec 会变成高完整性进程）
  Exec '"$WINDIR\explorer.exe" "$INSTDIR\dada_engine.exe"'
  Exec '"$WINDIR\explorer.exe" "$INSTDIR\dada_sync.exe"'
  SetRebootFlag false
SectionEnd

Section "Uninstall"
  SetRegView 64
  ExecWait 'taskkill /F /IM dada_engine.exe'
  ExecWait 'taskkill /F /IM dada_ui.exe'
  ExecWait 'taskkill /F /IM ime_settings.exe'
  ExecWait 'taskkill /F /IM dada_keyviz.exe'
  ExecWait 'taskkill /F /IM dada_sync.exe'

  ; 反注册所有 TSF 前端（固定名 + 历史版本化名）
  FindFirst $R0 $R1 "$INSTDIR\dada_tsf*.dll"
  fe_un_loop:
    StrCmp $R1 "" fe_un_done
    ${DisableX64FSRedirection}
    ExecWait 'regsvr32 /u /s "$INSTDIR\$R1"'
    ${EnableX64FSRedirection}
    Delete "$INSTDIR\$R1"
    FindNext $R0 $R1
    Goto fe_un_loop
  fe_un_done:
  FindClose $R0
  DeleteRegKey HKLM "Software\Classes\CLSID\${DADA_CLSID}"
  DeleteRegKey HKCU "Software\Classes\CLSID\${DADA_CLSID}"
  DeleteRegKey HKCU "Software\Microsoft\CTF\TIP\${DADA_CLSID}"
  DeleteRegValue HKCU "Control Panel\International\User Profile\zh-Hans-CN" "0804:${DADA_CLSID}${DADA_PROFILE}"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "DadaIMEEngine"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "DadaIMESync"

  Delete "$INSTDIR\dada_engine.exe"
  Delete "$INSTDIR\dada_engine.new.exe"
  Delete "$INSTDIR\dada_engine.old.exe"
  Delete "$INSTDIR\dada_ui.exe"
  Delete "$INSTDIR\dada_sync.exe"
  Delete "$INSTDIR\ime_settings.exe"
  Delete "$INSTDIR\ime_settings.old.exe"
  Delete "$INSTDIR\dada_zh.ico"
  Delete "$INSTDIR\dada_zh_dark.ico"
  Delete "$INSTDIR\dada_zh_light.ico"
  Delete "$INSTDIR\dada_en.ico"
  Delete "$INSTDIR\dada_en_dark.ico"
  Delete "$INSTDIR\dada_en_light.ico"
  Delete "$INSTDIR\dada_ime.ico"
  Delete "$INSTDIR\vcruntime140.dll"
  Delete "$INSTDIR\vcruntime140_1.dll"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\THIRD_PARTY.txt"
  Delete "$INSTDIR\data\key_tick.wav"
  Delete "$INSTDIR\data\manifest.txt"
  Delete "$INSTDIR\data\install_version.txt"
  Delete "$INSTDIR\data\decoder\core.dict"
  Delete "$INSTDIR\data\decoder\core_rare.dict"
  Delete "$INSTDIR\data\decoder\idiom.dict"
  Delete "$INSTDIR\data\decoder\name.dict"
  Delete "$INSTDIR\data\decoder\place.dict"
  Delete "$INSTDIR\data\decoder\poem.dict"
  Delete "$INSTDIR\data\decoder\tech.dict"
  Delete "$INSTDIR\data\decoder\net.dict"
  Delete "$INSTDIR\data\decoder\custom_phrases.dict.yaml"
  Delete "$INSTDIR\data\decoder\wubi86.dict.yaml"
  Delete "$INSTDIR\data\decoder\en_builtin.dict.yaml"
  Delete "$INSTDIR\data\decoder\net.dict.yaml"
  Delete "$INSTDIR\data\decoder\slang.dict.yaml"
  Delete "$INSTDIR\data\decoder\custom_core_extra.dict.yaml"
  RMDir "$INSTDIR\data\decoder"
  ; 手写模型
  Delete "$INSTDIR\models\hw_mbv2_int8.json"
  Delete "$INSTDIR\models\hw_mbv2_int8.bin"
  Delete "$INSTDIR\models\handwritten-ncnn\charset.json"
  Delete "$INSTDIR\models\lm\sentence-model.safetensors"
  Delete "$INSTDIR\models\lm\NOTICE.chinese-ime-lm.txt"
  RMDir "$INSTDIR\models\lm"
  RMDir "$INSTDIR\models\handwritten-ncnn"
  RMDir "$INSTDIR\models"
  ; data 里的自学习词库与日志是用户数据，留在原处
  RMDir "$INSTDIR\data"
  RMDir "$INSTDIR"

  DeleteRegKey HKLM "Software\Dadashurufa\DadaIME"
  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME"
  SetRebootFlag false
SectionEnd
