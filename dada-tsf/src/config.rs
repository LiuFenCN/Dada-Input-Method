//! 设置注册表 → TSF 壳配置快照
//!
//! 设置程序（ime-settings / DadaSettings）写 HKCU\Software\Dadashurufa\DadaIME。
//! 本模块读成 `UiConfig`，候选窗外观 / 快捷键 / 游戏名单等全部以它为准。

use std::sync::Mutex;

pub const REG_ROOT: &str = "Software\\Dadashurufa\\DadaIME";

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
            bg_style: 0,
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
fn local_hour() -> u32 {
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
    }
    let mut st = SysTime::default();
    unsafe { GetLocalTime(&mut st) };
    st.hour as u32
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
        c.comment_on_top = reg_dword("CommentOnTop", 0) != 0;
        c.comment_position = reg_dword("CommentPosition", 0);
        if let Some(cd) = reg_str("ColorData") {
            c.palette = parse_color_data(&cd);
        }
        // ThemeMode: 0=浅 1=深 2=跟系统/自动
        // ThemeAutoSwitch=1：按本地时刻日夜切换（约 18:00–06:00 为夜间），
        // 与 Auto Dark Mode 兼容：未开自动时仍跟系统 AppsUseLightTheme。
        let tm = reg_dword("ThemeMode", 2);
        c.theme_mode = if tm > 2 { 2 } else { tm };
        let auto_switch = reg_dword("ThemeAutoSwitch", 0) != 0;
        let has_color = reg_str("ColorData").is_some();
        let night_now = local_hour() >= 18 || local_hour() < 6;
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
        c.bg_style = reg_dword("BgStyle", 0) % 4;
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

/// 取配置（最多 2s 缓存，设置改完 2 秒内生效；也可 force）
pub fn current() -> UiConfig {
    current_impl(false)
}

pub fn refresh() -> UiConfig {
    current_impl(true)
}

fn current_impl(force: bool) -> UiConfig {
    let now = now_sec();
    {
        let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let loaded = LOADED_AT.lock().unwrap_or_else(|e| e.into_inner());
        if !force {
            if let Some(c) = cache.as_ref() {
                if now.saturating_sub(*loaded) < 10 {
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
