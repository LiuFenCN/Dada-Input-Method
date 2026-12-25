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
//! 布局与配色对齐 Windows 端收起态（一行 9 项、选中项画圆角胶囊），
//! 主题令牌读 `~/.config/dada/ui.conf`（见 `shared/ui_config.rs`）。
//! 位置固定屏幕底部居中（Wayland 下 IM 拿不到全局光标坐标，与 candpos.py
//! 时代同款布局，margin 沿用它的默认值 72px 避开 KDE dock）。
//! 翻页（`-=`）与选词（1..9）都由引擎自己处理，面板不做任何按键。
//!
//! ## 设置窗
//!
//! 托盘图标左键/右键开合同一套画法画出来的设置窗（WM_CLASS `dada-settings`）：
//! 外观（背景样式 / 深浅色 / 候选字号）+ 引擎认的三项（方案 / 双拼方案 / 模糊音），
//! 写回同一份 `~/.config/dada/ui.conf`。见下面「设置窗（#25）」一节。

use std::sync::mpsc;
use std::time::Duration;

#[path = "../shared/ui_config.rs"]
mod ui_config;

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

/// 解析 IBus daemon 的私有 D-Bus 地址（与引擎同款：env → 地址文件 → session bus）。
///
/// 地址文件名是 `<machine-id>-unix-<display>`，`<display>` 就是会话的显示名：
/// Wayland 下是 `WAYLAND_DISPLAY`（`wayland-0` / `wayland-1` / …），X11 下是 `DISPLAY` 归一化后的 `0`。
/// **不能硬编码 `-unix-wayland-0`**：旧地址文件不会被 IBus 删除，会话跑在 `wayland-1` 时
/// 读 `wayland-0` 会拿到早已退出的 daemon 的过期地址（Connection refused / No such file）。
///
/// 顺序：
/// 1. `IBUS_ADDRESS` 环境变量（ibus-daemon 亲手拉起面板/引擎时会带）；
/// 2. 当前 `WAYLAND_DISPLAY` 对应的地址文件，且其 socket 仍存在；
/// 3. 扫描 `*-unix-wayland-*` / `*-unix-*`：只留 socket 仍存在的，按 mtime 取最新（Wayland 优先）。
fn ibus_address() -> Option<String> {
    if let Ok(a) = std::env::var("IBUS_ADDRESS") {
        let a = a.trim();
        if !a.is_empty() {
            return Some(a.to_string());
        }
    }
    let home = std::env::var("HOME").ok()?;
    let bus_dir = std::path::Path::new(&home).join(".config").join("ibus").join("bus");

    // 当前显示名对应的精确文件
    if let Ok(disp) = std::env::var("WAYLAND_DISPLAY") {
        let disp = disp.trim();
        if !disp.is_empty() {
            let disp = disp.rsplit('/').next().unwrap_or(disp);
            let suffix = format!("-unix-{}", disp);
            if let Ok(entries) = std::fs::read_dir(&bus_dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.ends_with(&suffix) {
                        if let Some(addr) = read_bus_file(&entry.path()) {
                            if bus_socket_alive(&addr) {
                                return Some(addr);
                            }
                        }
                    }
                }
            }
        }
    }

    // 回退：所有现存地址文件里取 socket 仍存活、mtime 最新的
    let mut cands: Vec<(std::time::SystemTime, u8, String)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&bus_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let is_wayland = name.contains("-unix-wayland-");
            let is_x11 = name.ends_with("-unix-0") || name.contains("-unix-:");
            if !is_wayland && !is_x11 {
                continue;
            }
            let Some(addr) = read_bus_file(&entry.path()) else { continue };
            if !bus_socket_alive(&addr) {
                continue;
            }
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            cands.push((mtime, if is_wayland { 1 } else { 0 }, addr));
        }
    }
    cands.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    cands.into_iter().next().map(|c| c.2)
}

/// 读取 IBus 地址文件里的 `IBUS_ADDRESS=` 行。
fn read_bus_file(path: &std::path::Path) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    content.lines().find_map(|l| {
        l.trim()
            .strip_prefix("IBUS_ADDRESS=")
            .map(|a| a.trim().to_string())
            .filter(|a| !a.is_empty())
    })
}

/// `unix:path=/...` 形式的地址检查 socket 文件是否还在（过期地址文件指向的 socket 已删）。
fn bus_socket_alive(addr: &str) -> bool {
    match addr.strip_prefix("unix:path=") {
        Some(rest) => {
            let p = rest.split(',').next().unwrap_or(rest);
            std::path::Path::new(p).exists()
        }
        None => true,
    }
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
    /// 托盘左键/右键：开设置窗。
    OpenSettings,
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

// ---------------------------------------------------------------- 托盘图标（SNI）
//
// 状态图标原本是 `ibus-ui-gtk3` 画的；我们用 dada-panel 替掉它之后图标就没了
// （2026-10-14 用户报"重启后输入法状态图标不见了"）。KDE 托盘只认 freedesktop
// **StatusNotifierItem**，而 SNI 就是一个挂在会话总线上的 D-Bus 对象 —— 不需要
// GTK，用面板已有的 zbus 直接实现。
//
// 图标用 `IconPixmap` 自己画（中/双/五/英 四档），因为：
// - `IconName` 要走主题，我们没随包发图标；
// - 档位必须一眼分得出来，否则用户以为"英文档=输入法坏了"。
//
// 🔴 两个"不报错但不显示"的坑（2026-10-14 实测，Fedora Plasma 6.3）：
// 1. **注册参数**只传唯一名，拼上路径会被静默丢弃 —— 见 `register_item`。
// 2. **接口按规格全量声明**：KDE 的 watcher（`/usr/lib64/qt6/plugins/kf6/kded/
//    statusnotifierwatcher.so`）用 Qt 生成的 `OrgKdeStatusNotifierItemInterface`
//    代理比对我们的 introspection，签名对不上同样不报错。`IconThemePath` 规格里
//    是单个 `s`（不是 `as`），`ToolTip`/`Menu`/`OverlayIcon*`/`AttentionMovieName`/
//    `WindowId` 和 7 个 `New*` 信号、Plasma 6.3 新增的 `ProvideXdgActivationToken`
//    都要占位（值给空即可），否则图标不出现。
// dbusmenu（`com.canonical.dbusmenu`）是另一整套接口，`Menu` 回 `/` 表示没有菜单；
// 左键/右键都走 `Activate`/`ContextMenu` → 开设置窗。

use std::sync::{Arc, Mutex};
use zbus::zvariant::ObjectPath;
use zbus::Connection;

/// 路径用 KDE 的默认值 `/StatusNotifierItem`（同会话里能正常显示的
/// xwaylandvideobridge 用的就是这个路径；watcher 也把它当缺省值）。
const SNI_PATH: &str = "/StatusNotifierItem";
const SNI_IFACE: &str = "org.kde.StatusNotifierItem";
const SNI_WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const SNI_WATCHER_PATH: &str = "/StatusNotifierWatcher";

/// 把自己报给托盘（`RegisterStatusNotifierItem(s)`）。
///
/// 🔴 参数**只传本连接的唯一名**（`:1.253`），不要把对象路径拼在后面。
/// 实测（2026-10-14，Fedora KDE Plasma 6.3 / kf6 statusnotifierwatcher kded 模块）：
/// 传 `":1.253/StatusNotifierItem"` 时 watcher **不报错、不发信号、条目不进
/// `RegisteredStatusNotifierItems`** —— 它把整个串当服务名去查，查不到就静默 return；
/// 只传唯一名则立刻注册成功（列表里显示成 `:1.253/StatusNotifierItem`，路径是它
/// 自己补的缺省值，所以我们必须把对象导出在 `/StatusNotifierItem`，见 SNI_PATH）。
///
/// 用 `conn.call_method` 而不是 `#[zbus::proxy]` 生成代理：这个宏在当前
/// zbus 版本不认 `destination`/`path` 属性，而这里只有一个方法，手搓更省事。
async fn register_item(conn: &Connection) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let unique = conn
        .unique_name()
        .map(|s| s.as_str().to_string())
        .ok_or("拿不到本连接的唯一名")?;
    conn.call_method(
        Some(SNI_WATCHER_NAME),
        SNI_WATCHER_PATH,
        Some(SNI_WATCHER_NAME),
        "RegisterStatusNotifierItem",
        &(unique,),
    )
    .await
    .map_err(|e| format!("RegisterStatusNotifierItem：{e}"))?;
    Ok(())
}

/// SNI 的 `a(iiay)`：一组 (宽, 高, ARGB32 像素)。
type Pixmap = Vec<(i32, i32, Vec<u8>)>;

/// 画一枚 `size` 方的徽标：圆角底 + 居中的字，返回**网络字节序** ARGB32
/// （每像素 a,r,g,b —— 不是 X11 那套 BGRA/小端）。
fn badge_pixels(font: Option<&ab_glyph::FontVec>, glyph: &str, size: i32, bg: u32, fg: u32) -> Vec<u8> {
    let mut buf = vec![0u32; (size * size) as usize];
    let r = (size / 3).max(2);
    for py in 0..size {
        for px in 0..size {
            let dx = if px < r { r - px } else if px >= size - r { px - (size - r - 1) } else { 0 };
            let dy = if py < r { r - py } else if py >= size - r { py - (size - r - 1) } else { 0 };
            if dx * dx + dy * dy <= r * r {
                buf[(py * size + px) as usize] = rgb_px(bg);
            }
        }
    }

    if let Some(f) = font {
        let scale = ab_glyph::PxScale::from(size as f32 * 0.76);
        let scaled = f.as_scaled(scale);
        // 先按基线 y=0 量出每个字的**墨迹框**，再把整块墨平移到徽标正中。
        // 🔴 不能拿 ascent/descent 推基线：CJK 字体的 ascent 常常超过 1em，
        // 那样算出的基线落到徽标底边之外，「中」被切掉半截（2026-10-14 实机截图所见）。
        let mut ink: Vec<ab_glyph::OutlinedGlyph> = Vec::new();
        let mut pen_x = 0f32;
        for ch in glyph.chars() {
            let gid = scaled.glyph_id(ch);
            if let Some(og) = f.outline_glyph(ab_glyph::Glyph {
                id: gid,
                scale,
                position: ab_glyph::point(pen_x, 0.0),
            }) {
                ink.push(og);
            }
            pen_x += scaled.h_advance(gid);
        }
        if !ink.is_empty() {
            let (mut min_x, mut min_y) = (f32::MAX, f32::MAX);
            let (mut max_x, mut max_y) = (f32::MIN, f32::MIN);
            for og in &ink {
                let b = og.px_bounds();
                min_x = min_x.min(b.min.x);
                min_y = min_y.min(b.min.y);
                max_x = max_x.max(b.max.x);
                max_y = max_y.max(b.max.y);
            }
            let off_x = (size as f32 - (max_x - min_x)) / 2.0 - min_x;
            let off_y = (size as f32 - (max_y - min_y)) / 2.0 - min_y;
            for og in &ink {
                let b = og.px_bounds();
                let (bx, by) = (b.min.x, b.min.y);
                og.draw(|gx, gy, cov| {
                    let a = (cov * 255.0) as i32;
                    if a <= 0 {
                        return;
                    }
                    let x = (gx as f32 + bx + off_x).floor() as i32;
                    let y = (gy as f32 + by + off_y).floor() as i32;
                    if x < 0 || y < 0 || x >= size || y >= size {
                        return;
                    }
                    let i = (y * size + x) as usize;
                    let dst = buf[i];
                    let da = ((dst >> 24) & 0xFF) as i32;
                    if da == 0 {
                        // 徽标外的透明角：只留字形自己的 alpha
                        buf[i] = ((a as u32) << 24) | (fg & 0xFFFFFF);
                        return;
                    }
                    let mix = |sc: u32, dc: u32| -> u32 {
                        ((sc * a as u32 + dc * (255 - a as u32)) / 255) as u32
                    };
                    buf[i] = 0xFF000000
                        | (mix((fg >> 16) & 0xFF, (dst >> 16) & 0xFF) << 16)
                        | (mix((fg >> 8) & 0xFF, (dst >> 8) & 0xFF) << 8)
                        | mix(fg & 0xFF, dst & 0xFF);
                });
            }
        }
    }

    let mut out = Vec::with_capacity(buf.len() * 4);
    for p in buf {
        // 网络字节序：a,r,g,b
        out.push(((p >> 24) & 0xFF) as u8);
        out.push(((p >> 16) & 0xFF) as u8);
        out.push(((p >> 8) & 0xFF) as u8);
        out.push((p & 0xFF) as u8);
    }
    out
}

/// 按当前运行态 + 主题出图标。给两个尺寸，KDE 按面板 DPI 自己挑，避免放大发虚。
fn build_icon(font: Option<&ab_glyph::FontVec>, st: &ui_config::State, t: &ui_config::Tokens) -> Pixmap {
    let glyph = st.glyph();
    vec![
        (22, 22, badge_pixels(font, glyph, 22, t.pal.hilited_back, t.pal.hilited_text)),
        (32, 32, badge_pixels(font, glyph, 32, t.pal.hilited_back, t.pal.hilited_text)),
    ]
}

/// SNI 对象。左键 `Activate` → 通知 X 线程开设置窗。
struct Tray {
    tx: mpsc::Sender<Msg>,
    icon: Arc<Mutex<Pixmap>>,
}

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Tray {
    /// 左键：开/唤设置窗（**这是设置功能的可见入口**，不能只留快捷键）。
    fn activate(&self, x: i32, y: i32) {
        let _ = (x, y);
        log::info!("[dada-panel] 托盘 Activate → 打开设置窗");
        if self.tx.send(Msg::OpenSettings).is_err() {
            log::warn!("[dada-panel] X 线程已断，设置窗开不出来");
        }
    }

    fn secondary_activate(&self, x: i32, y: i32) {
        let _ = (x, y);
    }

    /// 右键：没有 dbusmenu 可弹，同样开设置窗（用户从右键期待"菜单/设置"）。
    fn context_menu(&self, x: i32, y: i32) {
        self.activate(x, y);
    }

    fn scroll(&self, delta: i32, orientation: String) {
        let _ = (delta, &orientation);
    }

    /// Plasma 6.3 起，托盘在 `Activate` 之前会先推一个 xdg 激活令牌过来，
    /// 让被唤醒的窗口能抢到前台。**声明里没有这个方法，watcher 就判
    /// "接口声明不匹配"而静默丢弃整个条目**（实测），所以哪怕只是收下来不用。
    fn provide_xdg_activation_token(&self, token: String) {
        log::debug!("[dada-panel] 收到 xdg 激活令牌（长度 {}）", token.len());
    }

    // ---- 以下信号**只为声明而存在**（watcher 比对接口声明要看它们）：真正发出
    // NewIcon 走 `emit_new_icon` 那套手搓 Message —— zbus 给信号方法生成的发射体
    // 需要 `&SignalContext<'_>`，那个借用带不进我们的轮询循环（引擎侧同因，见
    // `dada-ibus.rs::DadaEngine::emit`）。
    #[zbus(signal)]
    async fn new_icon(ctxt: &zbus::object_server::SignalContext<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_attention_icon(ctxt: &zbus::object_server::SignalContext<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_overlay_icon(ctxt: &zbus::object_server::SignalContext<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_tool_tip(ctxt: &zbus::object_server::SignalContext<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_title(ctxt: &zbus::object_server::SignalContext<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_menu(ctxt: &zbus::object_server::SignalContext<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_status(
        ctxt: &zbus::object_server::SignalContext<'_>,
        status: String,
    ) -> zbus::Result<()>;

    #[zbus(property)]
    fn id(&self) -> String {
        "dada".into()
    }

    #[zbus(property)]
    fn category(&self) -> String {
        "ApplicationStatus".into()
    }

    #[zbus(property)]
    fn title(&self) -> String {
        "哒哒输入法".into()
    }

    #[zbus(property)]
    fn status(&self) -> String {
        "Active".into()
    }

    /// false = "左键不是我负责的东西"，KDE 于是把左键作为 Activate 发给我们；
    /// 置 true 会变成"左键弹菜单"，而我们没有菜单。
    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> Pixmap {
        self.icon.lock().map(|g| g.clone()).unwrap_or_default()
    }

    #[zbus(property)]
    fn icon_name(&self) -> String {
        String::new()
    }

    /// 规格里是**单个** `s`（不是 `as`）。写成 `as` 会让 watcher 的 Qt 代理
    /// 比对签名失败 ⇒ 整个条目被静默丢弃。
    #[zbus(property)]
    fn icon_theme_path(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn overlay_icon_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn overlay_icon_pixmap(&self) -> Pixmap {
        Vec::new()
    }

    #[zbus(property)]
    fn attention_icon_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn attention_icon_pixmap(&self) -> Pixmap {
        Vec::new()
    }

    #[zbus(property)]
    fn attention_movie_name(&self) -> String {
        String::new()
    }

    /// `(sa(iiay)ss)` = (图标名, 图标像素, 标题, 副标题)。我们没有悬浮提示，
    /// 但**必须按这个签名占位**，否则声明比对不过。
    #[zbus(property)]
    fn tool_tip(&self) -> (String, Pixmap, String, String) {
        (String::new(), Vec::new(), String::new(), String::new())
    }

    /// dbusmenu 的对象路径；`/` = 没有菜单（我们右键直接走 `ContextMenu`）。
    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        OwnedObjectPath::from(ObjectPath::from_static_str_unchecked("/"))
    }

    #[zbus(property)]
    fn window_id(&self) -> i32 {
        0
    }
}

/// 托盘常驻任务：会话总线断了/桌面重启都重来一轮。
async fn serve_tray(tx: mpsc::Sender<Msg>, font: Option<Arc<ab_glyph::FontVec>>) {
    loop {
        if let Err(e) = tray_session(&tx, font.as_deref()).await {
            log::warn!("[dada-panel] 托盘会话结束：{e}（3s 后重来）");
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

async fn tray_session(
    tx: &mpsc::Sender<Msg>,
    font: Option<&ab_glyph::FontVec>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let conn = Connection::session().await?;
    let st = ui_config::read_state();
    let tokens = ui_config::load();
    log::info!("[dada-panel] 托盘初始档位={}", st.glyph());
    let icon = Arc::new(Mutex::new(build_icon(font, &st, &tokens)));
    conn.object_server()
        .at(
            SNI_PATH,
            Tray {
                tx: tx.clone(),
                icon: Arc::clone(&icon),
            },
        )
        .await?;

    let dbus = zbus::fdo::DBusProxy::builder(&conn).build().await?;
    let mut registered = match register_item(&conn).await {
        Ok(()) => {
            log::info!("[dada-panel] 托盘图标已注册（{SNI_WATCHER_NAME}）");
            true
        }
        Err(e) => {
            // 开机时 plasma 的托盘可能比面板晚起，这不是错误，轮询会补上。
            log::warn!("[dada-panel] 托盘暂不可注册：{e}");
            false
        }
    };
    let mut watcher_owner = get_owner(&dbus).await;
    let mut state_mtime = ui_config::state_mtime();
    let mut conf_mtime = ui_config::conf_mtime();
    let mut last_try = std::time::Instant::now();

    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;

        // 没注册上就每 3s 重试；watcher 换主人（plasmashell 重启）就重新注册。
        let owner = get_owner(&dbus).await;
        if owner != watcher_owner {
            log::info!("[dada-panel] 托盘 watcher 换主人（{watcher_owner:?} → {owner:?}），重注册");
            watcher_owner = owner;
            registered = false;
        }
        if !registered && last_try.elapsed() >= Duration::from_secs(3) {
            last_try = std::time::Instant::now();
            match register_item(&conn).await {
                Ok(()) => {
                    registered = true;
                    log::info!("[dada-panel] 托盘图标已注册");
                }
                Err(e) => log::debug!("[dada-panel] 托盘还没就绪：{e}"),
            }
        }

        let s_mtime = ui_config::state_mtime();
        let c_mtime = ui_config::conf_mtime();
        if s_mtime == state_mtime && c_mtime == conf_mtime {
            continue;
        }
        state_mtime = s_mtime;
        conf_mtime = c_mtime;
        let new = build_icon(font, &ui_config::read_state(), &ui_config::load());
        *icon.lock().expect("图标锁中毒") = new;
        // KDE 收到 NewIcon 会重新读 IconPixmap（PropertiesChanged 那套先不用：
        // 属性签名写错会让整个 GetAll 失败，图标直接不出现）。
        emit_new_icon(&conn).await;
    }
}

/// `NewIcon` 信号（无参）。
///
/// 手搓 `Message::signal` 而不是 `#[zbus(signal)]`：后者的
/// `SignalContext<'a>` 借用生命周期没法带到这个轮询循环里（引擎侧同因，见
/// `dada-ibus.rs::DadaEngine::emit`）。
async fn emit_new_icon(conn: &Connection) {
    let built = zbus::Message::signal(SNI_PATH, SNI_IFACE, "NewIcon")
        .and_then(|m| m.interface(SNI_IFACE))
        .and_then(|m| m.member("NewIcon"))
        .and_then(|m| m.build(&()));
    match built {
        Ok(msg) => {
            if let Err(e) = conn.send(&msg).await {
                log::warn!("[dada-panel] 托盘 NewIcon 信号发送失败：{e}");
            }
        }
        Err(e) => log::warn!("[dada-panel] 托盘 NewIcon 构造失败：{e}"),
    }
}

async fn get_owner(dbus: &zbus::fdo::DBusProxy<'_>) -> Option<String> {
    let name = match zbus::names::BusName::try_from(SNI_WATCHER_NAME) {
        Ok(n) => n,
        Err(_) => return None,
    };
    dbus.get_name_owner(name).await.ok().map(|s| s.to_string())
}

// ---------------------------------------------------------------- X11 渲染
//
// 布局与配色逐项目对齐 Windows 端 `dada-tsf/src/cand_window.rs` 的收起态（一行 9 个）：
// 项文本 `N.词`、项间距 12、pad_x 10、pad_y 6、行高 = 字高 + 6，
// 高亮是**选中项自己的圆角胶囊**（左外扩 5、右外扩 8、上下各内缩 1，
// GDI `RoundRect` 传的 10 是直径 ⇒ 圆角半径 5），不是整行通栏色带；
// 底色按 `bg_style` 从主题色推导（纯色/毛玻璃/流光/星点，同 `theme::paint_surface`）。

/// 项间距 / 内边距：与 Windows `make_layout` 的 12 / pad_x 10 / pad_y 6 一致
const GAP: i32 = 12;
const PAD_X: i32 = 10;
const PAD_Y: i32 = 6;
/// 窗口圆角（Windows 用 DWM 系统圆角，这里自绘，视觉尺寸对齐）
const CORNER_R: i32 = 6;

fn rgb_px(c: u32) -> u32 {
    0xFF00_0000 | c
}

/// 画候选窗底 + 1px 描边（bg_style 0..3 全部由主题色推导，不写死常量）。
fn paint_bg(buf: &mut [u32], w: i32, h: i32, t: &ui_config::Tokens) {
    use ui_config::{blend, mix, now_ms};
    let p = t.pal.clone();
    let solid = |buf: &mut [u32], c: u32| {
        for v in buf.iter_mut() {
            *v = rgb_px(c);
        }
    };
    match t.bg_style {
        1 => {
            // 毛玻璃：底色提亮 + 上 2/3 高光带
            solid(buf, blend(p.back, 18));
            let band_bottom = (h * 2 / 3).max(8);
            for py in 0..band_bottom {
                for px in 0..w {
                    buf[(py * w + px) as usize] = rgb_px(blend(p.back, 50));
                }
            }
        }
        2 => {
            // 流光：主题底色压暗做底，扫过的光带取主题高亮色
            solid(buf, blend(p.back, -14));
            let phase = ((now_ms() % 8000) as f32 / 1000.0 * 60.0) as i32 % (w + 60) - 30;
            let band = mix(p.back, p.hilited_back.max(p.comment), 0.45);
            for py in 0..h {
                for px in 0..w {
                    if px >= phase && px < phase + 36 {
                        buf[(py * w + px) as usize] = rgb_px(band);
                    }
                }
            }
        }
        3 => {
            // 星点：主题底色压暗 + 前景色小点（点色跟文字走，深浅主题都看得见）
            solid(buf, blend(p.back, -20));
            let dot = rgb_px(mix(p.text, p.back, 0.25));
            for i in 0..16u32 {
                let x = ((i.wrapping_mul(67) + 3) % (w.max(1) as u32)) as i32 + PAD_X / 2;
                let y = ((i.wrapping_mul(37) + 9) % (h.max(1) as u32)) as i32 + 4;
                for dy in 0..3 {
                    for dx in 0..3 {
                        let (px, py) = (x + dx, y + dy);
                        if px < w && py < h {
                            buf[(py * w + px) as usize] = dot;
                        }
                    }
                }
            }
        }
        _ => solid(buf, p.back),
    }
    let edge = rgb_px(p.border);
    for px in 0..w {
        buf[px as usize] = edge;
        buf[((h - 1) * w + px) as usize] = edge;
    }
    for py in 0..h {
        buf[(py * w) as usize] = edge;
        buf[(py * w + w - 1) as usize] = edge;
    }
}

/// 圆角矩形填充（高亮胶囊 / 菜单选中行同一观感）
fn fill_round_rect(
    buf: &mut [u32],
    win_w: i32,
    win_h: i32,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    r: i32,
    color: u32,
) {
    let (c, rad) = (rgb_px(color), r.max(0));
    for py in y0.max(0)..y1.min(win_h) {
        for px in x0.max(0)..x1.min(win_w) {
            let dx = if px < x0 + rad { x0 + rad - px } else if px >= x1 - rad { px - (x1 - rad - 1) } else { 0 };
            let dy = if py < y0 + rad { y0 + rad - py } else if py >= y1 - rad { py - (y1 - rad - 1) } else { 0 };
            if dx * dx + dy * dy <= rad * rad {
                buf[(py * win_w + px) as usize] = c;
            }
        }
    }
}

/// 单字步进宽 = max(h_advance, 墨迹宽)。box 里这份 Noto Sans Mono CJK VF 经
/// ab_glyph 实例化后，h_advance 和 glyph_bounds 对 CJK 都只给约半宽（~13px），
/// 直接用会让 "你好" 互相重叠、窗口算窄把高亮胶囊裁掉；只有轮廓本身是对的，
/// 所以 ink 宽从 outline 的 px_bounds（光栅化实际用的盒）量。
fn char_step(font: &ab_glyph::FontVec, scale: ab_glyph::PxScale, c: char) -> f32 {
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

/// 量一段文字的占宽（与 `draw_text` 推进的宽度一致）
fn measure(font: &ab_glyph::FontVec, scale: ab_glyph::PxScale, s: &str) -> i32 {
    s.chars().map(|c| char_step(font, scale, c)).sum::<f32>() as i32
}

/// 把一段字画进缓冲（左端 x、基线 baseline），返回画完后的推进 x。
/// 候选窗和设置窗共用这一份 —— 两端必须是同一个字形算法，否则同一字号
/// 在两扇窗里错位半像素。
fn draw_text(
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
        pen_x += char_step(font, scale, ch) as i32;
    }
    pen_x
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

/// WM_CLASS：verify.py 的窗口扫描与 xprop 排障都靠它认窗口
/// （候选窗 `dada-panel`、设置窗 `dada-settings`）。
fn set_wm_class(
    conn: &x11rb::rust_connection::RustConnection,
    win: x11rb::protocol::xproto::Window,
    class: &[u8],
) -> Result<(), String> {
    use x11rb::protocol::xproto::*;
    let atom = conn
        .intern_atom(false, b"WM_CLASS")
        .map_err(|e| format!("intern_atom: {e}"))?
        .reply()
        .map_err(|e| format!("intern_atom reply: {e}"))?
        .atom;
    conn.change_property8(PropMode::REPLACE, win, atom, AtomEnum::STRING, class)
        .map_err(|e| format!("change_property: {e}"))?
        .check()
        .map_err(|e| format!("change_property reply: {e}"))
}

/// 圆角抠角：**先画内容再切角**，否则高亮胶囊会把角补成直角。
fn round_corners(buf: &mut [u32], w: i32, h: i32, r: i32) {
    for py in 0..h {
        for px in 0..w {
            let dx = if px < r { r - px } else if px >= w - r { px - (w - r - 1) } else { 0 };
            let dy = if py < r { r - py } else if py >= h - r { py - (h - r - 1) } else { 0 };
            if dx * dx + dy * dy > r * r {
                buf[(py * w + px) as usize] = 0;
            }
        }
    }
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
    /// 建第二扇窗（设置窗）要复用的三样：根窗、视觉、 colormap。
    /// 深度跟根窗不一样的窗口没有显式 colormap 会 BadMatch。
    root: x11rb::protocol::xproto::Window,
    visual: x11rb::protocol::xproto::Visualid,
    cmap: Option<x11rb::protocol::xproto::Colormap>,
    /// 设置窗（#25）。懒建：第一次点托盘图标才建；X 重连时随本结构一起丢弃
    /// （窗口 id 已经连着旧连接死了，复用会打到不存在的窗口上）。
    settings: Option<Settings>,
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
        let root = screen.root;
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
        let mut cmap = None;
        if depth == 32 {
            let cm = conn.generate_id().map_err(|e| format!("generate_id: {e}"))?;
            conn.create_colormap(ColormapAlloc::NONE, cm, root, visual_id)
                .map_err(|e| format!("create_colormap: {e}"))?
                .check()
                .map_err(|e| format!("create_colormap reply: {e}"))?;
            aux = aux.colormap(cm);
            cmap = Some(cm);
        }
        let win = conn.generate_id().map_err(|e| format!("generate_id: {e}"))?;
        conn.create_window(depth, win, root, -200, -200, 10, 10, 0,
            WindowClass::INPUT_OUTPUT, visual_id, &aux)
            .map_err(|e| format!("create_window: {e}"))?
            .check()
            .map_err(|e| format!("create_window reply: {e}"))?;
        let gc = conn.generate_id().map_err(|e| format!("generate_id: {e}"))?;
        conn.create_gc(gc, win, &CreateGCAux::new().graphics_exposures(0))
            .map_err(|e| format!("create_gc: {e}"))?
            .check()
            .map_err(|e| format!("create_gc reply: {e}"))?;
        set_wm_class(&conn, win, b"dada-panel\0dada-panel\0")?;
        conn.flush().map_err(|e| format!("flush: {e}"))?;

        let margin_bottom = std::env::var("DADA_CAND_BOTTOM_MARGIN")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(72);

        Ok(Self {
            conn,
            win,
            gc,
            depth,
            sw,
            sh,
            margin_bottom,
            mapped: false,
            root,
            visual: visual_id,
            cmap,
            settings: None,
        })
    }

    /// 返回 false = X 连接已坏，调用方应重连（重连期间 last 缓存保证恢复后能补画）。
    fn render(
        &mut self,
        cands: &[String],
        labels: &[String],
        cursor: usize,
        font: &ab_glyph::FontVec,
        t: &ui_config::Tokens,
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

        let scale = ab_glyph::PxScale::from(t.font_px as f32);
        let scaled = font.as_scaled(scale);
        let ascent = scaled.ascent();
        // 行高 = 字高 + 6（Windows `theme::line_h` 同式：tmHeight + 6）
        let text_h = (ascent - scaled.descent()).ceil() as i32;
        let line_h = text_h + 6;

        let default_labels = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
        // 每项一个字符串 "N.词"，项间留 12（Windows item_label + 12px 间距）
        let items: Vec<String> = cands
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let label = labels
                    .get(i)
                    .map(|s| s.as_str())
                    .or(default_labels.get(i).copied())
                    .unwrap_or("");
                format!("{label}.{c}")
            })
            .collect();
        let item_w: Vec<i32> = items.iter().map(|s| measure(font, scale, s)).collect();
        let content_w = item_w.iter().sum::<i32>() + GAP * (items.len() as i32 - 1).max(0);
        let w = (PAD_X * 2 + content_w.max(80)).max(120);
        let h = (PAD_Y * 2 + line_h).max(32);
        let x = (self.sw - w) / 2;
        let y = self.sh - self.margin_bottom - h;

        let opaque = self.depth == 32;
        let mut buf = vec![0u32; (w * h) as usize];
        paint_bg(&mut buf, w, h, t);

        let row_y = PAD_Y;
        let text_top = row_y + (line_h - text_h) / 2;
        let baseline = text_top + ascent.ceil() as i32;
        let mut item_x = PAD_X;
        for (i, it) in items.iter().enumerate() {
            let selected = i == cursor;
            if selected {
                // 胶囊：左外扩 5、右外扩 8、上下各内缩 1，圆角半径 5
                // （Windows `theme::pill(.., 10, ..)` 传的是直径）
                fill_round_rect(
                    &mut buf,
                    w,
                    h,
                    item_x - 5,
                    row_y + 1,
                    item_x + item_w[i] + 8,
                    row_y + line_h - 1,
                    5,
                    t.pal.hilited_back,
                );
            }
            let color = if selected { t.pal.hilited_text } else { t.pal.text };
            draw_text(font, scale, &mut buf, w, h, it, item_x, baseline, color);
            item_x += item_w[i] + GAP;
        }

        // 圆角最后抠：先画内容再切角，否则高亮胶囊会把角补成直角。
        if opaque {
            round_corners(&mut buf, w, h, CORNER_R);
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

// ---------------------------------------------------------------- 设置窗（#25）
//
// 对齐 Windows 端能对齐的部分：外观（背景样式/深浅色/候选字号）+ 引擎真正认的
// 三项（方案 / 双拼方案 / 模糊音）。**没有**放"自学习词条"这类改了没用的假开关 ——
// Linux 引擎还没移植自学习（任务 #28），摆了就是不生效。
//
// 形态沿用本文件既有的自绘路线（和候选窗、Windows 端主题化方案菜单同一个观感）：
// override-redirect 窗口 + ab_glyph + PutImage，不引 GTK/Qt。代价是没有 WM 给的
// 标题栏与拖动，所以窗内自绘 × 关闭；好处是不会抢输入焦点 —— 输入法设置窗一旦
// 抢焦点，用户点完就没法接着打字了。

/// 设置窗定宽：内容最多的一行（7 个双拼方案）按 15px 排下来 ~420，留余量
const SET_W: i32 = 460;
const SET_PAD: i32 = 14;
/// 标签列宽：四字标签（"双拼方案"）@15px ≈ 60px，再留 8 的间距
const SET_LABEL_W: i32 = 74;
const CHIP_PAD_X: i32 = 9;
const CHIP_GAP: i32 = 6;
/// 一行放不下时的换行行距（比 CHIP_GAP 大，让两行胶囊分得开）
const CHIP_LINE_GAP: i32 = 6;
const ROW_GAP: i32 = 10;
/// 设置窗自己的字号：跟"候选字号"解耦，否则用户把字号调到 48 会把设置窗撑散架
const SET_FONT_PX: i32 = 15;

/// 一颗可点胶囊对应的动作。值就是写进 conf 的字符串（与 dada-ibus 的
/// `parse_mode` / `parse_scheme` / `parse_fuzzy` 认的形式完全一致）。
#[derive(Clone, Copy, PartialEq)]
enum Act {
    Mode(&'static str),
    Scheme(&'static str),
    Ascii(bool),
    Fuzzy(&'static str),
    Bg(u32),
    Dark(bool),
    /// 候选字号增量；0 只用于"显示当前值"那颗（点了不改）
    Font(i32),
    Close,
}

/// 命中测试用的一颗胶囊（绝对坐标，随每次排版重建）
struct Chip {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    text: String,
    on: bool,
    act: Act,
}

struct Settings {
    win: x11rb::protocol::xproto::Window,
    gc: x11rb::protocol::xproto::Gcontext,
    /// 用户要它显示吗（false 时 render 负责 unmap）
    shown: bool,
    /// 需要重画（开合、点击、conf 变了、Expose 都会置位；静止时一帧不画）
    dirty: bool,
    hits: Vec<Chip>,
}

/// 一行 = 标签 + 胶囊组：`(标签, [(文字, 动作, 是否当前值)])`
type Row = (&'static str, Vec<(String, Act, bool)>);

/// 按当前 conf 现场排一遍设置窗的内容。
///
/// 🔴 读的是 **conf（用户的意图）**，不是引擎运行态文件：运行态要等下一次按键
/// 才和 conf 对齐，拿它回显就变成"点了一下没反应"。
/// 开发机上 `DADA_MODE` 等环境变量优先级更高（见 `ui_config::engine_conf`），
/// 那种情况下会出现"写进 conf 但显示不动"—— 桌面会话不设这些变量，不为此加代码。
fn settings_rows(t: &ui_config::Tokens) -> Vec<Row> {
    let ec = ui_config::engine_conf();
    let on = |k: &str| {
        ec.fuzzy
            .split(|c: char| c == ',' || c == '|' || c.is_whitespace())
            .any(|x| x.eq_ignore_ascii_case(k))
    };
    let mode = ec.mode.as_str();
    let scheme = ec.dp_scheme.as_str();

    vec![
        (
            "输入语言",
            vec![
                ("中文".into(), Act::Ascii(false), !ec.ascii),
                ("英文".into(), Act::Ascii(true), ec.ascii),
            ],
        ),
        (
            "输入方案",
            vec![
                ("全拼".into(), Act::Mode("pinyin"), mode == "pinyin"),
                ("双拼".into(), Act::Mode("double"), mode == "double"),
                ("五笔".into(), Act::Mode("wubi"), mode == "wubi"),
            ],
        ),
        (
            "双拼方案",
            [
                ("flypy", "小鹤"),
                ("natural", "自然码"),
                ("abc", "ABC"),
                ("mspy", "微软"),
                ("sogou", "搜狗"),
                ("ziguang", "紫光"),
                ("ls17", "LS17"),
                ("shoudao", "首道"),
            ]
            .into_iter()
            .map(|(id, name)| (name.into(), Act::Scheme(id), scheme == id))
            .collect(),
        ),
        (
            "模糊音",
            [
                ("zh", "zh=z"),
                ("ch", "ch=c"),
                ("sh", "sh=s"),
                ("ng", "ng=n"),
                ("hf", "h=f"),
            ]
            .into_iter()
            .map(|(id, name)| (name.into(), Act::Fuzzy(id), on(id)))
            .collect(),
        ),
        (
            "候选窗背景",
            [("纯色", 0u32), ("毛玻璃", 1), ("流光", 2), ("星点", 3)]
                .into_iter()
                .map(|(name, v)| (name.into(), Act::Bg(v), t.bg_style == v))
                .collect(),
        ),
        (
            "主题",
            vec![
                ("浅色".into(), Act::Dark(false), !t.dark),
                ("深色".into(), Act::Dark(true), t.dark),
            ],
        ),
        (
            "候选字号",
            vec![
                ("−".into(), Act::Font(-1), false),
                (format!("{} px", t.font_px), Act::Font(0), true),
                ("＋".into(), Act::Font(1), false),
            ],
        ),
    ]
}

/// 写一项配置。key/value 全部走 conf，和 Windows 端"写注册表→引擎重读"同构。
fn apply(act: Act, t: &ui_config::Tokens) {
    let (key, value) = match act {
        Act::Mode(v) => ("mode", v.to_string()),
        Act::Scheme(v) => ("dp_scheme", v.to_string()),
        Act::Ascii(on) => ("ascii", if on { "1" } else { "0" }.to_string()),
        Act::Bg(n) => ("bg_style", n.to_string()),
        Act::Dark(b) => ("dark", if b { "1" } else { "0" }.to_string()),
        Act::Font(d) => {
            if d == 0 {
                return;
            }
            ("font_px", (t.font_px + d).clamp(11, 48).to_string())
        }
        Act::Fuzzy(f) => {
            // 模糊音是**可叠加的集合**：在现有列表里增删这一项，其它项原样留着
            let mut items: Vec<String> = ui_config::engine_conf()
                .fuzzy
                .split(|c: char| c == ',' || c == '|' || c.is_whitespace())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .collect();
            match items.iter().position(|x| x.eq_ignore_ascii_case(f)) {
                Some(i) => {
                    items.remove(i);
                }
                None => items.push(f.to_string()),
            }
            ("fuzzy", items.join(","))
        }
        Act::Close => return,
    };
    if let Err(e) = ui_config::set_value(key, &value) {
        log::error!("[dada-panel] 设置窗写 {key}={value} 失败：{e}");
        return;
    }
    log::info!("[dada-panel] 设置窗：{key} = {value}");
    if matches!(act, Act::Mode(_) | Act::Ascii(_)) {
        // 托盘徽章（中/双/五/英）读的是**运行态**文件，引擎要等下一次按键才回写；
        // 这里按刚写进 conf 的意图先补一份，点完图标立刻变色。引擎随后
        // `apply_conf_if_changed` 也会把模式/英文态对齐 conf，两边不会互相踩。
        let ec = ui_config::engine_conf();
        ui_config::write_state(&ec.to_state());
    }
}

impl Xui {
    /// 懒建设置窗（第二扇 override-redirect 窗，复用候选窗的视觉与 colormap）。
    fn ensure_settings(&mut self) -> Result<(), String> {
        use x11rb::protocol::xproto::*;
        if self.settings.is_some() {
            return Ok(());
        }
        let win = self.conn.generate_id().map_err(|e| format!("generate_id: {e}"))?;
        let mut aux = CreateWindowAux::new()
            // BUTTON_PRESS 是这扇窗和候选窗唯一多出来的事件位：设置窗要靠它点胶囊。
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::STRUCTURE_NOTIFY,
            )
            .override_redirect(1)
            .border_pixel(0);
        if let Some(cm) = self.cmap {
            aux = aux.colormap(cm);
        }
        self.conn
            .create_window(
                self.depth,
                win,
                self.root,
                -400,
                -400,
                SET_W as u16,
                40,
                0,
                WindowClass::INPUT_OUTPUT,
                self.visual,
                &aux,
            )
            .map_err(|e| format!("create_window(设置窗): {e}"))?
            .check()
            .map_err(|e| format!("create_window(设置窗) reply: {e}"))?;
        let gc = self.conn.generate_id().map_err(|e| format!("generate_id: {e}"))?;
        self.conn
            .create_gc(gc, win, &CreateGCAux::new().graphics_exposures(0))
            .map_err(|e| format!("create_gc: {e}"))?
            .check()
            .map_err(|e| format!("create_gc reply: {e}"))?;
        set_wm_class(&self.conn, win, b"dada-settings\0dada-settings\0")?;
        self.settings = Some(Settings {
            win,
            gc,
            shown: false,
            dirty: true,
            hits: Vec::new(),
        });
        log::info!("[dada-panel] 设置窗已建（窗口 id {win}）");
        Ok(())
    }

    /// 托盘点击：开 ↔ 合。
    fn toggle_settings(&mut self) {
        use x11rb::protocol::xproto::ConnectionExt as _;
        if let Err(e) = self.ensure_settings() {
            log::error!("[dada-panel] 设置窗建不出来：{e}");
            return;
        }
        let (win, shown) = match self.settings.as_ref() {
            Some(s) => (s.win, s.shown),
            None => return,
        };
        let Some(s) = self.settings.as_mut() else { return };
        s.shown = !shown;
        s.dirty = true;
        if !s.shown {
            // 关掉就立刻 unmap：留着盖住屏幕中间的候选区，用户会以为面板坏了
            let _ = self.conn.unmap_window(win);
            let _ = self.conn.flush();
        }
    }

    /// 命中测试：点中的胶囊 → 写配置 → 重排。返回 false = 连接已断。
    fn settings_click(&mut self, px: i32, py: i32, t: &ui_config::Tokens) -> bool {
        let act = match self.settings.as_ref() {
            Some(s) => s
                .hits
                .iter()
                .find(|c| c.x <= px && px < c.x + c.w && c.y <= py && py < c.y + c.h)
                .map(|c| c.act),
            None => None,
        };
        let Some(act) = act else { return true };
        if act == Act::Close {
            log::info!("[dada-panel] 设置窗：关闭");
            self.toggle_settings();
            return self.conn.flush().is_ok();
        }
        apply(act, t);
        if let Some(s) = self.settings.as_mut() {
            s.dirty = true;
        }
        self.conn.flush().is_ok()
    }

    /// 画设置窗。返回 false = X 连接已坏（调用方重连）。
    fn render_settings(&mut self, font: &ab_glyph::FontVec, t: &ui_config::Tokens) -> bool {
        use x11rb::protocol::xproto::*;
        let Some(s) = self.settings.as_ref() else {
            return true;
        };
        let (win, gc, dirty, shown) = (s.win, s.gc, s.dirty, s.shown);
        if !dirty {
            return true;
        }
        if !shown {
            if let Some(s) = self.settings.as_mut() {
                s.dirty = false;
                s.hits.clear();
            }
            return true;
        }

        let scale = ab_glyph::PxScale::from(SET_FONT_PX as f32);
        let scaled = font.as_scaled(scale);
        let ascent = scaled.ascent();
        let text_h = (ascent - scaled.descent()).ceil() as i32;
        let line_h = text_h + 6;
        let chip_h = line_h + 2;

        // ---- 排版（第 1 遍：只量不改 X）----
        let rows = settings_rows(t);
        let mut chips: Vec<Chip> = Vec::new();
        let mut labels: Vec<(&'static str, i32)> = Vec::new();
        let title_y = SET_PAD;
        let mut y = title_y + line_h + ROW_GAP;
        let x0 = SET_PAD + SET_LABEL_W;
        for (label, items) in &rows {
            let mut x = x0;
            let mut first = true;
            for (text, act, on) in items {
                let cw = measure(font, scale, text) + CHIP_PAD_X * 2;
                if !first && x + cw > SET_W - SET_PAD {
                    x = x0;
                    y += chip_h + CHIP_LINE_GAP;
                }
                chips.push(Chip {
                    x,
                    y,
                    w: cw,
                    h: chip_h,
                    text: text.clone(),
                    on: *on,
                    act: *act,
                });
                x += cw + CHIP_GAP;
                first = false;
            }
            labels.push((*label, y));
            y += chip_h + ROW_GAP;
        }
        let hint = "改动写进 ui.conf：配色/字号即时生效，方案与模糊音在下一次按键时对齐引擎";
        let hint_y = y + 2;
        let h = hint_y + chip_h + SET_PAD;
        let w = SET_W;

        // 关闭按钮：右上角一颗 ×（override-redirect 没有 WM 标题栏，只能自绘）
        let close_w = measure(font, scale, "×") + CHIP_PAD_X * 2;
        chips.push(Chip {
            x: w - SET_PAD - close_w,
            y: title_y,
            w: close_w,
            h: chip_h,
            text: "×".into(),
            on: false,
            act: Act::Close,
        });

        // ---- 绘制 ----
        let opaque = self.depth == 32;
        let mut buf = vec![0u32; (w * h) as usize];
        paint_bg(&mut buf, w, h, t);
        let pal = &t.pal;
        let off_bg = ui_config::blend(pal.back, if t.dark { 20 } else { -12 });

        // 一行文字的基线：胶囊内上下各留 (chip_h - text_h)/2，再走一个 ascent。
        let base_at = |cy: i32| -> i32 { cy + (chip_h - text_h) / 2 + ascent.ceil() as i32 };
        draw_text(font, scale, &mut buf, w, h, "哒哒输入法 · 设置", SET_PAD, base_at(title_y), pal.text);
        for (label, ly) in &labels {
            draw_text(font, scale, &mut buf, w, h, label, SET_PAD, base_at(*ly), pal.text);
        }
        for c in &chips {
            let (bg, fg) = if c.on {
                (pal.hilited_back, pal.hilited_text)
            } else {
                (off_bg, pal.text)
            };
            fill_round_rect(&mut buf, w, h, c.x, c.y, c.x + c.w, c.y + c.h, 5, bg);
            draw_text(font, scale, &mut buf, w, h, &c.text, c.x + CHIP_PAD_X, base_at(c.y), fg);
        }
        draw_text(font, scale, &mut buf, w, h, hint, SET_PAD, base_at(hint_y), pal.comment);
        if opaque {
            round_corners(&mut buf, w, h, CORNER_R);
        }

        let bytes: Vec<u8> = buf.iter().flat_map(|p| p.to_le_bytes()).collect();
        let x = (self.sw - w) / 2;
        let yy = (self.sh - h) / 3;
        let _ = self.conn.configure_window(
            win,
            &ConfigureWindowAux::new()
                .x(x)
                .y(yy)
                .width(w as u32)
                .height(h as u32),
        );
        let _ = self.conn.put_image(
            ImageFormat::Z_PIXMAP,
            win,
            gc,
            w as u16,
            h as u16,
            0,
            0,
            0,
            self.depth,
            &bytes,
        );
        let _ = self.conn.map_window(win);
        let alive = self.conn.flush().is_ok();
        if let Some(s) = self.settings.as_mut() {
            s.hits = chips;
            s.dirty = false;
        }
        alive
    }

    /// 分发一条 X 事件。返回 false = 连接已断，调用方重连。
    ///
    /// 候选窗不用处理 Expose：PutImage 的内容常驻，XWayland/合成器自己会补。
    fn handle_event(&mut self, ev: &x11rb::protocol::Event, t: &ui_config::Tokens) -> bool {
        use x11rb::protocol::Event;
        match ev {
            Event::ButtonPress(b) => {
                let hit = self.settings.as_ref().map(|s| s.win) == Some(b.event);
                if hit && b.detail == 1 {
                    return self.settings_click(b.event_x as i32, b.event_y as i32, t);
                }
                true
            }
            Event::Expose(e) => {
                if self.settings.as_ref().map(|s| s.win) == Some(e.window) {
                    if let Some(s) = self.settings.as_mut() {
                        s.dirty = true;
                    }
                }
                true
            }
            _ => true,
        }
    }
}

fn x_thread(rx: mpsc::Receiver<Msg>, font: Option<Arc<ab_glyph::FontVec>>) {
    let Some(font) = font else {
        log::error!("[dada-panel] 找不到 CJK 字体，候选窗画不出文字（设 DADA_PANEL_FONT）");
        return;
    };
    // 令牌（配色/字号/背景样式）来自 ~/.config/dada/ui.conf；文件一改（设置窗写回）
    // 下一次重绘就生效，不用重启面板。
    let mut tokens = ui_config::load();
    log::info!(
        "[dada-panel] 主题：dark={} bg_style={} font_px={} 高亮=#{:06X}",
        tokens.dark,
        tokens.bg_style,
        tokens.font_px,
        tokens.pal.hilited_back
    );
    let mut conf_mtime = std::fs::metadata(ui_config::conf_path())
        .ok()
        .and_then(|m| m.modified().ok());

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
                Ok(Msg::OpenSettings) => {
                    log::info!("[dada-panel] 托盘点击 → 开合设置窗");
                    xui.toggle_settings();
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            let now_mtime = std::fs::metadata(ui_config::conf_path())
                .ok()
                .and_then(|m| m.modified().ok());
            if now_mtime != conf_mtime {
                conf_mtime = now_mtime;
                tokens = ui_config::load();
                log::info!("[dada-panel] 配置已更新：dark={} bg_style={}", tokens.dark, tokens.bg_style);
                // 设置窗里每一颗胶囊的选中态都来自这些令牌，必须跟着重排
                if let Some(s) = xui.settings.as_mut() {
                    s.dirty = true;
                }
            }
            let mut ok = match &last {
                Some((cands, labels, cursor)) => {
                    xui.render(cands, labels, *cursor, &font, &tokens)
                }
                None if xui.mapped => xui.render(&[], &[], 0, &font, &tokens),
                None => true,
            };
            ok = xui.render_settings(&font, &tokens) && ok;
            if !ok {
                log::warn!("[dada-panel] X 渲染报错，重连 X");
                break;
            }
            // 流光背景要持续重绘（上面 150ms 一帧），其余样式重画同样内容也幂等。
            // 事件一次排空：设置窗的点击要是攒到下一帧才处理，连点两下会丢一颗。
            let mut alive = true;
            loop {
                match xui.conn.poll_for_event() {
                    Ok(Some(ev)) => alive = xui.handle_event(&ev, &tokens),
                    Ok(None) => break,
                    Err(e) => {
                        log::warn!("[dada-panel] X 事件循环报错：{e}，重连 X");
                        alive = false;
                        break;
                    }
                }
            }
            if !alive {
                break;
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

    // 字体只加载一次，X 线程和托盘共享（Noto CJK 一份十几 MB，不该有两份）。
    let font: Option<Arc<ab_glyph::FontVec>> = load_font().map(Arc::new);

    let (tx, rx) = mpsc::channel::<Msg>();
    {
        let font = font.clone();
        std::thread::spawn(move || x_thread(rx, font));
    }
    // 托盘挂在**会话总线**上，和 IBus 私有总线那条连接互不相干：
    // IBus daemon 重启时图标不能跟着消失。
    // 🔴 不在启动时无条件注册：只有真正拿到 `org.freedesktop.IBus.Panel` 名的主面板
    // 才显示托盘图标。否则（旧安装残留、第二个实例、连错总线）每个进程都会往托盘
    // 塞一个图标 —— 用户看到两个一模一样的「哒」，而且点到的可能是没连上 IBus 的那个。
    let mut tray_started = false;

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
                            if tray_started {
                                // 本进程之前已经拿到过 Panel 名并挂出了托盘图标：现在占名失败
                                // 说明同一 IBus daemon 上已有新的主面板（daemon 重启后 KWin
                                // 拉起了新 panel，或旧 panel 残留）。必须直接退出让 SNI 连接
                                // 断开，否则旧托盘图标会一直留在系统托盘里形成多个「哒」。
                                log::warn!("[dada-panel] 占名失败：{e}；本进程已非主面板，退出以撤下旧托盘图标");
                                std::process::exit(0);
                            }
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
        if !tray_started {
            tray_started = true;
            tokio::spawn(serve_tray(tx.clone(), font.clone()));
        }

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
