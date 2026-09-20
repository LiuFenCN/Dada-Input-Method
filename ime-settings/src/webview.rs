//! WebView2 宿主：wry 窗口 + 本地 HTTP 页面。
//! 防空白核心：每个进程用独立的 WebView2 用户数据目录（run_{pid}，经 WebContext 注入），
//! 彻底规避历史「共享 EBWebView 目录被残留子进程锁死 → 创建失败 → 空白窗口」问题。

use std::path::{Path, PathBuf};

use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    window::WindowBuilder,
};
use wry::{WebContext, WebViewBuilder};

fn appdata_local() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

/// 当前进程专属 WebView2 用户数据目录：%LOCALAPPDATA%\DadaSettings\run_{pid}
fn unique_user_data_dir() -> PathBuf {
    let base = appdata_local().join("DadaSettings");
    base.join(format!("run_{}", std::process::id()))
}

/// 启动时尽力清理历史 run_* 目录（被残留进程锁定时静默失败，无碍）
fn cleanup_stale_dirs(current: &Path) {
    if let Some(base) = current.parent() {
        if let Ok(entries) = std::fs::read_dir(base) {
            for e in entries.flatten() {
                if e.path() == current {
                    continue;
                }
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with("run_") {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
    }
}

pub fn run(port: u16) -> Result<(), Box<dyn std::error::Error>> {
    let user_data = unique_user_data_dir();
    cleanup_stale_dirs(&user_data);

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("哒哒输入法设置")
        .with_inner_size(LogicalSize::new(880.0, 620.0))
        .with_min_inner_size(LogicalSize::new(880.0, 620.0))
        .build(&event_loop)?;

    let mut web_context = WebContext::new(Some(user_data));
    let _webview = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_url(&format!("http://127.0.0.1:{port}"))
        .with_devtools(true)
        .build(&window)?;

    // tao 0.34 的 run 返回 `!`（事件循环永不返回），无需 ? 与返回值
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            *control_flow = ControlFlow::Exit;
        }
    });
    #[allow(unreachable_code)]
    Ok(())
}
