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
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::os::windows::process::CommandExt;
use windows::core::{implement, Interface, IUnknown, IUnknownImpl, GUID, Ref, Result, BOOL};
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
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, GetCurrentThreadId, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId,
    SetWindowsHookExW, CallNextHookEx, KBDLLHOOKSTRUCT, GetMessageW, TranslateMessage,
    DispatchMessageW, WINDOWS_HOOK_ID, HHOOK, MSG, HC_ACTION, WM_KEYDOWN, WM_SYSKEYDOWN,
};

const DAEMON_ADDR: &str = "127.0.0.1:5557";
/// 【v191】TCP 连接超时。此前 `TcpStream::connect` 无超时，实测最坏 2040ms，
/// 而它跑在 TSF 回调（宿主 UI 线程）上 → 打不出字 + 应用卡死。压到 60ms 兜住。
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(60);
/// 最近一次 TCP 连接尝试时刻（ms），用于失败后的退避限频
static LAST_CONNECT_TRY_MS: AtomicU64 = AtomicU64::new(0);
/// 连续连接失败次数，用于指数退避（封顶 3 → 1200ms）
static CONNECT_FAIL_STREAK: AtomicU32 = AtomicU32::new(0);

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
pub fn dlog(msg: &str) {
    // 热路径降噪：高频调试日志直接丢弃
    if msg.starts_with("sync edit")
        || msg.starts_with("sync StartComp")
        || msg.starts_with("sync SetText")
        || msg.starts_with("commit1")
        || msg.starts_with("commit2")
        || msg.starts_with("handle_key ENTER")
        || msg.starts_with("OnKeyDown")
        || msg.starts_with("OnTestKeyDown")
    {
        return;
    }


    // 【v48 回退】v47 的内存队列+后台刷盘线程，在首次 dlog（发生在文本服务
    // Activate / DLL 激活路径）里 call_once 惰性 thread::spawn——Windows 加载器锁
    // 下建线程未定义行为，实测新进程全部无法激活（记事本反复打开无光标、零日志）。
    // 性能收益远不值这个代价，回退为同步写。卡顿另有真因（见 commit2 竞态），不用日志线程解决。
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(data_dir().join("dada_tsf.log"))
    {
        let _ = writeln!(f, "[{}] pid={} {}", chrono_lite(), std::process::id(), msg);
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

impl ITfEditSession_Impl for EditSession_Impl {
    fn DoEditSession(&self, ec: u32) -> Result<()> {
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
    /// daemon 杩炴帴
    pub conn: Mutex<Option<TcpStream>>,
    /// 鍊欓€夌獥
    pub cand: Mutex<Option<CandidateWindow>>,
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
    pub searchhost: AtomicBool,
    /// 缁勮瘝鏂囨湰闀垮害锛堝瓧绗︽暟锛夛紝鐢ㄤ簬绾?selection 缁勮瘝鏂规
    pub comp_len: AtomicI32,
    /// 鍏夋爣灞忓箷浣嶇疆锛堢紪杈戜細璇濆唴 GetTextExt 鑾峰彇锛屽€欓€夌獥瀹氫綅鐢級
    pub caret_pos: Mutex<(i32, i32)>,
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
    /// 展开态高亮列 0..cols-1
    pub cand_col: AtomicU32,
    /// 展开时当前行 0..4
    pub cand_row: AtomicU32,
    /// 最近一次 OnKillThreadFocus 时间戳（ms）：QQ 弹窗会短暂失焦，
    /// 不在此清组词；换文档时用它判断是否刚闪烁过焦点
    pub focus_lost_ms: AtomicU64,
    /// 上次焦点 DocumentMgr 裸指针（判真正换窗口/文档；0=未知）
    pub focus_doc_id: AtomicU64,
}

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
            conn: Mutex::new(None),
            cand: Mutex::new(None),
            cand_horizontal: AtomicBool::new(true),
            focus_hwnd: AtomicI64::new(0),
            key_sink: Mutex::new(None),
            key_sink_thread: AtomicU32::new(0),
            layout_last_ms: AtomicU64::new(0),
            last_commit_ms: AtomicU64::new(0),
            searchhost: AtomicBool::new(false),
            comp_len: AtomicI32::new(0),
            caret_pos: Mutex::new((0, 0)),
            game_check_ms: AtomicU64::new(0),
            ascii_mode: AtomicBool::new(false),
            game_forced_ascii: AtomicBool::new(false),
            offline: AtomicBool::new(false),
            cand_rebuild_ms: AtomicU64::new(0),
            term_grace_ms: AtomicU64::new(0),
            need_daemon_reset: AtomicBool::new(false),
            cand_expanded: AtomicBool::new(false),
            preedit_len: AtomicI32::new(0),
            cand_col: AtomicU32::new(0),
            cand_row: AtomicU32::new(0),
            focus_lost_ms: AtomicU64::new(0),
            focus_doc_id: AtomicU64::new(0),
        }
    }
}

impl DadaTsf {
    /// 杩炴帴 daemon锛堟儼鎬э紝澶辫触闈欓粯鈥斺€斿悗缁姹備細閲嶈瘯锛?
    pub fn connect(&self) -> bool {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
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
        let backoff = 300u64 << streak;
        if last != 0 && now.saturating_sub(last) < backoff {
            self.offline.store(true, Ordering::SeqCst);
            return false;
        }
        LAST_CONNECT_TRY_MS.store(now, Ordering::SeqCst);
        let addr: std::net::SocketAddr = match DAEMON_ADDR.parse() {
            Ok(a) => a,
            Err(_) => {
                self.offline.store(true, Ordering::SeqCst);
                return false;
            }
        };
        match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            Ok(mut s) => {
                let _ = s.set_nodelay(true);
                *conn = Some(s);
                CONNECT_FAIL_STREAK.store(0, Ordering::SeqCst);
                true
            }
            Err(_) => {
                CONNECT_FAIL_STREAK.fetch_add(1, Ordering::SeqCst);
                // daemon 涓嶅湪锛堥娆″惎鍔?鐑洿鏂板悗锛夆啋 鑷姩鎷夎捣锛屾洿鏂板厤閲嶅惎
                static SPAWNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                if !SPAWNED.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    // CREATE_NO_WINDOW=0x08000000锛歞aemon 鏄帶鍒跺彴绋嬪簭锛屼笉寮归粦绐?
                    // 【v81】spawn+等待全部移入后台线程，杜绝 UI 线程 sleep 卡死宿主
                    std::thread::spawn(|| {
                    let _ = std::process::Command::new(install_dir().join("dada_engine.exe"))
                        .creation_flags(0x08000000)
                        .spawn();
                    // 绛夊緟 daemon 灏辩华鍚庨噸杩?
                    for _ in 0..40 {
                        std::thread::sleep(std::time::Duration::from_millis(150));
                        // 【v191】同样加超时：本线程是后台线程，但超时能避免它长期悬挂
                        if let Ok(a) = DAEMON_ADDR.parse::<std::net::SocketAddr>() {
                            if TcpStream::connect_timeout(&a, CONNECT_TIMEOUT).is_ok() {
                                CONNECT_FAIL_STREAK.store(0, Ordering::SeqCst);
                                return;
                            }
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
        if !self.connect() {
            self.offline.store(true, Ordering::SeqCst);
            return TsfResponse::default();
        }
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let Some(stream) = conn.as_mut() else {
            self.offline.store(true, Ordering::SeqCst);
            return TsfResponse::default();
        };
        // 关键：socket 读写必须限时。若 daemon 卡死/响应慢而无超时，
        // 键盘线程会无限阻塞（表现为输入法整体卡死）。
        // 200ms 超时 → 请求失败返回 default（按键放行，输入法降级直通），
        // daemon 恢复后 connect 自动重连。
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(200)));
        let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(200)));
        let frame = encode_request(&req);
        if stream.write_all(&frame).is_err() {
            *conn = None;
            self.offline.store(true, Ordering::SeqCst);
            return TsfResponse::default();
        }
        let mut buf = Vec::new();
        let mut tmp = [0u8; 8192];
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(200);
        loop {
            if buf.len() >= 12 {
                let magic = u32::from_le_bytes(buf[0..4].try_into().unwrap_or([0; 4]));
                let len = u32::from_le_bytes(buf[8..12].try_into().unwrap_or([0; 4])) as usize;
                if buf.len() >= 12 + len && magic == PROTO_MAGIC {
                    let resp = decode_response(&buf).map(|(r, _)| r).unwrap_or_default();
                    let el = deadline.elapsed().as_millis();
                    if el > 50 {
                        dlog(&format!("request slow {}ms handled={} composing={}", el, resp.handled, resp.composing));
                    }
                    if !resp.commit_text.is_empty() {
                        dlog(&format!(
                            "resp commit={:?} handled={} composing={} preedit={:?}",
                            resp.commit_text, resp.handled, resp.composing, resp.preedit
                        ));
                    }
                    return resp;
                }
            }
            if std::time::Instant::now() > deadline {
                *conn = None;
                self.offline.store(true, Ordering::SeqCst);
                return TsfResponse::default();
            }
            match stream.read(&mut tmp) {
                Ok(0) => {
                    *conn = None;
                    self.offline.store(true, Ordering::SeqCst);
                    return TsfResponse::default();
                }
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
                Err(_) => {
                    *conn = None;
                    self.offline.store(true, Ordering::SeqCst);
                    return TsfResponse::default();
                }
            }
        }
    }

    /// 语言栏按钮：本地镜像中英 + 写 conversion compartment + 刷新按钮图标
    ///（回调线程安全：无阻塞 I/O；daemon 通知由按键路径/按钮回调另行 fire-and-forget）。
    pub fn set_ascii(&self, ascii: bool) {
        let changed = self.ascii_mode.swap(ascii, Ordering::SeqCst) != ascii;
        crate::lang_bar::SHARED_ASCII.store(ascii, Ordering::SeqCst);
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

/// 语言栏左键切换：fire-and-forget 通知 daemon（独立后台连接，绝不动
/// 任何实例的 self.conn——按键线程可能正持锁读写；也绝不阻塞回调线程，v57 铁律）。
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
        if let Ok(mut s) = TcpStream::connect(DAEMON_ADDR) {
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
    fire_and_forget(TsfRequest::SetAsciiMode { sid: 0, ascii });
}

/// 语言栏菜单设置输入方案：0 全拼 / 1 双拼。daemon 侧只有一个全局会话（sid 0），
/// 所以从语言栏进程改一次，所有应用的下一次按键都跟着变。
pub fn set_schema_fire_and_forget(schema: u8) {
    fire_and_forget(TsfRequest::SetSchema { sid: 0, schema });
    dlog(&format!("langbar set schema -> {schema}"));
}

/// 查当前方案（0 全拼 / 1 双拼），供右键菜单打勾。
///
/// 【只在菜单线程里调用】本函数是同步阻塞 I/O（300ms 超时）——TSF 回调线程
/// 绝不能碰。单独开一条短连接：共用连接归 DadaTsf::request 串行使用，不能借用。
/// 任何失败一律返回 0（全拼），宁可勾错也不让菜单弹不出来。
pub fn daemon_query_schema() -> u8 {
    let frame = encode_request(&TsfRequest::GetState { sid: 0 });
    if let Ok(mut s) = TcpStream::connect(DAEMON_ADDR) {
        let _ = s.set_write_timeout(Some(std::time::Duration::from_millis(300)));
        let _ = s.set_read_timeout(Some(std::time::Duration::from_millis(300)));
        if s.write_all(&frame).is_ok() {
            let mut buf = vec![0u8; 4096];
            if let Ok(n) = s.read(&mut buf) {
                if let Some((resp, _)) = decode_response(&buf[..n]) {
                    return if resp.schema == "双拼" { 1 } else { 0 };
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
                        *self.caret_pos.lock().unwrap_or_else(|e| e.into_inner()) =
                            (r.right, r.bottom);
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
    fn request_edit_session<F: FnMut(u32) + 'static>(&self, f: F) {
    unsafe {
        let ctx = self.focus_context.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(ctx) = ctx else { return };
        let tid = self.client_id.load(Ordering::SeqCst);
        let edit: windows::core::ComObject<EditSession> = EditSession(RefCell::new(Box::new(f))).into();
        let edit: ITfEditSession = edit.to_interface();
        let _ = ctx.RequestEditSession(tid, &edit, TF_ES_READWRITE | TF_ES_ASYNC);
    }
    }

    /// 鍐欎細璇濆唴锛氭洿鏂扮粍璇嶆枃鏈?+ 鍊欓€夌獥
    fn sync_composition(&self, resp: &TsfResponse) {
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
                        sel_range.clone()
                    }
                },
                None => {
                    dlog("sync comp=None -> sel path");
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
                                // 范围可能只是光标空点：先按旧 preedit 长度左扩，再整段替换
                                let old_n = current_tsf()
                                    .map(|t| t.preedit_len.load(Ordering::SeqCst))
                                    .unwrap_or(0);
                                if old_n > 0 {
                                    if r.Collapse(ec, TF_ANCHOR_START).is_ok() {
                                        let mut moved = 0i32;
                                        let _ = r.ShiftStart(ec, -(old_n as i32), &mut moved, std::ptr::null());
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
            if dead && now_ms.saturating_sub(self.cand_rebuild_ms.load(Ordering::SeqCst)) > 500 {
                dlog("cand window dead -> rebuild");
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
                        let _ = self.request(TsfRequest::PageDown { sid: 0 });
                    } else {
                        let _ = self.request(TsfRequest::PageUp { sid: 0 });
                    }
                }
                resp_owned = self.request(TsfRequest::GetState { sid: 0 });
                dlog(&format!("wheel page n={} -> page_start={}", n, resp_owned.page_start));
                &resp_owned
            } else {
                resp
            }
        };
        let cfg = crate::config::refresh();
        let st = CandidateState {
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
            candidates: {
                let expanded = self.cand_expanded.load(Ordering::SeqCst);
                let n = if expanded {
                    cfg.page_size.clamp(3, 9) * 5
                } else {
                    cfg.page_size.clamp(3, 9).max(9)
                };
                let mut out: Vec<String> = Vec::new();
                for (i, w) in resp.candidates.iter().enumerate() {
                    if out.len() >= n {
                        break;
                    }
                    // 翻页/展开不显示模糊音
                    if expanded {
                        let is_fuzzy = resp.comments.get(i).map(|c| c == "模糊").unwrap_or(false);
                        if is_fuzzy {
                            continue;
                        }
                    }
                    out.push(w.clone());
                }
                out
            },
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
            // 双拼不是默认态，得让人看得见在打什么（全拼留空，不打扰）
            hint: if resp.schema == "双拼" { "双拼".to_string() } else { String::new() },
            row_focus: self.cand_row.load(Ordering::SeqCst) as usize,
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
                dlog("cand pos fallback -> system caret");
                return (rc.right, rc.bottom);
            }
        }
        // 兜底 2：鼠标位置
        dlog("cand pos fallback -> mouse");
        cursor_pos()
    }
    }

    /// 鍐欎細璇濆唴锛氭彁浜ゆ枃鏈紙鎻掑叆 + 缁堟缁勮瘝锛?
    /// 提交文本：两会话——会话1 SetText 替换 composition 内容，会话2 单独 EndComposition（避免 range 失效收尾卡）
    fn commit_text(&self, text: String) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        // 自杀宽限戳：本次提交内部 EndComposition 触发的 OnCompositionTerminated
        // 不得向 daemon 发 Reset（v53 部分选词续打要保留残余拼音续用）。
        self.term_grace_ms.store(now, Ordering::SeqCst);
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
            if ctx
                .GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)
                .is_err()
                || fetched == 0
            {
                return;
            }
            let mut sel_range = match (*sel[0].range).clone() {
                Some(r) => r,
                None => return,
            };
            dlog("commit1 got sel");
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
                            let n = current_tsf().map(|t| t.preedit_len.load(Ordering::SeqCst)).unwrap_or(0);
                            if n > 0 {
                                if sel_range.Collapse(ec, TF_ANCHOR_START).is_ok() {
                                    {
                                    let mut moved = 0i32;
                                    let _ = sel_range.ShiftStart(ec, -(n as i32), &mut moved, std::ptr::null());
                                }
                                }
                            }
                            let _ = sel_range.SetText(ec, 0, &text_wide);
                            move_caret_end(ec, &ctx, &sel_range);
                        }
                    }
                } else {
                    dlog("commit1 comp=None - fallback sel");
                    // 删掉残留 preedit（如 w）再插入，避免「w湾」
                    let n = current_tsf().map(|t| t.preedit_len.load(Ordering::SeqCst)).unwrap_or(0);
                    if n > 0 {
                        if sel_range.Collapse(ec, TF_ANCHOR_START).is_ok() {
                            {
                                    let mut moved = 0i32;
                                    let _ = sel_range.ShiftStart(ec, -(n as i32), &mut moved, std::ptr::null());
                                }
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
                        if now_ms() < CONTINUING_UNTIL_MS.load(Ordering::SeqCst) {
                            dlog("commit2: keep composing=true (continuing after select)");
                        } else {
                            tsf.composing.store(false, Ordering::SeqCst);
                            ANY_COMPOSING.store(false, Ordering::SeqCst);
                        }
                        tsf.preedit_len.store(0, Ordering::SeqCst);
                    }
                }
                dlog("commit2 state cleared");
                // v21: EndComposition 后不锁清理（回调竞争死锁）——残留由下次组词 GetRange 失败分支安全清理
            }
            dlog("commit2 edit done");
        });
        dlog("commit_text after edits (hide cand)");
        // v22: 编辑会话已返回、锁安全——清理 composition 状态（残留会导致下次组词 SetText 失效 range 崩溃）
        if let Some(c) = self.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            c.hide();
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

    fn clear_composition(&self) {
    unsafe {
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
        *self.composition.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.preedit_len.store(0, Ordering::SeqCst);
        *self.caret_pos.lock().unwrap_or_else(|e| e.into_inner()) = (0, 0);
        if let Some(c) = self.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            c.hide();
        }
    }
    }

    /// 换窗口/换文档：丢弃组词，**禁止**往新文档 SetText/EndComposition。
    /// 旧文档可能残留 preedit，但绝不能把上个窗口没上屏的项写进新窗口。
    /// daemon 侧拼音缓冲用 need_daemon_reset 延后到下一次按键再清（回调内不做 TCP）。
    fn abandon_for_new_doc(&self) {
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
            dlog("abandon_for_new_doc: 组词中(伪换文档) -> 保留候选窗，仅标记待 Reset");
            self.need_daemon_reset.store(true, Ordering::SeqCst);
            return;
        }
        dlog("abandon_for_new_doc (no write to new ctx)");
        self.composing.store(false, Ordering::SeqCst);
        ANY_COMPOSING.store(false, Ordering::SeqCst);
        *self.composition.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.preedit_len.store(0, Ordering::SeqCst);
        self.comp_len.store(0, Ordering::SeqCst);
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
        if !resp.commit_text.is_empty() {
            self.commit_text(resp.commit_text.clone());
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
            resp = self.request(TsfRequest::GetState { sid: 0 });
        }
        if resp.composing || !resp.preedit.is_empty() {
            // 【v195】打上「续打」时间窗：本次提交触发的异步编辑会话闭包
            // 会尝试清 composing，必须让它跳过（详见 CONTINUING_UNTIL_MS 的说明）。
            CONTINUING_UNTIL_MS.store(now_ms() + 800, Ordering::SeqCst);
            self.composing.store(true, Ordering::SeqCst);
            ANY_COMPOSING.store(true, Ordering::SeqCst);
            self.last_commit_ms.store(0, Ordering::SeqCst);
            self.sync_composition(&resp);
            self.update_candidate_window(&resp);
            dlog(&format!("after_select continue preedit={:?}", resp.preedit));
        } else {
            // 绝不 Reset：超时/空响应时 Reset 会把剩余分词冲掉
            dlog("after_select no preedit (leave session as-is)");
        }
    }

    pub fn handle_key(&self, vkey: u32, ch: char, ctrl: bool, shift: bool, alt: bool, scan: u32) -> bool {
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
        if self.searchhost.load(Ordering::SeqCst) {
            return false;
        }
        // daemon offline: release key
        // Ctrl/Alt+字母是应用快捷键（Ctrl+A/C/V…），绝不能当拼音吞掉
        if (ctrl || alt) && ch.is_ascii_alphabetic() {
            dlog("modifier+letter pass-through to app");
            return false;
        }
        // Ctrl+Space 必须在英文态之前处理，否则永远切不回中文
        if ctrl && !alt && !shift && vkey == 0x20 {
            let new_ascii = !self.ascii_mode.load(Ordering::SeqCst);
            if self.composing.load(Ordering::SeqCst) && new_ascii {
                let r = self.request(TsfRequest::Commit { sid: 0 });
                if !r.commit_text.is_empty() {
                    self.commit_text(r.commit_text.clone());
                } else {
                    self.clear_composition();
                }
            }
            let _ = self.request(TsfRequest::SetAsciiMode { sid: 0, ascii: new_ascii });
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
        // 英文模式：其余键全部放行（以 SHARED_ASCII 为真源）
        if crate::lang_bar::SHARED_ASCII.load(Ordering::SeqCst) {
            self.ascii_mode.store(true, Ordering::SeqCst);
            return false;
        }
        self.ascii_mode.store(false, Ordering::SeqCst);
        let is_letter = ch.is_ascii_alphabetic() && !ctrl && !alt;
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
        if self.need_daemon_reset.swap(false, Ordering::SeqCst) {
            let _ = self.request(TsfRequest::Reset { sid: 0 });
            dlog("handle_key consumed deferred daemon Reset");
        }
        // 娓告垙妯″紡缁熶竴鐢?OnTestKeyDown 绠＄悊锛堣繘娓告垙鍒囪嫳鏂囥€佺寮€娓告垙鎭㈠涓枃锛?
        // Shift+Space: toggle chinese/english mode锛坈trl+space 鏄郴缁熺儹閿紝瀹屽叏璁╃粰绯荤粺锛?
        // 【v105】Ctrl+Space = 中英切换（设置页「中英文切换」/ ShortcutCnEn，默认开）。
        // 此前注释写「让给系统」导致设置勾选无效；weasel 经 OPENCLOSE 翻转 ascii，
        // 此处键路径直吃更稳，并给 OPENCLOSE sink 打时间戳防双触发。
        // 【v106】快捷键全面对接设置：Ctrl+Space 中英 / Shift+Space 全角半角 /
        // Ctrl+. 中英标点 / +/- 翻页，均受对应 Shortcut* 开关门控。
        // 打字类按键收回单行；空格/数字是选词，必须保留 row_focus
        let is_select_key = vkey == 0x20 || (0x31..=0x39).contains(&vkey);
        let is_nav_key = matches!(vkey, 0x25 | 0x26 | 0x27 | 0x28 | 0x09 | 0x21 | 0x22); // 方向/Tab/翻页
        if !is_select_key && !is_nav_key && vkey != 0xBD && vkey != 0xBB {
            self.cand_expanded.store(false, Ordering::SeqCst);
            self.cand_row.store(0, Ordering::SeqCst);
            self.cand_col.store(0, Ordering::SeqCst);
        }
        let cfg = crate::config::current();
        if ctrl && !alt && !shift && vkey == 0x20 && cfg.shortcut_cn_en {
            let st = self.request(TsfRequest::GetState { sid: 0 });
            let new_ascii = !st.ascii_mode;
            // 组词中切英文：直接上屏当前拼音（状态已变，组词作废）
            if self.composing.load(Ordering::SeqCst) && new_ascii {
                let r = self.request(TsfRequest::Commit { sid: 0 });
                if !r.commit_text.is_empty() {
                    self.commit_text(r.commit_text.clone());
                } else {
                    // daemon 未给出 commit：本地把 preedit 当拼音上屏
                    self.clear_composition();
                }
                let _ = self.request(TsfRequest::SetAsciiMode { sid: 0, ascii: true });
                self.set_ascii(true);
                self.game_forced_ascii.store(false, Ordering::SeqCst);
                LAST_CSPACE_MS.store(now_ms(), Ordering::SeqCst);
                dlog("Ctrl+Space -> EN, committed pinyin");
                return true;
            }
            let _ = self.request(TsfRequest::SetAsciiMode { sid: 0, ascii: new_ascii });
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
            let _ = self.request(TsfRequest::ToggleFullShape { sid: 0 });
            LAST_CSPACE_MS.store(now_ms(), Ordering::SeqCst);
            dlog("ToggleFullShape (Shift+Space)");
            return true;
        }
        // Ctrl+. = 中英标点（设置 ShortcutPunct）
        if ctrl && !alt && vkey == 0xBE && cfg.shortcut_punct {
            let _ = self.request(TsfRequest::TogglePunctMode { sid: 0 });
            dlog("TogglePunctMode (Ctrl+.)");
            return true;
        }
        // 方向键/Tab/PgUp/PgDn：移动高亮（展开：上下行、左右列）
        // 【v176】未组词且候选未展开：方向键必须放行给应用移动光标。
        // 旧版无条件吞做候选导航——中文模式未组词时光标完全无法移动（"方向键无效"），
        // 用户开 CapsLock 打字母被组词后按方向键尤其明显。
        if matches!(vkey, 0x25 | 0x26 | 0x27 | 0x28 | 0x09 | 0x21 | 0x22) && !ctrl && !alt {
            if !self.composing.load(Ordering::SeqCst) && !self.cand_expanded.load(Ordering::SeqCst) {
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
            // 【v195 补充判据】候选窗**可见**同样视为「在组词」。
            // 理由：`composing` 曾因异步提交闭包被误清（见 CONTINUING_UNTIL_MS），
            // 而候选窗的 `visible` 由 UI 线程单一维护、与实际显示严格一致，
            // 不受该竞态影响 —— 也正是用户直觉「看得到候选就该能翻页」。
            // 上屏后 hide() 会把 visible 置 false，所以不会把 `=` 符号吞掉。
            let cand_visible = self
                .cand
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .map(|cw| cw.state.lock().unwrap_or_else(|e| e.into_inner()).visible)
                .unwrap_or(false);
            if !(self.composing.load(Ordering::SeqCst)
                || self.cand_expanded.load(Ordering::SeqCst)
                || cand_visible)
            {
                dlog("+/- pass-through (not composing)");
                return false;
            }
            let forward = vkey == 0xBB;
            if !self.cand_expanded.load(Ordering::SeqCst) {
                self.cand_expanded.store(true, Ordering::SeqCst);
                self.cand_row.store(0, Ordering::SeqCst);
                dlog("page: expand 5 rows");
            } else {
                let mut row = self.cand_row.load(Ordering::SeqCst) as i32;
                row += if forward { 1 } else { -1 };
                if row > 4 {
                    // 下一个 5 行块
                    let _ = self.request(if forward { TsfRequest::PageDown { sid: 0 } } else { TsfRequest::PageUp { sid: 0 } });
                    row = 0;
                } else if row < 0 {
                    let _ = self.request(if forward { TsfRequest::PageDown { sid: 0 } } else { TsfRequest::PageUp { sid: 0 } });
                    row = 4;
                }
                self.cand_row.store(row as u32, Ordering::SeqCst);
                dlog(&format!("page: row_focus={row}"));
            }
            // 立即刷新候选窗
            let r = self.request(TsfRequest::GetState { sid: 0 });
            self.update_candidate_window(&r);
            return true;
        }
        // space: use window highlight only
        if vkey == 0x20 && !ctrl && !alt && !shift {
            if self.composing.load(Ordering::SeqCst) || self.cand_expanded.load(Ordering::SeqCst) {
                let mut disp = 0usize;
                let mut n = 0usize;
                if let Some(cw) = self.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                    let st = cw.state.lock().unwrap_or_else(|e| e.into_inner());
                    n = st.candidates.len();
                    if n > 0 {
                        disp = st.highlight.min(n - 1);
                    }
                }
                dlog(&format!("space select hl={} n={}", disp, n));
                let resp = self.request(TsfRequest::SelectCandidate { sid: 0, index: disp as u32 });
                self.after_select(resp);
                dlog(&format!("space select disp={disp}"));
                return true;
            }
        }
        // 退格：仅组词中吞键；未组词必须放行给应用（否则正文里的字删不掉）
        if vkey == 0x08 {
            let has_comp = self.composing.load(Ordering::SeqCst)
                || self.composition.lock().unwrap_or_else(|e| e.into_inner()).is_some();
            if !has_comp {
                dlog("backspace pass-through (not composing)");
                return false;
            }
            let resp = self.request(TsfRequest::KeyDown {
                sid: 0,
                vkey,
                ch,
                ctrl,
                shift,
                alt,
            });
            dlog(&format!(
                "backspace resp preedit={:?} composing={} handled={}",
                resp.preedit, resp.composing, resp.handled
            ));
            if resp.composing || !resp.preedit.is_empty() {
                self.composing.store(true, Ordering::SeqCst);
                ANY_COMPOSING.store(true, Ordering::SeqCst);
                self.last_commit_ms.store(0, Ordering::SeqCst);
                self.sync_composition(&resp);
            } else {
                self.clear_composition();
            }
            return true;
        }
        // 数字键 1-9：按下标选显示候选（译文已在候选列表内，无需映射）
        if (0x31..=0x39).contains(&vkey) && !ctrl && !alt
            && (self.composing.load(Ordering::SeqCst) || self.cand_expanded.load(Ordering::SeqCst))
        {
            let n = (vkey - 0x30) as usize;
            let disp = if self.cand_expanded.load(Ordering::SeqCst) {
                let cols = cfg.page_size.clamp(3, 9).max(1) as usize;
                let row = self.cand_row.load(Ordering::SeqCst) as usize;
                self.cand_col.store((n - 1) as u32, Ordering::SeqCst);
                row * cols + (n - 1)
            } else {
                self.cand_col.store((n - 1) as u32, Ordering::SeqCst);
                n - 1
            };
            let resp = self.request(TsfRequest::SelectCandidate { sid: 0, index: disp as u32 });
            self.after_select(resp);
            dlog(&format!("select disp={disp}"));
            return true;
        }
        // 中文态：仅在本地与 daemon 可能不同步时纠偏（不再每键 GetState）
        if !crate::lang_bar::SHARED_ASCII.load(Ordering::SeqCst) {
            let _ = self.request(TsfRequest::SetAsciiMode { sid: 0, ascii: false });
        }
        let hk_t1 = std::time::Instant::now();
        play_typing_sound();
        let resp = self.request(TsfRequest::KeyDown {
            sid: 0,
            vkey,
            ch,
            ctrl,
            shift,
            alt,
        });
        dlog(&format!(
            "request KeyDown {}ms, total {}ms, handled={} ascii={}",
            hk_t1.elapsed().as_millis(),
            hk_t0.elapsed().as_millis(),
            resp.handled,
            resp.ascii_mode
        ));
        // 同步 daemon 模式到本地缓存（重连/外部切换后恢复一致）+ 语言栏文字
        // 不把 daemon 的 ascii_mode 写回本地（否则中文界面会被回写成英文）
        // 仅在确实不一致时把本地状态推给 daemon
        if resp.ascii_mode != self.ascii_mode.load(Ordering::SeqCst) {
            let local = self.ascii_mode.load(Ordering::SeqCst);
            let _ = self.request(TsfRequest::SetAsciiMode { sid: 0, ascii: local });
            dlog(&format!("push ascii {local} to daemon (was {})", resp.ascii_mode));
        }
        dlog(&format!("after set_ascii total {}ms", hk_t0.elapsed().as_millis()));
        if !resp.handled {
            // 【关键】超时/离线（offline=true）时 resp 是 default，其 committing_ended()
            // 恒为 true——若据此 clear_composition，会把正在组的词整个毁掉（daemon 其实
            // 已收到键并在处理），表现为"打字偶尔打不出中文"。离线时保留 composition 引用、
            // 下一键重连后 daemon 状态续接。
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
            return false;
        }
        if !resp.commit_text.is_empty() {
            self.commit_text(resp.commit_text.clone());
            // 【v53 续打】部分选词（如 nizhidaoma 选「你」）后 daemon 仍返回
            // composing=true + 残余 preedit（"zhi dao ma"）。旧版提交完就 return，
            // 残余拼音要等下一个键才组词 → "按别的键突然冒出 zhidaoma 候选"。
            // 提交后立即续接残余组词，状态与 daemon 同步。
            if resp.composing || !resp.preedit.is_empty() {
                self.composing.store(true, Ordering::SeqCst);
                ANY_COMPOSING.store(true, Ordering::SeqCst);
                self.sync_composition(&resp);
            }
            return true;
        }
        if resp.composing {
            self.composing.store(true, Ordering::SeqCst);
            ANY_COMPOSING.store(true, Ordering::SeqCst);
            if resp.candidates.is_empty() && resp.preedit.chars().count() > 40 {
                self.clear_composition();
                let _ = self.request(TsfRequest::Reset { sid: 0 });
                dlog("clear long garbage preedit (no cands)");
                return true;
            }
            // 每键立刻用最新 resp 刷候选窗，避免旧候选「不更新」
            self.update_candidate_window(&resp);
            self.sync_composition(&resp);
            return true;
        }
        if !resp.preedit.is_empty() {
            self.composing.store(true, Ordering::SeqCst);
            ANY_COMPOSING.store(true, Ordering::SeqCst);
            self.update_candidate_window(&resp);
            self.sync_composition(&resp);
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
fn self_ctx() -> Option<ITfContext> {
    current_tsf().and_then(|tsf| tsf.focus_context.lock().unwrap_or_else(|e| e.into_inner()).clone())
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
pub const DLL_VERSION: &str = "v206 2026-10-13 21:10 hook-nonblocking-menu";

impl ITfTextInputProcessorEx_Impl for DadaTsf_Impl {
    fn ActivateEx(&self, ptim: Ref<'_, ITfThreadMgr>, tid: u32, _dwflags: u32) -> Result<()> {
        dlog(&format!("ActivateEx client_id={} ver={}", tid, DLL_VERSION));
        // SearchHost(系统搜索框)在 msctf 0x33733 反复崩：该进程内零 TSF 集成(直通)
        let sh = current_proc_name().map(|n| n.contains("searchhost")).unwrap_or(false);
        self.this.searchhost.store(sh, Ordering::SeqCst);
        if sh {
            dlog("SearchHost 最小模式: skip TSF");
            return Ok(());
        }
        spawn_game_checker();
        // 【v187】输入法激活时用系统键盘状态同步一次 CapsLock 本地 toggle：
        // 若用户在激活前就已开启 CapsLock，我们没收到过 0x14 事件，toggle 停在
        // false 会导致大写态不生效。仅初始化这一次，之后一律以事件流为准。
        init_caps_from_system();
        // 【v178】输入法激活时立即安装 CapsLock 低级键盘钩子，不等第一次按键：
        // 若懒安装（按键时才装），用户"先按 CapsLock 再打字母"会错过 CapsLock 事件，
        // toggle 不翻转 → 大写直通永不生效。
        ensure_caps_hook();
        self.this.client_id.store(tid, Ordering::SeqCst);
        *self.this.thread_mgr.lock().unwrap_or_else(|e| e.into_inner()) = ptim.cloned();
        self._advise_all()
    }
}

// ============ ITfTextInputProcessor ============
impl ITfTextInputProcessor_Impl for DadaTsf_Impl {
    fn Activate(&self, ptim: Ref<'_, ITfThreadMgr>, tid: u32) -> Result<()> {
        dlog(&format!("Activate client_id={}", tid));
        let sh = current_proc_name().map(|n| n.contains("searchhost")).unwrap_or(false);
        self.this.searchhost.store(sh, Ordering::SeqCst);
        if sh {
            dlog("SearchHost 最小模式: skip TSF");
            return Ok(());
        }
        // 【v187】激活时同步一次系统 CapsLock 态（详见 init_caps_from_system）
        init_caps_from_system();
        ensure_caps_hook();
        self.this.client_id.store(tid, Ordering::SeqCst);
        *self.this.thread_mgr.lock().unwrap_or_else(|e| e.into_inner()) = ptim.cloned();
        self._advise_all()
    }

    fn Deactivate(&self) -> Result<()> {
        dlog("Deactivate");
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
        {
            let cid = self.this.client_id.load(Ordering::SeqCst);
            let tm_cur = self.this.thread_mgr.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(tm_cur) = tm_cur {
                crate::lang_bar::activate(&tm_cur, cid);
            }
        }
        // v106 ReloadConfig
        {
            let _ = self.request(TsfRequest::ReloadConfig);
            dlog("sent ReloadConfig to daemon");
        }
        // 【v72 weasel 式内联注册】ActivateEx 栈内直接 AdviseKeyEventSink。
        // v71 实测：切换回来后即使 Deactivate 注销 + 焦点回调干净重 Advise（ok），
        // msctf 仍不路由按键——路由在 ActivateEx 时定型，晚注册无效。
        // weasel 即在 ActivateEx 内 AdviseKeyEventSink（TF_E_LOCKED 说法对
        // ITfKeystrokeMgr 不适用，那是 edit session 锁）。
        let cur_tid = GetCurrentThreadId();
        if self.this.key_sink_thread.load(Ordering::SeqCst) != cur_tid
            && self.this.key_sink.lock().unwrap_or_else(|e| e.into_inner()).is_none()
        {
            let ks: windows::core::ComObject<KeyEventSink> = KeyEventSink {
                owner: self as *const DadaTsf_Impl,
            }
            .into();
            if let Ok(ksm) = tm.cast::<ITfKeystrokeMgr>() {
                let sink: ITfKeyEventSink = ks.to_interface();
                let cid = self.this.client_id.load(Ordering::SeqCst);
                match ksm.AdviseKeyEventSink(cid, &sink, true) {
                    Ok(()) => {
                        *self.this.key_sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(ks);
                        self.this.key_sink_thread.store(cur_tid, Ordering::SeqCst);
                        dlog(&format!("ActivateEx inline advise KeyEventSink ok (tid={})", cur_tid));
                    }
                    Err(e) => dlog(&format!("ActivateEx inline advise KeyEventSink FAIL {:?}", e)),
                }
            }
        }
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
        // 销毁候选窗（Drop 触发 stop + DestroyWindow → 窗口线程退出），防切换残留
        *self.this.cand.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.this.composition.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.this.composing.store(false, Ordering::SeqCst);
        ANY_COMPOSING.store(false, Ordering::SeqCst);
    }
    }

    /// 娉ㄥ唽 KeyEventSink锛堝繀椤荤敤 ITfKeystrokeMgr::AdviseKeyEventSink锛?
    /// ITfSource::AdviseSink 涓嶆敮鎸佽 IID 鈫?TF_E_NOOBJECT 0x80040202锛?
    fn _register_key_sink(&self) {
    unsafe {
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
        // 鐒︾偣鏂囨。鍙樺寲锛氳縼绉?context sink
        let new_ctx = pdimfocus.cloned().and_then(|d| unsafe { d.GetTop().ok() });
        let old = self.this.focus_context.lock().unwrap_or_else(|e| e.into_inner()).clone();
        *self.this.focus_context.lock().unwrap_or_else(|e| e.into_inner()) = new_ctx.clone();
        if old.is_some() && new_ctx.is_some() {
            self._unadvise_context();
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
            let doc_changed = old_id != 0 && new_id != 0 && old_id != new_id;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let lost = self.this.focus_lost_ms.load(Ordering::SeqCst);
            let flicker = lost > 0 && now.saturating_sub(lost) < 300;
            if doc_changed {
                self.this.abandon_for_new_doc();
                dlog("OnSetFocus doc changed -> abandon");
            } else if self.this.composing.load(Ordering::SeqCst) && !flicker {
                // 同文档、失焦较久：也清，避免悬空组词
                self.this.clear_composition();
                dlog("OnSetFocus real switch -> clear composition");
            } else if self.this.composing.load(Ordering::SeqCst) {
                dlog("OnSetFocus flicker -> keep composition");
            }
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
            let r = self.this.request(TsfRequest::GetState { sid: 0 });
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
        dlog(&format!(
            "OnKillThreadFocus keep cand composing={}",
            self.this.composing.load(Ordering::SeqCst)
        ));
        // 【v70 回滚 v66】不清 key_sink_thread / key_sink——msctf 侧注册持续有效，
        // _register_key_sink 的 thread/idempotent 检查会跳过重 Advise（v65 稳定模式）。
        Ok(())
    }
}

// ============ ITfCompositionSink ============
impl ITfCompositionSink_Impl for DadaTsf_Impl {
    fn OnCompositionTerminated(
        &self,
        _ecwrite: u32,
        _pcomposition: Ref<'_, ITfComposition>,
    ) -> Result<()> {
        dlog("OnCompositionTerminated fired (app killed composition)");
        // 外部终止组词：清理内部状态
        *self.this.composition.lock().unwrap_or_else(|e| e.into_inner()) = None;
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
        // 例外：v53 部分选词续打——commit_text 内部 EndComposition 是"自杀"，
        // 残余拼音正要续用，1s 宽限期内跳过 Reset。
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        let grace = self.this.term_grace_ms.swap(0, Ordering::SeqCst);
        if now.saturating_sub(grace) > 3000 {
            self.this.need_daemon_reset.store(true, Ordering::SeqCst);
            dlog("terminated -> mark need_daemon_reset (deferred, external kill)");
        }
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
        _pic: Ref<'_, ITfContext>,
        wparam: WPARAM,
        _lparam: LPARAM,
    ) -> Result<BOOL> {
        let owner = unsafe { &*self.owner };
        safe_bool("OnTestKeyDown", || on_test_key_down_impl(owner, wparam))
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

fn on_test_key_down_impl(owner: &DadaTsf_Impl, wparam: WPARAM) -> Result<BOOL> {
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
                let _ = owner.this.request(TsfRequest::Reset { sid: 0 });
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
                let r = owner.this.request(TsfRequest::Commit { sid: 0 });
                if !r.commit_text.is_empty() {
                    owner.this.commit_text(r.commit_text.clone());
                } else {
                    owner.this.clear_composition();
                }
                let _ = owner.this.request(TsfRequest::Reset { sid: 0 });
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
    ensure_caps_hook();
    // 【v177】CapsLock 状态另有 GetKeyboardState 权威读 + 低级钩子兜底（见 caps_lock_on）。
    let ch = vkey_to_char(vkey, false);
    let is_game = is_game_active();
    let ascii = owner.this.ascii_mode.load(Ordering::SeqCst);
    // 娓告垙鍓嶅彴锛堣繛缁?2 娆＄‘璁わ級锛氱‘淇濊嫳鏂囩洿閫氬苟鏀捐褰撳墠閿?
    if is_game { dlog(&format!("OnTestKeyDown game=true ascii={}", ascii));
        if !ascii {
            let st = owner.this.request(TsfRequest::GetState { sid: 0 });
            if !st.ascii_mode {
                let _ = owner.this.request(TsfRequest::SetAsciiMode { sid: 0, ascii: true });
                owner.this.set_ascii(true);
                owner.this.game_forced_ascii.store(true, Ordering::SeqCst);
                owner.this.clear_composition();
                dlog("game mode: ascii on");
            } else {
                owner.this.set_ascii(true);
                owner.this.game_forced_ascii.store(true, Ordering::SeqCst);
            }
        }
        return Ok(BOOL::from(false)); // 娓告垙鍐呭叏閮ㄧ洿閫?
    }
    // 绂诲紑娓告垙锛氳嫢鑻辨枃鏄父鎴忔娴嬪己鍒跺垏鐨勶紝鑷姩鍒囧洖涓枃锛堝綋鍓嶉敭缁х画涓枃澶勭悊锛?
    if owner.this.game_forced_ascii.load(Ordering::SeqCst) {
        let st = owner.this.request(TsfRequest::GetState { sid: 0 });
        if st.ascii_mode {
            let _ = owner.this.request(TsfRequest::SetAsciiMode { sid: 0, ascii: false });
            dlog("game mode: ascii off (left game)");
        }
        owner.this.set_ascii(false);
        owner.this.game_forced_ascii.store(false, Ordering::SeqCst);
        owner.this.clear_composition();
        // 缁х画寰€涓嬭蛋锛氬綋鍓嶉敭鎸変腑鏂囧鐞嗭紙鎷︽埅缁勮瘝锛?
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
            let mut conn = owner.this.conn.lock().unwrap_or_else(|e| e.into_inner());
            if conn.is_some() {
                true
            } else {
                match std::net::TcpStream::connect_timeout(
                    &crate::tsf::DAEMON_ADDR.parse().unwrap_or(std::net::SocketAddr::from(([127,0,0,1],5557))),
                    std::time::Duration::from_millis(50),
                ) {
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
    if owner.this.ascii_mode.load(Ordering::SeqCst) { dlog("OnTestKeyDown ascii=true pass");
        return Ok(BOOL::from(false));
    }
    // 【v186】CapsLock/Shift 字母直通判定已前置到函数入口（offline/game 分支之前），
    // 此处不再重复判定 —— 见函数开头【v186 大小写直通前置】。
    // 中文态必须认领字母（含 offline），否则 OnKeyDown 不跑、打不出中文
    // 功能键：组词中认领 方向键/Tab/PgUp/PgDn（选词导航）；未组词放行给应用
    let is_nav = matches!(vkey, 0x25 | 0x26 | 0x27 | 0x28 | 0x09 | 0x21 | 0x22);
    let composing = owner.this.composing.load(Ordering::SeqCst);
    let r = ch != '\0'
        || matches!(vkey, 0x20 | 0x08 | 0x0D | 0x1B | 0xBD | 0xBB)
        || (is_nav && composing);
    dlog(&format!("OnTestKeyDown vkey=0x{:X} ch={:?} -> {}", vkey, ch, r));
    Ok(BOOL::from(r))
}

fn on_key_down_impl(owner: &DadaTsf_Impl, pic: Ref<'_, ITfContext>, wparam: WPARAM, lparam: LPARAM) -> Result<BOOL> {
    // OnKeyDown 前：offline 时快速探测重连（msctf 可能不调 OnTestKeyDown，防 offline 粘住直通）
    if owner.this.offline.load(Ordering::SeqCst) {
        let recovered = {
            let mut conn = owner.this.conn.lock().unwrap_or_else(|e| e.into_inner());
            if conn.is_some() {
                true
            } else {
                match std::net::TcpStream::connect_timeout(
                    &crate::tsf::DAEMON_ADDR.parse().unwrap_or(std::net::SocketAddr::from(([127,0,0,1],5557))),
                    std::time::Duration::from_millis(50),
                ) {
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
                let _ = owner.this.request(TsfRequest::Reset { sid: 0 });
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
                let r = owner.this.request(TsfRequest::Commit { sid: 0 });
                if !r.commit_text.is_empty() {
                    owner.this.commit_text(r.commit_text.clone());
                } else {
                    owner.this.clear_composition();
                }
                let _ = owner.this.request(TsfRequest::Reset { sid: 0 });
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
    CAPS_LOCAL_TOGGLE.load(Ordering::SeqCst)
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


/// CapsLock 低级键盘钩子线程是否已启动（只启动一次）。
static CAPS_HOOK_STARTED: AtomicBool = AtomicBool::new(false);
/// 上次 CapsLock 按下态（防 auto-repeat 重复计数）
static CAPS_HOOK_DOWN: AtomicBool = AtomicBool::new(false);
/// Ctrl+Alt+M 自测热键的下键边沿状态（防 auto-repeat 连弹菜单）
static DEV_MENU_DOWN: AtomicBool = AtomicBool::new(false);

/// 低级键盘钩子回调：CapsLock(0x14) 按下边沿翻转本地 toggle。
/// 低级钩子回调运行在安装线程的消息循环中，键盘事件可靠送达（广播给所有钩子，
/// 不竞争）。回调只访问静态 AtomicBool + 写日志，无宿主对象依赖，进程退出安全。
unsafe extern "system" fn caps_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let kb = lparam.0 as *const KBDLLHOOKSTRUCT;
        if !kb.is_null() && (*kb).vkCode == 0x14 {
            let down = wparam.0 as u32 == WM_KEYDOWN || wparam.0 as u32 == WM_SYSKEYDOWN;
            let prev = CAPS_HOOK_DOWN.swap(down, Ordering::SeqCst);
            if down && !prev {
                flip_caps_toggle_by_hook();
            }
        }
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
            let prev = DEV_MENU_DOWN.swap(down, Ordering::SeqCst);
            if down && !prev {
                dlog("dev hotkey Ctrl+Alt+M -> theme schema menu");
                std::thread::spawn(crate::menu_window::show_schema_menu_at_cursor);
                return LRESULT(1);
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

/// 惰性启动 CapsLock 低级键盘钩子线程（消息循环常驻）。
/// 线程只访问静态 AtomicBool/全局 API/写日志，进程退出时随进程消亡，无需显式卸载
/// （低级钩子与安装线程绑定，线程结束系统自动移除）。
pub static DLL_MODULE: AtomicUsize = AtomicUsize::new(0);
fn ensure_caps_hook() {
    if CAPS_HOOK_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| unsafe {
        use windows::core::PCWSTR;
        // 【v183】装钩子时先同步系统锁存位：钩子装晚（用户先按 CapsLock 再激活输入法）
        // 会错过开启事件，本地 toggle 停在 false → 大写直通永不触发。GetAsyncKeyState
        // 低位是全局锁存位（任何线程可读），直接作为初始值。
        CAPS_LOCAL_TOGGLE.store(
            (GetAsyncKeyState(VK_CAPITAL.0 as i32) as u16 & 1) != 0,
            Ordering::SeqCst,
        );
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
            Ok(_hook) => {
                // 钩子成功 → 它成为 CapsLock 状态的唯一写入者
                CAPS_HOOK_OK.store(true, Ordering::SeqCst);
                dlog("caps hook installed ok (sole caps writer)");
                let mut msg = MSG::default();
                loop {
                    let r = GetMessageW(&mut msg, None, 0, 0);
                    if r == BOOL(0) || r == BOOL(-1) {
                        break;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            Err(e) => {
                dlog(&format!("caps hook install FAILED: {}", e));
            }
        }
    });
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
                b"!@#$%^&*()"[vkey as usize - 0x30] as char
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
