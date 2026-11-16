//! 任务栏明暗状态的**跨进程单一事实来源**（v243）。
//!
//! 【为什么需要这个东西】
//! 「中/英」语言栏图标有 `_light`（深字，浅色任务栏用）/ `_dark`（白字，深色任务栏用）
//! 两套，必须按任务栏实际底色挑。判据写在 `dada-tsf/src/config.rs::taskbar_theme()`，
//! 但语言栏按钮是 **msctf 编组到「焦点进程」里的 TIP 实例**画的 —— 也就是说**每个
//! 宿进程各算一遍**。宿进程千奇百怪：AppContainer 沙箱（浏览器内容进程）、受 UIPI
//! 约束的低完整性进程、甚至被第三方"优化工具"动过的会话，都可能出现：
//!
//!   · 读不到 `HKCU\...\Themes\Personalize\SystemUsesLightTheme`（注册表被虚拟化/重定向）
//!   · 连 `GetPixel` 采样任务栏也失败（无桌面访问权）
//!
//! 两者都失败时只能猜 —— 猜错就是用户看到的那种「白天点这个应用是黑图标，点另一个
//! 突然变白」。猜不可靠，所以要有一个**能读到的人**替所有进程读。
//!
//! 【谁是那个"能读到的人"】
//! `dada_engine.exe`：AtLogOn 计划任务、RunLevel=Highest、跑在用户自己的 session，
//! 它读 HKCU 与用户完全一致，也能采样桌面像素。于是让它每几秒检测一次，把结论写进
//! `<安装目录>\data\theme.state`；各宿进程里的 DLL 读这个文件即可。
//!
//! 【设计约束】
//! · **只能有一个写入者**（引擎）。DLL 只读，绝不写 —— 否则又是"双翻转抵消"
//!   那种时好时坏的老坑（见 MEMORY.md「状态量只能有一个写入者」）。
//! · 文件必须**带新鲜度**。引擎挂了/被结束掉以后，旧文件不能永远生效：
//!   `MAX_AGE_SECS` 之外一律视为无效，调用方自行降级。
//! · 原子写：先写 `.tmp` 再 `rename`，避免 DLL 读到写了一半的内容。

use std::path::Path;
use std::time::SystemTime;

/// 状态文件名（落在 `<安装目录>\data\` 下，与 `dada_engine.log` 同目录）。
pub const FILE_NAME: &str = "theme.state";

/// 文件最大可信年龄（秒）。
///
/// 引擎正常时每 3 秒检测、**每 60 秒至少刷新一次** mtime（值没变也刷），所以
/// 300 秒足够容忍「引擎重启 + 系统卡顿」；再久就说明引擎已经不在了，宁可不信任。
pub const MAX_AGE_SECS: u64 = 300;

/// 检测任务栏是否浅色，返回 `(是否浅色, 判据来源)`。
///
/// 顺序：注册表 → 像素采样。都拿不到返回 `None`（调用方自己决定怎么兜底）。
/// 判据来源会写进 `theme.state` 与日志，出问题时一眼看出走的哪条路。
pub fn detect() -> Option<(bool, &'static str)> {
    const PERSONALIZE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
    if let Some(v) = reg_dword_at(PERSONALIZE, "SystemUsesLightTheme") {
        return Some((v != 0, "reg"));
    }
    if let Some(light) = unsafe { taskbar_pixel_light() } {
        return Some((light, "pixel"));
    }
    None
}

/// 把结论写到 `dir/theme.state`（**只允许引擎调用**）。
///
/// 写入格式（三行，方便人工 `type` 查看）：
/// ```text
/// 1                      ← 1=浅色任务栏，0=深色
/// reg                    ← 判据来源
/// 1761xxxxxx             ← unix 秒（仅供人看，新鲜度以 mtime 为准）
/// ```
pub fn publish(dir: &Path, light: bool, src: &str) {
    let body = format!(
        "{}\n{}\n{}\n",
        if light { 1 } else { 0 },
        src,
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    );
    let tmp = dir.join(format!("{FILE_NAME}.tmp"));
    // 先写临时文件再 rename：DLL 可能正在读，绝不能让它看到半截内容。
    if std::fs::write(&tmp, body).is_ok() {
        if std::fs::rename(&tmp, dir.join(FILE_NAME)).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

/// 读引擎下发的结论，返回 `(是否浅色, 判据来源)`；文件缺失/过期/内容坏了都返回 `None`。
pub fn read(dir: &Path) -> Option<(bool, &'static str)> {
    let path = dir.join(FILE_NAME);
    let meta = std::fs::metadata(&path).ok()?;
    let age = meta
        .modified()
        .ok()
        .and_then(|m| SystemTime::now().duration_since(m).ok())
        .map(|d| d.as_secs())
        .unwrap_or(u64::MAX);
    if age > MAX_AGE_SECS {
        return None;
    }
    let body = std::fs::read_to_string(&path).ok()?;
    let first = body.lines().next()?.trim();
    let light = match first {
        "1" | "true" | "light" => true,
        "0" | "false" | "dark" => false,
        _ => return None,
    };
    Some((light, "engine"))
}

/// 读 `HKCU\<subkey>` 下的 DWORD。读不到（键缺失/被封/被重定向）返回 `None`。
fn reg_dword_at(subkey: &str, name: &str) -> Option<u32> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let key: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let val_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut val: u32 = 0;
    let mut len = core::mem::size_of::<u32>() as u32;
    let ret = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(val_name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut val as *mut u32 as *mut _),
            Some(&mut len),
        )
    };
    ret.is_ok().then_some(val)
}

/// 直接采样 `Shell_TrayWnd` 的像素亮度，判断任务栏底色深浅。
///
/// 任务栏自己就在屏幕上，读注册表失效时看它最诚实。取中线上 9 个点求**中位数**
/// （不是均值）：任何一点都可能正好压在图标/文字上，中位数对这种离群点免疫。
unsafe fn taskbar_pixel_light() -> Option<bool> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowRect};
    let cls: Vec<u16> = "Shell_TrayWnd"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let hwnd = unsafe { FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()) }.ok()?;
    if hwnd.is_invalid() {
        return None;
    }
    let mut rc = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rc) }.ok()?;
    let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
    if w <= 8 || h <= 4 {
        return None;
    }
    let hdc = unsafe { GetDC(None) };
    if hdc.is_invalid() {
        return None;
    }
    // 横向只取 45%/55%/65%：避开左侧开始菜单与右侧托盘图标区。
    let mut lumas: Vec<f32> = Vec::new();
    for fy in [h * 3 / 10, h / 2, h * 7 / 10] {
        for fx in [w * 45 / 100, w * 55 / 100, w * 65 / 100] {
            let px = unsafe { GetPixel(hdc, rc.left + fx, rc.top + fy) };
            if px.0 == u32::MAX {
                continue; // CLR_INVALID
            }
            let r = (px.0 & 0xFF) as f32;
            let g = ((px.0 >> 8) & 0xFF) as f32;
            let b = ((px.0 >> 16) & 0xFF) as f32;
            lumas.push(0.299 * r + 0.587 * g + 0.114 * b);
        }
    }
    let _ = unsafe { ReleaseDC(None, hdc) };
    if lumas.is_empty() {
        return None;
    }
    lumas.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
    Some(lumas[lumas.len() / 2] >= 128.0)
}
