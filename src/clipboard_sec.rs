//! 敏感凭据剪贴板：正常粘贴，但不进 Win+V 历史/云剪贴板，也不参与局域网同步。
//! 45 秒后如果内容没有被别的程序替换，就自动清空。

#![cfg(windows)]

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, RegisterClassW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    WS_VISIBLE, WNDCLASSW,
};

use std::sync::atomic::{AtomicU64, Ordering};

static SENSITIVE_CLIP_GEN: AtomicU64 = AtomicU64::new(0);

fn clipboard_hwnd() -> HWND {
    use std::sync::OnceLock;

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    static HWND_CELL: OnceLock<isize> = OnceLock::new();
    let raw = *HWND_CELL.get_or_init(|| unsafe {
        let class_name: Vec<u16> = "DadaSensitiveClipboardWnd"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut wc = WNDCLASSW::default();
        wc.lpfnWndProc = Some(wnd_proc);
        wc.hInstance = GetModuleHandleW(None).unwrap_or_default().into();
        wc.lpszClassName = windows::core::PCWSTR(class_name.as_ptr());
        let _ = RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            windows::core::PCWSTR(class_name.as_ptr()),
            windows::core::PCWSTR(class_name.as_ptr()),
            WS_POPUP | WS_VISIBLE,
            -100,
            -100,
            1,
            1,
            HWND::default(),
            None,
            wc.hInstance,
            None,
        )
        .unwrap_or_default();
        hwnd.0 as isize
    });
    HWND(raw as *mut core::ffi::c_void)
}

fn sensitive_format_id() -> u32 {
    let name: Vec<u16> = "DadaSensitiveClipboard"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe { RegisterClipboardFormatW(windows::core::PCWSTR(name.as_ptr())) }
}

pub fn clipboard_is_sensitive() -> bool {
    let fmt = sensitive_format_id();
    fmt != 0 && unsafe { IsClipboardFormatAvailable(fmt).is_ok() }
}

unsafe fn set_clipboard_dword(format: u32, value: u32) {
    use windows::Win32::Foundation::HANDLE;

    if let Ok(hglobal) = GlobalAlloc(GMEM_MOVEABLE, 4) {
        let ptr = GlobalLock(hglobal);
        if !ptr.is_null() {
            *(ptr as *mut u32) = value;
            let _ = GlobalUnlock(hglobal);
            let _ = SetClipboardData(format, HANDLE(hglobal.0));
        }
    }
}

/// 写入一次性凭据。返回 false 表示剪贴板被其他程序占用或写入失败。
pub fn set_sensitive_clipboard_text(text: &str) -> bool {
    use windows::Win32::Foundation::HANDLE;

    if text.is_empty() || text.len() > 1024 * 1024 {
        return false;
    }

    unsafe {
        if OpenClipboard(clipboard_hwnd()).is_err() {
            return false;
        }
        let _ = EmptyClipboard();

        let wcs: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let byte_len = wcs.len() * 2;
        let mut text_ok = false;
        if let Ok(hglobal) = GlobalAlloc(GMEM_MOVEABLE, byte_len) {
            let ptr = GlobalLock(hglobal);
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wcs.as_ptr() as *const u8, ptr as *mut u8, byte_len);
                let _ = GlobalUnlock(hglobal);
                text_ok = SetClipboardData(CF_UNICODETEXT.0 as u32, HANDLE(hglobal.0)).is_ok();
            }
        }

        if text_ok {
            set_clipboard_dword(sensitive_format_id(), 1);
            for name in [
                "ExcludeClipboardContentFromMonitorProcessing",
                "CanIncludeInClipboardHistory",
                "CanUploadToCloudClipboard",
            ] {
                let wcs: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
                let fmt = RegisterClipboardFormatW(windows::core::PCWSTR(wcs.as_ptr()));
                if fmt != 0 {
                    set_clipboard_dword(fmt, 0);
                }
            }
        }
        let _ = CloseClipboard();

        if text_ok {
            let generation = SENSITIVE_CLIP_GEN.fetch_add(1, Ordering::SeqCst) + 1;
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(45));
                if SENSITIVE_CLIP_GEN.load(Ordering::SeqCst) == generation {
                    clear_sensitive_clipboard();
                }
            });
        }
        text_ok
    }
}

pub fn clear_sensitive_clipboard() {
    if !clipboard_is_sensitive() {
        return;
    }
    unsafe {
        if OpenClipboard(clipboard_hwnd()).is_ok() {
            let _ = EmptyClipboard();
            let _ = CloseClipboard();
        }
    }
}
