//! 设置注册表 → TSF 壳配置快照
//!
//! 设置程序（ime-settings / DadaSettings）写 HKCU\Software\Dadashurufa\DadaIME。
//! 本模块读成 `UiConfig`，候选窗外观 / 快捷键 / 游戏名单等全部以它为准。

use std::sync::Mutex;

pub const REG_ROOT: &str = "Software\\Dadashurufa\\DadaIME";

/// 在任意 HKCU 子键下读一个 DWORD（`reg_dword` 只认 REG_ROOT，内部工具用）。
fn reg_dword_at(subkey: &str, name: &str) -> Option<u32> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let key: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut val: u32 = 0;
    let mut len = core::mem::size_of::<u32>() as u32;
    let ret = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(wide_name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut val as *mut u32 as *mut _),
            Some(&mut len),
        )
    };
    ret.is_ok().then_some(val)
}

fn reg_dword(name: &str, default: u32) -> u32 {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let root: Vec<u16> = REG_ROOT.encode_utf16().chain(std::iter::once(0)).collect();
    let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut val: u32 = 0;
    let mut len = core::mem::size_of::<u32>() as u32;
    let ret = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(root.as_ptr()),
            PCWSTR(wide_name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut val as *mut u32 as *mut _),
            Some(&mut len),
        )
    };
    if ret.is_ok() {
        val
    } else {
        default
    }
}

/// 【v400】当前双拼键位方案名称（语言栏右键菜单展示用，顺序与设置页 DP_SCHEMES 一致）
pub fn double_pinyin_scheme_name() -> &'static str {
    match reg_dword("DoublePinyinScheme", 0) {
        1 => "自然码",
        2 => "智能ABC",
        3 => "微软双拼",
        4 => "搜狗双拼",
        5 => "紫光双拼",
        6 => "星空双拼",
        7 => "首道双拼",
        _ => "小鹤双拼",
    }
}

fn reg_str(name: &str) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let root: Vec<u16> = REG_ROOT.encode_utf16().chain(std::iter::once(0)).collect();
    let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buf = [0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let ret = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(root.as_ptr()),
            PCWSTR(wide_name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut len),
        )
    };
    if ret.is_ok() {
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

/// ColorData 分号键值串解析结果（值为 COLORREF / 0xRRGGBB）
#[derive(Clone, Debug, Default)]
pub struct Palette {
    pub back: u32,
    pub text: u32,
    pub hilited_back: u32,
    pub hilited_text: u32,
    pub comment_text: u32,
    pub label_text: u32,
    pub border: u32,
    /// 是否解析到任何颜色（否则用默认浅/深色）
    pub any: bool,
}

/// 一次设置快照（每次按键/UI 更新前 refresh，注册表读很便宜）
#[derive(Clone, Debug)]
pub struct UiConfig {
    // 外观
    pub font_face: String,
    /// 字号（磅）。转像素：px = point * 4 / 3，至少 12
    pub font_point: u32,
    pub horizontal: bool,
    pub page_size: usize,
    pub show_comments: bool,
    pub comment_on_top: bool,
    /// 0=下 1=上 2=右 3=左
    pub comment_position: u32,
    pub palette: Palette,
    pub custom_background: String,
    pub corner_image: String,
    pub corner_position: u32,
    pub theme_mode: u32,
    // 快捷键
    pub shortcut_cn_en: bool,
    pub shortcut_full_half: bool,
    pub shortcut_punct: bool,
    pub shortcut_page: bool,
    // 行为
    pub enter_selects: bool,
    pub trad_mode: bool,
    pub quick_translate: bool,
    pub sound_enabled: bool,
    pub sound_wav: String,
    pub game_mode: bool,
    pub game_list: String,
    pub candidate_follow: bool,
    /// 候选窗背景样式：0 纯色 1 毛玻璃 2 流光 3 星点
    pub bg_style: u32,
    /// 【v291 主题框架】玻璃浓度：毛玻璃样式的窗口整体不透明度（0~255，越大越实）。
    /// 注册表 `GlassAlpha` 可调；**不再是代码里的 210 常量** —— 主题参数归主题配置，
    /// 这样设置程序、候选窗读的是同一份值。
    pub glass_alpha: u32,
    /// 【v246】候选窗「无操作后自动收起」延时（ms），默认 2000；0 = 永不自动收起。
    /// 注册表 `CandidateIdleHideMs` 可调。展开态（按 Tab 打开候选网格）不受此限制。
    pub candidate_idle_hide_ms: u64,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            font_face: "Microsoft YaHei UI".into(),
            font_point: 13,
            horizontal: false,
            page_size: 5,
            show_comments: true,
            comment_on_top: false,
            comment_position: 0,
            palette: Palette::default(),
            custom_background: String::new(),
            corner_image: String::new(),
            corner_position: 0,
            theme_mode: 2,
            shortcut_cn_en: true,
            shortcut_full_half: true,
            shortcut_punct: true,
            shortcut_page: true,
            enter_selects: false,
            trad_mode: false,
            quick_translate: true,
            sound_enabled: false,
            sound_wav: String::new(),
            game_mode: true,
            game_list: String::new(),
            candidate_follow: false,
            bg_style: 1,
            glass_alpha: 210,
            candidate_idle_hide_ms: 2000,
        }
    }
}

/// 0xAARRGGBB / 0xRRGGBB → GDI COLORREF(0x00BBGGRR)
fn argb_to_colorref(v: u32) -> u32 {
    let r = (v >> 16) & 0xFF;
    let g = (v >> 8) & 0xFF;
    let b = v & 0xFF;
    (b << 16) | (g << 8) | r
}

/// 解析 ColorData：`key=0xffRRGGBB;...`（设置程序写的是 ARGB，必须转 COLORREF）
fn parse_color_data(s: &str) -> Palette {
    let mut p = Palette::default();
    // 用 Option 区分「未设置」和「设为 0」，候选专用色优先于通用色
    let mut back = None;
    let mut cand_back = None;
    let mut text = None;
    let mut cand_text = None;
    let mut hl_back = None;
    let mut hl_cand_back = None;
    let mut hl_text = None;
    let mut hl_cand_text = None;
    for part in s.split(';') {
        let part = part.trim();
        let Some(eq) = part.find('=') else { continue };
        let key = part[..eq].trim();
        let raw = part[eq + 1..].trim();
        let v = u32::from_str_radix(raw.trim_start_matches("0x").trim_start_matches("0X"), 16)
            .or_else(|_| raw.parse::<u32>())
            .unwrap_or(0);
        let cr = argb_to_colorref(v);
        match key {
            "back_color" => {
                back = Some(cr);
                p.any = true;
            }
            "candidate_back_color" => {
                cand_back = Some(cr);
                p.any = true;
            }
            "text_color" => {
                text = Some(cr);
                p.any = true;
            }
            "candidate_text_color" => {
                cand_text = Some(cr);
                p.any = true;
            }
            "hilited_back_color" => {
                hl_back = Some(cr);
                p.any = true;
            }
            "hilited_candidate_back_color" => {
                hl_cand_back = Some(cr);
                p.any = true;
            }
            "hilited_text_color" => {
                hl_text = Some(cr);
                p.any = true;
            }
            "hilited_candidate_text_color" => {
                hl_cand_text = Some(cr);
                p.any = true;
            }
            "comment_text_color" | "hilited_comment_text_color" => {
                if p.comment_text == 0 {
                    p.comment_text = cr;
                }
            }
            "label_color" | "hilited_label_text_color" => {
                if p.label_text == 0 {
                    p.label_text = cr;
                }
            }
            "border_color" => p.border = cr,
            _ => {}
        }
    }
    // 候选窗优先用 candidate_*，否则回退通用色
    p.back = cand_back.or(back).unwrap_or(0);
    p.text = cand_text.or(text).unwrap_or(0);
    p.hilited_back = hl_cand_back.or(hl_back).unwrap_or(0);
    p.hilited_text = hl_cand_text.or(hl_text).unwrap_or(0);
    // 保底：任何关键色为 0（透明黑）都补默认，避免「文字=背景」只剩高亮可见
    let d = default_palette(is_system_dark());
    if p.back == 0 {
        p.back = d.back;
    }
    if p.text == 0 {
        p.text = d.text;
    }
    if p.hilited_back == 0 {
        p.hilited_back = d.hilited_back;
    }
    if p.hilited_text == 0 {
        p.hilited_text = d.hilited_text;
    }
    if p.comment_text == 0 {
        p.comment_text = d.comment_text;
    }
    if p.label_text == 0 {
        p.label_text = d.label_text;
    }
    if p.border == 0 {
        p.border = d.border;
    }
    p
}

/// 文字与底色对比度太低时强制改为可读色（COLORREF 亮度）
fn ensure_contrast(bg: u32, fg: u32) -> u32 {
    let lum = |c: u32| -> i32 {
        let r = (c & 0xFF) as i32;
        let g = ((c >> 8) & 0xFF) as i32;
        let b = ((c >> 16) & 0xFF) as i32;
        (299 * r + 587 * g + 114 * b) / 1000
    };
    if (lum(bg) - lum(fg)).abs() < 50 {
        if lum(bg) < 128 {
            0x00F0F0F0
        } else {
            0x001A1A1A
        }
    } else {
        fg
    }
}

/// 浅色 / 深色缺省（ColorData 为空或 theme 判定时用）
///
/// 【v202 配色统一】深色缺省高亮原先是 0x3D7EFF（=RGB 61,126,255 系统蓝），
/// 与设置里的品牌青绿和"不要蓝紫"的要求都不搭；缺省色是**没选配色方案时**
/// 的真值来源，所以这里一并改成品牌青绿系（COLORREF 是 0x00BBGGRR）。
fn default_palette(dark: bool) -> Palette {
    if dark {
        Palette {
            back: 0x2B2B2B,
            text: 0xEEEEEE,
            // RGB(23,191,206) 品牌青绿 → COLORREF 0xCEBF17
            hilited_back: 0x00CEBF17,
            // 青绿底偏亮，配深墨字才读得清
            hilited_text: 0x14181A,
            comment_text: 0xAAAAAA,
            label_text: 0x888888,
            border: 0x444444,
            any: true,
        }
    } else {
        Palette {
            back: 0xF2F2F2,
            text: 0x1A1A1A,
            hilited_back: 0xF6823B,
            hilited_text: 0xFFFFFF,
            comment_text: 0x666666,
            label_text: 0x888888,
            border: 0xD0D0D0,
            any: true,
        }
    }
}

/// 本地小时 0–23（系统时区）
fn local_hour() -> f64 {
    local_now().0 / 60.0
}

/// 本地时间：返回（当日分钟数 0..1440，年内第几天 1..366）
fn local_now() -> (f64, u32) {
    // Windows: 用 GetLocalTime 避免 chrono 依赖
    #[repr(C)]
    #[derive(Default)]
    struct SysTime {
        year: u16, month: u16, dow: u16, day: u16,
        hour: u16, minute: u16, second: u16, ms: u16,
    }
    #[allow(non_snake_case)]
    unsafe extern "system" {
        fn GetLocalTime(st: *mut SysTime);
        fn GetSystemTime(st: *mut SysTime);
    }
    let mut st = SysTime::default();
    unsafe { GetLocalTime(&mut st) };
    let local_min = st.hour as f64 * 60.0 + st.minute as f64 + st.second as f64 / 60.0;
    // 年内第几天（闰年感知）：累计前几个月天数 + 当日
    let leap = (st.year % 4 == 0 && st.year % 100 != 0) || st.year % 400 == 0;
    let mdays = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut doy = st.day as u32;
    for m in 0..(st.month as usize).saturating_sub(1).min(12) {
        doy += mdays[m];
    }
    (local_min, doy)
}

/// 本地时区相对 UTC 的偏移（分钟，中国 +480）：对比 GetSystemTime/GetLocalTime
fn utc_offset_min() -> i32 {
    #[repr(C)]
    #[derive(Default)]
    struct SysTime {
        year: u16, month: u16, dow: u16, day: u16,
        hour: u16, minute: u16, second: u16, ms: u16,
    }
    #[allow(non_snake_case)]
    unsafe extern "system" {
        fn GetSystemTime(st: *mut SysTime);
        fn GetLocalTime(st: *mut SysTime);
    }
    let mut utc = SysTime::default();
    let mut loc = SysTime::default();
    unsafe {
        GetSystemTime(&mut utc);
        GetLocalTime(&mut loc);
    }
    let um = utc.hour as i32 * 60 + utc.minute as i32;
    let lm = loc.hour as i32 * 60 + loc.minute as i32;
    (lm - um + 1440) % 1440
}

/// NOAA 简化日出日落算法：返回（日出, 日落）**本地**时刻（小时，0~24 小数）。
/// 极昼/极夜（acos 定义域外）或参数无效返回 None。
fn sunrise_sunset_hours(lat: f64, lng: f64) -> Option<(f64, f64)> {
    let (_, doy) = local_now();
    sunrise_sunset_for(lat, lng, doy, utc_offset_min())
}

/// 可注入日期/时区的核心算法（便于单测）。
/// doy = 年内第几天（1..366），utc_off_min = 本地相对 UTC 的分钟偏移。
fn sunrise_sunset_for(lat: f64, lng: f64, doy: u32, utc_off_min: i32) -> Option<(f64, f64)> {
    use std::f64::consts::PI;
    //  fractional year（取正午，日内漂移可忽略）
    let gamma = 2.0 * PI / 365.0 * (doy as f64 - 1.0 + 0.5);
    let g2 = 2.0 * gamma;
    let g3 = 3.0 * gamma;
    // 时差（分钟）
    let eqtime = 229.18
        * (0.000075 + 0.001868 * gamma.cos() - 0.032077 * gamma.sin() - 0.014615 * g2.cos()
            - 0.040849 * g2.sin());
    // 太阳赤纬（弧度）
    let decl = 0.006918 - 0.399912 * gamma.cos() + 0.070257 * gamma.sin() - 0.006758 * g2.cos()
        + 0.000907 * g2.sin() - 0.002697 * g3.cos()
        + 0.00148 * g3.sin();
    let lat_r = lat.to_radians();
    // 日出日落时角（天顶角 90.833° 含大气折射）
    let cos_ha = (90.833f64.to_radians()).cos() / (lat_r.cos() * decl.cos())
        - lat_r.tan() * decl.tan();
    if !(-1.0..=1.0).contains(&cos_ha) {
        return None; // 极昼/极夜
    }
    let ha = cos_ha.acos().to_degrees();
    let sunrise_utc = 720.0 - 4.0 * (lng + ha) - eqtime;
    let sunset_utc = 720.0 - 4.0 * (lng - ha) - eqtime;
    let off = utc_off_min as f64;
    Some(((sunrise_utc + off) / 60.0, (sunset_utc + off) / 60.0))
}

/// 当前是否夜间：按设置里的经纬度算当日日出日落；无有效经纬度时退回固定
/// 18:00–06:00（与早期版本一致）。
fn night_now() -> bool {
    let lat = reg_str("LocationLat")
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| (-90.0..=90.0).contains(v));
    let lng = reg_str("LocationLng")
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| (-180.0..=180.0).contains(v));
    if let (Some(lat), Some(lng)) = (lat, lng) {
        if let Some((sr, ss)) = sunrise_sunset_hours(lat, lng) {
            let (local_min, _) = local_now();
            let h = local_min / 60.0;
            return h < sr || h >= ss;
        }
    }
    let h = local_hour();
    h >= 18.0 || h < 6.0
}

fn is_system_dark() -> bool {
    // 读 HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize AppsUseLightTheme
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let root: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let name: Vec<u16> = "AppsUseLightTheme".encode_utf16().chain(std::iter::once(0)).collect();
    let mut val: u32 = 1;
    let mut len = 4u32;
    let ret = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(root.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut val as *mut u32 as *mut _),
            Some(&mut len),
        )
    };
    ret.is_ok() && val == 0
}

/// 当前是否应使用**深色**配色。
///
/// 【v187】供语言栏图标选配色用：托盘中英切换图标有 _light/_dark 两套，
/// 必须按当前主题挑对应的一套，否则深色任务栏上用深字图标会看不见。
///
/// 【为何从 palette.back 亮度反推，而不是另存 is_dark 字段】
/// palette 才是**实际渲染用的颜色**（用户可经 ColorData 自定义背景，或经
/// 主题/日夜切换改变）。若另存一个 is_dark 标志，当用户自定义了深色背景
/// ColorData 时，标志与真实底色就会打架 —— 图标配深色、候选窗却是浅色。
/// 直接看 back 的感知亮度 (0.299R+0.587G+0.114B) 可保证图标与候选窗
/// 背景永远配套，不会割裂。
pub fn is_dark_theme() -> bool {
    let c = UiConfig::load();
    let p = c.palette;
    let r = (p.back >> 16) & 0xFF;
    let g = (p.back >> 8) & 0xFF;
    let b = p.back & 0xFF;
    let luma = 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
    luma < 128.0
}

/// 任务栏 / 通知区域是否**浅色**（语言栏图标实际画在那儿）。
///
/// 【为什么不复用 `is_dark_theme()`（v221 修）】
/// `is_dark_theme()` 反推的是**候选窗背景**亮度，而「中/英」图标画在**任务栏**上。
/// 这两者完全可以不一致 —— 用户常把候选窗配色调成深色，任务栏却是浅色（或反之）。
/// v221 之前正是拿候选窗背景挑图标，一旦不一致就会出现「深色任务栏配深色字，
/// 整块看不见」（用户 2026-10-20 截图实测）。主题来源换成任务栏本身即可根治。
///
/// 【为什么读 SystemUsesLightTheme 而不是 AppsUseLightTheme】
/// `AppsUseLightTheme` 管的是应用窗口（候选窗该跟它），任务栏/通知区域归
/// `SystemUsesLightTheme`。两者在「设置 → 个性化 → 颜色」里是两个独立开关。
/// 读不到时按 `taskbar_theme()` 的三级回退走（引擎下发 → 像素采样 → 默认浅色）。
pub fn taskbar_is_light() -> bool {
    taskbar_theme().0
}

/// 任务栏明暗 + **判定来源**（`reg` / `engine` / `pixel` / `candwin`）。
///
/// 【为什么要返回来源（v241）】用户报「白天点任务栏是黑图标，点火狐突然变白」——
/// 同一时刻不同进程给出不同结论。语言栏图标由**前台进程内加载的 TIP 实例**提供，
/// 每个进程各算一遍；只要某条分支在某进程里走了另一条路，图标就会跳。把来源打进
/// 日志，才能一眼看出是哪条分支在作妖。
///
/// 【v243 加了 `engine` 一级】宿进程可能是 AppContainer 沙箱 / 低权限进程，既读不到
/// `HKCU`（被重定向）、也 `GetPixel` 不到桌面 —— 两条路都断时只能猜。现在由引擎
/// 统一检测并写 `data/theme.state`，这些进程改读文件即可拿到真实结论。
pub fn taskbar_theme() -> (bool, &'static str) {
    const PERSONALIZE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
    if let Some(v) = reg_dword_at(PERSONALIZE, "SystemUsesLightTheme") {
        return (v != 0, "reg");
    }
    // 【v243】本进程读不到注册表（AppContainer 沙箱重定向 HKCU / 低权限被拦）时，
    // 用**引擎下发**的结论。引擎跑在用户自己的 session 里、AtLogOn+Highest，
    // 读到的必定是真实值，而且每 3 秒刷新、每 60 秒心跳 —— 比本进程瞎猜准得多。
    // 🔴 只读不写：`theme.state` 的唯一写入者是引擎，DLL 绝不参与（双写必抖）。
    if let Some((light, _)) = ime_core::theme_state::read(&crate::tsf::data_dir()) {
        return (light, "engine");
    }
    if let Some(light) = unsafe { taskbar_pixel_light() } {
        return (light, "pixel");
    }
    // 最后兜底：Win11 出厂就是浅色，猜浅色最多是对比度差一点；猜深色则是在浅色
    // 任务栏上贴白字（用户报障那种"图标凭空变白/看不见"）。所以默认浅色。
    // 来源名沿用 `candwin`（历史日志里就是这个标记），但**不再看候选窗配色**——
    // 它跟任务栏毫无关系，v221 之前正是拿它当判据才出的错。
    (true, "candwin")
}

/// 直接采样 `Shell_TrayWnd` 的像素亮度，判断任务栏底色深浅。
///
/// 【为什么需要它】`SystemUsesLightTheme` 被组策略清掉 / 用第三方主题工具改过时
/// 读不到，旧实现退回 `!is_dark_theme()`（**候选窗**背景亮度）—— 那是完全不同的
/// 东西：用户把候选窗配色调深、任务栏仍是浅色时，就会在浅色任务栏上贴白字图标。
/// 任务栏自己就在屏幕上，直接看它的像素最诚实。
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
    // 取任务栏中线上 45%/55%/65% 三个横向位置：避开左侧开始菜单与右侧托盘图标区，
    // 取中位数以防某一点正好落在文字/图标上。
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

impl UiConfig {
    pub fn load() -> Self {
        let mut c = Self::default();
        if let Some(f) = reg_str("FontFace") {
            c.font_face = f;
        }
        let fp = reg_dword("FontPoint", 13);
        c.font_point = if (10..=48).contains(&fp) { fp } else { 13 };
        c.horizontal = reg_dword("CandidateLayout", 0) != 0;
        let ps = reg_dword("PageSize", 5) as usize;
        c.page_size = ps.clamp(3, 9);
        c.show_comments = reg_dword("ShowComments", 1) != 0;
        // 【v291】玻璃浓度也走注册表（主题配置的一部分，不是写死常量）
        let ga = reg_dword("GlassAlpha", 210);
        c.glass_alpha = ga.clamp(120, 255);
        c.comment_on_top = reg_dword("CommentOnTop", 0) != 0;
        c.comment_position = reg_dword("CommentPosition", 0);
        if let Some(cd) = reg_str("ColorData") {
            c.palette = parse_color_data(&cd);
        }
        // ThemeMode: 0=浅 1=深 2=跟系统/自动
        // ThemeAutoSwitch=1：按设置里的经纬度算当日日出日落，日落→日出为夜间；
        // 未配经纬度（或极昼极夜）退回固定 18:00–06:00。
        // 与 Auto Dark Mode 兼容：未开自动时仍跟系统 AppsUseLightTheme。
        let tm = reg_dword("ThemeMode", 2);
        c.theme_mode = if tm > 2 { 2 } else { tm };
        let auto_switch = reg_dword("ThemeAutoSwitch", 0) != 0;
        let has_color = reg_str("ColorData").is_some();
        let night_now = night_now();
        // 【自动切换必须吃设置里选的日/夜方案】DLL 不解析 weasel.yaml，注册表里那两个
        // DayScheme/NightScheme 只是方案 id，挑不出颜色；由设置程序解析成
        // ColorDataDay / ColorDataNight 两串写回来，这里按时刻二选一。
        // 两串缺任一（老配置/方案名写错）才退回内置深浅色，避免"夜里还是白天那套"。
        if auto_switch {
            let day = reg_str("ColorDataDay");
            let night = reg_str("ColorDataNight");
            match (day.as_deref(), night.as_deref()) {
                (Some(d), Some(n)) => c.palette = parse_color_data(if night_now { n } else { d }),
                _ => c.palette = default_palette(night_now),
            }
        } else if !has_color {
            let dark = match c.theme_mode {
                0 => false,
                1 => true,
                _ => is_system_dark(),
            };
            c.palette = default_palette(dark);
        }
        // 对比度兜底放在配色最终确定之后：日/夜两套色同样要保证文字可读
        c.palette.text = ensure_contrast(c.palette.back, c.palette.text);
        c.palette.hilited_text = ensure_contrast(c.palette.hilited_back, c.palette.hilited_text);
        c.palette.comment_text = ensure_contrast(c.palette.back, c.palette.comment_text);
        if let Some(b) = reg_str("CustomBackground") {
            c.custom_background = b;
        }
        if let Some(b) = reg_str("CornerImage") {
            c.corner_image = b;
        }
        c.corner_position = reg_dword("CornerPosition", 0);
        c.shortcut_cn_en = reg_dword("ShortcutCnEn", 1) != 0;
        c.shortcut_full_half = reg_dword("ShortcutFullHalf", 1) != 0;
        c.shortcut_punct = reg_dword("ShortcutPunct", 1) != 0;
        c.shortcut_page = reg_dword("ShortcutPage", 1) != 0;
        c.enter_selects = reg_dword("EnterSelectsCandidate", 0) != 0;
        c.trad_mode = reg_dword("TradMode", 0) != 0;
        c.quick_translate = reg_dword("QuickTranslate", 1) != 0;
        c.sound_enabled = reg_dword("SoundEnabled", 0) != 0;
        if let Some(w) = reg_str("SoundWav") {
            c.sound_wav = w;
        }
        c.game_mode = reg_dword("GameMode", 1) != 0;
        if let Some(g) = reg_str("GameProcessList") {
            c.game_list = g;
        }
        c.candidate_follow = reg_dword("CandidateFollow", 0) != 0;
        // 【v302】0 纯色·标准 / 1 毛玻璃 / 2 动态·流光 / 3 动态·星点 / 4 纯色·渐变
        c.bg_style = reg_dword("BgStyle", 1) % 5;
        // 【v246】候选窗无操作收起延时：默认 2000ms，0 = 永不自动收起（展开态一律不收）。
        // 上限 60s，防有人写个天文数字把窗口永久钉在屏幕上。
        c.candidate_idle_hide_ms = (reg_dword("CandidateIdleHideMs", 2000) as u64).min(60_000);
        c
    }

    /// 字号磅 → 像素高
    pub fn font_px(&self) -> i32 {
        ((self.font_point as i32 * 4) / 3).max(12)
    }
}

static CACHE: Mutex<Option<UiConfig>> = Mutex::new(None);
static LOADED_AT: Mutex<u64> = Mutex::new(0);

fn now_sec() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 取配置（走 2s 缓存，设置改完 2 秒内生效）
pub fn current() -> UiConfig {
    current_impl(false)
}

/// 取配置（走缓存）。
///
/// 【v244 性能】这里原来是 `current_impl(true)` = **每次强制重读**：`UiConfig::load()`
/// 要读 ~25 个注册表值（每次都 RegOpenKeyExW + RegQueryValueExW）+ 解析 ColorData
/// 字符串 + `night_now()` + 三次 `ensure_contrast()`。而它跑在**按键路径**上
/// （`update_candidate_window` 每键一次、`play_typing_sound` 每键一次），
/// 每键合计 2~8 次 ⇒ 纯浪费几十万次注册表往返/小时。
///
/// 用户 2026-11-01 报「打字有点卡顿、候选出现慢」正是这条。改走缓存后
/// 设置改动仍在 2 秒内自然生效（`current_impl` 的 TTL），需要**立刻**生效的
/// 地方（右键菜单、ReloadConfig）显式调 `refresh_force()`。
pub fn refresh() -> UiConfig {
    current_impl(false)
}

/// 强制重读配置，绕过缓存。只给「用户刚点了设置、必须马上看到」的路径用，
/// **绝不要放进按键路径**（见 `refresh` 的说明）。
pub fn refresh_force() -> UiConfig {
    current_impl(true)
}

fn current_impl(force: bool) -> UiConfig {
    let now = now_sec();
    {
        let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let loaded = LOADED_AT.lock().unwrap_or_else(|e| e.into_inner());
        if !force {
            if let Some(c) = cache.as_ref() {
                // 【v244】TTL 10s → 2s：缓存版现在跑在按键路径上，缩短到 2 秒能在
                // 「设置改完立刻试打字」时几乎没有感知延迟，同时仍挡掉每键的重复读盘。
                if now.saturating_sub(*loaded) < 2 {
                    return c.clone();
                }
            }
        }
    }
    let cfg = UiConfig::load();
    {
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        *cache = Some(cfg.clone());
        *LOADED_AT.lock().unwrap_or_else(|e| e.into_inner()) = now;
    }
    cfg
}

/// 设置开关快捷读取（与 tsf::setting_on 语义一致，默认开）
pub fn setting_on(name: &str) -> bool {
    reg_dword(name, 1) != 0
}

pub fn dword(name: &str, default: u32) -> u32 {
    reg_dword(name, default)
}

pub fn string(name: &str) -> Option<String> {
    reg_str(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 北京 2026-10-20（doy=293, UTC+8）：日出约 06:30、日落约 17:28
    /// （实际 06:31/17:26）。容差 20 分钟——算法只用简化 NOAA 公式。
    #[test]
    fn sunrise_sunset_beijing_oct() {
        let (sr, ss) = sunrise_sunset_for(39.9042, 116.4074, 293, 480).expect("应有日出日落");
        assert!((sr - 6.5).abs() < 0.35, "日出应约 06:30，实得 {sr:.2}");
        assert!((ss - 17.47).abs() < 0.35, "日落应约 17:28，实得 {ss:.2}");
        assert!(sr < ss, "日出必须早于日落");
    }

    /// 夏至，高纬度（漠河 53.5°N）夜很短但仍应有解
    #[test]
    fn sunrise_sunset_mohe_summer() {
        let (sr, ss) = sunrise_sunset_for(53.47, 122.34, 172, 480).expect("漠河夏至应有解");
        assert!(sr < 4.2, "夏至日出应很早，实得 {sr:.2}");
        assert!(ss > 19.5, "夏至日落应很晚，实得 {ss:.2}");
    }

    /// 极圈内：冬至极夜、夏至极昼，两者都无日出日落（回退固定时段）
    #[test]
    fn polar_day_night_returns_none() {
        assert!(sunrise_sunset_for(78.2, 15.6, 355, 60).is_none(), "朗伊尔城冬至应为极夜");
        assert!(sunrise_sunset_for(78.2, 15.6, 172, 60).is_none(), "朗伊尔城夏至应为极昼");
    }
}
