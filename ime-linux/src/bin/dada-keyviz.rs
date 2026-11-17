//! dada-keyviz —— 哒哒输入法 · Linux 端按键显示（Keyviz 风格）。
//!
//! ## 为什么 Linux 端要单独一份
//!
//! Windows 端的 `keyviz-rust` 是 Win32 专用（WH_KEYBOARD_LL + GDI），Linux 上
//! 一行都用不了。此前 Linux 端**根本没有按键显示**这个功能（`ime-linux` 只有
//! 引擎与候选面板），所以「同步到 Linux」等于新建一套，不是移植。
//!
//! ## 按键怎么抓
//!
//! 走 **evdev**（`/dev/input/event*`）而不是 X11：
//!   · Wayland 下 X11 只看得见 XWayland 自己的窗口事件，抓不到全局按键；
//!   · evdev 在 X11 / Wayland 都有效，且不抢键、不影响输入法本身；
//!   · 代价是要有读 `/dev/input` 的权限（见 `permission_hint()`）。
//!
//! ## 怎么画
//!
//! 和候选面板同一条自绘路线：X11 override-redirect 窗口（经 XWayland，KWin
//! 不管它、不抢焦点）+ ab_glyph 光栅化 Noto Sans CJK + PutImage。不引 GTK/Pango。
//!
//! ## 键帽宽度
//!
//! **按文字实测宽度定**（文字宽 + 左右 28px，不小于 92px），超屏宽夹住后等比缩
//! 字号 —— 与 Windows 端 v330 修复同一规则。写死宽度会让 `Ctrl + Alt + Shift +
//! Space` 这类长组合被左右各裁一刀（用户截图里只剩 `+ Alt`）。
//!
//! ## 自测
//!
//! `dada-keyviz --selftest` 不建窗口、不读设备，直接把若干组合的实测宽度打出来，
//! 用来验证「长组合不再被裁」；`--once "Ctrl + C"` 可以只画一次就退出。

use std::io::Read as _;
use std::sync::mpsc::{channel, Sender};
use std::time::{Duration, Instant};

#[path = "../shared/key_text.rs"]
mod key_text;

// ---------------------------------------------------------------- 日志

fn log(msg: &str) {
    let path = std::env::var("DADA_KEYVIZ_LOG")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            let base = std::env::var("XDG_CACHE_HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|_| {
                    std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
                        .join(".cache")
                });
            base.join("dada-keyviz.log")
        });
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(f, "[dada-keyviz] {msg}");
    }
    eprintln!("[dada-keyviz] {msg}");
}

use std::io::Write as _;

// ---------------------------------------------------------------- 配置

#[derive(Clone, Copy)]
struct Conf {
    enabled: bool,
    font_px: i32,
    duration_ms: u64,
    opacity: u8,
    /// 0 底部居中 1 顶部居中 2 左下 3 右下 4 左上 5 右上（与 Windows 端一致）
    position: i32,
    dark: bool,
    /// 0 minimal 1 laptop 2 lowprofile 3 pbt（与 Windows 端一致）
    keycap: i32,
    /// 鼠标指示器：显示左右中键与滚轮（对应 Windows 的 KeyvizMouseTrack）
    mouse_track: bool,
    /// 移动鼠标时也弹出指示器（对应 KeyvizMouseFollow，Windows 默认关，这里同默认）
    mouse_follow: bool,
    /// 鼠标图标尺寸，50 = 原始 44x52（对应 KeyvizIndicatorSize，Windows 默认 50）
    indicator_size: i32,
}

impl Default for Conf {
    fn default() -> Self {
        Self {
            enabled: true,
            font_px: 28,
            duration_ms: 900,
            opacity: 234,
            position: 0,
            dark: true,
            keycap: 0,
            mouse_track: false,
            mouse_follow: false,
            indicator_size: 50,
        }
    }
}

fn conf_path() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
        .join(".config/dada/keyviz.conf")
}

/// 读 `~/.config/dada/keyviz.conf`（`k=v` 一行一项，# 注释），环境变量优先。
/// 与 Windows 端「写注册表 → 重启进程」同构：改完重跑进程即可生效。
fn load_conf() -> Conf {
    let mut c = Conf::default();
    if let Ok(s) = std::fs::read_to_string(conf_path()) {
        for line in s.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let num = |d: i32| v.parse::<i32>().unwrap_or(d);
            match k {
                "enabled" => c.enabled = num(1) != 0,
                "font_px" => c.font_px = num(28).clamp(14, 72),
                "duration_ms" => c.duration_ms = num(900).clamp(300, 5000) as u64,
                "opacity" => c.opacity = num(234).clamp(20, 255) as u8,
                "position" => c.position = num(0).clamp(0, 5),
                "dark" => c.dark = num(1) != 0,
                "keycap" => c.keycap = num(0).clamp(0, 3),
                "mouse_track" => c.mouse_track = num(0) != 0,
                "mouse_follow" => c.mouse_follow = num(0) != 0,
                "indicator_size" => c.indicator_size = num(50).clamp(20, 120),
                _ => {}
            }
        }
    }
    // 环境变量兜底（排障时不必改文件）
    if let Ok(v) = std::env::var("DADA_KEYVIZ_ENABLED") {
        c.enabled = v != "0";
    }
    if let Ok(v) = std::env::var("DADA_KEYVIZ_FONT_PX") {
        if let Ok(n) = v.parse::<i32>() {
            c.font_px = n.clamp(14, 72);
        }
    }
    if let Ok(v) = std::env::var("DADA_KEYVIZ_POSITION") {
        if let Ok(n) = v.parse::<i32>() {
            c.position = n.clamp(0, 5);
        }
    }
    if let Ok(v) = std::env::var("DADA_KEYVIZ_MOUSE") {
        c.mouse_track = v != "0";
    }
    c
}

// ---------------------------------------------------------------- 键名

/// Linux input-event-codes 里我们关心的键 → 显示名。
/// 未列出的（鼠标 BTN_*、触摸、多媒体等）一律忽略，不显示。
fn key_name(code: u16) -> Option<&'static str> {
    Some(match code {
        1 => "Esc",
        2 => "1", 3 => "2", 4 => "3", 5 => "4", 6 => "5",
        7 => "6", 8 => "7", 9 => "8", 10 => "9", 11 => "0",
        12 => "-", 13 => "=",
        14 => "Backspace",
        15 => "Tab",
        16 => "Q", 17 => "W", 18 => "E", 19 => "R", 20 => "T",
        21 => "Y", 22 => "U", 23 => "I", 24 => "O", 25 => "P",
        26 => "[", 27 => "]",
        28 => "Enter",
        30 => "A", 31 => "S", 32 => "D", 33 => "F", 34 => "G",
        35 => "H", 36 => "J", 37 => "K", 38 => "L",
        39 => ";", 40 => "'",
        41 => "`",
        43 => "\\",
        44 => "Z", 45 => "X", 46 => "C", 47 => "V", 48 => "B",
        49 => "N", 50 => "M",
        51 => ",", 52 => ".", 53 => "/",
        55 => "*",
        57 => "Space",
        58 => "Caps",
        59 => "F1", 60 => "F2", 61 => "F3", 62 => "F4", 63 => "F5", 64 => "F6",
        65 => "F7", 66 => "F8", 67 => "F9", 68 => "F10",
        69 => "NumLock", 70 => "ScrollLock",
        71 => "Num7", 72 => "Num8", 73 => "Num9", 74 => "Num-",
        75 => "Num4", 76 => "Num5", 77 => "Num6", 78 => "Num+",
        79 => "Num1", 80 => "Num2", 81 => "Num3", 82 => "Num0", 83 => "Num.",
        87 => "F11", 88 => "F12",
        96 => "NumEnter", 98 => "Num/",
        99 => "Print",
        102 => "Home", 103 => "↑", 104 => "PageUp",
        105 => "←", 106 => "→", 107 => "End", 108 => "↓",
        109 => "PageDown", 110 => "Insert", 111 => "Delete",
        113 => "Mute", 114 => "Vol-", 115 => "Vol+",
        119 => "Pause",
        139 => "Menu",
        125 => "Win", 126 => "Win",
        _ => return None,
    })
}

/// 修饰键 → 显示名（与 Windows 端一致：Ctrl / Alt / Shift / Win）
fn mod_name(code: u16) -> Option<&'static str> {
    Some(match code {
        29 | 97 => "Ctrl",   // KEY_LEFTCTRL / KEY_RIGHTCTRL
        56 | 100 => "Alt",   // KEY_LEFTALT / KEY_RIGHTALT
        42 | 54 => "Shift",  // KEY_LEFTSHIFT / KEY_RIGHTSHIFT
        125 | 126 => "Win",  // KEY_LEFTMETA / KEY_RIGHTMETA
        _ => return None,
    })
}

// ---------------------------------------------------------------- evdev

/// 一路设备事件：`(修饰键集合, 主键名)`。
enum Ev {
    /// 主键按下（含修饰键组合）
    Key(String),
    /// 仅修饰键按下（Windows 端也会显示「Ctrl」这种单修饰键气泡）
    Mods(String),
    /// 鼠标事件：1 左 2 右 3 中 4 上滚 5 下滚 0 纯移动（仅 mouse_follow 时发）
    Mouse(i32),
}

/// `/dev/input/event*` 里一条 input_event（64 位：timeval 16 + type 2 + code 2 + value 4）
const EV_SIZE: usize = 24;
const EV_KEY: u16 = 0x01;
const EV_REL: u16 = 0x02;
const REL_WHEEL: u16 = 0x08;
const BTN_LEFT: u16 = 0x110;
const BTN_RIGHT: u16 = 0x111;
const BTN_MIDDLE: u16 = 0x112;

fn spawn_devices(tx: Sender<Ev>, mouse_track: bool, mouse_follow: bool) {
    let Ok(rd) = std::fs::read_dir("/dev/input") else {
        log(&format!("读不到 /dev/input：{}", permission_hint()));
        return;
    };
    let mut opened = 0;
    for entry in rd.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("event") {
            continue;
        }
        let path = entry.path();
        let Ok(file) = std::fs::File::open(&path) else {
            continue;
        };
        opened += 1;
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut f = file;
            let mut buf = vec![0u8; EV_SIZE * 64];
            // 修饰键状态由本线程自己维护：evdev 的 press/release 就是真值，
            // 比 X11 的 GetAsyncKeyState 还准（后者在 Wayland 下根本不可用）。
            let mut mods: Vec<&'static str> = Vec::new();
            let mut last_move = Instant::now() - Duration::from_millis(200);
            loop {
                match f.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let mut off = 0;
                        while off + EV_SIZE <= n {
                            let etype = u16::from_le_bytes([buf[off + 16], buf[off + 17]]);
                            let code = u16::from_le_bytes([buf[off + 18], buf[off + 19]]);
                            let value = i32::from_le_bytes([
                                buf[off + 20], buf[off + 21], buf[off + 22], buf[off + 23],
                            ]);
                            off += EV_SIZE;

                            // 鼠标：左右中键按下 + 滚轮（对应 Windows 的 WH_MOUSE_LL 那套）
                            if mouse_track {
                                if etype == EV_KEY && value == 1 {
                                    let evt = match code {
                                        BTN_LEFT => Some(1),
                                        BTN_RIGHT => Some(2),
                                        BTN_MIDDLE => Some(3),
                                        _ => None,
                                    };
                                    if let Some(e) = evt {
                                        let _ = tx.send(Ev::Mouse(e));
                                        continue;
                                    }
                                } else if etype == EV_REL && code == REL_WHEEL {
                                    let e = if value > 0 { 4 } else { 5 };
                                    let _ = tx.send(Ev::Mouse(e));
                                    continue;
                                }
                            }

                            // 纯移动：只有在 mouse_follow=1 时才显示（Windows 默认不显示，
                            // 否则鼠标一动就不停弹气泡），并且限流 100ms 一次。
                            if mouse_follow && etype == EV_REL && (code == 0 || code == 1) {
                                if last_move.elapsed() >= Duration::from_millis(100) && value != 0 {
                                    last_move = Instant::now();
                                    let _ = tx.send(Ev::Mouse(0));
                                }
                                continue;
                            }

                            if etype != EV_KEY || value == 2 {
                                // value==2 是长按重复，不重复刷屏
                                continue;
                            }
                            if let Some(m) = mod_name(code) {
                                if value == 1 {
                                    if !mods.contains(&m) {
                                        mods.push(m);
                                    }
                                    let text = mods.join(" + ");
                                    let _ = tx.send(Ev::Mods(text));
                                } else if value == 0 {
                                    mods.retain(|x| *x != m);
                                }
                                continue;
                            }
                            if value != 1 {
                                continue;
                            }
                            let Some(k) = key_name(code) else { continue };
                            let mut parts: Vec<String> =
                                mods.iter().map(|s| s.to_string()).collect();
                            parts.push(k.to_string());
                            let _ = tx.send(Ev::Key(parts.join(" + ")));
                        }
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(200)),
                }
            }
        });
    }
    if opened == 0 {
        log(&format!("没有可读的输入设备：{}", permission_hint()));
    } else {
        log(&format!("已监听 {opened} 个输入设备"));
    }
}

fn permission_hint() -> &'static str {
    "需要读 /dev/input 的权限：sudo usermod -aG input $USER 后重新登录；\
     或写一条 udev 规则（KERNEL==\"event*\", SUBSYSTEM==\"input\", MODE=\"0640\", GROUP=\"input\"）"
}

// ---------------------------------------------------------------- 键帽尺寸

const KEY_CAP_MIN_W: i32 = 92;
const KEY_CAP_MIN_H: i32 = 46;
const CAP_PAD_X: i32 = 28;
const WIN_PAD: i32 = 12; // 窗口比键帽四周各多 12px（阴影/圆角留白）

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}

fn argb(a: u8, c: u32) -> u32 {
    ((a as u32) << 24) | (c & 0x00FF_FFFF)
}

/// 键帽尺寸：宽度 = 文字实测宽 + 左右内边距（不小于 92），超屏宽夹住。
fn keycap_size(font: &ab_glyph::FontVec, font_px: i32, screen_w: i32, text: &str) -> (i32, i32) {
    let scale = ab_glyph::PxScale::from(font_px as f32);
    let tw = key_text::measure(font, scale, text);
    let mut cap_w = (tw + CAP_PAD_X * 2).max(KEY_CAP_MIN_W);
    let max_w = (screen_w - 40).max(KEY_CAP_MIN_W);
    if cap_w > max_w {
        cap_w = max_w;
    }
    let cap_h = (font_px + 20).max(KEY_CAP_MIN_H);
    (cap_w, cap_h)
}

/// 放不下时按比例降字号（下限 12px），保证永不裁字。
fn fit_font_px(font: &ab_glyph::FontVec, font_px: i32, cap_w: i32, text: &str) -> i32 {
    let scale = ab_glyph::PxScale::from(font_px as f32);
    let tw = key_text::measure(font, scale, text);
    let avail = (cap_w - 24).max(24);
    if tw <= avail || tw == 0 {
        return font_px;
    }
    (((font_px as f32) * (avail as f32) / (tw as f32)).floor() as i32).max(12)
}

// ---------------------------------------------------------------- 绘制

fn fill_round_rect(buf: &mut [u32], w: i32, h: i32, x0: i32, y0: i32, x1: i32, y1: i32, r: i32, color: u32) {
    let (x0, y0) = (x0.max(0), y0.max(0));
    let (x1, y1) = (x1.min(w), y1.min(h));
    for py in y0..y1 {
        for px in x0..x1 {
            let dx = if px < x0 + r {
                (x0 + r - px) as i64
            } else if px >= x1 - r {
                (px - (x1 - r - 1)) as i64
            } else {
                0
            };
            let dy = if py < y0 + r {
                (y0 + r - py) as i64
            } else if py >= y1 - r {
                (py - (y1 - r - 1)) as i64
            } else {
                0
            };
            if dx * dx + dy * dy > (r as i64) * (r as i64) {
                continue;
            }
            buf[(py * w + px) as usize] = color;
        }
    }
}

/// 画一个键帽（4 种皮肤，与 Windows 端同名同观感）
#[allow(clippy::too_many_arguments)]
fn draw_keycap(
    buf: &mut [u32],
    w: i32,
    h: i32,
    font: &ab_glyph::FontVec,
    conf: &Conf,
    text: &str,
    cap_w: i32,
    cap_h: i32,
    alpha: u8,
) {
    let x = (w - cap_w) / 2;
    let y = (h - cap_h) / 2;
    let bg = if conf.dark { rgb(24, 24, 28) } else { rgb(240, 240, 244) };
    let fg = if conf.dark { rgb(255, 255, 255) } else { rgb(20, 20, 24) };
    let edge = if conf.dark { rgb(70, 74, 84) } else { rgb(190, 195, 205) };
    let side = if conf.dark { rgb(40, 42, 50) } else { rgb(215, 218, 226) };
    let r = 10;

    match conf.keycap {
        1 => {
            // laptop：主体 + 底部厚下沿
            fill_round_rect(buf, w, h, x, y, x + cap_w, y + cap_h - 6, r, argb(alpha, bg));
            fill_round_rect(buf, w, h, x + 2, y + cap_h - 8, x + cap_w - 2, y + cap_h, 8, argb(alpha, edge));
        }
        2 => {
            // lowprofile：扁平 + 细边（边用 1px 矩形描边近似）
            fill_round_rect(buf, w, h, x, y, x + cap_w, y + cap_h, r, argb(alpha, bg));
            for py in y..(y + cap_h) {
                for px in [x, x + cap_w - 1] {
                    if px >= 0 && px < w && py >= 0 && py < h {
                        buf[(py * w + px) as usize] = argb(alpha, edge);
                    }
                }
            }
            for px in x..(x + cap_w) {
                for py in [y, y + cap_h - 1] {
                    if px >= 0 && px < w && py >= 0 && py < h {
                        buf[(py * w + px) as usize] = argb(alpha, edge);
                    }
                }
            }
        }
        3 => {
            // pbt：下侧深 + 顶面亮
            fill_round_rect(buf, w, h, x, y + 6, x + cap_w, y + cap_h, r, argb(alpha, side));
            fill_round_rect(buf, w, h, x, y, x + cap_w, y + cap_h - 8, r, argb(alpha, bg));
        }
        _ => {
            fill_round_rect(buf, w, h, x, y, x + cap_w, y + cap_h, r, argb(alpha, bg));
        }
    }

    // 文字居中：按实测宽算左端，基线取 键帽垂直中心 + 字号 0.35（近似视觉居中）
    let px = fit_font_px(font, conf.font_px, cap_w, text);
    let scale = ab_glyph::PxScale::from(px as f32);
    let tw = key_text::measure(font, scale, text);
    let tx = x + (cap_w - tw) / 2;
    let baseline = y + cap_h / 2 + (px as f32 * 0.35) as i32;
    key_text::draw_text(font, scale, buf, w, h, text, tx, baseline, argb(alpha, fg));
}

// ---------------------------------------------------------------- 鼠标指示器
// 对应 Windows 端 `draw_mouse_icon`：白色鼠标轮廓 + 顶部竖线 + 滚轮槽，
// 左 / 右 / 中键与滚轮用绿色高亮。全部几何按 `indicator_size/50` 缩放。

const MOUSE_ICON_W: i32 = 44;
const MOUSE_ICON_H: i32 = 52;

fn mouse_size(conf: &Conf) -> (i32, i32) {
    let s = conf.indicator_size as f32 / 50.0;
    (
        ((MOUSE_ICON_W as f32 * s).round() as i32).max(20),
        ((MOUSE_ICON_H as f32 * s).round() as i32).max(24),
    )
}

#[inline]
fn put(buf: &mut [u32], w: i32, h: i32, x: i32, y: i32, color: u32) {
    if x >= 0 && y >= 0 && x < w && y < h {
        buf[(y * w + x) as usize] = color;
    }
}

/// 实心圆，用作「画笔笔头」：所有描边都由它沿路径盖印而成。
fn stamp(buf: &mut [u32], w: i32, h: i32, cx: f32, cy: f32, r: f32, color: u32) {
    let r2 = r * r;
    for py in (cy - r).floor() as i32..=(cy + r).ceil() as i32 {
        for px in (cx - r).floor() as i32..=(cx + r).ceil() as i32 {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            if dx * dx + dy * dy <= r2 {
                put(buf, w, h, px, py, color);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn stroke(buf: &mut [u32], w: i32, h: i32, x0: f32, y0: f32, x1: f32, y1: f32, thick: f32, color: u32) {
    let (dx, dy) = (x1 - x0, y1 - y0);
    let steps = (((dx * dx + dy * dy).sqrt()).max(1.0) * 2.0) as i32;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        stamp(buf, w, h, x0 + dx * t, y0 + dy * t, thick / 2.0, color);
    }
}

#[allow(clippy::too_many_arguments)]
fn stroke_ellipse(buf: &mut [u32], w: i32, h: i32, cx: f32, cy: f32, rx: f32, ry: f32, thick: f32, color: u32) {
    let steps = (((rx + ry) * 8.0) as i32).max(24);
    for i in 0..steps {
        let a = std::f32::consts::TAU * i as f32 / steps as f32;
        stamp(buf, w, h, cx + rx * a.cos(), cy + ry * a.sin(), thick / 2.0, color);
    }
}

#[allow(clippy::too_many_arguments)]
fn stroke_round_rect(
    buf: &mut [u32], w: i32, h: i32,
    x0: f32, y0: f32, x1: f32, y1: f32,
    r: f32, thick: f32, color: u32,
) {
    let (l, t, rr, b) = (x0 + r, y0 + r, x1 - r, y1 - r);
    stroke(buf, w, h, l, y0, rr, y0, thick, color);
    stroke(buf, w, h, l, y1, rr, y1, thick, color);
    stroke(buf, w, h, x0, t, x0, b, thick, color);
    stroke(buf, w, h, x1, t, x1, b, thick, color);
    for (ccx, ccy, a0) in [(l, t, 180.0f32), (rr, t, 270.0), (rr, b, 0.0), (l, b, 90.0)] {
        let steps = ((r * 8.0) as i32).max(8);
        for i in 0..=steps {
            let a = (a0 + 90.0 * i as f32 / steps as f32).to_radians();
            stamp(buf, w, h, ccx + r * a.cos(), ccy + r * a.sin(), thick / 2.0, color);
        }
    }
}

fn fill_triangle(buf: &mut [u32], w: i32, h: i32, p0: (f32, f32), p1: (f32, f32), p2: (f32, f32), color: u32) {
    let x_min = p0.0.min(p1.0).min(p2.0).floor() as i32;
    let x_max = p0.0.max(p1.0).max(p2.0).ceil() as i32;
    let y_min = p0.1.min(p1.1).min(p2.1).floor() as i32;
    let y_max = p0.1.max(p1.1).max(p2.1).ceil() as i32;
    let cross = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| {
        (a.0 - b.0) * (c.1 - b.1) - (c.0 - b.0) * (a.1 - b.1)
    };
    for py in y_min..=y_max {
        for px in x_min..=x_max {
            let p = (px as f32 + 0.5, py as f32 + 0.5);
            let (d1, d2, d3) = (cross(p, p0, p1), cross(p, p1, p2), cross(p, p2, p0));
            let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
            let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
            if !(neg && pos) {
                put(buf, w, h, px, py, color);
            }
        }
    }
}

/// 画鼠标指示器。`evt`：0 无高亮 1 左 2 右 3 中 4 上滚 5 下滚。
fn draw_mouse_icon(buf: &mut [u32], w: i32, h: i32, conf: &Conf, evt: i32, alpha: u8) {
    let s = conf.indicator_size as f32 / 50.0;
    let white = argb(alpha, rgb(255, 255, 255));
    let green = argb(alpha, rgb(0, 255, 106));
    let pw = (3.0 * s).max(2.0);

    // 机身：椭圆 (2,2)-(37,48)；顶部竖线 (19,2)-(19,11)
    stroke_ellipse(buf, w, h, 19.5 * s, 25.0 * s, 17.5 * s, 23.0 * s, pw, white);
    stroke(buf, w, h, 19.0 * s, 2.5 * s, 19.0 * s, 11.0 * s, pw, white);

    // 滚轮槽 (16,11)-(23,23)：中键 / 滚轮时变绿
    let wheel = if matches!(evt, 3 | 4 | 5) { green } else { white };
    stroke_round_rect(buf, w, h, 16.0 * s, 11.0 * s, 23.0 * s, 23.0 * s, 3.5 * s, pw, wheel);

    match evt {
        // 左键圈 (2,4)-(13,16)，右键圈 (30,4)-(41,16)
        1 => stroke_ellipse(buf, w, h, 7.5 * s, 10.0 * s, 5.5 * s, 6.0 * s, pw, green),
        2 => stroke_ellipse(buf, w, h, 35.5 * s, 10.0 * s, 5.5 * s, 6.0 * s, pw, green),
        4 => {
            stroke(buf, w, h, 19.0 * s, 22.0 * s, 19.0 * s, 13.5 * s, pw, green);
            fill_triangle(buf, w, h, (15.0 * s, 14.0 * s), (23.0 * s, 14.0 * s), (19.0 * s, 9.5 * s), green);
        }
        5 => {
            stroke(buf, w, h, 19.0 * s, 13.5 * s, 19.0 * s, 22.0 * s, pw, green);
            fill_triangle(buf, w, h, (15.0 * s, 21.5 * s), (23.0 * s, 21.5 * s), (19.0 * s, 26.0 * s), green);
        }
        _ => {}
    }
}

/// 圆角抠角：把窗口四角之外置透明（ARGB 0），配合合成器就是圆角
fn round_corners(buf: &mut [u32], w: i32, h: i32, r: i32) {
    for py in 0..h {
        for px in 0..w {
            let dx = if px < r {
                (r - px) as i64
            } else if px >= w - r {
                (px - (w - r - 1)) as i64
            } else {
                0
            };
            let dy = if py < r {
                (r - py) as i64
            } else if py >= h - r {
                (py - (h - r - 1)) as i64
            } else {
                0
            };
            if dx * dx + dy * dy > (r as i64) * (r as i64) {
                buf[(py * w + px) as usize] = 0;
            }
        }
    }
}

// ---------------------------------------------------------------- X11 窗口

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::*;
use x11rb::wrapper::ConnectionExt as _;

struct Bubble {
    conn: x11rb::rust_connection::RustConnection,
    win: Window,
    gc: Gcontext,
    depth: u8,
    sw: i32,
    sh: i32,
    mapped: bool,
}

impl Bubble {
    fn open() -> Result<Self, String> {
        let (conn, screen_idx) = x11rb::connect(None).map_err(|e| {
            format!(
                "connect: {e}（DISPLAY={:?} XAUTHORITY={:?}）",
                std::env::var("DISPLAY").unwrap_or_default(),
                std::env::var("XAUTHORITY").unwrap_or_default()
            )
        })?;
        let screen = conn
            .setup()
            .roots
            .get(screen_idx)
            .ok_or_else(|| "setup 里没有当前 screen".to_string())?;
        let (sw, sh) = (screen.width_in_pixels as i32, screen.height_in_pixels as i32);
        let root = screen.root;
        // 32 位深度优先（半透明圆角）；没有就退回根视觉（不透明）
        let depth32 = screen.allowed_depths.iter().find(|d| d.depth == 32);
        let (visual_id, depth) = match depth32 {
            Some(d) => (d.visuals[0].visual_id, 32u8),
            None => (screen.root_visual, screen.root_depth),
        };
        let mut aux = CreateWindowAux::new()
            .event_mask(EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY)
            .override_redirect(1)
            .border_pixel(0);
        if depth == 32 {
            let cm = conn.generate_id().map_err(|e| format!("generate_id: {e}"))?;
            conn.create_colormap(ColormapAlloc::NONE, cm, root, visual_id)
                .map_err(|e| format!("create_colormap: {e}"))?
                .check()
                .map_err(|e| format!("create_colormap reply: {e}"))?;
            aux = aux.colormap(cm);
        }
        let win = conn.generate_id().map_err(|e| format!("generate_id: {e}"))?;
        conn.create_window(depth, win, root, -200, -200, 10, 10, 0, WindowClass::INPUT_OUTPUT, visual_id, &aux)
            .map_err(|e| format!("create_window: {e}"))?
            .check()
            .map_err(|e| format!("create_window reply: {e}"))?;
        let gc = conn.generate_id().map_err(|e| format!("generate_id: {e}"))?;
        conn.create_gc(gc, win, &CreateGCAux::new().graphics_exposures(0))
            .map_err(|e| format!("create_gc: {e}"))?
            .check()
            .map_err(|e| format!("create_gc reply: {e}"))?;
        // WM_CLASS 方便 xprop / 排障认窗口（与面板同做法）
        if let Ok(cookie) = conn.intern_atom(false, b"WM_CLASS") {
            if let Ok(atom) = cookie.reply() {
                let _ = conn.change_property8(
                    PropMode::REPLACE,
                    win,
                    atom.atom,
                    AtomEnum::STRING,
                    b"dada-keyviz\0dada-keyviz\0",
                );
            }
        }
        conn.flush().map_err(|e| format!("flush: {e}"))?;
        Ok(Self { conn, win, gc, depth, sw, sh, mapped: false })
    }

    fn pos(&self, conf: &Conf, bw: i32, bh: i32) -> (i32, i32) {
        match conf.position {
            1 => ((self.sw - bw) / 2, 40),
            2 => (20, self.sh - bh - 120),
            3 => (self.sw - bw - 20, self.sh - bh - 120),
            4 => (20, 40),
            5 => (self.sw - bw - 20, 40),
            _ => ((self.sw - bw) / 2, self.sh - bh - 120),
        }
    }

    /// 画一帧键帽（`alpha` 为整体不透明度，用于淡入淡出）
    fn paint(&mut self, font: &ab_glyph::FontVec, conf: &Conf, text: &str, alpha: u8) -> bool {
        let (cap_w, cap_h) = keycap_size(font, conf.font_px, self.sw, text);
        let (bw, bh) = (cap_w + WIN_PAD * 2, cap_h + WIN_PAD * 2);
        let mut buf = vec![0u32; (bw * bh) as usize];
        draw_keycap(&mut buf, bw, bh, font, conf, text, cap_w, cap_h, alpha);
        round_corners(&mut buf, bw, bh, 14);
        self.blit(&buf, bw, bh, conf)
    }

    /// 画一帧鼠标指示器（透明背景，不抠角）
    fn paint_mouse(&mut self, conf: &Conf, evt: i32, alpha: u8) -> bool {
        let (iw, ih) = mouse_size(conf);
        let (bw, bh) = (iw + WIN_PAD * 2, ih + WIN_PAD * 2);
        // 先按图标自身尺寸画，再整体平移 WIN_PAD 贴进带留白的窗口
        let mut icon = vec![0u32; (iw * ih) as usize];
        draw_mouse_icon(&mut icon, iw, ih, conf, evt, alpha);
        let mut buf = vec![0u32; (bw * bh) as usize];
        for py in 0..ih {
            for px in 0..iw {
                buf[((py + WIN_PAD) * bw + px + WIN_PAD) as usize] = icon[(py * iw + px) as usize];
            }
        }
        self.blit(&buf, bw, bh, conf)
    }

    fn blit(&mut self, buf: &[u32], bw: i32, bh: i32, conf: &Conf) -> bool {
        let (x, y) = self.pos(conf, bw, bh);
        let bytes: Vec<u8> = buf.iter().flat_map(|p| p.to_le_bytes()).collect();
        let _ = self.conn.configure_window(
            self.win,
            &ConfigureWindowAux::new()
                .x(x)
                .y(y)
                .width(bw as u32)
                .height(bh as u32),
        );
        let _ = self.conn.put_image(
            ImageFormat::Z_PIXMAP,
            self.win,
            self.gc,
            bw as u16,
            bh as u16,
            0,
            0,
            0,
            self.depth,
            &bytes,
        );
        if !self.mapped {
            let _ = self.conn.map_window(self.win);
            self.mapped = true;
        }
        self.conn.flush().is_ok()
    }

    fn hide(&mut self) {
        if self.mapped {
            let _ = self.conn.unmap_window(self.win);
            self.mapped = false;
        }
        let _ = self.conn.flush();
    }
}

// ---------------------------------------------------------------- 动画状态

const STAGE_HIDDEN: u8 = 0;
const STAGE_IN: u8 = 1;
const STAGE_HOLD: u8 = 2;
const STAGE_OUT: u8 = 3;

struct Anim {
    stage: u8,
    alpha: f32,
    target: f32,
    since: Instant,
    text: String,
    /// `Some(evt)` 时画鼠标指示器，`None` 时画键帽
    mouse: Option<i32>,
}

impl Anim {
    fn new() -> Self {
        Self {
            stage: STAGE_HIDDEN,
            alpha: 0.0,
            target: 0.0,
            since: Instant::now(),
            text: String::new(),
            mouse: None,
        }
    }

    fn show(&mut self, text: String, conf: &Conf) {
        self.text = text;
        self.mouse = None;
        self.stage = STAGE_IN;
        self.target = conf.opacity as f32 / 255.0;
        self.since = Instant::now();
    }

    fn show_mouse(&mut self, evt: i32, conf: &Conf) {
        self.text.clear();
        self.mouse = Some(evt);
        self.stage = STAGE_IN;
        self.target = conf.opacity as f32 / 255.0;
        self.since = Instant::now();
    }

    /// 按当前模式重画（鼠标 / 键帽二选一，避免两套调用散在循环里）
    fn paint(&self, bubble: &mut Bubble, font: &ab_glyph::FontVec, conf: &Conf, alpha: u8) {
        match self.mouse {
            Some(evt) => {
                let _ = bubble.paint_mouse(conf, evt, alpha);
            }
            None => {
                let _ = bubble.paint(font, conf, &self.text, alpha);
            }
        }
    }
}

// ---------------------------------------------------------------- 入口

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let conf = load_conf();

    // 自测：不建窗、不读设备，只验证「长组合的键帽宽度容得下文字」。
    // 与 Windows 端 `--selftest` 同一份用例，两端行为可以直接对照。
    if args.iter().any(|a| a == "--selftest") {
        let Some(font) = key_text::load_font() else {
            println!("没找到可用的 CJK 字体（可用 DADA_KEYVIZ_FONT 指定）");
            return;
        };
        let sw = 1920; // 自测按常见笔记本宽度算上限，不依赖当前是否有 X 会话
        let mut ok = true;
        for t in [
            "A", "F1", "Esc", "Ctrl + C", "Shift + A", "PageDown",
            "Ctrl + Alt + Del", "Ctrl + Alt + Shift + Space",
            "Ctrl + Alt + Shift + Win + PageDown + Insert",
        ] {
            let (cw, ch) = keycap_size(&font, conf.font_px, sw, t);
            let px = fit_font_px(&font, conf.font_px, cw, t);
            let scale = ab_glyph::PxScale::from(px as f32);
            let tw = key_text::measure(&font, scale, t);
            let fits = tw <= cw - 12;
            ok &= fits;
            println!(
                "{:<48} 文本宽={:>4}px 字号={:>2}px 键帽={}x{} 窗口={}x{} 容纳={}",
                t, tw, px, cw, ch, cw + WIN_PAD * 2, ch + WIN_PAD * 2,
                if fits { "true" } else { "false" }
            );
        }
        println!("总体：{}", if ok { "全部完整显示" } else { "仍有裁字" });
        let (iw, ih) = mouse_size(&conf);
        println!(
            "鼠标指示器：图标 {}x{} 窗口 {}x{}（indicator_size={}）",
            iw, ih, iw + WIN_PAD * 2, ih + WIN_PAD * 2, conf.indicator_size
        );
        return;
    }

    // `--once "Ctrl + C"`：只画一次就退出（用来确认窗口能显示、位置对不对）
    let once_text = args
        .iter()
        .position(|a| a == "--once")
        .and_then(|i| args.get(i + 1))
        .cloned();

    if !conf.enabled && once_text.is_none() {
        log("Keyviz 未启用（~/.config/dada/keyviz.conf 里 enabled=0），退出");
        return;
    }

    // 单实例：在 XDG_RUNTIME_DIR 里占一个 Unix socket。
    // 用 socket 而不是 pid 文件：进程被 kill -9 后 socket 文件还在但 bind 会
    // 返回 AddrInUse 之外的错误；这里统一「bind 失败 = 已有实例」处理，
    // 与 Windows 端 CreateMutexW 同语义，且不需要引 libc。
    let sock_path = std::env::var("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from("/tmp"))
        .join("dada-keyviz.sock");
    let _listener = if once_text.is_none() {
        // 先探一下：能连上说明真有实例在跑；连不上就把旧 socket 文件清掉再 bind。
        match std::os::unix::net::UnixStream::connect(&sock_path) {
            Ok(_) => {
                log("已有一个 dada-keyviz 在运行，退出");
                return;
            }
            Err(_) => {
                let _ = std::fs::remove_file(&sock_path);
            }
        }
        match std::os::unix::net::UnixListener::bind(&sock_path) {
            Ok(l) => Some(l),
            Err(e) => {
                log(&format!("单实例锁失败：{e}（继续运行，可能出现两个气泡）"));
                None
            }
        }
    } else {
        None
    };

    let Some(font) = key_text::load_font() else {
        log("没找到可用的 CJK 字体，无法绘制（可用 DADA_KEYVIZ_FONT 指定 ttc/otf）");
        return;
    };

    let mut bubble = match Bubble::open() {
        Ok(b) => b,
        Err(e) => {
            log(&format!("X11 初始化失败：{e}（Wayland 会话需要 XWayland 在跑）"));
            return;
        }
    };
    log(&format!(
        "启动：屏幕 {}x{} 字号 {}px 时长 {}ms 位置 {} 皮肤 {} 鼠标 {}",
        bubble.sw, bubble.sh, conf.font_px, conf.duration_ms, conf.position, conf.keycap,
        if conf.mouse_track { "开" } else { "关" }
    ));

    if let Some(t) = once_text {
        let _ = bubble.paint(&font, &conf, &t, conf.opacity);
        std::thread::sleep(Duration::from_millis(conf.duration_ms));
        bubble.hide();
        return;
    }

    let (tx, rx) = channel::<Ev>();
    spawn_devices(tx, conf.mouse_track, conf.mouse_follow);

    let mut anim = Anim::new();
    let tick = Duration::from_millis(16);
    loop {
        // 收到事件 → 显示新文本
        match rx.recv_timeout(tick) {
            Ok(Ev::Key(t)) | Ok(Ev::Mods(t)) => {
                if !t.is_empty() {
                    anim.show(t, &conf);
                    let a = (anim.alpha * 255.0) as u8;
                    anim.paint(&mut bubble, &font, &conf, a);
                }
            }
            Ok(Ev::Mouse(e)) => {
                anim.show_mouse(e, &conf);
                let a = (anim.alpha * 255.0) as u8;
                anim.paint(&mut bubble, &font, &conf, a);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                log("所有输入设备线程都退出了（权限被收回？），退出");
                break;
            }
        }

        // 动画推进：淡入 120ms → 停留 duration → 淡出 120ms → 隐藏
        let now = Instant::now();
        let dt = now.duration_since(anim.since).as_millis() as u64;
        match anim.stage {
            STAGE_IN => {
                anim.alpha = (dt as f32 / 120.0).min(anim.target);
                if dt >= 120 {
                    anim.alpha = anim.target;
                    anim.stage = STAGE_HOLD;
                    anim.since = now;
                }
                let a = (anim.alpha * 255.0) as u8;
                anim.paint(&mut bubble, &font, &conf, a);
            }
            STAGE_HOLD => {
                if dt >= conf.duration_ms {
                    anim.stage = STAGE_OUT;
                    anim.since = now;
                }
            }
            STAGE_OUT => {
                let a = (anim.target * (1.0 - dt as f32 / 120.0)).max(0.0);
                if dt >= 120 {
                    anim.alpha = 0.0;
                    anim.stage = STAGE_HIDDEN;
                    bubble.hide();
                } else {
                    let a8 = (a * 255.0) as u8;
                    anim.paint(&mut bubble, &font, &conf, a8);
                }
            }
            _ => {}
        }

        // X 事件：EXPOSE 时补画一帧（合成器重排后不会自己重绘）
        while let Ok(Some(ev)) = bubble.conn.poll_for_event() {
            use x11rb::protocol::Event;
            if let Event::Expose(_) = ev {
                if anim.stage != STAGE_HIDDEN {
                    let a = (anim.alpha * 255.0) as u8;
                    anim.paint(&mut bubble, &font, &conf, a);
                }
            }
        }
    }

    // 退出时清掉 socket 文件，下次启动不会因残留文件误判（bind 会直接覆盖）
    if let Some(_) = _listener {
        let _ = std::fs::remove_file(&sock_path);
    }
}
