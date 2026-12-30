//! TSF 鏂囨湰鏈嶅姟鏍稿績锛圧ust 閲嶅啓锛岃摑鍥?WeaselTSF锛?
//!
//! 鏋舵瀯锛歞ada_tsf.dll 娉ㄥ叆 app 杩涚▼ 鈫?閿洏浜嬩欢 鈫?鏈湴 TCP 鈫?DadaEngine daemon
//! 锛堟寔鏈夎嚜鐮?DecoderSession + 璇嶅簱锛夆啋 瑙ｇ爜鍝嶅簲 鈫?缁勮瘝/鍊欓€夌獥娓叉煋銆?
//! 瑙ｇ爜涓庡€欓€夊叏閮ㄥ湪 daemon锛屽洜姝ゃ€屾洿鏂板厤閲嶅惎銆嶅ぉ鐒舵垚绔嬶紙鏇存柊 daemon 鍗冲彲锛夈€?

use crate::cand_window::{CandidateState, CandidateWindow};
use ime_core::tsf_proto::*;
use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::mem::ManuallyDrop;
// 【v385】IPC 已从固定 TCP 5557 迁到按登录会话命名的命名管道
use ime_core::pipe_io::PipeStream;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicIsize, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::os::windows::process::CommandExt;
use windows::core::{implement, ComObject, Interface, IUnknown, IUnknownImpl, GUID, Ref, Result, BOOL};
use windows::Win32::Foundation::{HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleExW, GetModuleHandleW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetAsyncKeyState, GetKeyboardState, VIRTUAL_KEY, VK_CAPITAL, VK_CONTROL,
    VK_MENU, VK_SHIFT, VK_LSHIFT, VK_RSHIFT,
};
use windows::Win32::UI::TextServices::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::{VT_DISPATCH, VT_UNKNOWN};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, GetCurrentThreadId, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId,
    SetWindowsHookExW, CallNextHookEx, KBDLLHOOKSTRUCT, GetMessageW, TranslateMessage,
    DispatchMessageW, WINDOWS_HOOK_ID, HHOOK, MSG, HC_ACTION, WM_KEYDOWN, WM_SYSKEYDOWN,
    UnhookWindowsHookEx, PeekMessageW, PM_NOREMOVE, PostThreadMessageW,
    GetGUIThreadInfo, GetClassNameW, GetWindowLongW, GUITHREADINFO, GWL_STYLE,
};

// 【v385】原 `127.0.0.1:5557` 已废弃：IPC 改走按登录会话命名的命名管道
// （`\\.\pipe\dada_ime_engine_s<sid>`，名字由 ime_core::pipe_io 生成）。
/// 【v191】连接超时。此前连接无超时，实测最坏 2040ms，
/// 而它跑在 TSF 回调（宿主 UI 线程）上 → 打不出字 + 应用卡死。压到 60ms 兜住。
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(60);
/// 最近一次 TCP 连接尝试时刻（ms），用于失败后的退避限频
static LAST_CONNECT_TRY_MS: AtomicU64 = AtomicU64::new(0);
/// 连续连接失败次数，用于指数退避（封顶 3 → 1200ms）
/// 【v234】进程级单一 socket：同一进程的所有 TIP 实例共用同一条连接。
///
/// 根因（实测证据）：`cur_sid() = (pid<<32)|tid` 只到**线程**粒度。同一线程里若有
/// 多个 TIP 实例（每个文档一个），它们拿到**同一个 sid**，却各自持有一条 socket。
/// 引擎是「一个连接一条线程 + 共享会话锁」，于是同一会话的按键被两条线程并发处理，
/// 落库顺序由抢锁决定而不是发送顺序 —— 日志实测 `z,h,e,z,h,o,n,g` 变成
/// `z h e h z o n g`（preedit=`zhe hzong`，两键间隔仅 15ms），紧接着这条切不出拼音的
/// 乱码串又被「英文直输」当成英文单词整条上屏，用户看到的就是「打一半突然乱套」。
/// 改成进程级单连接后：同线程内的请求严格按调用顺序串行，跨线程本就是不同 sid，互不干扰。
static CONN: std::sync::Mutex<Option<PipeStream>> = std::sync::Mutex::new(None);

/// 【A2】当前上下文是否已被判定为敏感输入框（密码/私有/PIN）。
/// 只用于日志去重；实际真假每次按键按当前 ITfContext 重新读取。
static SENSITIVE_CTX_ACTIVE: AtomicBool = AtomicBool::new(false);
/// 【v403】OnTestKeyDown → OnKeyDown 的敏感探测结果缓存：
/// msctf 对同一个键通常先调 OnTestKeyDown 再调 OnKeyDown，旧实现在两处各做一次
/// `RequestEditSession(TF_ES_READ|TF_ES_SYNC)` 同步编辑会话，正常打字每个键平白
/// 多一次跨线程往返。这里把同一键（80ms 内）的结果带给 OnKeyDown；只有宿主跳过
/// OnTestKeyDown 时 OnKeyDown 才自己探测（原来的兜底语义保留）。
static LAST_GUARD_MS: AtomicU64 = AtomicU64::new(0);
static LAST_GUARD_VKEY: AtomicU64 = AtomicU64::new(0);
static LAST_GUARD_HIT: AtomicBool = AtomicBool::new(false);
/// 只读 InputScope 探测失败时的日志限频（避免宿主拒绝同步会话时每个键刷日志）。
static LAST_SCOPE_FAIL_LOG_MS: AtomicU64 = AtomicU64::new(0);

/// 从一次只读编辑会话里读取当前选区的 InputScope。命中密码/私有/PIN 返回 true。
/// 任何 API 失败都按「普通输入框」处理，避免误伤正常打字。
unsafe fn input_scope_is_sensitive(ctx: &ITfContext, ec: u32) -> bool {
    let Ok(prop) = ctx.GetProperty(&GUID_PROP_INPUTSCOPE) else {
        return false;
    };
    let mut sel: [TF_SELECTION; 1] = [std::mem::zeroed()];
    let mut fetched = 0u32;
    if ctx.GetSelection(ec, 0, &mut sel, &mut fetched).is_err() || fetched == 0 {
        return false;
    }
    let Some(range) = (*sel[0].range).clone() else {
        return false;
    };
    let Ok(var) = prop.GetValue(ec, &range) else {
        return false;
    };
    let vt = var.Anonymous.Anonymous.vt;
    if vt != VT_UNKNOWN && vt != VT_DISPATCH {
        return false;
    }
    let Some(unk) = var.Anonymous.Anonymous.Anonymous.punkVal.as_ref() else {
        return false;
    };
    let Ok(scope) = unk.cast::<ITfInputScope>() else {
        return false;
    };
    let mut raw: *mut InputScope = std::ptr::null_mut();
    let mut count = 0u32;
    if scope.GetInputScopes(&mut raw, &mut count).is_err() || raw.is_null() {
        return false;
    }
    let hit = std::slice::from_raw_parts(raw, count as usize)
        .iter()
        .any(|s| matches!(s.0, 31 | 61 | 65 | 66)); // IS_PASSWORD/PRIVATE/ALPHANUMERIC_PIN(_SET)
    CoTaskMemFree(Some(raw as *const core::ffi::c_void));
    hit
}

/// 传统 Win32 密码框兜底：有些宿主/旧程序不给密码 Edit 设置 InputScope。
/// 只认系统 Edit / RichEdit 控件且带 ES_PASSWORD(0x20) 样式，避免误伤普通控件。
fn legacy_focus_is_password() -> bool {
    unsafe {
        let mut g = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(GetCurrentThreadId(), &mut g).is_err()
            || g.hwndFocus.0.is_null()
        {
            return false;
        }
        let style = GetWindowLongW(g.hwndFocus, GWL_STYLE) as u32;
        if style & 0x20 == 0 {
            return false;
        }
        let mut buf = [0u16; 32];
        let n = GetClassNameW(g.hwndFocus, &mut buf);
        if n <= 0 {
            return false;
        }
        let cls = String::from_utf16_lossy(&buf[..n as usize]).to_ascii_lowercase();
        cls == "edit" || cls.starts_with("richedit")
    }
}

/// 在当前 context 上发起一次同步只读编辑会话，探测敏感输入框。
fn context_is_sensitive(ctx: &ITfContext) -> bool {
    if legacy_focus_is_password() {
        return true;
    }
    let hit = Arc::new(AtomicBool::new(false));
    let hit2 = hit.clone();
    let ctx2 = ctx.clone();
    let edit: ComObject<EditSession> = EditSession(RefCell::new(Box::new(move |ec| {
        if unsafe { input_scope_is_sensitive(&ctx2, ec) } {
            hit2.store(true, Ordering::SeqCst);
        }
    })))
    .into();
    let edit: ITfEditSession = edit.to_interface();
    let tid = current_tsf()
        .map(|t| t.client_id.load(Ordering::SeqCst))
        .unwrap_or(0);
    if let Err(e) = unsafe { ctx.RequestEditSession(tid, &edit, TF_ES_READ | TF_ES_SYNC) } {
        let now = now_ms();
        let last = LAST_SCOPE_FAIL_LOG_MS.load(Ordering::Relaxed);
        if now.saturating_sub(last) > 5000 {
            LAST_SCOPE_FAIL_LOG_MS.store(now, Ordering::Relaxed);
            dlog(&format!("input scope read REJECTED hr=0x{:08X}", e.code().0 as u32));
        }
        return false;
    }
    hit.load(Ordering::SeqCst)
}

/// 【v285】超时未确认按键的本地重放 —— Marvis「首字母凭空消失 / 裸拼音上屏」根治。
///
/// 引擎是「一条连接一条线程 + 共享会话全局锁」（dada_engine.rs:handle_client）。
/// DLL 的 200ms 读超时只是**放弃等待**，那条 KeyDown 仍可能已被引擎收到、
/// 或稍后抢到锁再处理。旧逻辑（v237）超时后立刻用**另一条短连接**补发 Reset，
/// 于是 Reset 与那条未确认的 KeyDown 抢同一把全局锁，谁先到完全不确定：
/// 实测 11-14 05:29:03 打「图片」，T 超时 → Reset 抢先 → 引擎缓冲里只剩 `upian`
/// → 空格把裸拼音上屏 → 用户连按 5 次退格重打。
///
/// 现在：KeyDown 超时时**不发任何异步 Reset**，把「本轮组词的完整字母序列」
/// 留在本地；下一键用**同一条连接按序**发 `Reset → 重放字母 → 当前键`。
/// Reset 让重放幂等（引擎哪怕已经处理过旧键也会先清空），同连接串行保证顺序。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct KeyStroke {
    vkey: u32,
    ch: char,
    ctrl: bool,
    shift: bool,
    alt: bool,
}

impl KeyStroke {
    fn into_request(self, sid: u64) -> TsfRequest {
        TsfRequest::KeyDown {
            sid,
            vkey: self.vkey,
            ch: self.ch,
            ctrl: self.ctrl,
            shift: self.shift,
            alt: self.alt,
        }
    }
    fn is_plain_letter(self) -> bool {
        self.ch.is_ascii_alphabetic() && !self.ctrl && !self.alt
    }
}

/// 超时窗口 / 单帧 / 整批预算（ms）。
/// KeyDown 批次单帧放宽到 350ms：引擎 ReloadConfig 实测持全局锁 110~260ms，
/// 200ms 会误判超时；整批封顶 500ms，避免重放多键时把宿主 UI 线程拖死。
const REQ_FRAME_TIMEOUT_MS: u64 = 200;
const REQ_KEY_FRAME_TIMEOUT_MS: u64 = 350;
const REQ_BATCH_TIMEOUT_MS: u64 = 500;
/// 【v389】整批预算按帧数放宽：`REQ_BATCH_TIMEOUT_MS + 每额外帧 40ms`。
///
/// 旧实现整批封顶恒为 500ms：一旦重放挂起涨到十几二十个字母（每次超时 +1），
/// 「Reset + 24 重放 + 当前键」= 26 帧根本塞不进 500ms（帧都还没发完预算就到期），
/// 于是**即使引擎早已恢复也永远失败** —— 用户看到的是「彻底打不出任何字」，
/// 只能停手等 1.5s TTL 把 pending 丢掉（或切输入法）才解套。
/// 26 帧时预算 = 500 + 25×40 = 1500ms；引擎正常（~5-10ms/帧）整批 ~150-260ms。
const REQ_BATCH_EXTRA_FRAME_MS: u64 = 40;
const REPLAY_TTL_MS: u64 = 1500;
const REPLAY_MAX_KEYS: usize = 24;

/// 已确认送达引擎、本轮组词里的字母键（与引擎拼音缓冲同步）。
static KEY_TRACE: Mutex<(u64, Vec<KeyStroke>)> = Mutex::new((0, Vec::new()));
/// 超时未确认的完整字母序列：(sid, keys, 毫秒时间戳)。
static PENDING_REPLAY: Mutex<Option<(u64, Vec<KeyStroke>, u64)>> = Mutex::new(None);
/// 【v389】重放因 TTL 过期 / sid 不符被丢弃 ⇒ 引擎缓冲里可能还留着上一条
/// 半成功批次写进去的残余拼音。下一键必须强制带 Reset 前缀（[Reset, 本键]），
/// 否则引擎把旧残留当新拼音接上，候选/上屏出现幽灵字母。
static REPLAY_DROPPED_RESET: AtomicBool = AtomicBool::new(false);

fn trace_get(sid: u64) -> Vec<KeyStroke> {
    let g = KEY_TRACE.lock().unwrap_or_else(|e| e.into_inner());
    if g.0 == sid { g.1.clone() } else { Vec::new() }
}

fn trace_set(sid: u64, keys: Vec<KeyStroke>) {
    *KEY_TRACE.lock().unwrap_or_else(|e| e.into_inner()) = (sid, keys);
}

fn trace_append(sid: u64, k: KeyStroke) {
    let mut g = KEY_TRACE.lock().unwrap_or_else(|e| e.into_inner());
    if g.0 != sid {
        g.0 = sid;
        g.1.clear();
    }
    g.1.push(k);
    if g.1.len() > REPLAY_MAX_KEYS {
        let drop = g.1.len() - REPLAY_MAX_KEYS;
        g.1.drain(..drop);
    }
}

/// 退格删掉一个拼音字母：本地 trace 必须同步，否则重放会多带一个字母。
fn trace_pop(sid: u64) {
    let mut g = KEY_TRACE.lock().unwrap_or_else(|e| e.into_inner());
    if g.0 == sid {
        g.1.pop();
    }
}

/// 窥视待重放序列（不移除；发送成功后才由 finish_prefix 清）。
/// sid 不符或超过 TTL 一律作废，绝不把上一个应用的拼音串到新窗口里。
fn replay_peek(sid: u64, now: u64) -> Option<Vec<KeyStroke>> {
    let mut g = PENDING_REPLAY.lock().unwrap_or_else(|e| e.into_inner());
    match g.as_ref() {
        Some((s, keys, ts))
            if *s == sid
                && !keys.is_empty()
                && now.saturating_sub(*ts) <= REPLAY_TTL_MS =>
        {
            Some(keys.clone())
        }
        Some(_) => {
            dlog("v285 replay dropped (sid mismatch or expired)");
            *g = None;
            // 【v389】丢弃重放 = 放弃那串字母，但引擎缓冲里可能还有残余 →
            // 下一键强制 Reset 前缀（见 REPLAY_DROPPED_RESET 注释）。
            REPLAY_DROPPED_RESET.store(true, Ordering::SeqCst);
            None
        }
        None => None,
    }
}

fn replay_clear() {
    *PENDING_REPLAY.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn replay_save(sid: u64, keys: Vec<KeyStroke>) {
    let mut keys = keys;
    if keys.len() > REPLAY_MAX_KEYS {
        keys.drain(..keys.len() - REPLAY_MAX_KEYS);
    }
    *PENDING_REPLAY.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((sid, keys, now_ms()));
}

/// 【v285】明确放弃组词的按键（回车 / Esc）不得把上一串未确认字母复活。
fn is_abandon_key(vkey: u32) -> bool {
    matches!(vkey, 0x0D | 0x1B)
}

/// 【v285】本键是否允许重放（修饰键组合、回车、Esc 一律不重放）。
fn replay_allowed_for(vkey: u32, ctrl: bool, alt: bool) -> bool {
    !ctrl && !alt && !is_abandon_key(vkey)
}

/// 上次推给 daemon 的 ascii 值（2=未知，1=英文，0=中文）。
///
/// 【v234】旧代码在**每一次按键**前都无条件发一条 `SetAsciiMode{ascii:false}` 做"纠偏"，
/// 注释写着"仅在可能不同步时"，实现却是每键必发。v226 起引擎把 SetAscii 当**广播**
/// （遍历所有会话 + 每个会话重建响应），于是每按一键都付一次全量广播；更糟的是它把
/// 请求数翻倍（每键 2 条），直接放大了多连接并发写同一会话的窗口。
/// 改为"值真的变了才发"，正常打字时请求数减半。
static LAST_PUSHED_ASCII: AtomicU32 = AtomicU32::new(2);

static CONNECT_FAIL_STREAK: AtomicU32 = AtomicU32::new(0);
/// 最近一次「尝试拉起 daemon」的时刻（ms）。
///
/// 【v224】旧实现是一次性 `SPAWNED` 开关：**进程生命周期内只试一次**。
/// 引擎中途崩溃（实测事件日志 `dada_engine.exe / 0xc000041d`，游戏里闸门开着时崩）
/// 之后，再也不会被拉起，桌面上打字全无反应、游戏里更是彻底打不了 ——
/// 这就是「经常在游戏中没法打字」里最难自查的一环。改成限频重试。
static LAST_SPAWN_TRY_MS: AtomicU64 = AtomicU64::new(0);
/// 两次拉起尝试的最小间隔。引擎冷启动要 ~1.5s，太密的尝试会互相打架。
const SPAWN_RETRY_MS: u64 = 45_000;

/// 【v195】「选字后继续组词」的时间窗口（绝对毫秒时间戳，0 = 无）。
///
/// 解决的问题：`after_select()` 的续打分支会置 `composing = true`，但它调用的
/// `commit_text()` 是 **TF_ES_ASYNC 异步编辑会话** —— 其闭包里的
/// `composing.store(false)`（提交完成的正常清理）会在 `after_select` **之后**才跑，
/// 把刚置的 true 覆盖回 false。
/// 后果（实测日志）：
///   · 选完字继续打时按 `=`（下一行/翻页）被当成普通符号输出 → 用户看到 "="；
///   · 退格被放行到应用（删正文）而不是删拼音；
///   · 方向键同理。
/// 因此用一个**带时间窗**的标志告诉 commit 闭包：「这次提交后面还要继续组词，
/// 别清 composing」。用时间戳而非布尔量，是为了避免异常路径下标志残留。
/// 窗口取 800ms：足够覆盖异步闭包的调度延迟，又远小于用户两次操作间隔。
static CONTINUING_UNTIL_MS: AtomicU64 = AtomicU64::new(0);

/// 设置程序写入的注册表根（ime-settings / DadaSettings 共用）
const REG_ROOT: &str = "Software\\Dadashurufa\\DadaIME";

/// 读 HKCU\Software\Dadashurufa\DadaIME 下 DWORD；失败返回 default。
/// 设置界面「快捷键」等开关落盘到这里，TSF 壳必须读它才能对上开关。
pub fn reg_dword(name: &str, default: u32) -> u32 {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let root: Vec<u16> = REG_ROOT.encode_utf16().chain(std::iter::once(0)).collect();
    let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut val: u32 = 0;
    let mut len = core::mem::size_of::<u32>() as u32;
    let ret = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(root.as_ptr()),
            PCWSTR(wide_name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut val as *mut u32 as *mut _),
            Some(&mut len),
        )
    };
    if ret.is_ok() {
        val
    } else {
        default
    }
}

/// 设置开关是否打开（默认开，与 DadaSettings/ime-settings 缺省一致）
pub fn setting_on(name: &str) -> bool {
    reg_dword(name, 1) != 0
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 【v371】纠错采样总开关。关掉的原因见 tsf_proto::correction_boost_enabled：
/// 采样把「退格后放弃的串」与「15 秒内下一次上屏」硬配成对，实测全是噪声
/// （`bushi`→嗒嗒、`hai`→差交互性），继续写文件只会污染数据。
const CORRECTION_SAMPLING: bool = false;

/// 【v357】纠错采样：当前这串拼音被放弃（Esc / 全选删除 / 换窗口）时，如果
/// 它中途退格过，就当作「打错的串」暂存，等下一次上屏配对成一条样本。
fn note_correction_abandon() {
    if !CORRECTION_SAMPLING {
        return;
    }
    let mut c = CORR.lock().unwrap_or_else(|e| e.into_inner());
    if c.typed.is_empty() {
        return;
    }
    if c.backs == 0 {
        // 没退格过：不是纠错，纯粹是放弃
        c.typed.clear();
        return;
    }
    let wrong = c.typed.replace(' ', "").replace('\'', "");
    let backs = c.backs;
    c.typed.clear();
    c.backs = 0;
    if wrong.is_empty() {
        return;
    }
    dlog(&format!(
        "v357 correction: abandon wrong={:?} backs={}",
        wrong, backs
    ));
    *CORR_PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some((wrong, backs, now_ms()));
}

/// 【v357】纠错采样：一串输入最终上屏时，把「之前的错误串 → 这次的词」写进
/// `data/correction.jsonl`。只记录、不参与排序（先攒够真实样本）。
fn record_correction(committed: &str) {
    if !CORRECTION_SAMPLING {
        return;
    }
    if committed.is_empty() {
        return;
    }
    let pend = {
        let mut g = CORR_PENDING.lock().unwrap_or_else(|e| e.into_inner());
        match g.as_ref() {
            // 15 秒内才算同一次纠错；太久只是两件不相干的事
            Some((_, _, ts)) if now_ms().saturating_sub(*ts) <= 15_000 => g.take(),
            _ => {
                *g = None;
                None
            }
        }
    };
    let Some((wrong, backs, ts)) = pend else {
        return;
    };
    let line = format!(
        "{{\"ts\":{},\"wrong\":\"{}\",\"backs\":{},\"word\":\"{}\",\"hwnd\":\"0x{:x}\"}}\n",
        ts / 1000,
        wrong.replace('\\', "\\\\").replace('"', "\\\""),
        backs,
        committed.replace('\\', "\\\\").replace('"', "\\\""),
        fg_hwnd_key() as usize
    );
    let path = data_dir().join("correction.jsonl");
    match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        Ok(mut f) => {
            use std::io::Write;
            let _ = f.write_all(line.as_bytes());
        }
        Err(e) => dlog(&format!("v357 correction write fail: {e}")),
    }
    dlog(&format!(
        "v357 correction: wrong={:?} -> word={:?} backs={}",
        wrong, committed, backs
    ));
}

/// 按键音效（设置 SoundEnabled/SoundWav）。SND_ASYNC 不阻塞按键线程。
fn play_typing_sound() {
    let cfg = crate::config::refresh();
    if !cfg.sound_enabled {
        return;
    }
    let wav = if cfg.sound_wav.is_empty() {
        data_dir().join("key_tick.wav").to_string_lossy().into_owned()
    } else {
        cfg.sound_wav.clone()
    };
    let wide: Vec<u16> = wav.encode_utf16().chain(std::iter::once(0)).collect();
    // winmm!PlaySoundW：SND_FILENAME|SND_ASYNC 不阻塞按键线程
    #[allow(non_snake_case)]
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn PlaySoundW(psz: *const u16, hmod: *mut core::ffi::c_void, fdw: u32) -> i32;
    }
    unsafe {
        PlaySoundW(wide.as_ptr(), std::ptr::null_mut(), 0x00020000 | 0x00000001);
    }
}

/// Ctrl+Space 中英切换时间戳：OPENCLOSE compartment sink 用来抑制双触发
///（键路径已处理时，系统可能再推一次 OPENCLOSE，不抑制会切回去）。
pub static LAST_CSPACE_MS: AtomicU64 = AtomicU64::new(0);
pub static UI_GEN: AtomicU64 = AtomicU64::new(0);
/// 【v363】当前**屏幕上那一屏候选**对应的引擎版本号（`TsfResponse::cand_gen`）。
///
/// 只跟着「候选窗真正画了什么」走：数字键/空格选词时原样带回去，
/// 引擎发现它比自己手里的旧就直接拒绝 —— 治的是「屏幕还显示 nihao 的候选，
/// 引擎那边已经翻页/重新解码，手指按下去选到别的词」这类错位。
static CAND_GEN: AtomicU64 = AtomicU64::new(0);

/// 安装目录 = 本 DLL 所在目录（regsvr32 注册指向哪，这里就解析到哪）。
pub fn install_dir() -> std::path::PathBuf {
    let p = crate::register::dll_path();
    match std::path::Path::new(&p).parent() {
        Some(d) => d.to_path_buf(),
        None => std::path::PathBuf::from("."),
    }
}

pub fn data_dir() -> std::path::PathBuf {
    install_dir().join("data")
}

/// 启动设置程序（语言栏右键 / ITfFnConfigure 属性入口共用）
pub fn launch_settings() {
    // CREATE_NO_WINDOW：设置程序是 GUI，标志无害；spawn 不阻塞调用线程
    // 【v396】必须与安装包/构建产物同名（下划线 ime_settings.exe）。
    // 历史遗留的 ime-settings.exe（连字符）不会被安装包更新，曾导致设置页一直是旧程序。
    let _ = std::process::Command::new(install_dir().join("ime_settings.exe"))
        .creation_flags(0x08000000)
        .spawn();
}

static PANIC_HOOK_ONCE: std::sync::Once = std::sync::Once::new();

/// 进程内设置一次 panic hook：任何 Rust panic 都写入 dada_tsf.log，
/// 便于定位"输入法导致宿主软件闪退"的崩溃点。
fn init_panic_hook() {
    PANIC_HOOK_ONCE.call_once(|| {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            dlog(&format!("[PANIC] {}", info));
            default(info);
        }));
    });
}

/// 简易文件日志（DLL 多进程注入，带 PID）
/// 当前 TSF 线程所属的**会话 id**：`(pid << 32) | tid`。
///
/// 【为什么要按线程分会话】引擎原来是 `sid=0` 单会话 —— 所有进程、所有 TSF
/// 实例的按键都写进同一个拼音缓冲。两个来源同时打字时字符会插进彼此的组字串，
/// 历史日志里的坏词就是这么来的：`nikeyi`→`nikjeyi`、`jihu`→`jixhu`、
/// `hou`→`hzou`、`paode`→`paoide`。双线程实发 `nikeyi` + `zzzzzz` 得到
/// `nzizkzezyziz`，可确定性复现。
///
/// 用线程 id 而非实例指针：TSF 保证同一文档的键事件在固定线程上派发，线程内
/// 天然串行；不同窗口/不同程序拿到不同 sid，互不干扰。`pid` 非 0 ⇒ sid 非 0，
/// `sid=0` 专门留给引擎的游戏通道。
pub fn cur_sid() -> u64 {
    let tid = unsafe { GetCurrentThreadId() } as u64;
    ((std::process::id() as u64) << 32) | (tid & 0xFFFF_FFFF)
}

/// 读光标左侧最多 `n` 个 UTF-16 单元的文本（TSF：临时范围左移后 GetText）。
unsafe fn read_left_text(ec: u32, sel: &ITfRange, n: usize) -> Option<String> {
    if n == 0 {
        return None;
    }
    // 【v252 诊断】每一步单独记失败原因：v251 只打了"NOT in doc"，分不清是
    // 读不到（API 失败）还是读到了但对不上（内容不符）—— 两者修法完全不同。
    let mut r = match sel.Clone() {
        Ok(r) => r,
        Err(e) => {
            dlog(&format!("read_left: Clone ERR {e:?}"));
            return None;
        }
    };
    if let Err(e) = r.Collapse(ec, TF_ANCHOR_START) {
        dlog(&format!("read_left: Collapse ERR {e:?}"));
        return None;
    }
    let mut moved = 0i32;
    let hr = r.ShiftStart(ec, -(n as i32), &mut moved, std::ptr::null());
    if hr.is_err() {
        dlog(&format!("read_left: ShiftStart ERR {hr:?} n={n} moved={moved}"));
    }
    let mut buf = vec![0u16; n];
    // pcch 是 in/out：要给容量，否则个别宿主按"容量 0"处理一个字符都不写回
    let mut got = buf.len() as u32;
    if let Err(e) = r.GetText(ec, 0, &mut buf, &mut got) {
        dlog(&format!(
            "read_left: GetText ERR {e:?} n={n} moved={moved} got={got}"
        ));
        return None;
    }
    let got = (got as usize).min(buf.len());
    if got == 0 {
        dlog(&format!("read_left: GetText got=0 n={n} moved={moved}"));
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..got]))
}

/// 光标左侧是否**确实是**我们上次写下的那段 preedit？是则返回其 UTF-16 长度，否则 0。
///
/// 所有"先删掉残留 preedit 再写新内容"的地方都必须经过它：
/// 对不上就一个字符都不删（宁可能留半截拼音，也绝不吞用户的正文）。
unsafe fn verified_prev_len(ec: u32, sel: &ITfRange) -> i32 {
    let Some(tsf) = current_tsf() else { return 0 };
    let prev = tsf
        .last_preedit
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if prev.is_empty() {
        return 0;
    }
    let units = prev.encode_utf16().count();
    if let Some(s) = read_left_text(ec, sel, units) {
        if s == prev {
            return units as i32;
        }
        // 【v269】宿主强杀组词时文档里可能只剩**半截**拼音。
        // 实测（Edge/Chromium，打 hen 时 composition 被终止）：文档留下 `he`，
        // 而 `last_preedit` 是 `he n` ⇒ 精确比较失败 ⇒ 一个字符都不删 ⇒
        // 正文出现 `我今天he` 这种脏尾巴。
        // 判据：读到的左侧文本必须是 prev 的**前缀**，且只含 ASCII 字母/空格
        //（拼音的字符集）。满足就把这半截删掉 —— 依旧是"核实过才删"，不是盲删。
        if !s.is_empty()
            && prev.starts_with(s.as_str())
            && s.chars().all(|c| c.is_ascii_alphabetic() || c == ' ')
        {
            let n = s.encode_utf16().count() as i32;
            dlog(&format!(
                "prev preedit partial match {s:?} (of {prev:?}) -> shrink {n}"
            ));
            return n;
        }
    }
    // 【v251 宽窗回退】Chromium / CEF 里 composition 被宿主终止后，光标可能已被
    // 挪动，或左侧混进了零宽标记，精确读 `units` 个对不上 → 旧代码直接放弃删除。
    // 用户 2026-11-01 在微信打「杰伦」正是这样残留了裸拼音 `lun`。
    //
    // 放宽到 `units + 16` 再核对一次：只要这段文本**以 prev 结尾**，就说明 prev
    // 仍然紧贴光标左侧，删掉末尾 `units` 个是安全的（依旧"核实过才删"，不是盲删）。
    // 若宽窗里也找不到，就一个字符都不删 —— 宁可能留半截拼音，绝不吞用户正文。
    let wide = units + 16;
    if let Some(s) = read_left_text(ec, sel, wide) {
        if s.ends_with(prev.as_str()) {
            dlog(&format!(
                "prev preedit found in wide window (units={units}) -> shrink"
            ));
            return units as i32;
        }
        let v: Vec<char> = s.chars().collect();
        let tail: String = v[v.len().saturating_sub(12)..].iter().collect();
        dlog(&format!(
            "prev preedit NOT in doc (skip shrink) want={prev:?} left_tail={tail:?}"
        ));
        return 0;
    }
    dlog("prev preedit NOT in doc (skip shrink, read failed)");
    0
}

/// 【v385】宽松吸收：光标左侧紧贴着一截**裸拼音**时，返回该串的 UTF-16 长度。
///
/// 用在 `sync_composition` 建新组词前的左扩：`verified_prev_len` 要求左侧**完整等于**
/// `last_preedit`，可焦点被打断（弹窗抢焦点、宿主把组词提交成正文、DocumentMgr 换新）之后
/// 那段文字往往只留下半截或已经不在 `last_preedit` 的记录里，于是核实失败 → 一个字符都不删
/// → `StartComposition` 在旧字母后面写新 preedit，界面上就是「cho」+「chon」=「chochon」
/// （用户报障原话：回到窗口后输入法又在原有字母后面把 cho 还原了一遍）。
///
/// 判据只放宽一格：左侧末尾连续 ASCII 字母串，必须与**新 preedit 或上一次 preedit**
/// 共享 >= 2 个字符的公共前缀才算数；正文里紧贴光标的英文单词（hello、workbuddy）
/// 与拼音串没有公共前缀，一律不动。
unsafe fn loose_left_pinyin_len(ec: u32, sel: &ITfRange, new_preedit: &str) -> i32 {
    let Some(tsf) = current_tsf() else { return 0 };
    let prev = tsf
        .last_preedit
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let cap = new_preedit.chars().count().max(prev.chars().count()) + 8;
    let Some(s) = read_left_text(ec, sel, cap) else { return 0 };
    let rev: String = s.chars().rev().take_while(|c| c.is_ascii_alphabetic()).collect();
    let tail: String = rev.chars().rev().collect();
    if tail.is_empty() {
        return 0;
    }
    let common = |a: &str, b: &str| {
        a.chars()
            .zip(b.chars())
            .take_while(|(x, y)| x == y)
            .count()
    };
    let hit_new = common(&tail, new_preedit) >= 2;
    let hit_prev = !prev.is_empty() && common(&tail, &prev) >= 2;
    if hit_new || hit_prev {
        let n = tail.chars().count() as i32;
        dlog(&format!(
            "loose_left_pinyin {tail:?} new={new_preedit:?} prev={prev:?} -> absorb {n}"
        ));
        return n;
    }
    dlog(&format!(
        "loose_left_pinyin skip {tail:?} new={new_preedit:?} prev={prev:?}"
    ));
    0
}


pub fn dlog(msg: &str) {
    // 热路径降噪：高频调试日志直接丢弃（**但错误必须留**：v239 起
    // `sync SetText ERR` / `sync StartComp FIRST ERR` 是判断"拼音漏进正文"的唯一线索，
    // 旧版把整个 "sync " 前缀一起丢掉，导致组件写入失败永远查不到）。
    let noisy = msg.starts_with("sync edit")
        || msg.starts_with("sync StartComp")
        || msg.starts_with("sync SetText")
        || msg.starts_with("commit1")
        || msg.starts_with("commit2")
        || msg.starts_with("handle_key ENTER")
        || msg.starts_with("OnKeyDown")
        || msg.starts_with("OnTestKeyDown");
    if noisy && !msg.contains("ERR") {
        return;
    }


    // 【v48 回退】v47 的内存队列+后台刷盘线程，在首次 dlog（发生在文本服务
    // Activate / DLL 激活路径）里 call_once 惰性 thread::spawn——Windows 加载器锁
    // 下建线程未定义行为，实测新进程全部无法激活（记事本反复打开无光标、零日志）。
    // 性能收益远不值这个代价，回退为同步写。
    //
    // 【v239 真因】同步写本身不是问题，**每条日志一次 open/append/close** 才是：
    // 每个按键要写十几行（testkdown/keydowncaps/request/set_ascii/sync/caret…），
    // 即十几次 create+open 系统调用 + 元数据操作，Windows Defender 还会对每次
    // 打开做一遍扫描；日志涨到 78MB 后单条可达数十毫秒，偶发 100~200ms。
    // 表现就是用户报的「输入法启动慢、一直按键盘不出中文、等一会儿才好」，
    // 以及 `request KeyDown 200ms` 超时 → 按键被放行/被吞。
    // 现在句柄常开、超 8MB 轮转（见 log_sink）。
    log_sink(msg);
}

/// 常开句柄的日志写入（含 8MB 轮转）。句柄坏了自动重开。
fn log_sink(msg: &str) {
    use std::io::Write;
    static HANDLE: std::sync::Mutex<Option<(std::fs::File, u64)>> = std::sync::Mutex::new(None);
    const MAX_BYTES: u64 = 8 * 1024 * 1024;
    let mut g = HANDLE.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        let path = data_dir().join("dada_tsf.log");
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let mut start = size;
        if size > MAX_BYTES {
            let old = data_dir().join("dada_tsf.old.log");
            let _ = std::fs::remove_file(&old);
            let _ = std::fs::rename(&path, &old);
            start = 0;
        }
        if let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            *g = Some((f, start));
        }
        if g.is_none() {
            return;
        }
    }
    let line = format!("[{}] pid={} {}\n", chrono_lite(), std::process::id(), msg);
    if let Some((f, written)) = g.as_mut() {
        if f.write_all(line.as_bytes()).is_ok() {
            *written = written.saturating_add(line.len() as u64);
            if *written > MAX_BYTES {
                *g = None; // 触顶：下次重开（重开时轮转）
            }
        } else {
            *g = None;
        }
    }
}

/// 娓告垙妯″紡锛氬墠鍙拌繘绋嬬敱鍚庡彴绾跨▼姣?5s 鏌ヨ锛圲I 绾跨▼闆惰繘绋嬫煡璇級銆?
/// 杩炵画 2 娆★紙10s锛夌‘璁ゅ墠鍙版槸娓告垙鎵嶇疆 active鈥斺€旈伩鍏?wegame 绛夊脊绐楃灛鏃跺墠鍙拌鍒わ紝
/// 璇垽浼氭妸杈撳叆娉曞垏鍒拌嫳鏂囩洿閫氾紙琛ㄧ幇涓?鎵撳畬涓€涓瓧鍚庡叏閮ㄥけ鐏?锛夈€?
static GAME_ACTIVE: std::sync::Mutex<bool> = std::sync::Mutex::new(false);
static GAME_CHECKER_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn foreground_proc_name() -> Option<String> {
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return None;
        };
        let mut buf = [0u16; 1024];
        let mut sz = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            h,
            windows::Win32::System::Threading::PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut sz,
        )
        .is_ok();
        drop(h);
        if !ok || sz == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..sz as usize]);
        Some(path.rsplit('\\').next().unwrap_or("").to_lowercase())
    }
}

/// 当前进程（DLL 宿主）exe 名小写：SearchHost 等系统进程单独处理
fn current_proc_name() -> Option<String> {
    unsafe {
        let pid = std::process::id();
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return None;
        };
        let mut buf = [0u16; 1024];
        let mut sz = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            h,
            windows::Win32::System::Threading::PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut sz,
        )
        .is_ok();
        drop(h);
        if !ok || sz == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..sz as usize]);
        Some(path.rsplit('\\').next().unwrap_or("").to_lowercase())
    }
}

/// 杩涚▼鍚嶆槸鍚﹀懡涓父鎴忓悕鍗曪紙绾唴瀛樺尮閰嶏級
fn is_game_proc_name(exe: &str) -> bool {
    if exe.is_empty() {
        return false;
    }
    // 设置 GameMode=0 时整个游戏检测关闭
    if !crate::config::setting_on("GameMode") {
        return false;
    }
    // 设置 GameProcessList：分号/换行/逗号分隔进程名
    if let Some(list) = crate::config::string("GameProcessList") {
        for line in list.split(|c| c == ';' || c == ',' || c == '\n' || c == '\r') {
            let line = line.trim().to_lowercase();
            if !line.is_empty() && line == exe {
                return true;
            }
        }
    }
    let builtin = ["wegame.exe", "wegameclt.exe", "wegamewaiting.exe"];
    if builtin.contains(&exe) {
        return true;
    }
    // 鐢ㄦ埛閰嶇疆锛歞ata/game_procs.txt 姣忚涓€涓繘绋嬪悕锛堝拷鐣ュぇ灏忓啓锛?
    if let Ok(content) = std::fs::read_to_string(data_dir().join("game_procs.txt")) {
        for line in content.lines() {
            let line = line.trim().to_lowercase();
            if !line.is_empty() && !line.starts_with('#') && line == exe {
                return true;
            }
        }
    }
    false
}

/// 鍚庡彴绾跨▼锛氭瘡 5s 鏌ヨ鍓嶅彴杩涚▼锛涜繛缁?2 娆″懡涓父鎴忔墠缃?active锛?
/// 1 娆￠潪娓告垙绔嬪嵆娓呴櫎锛堢寮€娓告垙鑷姩鎭㈠锛岄伩鍏嶅垏浜嗚嫳鏂囨案涓嶅洖鏉ワ級
fn spawn_game_checker() {
    if GAME_CHECKER_STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    std::thread::spawn(move || {
        // register to global bg-thread table (stopped on DLL unload)
        crate::bg_threads::register(stop.clone(), done.clone());
        let mut streak = 0u32;
        loop {
            if stop.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            let name = foreground_proc_name().unwrap_or_default();
            if is_game_proc_name(&name) {
                streak += 1;
            } else {
                streak = 0;
            }
            *GAME_ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = streak >= 2;
            // segmented sleep (100ms x 50): exits within 100ms after stop set
            for _ in 0..50 {
                if stop.load(std::sync::atomic::Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        done.store(true, std::sync::atomic::Ordering::SeqCst);
    });
}

/// 鍓嶅彴鏄惁纭涓烘父鎴忥紙杩炵画纭鍚庣殑缂撳瓨缁撴灉锛?
/// 【v218】已不参与按键门控：游戏内输入改由引擎侧 `game_ime` 通道接管
/// （见 src/game_ime.rs），DLL 这边不再把游戏切成英文。保留函数仅用于排查日志。
#[allow(dead_code)]
fn is_game_active() -> bool {
    *GAME_ACTIVE.lock().unwrap_or_else(|e| e.into_inner())
}

fn chrono_lite() -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{:.3}", t.as_secs_f64())
}

/// 缂栬緫浼氳瘽锛氬湪鍐欎細璇濆洖璋冮噷鎵ц鎿嶄綔
#[implement(ITfEditSession)]
pub struct EditSession(RefCell<Box<dyn FnMut(u32)>>);

/// 【v259】待回收的编辑会话对象（线程局部 —— `request_edit_session` 总在 UI 线程发出）。
///
/// 为什么需要：Chromium **不 AddRef** 传进去的 `ITfEditSession`。会话被异步
/// 排队时若对象已被我们析构，`DoEditSession` 就永远不会被调用，而
/// `RequestEditSession` 仍返回 S_OK —— 完全静默，日志上只有"上屏日志齐全、
/// 正文没变"。保留 5 秒既够长（实测最长延迟约 1 秒），又不会无限涨内存。
thread_local! {
    static EDIT_PENDING: RefCell<Vec<(ITfEditSession, u64)>> = RefCell::new(Vec::new());
}

const EDIT_PENDING_TTL_MS: u64 = 5000;

/// 释放超过 TTL 的会话对象。由 `request_edit_session` 每次调用顺带触发。
fn reap_edit_sessions() {
    let now = now_ms();
    EDIT_PENDING.with(|p| {
        p.borrow_mut()
            .retain(|(_, t)| now.saturating_sub(*t) < EDIT_PENDING_TTL_MS);
    });
}

impl ITfEditSession_Impl for EditSession_Impl {
    fn DoEditSession(&self, ec: u32) -> Result<()> {
        // 【v257 诊断】`RequestEditSession` 返回 S_OK 只代表**排进队列**，
        // 宿主可以永远不调用它（Chromium 换文档/失焦时会静默丢弃整批会话）。
        // 没有这行日志就无法区分「闭包没执行」和「闭包执行了但写失败」——
        // 实测 Edge 上就是"上屏日志齐全、正文没变"，只能靠它定位。
        dlog(&format!("DoEditSession ENTER ec=0x{ec:X}"));
        // 【v274】这条通道确实能执行 ⇒ 把本次用的 context 记为"能写"，
        // 供 `request_edit_session` 在宿主换出坏 context 时回退。
        if let Some(tsf) = current_tsf() {
            tsf.enter_seq.fetch_add(1, Ordering::SeqCst);
            let used = tsf.inflight_ctx.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(u) = used {
                let mut g = tsf.good_ctx.lock().unwrap_or_else(|e| e.into_inner());
                let same = g
                    .as_ref()
                    .map(|c| std::ptr::eq(
                        windows::core::Interface::as_raw(c),
                        windows::core::Interface::as_raw(&u),
                    ))
                    .unwrap_or(false);
                if !same {
                    *g = Some(u);
                }
            }
        }
        (self.0).borrow_mut()(ec);
        Ok(())
    }
}

/// TSF 鏂囨湰鏈嶅姟涓诲璞?
#[implement(
    ITfTextInputProcessorEx,
    ITfTextInputProcessor,
    ITfThreadMgrEventSink,
    ITfTextEditSink,
    ITfThreadFocusSink,
    ITfCompositionSink,
    ITfTextLayoutSink,
)]
pub struct DadaTsf {
    pub thread_mgr: Mutex<Option<ITfThreadMgr>>,
    pub client_id: AtomicU32,
    pub focus_context: Mutex<Option<ITfContext>>,
    pub tme_sink_cookie: Cell<u32>,
    pub key_sink_cookie: Cell<u32>,
    pub thread_focus_cookie: Cell<u32>,
    pub input_edit_cookie: Cell<u32>,
    pub layout_cookie: Cell<u32>,
    pub composition: Mutex<Option<ITfComposition>>,
    pub composing: AtomicBool,
    /// 【v222】daemon 的常用语触发态镜像（`TsfResponse::phrase`）。
    ///
    /// 触发词是数字时（`152` → 手机号），触发态下的下一个数字往往是在**续打**
    /// 更长的触发词，而不是「选第 N 个候选」。此前 TSF 无条件把 1-9 本地截成
    /// `SelectCandidate`，用户实测「存了手机号，按 1 出候选，再按 3 打不出东西」
    /// （candidate 只有 1 条，index=2 越界被静默吞掉）。该标志为真时数字键
    /// 一律转发给 daemon，由它决定续打 / 选候选 / 还原字面。
    pub phrase: AtomicBool,
    /// 【v304】候选窗改为**进程级单例**（`cand_window::slot()`），不再随本 TSF
    /// 实例生灭。旧实现把 `CandidateWindow` 放在实例字段里，COM 每次
    /// Deactivate/Release 就会 Drop 它 → 窗口线程收到 WM_CLOSE → 候选窗被销毁；
    /// Chromium/Edge/微信这类宿主频繁切换线程焦点，表现就是"打字时候选窗
    /// 一直不出现，按一下 -/=` 才叫回来"（日志实证：每次重建都紧跟
    /// `[cand thread] msg loop got WM_QUIT stop=true`）。
    /// 改成静态槽后，实例销毁只影响本实例的状态，窗口线程存活到 DLL 卸载。
    pub cand: &'static Mutex<Option<CandidateWindow>>,
    /// 鍊欓€夌獥鏄惁妯帓锛堣缃級
    pub cand_horizontal: AtomicBool,
    /// 褰撳墠绐楀彛鍙ユ焺锛堟父鎴忔ā寮忓垽鏂敤锛?
    pub focus_hwnd: AtomicI64,
    /// KeyEventSink 瀵硅薄锛堢敓鍛藉懆鏈熶笌 DadaTsf 涓€鑷达級
    pub key_sink: Mutex<Option<windows::core::ComObject<KeyEventSink>>>,
    /// 【v73】weasel 式语言栏按钮（v77 起改为进程级引用计数，无实例字段，
    /// 按钮对象由 lang_bar 模块泄漏持有）
    // langbar_btn 字段已删除
    /// 宸叉敞鍐?KeyEventSink 鐨勭嚎绋?id锛堣法绾跨▼鐒︾偣鍒囨崲鏃堕渶鍦ㄦ柊绾跨▼閲嶆柊娉ㄥ唽锛?
    pub key_sink_thread: AtomicU32,
    /// OnLayoutChange throttle timestamp (ms)
    pub layout_last_ms: AtomicU64,
    pub last_commit_ms: AtomicU64,
    /// 【v345】上次提交没能拿到可写的范围（宿主在选词瞬间收回选区/组词）。
    /// 此时正文里可能还留着宿主固化下来的裸拼音；紧接着再写一遍残余拼音就会
    /// 变成 `dada` / `lunlun` 这种重复（用户 2026-12-03 QQ 报障）。
    pub commit_lost: AtomicBool,
    pub searchhost: AtomicBool,
    /// 缁勮瘝鏂囨湰闀垮害锛堝瓧绗︽暟锛夛紝鐢ㄤ簬绾?selection 缁勮瘝鏂规
    pub comp_len: AtomicI32,
    /// 鍏夋爣灞忓箷浣嶇疆锛堢紪杈戜細璇濆唴 GetTextExt 鑾峰彇锛屽€欓€夌獥瀹氫綅鐢級
    pub caret_pos: Mutex<(i32, i32)>,
    /// 【v285】上一次**有效**的光标坐标。
    ///
    /// Marvis 自绘输入框不提供 TSF caret 矩形（日志 `cand pos fallback
    /// -> mouse` 占 5.3%），且换文档 / 清理组词会把 `caret_pos` 置 0。
    /// 旧版兜底直接用鼠标坐标 ⇒ 候选窗跳到鼠标处。现在拿不到光标时先用
    /// 这个缓存项，再不行才用鼠标（仍须通过 point_in_foreground 校验）。
    pub last_good_caret: Mutex<(i32, i32)>,
    /// 娓告垙杩涚▼妫€娴嬭妭娴佹椂闂存埑锛坢s锛屾瘡 5s 鏈€澶氭煡涓€娆″墠鍙拌繘绋嬶級
    pub game_check_ms: AtomicU64,
    /// 涓嫳妯″紡缂撳瓨锛坉aemon 鐘舵€侀暅鍍忥紱鑻辨枃妯″紡 OnTestKeyDown 鐩存帴鏀捐涓嶆嫤鎴級
    pub ascii_mode: AtomicBool,
    /// 娓告垙妫€娴嬪己鍒跺垏鑻辨枃鏍囧織锛堢寮€娓告垙鑷姩鎭㈠涓枃锛涚敤鎴锋墜鍔ㄥ垏鎹㈡竻闄わ級
    pub game_forced_ascii: AtomicBool,
    /// daemon offline fallback: release all keys (passthrough)
    pub offline: AtomicBool,
    /// 候选窗自愈重建节流时间戳（ms）：防窗口线程反复死亡时按键路径连环 new
    pub cand_rebuild_ms: AtomicU64,
    /// v53 续打宽限戳（ms）：部分选词提交后残余拼音要续接，此时 commit_text
    /// 内部 EndComposition 触发的 OnCompositionTerminated（自杀）不得向 daemon
    /// 发 Reset（否则清掉刚要续用的残余）。1s 内的 terminated 视为自杀跳过。
    pub term_grace_ms: AtomicU64,
    /// 【v57】OnCompositionTerminated 里需要向 daemon 发 Reset 的标志。
    /// 绝不能在回调内做同步 TCP——回调由 EndComposition 在编辑会话内同步触发，
    /// 此刻持有宿主文档锁，阻塞 200ms 直接把宿主冻死（切输入法/切窗口全卡）。
    /// 置标志，下一次 handle_key（会话外）消费。
    pub need_daemon_reset: AtomicBool,
    /// 候选窗：false=一行9；true=五行展开
    pub cand_expanded: AtomicBool,
    /// 最近 preedit 字符数（commit 回退时先删掉，防拼音残留）
    pub preedit_len: AtomicI32,
    /// 【v239】我们**最后一次真正写进文档**的 preedit 原文。
    ///
    /// 用途：删掉"盲删 N 个字符"的旧做法。旧代码在 `composition` 丢失时按
    /// `preedit_len` 直接 `ShiftStart(-n)` 再写新文本 —— 一旦那段拼音根本不在文档里
    /// （宿主自己清过、或长度已过期），删掉的就是**用户自己的正文**
    /// （用户原话：「有时候一个退格键可以把我输入的都删除」）。
    /// 现在改为先 `GetText` 读回左侧文本，确认与这里记的一模一样，才按实际长度收编；
    /// 对不上就一个字符都不删（宁可能留一点拼音，绝不吞正文）。
    pub last_preedit: Mutex<String>,
    /// 【v257】引擎侧**还有残余拼音**（部分选词续打的那个尾巴）。
    ///
    /// 为什么不能用时间窗（`CONTINUING_UNTIL_MS`）判断：Chromium 的
    /// `RequestEditSession(TF_ES_ASYNC)` 会话可能延迟近 1 秒才执行（实测
    /// Edge 上选词后 888ms 才跑 commit2），800ms 的窗口早就过期 ⇒ commit2
    /// 把 `composing` 清成 false ⇒ 紧接着的数字键 / 空格被 `func_keys_active`
    /// 判为「没在组词」而放行给应用，剩余拼音再也选不了。
    ///
    /// 这个标志是**事实**而不是猜测：`after_select` 拿到 `preedit` 非空就是
    /// true，拿到空就是 false。commit2 只认它。
    pub rest_pending: AtomicBool,
    /// 【v263】最近一次"宿主强杀组词"的时间戳（ms）。
    ///
    /// Chromium 杀掉 composition 之后**紧接着**会连发 `OnSetFocus`
    /// （同文档失焦 >300ms 判 real switch）以及 `doc changed`，
    /// 这两个回调都会把刚保住的 `composing` / 候选窗清掉 —— 用户打完停手
    /// 两秒，再按 `=` / 空格就完全没反应，拼音留在正文里（实测 H 用例）。
    /// 这类"连锁反应"必须在时间窗内一律跳过。
    pub term_killed_ms: AtomicU64,
    /// 【v271】最近一次**成功上屏**的时间戳（ms），只由 `commit_text` 写。
    ///
    /// 用途：`OnCompositionTerminated` 决定"能不能在回调里直接清文档"。
    /// - 距上次上屏 >1 秒（用户打完就停手了）⇒ 此刻清是安全的，清完不会再
    ///   有紧随的续打写入（实测 G 用例：停 2.5 秒后空格能正常上屏「杰伦」）；
    /// - 距上次上屏 <1 秒（上屏后继续打字）⇒ 清会让紧接着的编辑会话全部失效
    ///   （实测 F 用例回归成 `你好`，`zhongguo` 整段丢失），所以不清，
    ///   把拼音留给下次提交的 `verified_prev_len` 兜底删除。
    pub last_commit_ok_ms: AtomicU64,
    /// 展开态高亮列 0..cols-1
    pub cand_col: AtomicU32,
    /// 展开时当前行 0..4
    pub cand_row: AtomicU32,
    /// 最近一次 OnKillThreadFocus 时间戳（ms）：QQ 弹窗会短暂失焦，
    /// 不在此清组词；换文档时用它判断是否刚闪烁过焦点
    pub focus_lost_ms: AtomicU64,
    /// 上次焦点 DocumentMgr 裸指针（判真正换窗口/文档；0=未知）
    pub focus_doc_id: AtomicU64,
    /// 【v274】编辑会话自愈：请求序号 / 实际执行序号。
    ///
    /// `RequestEditSession` 返回 S_OK **不代表会执行**（Chromium 在宿主杀掉组词后
    /// 换出的新 context 上就是「S_OK + 永不执行」）。唯一可靠判据是
    /// `DoEditSession` 有没有被调用 —— 用两个序号一比就知道上一次写有没有落地。
    pub req_seq: AtomicU64,
    pub enter_seq: AtomicU64,
    pub last_req_ms: AtomicU64,
    /// 本次请求实际发往的 context（`DoEditSession` 执行时把它升格为 `good_ctx`）
    pub inflight_ctx: Mutex<Option<ITfContext>>,
    /// 最近一个**确认能执行编辑会话**的 context（写不进去时的回退目标）
    pub good_ctx: Mutex<Option<ITfContext>>,
    /// 【v333】「弹窗抢焦点」现场：切走时把当前组词的 preedit + 候选存下来。
    ///
    /// 用户报障：正打着字，别的弹窗抢走焦点，切回来拼音没了、得重打。
    /// 这里存一份现场，回到**同一个文档**就在光标处原地重建组词。
    /// 只存一份（最新一份覆盖），并按 `RESUME_TTL_MS` 过期，绝不把旧窗口的
    /// 半截输入凭空塞进别的窗口。
    pub resume: Mutex<Option<ResumeSnap>>,
    /// 最近一次喂给 `sync_composition` 的响应（重建组词时直接复用它的候选）
    pub last_resp: Mutex<Option<TsfResponse>>,
}

/// 【v333】被打断的组词现场。
struct ResumeSnap {
    /// 组词原来所在**窗口**（顶层句柄）。Chromium/Electron 每次重新聚焦常常换一个
    /// DocumentMgr（文档 id 对不上），所以恢复只认窗口，不认文档。
    hwnd: isize,
    /// 原来的文档 id，仅用于日志
    doc_id: u64,
    preedit: String,
    resp: TsfResponse,
    at_ms: u64,
}

/// 现场有效期：超过两分钟就当用户已经放弃这半截拼音，不再恢复。
const RESUME_TTL_MS: u64 = 120_000;

/// 【v336】最近一次「文档里确实写着一串等待上屏的拼音」的时刻（ms）。
///
/// v335 的恢复完全依赖 `park_for_switch`：只有焦点事件到达时 `composing` 还是 true
/// 才存得下现场。实测微信（pid=13164）这一路**一条 park 日志都没有** ——
/// 焦点被抢走那一刻本地状态已经被宿主终止组词/提交收尾清掉，现场没存成，
/// 回来自然恢复不出候选，只剩文档里那截裸拼音。
///
/// 引擎缓冲其实一直是活的（焦点切换从不 Reset），所以真正的真源是 `last_resp`
/// 里那串 preedit：只要它还非空、且窗口没换，回到同一窗口就把组词重建出来。
static LAST_PREEDIT_MS: AtomicU64 = AtomicU64::new(0);
/// 这个「无现场恢复」的有效期。太长了会把早已过期的半截拼音重新塞回正文。
const RESUME_HINT_TTL_MS: u64 = 30_000;

/// 【v387】最近一次**恢复现场**（把打断前的拼音重建回来）的时刻（ms）。
///
/// 用途一：`abandon_for_new_doc` 的「伪换文档」分支会置 `need_daemon_reset`
/// ⇒ 下一次按键先 Reset ⇒ 引擎里刚恢复的那串拼音被清空 ⇒ 继续打字只从新键
/// 开始组词，文档里已经打出去的老字母被忽略，用户看到「重复一部分」。
/// 恢复后 2 秒内不许再置这个复位标志。
///
/// 用途二：日志里区分「正常起组词」与「恢复后的第一次按键」。
static LAST_RESUME_MS: AtomicU64 = AtomicU64::new(0);

/// 【v387】恢复现场时从**文档里**读回来的尾部拼音（临时中转）。
///
/// 弹窗打断后宿主常把组词固化成正文（`cho`），而引擎缓冲可能已经因为复位只剩
/// 后半个串（`ng`）。这时引擎不知道的那几个字母必须从文档读回来补进现场，
/// 否则继续打字就是「新串贴在旧串后面」= 用户说的重复。
static RESUME_DOC_TAIL: Mutex<Option<String>> = Mutex::new(None);

/// 【v349】上一次上屏的现场，供「退格回溯」使用。
///
/// 用户报障（2026-12-04）：「多个字已经上屏了前几个，发现内容错了想重选，
/// 按了退格却回不到候选状态」。这是输入法层面的功能缺口 —— 上屏之后组词就
/// 结束了，退格在宿主眼里只是删字，永远不会把拼音还回来。
///
/// 要能把这段字退回候选，前端必须记住三件事：**上屏了哪些字**（要删几个、
/// 删错位置就是毁用户正文）、**上屏前的完整拼音**（重选的基础）、
/// **当时在哪个窗口**（换窗口后光标位置不可信）。
#[derive(Clone, Default)]
struct CommitSnap {
    /// 这次上屏写进文档的文本
    text: String,
    /// 这次上屏**之前**的完整拼音（如 "lanxing"）；退格回溯时整串放回引擎
    preedit: String,
    /// 上屏时间（now_ms）
    ts: u64,
    /// 上屏时所在窗口
    hwnd: isize,
}
static LAST_COMMIT_SNAP: Mutex<Option<CommitSnap>> = Mutex::new(None);

/// 【v395】部分选词后的残余拼音，延迟到 commit1/commit2 两个异步编辑会话收尾后
/// 再由消息窗定时器写进文档。
///
/// 旧实现选词后立刻 `sync_composition`，与 commit1(SetText "记")/commit2(EndComposition)
/// 形成三个并发异步编辑会话；微信/CEF 下三者时序失控：host 先把旧组词 `ji bi ji`
/// 固化成正文，残余 sync 又建不起新组词，下一次提交读不到左侧（`read_left got=0`）
/// 只能把「笔记」直接插在后面 ⇒ 正文出现 `ji bi ji笔记`。
/// 现在先只刷候选窗（用户仍能看到候选），40ms 后无新按键再由消息窗回调写残余拼音。
struct PendingResidual {
    resp: TsfResponse,
    /// 发起时的焦点文档身份；40ms 内切窗口/换焦点就作废，绝不写错文档
    doc_id: u64,
}
static PENDING_RESIDUAL: Mutex<Option<PendingResidual>> = Mutex::new(None);

/// 【v357】纠错样本：用户打错 → 退格 → 重打时把两串配对记下来。
///
/// 目的不是立刻改排序（学错一次就污染词库），而是先攒**真实现场**：
/// 哪串拼音是他真正敲出来的错串、他退了几次、最后上屏的是什么词。
/// 落到 `data/correction.jsonl`，后续用它做「同错串优先给回上次修好的词」。
#[derive(Default)]
struct CorrTrace {
    /// 本次输入当前完整的拼音（去空格），每次按键后用引擎回来的 preedit 覆盖
    typed: String,
    /// 本次输入按了几次退格
    backs: u32,
}
static CORR: Mutex<CorrTrace> = Mutex::new(CorrTrace {
    typed: String::new(),
    backs: 0,
});
/// 被退格放弃掉的错误串（串、退格次数、时间），等下一次上屏配对
static CORR_PENDING: Mutex<Option<(String, u32, u64)>> = Mutex::new(None);


impl Default for DadaTsf {
    fn default() -> Self {
        init_panic_hook();
        Self {
            thread_mgr: Mutex::new(None),
            client_id: AtomicU32::new(0),
            focus_context: Mutex::new(None),
            tme_sink_cookie: Cell::new(0),
            key_sink_cookie: Cell::new(0),
            thread_focus_cookie: Cell::new(0),
            input_edit_cookie: Cell::new(0),
            layout_cookie: Cell::new(0),
            composition: Mutex::new(None),
            composing: AtomicBool::new(false),
            phrase: AtomicBool::new(false),
            cand: crate::cand_window::slot(),
            cand_horizontal: AtomicBool::new(true),
            focus_hwnd: AtomicI64::new(0),
            key_sink: Mutex::new(None),
            key_sink_thread: AtomicU32::new(0),
            layout_last_ms: AtomicU64::new(0),
            last_commit_ms: AtomicU64::new(0),
            commit_lost: AtomicBool::new(false),
            searchhost: AtomicBool::new(false),
            comp_len: AtomicI32::new(0),
            caret_pos: Mutex::new((0, 0)),
            last_good_caret: Mutex::new((0, 0)),
            game_check_ms: AtomicU64::new(0),
            ascii_mode: AtomicBool::new(false),
            game_forced_ascii: AtomicBool::new(false),
            offline: AtomicBool::new(false),
            cand_rebuild_ms: AtomicU64::new(0),
            term_grace_ms: AtomicU64::new(0),
            need_daemon_reset: AtomicBool::new(false),
            cand_expanded: AtomicBool::new(false),
            preedit_len: AtomicI32::new(0),
            last_preedit: Mutex::new(String::new()),
            rest_pending: AtomicBool::new(false),
            term_killed_ms: AtomicU64::new(0),
            last_commit_ok_ms: AtomicU64::new(0),
            cand_col: AtomicU32::new(0),
            cand_row: AtomicU32::new(0),
            focus_lost_ms: AtomicU64::new(0),
            focus_doc_id: AtomicU64::new(0),
            req_seq: AtomicU64::new(0),
            enter_seq: AtomicU64::new(0),
            last_req_ms: AtomicU64::new(0),
            inflight_ctx: Mutex::new(None),
            good_ctx: Mutex::new(None),
            resume: Mutex::new(None),
            last_resp: Mutex::new(None),
        }
    }
}

impl DadaTsf {
    /// 杩炴帴 daemon锛堟儼鎬э紝澶辫触闈欓粯鈥斺€斿悗缁姹備細閲嶈瘯锛?
    pub fn connect(&self) -> bool {
        let mut conn = CONN.lock().unwrap_or_else(|e| e.into_inner());
        if conn.is_some() {
            self.offline.store(false, Ordering::SeqCst);
            CONNECT_FAIL_STREAK.store(0, Ordering::SeqCst);
            return true;
        }
        // 【v191】限频 + 指数退避：断连期间不在每个按键上都付一次连接尝试的代价。
        // 实测此前无超时的 connect 最坏 2040ms，而它跑在宿主 UI 线程上 → 打不出字 + 卡死。
        let now = now_ms();
        let last = LAST_CONNECT_TRY_MS.load(Ordering::SeqCst);
        let streak = CONNECT_FAIL_STREAK.load(Ordering::SeqCst).min(3);
        // 【v366】退避 300ms 起 → 80ms 起（封顶 640ms）。
        //
        // 用户实测「记事本经常丢输入」：引擎重启/重载的那几百毫秒里，旧 socket
        // `write_all` 失败 → offline=true，后面的字母全被吞（日志实录
        // `v285 req FAILED frame#0 write` + 连续 5 条 `letter eaten`）。
        // 旧退避 300/600/1200/2400ms 让这段"吞键期"最长拖到 2.4 秒 —— 用户打完
        // 一整句才发现字没了。打字场景里连接尝试只有 60ms 超时，缩到 80ms 起
        // 完全安全，恢复窗口压到 0.6 秒内。
        let backoff = 80u64 << streak;
        if last != 0 && now.saturating_sub(last) < backoff {
            self.offline.store(true, Ordering::SeqCst);
            return false;
        }
        LAST_CONNECT_TRY_MS.store(now, Ordering::SeqCst);
        match PipeStream::connect(CONNECT_TIMEOUT) {
            Ok(mut s) => {
                let _ = s.set_nodelay(true);
                *conn = Some(s);
                CONNECT_FAIL_STREAK.store(0, Ordering::SeqCst);
                true
            }
            Err(_) => {
                CONNECT_FAIL_STREAK.fetch_add(1, Ordering::SeqCst);
                // daemon 不在（首次启动 / 崩溃后 / 热更新后）→ 拉起。
                //
                // 【v224】两处关键改动：
                // ① 优先走计划任务 `DadaIME Engine`（RunLevel=Highest）。直接
                //    Command::new 拉起的是**普通权限**引擎，WH_KEYBOARD_LL 受 UIPI
                //    约束，接管不了高权限/带反作弊的游戏 —— 用户看到的就是
                //    「桌面能打字、游戏里一个字打不进」。实测引擎崩溃后就是这样被
                //    以普通权限拉起来的。
                // ② 限频重试，而不是一次性开关（旧 SPAWNED 静态量让崩溃后再也不拉起）。
                let now2 = now_ms();
                let last_try = LAST_SPAWN_TRY_MS.load(Ordering::SeqCst);
                if last_try == 0 || now2.saturating_sub(last_try) > SPAWN_RETRY_MS {
                    LAST_SPAWN_TRY_MS.store(now2, Ordering::SeqCst);
                    // spawn + 等待全部移入后台线程，杜绝 UI 线程 sleep 卡死宿主
                    std::thread::spawn(|| {
                        // CREATE_NO_WINDOW=0x08000000
                        let ready = || PipeStream::probe();
                        // ① 计划任务拉起（管理员身份，游戏通道需要）
                        let _ = std::process::Command::new("schtasks.exe")
                            .args(["/run", "/tn", "DadaIME Engine"])
                            .creation_flags(0x08000000)
                            .output();
                        for _ in 0..40 {
                            std::thread::sleep(std::time::Duration::from_millis(150));
                            if ready() {
                                CONNECT_FAIL_STREAK.store(0, Ordering::SeqCst);
                                dlog("daemon relaunched via scheduled task (elevated)");
                                return;
                            }
                        }
                        // ② 退回直接启动（无提权：桌面可用，游戏通道可能受限）
                        let _ = std::process::Command::new(install_dir().join("dada_engine.exe"))
                            .creation_flags(0x08000000)
                            .spawn();
                        dlog("daemon relaunch fallback: direct spawn (NOT elevated)");
                        for _ in 0..40 {
                            std::thread::sleep(std::time::Duration::from_millis(150));
                            if ready() {
                                CONNECT_FAIL_STREAK.store(0, Ordering::SeqCst);
                                return;
                            }
                        }
                    });
                }
                false
            }
        }
    }

    /// 鍙戦€佽姹傚苟绛夊緟鍝嶅簲
    pub fn request(&self, req: TsfRequest) -> TsfResponse {
        // 【v285】超时一律不发异步 Reset。v237 的兜底建立在「超时后字母放行
        // 进正文」这个旧前提上，v222 起字母一律吞掉，那条 Reset 只剩副作用：
        // 用另一条连接抢引擎全局锁，把已送达的拼音缓冲清掉。
        let (resp, _) = self.request_batch(&[req], false);
        resp
    }

    /// 【v285】一条连接上**按序**收发多帧，返回「最后一个响应」与「全部帧是否成功」。
    ///
    /// 存在的意义：deferred Reset、超时重放、当前键必须严格串行，且只付一次
    /// connect / 一次锁 / 一次引擎全局锁排队。旧版先同步发 Reset（最坏 200ms
    /// 超时）再发 KeyDown（又一次 200ms），焦点切换后首键 p95 高达 115ms。
    ///
    /// `allow_discard=false` 用于 KeyDown 路径：超时后**绝不**用另一条短连接补发
    /// Reset（v237 的旧兜底）——那条 Reset 会与「可能已被引擎处理的 KeyDown」抢锁，
    /// 把刚打进去的字母清掉，正是首字母消失的根因。
    fn request_batch(&self, reqs: &[TsfRequest], allow_discard: bool) -> (TsfResponse, bool) {
        if !self.connect() {
            self.offline.store(true, Ordering::SeqCst);
            return (TsfResponse::default(), false);
        }
        let mut conn = CONN.lock().unwrap_or_else(|e| e.into_inner());
        let mut stream = match conn.take() {
            Some(s) => s,
            None => {
                self.offline.store(true, Ordering::SeqCst);
                return (TsfResponse::default(), false);
            }
        };
        // 含 KeyDown 的批次单帧放宽到 350ms（引擎 ReloadConfig 持锁 110~260ms），
        // 整批封顶 500ms，避免重放多键时把宿主 UI 线程拖死。
        //
        // 【v338】选词/上屏同样按 350ms 算：实测（pid=24656，2026-11-21）
        // `space select` 之后紧跟 `v285 req FAILED frame#0 read (201ms)` —— 200ms
        // 不够等引擎的锁，请求被判超时、什么都没提交，空格却被我们吞掉 =
        // 用户说的「打字偶尔空格无法上屏」。
        let critical = reqs.iter().any(|r| {
            matches!(
                r,
                TsfRequest::KeyDown { .. } | TsfRequest::SelectCandidate { .. } | TsfRequest::Commit { .. }
            )
        });
        let frame_ms = if critical { REQ_KEY_FRAME_TIMEOUT_MS } else { REQ_FRAME_TIMEOUT_MS };
        let per_frame = std::time::Duration::from_millis(frame_ms);
        let _ = stream.set_read_timeout(Some(per_frame));
        let _ = stream.set_write_timeout(Some(per_frame));
        let batch_t0 = std::time::Instant::now();
        // 【v389】整批预算随帧数放宽（见 REQ_BATCH_EXTRA_FRAME_MS 注释）：固定 500ms
        // 会让长重放批次（Reset + 24 键 + 当前键）注定超时，pending 永不落地。
        let extra_frames = reqs.len().saturating_sub(1) as u64;
        let total_deadline = batch_t0
            + std::time::Duration::from_millis(
                REQ_BATCH_TIMEOUT_MS + extra_frames * REQ_BATCH_EXTRA_FRAME_MS,
            );
        macro_rules! req_fail {
            ($why:expr, $idx:expr) => {{
                self.offline.store(true, Ordering::SeqCst);
                // 【v366】连接本身坏了（write 失败 / 对端关闭）⇒ 不计入"退避"：
                // 表示引擎刚重启或刚被替换，此时应当**立刻**允许下一次重连，
                // 而不是让用户再等 80~640ms。超时（timeout）不走这条：那多半是
                // 引擎持锁慢，重连风暴只会更糟。
                if $why == "write" || $why == "eof" {
                    LAST_CONNECT_TRY_MS.store(0, Ordering::SeqCst);
                    CONNECT_FAIL_STREAK.store(0, Ordering::SeqCst);
                }
                dlog(&format!("v285 req FAILED frame#{} {} ({} frames, {}ms)",
                    $idx, $why, reqs.len(), batch_t0.elapsed().as_millis()));
                if allow_discard {
                    discard_engine_buffer();
                }
                return (TsfResponse::default(), false);
            }};
        }
        let mut buf: Vec<u8> = Vec::new();
        let mut tmp = [0u8; 8192];
        let mut last = TsfResponse::default();
        for (idx, req) in reqs.iter().enumerate() {
            let frame = encode_request(req);
            if stream.write_all(&frame).is_err() {
                req_fail!("write", idx);
            }
            let frame_deadline = (std::time::Instant::now() + per_frame).min(total_deadline);
            let mut got: Option<TsfResponse> = None;
            loop {
                if let Some((r, n)) = decode_response(&buf) {
                    buf.drain(..n);
                    got = Some(r);
                    break;
                }
                if std::time::Instant::now() >= frame_deadline {
                    req_fail!("timeout", idx);
                }
                match stream.read(&mut tmp) {
                    Ok(0) => req_fail!("eof", idx),
                    Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    Err(_) => req_fail!("read", idx),
                }
            }
            last = got.unwrap_or_default();
        }
        // 成功才把连接放回进程级池（失败路径不放回 = 断连，下一键重连）
        *conn = Some(stream);
        let el = batch_t0.elapsed().as_millis();
        if el > 50 {
            dlog(&format!("v285 req batch slow {}ms frames={} handled={}", el, reqs.len(), last.handled));
        }
        if !last.commit_text.is_empty() {
            dlog(&format!(
                "resp commit={:?} handled={} composing={} preedit={:?}",
                last.commit_text, last.handled, last.composing, last.preedit
            ));
        }
        (last, true)
    }

    /// 【v285】所有会改变引擎会话状态的按键请求统一走这里：
    /// `Reset(如需) → 超时重放字母(如需) → 本次请求`，同一条连接按序发。
    fn request_main(&self, req: TsfRequest, sid: u64, allow_replay: bool) -> (TsfResponse, bool) {
        let (prefix, replayed) = self.take_prefix(sid, allow_replay);
        let mut batch = prefix;
        batch.push(req.clone());
        let (resp, ok) = self.request_batch(&batch, false);
        let cur_key = match &req {
            TsfRequest::KeyDown { vkey, ch, ctrl, shift, alt, sid: _ } => Some(KeyStroke {
                vkey: *vkey, ch: *ch, ctrl: *ctrl, shift: *shift, alt: *alt,
            }),
            _ => None,
        };
        if ok {
            self.finish_prefix(sid, &replayed);
            match cur_key {
                // 只有「字母 + 仍在组词」才把本键记进 trace；上屏 / 选词 /
                // 组词结束一律清空，避免下次重放出旧串。
                Some(k) if k.is_plain_letter()
                    && resp.commit_text.is_empty() && !resp.preedit.is_empty() =>
                {
                    trace_append(sid, k);
                }
                // 退格：删掉 trace 里最后一个字母
                Some(k) if k.vkey == 0x08 && !resp.preedit.is_empty() => trace_pop(sid),
                // 其它非字母键（数字/符号）且仍在组词：trace 保持原样
                Some(_) if resp.commit_text.is_empty() && !resp.preedit.is_empty() => {}
                _ => trace_set(sid, Vec::new()),
            }
            (resp, true)
        } else {
            // 本次键也没拿到响应：把「已确认串 + 本次字母」存成 pending，
            // 下一键 Reset 后原序重放。绝不补发异步 Reset。
            let mut keys = if replayed.is_empty() { trace_get(sid) } else { replayed };
            if let Some(k) = cur_key {
                if k.is_plain_letter() {
                    keys.push(k);
                }
            }
            self.fail_prefix(sid, keys);
            (TsfResponse::default(), false)
        }
    }

    /// 取出「前缀请求」（只窥视状态，发送成功后由 finish_prefix 落地）。
    fn take_prefix(&self, sid: u64, allow_replay: bool) -> (Vec<TsfRequest>, Vec<KeyStroke>) {
        let mut need_reset = self.need_daemon_reset.load(Ordering::SeqCst);
        let replay = if allow_replay { replay_peek(sid, now_ms()) } else { None };
        // 【v389】replay_peek 刚丢弃的过期 pending 也算：本键直接带上 Reset。
        if REPLAY_DROPPED_RESET.swap(false, Ordering::SeqCst) {
            need_reset = true;
        }
        if !allow_replay {
            replay_clear();
            trace_set(sid, Vec::new());
        }
        if !need_reset && replay.is_none() {
            return (Vec::new(), Vec::new());
        }
        // 只要有前缀就先 Reset：重放幂等（引擎哪怕已处理过旧键也会先清空）+
        // 顺便兜底换文档后的残缓冲。
        let mut reqs = vec![TsfRequest::Reset { sid }];
        let mut keys: Vec<KeyStroke> = Vec::new();
        if let Some(k) = replay {
            let n = k.len().min(REPLAY_MAX_KEYS);
            keys.extend_from_slice(&k[k.len() - n..]);
            reqs.extend(keys.iter().map(|x| x.into_request(sid)));
        }
        dlog(&format!("v285 prefix reset={need_reset} replay={}", keys.len()));
        (reqs, keys)
    }

    fn finish_prefix(&self, sid: u64, replayed: &[KeyStroke]) {
        self.need_daemon_reset.store(false, Ordering::SeqCst);
        replay_clear();
        if !replayed.is_empty() {
            trace_set(sid, replayed.to_vec());
            dlog(&format!("v285 replay OK n={} -> engine buffer restored", replayed.len()));
        }
    }

    fn fail_prefix(&self, sid: u64, keys: Vec<KeyStroke>) {
        // need_daemon_reset 保留：下次继续尝试。绝不走 fire_and_forget Reset。
        let n = keys.len();
        if n == 0 {
            replay_clear();
        } else {
            replay_save(sid, keys);
        }
        trace_set(sid, Vec::new());
        dlog(&format!("v285 prefix FAILED -> pending n={n}"));
    }

/// 语言栏按钮：本地镜像中英 + 写 conversion compartment + 刷新按钮图标
    ///（回调线程安全：无阻塞 I/O；daemon 通知由按键路径/按钮回调另行 fire-and-forget）。
    pub fn set_ascii(&self, ascii: bool) {
        let changed = self.ascii_mode.swap(ascii, Ordering::SeqCst) != ascii;
        crate::lang_bar::SHARED_ASCII.store(ascii, Ordering::SeqCst);
        // 【v234】本函数是本地 ascii 的唯一写入者 ⇒ 在这里记录"已推给 daemon 的值"，
        // 按键路径据此决定是否还需要纠偏（避免每键一条广播）。
        LAST_PUSHED_ASCII.store(if ascii { 1 } else { 0 }, Ordering::SeqCst);
        if changed {
            // 【v73】同步 conversion compartment（任务栏「中/英」状态源）+ 刷新语言栏按钮
            let tm = self.thread_mgr.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let cid = self.client_id.load(Ordering::SeqCst);
            if let Some(tm) = tm {
                crate::lang_bar::set_conversion_compartment(&tm, cid, ascii);
            }
            crate::lang_bar::refresh_text();
        }
    }

}

/// 【v237】DLL 放弃一次请求（超时/断连）时，必须让引擎**也**丢弃该会话的缓冲。
///
/// 背景（用户 2026-10-29 报「打多个字，中间输出两个重复拼音」＋「切到某些软件后
/// 打不出中文，等一会儿才恢复」）：引擎在 `ReloadConfig`（每次 ActivateEx 都发）
/// 里重建索引，实测持锁 110~260ms、偶发 1.2s，而 `request` 的等待上限只有 200ms。
/// 一旦超时，DLL 判定"引擎没处理"并把按键放行给应用（字母直接进正文），可引擎
/// **照样**把这几个键写进了自己的拼音缓冲。两边就此分叉：
///   · 正文里已经有 `zhe` 这半截字母；
///   · 引擎缓冲里也有 `zhe`，下一次成功请求返回的 preedit 又把它们显示一遍。
/// 用户看到的就是「打一串字，中间冒出两段重复拼音」。
///
/// 所以放弃请求时必须补一条 `Reset`：引擎按序处理完那条超时的键，紧接着就清空
/// 缓冲，与"字母已进正文"这个既成事实对齐。用独立短连接 + 后台线程，绝不在
/// 宿主 UI 线程上等（v57 铁律）。
fn discard_engine_buffer() {
    fire_and_forget(TsfRequest::Reset { sid: cur_sid() });
}

/// 语言栏左键切换：fire-and-forget 通知 daemon（独立后台连接，绝不动
/// 进程级 CONN——按键线程可能正持锁读写；也绝不阻塞回调线程，v57 铁律）。
/// 失败静默：下一次按键 request 会把 ascii_mode 同步回 daemon 真值。
/// v63：自由函数，供进程级语言栏按钮调用。
pub static ANY_COMPOSING: AtomicBool = AtomicBool::new(false);

/// OPENCLOSE / Ctrl+Space：统一中英切换（本地 + daemon + 语言栏）
pub fn toggle_ascii_via_openclose() {
    let new_ascii = !crate::lang_bar::SHARED_ASCII.load(Ordering::SeqCst);
    crate::lang_bar::SHARED_ASCII.store(new_ascii, Ordering::SeqCst);
    // 同步所有实例的 ascii_mode
    // (DadaTsf.ascii_mode 在 handle_key 里读；这里用 SHARED 作为真源)
    send_ascii_fire_and_forget(new_ascii);
    LAST_CSPACE_MS.store(now_ms(), Ordering::SeqCst);
    crate::lang_bar::refresh_text();
    dlog(&format!("toggle_ascii_via_openclose -> {new_ascii}"));
}

pub fn is_any_composing() -> bool {
    ANY_COMPOSING.load(Ordering::SeqCst)
}

/// 后台线程发一条请求、读掉响应即断开：调用方（TSF 回调线程）零阻塞（v57 铁律）。
fn fire_and_forget(req: TsfRequest) {
    let payload = encode_request(&req);
    std::thread::spawn(move || {
        if let Ok(mut s) = PipeStream::connect(std::time::Duration::from_millis(200)) {
            let _ = s.set_write_timeout(Some(std::time::Duration::from_millis(500)));
            let _ = s.write_all(&payload);
            // 读掉响应避免 daemon 侧写阻塞（不关心内容）
            let _ = s.set_read_timeout(Some(std::time::Duration::from_millis(500)));
            let mut buf = [0u8; 64];
            let _ = s.read(&mut buf);
        }
    });
}

pub fn send_ascii_fire_and_forget(ascii: bool) {
    remember_mode_for_foreground(ascii);
    fire_and_forget(TsfRequest::SetAsciiMode { sid: cur_sid(), ascii });
}

/// 【v385】候选窗右键动作：把「固定到首位 / 删除该候选」用独立短连接发给引擎。
///
/// 不复用进程级 CONN：右键是低频操作，且发生在候选窗/菜单线程，绝不能被按键
/// 线程的锁/退避状态牵连，也不能反过来卡住按键路径。成功（`resp.ok`）返回 true。
pub fn send_cand_action(sid: u64, pin: bool, word: &str) -> bool {
    let req = if pin {
        TsfRequest::PinCandidate {
            sid,
            word: word.to_string(),
        }
    } else {
        TsfRequest::BlockCandidate {
            sid,
            word: word.to_string(),
        }
    };
    let payload = encode_request(&req);
    let mut s = match PipeStream::connect(std::time::Duration::from_millis(200)) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let _ = s.set_nodelay(true);
    let _ = s.set_write_timeout(Some(std::time::Duration::from_millis(500)));
    if s.write_all(&payload).is_err() {
        return false;
    }
    let _ = s.set_read_timeout(Some(std::time::Duration::from_millis(800)));
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 4096];
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(800);
    loop {
        if let Some((resp, _n)) = decode_response(&buf) {
            dlog(&format!(
                "v385 cand action pin={pin} word={word:?} ok={} cands={}",
                resp.ok,
                resp.candidates.len()
            ));
            return resp.ok;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        match s.read(&mut tmp) {
            Ok(0) => return false,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(_) => return false,
        }
    }
}

// ============ 【v334】每个窗口各自记住中/英状态 ============

/// 窗口 → 中英状态（`true` = 英文/直通）。键是**顶层窗口**句柄的低位。
///
/// 用户要求：在一屏英文的窗口里切过一次英文，下次再切回这个窗口还是英文，
/// 而不是跟着全局状态变成中文。所以按窗口记，切焦点时把目标窗口的状态套回来。
///
/// 为什么放在进程内：DLL 由每个宿主进程各加载一份，而"窗口"天然属于某个进程，
/// 那个进程恰好就记着它的状态；跨应用切回来时同一进程的同一张表还活着。
static MODE_BY_HWND: Mutex<Option<(Vec<(isize, bool)>, isize)>> = Mutex::new(None);
/// 最近一次「按窗口恢复模式」的时刻（ms）：这段时间内不许用引擎回的旧 ascii
/// 反向覆盖（SetAsciiMode 走的是独立后台连接，和紧接着的首键存在竞态）。
static LAST_MODE_RESTORE_MS: AtomicU64 = AtomicU64::new(0);
/// 【v379】中文标点状态（引擎侧 `punct_mode` 的本地镜像，默认开）。
///
/// OnTestKeyDown 必须知道它：中文标点模式下一个 `,` 会被引擎改写成「，」，
/// 那就得认领（否则键根本不进 OnKeyDown，引擎没机会上屏）；英文标点模式下
/// 引擎原样放行，认领就是把键吞成空气。每次请求的响应都会把 daemon 真值
/// 同步回来（见 `adopt ascii` 那段），Ctrl+. 另外本地翻转一次。
static PUNCT_MODE: AtomicBool = AtomicBool::new(true);
/// 当前所在窗口（顶层句柄）。组词现场按它存，所以在**焦点事件改变它之前**取值。
static CURRENT_WIN: AtomicIsize = AtomicIsize::new(0);
/// 进程内最多记多少个窗口（超出按最近最少使用淘汰）
const MODE_HWND_CAP: usize = 48;

fn fg_hwnd_key() -> isize {
    let h = unsafe { GetForegroundWindow() };
    let raw = h.0 as isize;
    if raw == 0 {
        return 0;
    }
    // 用顶层窗口（根）作键：同一个应用的不同子窗口不应各记一份，
    // 而浏览器/Electron 的子窗口句柄换得很勤，子窗口做键会记不住。
    let root = unsafe {
        use windows::Win32::UI::WindowsAndMessaging::GetAncestor;
        use windows::Win32::UI::WindowsAndMessaging::GA_ROOT;
        GetAncestor(h, GA_ROOT)
    };
    let r = root.0 as isize;
    if r != 0 { r } else { raw }
}

fn with_mode_map<R>(f: impl FnOnce(&mut Vec<(isize, bool)>, &mut isize) -> R) -> R {
    let mut g = MODE_BY_HWND.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        *g = Some((Vec::new(), 0));
    }
    let (map, last) = g.as_mut().unwrap();
    f(map, last)
}

/// 记录「当前前台窗口此刻的中英状态」，供下次切回来时套用。
fn remember_mode_for_foreground(ascii: bool) {
    let key = fg_hwnd_key();
    if key == 0 {
        return;
    }
    CURRENT_WIN.store(key, Ordering::SeqCst);
    with_mode_map(|map, _last| {
        if let Some(e) = map.iter_mut().find(|(k, _)| *k == key) {
            e.1 = ascii;
            return;
        }
        map.push((key, ascii));
        if map.len() > MODE_HWND_CAP {
            map.remove(0);
        }
    });
}

/// 焦点换到别的窗口：先把**上一个**窗口的状态存好，再把目标窗口的状态套回来
/// （目标窗口没见过就按当前状态记一份）。返回是否真的切换了窗口。
///
/// 同一个窗口重复发焦点事件时**什么都不做** —— 旧版会拿当前状态把记忆覆盖掉，
/// 结果"切到英文窗口再点一下输入框就又被记成中文"，记忆形同虚设。
pub fn switch_window_mode_on_focus() -> bool {
    let key = fg_hwnd_key();
    if key == 0 {
        return false;
    }
    let cur = crate::lang_bar::SHARED_ASCII.load(Ordering::SeqCst);
    let prev = CURRENT_WIN.swap(key, Ordering::SeqCst);
    if prev == key {
        return false;
    }
    // 【v370】设置里新增「记住每个窗口的中英文状态」，默认开。
    // 关掉后：CURRENT_WIN 仍然更新（写入前的窗口归属校验要用它），
    // 但不再按窗口套用/记录中英状态 —— 全局一个状态，切窗口不变，
    // 与微软拼音的行为一致。
    if reg_dword("RememberWindowMode", 1) == 0 {
        return false;
    }
    let mut applied: Option<bool> = None;
    with_mode_map(|map, last| {
        if prev != 0 {
            match map.iter_mut().find(|(k, _)| *k == prev) {
                Some(e) => e.1 = cur,
                None => {
                    map.push((prev, cur));
                    if map.len() > MODE_HWND_CAP {
                        map.remove(0);
                    }
                }
            }
        }
        *last = key;
        applied = Some(match map.iter_mut().find(|(k, _)| *k == key) {
            Some(e) => e.1,
            None => {
                map.push((key, cur));
                if map.len() > MODE_HWND_CAP {
                    map.remove(0);
                }
                cur
            }
        });
    });
    if let Some(want) = applied {
        if want != cur {
            LAST_MODE_RESTORE_MS.store(now_ms(), Ordering::SeqCst);
            crate::lang_bar::SHARED_ASCII.store(want, Ordering::SeqCst);
            LAST_PUSHED_ASCII.store(if want { 1 } else { 0 }, Ordering::SeqCst);
            fire_and_forget(TsfRequest::SetAsciiMode { sid: cur_sid(), ascii: want });
            // 语言栏按钮/任务栏「中/英」跟着刷新
            if let Some(tsf) = current_tsf() {
                let tm = tsf.thread_mgr.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let cid = tsf.client_id.load(Ordering::SeqCst);
                if let Some(tm) = tm {
                    crate::lang_bar::set_conversion_compartment(&tm, cid, want);
                }
            }
            crate::lang_bar::refresh_text();
            dlog(&format!(
                "v334 focus window 0x{key:x} -> restore {}",
                if want { "EN" } else { "CN" }
            ));
        } else {
            dlog(&format!(
                "v334 focus window 0x{key:x} -> keep {}",
                if cur { "EN" } else { "CN" }
            ));
        }
    }
    true
}

/// 语言栏菜单设置输入方案：0 全拼 / 1 双拼。daemon 侧只有一个全局会话（sid 0），
/// 所以从语言栏进程改一次，所有应用的下一次按键都跟着变。
pub fn set_schema_fire_and_forget(schema: u8) {
    fire_and_forget(TsfRequest::SetSchema { sid: cur_sid(), schema });
    dlog(&format!("langbar set schema -> {schema}"));
}

/// 查当前方案（0 全拼 / 1 双拼），供右键菜单打勾。
///
/// 【只在菜单线程里调用】本函数是同步阻塞 I/O（300ms 超时）——TSF 回调线程
/// 绝不能碰。单独开一条短连接：共用连接归 DadaTsf::request 串行使用，不能借用。
/// 任何失败一律返回 0（全拼），宁可勾错也不让菜单弹不出来。
pub fn daemon_query_schema() -> u8 {
    let frame = encode_request(&TsfRequest::GetState { sid: cur_sid() });
    if let Ok(mut s) = PipeStream::connect(std::time::Duration::from_millis(300)) {
        let _ = s.set_write_timeout(Some(std::time::Duration::from_millis(300)));
        let _ = s.set_read_timeout(Some(std::time::Duration::from_millis(300)));
        if s.write_all(&frame).is_ok() {
            let mut buf = vec![0u8; 4096];
            if let Ok(n) = s.read(&mut buf) {
                if let Some((resp, _)) = decode_response(&buf[..n]) {
                    // 【v382】方案名 → 序号：0 全拼 / 1 双拼 / 2 五笔
                    return match resp.schema.as_str() {
                        "双拼" => 1,
                        "五笔" => 2,
                        _ => 0,
                    };
                }
            }
        }
    }
    0
}

impl DadaTsf {
    /// 发 daemon 请求前（主线程、按键栈内）探测系统插入符矩形写入 caret_pos。
    /// 纯 Win32 调用（非 TSF API），TSF 回调栈内安全；首键候选窗直接用它定位，
    /// 不必等异步 edit-session 的 GetTextExt。
    fn probe_system_caret(&self) {
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, GetGUIThreadInfo};
            let mut g = windows::Win32::UI::WindowsAndMessaging::GUITHREADINFO {
                cbSize: core::mem::size_of::<windows::Win32::UI::WindowsAndMessaging::GUITHREADINFO>()
                    as u32,
                ..Default::default()
            };
            if GetGUIThreadInfo(0, &mut g).is_ok()
                && g.flags.0 & 1 != 0
            {
                let r = g.rcCaret;
                if r.right > r.left || r.bottom > r.top {
                    // 【v82】防客户区坐标冒充屏幕坐标：rcCaret 必须落在当前焦点
                    // 窗口的屏幕矩形内。不支持 caret 通知的应用会返回小的客户区
                    // 值（如 1,16），直接用会把候选窗钉到屏幕左上角。
                    let ok = if !g.hwndFocus.is_invalid() {
                        let mut wr = core::mem::zeroed();
                        GetWindowRect(g.hwndFocus, &mut wr)
                            .map(|_| {
                                r.right >= wr.left && r.right <= wr.right
                                    && r.bottom >= wr.top && r.bottom <= wr.bottom
                            })
                            .unwrap_or(false)
                    } else {
                        false
                    };
                    if ok {
                        let pv = (r.right, r.bottom);
                        *self.caret_pos.lock().unwrap_or_else(|e| e.into_inner()) = pv;
                        // 【v285】登记"上一次有效光标"，供自绘输入框拿不到 caret 时回退
                        *self.last_good_caret.lock().unwrap_or_else(|e| e.into_inner()) = pv;
                    } else {
                        dlog(&format!(
                            "probe caret ({},{}) outside focus window rect -> rejected",
                            r.right, r.bottom
                        ));
                    }
                }
            }
        }
    }

    /// 请求编辑会话（异步；Chromium 重入安全）
    pub(crate) fn request_edit_session<F: FnMut(u32) + 'static>(&self, f: F) {
    unsafe {
        let mut ctx = self.focus_context.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(_) = ctx.clone() else {
            // 【v232】静默失败是灾难：所有 SetText / EndComposition 都会凭空消失，
            // 用户看到的就是「上屏的字没进去、拼音留在框里」。至少留痕。
            dlog("edit session SKIPPED: focus_context is None (write dropped)");
            return;
        };
        // 【v274】自愈：上一次请求若**没有执行**（`DoEditSession` 没来），说明
        // 当前这条 context 是宿主换出来的"只回 S_OK"的坏对象 ⇒ 立刻切回
        // 上一个确认能执行的 context 再发。
        //
        // 判据必须是"执行没执行"，不能用返回值：Chromium 在宿主杀掉组词后换出的
        // 新 context 上，`RequestEditSession` 一样返回 S_OK，但 `DoEditSession`
        // 从此刻起再也不出现（实测 Edge：打 nihao 连候选都不显示、空格不提交）。
        // 而同一文档上的旧 context 一直能写。
        {
            let req = self.req_seq.load(Ordering::SeqCst);
            let ent = self.enter_seq.load(Ordering::SeqCst);
            let pending_ms = now_ms().saturating_sub(self.last_req_ms.load(Ordering::SeqCst));
            if req > ent && pending_ms > 120 {
                let fb = self.good_ctx.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if let Some(g) = fb {
                    let cur_raw = ctx.as_ref().map(|c| windows::core::Interface::as_raw(c) as usize);
                    let g_raw = windows::core::Interface::as_raw(&g) as usize;
                    if cur_raw != Some(g_raw) {
                        dlog(&format!(
                            "edit path DEAD on ctx=0x{:x} (req#{} vs enter#{}, {}ms) -> retry on LAST-GOOD ctx=0x{:x}",
                            cur_raw.unwrap_or(0), req, ent, pending_ms, g_raw
                        ));
                        ctx = Some(g);
                    }
                }
            }
        }
        let ctx = ctx.unwrap();
        let tid = self.client_id.load(Ordering::SeqCst);
        let edit: windows::core::ComObject<EditSession> = EditSession(RefCell::new(Box::new(f))).into();
        let edit: ITfEditSession = edit.to_interface();
        // 【v259 关键修复】会话对象必须活到 `DoEditSession` 被执行。
        //
        // 实测（Edge/Chromium，`_cef_one.py I`）：前 3 次上屏的 `DoEditSession`
        // 都在 `RequestEditSession` 的**同一毫秒**执行（宿主同步调用，此时对象
        // 还活着）；从第 4 次起宿主改成异步排队，闭包就再也不执行了 —— 而
        // `RequestEditSession` 依旧返回 S_OK，日志上什么都看不出来。
        // 正文表现：`我今天很` / `jei lun` 上屏失败，用户说的「打字会丢」。
        //
        // 根因：Chromium **不 AddRef** 传进去的 ITfEditSession。旧代码让
        // `ComObject` 在函数返回时析构 → 对象没了 → 异步会话静默丢弃。
        //
        // 不能直接 `mem::forget`（每键 1~3 个对象，长期运行必然涨内存），
        // 所以进线程局部池，超时 5 秒后统一释放（见 `EDIT_PENDING`）。
        reap_edit_sessions();
        let keep = edit.clone();
        dlog(&format!(
            "edit session REQ ctx=0x{:x} tid={tid} sync",
            windows::core::Interface::as_raw(&ctx) as usize
        ));
        // 【v266】改用 TF_ES_SYNC。
        //
        // 实测（Edge/Chromium）：`TF_ES_ASYNC` 的会话会被宿主**静默丢弃** ——
        // `RequestEditSession` 返回 S_OK、对象也还活着（对象池 live=23），
        // 但 `DoEditSession` 就是不出现，正文不动。表现是"打字随机丢字/拼音残留"，
        // 而且丢与不丢完全看宿主心情（同一用例有时全过有时丢最后一段）。
        // 同步会话在 `OnKeyDown` 内直接执行，不经过宿主的任务队列，绕开这个问题；
        // 同时 commit1/commit2 不再交叉，也就没有当年 fail fast 0xc0000409 的隐患。
        if let Err(e) = ctx.RequestEditSession(tid, &edit, TF_ES_READWRITE | TF_ES_ASYNC) {
            // 宿主拒绝编辑会话（TS_E_NOFOCUS / E_FAIL 等）：本次写入作废。
            // 旧代码 `let _ =` 把这个错误吞了，于是"打字没反应"永远查不出原因。
            dlog(&format!(
                "edit session REJECTED hr=0x{:08X} (write dropped)",
                e.code().0 as u32
            ));
        }
        // 【v274】自愈记账：发出去就 +1，`DoEditSession` 执行时 +1。
        *self.inflight_ctx.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx.clone());
        self.req_seq.fetch_add(1, Ordering::SeqCst);
        self.last_req_ms.store(now_ms(), Ordering::SeqCst);
        EDIT_PENDING.with(|p| {
            let mut g = p.borrow_mut();
            g.push((keep, now_ms()));
            dlog(&format!("edit session pooled live={} tid={}", g.len(), unsafe {
                windows::Win32::System::Threading::GetCurrentThreadId()
            }));
        });
    }
    }

    /// 【v232】按键回调自带 `pic`（本次按键所属的 ITfContext，msctf 传进来的**当前**上下文）。
    ///
    /// 旧实现完全没用它，所有写入都靠 `focus_context`——而那个字段只在
    /// `OnSetFocus` 里更新。宿主（QQ / 豆包 / Chromium 系）在候选窗弹出、
    /// 子框架切换、重绘时会先给一个 `pdimfocus=None` 的 OnSetFocus，
    /// 把 `focus_context` 置空；回到同一文档时又不一定再触发 OnSetFocus。
    /// 结果：之后每一次上屏都被静默丢弃（引擎以为上屏成功），
    /// 用户看到"打出来的字没了 / 只剩几个裸字母"。
    /// 用按键自带的 pic 兜底刷新，成本只有一次指针比较。
    pub(crate) fn refresh_focus_context(&self, pic: &Ref<'_, ITfContext>) {
        let Some(ctx) = pic.cloned() else { return };
        let mut g = self.focus_context.lock().unwrap_or_else(|e| e.into_inner());
        let same = match &*g {
            Some(cur) => std::ptr::eq(
                windows::core::Interface::as_raw(cur),
                windows::core::Interface::as_raw(&ctx),
            ),
            None => false,
        };
        if !same {
            let was_none = g.is_none();
            *g = Some(ctx);
            dlog(if was_none {
                "focus_context restored from key event pic (was None)"
            } else {
                "focus_context refreshed from key event pic (was stale)"
            });
        }
    }

    /// 鍐欎細璇濆唴锛氭洿鏂扮粍璇嶆枃鏈?+ 鍊欓€夌獥
    /// 【v395】部分选词/提交带残余拼音：先刷候选窗，把残余拼音的文档写入延后
    /// 到 commit1/commit2 收尾之后（消息窗 40ms 定时器），避免三方编辑会话竞态。
    fn schedule_residual_sync(&self, resp: &TsfResponse) {
        let doc_id = current_focus_doc_id();
        *PENDING_RESIDUAL.lock().unwrap_or_else(|e| e.into_inner()) = Some(PendingResidual {
            resp: resp.clone(),
            doc_id,
        });
        self.update_candidate_window(resp);
        if !crate::box_translate::post_residual_sync() {
            // 消息窗不存在（未 Activate/无宿主消息循环）：退回原来的立即写入
            PENDING_RESIDUAL.lock().unwrap_or_else(|e| e.into_inner()).take();
            self.sync_composition(resp);
        }
    }

    fn sync_composition(&self, resp: &TsfResponse) {
        // 【v405】拼音显示位置 = 候选栏：不向应用输入框写组字串，也不建 TSF composition，
        // 只把拼音放到候选窗左侧 hint 并保持候选窗可见；上屏走 commit_text 直接插入文本。
        if resp.preedit_in_candidate && resp.composing {
            *self.last_resp.lock().unwrap_or_else(|e| e.into_inner()) = Some(resp.clone());
            *self.last_preedit.lock().unwrap_or_else(|e| e.into_inner()) = String::new();
            self.composing.store(true, Ordering::SeqCst);
            ANY_COMPOSING.store(true, Ordering::SeqCst);
            self.update_candidate_window(resp);
            return;
        }
        // 【v333】存一份最近的响应：焦点被抢走再回来时，靠它把拼音/候选原样重建
        // （重建不需要再问引擎，引擎缓冲本来就没被清）。
        *self.last_resp.lock().unwrap_or_else(|e| e.into_inner()) = Some(resp.clone());
        // 提交(EndComposition)是异步编辑会话：若刚提交完立即再组词(StartComposition)，
        // 两个编辑会话在宿主(Chromium)侧交叉 → fail fast 0xc0000409。
        // 提交后 80ms 内跳过编辑会话（只更新候选窗），下个键再补组词。
        let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        if now_ms.saturating_sub(self.last_commit_ms.load(Ordering::SeqCst)) < 150 {
            self.update_candidate_window(resp);
            return;
        }
    unsafe {
        let resp2 = resp.clone();

        self.request_edit_session(move |ec| {
            dlog("sync edit start");
            let Some(ctx) = self_ctx() else { dlog("sync no ctx"); return };
            dlog("sync GetSelection...");
            let mut sel = [TF_SELECTION::default()];
            let mut fetched = 0u32;
            if ctx
                .GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)
                .is_err()
                || fetched == 0
            {
                // GetSelection 失败（失焦/切换/TSF 异常）：必须清理 composition 状态，
                // 否则残留状态在宿主(Chromium)侧触发 CHECK -> fail fast（搜狗同类崩溃）
                if let Some(tsf) = current_tsf() {
                    // v15: 锁限定（EndComposition 回调重入）
                    let comp_opt = { tsf.composition.lock().unwrap_or_else(|e| e.into_inner()).clone() };
                    if let Some(c) = comp_opt {
                        let _ = c.EndComposition(ec);
                    }
                    *tsf.composition.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    tsf.comp_len.store(0, Ordering::SeqCst);
                    tsf.composing.store(false, Ordering::SeqCst);
                    ANY_COMPOSING.store(false, Ordering::SeqCst);
                }
                dlog("GetSelection fail: composition cleared");
                return;
            }
            let mut sel_range = match (*sel[0].range).clone() {
                Some(r) => r,
                None => return,
            };
            // 缁勮瘝鏇挎崲锛氭湁缁勮瘝鈫扜etRange 鏁翠綋鏇挎崲锛涙棤鈫掑綋鍓嶉€夊尯鎻掑叆
            let mut comp = current_tsf()
                .and_then(|t| t.composition.lock().unwrap_or_else(|e| e.into_inner()).clone());
            let write_range: ITfRange = match &comp {
                Some(c) => match c.GetRange() {
                    Ok(r) => r,
                    Err(_) => {
                        // 澶辨晥 composition锛堜笂灞忓悗娈嬬暀锛夛細缁撴潫骞舵竻鐞嗭紝鐢ㄥ綋鍓嶉€夊尯閲嶅缓
                        let _ = c.EndComposition(ec);
                        if let Some(tsf) = current_tsf() {
                            *tsf.composition.lock().unwrap_or_else(|e| e.into_inner()) = None;
                            tsf.comp_len.store(0, Ordering::SeqCst);
                            tsf.composing.store(false, Ordering::SeqCst);
                            ANY_COMPOSING.store(false, Ordering::SeqCst);
                        }
                        // 【v239 关键】必须把本地 comp 也置 None。
                        // 旧代码只清了 `tsf.composition`，本地 `comp` 仍是那个已经失效的
                        // 组词对象 ⇒ 下面 `if comp.is_none()` 判为 false ⇒ 走 `write_range.SetText`
                        // 把 preedit **当正文插进文档**，而 EndComposition 又把上一段
                        // preedit 留在了文档里 ⇒ 用户看到同一串拼音出现两遍
                        // （报障原图："把海上钢琴师yi dunyi dun一顿"）。
                        // 置 None 后走 StartComposition 分支，重新建一个真组词。
                        comp = None;
                        sel_range.clone()
                    }
                },
                None => {
                    dlog("sync comp=None -> sel path");
                    // 【v384 修「全选残留拼音再打字 → 出现一堆拼音」】
                    //
                    // 用户操作：文档里留下了上一轮被宿主固化的裸拼音（`cho`），
                    // 他把这几个字母全选，再按键盘继续打 —— 组字区变成 `chochon`。
                    // 原因：`write_range` 取的是**当前选区**，`StartComposition` 起在
                    // 选区起点，SetText 只替换自己那段范围 ⇒ 选区里的旧字母原地留下，
                    // 新的 preedit 紧贴在它们后面写入，界面上就是「旧串 + 新串」拼接。
                    //
                    // 输入法语义上「选中后输入 = 替换选中内容」，所以这里先把选区读一遍，
                    // 只有确认是**裸拼音**（纯 ASCII 字母/空格/撇号、长度有限）才清空；
                    // 用户选中的是正常正文时一个字都不动，交还给宿主原有行为。
                    {
                        let mut buf = vec![0u16; 64];
                        let mut got = buf.len() as u32;
                        if sel_range.GetText(ec, 0, &mut buf, &mut got).is_ok() {
                            let n = (got as usize).min(buf.len());
                            let t = String::from_utf16_lossy(&buf[..n]);
                            let pinyinish = !t.is_empty()
                                && t.chars().count() <= 40
                                && t.chars()
                                    .all(|c| c.is_ascii_alphabetic() || c == ' ' || c == '\'');
                            if pinyinish {
                                dlog(&format!(
                                    "sync: clear selected bare pinyin {t:?} before composing"
                                ));
                                let _ = sel_range.SetText(ec, 0, &[]);
                            }
                        }
                    }
                    sel_range.clone()
                }
            };
            let text: Vec<u16> = resp2.preedit.encode_utf16().collect();
            // 先 StartComposition 再 SetText：先写文本会把首字母固化成正文
            if comp.is_none() {
                if let Ok(ctx_comp) = ctx.cast::<ITfContextComposition>() {
                    let sink: Option<ITfCompositionSink> =
                        current_tsf().map(|t| t.this_sink::<ITfCompositionSink>());
                    match ctx_comp.StartComposition(ec, &write_range, sink.as_ref()) {
                        Ok(c) => {
                            dlog("sync StartComp FIRST ok");
                            let r = c.GetRange().ok();
                            if let Some(tsf) = current_tsf() {
                                *tsf.composition.lock().unwrap_or_else(|e| e.into_inner()) = Some(c.clone());
                            }
                            comp = Some(c);
                            if let Some(r) = r {
                                // 范围可能只是光标空点：先按**核实过的**旧 preedit 长度左扩，
                                // 再整段替换。旧实现直接信 `preedit_len` 这个计数器 ——
                                // 计数过期/宿主自己清过时，删掉的是用户正文
                                // （"一个退格键把我输入的都删除"）。
                                let mut old_n = verified_prev_len(ec, &sel_range);
                                if old_n == 0 {
                                    // 【v385】严格核实只看"左侧完整等于 last_preedit"。弹窗/焦点打断回来时，
                                    // 左侧往往只剩半截裸拼音，核实失败 → 不删 → 新组词贴在旧字母后面
                                    // （`cho` + `chon` = `chochon`）。放宽一格再试。
                                    old_n = loose_left_pinyin_len(ec, &sel_range, &resp2.preedit);
                                }
                                if old_n > 0 {
                                    if r.Collapse(ec, TF_ANCHOR_START).is_ok() {
                                        let mut moved = 0i32;
                                        let _ = r.ShiftStart(ec, -old_n, &mut moved, std::ptr::null());
                                        let mut moved2 = 0i32;
                                        let _ = r.ShiftEnd(ec, 0, &mut moved2, std::ptr::null());
                                    }
                                }
                                match r.SetText(ec, 0, &text) {
                                    Ok(_) => dlog("sync SetText replace ok"),
                                    Err(e) => dlog(&format!("sync SetText ERR {e:?}")),
                                }
                            } else {
                                let _ = write_range.SetText(ec, 0, &text);
                            }
                        }
                        Err(e) => {
                            dlog(&format!("sync StartComp FIRST ERR: {e}"));
                            // StartComposition 失败：不要把 preedit 写成正文
                        }
                    }
                }
            } else {
                let _ = write_range.SetText(ec, 0, &text);
            }
            if let Some(tsf) = current_tsf() {
                tsf.preedit_len.store(resp2.preedit.chars().count() as i32, Ordering::SeqCst);
                // 【v239】记下"我们真正写进文档的那串字"，供下次左扩前核实
                *tsf.last_preedit.lock().unwrap_or_else(|e| e.into_inner()) = resp2.preedit.clone();
                // 【v336】文档里此刻是否有待上屏的拼音：给「无现场恢复」当闸门
                LAST_PREEDIT_MS.store(
                    if resp2.preedit.is_empty() { 0 } else { now_ms },
                    Ordering::SeqCst,
                );
            }

            // 棣栨锛氬甫 sink 鍒涘缓缁勮瘝锛坵easel 鍚屾锛?
            let end = match write_range.Clone() {
                Ok(r) => r,
                Err(_) => write_range,
            };
            // 【光标定位】塌缩前用未塌缩的组词范围 GetTextExt 探测屏幕矩形
            // （WeaselTSF 同款：非空范围才返回真实矩形；v41 探测塌缩后的空范围，
            // 记事本返回退化矩形 left==right → 被丢弃 → 恒回退鼠标定位）。
            let mut probe: Option<(i32, i32)> = None;
            if let Ok(view) = ctx.GetActiveView() {
                let mut ext = RECT::default();
                let mut clipped = BOOL::default();
                match view.GetTextExt(ec, &end, &mut ext, &mut clipped) {
                    Ok(_) if ext.bottom > ext.top => probe = Some((ext.right, ext.bottom)),
                    Ok(_) => dlog("caret ext degenerate rect"),
                    Err(e) => dlog(&format!("caret ext ERR: {e}")),
                }
            }
            let _ = end.Collapse(ec, TF_ANCHOR_END);
            if let (Some(tsf), Some(pv)) = (current_tsf(), probe) {
                let mut g = tsf.caret_pos.lock().unwrap_or_else(|e| e.into_inner());
                if *g != pv {
                    dlog(&format!("caret pos ({},{}) was {:?}", pv.0, pv.1, *g));
                    *g = pv;
                }
                drop(g);
                // 【v285】GetTextExt 是唯一可靠的精确坐标来源，务必留档
                *tsf.last_good_caret.lock().unwrap_or_else(|e| e.into_inner()) = pv;
            }
            let new_sel = [TF_SELECTION {
                range: ManuallyDrop::new(Some(end)),
                style: TF_SELECTIONSTYLE {
                    ase: TF_AE_END,
                    fInterimChar: false.into(),
                },
            }];
            let _ = ctx.SetSelection(ec, &new_sel);
            // 【v77 关键】闭包在主线程消息循环内执行，此刻 GetTextExt 的真实
            // caret 坐标已写入。主动重刷候选窗——否则窗口永远停在 request 前
            // 探测的位置（第二键 UI 停在鼠标处的根因）。
            if let Some(tsf) = current_tsf() {
                tsf.update_candidate_window(&resp2);
            }
        });
        // v10: 候选窗更新移回闭包外（闭包内跨线程交互在提交时死锁卡死闪退）
        current_tsf().map(|t| t.update_candidate_window(resp));
        // 鍊欓€夌獥
    }
    }

    /// 鍊欓€夌獥鏇存柊锛堝畾浣?+ 鍐呭锛?
    fn update_candidate_window(&self, resp: &TsfResponse) {
        // 【v363】窗口要画的这一屏是什么版本，就记什么版本 —— 之后用户按数字键/
        // 空格时把它带回引擎做校验（见 CAND_GEN 注释）。
        CAND_GEN.store(resp.cand_gen, Ordering::SeqCst);
        let gen = UI_GEN.fetch_add(1, Ordering::SeqCst) + 1;

        // 自愈：窗口线程异常退出后 hwnd 失效（PostMessage 静默失败 →
        // "候选窗消失但打字照常"）。检测到死窗口就重建。
        // 【v45】防重建风暴：hwnd 未发布（刚 new）期间 is_alive 恒 true 不会重复重建；
        // 再加 500ms 冷却兜底，绝不在按键路径上连环 new 线程。
        {
            let mut g = self.cand.lock().unwrap_or_else(|e| e.into_inner());
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let dead = match g.as_ref() {
                None => true,
                Some(w) => !w.is_alive(),
            };
            // 【v309】冷却 500ms → 120ms：窗口死掉时用户往往在连续打字，
            // 500ms 内敲的键全都"有候选数据但没窗口"，观感就是"要按 - 才出来"。
            // 120ms 足够拦住同一批次里的重复重建，又不会吞掉用户的下一个键。
            if dead && now_ms.saturating_sub(self.cand_rebuild_ms.load(Ordering::SeqCst)) > 120 {
                // 【v244】记清"为什么判死"：hwnd 还没发布（线程建窗前卡住/失败）
                // 和 hwnd 已失效（窗口被销毁）是两种完全不同的故障，
                // 不打出来就只能靠猜。用户报「候选出现慢」= 每次 rebuild 都要
                // 重新建线程+建窗口，那一键的候选窗会晚几十毫秒才冒出来。
                let why = match g.as_ref() {
                    None => "none".to_string(),
                    Some(w) => w.dead_reason(),
                };
                dlog(&format!("cand window dead -> rebuild ({why})"));
                self.cand_rebuild_ms.store(now_ms, Ordering::SeqCst);
                *g = Some(CandidateWindow::new());
            }
        }
        let cand = self.cand.lock().unwrap_or_else(|e| e.into_inner());
        let Some(cand) = cand.as_ref() else { return };

        let mut pos = self.caret_screen_pos();
        // 【v78】定位全失败（caret=0,0；系统插入符/鼠标都拿不到，如某些
        // 焦点切换瞬间）时，复用窗口上次位置——绝不能显示到屏幕左上角。
        if pos == (0, 0) {
            let last = cand.state.lock().unwrap_or_else(|e| e.into_inner());
            if last.x != 0 || last.y != 0 {
                pos = (last.x, last.y);
            } else {
                // 连上次位置都没有：本次先不显示，等下一键真实位置
                dlog("cand no usable pos -> skip update (avoid 0,0)");
                return;
            }
        }
        let (x, y) = pos;

        // 滚轮翻页：消费候选窗累积的 WHEEL_PAGE，翻完重取 resp 再画
        let resp_owned;
        let resp: &TsfResponse = {
            use std::sync::atomic::Ordering;
            let n = crate::cand_window::WHEEL_PAGE.swap(0, Ordering::SeqCst);
            if n != 0 {
                for _ in 0..n.abs().min(5) {
                    if n > 0 {
                        let _ = self.request(TsfRequest::PageDown { sid: cur_sid() });
                    } else {
                        let _ = self.request(TsfRequest::PageUp { sid: cur_sid() });
                    }
                }
                resp_owned = self.request(TsfRequest::GetState { sid: cur_sid() });
                dlog(&format!("wheel page n={} -> page_start={}", n, resp_owned.page_start));
                &resp_owned
            } else {
                resp
            }
        };
        // 【v321 诊断】把引擎回传的候选前 12 条打进日志，用于核对真机候选窗
        // 与引擎输出是否一致（排查"候选窗出现无关词/重复项"）。
        // 【v321】候选诊断日志：默认关闭（每次组字都写会让日志暴涨），
        // 排查"候选窗与引擎输出不一致"时在宿主进程环境里设 `DADA_CAND_LOG=1`
        // 再复现即可看到 preedit / 候选总数 / 前 12 条。
        if std::env::var_os("DADA_CAND_LOG").is_some() && resp.composing && !resp.candidates.is_empty() {
            dlog(&format!(
                "cands preedit={:?} n={} first12={:?}",
                resp.preedit,
                resp.candidates.len(),
                resp.candidates.iter().take(12).collect::<Vec<_>>()
            ));
        }
        let cfg = crate::config::refresh();
        // 【v346】显示列表与「引擎全局下标」一起算：二者必须同序等长。
        // 展开态会跳过模糊音（产品决策，别动），跳过后显示序号就和引擎切片序号
        // 错开了；再加上引擎候选本身是从 page_start 起的切片 —— 选词必须靠这张
        // 表换算，不能拿「页内第几项」当 index 发（用户报的错位就是这个）。
        let (disp_cands, disp_src) = {
            let expanded = self.cand_expanded.load(Ordering::SeqCst);
            let n = if expanded {
                cfg.page_size.clamp(3, 9) * 5
            } else {
                cfg.page_size.clamp(3, 9).max(9)
            };
            let mut out: Vec<String> = Vec::new();
            let mut src: Vec<usize> = Vec::new();
            for (i, w) in resp.candidates.iter().enumerate() {
                if out.len() >= n {
                    break;
                }
                // 翻页/展开不显示模糊音
                if expanded
                    && resp.comments.get(i).map(|c| c == "模糊").unwrap_or(false)
                {
                    continue;
                }
                // 英文状态只允许英文候选：引擎若残留任何中文/纠错尾部候选，这里兜底滤掉
                if resp.ascii_mode
                    && (!w.chars().any(|c| c.is_ascii_alphabetic())
                        || !w
                            .chars()
                            .all(|c| c.is_ascii_alphabetic() || c == ' ' || c == '-' || c == '\''))
                {
                    continue;
                }
                out.push(w.clone());
                src.push(resp.page_start + i);
            }
            (out, src)
        };
        let st = CandidateState {
            sid: cur_sid(),
            assoc: resp.assoc,
            visible: {
                let has = !resp.candidates.is_empty();
                // 无候选就不画窗（避免空白圆角框）；有候选或展开态才显示
                if !has {
                    false
                } else if self.cand_expanded.load(Ordering::SeqCst) {
                    true
                } else {
                    resp.show_candidates && (resp.composing || has)
                }
            },
            x,
            y: y + 4,
            horizontal: cfg.horizontal,
            candidates: disp_cands,
            src_index: disp_src,
            comments: {
                let n = if self.cand_expanded.load(Ordering::SeqCst) {
                    cfg.page_size.clamp(3, 9) * 5
                } else {
                    cfg.page_size.clamp(3, 9)
                };
                resp.comments.iter().take(n).cloned().collect()
            },
            highlight: {
                let cols = cfg.page_size.clamp(3, 9).max(1) as usize;
                let col = self.cand_col.load(Ordering::SeqCst) as usize;
                if self.cand_expanded.load(Ordering::SeqCst) {
                    let row = self.cand_row.load(Ordering::SeqCst) as usize;
                    row * cols + col.min(cols.saturating_sub(1))
                } else {
                    col.min(resp.candidates.len().saturating_sub(1))
                }
            },
            bg: cfg.palette.back,
            fg: cfg.palette.text,
            hl_bg: cfg.palette.hilited_back,
            hl_fg: cfg.palette.hilited_text,
            font_size: cfg.font_px(),
            font_face: cfg.font_face.clone(),
            comment_fg: cfg.palette.comment_text,
            label_fg: cfg.palette.label_text,
            border: cfg.palette.border,
            show_comments: cfg.show_comments,
            comment_on_top: cfg.comment_on_top,
            comment_position: cfg.comment_position,
            page_size: cfg.page_size,
            page_start: resp.page_start,
            total: resp.candidates.len(),
            bg_style: cfg.bg_style,
            anim: (now_ms() % 10_000) as f32 / 1000.0,
            expanded: self.cand_expanded.load(Ordering::SeqCst),
            // 【v400】候选行左侧不再画任何方案标签；开启「拼音显示在候选栏」时，
// 用 hint 位置显示当前组字拼音（不写进应用输入框）。
            hint: if resp.preedit_in_candidate {
                resp.preedit.clone()
            } else {
                String::new()
            },
            row_focus: self.cand_row.load(Ordering::SeqCst) as usize,
            // 【v251】有没有拼音还在组字串里 —— 只有它才决定"要不要被无操作计时收窗"。
            // 用本次引擎响应的 preedit 判断（不用 self.composing：那个状态有异步
            // 提交闭包的竞态，误 true 会让上屏后的联想窗永远不收）。
            // 【v304 补充】Chromium/Edge 的组词 preedit 有时由宿主托管，响应的
            // preedit 会短暂为空，只按 preedit 判断会把"正在组词"误判成"没在打字"
            // → 无操作计时器到点收窗（实测 Edge 地址栏停 3 秒窗口就没了）。
            // 补上「真的有 ITfComposition 对象」这个权威信号。
            composing: !resp.preedit.is_empty()
                || self
                    .composition
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_some(),
        };
        dlog(&format!(
            "cand update n={} horiz={} bg=#{:06X} fg=#{:06X} hl=#{:06X} font={} face={} page={} bg_style={}",
            st.candidates.len(),
            st.horizontal,
            st.bg & 0xFFFFFF,
            st.fg & 0xFFFFFF,
            st.hl_bg & 0xFFFFFF,
            st.font_size,
            st.font_face,
            st.page_size,
            st.bg_style
        ));
        if st.candidates.is_empty() {
            // 组词中/展开态一律不藏，避免候选窗自己消失
            if self.cand_expanded.load(Ordering::SeqCst)
                || self.composing.load(Ordering::SeqCst)
                || !resp.preedit.is_empty()
            {
                dlog("cand keep (composing/expanded)");
                return;
            }
            cand.hide();
            dlog("cand hide (idle empty)");
            return;
        }
        cand.update(st);
    }

    /// 切换方案后给一眼看得见的提示：复用候选窗画一行**纯提示**（无候选），
    /// 1.2s 后由窗口线程的定时器自行收起。
    ///
    /// 为什么不走语言栏：安装目录的 `dada_zh.ico`/`dada_en.ico` 实测是占位色块
    /// （见 `lang_bar::icon_for` 的 v187 注释），在它上面加"双"等于没加。
    /// 为什么主题要重取：候选窗在 ActivateEx 时预创建，state 还是 `Default`
    /// （bg/fg 全 0）——开机后第一件事就按 Ctrl+` 会画出一块黑框黑字。
    fn show_mode_toast(&self, text: &str) {
        let cand = self.cand.lock().unwrap_or_else(|e| e.into_inner());
        let Some(cand) = cand.as_ref() else { return };
        let mut st = cand.state.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let cfg = crate::config::refresh();
        st.bg = cfg.palette.back;
        st.fg = cfg.palette.text;
        st.hl_bg = cfg.palette.hilited_back;
        st.hl_fg = cfg.palette.hilited_text;
        st.comment_fg = cfg.palette.comment_text;
        st.label_fg = cfg.palette.label_text;
        st.border = cfg.palette.border;
        st.font_size = cfg.font_px();
        st.font_face = cfg.font_face.clone();
        st.bg_style = cfg.bg_style;
        st.page_size = cfg.page_size;
        // 【先探当前焦点窗口的系统插入符】Ctrl+` 通常是在**没组词**时按的，此时
        // caret_pos 缓存里还是上一次组词留下的旧坐标（可能是别的应用/别的窗口），
        // 直接拿来用会把提示钉到屏幕左上角（v199 实测 @(17,40)）。
        self.probe_system_caret();
        let (x, y) = self.caret_screen_pos();
        // 【必须校验在前台窗口内】缓存值非空 ≠ 可用；坐标不在当前前台窗口矩形里
        // 就改用鼠标位置，绝不把气泡甩到屏幕角上。
        let (x, y) = if point_in_foreground(x, y) {
            (x, y)
        } else {
            dlog(&format!("mode toast caret ({x},{y}) 不在前台窗口内 -> 用鼠标位置"));
            cursor_pos()
        };
        if x == 0 && y == 0 {
            // 光标/鼠标都拿不到：放弃提示，绝不把气泡甩到屏幕左上角
            dlog("mode toast skipped: no usable pos");
            return;
        }
        st.x = x;
        st.y = y + 4;
        st.visible = true;
        st.expanded = false;
        st.candidates.clear();
        st.comments.clear();
        st.highlight = 0;
        st.page_start = 0;
        st.total = 0;
        st.hint = text.to_string();
        dlog(&format!("mode toast: {text} @({},{})", st.x, st.y));
        cand.update(st);
    }

    /// 鍏夋爣灞忓箷鍧愭爣锛堜紭鍏?GetTextExt 绮剧‘浣嶇疆锛汫etScreenExt 鍏滃簳骞惰鍓埌灞忓箷鍐咃級
    fn caret_screen_pos(&self) -> (i32, i32) {
        let (x, y) = self.caret_pos.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if x != 0 || y != 0 {
            return (x, y);
        }
    unsafe {
        // 兜底 1：系统插入符矩形（标准 EDIT 控件，记事本等可靠；纯 Win32）
        let mut gui = windows::Win32::UI::WindowsAndMessaging::GUITHREADINFO {
            cbSize: core::mem::size_of::<windows::Win32::UI::WindowsAndMessaging::GUITHREADINFO>()
                as u32,
            ..Default::default()
        };
        if windows::Win32::UI::WindowsAndMessaging::GetGUIThreadInfo(0, &mut gui).is_ok()
            && gui.flags.0 & 1 != 0
        {
            let rc = gui.rcCaret;
            if rc.right > rc.left || rc.bottom > rc.top {
                let pv = (rc.right, rc.bottom);
                *self.last_good_caret.lock().unwrap_or_else(|e| e.into_inner()) = pv;
                dlog("cand pos fallback -> system caret");
                return pv;
            }
        }
        // 【v285】兜底 2：上一次有效 caret 坐标。
        // Marvis 这类自绘输入框平时能拿到 GetTextExt，只在换文档后的第一帧
        // 拿不到；旧版直接跳鼠标（实测 5.3%），候选窗会忽然飞走。
        // 必须校验仍在前台窗口矩形内，避免把候选窗甩到上一个窗口的旧位置。
        let (lx, ly) = *self.last_good_caret.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pv) = caret_fallback((lx, ly), point_in_foreground(lx, ly)) {
            dlog(&format!("cand pos fallback -> last good caret ({},{})", pv.0, pv.1));
            return pv;
        }
        // 兜底 3：鼠标位置
        dlog("cand pos fallback -> mouse");
        cursor_pos()
    }
    }

    /// 鍐欎細璇濆唴锛氭彁浜ゆ枃鏈紙鎻掑叆 + 缁堟缁勮瘝锛?
    /// 提交文本：两会话——会话1 SetText 替换 composition 内容，会话2 单独 EndComposition（避免 range 失效收尾卡）
    /// 上屏提交。
    ///
    /// `keep_assoc`（【联想 v249】）：本次上屏之后引擎已经产出了联想候选，
    /// 候选窗要**留在新光标处**继续显示，不能立刻 hide_now 掉。
    ///
    /// 【v340】选词回包丢了、但引擎其实已经把词选掉了的补救。
    ///
    /// 现场（pid=43348，2026-11-21 14:35）：
    /// `select disp=20` → `v285 req FAILED read (214ms)` → 引擎 preedit 从
    /// `yijuexinglai` 变成 `xing lai`，正文里却一个字都没有 —— 用户原话
    /// 「我打的是 一觉醒来，前两个字被吞了」。请求被处理了，只是回包没回来，
    /// 于是 `commit_text` 里那两个字没机会写进文档，而引擎已经把它们从缓冲里删了。
    ///
    /// 判据：超时后问一次 `GetState`，preedit 比选词前**短**了 ⇒ 选词生效。
    /// 这时用本地候选窗里 index=disp 的那段文字补上屏（窗口内容与引擎一致），
    /// 残余拼音交给 `after_select` 正常同步。
    fn recover_lost_select(
        &self,
        sid: u64,
        disp: usize,
        prev_preedit: &str,
    ) -> Option<TsfResponse> {
        let before = prev_preedit.chars().count();
        if before == 0 {
            return None;
        }
        let st = self.request(TsfRequest::GetState { sid });
        if st.preedit.chars().count() >= before {
            return None;
        }
        let text = {
            let g = self.cand.lock().unwrap_or_else(|e| e.into_inner());
            g.as_ref().and_then(|cw| {
                let s = cw.state.lock().unwrap_or_else(|e| e.into_inner());
                s.candidates.get(disp).cloned()
            })
        };
        match text {
            Some(t) if !t.is_empty() => {
                dlog(&format!(
                    "v340 select ack lost -> local commit {t:?} ({prev_preedit:?} -> {:?})",
                    st.preedit
                ));
                self.commit_text(t, true);
            }
            _ => dlog(&format!(
                "v340 select ack lost but no local candidate disp={disp} -> nothing to commit"
            )),
        }
        Some(st)
    }

    /// 【v336】上屏核实：读回光标左侧 `len(commit)` 个字符，确认这段字真写进了文档。
    ///
    /// commit1（SetText）和 commit2（EndComposition）是两个并发异步编辑会话，
    /// 实测同毫秒进入。谁先跑不保证：宿主先 End 掉组词时，commit1 手上那个
    /// range 已经死了 —— `SetText` 返回 S_OK 但文档一个字都没变，用户看到的就是
    /// 「上屏那一刻整段消失」。这里在上屏收尾后只**读**一次核实，没落地才补写。
    ///
    /// 补写前两道闸：读不到（返回 None）不补；末尾还是 ASCII 字母（遗留拼音）
    /// 也不补 —— 补中文会和那截拼音粘在一起，比缺字更糟。
    unsafe fn verify_commit_landed(ec: u32, caret: &ITfRange, text: &str) {
        let units = text.encode_utf16().count();
        if units == 0 {
            return;
        }
        let left = read_left_text(ec, caret, units);
        if matches!(&left, Some(s) if s == text) {
            return;
        }
        let Some(s) = left else {
            dlog("v336 commit verify: left unreadable -> skip");
            return;
        };
        if s.chars()
            .rev()
            .take(units)
            .all(|c| c.is_ascii_alphabetic() || c == ' ')
        {
            dlog(&format!(
                "v336 commit verify MISS pinyin-left {s:?} want={text:?} -> skip"
            ));
            return;
        }
        dlog(&format!(
            "v336 commit verify MISS left={s:?} want={text:?} -> reinsert"
        ));
        let wide: Vec<u16> = text.encode_utf16().collect();
        if caret.SetText(ec, 0, &wide).is_ok() {
            if let Some(ctx) = self_ctx() {
                move_caret_end(ec, &ctx, caret);
            }
            dlog("v336 commit reinsert ok");
        } else {
            dlog("v336 commit reinsert ERR");
        }
    }

    fn commit_text(&self, text: String, keep_assoc: bool) {
        // 【v337】上屏 = 这串拼音已经换成汉字，本地不再有「待上屏 preedit」。
        // v336 第一版忘了清，导致上屏后 30 秒内每个焦点事件/按键都在拿旧 preedit
        // 重建一次组词 —— 用户看到「继续ji xu」重复出现（日志连刷
        // `v336 resume from last preedit`，而引擎回的一直是 `preedit=""`）。
        LAST_PREEDIT_MS.store(0, Ordering::SeqCst);
        self.commit_lost.store(false, Ordering::SeqCst);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        // 自杀宽限戳：本次提交内部 EndComposition 触发的 OnCompositionTerminated
        // 不得向 daemon 发 Reset（v53 部分选词续打要保留残余拼音续用）。
        self.term_grace_ms.store(now, Ordering::SeqCst);
        // 【v271】记录"刚刚上屏过"，供 OnCompositionTerminated 判断
        // 此刻能不能直接清文档里的裸拼音（见 `last_commit_ok_ms` 的说明）
        self.last_commit_ok_ms.store(now, Ordering::SeqCst);
        // 宽限拉长，避免续打新建 composition 被当作外部杀组词 Reset
        self.last_commit_ms.store(now, Ordering::SeqCst);
    unsafe {
        let text1 = text.clone();
        // 捕获本次要结束的 composition，避免 commit2 误 End 掉续打新建的组词
        let comp_owned = { self.composition.lock().unwrap_or_else(|e| e.into_inner()).clone() };
        // v20 会话1：SetText 替换 composition 内容（composition range）
        self.request_edit_session(move |ec| {
            dlog("commit1 edit start");
            let Some(ctx) = self_ctx() else { dlog("commit1 no ctx"); return };
            let mut sel = [TF_SELECTION::default()];
            let mut fetched = 0u32;
            let sel_ok = ctx
                .GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)
                .is_ok()
                && fetched > 0;
            let mut sel_range = if sel_ok {
                (*sel[0].range).clone()
            } else {
                None
            };
            if sel_range.is_none() {
                // 【v345】QQ 这类宿主在"选词后紧接着再提交"的瞬间取不到选区。
                // 旧行为是静默 return ⇒ 这一整段汉字凭空消失，残余拼音固化成
                // 正文（用户 2026-12-03：差距[空格]tingda[3][空格] → 「差距dada大」，
                // 日志 read_left got=0 后没有任何 commit1 记录）。
                // 组词范围本来就是替换 preedit 的正主，拿它顶上。
                if let Some(c) = current_tsf().and_then(|t| {
                    t.composition.lock().unwrap_or_else(|e| e.into_inner()).clone()
                }) {
                    if let Ok(r) = c.GetRange() {
                        dlog("commit1 sel missing -> use comp range");
                        sel_range = Some(r);
                    }
                }
            }
            let Some(mut sel_range) = sel_range else {
                dlog("commit1 dropped: no sel, no live comp");
                if let Some(t) = current_tsf() {
                    t.commit_lost.store(true, Ordering::SeqCst);
                }
                return;
            };
            dlog("commit1 got target");
            let text_wide: Vec<u16> = text1.encode_utf16().collect();
            if let Some(tsf) = current_tsf() {
                let comp_opt = { tsf.composition.lock().unwrap_or_else(|e| e.into_inner()).clone() };
                dlog(&format!("commit1 comp={}", comp_opt.is_some()));
                if let Some(c) = comp_opt {
                    match c.GetRange() {
                        Ok(r) => {
                            dlog("commit1 SetText");
                            match r.SetText(ec, 0, &text_wide) { Ok(_) => dlog("commit1 SetText ok"), Err(_) => { dlog("commit1 SetText ERR - fallback sel"); let _ = sel_range.SetText(ec, 0, &text_wide); move_caret_end(ec, &ctx, &sel_range); } }
                        }
                        Err(_) => {
                            dlog("commit1 GetRange ERR - fallback sel");
                            // 【v253】与 sync_composition 的 Err 分支保持一致：这个
                            // composition 已经死了（宿主 EndComposition / 续打竞态
                            // 终止）。必须就地终止并清掉本地引用，否则它会被一直
                            // 带到下一次提交，每次 GetRange 都失败。
                            //
                            // 【v253 顺序铁律】核实**必须在 EndComposition 之前**做：
                            // EndComposition 会让手上这个 sel_range 立即失效，
                            // 之后 ShiftStart 返回 moved=0、GetText 读回 0 个字符
                            // （实测日志 `read_left: GetText got=0 n=3 moved=0`），
                            // 于是"核实不到 → 不删 → 直接插" ⇒ 正文留裸拼音
                            // 「杰lun伦」。现在改成：先读左侧核实 → 再终止组词 →
                            // 重新取一次选区 → 按核实到的长度收缩并写入。
                            let n = verified_prev_len(ec, &sel_range);
                            if let Some(tsf) = current_tsf() {
                                let now = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_millis() as u64;
                                tsf.term_grace_ms.store(now, Ordering::SeqCst);
                            }
                            let _ = c.EndComposition(ec);
                            if let Some(tsf) = current_tsf() {
                                *tsf.composition.lock().unwrap_or_else(|e| e.into_inner()) = None;
                                tsf.comp_len.store(0, Ordering::SeqCst);
                            }
                            // EndComposition 之后旧 range 不能再用，重新取选区
                            let mut sel2 = [TF_SELECTION::default()];
                            let mut fetched2 = 0u32;
                            let mut done = false;
                            if ctx
                                .GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel2, &mut fetched2)
                                .is_ok()
                                && fetched2 > 0
                            {
                                if let Some(mut r2) = (*sel2[0].range).clone() {
                                    if n > 0 && r2.Collapse(ec, TF_ANCHOR_START).is_ok() {
                                        let mut moved = 0i32;
                                        let _ = r2.ShiftStart(ec, -n, &mut moved, std::ptr::null());
                                    }
                                    let _ = r2.SetText(ec, 0, &text_wide);
                                    move_caret_end(ec, &ctx, &r2);
                                    done = true;
                                    dlog(&format!("commit1 fallback after re-sel n={n}"));
                                }
                            }
                            if !done {
                                // 连选区都取不到：退回旧 range（至少把字写进去）
                                if n > 0 && sel_range.Collapse(ec, TF_ANCHOR_START).is_ok() {
                                    let mut moved = 0i32;
                                    let _ = sel_range.ShiftStart(ec, -n, &mut moved, std::ptr::null());
                                }
                                let _ = sel_range.SetText(ec, 0, &text_wide);
                                move_caret_end(ec, &ctx, &sel_range);
                                dlog(&format!("commit1 fallback old-range n={n}"));
                            }
                        }
                    }
                } else {
                    dlog("commit1 comp=None - fallback sel");
                    // 删掉残留 preedit（如 w）再插入，避免「w湾」。
                    // 【v239】同样必须先核实：那段拼音要真的在文档左侧才删。
                    let n = verified_prev_len(ec, &sel_range);
                    if n > 0 {
                        if sel_range.Collapse(ec, TF_ANCHOR_START).is_ok() {
                            let mut moved = 0i32;
                            let _ = sel_range.ShiftStart(ec, -n, &mut moved, std::ptr::null());
                        }
                    }
                    let _ = sel_range.SetText(ec, 0, &text_wide);
                    // 【v56 续打光标】comp=None 的续打提交（v53 选词后 150ms 内
                    // sync 跳过建组词 → 下一次提交走回退路径）：commit2 没有
                    // EndComposition 就没有光标调整，光标停在插入文本前面 →
                    // 残余拼音组词插到刚上屏词前面（实测"你|知道"+吗候选乱序）。
                    // 插入后手动把光标移到文本末尾。
                    move_caret_end(ec, &ctx, &sel_range);
                }
            }
            dlog("commit1 edit done");
        });
        // v20 会话2：EndComposition（单独编辑会话，range 未被本次 SetText 触碰 → 收尾不卡）
        let comp_end = comp_owned.clone();
        let text2 = text.clone();
        self.request_edit_session(move |ec| {
            dlog("commit2 edit start");
            if let Some(tsf) = current_tsf() {
                let comp_opt = comp_end.clone();
                if let Some(c) = comp_opt {
                    dlog("commit2 EndComposition");
                    // 【v37】EndComposition 前取组词范围，结束后把光标塌缩到正文末尾
                    //（否则 Win11 记事本把光标留在组词起点，新输入全插到最前面）
                    let range = c.GetRange().ok();
                    let _ = c.EndComposition(ec);
                    dlog("commit2 EndComp done");
                    if let Some(r) = range {
                        let _ = r.Collapse(ec, TF_ANCHOR_END);
                        // 【v336】上屏核实：commit1 的 SetText 和本会话是两个并发
                        // 异步编辑会话（实测两个 DoEditSession 同毫秒进入）。宿主
                        // 先执行 EndComposition 时，commit1 拿到的是**已死**的
                        // 组词范围 —— SetText 返回 S_OK 却什么也没写进文档。
                        // 表现就是微信里「打了一串，上屏那一刻整段不见了，重打一次
                        // 才出现一次」（日志：同一句 `commit="内容多"` 提交两次）。
                        // 这里在收尾后读回左侧文本核实，没落地就补写一次。
                        Self::verify_commit_landed(ec, &r, &text2);
                        let new_sel = [TF_SELECTION {
                            range: ManuallyDrop::new(Some(r)),
                            style: TF_SELECTIONSTYLE {
                                ase: TF_AE_END,
                                fInterimChar: false.into(),
                            },
                        }];
                        if let Some(ctx2) = self_ctx() {
                            let _ = ctx2.SetSelection(ec, &new_sel);
                            dlog("commit2 caret to end");
                        }
                    }
                }
                // 【v36 根因修复】清理移入编辑会话内（EndComposition 之后、不持锁跨调用）：
                // 原 v22 在闭包外同步清 None，而 TF_ES_ASYNC 闭包此刻才执行 →
                // commit1 必读 comp=None → 走选区回退插入，组词串不被替换、
                // 被应用固化成正文 = 拼音泄漏根因。
                {
                    let mut g = tsf.composition.lock().unwrap_or_else(|e| e.into_inner());
                    // 仅当仍是本次提交的 composition 才清；续打新建的不碰
                    let same = match (&*g, &comp_end) {
                        (Some(a), Some(b)) => std::ptr::eq(
                            windows::core::Interface::as_raw(a),
                            windows::core::Interface::as_raw(b),
                        ),
                        (None, _) => true,
                        _ => false,
                    };
                    if same {
                        *g = None;
                        tsf.comp_len.store(0, Ordering::SeqCst);
                        // 【v195】若刚发生过「选字后继续组词」，**不要**清 composing。
                        // 本闭包是 TF_ES_ASYNC 异步执行的，会在 after_select 置
                        // composing=true 之后才跑；照原样清 false 会让紧随其后的
                        // `=`（翻页）/退格/方向键全部被误判为「没在组词」而放行到应用。
                        // composition 对象本身仍要清（EndComposition 已发生），
                        // 只是把 composing 这个「是否在组词」的语义留给 after_select 维护。
                        // 【v257】判据从"时间窗"改成"引擎里到底还有没有残余拼音"。
                        // TF_ES_ASYNC 会话在 Chromium 上可能迟到近 1 秒，800ms 的
                        // 时间窗靠不住（见 `rest_pending` 的说明）。
                        let rest = tsf.rest_pending.load(Ordering::SeqCst);
                        if rest || now_ms() < CONTINUING_UNTIL_MS.load(Ordering::SeqCst) {
                            dlog(if rest {
                                "commit2: keep composing=true (residual preedit pending)"
                            } else {
                                "commit2: keep composing=true (continuing after select)"
                            });
                        } else {
                            tsf.composing.store(false, Ordering::SeqCst);
                            ANY_COMPOSING.store(false, Ordering::SeqCst);
                        }
                        tsf.preedit_len.store(0, Ordering::SeqCst);
                        tsf.last_preedit.lock().unwrap_or_else(|e| e.into_inner()).clear();
                    }
                }
                dlog("commit2 state cleared");
                // v21: EndComposition 后不锁清理（回调竞争死锁）——残留由下次组词 GetRange 失败分支安全清理
            }
            dlog("commit2 edit done");
            // 【联想 v249】上屏后候选窗留在新光标处显示联想词。
            //
            // 必须放在 commit2（EndComposition + caret 归位）**之后**：位置取的是
            // 当前 caret，早一步就落在上屏前的老位置，窗会"跳"一下。
            if keep_assoc {
                if let Some(t) = current_tsf() {
                    let r = t.request(TsfRequest::GetState { sid: cur_sid() });
                    if !r.candidates.is_empty() {
                        t.update_candidate_window(&r);
                        dlog(&format!("assoc keep n={} after commit", r.candidates.len()));
                    }
                }
            }
        });
        dlog("commit_text after edits (hide cand)");
        // v22: 编辑会话已返回、锁安全——清理 composition 状态（残留会导致下次组词 SetText 失效 range 崩溃）
        //
        // 【v246】这里用 `hide_now()` 而不是 `hide()`：上屏那一刻窗口里还留着
        // **上一批候选**，走 hide() 会因"还有候选"进入无操作计时（2s）才收窗，
        // 用户看到的就是「打完字后候选迟迟不消失」（2026-11-01 报障）。
        // 上屏后本来就没有可显示内容，直接抹掉。
        // keep_assoc 时不清窗：commit2 闭包会紧接着把联想候选画出来，
        // 这里先 hide 再 show 就是一次肉眼可见的闪。
        if !keep_assoc {
            if let Some(c) = self.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                c.hide_now();
            }
        }
        // 【v36 根因修复】此处不再同步清 composition（原 v22 清理已移入 commit2 闭包）：
        // TF_ES_ASYNC 编辑会话在 request_edit_session 返回时"尚未执行"，
        // 提前清 None 会让 commit1 读到 comp=None 走选区回退 = 拼音泄漏。
    }
    }
    #[track_caller]
    /// 【v188】在当前插入点直接写入纯文本（不经 daemon、不建 composition）。
    ///
    /// 用途：Shift+字母 = 临时英文模式，直接输出英文（用户需求）。
    ///
    /// 【为何必须自己写、不能 return false 直通系统】
    /// 直通时若当前还有 composition（或刚 EndComposition），系统会把字母插到
    /// 「composition 起点」而不是「已上屏文本末尾」，导致英文出现在已上屏中文
    /// **之前**（用户截图 w我|w 即此）。自己走编辑会话写文本 + 显式把选区推到
    /// 末尾，才能保证顺序正确。
    ///
    /// 【与 commit_text 的区别】commit_text 走 daemon 上屏 + composition 收尾；
    /// 本函数只写纯 ASCII 字母，语义更简单，不需要候选/续打状态。
    fn insert_plain_text(&self, text: &str) {
    unsafe {
        dlog(&format!("insert_plain_text: {text:?}"));
        let owned = text.to_string();
        self.request_edit_session(move |ec| {
            let Some(ctx) = self_ctx() else { dlog("insert_plain no ctx"); return };
            let mut sel = [TF_SELECTION::default()];
            let mut fetched = 0u32;
            if ctx
                .GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)
                .is_err()
                || fetched == 0
            {
                dlog("insert_plain GetSelection failed");
                return;
            }
            let Some(range) = (*sel[0].range).clone() else { return };
            let wide: Vec<u16> = owned.encode_utf16().collect();
            // 写入后 range 覆盖新文本；Collapse 到末尾即插入点紧随其后
            if range.SetText(ec, 0, &wide).is_err() {
                dlog("insert_plain SetText failed");
                return;
            }
            dlog("insert_plain SetText ok");
            move_caret_end(ec, &ctx, &range);
        });
    }
    }

    /// 【v349】退格回溯：把上一次上屏的字从正文撤掉，并在原位置重新起一段组词。
    ///
    /// 为什么删除与重建必须放在**同一个编辑会话**里：
    /// 拆成两次 `request_edit_session`（先删、再 `sync_composition`）时，宿主对
    /// 两次会话的执行顺序不作保证 —— CEF/微信会把异步队列打乱，实测后果是
    /// 「刚写进去的拼音又被下一次删除抹掉」，正文留下半截。这里一次性完成，
    /// 顺序由 TSF 自身保证。
    ///
    /// 删除必须**核实长度**：`ShiftStart` 移动的字符数不等于要删的数量就整体放弃，
    /// 绝不在错位置上写拼音（与 v253 的"核实后收缩"同一口径）。
    #[allow(dead_code)]
    fn undo_commit_to_preedit(&self, del_units: i32, preedit: &str) {
        let owned = preedit.to_string();
        self.request_edit_session(move |ec| {
            unsafe {
                let Some(ctx) = self_ctx() else {
                    dlog("v349 undo no ctx");
                    return;
                };
                // 【v350】先把可能还挂在文档里的残余组词清掉。
                // 部分选词后宿主有时仍留着 composition（用户截图里正文出现
                // `真不cu`），不清就会「把拼音也算进要删的字数」，删错位置。
                // 顺序必须是先把那段文本置空、再 EndComposition ——
                // 直接 End 会把裸拼音固化进正文。
                //
                // 必须在取 selection 之前做：composition 一结束，之前取的 range
                // 可能已经被宿主调整过，拿旧 range 去 ShiftStart 会删错位置。
                if let Some(tsf) = current_tsf() {
                    let comp = tsf
                        .composition
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    if let Some(c) = comp {
                        if let Ok(cr) = c.GetRange() {
                            let empty: Vec<u16> = Vec::new();
                            let _ = cr.SetText(ec, 0, &empty);
                        }
                        let _ = c.EndComposition(ec);
                        *tsf.composition.lock().unwrap_or_else(|e| e.into_inner()) = None;
                        dlog("v350 undo: cleared residual composition");
                    }
                }
                let mut sel = [TF_SELECTION::default()];
                let mut fetched = 0u32;
                if ctx
                    .GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)
                    .is_err()
                    || fetched == 0
                {
                    dlog("v349 undo GetSelection failed");
                    return;
                }
                let Some(range) = (*sel[0].range).clone() else { return };
                if del_units > 0 {
                    let mut moved = 0i32;
                    let hr = range.ShiftStart(ec, -del_units, &mut moved, std::ptr::null());
                    // 【v352 关键】`ShiftStart` 传负数时 `moved` 也返回**负数**
                    //（实测日志 `n=3 moved=-3`）。v349/v350 拿 `moved != del_units`
                    // 比较（-3 != 3）⇒ 永远判定失败 ⇒ 每一次回溯都在这里 abort，
                    // 但上面已经把引擎设成了整串拼音、退格也被吞掉，于是正文没删、
                    // 候选却弹出来（用户看到的「dao 不见了/候选冒出来」）。
                    // 必须比绝对值。
                    if hr.is_err() || moved.abs() != del_units {
                        dlog(&format!(
                            "v352 undo ShiftStart n={del_units} moved={moved} err={hr:?} -> abort"
                        ));
                        // 【v352】删不掉时（实测微信/部分 CEF 框 `moved=0`，光标根本
                        // 不动）必须把引擎与本地状态一起复原：`try_undo_commit` 已经
                        // 把引擎设成整串拼音、还吞掉了这个退格键 —— 不复原就是
                        // 「正文没删、候选却弹出来、拼音无处显示」的漂移态。
                        if let Some(tsf) = current_tsf() {
                            let _ = tsf.request(TsfRequest::Reset { sid: cur_sid() });
                            tsf.last_preedit
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .clear();
                            tsf.composing.store(false, Ordering::SeqCst);
                            tsf.force_hide_cand();
                        }
                        return;
                    }
                    let empty: Vec<u16> = Vec::new();
                    if range.SetText(ec, 0, &empty).is_err() {
                        dlog("v349 undo delete SetText ERR -> abort");
                        return;
                    }
                    dlog(&format!("v349 undo deleted {del_units} units"));
                }
                // 删完 range 覆盖那段（现在是空），Collapse 到起点即为插入点
                let _ = range.Collapse(ec, TF_ANCHOR_START);
                let text: Vec<u16> = owned.encode_utf16().collect();
                let Ok(comp_ctx) = ctx.cast::<ITfContextComposition>() else {
                    dlog("v349 undo no ITfContextComposition");
                    return;
                };
                let sink: Option<ITfCompositionSink> =
                    current_tsf().map(|t| t.this_sink::<ITfCompositionSink>());
                match comp_ctx.StartComposition(ec, &range, sink.as_ref()) {
                    Ok(c) => {
                        let r = c.GetRange().ok();
                        if let Some(tsf) = current_tsf() {
                            *tsf.composition.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some(c);
                            tsf.composing.store(true, Ordering::SeqCst);
                            ANY_COMPOSING.store(true, Ordering::SeqCst);
                            *tsf.last_preedit.lock().unwrap_or_else(|e| e.into_inner()) =
                                owned.clone();
                            tsf.preedit_len.store(owned.chars().count() as i32, Ordering::SeqCst);
                            LAST_PREEDIT_MS.store(now_ms(), Ordering::SeqCst);
                        }
                        match r {
                            Some(r) => match r.SetText(ec, 0, &text) {
                                Ok(_) => {
                                    // 【v350】写完必须把光标挪到 preedit 末尾。
                                    // 不挪的话下一次按键/候选窗定位会按组词起点算，
                                    // 再打的字母会插到拼音前面（用户看到 `niha` 变成
                                    // `oniha` 这类乱序）。
                                    move_caret_end(ec, &ctx, &r);
                                    dlog(&format!("v350 undo rebuild preedit={owned:?}"));
                                }
                                Err(e) => dlog(&format!("v350 undo rebuild SetText ERR {e:?}")),
                            },
                            None => dlog("v350 undo comp GetRange failed"),
                        }
                    }
                    Err(e) => dlog(&format!("v349 undo StartComposition ERR: {e}")),
                }
            }
        });
    }

    /// 【v350】按退格时尝试「撤回上一次上屏」（整次输入退回候选区重选）。
    ///
    /// 触发条件（全部满足才动手，任何一条不满足就交回原来的退格逻辑）：
    /// ① 有「上一次上屏」的快照，且在 20 秒内、还是同一个窗口；
    /// ② 引擎认得快照里的整串拼音（`SetPreedit` 返回非空 preedit）——不认就一个字都不动。
    /// 不再要求「当前没有残余拼音 / 没有候选窗」：部分选词后正是要整串退回的那一刻。
    ///
    /// 【v350】不再要求「当前没有残余拼音」。
    ///
    /// v349 加了这条限制，结果用户实测（打 zhenbucuo，前两个字已上屏、还剩 `cu`）
    /// 按退格只是把 `cu` 删成 `c`，永远回不到 `zhenbucuo` 的候选 —— 因为这轮
    /// 退格被「删拼音」抢走了。用户要的是**整次输入退回去重选**，所以只要
    /// 有这颗「上一次上屏」的快照，就优先回溯，哪怕还有残余拼音。
    ///
    /// 残余拼音不用手动清：`SetPreedit` 会把引擎缓冲整体替换成整串，DLL 侧下面
    /// 的 `undo_commit_to_preedit` 直接重建组词，旧的残余组词会被新组词覆盖。
    /// 【v393】已停用：退格不再调用 `try_undo_commit`，保留代码备查。
    #[allow(dead_code)]
    fn try_undo_commit(&self) -> bool {
        // 【v372】功能开关，默认开（v373 起判据修好了）。
        // 用户 2026-12-06 报「前边的字已经上屏输出，退格仍然回溯已经输出完毕的结果」——
        // 根因是快照里塞的是引擎上一轮遗留的整串，见 v373 的 `still_has_residual`。
        // 想彻底不要这个行为，设置页「输入行为」里关掉即可。
        if reg_dword("BackspaceUndoCommit", 1) == 0 {
            return false;
        }
        let snap = {
            let g = LAST_COMMIT_SNAP.lock().unwrap_or_else(|e| e.into_inner());
            match g.as_ref() {
                Some(s) if !s.text.is_empty() && !s.preedit.is_empty() => s.clone(),
                _ => return false,
            }
        };
        if now_ms().saturating_sub(snap.ts) > 20_000 {
            *LAST_COMMIT_SNAP.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return false;
        }
        let fg = fg_hwnd_key();
        if snap.hwnd != 0 && fg != 0 && snap.hwnd != fg {
            dlog(&format!(
                "v350 undo skipped: window changed 0x{:x} -> 0x{fg:x}",
                snap.hwnd
            ));
            return false;
        }
        // 【v351】只有「还有拼音没上屏」才回溯。
        //
        // 用户 2026-12-04 明确边界：「全部拼音打完了、都上屏了，这时候按退格
        // 不需要出现候选，直接删输出内容就行。我说的功能是**还有拼音没上屏**时，
        // 想修改前几个选择」。整串上屏后弹候选反而是干扰。
        //
        // 判据必须问引擎：DLL 的 `last_preedit` 在 v347 之后不再随残余拼音更新，
        // 单看本地状态分不清「还有残余」和「整串已上屏」。GetState 一次往返 ~1ms，
        // 退格不是高频键，代价可接受。
        let st = self.request(TsfRequest::GetState { sid: cur_sid() });
        if st.preedit.is_empty() && !st.composing {
            dlog("v351 undo skipped: whole run already committed (no residual)");
            return false;
        }
        // 【v390】还有残余拼音在组词里（例：打 biruwo 选「比如」后剩 `wo`）：
        // 退格应当删残余拼音的最后一个字母（`wo`→`w`），**绝不能**把已经上屏的
        // 「比如」撤回、把整串 `biruwo` 重新拽回候选区（用户 2026-12-24 明确否定）。
        //
        // 【v392】不能只看 `st.preedit` 是否非空：选词留下残余时，引擎 `pinyin`
        // 非空（`composing=true`）但 `preedit_cache` 可能还是空的（实测打 shuruf
        // 选「输入」剩 f，GetState 返回 composing=true / preedit=""）。旧判据漏掉
        // 这种态，直接走整串回溯，把「输入」删掉后把 `shuruf` 重新塞回正文
        // （用户报障：打「输入」后退格变成 `shuru`）。只要 composing 为真或
        // preedit 非空，都算残余，交常规退格路径删最后一个字母。
        // 本地 preedit/组词状态可能被宿主清过，这里只补齐、不覆盖已有显示。
        if st.composing || !st.preedit.is_empty() {
            let local_has_preedit = !self
                .last_preedit
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty();
            if !st.preedit.is_empty() {
                if !local_has_preedit {
                    *self.last_preedit.lock().unwrap_or_else(|e| e.into_inner()) =
                        st.preedit.clone();
                    self.preedit_len
                        .store(st.preedit.chars().count() as i32, Ordering::SeqCst);
                    LAST_PREEDIT_MS.store(now_ms(), Ordering::SeqCst);
                }
            }
            self.composing.store(true, Ordering::SeqCst);
            ANY_COMPOSING.store(true, Ordering::SeqCst);
            dlog(&format!(
                "v392 undo skipped: residual composing={} preedit={:?} -> delete last letter",
                st.composing, st.preedit
            ));
            return false;
        }
        let resp = self.request(TsfRequest::SetPreedit {
            sid: cur_sid(),
            pinyin: snap.preedit.clone(),
        });
        if resp.preedit.is_empty() {
            dlog(&format!(
                "v350 undo skipped: engine refused pinyin={:?}",
                snap.preedit
            ));
            return false;
        }
        // 快照只用来回退一次：连续退格要继续往前退，就得有更多快照，
        // 否则会一路删掉用户根本不想动的正文。
        *LAST_COMMIT_SNAP.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let del = snap.text.encode_utf16().count() as i32;
        dlog(&format!(
            "v350 undo commit: text={:?} preedit={:?} del={del}",
            snap.text, snap.preedit
        ));
        self.undo_commit_to_preedit(del, &resp.preedit);
        self.update_candidate_window(&resp);
        true
    }

    /// 【v333】焦点被弹窗抢走前，先把组词现场存好，并清掉**本地**状态。
    ///
    /// 与 `abandon_for_new_doc` / `clear_composition` 的区别：
    /// * 不清引擎缓冲（`need_daemon_reset` 明确置 false）—— 那份拼音还要接着用；
    /// * 不往任何文档写删改（焦点已经不在原文档上了，写了就是写错地方）；
    /// * 只把 preedit/候选/文档 id 存进 `resume`，等焦点回来再原地重建。
    ///
    /// 返回是否真的存下了现场。
    fn park_for_switch(&self, doc_id: u64) -> bool {
        // 【v333 修】组词一定发生在**当前窗口**里，用 `CURRENT_WIN` 记录，
        // 而不是拿焦点事件里那个"新窗口"的 id。
        let hwnd = {
            let c = CURRENT_WIN.load(Ordering::SeqCst);
            if c != 0 { c } else { fg_hwnd_key() }
        };
        if !self.composing.load(Ordering::SeqCst) {
            return false;
        }
        let preedit = self.last_preedit.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let resp = self.last_resp.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if preedit.is_empty() || resp.is_none() {
            return false;
        }
        dlog(&format!(
            "v333 park composition win=0x{hwnd:x} doc=0x{doc_id:x} preedit={preedit} cand={}",
            resp.as_ref().map(|r| r.candidates.len()).unwrap_or(0)
        ));
        *self.resume.lock().unwrap_or_else(|e| e.into_inner()) = Some(ResumeSnap {
            hwnd,
            doc_id,
            preedit,
            resp: resp.unwrap(),
            at_ms: now_ms(),
        });
        // 本地状态清干净，但不碰文档、不碰引擎缓冲
        self.composing.store(false, Ordering::SeqCst);
        ANY_COMPOSING.store(false, Ordering::SeqCst);
        self.rest_pending.store(false, Ordering::SeqCst);
        self.phrase.store(false, Ordering::SeqCst);
        *self.composition.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.preedit_len.store(0, Ordering::SeqCst);
        self.last_preedit.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.comp_len.store(0, Ordering::SeqCst);
        *self.caret_pos.lock().unwrap_or_else(|e| e.into_inner()) = (0, 0);
        if let Some(c) = self.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            c.hide_now();
        }
        true
    }

    /// 【v387】恢复现场前，把「文档里已经打出去的那截拼音」读回来并入现场。
    ///
    /// 用户报障（2026-12-18）：打 chong 打到 cho 被弹窗打断，宿主把组词固化成
    /// 正文 `cho`；回来以后输入法只按引擎缓冲恢复，可引擎那边可能已经被别的
    /// 路径复位成半截（`ng`）。两边一拼，继续打字就把**已经打出去的部分**又
    /// 打了一遍。
    ///
    /// 做法：只读地看光标左侧的尾部 ASCII 字母串 `tail`，满足下面全部条件才让
    /// 引擎「接管整串」（`SetPreedit{tail}`）：
    ///   · `tail` 与要恢复的拼音 `want` 有 ≥2 字符公共前缀，或一方是另一方的前缀；
    ///   · `tail` **比 want 长**（短的情况 `verified_prev_len` / `loose_left_pinyin_len`
    ///     会在重建组词时删掉重写，不会重复）；
    ///   · 长度差不超过 8（再多就不像同一串拼音了）。
    ///
    /// 不满足就什么都不做：正文里紧贴光标的英文单词（hello / workbuddy）与拼音
    /// 没有公共前缀，绝不会被吞。
    fn reclaim_doc_pinyin(&self, want: &str) -> bool {
        if want.is_empty() {
            return false;
        }
        *RESUME_DOC_TAIL.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let cap = (want.chars().count() + 8).min(32);
        self.request_edit_session(move |ec| unsafe {
            let Some(ctx) = self_ctx() else { return };
            let mut sel = [TF_SELECTION::default()];
            let mut fetched = 0u32;
            if ctx
                .GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)
                .is_err()
                || fetched == 0
            {
                return;
            }
            let Some(sel_range) = (*sel[0].range).clone() else { return };
            let Some(s) = read_left_text(ec, &sel_range, cap) else { return };
            // 只取紧贴光标的尾部连续 ASCII 字母
            let rev: String = s.chars().rev().take_while(|c| c.is_ascii_alphabetic()).collect();
            let tail: String = rev.chars().rev().collect();
            if !tail.is_empty() {
                *RESUME_DOC_TAIL.lock().unwrap_or_else(|e| e.into_inner()) = Some(tail);
            }
        });
        let tail = match RESUME_DOC_TAIL
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            Some(t) => t,
            None => return false,
        };
        let common = |a: &str, b: &str| {
            a.chars()
                .zip(b.chars())
                .take_while(|(x, y)| x == y)
                .count()
        };
        let related =
            common(&tail, want) >= 2 || tail.starts_with(want) || want.starts_with(&tail);
        if !related {
            dlog(&format!(
                "v387 reclaim skip: doc_tail={tail:?} want={want:?} (不相关)"
            ));
            return false;
        }
        let (tl, wl) = (tail.chars().count(), want.chars().count());
        if tl <= wl {
            dlog(&format!(
                "v387 reclaim: doc_tail={tail:?} want={want:?} (文档不比引擎长，交给核实删除)"
            ));
            return false;
        }
        if tl - wl > 8 {
            dlog(&format!(
                "v387 reclaim skip: doc_tail={tail:?} want={want:?} (长度差 {} 太大)",
                tl - wl
            ));
            return false;
        }
        let r = self.request(TsfRequest::SetPreedit {
            sid: cur_sid(),
            pinyin: tail.clone(),
        });
        if r.preedit.is_empty() {
            dlog(&format!(
                "v387 reclaim: engine refused doc_tail={tail:?}"
            ));
            return false;
        }
        dlog(&format!(
            "v387 reclaim ok: doc_tail={tail:?} want={want:?} -> engine_preedit={:?}",
            r.preedit
        ));
        *self
            .last_preedit
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = r.preedit.clone();
        self.preedit_len
            .store(r.preedit.chars().count() as i32, Ordering::SeqCst);
        LAST_PREEDIT_MS.store(now_ms(), Ordering::SeqCst);
        *self.last_resp.lock().unwrap_or_else(|e| e.into_inner()) = Some(r.clone());
        self.update_candidate_window(&r);
        true
    }

    /// 【v333】焦点回到**原来那个窗口**：把存下的现场原地重建（拼音 + 候选都回来）。
    ///
    /// 只认窗口、不认文档：Chromium/Electron 每次重新聚焦往往换一个 DocumentMgr，
    /// 拿文档 id 比会永远对不上（实测就是"切回来只剩拼音、候选没了" —— 现场存了
    /// 但一次都没恢复）。
    ///
    /// 重建走 `sync_composition`，它自己会先用 `last_preedit` 核实左侧是否已有
    /// 一段同样的拼音（宿主把组词固化成正文的情况），核实通过就先删掉再写，
    /// 所以能把"已经掉进正文的那串拼音"重新变回组词。
    fn try_resume(&self, hwnd: isize) {
        if hwnd == 0 || self.composing.load(Ordering::SeqCst) {
            return;
        }
        let snap = {
            let mut g = self.resume.lock().unwrap_or_else(|e| e.into_inner());
            match g.as_ref() {
                Some(s) if s.hwnd == hwnd => g.take(),
                _ => None,
            }
        };
        let Some(snap) = snap else { return };
        let age = now_ms().saturating_sub(snap.at_ms);
        if age > RESUME_TTL_MS {
            dlog(&format!("v333 resume expired ({age}ms)"));
            return;
        }
        dlog(&format!(
            "v333 resume composition win=0x{hwnd:x} doc=0x{:x} age={age}ms preedit={} cand={}",
            snap.doc_id,
            snap.preedit,
            snap.resp.candidates.len()
        ));
        // 引擎里那份拼音从来没被 Reset 过，按原样接着用；这里明确清掉等待中的
        // Reset 标志，否则下一次按键会把刚恢复的拼音清空。
        self.need_daemon_reset.store(false, Ordering::SeqCst);
        self.composing.store(true, Ordering::SeqCst);
        ANY_COMPOSING.store(true, Ordering::SeqCst);
        *self.last_preedit.lock().unwrap_or_else(|e| e.into_inner()) = snap.preedit.clone();
        LAST_RESUME_MS.store(now_ms(), Ordering::SeqCst);
        // 【v387】先看文档里「已经打出去的那截拼音」：宿主把组词固化成正文后，
        // 引擎缓冲可能只留了后半截。文档里更长就把整串交还引擎，别忽略它。
        let adopted = self.reclaim_doc_pinyin(&snap.preedit);
        // 【v339】宿主刚刚杀过组词（<=2.5s）：那串拼音已经在**正文**里了，
        // 立刻再 StartComposition 会立刻被宿主再杀一次 —— 日志实录
        // `resume composition age=4ms` 后 14ms 就 `OnCompositionTerminated comp=""`，
        // 然后状态被清空，拼音彻底卡死在正文（用户：「后两个也上不去」）。
        // 这时只恢复**本地**组词状态（composing + last_preedit + 候选窗），
        // 不建 composition：空格/数字照常选，提交时 commit1 走 comp=None 回退，
        // 用 verified_prev_len 核实后把那截拼音替换成汉字。
        let just_killed = now_ms().saturating_sub(self.term_killed_ms.load(Ordering::SeqCst)) < 2500;
        // 【v387】reclaim 可能把文档里更长的整串交给引擎了：重建时用最新响应，
        // 否则还是拿旧的短串去盖，等于白读。
        let cur = if adopted {
            self.last_resp
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .unwrap_or_else(|| snap.resp.clone())
        } else {
            snap.resp.clone()
        };
        self.preedit_len.store(
            if just_killed { 0 } else { cur.preedit.chars().count() as i32 },
            Ordering::SeqCst,
        );
        if just_killed {
            dlog("v339 resume: host just killed composition -> restore local state only (no StartComposition)");
            self.update_candidate_window(&cur);
        } else {
            self.sync_composition(&cur);
        }
    }

    /// 【v336】没有 park 现场时的兜底恢复：向引擎问一次真实状态再重建组词。
    ///
    /// ⚠️ v336 第一版只看本地 `last_resp`，栽了个大跟头：那份 resp 在上屏后没人清，
    /// 于是「刚提交完」的 30 秒里每次焦点事件/每个键都拿旧 preedit 重建一次，
    /// 用户看到的是 `继续ji xu`、候选又冒出来（日志刷屏 `v336 resume from last preedit`，
    /// 而引擎回的其实是 `preedit=""`）。所以真源必须是**引擎**，本地只当闸门。
    ///
    /// 触发条件（全部满足，宁可不恢复也不乱恢复）：
    /// * 现在没在组词；
    /// * 目标窗口就是这套输入的窗口（`CURRENT_WIN`），换了窗口一律不动；
    /// * 30 秒内本地认为文档里还有一串 preedit（`LAST_PREEDIT_MS`，上屏/清理时必清零）。
    /// 命中后 `GetState`：引擎手上真有拼音才重建，没有就把闸门关掉。
    fn resume_from_hint(&self, hwnd: isize) {
        if hwnd == 0 || self.composing.load(Ordering::SeqCst) {
            return;
        }
        let cur = CURRENT_WIN.load(Ordering::SeqCst);
        if cur != 0 && cur != hwnd {
            return;
        }
        // 有 park 现场时以现场为准（try_resume 已经在前面跑过）
        if self.resume.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            return;
        }
        let ts = LAST_PREEDIT_MS.load(Ordering::SeqCst);
        if ts == 0 || now_ms().saturating_sub(ts) > RESUME_HINT_TTL_MS {
            return;
        }
        // 一次性闸门：不管引擎怎么答，这次问过就关，绝不连着恢复第二次
        LAST_PREEDIT_MS.store(0, Ordering::SeqCst);
        let st = self.request(TsfRequest::GetState { sid: cur_sid() });
        if st.preedit.is_empty() {
            dlog("v336 resume hint: engine has no preedit -> drop");
            return;
        }
        dlog(&format!(
            "v336 resume from engine win=0x{hwnd:x} preedit={:?} cand={}",
            st.preedit,
            st.candidates.len()
        ));
        self.need_daemon_reset.store(false, Ordering::SeqCst);
        self.composing.store(true, Ordering::SeqCst);
        ANY_COMPOSING.store(true, Ordering::SeqCst);
        self.preedit_len
            .store(st.preedit.chars().count() as i32, Ordering::SeqCst);
        *self.last_preedit.lock().unwrap_or_else(|e| e.into_inner()) = st.preedit.clone();
        LAST_RESUME_MS.store(now_ms(), Ordering::SeqCst);
        // 【v387】同上：文档里可能还躺着比引擎更长的拼音，先并进现场再重建
        let adopted = self.reclaim_doc_pinyin(&st.preedit);
        let cur = if adopted {
            self.last_resp
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .unwrap_or_else(|| st.clone())
        } else {
            st.clone()
        };
        self.sync_composition(&cur);
    }

    /// 【A2】敏感输入框守卫：密码/私有/PIN 框里完全直通系统，不组词、不弹候选、
    /// 不送引擎（因此不统计、不学习、不进纠错采样）。
    ///
    /// 返回 true 时调用方必须 `return false` 把按键交给宿主；若当时还残留组词/
    /// 候选窗（例如同一文档里从普通输入框切进密码框），先把残留清掉再放行。
    fn guard_sensitive_context(&self, ctx: &ITfContext) -> bool {
        // 设置总开关（注册表 SensitiveInputProtect，默认开启）
        if !crate::config::setting_on("SensitiveInputProtect") {
            if SENSITIVE_CTX_ACTIVE.swap(false, Ordering::SeqCst) {
                dlog("sensitive ctx protection disabled by setting");
            }
            return false;
        }
        if !context_is_sensitive(ctx) {
            if SENSITIVE_CTX_ACTIVE.swap(false, Ordering::SeqCst) {
                dlog("sensitive ctx left -> normal input restored");
            }
            return false;
        }
        if !SENSITIVE_CTX_ACTIVE.swap(true, Ordering::SeqCst) {
            dlog("sensitive input context detected -> ASCII passthrough, no candidate/learning");
        }
        let composing = self.composing.load(Ordering::SeqCst);
        let cand_visible = self.cand_window_visible();
        if composing || cand_visible {
            self.force_hide_cand();
            if composing {
                self.clear_composition();
                self.need_daemon_reset.store(true, Ordering::SeqCst);
            }
            let _ = self.request(TsfRequest::Reset { sid: cur_sid() });
        }
        true
    }

    fn clear_composition(&self) {
    unsafe {
        // 【v337】明确清组词 ⇒ 本地那串 preedit 作废，别再被无现场恢复捞回来
        LAST_PREEDIT_MS.store(0, Ordering::SeqCst);
        dlog(&format!("clear_composition from {}", std::panic::Location::caller()));
        let comp = { self.composition.lock().unwrap_or_else(|e| e.into_inner()).clone() };
        if let Some(c) = comp {
            self.request_edit_session(move |ec| {
                // 先尽量删光组词文字，再 End；否则 End 会把 wwwwkw… 固化成正文
                if let Ok(r) = c.GetRange() {
                    let empty: Vec<u16> = Vec::new();
                    if r.SetText(ec, 0, &empty).is_err() {
                        let mut moved = 0i32;
                        let _ = r.Collapse(ec, TF_ANCHOR_START);
                        let _ = r.ShiftStart(ec, -256, &mut moved, std::ptr::null());
                        let _ = r.ShiftEnd(ec, 0, &mut moved, std::ptr::null());
                        let _ = r.SetText(ec, 0, &empty);
                    }
                }
                let _ = c.EndComposition(ec);
                // 【v187 光标回正】EndComposition 后把选区塌缩到**插入文本末尾**。
                //
                // 【bug 现象】CapsLock 大写态下输入英文后，光标跑到了刚插入的英文
                // **前面**，再打中文就插到英文之前，顺序全乱。
                //
                // 【根因】composition 区间上屏成正文后，TSF 的插入点停在 composition
                // 的**起点**（= 英文之前）；而上面又用 SetText 清过 range，插入点
                // 进一步退化。必须显式 Collapse(TF_ANCHOR_END) + SetSelection 把
                // 插入点推到所有已插入文本之后。
                //
                // 【为何以前没暴露】正常组词提交走 commit2 路径，末端已有等价的
                // caret 收尾（move_caret_end）；唯独 clear_composition 这条
                // 「放弃组词、放行按键给系统」的路径没有收尾 —— 英文直通后才暴露。
                if let Some(ctx) = self_ctx() {
                    if let Ok(r) = c.GetRange() {
                        move_caret_end(ec, &ctx, &r);
                    }
                }
            });
        }
        self.composing.store(false, Ordering::SeqCst);
        ANY_COMPOSING.store(false, Ordering::SeqCst);
        // 【v257】放弃组词 = 没有残余拼音可续
        self.rest_pending.store(false, Ordering::SeqCst);
        // 组词结束 = 常用语触发态也一定结束了（防止 daemon 响应丢失时标志粘住，
        // 粘住的后果是数字键永远不本地选候选）
        self.phrase.store(false, Ordering::SeqCst);
        *self.composition.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.preedit_len.store(0, Ordering::SeqCst);
        self.last_preedit.lock().unwrap_or_else(|e| e.into_inner()).clear();
        *self.caret_pos.lock().unwrap_or_else(|e| e.into_inner()) = (0, 0);
        if let Some(c) = self.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            // 【v289 用户报障】「删掉了当前输入的 ni，候选 UI 还残留」。
            //
            // 根因在 `CandidateWindow::hide()` 的 v251 策略：它在
            // `state.composing == true` 时**主动保留窗口**（为了兼容微信/Electron
            // 每敲一段就 EndComposition 的宿主）。而这里"退格删空拼音"走的正是
            // `clear_composition()` —— 窗口状态还停在上一键（preedit="n"、
            // composing=true），于是 hide() 判定"组词中，不收"，一屏 "n" 的候选
            // （你/呢/能/那/年…）就僵在那里，正文里却已经没有拼音了。
            //
            // clear_composition 的语义就是"放弃组词、没有残余拼音"，此时的隐藏
            // 必须是**硬隐藏**（hide_now），不能走那条保留策略。
            {
                let mut st = c.state.lock().unwrap_or_else(|e| e.into_inner());
                st.composing = false;
                st.candidates.clear();
                st.visible = false;
            }
            c.hide_now();
        }
    }
    }

    /// 换窗口/换文档：丢弃组词，**禁止**往新文档 SetText/EndComposition。
    /// 旧文档可能残留 preedit，但绝不能把上个窗口没上屏的项写进新窗口。
    /// daemon 侧拼音缓冲用 need_daemon_reset 延后到下一次按键再清（回调内不做 TCP）。
    fn abandon_for_new_doc(&self) {
        // 【v263】宿主强杀组词后紧接着会发 doc changed —— 那是连锁反应，
        // 不是用户真的换了窗口。此时清状态等于把刚保住的拼音/候选全扔掉
        // （实测 H 用例：停手 2.5 秒后按 `=`、空格全无反应，拼音留正文）。
        {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let killed = self.term_killed_ms.load(Ordering::SeqCst);
            if killed > 0 && now.saturating_sub(killed) < 1500 {
                dlog("abandon_for_new_doc: 刚被宿主杀组词 -> 保留状态（连锁焦点事件）");
                return;
            }
        }
        // 【v355】刚上屏 1.5s 内且当前没在组词 = 「上屏后的联想态」。
        //
        // 豆包（Chromium）一次输入里能发上千次 `OnSetFocus doc changed`（单日
        // 1168 次，pid=6308）。上屏那一刻 we 刚把候选换成联想词、把撤回快照
        // （`LAST_COMMIT_SNAP`，v349~v354 的退格回溯靠它）挂好；这时候来一发
        // 伪换文档，旧代码会 hide 候选 + 置 `need_daemon_reset`，用户看到的
        // 就是「刚上屏候选闪一下没了」「按退格想改上一个字却弹不出候选」。
        // 联想态本身不往文档写任何东西，保留它没有脏文档风险；真换窗口由
        // v343 的前台归属兜底（`hide_cand_if_foreground_left`）负责收窗。
        if !self.composing.load(Ordering::SeqCst) {
            let last_commit = self.last_commit_ms.load(Ordering::SeqCst);
            if last_commit > 0
                && now_ms().saturating_sub(last_commit) < 1500
                && LAST_COMMIT_SNAP
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_some()
            {
                dlog("abandon_for_new_doc: 刚上屏(联想态+撤回快照) -> keep state");
                return;
            }
        }
        // 【候选窗误消失修复】若此刻仍在组词中，判定为**伪换文档**：
        // 浏览器 / Electron / QQ 这类宿主在输入元素重绘、焦点在子框架间移动时，
        // 会换 DocumentMgr 对象但**用户并没有换窗口**。
        // 旧行为一律 abandon → 把候选窗 hide() 掉、并丢掉本地 composing，
        // 于是用户"字还没选完候选就消失了"，必须再按一次键（触发 need_daemon_reset
        // → Reset → 重新拉候选）窗口才回来 —— 与用户描述完全一致。
        //
        // 因此：组词中不做丢弃，只标记待 Reset（保留候选窗与本地组词状态）。
        // 安全性：仍然**不往新文档写任何东西**（不 SetText / 不 EndComposition），
        // 只是把 Local composition 留着，语义与"根本没发生换文档"一致。
        if self.composing.load(Ordering::SeqCst) {
            // 【v387】刚恢复现场 2 秒内别再置复位标志。
            //
            // 这条分支原意是「伪换文档，下次按键先 Reset 引擎缓冲再处理新输入」。
            // 但打断恢复（park → abandon → resume）会在同一毫秒连锁走一遍，
            // `need_daemon_reset` 一旦被置起，用户接着打字时那串**刚恢复的拼音**
            // 就被 Reset 清掉了：继续输入只从新键开始组词，文档里已经打出去的
            // 那几个字母被晾在原地 ⇒ 用户看到「重复了一部分」。
            let resumed_ms = LAST_RESUME_MS.load(Ordering::SeqCst);
            if resumed_ms > 0 && now_ms().saturating_sub(resumed_ms) < 2000 {
                dlog("abandon_for_new_doc: 刚恢复现场(<=2s) -> 不清引擎缓冲、不置 reset");
                return;
            }
            dlog("abandon_for_new_doc: 组词中(伪换文档) -> 保留候选窗，仅标记待 Reset");
            self.need_daemon_reset.store(true, Ordering::SeqCst);
            return;
        }
        dlog("abandon_for_new_doc (no write to new ctx)");
        self.composing.store(false, Ordering::SeqCst);
        ANY_COMPOSING.store(false, Ordering::SeqCst);
        // 【v274】真换文档 ⇒ 自愈回退目标必须作废，否则会把字写进上一个文档
        *self.good_ctx.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.inflight_ctx.lock().unwrap_or_else(|e| e.into_inner()) = None;
        // 【v257】换文档 = 残余拼音作废
        self.rest_pending.store(false, Ordering::SeqCst);
        *self.composition.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.preedit_len.store(0, Ordering::SeqCst);
        self.last_preedit.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.comp_len.store(0, Ordering::SeqCst);
        // 【v337】换文档 ⇒ 本地那串 preedit 不再作数，关掉无现场恢复的闸门
        LAST_PREEDIT_MS.store(0, Ordering::SeqCst);
        *self.caret_pos.lock().unwrap_or_else(|e| e.into_inner()) = (0, 0);
        if let Some(c) = self.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            c.hide();
        }
        // 共享会话里的残余拼音/候选：下一次按键先 Reset 再处理新输入
        self.need_daemon_reset.store(true, Ordering::SeqCst);
    }

    /// 閿洏涓诲叆鍙ｏ細鍙?daemon 鈫?娓叉煋
    /// 选词后：整词 Reset；部分选词续打则保留剩余拼音
    fn after_select(&self, resp: TsfResponse) {
        // 【v363】这一下选词被引擎判为 stale（我们按的是上一屏的序号）：
        // 一个字都不许写，也不改任何本地状态，只拉一次最新状态把候选窗对齐。
        // 宁可这一下"没反应"，也不能按 3 却上屏了别的位置上的词。
        if resp.stale {
            dlog(&format!(
                "v363 select stale: gen={} -> refresh only, nothing committed",
                resp.cand_gen
            ));
            let r = self.request(TsfRequest::GetState { sid: cur_sid() });
            self.update_candidate_window(&r);
            return;
        }
        // 【v222】选词后 daemon 会清掉常用语触发态，本地镜像必须同时更新
        // （下面的 GetState 可能覆盖 resp，所以先取值）
        self.phrase.store(resp.phrase, Ordering::SeqCst);
        // 联想态判据：候选非空但**没有组词**（preedit 空、composing=false）——
        // 这就是「刚上屏完，引擎已经把联想词准备好了」。
        // 【v257】只要**还有候选要显示**就保留窗口，不再要求 `preedit` 为空。
        //
        // 旧判据 `preedit.is_empty()` 让「部分选词续打」在上屏那一刻就 `hide_now`：
        // 残余拼音的候选跟着窗口一起消失 ⇒ 紧接着的数字键/空格无处可选
        //（实测 Edge：打 nihao → 选「你」→ 窗口关掉 → 再按 1 毫无反应；
        //  展开网格那条路更糟，空格被当成符号 `sym pass` 直接放行）。
        // 保留窗口后 commit2 末尾会按新光标位置把残余候选画出来。
        let keep_assoc = !resp.candidates.is_empty();
        // 【v257】残余拼音是否存在 = 这一轮是不是"部分选词"。commit2 靠它决定
        // `composing` 去留（不能用时间窗，见 `rest_pending` 的说明）。
        self.rest_pending
            .store(!resp.preedit.is_empty(), Ordering::SeqCst);
        // 这一轮到底有没有往文档里提交东西。
        let had_commit = !resp.commit_text.is_empty();
        // 【v354】展开态标志只用于日志（v195~v353 曾据它跳过写残余拼音，
        // 现已取消：看不见拼音的代价比偶发残留更大）。
        let was_expanded = self.cand_expanded.load(Ordering::SeqCst);
        if had_commit {
            // 【v357】纠错配对：之前被退格放弃的错串 + 这次上屏的词 = 一条样本
            record_correction(&resp.commit_text);
            // 【v350】记下这次上屏的现场，供退格回溯。
            //
            // 与 v349 的区别：
            // · 拼音取**引擎下发的整串**（`resp.full_pinyin`，如 "zhenbucuo"），
            //   不是 `last_preedit`。部分选词后 `last_preedit` 可能已经不是整串，
            //   v349 用户实测退格回来的是别的词的拼音，就是这个来源。
            // · 同一次输入里多次选词（先「真」再「不」）**累加**文本、拼音保持整串，
            //   这样退格一次能把整次输入都撤回去重选。
            let full = if !resp.full_pinyin.is_empty() {
                resp.full_pinyin.clone()
            } else {
                self.last_preedit
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
            };
            let now = now_ms();
            let fg = fg_hwnd_key();
            // 【v373】只有「这一轮提交后还有残余拼音」才值得留回溯快照。
            //
            // 整串全部上屏时不留：用户要的是「打错了、字已经出去一半，退回重选」，
            // 而不是「输出完了再按退格，把整句的拼音重新捞回候选区」。
            // 旧实现只要 `full` 非空就建快照，而 `full_pinyin` 是引擎上一轮
            // 遗留的整串，于是上屏完成后按退格会把已经输出完毕的结果回溯出来。
            let still_has_residual = resp.composing || !resp.preedit.is_empty();
            let mut g = LAST_COMMIT_SNAP.lock().unwrap_or_else(|e| e.into_inner());
            if !still_has_residual {
                if g.is_some() {
                    dlog("v373 commit snap dropped (whole run committed)");
                }
                *g = None;
            } else {
            let same_run = match g.as_ref() {
                Some(s) => {
                    now.saturating_sub(s.ts) <= 20_000
                        && (s.hwnd == 0 || fg == 0 || s.hwnd == fg)
                        && !s.preedit.is_empty()
                }
                None => false,
            };
            if same_run {
                let s = g.as_mut().unwrap();
                s.text.push_str(&resp.commit_text);
                s.ts = now;
                dlog(&format!(
                    "v350 commit snap append text={:?} full={:?}",
                    s.text, s.preedit
                ));
            } else if !full.is_empty() {
                *g = Some(CommitSnap {
                    text: resp.commit_text.clone(),
                    preedit: full,
                    ts: now,
                    hwnd: fg,
                });
                dlog(&format!(
                    "v350 commit snap new text={:?} full={:?}",
                    resp.commit_text, resp.full_pinyin
                ));
            }
            }
        }
        if had_commit {
            self.commit_text(resp.commit_text.clone(), keep_assoc);
        }
        self.cand_expanded.store(false, Ordering::SeqCst);
        self.cand_row.store(0, Ordering::SeqCst);
        self.cand_col.store(0, Ordering::SeqCst);
        if let Some(cw) = self.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let mut st = cw.state.lock().unwrap_or_else(|e| e.into_inner());
            st.highlight = 0;
        }
        let mut resp = resp;
        if !resp.composing && resp.preedit.is_empty() {
            resp = self.request(TsfRequest::GetState { sid: cur_sid() });
        }
        if resp.composing || !resp.preedit.is_empty() {
            // 【v195】打上「续打」时间窗：本次提交触发的异步编辑会话闭包
            // 会尝试清 composing，必须让它跳过（详见 CONTINUING_UNTIL_MS 的说明）。
            CONTINUING_UNTIL_MS.store(now_ms() + 800, Ordering::SeqCst);
            self.composing.store(true, Ordering::SeqCst);
            ANY_COMPOSING.store(true, Ordering::SeqCst);
            self.last_commit_ms.store(0, Ordering::SeqCst);
            // 【v244】不再紧跟一次 `update_candidate_window`：`sync_composition`
            // 内部已经刷过（闭包内按真实 caret 坐标 + 闭包外各一次），这里再调
            // 就是同一帧画两遍。用户报「打字卡顿」的重复刷新有一半来自这类叠加。
            // 【v353】撤掉 v347 的「任何部分选词都跳过写残余拼音」。
            //
            // v347 是为了治微信 `xingxing星`（残余拼音固化成正文）才这么做的，
            // 代价是**残余拼音完全不显示**：用户打 wozhidao 选了「我之」之后，
            // 屏幕上只剩「我之」和一堆「到/刀/道」候选，却看不到自己在打 `dao`
            // —— 用户 2026-12-04 直接报「dao 不见了」。
            //
            // 取舍回到 v255：只对**展开网格**这条低频路径跳过（它必然会开三个异步
            // 编辑会话、时序不保证）；普通部分选词照常把残余拼音写进文档，
            // 用户能看到、能改。微信里的固化风险改由「退格回溯」兜（v352 已修好
            // ShiftStart 判定，删字那一步真的能执行了）。
            // 【v354】展开网格也不再跳过写残余拼音。
            //
            // v255 起的理由：展开态选词必然开三个异步编辑会话
            // （commit1 SetText / commit2 EndComposition / sync 写残余拼音），
            // 时序不保证 ⇒ 实测残留 `杰lun伦`。但「不写」的代价是用户**完全
            // 看不到自己在打什么**：2026-12-04 用户在展开网格里选了「握」之后，
            // 残余 "zhi dao" 没进文档，屏幕上只剩「握」和一堆候选 ——
            // 报障原话「dao 还是不见了」。
            //
            // 产品判断：看不见拼音比偶发残留更不可接受。残留改由两条兜底：
            //   ① 下一次按键的 sync_composition 会先核实并清掉旧 preedit；
            //   ② v352 修好的退格回溯能把整次输入退回候选重选。
            if current_tsf().is_some_and(|t| t.commit_lost.swap(false, Ordering::SeqCst)) {
                // 【v345】上一次提交连可写范围都没拿到 —— 正文里可能已经留着宿主
                // 固化的裸拼音，再写一遍就会变成「dada」「lunlun」。宁可这轮少显示
                // 裸拼音（候选窗照常可继续选），也不能把正文写脏。
                dlog(&format!(
                    "after_select skip residual (last commit lost) rest={:?}",
                    resp.preedit
                ));
            } else {
                // 【v395】不在选词同一键里立刻写残余拼音（避免与 commit1/commit2
                // 抢编辑会话）；先刷候选窗保证有候选，40ms 后由消息窗定时器写入残余。
                self.schedule_residual_sync(&resp);
                dlog(&format!(
                    "after_select continue preedit={:?} expanded={was_expanded} (deferred)",
                    resp.preedit
                ));
            }
        } else {
            // 绝不 Reset：超时/空响应时 Reset 会把剩余分词冲掉
            //
            // 【v351】整串拼音已经全部上屏（引擎没有残余拼音）→ 本地不能再留着
            // 那串 preedit。留着会让后面每一次「退格」都被当成「还有拼音要删」：
            // 用户报障原话：「全部拼音打完了、都上屏了，这时候按退格不需要出现
            // 候选，直接删输出内容就行」。清掉之后退格会正常交还宿主删字。
            if had_commit {
                let had = !self
                    .last_preedit
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_empty();
                if had {
                    self.last_preedit
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clear();
                    dlog("v351 whole run committed -> clear local preedit");
                }
                // 整串都上屏了，没有「还没上屏的字」可退回 —— 快照也一起清掉，
                // 免得下一次退格又被回溯逻辑接走（用户要的是直接删字）。
                let mut g = LAST_COMMIT_SNAP.lock().unwrap_or_else(|e| e.into_inner());
                if g.is_some() {
                    dlog("v351 whole run committed -> drop undo snapshot");
                    *g = None;
                }
            }
            dlog("after_select no preedit (leave session as-is)");
        }
    }

    /// 【v346】把「候选窗里第 pos 项」换算成**引擎全局候选下标**。
    ///
    /// 引擎的 `SelectCandidate{index}` 收的是全表下标（它内部空格/回车路径发的都是
    /// `page_offset + highlight`）；而窗口里显示的是「page_start 起的切片」，
    /// 展开态还滤掉了模糊音。以前这里直接用 pos 当 index ⇒ 翻页/展开后按数字
    /// 上屏的不是看到的那一项。src_index 由 update_candidate_window 与候选同时写，
    /// 拿不到（老状态/空表）就按 pos 兜底，保持原行为不变。
    fn cand_src_index(&self, pos: usize) -> usize {
        if let Some(cw) = self.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let st = cw.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(v) = st.src_index.get(pos) {
                return *v;
            }
        }
        pos
    }

    /// 【v364】窗口里第 pos 项的文字。选词时带回引擎，引擎按文字定位，
    /// 避免"下标错位 → 选到别的词"，也避免"计数对不上 → 正常选词被拒"。
    fn cand_src_text(&self, pos: usize) -> String {
        if let Some(cw) = self.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let st = cw.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(t) = st.candidates.get(pos) {
                return t.clone();
            }
        }
        String::new()
    }

    /// 候选窗此刻是否真的显示在屏幕上。
    /// 由 UI 线程单一维护，与实际显示严格一致，不受 `composing` 竞态影响。
    fn cand_window_visible(&self) -> bool {
        self.cand
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|cw| {
                // 【v257】必须同时确认窗口**真的还活着**。
                // `state.visible` 只是我们自己的意图位：候选窗线程被宿主打断
                //（`[cand thread] msg loop got WM_QUIT`）后，没人再去把它改回
                // false，于是 `=` 会误判"窗口还在"→ 展开 5 行网格而不是重画
                // 第一页（实测 H 用例：打完 jielun 停 2 秒，按 = 直接进网格，
                // 空格选中后正文变成裸拼音 `jie lun`）。
                cw.is_alive()
                    && cw.state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .visible
            })
            .unwrap_or(false)
    }

    /// 【v284】单按 Ctrl 退出联想态：收联想窗 + 同步清引擎状态。
    ///
    /// 返回是否真的做了动作（供日志区分）。调用方**必须放行该键**：Ctrl 只是
    /// 一个「我不要联想了」的信号，绝不认领、绝不改正文、绝不动组词缓冲。
    /// 判据带 `st.visible && st.assoc && is_alive()`，hide_now() 之后同一次按键
    /// 在 OnTestKeyDown / OnKeyDown 两条路径上自动去重，不会 Reset 两次。
    /// 【v287】强制收掉候选窗。
    ///
    /// CapsLock 直通路径不向引擎发请求，引擎不会回「候选为空」，
    /// 窗口也就收不到隐藏指令 —— 用户实测看到旧联想候选残留。
    fn force_hide_cand(&self) {
        if let Some(cw) = self.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            cw.hide_now();
        }
    }

    fn dismiss_assoc_on_ctrl(&self) -> bool {
        let visible = {
            let g = self.cand.lock().unwrap_or_else(|e| e.into_inner());
            g.as_ref().map_or(false, |cw| {
                let st = cw.state.lock().unwrap_or_else(|e| e.into_inner());
                cw.is_alive() && st.visible && st.assoc
            })
        };
        if !visible {
            return false;
        }
        if let Some(cw) = self.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            cw.hide_now();
        }
        let _ = self.request(TsfRequest::Reset { sid: cur_sid() });
        true
    }

    /// 【v358】界面上是否真有未上屏拼音。
    ///
    /// 比 `func_keys_active()` 更严：那条把「候选窗可见（联想态）」也算 true，
    /// 联想态其实已经没有拼音了。Ctrl+A 全删的判据必须是「真有拼音」。
    fn has_live_preedit(&self) -> bool {
        self.composing.load(Ordering::SeqCst)
            || !self
                .last_preedit
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
            || self
                .composition
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some()
    }

    /// 【v209】功能键（空格/退格/回车/Esc/数字/±/导航）到底会不会被本输入法吞掉。
    ///
    /// 【为什么必须和 OnTestKeyDown 共用】在非 TSF 的自绘控件里（Explorer 重命名框、
    /// coodesker 等），msctf 的 IMM 桥把 OnTestKeyDown 的 interested 直接当成
    /// ImmProcessKey 的「已被输入法消费」返回值交给应用；之后再从 OnKeyDown 说
    /// 「没消费」已经来不及——键就此凭空消失。实测 2026-10-17 04:19 pid=20452
    /// 连按 11 次退格，日志全是 `backspace pass-through (not composing)`（我方放行），
    /// 但用户那边一个字都没删掉；数字键同理。
    /// 判据必须是「真会吞」而不是「可能想吞」：v176 修「未组词时方向键无效」就是
    /// 同一个坑，那次把 is_nav 门控在 composing 上，方向键立刻恢复正常。
    fn func_keys_active(&self) -> bool {
        self.composing.load(Ordering::SeqCst)
            || self
                .composition
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some()
            || self.cand_expanded.load(Ordering::SeqCst)
            || self.cand_window_visible()
    }

    pub fn handle_key(&self, vkey: u32, ch: char, ctrl: bool, shift: bool, alt: bool, scan: u32) -> bool {
        // 【v397】能收到 TSF 按键 = 本进程当前确实是焦点输入方（含宿主没补发焦点事件的情况）
        TIP_FOCUSED.store(true, Ordering::SeqCst);
        // 【v395】新按键到达：作废尚未写入的残余拼音延迟任务。
        // 这一键的响应会带着最新 preedit 自己走 sync_composition，旧的别再覆盖。
        PENDING_RESIDUAL.lock().unwrap_or_else(|e| e.into_inner()).take();
        // 【v285】回车 / Esc 是用户明确放弃本次组词：上一串超时未确认的字母
        // 不得在下一键被「复活」。其它提前 return 的分支不碰 pending（TTL 兜底）。
        if is_abandon_key(vkey) {
            replay_clear();
            trace_set(cur_sid(), Vec::new());
            // 【v357】Esc/回车放弃了一串退格过的拼音 → 记为纠错样本的错误串
            note_correction_abandon();
        }
        // 【v350】只有「开始新一次输入」才作废退格回溯快照。
        //
        // v349 是「任何非退格键都清」，结果**选词自己就把快照清了**（数字/空格
        // 也是按键），退格回溯几乎不可能触发。正确语义：
        //   · 字母键 + 当前界面上没有拼音 = 用户开始了新一串输入 → 旧的不能退了；
        //   · 回车 / Esc = 明确放弃本次组词 → 一起清掉。
        // 数字 / 空格 / 鼠标选词不清：它们结束时会由 `after_select` 刷新/累加快照。
        if is_abandon_key(vkey) {
            let mut g = LAST_COMMIT_SNAP.lock().unwrap_or_else(|e| e.into_inner());
            *g = None;
        } else if (0x41..=0x5A).contains(&vkey)
            && self
                .last_preedit
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
            && !self.cand_window_visible()
        {
            let mut g = LAST_COMMIT_SNAP.lock().unwrap_or_else(|e| e.into_inner());
            if g.is_some() {
                dlog("v350 new input -> drop undo snapshot");
                *g = None;
            }
            // 【v357】界面上没有拼音、又按字母 = 上一串已经结束 → 结算纠错样本
            note_correction_abandon();
        }
        // 【v212】任何真实按键交付都证明上一波空格事件已结束：清掉可能因
        // 「msctf 吞掉已认领键却不送 OnKeyDown」而残留的 armed 标志（仅非空格键；
        // 空格键自己的 armed 由下面消费）。
        crate::box_translate::note_key_delivered(vkey);
        // 【v333 兜底】有的宿主（尤其 Chromium 自绘框）切回来**不发 OnSetFocus**，
        // 上一轮被弹窗打断的组词现场就永远等不到恢复。这里在按键入口补一次：
        // 只认「同一个窗口 + 2 分钟内 + 现在没在组词」，命中就把拼音/候选画回来，
        // 然后这一键照常送引擎（引擎缓冲没被清过，正好接着打）。
        if !self.composing.load(Ordering::SeqCst) {
            self.try_resume(fg_hwnd_key());
            // 【v336】没存下 park 现场时也用 last_resp 里的 preedit 重建
            self.resume_from_hint(fg_hwnd_key());
        }
        // 【v212 三空格整框翻译】OnTestKeyDown 已认领的第三次空格在此执行并吞键。
        // 双保险只认「无修饰键的空格」：armed 只可能由该条件置起；万一因
        // msctf 吞键不送 OnKeyDown 而残留，下一个非空格键会经上面清掉。
        if vkey == 0x20 && !ctrl && !alt && !shift && crate::box_translate::take_triple_space_armed() {
            crate::box_translate::on_triple_space(self);
            return true; // 已认领必吞（v209 no-claim-without-consume）
        }
        // 组合键专项诊断：`handle_key ENTER` 被 dlog 热路径过滤掉了，Ctrl 系快捷键
        // "按了没反应"时在日志里查无此键（v197 实测踩到：全无 CycleSchema 痕迹，
        // 无法区分"键没进来"和"进来被丢弃"）。只记 Ctrl/Alt 组合，不污染普通打字。
        if ctrl || alt {
            dlog(&format!(
                "hk combo vk=0x{:X} scan=0x{:X} ch={:?} ctrl={} alt={} ascii={} searchhost={}",
                vkey,
                scan,
                ch,
                ctrl,
                alt,
                crate::lang_bar::SHARED_ASCII.load(Ordering::SeqCst),
                self.searchhost.load(Ordering::SeqCst)
            ));
        }
        // 【v341】不再对 SearchHost 直接透传：安全模式也要能打中文。
        // 早期这里是 `if searchhost { return false; }`，等于任务栏搜索框只能打字母。
        // 【v284】OnKeyDown 兜底：Chromium 自绘输入框对**纯修饰键**不一定派发
        // OnTestKeyDown（v281 回车那条已实证宿主差异），只放在 Test 阶段会漏。
        // 这里用同一个判据再兜一次：Test 阶段若已处理过，窗已隐藏 ⇒ 这里
        // 判据为 false，不会重复 Reset。同样不吞键，Ctrl 组合键原样交给宿主。
        if vkey == 0x11 && !crate::lang_bar::SHARED_ASCII.load(Ordering::SeqCst) {
            let did = self.dismiss_assoc_on_ctrl();
            dlog(&format!("Ctrl(hk): assoc dismiss={did} -> pass (v284)"));
            return false;
        }
        // daemon offline: release key
        // Ctrl/Alt+字母是应用快捷键（Ctrl+A/C/V…），绝不能当拼音吞掉
        if (ctrl || alt) && ch.is_ascii_alphabetic() {
            dlog("modifier+letter pass-through to app");
            return false;
        }
        // Ctrl+Space 必须在英文态之前处理，否则永远切不回中文
        // 【v210】new_ascii 以 SHARED_ASCII 为真源计算（该镜像只有 handle_key 会写，
        // 系统 Ctrl+Space 走 OPENCLOSE 隔间路径时它不翻，读它会与隔间状态打架）。
        if ctrl && !alt && !shift && vkey == 0x20 {
            let new_ascii = !crate::lang_bar::SHARED_ASCII.load(Ordering::SeqCst);
            // 无论切到中文还是英文，只要还有未上屏的组字（中文拼音或英文补全字母），
            // 都先原样上屏；SetAsciiMode 会清空引擎缓冲，不先提交就会丢掉用户已打的内容。
            if self.composing.load(Ordering::SeqCst) {
                let r = self.request(TsfRequest::Commit { sid: cur_sid() });
                if !r.commit_text.is_empty() {
                    // 切换模式：不要联想窗（用户接下来要打另一种语言）
                    self.commit_text(r.commit_text.clone(), false);
                } else {
                    self.clear_composition();
                }
            }
            let _ = self.request(TsfRequest::SetAsciiMode { sid: cur_sid(), ascii: new_ascii });
            self.set_ascii(new_ascii);
            self.composing.store(false, Ordering::SeqCst);
            ANY_COMPOSING.store(false, Ordering::SeqCst);
            self.game_forced_ascii.store(false, Ordering::SeqCst);
            LAST_CSPACE_MS.store(now_ms(), Ordering::SeqCst);
            dlog(&format!("Ctrl+Space -> ascii={new_ascii}"));
            return true;
        }
        // Ctrl+` = 切换输入方案 全拼 ⇄ 双拼（PC 端不做五笔/笔画）
        // 【必须在英文态直通之前】英文态下面那句 `return false` 会把组合键整个吞掉，
        // 用户在英文态按 Ctrl+` 就永远切不了方案（v197 实测"按了几次没反应"）。
        // 【判定加扫描码 0x29】0x29 是「数字 1 左边那颗」的物理位置，与键盘布局无关。
        // v198 实测用户按该位置时收到的是 vkey=0xDE（引号）而不是 0xC0（反引号），
        // 只认 vkey==0xC0 在这台机器上永远不会触发。若日志里 scan=0x28（引号物理位）
        // 而不是 0x29，就说明用户按的确实是引号键，本判定不会误抢 Ctrl+'。
        if ctrl && !alt && (vkey == 0xC0 || scan == 0x29) {
            let r = self.request(TsfRequest::CycleSchema);
            self.clear_composition();
            dlog(&format!("CycleSchema -> {}", r.schema));
            // 方案是纯内存状态、界面上原本没有任何地方显示（用户实测"按了几次
            // 也看不出来是全拼还是双拼"），切换后必须自己把结果喊出来。
            self.show_mode_toast(&r.schema);
            return true;
        }
        // 英文模式：未开启英文补全时其余键全部放行（以 SHARED_ASCII 为真源）；
        // 开启英文补全时交给引擎载入字母缓冲并显示候选窗（空格仍提交原样字母）。
        if crate::lang_bar::SHARED_ASCII.load(Ordering::SeqCst)
            && !crate::config::setting_on("EnglishCandidate")
        {
            self.ascii_mode.store(true, Ordering::SeqCst);
            return false;
        }
        self.ascii_mode.store(false, Ordering::SeqCst);
        // 【v276】回车的唯一判据 = 宿主**此刻是否真的显示着拼音**。
        //
        // 症状（2026-11-04 用户报「回车发送慢半拍」）：按回车想发消息，结果正文里
        // 凭空多出 `wb` / `token` / `1` 这种裸字母，得再按一次才发出去。
        //
        // 根因：宿主（Chromium/微信）会自己 EndComposition，预编辑消失、用户在
        // 文档里**看不到任何拼音**，但引擎缓冲还留着那串字母（v256 为「部分选词
        // 续打」特意保留的）。回车到引擎后走 `0x0D => take(pinyin)` 分支，把残留
        // 字母当「用户想输出的拼音」打进正文 —— 实测 255 次被吞的回车里 250 次
        // 是这种（`preedit` 空、`commit` 却是字母串）。
        //
        // 判据换成宿主侧事实，而不是引擎内部缓冲：
        //   · `last_preedit` 非空（界面上真有拼音）⇒ 照旧交引擎「原样上屏」，
        //     v247「回车只输出打的字母串」的语义完全不变；
        //   · `last_preedit` 为空 ⇒ 放行给宿主（发送 / 换行），只顺手把引擎的
        //     残缓冲丢掉，免得下一次输入串味。
        // 🔴 不要再改成"看引擎有没有缓冲"——引擎和宿主的状态在这件事上必然不同步。
        if vkey == 0x0D && !ctrl && !alt {
            let live = self
                .last_preedit
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if live.is_empty() {
                let was_composing = self.composing.load(Ordering::SeqCst);
                if was_composing {
                    self.clear_composition();
                }
                // 残缓冲必须清：宿主终止组词后引擎仍留着那串字母，
                // 不清就会跟下一次输入拼在一起（`wb` + `l` = `wbl`）。
                let _ = self.request(TsfRequest::Reset { sid: cur_sid() });
                dlog(&format!(
                    "Enter: no live preedit (composing={was_composing}) -> release to host + reset buffer"
                ));
                return false;
            }
            dlog(&format!("Enter: live preedit {live:?} -> engine raw commit (v247)"));
        }
        let is_letter = ch.is_ascii_alphabetic() && !ctrl && !alt;
        // 【v359】长按防抖：同一个字母在 30ms 内又响一次 = 键盘自动重复，不是用户
        // 在打字。旧行为把每一帧重复都塞进拼音缓冲，按住 a 不松几秒就涨到 40 字，
        // 撞上下面「超长且无候选的垃圾串」护栏，整串被清空 —— 用户看到的
        // 「按住一个键不松，某个时刻全没了」。
        // 只在中文组词态生效：英文态要原样放行（否则长按删字母）。
        if is_letter && self.has_live_preedit() {
            static LAST_MS: AtomicU64 = AtomicU64::new(0);
            static LAST_VK: AtomicU32 = AtomicU32::new(0);
            static REPEAT_LOGGED: AtomicU32 = AtomicU32::new(0);
            let now = now_ms();
            let gap = now.saturating_sub(LAST_MS.load(Ordering::SeqCst));
            let same = LAST_VK.load(Ordering::SeqCst) == vkey;
            LAST_MS.store(now, Ordering::SeqCst);
            LAST_VK.store(vkey, Ordering::SeqCst);
            if same && gap < 30 {
                if REPEAT_LOGGED.fetch_add(1, Ordering::SeqCst) % 50 == 0 {
                    dlog(&format!(
                        "v359 auto-repeat swallowed vk=0x{vkey:X} gap={gap}ms (swallowed={})",
                        REPEAT_LOGGED.load(Ordering::SeqCst)
                    ));
                }
                return true;
            }
        }
        // offline 不直接放行：继续走 request 尝试重连，否则中文打不出
        if self.offline.load(Ordering::SeqCst) {
            dlog("offline but continue request (reconnect)");
            self.offline.store(false, Ordering::SeqCst);
        }
        // 【v77】发 daemon 请求前，在本主线程探测系统插入符矩形写入 caret_pos：
        // 首键 update 候选窗时异步 edit-session 闭包还没执行（要等本函数返回
        // 后消息循环才跑），缓存为空会导致窗口定位到鼠标位置甚至 (0,0)。
        // 【v80/v81 卡顿诊断】入口时间戳 + 每次请求耗时
        let hk_t0 = std::time::Instant::now();
        dlog(&format!("handle_key ENTER vk=0x{vkey:X}"));
        self.probe_system_caret();
        // 【v57】消费 OnCompositionTerminated 挂起的 daemon Reset（app 外部杀组词后
        // 清 daemon 拼音缓冲）。绝不能在回调内做——此处是按键线程、无宿主文档锁，
        // 最坏 200ms 超时也只是本键降级，不会冻死整个宿主。
        // 【v285】deferred Reset 不再在按键线程里单独同步等待（旧版最坏 200ms
        // 超时，叠加后面的 KeyDown 又 200ms ⇒ 焦点切换后首键 p95 115ms）。
        // 现在由 take_prefix 把它作为**同一批次的第一帧**与重放字母、当前键
        // 按序发出：只付一次 connect / 一次全局锁排队，且顺序绝对确定。
        // 不在这里 swap —— 只有真正走到 request_main 的分支才消费该标志，
        // 提前 return 的分支（英文态 / 回车 / Ctrl 组合）会把它留给下一次。
        let sid = cur_sid();
        let allow_replay = replay_allowed_for(vkey, ctrl, alt);
        // 娓告垙妯″紡缁熶竴鐢?OnTestKeyDown 绠＄悊锛堣繘娓告垙鍒囪嫳鏂囥€佺寮€娓告垙鎭㈠涓枃锛?
        // Shift+Space: toggle chinese/english mode锛坈trl+space 鏄郴缁熺儹閿紝瀹屽叏璁╃粰绯荤粺锛?
        // 【v105】Ctrl+Space = 中英切换（设置页「中英文切换」/ ShortcutCnEn，默认开）。
        // 此前注释写「让给系统」导致设置勾选无效；weasel 经 OPENCLOSE 翻转 ascii，
        // 此处键路径直吃更稳，并给 OPENCLOSE sink 打时间戳防双触发。
        // 【v106】快捷键全面对接设置：Ctrl+Space 中英 / Shift+Space 全角半角 /
        // Ctrl+. 中英标点 / +/- 翻页，均受对应 Shortcut* 开关门控。
        // 打字类按键收回单行；空格/数字是选词，必须保留 row_focus
        // （【v378】Shift+数字 是符号，不算选词键）
        let is_select_key = vkey == 0x20 || ((0x31..=0x39).contains(&vkey) && !shift);
        let is_nav_key = matches!(vkey, 0x25 | 0x26 | 0x27 | 0x28 | 0x09 | 0x21 | 0x22); // 方向/Tab/翻页
        if !is_select_key && !is_nav_key && vkey != 0xBD && vkey != 0xBB {
            self.cand_expanded.store(false, Ordering::SeqCst);
            self.cand_row.store(0, Ordering::SeqCst);
            self.cand_col.store(0, Ordering::SeqCst);
        }
        let cfg = crate::config::current();
        if ctrl && !alt && !shift && vkey == 0x20 && cfg.shortcut_cn_en {
            let st = self.request(TsfRequest::GetState { sid: cur_sid() });
            let new_ascii = !st.ascii_mode;
            // 组词中切换中英（两个方向）：先把当前未上屏内容提交上屏（中文拼音或英文补全字母），
            // 再切换模式；否则 SetAsciiMode 清空缓冲，已打内容会凭空消失（含英文切中文）。
            if self.composing.load(Ordering::SeqCst) {
                let r = self.request(TsfRequest::Commit { sid: cur_sid() });
                if !r.commit_text.is_empty() {
                    // 切换模式：不要联想窗
                    self.commit_text(r.commit_text.clone(), false);
                } else {
                    // daemon 未给出 commit：本地收尾，至少不要把 preedit 留在宿主里
                    self.clear_composition();
                }
                let _ = self.request(TsfRequest::SetAsciiMode { sid: cur_sid(), ascii: new_ascii });
                self.set_ascii(new_ascii);
                self.composing.store(false, Ordering::SeqCst);
                ANY_COMPOSING.store(false, Ordering::SeqCst);
                self.game_forced_ascii.store(false, Ordering::SeqCst);
                LAST_CSPACE_MS.store(now_ms(), Ordering::SeqCst);
                dlog(&format!("Ctrl+Space -> ascii={new_ascii}, committed composition"));
                return true;
            }
            let _ = self.request(TsfRequest::SetAsciiMode { sid: cur_sid(), ascii: new_ascii });
            self.set_ascii(new_ascii);
            self.game_forced_ascii.store(false, Ordering::SeqCst);
            if self.composing.load(Ordering::SeqCst) {
                dlog(&format!("ascii_mode -> {} (Ctrl+Space, keep composition)", new_ascii));
            } else {
                self.clear_composition();
                dlog(&format!("ascii_mode -> {} (Ctrl+Space)", new_ascii));
            }
            LAST_CSPACE_MS.store(now_ms(), Ordering::SeqCst);
            return true;
        }
        // Shift+字母不再放行到正文（会漏成 wdwad）；中文态仍进组词
        // Shift+Space = 全角/半角（设置 ShortcutFullHalf）。此前误绑中英，
        // 与设置文案不一致；中英归 Ctrl+Space。
        if shift && !ctrl && vkey == 0x20 && cfg.shortcut_full_half {
            let _ = self.request(TsfRequest::ToggleFullShape { sid: cur_sid() });
            LAST_CSPACE_MS.store(now_ms(), Ordering::SeqCst);
            dlog("ToggleFullShape (Shift+Space)");
            return true;
        }
        // Ctrl+. = 中英标点（设置 ShortcutPunct）
        if ctrl && !alt && vkey == 0xBE && cfg.shortcut_punct {
            let _ = self.request(TsfRequest::TogglePunctMode { sid: cur_sid() });
            // 【v379】本地镜像同步翻转：这条分支直接 return，走不到响应里的
            // `adopt punct_mode`；不同步的话下一次 OnTestKeyDown 会按旧状态认领。
            PUNCT_MODE.fetch_xor(true, Ordering::SeqCst);
            dlog(&format!(
                "TogglePunctMode (Ctrl+.) -> {}",
                PUNCT_MODE.load(Ordering::SeqCst)
            ));
            return true;
        }
        // 方向键/Tab/PgUp/PgDn：移动高亮（展开：上下行、左右列）
        // 【v176】未组词且候选未展开：方向键必须放行给应用移动光标。
        // 旧版无条件吞做候选导航——中文模式未组词时光标完全无法移动（"方向键无效"），
        // 用户开 CapsLock 打字母被组词后按方向键尤其明显。
        if matches!(vkey, 0x25 | 0x26 | 0x27 | 0x28 | 0x09 | 0x21 | 0x22) && !ctrl && !alt {
            if !self.func_keys_active() {
                dlog("arrow pass-through (not composing)");
                return false;
            }
            let cols = cfg.page_size.clamp(3, 9).max(1) as usize;
            let mut row = self.cand_row.load(Ordering::SeqCst) as i32;
            let mut col = self.cand_col.load(Ordering::SeqCst) as i32;
            match vkey {
                0x25 => col = (col - 1).max(0),                 // left
                0x27 | 0x09 => col = (col + 1).min(cols as i32 - 1), // right / Tab
                0x26 | 0x21 => row = (row - 1).max(0),          // up / PgUp
                0x28 | 0x22 => row = (row + 1).min(4),          // down / PgDn
                _ => {}
            }
            if !self.cand_expanded.load(Ordering::SeqCst) {
                self.cand_col.store(col.max(0) as u32, Ordering::SeqCst);
            } else {
                self.cand_row.store(row as u32, Ordering::SeqCst);
                self.cand_col.store(col as u32, Ordering::SeqCst);
            }
            // 只改高亮并重绘，不拉 GetState（空响应会把候选窗误藏掉）
            {
                let cols = cols;
                let hl = if self.cand_expanded.load(Ordering::SeqCst) {
                    (self.cand_row.load(Ordering::SeqCst) as usize) * cols
                        + (self.cand_col.load(Ordering::SeqCst) as usize).min(cols.saturating_sub(1))
                } else {
                    (self.cand_col.load(Ordering::SeqCst) as usize)
                };
                if let Some(cw) = self.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                    let mut st = cw.state.lock().unwrap_or_else(|e| e.into_inner());
                    let n = st.candidates.len();
                    if n > 0 {
                        st.highlight = hl.min(n - 1);
                        if self.cand_expanded.load(Ordering::SeqCst) {
                            st.row_focus = self.cand_row.load(Ordering::SeqCst) as usize;
                        }
                        drop(st);
                        cw.refresh_paint();
                    }
                }
            }
            dlog(&format!("arrow row={row} col={col}"));
            return true;
        }
        // +/- 翻页：默认一行9；首次按展开5行，再按换行，5行尽则下一块
        // 【修复】未组词时必须放行输入 + / - 符号，绝不能无条件吞掉——
        // 旧版只要 ShortcutPage 开启就把 +/- 全吞做翻页，导致加减号和 Shift+符号打不出来。
        if cfg.shortcut_page && !ctrl && !alt && (vkey == 0xBD || vkey == 0xBB) {
            // 【v195 补充判据】候选窗**可见**同样视为「在组词」——`composing` 曾因
            // 异步提交闭包被误清，而窗口的 visible 由 UI 线程单一维护，不受该竞态
            // 影响（详见 func_keys_active）。上屏后 hide() 会置 false，不会吞掉 `=`。
            if !self.func_keys_active() {
                dlog("+/- pass-through (not composing)");
                return false;
            }
            let forward = vkey == 0xBB;
            // 【v251】窗口已经被收起时，`=` / `-` 的首要语义是"把候选叫回来"，
            // 而不是"展开 5 行网格"。用户 2026-11-01 在微信打「杰伦」时，
            // 打完停手 2 秒窗口被收走 → 按 `=` 想找回候选 → 却进了网格 →
            // 数键选到单字「杰」→ 残余 lun 引发裸拼音。这里直接重画第一页。
            if !self.cand_window_visible() {
                // 【v376】窗口被收起后再按 `=`/`-`：用**上一次的响应缓存**重画，
                // 不重新问引擎。
                //
                // 用户 2026-12-07：「按了展开候选后，候选会变化，影响我选择」。
                // 根因就是这里发了一次 GetState —— 引擎会借这次请求重算候选
                // （联想词重新内联、模糊/纠错尾部重新拼），于是重画出来的列表
                // 跟收起前那份不是同一份，用户按记忆中的位置去选就会选错。
                // 候选窗里那份就是"用户看到过的那一屏"，重画它才是一致的。
                let cached = self
                    .last_resp
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                match cached {
                    Some(r) if !r.candidates.is_empty() => {
                        self.update_candidate_window(&r);
                        dlog("page: window hidden -> reshow from cached resp");
                    }
                    _ => {
                        let r = self.request(TsfRequest::GetState { sid: cur_sid() });
                        self.update_candidate_window(&r);
                        dlog("page: window hidden -> just reshow first page (no cache)");
                    }
                }
                return true;
            }
            if !self.cand_expanded.load(Ordering::SeqCst) {
                self.cand_expanded.store(true, Ordering::SeqCst);
                self.cand_row.store(0, Ordering::SeqCst);
                dlog("page: expand 5 rows");
            } else {
                let mut row = self.cand_row.load(Ordering::SeqCst) as i32;
                row += if forward { 1 } else { -1 };
                if row > 4 {
                    // 下一个 5 行块
                    let _ = self.request(if forward { TsfRequest::PageDown { sid: cur_sid() } } else { TsfRequest::PageUp { sid: cur_sid() } });
                    row = 0;
                } else if row < 0 {
                    let _ = self.request(if forward { TsfRequest::PageDown { sid: cur_sid() } } else { TsfRequest::PageUp { sid: cur_sid() } });
                    row = 4;
                }
                self.cand_row.store(row as u32, Ordering::SeqCst);
                dlog(&format!("page: row_focus={row}"));
            }
            // 立即刷新候选窗
            let r = self.request(TsfRequest::GetState { sid: cur_sid() });
            self.update_candidate_window(&r);
            return true;
        }
        // space: use window highlight only（英文补全模式例外：空格提交原样字母，不选候选）
        if vkey == 0x20
            && !ctrl
            && !alt
            && !shift
            && !crate::lang_bar::SHARED_ASCII.load(Ordering::SeqCst)
        {
            if self.func_keys_active() {
                let mut disp = 0usize;
                let mut n = 0usize;
                let mut assoc = false;
                if let Some(cw) = self.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                    let st = cw.state.lock().unwrap_or_else(|e| e.into_inner());
                    n = st.candidates.len();
                    assoc = st.assoc;
                    if n > 0 {
                        disp = st.highlight.min(n - 1);
                    }
                }
                // 【v284】恢复联想态空格选词（v249 语义；v280 曾改成放行）。
                //
                // v280 的动机是「打完字想快速加个空格」——联想窗挂着时空格被换成
                // 选联想首选，正文里凭空多一个词。现在的解法不是夺走空格，而是给用户
                // 一个**显式的退出联想键**：单按 Ctrl（见 on_test_key_down_impl 的
                // 0x11 分支）只收联想窗、清联想态，不吞键也不改正文。关窗之后空格
                // 就是空格，数字 1-9 也恢复成普通数字；标点本来就自动退出联想
                // （tsf_proto.rs 的联想态标点分支），无需额外处理。
                //
                // 联想与普通候选共用同一条 SelectCandidate 路径，选的是窗口高亮 disp，
                // 与数字键 / 鼠标点击一致。
                if n > 0 {
                    // 【v346】pos 是窗口里的第几项；sel 才是引擎要的全局下标
                    let sel = self.cand_src_index(disp);
                    // 【v364】把"窗口里那一项的字"一起送过去，引擎按文字定位
                    let expect = self.cand_src_text(disp);
                    dlog(&format!(
                        "space select hl={} sel={} n={} assoc={} expect={:?}",
                        disp, sel, n, assoc, expect
                    ));
                    let (resp, ok) = self.request_main(
                        TsfRequest::SelectCandidate {
                            sid,
                            index: sel as u32,
                            cand_gen: CAND_GEN.load(Ordering::SeqCst),
                            expect: expect.clone(),
                        }, sid, allow_replay);
                    let mut resp = resp;
                    if !ok {
                        // 【v340】先判断「引擎有没有其实已经选了」——回包丢了但选词生效
                        // 是最常见的一种（日志实录 pid=43348：select disp=20 214ms 超时，
                        // 引擎 preedit 已从 yijuexinglai 变成 xing lai，正文一个字没写）。
                        let prev = self.last_preedit.lock().unwrap_or_else(|e| e.into_inner()).clone();
                        if let Some(st) = self.recover_lost_select(sid, disp as usize, &prev) {
                            replay_clear();
                            trace_set(sid, Vec::new());
                            self.after_select(st);
                            return true;
                        }
                        // 【v338】确实没被处理：引擎抢锁慢（ReloadConfig 110~260ms）时
                        // 超时会让整次选词丢掉，立刻用新连接再要一次；
                        // 成功就把 fail_prefix 存下的重放计划作废，免得下一键重复送回字母。
                        let (r2, ok2) = self.request_batch(
                            &[TsfRequest::SelectCandidate {
                                sid,
                                index: sel as u32,
                                cand_gen: CAND_GEN.load(Ordering::SeqCst),
                                expect: expect.clone(),
                            }], false);
                        dlog(&format!(
                            "v338 space select retry ok={ok2} commit={:?} preedit={:?} composing={}",
                            r2.commit_text, r2.preedit, r2.composing
                        ));
                        if ok2 {
                            resp = r2;
                            replay_clear();
                            trace_set(sid, Vec::new());
                            self.need_daemon_reset.store(false, Ordering::SeqCst);
                        }
                    }
                    self.after_select(resp);
                    return true;
                }
                dlog("space: active but zero cand -> fall through to daemon");
            }
        }
        // 退格：仅组词中吞键；未组词必须放行给应用（否则正文里的字删不掉）
        //
        // 【v348】判据补一条「界面上真有拼音」（`last_preedit` 非空）。
        // 用户报障（2026-12-04）：「多个字已经上屏前几个，发现选错，按退格想回
        // 到候选重选，回不去」。部分选词后 `composing` 会被宿主的
        // OnCompositionTerminated 清掉、候选窗也可能被 v343 收掉，
        // `func_keys_active()` 全 false ⇒ 退格直接 pass-through，
        // 键跑到宿主那里删掉正文里刚上屏的汉字，候选永远回不来。
        // 而引擎侧其实还留着残余拼音，只要把这一键送过去，preedit 就会缩短、
        // 候选窗跟着回到上一个拼音状态 —— 这才是用户按退格的预期。
        if vkey == 0x08 {
            // 【v361】退格一切照旧：不做任何组合键扩展，Ctrl+退格也不拦。
            // 【v393】停用「退格整串回溯上一次上屏」（v349~v392）：该功能原本用于
            // 输入被窗口突然打断后撤回重选，但实测多次误伤正常退格（把已上屏的字
            // 删掉、把整串拼音塞回正文），用户 2026-12-25 明确要求先不要了。
            // 现在退格一律走常规路径：组词中删最后一个拼音字母，未组词放行给宿主删正文。
            // （原调用：`if self.try_undo_commit() { ... }`，函数保留但不再接入退格。）
            let live_preedit = !self
                .last_preedit
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty();
            if !self.func_keys_active() && !live_preedit {
                dlog("backspace pass-through (not composing, no preedit)");
                return false;
            }
            let (resp, _delivered) = self.request_main(TsfRequest::KeyDown {
                sid,
                vkey,
                ch,
                ctrl,
                shift,
                alt,
            }, sid, allow_replay);
            dlog(&format!(
                "backspace resp preedit={:?} composing={} handled={}",
                resp.preedit, resp.composing, resp.handled
            ));
            // 【v222】退格可能把常用语触发词删空 → 触发态要跟着更新
            self.phrase.store(resp.phrase, Ordering::SeqCst);
            // 【v357】纠错采样：一次有效退格算一次「打错后悔」
            if resp.handled {
                let mut c = CORR.lock().unwrap_or_else(|e| e.into_inner());
                c.backs += 1;
                if !resp.preedit.is_empty() {
                    c.typed = resp.preedit.replace(' ', "");
                }
            }
            if resp.composing || !resp.preedit.is_empty() {
                self.composing.store(true, Ordering::SeqCst);
                ANY_COMPOSING.store(true, Ordering::SeqCst);
                self.last_commit_ms.store(0, Ordering::SeqCst);
                self.sync_composition(&resp);
                return true;
            }
            self.clear_composition();
            // 【v209】daemon 说它手上根本没有拼音（handled=false）→ 这个退格不是
            // 我们的，必须放行给应用去删正文；在这里 return true 就是「删不掉」。
            if !resp.handled && !self.offline.load(Ordering::SeqCst) {
                dlog("backspace declined by daemon -> release to app");
                return false;
            }
            return true;
        }
        // 数字键 1-9：按下标选显示候选（译文已在候选列表内，无需映射）
        //
        // 【v222】常用语触发态（`phrase`）下**不本地选候选**：触发词本身就是数字时
        // （`152` → 手机号），下一个数字很可能是在续打更长的触发词，本地截成
        // SelectCandidate 会把它吃掉 —— 用户实测「存了手机号，按 1 出候选，
        // 再按 3（和触发词第二位不同）打不出东西」。此时放行到下面的通用
        // KeyDown 路径，由 daemon 决定续打 / 选候选 / 还原字面。
        if (0x31..=0x39).contains(&vkey)
            && !ctrl
            && !alt
            // 【v378】Shift+数字 是打符号（!@#…），不是选候选。以前这里只看
            // ctrl/alt，候选窗开着时 Shift+1 会被当成「选第 1 个」，符号根本
            // 打不出来 —— 用户报「Shift 加数字键出现的符号不对」的另一半。
            && !shift
            && !self.phrase.load(Ordering::SeqCst)
            && (self.func_keys_active()
                || (crate::lang_bar::SHARED_ASCII.load(Ordering::SeqCst)
                    && crate::config::setting_on("EnglishCandidate")
                    && !self
                        .last_preedit
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .is_empty()))
        {
            let n = (vkey - 0x30) as usize;
            let avail = self
                .cand
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .map(|cw| cw.state.lock().unwrap_or_else(|e| e.into_inner()).candidates.len())
                .unwrap_or(0);
            if avail == 0 {
                dlog("digit: active but zero cand -> fall through to daemon");
            } else if n > avail {
                // 【v346】窗里只有 avail 项，却按了第 n 个数字：以前会把越界下标发给
                // 引擎，引擎那条「越界回落首选」直接上屏第 1 项 —— 用户看到「我按 9，
                // 出来的是 1」。现在当作普通数字放行给 daemon，不硬选。
                dlog(&format!("digit {n} > cand {avail} -> fall through"));
            } else {
                let pos = if self.cand_expanded.load(Ordering::SeqCst) {
                    let cols = cfg.page_size.clamp(3, 9).max(1) as usize;
                    let row = self.cand_row.load(Ordering::SeqCst) as usize;
                    self.cand_col.store((n - 1) as u32, Ordering::SeqCst);
                    row * cols + (n - 1)
                } else {
                    self.cand_col.store((n - 1) as u32, Ordering::SeqCst);
                    n - 1
                };
                // 【v346】pos = 窗口里的第几项；sel = 引擎全表下标（翻页/展开滤模糊后不同）
                let sel = self.cand_src_index(pos);
                // 【v364】窗口里那一项的字
                let expect = self.cand_src_text(pos);
                let sid2 = cur_sid();
                let (resp0, ok) = self.request_batch(
                    &[TsfRequest::SelectCandidate {
                        sid: sid2,
                        index: sel as u32,
                        cand_gen: CAND_GEN.load(Ordering::SeqCst),
                        expect: expect.clone(),
                    }], false);
                // 【v338】与空格选词同一套超时兜底：超时就是「按了没反应」
                let mut resp = resp0;
                if !ok {
                    // 【v340】先判断「引擎是否其实已经选了」—— 回包丢了但选词生效
                    let prev = self.last_preedit.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    if let Some(st) = self.recover_lost_select(sid2, pos, &prev) {
                        replay_clear();
                        trace_set(sid2, Vec::new());
                        self.after_select(st);
                        dlog(&format!("select pos={pos} idx={sel}"));
                        return true;
                    }
                    let (r2, ok2) = self.request_batch(
                        &[TsfRequest::SelectCandidate {
                        sid: sid2,
                        index: sel as u32,
                        cand_gen: CAND_GEN.load(Ordering::SeqCst),
                        expect: expect.clone(),
                    }], false);
                    dlog(&format!(
                        "v338 digit select retry ok={ok2} commit={:?} preedit={:?}",
                        r2.commit_text, r2.preedit
                    ));
                    if ok2 {
                        resp = r2;
                        replay_clear();
                        trace_set(sid2, Vec::new());
                    }
                }
                self.after_select(resp);
                dlog(&format!("select pos={pos} idx={sel}"));
                return true;
            }
        }
        // 中文态纠偏：**只在本地值与上次推送值不同时**发（见 LAST_PUSHED_ASCII 注释）。
        // 正常打字时这里一次都不发，请求数从"每键 2 条"降到"每键 1 条"。
        if !crate::lang_bar::SHARED_ASCII.load(Ordering::SeqCst)
            && LAST_PUSHED_ASCII.swap(0, Ordering::SeqCst) != 0
        {
            let _ = self.request(TsfRequest::SetAsciiMode { sid: cur_sid(), ascii: false });
        }
        let hk_t1 = std::time::Instant::now();
        play_typing_sound();
        let (resp, delivered) = self.request_main(TsfRequest::KeyDown {
            sid,
            vkey,
            ch,
            ctrl,
            shift,
            alt,
        }, sid, allow_replay);
        dlog(&format!(
            "request KeyDown {}ms, total {}ms, handled={} ascii={} delivered={}",
            hk_t1.elapsed().as_millis(),
            hk_t0.elapsed().as_millis(),
            resp.handled,
            resp.ascii_mode,
            delivered
        ));
        // 【v357】纠错采样：用引擎回来的 preedit 当本次输入的真实拼音串。
        // 只记 handled 的键，超时/离线的响应里 preedit 是空的，会把现场抹掉。
        if resp.handled && !resp.preedit.is_empty() {
            let mut c = CORR.lock().unwrap_or_else(|e| e.into_inner());
            c.typed = resp.preedit.replace(' ', "");
        }
        // 【v222】同步常用语触发态：下一键若还是数字，据它决定本地选候选还是转发
        self.phrase.store(resp.phrase, Ordering::SeqCst);
        // 【v331】ascii 的**全局真源是 daemon**，不一致时以 daemon 为准回写本地。
        //
        // 为什么翻了这个方向（v330 还是「本地推给 daemon」）：宿主常常是**多进程**。
        // 2026-11-20 实测证据 —— 用户在 daa-desktop 里按 Ctrl+空格：
        //   · pid=48340 daa-desktop（顶层窗口所属，钩子装在这里）打出
        //     `hook Ctrl+Space -> ascii=true`，图标也变成 EN；
        //   · 真正吃键、真正出候选的是它的子进程 pid=30036 msedgewebview2
        //     （webview 里那个 TIP 实例），它本地 ascii 仍是 false，
        //     于是下一键照样按中文处理 —— 用户看到的就是"按了没反应"。
        // 钩子只能装在前台窗口所属的进程里，翻转的必然是父进程那份；
        // 只有把 daemon 当成跨进程的唯一真源，子进程下一键才会跟上。
        let daemon_ascii = resp.ascii_mode;
        // 【v380】回车链诊断：这一行 + OnTestKeyDown 的 ENTER 行能拼出完整链路
        // （认领了没送 OnKeyDown / 引擎没上屏 / 上屏了又漏给宿主）。
        if vkey == 0x0D {
            dlog(&format!(
                "ENTER: key handled={} commit={:?} preedit={:?} composing={} ascii={}",
                resp.handled, resp.commit_text, resp.preedit, resp.composing, resp.ascii_mode
            ));
        }
        // 【v379】中文标点状态同样以 daemon 为真源（Ctrl+. 广播到所有会话）
        if resp.punct_mode != PUNCT_MODE.load(Ordering::SeqCst) {
            PUNCT_MODE.store(resp.punct_mode, Ordering::SeqCst);
            dlog(&format!("adopt punct_mode {} from daemon", resp.punct_mode));
        }
        // 【v334】刚按窗口恢复过模式：这 400ms 内引擎回来的还是旧值（SetAsciiMode
        // 走独立后台连接，和首键有竞态），不许反向覆盖，否则"切回英文窗口第一键
        // 又变中文"。
        let just_restored = now_ms().saturating_sub(LAST_MODE_RESTORE_MS.load(Ordering::SeqCst)) < 400;
        if daemon_ascii != self.ascii_mode.load(Ordering::SeqCst) && !just_restored {
            self.ascii_mode.store(daemon_ascii, Ordering::SeqCst);
            crate::lang_bar::SHARED_ASCII.store(daemon_ascii, Ordering::SeqCst);
            dlog(&format!("adopt ascii {daemon_ascii} from daemon"));
            crate::lang_bar::refresh_text();
        }
        dlog(&format!("after set_ascii total {}ms", hk_t0.elapsed().as_millis()));
        if !resp.handled {
            // 【关键】超时/离线（offline=true）时 resp 是 default，其 committing_ended()
            // 恒为 true——若据此 clear_composition，会把正在组的词整个毁掉（daemon 其实
            // 已收到键并在处理），表现为"打字偶尔打不出中文"。离线时保留 composition 引用、
            // 下一键重连后 daemon 状态续接。
            // 【v331】daemon 报英文态且不在组词 ⇒ 这个字母本来就该进正文。
            // 上面刚把 daemon 的 ascii 采纳到本地；此时若还按老规则"字母一律吞掉"，
            // 多进程宿主里"父进程翻转 → 子进程第一键"那一下就会把用户第一个字母吃掉。
            if resp.ascii_mode && !resp.composing {
                dlog("letter pass (daemon ascii=true)");
                return false;
            }
            // 字母绝不放行（含离线）：放行会把 w 漏进正文
            if is_letter {
                dlog("letter eaten despite handled=false/offline");
                return true;
            }
            if self.offline.load(Ordering::SeqCst) {
                if self.composing.load(Ordering::SeqCst) {
                    dlog("offline while composing: swallow key (no pinyin leak)");
                    return true;
                }
                dlog("handle_key offline: pass non-letter");
                return false;
            }
            if resp.committing_ended() {
                self.clear_composition();
            }
            // 【v210】非字母放行诊断。Marvis 符号打不出那次：符号键在日志里只有
            // testkdown、没有 request KeyDown（msctf 因 OPENCLOSE 写失败把该线程
            // 按键路由 wedge 了，OnKeyDown 全程缺席）。放行前打一行，事后可区分
            // 「我们主动放行了」与「msctf 根本没送进来」。
            dlog(&format!(
                "sym pass vk=0x{vkey:X} ch={ch:?} ctrl={ctrl} shift={shift} alt={alt} offline={}",
                self.offline.load(Ordering::SeqCst)
            ));
            return false;
        }
        if !resp.commit_text.is_empty() {
            // 【v257】同 after_select：有候选就保留窗口，残余拼音也要能看到候选
            let keep_assoc = !resp.candidates.is_empty();
            self.rest_pending
                .store(!resp.preedit.is_empty(), Ordering::SeqCst);
            self.commit_text(resp.commit_text.clone(), keep_assoc);
            // 【v53 续打】部分选词（如 nizhidaoma 选「你」）后 daemon 仍返回
            // composing=true + 残余 preedit（"zhi dao ma"）。旧版提交完就 return，
            // 残余拼音要等下一个键才组词 → "按别的键突然冒出 zhidaoma 候选"。
            // 提交后立即续接残余组词，状态与 daemon 同步。
            if resp.composing || !resp.preedit.is_empty() {
                self.composing.store(true, Ordering::SeqCst);
                ANY_COMPOSING.store(true, Ordering::SeqCst);
                self.schedule_residual_sync(&resp);
            }
            return true;
        }
        if resp.composing {
            self.composing.store(true, Ordering::SeqCst);
            ANY_COMPOSING.store(true, Ordering::SeqCst);
            // 【v359】超长无候选护栏从 40 放宽到 64：v359 的自动重复防抖之后，
            // 正常长按不会再堆出长串；这条只兜真正卡键/乱码，别误伤。
            if resp.candidates.is_empty() && resp.preedit.chars().count() > 64 {
                self.clear_composition();
                let _ = self.request(TsfRequest::Reset { sid: cur_sid() });
                dlog(&format!(
                    "clear long garbage preedit (no cands) len={}",
                    resp.preedit.chars().count()
                ));
                return true;
            }
            // 【v244】这里原来先 `update_candidate_window` 再 `sync_composition`，
            // 而 sync 内部自己就会刷窗（含按真实 caret 坐标的二次修正）⇒ 每键多画一遍。
            // 只留 sync：它内部已覆盖「提交后 150ms 只刷窗不建编辑会话」的那条分支。
            self.sync_composition(&resp);
            return true;
        }
        if !resp.preedit.is_empty() {
            self.composing.store(true, Ordering::SeqCst);
            ANY_COMPOSING.store(true, Ordering::SeqCst);
            // 【v244】同上去重：sync_composition 内部已刷窗
            self.sync_composition(&resp);
            return true;
        }
        // 【联想 v249】联想态（候选非空、没有组词）：只刷新候选窗，别走下面的
        // `clear_composition` —— 那条路会把方向键/翻页键吞掉却什么都不画，
        // 用户看到的就是「窗口里挂着几个词，按方向键没反应」。
        if !resp.candidates.is_empty() {
            dlog(&format!("assoc-only key vk=0x{vkey:X} n={}", resp.candidates.len()));
            self.update_candidate_window(&resp);
            return true;
        }
        // 字母键在中文态必须吞掉：超时/空响应时放行会导致 w 漏进正文（ww）
        let is_letter = ch.is_ascii_alphabetic() && !ctrl && !alt;
        if is_letter {
            self.composing.store(true, Ordering::SeqCst);
            ANY_COMPOSING.store(true, Ordering::SeqCst);
            dlog("letter eaten at end");
            return true;
        }
        // 【v210】非字母走到这里 = daemon 声称 handled 但既没上屏也没留 preedit。
        // 与上面的 `sym pass` 成对出现，便于区分「放行」与「误吞」。
        dlog(&format!("sym eaten at end vk=0x{vkey:X} ch={ch:?}"));
        self.clear_composition();
        true
    }
}

/// 绾跨▼灞€閮ㄨ闂?self锛堝啓浼氳瘽闂寘鍐呮棤娉曟寔鏈?&self鈥斺€旂敤绾跨▼灞€閮ㄥ瓨鍌ㄤ紶鎸囬拡锛?
thread_local! {
    static CURRENT_TSF: Cell<usize> = const { Cell::new(0) };
}
fn set_current(ptr: *const DadaTsf_Impl) {
    CURRENT_TSF.with(|c| c.set(ptr as usize));
}
/// 鍙栧綋鍓?TSF 瀹炰緥锛圕URRENT_TSF 鏈缃椂杩斿洖 None锛?
fn current_tsf() -> Option<&'static DadaTsf_Impl> {
    CURRENT_TSF.with(|c| {
        if c.get() == 0 {
            None
        } else {
            Some(unsafe { &*(c.get() as *const DadaTsf_Impl) })
        }
    })
}
pub(crate) fn self_ctx() -> Option<ITfContext> {
    current_tsf().and_then(|tsf| tsf.focus_context.lock().unwrap_or_else(|e| e.into_inner()).clone())
}

/// 【v386】单例 UI 进程（dada_ui.exe）的手写结果上屏入口，由 TSF 线程消息窗的
/// wndproc 在收到 WM_COPYDATA 时调用（见 box_translate.rs::translate_wnd_proc）。
///
/// 只有「当前前台属于本进程（或本进程的父进程）」且「有焦点上下文」的宿主才真正
/// 上屏 —— 这样 UI 进程可以无脑群发所有宿主的消息窗，唯一对的那个接单。
/// 返回 true 表示已交给 commit_text（走与候选选词完全相同的上屏路径）。
pub fn commit_from_ui_bridge(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    if !foreground_is_ime_host() {
        return false;
    }
    if self_ctx().is_none() {
        return false;
    }
    match current_tsf() {
        Some(t) => {
            dlog(&format!("v386 ui bridge commit {:?}", text));
            t.commit_text(text.to_string(), false);
            true
        }
        None => false,
    }
}

/// 【v383】手写窗上屏入口：识别出的字走与候选选词**同一条** commit 路径。
///
/// 不做新的上屏实现——`commit_text` 已经处理了 composition 替换、选区兜底、
/// 自杀宽限戳这些坑；手写窗只是"文本从哪来"不同而已。
/// 返回 false 表示此刻没有活动的 TIP 实例（窗口线程据此记日志，不静默失败）。
pub fn commit_external_text(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    match current_tsf() {
        Some(t) => {
            t.commit_text(text.to_string(), false);
            true
        }
        None => false,
    }
}

/// 当前 TSF 实例的内部状态（box_translate 等兄弟模块用；字段均为 pub）。
pub(crate) fn current_dada() -> Option<&'static DadaTsf> {
    current_tsf().map(|tsf| &tsf.this)
}

/// 【v389】由消息窗口 wndproc（段言：translate_wnd_proc）在 TSF 线程消息循环里
/// 调用：对「当前线程的 TSF 实例」重跑一次 KeyEventSink 注册（含 Unadvise 清坑 +
/// 重试自愈），补上 ActivateEx 内联注册失败后无人修复的空窗。
pub(crate) fn heal_key_sink_posted() {
    match current_tsf() {
        Some(tsf) => {
            let tid = unsafe { GetCurrentThreadId() };
            dlog(&format!(
                "v389 heal_key_sink_posted tid={tid} cur_sink_tid={} has_sink={}",
                tsf.key_sink_thread.load(Ordering::SeqCst),
                tsf.key_sink.lock().unwrap_or_else(|e| e.into_inner()).is_some()
            ));
            tsf._register_key_sink();
        }
        None => dlog("v389 heal_key_sink_posted: current_tsf is None, skip"),
    }
}

/// 【v390】由消息窗口 wndproc 在 TSF 线程调用：处理「组词中按 Ctrl+Space」。
///
/// 钩子线程（caps_hook_proc）只负责发现按键并投递；真正的动作必须在 TSF 线程：
/// 组词中切英文要把当前拼音上屏（与 TSF 键路径 `Ctrl+Space -> EN, committed
/// pinyin` 同语义），再通知引擎 SetAsciiMode(true)、收起候选窗。
pub(crate) fn cspace_toggle_from_hook_posted() {
    let new_ascii = !crate::lang_bar::SHARED_ASCII.load(Ordering::SeqCst);
    let Some(tsf) = current_tsf() else {
        crate::lang_bar::SHARED_ASCII.store(new_ascii, Ordering::SeqCst);
        send_ascii_fire_and_forget(new_ascii);
        LAST_CSPACE_MS.store(now_ms(), Ordering::SeqCst);
        dlog(&format!(
            "v390 hook cspace (posted): no current_tsf -> ascii={new_ascii}"
        ));
        return;
    };
    let this = &tsf.this;
    let composing = this.composing.load(Ordering::SeqCst)
        || !this
            .last_preedit
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty();
    let mut committed: Option<String> = None;
    if composing {
        // 与 TSF 键路径一致：无论切中文还是英文，都先把未上屏内容（中文拼音或英文补全字母）提交上屏
        let r = this.request(TsfRequest::Commit { sid: cur_sid() });
        if !r.commit_text.is_empty() {
            committed = Some(r.commit_text.clone());
            this.commit_text(r.commit_text, false);
        } else {
            this.clear_composition();
        }
    }
    let _ = this.request(TsfRequest::SetAsciiMode {
        sid: cur_sid(),
        ascii: new_ascii,
    });
    this.set_ascii(new_ascii);
    // 与 TSF 键路径（OnTestKeyDown 的 Ctrl+Space 分支）保持一致：切完即清组词态
    this.composing.store(false, Ordering::SeqCst);
    ANY_COMPOSING.store(false, Ordering::SeqCst);
    this.game_forced_ascii.store(false, Ordering::SeqCst);
    LAST_CSPACE_MS.store(now_ms(), Ordering::SeqCst);
    dlog(&format!(
        "v390 hook cspace (posted) -> ascii={new_ascii} composing={composing} committed={committed:?}"
    ));
    crate::lang_bar::refresh_text();
}

/// 当前焦点 DocumentMgr 的身份（裸指针值，仅作身份比对，不调用）。
/// 三空格整框翻译用它做「焦点未变」复核：翻译耗时数秒，期间用户若切走
/// 焦点，向旧上下文写文本会改到别的应用——拿不到身份返回 0，调用方按
/// 「焦点已变」处理（安全侧）。
/// 【v395】消息窗定时器到点：把延迟的残余拼音写入文档（TSF 线程）。
pub(crate) fn run_pending_residual_sync() {
    let pending = PENDING_RESIDUAL.lock().unwrap_or_else(|e| e.into_inner()).take();
    let Some(p) = pending else { return };
    if p.resp.preedit.is_empty() {
        return;
    }
    let cur_doc = current_focus_doc_id();
    if p.doc_id != 0 && cur_doc != p.doc_id {
        dlog(&format!(
            "v395 deferred residual skipped: focus changed doc {:#x} -> {:#x}",
            p.doc_id, cur_doc
        ));
        return;
    }
    if let Some(tsf) = current_tsf() {
        dlog(&format!(
            "v395 deferred residual sync preedit={:?}",
            p.resp.preedit
        ));
        // 已避开提交同一键；清掉 150ms 合并保护，确保残余拼音这一下真的写入
        tsf.last_commit_ms.store(0, Ordering::SeqCst);
        tsf.sync_composition(&p.resp);
    }
}

pub(crate) fn current_focus_doc_id() -> u64 {
    let Some(t) = current_dada() else { return 0 };
    let tm = t
        .thread_mgr
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let Some(tm) = tm else { return 0 };
    match unsafe { tm.GetFocus() } {
        Ok(dm) => {
            use windows::core::Interface;
            windows::core::Interface::as_raw(&dm) as u64
        }
        Err(_) => 0,
    }
}
fn self_composing() -> bool {
    current_tsf().map(|tsf| tsf.composing.load(Ordering::SeqCst)).unwrap_or(false)
}

/// 鍝嶅簲鏄惁鎰忓懗鐫€缁勮瘝缁撴潫
trait RespExt {
    fn committing_ended(&self) -> bool;
}
impl RespExt for TsfResponse {
    fn committing_ended(&self) -> bool {
        !self.composing && self.preedit.is_empty() && self.commit_text.is_empty()
    }
}

// ============ ITfTextInputProcessorEx ============
/// DLL 版本横幅 —— **每次部署必改**，用于排查"到底加载了哪一版"。
///
/// 【为何必须在界面上可见】曾因注册表 HKCU/HKLM 两处指向不同版本，用户实际
/// 加载的是 4 版之前的旧 DLL，连续几轮修复"看起来无效"。当时只能靠 grep 日志
/// 反推，代价极大。现在本字符串同时：
///   1) 写进 dada_tsf.log 的 `ActivateEx ... ver=` 行（按 pid 可查具体进程）；
///   2) 显示在语言栏按钮的 tooltip 里（鼠标悬停即可肉眼确认）。
/// 有这两条，任何"改了没生效"都能 5 秒内定位是不是加载了旧 DLL。
pub const DLL_VERSION: &str = concat!("v410 · ", env!("DADA_BUILD_STAMP"));

impl ITfTextInputProcessorEx_Impl for DadaTsf_Impl {
    fn ActivateEx(&self, ptim: Ref<'_, ITfThreadMgr>, tid: u32, _dwflags: u32) -> Result<()> {
        dlog(&format!("ActivateEx client_id={} ver={}", tid, DLL_VERSION));
        // 【v341】SearchHost（任务栏搜索框）此前是「零 TSF 集成、按键直通」：
        // 当年在 msctf 里反复崩（v-early 注释），直接 return 了事。
        // 用户报「点搜索框打不了中文」—— 该进程里 DLL 其实是加载了的
        // （Get-Process 7104 模块表可见 dada_tsf.dll），只是 Activate 早退，
        // 按键走 handle_key 的 searchhost 分支原样透传，所以只能打出字母。
        // 现在改成「安全模式」：只装按键 + 组词 + 候选窗这条最小链路，
        // 语言栏 / 全局键盘钩子 / 游戏轮询 / 翻译消息窗一律不碰（当年最可能
        // 在 shell 进程里惹事的就是这些）。
        let sh = current_proc_name().map(|n| n.contains("searchhost")).unwrap_or(false);
        self.this.searchhost.store(sh, Ordering::SeqCst);
        if sh {
            dlog("v341 SearchHost 安全模式：只装按键/组词，跳过语言栏与全局钩子");
        }
        // 【v342】不再起 spawn_game_checker：它的结论（GAME_ACTIVE）只被 dead_code
        // 的 is_game_active() 读，游戏内输入早已交给引擎侧 game_ime。留着等于每个
        // 宿主进程养一个 5s 轮询线程 + 每 5s 一次 OpenProcess 查前台进程名。
        // 【v187】输入法激活时用系统键盘状态同步一次 CapsLock 本地 toggle：
        // 若用户在激活前就已开启 CapsLock，我们没收到过 0x14 事件，toggle 停在
        // false 会导致大写态不生效。仅初始化这一次，之后一律以事件流为准。
        // 【v342】激活时**不再**装全局钩子：那是每个宿主进程一份，十几个进程一起
        // 陪每个按键跑。改成「本进程拿到焦点/自己的键事件进来」时按需安装
        // （见 hook_install 与 OnSetFocus / OnTestKeyDown）。
        if !sh {
            init_caps_from_system();
        }
        // 【v330】激活态 + 预建消息窗口
        TIP_ACTIVE.store(true, Ordering::SeqCst);
        TIP_FOCUSED.store(true, Ordering::SeqCst);
        if !sh {
            crate::box_translate::prepare_msg_window();
            // 【v342】激活就代表「这个进程此刻在前台、随时会打字」，装一份钩子
            // （只为 Ctrl+Space 与 CapsLock 翻转；离开前台 3 个键内自动卸）。
            hook_install();
        }
        self.this.client_id.store(tid, Ordering::SeqCst);
        *self.this.thread_mgr.lock().unwrap_or_else(|e| e.into_inner()) = ptim.cloned();
        self._advise_all()
    }
}

// ============ ITfTextInputProcessor ============
impl ITfTextInputProcessor_Impl for DadaTsf_Impl {
    fn Activate(&self, ptim: Ref<'_, ITfThreadMgr>, tid: u32) -> Result<()> {
        dlog(&format!("Activate client_id={}", tid));
        // 【v341】SearchHost 安全模式，说明见 ActivateEx
        let sh = current_proc_name().map(|n| n.contains("searchhost")).unwrap_or(false);
        self.this.searchhost.store(sh, Ordering::SeqCst);
        if sh {
            dlog("v341 SearchHost 安全模式：只装按键/组词，跳过语言栏与全局钩子");
        } else {
            // 【v187】激活时同步一次系统 CapsLock 态（详见 init_caps_from_system）
            // 【v342】激活不装钩子，改按前台归属按需安装（见 hook_install）
            init_caps_from_system();
        }
        // 【v330】标记「本进程输入法已激活」：Ctrl+Space 钩子靠它判断该不该接管。
        TIP_ACTIVE.store(true, Ordering::SeqCst);
        TIP_FOCUSED.store(true, Ordering::SeqCst);
        // 消息窗口在 TSF 线程上预建一次，钩子线程才有地方投递语言栏重画。
        if !sh {
            crate::box_translate::prepare_msg_window();
            // 【v342】同 ActivateEx：激活即装一份，离开前台自动卸
            hook_install();
        }
        self.this.client_id.store(tid, Ordering::SeqCst);
        *self.this.thread_mgr.lock().unwrap_or_else(|e| e.into_inner()) = ptim.cloned();
        self._advise_all()
    }

    fn Deactivate(&self) -> Result<()> {
        dlog("Deactivate");
        // 【v342】停用（切到别的输入法）⇒ 钩子立刻卸掉，没必要再监听全局按键
        hook_uninstall();
        // 【v330】先撤激活态：Ctrl+Space 钩子的作用域闸门，晚一步就会在别的窗口
        // 抢键（停用后这个进程不该再吃任何 Ctrl+Space）。
        TIP_ACTIVE.store(false, Ordering::SeqCst);
        TIP_FOCUSED.store(false, Ordering::SeqCst);
        // 【v212】三空格翻译飞行中（读/在线翻译/替换）直接作废：焦点即将改变，
        // 替换阶段的焦点复核必失败；在此显式收尾，避免 stage 卡在非 0 挡住
        // 后续所有三连空格，同时销毁消息窗口（下一轮触发会重建）。
        crate::box_translate::shutdown_for_deactivate();
        if self.this.searchhost.load(Ordering::SeqCst) {
            return Ok(());
        }
        // 不再在 Deactivate 回调内注销 TSF sink(UnadviseSink/UnadviseKeyEventSink)：
        // Chromium 对 TSF 回调内重入有硬性检查 -> fail fast 0xc0000409。
        // sink 注册保留到进程退出(DllMain)统一清理；此处只做本地状态清理。
        if let Some(cw) = self.this.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = cw.hide();
        }
        *self.this.composition.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.this.composing.store(false, Ordering::SeqCst);
        ANY_COMPOSING.store(false, Ordering::SeqCst);
        // 【v71 weasel 式停用】Deactivate 时主动 UnadviseKeyEventSink 清掉 msctf
        // 侧注册，下次激活由焦点回调干净重 Advise。v70 实测：三种策略（不重挂/
        // 重挂 FAIL/heal 重挂 ok）下 msctf 在 Deactivate→Activate 循环后都停止
        // 路由按键——必须走标准生命周期注销。Chromium 宿主（含豆包）回调内调
        // TSF API 触发重入 fail fast 0xc0000409，跳过。
        let pn = current_proc_name().unwrap_or_default().to_ascii_lowercase();
        let chromium = pn.contains("chrome") || pn.contains("msedge")
            || pn.contains("doubao") || pn.contains("aimao") || pn.contains("coze");
        if !chromium {
            unsafe {
                let tm = self.this.thread_mgr.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if let Some(tm) = tm {
                    if let Ok(ksm) = tm.cast::<ITfKeystrokeMgr>() {
                        let cid = self.this.client_id.load(Ordering::SeqCst);
                        match ksm.UnadviseKeyEventSink(cid) {
                            Ok(()) => dlog("Deactivate UnadviseKeyEventSink ok"),
                            Err(e) => dlog(&format!("Deactivate UnadviseKeyEventSink FAIL {:?}", e)),
                        }
                    }
                }
            }
        }
        *self.this.key_sink.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.this.key_sink_thread.store(0, Ordering::SeqCst);
        // 【v77】语言栏 deactivate 走进程级引用计数，归 0 才真正 RemoveItem。
        if !chromium {
            let tm_lb = self.this.thread_mgr.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(tm_lb) = tm_lb {
                crate::lang_bar::deactivate(&tm_lb);
            }
        }
        Ok(())
    }
}

// ============ 鍐呴儴杈呭姪 ============
impl DadaTsf_Impl {
    /// 获取具体 sink 接口指针（AdviseSink 用）。
    ///
    /// 根因修复：之前把 identity（IInspectable 布局）指针传给 AdviseSink，msctf 直接按
    /// 目标接口的 vtable 槽位分发回调——sink 接口第 3 个方法（槽位 3）恰好落在 IInspectable
    /// 前缀的 GetIids 桩上（ITfThreadMgrEventSink::OnInitThreadFocus /
    /// ITfThreadFocusSink::OnGetThreadFocus / ITfTextEditSink::EndEdit 都是槽位 3），
    /// 桩把调用方的出参当 count/values 写 → 宿主 c0000005（崩溃 RVA 恒 0x83cf 即此桩）。
    /// 正确：每个 IID 传各自接口的指针，由 per-interface vtable 承接槽位 3+。
    fn this_sink<I>(&self) -> I
    where
        I: Interface,
        DadaTsf_Impl: windows::core::ComObjectInterface<I>,
    {
        let com = self.to_object();
        com.to_interface::<I>()
    }

    /// 娉ㄥ唽鍏ㄩ儴 sink
    fn _advise_all(&self) -> Result<()> {
    unsafe {
        let tm = self.this.thread_mgr.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(tm) = tm else { return Ok(()) };

        // 淇濆瓨鎸囬拡渚涚紪杈戜細璇濆洖璋冧娇鐢?
        set_current(self as *const _);
        let _ = self._init_context();
        // 婵€娲绘椂閲嶇疆 daemon 浼氳瘽锛坉aemon 闀块┗锛岃法杩涚▼鍏辩敤 sid=0锛屼笉閲嶇疆浼氭畫鐣欐嫾闊崇姸鎬侊級
        // (切换瞬间同步 daemon 通信已移除：避免阻塞 msctf 回调导致宿主崩溃)

        // ITfThreadMgrEventSink
        if let Ok(src) = tm.cast::<ITfSource>() {
            let punk = self.this_sink::<ITfThreadMgrEventSink>();
            match src.AdviseSink(&ITfThreadMgrEventSink::IID, &punk) {
                Ok(cookie) => {
                    self.this.tme_sink_cookie.set(cookie);
                    dlog("advise ThreadMgrEventSink ok");
                }
                Err(e) => dlog(&format!("advise ThreadMgrEventSink FAIL {:?}", e)),
            }
        } else {
            dlog("cast ITfSource FAIL (tme)");
        }
        // ITfKeyEventSink 涓嶈兘鍦?ActivateEx 璋冪敤鏍堝唴娉ㄥ唽锛圱SF 鎸侀攣 鈫?TF_E_LOCKED 0x80040202锛夛紝
        // 绉诲埌 OnSetFocus锛堝紓姝ュ洖璋冿級閲屾敞鍐屻€傝 _register_key_sink銆?
        // ITfThreadFocusSink
        if let Ok(src) = tm.cast::<ITfSource>() {
            let punk = self.this_sink::<ITfThreadFocusSink>();
            match src.AdviseSink(&ITfThreadFocusSink::IID, &punk) {
                Ok(cookie) => {
                    self.this.thread_focus_cookie.set(cookie);
                    dlog("advise ThreadFocusSink ok");
                }
                Err(e) => dlog(&format!("advise ThreadFocusSink FAIL {:?}", e)),
            }
        }
        // 当前焦点 context
        let _ = self._init_context();
        // 【v76】预创建候选窗：首键前让窗口线程就绪。首键 update 时若 hwnd
        // 未发布，WM_UPDATE 被直接丢弃（"第一次按键无候选窗"根因）。
        {
            let mut g = self.this.cand.lock().unwrap_or_else(|e| e.into_inner());
            if g.is_none() {
                *g = Some(CandidateWindow::new());
            }
        }
        // 【v77】语言栏进程级引用计数（模块内部判断首实例/末实例）：
        // 多实例对同一 GUID 的 AddItem/RemoveItem 互相打架是按钮消失根因。
        // 【v341】SearchHost 跳过语言栏 —— shell 进程里画语言栏按钮当年就是崩溃嫌疑点。
        if !self.this.searchhost.load(Ordering::SeqCst) {
            let cid = self.this.client_id.load(Ordering::SeqCst);
            let tm_cur = self.this.thread_mgr.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(tm_cur) = tm_cur {
                crate::lang_bar::activate(&tm_cur, cid);
            }
        }
        // v106 ReloadConfig
        // 【v341】SearchHost 跳过：这是激活栈里的**同步 TCP**，shell 进程里阻塞
        // msctf 回调没有好处（配置在首次按键时照样会拉）。
        if !self.this.searchhost.load(Ordering::SeqCst) {
            let _ = self.request(TsfRequest::ReloadConfig);
            dlog("sent ReloadConfig to daemon");
        }
        // 【v72 weasel 式内联注册】ActivateEx 栈内直接注册 KeyEventSink。
        // 【v391】不再以 `key_sink_thread == 当前线程` 短路：Deactivate 之后、
        // 下一次 ActivateEx 之前，宿主常会先发 OnSetFocus；旧代码会在未激活态
        // 把 key sink 挂上并记下线程号，等真正 ActivateEx 时误以为“已注册”跳过，
        // 但 msctf 的按键路由在激活时已重置——表现就是「第一次打不了字，切一轮
        // 输入法回来才能打」。激活后无条件重新确保注册。
        self._advise_key_sink_after_activate("ActivateEx");
        Ok(())
    }
    }

    fn _unadvise_all(&self) {
    unsafe {
        let tm = self.this.thread_mgr.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(tm) = tm {
            if let Ok(src) = tm.cast::<ITfSource>() {
                let _ = src.UnadviseSink(self.this.tme_sink_cookie.get());
                let _ = src.UnadviseSink(self.this.key_sink_cookie.get());
                let _ = src.UnadviseSink(self.this.thread_focus_cookie.get());
            }
            // 反注册 KeyEventSink：切换输入法（win+space）时若不清理，
            // msctf 在 Deactivate 后仍持有 sink（owner 悬垂）→ 访问违例宿主闪退
            let tid = self.this.key_sink_thread.load(Ordering::SeqCst);
            if tid != 0 {
                if let Ok(ksm) = tm.cast::<ITfKeystrokeMgr>() {
                    let _ = ksm.UnadviseKeyEventSink(tid);
                }
            }
        }
        *self.this.key_sink.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.this.key_sink_thread.store(0, Ordering::SeqCst);
        self._unadvise_context();
        // 【v304】只收窗、**不销毁**候选窗：窗口是进程级单例（cand_window::slot），
        // 切输入法/失活时保留线程与窗口对象，下次激活直接复用；销毁只发生在
        // DLL 卸载（bg_threads 统一 stop）。
        if let Some(cw) = self.this.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            cw.hide_now();
        }
        *self.this.composition.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.this.composing.store(false, Ordering::SeqCst);
        ANY_COMPOSING.store(false, Ordering::SeqCst);
    }
    }

    /// 【v391】激活后强制确保 KeyEventSink 注册在当前 UI 线程上。
    ///
    /// 旧实现会在 ActivateEx 栈内检查 `key_sink_thread == 当前线程` 来跳过注册。
    /// 但 Deactivate 后、下一次 ActivateEx 之前，宿主常先发一次 OnSetFocus，
    /// `_register_key_sink()` 会在**尚未激活**时把 sink 挂上并记下线程号；
    /// 等真正 ActivateEx 到来时旧代码误判“已注册”直接跳过，而 msctf 的按键
    /// 路由在激活时已经重置。用户看到的就是「第一次打不了字，切一轮输入法回来
    /// 才能打」。这里在激活栈内不再短路：先清掉旧注册，再向当前线程重新注册。
    fn _advise_key_sink_after_activate(&self, why: &str) {
    unsafe {
        let tm = self.this.thread_mgr.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(tm) = tm else {
            dlog(&format!("v391 {why}: no thread_mgr, skip key sink"));
            return;
        };
        let Ok(ksm) = tm.cast::<ITfKeystrokeMgr>() else {
            dlog(&format!("v391 {why}: cast ITfKeystrokeMgr FAIL"));
            return;
        };
        let cur_tid = GetCurrentThreadId();
        let cid = self.this.client_id.load(Ordering::SeqCst);
        // 先取走旧 sink 对象，保证 Unadvise 前它仍活着；否则 msctf 可能还持有
        // 旧指针时对象已经被 Drop。
        let old_sink = self.this.key_sink.lock().unwrap_or_else(|e| e.into_inner()).take();
        if old_sink.is_some() {
            let _ = ksm.UnadviseKeyEventSink(cid);
        }
        let ks: windows::core::ComObject<KeyEventSink> = KeyEventSink {
            owner: self as *const DadaTsf_Impl,
        }
        .into();
        let sink: ITfKeyEventSink = ks.to_interface();
        match ksm.AdviseKeyEventSink(cid, &sink, true) {
            Ok(()) => {
                *self.this.key_sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(ks);
                self.this.key_sink_thread.store(cur_tid, Ordering::SeqCst);
                dlog(&format!("v391 {why}: advise KeyEventSink ok after activate (tid={cur_tid})"));
            }
            Err(e) => {
                // Deactivate 时故意不 Unadvise（规避 Chromium 重入崩溃）会留下
                // msctf 侧旧注册，或上一条激活路径有残留：清坑后重试一次。
                dlog(&format!("v391 {why}: advise KeyEventSink FAIL {:?}, heal: Unadvise+retry", e));
                let _ = ksm.UnadviseKeyEventSink(cid);
                match ksm.AdviseKeyEventSink(cid, &sink, true) {
                    Ok(()) => {
                        *self.this.key_sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(ks);
                        self.this.key_sink_thread.store(cur_tid, Ordering::SeqCst);
                        dlog(&format!("v391 {why}: advise KeyEventSink ok after heal (tid={cur_tid})"));
                    }
                    Err(e2) => {
                        self.this.key_sink_thread.store(0, Ordering::SeqCst);
                        dlog(&format!("v391 {why}: advise KeyEventSink FAIL2 {:?}", e2));
                        if crate::box_translate::post_heal_key_sink() {
                            dlog(&format!("v391 {why}: posted heal_key_sink"));
                        } else {
                            dlog(&format!("v391 {why}: post_heal_key_sink skipped (msg window missing)"));
                        }
                    }
                }
            }
        }
        drop(old_sink);
    }
    }

    /// 娉ㄥ唽 KeyEventSink锛堝繀椤荤敤 ITfKeystrokeMgr::AdviseKeyEventSink锛?
    /// ITfSource::AdviseSink 涓嶆敮鎸佽 IID 鈫?TF_E_NOOBJECT 0x80040202锛?
    fn _register_key_sink(&self) {
    unsafe {
        // 【v391】未激活态（Deactivate 之后、下次 ActivateEx 之前）宿主仍可能
        // 发 OnSetFocus；此时挂上的 sink 不参与下一次激活后的按键路由，还会把
        // key_sink_thread 写脏，导致 ActivateEx 误跳过注册。激活态才允许挂。
        if !TIP_ACTIVE.load(Ordering::SeqCst) {
            dlog("v391 _register_key_sink skipped: TIP not active (wait ActivateEx)");
            return;
        }
        // 绾跨▼鎰熺煡锛欼TfKeystrokeMgr 鏄嚎绋嬪璞★紝鎸夐敭鍙矾鐢卞埌"鐒︾偣绾跨▼"娉ㄥ唽鐨?sink銆?
        // 鍚岀嚎绋嬪凡娉ㄥ唽鍒欒烦杩囷紱绾跨▼鐒︾偣鍙樺寲锛圤nSetThreadFocus锛夋椂鍦ㄦ柊绾跨▼閲嶆柊娉ㄥ唽銆?
        let cur_tid = GetCurrentThreadId();
        if self.this.key_sink_thread.load(Ordering::SeqCst) == cur_tid {
            return;
        }
        // 单 sink 保证：已注册过则跳过（防多 sink 悬垂导致 msctf 崩溃）
        if self.this.key_sink.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            return;
        }
        let tm = self.this.thread_mgr.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(tm) = tm else { return };
        let ks: windows::core::ComObject<KeyEventSink> = KeyEventSink {
            owner: self as *const DadaTsf_Impl,
        }
        .into();
        match tm.cast::<ITfKeystrokeMgr>() {
            Ok(ksm) => {
                let sink: ITfKeyEventSink = ks.to_interface();
                let cid = self.this.client_id.load(Ordering::SeqCst);
                match ksm.AdviseKeyEventSink(cid, &sink, true) {
                    Ok(()) => {
                        *self.this.key_sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(ks);
                        self.this.key_sink_thread.store(cur_tid, Ordering::SeqCst);
                        dlog(&format!("advise KeyEventSink ok (tid={})", cur_tid));
                    }
                    Err(e) => {
                        // 【v68 自愈】msctf 侧残留旧注册占坑（Deactivate 不做
                        // UnadviseKeyEventSink——规避 Chromium 重入崩溃），重 Advise
                        // 撞 CONNECT_E_ADVISELIMIT 0x80040201 → 按键永久透传。
                        // 此处处于焦点回调栈（非 Activate/Deactivate 栈），先
                        // Unadvise 清坑再重试一次，无 Chromium 重入风险。
                        dlog(&format!("AdviseKeyEventSink FAIL {:?}, heal: Unadvise+retry", e));
                        let _ = ksm.UnadviseKeyEventSink(cid);
                        match ksm.AdviseKeyEventSink(cid, &sink, true) {
                            Ok(()) => {
                                *self.this.key_sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(ks);
                                self.this.key_sink_thread.store(cur_tid, Ordering::SeqCst);
                                dlog(&format!("advise KeyEventSink ok after heal (tid={})", cur_tid));
                            }
                            Err(e2) => dlog(&format!("AdviseKeyEventSink FAIL2 {:?}", e2)),
                        }
                    }
                }
            }
            Err(e) => dlog(&format!("cast ITfKeystrokeMgr FAIL {:?}", e)),
        }
    }
    }

    /// 在给定 context 上注册 TextEditSink（不做任何 `GetFocus` 推断）。
    fn _advise_ctx(&self, ctx: &ITfContext) -> Result<()> {
    unsafe {
        if let Ok(src) = ctx.cast::<ITfSource>() {
            let punk = self.this_sink::<ITfTextEditSink>();
            if let Ok(cookie) = src.AdviseSink(&ITfTextEditSink::IID, &punk) {
                self.this.input_edit_cookie.set(cookie);
            }
        }
        Ok(())
    }
    }

    fn _init_context(&self) -> Result<()> {
    unsafe {
        let tm = self.this.thread_mgr.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(tm) = tm else { return Ok(()) };
        let doc = tm.GetFocus()?;
        let ctx = doc.GetTop()?;
        *self.this.focus_context.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx.clone());
        // 娉ㄥ唽 TextEditSink + TextLayoutSink
        if let Ok(src) = ctx.cast::<ITfSource>() {
            let punk = self.this_sink::<ITfTextEditSink>();
            if let Ok(cookie) = src.AdviseSink(&ITfTextEditSink::IID, &punk) {
                self.this.input_edit_cookie.set(cookie);
            }
            // TextLayoutSink 不再注册：候选窗鼠标定位，无需布局回调（减少 TSF 回调风暴）
        }
        Ok(())
    }
    }

    fn _unadvise_context(&self) {
    unsafe {
        if let Some(ctx) = self.this.focus_context.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            if let Ok(src) = ctx.cast::<ITfSource>() {
                let _ = src.UnadviseSink(self.this.input_edit_cookie.get());
                let _ = src.UnadviseSink(self.this.layout_cookie.get());
            }
        }
        self.this.input_edit_cookie.set(0);
        self.this.layout_cookie.set(0);
    }
    }
}

// ============ ITfThreadMgrEventSink ============
impl ITfThreadMgrEventSink_Impl for DadaTsf_Impl {
    fn OnSetFocus(
        &self,
        pdimfocus: Ref<'_, ITfDocumentMgr>,
        _pdimprevfocus: Ref<'_, ITfDocumentMgr>,
    ) -> Result<()> {
        // 【v342】本进程的文档拿到焦点 ⇒ 这个进程可能马上要打字，把全局钩子装上。
        // 只装这一份；别的进程在前台时它们的钩子会在几个键内自己卸掉。
        TIP_FOCUSED.store(true, Ordering::SeqCst);
        if !self.this.searchhost.load(Ordering::SeqCst) {
            hook_install();
        }
        // 鐒︾偣鏂囨。鍙樺寲锛氳縼绉?context sink
        let new_ctx = pdimfocus.cloned().and_then(|d| unsafe { d.GetTop().ok() });
        let old = self.this.focus_context.lock().unwrap_or_else(|e| e.into_inner()).clone();
        // 【v273】宿主刚杀掉组词时，**不要**把 focus_context 换成它给的新 context。
        //
        // 实测（Edge/Chromium，`_cef_one.py G/K`）：Chromium 在组词空闲后自己
        // EndComposition，紧接着连发 3 次 OnSetFocus，`GetTop()` 返回的是**另一个**
        // context（指针从 `0x…5af0` 变成 `0x…54a0`）。切到这个新 context 之后，
        // `RequestEditSession` 一律返回 S_OK，但 `DoEditSession` **再也不会被调用**
        // —— 该文档从此完全写不进去（打 nihao 连候选都不显示、空格不提交）。
        // 而同一个 DocumentMgr 上的旧 context 一直是能写的。
        // 所以：只要**文档没换**且刚被宿主杀过组词，就继续用旧 context。
        let now0 = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let new_doc_raw = pdimfocus.as_ref().map(|d| d.as_raw() as usize as u64).unwrap_or(0);
        let prev_doc_raw = self.this.focus_doc_id.load(Ordering::SeqCst);
        let same_doc0 = prev_doc_raw != 0 && prev_doc_raw == new_doc_raw;
        // 【v273】正在组词时**一律不换 context**。
        //
        // Chromium 会在同一个编辑面上换 DocumentMgr / top context（实测打字期间
        // 就来了一次 `doc changed`，把它给的新 context 记为 54a0）。而那个新
        // context 是**拒收一切编辑会话**的：`RequestEditSession` 返回 S_OK，
        // `DoEditSession` 永不执行，文档从此写不进去（打 nihao 没候选、空格不提交）。
        // 手上正在用的那个旧 context 一直能写 —— 所以组词期间不给它换。
        let composing_now = self.this.composing.load(Ordering::SeqCst);
        let killed1 = self.this.term_killed_ms.load(Ordering::SeqCst);
        let just_killed1 = killed1 > 0 && now0.saturating_sub(killed1) < 3000;
        // 只在「宿主刚杀掉组词」这段时间里咬住旧 context；其余时候照常跟着
        // 宿主给的新 context 走（`refresh_focus_context` 每键还会用 pic 校正）。
        // 一直咬住会有反效果：一旦咬到的是失效对象就再也换不掉（实测 E 用例
        // 从「你好」退化成「你hao」）。
        let keep_old_ctx = composing_now && just_killed1 && old.is_some() && new_ctx.is_some();
        if keep_old_ctx {
            dlog(&format!(
                "OnSetFocus: composing, ctx ptr {:x}->{:x} -> keep OLD context (new one refuses edits, same_doc={same_doc0})",
                old.as_ref().map(|c| windows::core::Interface::as_raw(c) as usize).unwrap_or(0),
                new_ctx.as_ref().map(|c| windows::core::Interface::as_raw(c) as usize).unwrap_or(0),
            ));
            let _ = now0;
        } else {
            *self.this.focus_context.lock().unwrap_or_else(|e| e.into_inner()) = new_ctx.clone();
        }
        if old.is_some() && new_ctx.is_some() && !keep_old_ctx {
            self._unadvise_context();
        }
        // 【v268】文档真的换了 ⇒ 必须在新 context 上重新注册 TextEditSink。
        //
        // 实测（Edge/Chromium，`_cef_one.py I`）：context 指针从
        // `0x…5b30` 换成 `0x…5450` 之后，该进程**所有编辑会话都返回 S_OK 却
        // 永不执行**（`edit session REQ ctx=0x…5450` 后面没有一行
        // `DoEditSession ENTER`）。正文表现就是打三段丢最后两段。
        // 没在新 context 上 Advise 过 sink 时，Chromium 直接拒写。
        //
        // 旧代码把 `_init_context()` 整个注释掉了（担心回调内调 TSF API 触发
        // Chromium 重入 fail fast）。但日志证明"不 init"是必坏 —— 而 `GetFocus`
        // 在 OnSetFocus 内部其实是标准用法（Weasel 同款），先试回来。
        if old.is_some() && new_ctx.is_some() && !keep_old_ctx {
            // 【v273】用**本事件带来的** context 注册 sink，绝不 `_init_context()`。
            // `_init_context()` 内部重新 `GetFocus().GetTop()`，拿到的又可能是
            // 那个"sink 注册得进去、编辑会话却永不执行"的新 context
            //（实测：本事件给的是 5af0，GetTop 给的是 54a0，切过去必死）。
            match self._advise_ctx(new_ctx.as_ref().unwrap()) {
                Ok(_) => dlog("OnSetFocus -> advise sinks on new ctx ok"),
                Err(e) => dlog(&format!("OnSetFocus -> advise sinks FAILED {e:?}")),
            }
        }
        // 不再在 OnSetFocus 回调内 _init_context：
        // TSF 事件回调内调用 TSF API(GetFocus/AdviseSink) 会触发 Chromium
        // 的重入检查(fail fast 0xc0000409)。TextEditSink/TextLayoutSink 的注册
        // 移到按键路径之外，候选窗定位改用窗口/光标位置推断。
        let _ = new_ctx;
        // KeyEventSink 鍦ㄦ寮傛鍥炶皟娉ㄥ唽锛圓ctivateEx 鍐呮敞鍐屼細 TF_E_LOCKED锛?
        self._register_key_sink();
        {
            let tm = self.this.thread_mgr.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(tm) = tm {
                let cid = self.this.client_id.load(Ordering::SeqCst);
                crate::lang_bar::reshow_for_focus(&tm, cid);
            }
        }
        // 鐒︾偣鍒囨崲鏃堕噸缃?daemon 浼氳瘽锛堥伩鍏嶈緭鍏ユ鍒囨崲鍚庢畫鐣欐嫾闊筹級
        // (切换瞬间同步 daemon 通信已移除：避免阻塞 msctf 回调导致宿主崩溃)
        // 娓告垙妯″紡锛氫笉鍦?UI 绾跨▼鍋氳繘绋嬫煡璇紙OpenProcess 鍙兘闃诲瀵艰嚧鍗℃锛夛紝
        // 鐢?handle_key 鍦ㄦ寜閿椂鎯版€ф娴嬶紙甯﹁妭娴佺紦瀛橈級銆?
        // 【窗口切换残留】用 DocumentMgr 身份判断是否真正换窗/换文档（QQ 弹窗
        // 往往还是同一文档，300ms 时限不够——Alt+Tab 可以快于 300ms）。
        // 换文档：丢弃组词 + 下一键 Reset 共享会话，绝不在新窗写入上窗残留。
        {
            let new_id = pdimfocus
                .as_ref()
                .map(|d| d.as_raw() as usize as u64)
                .unwrap_or(0);
            let old_id = self.this.focus_doc_id.swap(new_id, Ordering::SeqCst);
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let lost = self.this.focus_lost_ms.load(Ordering::SeqCst);
            // 【v368】刚失焦又马上回来 ⇒ 伪换文档，不能清状态。
            //
            // 实测（Win11 记事本 / RichEditD2DPT）：用户点一下任务栏、再点回
            // 记事本正文，宿主会换出一个**新的 DocumentMgr 对象**，指针必然
            // 不同；旧判定据此认定「换了文档」→ 走 abandon_for_new_doc，
            // 把候选窗 hide、caret 归零、preedit 清空，用户看到的就是
            // 「点一下，输入状态没了」。
            //
            // 1.5s 内回来一律按「还是那个文档」处理。安全性由 CURRENT_WIN
            // 的窗口归属检查兜底（换窗口后写入会被拒绝），不会把字写错地方。
            let quick_back = lost > 0 && now.saturating_sub(lost) < 1500;
            let doc_changed =
                old_id != 0 && new_id != 0 && old_id != new_id && !quick_back;
            let flicker = lost > 0 && now.saturating_sub(lost) < 300;
            // 【v257】同文档 + 从未收到过线程失焦 ⇒ 这是宿主**重复发的**
            // OnSetFocus，不是真的切换焦点。
            //
            // 实测（Edge/Chromium，`_cef_one.py E`）：打 nihao → 数字选「你」
            //（引擎返回 commit="你" preedit="hao"）→ 888ms 后突然来一发
            // OnSetFocus，此时 `pdimfocus` 与上次**同一个 DocumentMgr**
            //（所以 doc_changed=false）、`focus_lost_ms` 仍是 0（Chromium 压根
            // 没发 OnKillThreadFocus）。旧代码据此判定 "real switch" →
            // clear_composition：
            //   · composing 被清 false ⇒ 紧接着的数字键/空格被放行给应用
            //   · focus_context 被提前置 None ⇒ `edit session SKIPPED`
            //   · 文档里那截 `hao` 的 composition 再没人 End ⇒ 固化成正文
            // 用户看到的就是「输出多个拼音」。
            //
            // 同文档 + 没真的失焦过，就不可能"切走了"，保留组词是唯一正确的选择。
            let never_lost = lost == 0;
            let same_doc = old_id != 0 && old_id == new_id;
            // 【v263】宿主刚杀掉组词（拼音还留在文档里等着提交时核实删除）：
            // 这一串 OnSetFocus 是连锁反应，清状态会让用户彻底无法收尾。
            let killed = self.this.term_killed_ms.load(Ordering::SeqCst);
            let just_killed = killed > 0 && now.saturating_sub(killed) < 1500;
            if just_killed {
                dlog("OnSetFocus right after host killed composition -> keep state");
            } else if doc_changed {
                // 【v333】换文档：先把当前组词现场存下来（回到原文档时原地重建），
                // 再硬放弃 —— 绝不往新文档写任何东西。
                let parked = self.this.park_for_switch(old_id);
                self.this.abandon_for_new_doc();
                if parked {
                    dlog("OnSetFocus doc changed -> parked for resume + abandon");
                } else {
                    // 回到的正是刚才存下现场的那个**窗口** ⇒ 原地恢复
                    self.this.try_resume(fg_hwnd_key());
                    dlog("OnSetFocus doc changed -> abandon");
                }
                // 【v336】没存下现场（宿主早已终止组词）也照样恢复：靠 last_resp
                self.this.resume_from_hint(fg_hwnd_key());
            } else if self.this.composing.load(Ordering::SeqCst) && !(flicker || (same_doc && never_lost)) {
                // 【v333】同文档但确实失焦过（>300ms）：这就是「打字途中被弹窗抢焦点」。
                // 旧行为是 clear_composition，拼音直接没了、用户得重打。
                // 现在：存现场 → 本地清干净 → 立刻按现场重建（一个编辑会话，
                // sync_composition 内部会先核实左侧那段拼音再整体替换，不会重复）。
                //
                // 【v377】但「立刻按现场重建」只在前台**还是本进程**时做。
                //
                // 用户 2026-12-07 在 QQ（NT / Electron-Chromium）打 renshou 被弹窗
                // 抢焦点：旧逻辑 park 之后马上 try_resume → sync_composition 把
                // "ren shou" 写回文档 → 宿主 OnCompositionTerminated 杀掉组词并把
                // 拼音固化成普通文本 → 这个输入上下文进入「只回 S_OK、永不执行
                // 编辑」的死状态。之后选「人」：引擎回了 commit="人"，日志里却
                // 一次 DoEditSession 都没有 —— 字根本没进文档；再选「兽」才写进去
                // ⇒ 正文留下 `ren shou兽`。
                //
                // 只要在**前台已经是别的进程**（弹窗/别的窗口）时不写文档，这条链
                // 就断在第一步。现场已经存进 `resume`：用户点回输入框会走下面的
                // else 分支恢复，直接按键则由 handle_key 入口的 v333 兜底恢复。
                let fg_ours = {
                    let h = unsafe { GetForegroundWindow() };
                    if h.0.is_null() {
                        true
                    } else {
                        let mut fgpid = 0u32;
                        let _ = unsafe { GetWindowThreadProcessId(h, Some(&mut fgpid)) };
                        fgpid == 0 || fgpid == std::process::id()
                    }
                };
                if self.this.park_for_switch(new_id) {
                    if fg_ours {
                        dlog("OnSetFocus real switch -> park + resume composition");
                        self.this.try_resume(fg_hwnd_key());
                    } else {
                        dlog("OnSetFocus real switch -> park only (foreground is another process, defer resume)");
                    }
                } else {
                    self.this.clear_composition();
                    dlog("OnSetFocus real switch -> clear composition");
                }
                if fg_ours {
                    self.this.resume_from_hint(fg_hwnd_key());
                }
            } else if self.this.composing.load(Ordering::SeqCst) {
                dlog(if same_doc && never_lost {
                    "OnSetFocus same doc (never lost) -> keep composition"
                } else {
                    "OnSetFocus flicker -> keep composition"
                });
            } else {
                // 焦点回到某个窗口、手上又没有组词：若这正是刚才被抢走焦点的那个
                // 窗口，把存下的拼音 + 候选原地恢复。
                self.this.try_resume(fg_hwnd_key());
                // 【v336】没有现场也补一手（v335 的一条 park 日志都没有，就是这条路）
                self.this.resume_from_hint(fg_hwnd_key());
            }
        }
        // 【v334】最后再按窗口套中英状态：放在组词现场处理**之后**，
        // 这样 `park_for_switch` 读到的 `CURRENT_WIN` 还是原来那个窗口。
        if !self.this.game_forced_ascii.load(Ordering::SeqCst) {
            switch_window_mode_on_focus();
        }
        Ok(())
    }

    fn OnInitDocumentMgr(&self, _pdim: Ref<'_, ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }

    fn OnUninitDocumentMgr(&self, _pdim: Ref<'_, ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }

    fn OnPushContext(&self, _pic: Ref<'_, ITfContext>) -> Result<()> {
        Ok(())
    }

    fn OnPopContext(&self, _pic: Ref<'_, ITfContext>) -> Result<()> {
        Ok(())
    }
}

// ============ ITfTextEditSink ============
impl ITfTextEditSink_Impl for DadaTsf_Impl {
    fn OnEndEdit(
        &self,
        _pic: Ref<'_, ITfContext>,
        _ecreadonly: u32,
        _peditrecord: Ref<'_, ITfEditRecord>,
    ) -> Result<()> {
        Ok(())
    }
}

// ============ ITfThreadFocusSink ============
impl ITfThreadFocusSink_Impl for DadaTsf_Impl {
    fn OnSetThreadFocus(&self) -> Result<()> {
        // 【v397】线程焦点回到本进程：恢复“当前输入方”资格
        TIP_FOCUSED.store(true, Ordering::SeqCst);
        // 绾跨▼鐒︾偣鍙樺寲锛氬湪鏂扮劍鐐圭嚎绋嬫敞鍐?KeyEventSink銆?
        // 涓嶅悓 UI 绾跨▼鏈夎嚜宸辩殑 KeystrokeMgr锛岃嫢涓嶉噸鏂版敞鍐岋紝
        // 鐒︾偣绾跨▼鍒囨崲鍚庢寜閿洿閫氱郴缁燂紙琛ㄧ幇涓?鎵撳畬涓€涓瓧鍚庡叏閮ㄥけ鐏?锛夈€?
        self._register_key_sink();
        {
            let tm = self.this.thread_mgr.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(tm) = tm {
                let cid = self.this.client_id.load(Ordering::SeqCst);
                crate::lang_bar::reshow_for_focus(&tm, cid);
            }
        }
        // 回到线程焦点：若仍在组词（QQ 弹窗闪过后），重画候选窗
        if self.this.composing.load(Ordering::SeqCst) {
            let r = self.this.request(TsfRequest::GetState { sid: cur_sid() });
            self.this.composing.store(r.composing, Ordering::SeqCst);
            ANY_COMPOSING.store(r.composing, Ordering::SeqCst);
            self.this.update_candidate_window(&r);
            dlog("OnSetThreadFocus -> redraw cand");
        }
        Ok(())
    }

    fn OnKillThreadFocus(&self) -> Result<()> {
        // 澶辩劍锛氭竻闄ょ粍璇嶄笌鍊欓€夛紱娓呮敞鍐岀嚎绋嬫爣璁帮紙涓嬫鑱氱劍閲嶆柊娉ㄥ唽锛?
        // 展开/候选可见时不因失焦隐藏；仅丢弃 composition 引用
        // 弹窗/切焦点打断：立刻收起候选窗，组词上屏拼音（丢中文可接受）
        // 【QQ 候选窗消失】宿主弹窗/子窗口会频繁 OnKillThreadFocus，旧逻辑在此
        // 藏窗+清组词 → 打字时候选窗一闪就没。失焦只记时间，组词保持；
        // 真正换文档 / OnCompositionTerminated / 显式提交 再清。
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        self.this.focus_lost_ms.store(now, Ordering::SeqCst);
        // 【v397】失去线程焦点：撤销“当前输入方”资格，父子多进程宿主里别的 TIP 才不会被
        // 这份已失焦的钩子抢走 Ctrl+Space（微信 WeChatAppEx 抢键的根因）。
        TIP_FOCUSED.store(false, Ordering::SeqCst);
        dlog(&format!(
            "OnKillThreadFocus keep cand composing={}",
            self.this.composing.load(Ordering::SeqCst)
        ));
        // 【v343】但「失焦 + 前台换人」不算 QQ 弹窗那种同进程打扰：那是真的走了，
        // 候选窗必须收（详见 hide_cand_if_foreground_left 的现场说明）。
        schedule_cand_hide_on_unfocus();
        // 【v70 回滚 v66】不清 key_sink_thread / key_sink——msctf 侧注册持续有效，
        // _register_key_sink 的 thread/idempotent 检查会跳过重 Advise（v65 稳定模式）。
        Ok(())
    }
}

// ============ ITfCompositionSink ============
impl ITfCompositionSink_Impl for DadaTsf_Impl {
    fn OnCompositionTerminated(
        &self,
        ecwrite: u32,
        pcomposition: Ref<'_, ITfComposition>,
    ) -> Result<()> {
        // 【候选窗偶发消失根因】先分辨"谁杀的组词"：
        // commit_text 内部 EndComposition 是**自杀**，本回调由它在编辑会话里同步触发。
        // 原实现在这里一律 hide() + composing=false，而 TF_ES_ASYNC 让回调落在
        // after_select 重画候选窗**之后** ⇒ 刚出现的列表被抹掉，用户"字还没选完候选就没了，
        // 再按一键才回来"；同时 composing 被清 false 会让紧随的退格透传给应用、
        // 回车把拼音原样上屏（日志实录：`backspace pass-through (not composing)`、
        // `resp commit=\"hang\"`）。3 周日志里 14 例"组词中 hide 且中间无 Reset"全属此类。
        //
        // 收尾（清 composition / 清 composing）本就由 commit2 的异步闭包按
        // CONTINUING_UNTIL_MS 判定来做（v36/v195），回调在这里不该抢着做。
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        let grace = self.this.term_grace_ms.swap(0, Ordering::SeqCst);
        // 【v261】先看 composition 里**实际是什么文字**再决定怎么收拾。
        //
        // 只靠 `term_grace_ms` 的时间窗区分"自杀 / 被宿主杀"是错的：
        // v53 把它拉长到 3 秒，结果用户上屏一次之后 3 秒内的任何宿主强杀
        // 都被当成自杀放过（实测 F 用例：选「你好」→ 接着打 zhongguo →
        // 宿主空闲 400ms 杀组词 → 判自杀 → `zhong gu` 留成正文）。
        //
        // 精确判据：把 composition 里的文本读回来，和我们最后一次写进去的
        // 拼音（`last_preedit`）比对 —— 一模一样就是"裸拼音还在文档里"，
        // 必须清；否则（commit1 已替换成汉字、或本来就空）绝不能动。
        let prev = self
            .this
            .last_preedit
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut comp_text = String::new();
        if let Some(c) = pcomposition.as_ref() {
            unsafe {
                if let Ok(r) = c.GetRange() {
                    let mut buf = vec![0u16; 512];
                    let mut got = buf.len() as u32;
                    if r.GetText(ecwrite, 0, &mut buf, &mut got).is_ok() {
                        let n = (got as usize).min(buf.len());
                        comp_text = String::from_utf16_lossy(&buf[..n]);
                    }
                }
            }
        }
        let is_pinyin = !prev.is_empty() && comp_text == prev;
        // 【v339】comp 文本读回来是空的，但**文档左侧**恰好就是我们那串 preedit ——
        // 宿主（Electron / 微信这类 CEF 宿主）在焦点或光标跳动时会直接把组词
        // 当成正文交出去：此刻 `comp_text` 已是空串，`is_pinyin` 判据失效，旧代码
        // 走「外部强杀」分支 → 清 composing + 置 need_daemon_reset ⇒ 引擎里的拼音
        // 被冲掉，正文里那截 `xing lai` 永远变不成汉字。
        // 用户报障原话：「前两个字被吞了，后两个也上不去，经常卡在这里」。
        // 只读文档核实一次就能分辨：是裸拼音就按拼音处理，保住组词状态。
        let doc_pinyin = if is_pinyin || prev.is_empty() {
            false
        } else {
            let units = prev.encode_utf16().count();
            let mut hit = false;
            unsafe {
                if let Some(ctx) = self_ctx() {
                    let mut sel = [TF_SELECTION::default()];
                    let mut fetched = 0u32;
                    if ctx
                        .GetSelection(ecwrite, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)
                        .is_ok()
                        && fetched > 0
                    {
                        if let Some(r) = (*sel[0].range).clone() {
                            if let Some(s) = read_left_text(ecwrite, &r, units) {
                                hit = s == prev;
                            }
                        }
                    }
                }
            }
            hit
        };
        if !is_pinyin && !doc_pinyin && now.saturating_sub(grace) <= 3000 {
            dlog(&format!(
                "terminated -> 自杀宽限：保留候选窗与 composing，交给 commit2 收尾 (comp={comp_text:?})"
            ));
            return Ok(());
        }
        dlog(&format!(
            "OnCompositionTerminated fired (app killed composition) comp={comp_text:?} prev={prev:?} is_pinyin={is_pinyin} doc_pinyin={doc_pinyin}"
        ));
        // 【v262】宿主（Chromium/CEF，微信同源）会在 IME 组词**空闲约 400ms**
        // 后自己 EndComposition。此刻文档里的 composition 文本还是**裸拼音**，
        // 一旦被它提交就固化成正文 —— 用户看到「打 jielun 停一下 → jie lun
        // 直接进了输入框 → 再打伦 → jie lun伦」。
        //
        // 🚫 v261 曾在这里 `range.SetText(空)` 直接删注释掉的拼音：**行不通**。
        // 本回调由宿主在持有文档锁时同步调用，此时写文档会让 Chromium 的 TSF
        // 状态机错乱，之后该进程的**所有编辑会话都被静默丢弃**（实测
        // `DoEditSession` 从此不再出现，`zhongguo`/`jielun` 全上屏不了）。
        //
        // 正确做法：只**读**，不写。
        //   ① `is_pinyin` 判据（读回 composition 文本比对 `last_preedit`）；
        //   ② 是拼音 ⇒ 保留 `last_preedit`（下次提交靠 `verified_prev_len`
        //      核实后收缩删除，v239 的机制），清 composition 引用让下次重建；
        //      **不** Reset daemon、**不**关候选窗、**不**清 composing ——
        //      引擎里的拼音和候选都有效，用户接着按空格/数字照常上屏。
        //   ③ 不是拼音（commit1 已替换成汉字 / 本来就空）⇒ 走自杀宽限。
        if is_pinyin || doc_pinyin {
            // 🚫 这里**绝对不能**写文档（`range.SetText`）。
            // v261 / v270 / v271 三次尝试都证明：在 OnCompositionTerminated
            // 回调里改文档会让 Chromium 的 TSF 状态机进入"只返回 S_OK、
            // 永不执行编辑会话"的死状态，之后整段输入丢失
            //（实测 F 用例：清掉 `zhong gu` 后，`resp commit="中国"` 有、
            //  `DoEditSession` 无，正文只剩 `你好`）。
            // 加"距上次上屏 >1s 才清"的判据也救不了 —— 破坏是持久的。
            //
            // 只读判断 + 保留状态：文档里那截拼音交给下次提交的
            // `verified_prev_len` 核实删除（v239 机制，支持半截前缀匹配）。
            dlog(&format!(
                "terminated -> host killed composition, keep pinyin for later verify&shrink (comp={comp_text:?} doc_pinyin={doc_pinyin})"
            ));
            self.this.term_killed_ms.store(now, Ordering::SeqCst);
            *self.this.composition.lock().unwrap_or_else(|e| e.into_inner()) = None;
            self.this.comp_len.store(0, Ordering::SeqCst);
            // 让下次 sync 重建 composition；`last_preedit` 必须留着，
            // `commit1` 的 `verified_prev_len` 全靠它核实左侧那段拼音。
            self.this.preedit_len.store(0, Ordering::SeqCst);
            return Ok(());
        }
        self.this.composing.store(false, Ordering::SeqCst);
        ANY_COMPOSING.store(false, Ordering::SeqCst);
        if let Some(c) = self.this.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            c.hide();
        }
        // 【v54 删除后失步】app 杀掉组词（乱打后删除/撤销等）时 daemon 端拼音
        // 缓冲仍残留（日志实录：terminated 后 daemon 留着 "tian ya inidanidwnai"，
        // 重打首键追加到垃圾上 → 打不出中文）。需要向 daemon 发 Reset。
        // 【v57 卡死修复】绝不能在回调内做同步 TCP！本回调由 EndComposition 在
        // 编辑会话内同步触发，此刻持有宿主文档锁；request 最坏阻塞 6s（connect
        // 失败路径 20×300ms 等 daemon）→ 冻死宿主，表现为"切输入法/切窗口全卡"。
        // 改为置标志，下一次 handle_key（会话外、无锁）消费。
        self.this.need_daemon_reset.store(true, Ordering::SeqCst);
        dlog("terminated -> mark need_daemon_reset (deferred, external kill)");
        Ok(())
    }
}

// ============ ITfTextLayoutSink ============
impl ITfTextLayoutSink_Impl for DadaTsf_Impl {
    fn OnLayoutChange(
        &self,
        _pic: Ref<'_, ITfContext>,
        _lcode: TfLayoutCode,
        _pview: Ref<'_, ITfContextView>,
    ) -> Result<()> {
        // 候选窗已改鼠标定位：布局变化无需任何处理，直接返回（零 TSF 回调开销）
        Ok(())
    }
}

// ============ ITfKeyEventSink锛堢嫭绔嬪璞★級 ============
#[implement(ITfKeyEventSink)]
pub struct KeyEventSink {
    /// 鎸囧悜 DadaTsf_Impl锛堢敓鍛藉懆鏈熶竴鑷达細Deactivate 鏃?UnadviseSink 鍚庢墠澶辨晥锛?
    pub owner: *const DadaTsf_Impl,
}

impl ITfKeyEventSink_Impl for KeyEventSink_Impl {
    fn OnSetFocus(&self, _fforeground: BOOL) -> Result<()> {
        Ok(())
    }

    fn OnTestKeyDown(
        &self,
        pic: Ref<'_, ITfContext>,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Result<BOOL> {
        let owner = unsafe { &*self.owner };
        safe_bool("OnTestKeyDown", || on_test_key_down_impl(owner, pic, wparam, lparam))
    }

    fn OnTestKeyUp(&self, _pic: Ref<'_, ITfContext>, _wparam: WPARAM, _lparam: LPARAM) -> Result<BOOL> {
        Ok(BOOL::from(false))
    }

    fn OnKeyDown(&self, pic: Ref<'_, ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
        let owner = unsafe { &*self.owner };
        safe_bool("OnKeyDown", || on_key_down_impl(owner, pic, wparam, lparam))
    }

    fn OnKeyUp(&self, _pic: Ref<'_, ITfContext>, wparam: WPARAM, _lparam: LPARAM) -> Result<BOOL> {
        let owner = unsafe { &*self.owner };
        safe_bool("OnKeyUp", || on_key_up_impl(owner, wparam))
    }

    fn OnPreservedKey(&self, _pic: Ref<'_, ITfContext>, _rguid: *const GUID) -> Result<BOOL> {
        Ok(BOOL::from(false))
    }
}

// 防 Rust panic 跨 FFI 边界：TSF 回调内 panic 会直接崩溃宿主进程（闪退）。
fn safe_bool<F>(tag: &str, f: F) -> Result<BOOL>
where
    F: FnOnce() -> Result<BOOL>,
{
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(v) => v,
        Err(_) => {
            dlog(&format!("[panic] {} -> fallback release key", tag));
            Ok(BOOL::from(false))
        }
    }
}

fn on_test_key_down_impl(
    owner: &DadaTsf_Impl,
    pic: Ref<'_, ITfContext>,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Result<BOOL> {
    let vkey = wparam.0 as u32;
    // 【v186】CapsLock(0x14) 作为普通键事件走进本函数（日志实证 OnTestKeyDown
    // vkey=0x14）。在这里翻转本地 toggle —— 不读任何键盘 API，纯按用户按下的
    // 次数计数，与「按几次=开/关几次」严格一致，是最可靠的大写状态来源。
    // 【必须放在函数最前】：offline/game 分支会提前 return，若在其后才处理，
    // 这两条路径下的 CapsLock 事件会被吞掉、toggle 永不同步。
    if vkey == 0x14 {
        flip_caps_on_capskey();
        // CapsLock 本身不参与组词，交给系统（返回 false = 不认领）
        return Ok(BOOL::from(false));
    }
    // 【A2】敏感输入框（密码/私有/PIN）：所有可能进入组词的键一律交还宿主，
    // 不认领、不送引擎、不弹候选。只对字母键或当前已有组词/候选时探测，
    // 避免给方向键、功能键增加无谓的 TSF 会话开销。
    if (0x41..=0x5A).contains(&vkey)
        || owner.this.composing.load(Ordering::SeqCst)
        || owner.this.cand_window_visible()
    {
        if let Some(ctx) = pic.cloned() {
            let hit = owner.this.guard_sensitive_context(&ctx);
            LAST_GUARD_MS.store(now_ms(), Ordering::SeqCst);
            LAST_GUARD_VKEY.store(vkey as u64, Ordering::SeqCst);
            LAST_GUARD_HIT.store(hit, Ordering::SeqCst);
            if hit {
                return Ok(BOOL::from(false));
            }
        }
    }
    // 【v187 大小写语义修正】两种情况必须区别对待，v186 一律直通是错的：
    //
    // ① CapsLock 开启（锁定态，用户没在按 Shift）：字母直通系统输出**大写英文**，
    //    并且清掉正在组的词 —— 这是标准 IME 行为。
    //
    // ② 仅按住 Shift（未开 CapsLock）：**不应该输出英文**。若正在组词，Shift+字母
    //    应当由 daemon 并入拼音串（tsf_proto.rs:741 `ch.to_ascii_lowercase()` 会把
    //    字母追加到 self.pinyin），用户要的效果是"拼音那里多个字母"，而不是正文
    //    里冒出一个英文。**所以此时绝不能 return false 直通**，必须让按键继续
    //    走下面的组词路径。若当前没在组词，才放行给系统输出大写英文
    //    （无组词可并入，直通才是唯一合理行为）。
    //
    // ③ Shift+符号（!@# 等）始终直通，不并入拼音。
    if (0x41..=0x5A).contains(&vkey) && !modifier_held(VK_CONTROL) && !modifier_held(VK_MENU) {
        let caps_on = caps_lock_on();
        let shift_down = shift_held();
        let composing = owner.this.composing.load(Ordering::SeqCst);
        if caps_on {
            // ① CapsLock 锁定：清组词 + 字母直通系统输出大写英文。
            //    系统自己维护插入点，无需我们代写。
            if composing {
                owner.this.clear_composition();
            }
            // 【v287】用户实测报障：「开了大写键停止输入后，仍然残留旧的联想候选 UI」。
            //
            // 原因：这条路径是"直通系统"，**不发请求给引擎**，引擎自然不回
            // `candidates=[]`，窗口也就永远收不到隐藏指令 —— 上一轮打的字留下的
            // 候选/联想就挂在屏幕上。这里必须自己把窗口收掉，并顺手 Reset 让引擎
            // 丢掉残留候选（否则下次组词还会把旧候选带回来）。
            if composing || owner.this.cand_window_visible() {
                owner.this.force_hide_cand();
                let _ = owner.this.request(TsfRequest::Reset { sid: cur_sid() });
            }
            dlog("CapsLock on: letter passthrough");
            return Ok(BOOL::from(false));
        }
        if shift_down {
            // ② 【v188 需求变更】按住 Shift + 字母 = **临时英文模式，直接输出英文**。
            //
            // 【与 v187 的差异】v187 是"并入拼音"（用户当时说"直接在拼音那里加英文"），
            // 但实测光标位置错乱（英文跑到已上屏中文的前面），用户遂改为：
            // 「也不要插入到拼音了，直接输出吧，当临时英文模式用吧，不需要大写了」。
            // 即：不需要并入拼音，也不需要大写，就是当临时英文模式直接出字母。
            //
            // 【为何不能靠 return false 直通系统】直通时组词还没结束，系统把字母
            // 插到「composition 起点」而非「拼音末尾」，于是英文出现在已上屏中文
            // 之前（用户截图的 w我|w 就是这么来的）。所以这里必须**自己接管**：
            // 先把当前拼音干净提交/清掉，再由我们把字母写到正确位置。
            if composing {
                // 提交当前拼音（若有候选则上首选词，符合"打一半切英文"的直觉），
                // 让出插入点，再写字母 —— 保证字母在已上屏文本之后。
                let r = owner.this.request(TsfRequest::Commit { sid: cur_sid() });
                if !r.commit_text.is_empty() {
                    // 临时英文（Shift+字母）：不要联想窗
                    owner.this.commit_text(r.commit_text.clone(), false);
                } else {
                    owner.this.clear_composition();
                }
                let _ = owner.this.request(TsfRequest::Reset { sid: cur_sid() });
            }
            // 直接输出小写字母（用户明确"不需要大写了"），
            // 自己写入以确保插入点在正确位置。
            let letter = char::from_u32(b'a' as u32 + (vkey - 0x41))
                .unwrap_or('a');
            // 打时间戳：OnKeyDown 链据此判断本键已被处理，避免重复插入
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            LAST_SHIFT_LETTER_MS.store(now, Ordering::SeqCst);
            owner.this.insert_plain_text(&letter.to_string());
            dlog("Shift held: temporary English, insert letter");
            // 返回 true = 已认领并自行写入，不能再放行给系统（否则重复插入）
            return Ok(BOOL::from(true));
        }
    }
    dlog(&format!("testkdown vkey=0x{:X}", vkey));
    // 【v342】本进程正在被输入 ⇒ 确保钩子在（CapsLock 翻转/Ctrl+Space 要用）。
    // 已经装着时这次调用等价于一次原子读，零成本。
    hook_install();
    // 【v177】CapsLock 状态另有 GetKeyboardState 权威读 + 低级钩子兜底（见 caps_lock_on）。
    let ch = vkey_to_char(vkey, false);
    // 【v218】GameMode 语义已变更：原来是「检测到游戏就强制英文直通」，等于放弃
    // 游戏内中文；现在改为「游戏兼容输入通道」（引擎侧 WH_KEYBOARD_LL 钩子 +
    // 自带候选窗 + SendInput 上屏，见 src/game_ime.rs，游戏内 Ctrl+Space 开关）。
    // 因此这里**不再**把前台游戏切成英文：
    //   · 游戏若仍走 TSF，就该按正常中文处理（否则用户永远打不出中文）；
    //   · 游戏若不走 TSF（DirectInput/独占全屏），引擎钩子会接管；
    // 两边同时生效才会互相打架。
    if owner.this.game_forced_ascii.load(Ordering::SeqCst) {
        // 旧版本遗留的「游戏强制英文」标记：清掉并恢复中文，否则用户离开游戏后
        // 一直是英文态（历史 bug：切了英文永远不回来）。
        let st = owner.this.request(TsfRequest::GetState { sid: cur_sid() });
        if st.ascii_mode {
            let _ = owner.this.request(TsfRequest::SetAsciiMode { sid: cur_sid(), ascii: false });
        }
        owner.this.set_ascii(false);
        owner.this.game_forced_ascii.store(false, Ordering::SeqCst);
        owner.this.clear_composition();
        dlog("game compat: legacy forced-ascii cleared");
    }
    // 鑻辨枃妯″紡锛堟墜鍔?shift+space 鍒囷級锛氫笉鎷︽埅浠讳綍閿紙鐩撮€氱郴缁燂級
    if owner.this.offline.load(Ordering::SeqCst) {
        // daemon offline: pass through all keys
        // 探测节流：500ms 内只探测一次，避免打字时每键 connect_timeout 阻塞 UI 线程
        static LAST_PROBE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let now_probe = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        let last_probe = LAST_PROBE_MS.load(Ordering::SeqCst);
        if now_probe.saturating_sub(last_probe) < 500 {
            return Ok(BOOL::from(false)); // 节流窗口内直接直通，不阻塞 UI
        }
        LAST_PROBE_MS.store(now_probe, Ordering::SeqCst);
        // offline 直通会"粘住"（无 request 触发重连）→ 每键快速探测一次（50ms）
        // daemon 恢复则自动回中文，避免"必须切换输入法才恢复"
        let recovered = {
            let mut conn = CONN.lock().unwrap_or_else(|e| e.into_inner());
            if conn.is_some() {
                true
            } else {
                match PipeStream::connect(std::time::Duration::from_millis(50)) {
                    Ok(s) => {
                        let _ = s.set_nodelay(true);
                        *conn = Some(s);
                        true
                    }
                    Err(_) => false,
                }
            }
        };
        if recovered {
            owner.this.offline.store(false, Ordering::SeqCst);
            dlog("offline -> online (key probe)");
        } else {
            // 中文态字母必须吞（含首键）：放行会导致 w 漏进正文，退格删不干净
            let is_letter = ch.is_ascii_alphabetic()
                && (wparam.0 as u32) != 0
                && !is_key_down(VK_CONTROL)
                && !is_key_down(VK_MENU);
            if owner.this.composing.load(Ordering::SeqCst) || is_letter {
                dlog("offline claim key (no letter leak)");
                return Ok(BOOL::from(true));
            }
            dlog("offline pass-through (non-letter)");
            return Ok(BOOL::from(false));
        }
    }
    // 【v210】英文态一律以 SHARED_ASCII 为真源（toggle_ascii_via_openclose 只翻
    // SHARED_ASCII，不碰各实例的 ascii_mode 镜像——镜像只有 handle_key 会写，
    // 读它会把英文态误判成中文态）。
    if crate::lang_bar::SHARED_ASCII.load(Ordering::SeqCst)
        && !crate::config::setting_on("EnglishCandidate")
    {
        dlog("OnTestKeyDown ascii=true pass");
        return Ok(BOOL::from(false));
    }
    // 【v284】单按 Ctrl = 退出联想态（收起联想候选窗）。
    //
    // 用户 2026-11-13：「恢复联想候选的空格键选择，然后增加在联想候选时按一下
    // Ctrl 停止输入，这样也不影响空格选候选、也不影响快捷输入符号或数字」。
    // v280 曾为了「打完字能打空格」把空格从联想里拿走；现在空格回来了，就需要
    // 一个显式的「我不要联想了」动作。
    //
    // 三条硬约束：
    //   ① 只认 vkey=0x11（Ctrl 键**本身**）。Ctrl+字母/符号的 vkey 是那个字母/符号，
    //      不会走进这里 ⇒ Ctrl+C / V / A / Shift 切输入法等组合完全不受影响；
    //   ② **不认领**（返回 false）。Ctrl 照常交给宿主与系统，绝不产生吞键副作用
    //      （v209：认领 == 吞键）。不改正文、不动中英文开关、不动组词缓冲；
    //   ③ 只在**联想窗可见且 state.assoc** 时动作。组词中的候选窗不碰，
    //      不会把用户正在组的词打断。
    // 用 Reset 同步引擎：引擎侧 `association_active` 有 2s idle 才失效，只 hide_now()
    // 收窗的话紧接着按数字仍会被当成选联想词（v249 踩过：窗没了空格却吐词）。
    // Reset 与 v281 回车放行分支是同一条已验证路径。
    if vkey == 0x11 {
        let did = owner.this.dismiss_assoc_on_ctrl();
        dlog(&format!("Ctrl(test): assoc dismiss={did} -> release key (v284)"));
        return Ok(BOOL::from(false));
    }
    // 【v281】回车「一次即发送」：宿主侧没显示拼音时，OnTestKeyDown 绝不认领回车。
    //
    // 症状（2026-11-09 用户报「微信打完字回车发送要按两次」）：上屏之后联想候选窗
    // 还挂在那里 ⇒ `func_keys_active()` 为真 ⇒ 本函数对 0x0D 返回 true。虽然
    // `handle_key` 的 v276 分支紧接着 `return false` 放行，但 CEF/Chromium 把
    // 「被认领」当成「输入法已消费」，键根本到不了网页。实测日志：连续 5 次
    // `Enter: no live preedit -> release to host` 全部石沉大海，直到 2 秒 idle
    // 把候选窗收起、本函数不再认领，第 6 次回车才发送出去。
    // 与 v209 的教训同源：**认领 == 吞键**，判据必须是「真会吞」而不是「可能想吞」。
    //
    // 现在：只要 `last_preedit` 为空（界面上没有拼音），回车就不认领，直接落到宿主。
    // 顺手做掉本来由 handle_key 兜底的两件事（那一支此后不会再被调用）：
    //   ① 收联想窗 —— 否则消息发出去了窗还挡着，要等 2 秒才消失；
    //   ② Reset 引擎 —— 清联想态与残缓冲（v276 语义），避免下次输入串味。
    // 组词中（`last_preedit` 非空）一切照旧：认领 → 引擎原样上屏（v247 定案）。
    if vkey == 0x0D && !modifier_held(VK_CONTROL) && !modifier_held(VK_MENU) {
        let live = owner
            .this
            .last_preedit
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        // 【v380】判据补上「真在组词」。只看 `last_preedit`（v281 的做法）在
        // Chromium 宿主里会漏：TokenBuddy（Tauri + Edge WebView2）实测打
        // `star` 时候选窗明明挂着、组字串也在，但 `last_preedit` 是空的，
        // 于是回车被放行给网页 —— TokenBuddy 的输入框把 Enter 当「发送」，
        // 用户还没选词整串就发出去了。
        //
        // v281 真正要挡的是**联想态**（打完字联想窗还挂着，此时回车必须发送，
        // 否则要按两次）。联想态 `composing` 恒为 false，所以把 `composing` /
        // `composition` 加进判据不会退回到 v281 那个问题。
        let composing_now = owner.this.composing.load(Ordering::SeqCst)
            || owner
                .this
                .composition
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some();
        if live.is_empty() && !composing_now {
            if let Some(c) = owner
                .this
                .cand
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
            {
                c.hide_now();
            }
            let _ = owner.this.request(TsfRequest::Reset { sid: cur_sid() });
            dlog(&format!(
                "ENTER: test no live preedit & not composing -> PASS (v281) cand_vis={}",
                owner.this.cand_window_visible()
            ));
            return Ok(BOOL::from(false));
        }
        dlog(&format!(
            "ENTER: test CLAIM live={live:?} composing={composing_now} cand_vis={}",
            owner.this.cand_window_visible()
        ));
    }
    // 【v210 键盘开合门控】OPENCLOSE=0（系统认为键盘关闭）时，msctf 会把
    // OnTestKeyDown 认领的键**直接吞掉且不再调 OnKeyDown** —— 我方任何认领
    // 都等于把键送进黑洞（Marvis 实测：Ctrl+Space 切换后 write FAIL →
    // 其后所有按键只剩 testkdown、OnKeyDown 全程缺席，符号/字母全灭）。
    // 因此认领前先核对线程 OPENCLOSE；关闭时一律放行（不认领），
    // 并由 sync_keyboard_open 限频补写，恢复后下一键自动回到正常认领。
    {
        let tm = owner
            .this
            .thread_mgr
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(tm) = tm {
            let cid = owner.this.client_id.load(Ordering::SeqCst);
            if !crate::lang_bar::sync_keyboard_open(&tm, cid) {
                dlog("OnTestKeyDown keyboard closed -> pass all");
                return Ok(BOOL::from(false));
            }
        }
    }
    // 【v212 三空格整框翻译】weasel KeyEventSink.cpp 的 _space_count 移植
    // （详见 box_translate.rs 模块文档）。门控：中文态（ascii/game/offline 分支
    // 已在上面各自 return）+ 未组词 + 候选窗未激活（func_keys_active 含组词与
    // 联想窗——那时空格是选词键，不是正文空格）+ 无 Ctrl/Alt/Shift + 非自动
    // 重复（长按空格不应触发翻译）。前两次空格走下面的通用路径放行成正文；
    // 第三次若 QuickTranslate 开则认领（handle_key 里执行翻译并吞键），关则
    // 放行——与 weasel 语义逐条对齐。
    if vkey == 0x20 {
        let m_ctrl = modifier_held(VK_CONTROL);
        let m_alt = modifier_held(VK_MENU);
        let m_shift = shift_held();
        let m_func = owner.this.func_keys_active();
        if !m_ctrl && !m_alt && !m_shift && !m_func {
            // WM_KEYDOWN lParam 位 30 = 上一键状态（自动重复时置 1）
            let prev_down = ((lparam.0 as u32) >> 30) & 1 == 1;
            if !prev_down {
                if let Some(claim) = crate::box_translate::note_space_test(now_ms()) {
                    dlog(&format!("testkdown vkey=0x20 triple-space claim={claim}"));
                    return Ok(BOOL::from(claim));
                }
            }
        } else {
            // 【v217 诊断】空格被门控挡下时记录原因（限流：每次 DLL 加载最多 100 条）。
            // 三空格"按了没反应"时，这行能直接区分「修饰键误判」还是「候选窗被当成
            // active」；日志里连这行都没有 ⇒ 根本没进 OnTestKeyDown。
            use std::sync::atomic::{AtomicU32, Ordering as AtOrd};
            static GATE_LOG_BUDGET: AtomicU32 = AtomicU32::new(100);
            if GATE_LOG_BUDGET
                .fetch_update(AtOrd::SeqCst, AtOrd::SeqCst, |v| {
                    if v > 0 {
                        Some(v - 1)
                    } else {
                        None
                    }
                })
                .is_ok()
            {
                dlog(&format!(
                    "space-test gated ctrl={m_ctrl} alt={m_alt} shift={m_shift} func={m_func}"
                ));
            }
        }
    }
    // 【v186】CapsLock/Shift 字母直通判定已前置到函数入口（offline/game 分支之前），
    // 此处不再重复判定 —— 见函数开头【v186 大小写直通前置】。
    // 中文态必须认领字母（含 offline），否则 OnKeyDown 不跑、打不出中文
    // 【v209】功能键的「认领」必须与 handle_key 的「吞键」共用 func_keys_active 这条
    // 判据。在非 TSF 的自绘控件里（Explorer 重命名框、coodesker 等），msctf 的 IMM 桥
    // 把 OnTestKeyDown 的 interested 直接当成 ImmProcessKey 的「输入法已消费」答复，
    // 之后 OnKeyDown 再说「没消费」也追不回来 —— 实测症状就是退格删不掉、数字打不进。
    let is_nav = matches!(vkey, 0x25 | 0x26 | 0x27 | 0x28 | 0x09 | 0x21 | 0x22);
    let ctrl = modifier_held(VK_CONTROL);
    let alt = modifier_held(VK_MENU);
    // 【v360】Ctrl+A 不在这里做任何事：组词态也照常不认领，交给系统全选。
    // WM_KEYDOWN 的 lParam 位 16..23 = 硬件扫描码（与键盘布局无关）。Ctrl+` 在本机
    // 收到的 vkey 是 0xDE 而不是 0xC0（v198 实测），放行判定必须和 handle_key 一样带扫描码。
    let scan = (((lparam.0 as u32) >> 16) & 0xFF) as u32;
    let r = if ctrl || alt {
        // Ctrl/Alt 组合：只认领本输入法确定消费的自有热键。daemon 对 ctrl/alt 一律
        // 返回未处理，多认领一个就是在 legacy 控件里把 Ctrl+C/V/A 变没。
        // 【v361】不含 Ctrl+退格 —— 退格/全选都按系统默认，不做组合键扩展。
        ctrl && !alt && (vkey == 0x20 || vkey == 0xC0 || vkey == 0xDE || vkey == 0xBE || scan == 0x29)
    } else if vkey == 0x20 && shift_held() {
        // Shift+Space = 全半角切换，handle_key 必吞
        true
    } else if vkey == 0x08 {
        // 【v348/v351】退格单独判定：只看「界面上真有拼音」（`last_preedit` 非空）。
        //
        // 不能沿用 `func_keys_active()`：它把「候选窗可见（联想态）」也算成真，
        // 而联想态下引擎对退格返回 handled=false ⇒ handle_key 会 return false
        // 放行，但 OnTestKeyDown 已经认领 ⇒ CEF/IMM 桥宿主把这个键当成
        // 「输入法已消费」直接吞掉（与 v209 踩过的坑同源）。用户症状就是
        // 「按退格毫无反应」。
        //
        // 也不能只看 composing：部分选词后宿主会终止 composition，composing 被清，
        // 但还有残余拼音没上屏 —— 那时必须认领，退格才能回到候选继续改前面的选择。
        //
        // 【v351】整串拼音全部上屏时，`after_select` 会把 `last_preedit` 清空，
        // 所以这里的判断正好等于「还有拼音没上屏」：有 → 认领（回到候选），
        // 没有 → 不认领，退格交给宿主直接删正文（用户明确要求的行为）。
        {
            let live = !owner
                .this
                .last_preedit
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty();
            // 「拼音显示在候选栏」时应用输入框里没有 preedit，改看候选窗 hint 是否有拼音。
            let hint_live = owner
                .this
                .cand
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .map(|w| {
                    let st = w.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.visible && !st.hint.is_empty()
                })
                .unwrap_or(false);
            live || hint_live
        }
    } else if is_nav
        || matches!(vkey, 0x20 | 0x0D | 0x1B | 0xBD | 0xBB)
        // 【v378】Shift+数字 是打符号（!@#…），不是选词键，不能在此认领：
        // 未组词时 handle_key 会把符号放行给应用，认领了就等于把 ! 吞成空气
        // （与 v210「中文态突然打不出符号」同一个坑）。
        || ((0x31..=0x39).contains(&vkey) && !shift_held())
    {
        owner.this.func_keys_active()
            || (crate::lang_bar::SHARED_ASCII.load(Ordering::SeqCst)
                && crate::config::setting_on("EnglishCandidate")
                && !owner
                    .this
                    .last_preedit
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_empty())
    } else if !owner.this.ascii_mode.load(Ordering::SeqCst)
        && PUNCT_MODE.load(Ordering::SeqCst)
        && {
            // 【v379】Shift 必须参与：`!` `(` `)` `?` `:` 全在 Shift 位上
            // （v378 之前这里还用 shift=false 算 ch，Shift+1 会被当成 `1`）。
            let c2 = vkey_to_char(vkey, shift_held());
            // 【v385】引号/方头括号也归标点智能（引擎 smart_punct 负责开合配对），
            // map_punct 不覆盖它们，这里一并认领，否则键不进 OnKeyDown，
            // 中文态打出的还是半角 " ' [ ]。
            c2 != '\0'
                && (ime_core::tsf_proto::map_punct(c2, true) != c2
                    || matches!(c2, '"' | '\'' | '[' | ']'))
        }
    {
        // 中文标点模式：这批符号会被引擎改写成全角并上屏（未组词 → 单独一个
        // 「，」；组词中 → 「首选词+，」），所以必须认领，否则键根本不进
        // OnKeyDown，引擎没机会上屏，用户看到的就是「中文模式还是半角标点」。
        true
    } else if vkey == 0x30 {
        // 数字 0：daemon 明确「0 不选词、直通」——认领它只会把键变没
        false
    } else if ch.is_ascii_alphabetic() {
        // 字母：中文态必吞（进拼音缓冲），与 handle_key 一致 → 认领安全
        true
    } else {
        // 【v210】其余可打印键（标点/符号）：**只有组词中才会被 daemon 消费**
        // （tsf_proto.rs 的 punct 分支要求拼音缓冲非空；未组词时 OnKeyDown 会
        // 放行给应用）。未组词时若在 OnTestKeyDown 认领，IMM 桥宿主会把键当
        // 「已消费」直接吞掉 —— 2026-10-19 Marvis 实测「中文状态突然打不出符号」
        // 即此类：键只到 OnTestKeyDown、OnKeyDown 全程缺席。
        // 判据与 handle_key 的实际吞键行为严格对齐：composing / composition 在。
        owner.this.composing.load(Ordering::SeqCst)
            || owner
                .this
                .composition
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some()
    };
    dlog(&format!("OnTestKeyDown vkey=0x{:X} ch={:?} -> {}", vkey, ch, r));
    Ok(BOOL::from(r))
}

fn on_key_down_impl(owner: &DadaTsf_Impl, pic: Ref<'_, ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
    // 【v232】最优先：用本次按键自带的上下文刷新 focus_context。
    // 必须在任何 request()/写文本之前，否则后面的 SetText 会写到失效上下文上。
    owner.this.refresh_focus_context(&pic);
    // 【A2】OnTestKeyDown 可能被宿主跳过；在 OnKeyDown 入口再兜一次敏感输入框守卫。
    let vkey_guard = wparam.0 as u32;
    if (0x41..=0x5A).contains(&vkey_guard)
        || owner.this.composing.load(Ordering::SeqCst)
        || owner.this.cand_window_visible()
    {
        // 【v403】OnTestKeyDown 刚对同一键探测过（80ms 内）就直接复用结果，
        // 不再重复发一次同步只读编辑会话；只有宿主跳过 OnTestKeyDown 才自己探。
        let now = now_ms();
        let cached = now.saturating_sub(LAST_GUARD_MS.load(Ordering::SeqCst)) <= 80
            && LAST_GUARD_VKEY.load(Ordering::SeqCst) == vkey_guard as u64;
        let hit = if cached {
            LAST_GUARD_HIT.load(Ordering::SeqCst)
        } else if let Some(ctx) = pic.cloned() {
            owner.this.guard_sensitive_context(&ctx)
        } else {
            false
        };
        if hit {
            return Ok(BOOL::from(false));
        }
    }
    // OnKeyDown 前：offline 时快速探测重连（msctf 可能不调 OnTestKeyDown，防 offline 粘住直通）
    if owner.this.offline.load(Ordering::SeqCst) {
        let recovered = {
            let mut conn = CONN.lock().unwrap_or_else(|e| e.into_inner());
            if conn.is_some() {
                true
            } else {
                match PipeStream::connect(std::time::Duration::from_millis(50)) {
                    Ok(s) => {
                        let _ = s.set_nodelay(true);
                        *conn = Some(s);
                        true
                    }
                    Err(_) => false,
                }
            }
        };
        if recovered {
            owner.this.offline.store(false, Ordering::SeqCst);
            dlog("OnKeyDown offline -> online");
        }
    }
    let vkey = wparam.0 as u32;
    // 【v188 双保险 + 防重入】OnTestKeyDown 可能未被 msctf 调用（宿主差异），
    // 故 OnKeyDown 也做同样判定。但**必须防重入**：OnTestKeyDown 返回 true（已认领）
    // 时 msctf 仍会接着调 OnKeyDown，若这里再处理一次会插入两个字母。
    // 用「OnTestKeyDown 是否已处理本次 Shift+字母」的时间戳窗口来去重。
    if (0x41..=0x5A).contains(&vkey) && !modifier_held(VK_CONTROL) && !modifier_held(VK_MENU) {
        let caps_on = caps_lock_on();
        let shift_state = shift_held();
        let composing = owner.this.composing.load(Ordering::SeqCst);
        dlog(&format!(
            "keydowncaps vkey=0x{:X} caps={} shift={} composing={}",
            vkey, caps_on, shift_state, composing
        ));
        if caps_on {
            if composing {
                owner.this.clear_composition();
                let _ = owner.this.request(TsfRequest::Reset { sid: cur_sid() });
            }
            dlog("keydown caps letter passthrough");
            return Ok(BOOL::from(false));
        }
        if shift_state {
            // 【v188 防重入】若 OnTestKeyDown 在本键的紧前时刻已处理过（时间戳
            // 窗口内），直接返回 false 交还系统，避免同一次按键插入两个字母。
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            if now.saturating_sub(LAST_SHIFT_LETTER_MS.load(Ordering::SeqCst)) < 50 {
                dlog("keydown shift letter already handled by OnTestKeyDown -> skip");
                return Ok(BOOL::from(false));
            }
            // 本链路才是首个处理者（OnTestKeyDown 未被调用）：走与 TestKeyDown
            // 完全相同的临时英文逻辑。
            if composing {
                let r = owner.this.request(TsfRequest::Commit { sid: cur_sid() });
                if !r.commit_text.is_empty() {
                    // 临时英文（Shift+字母）：不要联想窗
                    owner.this.commit_text(r.commit_text.clone(), false);
                } else {
                    owner.this.clear_composition();
                }
                let _ = owner.this.request(TsfRequest::Reset { sid: cur_sid() });
            }
            let letter = char::from_u32(b'a' as u32 + (vkey - 0x41)).unwrap_or('a');
            LAST_SHIFT_LETTER_MS.store(now, Ordering::SeqCst);
            owner.this.insert_plain_text(&letter.to_string());
            dlog("keydown shift: temporary English, insert letter");
            return Ok(BOOL::from(true));
        }
    }
    let ctrl = is_key_down(VK_CONTROL);
    let shift = is_key_down(VK_SHIFT);
    let alt = is_key_down(VK_MENU);
    let ch = vkey_to_char(vkey, shift);
    let hwnd = unsafe { GetForegroundWindow() };
    owner.this.focus_hwnd.store(hwnd.0 as i64, Ordering::SeqCst);
    let _ = pic;
    // WM_KEYDOWN 的 lparam：低 16 位是重复计数，**位 16..23 是硬件扫描码**。
    // 扫描码与键盘布局无关，是「用户按的到底是哪个物理键」的唯一可靠依据
    // （v198 实测：用户按反引号位、收到的 vkey 却是 0xDE 引号位，只看 vkey
    // 无法区分「布局把这两键对调了」和「按错了键」）。
    let scan = (((lparam.0 as u32) >> 16) & 0xFF) as u32;
    let handled = owner.handle_key(vkey, ch, ctrl, shift, alt, scan);
    dlog(&format!(
        "OnKeyDown vkey=0x{:X} ch={:?} ctrl={} shift={} alt={} -> handled={}",
        vkey, ch, ctrl, shift, alt, handled
    ));
    Ok(BOOL::from(handled))
}

fn on_key_up_impl(owner: &DadaTsf_Impl, wparam: WPARAM) -> Result<BOOL> {
    // 【修复】KeyUp 不再发往 daemon：
    // 1) 解码只关心 KeyDown，KeyUp 响应恒为 handled=false，无信息量；
    // 2) KeyUp 请求会插入响应流（用户打字快时 KeyUp 滞后于下一个 KeyDown），
    //    与 KeyDown 的响应在时间上交错，是组词被提前清空/commit 错位的干扰源。
    // KeyUp 一律本地吞掉（返回 false = 交还系统，不影响输入）。
    let _ = owner;
    let _ = wparam;
    Ok(BOOL::from(false))
}


// ============ 閿?鈫?瀛楃 ============
fn is_key_down(vk: VIRTUAL_KEY) -> bool {
    unsafe {
        let s = GetKeyState(vk.0 as i32);
        s < 0
    }
}

/// 【v186】左右任一 Shift 是否按下。
///
/// 此前只查 VK_SHIFT(0x10)。泛用 VK 码在部分宿主/消息队列下不反映真实按下态
/// （与 CapsLock 的 GetKeyState 同类问题），导致「按住 Shift 字母仍组词」。
/// 显式查 VK_LSHIFT/VK_RSHIFT 两个具体键，三者取或，覆盖所有键盘布局
/// （含自定义布局把左右 Shift 映射到不同虚拟键的情况）。
fn shift_held() -> bool {
    unsafe {
        let down = |vk: VIRTUAL_KEY| (GetAsyncKeyState(vk.0 as i32) as u16) & 0x8000 != 0;
        down(VK_LSHIFT) || down(VK_RSHIFT) || down(VK_SHIFT)
    }
}

/// 【v186】修饰键是否按下（Ctrl/Alt），用于把 Ctrl+C/Ctrl+V 等应用快捷键
/// 排除在大写直通之外。
///
/// 【为何不用 is_key_down】is_key_down 走 GetKeyState，语义是「**调用线程**输入
/// 队列」的按键态；TSF 回调常不在该线程的输入队列上，读到的按下态不可信。
/// GetAsyncKeyState 是全局物理键态，跨线程权威 —— 这正是 CapsLock 判定反复失真
/// 的同一个坑，这里必须避开，否则 Ctrl+A/C/V 会被误当大写直通放行。
fn modifier_held(vk: VIRTUAL_KEY) -> bool {
    unsafe { (GetAsyncKeyState(vk.0 as i32) as u16) & 0x8000 != 0 }
}

/// 本地自跟踪 CapsLock toggle —— **唯一真源**。
/// 由 TSF 键事件流翻转（见 flip_caps_on_capskey）。
static CAPS_LOCAL_TOGGLE: AtomicBool = AtomicBool::new(false);

/// 【v188】最近一次「Shift+字母已被 OnTestKeyDown 处理」的时刻（ms）。
/// 用于 OnKeyDown 链防重入：TSF 会先问 OnTestKeyDown 再问 OnKeyDown，
/// 同一次按键若两条链都执行临时英文插入，会连插两个字母。
static LAST_SHIFT_LETTER_MS: AtomicU64 = AtomicU64::new(0);

/// CapsLock 是否开启。
///
/// 【v187 修正】v186 把 GetKeyboardState 也放进"取或"链里，导致用户**关掉**CapsLock
/// 后仍判定为大写态：GetKeyboardState 返回的是调用线程的**键盘状态快照**，在 TSF
/// 回调线程上不会随用户按 CapsLock 而刷新（快照陈旧），于是本地 toggle 虽已翻转为
/// false，陈旧快照仍把它或成 true → 字母继续直通；而此时系统 CapsLock 已关，
/// 直通出来的就是**小写英文**（用户报的"关掉后漏出一个小写英文"）。
///
/// 结论：**权威 API 只能用于初始化同步，绝不能参与每键判定**。
/// 每键判定只信本地 toggle —— 它由 TSF 键事件流驱动，与用户实际按下的次数
/// 严格一致（按一次翻一次），不存在快照陈旧问题。
fn caps_lock_on() -> bool {
    // 【v289 真因】上一版用 `GetAsyncKeyState(VK_CAPITAL)` 的**最低位**当锁定态，
    // 实测（PowerShell + P/Invoke 直接验过）：
    //     before=False → 按一次 CapsLock → True → 再按一次 → **仍然 True**
    // 也就是说最低位是「自上次调用以来这个键有没有被按过」的一次性锁存，
    // **读一次就清掉**，根本不是 CapsLock 的开关状态。
    //
    // 后果正是用户报的现象：「开了大写键，只有首字母大写，之后又进中文组词」——
    // 第一次读返回 true（字母直通成大写 N），紧接着第二次读就返回 false，
    // 后面所有字母全落回组词路径。
    //
    // 正确做法：
    //   · 有低级键盘钩子时 → **只信 CAPS_LOCAL_TOGGLE**（钩子每次 CapsLock 按下翻一次，
    //     单调可靠，不会被读操作清掉）；
    //   · 钩子安装失败（CAPS_HOOK_OK=false）→ 用 `GetKeyState(VK_CAPITAL)` 的 0x01 位兜底
    //     （它是本线程输入状态的**开关位**，不是锁存位）；
    //   · 两者都不依赖 GetAsyncKeyState 的最低位。
    if CAPS_HOOK_OK.load(Ordering::SeqCst) {
        return CAPS_LOCAL_TOGGLE.load(Ordering::SeqCst);
    }
    let sys_on = unsafe { GetKeyState(VK_CAPITAL.0 as i32) as u16 & 0x0001 != 0 };
    CAPS_LOCAL_TOGGLE.store(sys_on, Ordering::SeqCst);
    sys_on
}

/// 初始化时用系统键盘状态同步一次本地 toggle。
///
/// 【必须调用】输入法可能在用户已开启 CapsLock 之后才被激活，此时我们没收到过
/// 0x14 事件，本地 toggle 停在 false 会导致大写态不生效。仅在首次调用时生效，
/// 之后一律以事件流为准（避免每键一次 GetKeyboardState 的开销与陈旧问题）。
pub fn init_caps_from_system() {
    static INITED: AtomicBool = AtomicBool::new(false);
    if INITED.swap(true, Ordering::SeqCst) {
        return;
    }
    let mut buf = [0u8; 256];
    let sys_on = unsafe { GetKeyboardState(&mut buf) }.is_ok()
        && (buf[VK_CAPITAL.0 as usize] & 0x01) != 0;
    CAPS_LOCAL_TOGGLE.store(sys_on, Ordering::SeqCst);
    dlog(&format!("init_caps_from_system: caps_on={sys_on}"));
}


/// TSF 送来 CapsLock(0x14) 键事件时翻转本地 toggle —— **仅作钩子不可用时的兜底**。
///
/// 【v190】实测本机 TSF 的 OnTestKeyDown **收不到 0x14**（日志 `caps key 0x14` 恒 0），
/// 所以正常情况下钩子（flip_caps_toggle_by_hook）才是唯一写入者。若钩子安装失败
/// （`CAPS_HOOK_OK=false`），才由本函数接管，保证仍有可用的状态来源。
///
/// 【单一写入者保证】两个写入点由 CAPS_HOOK_OK 互斥：钩子成功 → 只有钩子写；
/// 钩子失败 → 只有本函数写。绝不会出现"同一次按键被翻转两次而抵消"。
fn flip_caps_on_capskey() {
    if CAPS_HOOK_OK.load(Ordering::SeqCst) {
        // 钩子已在工作，它才是唯一写入者 —— 此处不写，避免双写抵消
        return;
    }
    let cur = CAPS_LOCAL_TOGGLE.load(Ordering::SeqCst);
    CAPS_LOCAL_TOGGLE.store(!cur, Ordering::SeqCst);
    dlog(&format!("caps key 0x14 (hook absent) -> local toggle={}", !cur));
}

/// 低级键盘钩子是否安装成功。成功则钩子是 CapsLock 状态的唯一写入者。
static CAPS_HOOK_OK: AtomicBool = AtomicBool::new(false);

/// 【v342】全局键盘钩子改成「按前台归属装/卸」。
///
/// 现场实测：12 个宿主进程各自常驻一个 WH_KEYBOARD_LL（日志里累计 58 个进程
/// 装过），每按一个键系统都要把回调派发到这十几条钩子线程。用户说得对 ——
/// 打游戏按 WASD 是操作不是打字，这些钩子却照样一个键跑十几遍，纯属浪费。
/// 真正需要钩子的只有「前台窗口属于本进程」的那一刻（CapsLock 翻转、
/// Ctrl+Space 中英切换都只对本进程的输入法有意义）。
///
/// 策略：
///   · 本进程的文档拿到焦点 / 自己的键事件进来 ⇒ 安装；
///   · 钩子回调发现前台不是本进程，连续 `HOOK_IDLE_KEYS` 个键 ⇒ 自己退出
///     （退出由钩子线程在消息循环外做 Unhook，见 hook_install 的线程体）。
static HOOK_HANDLE: AtomicIsize = AtomicIsize::new(0);
static HOOK_TID: AtomicU32 = AtomicU32::new(0);
static HOOK_WANTED: AtomicBool = AtomicBool::new(false);
static HOOK_FOREIGN_KEYS: AtomicU32 = AtomicU32::new(0);
const HOOK_IDLE_KEYS: u32 = 3;
/// DllMain 保存的 DLL 自身模块句柄（register.rs 在 DLL_PROCESS_ATTACH 写入），
/// 低级全局钩子必须带"回调所在模块"的有效句柄（见 hook_install）。
pub static DLL_MODULE: AtomicUsize = AtomicUsize::new(0);

/// 上次 CapsLock 按下态（防 auto-repeat 重复计数）
static CAPS_HOOK_DOWN: AtomicBool = AtomicBool::new(false);
/// Ctrl+Alt+M 自测热键的下键边沿状态（防 auto-repeat 连弹菜单）
static DEV_MENU_DOWN: AtomicBool = AtomicBool::new(false);
/// 【v384】Ctrl+Alt+H 下键边沿状态（v386 起已搬到 dada_ui.exe，DLL 侧不再使用）
#[allow(dead_code)]
static HW_HOOK_DOWN: AtomicBool = AtomicBool::new(false);
#[allow(dead_code)]
static HW_HOOK_MS: AtomicUsize = AtomicUsize::new(0);
/// Ctrl+Alt+M 自测热键的上次触发时间戳（同款自愈窗）
static DEV_MENU_MS: AtomicUsize = AtomicUsize::new(0);

/// 钩子回调里的时间戳（usize，给 AtomicUsize 用）。钩子路径只读系统时钟，不分配。
fn hook_now_ms() -> usize {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as usize)
        .unwrap_or(0)
}

/// 【v330】本进程内我们的 TIP 当前是否处于 Activate 态（Deactivate 清 false）。
///
/// 只用做 Ctrl+Space 钩子的作用域闸门：钩子是**进程级**的，若不加这个闸门，
/// 一个还停在激活态、但焦点已经不在它窗口上的老进程会把别的程序的 Ctrl+Space
/// 抢走。
pub static TIP_ACTIVE: AtomicBool = AtomicBool::new(false);
/// 【v397】本进程的 TIP 当前是否真的持有输入焦点（激活 + 收到 OnSetFocus/OnSetThreadFocus/按键，
/// OnKillThreadFocus/Deactivate 清零）。
///
/// 为什么不能只靠 TIP_ACTIVE + 父子进程判断：微信主窗口（Weixin.exe）和它的内置浏览器/小程序
/// 子进程（WeChatAppEx.exe）各自有一份本 DLL。子进程激活过一次后 TIP_ACTIVE 永久为 true，
/// 焦点回到主窗口时其 OnKillThreadFocus 不会清 TIP_ACTIVE；钩子里“前台是父进程”又放行，
/// 于是子进程的钩子把 Ctrl+Space 吞掉并只翻自己那份 ascii，真正打字的父进程完全没切到，
/// 表现就是「微信里 Ctrl+Space 有时没反应、别的窗口正常」。父子结构里只有当前持有焦点的
/// 那一份 TIP 才允许接管热键。
pub static TIP_FOCUSED: AtomicBool = AtomicBool::new(false);
/// Ctrl+Space 下键边沿（防长按 auto-repeat 连翻中英）
static CSPACE_HOOK_DOWN: AtomicBool = AtomicBool::new(false);

/// 低级键盘钩子回调：CapsLock(0x14) 按下边沿翻转本地 toggle。
/// 低级钩子回调运行在安装线程的消息循环中，键盘事件可靠送达（广播给所有钩子，
/// 不竞争）。回调只访问静态 AtomicBool + 写日志，无宿主对象依赖，进程退出安全。
unsafe extern "system" fn caps_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code != HC_ACTION as i32 {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let kb = lparam.0 as *const KBDLLHOOKSTRUCT;
    // 【v362】CapsLock 是**系统级锁定键**，与前台是哪个进程无关：任何程序里按下
    // 都要翻本进程的 toggle。原来这段在「前台不是本进程」的早退之后，切走期间
    // 按的 CapsLock 全丢，切回来 toggle 还是旧值 —— 中文态下大写英文字母被当拼音
    // 吃掉（用户实测：开着大写键在密码框里打不出大写）。
    if !kb.is_null() && (*kb).vkCode == 0x14 {
        let down = wparam.0 as u32 == WM_KEYDOWN || wparam.0 as u32 == WM_SYSKEYDOWN;
        let prev = CAPS_HOOK_DOWN.swap(down, Ordering::SeqCst);
        if down && !prev {
            flip_caps_toggle_by_hook();
        }
    }
    // 【v342】前台已经不是本进程：这个钩子剩下的部分（Ctrl+Space、候选窗）对用户
    // 没有任何用处。第一个落在别人家前台的键顺手把候选窗抹了。
    if !foreground_is_ime_host() {
        let n = HOOK_FOREIGN_KEYS.fetch_add(1, Ordering::SeqCst) + 1;
        if n == 1 {
            // 【v343】兜底：有些宿主切走时根本不发 OnKillThreadFocus。
            hide_cand_if_foreground_left("first foreign key");
        }
        // 【v362】不再按空闲卸载：v342 的「连续 N 键自我卸载」省下的是每键一次
        // 前台 pid 查询，代价却是卸载期间按下的 CapsLock 丢失、切回来大写态就错。
        // 钩子本体只剩一个 pid 比较，常驻成本远小于一次错判。
        return CallNextHookEx(None, code, wparam, lparam);
    }
    HOOK_FOREIGN_KEYS.store(0, Ordering::SeqCst);
    {
        // 【v360 回退】Ctrl+A 一律放行给系统，不做任何拦截。
        //
        // v357~v359 曾在这里吞掉「组词态 Ctrl+A」并清空拼音，用户明确判定为
        // 重大错误：Ctrl+A 是全局通用快捷键，输入法不能按"有没有拼音"改变它的
        // 语义，否则任何场景下按 Ctrl+A 都可能什么都没选中。
        // 「一次清空整串拼音」改用不影响系统的 **Ctrl+退格**（见 handle_key 的
        // 退格分支）：无拼音时该组合原样交给宿主删词。
        // 【v202 自测通道】Ctrl+Alt+M 在鼠标处弹主题菜单。主路径是语言栏右键，
        // 但那条要人手点任务栏图标，我没法自动化；留这个组合键让我能用 SendKeys
        // 自己触发 + 截图核对样式，避免"只过语法检查就交付"。
        // 下键吞掉（返回 1）：不让宿主应用把 Alt+M 当成自己的菜单助记符；
        // 上行照常放行，同时把边沿标志复位（否则下一次按下检测不到边沿）。
        // 【v205】菜单里要问 daemon 当前方案（阻塞 TCP，connect 无超时），所以必须
        // 甩到独立线程：v204 实测在钩子里直接调用几次之后热键就再也不响应 ——
        // 低级钩子回调超过 LowLevelHooksTimeout(默认 3s) 会被系统静默摘掉。
        if (*kb).vkCode == 0x4D && modifier_held(VK_CONTROL) && modifier_held(VK_MENU) {
            let down = wparam.0 as u32 == WM_KEYDOWN || wparam.0 as u32 == WM_SYSKEYDOWN;
            if down {
                let prev = DEV_MENU_DOWN.swap(true, Ordering::SeqCst);
                let now = hook_now_ms();
                let last = DEV_MENU_MS.load(Ordering::SeqCst);
                // 同 v384：1s 自愈窗，keyup 被抢走也不会"一次后就死"
                if !prev || now.saturating_sub(last) > 1000 {
                    DEV_MENU_MS.store(now, Ordering::SeqCst);
                    dlog("dev hotkey Ctrl+Alt+M -> theme schema menu");
                    std::thread::spawn(crate::menu_window::show_schema_menu_at_cursor);
                    return LRESULT(1);
                }
            } else {
                DEV_MENU_DOWN.store(false, Ordering::SeqCst);
            }
        }
        // 【v386】Ctrl+Alt+H 手写窗热键已搬到单例 UI 进程 dada_ui.exe
        // （RegisterHotKey 全局注册，不再依赖各宿主进程的低级键盘钩子）。
        // 这里只保留热键之外的分支。
        // 【v330】Ctrl+Space 中英切换 —— 交给低级钩子，**这是唯一可信入口**。
        //
        // 为什么不在 TSF 键事件里做：msctf 把 Ctrl+Space 当系统热键在**分发前**
        // 吃掉，TIP 的 OnTestKeyDown/OnKeyDown 根本收不到。日志实证：
        // 8MB + 17MB 两份 dada_tsf.log 里 `Ctrl+Space -> ascii=` 与
        // `OPENCLOSE(Ctrl held)` **各 0 次**，而同一时期的 CapsLock 钩子行成百上千
        // —— 就是「在 PowerShell 里按 Ctrl+空格没反应」的直接原因（用户报的现象
        // 在记事本/微信里同样成立，只是他先在 PS 里撞见）。
        //
        // 低级钩子在输入**分发之前**同步触发，还能吞键（宿主/PSReadLine 都收不到），
        // 所以在这里接管。闸门三条，缺一不可：
        //   1. 前台窗口属于本进程 —— 只接管「正在用本进程输入法的那个窗口」；
        //   2. 本进程 TIP 处于 Activate 态 —— 换到别的输入法就不抢；
        //   3. 设置里中英快捷键是开的（`shortcut_cn_en`）。
        // 组词中不切也不吞键（与旧 OPENCLOSE 路径「composing 不切」语义一致），
        // 把键留给候选选择/上屏。
        if !kb.is_null() && (*kb).vkCode == 0x20 {
            let down = wparam.0 as u32 == WM_KEYDOWN || wparam.0 as u32 == WM_SYSKEYDOWN;
            let prev = CSPACE_HOOK_DOWN.swap(down, Ordering::SeqCst);
            if down
                && !prev
                && modifier_held(VK_CONTROL)
                && !modifier_held(VK_MENU)
                && !shift_held()
            {
                let active = TIP_ACTIVE.load(Ordering::SeqCst);
                let fg_ok = foreground_is_ime_host();
                let enabled = crate::config::current().shortcut_cn_en;
                let composing = is_any_composing();
                // 【v390】组词中也要能切英文（用户 2026-12-24：「只打了拼音还没上屏，
                // 按 Ctrl+Space 切英文无效」）。旧闸门 `!composing` 直接跳过。
                // 组词中切英文不能只翻原子标志：得先把当前拼音上屏/清掉 + 通知引擎
                // SetAsciiMode，这些只能在 TSF 线程做 —— 投递到 TSF 消息窗处理。
                if active && fg_ok && enabled {
                    if composing {
                        if crate::box_translate::post_cspace_toggle() {
                            // 吞键：别让宿主/PSReadLine 同时收到这发 Ctrl+Space。
                            return LRESULT(1);
                        }
                        // 消息窗不在（未 Activate）→ 退化为旧的纯标志翻转
                        dlog("v390 hook composing Ctrl+Space: msg window absent, fallback toggle");
                    }
                    toggle_ascii_from_hook();
                    // 吞键：应用/PSReadLine 收不到（PSReadLine 默认把 Ctrl+Space 绑到
                    // MenuComplete，不吞的话会边切中英边弹补全菜单）。
                    return LRESULT(1);
                }
                // 闸门挡住时也留一行：下一轮排查能直接看出是「钩子没跑」「本进程没激活」
                // 「前台窗口不认得」还是「正在组词」，不用再猜。
                dlog(&format!(
                    "hook Ctrl+Space skipped (active={active} focused={} fg_ok={fg_ok} fg_pid={} self={} enabled={enabled} composing={composing})",
                    TIP_FOCUSED.load(Ordering::SeqCst),
                    foreground_pid(),
                    std::process::id()
                ));
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// 【v190】CapsLock 状态写入点 —— 由低级键盘钩子调用。
///
/// 【为何钩子才是真源（实测数据）】dada_tsf.log 里
/// `caps key 0x14 -> ...`（TSF 键事件流）**出现 0 次**，
/// 而 `caps hook 0x14 down -> local toggle=...` 在同一时间窗口出现多次 ——
/// **TSF 的 OnTestKeyDown 根本不收 CapsLock(0x14) 事件**（msctf 把锁定键
/// 当系统键消化掉了），只有 WH_KEYBOARD_LL 钩子能可靠看到。
///
/// v188 曾误判为"双写者互相抵消"，把钩子的翻转删掉、只留 TSF 事件流 ——
/// 那样在本机上 CapsLock 会**完全失效**（事件流永不触发，toggle 永不翻转）。
/// 现回退为「钩子是唯一写入者」。
///
/// 【时序保证】WH_KEYBOARD_LL 回调由系统在输入**分发之前**同步调用（输入被
/// 阻塞直到回调返回），因此本翻转必然发生在后续字母键进入 TSF 之前 ——
/// 这正是日志里 `caps=true/false` 与用户实际操作严格对应的原因。
fn flip_caps_toggle_by_hook() {
    let cur = CAPS_LOCAL_TOGGLE.load(Ordering::SeqCst);
    CAPS_LOCAL_TOGGLE.store(!cur, Ordering::SeqCst);
    dlog(&format!("caps hook 0x14 down -> local toggle={}", !cur));
}

/// 【v330】前台窗口是否属于本进程（Ctrl+Space 钩子的作用域闸门）。
///
/// 钩子是进程级的：同一个 DLL 可能同时住在十几个宿主里，每个都有自己的钩子线程。
/// 不加这个闸门，只要某个老进程还停在 Activate 态（TIP_ACTIVE 未清），它就会把
/// **别的程序**里按下的 Ctrl+Space 抢走并切自己的 ascii，表现为「在 A 里按，B 里
/// 图标变了」。加了闸门就只有「前台窗口本来就是本进程」的那一份钩子会动手。
fn foreground_is_this_process() -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return false;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        pid != 0 && pid == std::process::id()
    }
}

/// 【v331】前台窗口的 pid（诊断 + 多进程宿主闸门用）。
fn foreground_pid() -> u32 {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return 0;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        pid
    }
}

/// 本进程的父进程 pid（0 = 还没取到）。多进程宿主闸门用，取到后恒定。
static SELF_PARENT_PID: AtomicU32 = AtomicU32::new(0);

/// 取一次本进程父 pid 并缓存（Toolhelp 快照，只在第一次按键时走一遍）。
fn ensure_self_parent_pid() {
    if SELF_PARENT_PID.load(Ordering::SeqCst) != 0 {
        return;
    }
    unsafe {
        use windows::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        };
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return;
        };
        let me = std::process::id();
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                if entry.th32ProcessID == me {
                    SELF_PARENT_PID.store(entry.th32ParentProcessID, Ordering::SeqCst);
                    break;
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        drop(snap);
    }
}

/// 【v331】Ctrl+Space 的作用域闸门（取代 v330 的 `foreground_is_this_process`）。
///
/// 2026-11-20 实测：daa-desktop 里按 Ctrl+空格，**顶层窗口属于父进程**
/// （`daa-desktop.exe`, pid=48340），而真正吃键、真正出候选的 TIP 实例在
/// **子进程** `msedgewebview2.exe`（pid=30036）里 —— 父进程钩子翻转了自己那份
/// ascii（日志 `hook Ctrl+Space -> ascii=true`），子进程那份纹丝不动，
/// 下一键照样按中文处理 = 用户看到的"按了没反应"。
/// Electron / WebView2 / QtWebEngine / 新版微信 QQ 全是这个结构，所以闸门必须
/// 同时认「我自己」和「我的父进程」。
fn foreground_is_ime_host() -> bool {
    let fg = foreground_pid();
    if fg == 0 {
        return false;
    }
    if fg == std::process::id() {
        return true;
    }
    ensure_self_parent_pid();
    if fg != SELF_PARENT_PID.load(Ordering::SeqCst) {
        return false;
    }
    // 【v397】父进程前台不等于本子进程在接管输入：微信等宿主里父进程自己也挂着本 DLL，
    // 子进程失焦后 TIP_ACTIVE 仍是 true；必须确认本进程当前确实持有焦点/在收按键，
    // 否则子进程钩子会先吞掉 Ctrl+Space，真正打字的父进程永远切不了中英。
    TIP_FOCUSED.load(Ordering::SeqCst)
}

/// 【v343】残留候选窗治理：**失焦后如果前台已经不是本进程，直接抹掉候选窗**。
///
/// 实测现场（用户截图）：切到游戏后，屏幕上还糊着两排候选「1.啊啊啊啊啊啊…」
/// 「1.第五位…」，鼠标移上去也没有反应，只能等下次打字才消失。
///
/// 为什么旧逻辑留着它：`CandidateWindow::hide()` 在组词态/展开态**故意不隐藏**
/// （防微信/Electron 每敲一段 EndComposition 就把候选闪没）；而失焦
/// （OnKillThreadFocus）更是明确"只记时间、不动候选"。于是「组词中 Alt-Tab 走人」
/// 这条路径没有任何人会去收窗 —— 那是宿主进程里的 WS_EX_TOPMOST 窗口，
/// 换到游戏/桌面后照样压在最上面。
///
/// 所以这里用"前台归属"做判据，而不是"有没有在组词"：只要前台不是本进程
/// （含父进程，Electron/WebView2 结构），候选窗就没有理由留在屏幕上。
/// 走 `hide_now()`：清 state + 立刻 SW_HIDE，不走宽限期，也不看 expanded/composing。
fn hide_cand_if_foreground_left(why: &str) {
    if foreground_is_ime_host() {
        return;
    }
    if let Ok(g) = crate::cand_window::slot().lock() {
        if let Some(cw) = g.as_ref() {
            cw.hide_now();
            dlog(&format!("v343 cand force-hide (foreground left us, {why})"));
        }
    }
}

/// 失焦时预约一次"稍后再看"：Alt-Tab 的那一瞬间前台可能还没切成目标窗口
/// （OnKillThreadFocus 常常早于焦点真正落到对方窗口），所以先看一次，不成立就
/// 300ms 后再看一次。用原子闸门保证同一时刻只有一个延时检查线程。
static UNFOCUS_HIDE_PENDING: AtomicBool = AtomicBool::new(false);
fn schedule_cand_hide_on_unfocus() {
    hide_cand_if_foreground_left("immediate");
    if UNFOCUS_HIDE_PENDING.swap(true, Ordering::SeqCst) {
        return;
    }
    // 不能直接 std::thread::spawn：宿主进程正在退出/受限令牌下创建线程会
    // PermissionDenied(5)，std 的 spawn 失败直接 panic，穿过 extern "system"
    // 就是整个宿主进程闪退（timeflow 2026-12-27 22:34 即此路径）。失败只是少了
    // 一次 300ms 后的兜底隐藏，不影响正确性，所以用 Builder 并吞掉错误。
    let _ = std::thread::Builder::new()
        .name("dada-unfocus-hide".into())
        .spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(300));
            UNFOCUS_HIDE_PENDING.store(false, Ordering::SeqCst);
            hide_cand_if_foreground_left("after 300ms");
        });
}

/// 【v330】钩子线程里的中英切换。
///
/// 钩子线程是**普通线程**：没进 COM 公寓，也不在 TSF 的线程上。所以这里只做
/// 「纯原子 + 后台 TCP」，**绝不**直接调 `lang_bar::refresh_text()` ——
/// 那是拿裸 `ITfLangBarItemSink` 指针逐个 `OnUpdate`，跨单元调用会直接崩宿主
/// （这正是 v304 那批 failfast 的机制）。语言栏重画改为投递到 TSF 线程上的
/// 消息窗口（`WM_DADA_LANGBAR_REFRESH`），窗口不存在就跳过（下次焦点变化会重画）。
fn toggle_ascii_from_hook() {
    let new_ascii = !crate::lang_bar::SHARED_ASCII.load(Ordering::SeqCst);
    crate::lang_bar::SHARED_ASCII.store(new_ascii, Ordering::SeqCst);
    send_ascii_fire_and_forget(new_ascii);
    LAST_CSPACE_MS.store(now_ms(), Ordering::SeqCst);
    dlog(&format!("hook Ctrl+Space -> ascii={new_ascii}"));
    crate::box_translate::post_langbar_refresh();
}

/// 【v342】按需安装全局键盘钩子（前台归属策略见 HOOK_* 注释）。
fn hook_install() {
    if HOOK_WANTED.swap(true, Ordering::SeqCst) {
        return; // 已经在装 / 已装
    }
    // 【v362】在**调用线程**（TSF 按键线程，输入队列里就有最新键盘状态）同步一次
    // CapsLock。钩子线程是新建的普通线程，GetKeyboardState 读的是它自己的空队列，
    // 同步值可能永远是 false —— 「切回来大写态失效」的另一个来源。
    unsafe {
        let sys_on = GetKeyState(VK_CAPITAL.0 as i32) as u16 & 0x0001 != 0;
        let before = CAPS_LOCAL_TOGGLE.load(Ordering::SeqCst);
        if sys_on != before {
            CAPS_LOCAL_TOGGLE.store(sys_on, Ordering::SeqCst);
            dlog(&format!(
                "v362 caps resync on hook install: {before} -> {sys_on}"
            ));
        }
    }
    std::thread::spawn(|| unsafe {
        use windows::core::PCWSTR;
        // 先建线程消息队列：PostThreadMessageW 必须打到已存在的队列上，
        // 否则 tid 还没存下来就卸载会直接失败。
        let mut msg0 = MSG::default();
        let _ = PeekMessageW(&mut msg0, None, 0, 0, PM_NOREMOVE);
        HOOK_TID.store(GetCurrentThreadId(), Ordering::SeqCst);
        // 每次安装都重新同步一次系统 CapsLock：卸载期间用户可能按过 CapsLock，
        // 本地 toggle 必须重新对齐（读取方式与 init_caps_from_system 一致，
        // 不用 GetAsyncKeyState 的最低位 —— 那是一次性锁存位，读一次就清）。
        let mut ks = [0u8; 256];
        if GetKeyboardState(&mut ks).is_ok() {
            CAPS_LOCAL_TOGGLE.store((ks[VK_CAPITAL.0 as usize] & 0x01) != 0, Ordering::SeqCst);
        }
        // 【v180】直接用 DllMain 保存的 DLL 自身模块句柄（register.rs 在 DLL_PROCESS_ATTACH 写入），
        // 低级全局钩子(线程=0)必须带"回调所在模块"的有效句柄：
        //   - hMod=NULL        → 1426 ERROR_INVALID_HOOK_FILTER(无效的挂接程序类型)
        //   - hMod=EXE 句柄    → 回调在 DLL 内，模块校验不匹配 → 同样 1426
        // DllMain 的 module 参数就是本 DLL 句柄，100% 匹配，不再依赖运行时反查。
        let dll_hmod = DLL_MODULE.load(Ordering::SeqCst);
        let hook_hmod = if dll_hmod == 0 {
            // 理论不可达(DllMain 必先于任何 COM 回调)；兜底反查回调地址所在模块
            let mut hmod = HMODULE::default();
            let addr = caps_hook_proc as usize as *const u16;
            let _ = GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                PCWSTR(addr),
                &mut hmod,
            );
            if hmod.0.is_null() {
                dlog("caps hook: DLL_MODULE=0 且反查失败, 放弃安装");
                HOOK_WANTED.store(false, Ordering::SeqCst);
                HOOK_TID.store(0, Ordering::SeqCst);
                return;
            }
            Some(HINSTANCE(hmod.0))
        } else {
            Some(HINSTANCE(dll_hmod as *mut core::ffi::c_void))
        };
        match SetWindowsHookExW(
            WINDOWS_HOOK_ID(13), // WH_KEYBOARD_LL（十进制 13！0x13=19 是无效钩子 ID → 1426）
            Some(caps_hook_proc),
            hook_hmod,
            0,
        ) {
            Ok(hook) => {
                HOOK_HANDLE.store(hook.0 as isize, Ordering::SeqCst);
                CAPS_HOOK_OK.store(true, Ordering::SeqCst);
                HOOK_FOREIGN_KEYS.store(0, Ordering::SeqCst);
                dlog("caps hook installed ok (foreground-scoped, sole caps writer)");
                let mut msg = MSG::default();
                loop {
                    let r = GetMessageW(&mut msg, None, 0, 0);
                    if r == BOOL(0) || r == BOOL(-1) {
                        break;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let _ = UnhookWindowsHookEx(hook);
                // 【v342】只在「登记的仍是我这条」时才清状态：Deactivate→Activate
                // 快切会先卸后装，旧线程收尾若盲清，会把新线程刚写好的 HOOK_TID /
                // HOOK_WANTED 抹掉 —— 下一次卸载就找不到线程，钩子留下来不走。
                if HOOK_HANDLE.load(Ordering::SeqCst) == hook.0 as isize {
                    HOOK_HANDLE.store(0, Ordering::SeqCst);
                    HOOK_TID.store(0, Ordering::SeqCst);
                    CAPS_HOOK_OK.store(false, Ordering::SeqCst);
                    HOOK_FOREIGN_KEYS.store(0, Ordering::SeqCst);
                    HOOK_WANTED.store(false, Ordering::SeqCst);
                }
                dlog("caps hook uninstalled (left foreground)");
            }
            Err(e) => {
                dlog(&format!("caps hook install FAILED: {}", e));
                HOOK_TID.store(0, Ordering::SeqCst);
                HOOK_WANTED.store(false, Ordering::SeqCst);
            }
        }
    });
}

/// 【v342】请求卸载钩子：投递 WM_QUIT 让钩子线程自己跳出消息循环并 Unhook
/// （在钩子回调里直接 Unhook 自己是不安全的，必须回到循环外做）。
fn hook_uninstall() {
    let tid = HOOK_TID.load(Ordering::SeqCst);
    if !HOOK_WANTED.swap(false, Ordering::SeqCst) && tid == 0 {
        return;
    }
    if tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(tid, 0x0012, WPARAM(0), LPARAM(0)); // WM_QUIT
        }
        dlog("caps hook uninstall requested");
    }
}


/// 【v56 续打光标】回退插入（comp=None，SetText 到选区）后把光标移到插入文本末尾。
/// 正常组词提交靠 commit2 的 EndComposition 收尾移动光标；回退路径没有 composition，
/// 不手动移动就会把光标留在插入文本前面 → 残余拼音组词插到刚上屏词前面（乱序）。
unsafe fn move_caret_end(ec: u32, ctx: &ITfContext, range: &ITfRange) {
    if let Ok(r) = range.Clone() {
        let _ = r.Collapse(ec, TF_ANCHOR_END);
        let sel = [TF_SELECTION {
            range: ManuallyDrop::new(Some(r)),
            style: TF_SELECTIONSTYLE { ase: TF_AE_END, fInterimChar: false.into() },
        }];
        let _ = ctx.SetSelection(ec, &sel);
        dlog("commit1 fallback caret -> end");
    }
}

fn vkey_to_char(vkey: u32, shift: bool) -> char {
    match vkey {
        0x20 => ' ',
        0x30..=0x39 => {
            if shift {
                // 【v378】US 布局 Shift+数字 是 `)!@#$%^&*(`（**从 0 键起算**：
                // 0→) 1→! 2→@ 3→# 4→$ 5→% 6→^ 7→& 8→* 9→( ）。
                // 原写法 `b"!@#$%^&*()"[vkey - 0x30]` 少了 0 键那个 `)`，
                // 整行错开一位：1 打出 @、2 打出 #、5 打出 ^、9 打出 )、
                // 0 反而打出 !。用户报「Shift 加数字符号不对」就是这个。
                b")!@#$%^&*("[vkey as usize - 0x30] as char
            } else {
                (b'0' + (vkey - 0x30) as u8) as char
            }
        }
        0x41..=0x5A => {
            if shift {
                (b'A' + (vkey - 0x41) as u8) as char
            } else {
                (b'a' + (vkey - 0x41) as u8) as char
            }
        }
        0xBA => {
            if shift {
                ':'
            } else {
                ';'
            }
        }
        0xBB => {
            if shift {
                '+'
            } else {
                '='
            }
        }
        0xBC => {
            if shift {
                '<'
            } else {
                ','
            }
        }
        0xBD => {
            if shift {
                '_'
            } else {
                '-'
            }
        }
        0xBE => {
            if shift {
                '>'
            } else {
                '.'
            }
        }
        0xBF => {
            if shift {
                '?'
            } else {
                '/'
            }
        }
        0xC0 => {
            if shift {
                '~'
            } else {
                '`'
            }
        }
        0xDB => {
            if shift {
                '{'
            } else {
                '['
            }
        }
        0xDC => {
            if shift {
                '|'
            } else {
                '\\'
            }
        }
        0xDD => {
            if shift {
                '}'
            } else {
                ']'
            }
        }
        0xDE => {
            if shift {
                '"'
            } else {
                '\''
            }
        }
        _ => '\0',
    }
}

/// 【v285】拿不到实时 / 系统 caret 时，决定能否用「上一次有效坐标」代替鼠标。
/// 纯函数：单测可钉死"零坐标 / 已换窗口"绝不误用旧位置。
fn caret_fallback(last_good: (i32, i32), in_foreground: bool) -> Option<(i32, i32)> {
    if (last_good.0 != 0 || last_good.1 != 0) && in_foreground {
        Some(last_good)
    } else {
        None
    }
}

/// 屏幕坐标是否落在**当前前台窗口**矩形内。缓存的 caret 坐标可能来自上一个
/// 应用/窗口，拿来定位切换提示会把气泡钉到屏幕左上角，所以先过这道校验。
fn point_in_foreground(x: i32, y: i32) -> bool {
    unsafe {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect};
        let mut wr = RECT::default();
        GetWindowRect(GetForegroundWindow(), &mut wr)
            .map(|_| x >= wr.left && x <= wr.right && y >= wr.top && y <= wr.bottom)
            .unwrap_or(false)
    }
}

// 候选窗定位回退：focus_context 缺失或 GetScreenExt 失败时用鼠标位置，
// 避免候选窗显示到屏幕左上角 (0,0)（Chromium 等宿主 GetFocus 常失败）。
fn cursor_pos() -> (i32, i32) {
    unsafe {
        let mut pt = windows::Win32::Foundation::POINT::default();
        let ok = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
        if ok.is_ok() {
            (pt.x, pt.y + 24)
        } else {
            (0, 0)
        }
    }
}

#[cfg(test)]
mod v285_tests {
    use super::*;

    /// 这些用例共用进程级全局状态，必须串行。
    static TEST_LOCK: Mutex<()> = Mutex::new(());
    fn lock() -> std::sync::MutexGuard<'static, ()> {
        TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn key(ch: char) -> KeyStroke {
        KeyStroke {
            vkey: ch.to_ascii_uppercase() as u32,
            ch,
            ctrl: false,
            shift: false,
            alt: false,
        }
    }

    #[test]
    fn replay_is_sid_scoped_and_expires() {
        let _g = lock();
        replay_clear();
        let sid = 0xAA00_0001u64;
        replay_save(sid, vec![key('t'), key('u')]);
        assert_eq!(replay_peek(sid, now_ms()).unwrap().len(), 2);
        // 另一个会话绝不拿到这一串，并且顺手作废
        assert!(replay_peek(sid + 1, now_ms()).is_none());
        replay_save(sid, vec![key('a')]);
        assert!(replay_peek(sid, now_ms() + REPLAY_TTL_MS + 1).is_none());
        replay_clear();
    }

    #[test]
    fn trace_keeps_last_n_and_plain_letters_only() {
        let _g = lock();
        let sid = 0xAA00_0002u64;
        trace_set(sid, Vec::new());
        for i in 0..(REPLAY_MAX_KEYS + 8) {
            trace_append(sid, key(char::from(b'a' + (i % 26) as u8)));
        }
        assert_eq!(trace_get(sid).len(), REPLAY_MAX_KEYS);
        // 换会话自动清空，绝不把上一个应用的拼音串过去
        assert!(trace_get(sid + 1).is_empty());
        assert!(key('t').is_plain_letter());
        let mut ctrl = key('t');
        ctrl.ctrl = true;
        assert!(!ctrl.is_plain_letter());
        trace_set(sid, Vec::new());
    }

    #[test]
    fn abandon_keys_never_replay() {
        assert!(is_abandon_key(0x0D));
        assert!(is_abandon_key(0x1B));
        assert!(!is_abandon_key(0x41));
        assert!(!replay_allowed_for(0x0D, false, false));
        assert!(!replay_allowed_for(0x41, true, false)); // Ctrl+T
        assert!(replay_allowed_for(0x41, false, false));
    }

    #[test]
    fn replay_save_caps_keys() {
        let _g = lock();
        let sid = 0xAA00_0003u64;
        let keys: Vec<KeyStroke> = (0..(REPLAY_MAX_KEYS + 5))
            .map(|i| key(char::from(b'a' + (i % 26) as u8)))
            .collect();
        replay_save(sid, keys.clone());
        let got = replay_peek(sid, now_ms()).unwrap();
        assert_eq!(got.len(), REPLAY_MAX_KEYS);
        assert_eq!(got, keys[keys.len() - REPLAY_MAX_KEYS..]);
        replay_clear();
    }

    #[test]
    fn caret_fallback_prefers_last_good_but_never_stale() {
        assert_eq!(caret_fallback((320, 240), true), Some((320, 240)));
        // 坐标已经不在当前前台窗口里（换了应用）⇒ 绝不把候选窗甩过去
        assert_eq!(caret_fallback((320, 240), false), None);
        // 从未拿到过有效 caret ⇒ 老老实实退回鼠标
        assert_eq!(caret_fallback((0, 0), true), None);
    }
}

/// 【v378】`vkey_to_char` 是「按键 → 字符」的唯一来源，DLL 认领的标点、
/// 组词中按符号一次性上屏「首选词+标点」全走它。Shift 行的表历史上整行
/// 错开一位（1 出 @、0 出 !），用户只能在真机上撞见，所以在这里钉死全表。
#[cfg(test)]
mod v378_tests {
    use super::vkey_to_char;

    #[test]
    fn shift_digit_row_matches_us_layout() {
        // US 布局：1→! 2→@ 3→# 4→$ 5→% 6→^ 7→& 8→* 9→( ，0→)
        let expect = ['!', '@', '#', '$', '%', '^', '&', '*', '('];
        for (i, want) in expect.iter().enumerate() {
            let vkey = 0x31 + i as u32; // 0x31='1' … 0x39='9'
            assert_eq!(
                vkey_to_char(vkey, true),
                *want,
                "Shift+{} 应为 {:?}",
                i + 1,
                want
            );
        }
        assert_eq!(vkey_to_char(0x30, true), ')', "Shift+0 应为 )");
        // 非 Shift 仍是数字本身
        for vkey in 0x30..=0x39u32 {
            assert_eq!(vkey_to_char(vkey, false), char::from(b'0' + (vkey - 0x30) as u8));
        }
    }

    #[test]
    fn shift_symbol_rows_match_us_layout() {
        let cases = [
            (0xBAu32, ':', ';'),
            (0xBB, '+', '='),
            (0xBC, '<', ','),
            (0xBD, '_', '-'),
            (0xBE, '>', '.'),
            (0xBF, '?', '/'),
            (0xC0, '~', '`'),
            (0xDB, '{', '['),
            (0xDC, '|', '\\'),
            (0xDD, '}', ']'),
            (0xDE, '"', '\''),
        ];
        for (vkey, shifted, plain) in cases {
            assert_eq!(vkey_to_char(vkey, true), shifted, "vkey=0x{vkey:X} shift");
            assert_eq!(vkey_to_char(vkey, false), plain, "vkey=0x{vkey:X}");
        }
    }
}

