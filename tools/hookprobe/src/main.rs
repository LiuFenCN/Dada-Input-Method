//! 独立探针：与 dada_tsf 相同的 SetWindowsHookExW(WH_KEYBOARD_LL) 调用，
//! 用于区分「windows crate 用法」vs「TSF 注入环境」导致的 1426。
use windows::Win32::Foundation::{HINSTANCE, HMODULE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, SetWindowsHookExW, DispatchMessageW, TranslateMessage,
    HC_ACTION, KBDLLHOOKSTRUCT, MSG, WINDOWS_HOOK_ID, WM_KEYDOWN, WM_SYSKEYDOWN,
};

unsafe extern "system" fn caps_hook_probe(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let kb = lparam.0 as *const KBDLLHOOKSTRUCT;
        if !kb.is_null() && (*kb).vkCode == 0x14 {
            let down = wparam.0 as u32 == WM_KEYDOWN || wparam.0 as u32 == WM_SYSKEYDOWN;
            if down {
                eprintln!("[hookprobe] CapsLock down (0x14) captured!");
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

fn main() {
    unsafe {
        // 方式1: hmod=None（与 v177 相同）——WH_KEYBOARD_LL=13(十进制)!
        let r1 = SetWindowsHookExW(WINDOWS_HOOK_ID(13), Some(caps_hook_probe), None, 0);
        println!("[hookprobe] hmod=None   -> {:?}", r1.as_ref().map(|h| h.0));
        // 方式2: hmod=当前 EXE 模块句柄（GetModuleHandleW(NULL)）
        let hm = GetModuleHandleW(None).ok();
        let hmod2 = hm.map(|h| HINSTANCE(h.0));
        let r2 = SetWindowsHookExW(WINDOWS_HOOK_ID(13), Some(caps_hook_probe), hmod2, 0);
        println!("[hookprobe] hmod=exe({:?}) -> {:?}", hm.map(|h| h.0), r2.as_ref().map(|h| h.0));
        if r1.is_ok() || r2.is_ok() {
            println!("[hookprobe] installed OK, running message loop 5s...");
            let mut msg = MSG::default();
            let t0 = std::time::Instant::now();
            while t0.elapsed().as_secs() < 5 {
                let r = GetMessageW(&mut msg, None, 0, 0);
                if r.0 == 0 {
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            println!("[hookprobe] message loop exit");
        }
    }
}
