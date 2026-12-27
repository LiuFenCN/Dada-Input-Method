//! Windows 输入状态指示器（Win32 小圆点）
//!
//! 类似 IME_Indicator：在文本光标正上方紧挨着显示一个小色点，提示当前中 / 英状态：
//! - 中文：莫奈抹茶绿；英文：莫奈珊瑚红；
//! - 圆点很小且位于光标上方，不遮挡输入和候选，只要有文本光标就常驻显示并跟随光标位置；
//! - 无光标 / 前景是本进程 / 桌面时自动隐藏。
//!
//! 说明：Linux（Wayland）没有全局光标坐标 API，无法做同样的全局跟随提示；
//! 那边输入状态由 IBus 引擎 + 自研托盘图标 / 候选窗展示。

#[cfg(windows)]
pub fn spawn<F>(is_ascii: F)
where
    F: Fn() -> bool + Send + 'static,
{
    win::spawn(is_ascii);
}

#[cfg(not(windows))]
pub fn spawn<F>(_is_ascii: F)
where
    F: Fn() -> bool + Send + 'static,
{
}

#[cfg(windows)]
mod win {
    use std::sync::atomic::{AtomicBool, AtomicI8, AtomicI32, Ordering};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, ClientToScreen, CreatePen, CreateRoundRectRgn, CreateSolidBrush, DeleteObject,
        Ellipse, EndPaint, InvalidateRect, SelectObject, SetWindowRgn, HBRUSH, HGDIOBJ, PS_SOLID,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::HiDpi::GetDpiForSystem;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
        GetGUIThreadInfo, GetMessageW, GetSystemMetrics, GetWindowThreadProcessId,
        LoadCursorW, PostQuitMessage, RegisterClassExW, SetLayeredWindowAttributes, SetTimer,
        SetWindowPos, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, GUITHREADINFO,
        HWND_TOPMOST, IDC_ARROW, LWA_ALPHA, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE,
        SW_SHOWNOACTIVATE, WM_DESTROY, WM_PAINT, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };

    const CLASS_NAME: &str = "DadaInputIndicatorWnd";
    const TIMER_ID: usize = 1;

    static AS_ASCII: AtomicBool = AtomicBool::new(false);
    /// 2 = 尚未初始化，0 = 中文，1 = 英文
    static LAST_STATE: AtomicI8 = AtomicI8::new(2);
    static DRAWN_ASCII: AtomicBool = AtomicBool::new(false);
    static DRAWN_VALID: AtomicBool = AtomicBool::new(false);
    static VISIBLE: AtomicBool = AtomicBool::new(false);
    static LAST_X: AtomicI32 = AtomicI32::new(i32::MIN);
    static LAST_Y: AtomicI32 = AtomicI32::new(i32::MIN);

    type StateFn = Box<dyn Fn() -> bool + Send + 'static>;
    static STATE_CB: std::sync::Mutex<Option<StateFn>> = std::sync::Mutex::new(None);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn logical_size(scale: f32) -> (i32, i32) {
        let d = (9.0 * scale).round().max(7.0) as i32;
        (d, d)
    }

    fn scale_for() -> f32 {
        unsafe {
            let dpi = GetDpiForSystem();
            if dpi == 0 {
                1.0
            } else {
                dpi as f32 / 96.0
            }
        }
    }

    unsafe fn draw(hwnd: HWND) {
        let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut rc = RECT::default();
        let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
        let ascii = AS_ASCII.load(Ordering::Relaxed);
        // 莫奈色系小圆点：中文抹茶绿（#7FA98D）/ 英文珊瑚红（#D08F8B）；
        // COLORREF 为 0x00BBGGRR，描边用同色系略深一档。
        let (fill, border): (u32, u32) = if ascii {
            (0x008B8FD0, 0x006C6FAE) // 莫奈珊瑚红 RGB(208,143,139)，描边 RGB(174,111,108)
        } else {
            (0x008DA97F, 0x00708A5D) // 莫奈抹茶绿 RGB(127,169,141)，描边 RGB(93,138,112)
        };
        let brush: HBRUSH = CreateSolidBrush(COLORREF(fill));
        let pen = CreatePen(PS_SOLID, 1, COLORREF(border));
        let old_brush = SelectObject(hdc, HGDIOBJ(brush.0));
        let old_pen = SelectObject(hdc, HGDIOBJ(pen.0));
        let _ = Ellipse(hdc, 1, 1, rc.right - 1, rc.bottom - 1);
        let _ = SelectObject(hdc, old_brush);
        let _ = SelectObject(hdc, old_pen);
        let _ = DeleteObject(HGDIOBJ(brush.0));
        let _ = DeleteObject(HGDIOBJ(pen.0));
        let _ = EndPaint(hwnd, &ps);
    }

    fn hide_window(hwnd: HWND) {
        if VISIBLE.swap(false, Ordering::Relaxed) {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        DRAWN_VALID.store(false, Ordering::Relaxed);
        LAST_X.store(i32::MIN, Ordering::Relaxed);
        LAST_Y.store(i32::MIN, Ordering::Relaxed);
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match msg {
            WM_PAINT => {
                draw(hwnd);
                LRESULT(0)
            }
            WM_TIMER => {
                let cur_bool = {
                    let g = STATE_CB.lock().unwrap_or_else(|e| e.into_inner());
                    g.as_ref().map(|f| f()).unwrap_or(false)
                };
                let cur_state: i8 = if cur_bool { 1 } else { 0 };
                let prev_state = LAST_STATE.swap(cur_state, Ordering::Relaxed);

                let fg = GetForegroundWindow();
                if fg.0.is_null() {
                    hide_window(hwnd);
                    return LRESULT(0);
                }
                let mut pid = 0u32;
                GetWindowThreadProcessId(fg, Some(&mut pid));
                if pid == GetCurrentProcessId() {
                    hide_window(hwnd);
                    return LRESULT(0);
                }
                let tid = GetWindowThreadProcessId(fg, None);
                let mut gti = GUITHREADINFO {
                    cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                    ..Default::default()
                };
                let ok = GetGUIThreadInfo(tid, &mut gti).is_ok();
                if !ok || gti.hwndCaret.0.is_null() {
                    // 当前没有文本光标：隐藏
                    hide_window(hwnd);
                    return LRESULT(0);
                }

                // 光标上下端点的屏幕坐标：圆点放在光标正上方、与光标顶端留 2dp 间隙
                let mut pt_top = POINT {
                    x: gti.rcCaret.right,
                    y: gti.rcCaret.top,
                };
                if !ClientToScreen(gti.hwndCaret, &mut pt_top).as_bool() {
                    hide_window(hwnd);
                    return LRESULT(0);
                }
                let mut pt_bottom = POINT {
                    x: gti.rcCaret.right,
                    y: gti.rcCaret.bottom,
                };
                if !ClientToScreen(gti.hwndCaret, &mut pt_bottom).as_bool() {
                    hide_window(hwnd);
                    return LRESULT(0);
                }

                let scale = scale_for();
                let (bw, bh) = logical_size(scale);
                let sw = GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN);
                let sh = GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN);
                let mut x = pt_top.x - bw / 2;
                let gap = (2.0 * scale).round() as i32;
                let mut y = pt_top.y - bh - gap;
                if y < 4 {
                    // 光标已贴近屏幕顶端：改放到光标正下方紧挨着
                    y = pt_bottom.y + gap;
                }
                if x + bw > sw - 4 {
                    x = sw - bw - 4;
                }
                if y + bh > sh - 4 {
                    y = sh - bh - 4;
                }
                if x < 4 {
                    x = 4;
                }
                if y < 4 {
                    y = 4;
                }

                // 小圆点很小、不会挡住输入和候选：只要有文本光标就常驻显示，跟随光标位置。
                let was_visible = VISIBLE.load(Ordering::Relaxed);
                let moved = LAST_X.swap(x, Ordering::Relaxed) != x
                    || LAST_Y.swap(y, Ordering::Relaxed) != y;
                if !was_visible {
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        x,
                        y,
                        bw,
                        bh,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    VISIBLE.store(true, Ordering::Relaxed);
                } else if moved {
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        x,
                        y,
                        bw,
                        bh,
                        SWP_NOACTIVATE,
                    );
                }

                let color_changed = prev_state != cur_state || !DRAWN_VALID.load(Ordering::Relaxed);
                if color_changed || DRAWN_ASCII.load(Ordering::Relaxed) != cur_bool {
                    AS_ASCII.store(cur_bool, Ordering::Relaxed);
                    DRAWN_ASCII.store(cur_bool, Ordering::Relaxed);
                    DRAWN_VALID.store(true, Ordering::Relaxed);
                    let _ = InvalidateRect(hwnd, None, true);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
        }
    }

    pub fn spawn<F>(is_ascii: F)
    where
        F: Fn() -> bool + Send + 'static,
    {
        std::thread::Builder::new()
            .name("dada-indicator".into())
            .spawn(move || unsafe {
                *STATE_CB.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(is_ascii));
                let hinst = match GetModuleHandleW(None) {
                    Ok(h) => HINSTANCE(h.0),
                    Err(_) => return,
                };
                let cls = wide(CLASS_NAME);
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(wndproc),
                    hInstance: hinst,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    lpszClassName: PCWSTR(cls.as_ptr()),
                    ..Default::default()
                };
                let _ = RegisterClassExW(&wc);
                let title = wide("DadaIndicator");
                let scale = scale_for();
                let (bw, bh) = logical_size(scale);
                let hwnd = match CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
                    PCWSTR(cls.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    WS_POPUP,
                    0,
                    0,
                    bw,
                    bh,
                    None,
                    None,
                    hinst,
                    None,
                ) {
                    Ok(h) => h,
                    Err(_) => return,
                };
                // 圆形裁剪 + 92% 不透明度
                let region = CreateRoundRectRgn(0, 0, bw + 1, bh + 1, bw, bh);
                let _ = SetWindowRgn(hwnd, region, true);
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 235, LWA_ALPHA);
                let _ = ShowWindow(hwnd, SW_HIDE);
                let _ = SetTimer(hwnd, TIMER_ID, 100, None);
                let mut msg = windows::Win32::UI::WindowsAndMessaging::MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let _ = DestroyWindow(hwnd);
            })
            .ok();
    }
}