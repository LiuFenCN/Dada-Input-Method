//! Dadashurufa IME Core Service
//! Windows 后台进程：RIME 引擎 + WebSocket API + 系统托盘
#![windows_subsystem = "windows"]

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use ime_core::ai::ContextAiService;
use ime_core::config_api::ConfigService;
use ime_core::decoder::UserDict;
use ime_core::engine::{EngineConfig, InputEngine};
use ime_core::sync::{SyncService, DeviceType};

/// 文件日志器（无控制台子系统，日志写入文件）
struct FileLogger {
    file: Mutex<File>,
}
impl log::Log for FileLogger {
    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!(
            "{} [{}] {}\n",
            format_timestamp(),
            record.level(),
            record.args()
        );
        if let Ok(mut f) = self.file.lock() {
            let _ = f.write_all(line.as_bytes());
            let _ = f.flush();
        }
    }
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn flush(&self) {}
}

/// 本地时间戳格式化（无 chrono 依赖，Howard Hinnant 算法）
fn format_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let h = rem / 3600;
    let m = (rem % 3600) / 60;
    let s = rem % 60;

    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as i64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        year, month, d, h, m, s
    )
}

/// 初始化文件日志器
fn init_logger() {
    let log_dir = std::env::var("APPDATA")
        .map(|p| std::path::PathBuf::from(p).join("Rime"))
        .unwrap_or_else(|_| std::path::PathBuf::from("."));
    let _ = std::fs::create_dir_all(&log_dir);
    let log_path = log_dir.join("ime-core.log");
    let log_file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path);
    match log_file {
        Ok(f) => {
            let _ = log::set_boxed_logger(Box::new(FileLogger {
                file: Mutex::new(f),
            }));
            log::set_max_level(log::LevelFilter::Info);
            eprintln!("Logging to {}", log_path.display());
        }
        Err(e) => {
            eprintln!("Failed to open log file {}: {}", log_path.display(), e);
        }
    }
}

fn main() {
    init_logger();

    // 单实例守卫：仅允许一个 ime-core 进程。
    // watchdog / 开机自启 / start_service.bat 可能重复拉起，重复实例检测到互斥后自动退出。
    #[cfg(windows)]
    let _single_instance_mutex = {
        use windows::core::w;
        use windows::Win32::System::Threading::CreateMutexW;
        const ERROR_ALREADY_EXISTS: i32 = 183;
        unsafe {
            match CreateMutexW(None, true, w!("DadaIME_Core_SingleInstance")) {
                Ok(m) => {
                    let already = std::io::Error::last_os_error().raw_os_error()
                        == Some(ERROR_ALREADY_EXISTS);
                    if already {
                        log::warn!("另一 ime-core 实例已在运行，本实例退出");
                        std::process::exit(0);
                    }
                    // 保持句柄打开直到进程退出（HANDLE 为 Copy 类型，无 RAII 自动关闭）
                    Some(m)
                }
                Err(e) => {
                    log::error!("创建单实例互斥失败（继续运行）: {}", e);
                    None
                }
            }
        }
    };

    log::info!(
        "Starting Dadashurufa IME Core Service v{}",
        env!("CARGO_PKG_VERSION")
    );

    // 初始化 RIME 引擎
    let config = EngineConfig::default();
    log::info!("Shared data dir: {}", config.shared_data_dir);
    log::info!("User data dir: {}", config.user_data_dir);

    // 创建上下文 AI 重排服务（数据存放在用户词库目录）
    let ai_data_dir = config.user_data_dir.clone();
    let ai_service: Arc<dyn ime_core::ai::AiService> = Arc::new(ContextAiService::new(&ai_data_dir));
    log::info!("Context AI service initialized (data: {})", ai_data_dir);

    let mut engine = match InputEngine::new(config) {
        Ok(e) => e,
        Err(e) => {
            log::error!("Failed to create RIME engine: {}", e);
            log::error!("Make sure rime.dll is in lib/ or weasel/output/ directory");
            std::process::exit(1);
        }
    };

    // 挂载 AI 重排服务到引擎
    engine = engine.with_ai_service(ai_service.clone());

    if let Err(e) = engine.initialize() {
        log::error!("Failed to initialize RIME engine: {}", e);
        std::process::exit(1);
    }

    log::info!("RIME version: {}", engine.version());
    log::info!("Engine initialized successfully");

    let engine = Arc::new(Mutex::new(engine));

    // 启动 WebSocket 服务器（后台线程）
    let engine_ws = engine.clone();
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Runtime::new() {
            Ok(rt) => rt,
            Err(e) => {
                log::error!("Failed to create Tokio runtime: {}", e);
                return;
            }
        };
        rt.block_on(async {
            log::info!("Starting WebSocket server on port 9876...");
            if let Err(e) = ime_core::server::run_server(engine_ws, 9876).await {
                log::error!("WebSocket server error: {}", e);
            }
        });
    });

    // 启动 HTTP 服务器（供 WeaselServer C++ 与 React 设置界面调用）
    let ai_http = ai_service.clone();
    let deployer_path = find_weasel_deployer();
    log::info!("WeaselDeployer path: {}", deployer_path);
    let config_service = Arc::new(ConfigService::new(&ai_data_dir, &deployer_path));

    // 创建 LAN 同步服务（mDNS 发现 + 设备同步）
    // ws_port=9876 用于本地输入引擎 WebSocket；http_port=9877 用于局域网剪贴板/AI 同步
    // persist_dir 与 AI 数据同目录（APPDATA/Rime），存放 dadasync.json（设备身份/配对/主设备标志）
    let mut sync_service = SyncService::new("DadaIME-Windows", DeviceType::Windows, 9876, &ai_data_dir);
    sync_service.set_http_port(9877);
    let sync_service = Arc::new(sync_service);
    log::info!("Sync service created: device_id={}", sync_service.device_id());

    // 启动 mDNS 服务注册和设备发现
    match sync_service.start_mdns() {
        Ok(()) => log::info!("mDNS discovery started"),
        Err(e) => log::warn!("mDNS start failed (non-fatal): {}", e),
    }

    // 启动 UDP 信标（发现兜底，与 mDNS 互补；Android 上 mDNS 常失效，信标是主发现通道）
    match sync_service.start_beacon() {
        Ok(()) => log::info!("UDP beacon started"),
        Err(e) => log::warn!("UDP beacon start failed (non-fatal): {}", e),
    }

    let sync_for_http = sync_service.clone();
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Runtime::new() {
            Ok(rt) => rt,
            Err(e) => {
                log::error!("Failed to create Tokio runtime for HTTP: {}", e);
                return;
            }
        };
        rt.block_on(async {
            log::info!("Starting HTTP server on port 9877...");
            if let Err(e) = ime_core::http_server::run_http_server(ai_http, config_service, sync_for_http, 9877).await {
                log::error!("HTTP server error: {}", e);
            }
        });
    });

    // 启动剪贴板监控（每 2 秒轮询，变化时广播到已发现的设备）
    let sync_for_clipboard = sync_service.clone();
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Runtime::new() {
            Ok(rt) => rt,
            Err(e) => {
                log::error!("Failed to create Tokio runtime for clipboard: {}", e);
                return;
            }
        };
        rt.block_on(async {
            monitor_clipboard(sync_for_clipboard).await;
        });
    });

    // 启动词库/自学习同步监控（每 2 秒：合并对端快照落盘 + 广播本地快照）。
    // 打字发生在 WeaselServer 的 ime_core.dll（写 <APPDATA>\DadaIME\user_dict.txt），
    // 本进程持 SyncService 做跨端桥：文件变更 → 广播；收到对端 → 合并写回 → DLL 按 mtime 热重载。
    let sync_for_user_dict = sync_service.clone();
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Runtime::new() {
            Ok(rt) => rt,
            Err(e) => {
                log::error!("Failed to create Tokio runtime for user_dict: {}", e);
                return;
            }
        };
        rt.block_on(async {
            monitor_user_dict(sync_for_user_dict).await;
        });
    });

    // 核心服务不显示托盘图标（避免与WeaselServer托盘重复，用户仅需一个输入法图标）
    // 通过命名管道 / HTTP API 接收 WeaselServer 的退出指令，无UI时长期后台运行
    log::info!("Running ime-core in HEADLESS mode (no tray icon, background service)");
    log::info!("Service running. HTTP API on http://127.0.0.1:9877  |  WebSocket API on ws://127.0.0.1:9876");

    // 【哒哒输入法】watchdog：守护 WeaselServer.exe，缺失则从 exe 同目录拉起。
    // 防止输入法服务意外退出导致“打不出中文”；与 TSF 端 start_service.bat 自愈互补。
    #[cfg(windows)]
    {
        std::thread::spawn(|| {
            use std::process::Command;
            use windows::Win32::Foundation::CloseHandle;
            use windows::Win32::System::Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
                PROCESSENTRY32W,
            };

            fn weasel_running() -> bool {
                unsafe {
                    let snap = match CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
                        Ok(s) => s,
                        Err(_) => return true, // 快照失败时保守处理，不误判为缺失
                    };
                    let mut pe = PROCESSENTRY32W::default();
                    pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
                    let mut found = false;
                    if Process32FirstW(snap, &mut pe).is_ok() {
                        loop {
                            let exe = String::from_utf16_lossy(&pe.szExeFile)
                                .trim_end_matches('\0')
                                .to_lowercase();
                            if exe == "weaselserver.exe" {
                                found = true;
                                break;
                            }
                            if Process32NextW(snap, &mut pe).is_err() {
                                break;
                            }
                        }
                    }
                    let _ = CloseHandle(snap);
                    found
                }
            }

            loop {
                std::thread::sleep(std::time::Duration::from_secs(10));
                if !weasel_running() {
                    if let Ok(exe) = std::env::current_exe() {
                        if let Some(dir) = exe.parent() {
                            let server = dir.join("WeaselServer.exe");
                            if server.exists() {
                                match Command::new(&server).spawn() {
                                    Ok(_) => log::info!(
                                        "[WATCHDOG] WeaselServer.exe 不在运行，已从 {} 拉起",
                                        server.display()
                                    ),
                                    Err(e) => log::error!(
                                        "[WATCHDOG] 拉起 WeaselServer.exe 失败: {}",
                                        e
                                    ),
                                }
                            }
                        }
                    }
                }
            }
        });
    }

    // 无托盘模式：永久睡眠等待，HTTP/WS 线程独立运行
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

/// 查找 WeaselDeployer.exe 路径（用于触发 RIME 重新部署）
fn find_weasel_deployer() -> String {
    let candidates: Vec<std::path::PathBuf> = vec![
        // exe 同目录
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("WeaselDeployer.exe"))),
        // exe 同目录的 weasel/output 子目录
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("weasel").join("output").join("WeaselDeployer.exe"))),
        // 项目开发目录
        Some(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("weasel").join("output").join("WeaselDeployer.exe")),
        // 常见安装路径
        Some(std::path::PathBuf::from(r"C:\Program Files\Rime\weasel-0.17.4\WeaselDeployer.exe")),
    ]
    .into_iter()
    .flatten()
    .collect();

    for c in &candidates {
        if c.exists() {
            return c.display().to_string();
        }
    }
    // 找不到则返回默认（ConfigService.deploy 会报错提示）
    "WeaselDeployer.exe".to_string()
}

/// 读取 Windows 剪贴板文本
#[cfg(windows)]
fn read_clipboard_text() -> Option<String> {
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, OpenClipboard,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    use windows::Win32::Foundation::{HWND, HGLOBAL};

    unsafe {
        if OpenClipboard(HWND(std::ptr::null_mut())).is_err() {
            return None;
        }

        let result = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
            // GetClipboardData 返回 HANDLE，转换为 HGLOBAL 供内存 API 使用
            let hglobal = HGLOBAL(handle.0);
            let size = GlobalSize(hglobal);
            if size < 2 {
                return None;
            }
            let ptr = GlobalLock(hglobal);
            if ptr.is_null() {
                return None;
            }
            let wcs_len = size / 2;
            let text = {
                let wcs = std::slice::from_raw_parts(ptr as *const u16, wcs_len);
                let null_pos = wcs.iter().position(|&c| c == 0).unwrap_or(wcs_len);
                String::from_utf16_lossy(&wcs[..null_pos])
            };
            let _ = GlobalUnlock(hglobal);
            Some(text)
        })();

        let _ = CloseClipboard();
        result
    }
}

#[cfg(not(windows))]
fn read_clipboard_text() -> Option<String> {
    None
}

/// 读取 Windows 剪贴板中的图片（CF_DIB），转换为 PNG 字节返回。
/// 返回 (原始 DIB 内容哈希, PNG 字节)。无图片 / 转换失败返回 None。
/// 去重哈希必须基于原始 DIB 字节：PNG 编码即使内容相同也可能有细微字节差异，
/// 对编码结果去重会造成同一图片被重复广播（广播风暴）。
#[cfg(windows)]
fn read_clipboard_image() -> Option<(u64, Vec<u8>)> {
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows::Win32::System::Ole::CF_DIB;
    use windows::Win32::Foundation::{HWND, HGLOBAL};

    unsafe {
        if OpenClipboard(HWND(std::ptr::null_mut())).is_err() {
            return None;
        }
        let result = (|| {
            let handle = GetClipboardData(CF_DIB.0 as u32).ok()?;
            let hglobal = HGLOBAL(handle.0);
            let size = GlobalSize(hglobal);
            if size < 40 {
                return None;
            }
            let ptr = GlobalLock(hglobal);
            if ptr.is_null() {
                return None;
            }
            let dib = std::slice::from_raw_parts(ptr as *const u8, size);
            let dib_hash = fnv1a_bytes(dib);
            let png = dib_to_png(dib);
            let _ = GlobalUnlock(hglobal);
            png.map(|png| (dib_hash, png))
        })();
        let _ = CloseClipboard();
        result
    }
}

/// 将 CF_DIB（BITMAPINFO + 像素数据）包装成标准 BMP 文件，再用 image crate 转成 PNG。
/// 剪贴板 CF_DIB 缺 BITMAPFILEHEADER，补上 14 字节文件头即可被 BMP 解码器识别。
#[cfg(windows)]
fn dib_to_png(dib: &[u8]) -> Option<Vec<u8>> {
    use std::io::Cursor;
    // 前 4 字节为 BITMAPINFOHEADER.biSize
    if dib.len() < 4 {
        return None;
    }
    let bi_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]) as usize;
    if bi_size < 12 || bi_size > dib.len() {
        return None;
    }
    let mut bmp = Vec::with_capacity(14 + dib.len());
    bmp.extend_from_slice(&0x4D42u16.to_le_bytes()); // 'BM'
    bmp.extend_from_slice(&((14 + dib.len()) as u32).to_le_bytes()); // bfSize
    bmp.extend_from_slice(&[0u8; 4]); // bfReserved1/2
    bmp.extend_from_slice(&((14 + bi_size) as u32).to_le_bytes()); // bfOffBits
    bmp.extend_from_slice(dib);
    let img = image::load_from_memory(&bmp).ok()?;
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

#[cfg(not(windows))]
fn read_clipboard_image() -> Option<(u64, Vec<u8>)> {
    None
}

/// 读取 Windows 剪贴板中的文件列表（CF_HDROP，资源管理器复制/剪切产生）。
/// 返回 (文件名, 文件内容) 列表；剪贴板无文件 / 读取失败返回 None。
/// 仅读取常规文件并跳过目录；单个文件超过大小上限（10MB，含 base64 膨胀后
/// 仍小于 HTTP 20MB 限制）则跳过。
#[cfg(windows)]
fn read_clipboard_files() -> Option<Vec<(String, Vec<u8>)>> {
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows::Win32::System::Ole::CF_HDROP;
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
    use windows::Win32::Foundation::HWND;

    const MAX_FILE_SIZE: u64 = 10 * 1024 * 1024;

    unsafe {
        if OpenClipboard(HWND(std::ptr::null_mut())).is_err() {
            return None;
        }
        let result = (|| {
            if !IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() {
                return None;
            }
            let handle = GetClipboardData(CF_HDROP.0 as u32).ok()?;
            let hdrop = HDROP(handle.0);
            let count = DragQueryFileW(hdrop, 0xFFFFFFFF, None);
            if count == 0 {
                return None;
            }
            let mut files = Vec::new();
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None);
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; (len + 1) as usize];
                DragQueryFileW(hdrop, i, Some(&mut buf));
                let path = String::from_utf16_lossy(&buf[..len as usize]);
                let p = std::path::PathBuf::from(&path);
                if !p.is_file() {
                    continue; // 目录不发送
                }
                let Ok(meta) = p.metadata() else { continue };
                if meta.len() > MAX_FILE_SIZE {
                    log::info!("[CLIPBOARD] 文件过大跳过: {} ({} bytes)", path, meta.len());
                    continue;
                }
                let Ok(data) = std::fs::read(&p) else { continue };
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| format!("file_{}", i));
                files.push((name, data));
            }
            if files.is_empty() {
                None
            } else {
                Some(files)
            }
        })();
        let _ = CloseClipboard();
        result
    }
}

#[cfg(not(windows))]
fn read_clipboard_files() -> Option<Vec<(String, Vec<u8>)>> {
    None
}

/// 剪贴板文件快速签名（"路径:长度:修改时间;"），仅枚举路径不读内容，
/// 供轮询去重用——剪贴板文件未变化时无需重复读取大文件内容。
#[cfg(windows)]
fn clipboard_files_sig() -> Option<String> {
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows::Win32::System::Ole::CF_HDROP;
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
    use windows::Win32::Foundation::HWND;

    unsafe {
        if OpenClipboard(HWND(std::ptr::null_mut())).is_err() {
            return None;
        }
        let result = (|| {
            if !IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() {
                return None;
            }
            let handle = GetClipboardData(CF_HDROP.0 as u32).ok()?;
            let hdrop = HDROP(handle.0);
            let count = DragQueryFileW(hdrop, 0xFFFFFFFF, None);
            if count == 0 {
                return None;
            }
            let mut sig = String::new();
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None);
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; (len + 1) as usize];
                DragQueryFileW(hdrop, i, Some(&mut buf));
                let path = String::from_utf16_lossy(&buf[..len as usize]);
                sig.push_str(&path);
                sig.push(':');
                if let Ok(meta) = std::fs::metadata(&path) {
                    sig.push_str(&meta.len().to_string());
                    sig.push(':');
                    if let Ok(modified) = meta.modified() {
                        if let Ok(d) = modified.duration_since(std::time::UNIX_EPOCH) {
                            sig.push_str(&d.as_millis().to_string());
                        }
                    }
                }
                sig.push(';');
            }
            if sig.is_empty() {
                None
            } else {
                Some(sig)
            }
        })();
        let _ = CloseClipboard();
        result
    }
}

#[cfg(not(windows))]
fn clipboard_files_sig() -> Option<String> {
    None
}

/// 写入 Windows 剪贴板文件列表（CF_HDROP），便于直接粘贴到资源管理器等应用。
#[cfg(windows)]
fn set_clipboard_files(paths: &[String]) {
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::System::Ole::CF_HDROP;
    use windows::Win32::Foundation::{HANDLE, HWND};

    if paths.is_empty() {
        return;
    }
    // DROPFILES 头(20 字节) + 各路径 UTF-16（以 \0 分隔）+ 结尾双 \0
    let mut raw: Vec<u8> = Vec::with_capacity(20 + paths.iter().map(|p| p.len() * 2 + 2).sum::<usize>() + 2);
    raw.extend_from_slice(&20u32.to_le_bytes()); // pFiles = 结构偏移 20
    raw.extend_from_slice(&0u32.to_le_bytes()); // pt.x
    raw.extend_from_slice(&0u32.to_le_bytes()); // pt.y
    raw.extend_from_slice(&0u32.to_le_bytes()); // fNC = FALSE
    raw.extend_from_slice(&1u32.to_le_bytes()); // fWide = TRUE（UTF-16）
    for p in paths {
        for u in p.encode_utf16().chain(std::iter::once(0)) {
            raw.extend_from_slice(&u.to_le_bytes());
        }
    }
    raw.extend_from_slice(&[0u8; 2]); // 结尾双 null 的第二个 null

    unsafe {
        if OpenClipboard(HWND(std::ptr::null_mut())).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(hglobal) = GlobalAlloc(GMEM_MOVEABLE, raw.len()) {
            let ptr = GlobalLock(hglobal);
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(raw.as_ptr(), ptr as *mut u8, raw.len());
                let _ = GlobalUnlock(hglobal);
                let _ = SetClipboardData(CF_HDROP.0 as u32, HANDLE(hglobal.0));
            }
        }
        let _ = CloseClipboard();
    }
}

/// 剪贴板监控：每 2 秒轮询，文本/文件/图片变化时广播到已发现设备
async fn monitor_clipboard(sync_service: Arc<SyncService>) {
    let mut last_text: Option<String> = None;
    let mut last_image_hash: Option<u64> = None; // 上次已广播的图片 DIB 哈希
    let mut prev_image_hash: Option<u64> = None; // 上一轮轮询看到的图片 DIB 哈希
    // 上次从局域网设备接收并写入剪贴板的图片 DIB 哈希（用于防回环，不广播回去）
    let mut last_received_image_hash: Option<u64> = None;
    // 上次已广播的文件签名（"名字:长度:…"拼接），文件不变时不重复广播
    let mut last_files_sig: Option<String> = None;

    loop {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;

        // 检查是否有来自其他设备的剪贴板更新
        {
            let mut rx = sync_service.clipboard_rx.lock().unwrap();
            if let Some((text, _ts)) = rx.take() {
                // 来自其他设备的剪贴板，更新本地但不重新广播
                last_text = Some(text.clone());
                last_image_hash = None;
                prev_image_hash = None;
                // 写入系统剪贴板
                #[cfg(windows)]
                {
                    set_clipboard_text(&text);
                }
                log::info!("[CLIPBOARD] 从局域网设备同步剪贴板: {} chars", text.len());
                continue;
            }
        }

        // 检查是否有来自其他设备的图片/文件负载（安卓端复制图片后广播而来）
        {
            if let Some(payload) = sync_service.take_payload() {
                let kind = payload.kind.clone();
                let size = payload.data.len();
                log::info!(
                    "[SYNC] 收到负载: kind={} name={} size={} from={}",
                    kind,
                    payload.name,
                    size,
                    payload.device_id
                );
                if kind == "image" {
                    // 写入 Windows 系统剪贴板，便于直接粘贴（同时记录 DIB 哈希防回环）
                    #[cfg(windows)]
                    {
                        if let Some(dib_hash) = set_clipboard_image(&payload.data) {
                            last_received_image_hash = Some(dib_hash);
                            log::info!(
                                "[CLIPBOARD] 已将从设备 {} 收到的图片写入剪贴板 (dib_hash={:016x})",
                                payload.device_id,
                                dib_hash
                            );
                        }
                    }
                }
                // 落盘保存（图片/文件均保留一份副本）
                let dir = std::env::var("APPDATA")
                    .map(|p| std::path::PathBuf::from(p).join("Rime").join("transfers"))
                    .unwrap_or_else(|_| std::path::PathBuf::from("transfers"));
                let _ = std::fs::create_dir_all(&dir);
                let safe_name: String = payload
                    .name
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                            c
                        } else {
                            '_'
                        }
                    })
                    .collect();
                let target = dir.join(if safe_name.is_empty() {
                    format!("transfer_{}.bin", payload.timestamp)
                } else {
                    safe_name
                });
                if std::fs::write(&target, &payload.data).is_ok() {
                    log::info!("[SYNC] 负载已保存: {}", target.display());
                    // 文件写入剪贴板（CF_HDROP），便于直接粘贴到资源管理器等应用
                    if kind == "file" {
                        #[cfg(windows)]
                        {
                            let path_str = target.to_string_lossy().to_string();
                            set_clipboard_files(&[path_str]);
                            log::info!("[CLIPBOARD] 已将从设备 {} 收到的文件写入剪贴板", payload.device_id);
                        }
                    }
                }
                // 避免把刚写入的剪贴板内容再广播回其他设备
                last_text = None;
                last_image_hash = None;
                prev_image_hash = None;
                // 刚收到的文件已写回剪贴板（CF_HDROP），记录其签名，下一轮
                // 轮询看到它时不会当作"新本地文件"再广播回去（防回环）。
                last_files_sig = clipboard_files_sig();
                continue;
            }
        }

        // 读取本地剪贴板：优先文件（CF_HDROP），其次文本，最后图片
        #[cfg(windows)]
        {
            if let Some(sig) = clipboard_files_sig() {
                // 文件签名未变（同一批文件仍留在剪贴板）→ 不重复广播
                if last_files_sig.as_deref() != Some(sig.as_str()) {
                    last_files_sig = Some(sig);
                    // 文件复制时剪贴板通常同时含文件名文本（CF_UNICODETEXT），
                    // 记录之，避免之后按"文本"再广播一遍文件名。
                    last_text = read_clipboard_text();
                    last_image_hash = None;
                    prev_image_hash = None;
                    if let Some(files) = read_clipboard_files() {
                        for (name, data) in &files {
                            log::info!(
                                "[CLIPBOARD] 本地剪贴板文件: {} ({} bytes) -> 广播",
                                name,
                                data.len()
                            );
                            sync_service
                                .broadcast_payload("file", name, "application/octet-stream", data)
                                .await;
                        }
                    }
                }
            } else {
            let text = read_clipboard_text();
            if let Some(text) = text {
                if text.len() > 0 && text.len() < 1024 * 1024 {
                    // 只在文本变化时广播
                    if last_text.as_deref() != Some(text.as_str()) {
                        last_text = Some(text.clone());
                        last_image_hash = None;
                        prev_image_hash = None;
                        log::debug!("[CLIPBOARD] 本地剪贴板文本变化: {} chars", text.len());

                        // 广播到所有已发现的设备（POST 到各设备 http_port 的 /sync/clipboard）
                        sync_service.broadcast_clipboard(&text).await;
                    }
                }
            } else if let Some((dib_hash, png)) = read_clipboard_image() {
                // 防回环：这张图片是刚从局域网设备接收并写入剪贴板的，不广播回去
                if last_received_image_hash == Some(dib_hash) {
                    last_image_hash = Some(dib_hash);
                    prev_image_hash = Some(dib_hash);
                    log::debug!(
                        "[CLIPBOARD] 图片来自局域网接收，跳过广播 (dib_hash={:016x})",
                        dib_hash
                    );
                } else {
                    // 图片去重：基于原始 DIB 内容哈希（PNG 编码字节可能有差异，不能作为去重依据）。
                    // 且图片需「连续两轮轮询哈希一致」才广播：动态变化的图片（实时预览/截图拖选等）
                    // 永不稳定，从而彻底杜绝广播风暴；静态图片延迟一个轮询周期（2~4s）后同步。
                    let stable = prev_image_hash == Some(dib_hash);
                    prev_image_hash = Some(dib_hash);
                    if stable && last_image_hash != Some(dib_hash) {
                        last_image_hash = Some(dib_hash);
                        last_text = None;
                        let ts = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0);
                        let name = format!("clipboard_{}.png", ts);
                        log::info!(
                            "[CLIPBOARD] 本地剪贴板图片稳定: dib_hash={:016x} {} bytes -> 广播",
                            dib_hash,
                            png.len()
                        );
                        sync_service.broadcast_payload("image", &name, "image/png", &png).await;
                    }
                }
            }
            } // else：无文件时走文本/图片逻辑
        }
    }
}

/// 词库/自学习跨端同步（每 2 秒轮询）：
/// 1) 接收对端快照 → 合并进本地 user_dict.txt（双向对等合并，max 幂等）；
/// 2) 本地 user_dict.txt 被 WeaselServer(ime_core.dll) 打字更新后 → 广播快照给已配对设备。
/// 两端都在打字，合并策略由 UserDict::merge_entries 决定（词频取最大、关联度幂等累计）。
async fn monitor_user_dict(sync_service: Arc<SyncService>) {
    let path = {
        let appdata = std::env::var("APPDATA").unwrap_or_default();
        format!("{}\\DadaIME\\user_dict.txt", appdata)
    };
    // 最近一次广播的快照哈希（内容不变不重复广播；合并落盘后同步为合并结果，避免立刻回播）
    let mut last_broadcast_hash: Option<String> = None;

    loop {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;

        // 1) 接收对端词库快照并合并落盘（DLL 侧按 mtime 热重载，即时生效）
        if let Some((entries, _hash)) = sync_service.take_user_dict() {
            let mut ud = UserDict::from_file(std::path::Path::new(&path));
            let changed = ud.merge_entries(&entries);
            if changed > 0 {
                if let Err(e) = ud.save(std::path::Path::new(&path)) {
                    log::warn!("[SYNC] 合并后写回 user_dict 失败: {}", e);
                } else {
                    log::info!("[SYNC] 合并对端词库落盘: {} 条目变更", changed);
                    // 合并后的本地数据已是两端并集，同步本端广播去重哈希，避免立刻把它再广播回去
                    let merged_hash = UserDict::user_dict_hash(&ud.to_sync_entries());
                    last_broadcast_hash = Some(merged_hash);
                }
            }
        }

        // 2) 本地词库文件有变化（DLL 打字记录）→ 广播给已配对设备
        if sync_service.get_paired().is_empty() {
            continue;
        }
        let ud = UserDict::from_file(std::path::Path::new(&path));
        if ud.is_empty() {
            continue;
        }
        let snapshot = ud.to_sync_entries();
        let hash = UserDict::user_dict_hash(&snapshot);
        if last_broadcast_hash.as_deref() == Some(hash.as_str()) {
            continue;
        }
        last_broadcast_hash = Some(hash);
        sync_service.broadcast_user_dict(&snapshot).await;
    }
}

/// FNV-1a 哈希（图片字节去重）
fn fnv1a_bytes(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// 写入 Windows 剪贴板
#[cfg(windows)]
fn set_clipboard_text(text: &str) {
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    use windows::Win32::Foundation::{HANDLE, HWND};

    unsafe {
        if OpenClipboard(HWND(std::ptr::null_mut())).is_err() {
            return;
        }
        let _ = EmptyClipboard();

        let wcs: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let byte_len = wcs.len() * 2;

        if let Ok(hglobal) = GlobalAlloc(GMEM_MOVEABLE, byte_len) {
            let ptr = GlobalLock(hglobal);
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wcs.as_ptr() as *const u8, ptr as *mut u8, byte_len);
                let _ = GlobalUnlock(hglobal);
                // SetClipboardData 需要 HANDLE，从 HGLOBAL 转换
                let handle = HANDLE(hglobal.0);
                let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, handle);
            }
        }
        let _ = CloseClipboard();
    }
}

/// 写入 Windows 剪贴板图片（PNG 字节 → CF_DIB，可粘贴到画图/微信等应用）。
/// 返回写入的 DIB 内容哈希，供防回环比较；失败返回 None。
#[cfg(windows)]
fn set_clipboard_image(png: &[u8]) -> Option<u64> {
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::System::Ole::CF_DIB;
    use windows::Win32::Foundation::{HANDLE, HWND};

    let img = image::load_from_memory(png).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width() as i32, rgba.height() as i32);
    let row_size = (w as usize) * 4; // 32 位像素，行天然 4 字节对齐

    // BITMAPINFOHEADER(40) + 自顶向下 BGRA 像素数据
    let mut dib = Vec::with_capacity(40 + row_size * h as usize);
    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&(w as u32).to_le_bytes()); // biWidth
    dib.extend_from_slice(&(h as u32).to_le_bytes()); // biHeight（正 = 自顶向下）
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    dib.extend_from_slice(&(row_size * h as usize).to_le_bytes()); // biSizeImage
    dib.extend_from_slice(&[0u8; 16]); // biXPels/biYPels/biClrUsed/biClrImportant
    let raw = rgba.as_raw(); // 扁平 RGBA 字节序
    for y in 0..h as usize {
        for x in 0..w as usize {
            let i = (y * w as usize + x) * 4;
            dib.push(raw[i + 2]); // B
            dib.push(raw[i + 1]); // G
            dib.push(raw[i]); // R
            dib.push(raw[i + 3]); // A
        }
    }
    let dib_hash = fnv1a_bytes(&dib);

    unsafe {
        if OpenClipboard(HWND(std::ptr::null_mut())).is_err() {
            return None;
        }
        let _ = EmptyClipboard();
        if let Ok(hglobal) = GlobalAlloc(GMEM_MOVEABLE, dib.len()) {
            let ptr = GlobalLock(hglobal);
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(dib.as_ptr(), ptr as *mut u8, dib.len());
                let _ = GlobalUnlock(hglobal);
                let handle = HANDLE(hglobal.0);
                let _ = SetClipboardData(CF_DIB.0 as u32, handle);
            }
        }
        let _ = CloseClipboard();
    }
    Some(dib_hash)
}

#[cfg(not(windows))]
fn set_clipboard_image(_png: &[u8]) -> Option<u64> {
    None
}


