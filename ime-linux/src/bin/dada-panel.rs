//! 自研候选面板（哒哒输入法 Linux 端）。
//!
//! ## 为什么必须有它
//!
//! stock 面板 `ibus-ui-gtk3` 渲染我们的候选表就 SIGSEGV
//! （`candidate_area_set_candidates → pango_attr_list_change`，与 Fedora
//! bug 2437635 同栈、上游无修复）。更糟的是它是 daemon 的生命线：
//! 面板一崩 daemon 跟着退出，KWin 重拉一整套全新栈，GlobalEngine 清零 ——
//! 引擎侧看起来"时好时坏"的假红全是这一条链。
//!
//! ## 协议
//!
//! 实现 `org.freedesktop.IBus.Panel`（方法签名来自运行中 stock 面板的
//! introspection 实测，不是抄文档），连 **IBus 私有总线**（地址文件
//! `~/.config/ibus/bus/*-unix-wayland-0`，同引擎）并占用 well-known 名
//! `org.freedesktop.IBus.Panel`。daemon 检测到名字主人就开始把
//! `UpdateLookupTable` 等调用发给我们。KWin 侧的 `ibus-ui-gtk3
//! --enable-wayland-im` 仍是 IM 服务端，不冲突。
//!
//! ## 渲染
//!
//! X11 override-redirect 窗口（经 XWayland）：KWin 完全不管这种窗口，
//! 不会抢焦点，也不需要 zwp_input_popup_surface_v2（Plasma 不给 IM 这个
//! surface，stock 面板也是这么干的）。候选词用 ab_glyph 光栅化
//! Noto Sans CJK 画进 ARGB 缓冲，PutImage 上屏 —— 不引 GTK/Pango。
//! 位置固定屏幕底部居中（Wayland 下 IM 拿不到全局光标坐标，与 candpos.py
//! 时代同款布局，margin 沿用它的默认值 72px 避开 KDE dock）。
//! 翻页（`-=`）与选词（1..9）都由引擎自己处理，面板不做任何按键。

use std::sync::mpsc;
use std::time::Duration;

use ab_glyph::{Font as _, ScaleFont as _};
use x11rb::connection::Connection as _;
use x11rb::wrapper::ConnectionExt as _;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

// ---------------------------------------------------------------- 日志

fn log_file() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("DADA_PANEL_LOG") {
        return std::path::PathBuf::from(p);
    }
    let base = std::env::var("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
                .join(".cache")
        });
    base.join("dada-panel.log")
}

struct SimpleLogger;
impl log::Log for SimpleLogger {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, r: &log::Record) {
        let line = format!("[{}] {}\n", r.level(), r.args());
        eprint!("{line}");
        log_to_file(&line);
    }
    fn flush(&self) {}
}
static LOGGER: SimpleLogger = SimpleLogger;

fn log_to_file(line: &str) {
    use std::io::Write;
    static FILE: std::sync::OnceLock<std::sync::Mutex<Option<std::fs::File>>> =
        std::sync::OnceLock::new();
    let slot = FILE.get_or_init(|| {
        let path = log_file();
        let opened = std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new("/tmp")))
            .ok()
            .and_then(|_| {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .ok()
            });
        std::sync::Mutex::new(opened)
    });
    if let Ok(mut guard) = slot.lock() {
        if let Some(f) = guard.as_mut() {
            let _ = f.write_all(line.as_bytes());
            let _ = f.flush();
        }
    }
}

// ---------------------------------------------------------------- IBus 地址

/// 解析 IBus daemon 的私有 D-Bus 地址（与引擎同款：env → wayland 文件 → x11 文件）。
///
/// daemon 重启会换地址文件，主循环每 2s 重读一次，变了就重连。
fn ibus_address() -> Option<String> {
    if let Ok(a) = std::env::var("IBUS_ADDRESS") {
        let a = a.trim();
        if !a.is_empty() {
            return Some(a.to_string());
        }
    }
    let home = std::env::var("HOME").ok()?;
    let bus_dir = std::path::Path::new(&home).join(".config").join("ibus").join("bus");
    let entries = std::fs::read_dir(&bus_dir).ok()?;
    let mut x11_fallback = None;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let is_wayland = name.ends_with("-unix-wayland-0");
        let is_x11 = name.ends_with("-unix-0");
        if !is_wayland && !is_x11 {
            continue;
        }
        let content = std::fs::read_to_string(entry.path()).ok()?;
        let addr = content.lines().find_map(|l| {
            let l = l.trim();
            l.strip_prefix("IBUS_ADDRESS=")
                .map(|a| a.trim().to_string())
                .filter(|a| !a.is_empty())
        });
        if let Some(addr) = addr {
            if is_wayland {
                return Some(addr);
            }
            x11_fallback = Some(addr);
        }
    }
    x11_fallback
}

// ---------------------------------------------------------------- 消息

/// X 线程收到的绘制指令。
enum Msg {
    Show {
        cands: Vec<String>,
        labels: Vec<String>,
        cursor_in_page: usize,
    },
    Hide,
}

// ---------------------------------------------------------------- 候选表解码

fn as_fields<'a>(v: &'a Value<'a>) -> Option<&'a [Value<'a>]> {
    match v {
        Value::Structure(s) => Some(s.fields()),
        _ => None,
    }
}

/// 解包 `IBusText`（`("IBusText", a{sv}, text, attrs)`）取文本。
fn decode_text(v: &Value<'_>) -> Option<String> {
    let f = as_fields(v)?;
    match f.get(2)? {
        Value::Str(s) => Some(s.to_string()),
        _ => None,
    }
}

/// 解包 `IBusLookupTable` 的 `av` 字段（每项 `v` 包一个可序列化对象）。
///
/// zvariant 4 里 D-Bus 的 `v` 变体是 `Value::Value(Box<Value>)`，不是 `Variant`。
fn decode_av(v: &Value<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if let Value::Array(arr) = v {
        for item in arr.iter() {
            if let Value::Value(inner) = item {
                if let Some(t) = decode_text(inner) {
                    out.push(t);
                }
            }
        }
    }
    out
}

/// 解码 daemon 转发来的候选表。
///
/// 字段序见 `serializable.rs::lookup_table`（引擎编码端有完整注释）：
/// `("IBusLookupTable", a{sv}, page_size, cursor, cursor_visible, round,
///   orientation, candidates: av, labels: av)`。
fn decode_lookup_table(v: &OwnedValue) -> Option<(Vec<String>, Vec<String>, usize)> {
    let f = as_fields(v)?;
    let page_size = match f.get(2)? {
        Value::U32(n) => *n,
        _ => 0,
    };
    let cursor = match f.get(3)? {
        Value::U32(n) => *n,
        _ => 0,
    };
    let cands = decode_av(f.get(7)?);
    if cands.is_empty() {
        return None;
    }
    let labels = decode_av(f.get(8)?);
    let cursor_in_page = if page_size > 0 {
        (cursor as usize) % page_size as usize
    } else {
        0
    };
    let cursor_in_page = cursor_in_page.min(cands.len().saturating_sub(1));
    Some((cands, labels, cursor_in_page))
}

// ---------------------------------------------------------------- 面板服务

struct PanelService {
    tx: mpsc::Sender<Msg>,
}

#[zbus::interface(name = "org.freedesktop.IBus.Panel")]
impl PanelService {
    #[zbus(name = "UpdateLookupTable")]
    async fn update_lookup_table(&mut self, table: OwnedValue, visible: bool) {
        if !visible {
            let _ = self.tx.send(Msg::Hide);
            return;
        }
        match decode_lookup_table(&table) {
            Some((cands, labels, cursor)) => {
                log::info!(
                    "[dada-panel] Show: cursor={cursor} cands={cands:?} labels={labels:?}"
                );
                let _ = self.tx.send(Msg::Show { cands, labels, cursor_in_page: cursor });
            }
            None => log::warn!("[dada-panel] 候选表解码失败，忽略"),
        }
    }

    #[zbus(name = "HideLookupTable")]
    async fn hide_lookup_table(&mut self) {
        let _ = self.tx.send(Msg::Hide);
    }

    #[zbus(name = "ShowLookupTable")]
    async fn show_lookup_table(&mut self) {}

    // preedit 由应用自己内联显示，面板不管。

    #[zbus(name = "UpdatePreeditText")]
    async fn update_preedit_text(&mut self, _text: OwnedValue, _cursor: u32, _visible: bool) {}

    #[zbus(name = "ShowPreeditText")]
    async fn show_preedit_text(&mut self) {}

    #[zbus(name = "HidePreeditText")]
    async fn hide_preedit_text(&mut self) {}

    #[zbus(name = "UpdateAuxiliaryText")]
    async fn update_auxiliary_text(&mut self, _text: OwnedValue, _visible: bool) {}

    #[zbus(name = "ShowAuxiliaryText")]
    async fn show_auxiliary_text(&mut self) {}

    #[zbus(name = "HideAuxiliaryText")]
    async fn hide_auxiliary_text(&mut self) {}

    // 翻页/选词由引擎的按键路径处理（-= 翻页、1..9 选词），面板只展示。

    #[zbus(name = "CursorUpLookupTable")]
    async fn cursor_up_lookup_table(&mut self) {}

    #[zbus(name = "CursorDownLookupTable")]
    async fn cursor_down_lookup_table(&mut self) {}

    #[zbus(name = "PageUpLookupTable")]
    async fn page_up_lookup_table(&mut self) {}

    #[zbus(name = "PageDownLookupTable")]
    async fn page_down_lookup_table(&mut self) {}

    #[zbus(name = "CandidateClickedLookupTable")]
    async fn candidate_clicked_lookup_table(&mut self, _index: u32, _button: u32, _state: u32) {}

    #[zbus(name = "RegisterProperties")]
    async fn register_properties(&mut self, _props: OwnedValue) {}

    #[zbus(name = "UpdateProperty")]
    async fn update_property(&mut self, _prop: OwnedValue) {}

    #[zbus(name = "FocusIn")]
    async fn focus_in(&mut self, _ic: OwnedObjectPath) {}

    #[zbus(name = "FocusOut")]
    async fn focus_out(&mut self, _ic: OwnedObjectPath) {
        // 兜底：daemon 按理会先发 Hide，这里再压一次防残影。
        let _ = self.tx.send(Msg::Hide);
    }

    #[zbus(name = "DestroyContext")]
    async fn destroy_context(&mut self, _ic: OwnedObjectPath) {
        let _ = self.tx.send(Msg::Hide);
    }

    #[zbus(name = "SetCursorLocation")]
    async fn set_cursor_location(&mut self, _x: i32, _y: i32, _w: i32, _h: i32) {}

    #[zbus(name = "SetCursorLocationRelative")]
    async fn set_cursor_location_relative(&mut self, _x: i32, _y: i32, _w: i32, _h: i32) {}

    #[zbus(name = "Reset")]
    async fn reset(&mut self) {
        let _ = self.tx.send(Msg::Hide);
    }

    #[zbus(name = "StartSetup")]
    async fn start_setup(&mut self) {}

    #[zbus(name = "StateChanged")]
    async fn state_changed(&mut self) {}

    #[zbus(name = "HideLanguageBar")]
    async fn hide_language_bar(&mut self) {}

    #[zbus(name = "ShowLanguageBar")]
    async fn show_language_bar(&mut self) {}

    #[zbus(name = "ContentType")]
    async fn content_type(&mut self, _purpose: u32, _hints: u32) {}

    #[zbus(name = "PanelExtensionReceived")]
    async fn panel_extension_received(&mut self, _event: OwnedValue) {}

    #[zbus(name = "ProcessKeyEvent")]
    async fn process_key_event(&mut self, _keyval: u32, _keycode: u32, _state: u32) -> bool {
        false
    }

    #[zbus(name = "CommitTextReceived")]
    async fn commit_text_received(&mut self, _text: OwnedValue) {}

    #[zbus(name = "SendMessageReceived")]
    async fn send_message_received(&mut self, _message: OwnedValue) {}
}

// ---------------------------------------------------------------- X11 渲染

const FONT_PX: f32 = 22.0;
const PAD: i32 = 14;
const ROW_H: i32 = 36;
const GAP: i32 = 10;

fn dark_mode() -> bool {
    if let Ok(v) = std::env::var("DADA_PANEL_DARK") {
        return v == "1" || v.eq_ignore_ascii_case("true");
    }
    std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("dark"))
        .unwrap_or(false)
}

/// 找一个能画 CJK 的字体。ttc 的子字体序（Noto Sans CJK）：
/// 0=JP 1=KR 2=SC 3=TC 4=HK，优先 SC。
fn load_font() -> Option<ab_glyph::FontVec> {
    let candidates = [
        std::env::var("DADA_PANEL_FONT").ok(),
        Some("/usr/share/fonts/google-noto-sans-cjk-fonts/NotoSansCJK-Regular.ttc".into()),
        Some("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc".into()),
        Some("/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc".into()),
        // Fedora 44 笔电实装的是 Mono VF 这一份（2026-10-13 实测，别的都没有）
        Some("/usr/share/fonts/google-noto-sans-mono-cjk-vf-fonts/NotoSansMonoCJK-VF.ttc".into()),
        Some("/usr/share/fonts/adobe-source-han-sans-cn/SourceHanSansCN-Regular.otf".into()),
    ];
    for path in candidates.into_iter().flatten() {
        let Ok(data) = std::fs::read(&path) else { continue };
        if path.ends_with(".ttc") {
            for idx in [2u32, 0] {
                if let Ok(f) = ab_glyph::FontVec::try_from_vec_and_index(data.clone(), idx) {
                    log::info!("[dada-panel] 字体：{path} (ttc#{idx})");
                    return Some(f);
                }
            }
        } else if let Ok(f) = ab_glyph::FontVec::try_from_vec(data) {
            log::info!("[dada-panel] 字体：{path}");
            return Some(f);
        }
        log::warn!("[dada-panel] 字体解析失败：{path}");
    }
    None
}

struct Xui {
    conn: x11rb::rust_connection::RustConnection,
    win: x11rb::protocol::xproto::Window,
    gc: x11rb::protocol::xproto::Gcontext,
    depth: u8,
    sw: i32,
    sh: i32,
    margin_bottom: i32,
    mapped: bool,
}

impl Xui {
    fn new() -> Option<Self> {
        match Self::open() {
            Ok(x) => Some(x),
            Err(e) => {
                log::error!("[dada-panel] X 初始化失败：{e}");
                None
            }
        }
    }

    fn open() -> Result<Self, String> {
        use x11rb::protocol::xproto::*;
        let (conn, screen_idx) = x11rb::connect(None)
            .map_err(|e| format!("connect: {e}（DISPLAY={:?} XAUTHORITY={:?}）",
                                 std::env::var("DISPLAY").unwrap_or_default(),
                                 std::env::var("XAUTHORITY").unwrap_or_default()))?;
        let screen = conn.setup().roots.get(screen_idx)
            .ok_or_else(|| "setup 里没有当前 screen".to_string())?;
        let (sw, sh) = (screen.width_in_pixels as i32, screen.height_in_pixels as i32);

        // ARGB 视觉：32 位深度优先（半透明圆角）；没有就退回根视觉（强制不透明）。
        let depth32 = screen.allowed_depths.iter().find(|d| d.depth == 32);
        let (visual_id, depth) = match depth32 {
            Some(d) => (d.visuals[0].visual_id, 32u8),
            None => (screen.root_visual, screen.root_depth),
        };

        let mut aux = CreateWindowAux::new()
            .event_mask(EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY)
            .override_redirect(1)
            // 深度与父窗口（根，通常 24 位）不同的窗口必须显式给 border pixel，
            // 否则 CreateWindow 直接 BadMatch（XWayland 实测踩过）。
            .border_pixel(0);
        if depth == 32 {
            let cm = conn.generate_id().map_err(|e| format!("generate_id: {e}"))?;
            conn.create_colormap(ColormapAlloc::NONE, cm, screen.root, visual_id)
                .map_err(|e| format!("create_colormap: {e}"))?
                .check()
                .map_err(|e| format!("create_colormap reply: {e}"))?;
            aux = aux.colormap(cm);
        }
        let win = conn.generate_id().map_err(|e| format!("generate_id: {e}"))?;
        conn.create_window(depth, win, screen.root, -200, -200, 10, 10, 0,
            WindowClass::INPUT_OUTPUT, visual_id, &aux)
            .map_err(|e| format!("create_window: {e}"))?
            .check()
            .map_err(|e| format!("create_window reply: {e}"))?;
        let gc = conn.generate_id().map_err(|e| format!("generate_id: {e}"))?;
        conn.create_gc(gc, win, &CreateGCAux::new().graphics_exposures(0))
            .map_err(|e| format!("create_gc: {e}"))?
            .check()
            .map_err(|e| format!("create_gc reply: {e}"))?;
        // WM_CLASS：verify.py 的候选窗扫描与排障工具都靠它认窗口。
        let wm_class = conn
            .intern_atom(false, b"WM_CLASS")
            .map_err(|e| format!("intern_atom: {e}"))?
            .reply()
            .map_err(|e| format!("intern_atom reply: {e}"))?
            .atom;
        let class_bytes: &[u8] = b"dada-panel\0dada-panel\0";
        conn.change_property8(
            PropMode::REPLACE,
            win,
            wm_class,
            x11rb::protocol::xproto::AtomEnum::STRING,
            class_bytes,
        )
        .map_err(|e| format!("change_property: {e}"))?
        .check()
        .map_err(|e| format!("change_property reply: {e}"))?;
        conn.flush().map_err(|e| format!("flush: {e}"))?;

        let margin_bottom = std::env::var("DADA_CAND_BOTTOM_MARGIN")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(72);

        Ok(Self { conn, win, gc, depth, sw, sh, margin_bottom, mapped: false })
    }

    /// 返回 false = X 连接已坏，调用方应重连（重连期间 last 缓存保证恢复后能补画）。
    fn render(
        &mut self,
        cands: &[String],
        labels: &[String],
        cursor: usize,
        font: &ab_glyph::FontVec,
        dark: bool,
    ) -> bool {
        use x11rb::protocol::xproto::*;

        if cands.is_empty() {
            if self.mapped {
                let _ = self.conn.unmap_window(self.win);
                let _ = self.conn.flush();
                self.mapped = false;
            }
            return true;
        }

        let scale = ab_glyph::PxScale::from(FONT_PX);
        let scaled = font.as_scaled(scale);

        let (bg, fg, hl_bg, hl_fg, label_fg, edge): (u32, u32, u32, u32, u32, u32) = if dark {
            (0xF21A1A1A, 0xFFEEEEEE, 0xFF17BFCE, 0xFFFFFFFF, 0xFF17BFCE, 0xFF3A3A3A)
        } else {
            (0xF2F0F0F0, 0xFF1A1A1A, 0xFF17BFCE, 0xFFFFFFFF, 0xFF0E8FA0, 0xFFD2D6DE)
        };

        let default_labels = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
        // 步进宽度 = max(h_advance, ink 宽)。box 里这份 Noto Sans Mono CJK VF 经
        // ab_glyph 实例化后，h_advance 和 glyph_bounds 对 CJK 都只给约半宽（~13px），
        // 直接用会让 "你好" 互相重叠、窗口算窄把高亮行裁掉；只有轮廓本身是对的，
        // 所以 ink 宽从 outline 的 px_bounds（光栅化实际用的盒）量。
        let char_w = |gid| -> f32 {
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
        };
        let text_w = |s: &str| -> i32 {
            s.chars().map(|c| char_w(scaled.glyph_id(c))).sum::<f32>() as i32
        };
        let row_ws: Vec<i32> = cands
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let label = labels.get(i).map(|s| s.as_str())
                    .or(default_labels.get(i).copied()).unwrap_or("");
                text_w(label) + GAP + text_w(c)
            })
            .collect();
        let w = row_ws.iter().copied().max().unwrap_or(100) + PAD * 2 + 6;
        // ink 当步进用时没有右留白，逐字会累积溢出几 px；加 6px 余量兜住。
        // 竖排 9 行的窗口天然很窄，压到最小宽度让它不那么像一根细条。
        let w = w.max(140);
        let h = ROW_H * cands.len() as i32 + PAD * 2 - 6;
        let x = (self.sw - w) / 2;
        let y = self.sh - self.margin_bottom - h;

        let opaque = self.depth == 32;
        let mut buf = vec![bg; (w * h) as usize];

        // 圆角：四角抠掉 6px 的圆。
        let r = 6;
        for py in 0..h {
            for px in 0..w {
                let dx = if px < r { r - px } else if px >= w - r { px - (w - r - 1) } else { 0 };
                let dy = if py < r { r - py } else if py >= h - r { py - (h - r - 1) } else { 0 };
                if dx * dx + dy * dy > r * r {
                    buf[(py * w + px) as usize] = 0;
                }
            }
        }

        let put = |buf: &mut [u32], px: i32, py: i32, color: u32| {
            if px < 0 || py < 0 || px >= w || py >= h {
                return;
            }
            let c = if opaque || color & 0xFF000000 != 0 { color | 0xFF000000 } else { color };
            buf[(py * w + px) as usize] = c;
        };

        for (i, cand) in cands.iter().enumerate() {
            let row_y = PAD + ROW_H * i as i32;
            let selected = i == cursor;
            if selected {
                for py in row_y..row_y + ROW_H {
                    for px in 0..w {
                        put(&mut buf, px, py, hl_bg);
                    }
                }
            }
            let label = labels.get(i).map(|s| s.as_str())
                .or(default_labels.get(i).copied()).unwrap_or("");
            let baseline = row_y + PAD + FONT_PX as i32 - 4;
            let mut pen_x = PAD;
            for (text, color) in
                [(label, label_fg), (cand.as_str(), if selected { hl_fg } else { fg })]
            {
                for ch in text.chars() {
                    let gid = scaled.glyph_id(ch);
                    let glyph = ab_glyph::Glyph {
                        id: gid,
                        scale,
                        position: ab_glyph::point(pen_x as f32, baseline as f32),
                    };
                    if let Some(og) = font.outline_glyph(glyph) {
                        // draw 回调坐标相对 px_bounds 左上角，而 px_bounds 与
                        // Glyph::position 同一坐标系（position 已含在内）。
                        // ⇒ 正确公式是 bounds.min + (gx,gy)，不能再加 pen_x/baseline，
                        //    否则字整体下坠一个 ascent（选中行高亮与文字错行的根因）。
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
                    pen_x += char_w(gid) as i32;
                }
                pen_x += GAP;
            }
        }

        for px in 0..w {
            put(&mut buf, px, 0, edge);
            put(&mut buf, px, h - 1, edge);
        }
        for py in 0..h {
            put(&mut buf, 0, py, edge);
            put(&mut buf, w - 1, py, edge);
        }

        let bytes: Vec<u8> = buf.iter().flat_map(|p| p.to_le_bytes()).collect();
        let _ = self.conn.configure_window(
            self.win,
            &ConfigureWindowAux::new()
                .x(x as i32)
                .y(y as i32)
                .width(w as u32)
                .height(h as u32),
        );
        let _ = self.conn.put_image(
            ImageFormat::Z_PIXMAP,
            self.win,
            self.gc,
            w as u16,
            h as u16,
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
}

fn x_thread(rx: mpsc::Receiver<Msg>) {
    let Some(font) = load_font() else {
        log::error!("[dada-panel] 找不到 CJK 字体，候选窗画不出文字（设 DADA_PANEL_FONT）");
        return;
    };
    let dark = dark_mode();
    log::info!("[dada-panel] 深色模式={dark}");

    let mut last: Option<(Vec<String>, Vec<String>, usize)> = None;
    loop {
        let Some(mut xui) = Xui::new() else {
            // X 可能还没就绪（autostart 抢在会话前/SSH 里 DISPLAY 迟到），
            // 重试而不是放弃 —— 放弃了这条线程就永远画不出候选。
            log::warn!("[dada-panel] 5s 后重连 X");
            std::thread::sleep(Duration::from_secs(5));
            continue;
        };
        log::info!("[dada-panel] X 就绪：{}x{} depth={}", xui.sw, xui.sh, xui.depth);
        loop {
            match rx.recv_timeout(Duration::from_millis(150)) {
                Ok(Msg::Show { cands, labels, cursor_in_page }) => {
                    last = Some((cands, labels, cursor_in_page));
                }
                Ok(Msg::Hide) => last = None,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            let ok = match &last {
                Some((cands, labels, cursor)) => {
                    xui.render(cands, labels, *cursor, &font, dark)
                }
                None if xui.mapped => xui.render(&[], &[], 0, &font, dark),
                None => true,
            };
            if !ok {
                log::warn!("[dada-panel] X 渲染报错，重连 X");
                break;
            }
            // Expose 不用重画：PutImage 的内容常驻，XWayland/合成器自己会补。
            match xui.conn.poll_for_event() {
                Ok(ev) => {
                    let _ = ev;
                }
                Err(e) => {
                    log::warn!("[dada-panel] X 事件循环报错：{e}，重连 X");
                    break;
                }
            }
        }
    }
}

// ---------------------------------------------------------------- 主循环

#[tokio::main]
async fn main() {
    log::set_logger(&LOGGER).ok();
    log::set_max_level(log::LevelFilter::Info);
    log::info!("[dada-panel] 启动 pid={}", std::process::id());

    let (tx, rx) = mpsc::channel::<Msg>();
    std::thread::spawn(move || x_thread(rx));

    loop {
        let Some(addr) = ibus_address() else {
            log::warn!("[dada-panel] IBus 地址还没出现，3s 后重试");
            tokio::time::sleep(Duration::from_secs(3)).await;
            continue;
        };
        log::info!("[dada-panel] 连 IBus：{addr}");
        let builder = zbus::connection::Builder::address(addr.as_str());
        let conn = match builder {
            Ok(b) => {
                let svc = PanelService { tx: tx.clone() };
                let named = b
                    .serve_at("/org/freedesktop/IBus/Panel", svc)
                    .and_then(|b| b.name(zbus::names::WellKnownName::try_from("org.freedesktop.IBus.Panel").unwrap()));
                match named {
                    Ok(b) => match b.build().await {
                        Ok(c) => c,
                        Err(e) => {
                            log::warn!("[dada-panel] 占名失败：{e}（stock 面板还在？3s 后重试）");
                            tokio::time::sleep(Duration::from_secs(3)).await;
                            continue;
                        }
                    },
                    Err(e) => {
                        log::warn!("[dada-panel] builder 失败：{e}");
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        continue;
                    }
                }
            }
            Err(e) => {
                log::warn!("[dada-panel] 地址解析失败 {addr}: {e}");
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            }
        };
        log::info!("[dada-panel] Panel 名已就位，等 daemon 调用");

        // 守护循环：
        // 1. IBus 地址文件一变（daemon 重启）→ 重连新总线；
        // 2. 名字被别人抢走（stock 面板晚启动/被重拉）→ 夺回。
        let me = conn.unique_name().map(|s| s.to_string()).unwrap_or_default();
        let dbus = zbus::fdo::DBusProxy::builder(&conn).build().await.ok();
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            if ibus_address().as_deref() != Some(addr.as_str()) {
                log::warn!("[dada-panel] IBus 地址变了（daemon 重启），重连");
                break;
            }
            if let Some(dbus) = &dbus {
                match dbus
                    .get_name_owner(
                        zbus::names::BusName::try_from("org.freedesktop.IBus.Panel").unwrap(),
                    )
                    .await
                {
                    Ok(owner) if owner.as_str() != me => {
                        log::warn!(
                            "[dada-panel] Panel 名被 {owner} 抢走（stock 面板回来了），夺回"
                        );
                        break;
                    }
                    Ok(_) => {}
                    Err(e) => log::warn!("[dada-panel] 查名失败：{e}"),
                }
            }
        }
    }
}
