//! 候选窗：独立线程 + 置顶无边框窗口 + GDI 绘制（第一阶段）
//!
//! TSF DLL 注入 app 进程，候选窗由专用线程创建并跑消息循环。
//! 主线程通过自定义消息更新内容与位置（跟随输入光标）。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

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
    pub font_size: i32,
}

const WM_UPDATE: u32 = WM_APP + 1;

pub struct CandidateWindow {
    pub hwnd: HWND,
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
        let (tx, rx) = std::sync::mpsc::channel::<isize>();
        let thread = std::thread::spawn(move || {
            let _ = unsafe { window_thread(state_t, stop_t, done_t, tx) };
            // 线程退出痕迹（卡死排查：若 Drop 前无此日志=窗口线程卡死）
            let _ = std::fs::OpenOptions::new().create(true).append(true).open(r"D:\Program Files\DadaIME\data\dada_tsf.log")
                .and_then(|mut f| { use std::io::Write; f.write_all(b"[cand thread exit]\n") });
        });
        let hwnd = match rx.recv_timeout(std::time::Duration::from_secs(2)) { Ok(p) => HWND(p as *mut core::ffi::c_void), Err(_) => HWND::default() };
        Self {
            hwnd,
            state,
            _thread: thread,
            _stop: stop,
        }
    }

    /// 更新内容并定位显示（不激活）
    pub fn update(&self, st: CandidateState) {
        let moved = {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let m = s.x != st.x || s.y != st.y;
            *s = st;
            m
        };
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_UPDATE, WPARAM(moved as usize), LPARAM(0));
        }
    }

    pub fn hide(&self) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.visible = false;
        drop(s);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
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
        unsafe {
            // 跨线程安全：PostMessage 把消息排入目标线程队列并唤醒 GetMessageW
            if PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).is_err() {
                // 窗口/线程已不存在，兜底直接销毁（本线程才可能成功）
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

/// 窗口线程：注册类、创建窗口、消息循环
unsafe fn window_thread(
    state: Arc<Mutex<CandidateState>>,
    stop: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    tx: std::sync::mpsc::Sender<isize>,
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
    let atom = RegisterClassExW(&wc);
    if atom == 0 {
        let _ = tx.send(0);
        return;
    }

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
            let _ = tx.send(0);
            return;
        }
    };
    let _ = tx.send(hwnd.0 as isize);

    // 消息循环（直到 stop）
    let mut msg = MSG::default();
    while !stop.load(Ordering::SeqCst) {
        let r = GetMessageW(&mut msg, None, 0, 0);
        if r.0 == 0 || r.0 == -1 {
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
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
            LRESULT(1)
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
                if !s.visible {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                } else {
                    let (w, h) = measure_size(&s);
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_TOPMOST),
                        s.x,
                        s.y,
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
        WM_DESTROY => {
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

/// 计算候选窗尺寸（像素）
fn measure_size(s: &CandidateState) -> (i32, i32) {
    unsafe {
    let line_h = s.font_size.max(16) + 12;
    let hdc = unsafe { CreateCompatibleDC(None) };
    if hdc.0.is_null() {
        return (120, line_h * s.candidates.len().max(1) as i32);
    }
    let font_name: Vec<u16> = "Microsoft YaHei UI".encode_utf16().chain(std::iter::once(0)).collect();
    let font = unsafe {
        CreateFontW(
            -s.font_size.max(16),
            0,
            0,
            0,
            400i32,
            0u32,
            0u32,
            0u32,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (FF_DONTCARE.0 as u32) | (DEFAULT_PITCH.0 as u32),
            PCWSTR(font_name.as_ptr()),
        )
    };
    let old = unsafe { SelectObject(hdc, HGDIOBJ(font.0)) };
    let mut total_w = 16i32;
    if s.horizontal {
        for (i, c) in s.candidates.iter().enumerate() {
            let label = format!("{}.{}", (i % 10 + 1) % 10, c);
            total_w += text_width(hdc, &label) + 8;
            if i < s.comments.len() && !s.comments[i].is_empty() {
                total_w += text_width(hdc, &s.comments[i]) + 6;
            }
        }
    } else {
        let mut max_w = 0;
        for (i, c) in s.candidates.iter().enumerate() {
            let label = format!("{}.{}", (i % 10 + 1) % 10, c);
            let w = text_width(hdc, &label);
            if w > max_w {
                max_w = w;
            }
        }
        total_w = max_w + 24;
    }
    unsafe {
        let _ = SelectObject(hdc, old);
        let _ = DeleteObject(HGDIOBJ(font.0));
        let _ = DeleteDC(hdc);
    }
    if s.horizontal {
        (total_w.max(60), line_h)
    } else {
        (total_w.max(120), line_h * s.candidates.len().max(1) as i32 + 8)
    }
    }
}

unsafe fn text_width(hdc: HDC, s: &str) -> i32 {
    let wide: Vec<u16> = s.encode_utf16().collect();
    let mut sz = SIZE::default();
    let _ = GetTextExtentPoint32W(hdc, &wide, &mut sz);
    sz.cx
}
unsafe fn paint(hdc: HDC, s: &CandidateState, rect: &RECT) {
    let bg_brush = CreateSolidBrush(COLORREF(s.bg));
    let _ = FillRect(hdc, rect, bg_brush);
    let _ = DeleteObject(HGDIOBJ(bg_brush.0));

    let font_name: Vec<u16> = "Microsoft YaHei UI".encode_utf16().chain(std::iter::once(0)).collect();
    let font = CreateFontW(
        -s.font_size.max(16),
        0,
        0,
        0,
        400i32,
        0u32,
        0u32,
        0u32,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        CLEARTYPE_QUALITY,
        (FF_DONTCARE.0 as u32) | (DEFAULT_PITCH.0 as u32),
        PCWSTR(font_name.as_ptr()),
    );
    let old = SelectObject(hdc, HGDIOBJ(font.0));
    let _ = SetBkMode(hdc, TRANSPARENT);

    if s.horizontal {
        let mut x = 8i32;
        for (i, c) in s.candidates.iter().enumerate() {
            let label = format!("{}.{}", (i % 10 + 1) % 10, c);
            let w = text_width(hdc, &label);
            let y = 6i32;
            if i == s.highlight {
                let hl = CreateSolidBrush(COLORREF(s.hl_bg));
                let r = RECT {
                    left: x - 2,
                    top: 2,
                    right: x + w + 4,
                    bottom: 6 + s.font_size.max(16) + 8,
                    ..Default::default()
                };
                let _ = FillRect(hdc, &r, hl);
                let _ = DeleteObject(HGDIOBJ(hl.0));
            }
            let _ = SetTextColor(hdc, COLORREF(if i == s.highlight { s.hl_bg ^ 0xFFFFFF } else { s.fg }));
            let wide: Vec<u16> = label.encode_utf16().collect();
            let _ = TextOutW(hdc, x, y, &wide);
            x += w + 6;
            if i < s.comments.len() && !s.comments[i].is_empty() {
                let cw = text_width(hdc, &s.comments[i]);
                let _ = SetTextColor(hdc, COLORREF(s.fg ^ 0x808080));
                let cw2: Vec<u16> = s.comments[i].encode_utf16().collect();
                let _ = TextOutW(hdc, x, y, &cw2);
                x += cw + 8;
            }
        }
    } else {
        let line_h = s.font_size.max(16) + 12;
        for (i, c) in s.candidates.iter().enumerate() {
            let label = format!("{}.{}", (i % 10 + 1) % 10, c);
            let y = 4 + i as i32 * line_h;
            if i == s.highlight {
                let w = text_width(hdc, &label);
                let hl = CreateSolidBrush(COLORREF(s.hl_bg));
                let r = RECT {
                    left: 2,
                    top: y - 2,
                    right: w + 14,
                    bottom: y + s.font_size.max(16) + 8,
                    ..Default::default()
                };
                let _ = FillRect(hdc, &r, hl);
                let _ = DeleteObject(HGDIOBJ(hl.0));
            }
            let _ = SetTextColor(hdc, COLORREF(if i == s.highlight { s.hl_bg ^ 0xFFFFFF } else { s.fg }));
            let wide: Vec<u16> = label.encode_utf16().collect();
            let _ = TextOutW(hdc, 8, y, &wide);
        }
    }
    let _ = SelectObject(hdc, old);
    let _ = DeleteObject(HGDIOBJ(font.0));
}
