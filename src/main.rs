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
use ime_core::vault::VaultService;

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
/// SystemTime::now() 返回 UTC，需加 8 小时得到中国标准时间（无夏令时）
fn format_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        + 8 * 3600;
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

    // 端口探测：默认 15986/15987（避开 Windows 动态保留区间 9736-10262 等），
    // 被保留/占用时自动 +1 重试并写回注册表，彻底解决"ime-core 离线"。
    #[cfg(windows)]
    let ws_port = pick_port("DadaCoreWsPort", 15986);
    #[cfg(not(windows))]
    let ws_port: u16 = 15986;
    #[cfg(windows)]
    let http_port = pick_port("ClipboardSyncPort", 15987);
    #[cfg(not(windows))]
    let http_port: u16 = 15987;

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
            log::info!("Starting WebSocket server on port {}...", ws_port);
            if let Err(e) = ime_core::server::run_server(engine_ws, ws_port).await {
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
    // ws_port 用于本地输入引擎 WebSocket；http_port 用于局域网剪贴板/AI 同步
    // persist_dir 与 AI 数据同目录（APPDATA/Rime），存放 dadasync.json（设备身份/配对/主设备标志）
    // 【v215】剪贴板同步开关：ClipboardSyncEnabled=0 时不参与设备发现、不广播/不接收
    // 剪贴板（用户可在设置→剪贴板页关闭；此前开关只写注册表无人读，关了照常同步）。
    // HTTP 服务器本身仍启动（设置界面 API 走 127.0.0.1）。
    #[cfg(windows)]
    let sync_enabled = reg_read_dword("ClipboardSyncEnabled", 1) != 0;
    #[cfg(not(windows))]
    let sync_enabled = true;
    if !sync_enabled {
        log::info!("Clipboard sync disabled by user (ClipboardSyncEnabled=0); LAN sync stays dormant");
    }
    let mut sync_service = SyncService::new(
        &ime_core::sync::default_desktop_device_name(), DeviceType::Windows, ws_port, &ai_data_dir);
    sync_service.set_http_port(http_port);
    let sync_service = Arc::new(sync_service);
    log::info!("Sync service created: device_id={}", sync_service.device_id());

    if sync_enabled {
        // 蓝牙 RFCOMM 同步接入服务（不依赖局域网）
        ime_core::bt_rfcomm::start_server();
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
    }

    let sync_for_http = sync_service.clone();

    // 密码保险箱服务（kdbx 文件落在用户数据目录，随 dadasync 密文通道同步）
    let vault_path = std::path::Path::new(&ai_data_dir).join("vault.kdbx");
    let vault_service = Arc::new(ime_core::vault::VaultService::new(vault_path.clone()));
    log::info!("Vault service created: {}", vault_path.display());

    let vault_for_http = vault_service.clone();
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Runtime::new() {
            Ok(rt) => rt,
            Err(e) => {
                log::error!("Failed to create Tokio runtime for HTTP: {}", e);
                return;
            }
        };
        rt.block_on(async {
            log::info!("Starting HTTP server on port {}...", http_port);
            if let Err(e) = ime_core::http_server::run_http_server(ai_http, config_service, sync_for_http, vault_for_http, http_port).await {
                log::error!("HTTP server error: {}", e);
            }
        });
    });

    // 启动剪贴板监控（每 2 秒轮询，变化时广播到已发现的设备）。
    // 同步开关关闭时不启动：不采集本地剪贴板、不写入对端内容。
    if sync_enabled {
        let sync_for_clipboard = sync_service.clone();
        let vault_for_clipboard = vault_service.clone();
        std::thread::spawn(move || {
            let rt = match tokio::runtime::Runtime::new() {
                Ok(rt) => rt,
                Err(e) => {
                    log::error!("Failed to create Tokio runtime for clipboard: {}", e);
                    return;
                }
            };
            rt.block_on(async {
                monitor_clipboard(sync_for_clipboard, vault_for_clipboard).await;
            });
        });
    }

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
    log::info!("Service running. HTTP API on http://127.0.0.1:{}  |  WebSocket API on ws://127.0.0.1:{}", http_port, ws_port);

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

/// 剪贴板写入使用的隐藏窗口句柄（惰性创建，进程内复用）。
/// Win+V 剪贴板历史服务(cbdhsvc)只记录带有效窗口句柄的 OpenClipboard 写入，
/// 用 HWND(NULL) 或 HWND_MESSAGE 消息窗口写入虽能粘贴但往往不进入历史。
/// 这里创建真实的顶层工具窗口（1×1、移出屏幕、显示但不抢焦点、不进任务栏/Alt-Tab），
/// 作为剪贴板所有者，使写入被 Win+V 历史服务识别。
#[cfg(windows)]
fn clipboard_hwnd() -> windows::Win32::Foundation::HWND {
    use std::sync::OnceLock;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, RegisterClassW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_POPUP, WS_VISIBLE, WNDCLASSW,
    };

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    // HWND 是 *mut c_void，非 Send/Sync，静态里存 isize 再重建
    static HWND_CELL: OnceLock<isize> = OnceLock::new();
    let raw = *HWND_CELL.get_or_init(|| unsafe {
        const CLASS_NAME: &str = "DadaClipboardHiddenWnd";
        let wcs: Vec<u16> = CLASS_NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut wc = WNDCLASSW::default();
        wc.lpfnWndProc = Some(wnd_proc);
        wc.hInstance = GetModuleHandleW(None).unwrap_or_default().into();
        wc.lpszClassName = windows::core::PCWSTR(wcs.as_ptr());
        let _ = RegisterClassW(&wc);
        // 真实顶层窗口：WS_POPUP|WS_VISIBLE，1×1，移出屏幕(-100,-100)，
        // WS_EX_TOOLWINDOW 不进任务栏/Alt-Tab，WS_EX_NOACTIVATE 不抢焦点。
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            windows::core::PCWSTR(wcs.as_ptr()),
            windows::core::PCWSTR(wcs.as_ptr()),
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

/// 读取 Windows 剪贴板文本
#[cfg(windows)]
fn read_clipboard_text() -> Option<String> {
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, OpenClipboard,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    use windows::Win32::Foundation::HGLOBAL;

    unsafe {
        if OpenClipboard(clipboard_hwnd()).is_err() {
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
    use windows::Win32::Foundation::HGLOBAL;

    unsafe {
        if OpenClipboard(clipboard_hwnd()).is_err() {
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

/// 剪贴板文件快速签名（"路径:长度:修改时间;"），仅枚举路径不读内容，
/// 供轮询去重用——剪贴板文件未变化时无需重复读取大文件内容。
#[cfg(windows)]
fn clipboard_files_sig() -> Option<String> {
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows::Win32::System::Ole::CF_HDROP;
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

    unsafe {
        if OpenClipboard(clipboard_hwnd()).is_err() {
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

/// 构建 CF_HDROP 对应的 HGLOBAL（DROPFILES 头 + UTF-16 路径列表），
/// 返回 HANDLE 供 SetClipboardData 使用（所有权移交给剪贴板，失败则释放）。
#[cfg(windows)]
fn build_hdrop_global(paths: &[String]) -> Option<windows::Win32::Foundation::HANDLE> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    if paths.is_empty() {
        return None;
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
        if let Ok(hglobal) = GlobalAlloc(GMEM_MOVEABLE, raw.len()) {
            let ptr = GlobalLock(hglobal);
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(raw.as_ptr(), ptr as *mut u8, raw.len());
                let _ = GlobalUnlock(hglobal);
                return Some(HANDLE(hglobal.0));
            }
        }
    }
    None
}

/// 写入 Windows 剪贴板文件列表（CF_HDROP），便于直接粘贴到资源管理器等应用。
#[cfg(windows)]
fn set_clipboard_files(paths: &[String]) {
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Ole::CF_HDROP;

    if paths.is_empty() {
        return;
    }
    unsafe {
        if OpenClipboard(clipboard_hwnd()).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Some(handle) = build_hdrop_global(paths) {
            let _ = SetClipboardData(CF_HDROP.0 as u32, handle);
        }
        let _ = CloseClipboard();
    }
}

/// 读取 HKCU\Software\Dadashurufa\DadaIME 下 DWORD 值；失败返回默认值
#[cfg(windows)]
fn reg_read_dword(name: &str, default: u32) -> u32 {
    use windows::core::{w, PCWSTR};
    use windows::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD,
    };
    let sub = w!("Software\\Dadashurufa\\DadaIME");
    let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut val: u32 = 0;
    let mut len = std::mem::size_of::<u32>() as u32;
    let ret = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub,
            PCWSTR(wide_name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut val as *mut u32 as *mut _),
            Some(&mut len),
        )
    };
    if ret.0 == 0 { val } else { default }
}

/// 写入 HKCU\Software\Dadashurufa\DadaIME 下 DWORD 值（不存在时自动创建）
#[cfg(windows)]
fn reg_write_dword(name: &str, value: u32) {
    use windows::core::{w, PCWSTR};
    use windows::Win32::System::Registry::{
        RegCreateKeyExW, RegSetValueExW, RegCloseKey, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
        REG_OPTION_NON_VOLATILE, REG_DWORD,
    };
    let sub = w!("Software\\Dadashurufa\\DadaIME");
    let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut key = HKEY::default();
        let ret = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            sub,
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        );
        if ret.is_ok() {
            let data =
                std::slice::from_raw_parts(&value as *const u32 as *const u8, std::mem::size_of::<u32>());
            let _ = RegSetValueExW(key, PCWSTR(wide_name.as_ptr()), 0, REG_DWORD, Some(data));
            let _ = RegCloseKey(key);
        }
    }
}

/// 端口探测：读注册表默认端口 → 尝试绑定（含 +1 重试，最多 20 个）→
/// 成功写回注册表实际端口并返回。规避 Windows 动态保留端口区间（bind 10013）。
#[cfg(windows)]
fn pick_port(reg_name: &str, default: u16) -> u16 {
    let base = reg_read_dword(reg_name, default as u32) as u16;
    for i in 0..20u16 {
        let p = base.saturating_add(i);
        match std::net::TcpListener::bind(("127.0.0.1", p)) {
            Ok(_) => {
                if i != 0 {
                    reg_write_dword(reg_name, p as u32);
                    log::info!("端口 {} 默认 {} 被占用/保留，改用 {} 并写回注册表", reg_name, base, p);
                } else {
                    log::info!("端口 {} 使用 {}（注册表值）", reg_name, p);
                }
                return p;
            }
            Err(e) => {
                log::warn!(
                    "端口 {} 绑定失败: {} (os error {}), 尝试下一个",
                    p,
                    e,
                    e.raw_os_error().unwrap_or(0)
                );
            }
        }
    }
    base
}

/// 读取 HKCU\Software\Dadashurufa\DadaIME 下字符串值；失败返回 None
#[cfg(windows)]
fn reg_read_str(name: &str) -> Option<String> {
    use windows::core::{w, PCWSTR};
    use windows::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ,
    };
    let sub = w!("Software\\Dadashurufa\\DadaIME");
    let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buf = [0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let ret = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub,
            PCWSTR(wide_name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut len),
        )
    };
    if ret.0 == 0 {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    } else {
        None
    }
}

/// 文件/图片接收目录：优先注册表 ClipboardReceiveDir，缺省 %APPDATA%\Rime\transfers
fn receive_dir() -> std::path::PathBuf {
    if let Some(dir) = reg_read_str("ClipboardReceiveDir") {
        let p = std::path::PathBuf::from(dir);
        let _ = std::fs::create_dir_all(&p);
        return p;
    }
    std::env::var("APPDATA")
        .map(|p| std::path::PathBuf::from(p).join("Rime").join("transfers"))
        .unwrap_or_else(|_| std::path::PathBuf::from("transfers"))
}

/// 剪贴板监控：每 2 秒轮询，文本/文件/图片变化时广播到已发现设备
async fn monitor_clipboard(sync_service: Arc<SyncService>, vault_service: Arc<VaultService>) {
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
            let mut rx = sync_service.clipboard_rx.lock().unwrap_or_else(|e| e.into_inner());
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
                // 密码保险箱同步：密文直接导入本地库（需本地已解锁且主密码一致；否则拒绝）
                if kind == "vault" {
                    match vault_service.import_bytes(&payload.data) {
                        Ok(()) => {
                            if let Err(e) = vault_service.save() {
                                log::error!("[VAULT] 同步导入后保存失败: {}", e);
                            } else {
                                log::info!(
                                    "[VAULT] 已从设备 {} 导入并保存密码库 ({} bytes)",
                                    payload.device_id,
                                    size
                                );
                            }
                        }
                        Err(e) => {
                            log::warn!(
                                "[VAULT] 导入对端密文失败（未解锁或主密码不一致）: {}",
                                e
                            );
                        }
                    }
                    continue;
                }
                // 落盘保存（图片/文件均保留一份副本），得到文件路径用于 CF_HDROP
                let dir = receive_dir();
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
                let saved_path = if std::fs::write(&target, &payload.data).is_ok() {
                    log::info!("[SYNC] 负载已保存: {}", target.display());
                    Some(target.to_string_lossy().to_string())
                } else {
                    None
                };
                // 写入 Windows 系统剪贴板（图片=CF_DIB，文件=CF_HDROP）
                #[cfg(windows)]
                {
                    if kind == "image" {
                        match set_clipboard_image(&payload.data, saved_path.as_deref()) {
                            Some(dib_hash) => {
                                last_received_image_hash = Some(dib_hash);
                                log::info!(
                                    "[CLIPBOARD] 已将从设备 {} 收到的图片写入剪贴板 (dib_hash={:016x})",
                                    payload.device_id,
                                    dib_hash
                                );
                            }
                            None => {
                                log::error!(
                                    "[CLIPBOARD] 图片写入剪贴板失败（无法解码或不支持的格式），{} bytes 已落盘 transfers 供取用",
                                    payload.data.len()
                                );
                            }
                        }
                    } else if let Some(path_str) = saved_path {
                        set_clipboard_files(&[path_str]);
                        log::info!(
                            "[CLIPBOARD] 已将从设备 {} 收到的文件写入剪贴板",
                            payload.device_id
                        );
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
                // 文件复制（CF_HDROP，如资源管理器 Ctrl+C 文件）属于本地文件操作，
                // 不参与跨端「剪贴板同步」。剪贴板同步只同步「文本/图片内容」本身。
                // 此时剪贴板通常还带文件名文本(CF_UNICODETEXT)，一并忽略，
                // 避免把"文件名"当作文本广播到其他设备。
                if last_files_sig.as_deref() != Some(sig.as_str()) {
                    last_files_sig = Some(sig);
                    last_text = read_clipboard_text();
                    last_image_hash = None;
                    prev_image_hash = None;
                }
            } else {
            // 一次性凭据剪贴板不参与局域网同步。
            if clipboard_is_sensitive() {
                last_text = None;
                last_image_hash = None;
                prev_image_hash = None;
                continue;
            }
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
    use windows::Win32::Foundation::HANDLE;

    unsafe {
        if OpenClipboard(clipboard_hwnd()).is_err() {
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

/// 敏感凭据专用剪贴板：能正常粘贴，但不进 Win+V 历史、不上云、不参与
/// 哒哒自己的局域网剪贴板同步；45 秒后如果内容没被替换就自动清空。
#[cfg(windows)]
static SENSITIVE_CLIP_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(windows)]
fn sensitive_format_id() -> u32 {
    use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
    let name: Vec<u16> = "DadaSensitiveClipboard"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe { RegisterClipboardFormatW(windows::core::PCWSTR(name.as_ptr())) }
}

#[cfg(windows)]
pub(crate) fn clipboard_is_sensitive() -> bool {
    use windows::Win32::System::DataExchange::IsClipboardFormatAvailable;
    let fmt = sensitive_format_id();
    fmt != 0 && unsafe { IsClipboardFormatAvailable(fmt).is_ok() }
}

#[cfg(windows)]
unsafe fn set_clipboard_dword(format: u32, value: u32) {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::SetClipboardData;
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    if let Ok(hglobal) = GlobalAlloc(GMEM_MOVEABLE, 4) {
        let ptr = GlobalLock(hglobal);
        if !ptr.is_null() {
            *(ptr as *mut u32) = value;
            let _ = GlobalUnlock(hglobal);
            let _ = SetClipboardData(format, HANDLE(hglobal.0));
        }
    }
}

/// 写入一次性凭据。返回 false 表示剪贴板被其他程序占用。
#[cfg(windows)]
pub(crate) fn set_sensitive_clipboard_text(text: &str) -> bool {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::System::Ole::CF_UNICODETEXT;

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
            // 标记为敏感内容，供自己的剪贴板监控跳过。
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
            let generation = SENSITIVE_CLIP_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(45));
                if SENSITIVE_CLIP_GEN.load(std::sync::atomic::Ordering::SeqCst) == generation {
                    clear_sensitive_clipboard();
                }
            });
        }
        text_ok
    }
}

#[cfg(windows)]
pub(crate) fn clear_sensitive_clipboard() {
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard};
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

/// 写入 Windows 剪贴板图片（PNG/JPEG 字节 → CF_DIB，可粘贴到画图/微信等应用）。
/// 同时写入 CF_HDROP 文件项（指向落盘的图片副本），允许在资源管理器/文件夹
/// 直接粘贴为文件（否则"文件夹粘贴没有任何反应"）。
///
/// Win+V 剪贴板历史服务(cbdhsvc)对单条图片有约 4MB 的存储上限：超过上限的
/// DIB 会被**静默丢弃**——仍可立即粘贴，但不进历史。手机高清截图解码后的
/// DIB 动辄 10MB+，这正是"QQ 能粘贴但 Win+V 看不到任何"的根因。这里把 DIB
/// 下采样到 3.6MB 以内，保证图片能进 Win+V 剪贴板历史。
/// 返回写入的 DIB 内容哈希，供防回环比较；失败返回 None。
#[cfg(windows)]
fn set_clipboard_image(png: &[u8], file_path: Option<&str>) -> Option<u64> {
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::System::Ole::{CF_DIB, CF_HDROP};
    use windows::Win32::Foundation::HANDLE;

    let mut img = image::load_from_memory(png).ok()?;
    // Win+V 历史图片上限约 4MB：超限 DIB 被静默丢弃（不进历史，但可立即粘贴）。
    // 按像素总量下采样到 3.6MB 以内，保证图片能进剪贴板历史。
    const MAX_DIB_BYTES: usize = 3_600_000;
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w * h * 4 > MAX_DIB_BYTES {
        let scale = ((MAX_DIB_BYTES / 4) as f64 / (w * h) as f64).sqrt();
        let nw = ((w as f64 * scale) as u32).max(1);
        let nh = ((h as f64 * scale) as u32).max(1);
        img = img.resize(nw, nh, image::imageops::FilterType::Lanczos3);
    }
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width() as i32, rgba.height() as i32);
    let row_size = (w as usize) * 4; // 32 位像素，行天然 4 字节对齐

    // BITMAPINFOHEADER(40) + 自底向上 BGRA 像素数据
    // biHeight 为正 = bottom-up DIB（首行对应图像底行），故像素行必须按 y 从大到小写入；
    // 否则图像会上下颠倒（垂直翻转）。
    let mut dib = Vec::with_capacity(40 + row_size * h as usize);
    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&(w as u32).to_le_bytes()); // biWidth
    dib.extend_from_slice(&(h as u32).to_le_bytes()); // biHeight（正 = 自底向上）
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    dib.extend_from_slice(&(row_size * h as usize).to_le_bytes()); // biSizeImage
    dib.extend_from_slice(&[0u8; 16]); // biXPels/biYPels/biClrUsed/biClrImportant
    let raw = rgba.as_raw(); // 扁平 RGBA 字节序
    for y in (0..h as usize).rev() {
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
        if OpenClipboard(clipboard_hwnd()).is_err() {
            return None;
        }
        let _ = EmptyClipboard();
        // CF_DIB：图片本体（QQ/画图/微信按图片粘贴）
        if let Ok(hglobal) = GlobalAlloc(GMEM_MOVEABLE, dib.len()) {
            let ptr = GlobalLock(hglobal);
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(dib.as_ptr(), ptr as *mut u8, dib.len());
                let _ = GlobalUnlock(hglobal);
                let handle = HANDLE(hglobal.0);
                let _ = SetClipboardData(CF_DIB.0 as u32, handle);
            }
        }
        // 同一会话附带 CF_HDROP 文件项（指向落盘的图片副本）：
        // 允许在资源管理器/文件夹直接粘贴为文件。
        if let Some(path) = file_path {
            if let Some(hdrop) = build_hdrop_global(&[path.to_string()]) {
                let _ = SetClipboardData(CF_HDROP.0 as u32, hdrop);
            }
        }
        let _ = CloseClipboard();
    }
    Some(dib_hash)
}

#[cfg(not(windows))]
fn set_clipboard_image(_png: &[u8], _file_path: Option<&str>) -> Option<u64> {
    None
}


