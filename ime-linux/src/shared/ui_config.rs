//! 哒哒输入法 Linux 端的统一视觉令牌（候选面板 / 设置窗共用）。
//!
//! 【为什么和 Windows 长得一样】字段、默认值、画法推导全部对齐
//! `dada-tsf/src/config.rs`（`Palette` + `default_palette(dark)`）与
//! `dada-tsf/src/theme.rs`（`blend` / `mix` / 四种背景样式）。Windows 从注册表取，
//! 这里从一个纯文本 conf 取 —— 同一份语义，两端才不会出现"改了配置只生效一半"。
//!
//! 配置文件：`$XDG_CONFIG_HOME/dada/ui.conf`，`key=value` 一行一项，`#` 起注释。
//! 颜色一律写 6 位十六进制 `RRGGBB`（不是 Windows 的 COLORREF 字节序，别照抄过去）。

use std::path::PathBuf;

/// 一面 IME 表面需要的配色（值都是 0xRRGGBB）
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub back: u32,
    pub text: u32,
    pub hilited_back: u32,
    pub hilited_text: u32,
    pub comment: u32,
    pub label: u32,
    pub border: u32,
}

impl Palette {
    /// 与 Windows `config.rs::default_palette(dark)` 逐值一致
    pub fn dark() -> Self {
        Self {
            back: 0x2B2B2B,
            text: 0xEEEEEE,
            hilited_back: 0x17BFCE, // 品牌青绿
            hilited_text: 0x14181A, // 青绿底偏亮，配深墨字才读得清
            comment: 0xAAAAAA,
            label: 0x888888,
            border: 0x444444,
        }
    }

    pub fn light() -> Self {
        Self {
            back: 0xF2F2F2,
            text: 0x1A1A1A,
            hilited_back: 0xF6823B,
            hilited_text: 0xFFFFFF,
            comment: 0x666666,
            label: 0x888888,
            border: 0xD0D0D0,
        }
    }
}

/// 0 纯色 1 毛玻璃 2 流光 3 星点（与 Windows 设置「候选窗背景样式」同一套编号）
#[derive(Clone, Debug)]
pub struct Tokens {
    pub pal: Palette,
    /// 字符像素高。Windows 默认 13 磅 → `point * 4 / 3` = 17px
    pub font_px: i32,
    pub bg_style: u32,
    /// 深色模式（面板透明底靠它，Windows 端由系统主题推导）
    pub dark: bool,
}

impl Tokens {
    pub fn defaults(dark: bool) -> Self {
        Self {
            pal: if dark { Palette::dark() } else { Palette::light() },
            font_px: 17,
            bg_style: 0,
            dark,
        }
    }
}

pub fn conf_path() -> PathBuf {
    if let Ok(p) = std::env::var("DADA_UI_CONF") {
        return PathBuf::from(p);
    }
    let base = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into())).join(".config")
        });
    base.join("dada").join("ui.conf")
}

/// 系统深浅色。KWin/Plasma 会话里 `gsettings` 不一定存在，所以先看 kdeglobals，
/// 再退 gsettings，都没有就按浅色（与 Windows 端"读不到就浅色"一致）。
fn system_dark() -> bool {
    if let Ok(v) = std::env::var("DADA_PANEL_DARK") {
        return v == "1" || v.eq_ignore_ascii_case("true");
    }
    let home = match std::env::var("HOME") {
        Ok(h) => h,
        Err(_) => return false,
    };
    if let Ok(text) = std::fs::read_to_string(PathBuf::from(&home).join(".config/kdeglobals")) {
        let mut in_general = false;
        for line in text.lines() {
            let l = line.trim();
            if l.starts_with('[') {
                in_general = l.eq_ignore_ascii_case("[general]");
                continue;
            }
            if in_general {
                if let Some(v) = l.strip_prefix("ColorScheme=") {
                    if v.to_lowercase().contains("dark") {
                        return true;
                    }
                }
            }
        }
    }
    std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("dark"))
        .unwrap_or(false)
}

fn hex_color(v: &str) -> Option<u32> {
    u32::from_str_radix(v.trim().trim_start_matches('#'), 16).ok()
}

/// 读 conf（缺文件/缺项/坏值都退回默认，绝不因为配置写坏而画不出候选窗）。
///
/// 两遍：先定深浅色（基色随它整套换），再用显式写过的颜色覆盖对应通道 ——
/// 否则"写了 dark=1 但没写颜色"和"颜色与 dark 的先后顺序"会互相影响结果。
pub fn load() -> Tokens {
    // kv 借的是 text 的行切片，所以 text 必须活到函数结束（缺文件就当空配置）
    let text = std::fs::read_to_string(conf_path()).unwrap_or_default();
    let mut kv: Vec<(&str, &str)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            kv.push((k.trim(), v.trim()));
        }
    }
    let get = |key: &str| kv.iter().rev().find(|(k, _)| *k == key).map(|(_, v)| *v);
    let color = |key: &str| get(key).and_then(hex_color);

    let dark = match get("dark") {
        Some("1") | Some("true") => true,
        Some("0") | Some("false") => false,
        _ => system_dark(),
    };
    let mut t = Tokens::defaults(dark);
    if let Some(n) = get("font_px").and_then(|v| v.parse::<i32>().ok()) {
        t.font_px = n.clamp(11, 48);
    }
    if let Some(n) = get("bg_style").and_then(|v| v.parse::<u32>().ok()) {
        t.bg_style = n.min(3);
    }
    let pal = &mut t.pal;
    let overrides = [
        ("back", &mut pal.back),
        ("text", &mut pal.text),
        ("hilited_back", &mut pal.hilited_back),
        ("hilited_text", &mut pal.hilited_text),
        ("comment_text", &mut pal.comment),
        ("label_text", &mut pal.label),
        ("border", &mut pal.border),
    ];
    for (key, slot) in overrides {
        if let Some(c) = color(key) {
            *slot = c;
        }
    }
    t
}

/// 明度平移（同通道加减 delta），毛玻璃高光/暗部用 —— 与 Windows `theme::blend` 同式
pub fn blend(c: u32, delta: i32) -> u32 {
    let r = ((c & 0xFF) as i32 + delta).clamp(0, 255) as u32;
    let g = (((c >> 8) & 0xFF) as i32 + delta).clamp(0, 255) as u32;
    let b = (((c >> 16) & 0xFF) as i32 + delta).clamp(0, 255) as u32;
    r | (g << 8) | (b << 16)
}

/// 两色线性插值（t=0 全 a，t=1 全 b），流光/星点取主题色用
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let l = |x: u32, y: u32| (x as f32 * (1.0 - t) + y as f32 * t) as u32;
    let (ar, ag, ab) = (a & 0xFF, (a >> 8) & 0xFF, (a >> 16) & 0xFF);
    let (br, bg, bb) = (b & 0xFF, (b >> 8) & 0xFF, (b >> 16) & 0xFF);
    l(ar, br) | (l(ag, bg) << 8) | (l(ab, bb) << 16)
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
