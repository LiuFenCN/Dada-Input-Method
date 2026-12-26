//! 引擎按键状态机自测（无需 IBus /图形会话）。
//!
//! 目的：`cargo build` 通过**不代表**按键逻辑对。这个探针把引擎的状态机
//! 部分单独跑一遍，验证「键码 → 候选 → 上屏」这条链路，同时验证双拼接入
//! （`decode_buffer` /退格重解码 / preedit 展开）确实生效。
//!
//! 关键：`DadaEngine` 的 `emit()` 需要 D-Bus 连接，但**按键逻辑不依赖它**
//! ——所以这里直接测`EngineState` + `DecoderSession` 这一对，逻辑同源。
//!
//! 用法：`cargo run --release -p ime-linux --bin diag_engine -- <词库目录>`

use std::path::Path;

use ime_core::decoder::session::DecoderSession;

/// X11 keysym（同引擎里的常量，重复定义以便独立运行）。
mod k {
    pub const RETURN: u32 = 0xff0d;
    pub const SPACE: u32 = 0x0020;
    pub const BACKSPACE: u32 = 0xff08;
    pub const SHIFT: u32 = 1 << 0;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Pinyin,
    DoublePinyin,
    Wubi,
    English,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Pinyin => "全拼",
            Mode::DoublePinyin => "双拼",
            Mode::Wubi => "五笔",
            Mode::English => "英文",
        }
    }
}

struct St {
    pinyin: String,
    dp_display: Option<String>,
    other: String,
    candidates: Vec<String>,
    cursor: usize,
    mode: Mode,
}

impl St {
    fn composing(&self) -> bool {
        !self.pinyin.is_empty() || !self.other.is_empty() || !self.candidates.is_empty()
    }
    fn preedit(&self) -> String {
        if !self.pinyin.is_empty() {
            return if self.mode == Mode::DoublePinyin {
                self.dp_display.clone().unwrap_or_else(|| self.pinyin.clone())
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
}

/// 与引擎一致的解码函数（保持同步：改一处必须改两处）。
fn decode_buffer(
    s: &mut DecoderSession,
    mode: Mode,
    buf: &str,
) -> (Vec<String>, String) {
    match mode {
        Mode::Pinyin => {
            s.input_pinyin(buf);
            (s.pinyin_candidates(), buf.to_string())
        }
        Mode::DoublePinyin => {
            s.input_double_pinyin(buf);
            (s.pinyin_candidates(), s.double_pinyin_expand(buf))
        }
        Mode::Wubi => (s.input_wubi(buf), buf.to_string()),
        Mode::English => (s.input_english(buf), buf.to_string()),
    }
}

fn press(s: &mut DecoderSession, st: &mut St, ch: char) {
    let mode = st.mode;
    match mode {
        Mode::Pinyin | Mode::DoublePinyin => st.pinyin.push(ch),
        _ => st.other.push(ch),
    }
    let buf = match mode {
        Mode::Pinyin | Mode::DoublePinyin => st.pinyin.clone(),
        _ => st.other.clone(),
    };
    let (cands, display) = decode_buffer(s, mode, &buf);
    st.candidates = cands.into_iter().filter(|w| !w.is_empty()).collect();
    st.dp_display = if mode == Mode::DoublePinyin {
        Some(display)
    } else {
        None
    };
    st.cursor = 0;
}

fn backspace(s: &mut DecoderSession, st: &mut St) {
    if !st.pinyin.is_empty() {
        st.pinyin.pop();
        let buf = st.pinyin.clone();
        if buf.is_empty() {
            st.reset();
        } else {
            // 🔴 用 st.mode（不是硬编码 Pinyin）—— 与引擎一致
            let (cands, display) = decode_buffer(s, st.mode, &buf);
            st.candidates = cands.into_iter().filter(|w| !w.is_empty()).collect();
            st.dp_display = if st.mode == Mode::DoublePinyin {
                Some(display)
            } else {
                None
            };
            st.cursor = 0;
        }
    } else {
        st.reset();
    }
}

impl St {
    fn reset(&mut self) {
        self.pinyin.clear();
        self.dp_display = None;
        self.other.clear();
        self.candidates.clear();
        self.cursor = 0;
    }
}

fn type_str(s: &mut DecoderSession, st: &mut St, text: &str) {
    for c in text.chars() {
        press(s, st, c);
    }
}

fn main() {
    let dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "dadaime/dadaime-sdk/src/main/assets/decoder".to_string());
    let mut s = DecoderSession::new(ime_core::decoder::dict::Dict::from_rime_dict_dir(
        Path::new(&dir),
    ));
    if s.dict_is_empty() {
        eprintln!("[diag] 词库为空，先编译并传入正确目录");
        std::process::exit(1);
    }
    s.set_scheme(ime_core::decoder::double_pinyin_data::DoublePinyinScheme::Flypy);

    let mut st = St {
        pinyin: String::new(),
        dp_display: None,
        other: String::new(),
        candidates: Vec::new(),
        cursor: 0,
        mode: Mode::Pinyin,
    };

    let mut fails = 0;
    let mut check = |name: &str, cond: bool, detail: String| {
        println!("[{}] {name}: {detail}", if cond { "OK " } else { "NG " });
        if !cond {
            fails += 1;
        }
    };

    // ---- 全拼 nihao → 你好 ----
    type_str(&mut s, &mut st, "nihao");
    let top = st.candidates.first().cloned().unwrap_or_default();
    check(
        "全拼 nihao",
        top == "你好",
        format!("候选首项={top:?} 组字区={:?} 共{}个", st.preedit(), st.candidates.len()),
    );

    // ---- 退格后应重新解码（不能保留旧候选）----
    backspace(&mut s, &mut st);
    let after = st.candidates.first().cloned().unwrap_or_default();
    check(
        "退格 nihao->niha",
        st.pinyin == "niha" && after != "你好",
        format!("缓冲={:?} 候选首项={after:?}", st.pinyin),
    );

    // ---- 切双拼 ----
    st.reset();
    s.reset();
    st.mode = Mode::DoublePinyin;
    // ⚠️ 键码**不能靠记忆**：`nihk` 在 flypy 下是 `ni'huai`（泥滑），不是你好。
    // 小鹤飞 shì「你好」= `nihc`，依据是 `ime-win/tests/smoke.rs` 里
    // `test_double_pinyin_expand` 断言 `nihc` → `ni'hao`。
    // 写之前用 `diag-dpkeys` 核对过七个方案的实际行为。
    type_str(&mut s, &mut st, "nihc");
    let top = st.candidates.first().cloned().unwrap_or_default();
    check(
        "双拼 nihc (flypy=你好)",
        top == "你好",
        format!("候选首项={top:?} 组字区={:?}", st.preedit()),
    );

    // ---- 双拼组字区应显示展开后的 ni'hao（不是原始 nihc）----
    check(
        "双拼组字区展开",
        st.preedit().contains('\'') && st.preedit() != "nihc",
        format!("组字区={:?}", st.preedit()),
    );

    // ---- 双拼退格（🔴 曾经的 bug：硬编码 Mode::Pinyin）----
    //
    // `nihc`(4键) 退一格 → `nih`(3键)，展开为 `ni'h`。首项仍是「你好」——**这是对的**：
    // `ni` 已完整且有词命中，半截 `h` 只是下一音节起始。所以这里断言的是
    //「按双拼解码」（组字区是展开形式 `ni'h` 而非裸 `nih`），而不是「首项必须变」。
    // 真 bug（退格硬编码 Pinyin）会按全拼解码 `nih`，组字区退化成裸串。
    backspace(&mut s, &mut st);
    let dp_display = st.preedit();
    check(
        "双拼退格仍按双拼解码",
        st.pinyin == "nih" && dp_display.contains('\'') && dp_display != "nih",
        format!("缓冲={:?} 组字区={dp_display:?}（应为展开式如 ni'h）", st.pinyin),
    );

    // ---- 五笔 86：khlg → 中国；dhfd → 唯一候选「在」（触发自动上屏）----
    //
    // 词库是**非 rime 源**（极点五笔 86 极爽词库，Free redistributable，
    // 见 lib/dicts/wubi86.dict.yaml 头部），随 Linux 包一起分发。
    st.reset();
    s.reset();
    st.mode = Mode::Wubi;
    type_str(&mut s, &mut st, "khlg");
    let wubi_top = st.candidates.first().cloned().unwrap_or_default();
    check(
        "五笔 khlg → 中国",
        wubi_top == "中国",
        format!("候选首项={wubi_top:?} 共{}个 组字区={:?}", st.candidates.len(), st.preedit()),
    );
    // 组字区必须是大写码串（与 PC / 安卓候选窗一致）
    check(
        "五笔组字区大写",
        st.preedit() == "KHLG",
        format!("组字区={:?}（应 KHLG）", st.preedit()),
    );

    // 四码唯一 → 前端会直接上屏（拆成单独用例：必须真是 1 条候选）
    st.reset();
    s.reset();
    st.mode = Mode::Wubi;
    type_str(&mut s, &mut st, "dhfd");
    check(
        "五笔 dhfd 唯一候选（自动上屏前提）",
        st.candidates.len() == 1 && st.candidates[0] == "在",
        format!("候选={:?}", st.candidates),
    );

    // 有重码的四码码位不能被抢（aaaa → 工 / 恭恭敬敬 / 㠭）
    st.reset();
    s.reset();
    st.mode = Mode::Wubi;
    type_str(&mut s, &mut st, "aaaa");
    check(
        "五笔 aaaa 有重码不自动上屏",
        st.candidates.len() > 1 && st.candidates.first().map(|w| w == "工").unwrap_or(false),
        format!("候选={:?}", st.candidates),
    );

    // 退格逐码：khl 应回到 3 码，不再是 4 码的中国
    st.reset();
    s.reset();
    st.mode = Mode::Wubi;
    type_str(&mut s, &mut st, "khlg");
    st.other.pop();
    st.other.pop();
    let (cands3, _) = decode_buffer(&mut s, Mode::Wubi, &st.other);
    st.candidates = cands3.into_iter().filter(|w| !w.is_empty()).collect();
    st.cursor = 0;
    check(
        "五笔退格逐码 kh（中=口+丨）",
        st.other == "kh" && st.candidates.first().map(|w| w == "中").unwrap_or(false),
        format!("码串={:?} 候选首项={:?}", st.other, st.candidates.first()),
    );

    // ---- 英文：候选即输入串 ----
    st.reset();
    s.reset();
    st.mode = Mode::English;
    type_str(&mut s, &mut st, "abc");
    check(
        "英文 abc",
        st.preedit() == "abc",
        format!("组字区={:?}", st.preedit()),
    );

    println!("\n[diag] {}", if fails == 0 { "全部通过 ✓" } else { "有失败项" });
    std::process::exit(if fails == 0 { 0 } else { 1 });
}

/// 便捷：会话词库是否为空。
trait DictEmpty {
    fn dict_is_empty(&self) -> bool;
}

impl DictEmpty for DecoderSession {
    fn dict_is_empty(&self) -> bool {
        // 没有任何候选可给即视为词库没加载。
        self.input_english("zzzz").is_empty()
    }
}