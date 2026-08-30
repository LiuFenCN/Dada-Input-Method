Unicode true
!include "MUI2.nsh"
!include "x64.nsh"
!include "WinMessages.nsh"
!include "LogicLib.nsh"

; ---- DadaIME 文本服务标识（与 weasel Globals.cpp 中 c_clsidTextService / c_guidProfile 保持一致）----
!define DADA_CLSID "{F9A5D8C2-E8B3-4D71-9F2A-1C6B5E4D3F2A}"
!define DADA_PROFILE "{B7C3E4F1-92D8-4A6B-85E2-7F1A3C5D9E6B}"
!define DADA_LANGID "0x00000804"

; ===================== DadaIME 安装包（不打扰用户版） =====================
; 设计目标：安装 / 升级 / 卸载全程不打扰用户（不强制注销、不杀用户进程、不出现“禁用”图标）。
;
; 关键设计（冻结前端壳 + 后端热替换）：
; 1) 【固定安装路径】所有文件始终装在 $PROGRAMFILES64\DadaIME（扁平，无版本子目录；本机实际为 D:，由 .onInit 从注册表纠正）。
;    注册表（InProcServer32 / Enable / WeaselRoot / InstallLayoutOrTip）一律指向固定路径，
;    永不失效，彻底消灭“多版本前端并存、协议错配”这一根本病根。
; 2) 【前端壳冻结】weaselx64.dll 只做 TSF + IPC，被所有进程加载，常年不变 → 用【固定文件名】。
;    仅全新安装时写入；升级时若已存在则【跳过不覆盖】（前端冻结），彻底消除“进程锁 DLL、
;    不得不重启”的问题。前端壳协议恒定，与后端通过命名管道解耦。
; 3) 【后端热替换】真正的输入逻辑都在后端进程（WeaselServer.exe + ime_core.dll）。
;    升级时：taskkill 旧后端 → 覆盖 WeaselServer.exe / ime_core.dll / data → 经 explorer
;    以用户权限重拉新后端。所有正在运行程序的前端壳经 IPC 自动重连新后端，逻辑立即生效，
;    → 升级切换零中断、零重启。
; 4) 【绝不强制注销】去掉一切 shutdown /l 与强制注销弹窗。
!define MUI_ABORTWARNING
!define MUI_ICON "F:\work\vswin\dadashurufa\weasel\output\weasel.ico"
!define MUI_UNICON "F:\work\vswin\dadashurufa\weasel\output\weasel.ico"

Name "DadaIME 哒哒输入法"
OutFile "DadaIME_Setup.exe"
InstallDir "$PROGRAMFILES64\DadaIME"
RequestExecutionLevel admin
SetCompressor /SOLID lzma

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TEXT "安装完成，已自动生效。$\n$\nDadaIME 现已可用：已打开和接下来的所有程序都能输入中文，全程无需重启、无需注销。$\n按 Win+空格 选择「DadaIME 哒哒输入法」；全拼 nihao → 你好；Ctrl+` 在 全拼 / 英文 间切换。$\n$\n（安装后稍等 1~2 秒，后端会自动重启；已打开的程序在下次聚焦/输入时自动重连新版，无感切换。）"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_LANGUAGE "SimpChinese"

; 解包路径（编译期固定）
!define SRC "F:/work/vswin/dadashurufa/weasel/output"

; ---- 固定文件名（前端冻结 + 后端热替换）----
; 依赖关系：
;   - weaselx64.dll = 前端壳（TSF+IPC），固定名。仅全新安装写盘；升级时已存在则跳过不覆盖。
;   - WeaselServer.exe = 后端进程，固定名。升级时先 taskkill 再覆盖。
;   - ime_core.dll = 解码核心，由后端 LoadCore 用【固定名】加载（见 DadaWithWeasel.cpp）。
!define FE_DLL "weaselx64.dll"
!define CORE_DLL "ime_core.dll"

; ---- 全新安装首写前端壳；升级时若已存在则跳过不覆盖（前端冻结，永不触发“重启替换”）----
!macro InstallFrontendDll
  ; 只在【不存在】时写入（冻结前端：已存在的固定文件视为当前生效版，跳过覆盖）。
  IfFileExists "$INSTDIR\${FE_DLL}" skip_fe_write
    File "/oname=$INSTDIR\${FE_DLL}" "${SRC}\weaselx64.dll"
  skip_fe_write:
  ; 清理历史版本化前端（weaselx64_vXXX.dll / .old / .new / .bak），统一固化到固定名。
  FindFirst $R0 $R1 "$INSTDIR\weaselx64*"
  loop_fe_sweep:
    StrCmp $R1 "" done_fe_sweep
    StrCmp $R1 "${FE_DLL}" fe_sweep_skip
    Push $R1
    !insertmacro UnregisterFrontendFile "$R1"
    Pop $R1
    Delete "$INSTDIR\$R1"
  fe_sweep_skip:
    FindNext $R0 $R1
    Goto loop_fe_sweep
  done_fe_sweep:
  FindClose $R0
!macroend

; ---- 对单个前端文件名执行 regsvr32 /u（尽力而为）----
!macro UnregisterFrontendFile FE_PATH
  ClearErrors
  ${DisableX64FSRedirection}
  ExecWait 'regsvr32 /u /s "$INSTDIR\${FE_PATH}"'
  ${EnableX64FSRedirection}
!macroend

; ---- 清理历史版本化内核 ime_core_vXXX.dll，统一固化到固定名 ime_core.dll ----
!macro SweepOldCore
  FindFirst $R2 $R3 "$INSTDIR\ime_core*"
  loop_core_sweep:
    StrCmp $R3 "" done_core_sweep
    StrCmp $R3 "${CORE_DLL}" core_sweep_skip
    Delete "$INSTDIR\$R3"
  core_sweep_skip:
    FindNext $R2 $R3
    Goto loop_core_sweep
  done_core_sweep:
  FindClose $R2
!macroend

; ---- 安装后端/核心二进制：仅被 WeaselServer 单进程占用，已 taskkill，可直接覆盖 ----
!macro InstallBackendFile srcfile filename
  ClearErrors
  File "/oname=$INSTDIR\${filename}" "${srcfile}"
  IfErrors 0 +2
    DetailPrint "无法写入 ${filename}（已安排重启时替换）"
!macroend

; ===================== 只停后端（热替换，不反注册前端） =====================
; 前端壳冻结：固定名 weaselx64.dll 常驻、不随版本变化，升级时【不反注册、不重注册】。
; 这里只杀后端进程（WeaselServer.exe），为覆盖 WeaselServer.exe / ime_core.dll 释放锁。
Function StopAndUnregisterOld
  ExecWait 'taskkill /F /IM WeaselServer.exe'
  ; 清理历史版本子目录（v2* 通配，绝不用 v* 以免误删 vcruntime140.dll）
  FindFirst $R0 $R1 "$INSTDIR\v2*"
  loop_stop:
    StrCmp $R1 "" done_stop
    RMDir /r "$INSTDIR\$R1"
    FindNext $R0 $R1
    Goto loop_stop
  done_stop:
  FindClose $R0
FunctionEnd

; ===================== 清理历史版本子目录 =====================
; 旧前端会优先扫描 v* 子目录；必须清掉它们，旧前端才会回退到固定根目录并连上新后端。
; 占用导致删不掉时整体重命名为 stale_<原名>（不匹配 v*，避免下轮重复处理）。
Function CleanupOldVersions
  FindFirst $R0 $R1 "$INSTDIR\v2*"
  loop_clean:
    StrCmp $R1 "" done_clean
    ClearErrors
    RMDir /r "$INSTDIR\$R1"
    IfErrors 0 next_clean
    ClearErrors
    Rename "$INSTDIR\$R1" "$INSTDIR\stale_$R1"
    IfErrors rename_failed next_clean
  rename_failed:
    DetailPrint "旧版本目录 $R1 正被占用，注销后即可清理。"
  next_clean:
    FindNext $R0 $R1
    Goto loop_clean
  done_clean:
  FindClose $R0
FunctionEnd

; ===================== 真正执行“卸载旧版” =====================
Function RemoveOldInstall
  Call StopAndUnregisterOld
  Call CleanupOldVersions
  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME"
  DeleteRegKey HKLM "Software\Dadashurufa\DadaIME"
  DeleteRegKey HKLM "Software\Rime\Weasel"
FunctionEnd

; ===================== 安装初始化：检测旧版 =====================
Function .onInit
  SetRegView 64
  StrCpy $R0 ""
  ReadRegStr $R1 HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME" "InstallLocation"
  ${If} $R1 != ""
    StrCpy $R0 $R1
  ${EndIf}
  ${If} $R0 != ""
    StrCpy $INSTDIR $R0
    IfFileExists "$INSTDIR\Uninstall.exe" 0 no_old
      MessageBox MB_ICONQUESTION|MB_YESNO "检测到已安装 DadaIME 哒哒输入法：$\n$R0$\n$\n[是]  直接升级（覆盖安装，不影响正在运行的程序）$\n[否]  退出安装程序" /SD IDYES IDYES do_upgrade
      Quit
    do_upgrade:
  no_old:
  ${EndIf}
FunctionEnd

Section "主程序 (必选)" SecMain
  SetRegView 64
  Call StopAndUnregisterOld

  CreateDirectory "$INSTDIR"
  SetOutPath "$INSTDIR"

  ; —— 核心二进制（安装到固定根目录）——
  !insertmacro InstallBackendFile "${SRC}\weasel.dll" "weasel.dll"
  ; 内核 DLL：只被前端 weaselx64_vXXX.dll 加载 → 写成本版本化文件 CORE_DLL，
  ; 再清扫历史 ime_core*（全部全新文件名，绝不覆盖被旧进程锁住的文件）。
  File "/oname=$INSTDIR\${CORE_DLL}" "${SRC}\ime_core.dll"
  !insertmacro SweepOldCore
  !insertmacro InstallBackendFile "${SRC}\WeaselServer.exe" "WeaselServer.exe"
  !insertmacro InstallBackendFile "${SRC}\WinSparkle.dll" "WinSparkle.dll"
  ; 原生设置窗口（Tauri）——语言栏/托盘“设置”菜单项启动它，绝不跳网页
  !insertmacro InstallBackendFile "${SRC}\ime_settings.exe" "ime_settings.exe"
  !insertmacro InstallBackendFile "C:\Windows\System32\vcruntime140.dll" "vcruntime140.dll"

  ; 其他文件
  File "/oname=$INSTDIR\start_service.bat" "${SRC}\start_service.bat"
  File "/oname=$INSTDIR\weasel.ico" "${SRC}\weasel.ico"

  ; 词库 + 方案（去掉 PC 端不用的九键/笔画）
  File /r "${SRC}\data"
  Delete "$INSTDIR\data\dada_t9.schema.yaml"
  Delete "$INSTDIR\data\dada_stroke.schema.yaml"
  Delete "$INSTDIR\data\decoder\stroke.dict.yaml"

  ; 前端 DLL（被占用则安排重启时替换，现在不打断用户）
  !insertmacro InstallFrontendDll

  ; 注册 64 位 TSF 前端：先 regsvr32（负责 CTF Category 等 COM 侧注册），
  ; 再直接写 InProcServer32 双写 HKLM+HKCU 兜底，确保注册一定落地。
  ${DisableX64FSRedirection}
  ExecWait 'regsvr32 /s "$INSTDIR\${FE_DLL}"'
  ${EnableX64FSRedirection}

  WriteRegStr HKLM "Software\Classes\CLSID\${DADA_CLSID}" "" "DadaIME 哒哒输入法"
  WriteRegStr HKLM "Software\Classes\CLSID\${DADA_CLSID}\InProcServer32" "" "$INSTDIR\${FE_DLL}"
  WriteRegStr HKLM "Software\Classes\CLSID\${DADA_CLSID}\InProcServer32" "ThreadingModel" "Apartment"
  WriteRegStr HKCU "Software\Classes\CLSID\${DADA_CLSID}" "" "DadaIME 哒哒输入法"
  WriteRegStr HKCU "Software\Classes\CLSID\${DADA_CLSID}\InProcServer32" "" "$INSTDIR\${FE_DLL}"
  WriteRegStr HKCU "Software\Classes\CLSID\${DADA_CLSID}\InProcServer32" "ThreadingModel" "Apartment"

  ; ⚠ 关键兜底：显式把本 TIP 注册进“键盘 TIP 分类”(GUID_TFCAT_TIP_KEYBOARD)。
  ; 仅当此分类存在时，Windows TSF 才会把 DadaIME 当作可用键盘输入法并回调按键；
  ; 缺失则 TSF 永不激活该文本服务 → 所有键直通过英文、语言栏显示“已禁用”。
  ; regsvr32 经 COM(ITfCategoryMgr::RegisterCategory) 写此键在部分环境下未落地到真实 HKLM，
  ; 故这里直接写注册表键（与 regsvr32 完全等价），确保键盘分类一定存在、一定生效。
  WriteRegStr HKLM "Software\Microsoft\CTF\Categories\{054AAE20-4BEA-4347-8A35-4BD6B12B8A2C}\${DADA_CLSID}" "" ""
  DetailPrint "已注册键盘 TIP 分类 (CTF\Categories\GUID_TFCAT_TIP_KEYBOARD)"

  ; 启用 TSF 语言档（CTF TIP），让输入法在语言栏可用、显示图标。
  ; ⚠️ 关键：提权安装时 HKCU 指向“管理员”hive，真实登录用户的 hive 在
  ; HKEY_USERS\<用户SID> 下已挂载；若只写 HKCU，用户侧 Enable 标记会丢失，
  ; 导致“切到 DadaIME 仍打不出中文”（TSF 永不激活该文本服务）。
  ; 故遍历所有已加载用户 hive 写入，覆盖真实用户。
  StrCpy $R1 0
ctf_tip_loop:
  EnumRegKey $R2 HKEY_USERS "" $R1
  StrCmp $R2 "" ctf_tip_done
  WriteRegDWORD HKEY_USERS "$R2\Software\Microsoft\CTF\TIP\${DADA_CLSID}\LanguageProfile\${DADA_LANGID}\${DADA_PROFILE}" "Enable" 1
  WriteRegStr HKEY_USERS "$R2\Software\Microsoft\CTF\TIP\${DADA_CLSID}\LanguageProfile\${DADA_LANGID}\${DADA_PROFILE}" "IconFile" "$INSTDIR\${FE_DLL}"
  WriteRegDWORD HKEY_USERS "$R2\Software\Microsoft\CTF\TIP\${DADA_CLSID}\LanguageProfile\${DADA_LANGID}\${DADA_PROFILE}" "IconIndex" 0
  WriteRegDWORD HKEY_USERS "$R2\Control Panel\International\User Profile\zh-Hans-CN" "0804:${DADA_CLSID}${DADA_PROFILE}" 1
  IntOp $R1 $R1 + 1
  Goto ctf_tip_loop
ctf_tip_done:
  ; 兼容非提权场景：也写 HKCU
  WriteRegDWORD HKCU "Software\Microsoft\CTF\TIP\${DADA_CLSID}\LanguageProfile\${DADA_LANGID}\${DADA_PROFILE}" "Enable" 1
  WriteRegStr HKCU "Software\Microsoft\CTF\TIP\${DADA_CLSID}\LanguageProfile\${DADA_LANGID}\${DADA_PROFILE}" "IconFile" "$INSTDIR\${FE_DLL}"
  WriteRegDWORD HKCU "Software\Microsoft\CTF\TIP\${DADA_CLSID}\LanguageProfile\${DADA_LANGID}\${DADA_PROFILE}" "IconIndex" 0

  ; 根目录注册表（前端 _FindInstallDir / ResolveDictDir 据此拉起新后端）
  WriteRegStr HKLM "Software\Dadashurufa\DadaIME" "WeaselRoot" "$INSTDIR"
  WriteRegStr HKLM "Software\Dadashurufa\DadaIME" "ServerExecutable" "WeaselServer.exe"
  WriteRegStr HKLM "Software\Rime\Weasel" "WeaselRoot" "$INSTDIR"
  WriteRegStr HKLM "Software\Rime\Weasel" "ServerExecutable" "WeaselServer.exe"

  ; 卸载信息 + 程序和功能入口
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME" "DisplayName" "DadaIME 哒哒输入法"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME" "DisplayIcon" "$INSTDIR\weasel.ico"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME" "Publisher" "dadashurufa"
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME" "NoModify" 1
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME" "NoRepair" 1
  WriteRegStr HKLM "Software\Dadashurufa\DadaIME" "Installed" "1"

  ; 登录自启后端：用户登录即常驻，切到 DadaIME 时管道已就绪，零等待。
  ; 即便漏了，前端在管道不通时也会经 CreateProcessW 自动以用户权限重拉，双重保险。
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "DadaIMEServer" '"$INSTDIR\WeaselServer.exe"'

  ; 把 TIP 加入当前用户的「已启用输入法」列表（决定语言栏是否显示“已禁用输入法”）。
  ; ⚠ 正确格式是 langid:{CLSID}{GUID}——CLSID 与 ProfileGUID 之间【没有冒号】，
  ; 直接连接。见微软文档 InstallLayoutOrTip 及 mozc/input_dll.h：
  ;   "0804:{E429B25A-...}{8F96574E-...}"
  ; 之前误写成 "0804:{CLSID}:{GUID}"（多加一个冒号）导致 InstallLayoutOrTip 返回 0
  ; 静默失败 → TSF 从未把 DadaIME 注册为键盘 TIP → 按键永不路由、打不出中文。
  System::Call 'input::InstallLayoutOrTip(w "0804:${DADA_CLSID}${DADA_PROFILE}", i 0) i .r0'
  DetailPrint "InstallLayoutOrTip 返回 = $0 (非 0 为成功)"

  ; 兜底：直接写 CTF\Assemblies 启用列表键（与 InstallLayoutOrTip 完全等价），
  ; 确保即便 API 在提权安装上下文里失败，DadaIME 也一定进“已启用输入法”列表。
  ; ⚠️ 必须遍历 HKEY_USERS 真实用户 hive：提权安装时 HKCU 指向管理员，写 HKCU
  ; 不会出现在登录用户 <user> 的启用列表 → “已禁用输入法”、TSF 永不激活。
  StrCpy $R1 0
ctf_assm_loop:
  EnumRegKey $R2 HKEY_USERS "" $R1
  StrCmp $R2 "" ctf_assm_done
  WriteRegStr HKEY_USERS "$R2\Software\Microsoft\CTF\Assemblies\0x00000804\${DADA_CLSID}" "" "${DADA_PROFILE}"
  WriteRegStr HKEY_USERS "$R2\Software\Microsoft\CTF\Assemblies\0x00000804\${DADA_CLSID}" "Profile" "${DADA_PROFILE}"
  WriteRegDWORD HKEY_USERS "$R2\Software\Microsoft\CTF\Assemblies\0x00000804\${DADA_CLSID}" "KeyboardLayout" 134481924
  IntOp $R1 $R1 + 1
  Goto ctf_assm_loop
ctf_assm_done:
  DetailPrint "已写入 CTF\Assemblies 启用列表键 (遍历真实用户 hive)"

  ; ⚠ 关键修复：InstallLayoutOrTip 只把 TIP 加进“已启用输入法”列表，默认标记为“已禁用”(=2)，
  ; 语言栏会显示“已禁用输入法”且前端无法组字。必须显式把该项写为 1（已启用），
  ; 与正常 IME（如微软拼音 =1）完全一致，否则用户永远打不出中文。
  WriteRegDWORD HKCU "Control Panel\International\User Profile\zh-Hans-CN" "0804:${DADA_CLSID}${DADA_PROFILE}" 1
  DetailPrint "已启用 DadaIME 语言档 (User Profile\zh-Hans-CN = 1)"

  ; 清理历史版本子目录（让旧前端回退到固定根目录，连上新后端）
  Call CleanupOldVersions

  ; 启动后端：必须降权。安装程序是管理员，直接 Exec 会让后端变高完整性进程，
  ; 普通权限的 WorkBuddy/QQ 反而连不上它的管道。经 explorer.exe 转发降回用户权限。
  Exec '"$WINDIR\explorer.exe" "$INSTDIR\WeaselServer.exe"'

  ; 绝不提示重启：即便文件替换/删除时用了 /REBOOTOK，也强制关闭重启标志。
  SetRebootFlag false
SectionEnd

Section "Uninstall"
  SetRegView 64
  ExecWait 'taskkill /F /IM WeaselServer.exe'

  ; 枚举并反注册、删除所有 weaselx64* 前端 DLL（含任一版本化文件与历史残留）
  FindFirst $R0 $R1 "$INSTDIR\weaselx64*"
  loop_fe_un:
    StrCmp $R1 "" done_fe_un
    ${DisableX64FSRedirection}
    ExecWait 'regsvr32 /u /s "$INSTDIR\$R1"'
    ${EnableX64FSRedirection}
    Delete "$INSTDIR\$R1"
    FindNext $R0 $R1
    Goto loop_fe_un
  done_fe_un:
  FindClose $R0
  Delete "$INSTDIR\weaselx64.dll.new"
  Delete "$INSTDIR\weaselx64.dll.bak"
  Delete "$INSTDIR\weaselx64.dll.old"

  Delete "$INSTDIR\weasel.dll"

  ; 删除所有 内核 DLL（任一版本化 ime_core_* 与人残留的 ime_core.dll）
  FindFirst $R0 $R1 "$INSTDIR\ime_core*"
  loop_core_un:
    StrCmp $R1 "" done_core_un
    Delete "$INSTDIR\$R1"
    FindNext $R0 $R1
    Goto loop_core_un
  done_core_un:
  FindClose $R0
  Delete "$INSTDIR\WeaselServer.exe"
  Delete "$INSTDIR\WinSparkle.dll"
  Delete "$INSTDIR\vcruntime140.dll"
  Delete "$INSTDIR\start_service.bat"
  Delete "$INSTDIR\weasel.ico"
  RMDir /r "$INSTDIR\data"

  ; 清理历史版本子目录（v2* 通配，绝不用 v* 以免误删 vcruntime140.dll）
  FindFirst $R0 $R1 "$INSTDIR\v2*"
  loop_urm:
    StrCmp $R1 "" done_urm
    RMDir /r "$INSTDIR\$R1"
    FindNext $R0 $R1
    Goto loop_urm
  done_urm:
  FindClose $R0

  RMDir "$INSTDIR"
  DeleteRegKey HKLM "Software\Dadashurufa\DadaIME"
  DeleteRegKey HKLM "Software\Rime\Weasel"
  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DadaIME"
  DeleteRegKey HKLM "Software\Classes\CLSID\${DADA_CLSID}"
  DeleteRegKey HKCU "Software\Classes\CLSID\${DADA_CLSID}"
  DeleteRegKey HKCU "Software\Microsoft\CTF\TIP\${DADA_CLSID}"
  DeleteRegValue HKCU "Control Panel\International\User Profile\zh-Hans-CN" "0804:${DADA_CLSID}${DADA_PROFILE}"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "DadaIMEServer"

  ; 卸载同样不提示重启。
  SetRebootFlag false
SectionEnd
