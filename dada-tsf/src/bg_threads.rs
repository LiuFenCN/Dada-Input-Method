//! 后台线程注册表：DLL 卸载（PROCESS_DETACH）时统一停止所有自建线程。
//!
//! 背景：候选窗线程 / 游戏检测线程是常驻线程，若 DLL 卸载时仍在运行，
//! 线程会执行已释放的代码段 → 0xC0000005 访问违例 → 宿主进程闪退
//! （事件日志表现为 dada_tsf.dll_unloaded 崩溃）。
//!
//! 机制：线程创建时 register(tid, stop, done)；DllMain(PROCESS_DETACH) 调
//! shutdown_all()：置 stop、对消息循环线程 PostThreadMessage(WM_QUIT) 唤醒，
//! 轮询 done（最长 2s），全程不 Join（避免 DllMain loader lock 死锁）。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use windows::Win32::Foundation::WPARAM;
use windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW;

pub struct BgThread {
    pub tid: u32,
    pub stop: Arc<AtomicBool>,
    pub done: Arc<AtomicBool>,
}

static REGISTRY: OnceLock<Mutex<Vec<BgThread>>> = OnceLock::new();

fn registry() -> &'static Mutex<Vec<BgThread>> {
    REGISTRY.get_or_init(|| Mutex::new(Vec::new()))
}

/// 线程启动后立即注册（tid 取当前线程）
pub fn register(stop: Arc<AtomicBool>, done: Arc<AtomicBool>) {
    let tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
    if let Ok(mut r) = registry().lock() {
        r.push(BgThread { tid, stop, done });
    }
}

/// 通知并等待所有后台线程退出（DllMain detach 调用；不 Join，最多等 2s）
pub fn shutdown_all() {
    let Some(m) = REGISTRY.get() else { return };
    let Ok(mut list) = m.try_lock() else { return };
    if list.is_empty() {
        return;
    }
    for t in list.iter() {
        t.stop.store(true, Ordering::SeqCst);
        // 唤醒消息循环（GetMessageW 收到 WM_QUIT 返回 0 → 线程退出）
        unsafe {
            let _ = PostThreadMessageW(t.tid, 0x0012 /* WM_QUIT */, WPARAM(0), windows::Win32::Foundation::LPARAM(0));
        }
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(2000);
    loop {
        let all_done = list.iter().all(|t| t.done.load(Ordering::SeqCst));
        if all_done || std::time::Instant::now() > deadline {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}
