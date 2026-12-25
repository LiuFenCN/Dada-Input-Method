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

/// 引擎运行态文件（面板画托盘图标要看它）。
///
/// 【为什么不直接走 D-Bus 问引擎】引擎对象在 IBus 私有总线上、按需 spawn/销毁，
/// 面板要拿到"现在是不是双拼"就得跟着引擎生命周期重连、重订阅；一个原子写的
/// 小文件把这条耦合彻底切断（引擎没跑时面板照样有得读），代价只是 500ms 延迟。
pub fn state_path() -> PathBuf {
    let base = std::env::var("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into())).join(".cache")
        });
    base.join("dada").join("state")
}

/// 引擎写、面板读的运行态。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// 全拼 / 双拼 / 五笔 / 英文（英文=直通态，与具体中文方案解耦）
    pub mode: String,
    /// 双拼方案名（flypy 等），仅 mode=双拼 时有意义
    pub dp_scheme: String,
    /// 已开启的模糊音，逗号分隔（zh,ch,sh,ng,hf）
    pub fuzzy: String,
}

impl State {
    /// 托盘图标上的字：中/双/五/英（英文档必须一眼分得出来，否则用户以为打不出中文；
    /// 五笔同理——字根码只收 a–y，误当成拼音会以为"坏了"）
    pub fn glyph(&self) -> &'static str {
        match self.mode.as_str() {
            "双拼" => "双",
            "五笔" => "五",
            "英文" => "英",
            _ => "中",
        }
    }
}

fn read_kv(path: &PathBuf) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        return out;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            out.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    out
}

/// conf 的修改时间（面板/引擎据此判断"配置被人改过了"）
pub fn conf_mtime() -> Option<std::time::SystemTime> {
    std::fs::metadata(conf_path()).ok().and_then(|m| m.modified().ok())
}

pub fn state_mtime() -> Option<std::time::SystemTime> {
    std::fs::metadata(state_path()).ok().and_then(|m| m.modified().ok())
}

pub fn read_state() -> State {
    let kv = read_kv(&state_path());
    let get = |k: &str| {
        kv.iter()
            .rev()
            .find(|(a, _)| a == k)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    State {
        mode: get("mode"),
        dp_scheme: get("dp_scheme"),
        fuzzy: get("fuzzy"),
    }
}

/// 原子写（tmp + rename），面板轮询时不会读到半截。
pub fn write_state(s: &State) {
    let path = state_path();
    if std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new("/tmp"))).is_err() {
        return;
    }
    let text = format!("mode={}\ndp_scheme={}\nfuzzy={}\n", s.mode, s.dp_scheme, s.fuzzy);
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// 设置窗写回配置用的单项更新：保留其它行与注释，改不动就追加。
pub fn set_value(key: &str, value: &str) -> std::io::Result<()> {
    let path = conf_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let mut out = String::new();
    let mut done = false;
    for line in old.lines() {
        let trimmed = line.trim();
        match trimmed.split_once('=') {
            Some((k, _)) if k.trim() == key && !trimmed.starts_with('#') => {
                out.push_str(&format!("{key}={value}\n"));
                done = true;
            }
            _ => out.push_str(line),
        }
        out.push('\n');
    }
    if !done {
        out.push_str(&format!("{key}={value}\n"));
    }
    let tmp = path.with_extension("conf.tmp");
    std::fs::write(&tmp, &out)?;
    std::fs::rename(&tmp, &path)
}

/// 引擎侧配置（与视觉令牌同一个 conf，见文件头说明）。
///
/// 🔴 这里**只放 Linux 引擎真正认的项**。Windows 端设置里的"自学习词条"在
/// Linux 还没有落点（引擎从不写 user_dict，v53 那套选词/误选降权逻辑没移植），
/// 所以先不摆一个改了没用的假开关 —— 见任务 #28。
#[derive(Clone, Debug, PartialEq)]
pub struct EngineConf {
    /// pinyin / double / wubi（英文直通由 `ascii` 单独表达，不再混进方案）
    pub mode: String,
    /// flypy / natural / abc / mspy / sogou / ziguang / ls17 / shoudao
    pub dp_scheme: String,
    /// 逗号分隔的模糊音位：zh,ch,sh,ng,hf
    pub fuzzy: String,
    /// 中/英：true = 英文直通（字母原样交给应用，不走候选/联想）
    pub ascii: bool,
}

impl Default for EngineConf {
    fn default() -> Self {
        Self {
            mode: "pinyin".into(),
            dp_scheme: "flypy".into(),
            fuzzy: String::new(),
            ascii: false,
        }
    }
}

/// 中文方案名（`pinyin`/`double`/`wubi`）→ 运行态与界面用的中文名；`english` 仅兼容旧 conf。
/// 与 `dada-ibus.rs::Mode::name()` 逐串一致 —— 托盘按这个名字取"中/双/五/英"。
pub fn mode_display(mode: &str) -> &'static str {
    match mode.trim().to_ascii_lowercase().as_str() {
        "double" | "dp" | "双拼" => "双拼",
        "wubi" | "wb" | "五笔" | "五笔86" => "五笔",
        "english" | "en" | "英文" => "英文",
        _ => "全拼",
    }
}

impl EngineConf {
    /// 设置窗改完方案后直接按 conf 补一份运行态（不等引擎下一次按键回写）。
    pub fn to_state(&self) -> State {
        State {
            mode: if self.ascii {
                "英文".to_string()
            } else {
                mode_display(&self.mode).to_string()
            },
            dp_scheme: self.dp_scheme.clone(),
            fuzzy: self.fuzzy.clone(),
        }
    }
}

fn parse_bool(s: &str) -> bool {
    matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")
}

/// 读引擎配置。环境变量优先（开发/打包入口用），其次 conf，最后默认值。
pub fn engine_conf() -> EngineConf {
    let kv = read_kv(&conf_path());
    let get = |env: &str, key: &str, def: &str| -> String {
        if let Ok(v) = std::env::var(env) {
            let v = v.trim().to_string();
            if !v.is_empty() {
                return v;
            }
        }
        kv.iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| def.to_string())
    };
    let raw_mode = get("DADA_MODE", "mode", "pinyin");
    let legacy_en = matches!(
        raw_mode.trim().to_ascii_lowercase().as_str(),
        "english" | "en" | "英文"
    );
    // 兼容旧 conf：`mode=english` 是老版本把“英文”当成第四种方案的写法。
    // 现在英文是独立的中/英直通态，方案回落全拼；显式写过的 `ascii=` 优先。
    let explicit_ascii = if let Ok(v) = std::env::var("DADA_ASCII") {
        let v = v.trim().to_string();
        if v.is_empty() { None } else { Some(parse_bool(&v)) }
    } else {
        kv.iter()
            .rev()
            .find(|(k, _)| k == "ascii")
            .map(|(_, v)| parse_bool(v))
    };
    EngineConf {
        mode: if legacy_en { "pinyin".to_string() } else { raw_mode },
        dp_scheme: get("DADA_DP_SCHEME", "dp_scheme", "flypy"),
        fuzzy: get("DADA_FUZZY", "fuzzy", ""),
        ascii: explicit_ascii.unwrap_or(legacy_en),
    }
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
    let kv = read_kv(&conf_path());
    let get = |key: &str| {
        kv.iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };
    let color = |key: &str| get(key).and_then(|v| hex_color(v));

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
