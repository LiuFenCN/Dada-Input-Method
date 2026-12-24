//! 游戏通道候选窗的主题层：与 TSF 候选窗共用同一份注册表主题配置与画法。
//!
//! 【为什么单独一份】`dada-tsf/src/theme.rs` 属于 cdylib crate，引擎不能反向依赖它
//! （会成环）。这里按同一份注册表键解析出同样的 `Tokens`，并复制 `paint_surface` /
//! `pill` / 字号行高逻辑，保证设置里改配色、字体、背景样式后游戏内候选窗也同步变化。
//!
//! 解析规则与 `dada-tsf/src/config.rs::UiConfig::load()` 保持一致：
//! `ColorData`（固定配色）、`ColorDataDay/Night + ThemeAutoSwitch`（日夜自动切换）、
//! 否则按 `ThemeMode` / 系统浅深色走默认配色。

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};
use windows::Win32::UI::WindowsAndMessaging::*;

const REG_ROOT: &str = "Software\\Dadashurufa\\DadaIME";

fn reg_dword(name: &str, default: u32) -> u32 {
    let root: Vec<u16> = REG_ROOT.encode_utf16().chain(std::iter::once(0)).collect();
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut val: u32 = 0;
    let mut len = core::mem::size_of::<u32>() as u32;
    let ret = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(root.as_ptr()),
            PCWSTR(wide.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut val as *mut u32 as *mut _),
            Some(&mut len),
        )
    };
    if ret.is_ok() { val } else { default }
}

fn reg_str(name: &str) -> Option<String> {
    let root: Vec<u16> = REG_ROOT.encode_utf16().chain(std::iter::once(0)).collect();
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buf = [0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let ret = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(root.as_ptr()),
            PCWSTR(wide.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut len),
        )
    };
    if ret.is_ok() {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        (!s.is_empty()).then_some(s)
    } else {
        None
    }
}

#[derive(Clone, Debug, Default)]
pub struct Palette {
    pub back: u32,
    pub text: u32,
    pub hilited_back: u32,
    pub hilited_text: u32,
    pub comment_text: u32,
    pub label_text: u32,
    pub border: u32,
}

pub fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}

fn channels(c: u32) -> (u32, u32, u32) {
    (c & 0xFF, (c >> 8) & 0xFF, (c >> 16) & 0xFF)
}

pub fn blend(c: u32, delta: i32) -> u32 {
    let r = ((c & 0xFF) as i32 + delta).clamp(0, 255) as u32;
    let g = (((c >> 8) & 0xFF) as i32 + delta).clamp(0, 255) as u32;
    let b = (((c >> 16) & 0xFF) as i32 + delta).clamp(0, 255) as u32;
    r | (g << 8) | (b << 16)
}

pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let l = |x: u32, y: u32| (x as f32 * (1.0 - t) + y as f32 * t) as u32;
    let (ar, ag, ab) = channels(a);
    let (br, bg, bb) = channels(b);
    rgb(l(ar, br).min(255), l(ag, bg).min(255), l(ab, bb).min(255))
}

fn hash32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

fn star_motion(ms: u64, height: u32, pos_seed: u32, seed: u32) -> (f32, f32) {
    let layer = (seed % 100) as u64;
    let wrap = u64::from(height) * 10000;
    let drift = ((ms % wrap) * (200 + 6 * layer)) % wrap;
    let y = ((u64::from(pos_seed % height) * 10000 + wrap - drift) % wrap) as f32 / 10000.0;
    let cycle = ((ms % 100000) * (80 + layer) % 100000) as f32 / 100000.0;
    let phase = cycle * std::f32::consts::TAU + (seed % 628) as f32 / 100.0;
    (y, (phase.sin() + 1.0) * 0.5)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

// ---------------------------------------------------------------- 配色解析（与 dada-tsf/config.rs 同步）

fn argb_to_colorref(v: u32) -> u32 {
    let r = (v >> 16) & 0xFF;
    let g = (v >> 8) & 0xFF;
    let b = v & 0xFF;
    (b << 16) | (g << 8) | r
}

fn parse_color_data(s: &str) -> Palette {
    let mut p = Palette::default();
    let (mut back, mut cand_back, mut text, mut cand_text) = (None, None, None, None);
    let (mut hl_back, mut hl_cand_back, mut hl_text, mut hl_cand_text) = (None, None, None, None);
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
            "back_color" => back = Some(cr),
            "candidate_back_color" => cand_back = Some(cr),
            "text_color" => text = Some(cr),
            "candidate_text_color" => cand_text = Some(cr),
            "hilited_back_color" => hl_back = Some(cr),
            "hilited_candidate_back_color" => hl_cand_back = Some(cr),
            "hilited_text_color" => hl_text = Some(cr),
            "hilited_candidate_text_color" => hl_cand_text = Some(cr),
            "comment_text_color" | "hilited_comment_text_color" => {
                if p.comment_text == 0 { p.comment_text = cr; }
            }
            "label_color" | "hilited_label_text_color" => {
                if p.label_text == 0 { p.label_text = cr; }
            }
            "border_color" => p.border = cr,
            _ => {}
        }
    }
    p.back = cand_back.or(back).unwrap_or(0);
    p.text = cand_text.or(text).unwrap_or(0);
    p.hilited_back = hl_cand_back.or(hl_back).unwrap_or(0);
    p.hilited_text = hl_cand_text.or(hl_text).unwrap_or(0);
    let d = default_palette(is_system_dark());
    if p.back == 0 { p.back = d.back; }
    if p.text == 0 { p.text = d.text; }
    if p.hilited_back == 0 { p.hilited_back = d.hilited_back; }
    if p.hilited_text == 0 { p.hilited_text = d.hilited_text; }
    if p.comment_text == 0 { p.comment_text = d.comment_text; }
    if p.label_text == 0 { p.label_text = d.label_text; }
    if p.border == 0 { p.border = d.border; }
    p
}

fn ensure_contrast(bg: u32, fg: u32) -> u32 {
    let lum = |c: u32| -> i32 {
        let r = (c & 0xFF) as i32;
        let g = ((c >> 8) & 0xFF) as i32;
        let b = ((c >> 16) & 0xFF) as i32;
        (299 * r + 587 * g + 114 * b) / 1000
    };
    if (lum(bg) - lum(fg)).abs() < 50 {
        if lum(bg) < 128 { 0x00F0F0F0 } else { 0x001A1A1A }
    } else {
        fg
    }
}

fn default_palette(dark: bool) -> Palette {
    if dark {
        Palette {
            back: 0x2B2B2B,
            text: 0xEEEEEE,
            hilited_back: 0x00CEBF17,
            hilited_text: 0x14181A,
            comment_text: 0xAAAAAA,
            label_text: 0x888888,
            border: 0x444444,
        }
    } else {
        Palette {
            back: 0x00F2F2F2,
            text: 0x1A1A1A,
            hilited_back: 0xF6823B,
            hilited_text: 0xFFFFFF,
            comment_text: 0x666666,
            label_text: 0x888888,
            border: 0xD0D0D0,
        }
    }
}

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

fn local_now() -> (f64, u32) {
    let mut st = SysTime::default();
    unsafe { GetLocalTime(&mut st) };
    let local_min = st.hour as f64 * 60.0 + st.minute as f64 + st.second as f64 / 60.0;
    let leap = (st.year % 4 == 0 && st.year % 100 != 0) || st.year % 400 == 0;
    let mdays = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut doy = st.day as u32;
    for m in 0..(st.month as usize).saturating_sub(1).min(12) {
        doy += mdays[m];
    }
    (local_min, doy)
}

fn utc_offset_min() -> i32 {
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

fn sunrise_sunset_hours(lat: f64, lng: f64) -> Option<(f64, f64)> {
    use std::f64::consts::PI;
    let (_, doy) = local_now();
    let off = utc_offset_min() as f64;
    let gamma = 2.0 * PI / 365.0 * (doy as f64 - 1.0 + 0.5);
    let (g2, g3) = (2.0 * gamma, 3.0 * gamma);
    let eqtime = 229.18
        * (0.000075 + 0.001868 * gamma.cos() - 0.032077 * gamma.sin() - 0.014615 * g2.cos()
            - 0.040849 * g2.sin());
    let decl = 0.006918 - 0.399912 * gamma.cos() + 0.070257 * gamma.sin() - 0.006758 * g2.cos()
        + 0.000907 * g2.sin() - 0.002697 * g3.cos() + 0.00148 * g3.sin();
    let lat_r = lat.to_radians();
    let cos_ha = (90.833f64.to_radians()).cos() / (lat_r.cos() * decl.cos()) - lat_r.tan() * decl.tan();
    if !(-1.0..=1.0).contains(&cos_ha) {
        return None;
    }
    let ha = cos_ha.acos().to_degrees();
    let sunrise_utc = 720.0 - 4.0 * (lng + ha) - eqtime;
    let sunset_utc = 720.0 - 4.0 * (lng - ha) - eqtime;
    Some(((sunrise_utc + off) / 60.0, (sunset_utc + off) / 60.0))
}

fn night_now() -> bool {
    let lat = reg_str("LocationLat").and_then(|s| s.trim().parse::<f64>().ok()).filter(|v| (-90.0..=90.0).contains(v));
    let lng = reg_str("LocationLng").and_then(|s| s.trim().parse::<f64>().ok()).filter(|v| (-180.0..=180.0).contains(v));
    if let (Some(lat), Some(lng)) = (lat, lng) {
        if let Some((sr, ss)) = sunrise_sunset_hours(lat, lng) {
            let h = local_now().0 / 60.0;
            return h < sr || h >= ss;
        }
    }
    let h = local_now().0 / 60.0;
    h >= 18.0 || h < 6.0
}

fn is_system_dark() -> bool {
    let root: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"
        .encode_utf16().chain(std::iter::once(0)).collect();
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

/// 解析当前应有的颜色（与 TSF 侧 UiConfig::load 同样的日/夜/默认逻辑）
fn load_palette() -> Palette {
    let mut p = reg_str("ColorData").map(|s| parse_color_data(&s));
    let tm = reg_dword("ThemeMode", 2);
    let auto_switch = reg_dword("ThemeAutoSwitch", 0) != 0;
    if auto_switch {
        let day = reg_str("ColorDataDay");
        let night = reg_str("ColorDataNight");
        p = match (day.as_deref(), night.as_deref()) {
            (Some(d), Some(n)) => Some(parse_color_data(if night_now() { n } else { d })),
            _ => Some(default_palette(night_now())),
        };
    } else if p.is_none() {
        let dark = match tm {
            0 => false,
            1 => true,
            _ => is_system_dark(),
        };
        p = Some(default_palette(dark));
    }
    let mut p = p.unwrap_or_default();
    p.text = ensure_contrast(p.back, p.text);
    p.hilited_text = ensure_contrast(p.hilited_back, p.hilited_text);
    p.comment_text = ensure_contrast(p.back, p.comment_text);
    p
}

// ---------------------------------------------------------------- 视觉令牌

#[derive(Clone, Debug)]
pub struct Tokens {
    pub bg: u32,
    pub fg: u32,
    pub hl_bg: u32,
    pub hl_fg: u32,
    pub comment: u32,
    pub label: u32,
    pub border: u32,
    pub font_px: i32,
    pub font_face: String,
    pub bg_style: u32,
    pub horizontal: bool,
    pub page_size: usize,
    pub glass_alpha: u8,
}

impl Tokens {
    /// 每次重绘读一次注册表（按键时才调用，代价可忽略；设置改动即时生效）
    pub fn load() -> Self {
        let p = load_palette();
        let fp = reg_dword("FontPoint", 13);
        let font_point = if (10..=48).contains(&fp) { fp } else { 13 };
        Self {
            bg: p.back,
            fg: p.text,
            hl_bg: p.hilited_back,
            hl_fg: p.hilited_text,
            comment: p.comment_text,
            label: p.label_text,
            border: p.border,
            font_px: ((font_point as i32 * 4) / 3).max(12),
            font_face: reg_str("FontFace").unwrap_or_default(),
            bg_style: reg_dword("BgStyle", 1) % 5,
            horizontal: reg_dword("CandidateLayout", 0) != 0,
            page_size: (reg_dword("PageSize", 5) as usize).clamp(3, 9),
            glass_alpha: reg_dword("GlassAlpha", 210).clamp(120, 255) as u8,
        }
    }

    fn face_wide(&self) -> Vec<u16> {
        let face = if self.font_face.is_empty() {
            "Microsoft YaHei UI".to_string()
        } else {
            self.font_face.clone()
        };
        face.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn make_font(&self, weight: i32) -> HFONT {
        let name = self.face_wide();
        unsafe {
            CreateFontW(
                -(self.font_px.max(13)),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET.0 as u32,
                OUT_DEFAULT_PRECIS.0 as u32,
                CLIP_DEFAULT_PRECIS.0 as u32,
                CLEARTYPE_QUALITY.0 as u32,
                (FF_DONTCARE.0 as u32) | (DEFAULT_PITCH.0 as u32),
                PCWSTR(name.as_ptr()),
            )
        }
    }
}

pub unsafe fn text_width(hdc: HDC, s: &str) -> i32 {
    if s.is_empty() {
        return 0;
    }
    let wide: Vec<u16> = s.encode_utf16().collect();
    let mut sz = SIZE::default();
    let _ = GetTextExtentPoint32W(hdc, &wide, &mut sz);
    sz.cx
}

pub unsafe fn line_h(hdc: HDC, font_px: i32) -> i32 {
    let mut tm = TEXTMETRICW::default();
    let th = if GetTextMetricsW(hdc, &mut tm).as_bool() { tm.tmHeight } else { font_px };
    th + 6
}

/// 画底 + 描边（与 dada-tsf/src/theme.rs::paint_surface 完全同款）
pub unsafe fn paint_surface(hdc: HDC, rect: &RECT, t: &Tokens) {
    let w = (rect.right - rect.left).max(1);
    let h = (rect.bottom - rect.top).max(1);
    let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
    let old_color = GetDCBrushColor(hdc);
    let fill_rect = |r: &RECT, color: u32| {
        SetDCBrushColor(hdc, COLORREF(color));
        let _ = FillRect(hdc, r, brush);
    };
    let fill = |color| fill_rect(rect, color);
    match t.bg_style {
        1 => {
            fill(blend(t.bg, 14));
            let strips = 26i32;
            for i in 0..strips {
                let y0 = rect.top + h * i / strips;
                let y1 = rect.top + h * (i + 1) / strips;
                let k = 1.0 - (i as f32 / strips as f32);
                let amt = ((8.0 + 38.0 * k * k) as i32).clamp(0, 60);
                let r = RECT { left: rect.left, top: y0, right: rect.right, bottom: y1 };
                fill_rect(&r, blend(t.bg, amt));
            }
            let top = RECT { left: rect.left, top: rect.top, right: rect.right, bottom: rect.top + 1 };
            let hb = CreateSolidBrush(COLORREF(blend(t.bg, 120)));
            let _ = FillRect(hdc, &top, hb);
            let _ = DeleteObject(HGDIOBJ(hb.0));
            let bot = RECT { left: rect.left, top: rect.bottom - 1, right: rect.right, bottom: rect.bottom };
            let sb = CreateSolidBrush(COLORREF(blend(t.bg, -26)));
            let _ = FillRect(hdc, &bot, sb);
            let _ = DeleteObject(HGDIOBJ(sb.0));
        }
        2 => {
            let base = blend(t.bg, -16);
            let ms = now_ms();
            let breathe = (((ms % 4800) as f32 / 4800.0 * std::f32::consts::TAU).sin() * 3.0) as i32;
            let strips = 12i32;
            for i in 0..strips {
                let y0 = rect.top + h * i / strips;
                let y1 = rect.top + h * (i + 1) / strips;
                let k = 1.0 - (i as f32 / strips as f32);
                let r = RECT { left: rect.left, top: y0, right: rect.right, bottom: y1 };
                let b = CreateSolidBrush(COLORREF(blend(base, (1.0 + 9.0 * k * k) as i32 + breathe)));
                let _ = FillRect(hdc, &r, b);
                let _ = DeleteObject(HGDIOBJ(b.0));
            }
            let accent = if t.hl_bg != 0 { t.hl_bg } else { t.fg };
            let light = mix(accent, rgb(0xFF, 0xFF, 0xFF), 0.72);
            let period = 5200u64;
            let tn = (ms % period) as f32 / period as f32;
            let glow_rx = (w as f32 * 0.26).max(72.0);
            let core_rx = (w as f32 * 0.045).max(18.0);
            let core_ry = (h as f32 * 0.9).max(12.0);
            let cx = -glow_rx + (w as f32 + glow_rx * 2.0) * tn;
            let cy = rect.top as f32 + h as f32 * 0.5;
            let (cell_w, cell_h) = (6i32, 4i32);
            let mut x = rect.left;
            while x < rect.right {
                let x1 = (x + cell_w).min(rect.right);
                let mx = x as f32 + cell_w as f32 * 0.5 - cx;
                let wx = 1.0 - (mx / glow_rx).abs();
                let wc = 1.0 - (mx / core_rx).abs();
                if wx > 0.0 {
                    let wx = wx * wx;
                    let mut y = rect.top;
                    while y < rect.bottom {
                        let y1 = (y + cell_h).min(rect.bottom);
                        let my = y as f32 + cell_h as f32 * 0.5 - cy;
                        let wy = 1.0 - (my / (h as f32 * 0.78).max(10.0)).abs();
                        let wyc = 1.0 - (my / core_ry).abs();
                        if wy > 0.0 {
                            let halo = wx * wy * wy * 0.55;
                            let core = if wc > 0.0 && wyc > 0.0 { wc * wyc * 0.95 } else { 0.0 };
                            let wgt = (1.0 - (1.0 - halo.min(0.95)) * (1.0 - core.min(0.95))).min(0.78);
                            if wgt > 0.02 {
                                let r = RECT { left: x, top: y, right: x1, bottom: y1 };
                                fill_rect(&r, mix(base, light, wgt));
                            }
                        }
                        y += cell_h;
                    }
                }
                x += cell_w;
            }
        }
        3 => {
            let base = blend(t.bg, -26);
            let strips = 16i32;
            for i in 0..strips {
                let y0 = rect.top + h * i / strips;
                let y1 = rect.top + h * (i + 1) / strips;
                let k = 1.0 - (i as f32 / strips as f32);
                let r = RECT { left: rect.left, top: y0, right: rect.right, bottom: y1 };
                let b = CreateSolidBrush(COLORREF(blend(base, (-6.0 + 16.0 * k) as i32)));
                let _ = FillRect(hdc, &r, b);
                let _ = DeleteObject(HGDIOBJ(b.0));
            }
            let ms = now_ms();
            let count = ((w * h) / 260).clamp(80, 320);
            let star_tint = mix(
                if t.fg != 0 { t.fg } else { rgb(0xFF, 0xFF, 0xFF) },
                if t.hl_bg != 0 { t.hl_bg } else { rgb(0xFF, 0xFF, 0xFF) },
                0.30,
            );
            for i in 0..count {
                let h1 = hash32((i as u32).wrapping_mul(2654435761));
                let h2 = hash32(i as u32 * 40503 + 7919);
                let h3 = hash32((i as u32).wrapping_mul(2246822519).wrapping_add(13));
                let px = (h1 % (w as u32)) as f32;
                let (py, tw) = star_motion(ms, h as u32, h2, h3);
                let bright = 0.45 + 0.55 * tw;
                let size = if h3 % 17 == 0 { 3 } else if h3 % 3 == 0 { 2 } else { 1 };
                let color = mix(base, star_tint, bright.min(0.92));
                let x = rect.left + px as i32;
                let y = rect.top + py as i32;
                let r = RECT { left: x, top: y, right: x + size, bottom: y + size };
                fill_rect(&r, color);
                if size >= 2 || (h3 % 7 == 0 && bright > 0.60) {
                    let halo = mix(base, star_tint, 0.32);
                    SetDCBrushColor(hdc, COLORREF(halo));
                    for (dx, dy) in [(-2i32, 0i32), (2, 0), (0, -2), (0, 2)] {
                        let hr = RECT { left: x + dx, top: y + dy, right: x + dx + 1, bottom: y + dy + 1 };
                        let _ = FillRect(hdc, &hr, brush);
                    }
                }
            }
        }
        4 => {
            let strips = 14i32;
            for i in 0..strips {
                let y0 = rect.top + h * i / strips;
                let y1 = rect.top + h * (i + 1) / strips;
                let k = 1.0 - (i as f32 / strips as f32);
                let r = RECT { left: rect.left, top: y0, right: rect.right, bottom: y1 };
                let b = CreateSolidBrush(COLORREF(blend(t.bg, (-6.0 + 22.0 * k) as i32)));
                let _ = FillRect(hdc, &r, b);
                let _ = DeleteObject(HGDIOBJ(b.0));
            }
        }
        _ => fill(t.bg),
    }
    SetDCBrushColor(hdc, old_color);
    let edge = CreateSolidBrush(COLORREF(if t.border != 0 { t.border } else { rgb(0xD2, 0xD6, 0xDE) }));
    let _ = FrameRect(hdc, rect, edge);
    let _ = DeleteObject(HGDIOBJ(edge.0));
}

pub unsafe fn pill(hdc: HDC, x0: i32, y0: i32, x1: i32, y1: i32, radius: i32, fill: u32) {
    let pen = CreatePen(PS_NULL, 0, COLORREF(0));
    let br = CreateSolidBrush(COLORREF(fill));
    let op = SelectObject(hdc, HGDIOBJ(pen.0));
    let ob = SelectObject(hdc, HGDIOBJ(br.0));
    let _ = RoundRect(hdc, x0, y0, x1, y1, radius, radius);
    let _ = SelectObject(hdc, op);
    let _ = SelectObject(hdc, ob);
    let _ = DeleteObject(HGDIOBJ(pen.0));
    let _ = DeleteObject(HGDIOBJ(br.0));
}

pub unsafe fn apply_round_corners(hwnd: HWND) {
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWM_WINDOW_CORNER_PREFERENCE,
        DWMWCP_ROUND,
    };
    let pref = DWM_WINDOW_CORNER_PREFERENCE(DWMWCP_ROUND.0);
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        &pref as *const _ as *const core::ffi::c_void,
        std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
    );
}

pub unsafe fn monitor_workarea(pt: windows::Win32::Foundation::POINT) -> RECT {
    match MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) {
        m if !m.0.is_null() => {
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(m, &mut mi).as_bool() {
                mi.rcWork
            } else {
                RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) }
            }
        }
        _ => RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) },
    }
}

pub unsafe fn clamp_to_workarea(x: i32, y: i32, w: i32, h: i32, margin: i32) -> (i32, i32) {
    let wa = monitor_workarea(windows::Win32::Foundation::POINT { x, y });
    let (mut nx, mut ny) = (x, y);
    if nx + w > wa.right - margin { nx = (wa.right - margin - w).max(wa.left + margin); }
    if nx < wa.left + margin { nx = wa.left + margin; }
    if ny + h > wa.bottom - margin { ny = (wa.bottom - margin - h).max(wa.top + margin); }
    if ny < wa.top + margin { ny = wa.top + margin; }
    (nx, ny)
}