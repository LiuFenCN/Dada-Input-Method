//! 键帽文字度量与光栅化（Linux 端按键显示 dada-keyviz 专用）。
//!
//! 与候选面板 `dada-panel.rs` 里的 `char_step/measure/draw_text` 同一套算法
//! （ab_glyph + Noto Sans CJK，不引 GTK/Pango），但**单独一份**：
//! 面板那份和候选窗布局绑在一起，抽出去要动面板的主绘制路径；
//! 键帽只要「量宽 + 居中画一行字」，独立一份更安全，也不会两边一起改坏。
//!
//! 【为什么要量宽】Windows 端键帽曾把宽度写死 92px，`Ctrl + Alt + Shift + Space`
//! 这类长组合被裁掉左右两侧（用户截图里只剩 `+ Alt`）。Linux 端从一开始就按
//! 实测宽度定键帽，跟修复后的 Windows 端同一规则：宽度 = 文字宽 + 左右 28px，
//! 超屏宽夹住后等比缩字号，永不裁字。

use ab_glyph::{Font as _, ScaleFont as _};

/// 单字步进宽 = max(h_advance, 墨迹宽)。
///
/// Noto Sans Mono CJK VF 经 ab_glyph 实例化后 h_advance / glyph_bounds 对 CJK
/// 都只给约半宽（~13px），只有 outline 的 px_bounds 是对的 —— 这是候选面板
/// 踩过的坑，键帽上的中文（几乎不会出现，但「←」「→」这类符号会遇到）同理。
pub fn char_step(font: &ab_glyph::FontVec, scale: ab_glyph::PxScale, c: char) -> f32 {
    let scaled = font.as_scaled(scale);
    let gid = scaled.glyph_id(c);
    let adv = scaled.h_advance(gid);
    let probe = ab_glyph::Glyph {
        id: gid,
        scale,
        position: ab_glyph::point(0.0, 0.0),
    };
    match font.outline_glyph(probe) {
        Some(og) => adv.max(og.px_bounds().width()),
        None => adv,
    }
}

/// 量一段文字的占宽（与 `draw_text` 的推进宽度一致）。
pub fn measure(font: &ab_glyph::FontVec, scale: ab_glyph::PxScale, s: &str) -> i32 {
    s.chars().map(|c| char_step(font, scale, c)).sum::<f32>() as i32
}

/// 把一段字画进 ARGB 缓冲（左端 x、基线 baseline），返回画完后的推进 x。
#[allow(clippy::too_many_arguments)]
pub fn draw_text(
    font: &ab_glyph::FontVec,
    scale: ab_glyph::PxScale,
    buf: &mut [u32],
    w: i32,
    h: i32,
    text: &str,
    x: i32,
    baseline: i32,
    color: u32,
) -> i32 {
    let scaled = font.as_scaled(scale);
    let mut pen_x = x;
    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        let glyph = ab_glyph::Glyph {
            id: gid,
            scale,
            position: ab_glyph::point(pen_x as f32, baseline as f32),
        };
        if let Some(og) = font.outline_glyph(glyph) {
            let b = og.px_bounds();
            let bx = b.min.x as i32;
            let by = b.min.y as i32;
            og.draw(|gx, gy, cov| {
                let a = (cov * 255.0) as i32;
                if a <= 0 {
                    return;
                }
                let px = gx as i32 + bx;
                let py = gy as i32 + by;
                if px < 0 || py < 0 || px >= w || py >= h {
                    return;
                }
                let dst = buf[(py * w + px) as usize];
                let mix = |sc: u8, dc: u8| -> u8 {
                    ((sc as i32 * a + dc as i32 * (255 - a)) / 255) as u8
                };
                let nr = mix((color >> 16) as u8, (dst >> 16) as u8);
                let ng = mix((color >> 8) as u8, (dst >> 8) as u8);
                let nb = mix(color as u8, dst as u8);
                buf[(py * w + px) as usize] = (dst & 0xFF000000)
                    | ((nr as u32) << 16)
                    | ((ng as u32) << 8)
                    | nb as u32;
            });
        }
        pen_x += char_step(font, scale, ch) as i32;
    }
    pen_x
}

/// 找一个能画 CJK 的字体（含 ttc 子字体序：Noto Sans CJK 0=JP 1=KR 2=SC 3=TC 4=HK）。
pub fn load_font() -> Option<ab_glyph::FontVec> {
    let candidates = [
        std::env::var("DADA_KEYVIZ_FONT").ok(),
        Some("/usr/share/fonts/google-noto-sans-cjk-fonts/NotoSansCJK-Regular.ttc".into()),
        Some("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc".into()),
        Some("/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc".into()),
        // Fedora 44 笔电实装的是 Mono VF 这一份（2026-10-13 实测）
        Some("/usr/share/fonts/google-noto-sans-mono-cjk-vf-fonts/NotoSansMonoCJK-VF.ttc".into()),
        Some("/usr/share/fonts/adobe-source-han-sans-cn/SourceHanSansCN-Regular.otf".into()),
    ];
    for path in candidates.into_iter().flatten() {
        let Ok(data) = std::fs::read(&path) else { continue };
        if path.ends_with(".ttc") {
            for idx in [2u32, 0] {
                if let Ok(f) = ab_glyph::FontVec::try_from_vec_and_index(data.clone(), idx) {
                    return Some(f);
                }
            }
        } else if let Ok(f) = ab_glyph::FontVec::try_from_vec(data) {
            return Some(f);
        }
    }
    None
}
