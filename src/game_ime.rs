//! 游戏兼容输入通道（v218）
//!
//! 【为什么需要】游戏（DirectInput / RawInput / 独占全屏）根本不走 TSF：
//! `dada_tsf.dll` 注入不进去，`OnTestKeyDown` 不会触发，中文一个字也打不出。
//! 此前 `tsf.rs` 的做法是「检测到游戏就强制英文直通」——等于承认游戏里放弃中文。
//! 用户 2026-10-20 的诉求是「游戏里要能打字」。
//!
//! 【做法】标准游戏输入法套路：
//! 1. `WH_KEYBOARD_LL` 全局低级钩子（装在**引擎进程**里，不需要往游戏里注入代码）；
//! 2. 命中闸门时吞键，把 vkey 排队并用 `PostMessage` 唤醒本线程处理；
//! 3. 本线程调引擎会话解码，自带一个置顶候选窗（GDI 自绘）；
//! 4. 选词后用 `SendInput(KEYEVENTF_UNICODE)` 把文本打进前台窗口。
//!
//! 【闸门：为什么不能一进游戏就接管】游戏里字母是移动/技能键（WASD/QERF）。
//! 无脑接管会让玩家动不了 —— 这正是旧代码「游戏强制英文直通」存在的原因。
//!
//! 【v227：不占用任何游戏快捷键】旧版用 Ctrl+Space 开关通道，用户明确否掉了：
//! Ctrl+Space 是系统的中英切换键，又是大量游戏的动作键，我们一吞就等于
//! 「按一下就把整局操作打乱」。现在的规则：
//! - **未激活时一个键都不拦**（Ctrl+Space / Tab / F1… 全部透传，与没装钩子一致）；
//! - 进入输入态不用专用热键，跟着「用户本来就会按的 Enter」走：游戏里 Enter
//!   是开聊天框的通用键，我们**不吞**它（游戏行为完全不变），只把它当作
//!   「接下来可能要打字」的意图信号；此后 `ARM_WINDOW_MS` 内的第一个字母才被接管；
//! - 布防期内第一个键若不是字母/数字（标点、Esc…）⇒ 判定为在操作游戏，
//!   撤销布防、整段透传，绝不会"只吃半个词"；
//! - 闸门开着时按 Enter / Esc 结束（聊天框的常规收尾），或 60 秒无输入自动关闭；
//! - 切到别的进程立刻关闸（防止在桌面上继续吞字母）。
//!
//! 【为何要在钩子里排队而不是直接解码】低级键盘钩子运行在系统输入线程的
//! 调用栈上，阻塞过久（默认超时 300ms）系统会把这个钩子静默摘掉。所以钩子里
//! 只做原子量判断 + 入队 + PostMessage，真正的解码/上屏在消息循环里做。
//!
//! 【自身注入过滤】`SendInput` 产生的按键同样会进本钩子，必须放行，否则自己
//! 上屏的文字会被自己再吃一遍，成死循环。
//!
//! v220 起改用 **`dwExtraInfo` 魔数标记** 而不是 `LLKHF_INJECTED`：给自己发出的
//! 每个 INPUT 打上 `DADA_INJECT_TAG`，钩子只跳过带这个标记的按键。好处是
//! ① 窗口自动化/测试脚本用 `keybd_event` 发来的按键能正常进入闸门（可自动化回归）；
//! ② 不会顺手吃掉别的工具的模拟按键（旧写法把所有注入键都当自己的）。

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows::Win32::System::Diagnostics::Debug::{SetUnhandledExceptionFilter, EXCEPTION_POINTERS};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_MENU, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::tsf_proto::{TsfRequest, TsfResponse};

/// 总开关（注册表 GameMode != 0）：关时完全不装钩子
static ENABLED: AtomicBool = AtomicBool::new(false);
/// 闸门：游戏内中文输入接管中
static GATE: AtomicBool = AtomicBool::new(false);
/// 会话当前是否英文模式（由引擎响应回写）
static ENGINE_ASCII: AtomicBool = AtomicBool::new(false);
/// 闸门最后一次按键时间（ms）
static LAST_KEY_MS: AtomicU32 = AtomicU32::new(0);
/// 候选窗句柄（钩子向它 PostMessage）
static UI_HWND: AtomicIsize = AtomicIsize::new(0);
/// 开闸时锁定的前台进程名：进程一变立刻关闸
static GATE_PROC: Mutex<Option<String>> = Mutex::new(None);
/// 待处理按键队列（钩子写入、消息循环取走）
static KEY_Q: Mutex<VecDeque<u32>> = Mutex::new(VecDeque::new());
/// 组词中（有组字串/候选）：空闲超时不关闸，避免「停顿想词就被关掉」
static COMPOSING: AtomicBool = AtomicBool::new(false);
/// 刚开闸：待消息线程做一次「强制中文 + 清残留组词」初始化
static GATE_INIT_PENDING: AtomicBool = AtomicBool::new(false);
/// 崩溃定位用：当前正在执行的阶段（1=钩子 2=开闸初始化 3=解码 4=SendInput 5=候选窗 6=绘制）
static STAGE: AtomicU32 = AtomicU32::new(0);

fn stage(n: u32) {
    STAGE.store(n, Ordering::SeqCst);
}

fn stage_done() {
    STAGE.store(0, Ordering::SeqCst);
}

/// 兜底异常过滤器：把「哪个阶段崩的 + 异常码 + 地址」写进日志再让系统接管。
///
/// 背景（v224）：游戏通道里出现过 `dada_engine.exe / user32.dll / 0xc000041d`
/// （用户回调里抛出的异常）反复杀进程，而 Rust 的 panic hook 完全没记录 ——
/// 因为那是**访问违例**而不是 panic，`catch_unwind` 也接不住。没有这条日志，
/// 就只能靠猜是哪一段（钩子？绘制？注入？）出事。
unsafe extern "system" fn crash_filter(info: *const EXCEPTION_POINTERS) -> i32 {
    if !info.is_null() {
        let rec = (*info).ExceptionRecord;
        if !rec.is_null() {
            log::error!(
                "[Crash] code=0x{:X} addr={:?} stage={} (1=hook 2=gateinit 3=decode 4=sendinput 5=ui 6=paint)",
                (*rec).ExceptionCode.0,
                (*rec).ExceptionAddress,
                STAGE.load(Ordering::SeqCst)
            );
        }
    }
    1 // EXCEPTION_CONTINUE_SEARCH
}

const WM_DRAIN_KEYS: u32 = WM_APP + 22;
const TIMER_ID: usize = 0x9A11;
const TIMER_MS: u32 = 1500;
/// 闸门空闲自动关闭（ms）
///
/// 【v224】20s → 60s。游戏里打完一句要先切回视野看一眼、或者在聊天框里改字，
/// 20 秒一晃就过；关闸后下一个字母被当成移动键（人物跑起来），用户体感就是
/// 「刚才还能打字，怎么突然打不了了」。组词中（`COMPOSING`）永不计时。
const GATE_IDLE_MS: u32 = 60_000;
/// 「Enter 布防」有效期（ms）：按下 Enter（游戏开聊天框）后这么久内，第一个字母
/// 才被当成"开始打字"并接管。
///
/// 【v227】游戏通道不再用任何热键开关。用 Enter 的理由：它本来就是各游戏开聊天
/// 框的通用键，我们**不吞**它（游戏行为不变），只是借这个时机判断"接下来可能
/// 要输入"。窗口不能太长 —— 在菜单里按 Enter 确认后再回去操作，如果这个窗口
/// 还开着、第一个 W 就被当成拼音吃掉，那才是真的"影响操作"。
const ARM_WINDOW_MS: u32 = 8_000;
/// 最近一次 Enter 布防时间（ms，0 = 未布防；用 `wrapping_sub` 比较，不受 u32 回绕影响）
static ARM_MS: AtomicU32 = AtomicU32::new(0);
/// 自己发出的按键标记（写进 `KEYBDINPUT.dwExtraInfo`，钩子据此跳过自身输入）
const DADA_INJECT_TAG: usize = 0x4441_4441; // "DADA"
/// 补发通道是否已记录过（只在第一次 passthrough 时写一条 info，之后走 debug，
/// 免得用户每按一个数字/退格都往日志里刷一行）
static PASSTHROUGH_LOGGED: AtomicBool = AtomicBool::new(false);

fn now_ms() -> u32 {
    (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        & 0xFFFF_FFFF) as u32
}

// ---------------------------------------------------------------- 配置

fn reg_dword(name: &str) -> Option<u32> {
    let root: Vec<u16> = "Software\\Dadashurufa\\DadaIME"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut val: u32 = 0;
    let mut len = std::mem::size_of::<u32>() as u32;
    let ret = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(root.as_ptr()),
            PCWSTR(wide.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut val as *mut u32 as *mut _),
            Some(&mut len),
        )
    };
    ret.is_ok().then_some(val)
}

fn reg_string(name: &str) -> Option<String> {
    let root: Vec<u16> = "Software\\Dadashurufa\\DadaIME"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buf = [0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let ret = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(root.as_ptr()),
            PCWSTR(wide.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut len),
        )
    };
    if ret.is_ok() {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        (!s.is_empty()).then_some(s)
    } else {
        None
    }
}

fn data_dir() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("data")
}

/// 游戏名单：注册表 `GameProcessList` + `data/game_procs.txt`
fn game_procs() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(list) = reg_string("GameProcessList") {
        for line in list.split(|c| c == ';' || c == ',' || c == '\n' || c == '\r') {
            let l = line.trim().to_lowercase();
            if !l.is_empty() {
                out.push(l);
            }
        }
    }
    if let Ok(content) = std::fs::read_to_string(data_dir().join("game_procs.txt")) {
        for line in content.lines() {
            // 记事本 / PowerShell 写出来的文件带 UTF-8 BOM，`trim()` 不去 BOM，
            // 首行注释会绕过 `starts_with('#')` 变成一条"进程名"（曾在日志里看到
            // procs=["\u{feff}# 游戏模式进程名单…"]，还会把 /f 之类的垃圾带进来）
            let l = line.trim().trim_start_matches('\u{feff}').trim().to_lowercase();
            if !l.is_empty() && !l.starts_with('#') {
                out.push(l);
            }
        }
    }
    out
}

fn foreground_proc() -> Option<(u32, String)> {
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut sz = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut sz,
        )
        .is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(h);
        if !ok || sz == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..sz as usize]);
        Some((pid, path.rsplit('\\').next().unwrap_or("").to_lowercase()))
    }
}

/// 前台进程是否**已经加载了我们的 TSF DLL**。
///
/// 【为什么用这个判定代替游戏名单（v220）】名单法天生要"挨个适配"：用户窗口化
/// 跑的游戏（天涯明月刀 1920x1200 只占屏幕 75%）过不了全屏判定，名字又不在名单里，
/// 于是 Ctrl+Space 直接被放行，闸门永远开不了 —— 看起来就是"这个游戏又不行"。
///
/// 换成一个更本质的判据：**TSF DLL 只要被加载过，就说明它是普通应用**
/// （用户在该应用里用过哒哒）。于是：
///   - 加载了 → 普通应用，Ctrl+Space 该留给系统的中英切换，不接管
///   - 没加载 → 游戏 / 独占全屏 / 高权限程序，才走游戏通道
///
/// 这一条**同时覆盖管理员权限的游戏**：普通权限进程对高权限目标连模块快照都
/// 拿不到（`ERROR_PARTIAL_COPY`），按"没加载"处理 —— 而名单法对它们完全是盲的。
/// 不需要任何名单维护。
///
/// 代价：只在按下 Ctrl+Space 时调一次（一次模块快照，几十~几百微秒），
/// 不在打字热路径上。
unsafe fn foreground_has_our_tsf(pid: u32) -> bool {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, MODULEENTRY32W, TH32CS_SNAPMODULE,
    };
    let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) else {
        // 高权限/受保护进程 → 拿不到快照。这正是"该走游戏通道"的情形。
        return false;
    };
    let mut me = MODULEENTRY32W {
        dwSize: std::mem::size_of::<MODULEENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = false;
    if Module32FirstW(snap, &mut me).is_ok() {
        loop {
            let len = me.szModule.iter().position(|&c| c == 0).unwrap_or(me.szModule.len());
            let name = String::from_utf16_lossy(&me.szModule[..len]).to_lowercase();
            if name.starts_with("dada_tsf") {
                found = true;
                break;
            }
            if Module32NextW(snap, &mut me).is_err() {
                break;
            }
        }
    }
    let _ = windows::Win32::Foundation::CloseHandle(snap);
    found
}

/// 前台是不是「需要游戏通道」的程序。
///
/// 判据按优先级：① 查不到映像名（受保护/高权限）→ 走游戏通道；② 用户显式写进
/// 名单的强制走；③ 加载了我们的 TSF DLL 的就是普通应用（Ctrl+Space 该交给系统做
/// 中英切换）；④ 其余（含高权限游戏、独占全屏、从没用过哒哒的程序）都走游戏通道。
///
/// 【为什么不再用"全屏"判定】窗口化跑的游戏过不了它（天刀 1920x1200 只占屏幕
/// 75%），而全屏判据又不能放宽 —— 浏览器最大化 / F11 看视频都会误命中。
fn needs_game_channel(pid: u32, name: &str, has_tsf: bool) -> bool {
    if name.is_empty() {
        // 【v224】连映像名都拿不到（`OpenProcess`/`QueryFullProcessImageNameW` 被
        // 反作弊或更高完整性级别挡住）：这恰恰是**最需要**游戏通道的情形。
        // 旧实现这里直接 `return false` ⇒ Ctrl+Space 被当成普通应用放行，闸门永远
        // 开不了，用户看到的就是「这游戏里死活打不了字」，且毫无提示。
        return pid != 0;
    }
    if name == "explorer.exe" {
        return false;
    }
    if game_procs().iter().any(|p| p == name) {
        return true;
    }
    !has_tsf
}

/// 本进程是否以管理员身份运行。
///
/// 游戏通道（`WH_KEYBOARD_LL` + `SendInput`）受 **UIPI** 约束：引擎不是管理员时，
/// 高完整性级别的前台程序（部分游戏/带反作弊服务的游戏）的按键根本进不了钩子
/// —— 表现就是「Ctrl+Space 没反应、一个字也打不出」。桌面能用、游戏里不能用，
/// 基本就是权限问题，所以启动时把结论写进日志，排查时一眼看到。
fn is_elevated() -> bool {
    unsafe {
        let mut tok = Default::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).is_err() {
            return false;
        }
        let mut elev = TOKEN_ELEVATION::default();
        let mut ret = 0u32;
        let ok = GetTokenInformation(
            tok,
            TokenElevation,
            Some(&mut elev as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret,
        )
        .is_ok();
        let _ = CloseHandle(tok);
        ok && elev.TokenIsElevated != 0
    }
}

fn ctrl_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 }
}

fn alt_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 }
}

fn shift_down() -> bool {
    unsafe { (GetAsyncKeyState(0x10) as u16 & 0x8000) != 0 }
}

// ---------------------------------------------------------------- 钩子

unsafe extern "system" fn ll_key_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && lparam.0 != 0 {
        // 【v224】钩子内部一律兜住 panic。低级钩子跑在系统输入线程的调用栈上，
        // Rust 的 panic 穿过 `extern "system"` 边界 = 整个引擎进程被杀
        // （事件日志实测：dada_engine.exe / user32.dll / 0xc000041d，21:36 崩了两次）。
        // 引擎一死，桌面上所有窗口的输入法全部失效，游戏里更是彻底没救 ——
        // 一次坏按键不该换来「输入法整体消失」。
        stage(1);
        let decided = catch_unwind(AssertUnwindSafe(|| {
            let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
            // 只放行**自己**发的按键（魔数标记）；别人的注入键（自动化/测试脚本）照常处理
            let mine = kb.dwExtraInfo == DADA_INJECT_TAG;
            let is_down = wparam.0 == WM_KEYDOWN as usize || wparam.0 == WM_SYSKEYDOWN as usize;
            !mine && is_down && predecide(kb.vkCode)
        }));
        stage_done();
        match decided {
            Ok(true) => return LRESULT(1),
            Ok(false) => {}
            Err(_) => log::error!("[GameIME] hook panicked, key passed through"),
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// 钩子内的同步决策：true = 吞键（已入队），false = 放行
unsafe fn predecide(vkey: u32) -> bool {
    if !ENABLED.load(Ordering::SeqCst) {
        return false;
    }
    // ---------------- 未激活：一个键都不拦 ----------------
    //
    // 【v227】旧实现用 Ctrl+Space 开关游戏通道，用户明确否掉了：
    // Ctrl+Space 是系统的中英切换键，而且大量游戏把它绑成动作键 —— 我们一吞，
    // 游戏收不到这个组合，同时还顺手把通道打开，接下来的字母全被吃进输入法，
    // 体感就是「按一下 Ctrl+Space 整局操作都乱了」。
    //
    // 现在的规则：**未激活时任何键都原样透传**（Ctrl+Space、Tab、F1… 一个不动），
    // 进入输入态不靠专用热键，只跟着「用户本来就会按的 Enter」走 ——
    // 游戏里的聊天框普遍用 Enter 打开，Enter 我们不吞（游戏行为完全不变），
    // 只把它当成「接下来可能要打字」的信号，随后几秒内的字母才开始接管。
    if !GATE.load(Ordering::SeqCst) {
        return try_arm_or_engage(vkey);
    }
    let (_, name) = foreground_proc().unwrap_or((0, String::new()));
    // 切出游戏 → 立刻关闸并放行本键；空闲超时只在**没有组词**时才关。
    // 【v224】旧实现无脑 20s 关闸：用户打个括号想词 / 切回去看一眼就没了，
    // 下一个字母直接被当移动键，体感是"刚才明明能打字"。
    let same_proc = GATE_PROC
        .lock()
        .map(|g| g.as_deref().map(|p| p == name).unwrap_or(false))
        .unwrap_or(false);
    let idle_out = !COMPOSING.load(Ordering::SeqCst)
        && now_ms().saturating_sub(LAST_KEY_MS.load(Ordering::SeqCst)) > GATE_IDLE_MS;
    if !same_proc || idle_out {
        GATE.store(false, Ordering::SeqCst);
        if let Ok(mut g) = GATE_PROC.lock() {
            *g = None;
        }
        log::info!(
            "[GameIME] gate auto-off ({} proc={name})",
            if !same_proc { "proc-changed" } else { "idle" }
        );
        return false;
    }
    // Ctrl / Alt 组合键留给游戏
    //
    // 【v224】不再看 `ENGINE_ASCII`：会话是桌面共用的 sid=0，桌面上开成英文后
    // 这个标志会被写死成 true，而闸门内的字母在这里就被放行、根本走不到会话层，
    // 于是它**永远刷新不回来** —— 用户看到的就是「闸门开着却一个字都打不进」。
    // 游戏里要中文是明确诉求，开闸时统一强制中文（见 GATE_INIT_PENDING）。
    if ctrl_down() || alt_down() {
        return false;
    }
    if !is_input_key(vkey) {
        return false;
    }
    LAST_KEY_MS.store(now_ms(), Ordering::SeqCst);
    queue_key(vkey);
    wake();
    true
}

/// 可输入键：字母 / 数字 / 编辑与标点键。闸门内外共用同一套判定，
/// 避免两处各写一份后逐渐跑偏。
fn is_input_key(vkey: u32) -> bool {
    (0x41..=0x5A).contains(&vkey)
        || (0x30..=0x39).contains(&vkey)
        || matches!(
            vkey,
            0x20 | 0x08 | 0x0D | 0x1B | 0xBD | 0xBB | 0xBE | 0xBC | 0xBA | 0xDE | 0xDB | 0xDD
                | 0xDC | 0xBF
        )
}

fn queue_key(vkey: u32) {
    if let Ok(mut q) = KEY_Q.lock() {
        if q.len() < 64 {
            q.push_back(vkey);
        }
    }
}

/// 唤醒消息线程去排空按键队列
fn wake() {
    let h = UI_HWND.load(Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_DRAIN_KEYS, WPARAM(0), LPARAM(0));
        }
    }
}

fn armed() -> bool {
    let t = ARM_MS.load(Ordering::SeqCst);
    t != 0 && now_ms().wrapping_sub(t) <= ARM_WINDOW_MS
}

/// 进入输入态：锁进程 + 置初始化标志（强制中文、清桌面残留组词）+ 唤醒消息线程
unsafe fn engage(name: &str, pid: u32) {
    GATE.store(true, Ordering::SeqCst);
    GATE_INIT_PENDING.store(true, Ordering::SeqCst);
    if let Ok(mut g) = GATE_PROC.lock() {
        *g = Some(name.to_string());
    }
    ARM_MS.store(0, Ordering::SeqCst);
    log::info!("[GameIME] auto-engage (typing after Enter) proc={name} pid={pid}");
    wake();
}

/// 未激活状态下**唯一**会做的事：Enter 布防、字母自动进入输入态。
/// 返回值 true = 本键已被吞（已进入输入态并入队）。
///
/// 为什么用 Enter 而不是热键：游戏里开聊天框本来就是按 Enter，这一下我们**不吞**
/// （游戏行为完全不变），只把它当作"接下来可能要打字"的意图信号。
/// 布防期内如果第一个键不是字母/数字（标点、Esc、空格…），一律判定为
/// "用户其实在操作游戏" ⇒ 撤销布防、整段透传，不会出现"只吃半个词"的乱象。
unsafe fn try_arm_or_engage(vkey: u32) -> bool {
    // 【性能】这是全系统每个按键的必经之路（GameMode 开着但没在打字时）。
    // 绝大多数情况只是两次原子读就返回，不能在这里调 GetAsyncKeyState /
    // OpenProcess —— 那会让桌面上每一次敲键都变慢。
    let is_enter = vkey == VK_RETURN.0 as u32;
    if !is_enter && !armed() {
        return false;
    }

    // Ctrl / Alt 组合永远留给游戏（Ctrl+Space 也走这条，完全透传）
    if ctrl_down() || alt_down() {
        return false;
    }

    if is_enter {
        let (pid, name) = foreground_proc().unwrap_or((0, String::new()));
        let has_tsf = pid != 0 && foreground_has_our_tsf(pid);
        if needs_game_channel(pid, &name, has_tsf) {
            ARM_MS.store(now_ms().max(1), Ordering::SeqCst);
            log::info!(
                "[GameIME] armed by Enter proc={name} pid={pid} ({}ms 内的字母进入输入态)",
                ARM_WINDOW_MS
            );
        } else {
            ARM_MS.store(0, Ordering::SeqCst);
        }
        // Enter 一律透传：游戏该开聊天框就开，我们只借这个时机布防
        return false;
    }

    if !armed() {
        return false;
    }

    // 第一个键必须是字母/数字才算"开始打字"；其它键撤销布防
    let plain_letter = (0x41..=0x5A).contains(&vkey) || (0x30..=0x39).contains(&vkey);
    if !plain_letter {
        ARM_MS.store(0, Ordering::SeqCst);
        return false;
    }

    let (pid, name) = foreground_proc().unwrap_or((0, String::new()));
    let has_tsf = pid != 0 && foreground_has_our_tsf(pid);
    if !needs_game_channel(pid, &name, has_tsf) {
        ARM_MS.store(0, Ordering::SeqCst);
        return false;
    }
    engage(&name, pid);
    LAST_KEY_MS.store(now_ms(), Ordering::SeqCst);
    queue_key(vkey);
    true
}

// ---------------------------------------------------------------- 对外入口

/// 启动游戏输入通道线程。`handler` 由引擎提供（锁住 Engine 调 `handle`），
/// 这样本模块不依赖引擎内部结构，也不需要第二份词库。
pub fn spawn<F>(mut handler: F)
where
    F: FnMut(TsfRequest) -> TsfResponse + Send + 'static,
{
    std::thread::spawn(move || unsafe {
        // 崩溃定位：先装兜底异常过滤器，再建窗口/装钩子
        SetUnhandledExceptionFilter(Some(crash_filter));
        let mut ui = GameUi::new();
        if ui.hwnd.is_invalid() {
            log::error!("[GameIME] 候选窗创建失败，通道未启动");
            return;
        }
        UI_HWND.store(ui.hwnd.0 as isize, Ordering::SeqCst);
        let _ = SetTimer(ui.hwnd, TIMER_ID, TIMER_MS, None);

        let hinst = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
        let mut hook: Option<HHOOK> = None;

        // 首次按配置装钩子
        ENABLED.store(reg_dword("GameMode").unwrap_or(0) != 0, Ordering::SeqCst);
        // 【v224】权限自查：不是管理员时，高完整性级别的前台程序按键进不了钩子，
        // 「桌面能打、游戏里打不了」的根因往往就是这个。结论写进日志备查。
        let elevated = is_elevated();
        if ENABLED.load(Ordering::SeqCst) && !elevated {
            log::warn!(
                "[GameIME] NOT ELEVATED: 高权限/带反作弊的游戏里将无法接管按键（请用计划任务 DadaIME Engine 启动）"
            );
        }
        if ENABLED.load(Ordering::SeqCst) {
            match SetWindowsHookExW(WINDOWS_HOOK_ID(13), Some(ll_key_proc), hinst, 0) {
                Ok(h) => {
                    hook = Some(h);
                    log::info!(
                        "[GameIME] WH_KEYBOARD_LL installed, elevated={elevated}, procs={:?}",
                        game_procs()
                    );
                }
                Err(e) => log::error!("[GameIME] SetWindowsHookEx FAILED: {e:?}"),
            }
        } else {
            log::info!("[GameIME] GameMode=0, 钩子未安装");
        }

        let mut last_cfg_check = now_ms();
        let mut msg = MSG::default();
        loop {
            let r = GetMessageW(&mut msg, HWND(std::ptr::null_mut()), 0, 0);
            if r.0 <= 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            let _ = DispatchMessageW(&msg);

            // 定时器消息在 GameUi 的 wnd_proc 里只负责唤醒；配置检查放这里，
            // 避免在 wnd_proc 里装/卸钩子（同线程允许，但集中一处更好排查）
            if msg.message == WM_TIMER && msg.hwnd == ui.hwnd {
                // 【v343】残留候选窗治理（用户截图：切回游戏/桌面后，两排候选还压在
                // 画面上，不点不消失）。这个窗是 WS_EX_TOPMOST + 不激活的，一旦亮着
                // 就永远是最上层，唯一的收拾机会就在这里（1.5s 一跳的定时器）：
                //   · 闸门已经关了（Esc/回车/空闲/GameMode 关了）——没人会再管它；
                //   · 或者前台已经不是开闸时锁定的那款游戏（Alt-Tab 走了）。
                // 只在**窗口真的可见**时才付这几次系统调用的钱，平时零成本。
                if IsWindowVisible(ui.hwnd).as_bool() {
                    let gate_on = GATE.load(Ordering::SeqCst);
                    let engaged = GATE_PROC
                        .lock()
                        .map(|g| g.clone())
                        .unwrap_or(None);
                    let fg_same = match (&engaged, foreground_proc()) {
                        (Some(g), Some((_, name))) => *g == name,
                        _ => false,
                    };
                    if !gate_on || !fg_same {
                        ui.hide();
                        log::info!(
                            "[GameIME] v343 cand hidden (gate_on={gate_on} same_proc={fg_same})"
                        );
                    }
                }
                if now_ms().saturating_sub(last_cfg_check) >= TIMER_MS {
                    last_cfg_check = now_ms();
                    // 提示逻辑已按用户要求整体移除；定时器只做配置检查
                    let now_on = reg_dword("GameMode").unwrap_or(0) != 0;
                    if now_on != ENABLED.load(Ordering::SeqCst) {
                        ENABLED.store(now_on, Ordering::SeqCst);
                        if now_on && hook.is_none() {
                            if let Ok(h) =
                                SetWindowsHookExW(WINDOWS_HOOK_ID(13), Some(ll_key_proc), hinst, 0)
                            {
                                hook = Some(h);
                                log::info!("[GameIME] 钩子已安装（GameMode 开启）");
                            }
                        } else if !now_on {
                            if let Some(h) = hook.take() {
                                let _ = UnhookWindowsHookEx(h);
                            }
                            GATE.store(false, Ordering::SeqCst);
                            ui.hide();
                            log::info!("[GameIME] 钩子已卸载（GameMode 关闭）");
                        }
                    }
                }
                continue;
            }
            if msg.message == WM_DRAIN_KEYS {
                // 【v224】开闸首帧：强制中文 + 清掉桌面残留组词。
                // 会话是桌面共用 sid=0，桌面上打了一半的拼音 / 英文模式会原封不动
                // 带进游戏，第一次输入就变成乱码或被直接放行。
                if GATE_INIT_PENDING.swap(false, Ordering::SeqCst) {
                    stage(2);
                    let _ = handler(TsfRequest::SetAsciiMode { sid: 0, ascii: false });
                    let _ = handler(TsfRequest::Reset { sid: 0 });
                    ENGINE_ASCII.store(false, Ordering::SeqCst);
                    COMPOSING.store(false, Ordering::SeqCst);
                    stage_done();
                    log::info!("[GameIME] gate init: ascii=false, composition cleared");
                }
                let keys: Vec<u32> = KEY_Q
                    .lock()
                    .map(|mut q| q.drain(..).collect())
                    .unwrap_or_default();
                for vk in keys {
                    // 单个按键处理失败不能拖死整条通道（panic 会走到这里）
                    if catch_unwind(AssertUnwindSafe(|| handle_key(vk, &mut handler, &mut ui)))
                        .is_err()
                    {
                        log::error!("[GameIME] handle_key panicked, vk={vk} dropped");
                        COMPOSING.store(false, Ordering::SeqCst);
                        let _ = handler(TsfRequest::Reset { sid: 0 });
                    }
                }
            }
        }
        if let Some(h) = hook.take() {
            let _ = UnhookWindowsHookEx(h);
        }
    });
}

fn handle_key<F>(vkey: u32, handler: &mut F, ui: &mut GameUi)
where
    F: FnMut(TsfRequest) -> TsfResponse,
{
    let ch = vkey_to_char(vkey, shift_down());
    stage(3);
    let resp = handler(TsfRequest::KeyDown {
        sid: 0,
        vkey,
        ch,
        ctrl: false,
        shift: false,
        alt: false,
    });
    stage_done();
    ENGINE_ASCII.store(resp.ascii_mode, Ordering::SeqCst);
    COMPOSING.store(resp.composing, Ordering::SeqCst);
    if !resp.commit_text.is_empty() {
        stage(4);
        send_unicode(&resp.commit_text);
        stage_done();
    }
    stage(5);
    ui.update(&resp);
    stage_done();

    if vkey == VK_RETURN.0 as u32 || vkey == VK_ESCAPE.0 as u32 {
        // 【v224】Enter / Esc 必须**永远**透传给游戏。
        // 旧实现只在「本次有上屏文本」时才补发一个回车 ⇒ 聊天框里按 Enter 发不出去
        // （消息卡在输入框里，用户以为输入法坏了）；Esc 被吞掉 ⇒ 聊天框关不掉。
        // 上屏文本已经由 send_unicode 送过了，这里补的只是「回车/取消」这个动作。
        send_vk(vkey);
        ui.hide();
        GATE.store(false, Ordering::SeqCst);
        COMPOSING.store(false, Ordering::SeqCst);
        if let Ok(mut g) = GATE_PROC.lock() {
            *g = None;
        }
        log::info!("[GameIME] gate closed by enter/esc, key forwarded");
        return;
    }

    // 【v228】引擎没接管这个键（`handled=false`）⇒ 必须把键原样还给游戏。
    //
    // TSF 侧这个标志的语义是「本键我不处理，放行给应用」（见 dada-tsf 里
    // `if !resp.handled { ... return false }`）。可游戏通道**没有"放行"这条路**：
    // 低级钩子早就把这个键吞掉了（返回 1），键到这儿如果也不补发，就等于凭空消失。
    // 用户实测的两个症状都出自这里：
    //   · 数字键 —— 拼音缓冲为空且没有候选时引擎不接管 ⇒ 游戏里一个数字都打不出来；
    //   · 退格   —— 拼音缓冲为空时同样不接管 ⇒ 删不掉聊天框里已经上屏的字。
    // （空格、`-`、`=` 等也是同一批：只要引擎说没处理，就必须还回去。）
    //
    // 用原始 vk 而不是字符补发：shift 状态、键盘布局、游戏的 keydown 逻辑都跟
    // 用户亲手按的那一下完全一致；注入键带 DADA_INJECT_TAG，钩子会认出来并放行，
    // 不会自己吞自己造成死循环。
    if !resp.handled && resp.commit_text.is_empty() {
        if !PASSTHROUGH_LOGGED.swap(true, Ordering::SeqCst) {
            log::info!(
                "[GameIME] passthrough active: engine left vk=0x{vkey:02X} to the app, replaying it to the game"
            );
        } else {
            log::debug!("[GameIME] engine passed key through, replay vk=0x{vkey:02X}");
        }
        send_vk(vkey);
    }
}

/// vkey → 字符（与 `predecide` 的接管集合一致）
fn vkey_to_char(vkey: u32, shift: bool) -> char {
    if (0x41..=0x5A).contains(&vkey) {
        let c = (b'a' + (vkey - 0x41) as u8) as char;
        return if shift { c.to_ascii_uppercase() } else { c };
    }
    const TABLE: &[(u32, char, char)] = &[
        (0x20, ' ', ' '),
        (0xBE, '.', '>'),
        (0xBC, ',', '<'),
        (0xBA, ';', ':'),
        (0xDE, '\'', '"'),
        (0xDB, '[', '{'),
        (0xDD, ']', '}'),
        (0xDC, '\\', '|'),
        (0xBF, '/', '?'),
        (0xBD, '-', '_'),
        (0xBB, '=', '+'),
    ];
    for (vk, plain, shifted) in TABLE {
        if *vk == vkey {
            return if shift { *shifted } else { *plain };
        }
    }
    if (0x30..=0x39).contains(&vkey) {
        return if shift {
            match vkey {
                0x31 => '!',
                0x32 => '@',
                0x33 => '#',
                0x34 => '$',
                0x35 => '%',
                0x36 => '^',
                0x37 => '&',
                0x38 => '*',
                0x39 => '(',
                _ => ')',
            }
        } else {
            (b'0' + (vkey - 0x30) as u8) as char
        };
    }
    '\0'
}

/// 以 Unicode 按键注入整段文本（不依赖键盘布局，中文/emoji 均可）
fn send_unicode(text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.is_empty() {
        return;
    }
    let mut inputs: Vec<INPUT> = Vec::with_capacity(units.len() * 2);
    for u in units {
        for up in [false, true] {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: u,
                        dwFlags: KEYBD_EVENT_FLAGS(
                            KEYEVENTF_UNICODE.0 | if up { KEYEVENTF_KEYUP.0 } else { 0 },
                        ),
                        time: 0,
                        dwExtraInfo: DADA_INJECT_TAG,
                    },
                },
            });
        }
    }
    unsafe {
        let n = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        // 【v224】SendInput 被 UIPI / 反作弊挡住时返回 0，上屏就"没反应"。
        // 旧实现丢返回值 ⇒ 用户说"候选出来了但字打不进去"，日志里啥也没有。
        if n != inputs.len() as u32 {
            log::error!(
                "[GameIME] SendInput(unicode) blocked: sent={n}/{} chars={}",
                inputs.len(),
                text.chars().count()
            );
        }
    }
}

fn send_vk(vk: u32) {
    let mut inputs: Vec<INPUT> = Vec::with_capacity(2);
    for up in [false, true] {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk as u16),
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(if up { KEYEVENTF_KEYUP.0 } else { 0 }),
                    time: 0,
                    dwExtraInfo: DADA_INJECT_TAG,
                },
            },
        });
    }
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

// ---------------------------------------------------------------- 候选窗

/// 游戏候选窗：置顶、不激活、点击穿透，画在前台窗口底部居中。
///
/// 【为何不复用 dada-tsf 的候选窗】那是 cdylib crate，ime-core 不能反向依赖它
/// （会成环）；游戏里只需要「组字串 + 一行候选」，200 行 GDI 足够。
struct GameUi {
    hwnd: HWND,
    state: std::sync::Arc<Mutex<UiState>>,
}

#[derive(Clone, Default)]
struct UiState {
    preedit: String,
    candidates: Vec<String>,
    highlight: usize,
}

const UI_CLASS: &str = "DadaGameCandWnd";

impl GameUi {
    fn new() -> Self {
        let state = std::sync::Arc::new(Mutex::new(UiState::default()));
        let state2 = state.clone();
        let hwnd = unsafe {
            let hinst = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
            let cls: Vec<u16> = UI_CLASS.encode_utf16().chain(std::iter::once(0)).collect();
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(ui_proc),
                    hInstance: hinst,
                    lpszClassName: PCWSTR(cls.as_ptr()),
                    ..Default::default()
                };
                let _ = RegisterClassExW(&wc);
            });
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                PCWSTR(cls.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                10,
                10,
                HWND(std::ptr::null_mut()),
                HMENU(std::ptr::null_mut()),
                hinst,
                Some(Box::into_raw(Box::new(state2)) as *const _),
            )
            .unwrap_or_default()
        };
        Self { hwnd, state }
    }

    fn hide(&self) {
        unsafe {
            if !self.hwnd.is_invalid() {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    fn update(&self, resp: &TsfResponse) {
        if resp.preedit.is_empty() && resp.candidates.is_empty() {
            self.hide();
            return;
        }
        if let Ok(mut s) = self.state.lock() {
            s.preedit = resp.preedit.clone();
            s.candidates = resp.candidates.clone();
            s.highlight = resp.highlight.min(resp.candidates.len().saturating_sub(1));
        }
        if self.hwnd.is_invalid() {
            return;
        }
        unsafe {
            self.place();
            let _ = InvalidateRect(self.hwnd, None, true);
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
    }

    /// 位置：前台窗口客户区底部居中（聊天框一般在那附近），并抬回屏内
    unsafe fn place(&self) {
        let mut rc = RECT::default();
        let (w, h) = (640, 78);
        let fg = GetForegroundWindow();
        if !fg.is_invalid() && GetClientRect(fg, &mut rc).is_ok() {
            let mut tl = windows::Win32::Foundation::POINT {
                x: (rc.right - rc.left) / 2,
                y: rc.bottom,
            };
            let _ = ClientToScreen(fg, &mut tl);
            let x = (tl.x - w / 2).max(0);
            let y = (tl.y - h - 120).max(0);
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            return;
        }
        let _ = SetWindowPos(
            self.hwnd,
            HWND_TOPMOST,
            400,
            600,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

unsafe extern "system" fn ui_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // 【v224】窗口过程同样不能放 panic 出去（GDI 路径 + 裸指针，AV/panic 都会
    // 变成 `0xc000041d` 把整个引擎干掉）。真出事就画白/吞掉这条消息，进程活着。
    match catch_unwind(AssertUnwindSafe(|| ui_proc_inner(hwnd, msg, wparam, lparam))) {
        Ok(r) => r,
        Err(_) => {
            log::error!("[GameIME] ui_proc panicked, msg=0x{msg:X}");
            LRESULT(0)
        }
    }
}

unsafe fn ui_proc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const CREATESTRUCTW;
        let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
        return LRESULT(1);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const std::sync::Arc<Mutex<UiState>>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    match msg {
        WM_PAINT => {
            stage(6);
            let st = (*ptr).lock().map(|s| s.clone()).unwrap_or_default();
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut full = RECT::default();
            let _ = GetClientRect(hwnd, &mut full);
            paint(hdc, &full, &st);
            let _ = EndPaint(hwnd, &ps);
            stage_done();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER => {
            // 只回传给主循环做配置检查（见 spawn 里的 msg.message == WM_TIMER 分支）
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DESTROY => {
            drop(Box::from_raw(ptr as *mut std::sync::Arc<Mutex<UiState>>));
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// DrawTextW / GetTextExtentPoint32W 的安全包装：**空串一律不调**。
///
/// 【为什么必须跳过（v224 崩溃根因）】windows-rs 对这两个 API 的封装是
/// `f(hdc, text.as_ptr(), text.len(), ...)`。空 `Vec<u16>` 的 `as_ptr()`
/// **不是空指针**，而是 `NonNull::dangling()` —— u16 的对齐值 **0x2**。
/// 而 user32 的 DrawText 即使 `cchText == 0` 也会解引用 `lpchtext`
/// （读它判断有没有内容），于是变成「访问违例 reading 0x2」，
/// 异常发生在 user32 内部（本次定位：`user32 + 0x24702`，正好在 `DrawTextW`
/// 里），再被 Windows 包装成 `0xC000041d`，整个引擎进程**直接消失**。
///
/// 触发条件在游戏通道里非常常见：`GameUi::update()` 只在「组字串和候选都为空」
/// 时才隐藏窗口，所以「候选还在、组字串已被清空」的响应（选字/上屏后的重绘）
/// 会拿着空 preedit 去画 —— 玩家打得越多崩得越密，表现为"游戏里动不动就打不了字"，
/// 而且引擎一死，桌面输入法也一起没了。
///
/// 内存 DC 上同样的参数复现不出来，就是因为那里每次传的都是真缓冲区
/// （见 `_repro_dangling.py`：`cch=0 + ptr=0x2` 立即 AV，`cch=0 + NULL` 反而没事）。
unsafe fn draw_text(hdc: HDC, text: &mut [u16], rc: &mut RECT, flags: DRAW_TEXT_FORMAT) -> i32 {
    if text.is_empty() {
        return 0;
    }
    DrawTextW(hdc, text, rc, flags)
}

/// 同上：空串直接返回 (0, 0)，不碰 GDI。
unsafe fn text_extent(hdc: HDC, text: &[u16]) -> SIZE {
    if text.is_empty() {
        return SIZE::default();
    }
    let mut sz = SIZE::default();
    let _ = GetTextExtentPoint32W(hdc, text, &mut sz);
    sz
}

unsafe fn paint(hdc: HDC, rc: &RECT, st: &UiState) {
    // 与 PC 候选窗夜间配色一致（用户当前配色 dada_endfield）
    let bg = COLORREF(0x002F2623);
    let fg = COLORREF(0x00D4CCC8);
    let hl = COLORREF(0x00288CF2);
    let comment = COLORREF(0x0090827A);
    stage(61); // CreateSolidBrush + FillRect
    let b = CreateSolidBrush(bg);
    let _ = FillRect(hdc, rc, b);
    let _ = DeleteObject(HGDIOBJ(b.0));
    let _ = SetBkMode(hdc, TRANSPARENT);

    let face: Vec<u16> = "Microsoft YaHei UI"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let font = CreateFontW(
        -18, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET.0 as u32, OUT_DEFAULT_PRECIS.0 as u32,
        CLIP_DEFAULT_PRECIS.0 as u32, CLEARTYPE_QUALITY.0 as u32,
        (FF_DONTCARE.0 as u32) | (DEFAULT_PITCH.0 as u32),
        PCWSTR(face.as_ptr()),
    );
    let bold = CreateFontW(
        -20, 0, 0, 0, 700, 0, 0, 0, DEFAULT_CHARSET.0 as u32, OUT_DEFAULT_PRECIS.0 as u32,
        CLIP_DEFAULT_PRECIS.0 as u32, CLEARTYPE_QUALITY.0 as u32,
        (FF_DONTCARE.0 as u32) | (DEFAULT_PITCH.0 as u32),
        PCWSTR(face.as_ptr()),
    );
    stage(62); // CreateFontW + SelectObject
    let old = SelectObject(hdc, HGDIOBJ(font.0));

    let _ = SetTextColor(hdc, comment);
    let mut pre: Vec<u16> = st.preedit.encode_utf16().collect();
    let mut r1 = RECT { left: 14, top: 6, right: rc.right - 230, bottom: 34 };
    stage(63); // DrawTextW preedit
    let _ = draw_text(hdc, &mut pre, &mut r1, DT_LEFT | DT_SINGLELINE | DT_NOPREFIX);
    let mut tip: Vec<u16> = "游戏输入 · Enter 发送 / Esc 关闭".encode_utf16().collect();
    let mut r1b = RECT { left: rc.right - 240, top: 6, right: rc.right - 12, bottom: 34 };
    stage(64); // DrawTextW tip
    let _ = draw_text(hdc, &mut tip, &mut r1b, DT_RIGHT | DT_SINGLELINE | DT_NOPREFIX);

    let _ = SelectObject(hdc, HGDIOBJ(bold.0));
    let mut x = 14;
    for (i, c) in st.candidates.iter().take(9).enumerate() {
        let label = format!("{}.{}", (i + 1) % 10, c);
        let wide: Vec<u16> = label.encode_utf16().collect();
        stage(65); // GetTextExtentPoint32W
        let sz = text_extent(hdc, &wide);
        if x + sz.cx > rc.right - 14 {
            break;
        }
        if i == st.highlight {
            let br = CreateSolidBrush(hl);
            let pill = RECT { left: x - 4, top: 38, right: x + sz.cx + 4, bottom: 70 };
            let _ = FillRect(hdc, &pill, br);
            let _ = DeleteObject(HGDIOBJ(br.0));
            let _ = SetTextColor(hdc, COLORREF(0x00FFFFFF));
        } else {
            let _ = SetTextColor(hdc, fg);
        }
        let mut txt: Vec<u16> = label.encode_utf16().collect();
        let mut rr = RECT { left: x, top: 40, right: x + sz.cx + 4, bottom: 68 };
        stage(66); // DrawTextW candidate
        let _ = draw_text(hdc, &mut txt, &mut rr, DT_LEFT | DT_SINGLELINE | DT_NOPREFIX);
        x += sz.cx + 14;
    }
    let _ = SelectObject(hdc, old);
    let _ = DeleteObject(HGDIOBJ(font.0));
    let _ = DeleteObject(HGDIOBJ(bold.0));
}
