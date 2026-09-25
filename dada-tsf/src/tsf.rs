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
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;
use std::os::windows::process::CommandExt;
use windows::core::{implement, Interface, IUnknown, IUnknownImpl, GUID, Ref, Result, BOOL};
use windows::Win32::Foundation::{LPARAM, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VIRTUAL_KEY, VK_CAPITAL, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::TextServices::*;
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, GetCurrentThreadId, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

const DAEMON_ADDR: &str = "127.0.0.1:5557";

/// 启动设置程序（语言栏右键 / ITfFnConfigure 属性入口共用）
pub fn launch_settings() {
    // CREATE_NO_WINDOW：设置程序是 GUI，标志无害；spawn 不阻塞调用线程
    let _ = std::process::Command::new(r"D:\Program Files\DadaIME\ime_settings.exe")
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


    // 【v48 回退】v47 的内存队列+后台刷盘线程，在首次 dlog（发生在文本服务
    // Activate / DLL 激活路径）里 call_once 惰性 thread::spawn——Windows 加载器锁
    // 下建线程未定义行为，实测新进程全部无法激活（记事本反复打开无光标、零日志）。
    // 性能收益远不值这个代价，回退为同步写。卡顿另有真因（见 commit2 竞态），不用日志线程解决。
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(r"D:\Program Files\DadaIME\data\dada_tsf.log")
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
    let builtin = ["wegame.exe", "wegameclt.exe", "wegamewaiting.exe"];
    if builtin.contains(&exe) {
        return true;
    }
    // 鐢ㄦ埛閰嶇疆锛歞ata/game_procs.txt 姣忚涓€涓繘绋嬪悕锛堝拷鐣ュぇ灏忓啓锛?
    if let Ok(content) = std::fs::read_to_string(r"D:\Program Files\DadaIME\data\game_procs.txt") {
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
        }
    }
}

impl DadaTsf {
    /// 杩炴帴 daemon锛堟儼鎬э紝澶辫触闈欓粯鈥斺€斿悗缁姹備細閲嶈瘯锛?
    pub fn connect(&self) -> bool {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        if conn.is_some() {
            self.offline.store(false, Ordering::SeqCst);
            return true;
        }
        match TcpStream::connect(DAEMON_ADDR) {
            Ok(mut s) => {
                let _ = s.set_nodelay(true);
                *conn = Some(s);
                true
            }
            Err(_) => {
                // daemon 涓嶅湪锛堥娆″惎鍔?鐑洿鏂板悗锛夆啋 鑷姩鎷夎捣锛屾洿鏂板厤閲嶅惎
                static SPAWNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                if !SPAWNED.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    // CREATE_NO_WINDOW=0x08000000锛歞aemon 鏄帶鍒跺彴绋嬪簭锛屼笉寮归粦绐?
                    // 【v81】spawn+等待全部移入后台线程，杜绝 UI 线程 sleep 卡死宿主
                    std::thread::spawn(|| {
                    let _ = std::process::Command::new(r"D:\Program Files\DadaIME\dada_engine.exe")
                        .creation_flags(0x08000000)
                        .spawn();
                    // 绛夊緟 daemon 灏辩华鍚庨噸杩?
                    for _ in 0..40 {
                        std::thread::sleep(std::time::Duration::from_millis(150));
                        if TcpStream::connect(DAEMON_ADDR).is_ok() {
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
pub fn send_ascii_fire_and_forget(ascii: bool) {
    let payload = encode_request(&TsfRequest::SetAsciiMode { sid: 0, ascii });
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
            let sr = write_range.SetText(ec, 0, &text);

            // 棣栨锛氬甫 sink 鍒涘缓缁勮瘝锛坵easel 鍚屾锛?
            if comp.is_none() {
                if let Ok(ctx_comp) = ctx.cast::<ITfContextComposition>() {
                    // 必须传 ITfCompositionSink 自身的接口指针（vtable 偏移正确），
                    // 不能拿 DadaTsf_Impl 外层盒子首指针强转——那是 identity（IInspectable
                    // 布局）vtable，msctf 调 EndComposition（槽位 3）会命中 GetIids 桩 → c0000005。
                    let sink: Option<ITfCompositionSink> =
                        current_tsf().map(|t| t.this_sink::<ITfCompositionSink>());
                    match ctx_comp.StartComposition(ec, &write_range, sink.as_ref()) {
                        Ok(c) => {
                            dlog("sync StartComp ok");
                            if let Some(tsf) = current_tsf() {
                                *tsf.composition.lock().unwrap_or_else(|e| e.into_inner()) = Some(c);
                            }
                        }
                        Err(e) => dlog(&format!("sync StartComp ERR: {e}")),
                    }
                }
            }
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

        let st = CandidateState {
            visible: resp.show_candidates && resp.composing,
            x,
            y: y + 4,
            horizontal: self.cand_horizontal.load(Ordering::SeqCst),
            candidates: resp.candidates.clone(),
            comments: resp.comments.clone(),
            highlight: 0,
            bg: 0xF2F2F2,
            fg: 0x1A1A1A,
            // 蓝 #3B82F6 的 COLORREF（BGR 序）：原值 0x3B82F6 按 RGB 直填实为橙色
            hl_bg: 0xF6823B,
            font_size: 13,
        };
        if !st.visible {
            cand.hide();
            return;
        }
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
        self.last_commit_ms.store(now, Ordering::SeqCst);
    unsafe {
        let text1 = text.clone();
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
                            let _ = sel_range.SetText(ec, 0, &text_wide);
                            move_caret_end(ec, &ctx, &sel_range);
                        }
                    }
                } else {
                    dlog("commit1 comp=None - fallback sel");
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
        self.request_edit_session(move |ec| {
            dlog("commit2 edit start");
            if let Some(tsf) = current_tsf() {
                let comp_opt = { tsf.composition.lock().unwrap_or_else(|e| e.into_inner()).clone() };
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
                    *g = None;
                }
                tsf.comp_len.store(0, Ordering::SeqCst);
                tsf.composing.store(false, Ordering::SeqCst);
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
    fn clear_composition(&self) {
    unsafe {
        dlog(&format!("clear_composition from {}", std::panic::Location::caller()));
        self.composing.store(false, Ordering::SeqCst);
        *self.composition.lock().unwrap_or_else(|e| e.into_inner()) = None;
        // 光标缓存作废（焦点/窗口已变，旧坐标属于上一个宿主）；
        // 下一键 sync 闭包内 GetTextExt 会重新填入新位置
        *self.caret_pos.lock().unwrap_or_else(|e| e.into_inner()) = (0, 0);
        if let Some(c) = self.cand.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            c.hide();
        }
    }
    }

    /// 閿洏涓诲叆鍙ｏ細鍙?daemon 鈫?娓叉煋
    pub fn handle_key(&self, vkey: u32, ch: char, ctrl: bool, shift: bool, alt: bool) -> bool {
        if self.searchhost.load(Ordering::SeqCst) {
            return false;
        }
        // daemon offline: release key
        if self.offline.load(Ordering::SeqCst) {
            return false;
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
        if shift && !ctrl && vkey == 0x20 {
            let st = self.request(TsfRequest::GetState { sid: 0 });
            let new_ascii = !st.ascii_mode;
            let _ = self.request(TsfRequest::SetAsciiMode { sid: 0, ascii: new_ascii });
            self.set_ascii(new_ascii);
            // 鐢ㄦ埛鎵嬪姩鍒囨崲锛氭竻闄ゆ父鎴忓己鍒舵爣蹇楋紙鐢ㄦ埛鎰忓浘浼樺厛锛?
            self.game_forced_ascii.store(false, Ordering::SeqCst);
            self.clear_composition();
            dlog(&format!("ascii_mode -> {} (manual)", new_ascii));
            return true;
        }
        let hk_t1 = std::time::Instant::now();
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
        self.set_ascii(resp.ascii_mode);
        dlog(&format!("after set_ascii total {}ms", hk_t0.elapsed().as_millis()));
        if !resp.handled {
            // 【关键】超时/离线（offline=true）时 resp 是 default，其 committing_ended()
            // 恒为 true——若据此 clear_composition，会把正在组的词整个毁掉（daemon 其实
            // 已收到键并在处理），表现为"打字偶尔打不出中文"。离线时保留 composition 引用、
            // 下一键重连后 daemon 状态续接。
            if self.offline.load(Ordering::SeqCst) {
                // 组词中离线：必须吞键（return true）。放行会把拼音字母直接漏进正文
                // （截图实录：卡顿期间上屏中文失败 → "jklgaklhdlwandlhw" 原始字母入文）。
                // daemon 已收到该键并在其缓冲里，重连后能续接，吞掉不丢字。
                if self.composing.load(Ordering::SeqCst) {
                    dlog("offline while composing: swallow key (no pinyin leak)");
                    return true;
                }
                dlog("handle_key offline: keep composition, pass key through");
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
                self.sync_composition(&resp);
            }
            return true;
        }
        if resp.composing {
            self.composing.store(true, Ordering::SeqCst);
            self.sync_composition(&resp);
            return true;
        }
        if !resp.preedit.is_empty() {
            self.composing.store(true, Ordering::SeqCst);
            self.sync_composition(&resp);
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
/// DLL 版本横幅（排查"到底加载了哪版"用，每次部署必改）
pub const DLL_VERSION: &str = "v88-fresh-guid-per-activation";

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
        // 鐒︾偣鍒囨崲鏃堕噸缃?daemon 浼氳瘽锛堥伩鍏嶈緭鍏ユ鍒囨崲鍚庢畫鐣欐嫾闊筹級
        // (切换瞬间同步 daemon 通信已移除：避免阻塞 msctf 回调导致宿主崩溃)
        // 娓告垙妯″紡锛氫笉鍦?UI 绾跨▼鍋氳繘绋嬫煡璇紙OpenProcess 鍙兘闃诲瀵艰嚧鍗℃锛夛紝
        // 鐢?handle_key 鍦ㄦ寜閿椂鎯版€ф娴嬶紙甯﹁妭娴佺紦瀛橈級銆?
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
        Ok(())
    }

    fn OnKillThreadFocus(&self) -> Result<()> {
        // 澶辩劍锛氭竻闄ょ粍璇嶄笌鍊欓€夛紱娓呮敞鍐岀嚎绋嬫爣璁帮紙涓嬫鑱氱劍閲嶆柊娉ㄥ唽锛?
        self.clear_composition();
        // daemon 会话同步复位：TSF 侧组词已清，daemon 端拼音缓冲若残留，
        // 切回窗口继续打字会在旧缓冲上追加（状态错乱 / 候选窗不恢复）
        let _ = self.this.request(TsfRequest::Reset { sid: 0 });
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
        if now.saturating_sub(grace) > 1000 {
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
            // 组词中即使离线也不放行：放行会把拼音字母漏进正文（卡顿期实测
            // "jklgaklhdlwandlhw" 原始字母入文）。返回 true 交给 OnKeyDown 吞键，
            // daemon 恢复后从缓冲续接，不丢字、不漏拼音。
            if owner.this.composing.load(Ordering::SeqCst) {
                dlog("offline while composing: claim key in TestKeyDown");
                return Ok(BOOL::from(true));
            }
            dlog("offline pass-through (daemon unreachable)");
            return Ok(BOOL::from(false));
        }
    }
    if owner.this.ascii_mode.load(Ordering::SeqCst) { dlog("OnTestKeyDown ascii=true pass");
        return Ok(BOOL::from(false));
    }
    // 【v54 大小写】CapsLock 开启：字母直通系统（输入大写英文，标准 IME 行为）。
    // 旧版忽略 CapsLock，大写状态打字母仍被组词，用户按 Shift 想输大写反而出中文。
    // 若正在组词先清干净（TSF 侧 + daemon 侧），避免残留组词吞键。
    if caps_lock_on() && (0x41..=0x5A).contains(&vkey) {
        if owner.this.composing.load(Ordering::SeqCst) {
            owner.this.clear_composition();
            let _ = owner.this.request(TsfRequest::Reset { sid: 0 });
        }
        dlog("CapsLock on: letter passthrough");
        return Ok(BOOL::from(false));
    }
    let r = ch != '\0' || matches!(vkey, 0x20 | 0x08 | 0x0D | 0x1B | 0xBD | 0xBB);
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
    let ctrl = is_key_down(VK_CONTROL);
    let shift = is_key_down(VK_SHIFT);
    let alt = is_key_down(VK_MENU);
    let ch = vkey_to_char(vkey, shift);
    let hwnd = unsafe { GetForegroundWindow() };
    owner.this.focus_hwnd.store(hwnd.0 as i64, Ordering::SeqCst);
    let _ = pic;
    let _ = lparam;
    let handled = owner.handle_key(vkey, ch, ctrl, shift, alt);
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

/// CapsLock 是否开启（toggle 键看低位奇偶，非按下态）
fn caps_lock_on() -> bool {
    unsafe { (GetKeyState(VK_CAPITAL.0 as i32) & 1) != 0 }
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
