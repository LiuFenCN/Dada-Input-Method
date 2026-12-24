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

/// 安全版 `DrawTextW`：**空串一律不调**，直接返回 0。
///
/// 【为什么必须跳过（v225，与 `game_ime` 同源的血案）】windows-rs 对
/// `DrawTextW(hdc, text: &mut [u16], ...)` 的封装是 `(text.as_ptr(), text.len())`。
/// 空 `Vec<u16>` 的 `as_ptr()` **不是空指针**，而是 `NonNull::dangling()`
/// —— u16 的对齐值 **0x2**。而 user32 的 DrawText 即使 `cchText == 0`
/// 也会解引用 `lpchtext`，于是变成「访问违例 reading 0x2」，异常在 user32 内部，
/// 进程被 `0xC000041d` 直接带走。
///
/// 实测（`_repro_dangling.py`）：`cch=0 + ptr=0x2` 立即 AV；
/// 换 `NULL` 反而没事；`TextOutW` / `GetTextExtentPoint32W` 传空串也安全
/// —— **只有 DrawText 生态有这个问题**。
///
/// 本文件（DLL）里真实可达的空串场景：引擎不可达时 `request(CycleSchema)`
/// 返回 `TsfResponse::default()`，`schema == ""` ⇒ `show_mode_toast("")`
/// ⇒ 这里拿着空 `Vec` 去 DrawText ⇒ **explorer.exe 崩**。引擎死后用户按
/// Ctrl+` 切方案就会复现，这就是历史上"explorer 崩溃循环"的一条真实路径。
pub unsafe fn draw_text(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    text: &mut [u16],
    rc: &mut RECT,
    flags: DRAW_TEXT_FORMAT,
) -> i32 {
    if text.is_empty() {
        return 0;
    }
    DrawTextW(hdc, text, rc, flags)
}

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

/// 【v295】确定性伪随机（星点用）：同一输入永远得到同一值，
/// 这样每帧每颗星的位置固定，只有亮度随时钟变化。
fn hash32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

// Reduce time in integer units first. Casting epoch milliseconds to f32 loses entire frames.
fn star_motion(ms: u64, height: u32, pos_seed: u32, seed: u32) -> (f32, f32) {
    let layer = (seed % 100) as u64;
    let wrap = u64::from(height) * 10000;
    let drift = ((ms % wrap) * (200 + 6 * layer)) % wrap;
    let y = ((u64::from(pos_seed % height) * 10000 + wrap - drift) % wrap) as f32 / 10000.0;
    let cycle = ((ms % 100000) * (80 + layer) % 100000) as f32 / 100000.0;
    let phase = cycle * std::f32::consts::TAU + (seed % 628) as f32 / 100.0;
    (y, (phase.sin() + 1.0) * 0.5)
}

#[cfg(test)]
#[test]
fn star_frames_advance_across_clock_wrap() {
    // A multiple of both periods (40*10000 for drift, 100000 for twinkle).
    let boundary = 1_800_000_000_000u64;
    let (before, a) = star_motion(boundary - 16, 40, 20, 0);
    let (after, b) = star_motion(boundary + 17, 40, 20, 0);
    assert!((before - after - 0.66).abs() < 0.001);
    assert!(b - a > 0.07 && b - a < 0.10);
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
    // DC_BRUSH 为系统所有；只改当前 HDC 的颜色，避免每格光晕/每颗星创建 GDI 对象。
    let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
    let old_color = GetDCBrushColor(hdc);
    let fill_rect = |r: &RECT, color: u32| {
        SetDCBrushColor(hdc, COLORREF(color));
        let _ = FillRect(hdc, r, brush);
    };
    let fill = |color| fill_rect(rect, color);
    match t.bg_style {
        1 => {
            // 【v287 液态玻璃】底色提亮 + 竖向柔光渐变 + 顶部高光线 + 底部暗边。
            //
            // 旧实现只有"上 2/3 一块更亮的实心矩形"，边界是一条硬线，看着像贴了
            // 一张灰纸 —— 用户要的是"毛玻璃/液态玻璃"：光从上方透进来，越往下越暗，
            // 边缘有一道细高光。GDI 没有 alpha，用多层横向色带模拟渐变（26 条即可，
            // 肉眼看不出接缝，代价可以忽略）。
            fill(blend(t.bg, 14));
            let strips = 26i32;
            for i in 0..strips {
                let y0 = rect.top + h * i / strips;
                let y1 = rect.top + h * (i + 1) / strips;
                // 顶部 +46 → 底部 +8，二次曲线：上部亮得快、下部趋平，更像玻璃反射
                let k = 1.0 - (i as f32 / strips as f32);
                let amt = ((8.0 + 38.0 * k * k) as i32).clamp(0, 60);
                let r = RECT { left: rect.left, top: y0, right: rect.right, bottom: y1 };
                fill_rect(&r, blend(t.bg, amt));
            }
            // 顶部 1px 高光（玻璃边缘的折光）
            let top = RECT { left: rect.left, top: rect.top, right: rect.right, bottom: rect.top + 1 };
            let hb = CreateSolidBrush(COLORREF(blend(t.bg, 120)));
            let _ = FillRect(hdc, &top, hb);
            let _ = DeleteObject(HGDIOBJ(hb.0));
            // 底部 1px 暗边（压住形体，避免"飘"）
            let bot = RECT { left: rect.left, top: rect.bottom - 1, right: rect.right, bottom: rect.bottom };
            let sb = CreateSolidBrush(COLORREF(blend(t.bg, -26)));
            let _ = FillRect(hdc, &bot, sb);
            let _ = DeleteObject(HGDIOBJ(sb.0));
        }
        2 => {
            // 【v295 流光】原来是"一条硬边矩形横着扫"，观感就是一个孤立色块贴在候选窗上。
            // 现在改成"一盏光在窗面上滑过"：
            //   1. 竖向渐变底（上亮下暗，同玻璃的语言），底色整体做极慢的明暗呼吸；
            //   2. 光斑用**二维网格**铺：横向 cos 衰减 × 纵向 cos 衰减，两个方向都
            //      衰减到 0，所以边缘是糊的（GDI 没有 alpha，只能靠分格逼近）；
            //   3. 光色取主题高亮色（hl_bg），跟随配色。周期 5s 扫一遍。
            let base = blend(t.bg, -16);
            // 底色呼吸：±3 级明度、周期 4.8s，几乎察觉不到，但定格画面不再"死板"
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
            // 【v314】光斑拆成"宽柔光晕 + 窄亮核"两层：
            // 只有一层时光靠提高混合比例才看得见，一提亮就整块发白压字；
            // 拆两层后柔光铺氛围（占比小）、亮核提供"确实有东西在扫"的辨识度。
            let light = mix(accent, rgb(0xFF, 0xFF, 0xFF), 0.72);
            // 光斑位置：周期 5s，从左侧画外滑到右侧画外
            let period = 5200u64;
            let tn = (ms % period) as f32 / period as f32;
            // 光斑放大 + 纵向衰减放缓：旧的纵向半径只有 h*0.55，
            // 在 40px 高的候选条上中心以外几乎立刻归零，用户看到的只是一条极淡的亮带。
            let glow_rx = (w as f32 * 0.26).max(72.0);
            let core_rx = (w as f32 * 0.045).max(18.0);
            let core_ry = (h as f32 * 0.9).max(12.0);
            let cx = -glow_rx + (w as f32 + glow_rx * 2.0) * tn;
            let cy = rect.top as f32 + h as f32 * 0.5;
            let cell_w = 6i32;
            let cell_h = 4i32;
            let mut x = rect.left;
            while x < rect.right {
                let x1 = (x + cell_w).min(rect.right);
                let mx = x as f32 + cell_w as f32 * 0.5 - cx;
                let wx = 1.0 - (mx / glow_rx).abs();
                let wc = 1.0 - (mx / core_rx).abs();
                if wx > 0.0 {
                    let wx = wx * wx; // 平方：中心亮、边缘收得快
                    let mut y = rect.top;
                    while y < rect.bottom {
                        let y1 = (y + cell_h).min(rect.bottom);
                        let my = y as f32 + cell_h as f32 * 0.5 - cy;
                        let wy = 1.0 - (my / (h as f32 * 0.78).max(10.0)).abs();
                        let wyc = 1.0 - (my / core_ry).abs();
                        if wy > 0.0 {
                            let halo = wx * wy * wy * 0.55;
                            let core = if wc > 0.0 && wyc > 0.0 { wc * wyc * 0.95 } else { 0.0 };
                            // 两层叠加（1-(1-a)(1-b)），上限 0.78：亮到能看出流动，又不至于把字压没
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
            // 【v295 星点】原来是 16 个 3×3 的实心方块，像撒了一把灰纸屑。
            // 现在：深空渐变底 + 按窗面密度铺的星星（1~2px），每颗有自己的
            // 闪烁相位与速度，亮星再补一点十字光晕；整体缓慢向上漂移（视差感）。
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
            // 星星数量按面积定：每 700px² 一颗，限制在 36~200 之间
            // （旧的 24 颗在 460×55 的候选条上只有十几个点，看着像脏点而不是星空）
            // 【v313】密度与亮度上调：旧的 700px²/颗 在 700×40 的候选条上只有 36 颗，
            // 1px 的点在真实屏幕上基本看不见（用户反馈"星点像脏点/几乎没有"）。
            let count = ((w * h) / 260).clamp(80, 320);
            let star_tint = mix(
                if t.fg != 0 { t.fg } else { rgb(0xFF, 0xFF, 0xFF) },
                if t.hl_bg != 0 { t.hl_bg } else { rgb(0xFF, 0xFF, 0xFF) },
                0.30,
            );
            for i in 0..count {
                // 确定性伪随机：同一颗星每帧位置一致，只有亮度随时间变
                let h1 = hash32((i as u32).wrapping_mul(2654435761));
                let h2 = hash32(i as u32 * 40503 + 7919);
                let h3 = hash32((i as u32).wrapping_mul(2246822519).wrapping_add(13));
                let px = (h1 % (w as u32)) as f32;
                // 视差上浮：不同星用不同速度，形成层次
                let (py, tw) = star_motion(ms, h as u32, h2, h3);
                let bright = 0.45 + 0.55 * tw;
                let size = if h3 % 17 == 0 {
                    3
                } else if h3 % 3 == 0 {
                    2
                } else {
                    1
                };
                let color = mix(base, star_tint, bright.min(0.92));
                let x = rect.left + px as i32;
                let y = rect.top + py as i32;
                let r = RECT { left: x, top: y, right: x + size, bottom: y + size };
                fill_rect(&r, color);
                // 【v315】光晕放宽到所有 2px 以上的星：只给 1px 点会像脏点，
                // 有了淡十字才读得出"星"。亮度压到 0.32，不打眼。
                if size >= 2 || (h3 % 7 == 0 && bright > 0.60) {
                    let halo = mix(base, star_tint, 0.32);
                    SetDCBrushColor(hdc, COLORREF(halo));
                    for (dx, dy) in [(-2i32, 0i32), (2, 0), (0, -2), (0, 2)] {
                        let hr = RECT {
                            left: x + dx,
                            top: y + dy,
                            right: x + dx + 1,
                            bottom: y + dy + 1,
                        };
                        let _ = FillRect(hdc, &hr, brush);
                    }
                }
            }
        }
        // 【v302】纯色·渐变：纯色家族里的第二款样式。上亮下暗的单向渐变，
        // 保留"纯色"的干净（无光斑、无星点、无动画），只是给一点体积感。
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

#[cfg(test)]
#[test]
fn surface_paints_pixels_and_preserves_dc_color() {
    // Use a real Windows memory DC. No visible window, registry or theme settings touched.
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, 128, 40);
        let prev = SelectObject(dc, HGDIOBJ(bmp.0));
        let sentinel = COLORREF(rgb(12, 34, 56));
        SetDCBrushColor(dc, sentinel);
        let mut t = Tokens { bg: rgb(23, 36, 42), fg: rgb(215, 228, 235), hl_bg: rgb(77, 163, 155),
            hl_fg: 0, comment: 0, label: 0, border: rgb(52, 85, 89), font_px: 16,
            font_face: String::new(), bg_style: 0 };
        let r = RECT { left: 0, top: 0, right: 128, bottom: 40 };
        for style in 0..=4 {
            t.bg_style = style;
            paint_surface(dc, &r, &t);
            assert_eq!(GetDCBrushColor(dc), sentinel);
            assert_eq!(GetPixel(dc, 0, 0), COLORREF(t.border));
            if style == 0 { assert_eq!(GetPixel(dc, 64, 20), COLORREF(t.bg)); }
            if style == 1 { assert_eq!(GetPixel(dc, 64, 20), COLORREF(blend(t.bg, 17))); }
        }
        SelectObject(dc, prev);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
    }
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
