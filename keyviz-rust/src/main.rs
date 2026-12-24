//! dada_keyviz — 哒哒输入法 · 按键可视化（Keyviz 风格）
//!
//! 纯 Rust 实现，零第三方依赖（手写 Win32 FFI）。
//! 全局低级键盘钩子（WH_KEYBOARD_LL）+ 屏幕底部半透明气泡，
//! 实时显示最近按下的按键组合，900ms 无键自动隐藏。
//! 控制：注册表 HKCU\Software\Dadashurufa\DadaIME\KeyvizEnabled=1 启用。
//! 单实例：Local\DadaKeyviz mutex。

#![allow(non_snake_case)]
#![allow(non_camel_case_types)]
#![allow(dead_code)]
#![windows_subsystem = "windows"]

use std::ffi::c_void;
use std::mem;
use std::os::raw::c_int;
use std::os::raw::c_short;
use std::ptr;

// ---------- Win32 类型 ----------
type HWND = *mut c_void;
type HHOOK = *mut c_void;
type HINSTANCE = *mut c_void;
type HMENU = *mut c_void;
type HDC = *mut c_void;
type HGDIOBJ = *mut c_void;
type HRGN = *mut c_void;
type HFONT = *mut c_void;
type HBRUSH = *mut c_void;
type HPEN = *mut c_void;
type HCURSOR = *mut c_void;
type HKL = *mut c_void;
type HANDLE = *mut c_void;
type HKEY = *mut c_void;
type LRESULT = isize;
type WPARAM = usize;
type LPARAM = isize;
type UINT = u32;
type DWORD = u32;
type LONG = i32;
type BOOL = i32;
type BYTE = u8;
type WORD = u16;
type ATOM = u16;
type LPCWSTR = *const u16;
type LPWSTR = *mut u16;

// ---------- 常量 ----------
const WH_KEYBOARD_LL: c_int = 13;
const WH_MOUSE_LL: c_int = 14;
const HC_ACTION: c_int = 0;
const WM_KEYDOWN: UINT = 0x0100;
const WM_KEYUP: UINT = 0x0101;
const WM_SYSKEYDOWN: UINT = 0x0104;
const WM_SYSKEYUP: UINT = 0x0105;
const WM_LBUTTONDOWN: UINT = 0x0201;
const WM_RBUTTONDOWN: UINT = 0x0204;
const WM_MBUTTONDOWN: UINT = 0x0207;
const WM_MOUSEWHEEL: UINT = 0x020A;
const WM_MOUSEMOVE: UINT = 0x0200;
const WM_CREATE: UINT = 0x0001;
const WM_PAINT: UINT = 0x000F;
const WM_TIMER: UINT = 0x0113;
const WM_DESTROY: UINT = 0x0002;
const WM_USER: UINT = 0x0400;
const MSG_KEY: UINT = WM_USER + 1;
const MSG_MOUSE: UINT = WM_USER + 2;
const MSG_MOUSE_MOVE: UINT = WM_USER + 3;

const WS_POPUP: DWORD = 0x80000000;
const WS_EX_TOPMOST: DWORD = 0x00000008;
const WS_EX_TOOLWINDOW: DWORD = 0x00000080;
const WS_EX_NOACTIVATE: DWORD = 0x08000000;
const WS_EX_LAYERED: DWORD = 0x00080000;

const SW_SHOWNA: c_int = 8;
const SW_HIDE: c_int = 0;
const LWA_ALPHA: DWORD = 0x00000002;
const LWA_COLORKEY: DWORD = 0x00000001;

const HWND_TOPMOST: HWND = -1isize as HWND;
const SWP_NOSIZE: UINT = 0x0001;
const SWP_NOZORDER: UINT = 0x0004;
const SWP_NOACTIVATE: UINT = 0x0010;

const IDC_ARROW: LPCWSTR = 32512 as LPCWSTR;

const VK_SPACE: DWORD = 0x20;
const VK_RETURN: DWORD = 0x0D;
const VK_BACK: DWORD = 0x08;
const VK_TAB: DWORD = 0x09;
const VK_ESCAPE: DWORD = 0x1B;
const VK_DELETE: DWORD = 0x2E;
const VK_INSERT: DWORD = 0x2D;
const VK_HOME: DWORD = 0x24;
const VK_END: DWORD = 0x23;
const VK_PRIOR: DWORD = 0x21;
const VK_NEXT: DWORD = 0x22;
const VK_LEFT: DWORD = 0x25;
const VK_RIGHT: DWORD = 0x27;
const VK_UP: DWORD = 0x26;
const VK_DOWN: DWORD = 0x28;
const VK_CAPITAL: DWORD = 0x14;
const VK_NUMLOCK: DWORD = 0x90;
const VK_SCROLL: DWORD = 0x91;
const VK_LWIN: DWORD = 0x5B;
const VK_RWIN: DWORD = 0x5C;
const VK_APPS: DWORD = 0x5D;
const VK_SHIFT: DWORD = 0x10;
const VK_LSHIFT: DWORD = 0xA0;
const VK_RSHIFT: DWORD = 0xA1;
const VK_CONTROL: DWORD = 0x11;
const VK_LCONTROL: DWORD = 0xA2;
const VK_RCONTROL: DWORD = 0xA3;
const VK_MENU: DWORD = 0x12;
const VK_LMENU: DWORD = 0xA4;
const VK_RMENU: DWORD = 0xA5;
const VK_F1: DWORD = 0x70;
const VK_F24: DWORD = 0x87;
const VK_NUMPAD0: DWORD = 0x60;
const VK_NUMPAD9: DWORD = 0x69;
const VK_OEM_1: DWORD = 0xBA;
const VK_OEM_PLUS: DWORD = 0xBB;
const VK_OEM_COMMA: DWORD = 0xBC;
const VK_OEM_MINUS: DWORD = 0xBD;
const VK_OEM_PERIOD: DWORD = 0xBE;
const VK_OEM_2: DWORD = 0xBF;
const VK_OEM_3: DWORD = 0xC0;
const VK_OEM_4: DWORD = 0xDB;
const VK_OEM_5: DWORD = 0xDC;
const VK_OEM_6: DWORD = 0xDD;
const VK_OEM_7: DWORD = 0xDE;
const VK_OEM_102: DWORD = 0xE2;

const MAPVK_VK_TO_VSC: UINT = 0;
const ERROR_ALREADY_EXISTS: DWORD = 183;
const KEY_READ: DWORD = 0x20019;
const REG_DWORD: DWORD = 4;
const HKEY_CURRENT_USER: HKEY = -2147483647i64 as HKEY;

const SM_CXSCREEN: c_int = 0;
const SM_CYSCREEN: c_int = 1;

const DT_CENTER: UINT = 0x00000001;
const DT_VCENTER: UINT = 0x00000004;
const DT_SINGLELINE: UINT = 0x00000020;
const DT_NOPREFIX: UINT = 0x00000800;

const FW_BOLD: c_int = 700;
const DEFAULT_CHARSET: DWORD = 1;
const OUT_DEFAULT_PRECIS: DWORD = 0;
const CLIP_DEFAULT_PRECIS: DWORD = 0;
const DEFAULT_QUALITY: DWORD = 0;
const DEFAULT_PITCH: DWORD = 0;
const RGN_AND: c_int = 1;
const RGN_OR: c_int = 2;
const RGN_XOR: c_int = 3;
const RGN_DIFF: c_int = 4;
const RGN_COPY: c_int = 5;
const ERROR: DWORD = 0;
const NULLREGION: DWORD = 1;
const SIMPLEREGION: DWORD = 2;
const COMPLEXREGION: DWORD = 3;
const TRANSPARENT: c_int = 1;
const PS_SOLID: c_int = 0;
const NULL_BRUSH: c_int = 5;
const NULL_PEN: c_int = 8;

const TIMER_HIDE: usize = 1;
const TIMER_TICK: usize = 2;
const TIMER_MOVE: usize = 3;
const SHOW_MS: UINT = 900;
const BUBBLE_W: c_int = 360;
const BUBBLE_H: c_int = 84;
const MOUSE_W: c_int = 150;
const MOUSE_H: c_int = 64;
// 鼠标图形（Keyviz 样式）窗口尺寸
const MOUSE_ICON_W: c_int = 44;
const MOUSE_ICON_H: c_int = 52;
// 键盘键帽（Keyviz 多按键历史，从左到右）
const KEY_CAP_W: c_int = 92;
const KEY_CAP_H: c_int = 46;
const KEY_GAP: c_int = 8;
const KEY_HIST_MAX: usize = 5;
const MOVE_IDLE_MS: UINT = 1500;  // 鼠标停止移动后淡出

// ---------- 结构体 ----------
#[repr(C)]
struct KBDLLHOOKSTRUCT {
    vkCode: DWORD,
    scanCode: DWORD,
    flags: DWORD,
    time: DWORD,
    dwExtraInfo: usize,
}

#[repr(C)]
struct MSLLHOOKSTRUCT {
    pt: POINT,
    mouseData: DWORD,
    flags: DWORD,
    time: DWORD,
    dwExtraInfo: usize,
}

#[repr(C)]
struct POINT {
    x: LONG,
    y: LONG,
}

#[repr(C)]
struct MSG {
    hwnd: HWND,
    message: UINT,
    wParam: WPARAM,
    lParam: LPARAM,
    time: DWORD,
    pt: POINT,
}

#[repr(C)]
struct RECT {
    left: LONG,
    top: LONG,
    right: LONG,
    bottom: LONG,
}

/// GDI 文字尺寸（GetTextExtentPoint32W 输出）：键帽宽度按它算，避免固定 92px 裁字。
#[repr(C)]
struct SIZE {
    cx: LONG,
    cy: LONG,
}

#[repr(C)]
struct PAINTSTRUCT {
    hdc: HDC,
    fErase: BOOL,
    rcPaint: RECT,
    fRestore: BOOL,
    fIncUpdate: BOOL,
    rgbReserved: [BYTE; 32],
}

type WNDPROC = unsafe extern "system" fn(HWND, UINT, WPARAM, LPARAM) -> LRESULT;
type HOOKPROC = unsafe extern "system" fn(c_int, WPARAM, LPARAM) -> LRESULT;

#[repr(C)]
struct WNDCLASSW {
    style: UINT,
    lpfnWndProc: WNDPROC,
    cbClsExtra: c_int,
    cbWndExtra: c_int,
    hInstance: HINSTANCE,
    hIcon: *mut c_void,
    hCursor: HCURSOR,
    hbrBackground: HGDIOBJ,
    lpszMenuName: LPCWSTR,
    lpszClassName: LPCWSTR,
}

// ---------- FFI 声明 ----------
#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(lpWndClass: *const WNDCLASSW) -> ATOM;
    fn CreateWindowExW(
        dwExStyle: DWORD,
        lpClassName: LPCWSTR,
        lpWindowName: LPCWSTR,
        dwStyle: DWORD,
        x: c_int,
        y: c_int,
        nWidth: c_int,
        nHeight: c_int,
        hWndParent: HWND,
        hMenu: HMENU,
        hInstance: HINSTANCE,
        lpParam: *mut c_void,
    ) -> HWND;
    fn DefWindowProcW(hWnd: HWND, msg: UINT, wParam: WPARAM, lParam: LPARAM) -> LRESULT;
    fn GetMessageW(lpMsg: *mut MSG, hWnd: HWND, wMsgFilterMin: UINT, wMsgFilterMax: UINT) -> BOOL;
    fn TranslateMessage(lpMsg: *const MSG) -> BOOL;
    fn DispatchMessageW(lpMsg: *const MSG) -> LRESULT;
    fn PostMessageW(hWnd: HWND, msg: UINT, wParam: WPARAM, lParam: LPARAM) -> BOOL;
    fn SetWindowsHookExW(idHook: c_int, lpfn: HOOKPROC, hMod: HINSTANCE, dwThreadId: DWORD) -> HHOOK;
    fn CallNextHookEx(hhk: HHOOK, nCode: c_int, wParam: WPARAM, lParam: LPARAM) -> LRESULT;
    fn UnhookWindowsHookEx(hhk: HHOOK) -> BOOL;
    fn GetAsyncKeyState(vKey: c_int) -> c_short;
    fn GetSystemMetrics(nIndex: c_int) -> c_int;
    fn ShowWindow(hWnd: HWND, nCmdShow: c_int) -> BOOL;
    fn SetLayeredWindowAttributes(hwnd: HWND, crKey: DWORD, bAlpha: BYTE, dwFlags: DWORD) -> BOOL;
    fn SetWindowTextW(hWnd: HWND, lpString: LPCWSTR) -> BOOL;
    fn InvalidateRect(hWnd: HWND, lpRect: *const RECT, bErase: BOOL) -> BOOL;
    fn GetClientRect(hWnd: HWND, lpRect: *mut RECT) -> BOOL;
    fn BeginPaint(hWnd: HWND, lpPaint: *mut PAINTSTRUCT) -> HDC;
    fn EndPaint(hWnd: HWND, lpPaint: *const PAINTSTRUCT) -> BOOL;
    fn GetWindowTextLengthW(hWnd: HWND) -> c_int;
    fn GetWindowTextW(hWnd: HWND, lpString: LPWSTR, nMaxCount: c_int) -> c_int;
    fn LoadCursorW(hInstance: HINSTANCE, lpCursorName: LPCWSTR) -> HCURSOR;
    fn SetTimer(hWnd: HWND, nIDEvent: usize, uElapse: UINT, lpTimerFunc: *const c_void) -> usize;
    fn KillTimer(hWnd: HWND, nIDEvent: usize) -> BOOL;
    fn MapVirtualKeyW(uCode: UINT, uMapType: UINT) -> UINT;
    fn ToUnicodeEx(
        wVirtKey: UINT,
        wScanCode: UINT,
        lpKeyState: *const BYTE,
        pwszBuff: LPWSTR,
        cchBuff: c_int,
        wFlags: UINT,
        dwhkl: HKL,
    ) -> c_int;
    fn DrawTextW(hdc: HDC, lpchText: LPCWSTR, cchText: c_int, lprc: *mut RECT, format: UINT) -> c_int;
    fn SetWindowPos(
        hWnd: HWND,
        hWndInsertAfter: HWND,
        x: c_int,
        y: c_int,
        cx: c_int,
        cy: c_int,
        uFlags: UINT,
    ) -> BOOL;
    fn FillRect(hdc: HDC, lprc: *const RECT, hbr: HBRUSH) -> c_int;
    fn GetDC(hWnd: HWND) -> HDC;
    fn ReleaseDC(hWnd: HWND, hDC: HDC) -> c_int;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateRoundRectRgn(x1: c_int, y1: c_int, x2: c_int, y2: c_int, cx: c_int, cy: c_int) -> HRGN;
    fn FillRgn(hdc: HDC, hrgn: HRGN, hbr: HBRUSH) -> BOOL;
    fn DeleteObject(ho: HGDIOBJ) -> BOOL;
    fn CreateSolidBrush(crColor: DWORD) -> HBRUSH;
    fn CreatePen(style: c_int, width: c_int, color: DWORD) -> HPEN;
    fn GetStockObject(i: c_int) -> HGDIOBJ;
    fn RoundRect(hdc: HDC, left: c_int, top: c_int, right: c_int, bottom: c_int, width: c_int, height: c_int) -> BOOL;
    fn Ellipse(hdc: HDC, left: c_int, top: c_int, right: c_int, bottom: c_int) -> BOOL;
    fn MoveToEx(hdc: HDC, x: c_int, y: c_int, lppt: *mut POINT) -> BOOL;
    fn LineTo(hdc: HDC, x: c_int, y: c_int) -> BOOL;
    fn Polygon(hdc: HDC, apt: *const POINT, cpt: c_int) -> BOOL;
    fn CreateFontW(
        cHeight: c_int,
        cWidth: c_int,
        cEscapement: c_int,
        cOrientation: c_int,
        cWeight: c_int,
        bItalic: DWORD,
        bUnderline: DWORD,
        bStrikeOut: DWORD,
        iCharSet: DWORD,
        iOutPrecision: DWORD,
        iClipPrecision: DWORD,
        iQuality: DWORD,
        iPitchAndFamily: DWORD,
        pszFaceName: LPCWSTR,
    ) -> HFONT;
    fn SelectObject(hdc: HDC, h: HGDIOBJ) -> HGDIOBJ;
    fn SetTextColor(hdc: HDC, crColor: DWORD) -> DWORD;
    fn SetBkMode(hdc: HDC, iBkMode: c_int) -> c_int;
    fn GetTextExtentPoint32W(hdc: HDC, lpString: LPCWSTR, cchString: c_int, psizl: *mut SIZE) -> BOOL;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(lpMutexAttributes: *const c_void, bInitialOwner: BOOL, lpName: LPCWSTR) -> HANDLE;
    fn GetLastError() -> DWORD;
    fn GetTickCount() -> DWORD;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExA(
        hKey: HKEY,
        lpSubKey: *const u8,
        ulOptions: DWORD,
        samDesired: DWORD,
        phkResult: *mut HKEY,
    ) -> LONG;
    fn RegQueryValueExA(
        hKey: HKEY,
        lpValueName: *const u8,
        lpReserved: *mut DWORD,
        lpType: *mut DWORD,
        lpData: *mut u8,
        lpcbData: *mut DWORD,
    ) -> LONG;
    fn RegCloseKey(hKey: HKEY) -> LONG;
}

// ---------- 辅助 ----------
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn rgb(r: u8, g: u8, b: u8) -> DWORD {
    (r as DWORD) | ((g as DWORD) << 8) | ((b as DWORD) << 16)
}

/// 注册表 KeyvizEnabled 是否开启
fn keyviz_enabled() -> bool {
    unsafe {
        let mut hk: HKEY = ptr::null_mut();
        let sub = b"Software\\Dadashurufa\\DadaIME\0";
        let val = b"KeyvizEnabled\0";
        if RegOpenKeyExA(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            0,
            KEY_READ,
            &mut hk,
        ) != 0
        {
            return false;
        }
        let mut v: DWORD = 0;
        let mut sz: DWORD = mem::size_of::<DWORD>() as DWORD;
        RegQueryValueExA(hk, val.as_ptr(), ptr::null_mut(), ptr::null_mut(), &mut v as *mut DWORD as *mut u8, &mut sz);
        RegCloseKey(hk);
        v == 1
    }
}

/// 读注册表 DWORD（默认值兜底）
fn reg_dword(name: &str, default: i32) -> i32 {
    unsafe {
        let mut hk: HKEY = ptr::null_mut();
        let sub = b"Software\\Dadashurufa\\DadaIME\0";
        if RegOpenKeyExA(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_READ, &mut hk) != 0 {
            return default;
        }
        let mut name_buf: Vec<u8> = name.as_bytes().to_vec();
        name_buf.push(0);
        let mut v: DWORD = 0;
        let mut sz: DWORD = mem::size_of::<DWORD>() as DWORD;
        RegQueryValueExA(hk, name_buf.as_ptr(), ptr::null_mut(), ptr::null_mut(), &mut v as *mut DWORD as *mut u8, &mut sz);
        RegCloseKey(hk);
        if sz == mem::size_of::<DWORD>() as DWORD { v as i32 } else { default }
    }
}

/// 按键名映射（返回 String）
fn key_name(vk: DWORD) -> String {
    let named = match vk {
        VK_SPACE => "Space",
        VK_RETURN => "Enter",
        VK_BACK => "Backspace",
        VK_TAB => "Tab",
        VK_ESCAPE => "Esc",
        VK_DELETE => "Delete",
        VK_INSERT => "Insert",
        VK_HOME => "Home",
        VK_END => "End",
        VK_PRIOR => "PageUp",
        VK_NEXT => "PageDown",
        VK_LEFT => "\u{2190}",
        VK_RIGHT => "\u{2192}",
        VK_UP => "\u{2191}",
        VK_DOWN => "\u{2193}",
        VK_CAPITAL => "Caps",
        VK_NUMLOCK => "NumLock",
        VK_SCROLL => "ScrollLock",
        VK_LWIN => "Win",
        VK_RWIN => "Win",
        VK_APPS => "Menu",
        VK_OEM_1 => ";",
        VK_OEM_PLUS => "=",
        VK_OEM_COMMA => ",",
        VK_OEM_MINUS => "-",
        VK_OEM_PERIOD => ".",
        VK_OEM_2 => "/",
        VK_OEM_3 => "`",
        VK_OEM_4 => "[",
        VK_OEM_5 => "\\",
        VK_OEM_6 => "]",
        VK_OEM_7 => "'",
        VK_OEM_102 => "\\",
        _ => "",
    };
    if !named.is_empty() {
        return named.to_string();
    }
    if (VK_F1..=VK_F24).contains(&vk) {
        return format!("F{}", vk - VK_F1 + 1);
    }
    if (VK_NUMPAD0..=VK_NUMPAD9).contains(&vk) {
        return format!("Num{}", vk - VK_NUMPAD0);
    }
    if (b'A' as DWORD..=b'Z' as DWORD).contains(&vk) {
        return ((vk as u8) as char).to_string();
    }
    if (b'0' as DWORD..=b'9' as DWORD).contains(&vk) {
        return ((vk as u8) as char).to_string();
    }
    // 尝试 ToUnicodeEx 获取字符
    unsafe {
        let mut ks = [0u8; 256];
        let mut buf = [0u16; 8];
        let sc = MapVirtualKeyW(vk, MAPVK_VK_TO_VSC);
        let n = ToUnicodeEx(vk, sc, ks.as_ptr(), buf.as_mut_ptr(), 8, 0, ptr::null_mut());
        if n == 1 {
            return String::from_utf16_lossy(&buf[..1]);
        }
    }
    String::new()
}

static mut G_HWND: HWND = ptr::null_mut();
static mut G_HOOK: HHOOK = ptr::null_mut();
static mut G_HOOK_MOUSE: HHOOK = ptr::null_mut();
static mut G_PENDING: LONG = 0;
// 【长按不闪】按住某个键时系统会连续投递重复的 WM_KEYDOWN，逐条上屏会让气泡
// 反复从 alpha=0 重新淡入 → 看起来一直刷/闪。这里记录每个 vk 的按住状态：
// 重复的 KEYDOWN 直接忽略，只在「首次按下」时显示一次。
static mut G_HELD: [bool; 256] = [false; 256];
// 当前气泡正在显示的键（长按期间 TIMER_HIDE 据此续期，松手后再按停留时长隐藏）
static mut G_CUR_VK: DWORD = 0;
static mut G_DURATION: UINT = SHOW_MS;
static mut G_OPACITY: BYTE = 234;
static mut G_FONT_SIZE: c_int = 28;
static mut G_BG_DARK: BOOL = 1;
static mut G_TEXT_WHITE: BOOL = 1;
static mut G_POSITION: i32 = 0;
static mut G_MOUSE_TRACK: BOOL = 0;
static mut G_ANIM_MODE: i32 = 1;
static mut G_FILTER: BOOL = 0;
static mut G_FILTER_MODE: i32 = 0;
// 动画阶段：0=隐藏 1=淡入 2=显示 3=淡出
static mut G_STAGE: i32 = 0;
static mut G_MOUSE_MODE: BOOL = 0;  // 1 = 鼠标图形模式（Keyviz 样式）
static mut G_MOUSE_EVT: i32 = 0;  // 1左 2右 3中 4上滚 5下滚
static mut G_ALPHA: BYTE = 0;
// 按键历史（多键从左到右显示）
static mut G_HISTORY: Option<Vec<String>> = None;
// 键帽皮肤：0=minimal 1=laptop 2=lowprofile 3=pbt
static mut G_KEYCAP: i32 = 0;
// 鼠标移动节流
static mut G_LAST_MOVE: DWORD = 0;
// 鼠标指示器缩放（KeyvizIndicatorSize/50）
static mut G_INDICATOR_SIZE: i32 = 50;
// 鼠标常驻跟随（0=仅点击显示 1=一直跟随）
static mut G_MOUSE_FOLLOW: i32 = 1;

/// 组装按键文本（修饰键 + 主键），返回是否更新
unsafe fn build_text(main_vk: DWORD) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut push_mod = |vk: DWORD, name: &str, parts: &mut Vec<String>| {
        if (GetAsyncKeyState(vk as c_int) as u16) & 0x8000 != 0 {
            if !parts.iter().any(|p| p == name) {
                parts.push(name.to_string());
            }
        }
    };
    push_mod(VK_LCONTROL, "Ctrl", &mut parts);
    push_mod(VK_RCONTROL, "Ctrl", &mut parts);
    push_mod(VK_LMENU, "Alt", &mut parts);
    push_mod(VK_RMENU, "Alt", &mut parts);
    push_mod(VK_LSHIFT, "Shift", &mut parts);
    push_mod(VK_RSHIFT, "Shift", &mut parts);
    push_mod(VK_LWIN, "Win", &mut parts);
    push_mod(VK_RWIN, "Win", &mut parts);
    if main_vk != 0 {
        let k = key_name(main_vk);
        if !k.is_empty() {
            parts.push(k);
        }
    }
    parts.join(" + ")
}

/// 输入滤波：是否允许显示该按键
unsafe fn filter_pass(vk: DWORD) -> bool {
    match G_FILTER_MODE {
        1 => {
            // 仅组合键：需要任一修饰键处于按下状态
            let mut down = |v: c_int| (GetAsyncKeyState(v) as u16) & 0x8000 != 0;
            down(VK_LCONTROL as c_int)
                || down(VK_RCONTROL as c_int)
                || down(VK_LMENU as c_int)
                || down(VK_RMENU as c_int)
                || down(VK_LSHIFT as c_int)
                || down(VK_RSHIFT as c_int)
                || down(VK_LWIN as c_int)
                || down(VK_RWIN as c_int)
        }
        2 => {
            // 忽略功能键
            !((VK_F1..=VK_F24).contains(&vk)
                || matches!(vk, VK_NUMLOCK | VK_SCROLL | VK_CAPITAL))
        }
        _ => true,
    }
}

/// 鼠标指示器窗口尺寸（按 KeyvizIndicatorSize/50 缩放，最小 20x24）
unsafe fn mouse_icon_size() -> (c_int, c_int) {
    let s = G_INDICATOR_SIZE as f32 / 50.0;
    let w = ((MOUSE_ICON_W as f32) * s).round() as c_int;
    let h = ((MOUSE_ICON_H as f32) * s).round() as c_int;
    (w.max(20), h.max(24))
}

/// 键盘气泡固定位置（宽高可动态）
unsafe fn keyboard_pos(bw: c_int, bh: c_int) -> (c_int, c_int) {
    let sw = GetSystemMetrics(SM_CXSCREEN);
    let sh = GetSystemMetrics(SM_CYSCREEN);
    match G_POSITION {
        1 => ((sw - bw) / 2, 40),
        2 => (20, sh - bh - 120),
        3 => (sw - bw - 20, sh - bh - 120),
        4 => (20, 40),
        5 => (sw - bw - 20, 40),
        _ => ((sw - bw) / 2, sh - bh - 120),
    }
}

/// 设置分层窗口透明度：鼠标图形模式用洋红色键透明背景，键盘模式无颜色键
unsafe fn set_alpha(hwnd: HWND, alpha: BYTE) {
    // 统一洋红键透明：键帽与鼠标图形都无背景、无边框
    SetLayeredWindowAttributes(hwnd, rgb(255, 0, 255), alpha, LWA_ALPHA | LWA_COLORKEY);
}

/// 绘制 Keyviz 原版鼠标跟踪样式（透明背景、无框无背景色）：
/// 白色鼠标机身 + 顶部小三角指针；左/右键 → 机身正上方绿色圆圈；滚轮 → 机身下方绿色上下箭头
unsafe fn draw_mouse_icon(hdc: HDC, wpx: c_int, hpx: c_int, scale: f32) {
    // 【哒哒输入法·Keyviz 官方复刻】mouse-indicator.tsx viewBox 0 0 33 43 → 50px 高。
    // 先整窗填充洋红 (255,0,255) → LWA_COLORKEY 键出 → 真正透明无背景无框。
    let magenta = CreateSolidBrush(rgb(255, 0, 255));
    let mut rect = RECT { left: 0, top: 0, right: wpx, bottom: hpx };
    FillRect(hdc, &rect, magenta);
    DeleteObject(magenta as HGDIOBJ);

    // 按 scale 缩放的坐标辅助
    let sx = |v: c_int| ((v as f32) * scale).round() as c_int;

    let white = rgb(255, 255, 255);
    let green = rgb(0, 255, 106); // #00FF6A
    let pw = (3.0 * scale).max(2.0) as c_int;

    let white_pen = CreatePen(PS_SOLID, pw, white);
    let oldp = SelectObject(hdc, white_pen as HGDIOBJ);
    let nullb = GetStockObject(NULL_BRUSH);
    let oldb = SelectObject(hdc, nullb);

    // 蛋形机身（viewBox 椭圆 1.5,1.5-31.5,41.5，×1.16）
    Ellipse(hdc, sx(2), sx(2), sx(37), sx(48));
    // 顶部中央竖线（16.5,1.5-16.5,9.5）
    MoveToEx(hdc, sx(19), sx(2), ptr::null_mut());
    LineTo(hdc, sx(19), sx(11));

    // 滚轮槽小圆角矩形（13.5,9.5-19.5,19.5）：中键/滚轮时绿色
    if G_MOUSE_EVT == 3 || G_MOUSE_EVT == 4 || G_MOUSE_EVT == 5 {
        let gpen = CreatePen(PS_SOLID, pw, green);
        let oldp2 = SelectObject(hdc, gpen as HGDIOBJ);
        RoundRect(hdc, sx(16), sx(11), sx(23), sx(23), sx(6), sx(6));
        SelectObject(hdc, oldp2);
        DeleteObject(gpen as HGDIOBJ);
    } else {
        RoundRect(hdc, sx(16), sx(11), sx(23), sx(23), sx(6), sx(6));
    }

    match G_MOUSE_EVT {
        1 => {
            // 左键：机身左上外侧绿色圆圈（圆心 6.5,8.5 r5）
            let gpen = CreatePen(PS_SOLID, pw, green);
            let oldp2 = SelectObject(hdc, gpen as HGDIOBJ);
            Ellipse(hdc, sx(2), sx(4), sx(13), sx(16));
            SelectObject(hdc, oldp2);
            DeleteObject(gpen as HGDIOBJ);
        }
        2 => {
            // 右键：机身右上外侧绿色圆圈（圆心 30.5,8.5 r5）
            let gpen = CreatePen(PS_SOLID, pw, green);
            let oldp2 = SelectObject(hdc, gpen as HGDIOBJ);
            Ellipse(hdc, sx(30), sx(4), sx(41), sx(16));
            SelectObject(hdc, oldp2);
            DeleteObject(gpen as HGDIOBJ);
        }
        3 => {}
        4 => {
            // 滚轮上：绿色竖线 + 机身上部向上箭头
            let gpen = CreatePen(PS_SOLID, pw, green);
            let oldp2 = SelectObject(hdc, gpen as HGDIOBJ);
            MoveToEx(hdc, sx(19), sx(13), ptr::null_mut());
            LineTo(hdc, sx(19), sx(24));
            let ab = CreateSolidBrush(green);
            let oldab = SelectObject(hdc, ab as HGDIOBJ);
            let mut ap = [
                POINT { x: sx(15), y: sx(15) },
                POINT { x: sx(23), y: sx(15) },
                POINT { x: sx(19), y: sx(11) },
            ];
            Polygon(hdc, ap.as_ptr(), 3);
            SelectObject(hdc, oldab);
            DeleteObject(ab as HGDIOBJ);
            SelectObject(hdc, oldp2);
            DeleteObject(gpen as HGDIOBJ);
        }
        5 => {
            // 滚轮下：绿色竖线 + 机身下部向下箭头
            let gpen = CreatePen(PS_SOLID, pw, green);
            let oldp2 = SelectObject(hdc, gpen as HGDIOBJ);
            MoveToEx(hdc, sx(19), sx(13), ptr::null_mut());
            LineTo(hdc, sx(19), sx(24));
            let ab = CreateSolidBrush(green);
            let oldab = SelectObject(hdc, ab as HGDIOBJ);
            let mut ap = [
                POINT { x: sx(15), y: sx(23) },
                POINT { x: sx(23), y: sx(23) },
                POINT { x: sx(19), y: sx(27) },
            ];
            Polygon(hdc, ap.as_ptr(), 3);
            SelectObject(hdc, oldab);
            DeleteObject(ab as HGDIOBJ);
            SelectObject(hdc, oldp2);
            DeleteObject(gpen as HGDIOBJ);
        }
        _ => {}
    }

    SelectObject(hdc, oldb);
    SelectObject(hdc, oldp);
    DeleteObject(white_pen as HGDIOBJ);
}
/// 按键文本在键帽字体下的像素宽度（用键帽同一套字体度量）。
/// 为什么必须实测：键帽宽度原来写死 `KEY_CAP_W = 92`，而 `DrawTextW` 是
/// `DT_CENTER | DT_SINGLELINE` 不换行也不省略 —— 文本一旦宽于键帽
/// （`Ctrl + Alt + Shift + Space`、`PageDown`、`←` 组合等）就被左右各裁一刀，
/// 用户看到的就是"按键显示不完整"（截图里 `+ Alt` 左侧缺一截即此）。
unsafe fn measure_key_text(text: &str) -> c_int {
    if text.is_empty() {
        return 0;
    }
    let hdc = GetDC(ptr::null_mut());
    if hdc.is_null() {
        return 0;
    }
    let font_face = w("Segoe UI");
    let font = CreateFontW(
        -G_FONT_SIZE, 0, 0, 0, FW_BOLD, 0, 0, 0,
        DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, DEFAULT_QUALITY, DEFAULT_PITCH,
        font_face.as_ptr(),
    );
    let old = SelectObject(hdc, font as HGDIOBJ);
    let wtext = w(text);
    let mut sz = SIZE { cx: 0, cy: 0 };
    GetTextExtentPoint32W(hdc, wtext.as_ptr(), (wtext.len() - 1) as c_int, &mut sz);
    SelectObject(hdc, old);
    DeleteObject(font as HGDIOBJ);
    ReleaseDC(ptr::null_mut(), hdc);
    sz.cx
}

/// 键帽尺寸：宽度 = 文本实测宽度 + 左右内边距（不小于基础键帽宽）。
/// 键帽高度按字号联动（字号调大时 46px 固定高同样会裁上下）。
unsafe fn keycap_size(text: &str) -> (c_int, c_int) {
    let pad = 28;
    let tw = measure_key_text(text);
    let mut cap_w = (tw + pad * 2).max(KEY_CAP_W);
    // 不许超出屏幕：超长组合到屏宽 - 40 为止，剩下的交给绘制端缩字号（不裁字）
    let sw = GetSystemMetrics(SM_CXSCREEN);
    let max_w = (sw - 40).max(KEY_CAP_W);
    if cap_w > max_w {
        cap_w = max_w;
    }
    let cap_h = (G_FONT_SIZE + 20).max(KEY_CAP_H);
    (cap_w, cap_h)
}

/// 绘制单个键帽（Keyviz 多按键模式），4 种皮肤：0=minimal 1=laptop 2=lowprofile 3=pbt
unsafe fn draw_keycap(hdc: HDC, x: c_int, y: c_int, cw: c_int, ch: c_int, text: &str, bg: DWORD, fg: DWORD) {
    let edge = if G_BG_DARK != 0 { rgb(70, 74, 84) } else { rgb(190, 195, 205) };
    match G_KEYCAP {
        1 => {
            // laptop：键帽主体 + 底部厚下沿
            let rgn = CreateRoundRectRgn(x, y, x + cw, y + ch - 6, 10, 10);
            let br = CreateSolidBrush(bg);
            FillRgn(hdc, rgn, br);
            DeleteObject(br as HGDIOBJ);
            DeleteObject(rgn as HGDIOBJ);
            let er = CreateRoundRectRgn(x + 2, y + ch - 8, x + cw - 2, y + ch, 8, 8);
            let eb = CreateSolidBrush(edge);
            FillRgn(hdc, er, eb);
            DeleteObject(eb as HGDIOBJ);
            DeleteObject(er as HGDIOBJ);
        }
        2 => {
            // lowprofile：扁平 + 细边框
            let rgn = CreateRoundRectRgn(x, y, x + cw, y + ch, 10, 10);
            let br = CreateSolidBrush(bg);
            FillRgn(hdc, rgn, br);
            DeleteObject(br as HGDIOBJ);
            DeleteObject(rgn as HGDIOBJ);
            let pen = CreatePen(PS_SOLID, 1, edge);
            let op = SelectObject(hdc, pen as HGDIOBJ);
            let ob = SelectObject(hdc, GetStockObject(NULL_BRUSH));
            RoundRect(hdc, x + 1, y + 1, x + cw - 1, y + ch - 1, 10, 10);
            SelectObject(hdc, ob);
            SelectObject(hdc, op);
            DeleteObject(pen as HGDIOBJ);
        }
        3 => {
            // pbt：侧面（下）深 + 顶面（上）亮，立体键帽
            let side = if G_BG_DARK != 0 { rgb(40, 42, 50) } else { rgb(215, 218, 226) };
            let sr = CreateRoundRectRgn(x, y + 6, x + cw, y + ch, 10, 10);
            let sb = CreateSolidBrush(side);
            FillRgn(hdc, sr, sb);
            DeleteObject(sb as HGDIOBJ);
            DeleteObject(sr as HGDIOBJ);
            let tr = CreateRoundRectRgn(x, y, x + cw, y + ch - 8, 10, 10);
            let tb = CreateSolidBrush(bg);
            FillRgn(hdc, tr, tb);
            DeleteObject(tb as HGDIOBJ);
            DeleteObject(tr as HGDIOBJ);
        }
        _ => {
            // minimal：平铺圆角
            let rgn = CreateRoundRectRgn(x, y, x + cw, y + ch, 10, 10);
            let br = CreateSolidBrush(bg);
            FillRgn(hdc, rgn, br);
            DeleteObject(br as HGDIOBJ);
            DeleteObject(rgn as HGDIOBJ);
        }
    }
    // 键帽文字（居中）
    // 【v330】窗口被屏幕宽度夹住时（超长组合），等比缩字号而不是裁字：
    // 可用宽度 = 键帽宽 - 左右内边距，实测文本更宽就把字号按比例降下来。
    let mut font_px = G_FONT_SIZE;
    let avail = (cw - 24).max(24);
    let tw = measure_key_text(text);
    if tw > avail {
        font_px = ((G_FONT_SIZE as f32) * (avail as f32) / (tw as f32)).floor() as c_int;
        font_px = font_px.max(12);
    }
    let font_face = w("Segoe UI");
    let font = CreateFontW(
        -font_px, 0, 0, 0, FW_BOLD, 0, 0, 0,
        DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, DEFAULT_QUALITY, DEFAULT_PITCH,
        font_face.as_ptr(),
    );
    let old = SelectObject(hdc, font as HGDIOBJ);
    SetTextColor(hdc, fg);
    SetBkMode(hdc, TRANSPARENT);
    let wtext = w(text);
    let mut tr = RECT { left: x, top: y, right: x + cw, bottom: y + ch };
    DrawTextW(hdc, wtext.as_ptr(), -1, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(hdc, old);
    DeleteObject(font as HGDIOBJ);
}

unsafe fn show_bubble(text: &str, x: c_int, y: c_int, bw: c_int, bh: c_int) {
    let wtext = w(text);
    SetWindowTextW(G_HWND, wtext.as_ptr());
    SetWindowPos(
        G_HWND,
        HWND_TOPMOST,
        x,
        y,
        bw,
        bh,
        SWP_NOACTIVATE | SWP_NOZORDER,
    );
    ShowWindow(G_HWND, SW_SHOWNA);
    G_STAGE = 1;
    G_ALPHA = 0;
    set_alpha(G_HWND, 0);
    SetTimer(G_HWND, TIMER_TICK, 15, ptr::null());
    InvalidateRect(G_HWND, ptr::null(), 1);
}

unsafe extern "system" fn hook_proc(code: c_int, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION {
        let info = &*(lparam as *const KBDLLHOOKSTRUCT);
        if wparam as u32 == WM_KEYDOWN || wparam as u32 == WM_SYSKEYDOWN {
            let vk = info.vkCode & 0xFF;
            // 系统自动重复（按住不放）：同一个键已经处于按下状态，不再重复显示
            if G_HELD[vk as usize] {
                return CallNextHookEx(G_HOOK, code, wparam, lparam);
            }
            G_HELD[vk as usize] = true;
            // 输入滤波
            if G_FILTER != 0 && !filter_pass(info.vkCode) {
                return CallNextHookEx(G_HOOK, code, wparam, lparam);
            }
            let is_mod = matches!(
                info.vkCode,
                VK_LSHIFT | VK_RSHIFT | VK_LCONTROL | VK_RCONTROL | VK_LMENU | VK_RMENU | VK_LWIN | VK_RWIN
            );
            let main = if is_mod { 0 } else { info.vkCode };
            // 纯修饰键（Ctrl/Alt/Shift/Win 单独按下）不显示，避免错误显示过多
            if main == 0 {
                return CallNextHookEx(G_HOOK, code, wparam, lparam);
            }
            G_PENDING = 1;
            PostMessageW(G_HWND, MSG_KEY, main as usize, 0);
        } else if wparam as u32 == WM_KEYUP || wparam as u32 == WM_SYSKEYUP {
            // 松手：清掉按住标记，下一次按下才重新显示
            G_HELD[(info.vkCode & 0xFF) as usize] = false;
        }
    }
    CallNextHookEx(G_HOOK, code, wparam, lparam)
}

/// 鼠标钩子：左/右/中键点击、滚轮
unsafe extern "system" fn mouse_hook_proc(code: c_int, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION && G_MOUSE_TRACK != 0 {
        let info = &*(lparam as *const MSLLHOOKSTRUCT);
        let evt: i32 = match wparam as u32 {
            WM_LBUTTONDOWN => 1,
            WM_RBUTTONDOWN => 2,
            WM_MBUTTONDOWN => 3,
            WM_MOUSEWHEEL => {
                let up = (info.mouseData >> 16) as i16 > 0;
                if up { 4 } else { 5 }
            }
            _ => 0,
        };
        if evt != 0 {
            let mx = info.pt.x as i64 & 0xFFFF;
            let my = info.pt.y as i64 & 0xFFFF;
            let packed = ((my << 16) | mx) as isize;
            PostMessageW(G_HWND, MSG_MOUSE, evt as usize, packed);
        } else if wparam as u32 == WM_MOUSEMOVE {
            // 常驻跟随：节流 ~16ms（约 60fps）
            let now = GetTickCount();
            if now.wrapping_sub(G_LAST_MOVE) >= 16 {
                G_LAST_MOVE = now;
                let mx = info.pt.x as i64 & 0xFFFF;
                let my = info.pt.y as i64 & 0xFFFF;
                let packed = ((my << 16) | mx) as isize;
                PostMessageW(G_HWND, MSG_MOUSE_MOVE, 0, packed);
            }
        }
    }
    CallNextHookEx(G_HOOK_MOUSE, code, wparam, lparam)
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: UINT, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => 0,
        MSG_KEY => {
            // 单键键帽：显示最新一个按键组合（键帽皮肤 + 文字）
            let text = build_text(wp as DWORD);
            if text.is_empty() {
                return 0;
            }
            G_MOUSE_MODE = 0;  // 切回键盘键帽模式
            G_CUR_VK = wp as DWORD;
            // 【键帽宽度按文本实测】不再固定 92px —— 长组合（Ctrl+Alt+Shift+Space、
            // PageDown…）否则会被 DrawTextW 在左右各裁一刀，显示不完整。
            let (cap_w, cap_h) = keycap_size(&text);
            let bw = cap_w + 24;
            let bh = cap_h + 24;
            let (x, y) = keyboard_pos(bw, bh);
            show_bubble(&text, x, y, bw, bh);
            G_PENDING = 0;
            0
        }
        MSG_MOUSE => {
            if G_MOUSE_TRACK == 0 {
                return 0;
            }
            // 【哒哒输入法·Keyviz 鼠标样式】绘制简单鼠标图形（非文字气泡）：
            // 图形固定在鼠标指针右下角；左/右键 → 机身对应位置绿色圆圈；
            // 滚轮 → 机身顶部绿色上下箭头。参照 Keyviz 原版鼠标跟踪样式。
            let evt = wp as i32;
            if evt < 1 || evt > 5 {
                return 0;
            }
            let mx = (lp & 0xFFFF) as c_int;
            let my = ((lp >> 16) & 0xFFFF) as c_int;
            G_MOUSE_EVT = evt;
            G_MOUSE_MODE = 1;
            G_CUR_VK = 0;
            let (iw, ih) = mouse_icon_size();
            let sw = GetSystemMetrics(SM_CXSCREEN);
            let sh = GetSystemMetrics(SM_CYSCREEN);
            let x = if mx + 24 + iw <= sw {
                mx + 24
            } else {
                (mx - 24 - iw).max(0)
            };
            let y = if my + 24 + ih <= sh {
                my + 24
            } else {
                (my - 24 - ih).max(0)
            };
            SetWindowTextW(G_HWND, w("").as_ptr());
            SetWindowPos(
                G_HWND,
                HWND_TOPMOST,
                x,
                y,
                iw,
                ih,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            ShowWindow(G_HWND, SW_SHOWNA);
            KillTimer(G_HWND, TIMER_HIDE);
            G_STAGE = 1;
            G_ALPHA = 0;
            set_alpha(G_HWND, 0);
            SetTimer(G_HWND, TIMER_TICK, 15, ptr::null());
            InvalidateRect(G_HWND, ptr::null(), 1);
            0
        }
        MSG_MOUSE_MOVE => {
            // 鼠标跟随：点击/滚轮显示后在显示期间跟随指针；
            // 默认（KeyvizMouseFollow=0）移动不主动触发显示，避免频繁出现。
            if G_MOUSE_TRACK == 0 {
                return 0;
            }
            if G_STAGE == 0 && G_MOUSE_FOLLOW == 0 {
                return 0;
            }
            let mx = (lp & 0xFFFF) as c_int;
            let my = ((lp >> 16) & 0xFFFF) as c_int;
            G_MOUSE_MODE = 1;  // G_MOUSE_EVT 保留（点击高亮保持）
            let (iw, ih) = mouse_icon_size();
            let sw = GetSystemMetrics(SM_CXSCREEN);
            let sh = GetSystemMetrics(SM_CYSCREEN);
            let x = if mx + 24 + iw <= sw {
                mx + 24
            } else {
                (mx - 24 - iw).max(0)
            };
            let y = if my + 24 + ih <= sh {
                my + 24
            } else {
                (my - 24 - ih).max(0)
            };
            SetWindowTextW(G_HWND, w("").as_ptr());
            SetWindowPos(
                G_HWND,
                HWND_TOPMOST,
                x,
                y,
                iw,
                ih,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            ShowWindow(G_HWND, SW_SHOWNA);
            KillTimer(G_HWND, TIMER_HIDE);
            if G_STAGE == 0 {
                G_STAGE = 1;
                G_ALPHA = 0;
                set_alpha(G_HWND, 0);
                SetTimer(G_HWND, TIMER_TICK, 15, ptr::null());
            } else {
                // 已在显示：跟随位置，直接满不透明
                G_STAGE = 2;
                G_ALPHA = G_OPACITY;
                set_alpha(G_HWND, G_OPACITY);
            }
            // 常驻：停止移动后淡出
            KillTimer(G_HWND, TIMER_MOVE);
            SetTimer(G_HWND, TIMER_MOVE, MOVE_IDLE_MS, ptr::null());
            InvalidateRect(G_HWND, ptr::null(), 1);
            0
        }
        WM_TIMER => match wp {
            TIMER_TICK => {
                if G_STAGE == 1 {
                    // 淡入
                    G_ALPHA = (G_ALPHA as u16 + 40).min(G_OPACITY as u16) as BYTE;
                    set_alpha(hwnd, G_ALPHA);
                    if G_ALPHA >= G_OPACITY {
                        G_STAGE = 2;
                        KillTimer(hwnd, TIMER_TICK);
                        if G_MOUSE_MODE != 0 {
                            SetTimer(hwnd, TIMER_MOVE, G_DURATION, ptr::null());
                        } else {
                            SetTimer(hwnd, TIMER_HIDE, G_DURATION, ptr::null());
                        }
                    }
                } else if G_STAGE == 3 {
                    // 淡出
                    G_ALPHA = G_ALPHA.saturating_sub(40);
                    set_alpha(hwnd, G_ALPHA);
                    if G_ALPHA == 0 {
                        G_STAGE = 0;
                        KillTimer(hwnd, TIMER_TICK);
                        ShowWindow(hwnd, SW_HIDE);
                    }
                }
                0
            }
            TIMER_MOVE => {
                // 鼠标常驻：停止移动后淡出
                KillTimer(hwnd, TIMER_MOVE);
                if G_ANIM_MODE == 1 && G_STAGE == 2 {
                    G_STAGE = 3;
                    SetTimer(hwnd, TIMER_TICK, 15, ptr::null());
                } else {
                    G_STAGE = 0;
                    G_HISTORY = None;
                    set_alpha(hwnd, 0);
                    ShowWindow(hwnd, SW_HIDE);
                }
                0
            }
            TIMER_HIDE => {
                // 长按未松手：气泡保持显示（不重新淡入、不闪烁），稍后再检查
                if G_CUR_VK != 0 && (GetAsyncKeyState(G_CUR_VK as c_int) as u16) & 0x8000 != 0 {
                    SetTimer(hwnd, TIMER_HIDE, 100, ptr::null());
                    return 0;
                }
                KillTimer(hwnd, TIMER_HIDE);
                if G_ANIM_MODE == 1 && G_STAGE == 2 {
                    // 淡出动画
                    G_STAGE = 3;
                    SetTimer(hwnd, TIMER_TICK, 15, ptr::null());
                } else {
                    G_STAGE = 0;
                    G_HISTORY = None;
                    set_alpha(hwnd, 0);
                    ShowWindow(hwnd, SW_HIDE);
                }
                0
            }
            _ => 0,
        },
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let wpx = rc.right - rc.left;
            let hpx = rc.bottom - rc.top;
            // 鼠标图形模式（Keyviz 样式）：洋红键透明背景，绘制鼠标图形
            if G_MOUSE_MODE != 0 {
                let magenta = CreateSolidBrush(rgb(255, 0, 255));
                FillRect(hdc, &rc, magenta);
                DeleteObject(magenta as HGDIOBJ);
                let scale = G_INDICATOR_SIZE as f32 / 50.0;
                draw_mouse_icon(hdc, wpx, hpx, scale);
                EndPaint(hwnd, &ps);
                return 0;
            }
            // 键盘模式：洋红键透明背景 + 单个键帽（键帽皮肤 + 文字）
            let magenta = CreateSolidBrush(rgb(255, 0, 255));
            FillRect(hdc, &rc, magenta);
            DeleteObject(magenta as HGDIOBJ);
            let len = GetWindowTextLengthW(hwnd);
            if len > 0 {
                let mut buf = vec![0u16; (len + 1) as usize];
                GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
                let text = String::from_utf16_lossy(&buf[..len as usize]);
                // 键帽跟随窗口内边距（窗口 = 键帽 + 24），不再用固定宽度，
                // 否则 MSG_KEY 已按文本放大窗口，绘制却还画 92px 的键帽，右侧留白/裁字。
                let cap_w = (wpx - 24).max(KEY_CAP_W);
                let cap_h = (hpx - 24).max(KEY_CAP_H);
                let x = (wpx - cap_w) / 2;
                let y = (hpx - cap_h) / 2;
                let bg_color = if G_BG_DARK != 0 { rgb(24, 24, 28) } else { rgb(240, 240, 244) };
                let fg_color = if G_TEXT_WHITE != 0 { rgb(255, 255, 255) } else { rgb(20, 20, 24) };
                draw_keycap(hdc, x, y, cap_w, cap_h, &text, bg_color, fg_color);
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_HIDE);
            KillTimer(hwnd, TIMER_TICK);
            PostMessageW(ptr::null_mut(), 0x0012, 0, 0); // WM_QUIT
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn main() {
    unsafe {
        // 【自测入口】--selftest：不装钩子、不建窗口，直接把若干组合的键帽尺寸
        // 打出来（GDI 实测 + 屏幕夹取规则）。用来验证「长组合不再被裁」这条修复，
        // 不需要人肉按键截图。输出用 UTF-8 写文件，避开 windows 子系统无控制台。
        if std::env::args().any(|a| a == "--selftest") {
            G_FONT_SIZE = 28;
            let sw = GetSystemMetrics(SM_CXSCREEN);
            let mut out = String::new();
            for t in [
                "A", "F1", "Esc", "Ctrl + C", "Shift + A", "PageDown",
                "Ctrl + Alt + Del", "Ctrl + Alt + Shift + Space",
                "Ctrl + Alt + Shift + Win + PageDown + Insert",
            ] {
                let (cw, ch) = keycap_size(t);
                let tw = measure_key_text(t);
                let pad = 28;
                let fits = tw <= cw - 12;
                out.push_str(&format!(
                    "{:<48} 文本宽={:>4}px 键帽={}x{} 窗口={}x{} 容纳={}\n",
                    t, tw, cw, ch, cw + 24, ch + 24, fits
                ));
            }
            out.push_str(&format!("屏幕宽={}px（键帽上限=屏宽-40）\n", sw));
            let _ = std::fs::write("keyviz_selftest.txt", out);
            return;
        }

        // 单实例
        let mutex_name = w("Local\\DadaKeyviz");
        let _m = CreateMutexW(ptr::null(), 1, mutex_name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        if !keyviz_enabled() {
            return;
        }

        // 读取外观/行为配置
        G_DURATION = reg_dword("KeyvizDurationMs", SHOW_MS as i32).max(300).min(5000) as UINT;
        G_OPACITY = reg_dword("KeyvizOpacity", 234).max(20).min(255) as BYTE;
        G_FONT_SIZE = reg_dword("KeyvizFontSize", 28).max(14).min(72) as c_int;
        G_BG_DARK = if reg_dword("KeyvizBg", 0) == 1 { 0 } else { 1 };
        G_TEXT_WHITE = if reg_dword("KeyvizText", 0) == 1 { 0 } else { 1 };
        G_POSITION = reg_dword("KeyvizPosition", 0);
        G_MOUSE_TRACK = if reg_dword("KeyvizMouseTrack", 0) == 1 { 1 } else { 0 };
        G_ANIM_MODE = reg_dword("KeyvizAnim", 1).clamp(0, 1);
        G_FILTER = if reg_dword("KeyvizFilter", 0) == 1 { 1 } else { 0 };
        G_FILTER_MODE = reg_dword("KeyvizFilterMode", 0).clamp(0, 2);
        G_KEYCAP = reg_dword("KeyvizKeycap", 0).clamp(0, 3);
        G_INDICATOR_SIZE = reg_dword("KeyvizIndicatorSize", 50).clamp(24, 100);
        G_MOUSE_FOLLOW = if reg_dword("KeyvizMouseFollow", 0) == 1 { 1 } else { 0 };

        // 注册窗口类
        let class_name = w("DadaKeyvizBubble");
        let cursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        let mut wc: WNDCLASSW = WNDCLASSW {
            style: 0,
            lpfnWndProc: wnd_proc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: ptr::null_mut(),
            hIcon: ptr::null_mut(),
            hCursor: cursor,
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        RegisterClassW(&wc);

        // 位置计算（360x84）
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        let (x, y) = match G_POSITION {
            1 => ((sw - BUBBLE_W) / 2, 40),                    // 顶部居中
            2 => (20, sh - BUBBLE_H - 120),                    // 左下
            3 => (sw - BUBBLE_W - 20, sh - BUBBLE_H - 120),    // 右下
            4 => (20, 40),                                     // 左上
            5 => (sw - BUBBLE_W - 20, 40),                     // 右上
            _ => ((sw - BUBBLE_W) / 2, sh - BUBBLE_H - 120),   // 底部居中
        };

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            class_name.as_ptr(),
            w("").as_ptr(),
            WS_POPUP,
            x,
            y,
            BUBBLE_W,
            BUBBLE_H,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
        if hwnd.is_null() {
            return;
        }
        G_HWND = hwnd;
        SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA);

        // 安装钩子（WH_KEYBOARD_LL 全局，hMod 可为 null）
        G_HOOK = SetWindowsHookExW(WH_KEYBOARD_LL, hook_proc, ptr::null_mut(), 0);
        // 鼠标跟踪钩子
        if G_MOUSE_TRACK != 0 {
            G_HOOK_MOUSE = SetWindowsHookExW(WH_MOUSE_LL, mouse_hook_proc, ptr::null_mut(), 0);
        }

        let mut msg: MSG = mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        if !G_HOOK.is_null() {
            UnhookWindowsHookEx(G_HOOK);
        }
        if !G_HOOK_MOUSE.is_null() {
            UnhookWindowsHookEx(G_HOOK_MOUSE);
        }
    }
}
