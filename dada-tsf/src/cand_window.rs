//! 候选窗：独立线程 + 置顶无边框窗口 + GDI 绘制（第一阶段）
//!
//! TSF DLL 注入 app 进程，候选窗由专用线程创建并跑消息循环。
//! 主线程通过自定义消息更新内容与位置（跟随输入光标）。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::theme;

/// 窗口状态（主线程 ↔ 窗口线程共享）
#[derive(Clone, Default)]
pub struct CandidateState {
    pub visible: bool,
    pub x: i32,
    pub y: i32,
    /// 横排/竖排
    pub horizontal: bool,
    /// 候选词
    pub candidates: Vec<String>,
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
}

/// 方案提示气泡的自动收起定时器 id（本窗口只用这一个 timer）
const TOAST_TIMER: usize = 0x5ADA;
/// 提示气泡停留时长（ms）
const TOAST_MS: u32 = 1200;

const WM_UPDATE: u32 = WM_APP + 1;

/// 鼠标滚轮翻页请求：+1 下一页 / -1 上一页 / 0 无。TSF 每次 UI 更新时消费。
pub static WHEEL_PAGE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// 窗口线程早期退出原因写日志（不依赖 tsf.rs 的 dlog，避免模块耦合）
fn dlog_exit(msg: &str) {
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(r"D:\Program Files\DadaIME\data\dada_tsf.log")
        .and_then(|mut f| {
            use std::io::Write;
            let _ = writeln!(f, "[cand thread] {}", msg);
            Ok(())
        });
}

pub struct CandidateWindow {
    /// 窗口句柄由窗口线程异步创建后写入（原子共享）。
    /// 【v45】new() 不再阻塞等 hwnd——v44 的 rx.recv_timeout(2s) 跑在 TSF 按键线程上，
    /// 窗口线程一死，每次自愈重建都让宿主卡 2 秒（"打久了卡死"的直接原因）。
    hwnd: Arc<std::sync::atomic::AtomicIsize>,
    /// 创建时间戳（ms）：hwnd 迟迟不发布（线程在建窗前死亡）时据此判死，
    /// 防"创建即死但 is_alive 恒 true 永不重建"的永久沉默死角。
    created_ms: u64,
    pub state: Arc<Mutex<CandidateState>>,
    _thread: std::thread::JoinHandle<()>,
    _stop: Arc<AtomicBool>,
}

impl CandidateWindow {
    pub fn new() -> Self {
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
            let _ = std::fs::OpenOptions::new().create(true).append(true).open(r"D:\Program Files\DadaIME\data\dada_tsf.log")
                .and_then(|mut f| { use std::io::Write; f.write_all(b"[cand thread exit]\n") });
        });
        Self {
            hwnd,
            created_ms: theme::now_ms(),
            state,
            _thread: thread,
            _stop: stop,
        }
    }

    fn hwnd_val(&self) -> HWND {
        HWND(self.hwnd.load(Ordering::SeqCst) as *mut core::ffi::c_void)
    }

    /// 更新内容并定位显示（不激活）
    pub fn update(&self, st: CandidateState) {
        let moved = {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let m = s.x != st.x || s.y != st.y;
            *s = st;
            m
        };
        let h = self.hwnd_val();
        if h.is_invalid() {
            return; // 窗口尚未创建（线程刚 spawn），下一键再投
        }
        unsafe {
            let _ = PostMessageW(Some(h), WM_UPDATE, WPARAM(moved as usize), LPARAM(0));
        }
    }

    /// 窗口是否仍存活。hwnd 尚未发布（0）时给 3 秒创建宽限（线程刚 spawn 属正常），
    /// 超过仍未发布 = 线程建窗前死亡 → 判死触发重建（防永久沉默死角）。
    pub fn is_alive(&self) -> bool {
        let h = self.hwnd_val();
        if h.is_invalid() {
            return theme::now_ms().saturating_sub(self.created_ms) < 3000;
        }
        unsafe { IsWindow(Some(h)).as_bool() }
    }

    /// 仅重绘（不改 visible）：方向键移高亮用
    pub fn refresh_paint(&self) {
        let h = self.hwnd_val();
        if h.is_invalid() {
            return;
        }
        unsafe {
            let _ = PostMessageW(Some(h), WM_UPDATE, WPARAM(0), LPARAM(0));
        }
    }

    pub fn hide(&self) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.visible = false;
        drop(s);
        let h = self.hwnd_val();
        if !h.is_invalid() {
            unsafe {
                let _ = ShowWindow(h, SW_HIDE);
            }
        }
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
        self._stop.store(true, Ordering::SeqCst);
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
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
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
    unsafe {
        let s0 = state_for_check.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if s0.visible {
            let _ = SendMessageW(hwnd, WM_UPDATE, Some(WPARAM(1)), Some(LPARAM(0)));
        }
    }

    // Win11：系统级窗口圆角（Win10 无此 API，失败静默忽略）
    theme::apply_round_corners(hwnd);

    // 消息循环（直到 stop）
    let mut msg = MSG::default();
    while !stop.load(Ordering::SeqCst) {
        let r = GetMessageW(&mut msg, None, 0, 0);
        if r.0 == 0 {
            dlog_exit("msg loop got WM_QUIT (r=0)");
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
        WM_UPDATE => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Arc<Mutex<CandidateState>>;
            if !ptr.is_null() {
                let state = &*ptr;
                // 拷贝状态后立即释放锁——下面 SetWindowPos/UpdateWindow 会触发
                // WM_PAINT，paint 也要 lock；嵌套持锁会自死锁（历史卡死根因）。
                // unwrap_or_else：锁中毒时 panic 会穿过 extern "system" → c000041d 闪退
                let s = state.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let moved = wparam.0 != 0;
                // 纯提示气泡（无候选）到点自己收；一旦有真实候选就取消定时器，
                // 绝不让气泡的收起逻辑去藏正在组词的候选窗。
                if s.visible && s.candidates.is_empty() && !s.hint.is_empty() {
                    let _ = SetTimer(Some(hwnd), TOAST_TIMER, TOAST_MS, None);
                } else {
                    let _ = KillTimer(Some(hwnd), TOAST_TIMER);
                }
                if !s.visible {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                } else {
                    let (w, h) = measure_size(&s);
                    // 屏幕边界钳制：光标靠近右缘/下缘时候选窗整体收回屏内，
                    // 否则连打长句 caret 到 (2400+,380) 时窗口跑到屏外"消失"
                    let (x, y) = theme::clamp_to_workarea(s.x, s.y, w, h, 4);
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_TOPMOST),
                        x,
                        y,
                        w,
                        h,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                    if moved {
                        let _ = InvalidateRect(Some(hwnd), None, true);
                    }
                }
                let _ = InvalidateRect(Some(hwnd), None, true);
                let _ = UpdateWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Arc<Mutex<CandidateState>>;
            if !ptr.is_null() {
                let state = &*ptr;
                let s = state.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let rect = RECT {
                    left: ps.rcPaint.left,
                    top: ps.rcPaint.top,
                    right: ps.rcPaint.right,
                    bottom: ps.rcPaint.bottom,
                };
                paint(hdc, &s, &rect);
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER => {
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
            let _ = KillTimer(Some(hwnd), TOAST_TIMER);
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
    let pad_x = 10i32;
    let pad_y = 6i32;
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
            let tw = theme::text_width(hdc, &label);

            if i == s.highlight {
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
        for (i, c) in s.candidates.iter().enumerate() {
            let label = item_label(s, i, i, c);
            let tw = theme::text_width(hdc, &label);
            if i == s.highlight {
                theme::pill(hdc, x - 5, row_y + 1, x + tw + 8, row_y + L.line_h - 1, 10, s.hl_bg);
            }
            let _ = SetTextColor(hdc, COLORREF(if i == s.highlight { s.hl_fg } else { s.fg }));
            let wide: Vec<u16> = label.encode_utf16().collect();
            let _ = TextOutW(hdc, x, y, &wide);
            x += tw + 12;
        }
    }

    let _ = SelectObject(hdc, old);
    let _ = DeleteObject(HGDIOBJ(font.0));
}
