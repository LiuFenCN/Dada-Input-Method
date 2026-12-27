//! 候选窗：独立线程 + 置顶无边框窗口 + GDI 绘制（第一阶段）
//!
//! TSF DLL 注入 app 进程，候选窗由专用线程创建并跑消息循环。
//! 主线程通过自定义消息更新内容与位置（跟随输入光标）。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::theme;

/// 窗口状态（主线程 ↔ 窗口线程共享）
#[derive(Clone, Default)]
pub struct CandidateState {
    pub visible: bool,
    /// 【v385】当前候选属于哪个引擎会话（右键「固定到首位/删除」要把动作发回该会话）
    pub sid: u64,
    /// 【v284】窗里列的是「上屏后联想」而不是拼音候选。
    /// 空格在联想态**选高亮词**（与数字键同义，v249 语义、v280 曾放行、v284 恢复）；
    /// 想打普通空格 / 数字时单按 Ctrl 退出联想态（v284，见 tsf.rs 的 0x11 分支）。
    pub assoc: bool,
    pub x: i32,
    pub y: i32,
    /// 横排/竖排
    pub horizontal: bool,
    /// 候选词
    pub candidates: Vec<String>,
    /// 【v346】每个显示项对应的**引擎全局候选下标**（与 candidates 同序，等长）。
    ///
    /// 为什么要这张表：引擎下发的 `resp.candidates` 是从 `page_start` 开始的切片，
    /// 而它的 `SelectCandidate{index}` 用的是**全表**下标。窗口以前直接把「页内第几项」
    /// 当 index 发过去，于是**翻页后 / 展开态过滤模糊音后**，按 3 出来的不是看到的第 3 项
    /// —— 用户报的就是「选的数字和看到的一致，输出不是那个」。
    /// 这里把「显示位 → 全表位」记下来，选词一律按它换算，永不错位。
    pub src_index: Vec<usize>,
    /// 拼音注释（与候选同序）
    pub comments: Vec<String>,
    /// 高亮候选索引（页内）
    pub highlight: usize,
    /// 主题色
    pub bg: u32,
    pub fg: u32,
    pub hl_bg: u32,
    /// 高亮条上的文字色（设置里的 hilited_text_color，config 已做对比度兜底）
    pub hl_fg: u32,
    pub font_size: i32,
    /// 字体名（设置 FontFace）
    pub font_face: String,
    /// 注释色 / 标签色 / 边框
    pub comment_fg: u32,
    pub label_fg: u32,
    pub border: u32,
    /// 是否画注释
    pub show_comments: bool,
    /// 注释在上（true）或在词下（false）
    pub comment_on_top: bool,
    /// 0=下 1=上 2=右 3=左
    pub comment_position: u32,
    /// 每页候选数（页码指示）
    pub page_size: usize,
    /// 当前页起始索引（0-based），用于 "1/3" 指示
    pub page_start: usize,
    /// 候选总数
    pub total: usize,
    /// 0 纯色 1 毛玻璃 2 流光 3 星点
    pub bg_style: u32,
    /// 动画相位（流光用）
    pub anim: f32,
    /// false=一行 9 个；true=五行展开（按 +/- 后）
    pub expanded: bool,
    /// 方案/状态提示（如"双拼"）。画在候选行最左、注释色；空串=不画。
    /// 只有非展开态画它（展开态是多行网格，塞进去只会挤列宽）。
    pub hint: String,
    /// 展开时的「当前行」0..4（数键选当前行）
    pub row_focus: usize,
    /// 【v251】此刻是否「组词中」——拼音还在组字串里，尚未变成汉字。
    ///
    /// 用户 2026-11-01 22:15 报「打杰伦，出现了输出多个拼音」。日志还原：
    /// `jielun` 打完停在 1793541719.365 → **1793541721.365 候选窗被 idle 收走**
    /// → 用户看不到第 1 位候选就是「杰伦」→ 只能按 `=` 叫回窗口，而 `=` 是
    /// 「展开 5 行网格」→ 用户在网格里按数字 7 选中**单字「杰」**，残余 `lun`
    /// → 续打时 composition 已失效 → 裸拼音 `lun` 残留进正文（「杰lun伦」）。
    ///
    /// 结论：**组词中绝不能被无操作计时收窗**。用户要的「2 秒消失」是
    /// 「打完字上屏之后」，不是「拼音打到一半停手」。
    pub composing: bool,
}

/// 方案提示气泡的自动收起定时器 id（本窗口只用这一个 timer）
const TOAST_TIMER: usize = 0x5ADA;
/// 提示气泡停留时长（ms）
const TOAST_MS: u32 = 1200;

/// 【v246】候选窗「无操作自动收起」定时器与默认时长。
///
/// 用户 2026-11-01 定案原话：「现在打完字后候选消失的有点慢，这个时间希望是
/// 默认无操作两秒；如果打开了候选，那就先不消失。」
///
/// 旧实现（v240~v245）是「宿主请求隐藏 → 给 500ms/1500ms 宽限 → 到点收窗」，
/// 只对**宿主主动发的隐藏请求**生效：微信/Electron/Chromium 每敲一段就
/// `abandon_for_new_doc` / `EndComposition` 一次，用户打慢一点（>500ms）窗口
/// 就被收走 —— 这就是「微信打字时候选窗消失」反复报障的根因；
/// 反过来，用户停手不打了却没有隐藏请求，窗口反而一直赖着。
///
/// 现在改成**由无操作计时驱动**：
///   · 每次显示（`update` / 翻页刷新）都重设计时器 ⇒ 语义就是"最后一次操作后 2s"
///   · 到点且没新操作 → 收窗
///   · **展开态（Tab 打开候选网格）不收**，用户正在逐行挑字
///   · 窗口里已经没有候选（上屏/放弃输入）→ 立即收，不留旧候选残影
const HIDE_TIMER: usize = 0x5ADB;
/// 【v295】动态背景动画计时器（流光/星点共用）
const ANIM_TIMER: usize = 0x5ADC;
/// 动画帧间隔：33ms ≈ 30fps。再快 GDI 单线程绘制就会占满 CPU，也没必要。
const ANIM_MS: u32 = 33;
/// 苹果式微动效：窗口淡入（110ms ease-out）与选中胶囊滑动（130ms ease-out）共用 16ms 帧定时器
const FADE_TIMER: usize = 0x5ADD;
const HL_TIMER: usize = 0x5ADE;
const FADE_MS: u32 = 110;
const HL_SLIDE_MS: u32 = 130;

/// 缓出三次方（Apple 默认 ease-out 曲线近似）
fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

thread_local! {
    /// 位置记忆（只在候选窗线程访问，零锁）
    static PLACE_MEM: std::cell::RefCell<PlaceMem> = std::cell::RefCell::new(PlaceMem::default());
    /// 淡入动画状态
    static FADE_ANIM: std::cell::RefCell<Option<std::time::Instant>> = const { std::cell::RefCell::new(None) };
    /// 高亮胶囊滑动动画：(开始时刻, 起始胶囊rect, 目标胶囊rect, 目标高亮下标)
    static HL_ANIM: std::cell::RefCell<Option<(std::time::Instant, (i32, i32, i32, i32), (i32, i32, i32, i32), usize)>> =
        const { std::cell::RefCell::new(None) };
    /// 上一次高亮绘制基准（用于判断是不是纯高亮变化）
    static LAST_HL: std::cell::RefCell<Option<(Vec<String>, bool, usize, (i32, i32, i32, i32))>> =
        const { std::cell::RefCell::new(None) };
}

#[derive(Default)]
struct PlaceMem {
    base_x: i32,
    base_y: i32,
    placed_x: i32,
    placed_y: i32,
    placed_w: i32,
    placed_h: i32,
    above: bool,
    bottom_line: i32,
    placed_valid: bool,
    last_composing: bool,
    rgn_w: i32,
    rgn_h: i32,
}

/// 兼容旧日志字段：记录"预计几点收窗"，只用于排查与协调 hide()/update() 竞争。
static HIDE_GRACE_UNTIL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 当前生效的无操作收起延时（ms）。0 = 永不自动收起。
fn idle_hide_ms() -> u64 {
    let v = crate::config::current().candidate_idle_hide_ms;
    if v == 0 {
        0
    } else {
        v.clamp(200, 60_000)
    }
}


/// 【v244】重绘合并标志：同一轮里 TSF 会连着投 3~7 次 WM_UPDATE（每键一次
/// `update_candidate_window`，几十毫秒内跑好几遍）。窗口线程每次都
/// `measure_size` + `SetWindowPos` + **同步** `UpdateWindow`，等于同一帧画 7 遍
/// —— 用户感知就是"打字卡"。
///
/// 合并方式：投递前 CAS 置位，已置位就**只更新共享 state、不再投消息**
/// （窗口线程处理时会 clone 最新 state，所以内容不会丢）。窗口线程拿到消息后
/// **先清标志再读 state**：清完到读之间若有新更新，会重新投递 → 再画一次，安全；
/// 清之前的更新都已在 state 里 → 合并进本次绘制。不存在丢更新窗口。
static UPDATE_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 【v304】合并标志的"喂狗时间"。合并本身会让同一帧只画一次，但旧实现有个
/// 致命死角：`swap(true)` 之后若 `PostMessageW` 失败（hwnd 刚好被销毁、消息队列
/// 满），标志永远为 true —— 之后每一次 `update()` 都只写 state 就返回，
/// 窗口再也不会被重画/重新显示，用户只能按 `-`/`=` 走另一条路径把 UI 叫回来。
/// 这里记录投递时刻：标志超过 200ms 仍在 = 投递丢了，强制重投一次。
static UPDATE_PENDING_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// 合并标志的有效期：正常窗口线程 <33ms 就处理完，200ms 仍是 pending 只能是丢了。
const UPDATE_PENDING_TTL_MS: u64 = 200;

const WM_UPDATE: u32 = WM_APP + 1;

/// 【v308 诊断】窗口被销毁时区分"我们自己 Drop（WM_CLOSE）"还是"外部（系统/宿主）"。
/// `WM_DESTROY` 里读它：true=预期的收尾，false=有人绕过我们的生命周期把窗口杀了。
static CLOSING_BY_DROP: AtomicBool = AtomicBool::new(false);

/// 投递一次重绘/重显请求（带丢消息自愈，见 `UPDATE_PENDING_MS`）。
///
/// 三种情况：
///   · 没有 pending → 置位 + 记录时刻 + PostMessage
///   · pending 但未超时 → 合并（state 已更新，窗口线程那一条会读到最新内容）
///   · pending 已超时 → 上一投递必然丢了（窗口销毁/队列满），清位重投
fn post_update(h: HWND, moved: bool) {
    let now = theme::now_ms();
    if UPDATE_PENDING.swap(true, Ordering::SeqCst) {
        if now.saturating_sub(UPDATE_PENDING_MS.load(Ordering::SeqCst)) < UPDATE_PENDING_TTL_MS {
            return;
        }
        crate::tsf::dlog("cand update: pending stale -> force repost");
    }
    UPDATE_PENDING_MS.store(now, Ordering::SeqCst);
    unsafe {
        if PostMessageW(Some(h), WM_UPDATE, WPARAM(moved as usize), LPARAM(0)).is_err() {
            // 投递失败：立刻清位，下一次按键还能重投（否则永久沉默）
            UPDATE_PENDING.store(false, Ordering::SeqCst);
            crate::tsf::dlog("cand update: PostMessage failed -> clear pending");
        }
    }
}

/// 鼠标滚轮翻页请求：+1 下一页 / -1 上一页 / 0 无。TSF 每次 UI 更新时消费。
pub static WHEEL_PAGE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// 窗口线程早期退出原因写日志（不依赖 tsf.rs 的 dlog，避免模块耦合）
/// 带 pid：多个宿主进程（Edge/微信/TextInputHost）共用同一份日志，
/// 不记 pid 就会把别的进程的收尾误读成自己的（v308 诊断踩过这个坑）。
fn dlog_exit(msg: &str) {
    let pid = std::process::id();
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(crate::tsf::data_dir().join("dada_tsf.log"))
        .and_then(|mut f| {
            use std::io::Write;
            let _ = writeln!(f, "[cand thread pid={}] {}", pid, msg);
            Ok(())
        });
}

/// 【v304】进程级候选窗槽：整个 DLL 进程只有一个候选窗，生命周期与进程/DLL
/// 一致，而不是与某个 `DadaTsf` COM 实例一致。
///
/// 旧实现把 `CandidateWindow` 放在 TSF 实例字段里：宿主（Chromium/Edge/微信、
/// 浏览器标签切换）频繁 Deactivate → COM 释放实例 → `Drop for CandidateWindow`
/// → `WM_CLOSE` → 窗口线程 `WM_QUIT`。用户看到的就是"候选 UI 老是留不住，
/// 得按一下 `-`/`=` 才叫回来"。窗口必须比实例活得久，才能稳定跟随打字。
static CAND_SLOT: Mutex<Option<CandidateWindow>> = Mutex::new(None);

/// 取进程级候选窗槽（`tsf.rs` 的实例字段直接持有这个 `'static` 引用）。
pub fn slot() -> &'static Mutex<Option<CandidateWindow>> {
    &CAND_SLOT
}

pub struct CandidateWindow {    /// 窗口句柄由窗口线程异步创建后写入（原子共享）。
    /// 【v45】new() 不再阻塞等 hwnd——v44 的 rx.recv_timeout(2s) 跑在 TSF 按键线程上，
    /// 窗口线程一死，每次自愈重建都让宿主卡 2 秒（"打久了卡死"的直接原因）。
    hwnd: Arc<std::sync::atomic::AtomicIsize>,
    /// 创建时间戳（ms）：hwnd 迟迟不发布（线程在建窗前死亡）时据此判死，
    /// 防"创建即死但 is_alive 恒 true 永不重建"的永久沉默死角。
    created_ms: u64,
    pub state: Arc<Mutex<CandidateState>>,
    /// 窗口线程已退出（`WM_QUIT`/建窗失败）。必须参与存活判断：
    /// 窗口被销毁后 Windows 会**复用 hwnd 值**，只查 `IsWindow` 会把别的窗口
    /// 当成自己的候选窗 → 永不重建，候选 UI 彻底不出现（v306 实测踩到）。
    done: Arc<AtomicBool>,
    _thread: std::thread::JoinHandle<()>,
    _stop: Arc<AtomicBool>,
}

impl CandidateWindow {
    pub fn new() -> Self {
        // 新窗口从头开始：清掉上一个窗口遗留的"Drop 关闭中"标记，
        // 否则它会让下一次外部销毁被误记成预期收尾。
        CLOSING_BY_DROP.store(false, Ordering::SeqCst);
        let state = Arc::new(Mutex::new(CandidateState::default()));
        let state_t = state.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_t = stop.clone();
        let done = Arc::new(AtomicBool::new(false));
        let done_t = done.clone();
        // 【v45】hwnd 由窗口线程创建后原子写入；new() 立即返回不阻塞。
        // v44 在此 recv_timeout(2s)——跑在 TSF 按键线程上，窗口线程一死
        // 每次自愈重建都让宿主卡满 2 秒（"打久了卡死"直接原因）。
        let hwnd = Arc::new(std::sync::atomic::AtomicIsize::new(0));
        let hwnd_t = hwnd.clone();
        let thread = std::thread::spawn(move || {
            let _ = unsafe { window_thread(state_t, stop_t, done_t, hwnd_t) };
            // 线程退出痕迹（卡死排查：若 Drop 前无此日志=窗口线程卡死）
            let _ = std::fs::OpenOptions::new().create(true).append(true).open(crate::tsf::data_dir().join("dada_tsf.log"))
                .and_then(|mut f| { use std::io::Write; f.write_all(b"[cand thread exit]\n") });
        });
        Self {
            hwnd,
            created_ms: theme::now_ms(),
            state,
            done,
            _thread: thread,
            _stop: stop,
        }
    }

    /// 诊断用：窗口被判死时的具体原因。
    ///
    /// 【v244】「hwnd 还没发布」（线程建窗前卡住/失败）和「hwnd 已失效」
    /// （窗口被销毁）是两种完全不同的故障：前者要查建窗路径，后者要查谁
    /// DestroyWindow。不打出来就只能靠猜。
    pub fn dead_reason(&self) -> String {
        let raw = self.hwnd.load(Ordering::SeqCst);
        if raw == 0 {
            format!(
                "hwnd-unpublished age={}ms",
                theme::now_ms().saturating_sub(self.created_ms)
            )
        } else {
            format!("hwnd-destroyed raw=0x{raw:x}")
        }
    }

    fn hwnd_val(&self) -> HWND {
        HWND(self.hwnd.load(Ordering::SeqCst) as *mut core::ffi::c_void)
    }

    /// 更新内容并定位显示（不激活）
    pub fn update(&self, st: CandidateState) {
        // 有真实内容要显示 → 取消任何待执行的延迟隐藏（见 HIDE_GRACE_MS）
        if st.visible {
            HIDE_GRACE_UNTIL.store(0, Ordering::SeqCst);
        }
        let moved = {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let m = s.x != st.x || s.y != st.y;
            *s = st;
            m
        };
        let h = self.hwnd_val();
        if h.is_invalid() || self.done.load(Ordering::SeqCst) {
            return; // 窗口尚未创建或线程已退：下一键重建（见 is_alive 的 done 说明）
        }
        // 【v244】同一帧内的重复刷新合并成一次（见 UPDATE_PENDING 的说明）。
        // 已有一条排队未处理时：state 刚写进去，窗口线程处理那一条就会读到最新内容。
        post_update(h, moved);
        // 【v310】同 refresh_paint 的兜底：按键路径上直接确认窗口真的在屏幕上。
        // 只靠 PostMessage 时，宿主/合成器在显示前再隐藏一次就又是"没候选"。
        if !unsafe { IsWindowVisible(h).as_bool() } {
            unsafe {
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            }
        }
    }

    /// 窗口是否仍存活。hwnd 尚未发布（0）时给 3 秒创建宽限（线程刚 spawn 属正常），
    /// 超过仍未发布 = 线程建窗前死亡 → 判死触发重建（防永久沉默死角）。
    pub fn is_alive(&self) -> bool {
        // 线程已退出 → 必死，忽略 hwnd 值（可能已被系统复用给别的窗口）
        if self.done.load(Ordering::SeqCst) {
            return false;
        }
        let h = self.hwnd_val();
        if h.is_invalid() {
            return theme::now_ms().saturating_sub(self.created_ms) < 3000;
        }
        unsafe { IsWindow(Some(h)).as_bool() }
    }

    /// 仅重绘（方向键/翻页移高亮用）。
    ///
    /// 【v244】两点关键修正：
    /// 1. **取消待执行的隐藏**。用户在移动高亮/翻页 = 明确在挑字，此刻任何
    ///    待执行的 `SW_HIDE` 都必须作废。原来这里不改 `visible`，一旦前一次
    ///    `hide()` 把 `visible` 置了 false，宽限到点窗口就自己收了 ——
    ///    这就是用户报的「还在翻页找字时候选窗消失」。
    /// 2. 顺带把 `visible` 复位为 true（还有候选时），让随后的 WM_UPDATE 走
    ///    "显示" 分支而不是 "等待隐藏" 分支。
    pub fn refresh_paint(&self) {
        HIDE_GRACE_UNTIL.store(0, Ordering::SeqCst);
        {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !s.candidates.is_empty() {
                s.visible = true;
            }
        }
        let h = self.hwnd_val();
        if h.is_invalid() || self.done.load(Ordering::SeqCst) {
            return;
        }
        post_update(h, false);
        // 【v310】兜底：每次"有新候选"的更新之后，从 TSF 线程直接确认窗口在屏幕上。
        // 窗口线程里那条显示路径要排在消息队列后面，宿主若在几毫秒内又把它藏起来
        // （Chromium 焦点/合成器重排），用户看到的仍是"候选没出来"。这里是同步的
        // 最后一道保险，ShowWindow 幂等，已在屏上时几乎无成本。
        if !unsafe { IsWindowVisible(h).as_bool() } {
            unsafe {
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            }
        }
    }

    /// 请求隐藏。**带来源行号**（v244）：触发隐藏的路径有 8 条
    /// （宿主重绘/EndComposition/切焦点/上屏…），不记来源就只能靠猜。
    ///
    /// 【v246 规则】不再"立刻 SW_HIDE"，也不是固定 500ms 宽限，而是三档：
    ///   1. 窗口里没有候选（已上屏/纯气泡）→ 立即隐藏，不留残影
    ///   2. 展开态（用户按 Tab 打开候选网格，正在逐行挑字）→ **不隐藏**，
    ///      只把 visible 置 false；等用户上屏（候选清空）才走第 1 档
    ///   3. 常规态还有候选 → 交给无操作计时器，默认 2s 后收窗
    ///      （`CandidateIdleHideMs=0` 则不收）
    #[track_caller]
    pub fn hide(&self) {
        let caller = std::panic::Location::caller();
        let src = format!(
            "{}:{}",
            caller.file().rsplit(['\\', '/']).next().unwrap_or("?"),
            caller.line()
        );
        // 【v251】注意：这里**不再**先无条件 `visible = false`。
        // 旧代码在判断"要不要留"之前就把 visible 置 false，于是展开态/组词态
        // 虽然 `return` 保留画面，`visible` 却已经是 false —— 后续
        // `cand_window_visible()`（`func_keys_active` 的判据之一）会以为窗口不在，
        // 紧接着的 `=` / 数字 / 退格就被放行给宿主。现在只在真正隐藏时才置 false。
        let (had_content, expanded, composing) = {
            let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            (s.visible && !s.candidates.is_empty(), s.expanded, s.composing)
        };
        let h = self.hwnd_val();
        if h.is_invalid() || self.done.load(Ordering::SeqCst) {
            // 窗口线程已退：只更新状态（visible=false），下一次按键会重建窗口
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            s.visible = false;
            return;
        }
        if !had_content {
            {
                let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
                s.visible = false;
            }
            unsafe {
                let _ = ShowWindow(h, SW_HIDE);
            }
            return;
        }
        if expanded {
            // 展开态：用户正在挑字，宿主重绘/EndComposition 一律不理。
            crate::tsf::dlog(&format!("cand hide req (expanded -> keep) from {src}"));
            return;
        }
        if composing {
            // 【v251】组词中（拼音还没上屏）：同理不收。
            // 微信/Electron 每敲一段就 EndComposition 一次，用户停手想选词时
            // 窗口必须还在，否则只能靠 `=` 瞎摸。
            crate::tsf::dlog(&format!("cand hide req (composing -> keep) from {src}"));
            return;
        }
        let idle = idle_hide_ms();
        if idle == 0 {
            crate::tsf::dlog(&format!("cand hide req (idle disabled -> keep) from {src}"));
            return;
        }
        {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            s.visible = false;
        }
        HIDE_GRACE_UNTIL.store(theme::now_ms() + idle, Ordering::SeqCst);
        crate::tsf::dlog(&format!("cand hide req (idle {idle}ms) from {src}"));
        unsafe {
            let _ = PostMessageW(Some(h), WM_UPDATE, WPARAM(0), LPARAM(0));
        }
    }

    /// 立刻收窗（不保留旧候选画面）。
    ///
    /// 【v246】上屏（`commit_text`）专用。用户报「打完字后候选消失的有点慢」，
    /// 根因是上屏那一刻窗口里还留着**上一批候选**，走宽限就得等 0.5~1.5 秒才消失。
    /// 上屏后本来就没有可显示内容，直接抹掉 state + `SW_HIDE` 最干净。
    ///
    /// 这里跨线程直接 `ShowWindow`（安全，不像 `DestroyWindow` 只能本线程）；
    /// 定时器不在这里 Kill —— timer 属于窗口线程，跨线程 KillTimer 无效，
    /// 到点后它自己会发现 `visible=false` 且候选为空，再隐藏一次也无害。
    pub fn hide_now(&self) {
        HIDE_GRACE_UNTIL.store(0, Ordering::SeqCst);
        {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            s.visible = false;
            s.candidates.clear();
            // 【v346】下标映射必须跟候选一起清，否则下一批候选会拿到上一批的映射
            s.src_index.clear();
            s.hint.clear();
        }
        let h = self.hwnd_val();
        if h.is_invalid() || self.done.load(Ordering::SeqCst) {
            return;
        }
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
        crate::tsf::dlog("cand hide now (commit)");
    }
}

/// 销毁候选窗：置 stop 并向窗口 PostMessage(WM_CLOSE)。
/// 关键：DestroyWindow 只能销毁本线程创建的窗口，跨线程调用会静默失败
/// （返回 0、不触发 WM_DESTROY），导致窗口线程永远阻塞在 GetMessageW、
/// GWLP_USERDATA 里的 Box 状态泄漏、DLL 卸载后线程执行已释放代码 → c0000005。
/// 改用 WM_CLOSE：由系统投递到窗口线程，DefWindowProc 在正确线程 DestroyWindow
/// → WM_DESTROY 释放 Box + PostQuitMessage → 消息循环退出。
impl Drop for CandidateWindow {
    fn drop(&mut self) {
        // 【v257 诊断】候选窗线程被 WM_QUIT 打断时，真相是"对象被 Drop 了"
        // （Drop → WM_CLOSE → DestroyWindow → PostQuitMessage）。
        // 之前只有 `[cand thread] msg loop got WM_QUIT`，看不出是谁触发的，
        // 只能靠猜。带上 hwnd 才能和 `cand window dead` 里的 raw 对上。
        dlog_exit(&format!(
            "Drop CandidateWindow hwnd=0x{:x}",
            self.hwnd.load(Ordering::SeqCst)
        ));
        self._stop.store(true, Ordering::SeqCst);
        CLOSING_BY_DROP.store(true, Ordering::SeqCst);
        let h = self.hwnd_val();
        if h.is_invalid() {
            return; // 窗口从未创建，线程会自行退出
        }
        unsafe {
            // 跨线程安全：PostMessage 把消息排入目标线程队列并唤醒 GetMessageW
            if PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)).is_err() {
                // 窗口/线程已不存在，兜底直接销毁（本线程才可能成功）
                let _ = DestroyWindow(h);
            }
        }
    }
}

/// 窗口线程：注册类、创建窗口、消息循环
unsafe fn window_thread(
    state: Arc<Mutex<CandidateState>>,
    stop: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    hwnd_out: Arc<std::sync::atomic::AtomicIsize>,
) {
    // 注册到全局线程表（DLL 卸载时统一停止，防止 unload 后执行已释放代码崩溃）
    crate::bg_threads::register(stop.clone(), done.clone());
    let hinst = GetModuleHandleW(None).unwrap_or_default();
    let class_name: Vec<u16> = "DadaCandidateWnd".encode_utf16().chain(std::iter::once(0)).collect();

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: WNDCLASS_STYLES(CS_HREDRAW.0 | CS_VREDRAW.0),
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: HINSTANCE(hinst.0),
        hIcon: HICON::default(),
        hCursor: HCURSOR::default(),
        hbrBackground: HBRUSH::default(),
        lpszMenuName: PCWSTR::null(),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        hIconSm: HICON::default(),
    };
    // 【v45 根因修复】同类第二次 RegisterClassExW 返回 0（ERROR_CLASS_ALREADY_EXISTS）。
    // 旧代码把 atom==0 一律当失败 → 同进程多个 DadaTsf 实例（Firefox 多标签/多窗口）
    // 第二个起的窗口线程"创建即死"，表现为候选窗消失 + v44 自愈每键重建卡 2s。
    // 【v57】实测 err 并非恒为 1415（日志见 err=1410 等），精确匹配错误码不可靠 →
    // 一律"尝试建窗"：类若已存在（前一线程注册过、进程内共享）则 CreateWindow 成功；
    // 类若真不存在则 CreateWindow 失败并记日志退出。不再因错误码不匹配而直接 return 死掉。
    let atom = RegisterClassExW(&wc);
    if atom == 0 {
        let err = GetLastError();
        dlog_exit(&format!("RegisterClass atom=0 err={} (try CreateWindow anyway)", err.0));
    }

    // CreateWindowEx 会把 state 的 Arc 移入 Box 泄漏给 wndProc，提前留一份
    // 供 hwnd 就绪后的补渲染检查使用。
    let state_for_check: Arc<Mutex<CandidateState>> = Arc::clone(&state);
    let hwnd = match CreateWindowExW(
        // 【v289】加 WS_EX_LAYERED：候选窗要做真·玻璃 —— 半透明必须靠
        // SetLayeredWindowAttributes(LWA_ALPHA)，普通窗口画出来永远是不透明色块，
        // 用户的原话就是"不像玻璃，感觉和背后窗口内容无关"。
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED,
        PCWSTR(class_name.as_ptr()),
        PCWSTR::null(),
        WS_POPUP,
        0,
        0,
        1,
        1,
        None,
        None,
        Some(HINSTANCE(hinst.0)),
        Some(Box::into_raw(Box::new(state)) as *const _),
    ) {
        Ok(h) => h,
        Err(_) => {
            dlog_exit("cand CreateWindowEx failed");
            return;
        }
    };
    hwnd_out.store(hwnd.0 as isize, Ordering::SeqCst);

    // 【v76】hwnd 就绪后主动补渲染：候选窗在 ActivateEx 时预创建，但用户
    // 可能激活后立即打字，首键的 WM_UPDATE 仍可能早于 hwnd 被丢弃。state
    // 已持有最新内容，可见就同步走一遍渲染，杜绝丢首键候选。
    // 【v244】判据从 `visible` 放宽到"有候选也画"：`update()` 在 hwnd 未发布时
    // 是**先写 state 再丢弃消息**，但 `CandidateState::default()` 的 visible 是
    // false，若上一次 update 走的是"隐藏"分支，这里就会漏补 —— 表现为 rebuild
    // 后那一键没候选窗（用户说的"候选出来慢"）。
    unsafe {
        // 【v304】无论 state 里有没有内容都同步补一次：hwnd 刚发布时若有按键在
        // 发布时间点之前就投递失败（`update()` 看到 hwnd 无效直接返回），
        // 那次的内容已经写进 state，这里必须无条件渲染一遍，不能靠 visible 猜。
        let s0 = state_for_check.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if s0.visible || !s0.candidates.is_empty() || !s0.hint.is_empty() {
            let _ = SendMessageW(hwnd, WM_UPDATE, Some(WPARAM(1)), Some(LPARAM(0)));
        }
        // 新窗口的第一条消息已经同步处理完，合并标志按"没有 pending"重置，
        // 防止旧窗口死亡时留下的 true 把后续更新全部吞掉。
        UPDATE_PENDING.store(false, Ordering::SeqCst);
        UPDATE_PENDING_MS.store(0, Ordering::SeqCst);
    }

    // Win11：系统级窗口圆角（Win10 无此 API，失败静默忽略）
    theme::apply_round_corners(hwnd);

    // 消息循环（直到 stop）
    let mut msg = MSG::default();
    while !stop.load(Ordering::SeqCst) {
        let r = GetMessageW(&mut msg, None, 0, 0);
        if r.0 == 0 {
            dlog_exit(&format!(
                "msg loop got WM_QUIT (r=0) hwnd=0x{:x} stop={}",
                hwnd.0 as isize,
                stop.load(Ordering::SeqCst)
            ));
            break;
        }
        if r.0 == -1 {
            dlog_exit(&format!("msg loop GetMessageW ERR err={}", GetLastError().0));
            break;
        }
        let _ = TranslateMessage(&msg);
        let _ = DispatchMessageW(&msg);
    }
    let _ = DestroyWindow(hwnd);
    done.store(true, Ordering::SeqCst);
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let cs = lparam.0 as *const CREATESTRUCTW;
            let state = (*cs).lpCreateParams as *const Arc<Mutex<CandidateState>>;
            // 【32 位移植】SetWindowLongPtrW 的第三参类型随平台变：
            // x64 下是 isize，x86 下是 i32（LONG_PTR 宽度不同）。
            // 用 "as isize as _" 让编译器按平台推断目标类型：
            // 先转 isize 保证不丢信息（x86 的 isize 本就是 32 位），再按签名收窄。
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize as _);
            LRESULT(1)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as i32;
            if delta != 0 {
                let d = if delta > 0 { -1 } else { 1 }; // wheel up = prev page
                WHEEL_PAGE.fetch_add(d, std::sync::atomic::Ordering::SeqCst);
            }
            LRESULT(0)
        }
        // 【v385】候选右键菜单：固定到首位 / 删除该候选
        WM_RBUTTONUP => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Arc<Mutex<CandidateState>>;
            if ptr.is_null() {
                return LRESULT(0);
            }
            let state_arc = (*ptr).clone();
            let s = state_arc.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if s.candidates.is_empty() || s.assoc {
                return LRESULT(0);
            }
            let cx = (lparam.0 & 0xFFFF) as i16 as i32;
            let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let hit = hit_test_candidate(hwnd, &s, cx, cy);
            if let Some(idx) = hit {
                let word = s.candidates[idx].clone();
                let sid = s.sid;
                let mut pt = POINT { x: cx, y: cy };
                let _ = ClientToScreen(hwnd, &mut pt);
                let rows = vec![
                    crate::menu_window::Row::Header(format!("{}.{}", idx + 1, word)),
                    crate::menu_window::Row::Sep,
                    crate::menu_window::Row::Item {
                        label: "固定到首位".to_string(),
                        checked: false,
                    },
                    crate::menu_window::Row::Item {
                        label: "删除该候选".to_string(),
                        checked: false,
                    },
                ];
                let arc_cb = state_arc.clone();
                let hwnd_val = hwnd.0 as isize;
                crate::menu_window::show(pt.x, pt.y, rows, move |picked| {
                    let Some(choice) = picked else {
                        crate::tsf::dlog("cand menu dismissed (no pick)");
                        return;
                    };
                    crate::tsf::dlog(&format!("cand menu picked={choice} word={word:?}"));
                    // 【v388 修复】`picked` 是「条目序号」（menu_window::measure 里的
                    // item_ordinal：只有 Row::Item 才编号，Header/Sep 不占号），
                    // 不是 rows 下标。这里 rows 是 [Header, Sep, Item(固定), Item(删除)]，
                    // 所以条目序号是 0=固定到首位、1=删除该候选 —— 此前误按 rows 下标
                    // 写成 2/3，永远落进 `_ => return`，两个菜单项点了都没反应。
                    let pin = match choice {
                        0 => true,
                        1 => false,
                        _ => return,
                    };
                    let ok = crate::tsf::send_cand_action(sid, pin, &word);
                    if !ok {
                        return;
                    }
                    // 本地候选列表同步改一下，立刻看到效果（下次引擎响应会覆盖为权威列表）
                    {
                        let mut g = arc_cb.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(p) = g.candidates.iter().position(|w| w == &word) {
                            if pin {
                                let w = g.candidates.remove(p);
                                g.candidates.insert(0, w);
                                if p < g.src_index.len() {
                                    let si = g.src_index.remove(p);
                                    g.src_index.insert(0, si);
                                }
                                if p < g.comments.len() {
                                    let cm = g.comments.remove(p);
                                    g.comments.insert(0, cm);
                                }
                            } else {
                                g.candidates.remove(p);
                                if p < g.src_index.len() {
                                    g.src_index.remove(p);
                                }
                                if p < g.comments.len() {
                                    g.comments.remove(p);
                                }
                                if g.candidates.is_empty() {
                                    g.visible = false;
                                }
                            }
                            g.highlight = g.highlight.min(g.candidates.len().saturating_sub(1));
                        }
                    }
                    let h = HWND(hwnd_val as *mut core::ffi::c_void);
                    if !h.is_invalid() {
                        post_update(h, false);
                        let _ = InvalidateRect(Some(h), None, true);
                    }
                });
            }
            LRESULT(0)
        }
        WM_UPDATE => {
            // 【v244】先清合并标志再读 state：清之前的多次更新都已在 state 里
            // （合并进本次绘制）；清之后若有新更新会重新投递 → 再画一次，不丢更新。
            UPDATE_PENDING.store(false, Ordering::SeqCst);
            UPDATE_PENDING_MS.store(0, Ordering::SeqCst);
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Arc<Mutex<CandidateState>>;
            if !ptr.is_null() {
                let state = &*ptr;
                // 拷贝状态后立即释放锁——下面 SetWindowPos/UpdateWindow 会触发
                // WM_PAINT，paint 也要 lock；嵌套持锁会自死锁（历史卡死根因）。
                // unwrap_or_else：锁中毒时 panic 会穿过 extern "system" → c000041d 闪退
                let s = state.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let moved = wparam.0 != 0;
                // 【v304 诊断】"有候选但窗口不在屏幕上"是本轮用户报的核心现象：
                // 打出候选了却看不见，按 - 才叫回来。先记下进入时的真实可见性，
                // 才能分清是"没画"还是"画了又被藏"。
                if s.visible && !s.candidates.is_empty() && !unsafe { IsWindowVisible(hwnd).as_bool() } {
                    crate::tsf::dlog("cand update enter: expected visible but window hidden");
                }
                // 纯提示气泡（无候选）到点自己收；一旦有真实候选就取消定时器，
                // 绝不让气泡的收起逻辑去藏正在组词的候选窗。
                if s.visible && s.candidates.is_empty() && !s.hint.is_empty() {
                    let _ = SetTimer(Some(hwnd), TOAST_TIMER, TOAST_MS, None);
                } else {
                    let _ = KillTimer(Some(hwnd), TOAST_TIMER);
                }
                // 【v251】用 show 标志取代原来"if !visible … else 显示"的二元结构：
                // 组词态/展开态即使宿主要求隐藏，也要把窗口**画回去**，
                // 不能只 return —— 否则 visible 与屏幕画面不一致。
                let mut show = s.visible;
                if !s.visible {
                    // 【v246】三档收窗，规则见 `hide()` 的文档：
                    //   1. 候选已经空了（上屏/放弃输入）→ 立刻收，不留旧候选画面
                    //   2. 展开态（用户在候选网格里挑字）→ 任何隐藏请求都作废
                    //   3. 常规态还有候选 → 等无操作计时到点（默认 2s）
                    if s.candidates.is_empty() {
                        HIDE_GRACE_UNTIL.store(0, Ordering::SeqCst);
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    } else if s.expanded || s.composing {
                        // 【v251】组词中与展开态同等对待：拼音还没上屏就绝不收窗，
                        // 并把 visible 补回 true —— 否则 `func_keys_active` 会误判
                        // "窗口不在"而把数字 / 翻页 / 退格放行给宿主。
                        HIDE_GRACE_UNTIL.store(0, Ordering::SeqCst);
                        {
                            let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
                            g.visible = true;
                        }
                        let _ = KillTimer(Some(hwnd), HIDE_TIMER);
                        show = true;
                    } else {
                        let deadline = HIDE_GRACE_UNTIL.load(Ordering::SeqCst);
                        let now = theme::now_ms();
                        if deadline > now {
                            let wait = (deadline - now).min(60_000) as u32;
                            let _ = SetTimer(Some(hwnd), HIDE_TIMER, wait, None);
                            // 【v304】宽限只能"推迟收窗"，不能把**已经不在屏幕上**的窗口
                            // 继续留在隐身状态。旧实现无条件 return，若窗口此前被宿主
                            // 隐藏（Chromium 焦点切换/宿主强行 ShowWindow(SW_HIDE)），
                            // 有候选却一直看不见，直到宽限到点再收一次 —— 表现就是
                            // "打字时候选窗不出现，按 - 才叫回来"。
                            if IsWindowVisible(hwnd).as_bool() {
                                return LRESULT(0); // 保持当前画面（仍是刚才那批候选）
                            }
                            crate::tsf::dlog("cand update: grace window hidden -> reshow");
                            show = true;
                        } else {
                            let _ = ShowWindow(hwnd, SW_HIDE);
                        }
                    }
                }
                if show {
                    let (w, h) = measure_size(&s);
                    let was_visible = IsWindowVisible(hwnd).as_bool();
                    // 【稳位 v405】同一段连续组词/联想期间锚点固定：
                    // 之前每次选词后残余拼音变短 → GetTextExt 右端 ext.right 左移 →
                    // 候选窗跟着选词左右爬、注释/展开变高触发 clamp 上下翻。现在只在
                    // 窗口重新出现或新一轮组词开始时定位一次，之后锚点钉住。
                    let (px, py, just_faded) = PLACE_MEM.with(|c| {
                        let mut pm = c.borrow_mut();
                        let fresh = !was_visible || (!pm.last_composing && s.composing);
                        pm.last_composing = s.composing;
                        let wa = unsafe { theme::monitor_workarea(POINT { x: s.x, y: s.y }) };
                        let (x, y) = compute_stable_pos(&mut pm, s.x, s.y, w, h, wa, fresh);
                        (x, y, fresh && !was_visible)
                    });
                    let need_pos = !was_visible || {
                        let mut cur = RECT::default();
                        let _ = GetWindowRect(hwnd, &mut cur);
                        (cur.right - cur.left != w)
                            || (cur.bottom - cur.top != h)
                            || cur.left != px
                            || cur.top != py
                    };
                    if need_pos {
                        let _ = SetWindowPos(
                            hwnd,
                            Some(HWND_TOPMOST),
                            px,
                            py,
                            w,
                            h,
                            SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        );
                    }
                    // 【v313/v405】圆角区域只在尺寸变化时重建（WM_PAINT 另有自愈检查），
                    // 避免每次选词都重建 HRGN 引发边缘闪烁。
                    {
                        let prev_rgn_wh = PLACE_MEM.with(|c| (c.borrow().rgn_w, c.borrow().rgn_h));
                        if prev_rgn_wh != (w, h) {
                            PLACE_MEM.with(|c| {
                                let mut m = c.borrow_mut();
                                m.rgn_w = w;
                                m.rgn_h = h;
                            });
                            let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, 14, 14);
                            if !rgn.is_invalid() {
                                if SetWindowRgn(hwnd, Some(rgn), true) == 0 {
                                    let _ = DeleteObject(HGDIOBJ(rgn.0));
                                }
                            }
                        }
                    }
                    // 【v289/v291/v405】整体透明度：毛玻璃按配置浓度，其余 255。
                    // 苹果式入场：仅在新出现那一刻做 110ms ease-out 淡入（alpha 比例插值，
                    // 不重画 GDI），组词过程中绝不反复闪。
                    let cfg = crate::config::refresh();
                    let target_alpha: u8 = if cfg.bg_style == 1 {
                        cfg.glass_alpha.clamp(120, 255) as u8
                    } else {
                        255u8
                    };
                    FADE_ANIM.with(|c| *c.borrow_mut() = None);
                    let _ = KillTimer(Some(hwnd), FADE_TIMER);
                    if just_faded && !s.expanded && !s.candidates.is_empty() {
                        FADE_ANIM.with(|c| *c.borrow_mut() = Some(std::time::Instant::now()));
                        let _ = SetLayeredWindowAttributes(
                            hwnd,
                            COLORREF(0),
                            ((target_alpha as f32) * 0.30) as u8,
                            LWA_ALPHA,
                        );
                        let _ = SetTimer(Some(hwnd), FADE_TIMER, 16, None);
                    } else {
                        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), target_alpha, LWA_ALPHA);
                    }
                    // 【v405】高亮胶囊滑动（苹果式连续插值）：只在非展开态、同一批候选里
                    // 高亮下标变化时触发（方向键/Tab 选行/数字键预高亮），选词上屏/换页不播。
                    {
                        let to_pill = measure_pill_rect(&s);
                        let prev_last = LAST_HL.with(|c| c.borrow().clone());
                        LAST_HL.with(|c| {
                            *c.borrow_mut() =
                                to_pill.map(|r| (s.candidates.clone(), s.expanded, s.highlight, r))
                        });
                        let mut next_anim = None;
                        if !s.expanded
                            && !s.candidates.is_empty()
                            && s.highlight < s.candidates.len()
                        {
                            if let (Some((pc, pe, ph, pr)), Some(to_r)) = (prev_last, to_pill) {
                                if pc == s.candidates && !pe && ph != s.highlight && pr != to_r {
                                    let from_r = HL_ANIM
                                        .with(|c| {
                                            if let Some((t0, f0, to0, _)) = *c.borrow() {
                                                let p = ease_out_cubic(
                                                    t0.elapsed().as_millis() as f32 / HL_SLIDE_MS as f32,
                                                );
                                                Some(lerp_rect(f0, to0, p))
                                            } else {
                                                None
                                            }
                                        })
                                        .unwrap_or(pr);
                                    next_anim = Some((std::time::Instant::now(), from_r, to_r, s.highlight));
                                }
                            }
                        }
                        let anim_on = next_anim.is_some();
                        HL_ANIM.with(|c| *c.borrow_mut() = next_anim);
                        if anim_on {
                            let _ = SetTimer(Some(hwnd), HL_TIMER, 16, None);
                        } else {
                            let _ = KillTimer(Some(hwnd), HL_TIMER);
                        }
                    }
                    // 【v304】显示兜底：SWP_SHOWWINDOW 之外再确认一次窗口真的在屏幕上。
                    // Chromium/Edge 这类多进程宿主在焦点切换时会强行改窗口显示状态，
                    // 只调 SetWindowPos 偶尔"设置成功但仍是隐藏"，候选就人间蒸发。
                    if !IsWindowVisible(hwnd).as_bool() {
                        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                        crate::tsf::dlog("cand show fallback: ShowWindow(SW_SHOWNOACTIVATE)");
                    }
                    if moved {
                        let _ = InvalidateRect(Some(hwnd), None, true);
                    }
                    // 【v295】流光/星点：开动画节拍。其余样式不需要，直接停掉。
                    {
                        let style = crate::config::refresh().bg_style;
                        if style == 2 || style == 3 {
                            let _ = SetTimer(Some(hwnd), ANIM_TIMER, ANIM_MS, None);
                        } else {
                            let _ = KillTimer(Some(hwnd), ANIM_TIMER);
                        }
                    }
                    // 【v246】无操作计时：**每次显示都重设**，语义就是
                    // "最后一次操作后 N 毫秒没动静才收窗"。
                    // 【v251】组词中不设——拼音还没上屏，收窗等于让用户瞎选；
                    // 展开态 / 配置成 0 / 没候选（纯提示气泡有 TOAST_TIMER 管）同样不设。
                    let idle = idle_hide_ms();
                    if idle > 0 && !s.expanded && !s.composing && !s.candidates.is_empty() {
                        let _ = SetTimer(Some(hwnd), HIDE_TIMER, idle.min(60_000) as u32, None);
                    } else {
                        let _ = KillTimer(Some(hwnd), HIDE_TIMER);
                    }
                }
                let _ = InvalidateRect(Some(hwnd), None, true);
                let _ = UpdateWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            // 【v384 取证】候选窗重绘是**同步**做在宿主 UI 线程上的（下面 show 路径里的
            // `UpdateWindow`），所以单次绘制几毫秒就等于每键卡几毫秒。这里记下 >=8ms
            // 的绘制，判断"卡"到底卡在绘制还是卡在引擎。
            let t_paint = std::time::Instant::now();
            // 【v381】圆角自愈：`SetWindowRgn` 设的窗口区域会在宿主/系统对窗口
            // 做 SetWindowPos（改尺寸、跨 DPI、被 Chromium 这类多层窗口宿主重排）
            // 之后被**清回整块矩形** —— 表现就是候选条四角变直角（"怎么变成方的了"），
            // v313 那次只在每次 show 时设一遍，窗口一直挂着不重新 show 就再也没补。
            // 这里在绘制入口检查一次：区域没了就按当前客户区边长重建。
            // 成本是一次 GetWindowRgn，绘制本来就低频。
            {
                let mut cr0 = RECT::default();
                let _ = GetClientRect(hwnd, &mut cr0);
                let (cw, chh) = (cr0.right, cr0.bottom);
                if cw > 0 && chh > 0 {
                    // GetWindowRgn 要一个"接收区域"的 HRGN 作参数（不是 HDC），
                    // 返回 RGN_ERROR(0) 就表示窗口当前没有被裁成任何形状 = 整块矩形。
                    let probe = CreateRectRgn(0, 0, 0, 0);
                    if !probe.is_invalid() {
                        let kind = GetWindowRgn(hwnd, probe);
                        let _ = DeleteObject(HGDIOBJ(probe.0));
                        if kind.0 == 0 {
                            let rgn = CreateRoundRectRgn(0, 0, cw + 1, chh + 1, 14, 14);
                            if !rgn.is_invalid() {
                                if SetWindowRgn(hwnd, Some(rgn), true) == 0 {
                                    let _ = DeleteObject(HGDIOBJ(rgn.0));
                                } else {
                                    crate::tsf::dlog(&format!(
                                        "cand paint: round region restored {cw}x{chh}"
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Arc<Mutex<CandidateState>>;
            if !ptr.is_null() {
                let state = &*ptr;
                let s = state.lock().unwrap_or_else(|e| e.into_inner()).clone();
                // 【v295】双缓冲：流光/星点是 30fps 连续重绘，直接往窗口 DC 上叠画会闪。
                // 先画到内存位图再一次性 BitBlt；paint() 的入参是"整块表面"，
                // 所以这里用 client 矩形（原来传的是 rcPaint，动画下会撕裂）。
                let mut cr = RECT::default();
                let _ = GetClientRect(hwnd, &mut cr);
                if cr.right > 0 && cr.bottom > 0 {
                    let mem = CreateCompatibleDC(Some(hdc));
                    if !mem.is_invalid() {
                        let bmp = CreateCompatibleBitmap(hdc, cr.right, cr.bottom);
                        if !bmp.is_invalid() {
                            let ob = SelectObject(mem, HGDIOBJ(bmp.0));
                            paint(mem, &s, &cr);
                            let _ = BitBlt(hdc, 0, 0, cr.right, cr.bottom, Some(mem), 0, 0, SRCCOPY);
                            let _ = SelectObject(mem, ob);
                            let _ = DeleteObject(HGDIOBJ(bmp.0));
                            let _ = DeleteDC(mem);
                            let _ = EndPaint(hwnd, &ps);
                            let el = t_paint.elapsed().as_millis();
                            if el >= 8 {
                                crate::tsf::dlog(&format!(
                                    "cand paint slow {}ms ({}x{})",
                                    el, cr.right, cr.bottom
                                ));
                            }
                            return LRESULT(0);
                        }
                        let _ = DeleteDC(mem);
                    }
                }
                let rect = RECT {
                    left: ps.rcPaint.left,
                    top: ps.rcPaint.top,
                    right: ps.rcPaint.right,
                    bottom: ps.rcPaint.bottom,
                };
                paint(hdc, &s, &rect);
            }
            let _ = EndPaint(hwnd, &ps);
            let el = t_paint.elapsed().as_millis();
            if el >= 8 {
                crate::tsf::dlog(&format!("cand paint slow {}ms (direct)", el));
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER => {
            // 苹果式淡入帧：110ms ease-out 到目标不透明度后停表
            if wparam.0 == FADE_TIMER {
                let cfg = crate::config::refresh();
                let target_alpha: u8 = if cfg.bg_style == 1 {
                    cfg.glass_alpha.clamp(120, 255) as u8
                } else {
                    255u8
                };
                // 【20261227 闪退修复】不能用 `if let Some(t0) = *c.borrow()` 后再
                // `c.borrow_mut()`：if-let 的临时 Ref 存活到整个分支结束，动画到 110ms
                // 收尾时必然触发 "RefCell already borrowed" panic，panic 穿过 wndproc
                // 的 extern "system" 直接 abort 宿主（Edge / Firefox / Timeflow 闪退）。
                // 这里只借一次 RefMut，读和清空都在同一个可变借用里完成。
                let done = FADE_ANIM.with(|c| {
                    let mut slot = c.borrow_mut();
                    if let Some(t0) = *slot {
                        let p = t0.elapsed().as_millis() as f32 / FADE_MS as f32;
                        if p >= 1.0 {
                            *slot = None;
                            true
                        } else {
                            let k = 0.30 + 0.70 * ease_out_cubic(p);
                            let a = ((target_alpha as f32) * k).round().clamp(1.0, 255.0) as u8;
                            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), a, LWA_ALPHA);
                            false
                        }
                    } else {
                        true
                    }
                });
                if done {
                    let _ = KillTimer(Some(hwnd), FADE_TIMER);
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), target_alpha, LWA_ALPHA);
                }
                return LRESULT(0);
            }
            // 高亮胶囊滑动帧：130ms ease-out，结束后停表并做一帧精确终态绘制
            if wparam.0 == HL_TIMER {
                let expired = HL_ANIM.with(|c| {
                    if let Some((t0, _, _, _)) = *c.borrow() {
                        t0.elapsed().as_millis() >= HL_SLIDE_MS as u128
                    } else {
                        true
                    }
                });
                if expired {
                    HL_ANIM.with(|c| *c.borrow_mut() = None);
                    let _ = KillTimer(Some(hwnd), HL_TIMER);
                }
                if IsWindowVisible(hwnd).as_bool() {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                } else {
                    HL_ANIM.with(|c| *c.borrow_mut() = None);
                    let _ = KillTimer(Some(hwnd), HL_TIMER);
                }
                return LRESULT(0);
            }
            // 【v295】流光/星点动画节拍：只重绘、不碰状态。窗口不可见就自停，
            // 避免隐藏后还在 30fps 空转烧 CPU。
            if wparam.0 == ANIM_TIMER {
                if IsWindowVisible(hwnd).as_bool() {
                    static TICKS: AtomicBool = AtomicBool::new(false);
                    if !TICKS.swap(true, Ordering::Relaxed) {
                        crate::tsf::dlog("anim tick first");
                    }
                    let _ = InvalidateRect(Some(hwnd), None, false);
                } else {
                    let _ = KillTimer(Some(hwnd), ANIM_TIMER);
                }
                return LRESULT(0);
            }
            // 【v246】无操作到达：非展开态一律收窗（展开态是用户在挑字，到点作废）。
            // 定时器每次显示都会重设，所以"到点"等价于"停了 N 毫秒没有任何操作"。
            if wparam.0 == HIDE_TIMER {
                let _ = KillTimer(Some(hwnd), HIDE_TIMER);
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Arc<Mutex<CandidateState>>;
                if !ptr.is_null() {
                    let s = (*ptr).lock().unwrap_or_else(|e| e.into_inner()).clone();
                    // 【v251】组词中同样到点作废：拼音还没上屏，收窗只会让用户瞎选。
                    // 但有个兜底：若前台窗口已经不是本进程（用户切走了），
                    // 窗口绝不能赖在屏幕上 —— 那和"不收窗"是两回事。
                    let fg_other = {
                        let fg = GetForegroundWindow();
                        if fg.is_invalid() {
                            true
                        } else {
                            let mut pid = 0u32;
                            let _ = GetWindowThreadProcessId(fg, Some(&mut pid));
                            pid != 0 && pid != std::process::id()
                        }
                    };
                    if (!s.expanded && !s.composing) || (s.composing && fg_other) {
                        HIDE_GRACE_UNTIL.store(0, Ordering::SeqCst);
                        let _ = ShowWindow(hwnd, SW_HIDE);
                        {
                            let mut g = (*ptr).lock().unwrap_or_else(|e| e.into_inner());
                            g.visible = false;
                        }
                        crate::tsf::dlog("cand hide (idle timeout)");
                    } else {
                        // 组词态/展开态：计时到点一律作废，等下一次操作再重新计时
                        crate::tsf::dlog("cand hide (idle timeout) skipped: composing/expanded");
                    }
                }
                return LRESULT(0);
            }
            // 只收"无候选的纯提示气泡"。其余情况（正在组词/有候选）不动窗口。
            if wparam.0 == TOAST_TIMER {
                let _ = KillTimer(Some(hwnd), TOAST_TIMER);
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Arc<Mutex<CandidateState>>;
                if !ptr.is_null() {
                    let mut s = (*ptr).lock().unwrap_or_else(|e| e.into_inner());
                    if s.candidates.is_empty() && !s.hint.is_empty() {
                        s.visible = false;
                        drop(s);
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // 【v308】记录是谁销毁的窗口：Drop→WM_CLOSE 走的是预期路径；
            // closing=false 说明窗口被外部（宿主/系统）直接 DestroyWindow，
            // 这正是"候选窗突然没了、只能按 - 叫回来"的来源。
            dlog_exit(&format!(
                "WM_DESTROY hwnd=0x{:x} closing_by_drop={}",
                hwnd.0 as isize,
                CLOSING_BY_DROP.load(Ordering::SeqCst)
            ));
            CLOSING_BY_DROP.store(false, Ordering::SeqCst);
            let _ = KillTimer(Some(hwnd), TOAST_TIMER);
            let _ = KillTimer(Some(hwnd), HIDE_TIMER);
            let _ = KillTimer(Some(hwnd), FADE_TIMER);
            let _ = KillTimer(Some(hwnd), HL_TIMER);
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Arc<Mutex<CandidateState>>;
            if !ptr.is_null() {
                drop(Box::from_raw(ptr));
            }
            let _ = PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// 颜色换算、行高、文本测宽、工作区钳制等公共绘制原语已抽到 `crate::theme`
// （候选窗 / 提示气泡 / 语言栏菜单三处共用，保证与设置里的主题项联动一致）。

/// 布局几何：measure / paint 共用，避免尺寸与绘制不一致导致叠行
#[derive(Clone)]
struct Layout {
    cols: usize,
    rows: usize,
    line_h: i32,
    pad_x: i32,
    pad_y: i32,
    cell_w: i32,
    /// 展开态每列左边界（序号对齐用）
    col_x: Vec<i32>,
    width: i32,
    height: i32,
}

fn make_layout(hdc: HDC, s: &CandidateState) -> Layout {
    unsafe {
    let line_h = theme::line_h(hdc, s.font_size.max(13));
    let cols = s.page_size.clamp(3, 9).max(1) as usize;
    let pad_x = 12i32;
    let pad_y = 7i32;
    let n = s.candidates.len();
    if s.expanded {
        // 列宽 = 该列最宽标签；各行列起点相同 → 序号左对齐
        let rows = ((n + cols - 1) / cols).clamp(1, 5);
        let mut col_w = vec![0i32; cols];
        for (i, c) in s.candidates.iter().take(cols * 5).enumerate() {
            let col = i % cols;
            let label = item_label(s, i, col, c);
            let w = theme::text_width(hdc, &label);
            if w > col_w[col] {
                col_w[col] = w;
            }
        }
        for w in col_w.iter_mut() {
            *w = (*w).max(24);
        }
        let mut col_x = Vec::with_capacity(cols);
        let mut x = 0i32;
        for (ci, w) in col_w.iter().enumerate() {
            if ci > 0 {
                x += 12;
            }
            col_x.push(x);
            x += *w;
        }
        Layout {
            cols,
            rows,
            line_h,
            pad_x,
            pad_y,
            cell_w: 0,
            col_x,
            width: pad_x * 2 + x.max(80),
            height: pad_y * 2 + line_h * rows as i32,
        }
    } else {
        let mut content_w = 0i32;
        // 提示文字（方案名/气泡）占一段行宽，否则候选会压到它上面
        if !s.hint.is_empty() {
            content_w += theme::text_width(hdc, &s.hint) + 12;
        }
        for (i, c) in s.candidates.iter().enumerate() {
            let label = item_label(s, i, i, c);
            if i > 0 {
                content_w += 12;
            }
            content_w += theme::text_width(hdc, &label);
        }
        Layout {
            cols: n.max(1),
            rows: 1,
            line_h,
            pad_x,
            pad_y,
            cell_w: 0,
            col_x: Vec::new(),
            width: pad_x * 2 + content_w.max(80),
            height: pad_y * 2 + line_h,
        }
    }
    }
}

fn measure_size(s: &CandidateState) -> (i32, i32) {
    unsafe {
        let hdc = CreateCompatibleDC(None);
        if hdc.0.is_null() {
            return (240, 80);
        }
        let t = tokens(s);
        let font = t.make_font(400);
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        let L = make_layout(hdc, s);
        let _ = SelectObject(hdc, old);
        let _ = DeleteObject(HGDIOBJ(font.0));
        let _ = DeleteDC(hdc);
        (L.width.max(120), L.height.max(32))
    }
}

/// 【v385】候选右键命中测试：客户端坐标 (cx, cy) 落在哪个显示候选上。
/// 几何与 paint() 的同源（同一套 font/tokens/make_layout/item_label/theme::text_width），
/// 保证右键点到的就是看到的那一项。
unsafe fn hit_test_candidate(hwnd: HWND, s: &CandidateState, cx: i32, cy: i32) -> Option<usize> {
    if s.candidates.is_empty() {
        return None;
    }
    let hdc = CreateCompatibleDC(None);
    if hdc.0.is_null() {
        return None;
    }
    let t = tokens(s);
    let font = t.make_font(400);
    let old = SelectObject(hdc, HGDIOBJ(font.0));
    let L = make_layout(hdc, s);
    let mut result = None;
    if s.expanded {
        let rows = ((s.candidates.len() + L.cols - 1) / L.cols).clamp(1, 5);
        let row = (cy - L.pad_y) / L.line_h.max(1);
        if row >= 0 && (row as usize) < rows {
            let r = row as usize;
            for col in 0..L.cols {
                let i = r * L.cols + col;
                if i >= s.candidates.len() {
                    break;
                }
                let x0 = L.pad_x + L.col_x.get(col).copied().unwrap_or(0);
                let label = item_label(s, i, col, &s.candidates[i]);
                let tw = theme::text_width(hdc, &label);
                if cx >= x0 - 4 && cx <= x0 + tw + 10 {
                    result = Some(i);
                    break;
                }
            }
        }
    } else {
        let mut x = L.pad_x;
        if !s.hint.is_empty() {
            x += theme::text_width(hdc, &s.hint) + 12;
        }
        for (i, c) in s.candidates.iter().enumerate() {
            let label = item_label(s, i, i, c);
            let tw = theme::text_width(hdc, &label);
            if cx >= x - 4 && cx <= x + tw + 6 {
                result = Some(i);
                break;
            }
            x += tw + 12;
        }
    }
    let _ = SelectObject(hdc, old);
    let _ = DeleteObject(HGDIOBJ(font.0));
    let _ = DeleteDC(hdc);
    let _ = hwnd;
    result
}

/// 从候选窗状态取统一视觉令牌（与语言栏菜单、提示气泡同源）
fn tokens(s: &CandidateState) -> crate::theme::Tokens {
    crate::theme::Tokens {
        bg: s.bg,
        fg: s.fg,
        hl_bg: s.hl_bg,
        hl_fg: s.hl_fg,
        comment: s.comment_fg,
        label: s.label_fg,
        border: s.border,
        font_px: s.font_size,
        font_face: s.font_face.clone(),
        bg_style: s.bg_style,
    }
}

/// 显示标签：每行 1..=9；译文项「N.译:xxx」
fn item_label(s: &CandidateState, i: usize, col: usize, word: &str) -> String {
    let n = (col % 9) + 1;
    if s.comments.get(i).map(|c| c == "译").unwrap_or(false) {
        format!("{n}.译:{word}")
    } else {
        format!("{n}.{word}")
    }
}

/// 线性插值矩形（输入 t 已做缓动）
fn lerp_rect(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32), t: f32) -> (i32, i32, i32, i32) {
    let l = |x: i32, y: i32| (x as f32 + (y - x) as f32 * t).round() as i32;
    (l(a.0, b.0), l(a.1, b.1), l(a.2, b.2), l(a.3, b.3))
}

/// 稳位定位纯逻辑（可单测）：同一段连续输入锚点不动，选词消耗拼音造成的 s.x 左移被忽略。
fn compute_stable_pos(
    pm: &mut PlaceMem,
    sx: i32,
    sy: i32,
    w: i32,
    h: i32,
    wa: RECT,
    fresh: bool,
) -> (i32, i32) {
    if fresh || !pm.placed_valid {
        pm.base_x = sx;
        pm.base_y = sy;
        pm.above = false;
        let mut px = sx;
        if px + w > wa.right - 4 {
            px = (wa.right - 4 - w).max(wa.left + 4);
        }
        if px < wa.left + 4 {
            px = wa.left + 4;
        }
        let py = if sy + h > wa.bottom - 4 {
            pm.above = true;
            pm.bottom_line = (sy - 8).max(wa.top + 4 + h);
            (pm.bottom_line - h).max(wa.top + 4)
        } else {
            let y = sy;
            pm.bottom_line = y + h;
            y
        }
        .max(wa.top + 4);
        pm.placed_x = px;
        pm.placed_y = py;
        pm.placed_w = w;
        pm.placed_h = h;
        pm.placed_valid = true;
        return (px, py);
    }
    // 只有跨行（纵向偏移 >24px）或大幅横跳（>420px，如点了别处）才重设锚点
    if (sy - pm.base_y).abs() > 24 || (sx - pm.base_x).abs() > 420 {
        return compute_stable_pos(pm, sx, sy, w, h, wa, true);
    }
    let mut px = pm.placed_x;
    if px + w > wa.right - 4 {
        px = (wa.right - 4 - w).max(wa.left + 4);
    }
    if px < wa.left + 4 {
        px = wa.left + 4;
    }
    let py = if pm.above {
        (pm.bottom_line - h).max(wa.top + 4)
    } else if pm.placed_y + h > wa.bottom - 4 {
        pm.above = true;
        pm.bottom_line = (pm.base_y - 8).max(wa.top + 4 + h);
        (pm.bottom_line - h).max(wa.top + 4)
    } else {
        pm.placed_y
    };
    pm.placed_x = px;
    pm.placed_y = py;
    pm.placed_w = w;
    pm.placed_h = h;
    (px, py)
}

/// 与 paint() 完全一致的高亮胶囊矩形（客户端坐标）
unsafe fn pill_rect_for(hdc: HDC, s: &CandidateState, L: &Layout, idx: usize, rect: &RECT) -> Option<(i32, i32, i32, i32)> {
    unsafe {
    if idx >= s.candidates.len() {
        return None;
    }
    if s.expanded {
        let col = idx % L.cols.max(1);
        let row = idx / L.cols.max(1);
        if row >= 5 {
            return None;
        }
        let x = rect.left + L.pad_x + L.col_x.get(col).copied().unwrap_or(0);
        let row_y = rect.top + L.pad_y + row as i32 * L.line_h;
        let label = item_label(s, idx, col, &s.candidates[idx]);
        let tw = theme::text_width(hdc, &label);
        Some((x - 4, row_y + 2, x + tw + 10, row_y + L.line_h - 2))
    } else {
        let mut x = rect.left + L.pad_x;
        if !s.hint.is_empty() {
            x += theme::text_width(hdc, &s.hint) + 12;
        }
        let row_y = rect.top + L.pad_y;
        for (i, c) in s.candidates.iter().enumerate() {
            let label = item_label(s, i, i, c);
            let tw = theme::text_width(hdc, &label);
            if i == idx {
                return Some((x - 5, row_y + 1, x + tw + 8, row_y + L.line_h - 1));
            }
            x += tw + 12;
        }
        None
    }
    }
}

fn measure_pill_rect(s: &CandidateState) -> Option<(i32, i32, i32, i32)> {
    unsafe {
        let hdc = CreateCompatibleDC(None);
        if hdc.0.is_null() {
            return None;
        }
        let t = tokens(s);
        let font = t.make_font(400);
        let old = SelectObject(hdc, HGDIOBJ(font.0));
        let L = make_layout(hdc, s);
        let rect = RECT { left: 0, top: 0, right: L.width, bottom: L.height };
        let r = pill_rect_for(hdc, s, &L, s.highlight, &rect);
        let _ = SelectObject(hdc, old);
        let _ = DeleteObject(HGDIOBJ(font.0));
        let _ = DeleteDC(hdc);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_window_anchor_stays_put_when_picking_words() {
        let wa = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let mut pm = PlaceMem::default();
        // 首键在 (500, 300) 起候选
        let p0 = compute_stable_pos(&mut pm, 500, 300, 360, 42, wa, true);
        assert_eq!(p0, (500, 300));
        // 连打全拼，ext.right 从 500 长到 650 → 窗口不跟着漂
        let p1 = compute_stable_pos(&mut pm, 650, 300, 380, 42, wa, false);
        assert_eq!(p1, p0);
        // 选中词后剩余拼音变短，ext.right 缩回 530 → 窗口不左跳
        let p2 = compute_stable_pos(&mut pm, 530, 300, 310, 42, wa, false);
        assert_eq!(p2, p0);
        // 翻页/候选词长变化导致宽度变化 → 左上角仍不动
        let p3 = compute_stable_pos(&mut pm, 540, 300, 290, 46, wa, false);
        assert_eq!(p3, p0);
        // 跨行输入（y 跳到 330）→ 跟随新行
        let p4 = compute_stable_pos(&mut pm, 90, 330, 300, 42, wa, false);
        assert_eq!(p4, (90, 330));
    }

    #[test]
    fn candidate_window_near_bottom_flips_once_and_stays_above() {
        let wa = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let mut pm = PlaceMem::default();
        let p0 = compute_stable_pos(&mut pm, 600, 1040, 360, 42, wa, true);
        assert!(pm.above, "贴近底边应放在光标上方");
        assert!(p0.1 + 42 <= 1040, "窗口底边应在光标上方之上");
        // 展开变高（h=260）底边仍固定，不上下翻
        let p1 = compute_stable_pos(&mut pm, 640, 1040, 500, 260, wa, false);
        assert_eq!(p1.1 + 260, p0.1 + 42, "上方放置时底边线固定");
    }
}

unsafe fn paint(hdc: HDC, s: &CandidateState, rect: &RECT) {
    let t = tokens(s);
    // 背景与描边由统一令牌绘制（四种背景样式全部从主题色推导，见 theme::paint_surface）
    theme::paint_surface(hdc, rect, &t);

    let font = t.make_font(400);
    let old = SelectObject(hdc, HGDIOBJ(font.0));
    let _ = SetBkMode(hdc, TRANSPARENT);
    let L = make_layout(hdc, s);
    let mut tm = TEXTMETRICW::default();
    let text_h = if GetTextMetricsW(hdc, &mut tm).as_bool() {
        tm.tmHeight
    } else {
        s.font_size.max(13)
    };

    if s.expanded {
        let max_n = L.cols * 5;
        for row in 0..5 {
            let row_y = rect.top + L.pad_y + row as i32 * L.line_h;
            for col in 0..L.cols {
                let i = row * L.cols + col;
                if i >= max_n || i >= s.candidates.len() {
                    break;
                }
                let c = &s.candidates[i];
            let x = rect.left + L.pad_x + L.col_x.get(col).copied().unwrap_or(0);
            let y = row_y + ((L.line_h - text_h) / 2).max(0);
            let label = item_label(s, i, col, c);

            if i == s.highlight {
                // 列起点由布局给出，仅高亮底板需要此项的实际宽度。
                let tw = theme::text_width(hdc, &label);
                theme::pill(hdc, x - 4, row_y + 2, x + tw + 10, row_y + L.line_h - 2, 8, s.hl_bg);
            }
            let _ = SetTextColor(hdc, COLORREF(if i == s.highlight { s.hl_fg } else { s.fg }));
            let wide: Vec<u16> = label.encode_utf16().collect();
            let _ = TextOutW(hdc, x, y, &wide);
            }
        }
    } else {
        let mut x = rect.left + L.pad_x;
        let row_y = rect.top + L.pad_y;
        let y = row_y + ((L.line_h - text_h) / 2).max(0);
        if !s.hint.is_empty() {
            let hw = theme::text_width(hdc, &s.hint);
            let wide: Vec<u16> = s.hint.encode_utf16().collect();
            if s.candidates.is_empty() {
                // 纯提示气泡（切方案反馈）：主题高亮色胶囊 + 自适应文字色，
                // 与菜单选中行同一观感；有候选时提示只是行首标签，不画胶囊。
                theme::pill(hdc, x - 6, row_y + 1, x + hw + 8, row_y + L.line_h - 1, 12, s.hl_bg);
                let _ = SetTextColor(hdc, COLORREF(s.hl_fg));
            } else {
                // 提示（双拼标记）用注释色，和候选词区分开
                let _ = SetTextColor(hdc, COLORREF(s.comment_fg));
            }
            let _ = TextOutW(hdc, x, y, &wide);
            x += hw + 12;
        }
        // 高亮滑动动画帧：胶囊移到插值位置，文字用「普通色底稿 + 胶囊裁剪内重画高亮色」两色裁切，
        // 视觉上文字随胶囊经过自然变色，不需要逐帧混色；动画结束后落回精确终态。
        let slide: Option<((i32, i32, i32, i32), usize)> = HL_ANIM.with(|c| {
            let mut b = c.borrow_mut();
            if let Some((t0, f, to, thl)) = *b {
                if thl == s.highlight && thl < s.candidates.len() {
                    let p = t0.elapsed().as_millis() as f32 / HL_SLIDE_MS as f32;
                    if p >= 1.0 {
                        *b = None;
                        None
                    } else {
                        Some((lerp_rect(f, to, ease_out_cubic(p)), thl))
                    }
                } else {
                    *b = None;
                    None
                }
            } else {
                None
            }
        });
        if let Some((r, _)) = slide {
            theme::pill(hdc, r.0, r.1, r.2, r.3, 10, s.hl_bg);
        }
        for (i, c) in s.candidates.iter().enumerate() {
            let label = item_label(s, i, i, c);
            let tw = theme::text_width(hdc, &label);
            if slide.is_none() && i == s.highlight {
                theme::pill(hdc, x - 5, row_y + 1, x + tw + 8, row_y + L.line_h - 1, 10, s.hl_bg);
            }
            if let Some((r, thl)) = slide {
                // 全部先画普通文字色，目标项再叠一层裁剪在滑动胶囊里的高亮色
                let _ = SetTextColor(hdc, COLORREF(s.fg));
                let wide: Vec<u16> = label.encode_utf16().collect();
                let _ = TextOutW(hdc, x, y, &wide);
                if i == thl {
                    let saved = SaveDC(hdc);
                    let _ = IntersectClipRect(hdc, r.0, r.1, r.2, r.3);
                    let _ = SetTextColor(hdc, COLORREF(s.hl_fg));
                    let _ = TextOutW(hdc, x, y, &wide);
                    if saved != 0 {
                        let _ = RestoreDC(hdc, saved);
                    }
                }
            } else {
                let _ = SetTextColor(hdc, COLORREF(if i == s.highlight { s.hl_fg } else { s.fg }));
                let wide: Vec<u16> = label.encode_utf16().collect();
                let _ = TextOutW(hdc, x, y, &wide);
            }
            x += tw + 12;
        }
    }

    let _ = SelectObject(hdc, old);
    let _ = DeleteObject(HGDIOBJ(font.0));
}
