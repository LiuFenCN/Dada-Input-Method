//! 哒哒输入法 IBus 引擎（Linux 端）。
//!
//! 架构沿用三端一致的原则：**解码逻辑全在 `ime-core::decoder::session`（平台中立）**，
//! 本文件只做三件事：
//! 1. 把 IBus 的 D-Bus 按键事件翻译成解码核调用；
//! 2. 把解码结果编码成 IBus 的 GObject 可序列化对象（见 `serializable` 子模块）；
//! 3. 发信号更新组字区（preedit）与候选表（lookup table）。
//!
//! 候选窗走**IBus 内置 panel**：我们只发 `UpdateLookupTable`，由 IBus 负责渲染与
//! 翻页，不自绘 GTK —— 省掉一整套 UI 代码，也自动适配各桌面主题。
//!
//! ## 为什么用 async zbus 而不是 blocking
//!
//! `zbus::blocking::Connection::object_server().at()` 底层**仍是 async**
//! （blocking 包装只是用内部 runtime 驱动消息循环）。IBus 的引擎本身要长期
//! 挂在 session bus 上收发消息，用 async API 更直接，也让 `#[zbus(signal)]`
//! 的信号发射（它要求 future）能正常工作。
//!
//! ## ⚠️ 接口签名全部来自 Fedora ibus 1.5.34 实测
//!
//! 不是照抄旧文档 —— 从 `libibus-1.0.so.5` 与 `/usr/bin/ibus-daemon` 的内嵌
//! introspection XML 里提取的。几个**与老文档不一致、会静默出错**的点：
//! - `ProcessKeyEvent(u,u,u) -> b`：出参**只有 handled**，老文档里还有 keysym；
//! - `UpdatePreeditText(v,u,b,u)`：**四个参数**（text/cursor/visible/mode），
//!   老文档是三参；少一个会让 daemon `GLib-ERROR` **直接 abort**；
//! - `UpdateLookupTable(v,b)`：候选表载荷必须按 IBus 1.5.34 的 **9 字段**布局
//!   （含 `page_size`/`round`/`orientation`/`labels`），且 `candidates` 每项
//!   是 `IBusText` 而非 `IBusCandidate` —— 详见 `ibus/serializable.rs`；

// IBus GObject 可序列化编码。
//
// ⚠️ 放在 `ibus/` 子目录而不是 `src/bin/serializable.rs`：cargo 会把
// `src/bin/*.rs` **自动发现成独立可执行目标**，导致子模块被当成 bin 编译、
// 报"找不到 crate root / 没有 main"。放子目录即可避开。
pub mod ibus {
    pub mod serializable;
}

// 与候选面板/设置窗共用的配置层（`~/.config/dada/ui.conf` + 运行态文件）。
// 放 `src/shared/` 而不是 `src/bin/`：cargo 会把 `src/bin/*.rs` 自动发现成 bin。
#[path = "../shared/ui_config.rs"]
mod ui_config;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use ime_core::decoder::double_pinyin_data::DoublePinyinScheme;
use ime_core::decoder::session::DecoderSession;
use ime_core::decoder::FuzzyConfig;
use zbus::Connection;
use zbus::ConnectionBuilder;
use zbus::zvariant::OwnedObjectPath;

use ibus::serializable::{lookup_table, ibus_text};

/// 引擎在 bus 上的对象路径。
const ENGINE_PATH: &str = "/org/freedesktop/IBus/Engine/dada";
const ENGINE_IFACE: &str = "org.freedesktop.IBus.Engine";

/// 引擎的对外名字（`ibus list` 里显示的）。
pub const ENGINE_NAME: &str = "dada";
pub const ENGINE_LABEL: &str = "哒哒输入法";

/// 🔴 组件名，必须与 `packaging/dada.xml` 的 `<name>` 完全一致：
/// IBus 的首选项列表来自组件文件，运行时注册再报一个别名就会被当成第二个组件。
pub const COMPONENT_NAME: &str = "org.freedesktop.IBus.Dada";

/// 引擎版本（注册时随`IBusEngineDesc` 上报，便于 `ibus list` 排查）。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 候选窗**每页**条数。
///
/// 🔴 **2026-10-10 修复**：之前是把解码核给的全部候选一次整表发出去，
/// 实测单个按键就是 **263 条**，每次按键都要把几百个 `IBusText` struct 推过
/// D-Bus。副作用不止是慢 —— GTK panel 会照单把 263 行画成一个超长候选框，
/// 而且**我们自己的"翻页"其实是按 5 个一组挪高亮**，越界就要绕回首个候选，
/// 与用户预期完全不符。
///
/// 正确做法是引擎侧切片：只发当前页，由 `-` / `=` 翻页。
const PAGE_SIZE: usize = 9;

/// X11 keysym 常量（只列用得到的）。IBus 的 `ProcessKeyEvent` 传的是
/// **X11 keysym**，不是 Unicode 码点。
mod keysym {
    pub const BACKSPACE: u32 = 0xff08;
    pub const RETURN: u32 = 0xff0d;
    pub const ESCAPE: u32 = 0xff1b;
    pub const SPACE: u32 = 0x0020;
    pub const KP_SPACE: u32 = 0xff80;
    pub const MINUS: u32 = 0x002d;
    pub const EQUALS: u32 = 0x003d;
    pub const PERIOD: u32 = 0x002e;
    pub const GRAVE: u32 = 0x0060;
    pub const PAGE_UP: u32 = 0xff55;
    pub const PAGE_DOWN: u32 = 0xff56;

    /// 字母 A-Z 的 keysym 恒等于其ASCII 码（X11 规范），按区间判断即可。
    pub fn is_ascii_letter(v: u32) -> bool {
        (0x61..=0x7a).contains(&v) || (0x41..=0x5a).contains(&v)
    }
    pub fn is_digit(v: u32) -> bool {
        (0x30..=0x39).contains(&v)
    }
}

/// 修饰键掩码（IBus `state` 位图，与 X11 相同）。
mod modmask {
    pub const SHIFT: u32 = 1 << 0;
    /// CapsLock（X11 `LockMask`）。英文直输下 keyval 可能未随锁定态转大写，用它兜底。
    pub const LOCK: u32 = 1 << 1;
    pub const CONTROL: u32 = 1 << 2;
    pub const MOD1: u32 = 1 << 3; // Alt

    /// 🔴 **按键"抬起"标记**（`IBUS_RELEASE_MASK`，即 IBus/WebKitGTK 的 `1<<30`）。
    ///
    /// 实测 2026-10-10：Wayland 下 KWin→IBus 的链路**按下和抬起各发一次**
    /// `ProcessKeyEvent`，唯一区别就是第 3 个参数 `state` 是否带这一位：
    ///
    /// ```text
    /// ProcessKeyEvent(ctx44)  uint32 110  uint32 49  uint32 0            ← 'n' 按下
    /// ProcessKeyEvent(ctx44)  uint32 110  uint32 49  uint32 1073741824   ← 'n' 抬起
    /// ```
    ///
    /// 早期版本没判这一位，于是**每个字母被塞进缓冲区两次**（`n`→`nn`），
    /// `nn` 不是合法拼音 → 解码核返回空 → 组字区被清空 → 表现就是"打不出中文"
    /// 且"按键看着重复"。务必在入口处就把抬起事件挡掉。
    pub const RELEASE: u32 = 1 << 30;

    /// 真实修饰键只占低 28 位（排除 fastpan-linux/虚拟终端等位），取state 时先掩一遍。
    pub const MODIFIER_MASK: u32 = (1 << 28) - 1;
}

/// 输入方案（中文下）。
///
/// 🔴 英文不再是一种“方案”：它和 Windows 的 `ascii_mode` 一样是独立的
/// 中/英直通态（`EngineState::ascii`）。旧版把英文塞进方案环，导致
/// `Ctrl+Space` 一次在 全拼/双拼/五笔/英文 四档里循环，英文还要走候选联想。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    /// 全拼。
    Pinyin,
    /// 双拼（方案由 `DADA_DP_SCHEME` 决定，默认 flypy小鹤）。
    DoublePinyin,
    /// 五笔 86（v382 起 Linux 端也有；码表 `wubi86.dict.yaml`，四码上限）。
    Wubi,
}

impl Mode {
    /// 名称（用于日志/运行态）。
    fn name(self) -> &'static str {
        match self {
            Mode::Pinyin => "全拼",
            Mode::DoublePinyin => "双拼",
            Mode::Wubi => "五笔",
        }
    }

    /// 方案环（Ctrl+`）：全拼 → 双拼 → 五笔 → 全拼，与 Windows `CycleSchema`
    /// 的 v382 顺序一致。
    fn next(self) -> Mode {
        match self {
            Mode::Pinyin => Mode::DoublePinyin,
            Mode::DoublePinyin => Mode::Wubi,
            Mode::Wubi => Mode::Pinyin,
        }
    }
}

/// 引擎状态机。
///
/// 🔴 **唯一写入者是下面各 `on_*` 方法（都由 `handle_key` 串行调用）**。
/// 本项目反复踩过的坑：状态量一旦有两个写入点，就会出现"时好时坏"的难查 bug
/// （`composing`、CapsLock 标志、翻页状态都出过这类问题）。
struct EngineState {
    /// 拼音缓冲区（全拼键码 / 双拼键码，按 `mode` 区分）。
    pinyin: String,
    /// 双拼展开后的可读文本（`nihc` → `ni'hao`），仅双拼模式使用。
    ///
    /// 单独存而不是每次算：`preedit()` 在每个按键都会调，而
    /// `double_pinyin_expand()` 要走一遍查表。
    double_pinyin_display: Option<String>,
    /// 英文缓冲区。
    other: String,
    /// 当前候选（解码核给出，**完整**列表，可能有几百条）。
    candidates: Vec<String>,
    /// 高亮项在**当前页内**的下标（`0..PAGE_SIZE`）。
    ///
    /// ⚠️ 不是全表下标 —— 我们只把当页发给 IBus，而
    /// `IBusLookupTable.cursor_pos` 的语义就是"在这张 table 里的下标"。
    /// 要取全表下标请用 [`Self::cursor_index`]。
    cursor: usize,
    /// 当前页首项在完整候选表里的下标。由 [`Self::turn_page`] **唯一**写入。
    page_start: usize,
    /// 中文方案（全拼/双拼/五笔）。
    mode: Mode,
    /// 中/英直通态：true = 英文，按键原样交给应用（无 preedit、无候选）。
    ascii: bool,
    /// 中文标点模式（默认开；Ctrl+. 切换）。关闭时标点原样交给应用。
    punct_mode: bool,
    /// 全角/半角（Shift+Space；与 Windows 一致，作用于英文直通态的字母/数字/空格）。
    full_shape: bool,
    /// 中文引号开合态（smart_punct 配对用；句末标点后复位）。
    cn_quote_open: bool,
    cn_quote_single_open: bool,
    /// 最近一次引擎上屏是否以 ASCII 数字结尾 + 时间戳（数字后 `.` / `:` 保持半角）。
    last_emit_ends_digit: bool,
    last_emit_ms: u64,
}

impl Default for EngineState {
    fn default() -> Self {
        Self {
            pinyin: String::new(),
            double_pinyin_display: None,
            other: String::new(),
            candidates: Vec::new(),
            cursor: 0,
            page_start: 0,
            mode: Mode::Pinyin,
            ascii: false,
            punct_mode: true,
            full_shape: false,
            cn_quote_open: false,
            cn_quote_single_open: false,
            last_emit_ends_digit: false,
            last_emit_ms: 0,
        }
    }
}

impl EngineState {
    /// 是否组词中（决定按键是"继续输入"还是"普通字符"）。
    fn composing(&self) -> bool {
        !self.pinyin.is_empty() || !self.other.is_empty() || !self.candidates.is_empty()
    }

    /// 组字区文本。**双拼下用展开后的全拼**（`ni'hao`），否则用户看到的是
    /// 原始键码 `nihc`，难以判断按了什么。
    ///
    /// 五笔显示大写字根码（`KHLG`）—— 与 Windows / 安卓候选窗一致。
    fn preedit(&self) -> String {
        if !self.pinyin.is_empty() {
            return if self.mode == Mode::DoublePinyin {
                self.double_pinyin_display.as_deref().unwrap_or(&self.pinyin).to_string()
            } else {
                self.pinyin.clone()
            };
        }
        if !self.other.is_empty() {
            return if self.mode == Mode::Wubi {
                self.other.to_uppercase()
            } else {
                self.other.clone()
            };
        }
        self.candidates.get(self.cursor).cloned().unwrap_or_default()
    }

    fn reset(&mut self) {
        self.pinyin.clear();
        self.double_pinyin_display = None;
        self.other.clear();
        self.candidates.clear();
        self.cursor = 0;
        self.page_start = 0;
    }

    /// 写入一组新候选，并把高亮/页码复位。
    ///
    /// **本方法是 `candidates` 的唯一写入者。** 原先 `on_char` 与 `on_backspace`
    /// 各写一遍且都漏了 `page_start`（重置后会停在旧页码上，候选少时变成空窗）——
    /// 这类"两处相同的逻辑只改一处"正是本项目反复踩的坑，收敛成一个入口。
    fn set_candidates(&mut self, cands: Vec<String>, display: Option<String>) {
        self.candidates = cands.into_iter().filter(|w| !w.is_empty()).collect();
        self.double_pinyin_display = display;
        self.cursor = 0;
        self.page_start = 0;
    }

    // ---- 候选分页 ----
    // 三个方法都以同一个 `candidates` 为唯一数据源，避免"存了第二份 slices"
    // 造成不同步（本项目反复踩过的双写入点问题）。

    /// 当前页的候选切片（直接喂给 `UpdateLookupTable`）。
    fn page_candidates(&self) -> &[String] {
        let start = self.page_start.min(self.candidates.len());
        let end = (start + PAGE_SIZE).min(self.candidates.len());
        &self.candidates[start..end]
    }

    /// 高亮项在**完整候选表**里的下标（选词 / 上屏用这个）。
    fn cursor_index(&self) -> usize {
        (self.page_start + self.cursor).min(self.candidates.len().saturating_sub(1))
    }

    /// 最后一页的起始下标（`candidates` 为空时是 0）。
    fn last_page_start(&self) -> usize {
        self.candidates.len().saturating_sub(1) / PAGE_SIZE * PAGE_SIZE
    }

    /// 翻页。**本方法是 `page_start` 的唯一写入者。**
    ///
    /// 返回是否真的移动了（没移动就不必刷新 UI）。到达首页/末页时停住不再绕回
    /// —— 之前用 `rem_euclid` 取模会在末页继续按 `=` 时**绕回首候选**，很反直觉。
    fn turn_page(&mut self, delta: isize) -> bool {
        if self.candidates.is_empty() {
            return false;
        }
        let cur = self.page_start as isize;
        let next = (cur + delta * PAGE_SIZE as isize).clamp(0, self.last_page_start() as isize);
        if next == cur {
            return false;
        }
        self.page_start = next as usize;
        // 换页后高亮回到页首 —— 页数都变了，保留旧下标没有意义。
        self.cursor = 0;
        true
    }

    /// 记一笔刚上屏的文本（smart_punct 判断“数字后的 . / : 保持半角”用）。
    fn note_emit(&mut self, text: &str) {
        if let Some(last) = text.chars().last() {
            self.last_emit_ends_digit = last.is_ascii_digit();
            self.last_emit_ms = ui_config::now_ms();
        }
    }

    fn tail_ends_with_digit(&self) -> bool {
        self.last_emit_ends_digit
            && ui_config::now_ms().saturating_sub(self.last_emit_ms) <= 15_000
    }

    /// 中文标点智能（对齐 Windows `tsf_proto.rs::smart_punct`）：
    /// 全角映射 + 引号/单引号配对 + 数字后的 `.`/`:` 保持半角。
    /// 返回 `None` 表示该键不归标点映射管（照旧交给应用）。
    fn smart_punct(&mut self, ch: char) -> Option<String> {
        let tail_digit = self.tail_ends_with_digit();
        let out: &str = match ch {
            ',' => "，",
            '?' => "？",
            '!' => "！",
            ';' => "；",
            '~' => "…",
            '(' => "（",
            ')' => "）",
            '[' => "【",
            ']' => "】",
            '.' => {
                if tail_digit {
                    "."
                } else {
                    "。"
                }
            }
            ':' => {
                if tail_digit {
                    ":"
                } else {
                    "："
                }
            }
            '"' => {
                self.cn_quote_open = !self.cn_quote_open;
                if self.cn_quote_open {
                    "“"
                } else {
                    "”"
                }
            }
            '\'' => {
                self.cn_quote_single_open = !self.cn_quote_single_open;
                if self.cn_quote_single_open {
                    "‘"
                } else {
                    "’"
                }
            }
            _ => return None,
        };
        // 句末标点关闭引号态：下一句的第一个引号应重新从左引号开始。
        if matches!(out, "。" | "！" | "？") {
            self.cn_quote_open = false;
            self.cn_quote_single_open = false;
        }
        Some(out.to_string())
    }
}

/// 共享解码会话（持有词库）。
///
/// 用 `Arc` 包一层供每个 engine 实例共享，理由见 [`DadaFactory`]。
type SharedSession = Arc<Mutex<DecoderSession>>;

/// 单个 InputContext 的组词状态。每 context 一份，互不干扰。
type SharedState = Arc<Mutex<EngineState>>;

/// `org.freedesktop.IBus.Engine` 接口实现。
///
/// 🔴 **每个 InputContext 一个实例**（2026-10-10 修复）：见 [`DadaFactory`]。
struct DadaEngine {
    /// 本实例的组词状态机（**每 InputContext 独立**）。
    state: SharedState,
    /// 共享解码会话（持有词库，全局一份）。
    session: SharedSession,
    /// 用于直接发信号（见 `emit`）。
    ///
    /// ⚠️ 这里**不用** `#[zbus(signal)]` + `SignalContext`：zbus 注入的
    /// `SignalContext<'a>` 借用了栈上的生命周期，无法存进结构体（编译报
    /// "lifetime may not live long enough"）；而我们需要在 `sync_ui` 这类
    /// **深层调用**里发信号，拿不到入口处的 ctxt。改为持有连接、自己用
    /// `Message::signal(..)` + `conn.send(..)` 发 —— 显式、没有生命周期陷阱。
    conn: Connection,
    /// 本实例的 object path。信号必须发往自己的 path：共用全局 path 时，
    /// 多窗口下 B 的候选会跑去更新 A 的输入上下文。
    path: OwnedObjectPath,
    /// 上一次应用到本实例的配置快照（见 `apply_conf_if_changed`）。
    conf: ui_config::EngineConf,
    /// 配置文件的 mtime，用来避免每次按键都重读 conf。
    conf_mtime: Option<SystemTime>,
    /// 个人词库写盘调度标志：有定时器在等时不再另起（见 `schedule_user_dict_save`）。
    save_pending: Arc<AtomicBool>,
    /// 上一次"键→词"选择，用来识别误选（同键 30 秒内改选别的词 ⇒ 撤掉前一条）。
    last_choice: Option<(String, String, u64)>,
}

impl DadaEngine {
    fn new(
        session: SharedSession,
        conn: Connection,
        state: SharedState,
        path: OwnedObjectPath,
        conf: ui_config::EngineConf,
    ) -> Self {
        let conf_mtime = ui_config::conf_mtime();
        Self {
            state,
            session,
            conn,
            path,
            conf,
            conf_mtime,
            save_pending: Arc::new(AtomicBool::new(false)),
            last_choice: None,
        }
    }

    /// 构造并发送一个引擎信号（fire-and-forget）。
    ///
    /// IBus 靠这些信号驱动界面：`CommitText` 上屏、`UpdatePreeditText` 组字区、
    /// `UpdateLookupTable` 候选表。
    async fn emit<B>(&self, member: &str, body: &B) -> zbus::Result<()>
    where
        B: serde::ser::Serialize + zbus::zvariant::DynamicType,
    {
        let msg = zbus::Message::signal(self.path.as_str(), ENGINE_IFACE, member)?
            .interface(ENGINE_IFACE)?
            .member(member)?
            .build(body)?;
        self.conn.send(&msg).await
    }

    /// 状态机短锁：取一个值立刻放，绝不跨解码调用持锁（解码可能耗时）。
    fn with_state<R>(&self, f: impl FnOnce(&mut EngineState) -> R) -> R {
        let mut st = self.state.lock().expect("状态机锁中毒");
        f(&mut st)
    }

    fn with_decode<R>(&self, f: impl FnOnce(&mut DecoderSession) -> R) -> R {
        let mut s = self.session.lock().expect("解码会话锁中毒");
        f(&mut s)
    }

    /// 配置热应用：conf 的 mtime 变了才重读并生效。
    ///
    /// 🔴 **方案每次都对齐 conf**，不按"快照变没变"去重：设置窗点「全拼」时，
    /// conf 里写的值可能和引擎快照本来就一样（默认就是全拼），只有**运行态**是
    /// 双拼（Ctrl+` 切的）—— 按快照去重会让这一点击了没反应。
    /// 英文直通态（`ascii`）同样在设置窗 / Ctrl+Space 之间以 conf 为持久化真源：
    /// Ctrl+Space 切换时引擎会把 `ascii=` 写回 conf，见 `toggle_ascii`。
    ///
    /// 方案/模糊音是**贵**的（`set_scheme` / `set_fuzzy_config` 会重建音节索引、
    /// 重叠加个人词库），只在值真的变了时做。
    async fn apply_conf_if_changed(&mut self) {
        let now = ui_config::conf_mtime();
        if now == self.conf_mtime {
            return;
        }
        self.conf_mtime = now;

        let conf = ui_config::engine_conf();
        let old = std::mem::replace(&mut self.conf, conf.clone());

        if conf.dp_scheme != old.dp_scheme {
            let scheme = parse_scheme(&conf.dp_scheme);
            self.with_decode(|s| s.set_scheme(scheme));
            log::info!("[dada-ibus] 配置热应用：双拼方案 -> {}", conf.dp_scheme);
        }
        if conf.fuzzy != old.fuzzy {
            let (fuzzy, _on) = parse_fuzzy(&conf.fuzzy);
            self.with_decode(|s| s.set_fuzzy_config(fuzzy));
            log::info!("[dada-ibus] 配置热应用：模糊音 -> {:?}", conf.fuzzy);
        }

        let want_mode = parse_mode(&conf.mode);
        let want_ascii = conf.ascii;

        // 切英文时若正在组词：先提交高亮候选（与 Ctrl+Space 一致）。
        let (cur_ascii, composing) = self.with_state(|st| (st.ascii, st.composing()));
        if !cur_ascii && want_ascii && composing {
            let _ = self.commit_highlighted().await;
        }

        let (mode_changed, ascii_changed) = self.with_state(|st| {
            let mc = st.mode != want_mode;
            let ac = st.ascii != want_ascii;
            if mc {
                st.mode = want_mode;
            }
            if ac {
                st.ascii = want_ascii;
            }
            if mc || ac {
                // 切模式/切语言必须清空组字区：`abc` 在全拼和双拼下是两种键码，
                // 英文直通态也不应留着中文半截缓冲。
                st.reset();
            }
            (mc, ac)
        });
        if mode_changed || ascii_changed {
            self.with_decode(|s| s.reset());
            log::info!(
                "[dada-ibus] 配置热应用：模式 -> {}，{}",
                want_mode.name(),
                if want_ascii { "英文(直通)" } else { "中文" }
            );
        }
        publish_state(want_mode, want_ascii, &self.conf);
    }

    /// 把当前状态同步到 IBus：组字区 + 候选表。
    async fn sync_ui(&mut self) -> zbus::Result<()> {
        let (composing, preedit, page, cursor) = self.with_state(|st| {
            (
                st.composing(),
                st.preedit(),
                st.page_candidates().to_vec(),
                st.cursor,
            )
        });

        if composing {
            // cursor_pos 是UTF-8 **字符**数（不是字节数）—— 组字区可能含中文。
            let cursor_pos = preedit.chars().count() as u32;
            // 🔴 **IBus 1.5.34 的 `UpdatePreeditText` 是 4 个参数**：`(v, u, b, u)`。
            // 源码 `bus/engineproxy.c` 里写死 `g_variant_get (parameters, "(vubu)", ...)`，
            // 老文档的 3 参写法会在这里触发
            //   the GVariant format string '(vubu)' ... but the given value has a type of '(vub)'
            // 并连带把 daemon abort 掉（表现："daemon 直接死、客户端 Connection closed"）。
            // 第 4 个参数 `mode` 传 0（默认 preedit 模式）即可。
            self.emit(
                "UpdatePreeditText",
                &(ibus_text(&preedit), cursor_pos, true, 0u32),
            )
            .await?;
        } else {
            // 无组词 → 明确隐藏，否则上一次的 preedit 会残留。
            self.emit("HidePreeditText", &()).await?;
        }

        if composing && !page.is_empty() {
            // ✅ 只发**当前页**（≤ PAGE_SIZE 条）。整表有几百条，全发会让
            // GTK panel 画出一个超长候选框、还会拖慢每次按键。
            self.emit("UpdateLookupTable", &(lookup_table(&page, cursor), true))
                .await?;
        } else {
            self.emit("HideLookupTable", &()).await?;
        }
        Ok(())
    }

    /// 上屏一段文本并清空组词。
    async fn commit_and_reset(&mut self, text: &str) -> zbus::Result<()> {
        self.emit("CommitText", &(ibus_text(text),))
            .await?;
        self.with_decode(|s| s.reset());
        self.with_state(|st| {
            st.reset();
            st.note_emit(text);
        });
        self.sync_ui().await
    }

    /// 取"要上屏的词"：优先高亮候选，否则整串组字区文本。
    /// 返回 `None` 表示无内容可上屏。
    fn take_commit_text(&mut self) -> Option<String> {
        self.with_state(|st| {
            if !st.candidates.is_empty() {
                if let Some(w) = st.candidates.get(st.cursor_index()) {
                    if !w.is_empty() {
                        return Some(w.clone());
                    }
                }
            }
            let t = st.preedit();
            if t.is_empty() {
                None
            } else {
                Some(t)
            }
        })
    }

    /// 自学习：把上屏的候选词记进个人词库。
    ///
    /// 🔴 key 必须是**展开后的全拼**：三端共用同一份 user_dict 文件格式，
    /// 双拼若记成键码 `nihc`，这份词库到安卓/Windows 上就查不到（反之亦然）。
    /// 英文直通态没有拼音 key，不记（英文直输不计入自学习）。
    fn record_choice(&mut self, word: &str) {
        let (mode, key, spaced) = self.with_state(|st| match st.mode {
            Mode::Pinyin => {
                let k: String = st.pinyin.chars().filter(|c| *c != '\'').collect();
                (Mode::Pinyin, k, String::new())
            }
            Mode::DoublePinyin => {
                let disp = st.double_pinyin_display.clone().unwrap_or_default();
                (Mode::DoublePinyin, disp.replace('\'', ""), disp.replace('\'', " "))
            }
            // 【v382】五笔不进自学习：字根码不是拼音 key，记进 user_dict 会串到
            // 全拼/九键那边（PC 端同口径）。
            Mode::Wubi => (Mode::Wubi, String::new(), String::new()),
        });
        if mode == Mode::Wubi || word.is_empty() || key.is_empty() {
            return;
        }
        let now = ui_config::now_ms();
        // 误选降权：同一串 30 秒内改选了别的词，说明前一次是选错了，撤掉它，
        // 免得垃圾词越学越牢（Windows 端 v-s1 的同一判据）。
        let revoke = match &self.last_choice {
            Some((k, w, ms)) if *k == key && *w != word && now.saturating_sub(*ms) < 30_000 => {
                Some((k.clone(), w.clone()))
            }
            _ => None,
        };
        self.last_choice = Some((key.clone(), word.to_string(), now));
        self.with_decode(|s| {
            s.record_user_choice(0, &key, word, &spaced);
            if let Some((k, w)) = revoke {
                s.user_dict.remove(0, &k, &w);
            }
        });
        log::debug!("[dada-ibus] 自学习：{key} -> {word}");
        schedule_user_dict_save(&self.session, &self.save_pending);
    }

    /// 上屏"高亮候选，没有候选则上屏组字区原文"。只有前者算用户选词，记自学习。
    async fn commit_highlighted(&mut self) -> bool {
        let from_candidates = self.with_state(|st| !st.candidates.is_empty());
        match self.take_commit_text() {
            Some(t) => {
                if from_candidates {
                    self.record_choice(&t);
                }
                let _ = self.commit_and_reset(&t).await;
                true
            }
            None => false,
        }
    }

    // ---- 按键处理 ----

    /// 处理一个按键，返回是否"已消费"。**唯一的状态机驱动入口。**
    ///
    /// 快捷键与输入表现对齐 Windows（`dada-tsf/src/tsf.rs::handle_key`）：
    /// - `Ctrl+Space`：只切换中/英（`ascii`），不再循环全拼/双拼/五笔/英文；
    /// - `Ctrl+``：切换输入方案（全拼 → 双拼 → 五笔 → 全拼），英文态也生效；
    /// - `Ctrl+.`：中/英标点切换（仅中文态）；
    /// - `Shift+Space`：全角/半角（中/英态都生效）；
    /// - `Shift+字母`：临时英文，直接输出小写字母（不再切模式）；
    /// - CapsLock：字母直通大写英文并清掉组词；
    /// - 英文态：其余按键原样交给应用，无 preedit、无候选联想。
    async fn handle_key(&mut self, keyval: u32, state: u32) -> bool {
        // 设置窗改完 conf 不重启引擎就生效：一次 `stat`，变了才读。
        self.apply_conf_if_changed().await;

        let shift = state & modmask::SHIFT != 0;
        let lock = state & modmask::LOCK != 0;
        let ctrl = state & modmask::CONTROL != 0;
        let alt = state & modmask::MOD1 != 0;

        // Ctrl+Space：只切中/英（对齐 Windows）。
        // 必须在英文直通分支之前处理，否则英文态永远切不回中文。
        if ctrl && !alt && !shift && keyval == keysym::SPACE {
            self.toggle_ascii().await;
            return true;
        }

        // Ctrl+`：切换中文方案（全拼 → 双拼 → 五笔 → 全拼）。
        // 与 Windows 一样在英文态也生效，否则英文态按了没反应。
        if ctrl && !alt && keyval == keysym::GRAVE {
            self.cycle_schema();
            return true;
        }

        // Ctrl+.：中/英标点切换（英文直通态放行给应用，与 Windows 同语义）。
        if ctrl && !alt && keyval == keysym::PERIOD {
            if self.with_state(|st| st.ascii) {
                return false;
            }
            self.toggle_punct();
            return true;
        }

        // Ctrl/Alt 组合一律放行（Ctrl+C/V 等归应用）。
        if ctrl || alt {
            return false;
        }

        // Shift+Space：全角/半角切换（系统级热键，中/英态都生效——否则英文全角下
        // 没法用同一个键切回半角）。
        if shift && keyval == keysym::SPACE {
            self.toggle_full_shape();
            return true;
        }

        // 英文直通：所有按键原样交给应用（不组字、不出候选、不做联想）。
        // 唯一例外是全角模式：字母/数字/空格由这里转成全角上屏（同 Windows）。
        if self.with_state(|st| st.ascii) {
            if self.with_state(|st| st.full_shape) {
                let kv = if lock && (0x61..=0x7a).contains(&keyval) {
                    keyval - 0x20
                } else {
                    keyval
                };
                let ch = if keyval == keysym::KP_SPACE {
                    Some(' ')
                } else {
                    char::from_u32(kv)
                };
                if let Some(wide) = ch.and_then(fullwidth_ascii) {
                    let _ = self.commit_and_reset(&wide.to_string()).await;
                    return true;
                }
            }
            return false;
        }

        // CapsLock 锁定：字母直通应用输出大写英文，并清掉正在组的词（同 Windows）。
        if lock && keysym::is_ascii_letter(keyval) {
            if self.is_composing() {
                self.with_decode(|s| s.reset());
                self.with_state(|st| st.reset());
                let _ = self.sync_ui().await;
            }
            return false;
        }

        // 按住 Shift + 字母 = 临时英文：提交当前组词后直接输出小写字母。
        // （旧版在空闲中文态用 Shift+字母循环切模式，已改为与 Windows 一致，
        // 方案切换走 Ctrl+`。）
        if shift && keysym::is_ascii_letter(keyval) {
            if self.is_composing() {
                let _ = self.commit_highlighted().await;
            }
            let lower = if (0x41..=0x5a).contains(&keyval) {
                keyval + 0x20
            } else {
                keyval
            };
            if let Some(c) = char::from_u32(lower) {
                let _ = self.commit_and_reset(&c.to_string()).await;
            }
            return true;
        }

        match keyval {
            keysym::ESCAPE => {
                let composing = self.with_state(|st| {
                    let c = st.composing();
                    st.reset();
                    c
                });
                if composing {
                    self.with_decode(|s| s.reset());
                    let _ = self.sync_ui().await;
                    return true;
                }
                return false; // 无组词时 ESC 归应用
            }
            keysym::BACKSPACE => return self.on_backspace().await,
            keysym::RETURN => return self.on_return().await,
            keysym::SPACE | keysym::KP_SPACE => return self.on_space().await,
            keysym::MINUS => {
                if self.is_composing() {
                    let _ = self.on_page(-1).await;
                    return true;
                }
            }
            keysym::EQUALS => {
                if self.is_composing() {
                    let _ = self.on_page(1).await;
                    return true;
                }
            }
            keysym::PAGE_UP => {
                if self.is_composing() {
                    let _ = self.on_page(-1).await;
                    return true;
                }
            }
            keysym::PAGE_DOWN => {
                if self.is_composing() {
                    let _ = self.on_page(1).await;
                    return true;
                }
            }
            _ => {}
        }

        // 数字键 1-9：组词中选词，否则直通给应用。
        if keysym::is_digit(keyval) && !shift {
            return self.on_pick((keyval - 0x30) as usize).await;
        }

        // 可见 ASCII 字符。
        if (0x20..0x7f).contains(&keyval) {
            if let Some(c) = char::from_u32(keyval) {
                return self.on_char(c).await;
            }
        }
        false
    }

    fn is_composing(&self) -> bool {
        self.with_state(|st| st.composing())
    }

    /// Ctrl+Space：中/英直通态互切，并把 `ascii=` 持久化到 conf（设置窗/托盘同步）。
    ///
    /// 中文组词中切英文：先提交当前高亮候选（与 Windows 一致），再进直通态。
    /// 英文→中文：清掉任何残留状态，候选/组字区一律收起。
    async fn toggle_ascii(&mut self) {
        let new_ascii = !self.with_state(|st| st.ascii);
        if new_ascii && self.is_composing() {
            let _ = self.commit_highlighted().await;
        }
        self.with_decode(|s| s.reset());
        let mode = self.with_state(|st| {
            st.ascii = new_ascii;
            st.reset();
            st.mode
        });
        // 写回 conf，让面板设置窗与托盘状态一致；写失败不影响本次切换。
        let val = if new_ascii { "1" } else { "0" };
        if let Err(e) = ui_config::set_value("ascii", val) {
            log::warn!("[dada-ibus] 写 conf ascii={val} 失败：{e}");
        }
        self.conf.ascii = new_ascii;
        self.conf_mtime = ui_config::conf_mtime();
        publish_state(mode, new_ascii, &self.conf);
        let _ = self.sync_ui().await;
        log::info!(
            "[dada-ibus] Ctrl+Space 中英切换 -> {}",
            if new_ascii { "英文(直通)" } else { mode.name() }
        );
    }

    /// Ctrl+`：在中文方案环里切下一档并清空组字区（不改变中/英直通态）。
    fn cycle_schema(&mut self) -> Mode {
        let (next, ascii) = self.with_state(|st| {
            st.mode = st.mode.next();
            // 切方案必须清空组字区：`abc` 在全拼和双拼下是两种键码。
            st.reset();
            (st.mode, st.ascii)
        });
        self.with_decode(|s| s.reset());
        // 持久化到 conf：否则设置窗之后改任何一项（字号/主题）触发
        // apply_conf_if_changed 时，会用旧 conf.mode 把运行态方案盖回去。
        // 同时补写 ascii：兼容旧 conf `mode=english` 没有 ascii 键的情况——
        // 只写 mode 会让 legacy 判定失效，把英文直通态误降回中文。
        let val = mode_conf_str(next);
        if let Err(e) = ui_config::set_value("mode", val) {
            log::warn!("[dada-ibus] 写 conf mode={val} 失败：{e}");
        }
        let ascii_val = if ascii { "1" } else { "0" };
        if let Err(e) = ui_config::set_value("ascii", ascii_val) {
            log::warn!("[dada-ibus] 写 conf ascii={ascii_val} 失败：{e}");
        }
        self.conf.mode = val.to_string();
        self.conf.ascii = ascii;
        self.conf_mtime = ui_config::conf_mtime();
        log::info!("[dada-ibus] 切换方案 -> {}", next.name());
        publish_state(next, ascii, &self.conf);
        next
    }

    /// Ctrl+.：切换中/英标点模式（默认中文标点）。
    fn toggle_punct(&mut self) {
        let on = self.with_state(|st| {
            st.punct_mode = !st.punct_mode;
            st.punct_mode
        });
        log::info!(
            "[dada-ibus] 中英标点切换 -> {}",
            if on { "中文标点" } else { "英文标点" }
        );
    }

    /// Shift+Space：切换全角/半角（英文直通态下由 `handle_key` 消费）。
    fn toggle_full_shape(&mut self) {
        let on = self.with_state(|st| {
            st.full_shape = !st.full_shape;
            st.full_shape
        });
        log::info!(
            "[dada-ibus] 全角/半角切换 -> {}",
            if on { "全角" } else { "半角" }
        );
    }

    /// 可见字符输入（中文方案）。
    ///
    /// 🔴 只有**当前方案认得的编码字符**才能进缓冲区：
    /// - 全拼/双拼：`a-z`（双拼额外允许 `;` 作 ing 键）；
    /// - 五笔：只有 `a-y` 字根码进缓冲区（z 吞掉）。
    ///
    /// 其余标点/符号走 [`Self::on_symbol`]：中文标点模式下按 Windows 的
    /// `smart_punct` 映射（组词中一次性上屏「高亮候选 + 标点」，空闲直接上屏标点）；
    /// 英文标点模式下原样交给应用。
    async fn on_char(&mut self, c: char) -> bool {
        let mode = self.with_state(|st| st.mode);

        if c.is_ascii_alphabetic() {
            // 【v382】五笔：字根码只收 a–y，最多 4 码；z 是万能键（码表已排除），不接。
            // 打满 4 码后再按字母一并吞掉（不产生字符、也不追加）。
            if mode == Mode::Wubi {
                let ch = c.to_ascii_lowercase();
                if !('a'..='y').contains(&ch) {
                    return true;
                }
                let len = self.with_state(|st| st.other.chars().count());
                if len >= 4 {
                    return true;
                }
                return self.on_wubi_char(ch).await;
            }
            let ch = c.to_ascii_lowercase();
            let buf = self.with_state(|st| {
                st.pinyin.push(ch);
                st.pinyin.clone()
            });
            let (cands, display) = self.decode_buffer(mode, &buf);
            self.with_state(|st| st.set_candidates(
                cands,
                if mode == Mode::DoublePinyin { Some(display) } else { None },
            ));
            let _ = self.sync_ui().await;
            return true;
        }

        // 双拼的 ing 键 `;` 属于编码字符，不进标点映射。
        if c == ';' && mode == Mode::DoublePinyin {
            let buf = self.with_state(|st| {
                st.pinyin.push(';');
                st.pinyin.clone()
            });
            let (cands, display) = self.decode_buffer(mode, &buf);
            self.with_state(|st| st.set_candidates(cands, Some(display)));
            let _ = self.sync_ui().await;
            return true;
        }

        self.on_symbol(c).await
    }

    /// 非字母符号（标点/运算符）。
    ///
    /// - 组词中：一次性提交「高亮候选/当前组字 + 映射后的标点」，吞掉按键。
    ///   不然符号由应用插入，会和异步的组词提交抢光标（Windows 同款语义）。
    /// - 空闲：中文标点模式且映射命中 → CommitText 全角标点并消费；
    ///   否则放行给应用（英文标点 / 未映射的 `@ # $ - = +` 等）。
    async fn on_symbol(&mut self, c: char) -> bool {
        let (composing, punct_mode) = self.with_state(|st| (st.composing(), st.punct_mode));
        if composing {
            let from_candidates = self.with_state(|st| !st.candidates.is_empty());
            let word = self.take_commit_text().unwrap_or_default();
            let mapped = if punct_mode {
                self.with_state(|st| st.smart_punct(c))
                    .unwrap_or_else(|| c.to_string())
            } else {
                c.to_string()
            };
            let combined = format!("{word}{mapped}");
            if from_candidates && !word.is_empty() {
                self.record_choice(&word);
            }
            let _ = self.commit_and_reset(&combined).await;
            return true;
        }
        if punct_mode {
            if let Some(mapped) = self.with_state(|st| st.smart_punct(c)) {
                let _ = self.commit_and_reset(&mapped).await;
                return true;
            }
        }
        false
    }

    /// 五笔单个字根码：追加 → 查表 → 四码唯一自动上屏。
    async fn on_wubi_char(&mut self, ch: char) -> bool {
        let buf = self.with_state(|st| {
            st.other.push(ch);
            st.other.clone()
        });
        let (cands, _) = self.decode_buffer(Mode::Wubi, &buf);
        // 86 版惯例：四码全码且该码位只有一条候选 → 直接上屏（与 PC/安卓同规则，
        // 码表实测 76.6% 的四码码位无重码）。有重码照旧列候选等用户选。
        if buf.chars().count() == 4 && cands.len() == 1 {
            let w = cands[0].clone();
            log::info!("[dada-ibus] 五笔自动上屏：{}", w);
            let _ = self.commit_and_reset(&w).await;
            return true;
        }
        self.with_state(|st| st.set_candidates(cands, None));
        let _ = self.sync_ui().await;
        true
    }

    /// 解码一个缓冲区，返回 `(候选, 组字区展示文本)`。
    ///
    /// on_char 与退格共用（🔴 避免两处各写一遍 —— 双拼就是漏改过的那个）。
    /// 全拼的展示就是原始缓冲；双拼要展开成 `ni'hao` 这种可读形式。
    fn decode_buffer(&self, mode: Mode, buf: &str) -> (Vec<String>, String) {
        self.with_decode(|s| match mode {
            Mode::Pinyin => {
                s.input_pinyin(buf);
                (s.pinyin_candidates(), buf.to_string())
            }
            Mode::DoublePinyin => {
                s.input_double_pinyin(buf);
                (s.pinyin_candidates(), s.double_pinyin_expand(buf))
            }
            Mode::Wubi => {
                // 五笔是纯查表：不存在"打不准"的中间态，码串到 4 码即终态。
                let words = s.input_wubi(buf);
                (words, buf.to_uppercase())
            }
        })
    }

    /// 退格：先删组字区输入，空了才交给应用。
    async fn on_backspace(&mut self) -> bool {
        enum Next {
            Decode(Mode, String),
            Reset,
            Passthrough,
        }
        let next = self.with_state(|st| {
            // 🔴 用 `st.mode` 而不是硬编码 `Mode::Pinyin`：拼音缓冲区在全拼和
            // 双拼下共用，退格后必须按**当前模式**重新解码。写成Pinyin 会让
            // 双拼退格后用全拼解码，候选直接错掉。
            if !st.pinyin.is_empty() {
                st.pinyin.pop();
                let b = st.pinyin.clone();
                if b.is_empty() {
                    st.candidates.clear();
                    st.double_pinyin_display = None;
                    st.cursor = 0;
                    Next::Reset
                } else {
                    Next::Decode(st.mode, b)
                }
            } else if !st.other.is_empty() {
                st.other.pop();
                let b = st.other.clone();
                if b.is_empty() {
                    st.candidates.clear();
                    st.cursor = 0;
                    Next::Reset
                } else {
                    Next::Decode(st.mode, b)
                }
            } else if !st.candidates.is_empty() {
                st.reset();
                Next::Reset
            } else {
                Next::Passthrough
            }
        });

        match next {
            Next::Passthrough => false,
            Next::Reset => {
                self.with_decode(|s| s.reset());
                let _ = self.sync_ui().await;
                true
            }
            Next::Decode(mode, buf) => {
                let (cands, display) = self.decode_buffer(mode, &buf);
                self.with_state(|st| st.set_candidates(
                    cands,
                    if mode == Mode::DoublePinyin { Some(display) } else { None },
                ));
                let _ = self.sync_ui().await;
                true
            }
        }
    }

    /// 回车：上屏高亮候选（无候选则上屏组字区原文）。
    async fn on_return(&mut self) -> bool {
        self.commit_highlighted().await
    }

    /// 空格：组词中选首个候选并上屏；无组词则打空格（交给应用）。
    async fn on_space(&mut self) -> bool {
        if !self.is_composing() {
            return false;
        }
        self.commit_highlighted().await
    }

    /// 数字键选词（1-9）：选的是**当前页**的第 n 个。
    async fn on_pick(&mut self, n: usize) -> bool {
        let picked = self.with_state(|st| {
            st.page_candidates()
                .get(n.saturating_sub(1))
                .cloned()
                .filter(|w| !w.is_empty())
        });
        match picked {
            Some(w) => {
                self.record_choice(&w);
                let _ = self.commit_and_reset(&w).await;
                true
            }
            None => false,
        }
    }

    /// `-` / `=` 翻页。
    async fn on_page(&mut self, delta: isize) -> bool {
        let changed = self.with_state(|st| st.turn_page(delta));
        if changed {
            let _ = self.sync_ui().await;
        }
        changed
    }
}

/// IBus 引擎接口。
#[zbus::interface(name = "org.freedesktop.IBus.Engine")]
impl DadaEngine {
    /// 处理按键。返回 true = 已消费（应用不应再处理该键）。
    ///
    /// ⚠️ zbus 4 **不允许在参数上写 `#[zbus(name=...)]`**（编译报
    /// "attribute `name` is not allowed on argument"）。它按参数名自动生成
    /// D-Bus 名：`keyval` → `Keyval`… 而 IBus 侧用的是全小写 `keyval`。
    /// 对此zbus 的匹配是**大小写不敏感**的（属性名匹配忽略大小写），所以
    /// 直接用参数名即可，无需显式指定。
    #[zbus(name = "ProcessKeyEvent")]
    async fn process_key_event(&mut self, keyval: u32, _keycode: u32, state: u32) -> bool {
        // 🔴 **必须是第一件事：挡掉"抬起"事件**。详见 `modmask::RELEASE` 的注释。
        // 不挡的话每个字母会被输入两次（`nihao` → `nniiahaoo`），而这串不是合法
        // 拼音 → 解码核返回空 → 组字区被清空，最终表现就是"打不出中文"。
        if debug_keys() {
            log::info!("[dada-ibus] PKE path={} keyval={} state={:#010x} release={}", self.path.as_str(), keyval, state, state & modmask::RELEASE != 0);
        }
        if state & modmask::RELEASE != 0 {
            return false;
        }
        self.handle_key(keyval, state & modmask::MODIFIER_MASK).await
    }

    #[zbus(name = "Reset")]
    async fn reset(&mut self) {
        self.with_decode(|s| s.reset());
        self.with_state(|st| st.reset());
        let _ = self.sync_ui().await;
    }

    #[zbus(name = "FocusIn")]
    async fn focus_in(&mut self) { if debug_keys() { log::info!("[dada-ibus] FocusIn path={}", self.path.as_str()); } }

    #[zbus(name = "FocusOut")]
    async fn focus_out(&mut self) {
        if debug_keys() { log::info!("[dada-ibus] FocusOut path={}", self.path.as_str()); }
        // 换窗口后引号配对从新句开始（同 Windows 焦点切换复位）。
        self.with_state(|st| {
            st.cn_quote_open = false;
            st.cn_quote_single_open = false;
        });
        self.reset().await;
    }

    #[zbus(name = "Enable")]
    fn enable(&mut self) {}

    #[zbus(name = "Disable")]
    fn disable(&mut self) {}

    #[zbus(name = "SetCursorLocation")]
    fn set_cursor_location(&mut self, _x: i32, _y: i32, _w: i32, _h: i32) {}

    #[zbus(name = "SetCapabilities")]
    fn set_capabilities(&mut self, _caps: u32) {}

    /// IBus 1.5.34 会做客户端属性激活，引擎通常无需处理（空实现）。
    #[zbus(name = "PropertyActivate")]
    fn property_activate(&mut self, _name: &str, _state: u32) {}
}

// 注：IBus 的 `CommitText` / `UpdatePreeditText` / `UpdateLookupTable` 等信号
// **不在这里声明** —— 我们用 `DadaEngine::emit()` 手工构造消息发出。
//原因见 `DadaEngine` 上方那段注释（`SignalContext` 生命周期无法存进结构体）。
//
// 如果改回 `#[zbus(signal)]`，zbus 4 有两条硬性要求：
//   1. 方法必须是 `async` —— 否则报 "signals must be async"；
//   2. 第一个参数必须是 `&SignalContext<'_>`，且**不能有 `&self`**
//      —— 于是它们是关联函数，调用写 `Self::commit_text(&ctxt, ..)`。
// 但即便如此，signal 也只能在**接口方法入口**处发出，无法在 `sync_ui`
// 这类深层调用里用（拿不到 ctxt）。所以手工 `emit` 更合适。

/// IBus Factory 接口实现。
///
/// 🔴 **2026-10-10 补齐**：之前的引擎只导出了 `org.freedesktop.IBus.Engine` 对象、
/// 调了 `RegisterComponent`，却**没有导出 Factory**。daemon 在 `RegisterComponent`
/// 里记下我们的唯一名，用户切到 dada 时调用本 factory 的 `CreateEngine("dada")`
/// 来取引擎实例 —— 没有 factory，daemon 根本不知道往哪发按键。这是与 libpinyin
/// 行为的关键差异（libpinyin 的 C 库默认就导出 Factory）。
struct DadaFactory {
    /// 本引擎在 bus 上的唯一名（daemon 用它路由 `CreateEngine` 的结果）。
    bus_name: String,
    /// 共享解码会话。
    ///
    /// ⚠️ **为什么共享而不是每 context 一份**：`DecoderSession::new` 要吃一个
    /// **owned `Dict`**（核心 + 生僻库 50 万+ 条目，且 `Dict` 没有 `Clone`），
    /// 每 context 复制一份等于每份几百 MB。`DadaFactory` 不需要给每个 context
    /// 都重新加载词库。
    ///
    /// 共享是安全的：PC 侧四套解码走的都是 `input_xxx(完整缓冲区)`
    /// **全量重解**，会话里不保存跨 context 的增量状态（T9 的 `t9_prev_char`
    /// 等字段 PC 侧用不到）；真正需要隔离的是组词缓冲区，
    /// 那部分在 `DadaEngine::state` 里，本来就是每 context 独立的。
    session: SharedSession,
    conn: Connection,
    /// 已分配实例数：用来生成互不相同的 object path。
    next_id: AtomicUsize,
}

#[zbus::interface(name = "org.freedesktop.IBus.Factory")]
impl DadaFactory {
    /// 为一个 InputContext 创建引擎实例，返回引擎对象的 object path。
    ///
    /// 🔴 **每 context 一份实例**（2026-10-10 修复）：之前所有 context 都返回
    /// 同一个 `/org/freedesktop/IBus/Engine/dada`，于是共用一份 `EngineState`。
    /// 后果是"多窗口组词互相串" —— 在窗口 A 打到一半没上屏就切到窗口 B，
    /// B 继续往同一个拼音缓冲区里拼字，A 的组字区被污染。
    ///
    /// 现在按 `/dada`、`/dada/1`、`/dada/2` … 递增分配，各自持有独立状态。
    async fn create_engine(&self, engine_name: String) -> OwnedObjectPath {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        // id 0 保持为裸 `ENGINE_PATH`：某些工具/旧版 daemon 会直接按这个名字找。
        let path_str = if id == 0 {
            ENGINE_PATH.to_string()
        } else {
            format!("{ENGINE_PATH}/{id}")
        };
        let path = OwnedObjectPath::try_from(path_str.clone())
            .expect("[dada-ibus] ENGINE_PATH 必须是合法 object path");

        let mut st = EngineState::default();
        // 新 context 的初始模式**现读 conf**（不是启动时快照）：设置窗改过模式后，
        // 新开的应用窗口就该用新模式，而已在跑的 context 走热应用。
        let conf = ui_config::engine_conf();
        st.mode = parse_mode(&conf.mode);
        st.ascii = conf.ascii;
        let engine = DadaEngine::new(
            Arc::clone(&self.session),
            self.conn.clone(),
            Arc::new(Mutex::new(st)),
            path.clone(),
            conf,
        );
        if let Err(e) = self.conn.object_server().at(path_str.clone(), engine).await {
            log::error!("[dada-ibus] 导出引擎对象 {path_str} 失败：{e}");
        }
        log::info!(
            "[dada-ibus] CreateEngine({engine_name})：bus={} → {path_str}",
            self.bus_name
        );
        path
    }
}

/// 极简日志器    /// IBus 1.5.34 的 `bus/factoryproxy.c` 里是这么解包返回值的：
    /// ```c
    /// g_variant_get (retval, "(o)", &object_path);
    /// ```
    /// 也就是说 daemon **只期望一个 object path**。我们原先返回
    /// `(bus_name, path, engine_name)` 包成的 variant（实际类型 `v`），
    /// daemon 侧直接过不了 GLib 的 `valid_format_string` 断言：
    /// ```
    /// GLib-CRITICAL: format string '(o)' has a type of '(o)'
    ///                but the given value has a type of '(v)'
    /// GLib-GIO-CRITICAL: GTask finalized without ever returning
    /// ```
    /// GTask 永不返回 ⇒ `SetGlobalEngine` 卡死 ⇒ 客户端 `NoReply`，
    /// 表现为"注册成功了但切过去没反应、打不出字"。

/// 极简日志器（避免为一个 `log` 后端再引依赖）。
///
/// 🔴 **同时写 stderr 和日志文件**，因为 2026-10-13 起引擎由 IBus 按组件 xml 的
/// `<exec>` 拉起，而 **IBus 会收掉子进程的 stderr** —— 实测：切到 dada 之后
/// `journalctl --user -u ibus.service` 里我们一行都没有。只靠 stderr 的话，
/// verify.py 的模式环（S8）、按键到达证据（S9）、默认模式（S5b）全部读空，
/// 好的链路会被报成坏的。文件路径固定 ⇒ 取证不再依赖"谁拉起了我们"。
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

/// 引擎日志文件：`$DADA_LOG`，否则 `$XDG_CACHE_HOME/dada-ibus.log`，
/// 再否则 `~/.cache/dada-ibus.log`。
fn log_file() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("DADA_LOG") {
        return std::path::PathBuf::from(p);
    }
    let base = std::env::var("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
                .join(".cache")
        });
    base.join("dada-ibus.log")
}

/// 追加一行；失败就算了 —— 日志不能把输入法带崩。
fn log_to_file(line: &str) {
    use std::io::Write;
    static FILE: std::sync::OnceLock<std::sync::Mutex<Option<std::fs::File>>> =
        std::sync::OnceLock::new();
    let slot = FILE.get_or_init(|| {
        let opened = log_file()
            .parent()
            .and_then(|dir| {
                std::fs::create_dir_all(dir).ok()?;
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(log_file())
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

/// 词库目录：优先 `$DADA_DICT_DIR`，其次标准安装路径。
/// 是否把**每个按键**都打进日志（`DADA_DEBUG_KEYS=1` 开启）。
///
/// 默认关闭：日常输入每个键会有 2 条（按下 + 抬起），一天下来能把 journal 刷爆。
/// 但排查"按键到底进没进来 / 进的是哪个引擎实例 / 是不是抬起事件"时，它是**唯一**
/// 能拿到的证据（2026-10-10 定位"每字符输入两次"就是靠它），所以留个开关。
/// 需要时：写进启动包装 `$PREFIX/bin/dada-ibus-launch.sh`（install_dev.sh 生成的那个），
/// 或临时手跑 `DADA_DEBUG_KEYS=1 ~/.dadashurufa-install/bin/dada-ibus`。
fn debug_keys() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("DADA_DEBUG_KEYS")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
    })
}

/// 个人词库落盘：3 秒合并一次，并且**放后台线程写**。
///
/// 两个坑都实测过：
/// - 在按键路径上全量写盘（几百 KB）会让选词之后的按键没反应 —— 安卓端为此改成
///   `postDelayed(3s)`（见 `DecoderEngine.scheduleUserDictSave`）；
/// - 但"只在下次选词时才补写"会丢掉**最后几个词**（打完一段话就停手，永远没有
///   下一次）。所以这里由定时器负责收尾，而不是等下一次记录。
///
/// 序列化在会话锁内完成（`serialize_user_dict`），写文件在锁外 —— 定时器持锁
/// 的时间只有一次内存序列化，不挡按键。
fn schedule_user_dict_save(session: &SharedSession, pending: &Arc<AtomicBool>) {
    // 已有定时器在等就不再另起：burst 选词最终只写一次盘。
    if pending.swap(true, Ordering::SeqCst) {
        return;
    }
    let s = session.clone();
    let p = pending.clone();
    if let Err(e) = std::thread::Builder::new()
        .name("dada-user-dict-save".to_string())
        .spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(3200));
            // 先放行再写：这之后的一次选词会另起一轮，不会和本次写盘重叠。
            p.store(false, Ordering::SeqCst);
            let job = s.lock().expect("解码会话锁中毒").serialize_user_dict();
            if let Some((path, text)) = job {
                if let Err(e) = std::fs::write(&path, text) {
                    log::warn!("[dada-ibus] 个人词库写盘失败 {path}: {e}");
                }
            }
        })
    {
        pending.store(false, Ordering::SeqCst);
        log::warn!("[dada-ibus] 起不了写盘线程，个人词库本次不落盘：{e}");
    }
}

fn dict_dir() -> std::path::PathBuf {
    std::env::var("DADA_DICT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from("/usr/share/dadashurufa/decoder"))
}

/// 解析 IBus daemon 的真实 D-Bus 地址。
///
/// 🔴 **关键修复（2026-10-10）**：Wayland 下 IBus daemon 通常**不在 session bus 上
/// 导出对象**，而是监听一个私有 unix socket，地址写在
/// `~/.config/ibus/bus/<host>-unix-0` 这个文件里（环境变量 `IBUS_ADDRESS` 也可能直接给）。
/// 我们的引擎之前用 `Connection::session()` 连 session bus，注册时打到的是
/// `ibus-ui-gtk3`（面板占位），`RegisterComponent` 必然失败 → 一直 exit(1) 空转。
/// libpinyin 能打字正是因为它的 C 库走的是这个私有地址。
/// 所以必须按 IBus 官方库的方式：先查 `IBUS_ADDRESS` / 地址文件，回退 session bus。
///
/// 读取 IBus daemon 的私有 D-Bus 地址。
///
/// 地址文件名是 `<machine-id>-unix-<display>`：Wayland 下 `<display>` 是 `WAYLAND_DISPLAY`
/// （`wayland-0` / `wayland-1` / …），X11 下是 `0`。旧地址文件 IBus 不会清理，硬编码
/// `-unix-wayland-0` 在 `wayland-1` 会话里会读到早已退出的 daemon 地址（Connection refused），
/// 引擎因此起不来（日志停在“连接 IBus 私有地址”后进程退出）。
///
/// 顺序：`IBUS_ADDRESS` → 当前 `WAYLAND_DISPLAY` 对应文件（socket 存活）→ 所有文件中
/// socket 存活、mtime 最新者（Wayland 优先）→ `None`（调用方回退 session bus）。
/// 返回 `None` 表示没找到。
fn ibus_address() -> Option<String> {
    // 1. 环境变量（daemon 拉起引擎时最常设）
    if let Ok(a) = std::env::var("IBUS_ADDRESS") {
        let a = a.trim();
        if !a.is_empty() {
            return Some(a.to_string());
        }
    }
    let home = std::env::var("HOME").ok()?;
    let bus_dir = std::path::Path::new(&home)
        .join(".config")
        .join("ibus")
        .join("bus");

    // 2. 当前 WAYLAND_DISPLAY 对应的精确地址文件
    if let Ok(disp) = std::env::var("WAYLAND_DISPLAY") {
        let disp = disp.trim();
        if !disp.is_empty() {
            let disp = disp.rsplit('/').next().unwrap_or(disp);
            let suffix = format!("-unix-{}", disp);
            if let Ok(entries) = std::fs::read_dir(&bus_dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.ends_with(&suffix) {
                        if let Some(addr) = parse_ibus_address(&entry.path()) {
                            if bus_socket_alive(&addr) {
                                return Some(addr);
                            }
                        }
                    }
                }
            }
        }
    }

    // 3. 扫描全部地址文件：只留 socket 仍存活的，按 mtime 最新优先（Wayland 优先于 X11）
    let mut cands: Vec<(std::time::SystemTime, u8, String)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&bus_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let is_wayland = name.contains("-unix-wayland-");
            let is_x11 = name.ends_with("-unix-0") || name.contains("-unix-:");
            if !is_wayland && !is_x11 {
                continue;
            }
            let Some(addr) = parse_ibus_address(&entry.path()) else { continue };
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

/// 从 IBus 地址文件内容里提取 `IBUS_ADDRESS=` 行的值。
fn parse_ibus_address(path: &std::path::Path) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    for line in content.lines() {
        let line = line.trim();
        if let Some(addr) = line.strip_prefix("IBUS_ADDRESS=") {
            let addr = addr.trim();
            if !addr.is_empty() {
                return Some(addr.to_string());
            }
        }
    }
    None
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

/// 双拼方案名 → 枚举。接受名字或数字 0..6（数字与安卓 JNI 的
/// `set_double_pinyin_scheme` 兼容），无法识别时回退小鹤。
fn parse_scheme(name: &str) -> DoublePinyinScheme {
    match name.trim().to_ascii_lowercase().as_str() {
        // "flypy" 必须显式认：以前它走的是"环境变量没设"的默认分支，
        // 一旦把方案名写进 conf 就会掉进兜底臂、报"无法识别"。
        "flypy" | "xiaohe" => DoublePinyinScheme::Flypy,
        "natural" => DoublePinyinScheme::Natural,
        "abc" => DoublePinyinScheme::Abc,
        "mspy" => DoublePinyinScheme::Mspy,
        "sogou" => DoublePinyinScheme::Sogou,
        "ziguang" => DoublePinyinScheme::Ziguang,
        "ls17" => DoublePinyinScheme::Ls17,
        "shoudao" | "首道" => DoublePinyinScheme::Shoudao,
        // 数字形式 0..6（与安卓 JNI 的 `set_double_pinyin_scheme` 兼容）
        "0" => DoublePinyinScheme::Flypy,
        "1" => DoublePinyinScheme::Natural,
        "2" => DoublePinyinScheme::Abc,
        "3" => DoublePinyinScheme::Mspy,
        "4" => DoublePinyinScheme::Sogou,
        "5" => DoublePinyinScheme::Ziguang,
        "6" => DoublePinyinScheme::Ls17,
        "7" => DoublePinyinScheme::Shoudao,
        _ => {
            log::warn!("[dada-ibus] 双拼方案 {name:?} 无法识别，回退小鹤");
            DoublePinyinScheme::Flypy
        }
    }
}

/// 模糊拼音开关（逗号分隔的 `zh,ch,sh,ng,hf`）。
///
/// 与安卓/PC 端同一套位定义：
/// `zh/zhi`=1, `ch/c`=2, `sh/s`=4, `ng/n`=8, `h/f`=16。
///
/// 返回 `(配置, 是否有任何开关打开)` —— `FuzzyConfig` 没有实现 `PartialEq`，
/// 所以用显式判断而不是 `cfg != FuzzyConfig::default()`。
fn parse_fuzzy(spec: &str) -> (FuzzyConfig, bool) {
    let bits = spec
        .split(|c: char| c == ',' || c == '|' || c.is_whitespace())
        .filter(|t| !t.is_empty())
        .fold(0u32, |acc, t| {
            match t.trim().to_ascii_lowercase().as_str() {
                "zh" => acc | (1 << 0),
                "ch" => acc | (1 << 1),
                "sh" => acc | (1 << 2),
                "ng" => acc | (1 << 3),
                "h" | "f" | "hf" => acc | (1 << 4),
                _ => acc,
            }
        });
    (
        FuzzyConfig {
            z_zh: bits & (1 << 0) != 0,
            c_ch: bits & (1 << 1) != 0,
            s_sh: bits & (1 << 2) != 0,
            g_k: bits & (1 << 3) != 0,
            h_f: bits & (1 << 4) != 0,
            ..Default::default()
        },
        bits != 0,
    )
}

/// 中文输入方案（`pinyin` / `double`|`dp` / `wubi`），未知值按全拼。
/// 旧版 `english` 由 `ui_config::engine_conf` 归一成 `pinyin` + `ascii=true`。
fn parse_mode(spec: &str) -> Mode {
    match spec.trim().to_ascii_lowercase().as_str() {
        "double" | "dp" | "双拼" => Mode::DoublePinyin,
        "wubi" | "wb" | "五笔" | "五笔86" => Mode::Wubi,
        _ => Mode::Pinyin,
    }
}

/// 中文方案 → conf `mode=` 的规范串（与设置窗胶囊写入值一致）。
fn mode_conf_str(m: Mode) -> &'static str {
    match m {
        Mode::Pinyin => "pinyin",
        Mode::DoublePinyin => "double",
        Mode::Wubi => "wubi",
    }
}

/// 全角映射（Shift+Space 全角态下英文直通只转字母/数字/空格，同 Windows）。
fn fullwidth_ascii(c: char) -> Option<char> {
    match c {
        'a'..='z' => char::from_u32(c as u32 - 'a' as u32 + 0xFF41),
        'A'..='Z' => char::from_u32(c as u32 - 'A' as u32 + 0xFF21),
        '0'..='9' => char::from_u32(c as u32 - '0' as u32 + 0xFF10),
        ' ' => Some('　'),
        _ => None,
    }
}

/// 把运行态原子写进 `~/.cache/dada/state`，候选面板靠它画托盘图标（中/双/五/英）。
///
/// ⚠️ 每个 InputContext 一份引擎实例，它们都会写同一个文件 —— 托盘显示的是
/// **最后按键的那个 context** 的模式。这和 Windows 语言栏的行为一致（状态图标
/// 本来就只有一枚），不做额外合并。
fn publish_state(mode: Mode, ascii: bool, conf: &ui_config::EngineConf) {
    ui_config::write_state(&ui_config::State {
        mode: if ascii {
            "英文".to_string()
        } else {
            mode.name().to_string()
        },
        dp_scheme: conf.dp_scheme.clone(),
        fuzzy: conf.fuzzy.clone(),
    });
}


#[tokio::main]
async fn main() -> zbus::Result<()> {
    log::set_logger(&LOGGER).ok();
    log::set_max_level(log::LevelFilter::Info);

    let dir = dict_dir();
    log::info!("[dada-ibus] 加载词库：{}", dir.display());
    let dict = ime_core::decoder::dict::Dict::from_rime_dict_dir(&dir);
    if dict.char_by_syll.is_empty() {
        log::error!(
            "[dada-ibus] 词库为空或路径不对：{}（设 DADA_DICT_DIR 指向 decoder 目录）",
            dir.display()
        );
        return Ok(());
    }
    log::info!(
        "[dada-ibus] 词库就绪：音节 {} / 词条 {}",
        dict.char_by_syll.len(),
        dict.word_pool.len()
    );

    let mut session = DecoderSession::new(dict);
    session.set_dict_dir(&dir.to_string_lossy());

    // 引擎配置：环境变量优先，其次 `~/.config/dada/ui.conf`（设置窗写的就是它），
    // 都没有才用默认值。见 `shared/ui_config.rs::engine_conf`。
    let conf = ui_config::engine_conf();
    let scheme = parse_scheme(&conf.dp_scheme);
    session.set_scheme(scheme);
    let (fuzzy, fuzzy_on) = parse_fuzzy(&conf.fuzzy);
    if fuzzy_on {
        session.set_fuzzy_config(fuzzy);
    }

    // 个人词库。🔴 **必须无条件调用 load_user_dict**：它顺手把路径记进 session，
    // 之后 save_user_dict 才知道往哪写。原先"文件存在才 load"等于第一次永远不记路径
    // ⇒ 选词学了也落不了盘（文件当然就永远不存在，是个自锁）。文件不存在时
    // UserDict::from_file 返回空表，不算错误。
    let user_dict = std::env::var("DADA_USER_DICT")
        .unwrap_or_else(|_| format!("{}/user_dict.txt", std::env::var("HOME").unwrap_or_default()));
    log::info!(
        "[dada-ibus] 个人词库：{}{}",
        user_dict,
        if std::path::Path::new(&user_dict).exists() { "" } else { "（还没有，首次选词时创建）" }
    );
    session.load_user_dict(&user_dict);

    let mode = parse_mode(&conf.mode);
    log::info!(
        "[dada-ibus] 配置 {}：模式={} 双拼方案={:?}{}",
        ui_config::conf_path().display(),
        mode.name(),
        scheme,
        if fuzzy_on { "（已开模糊拼音）" } else { "" }
    );
    // 面板的托盘图标开机就要有正确的字，不等第一次按键。
    publish_state(mode, conf.ascii, &conf);

    // 会话在被 Factory 与各 engine 实例间共享（词库只有一份，见 `DadaFactory`）。
    let session = Arc::new(Mutex::new(session));

    // 🔴 **连 IBus daemon 的真实地址，不是 session bus**（2026-10-10 定位到的根因）。
    // 之前的 `Connection::session()` 打到的是 `ibus-ui-gtk3` 在 session bus 上的
    // 占位对象，注册必败、进程空转 299 次。libpinyin 能打字正是因为它的 C 库
    // 走了 IBus 写在 `~/.config/ibus/bus/<host>-unix-0` 的私有 unix socket 地址。
    let conn = match ibus_address() {
        Some(addr) => {
            log::info!("[dada-ibus] 连接 IBus 私有地址：{addr}");
            ConnectionBuilder::address(addr.as_str())?.build().await?
        }
        None => {
            log::warn!(
                "[dada-ibus] 未找到 IBus 地址文件，回退 session bus（Wayland 下通常会失败）"
            );
            Connection::session().await?
        }
    };

    let bus_name = conn
        .unique_name()
        .map(|s| s.to_string())
        .unwrap_or_default();
    log::info!("[dada-ibus] 本引擎唯一名：{bus_name}");

    // 🔴 先导出 Factory（daemon 取引擎实例用），再导出 Engine（收按键用）。
    // 缺 Factory 是第二个真 bug：daemon 在 RegisterComponent 里记下我们的唯一名，
    // 用户切到 dada 时调 `Factory.CreateEngine("dada")` 来拿引擎实例——
    // 没有它，daemon 不知道往哪发按键。
    conn.object_server()
        .at(
            "/org/freedesktop/IBus/Factory",
            DadaFactory {
                bus_name: bus_name.clone(),
                session: Arc::clone(&session),
                conn: conn.clone(),
                next_id: AtomicUsize::new(0),
            },
        )
        .await?;
    log::info!("[dada-ibus] Factory 已导出于 /org/freedesktop/IBus/Factory");
    // 注：引擎对象**不在启动时导出** —— 它按 InputContext 由 `CreateEngine`
    // 懒建（每个 context 一条独立 object path），见 `DadaFactory::create_engine`。

    // 注册进 IBus。这一步**需要图形会话**：IBus daemon 在纯 tty 下起不来完整功能
    //（实测报 `Not connected to the ibus bus`）。
    //
    // 🔴 注册失败**必须退出**（非零码），不能挂着空转。
    //    原因：IBus daemon 可能比引擎晚就绪（重登时 KWin 拉起 IBus 有延迟），
    //    引擎若注册失败后继续运行，就再也没机会注册了 —— 表现为「进程在、
    //    但输入法永远不出候选」，极难定位。
    //    退出没关系：组件 xml 的 `<exec>` 让 daemon 在下次要用 dada 时重新拉起
    //    我们（2026-10-13 实测：新进程直接落在 ibus.service 的 cgroup 里）。
    if let Err(e) = ibus::serializable::register_component(&conn).await {
        log::error!(
            "[dada-ibus] 注册失败：{e} —— 退出，等 IBus 下次按需重新拉起"
        );
        log::error!(
            "[dada-ibus] 排查：IBUS_ADDRESS / ~/.config/ibus/bus/*-unix-0 是否指向 running 的 daemon？"
        );
        std::process::exit(1);
    }
    log::info!("[dada-ibus] 已注册到 IBus（component 表由 /usr/share/ibus/component/dada.xml 提供）");

    // 🔴 **不要**在这里抢设 global engine。
    //
    //   2026-10-10 加过一个"启动后 8×1.5s 里反复 SetGlobalEngine("dada")"的自愈
    //   补丁，用来治当时「引擎在跑、ActiveEngines 有 dada，但 global engine 是
    //   `No global engine` ⇒ 打不出中文」。现在它必须删掉，两个原因：
    //     1. 引擎改由 IBus 按需拉起（component `<exec>`）后，只有用户已经选中
    //        dada 才会启动我们 —— global engine 天然就是 dada，没东西可"自愈"；
    //     2. 它会把用户/测试刚切走的引擎在 12 秒内抢回来，制造"一会儿能用
    //        一会儿不能"，也让 verify.py 里主动切引擎的用例自己打自己。
    //   真正治本的是组件描述进 `/usr/share/ibus/component/`，见 install_dev.sh。

    // 保持运行。
    std::future::pending::<()>().await;
    Ok(())
}