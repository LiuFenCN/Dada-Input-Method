//! WebView2 宿主：wry 窗口 + 本地 HTTP 页面。
//!
//! 【v388 启动/关闭提速】
//! · 用户数据目录改为固定 `%LOCALAPPDATA%\DadaSettings\profile`：WebView2 复用已有缓存和
//!   浏览器进程环境，二次打开不再每次重建整个 EBWebView 目录（这是此前启动慢的大头）。
//!   只有固定目录被残留进程锁死、初始化失败时，才退回本次进程专属的 `run_{pid}` 目录。
//! · 历史 `run_*` 目录改为后台延迟清理，不阻塞窗口显示。
//! · 窗口先以隐藏状态创建并设置主题底色，WebView 初始化完成后再显示，减少白屏闪烁。
//! · 关闭时隐藏窗口后立即退出进程，跳过 WebView2 子进程的同步析构，关闭几乎即时。

use std::path::{Path, PathBuf};
use std::time::Duration;

use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    window::{Theme, WindowBuilder},
};
use wry::{WebContext, WebViewBuilder};

fn appdata_local() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

/// 固定的 WebView2 用户数据目录：%LOCALAPPDATA%\DadaSettings\profile
fn profile_dir() -> PathBuf {
    appdata_local().join("DadaSettings").join("profile")
}

/// 备用：当前进程专属 WebView2 用户数据目录：%LOCALAPPDATA%\DadaSettings\run_{pid}
fn unique_user_data_dir() -> PathBuf {
    let base = appdata_local().join("DadaSettings");
    base.join(format!("run_{}", std::process::id()))
}

/// 后台清理历史 run_* 目录（被残留进程锁定时静默失败，无碍）
fn spawn_cleanup_stale_dirs(keep: Option<PathBuf>) {
    let Some(base) = profile_dir().parent().map(Path::to_path_buf) else {
        return;
    };
    std::thread::spawn(move || {
        // 延后执行：不和窗口首帧抢磁盘 IO
        std::thread::sleep(Duration::from_millis(1800));
        let Ok(entries) = std::fs::read_dir(&base) else {
            return;
        };
        for e in entries.flatten() {
            if keep.as_deref() == Some(e.path().as_path()) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("run_") {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    });
}

pub fn run(port: u16) -> Result<(), Box<dyn std::error::Error>> {
    let dark = crate::config::initial_dark();
    let user_data = profile_dir();
    let _ = std::fs::create_dir_all(&user_data);

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("哒哒输入法设置")
        .with_inner_size(LogicalSize::new(880.0, 620.0))
        .with_min_inner_size(LogicalSize::new(880.0, 620.0))
        .with_visible(false)
        .with_theme(Some(if dark { Theme::Dark } else { Theme::Light }))
        .build(&event_loop)?;

    let devtools = cfg!(debug_assertions)
        || std::env::var("DADA_SETTINGS_DEVTOOLS")
            .map(|v| v == "1")
            .unwrap_or(false);
    let url = format!(
        "http://127.0.0.1:{port}/?theme={}",
        if dark { "dark" } else { "light" }
    );
    // 与前端首屏底色一致，WebView 首帧前不会闪白
    let bg = if dark {
        (28, 28, 30, 255)
    } else {
        (245, 245, 247, 255)
    };

    let mut web_context = WebContext::new(Some(user_data));
    let mut webview = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_url(&url)
        .with_devtools(devtools)
        .with_background_color(bg)
        .build(&window)
        .ok();

    let mut fallback_dir: Option<PathBuf> = None;
    if webview.is_none() {
        // 固定 profile 被旧的 WebView2 残留进程锁死：退回本次进程专属目录，保证不空白
        let fb = unique_user_data_dir();
        let _ = std::fs::create_dir_all(&fb);
        let mut ctx = WebContext::new(Some(fb.clone()));
        let built = WebViewBuilder::new_with_web_context(&mut ctx)
            .with_url(&url)
            .with_devtools(devtools)
            .with_background_color(bg)
            .build(&window)
            .map_err(|e| format!("WebView2 初始化失败: {e}"))?;
        fallback_dir = Some(fb);
        webview = Some(built);
    }
    let _webview = webview.ok_or("WebView2 初始化失败")?;

    spawn_cleanup_stale_dirs(fallback_dir);
    window.set_visible(true);

    // tao 0.34 的 run 返回 `!`（事件循环永不返回），无需 ? 与返回值
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            // 先把窗口藏掉（用户立即感知关闭），再直接结束进程跳过 WebView2 同步析构。
            // 所有配置写入都在点击前的 HTTP 请求内同步完成，不会丢数据。
            window.set_visible(false);
            std::process::exit(0);
        }
    });
    #[allow(unreachable_code)]
    Ok(())
}