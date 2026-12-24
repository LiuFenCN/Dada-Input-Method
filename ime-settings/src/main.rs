//! 哒哒输入法设置（React 壳验证版）
//! 架构：本地 HTTP 服务（静态资源 + JSON API）+ WebView2(wry) 窗口。
//! 前端与后端全部走 127.0.0.1 HTTP，连接确定性，规避历史空白/连不上问题。

// 隐藏控制台窗口（GUI 子系统）
#![windows_subsystem = "windows"]

mod config;
mod httpd;
mod webview;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE,
};

const MUTEX_NAME: &str = "Local\\DadaSettingsShellApp";
const ERROR_ALREADY_EXISTS: u32 = 183;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 已存在实例：把已开的窗口拉到前台
fn activate_existing() {
    let title = wide("哒哒输入法设置");
    unsafe {
        // 首次打开时窗口可能还在初始化，短暂轮询几次避免「点了没反应」
        for _ in 0..40 {
            let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
            if !hwnd.is_null() {
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }
}

fn main() {
    // 解析 --port N（测试用固定端口；缺省随机端口）
    let args: Vec<String> = std::env::args().collect();
    let requested_port: u16 = args
        .windows(2)
        .find(|w| w[0] == "--port")
        .and_then(|w| w[1].parse().ok())
        .unwrap_or(0);

    // 单实例守卫：已存在实例则激活并退出（不杀进程，避免目录损坏）
    let name = wide(MUTEX_NAME);
    let mutex_handle = unsafe {
        let mutex = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
        let existed = GetLastError() == ERROR_ALREADY_EXISTS;
        if existed {
            activate_existing();
            CloseHandle(mutex);
            return;
        }
        mutex
    };

    // 配置路径统一迁移：把旧 data\weasel.custom.yaml 的关键字段合并进
    // %APPDATA%\Rime\weasel.custom.yaml（后端实际读取位置）
    // 放在单实例检查之后：重复点击托盘设置时直接激活窗口，不做多余磁盘读取。
    config::migrate_legacy_custom();

    let port = httpd::start_with_port(requested_port);
    if let Err(e) = webview::run(port) {
        eprintln!("WebView 启动失败: {e}");
        unsafe { CloseHandle(mutex_handle) };
        std::process::exit(1);
    }
    unsafe { CloseHandle(mutex_handle) };
}
