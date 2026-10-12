//! IME 统一视觉令牌：候选窗 / 方案提示气泡 / 语言栏弹出菜单共用一套配色、字体与背景画法。
//!
//! 【为什么要抽这一层】此前候选窗自己画、菜单用系统 TrackPopupMenu（完全不吃主题色），
//! 加上流光/星点两种背景里写死了紫金常量，用户在设置里选的配色/背景样式只作用到候选窗，
//! 屏幕上就出现"三套长相"。令牌层唯一入口 = `Tokens`（由 `config::UiConfig` 构造），
//! 任何新增的 IME 表面都必须经 `paint_surface` 画底，才能保证与设置项联动。

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::UiConfig;

/// COLORREF 字节序工具：COLORREF = 0x00BBGGRR（与网页 RGB 相反）
pub fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}

pub fn channels(c: u32) -> (u32, u32, u32) {
    (c & 0xFF, (c >> 8) & 0xFF, (c >> 16) & 0xFF)
}

/// 底色上可读的文字颜色（感知亮度 < 140 → 白字，否则深灰字）
pub fn text_on(c: u32) -> u32 {
    let (r, g, b) = channels(c);
    if (299 * r + 587 * g + 114 * b) / 1000 < 140 {
        rgb(255, 255, 255)
    } else {
        rgb(30, 30, 30)
    }
}

/// 明度平移（同通道加减 delta），毛玻璃高光/暗部用
pub fn blend(c: u32, delta: i32) -> u32 {
    let r = ((c & 0xFF) as i32 + delta).clamp(0, 255) as u32;
    let g = (((c >> 8) & 0xFF) as i32 + delta).clamp(0, 255) as u32;
    let b = (((c >> 16) & 0xFF) as i32 + delta).clamp(0, 255) as u32;
    r | (g << 8) | (b << 16)
}

/// 两色线性插值（t=0 全 a，t=1 全 b），流光/星点取主题色用
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let l = |x: u32, y: u32| (x as f32 * (1.0 - t) + y as f32 * t) as u32;
    let (ar, ag, ab) = channels(a);
    let (br, bg, bb) = channels(b);
    rgb(l(ar, br).min(255), l(ag, bg).min(255), l(ab, bb).min(255))
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// 一面 IME 表面所需的全部视觉参数（值语义，随每次 UI 更新重取）
#[derive(Clone, Debug)]
pub struct Tokens {
    pub bg: u32,
    pub fg: u32,
    pub hl_bg: u32,
    /// 高亮条文字色：用配色方案里的 hilited_text（config 已做对比度兜底），
    /// 不再由底色反推亮度 —— 那样会盖掉用户在方案里指定的字色。
    pub hl_fg: u32,
    pub comment: u32,
    pub label: u32,
    pub border: u32,
    pub font_px: i32,
    pub font_face: String,
    /// 0 纯色 1 毛玻璃 2 流光 3 星点（设置 → 外观 → 候选窗背景样式）
    pub bg_style: u32,
}

impl Tokens {
    pub fn from_config(cfg: &UiConfig) -> Self {
        Self {
            bg: cfg.palette.back,
            fg: cfg.palette.text,
            hl_bg: cfg.palette.hilited_back,
            hl_fg: cfg.palette.hilited_text,
            comment: cfg.palette.comment_text,
            label: cfg.palette.label_text,
            border: cfg.palette.border,
            font_px: cfg.font_px(),
            font_face: cfg.font_face.clone(),
            bg_style: cfg.bg_style,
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

    /// 建主题字体（负高度 = 字符高度，与候选窗一致）。调用方负责 DeleteObject。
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
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                (FF_DONTCARE.0 as u32) | (DEFAULT_PITCH.0 as u32),
                PCWSTR(name.as_ptr()),
            )
        }
    }
}

pub unsafe fn text_width(hdc: HDC, s: &str) -> i32 {
    let wide: Vec<u16> = s.encode_utf16().collect();
    let mut sz = SIZE::default();
    let _ = GetTextExtentPoint32W(hdc, &wide, &mut sz);
    sz.cx
}

/// 行高：字体 ascent+descent + 6（候选行与菜单行同度量，保证两处字号观感一致）
pub unsafe fn line_h(hdc: HDC, font_px: i32) -> i32 {
    let mut tm = TEXTMETRICW::default();
    let th = if GetTextMetricsW(hdc, &mut tm).as_bool() {
        tm.tmHeight
    } else {
        font_px
    };
    th + 6
}

/// 画一面 IME 表面的底 + 描边。四种背景样式全部由主题色推导，不再写死常量
/// （写死会让用户在设置里换了配色，流光/星点仍是同一块紫，观感割裂）。
pub unsafe fn paint_surface(hdc: HDC, rect: &RECT, t: &Tokens) {
    let w = (rect.right - rect.left).max(1);
    let h = (rect.bottom - rect.top).max(1);
    let fill = |c: u32| {
        let b = CreateSolidBrush(COLORREF(c));
        let _ = FillRect(hdc, rect, b);
        let _ = DeleteObject(HGDIOBJ(b.0));
    };
    match t.bg_style {
        1 => {
            // 毛玻璃：底色提亮 + 上 2/3 高光带（模拟透过玻璃的光）
            fill(blend(t.bg, 18));
            let hi = RECT {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.top + (h * 2 / 3).max(8),
            };
            let b = CreateSolidBrush(COLORREF(blend(t.bg, 50)));
            let _ = FillRect(hdc, &hi, b);
            let _ = DeleteObject(HGDIOBJ(b.0));
        }
        2 => {
            // 流光：主题底色压暗做底，扫过的光带取主题高亮色，跟随配色变化
            fill(blend(t.bg, -14));
            let phase = ((now_ms() % 8000) as f32 / 1000.0 * 60.0) as i32 % (w + 60) - 30;
            let band = RECT {
                left: rect.left + phase,
                top: rect.top,
                right: rect.left + phase + 36,
                bottom: rect.bottom,
            };
            let b = CreateSolidBrush(COLORREF(mix(t.bg, t.hl_bg.max(t.comment), 0.45)));
            let _ = FillRect(hdc, &band, b);
            let _ = DeleteObject(HGDIOBJ(b.0));
        }
        3 => {
            // 星点：主题底色压暗 + 前景色小点（点色跟文字走，深浅主题都看得见）
            fill(blend(t.bg, -20));
            let dot = CreateSolidBrush(COLORREF(mix(t.fg, t.bg, 0.25)));
            for i in 0..16u32 {
                let x = ((i.wrapping_mul(67) + 3) % (w as u32)) as i32 + rect.left + 6;
                let y = ((i.wrapping_mul(37) + 9) % (h as u32)) as i32 + rect.top + 4;
                let r = RECT {
                    left: x,
                    top: y,
                    right: x + 3,
                    bottom: y + 3,
                };
                let _ = FillRect(hdc, &r, dot);
            }
            let _ = DeleteObject(HGDIOBJ(dot.0));
        }
        _ => fill(t.bg),
    }
    let edge = CreateSolidBrush(COLORREF(if t.border != 0 { t.border } else { rgb(0xD2, 0xD6, 0xDE) }));
    let _ = FrameRect(hdc, rect, edge);
    let _ = DeleteObject(HGDIOBJ(edge.0));
}

/// 圆角胶囊（高亮条 / 菜单选中行共用同一观感）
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

/// 钳制到坐标所在显示器的工作区（多屏负坐标也正确），并留 `margin` 屏边。
///
/// 【为何菜单也要用】语言栏按钮给的坐标可能在副屏/屏角，不钳制会把弹出菜单
/// 整块推到屏外，表现为"点了没反应"。
pub unsafe fn clamp_to_workarea(x: i32, y: i32, w: i32, h: i32, margin: i32) -> (i32, i32) {
    let wa = monitor_workarea(POINT { x, y });
    let (mut nx, mut ny) = (x, y);
    if nx + w > wa.right - margin {
        nx = (wa.right - margin - w).max(wa.left + margin);
    }
    if nx < wa.left + margin {
        nx = wa.left + margin;
    }
    if ny + h > wa.bottom - margin {
        ny = (ny - h - 24).max(wa.top + margin);
    }
    if ny < wa.top + margin {
        ny = wa.top + margin;
    }
    (nx, ny)
}

pub unsafe fn monitor_workarea(pt: POINT) -> RECT {
    match MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) {
        m if !m.0.is_null() => {
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(m, &mut mi).as_bool() {
                mi.rcWork
            } else {
                primary_workarea()
            }
        }
        _ => primary_workarea(),
    }
}

fn primary_workarea() -> RECT {
    unsafe {
        RECT {
            left: 0,
            top: 0,
            right: GetSystemMetrics(SM_CXSCREEN),
            bottom: GetSystemMetrics(SM_CYSCREEN),
        }
    }
}

/// Win11 系统级圆角（Win10 无此 API，失败静默忽略）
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
