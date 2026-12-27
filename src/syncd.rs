//! 哒哒输入法 · 同步与保险箱守护进程（dada_sync）
//!
//! 背景：设置程序里「设备配对 / 跨设备剪贴板 / 密码保险箱」三页的 API 都是代理到
//! `127.0.0.1:<ClipboardSyncPort>` 的服务，而这套服务原先只由老架构的 ime-core.exe
//! （依赖已删除的 rime.dll）提供，新架构（dada_engine + 自研 decoder）没带它，
//! 导致这三页静默空转。
//!
//! 本模块把那套服务的**不依赖 RIME 引擎**的部分搬出来，做成独立守护进程：
//!   · SyncService（设备身份/配对/主设备/词库快照/剪贴板广播，mDNS + UDP 信标发现）
//!   · run_http_server（/sync/* 配对与同步、/vault/* 保险箱、/api/* 设置读改）
//!   · 剪贴板监控、词库快照监控
//!
//! 与老 ime-core 的差别：不初始化 RIME 引擎、不跑 WebSocket 输入服务、不守护 WeaselServer。

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::ai::ContextAiService;
use crate::config_api::ConfigService;
use crate::decoder::user_dict::{journal_path, replay_journal, UserDictEntry};
use crate::decoder::UserDict;
use crate::pipe_io::{engine_pipe_name, PipeStream};
use crate::sync::{DeviceType, SyncService};
use crate::tsf_proto::{decode_response, encode_request, TsfRequest};
use crate::vault::VaultService;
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

/// 个人词库文件 + journal 的轻量指纹（只 stat，不读文件内容）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct DictFileStamp {
    yaml_len: u64,
    yaml_mtime: u128,
    journal_len: u64,
    journal_mtime: u128,
}

fn meta_stamp(p: &std::path::Path) -> (u64, u128) {
    match std::fs::metadata(p) {
        Ok(m) => {
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            (m.len(), mtime)
        }
        Err(_) => (0, 0),
    }
}

fn dict_stamp(path: &std::path::Path, jpath: &std::path::Path) -> DictFileStamp {
    let (yaml_len, yaml_mtime) = meta_stamp(path);
    let (journal_len, journal_mtime) = meta_stamp(jpath);
    DictFileStamp { yaml_len, yaml_mtime, journal_len, journal_mtime }
}

/// 通过引擎 IPC 合入对端词库并取回合并后的完整快照。
/// 空 entries = 仅获取当前引擎内存态快照。
/// 引擎不可用时返回 None（调用方回退为文件合并，但会保留 journal）。
fn engine_merge_user_dict(entries: Vec<UserDictEntry>) -> Option<Vec<UserDictEntry>> {
    let mut pipe = PipeStream::connect_name(&engine_pipe_name(), Duration::from_millis(400)).ok()?;
    let _ = pipe.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = pipe.set_write_timeout(Some(Duration::from_secs(5)));
    let frame = encode_request(&TsfRequest::MergeUserDict { entries });
    if pipe.write_all(&frame).is_err() {
        return None;
    }
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 16384];
    loop {
        if let Some((resp, _)) = decode_response(&buf) {
            return Some(resp.user_dict_snapshot);
        }
        if buf.len() > 128 * 1024 * 1024 {
            log::warn!("[SYNC] 引擎词库快照过大，放弃本次读取");
            return None;
        }
        match pipe.read(&mut tmp) {
            Ok(0) => return None,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(e) => {
                log::warn!("[SYNC] 读取引擎词库响应失败: {}", e);
                return None;
            }
        }
    }
}

/// 从磁盘读取个人词库并回放 journal（引擎不可用时的回退）。
fn load_disk_user_dict(path: &std::path::Path) -> UserDict {
    let mut ud = UserDict::from_file(path);
    let jp = journal_path(path);
    let _ = replay_journal(&jp, &mut ud);
    ud
}

/// 回退路径：磁盘合并对端词条（基于 yaml + journal 的并集，避免丢 journal 中尚未落盘的本地新词）。
fn merge_dict_on_disk(path: &std::path::Path, entries: &[UserDictEntry]) -> Result<usize, String> {
    let mut ud = load_disk_user_dict(path);
    let changed = ud.merge_entries(entries);
    if changed > 0 {
        ud.save(path).map_err(|e| e.to_string())?;
    }
    Ok(changed)
}

/// 词库/自学习跨端同步（每 2 秒轮询）：
/// 1) 接收对端快照 → 通过引擎（内存唯一真源）合并并落盘；引擎不可用才回退为 yaml+journal 合并；
/// 2) 本地 yaml/journal 指纹变化或新设备配对 → 从引擎取完整快照并广播给已配对设备。
/// 这样不会出现「dada_sync 写文件被引擎内存旧态覆盖」或「journal 新学词被合并写盘删掉」的丢词问题。
async fn monitor_user_dict(sync_service: Arc<SyncService>) {
    let path = user_dict_path();
    let jpath = journal_path(&path);
    let mut last_broadcast_hash: Option<String> = None;
    let mut last_stamp = dict_stamp(&path, &jpath);
    let mut last_paired_count = 0usize;
    // 打字期间 journal 指纹变化很频繁：本地变更广播至少间隔 20 秒，
    // 避免每 2 秒向引擎要一次全量快照（数 MB JSON）并与解码锁争用。
    let mut last_broadcast_at: Option<std::time::Instant> = None;

    loop {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;

        // 1) 取出所有对端词库快照（FIFO 队列，多设备并发推送也不丢）
        while let Some((entries, _hash)) = sync_service.take_user_dict() {
            match engine_merge_user_dict(entries.clone()) {
                Some(snapshot) => {
                    let hash = UserDict::user_dict_hash(&snapshot);
                    log::info!("[SYNC] 引擎已合并对端词库，当前快照 {} 条目", snapshot.len());
                    last_broadcast_hash = Some(hash);
                }
                None => match merge_dict_on_disk(&path, &entries) {
                    Ok(changed) => {
                        let snapshot = load_disk_user_dict(&path).to_sync_entries();
                        let hash = UserDict::user_dict_hash(&snapshot);
                        log::info!(
                            "[SYNC] 引擎不可用，回退磁盘合并对端词库: {} 条目变更，当前 {} 条目",
                            changed,
                            snapshot.len()
                        );
                        last_broadcast_hash = Some(hash);
                    }
                    Err(e) => log::warn!("[SYNC] 合并对端词库失败: {}", e),
                },
            }
            last_stamp = dict_stamp(&path, &jpath);
        }

        // 2) 本地词库有变化（或新设备刚配对）→ 广播给已配对设备
        let paired_count = sync_service.get_paired().len();
        if paired_count == 0 {
            last_paired_count = 0;
            continue;
        }
        let stamp = dict_stamp(&path, &jpath);
        let newly_paired = paired_count != last_paired_count;
        last_paired_count = paired_count;
        if !newly_paired && last_broadcast_hash.is_some() && stamp == last_stamp {
            continue;
        }
        if !newly_paired && last_broadcast_at.map_or(false, |t| t.elapsed() < Duration::from_secs(20)) {
            continue;
        }
        last_stamp = stamp;

        // 优先向引擎取完整快照（含尚未落盘的 journal 新词）；引擎不可用再读磁盘并回放 journal
        let snapshot = engine_merge_user_dict(Vec::new())
            .unwrap_or_else(|| load_disk_user_dict(&path).to_sync_entries());
        let hash = UserDict::user_dict_hash(&snapshot);
        let same_as_last = last_broadcast_hash.as_deref() == Some(hash.as_str());
        last_broadcast_hash = Some(hash);
        if snapshot.is_empty() || (same_as_last && !newly_paired) {
            continue;
        }
        last_broadcast_at = Some(std::time::Instant::now());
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


// ---------------------------------------------------------------------------
// 守护进程入口
// ---------------------------------------------------------------------------

/// 安装目录 = 当前 exe 所在目录（部署为 <安装目录>\dada_sync.exe）
fn install_data_dir() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("data")
}

fn user_dict_path() -> std::path::PathBuf {
    install_data_dir().join("user_dict.yaml")
}

/// 启动同步/保险箱守护进程。阻塞运行，直到进程被杀。
pub fn run() {
    init_logger();

    // 单实例守卫：watchdog / 开机自启可能重复拉起，重复实例直接退出。
    #[cfg(windows)]
    let _single_instance_mutex = unsafe {
        use windows::core::w;
        use windows::Win32::System::Threading::CreateMutexW;
        const ERROR_ALREADY_EXISTS: i32 = 183;
        match CreateMutexW(None, true, w!("DadaIME_Sync_SingleInstance")) {
            Ok(m) => {
                if std::io::Error::last_os_error().raw_os_error() == Some(ERROR_ALREADY_EXISTS) {
                    log::warn!("另一 dada_sync 实例已在运行，本实例退出");
                    return;
                }
                Some(m)
            }
            Err(e) => {
                log::error!("创建单实例互斥失败（继续运行）: {}", e);
                None
            }
        }
    };

    let data_dir = install_data_dir();
    let _ = std::fs::create_dir_all(&data_dir);
    let dir_str = data_dir.to_string_lossy().to_string();
    log::info!("dada_sync starting, data dir = {}", dir_str);

    let ws_port = pick_port("DadaCoreWsPort", 15986);
    let http_port = pick_port("ClipboardSyncPort", 15987);
    let sync_enabled = reg_read_dword("ClipboardSyncEnabled", 1) != 0;

    let mut sync_service = SyncService::new(
        &crate::sync::default_desktop_device_name(), DeviceType::Windows, ws_port, &dir_str);
    sync_service.set_http_port(http_port);
    let sync_service = Arc::new(sync_service);
    log::info!(
        "sync service ready: device_id={} http_port={} sync_enabled={}",
        sync_service.device_id(),
        http_port,
        sync_enabled
    );

    if sync_enabled {
        crate::bt_rfcomm::start_server();
        match sync_service.start_mdns() {
            Ok(()) => log::info!("mDNS discovery started"),
            Err(e) => log::warn!("mDNS start failed (non-fatal): {}", e),
        }
        match sync_service.start_beacon() {
            Ok(()) => log::info!("UDP beacon started"),
            Err(e) => log::warn!("UDP beacon start failed (non-fatal): {}", e),
        }
    } else {
        log::info!("剪贴板同步已关闭（ClipboardSyncEnabled=0），仅保留本机设置 API");
    }

    // 密码保险箱：文件与新架构设置页共用 data\vault.kdbx
    let vault_path = data_dir.join("vault.kdbx");
    let vault_service = Arc::new(VaultService::new(vault_path.clone()));
    log::info!("vault service ready: {}", vault_path.display());

    let ai_service: Arc<dyn crate::ai::AiService> = Arc::new(ContextAiService::new(&dir_str));
    let deployer = find_weasel_deployer();
    let config_service = Arc::new(ConfigService::new(&dir_str, &deployer));

    // /sync/*（配对/剪贴板/词库）+ /vault/*（保险箱）+ /api/*（设置读改）
    let sync_for_http = sync_service.clone();
    let vault_for_http = vault_service.clone();
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Runtime::new() {
            Ok(rt) => rt,
            Err(e) => {
                log::error!("Failed to create Tokio runtime for HTTP: {}", e);
                return;
            }
        };
        rt.block_on(async move {
            log::info!("HTTP server listening on 0.0.0.0:{}", http_port);
            if let Err(e) = crate::http_server::run_http_server(
                ai_service,
                config_service,
                sync_for_http,
                vault_for_http,
                http_port,
            )
            .await
            {
                log::error!("HTTP server error: {}", e);
            }
        });
    });

    // 剪贴板监控（文本/图片/文件，含保险箱密文导入）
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

    // 词库/自学习快照同步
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

    log::info!("dada_sync ready (headless)");
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}