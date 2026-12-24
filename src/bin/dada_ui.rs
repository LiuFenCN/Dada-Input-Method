//! 哒哒输入法单例 UI 进程（v386 / #41）。
//!
//! 职责（按登录会话单例，进程内只干这两件事）：
//!   1. 注册全局热键 `Ctrl+Alt+H`（`RegisterHotKey`，系统级，不依赖前台是不是
//!      输入法宿主进程，也不需要每个宿主各装一份 WH_KEYBOARD_LL 钩子）；
//!   2. 收到 WM_HOTKEY 就切换手写悬浮窗（窗口实现见 `ime_core::hw_window`）。
//!
//! 单例：命名互斥体 `Local\DadaImeUiSingleton`（按登录会话隔离）。引擎启动时
//! 会拉起本程序并在其退出后自动重启（见 dada_engine.rs::spawn_ui_watchdog）。
//!
//! 收尾说明：手写识别结果的上屏见 `hw_window::commit_text` —— 通过 WM_COPYDATA
//! 交给当前前台宿主的 TSF 线程消息窗走 commit_text，找不到宿主再回退 SendInput。

#![cfg(windows)]
#![windows_subsystem = "windows"]

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassExW,
    TranslateMessage, HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_HOTKEY, WNDCLASSEXW,
    WNDCLASS_STYLES,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn log(msg: &str) {
    ime_core::hw_window::dlog(&format!("ui: {msg}"));
}

unsafe extern "system" fn ui_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_HOTKEY {
        let id = wparam.0 as i32;
        if id == 1 {
            ime_core::hw_window::toggle();
        }
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn main() {
    unsafe {
        // ---- 1. 单例互斥体（按登录会话） ----
        let mname = wide(ime_core::ui_protocol::UI_MUTEX_NAME);
        let _mutex = match CreateMutexW(None, false, PCWSTR(mname.as_ptr())) {
            Ok(h) => h,
            Err(e) => {
                log(&format!("CreateMutexW 失败: {e:?}"));
                return;
            }
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // 已有 UI 进程在跑：静默退出
            return;
        }
        log("dada_ui 启动");

        // ---- 2. 隐藏消息窗（承载 WM_HOTKEY） ----
        let hinst = match GetModuleHandleW(PCWSTR::null()) {
            Ok(h) => h,
            Err(_) => {
                log("GetModuleHandleW 失败");
                return;
            }
        };
        let cls = wide("DadaUiHotkeyWindow");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: WNDCLASS_STYLES(0),
            lpfnWndProc: Some(ui_wnd_proc),
            hInstance: HINSTANCE(hinst.0),
            lpszClassName: PCWSTR(cls.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
        let hwnd = match CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(cls.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            None,
            HINSTANCE(hinst.0),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                log(&format!("CreateWindowExW 失败: {e:?}"));
                return;
            }
        };

        // ---- 3. 注册全局热键 Ctrl+Alt+H ----
        // MOD_NOREPEAT：长按不连发（旧 DLL 钩子用边沿标志 + 1s 自愈窗模拟的正是这个）
        let mods: HOT_KEY_MODIFIERS = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        if let Err(e) = RegisterHotKey(hwnd, 1, mods, 'H' as u32) {
            log(&format!("RegisterHotKey Ctrl+Alt+H 失败: {e:?}（可能被其它程序占用）"));
            // 不退出：进程留着，日志可见；若以后热键被释放也不会自动重试，
            // 但比反复拉起/退出循环更干净。
        } else {
            log("热键 Ctrl+Alt+H 注册成功");
        }

        // ---- 4. 消息循环 ----
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            let _ = DispatchMessageW(&msg);
        }
        let _ = UnregisterHotKey(hwnd, 1);
        log("dada_ui 退出");
    }
}