//! TSF ↔ DadaEngine 本地协议（127.0.0.1 TCP，长度前缀二进制）
//!
//! 设计：dada_tsf.dll 注入所有进程，词库/解码集中在 DadaEngine daemon（单进程持有，
//! 避免每进程加载 54 万词 × 300MB）。TSF 每键 → 管道请求 → 解码响应 → 组词渲染。
//! 用二进制而非 JSON：按键路径延迟敏感（目标 <1ms），长度前缀帧 + serde 手写编解码。

use serde::{Deserialize, Serialize};

/// 协议魔数 + 版本
pub const PROTO_MAGIC: u32 = 0x44414441; // "DADA"
pub const PROTO_VERSION: u32 = 1;

/// TSF → daemon 请求
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum TsfRequest {
    /// 心跳/连通性
    Ping,
    /// 创建输入会话，返回 sid
    CreateSession,
    /// 销毁会话
    DestroySession { sid: u64 },
    /// 按键事件（按下）。handled=false 时调用方交还系统。
    KeyDown {
        sid: u64,
        vkey: u32,
        ch: char,
        ctrl: bool,
        shift: bool,
        alt: bool,
    },
    /// 按键抬起（目前仅用于长按 Shift 上屏英文等场景）
    KeyUp { sid: u64, vkey: u32 },
    /// 选择候选（数字键/点击）
    /// 【v363】cand_gen 是前端看到的那一屏候选的版本号（`TsfResponse::cand_gen`）。
    /// 引擎校验不一致就拒绝（返回 `stale`），避免翻页/新输入之后仍按旧下标
    /// 选到别的词。0 = 老前端，不校验。
    SelectCandidate {
        sid: u64,
        index: u32,
        #[serde(default)]
        cand_gen: u64,
        /// 【v364】前端**看到的那一项文字**。引擎优先按这个文字在候选里定位，
        /// 找不到才判 stale。比版本号稳：迟到的响应、多算一次的联想都不影响，
        /// 只要"那个词还在"就能选上，不会因为计数错位把正常选词拒掉。
        #[serde(default)]
        expect: String,
    },
    /// 翻页（+1 下一页 / -1 上一页）
    PageUp { sid: u64 },
    PageDown { sid: u64 },
    /// 清除组词
    Reset { sid: u64 },
    /// 强制上屏（Enter/标点）
    Commit { sid: u64 },
    /// 切换中/英
    SetAsciiMode { sid: u64, ascii: bool },
    /// 全角/半角切换（Shift+Space）
    ToggleFullShape { sid: u64 },
    /// 中英标点切换（Ctrl+.）
    TogglePunctMode { sid: u64 },
    /// 繁体/简体切换（Ctrl+Shift+F 或设置初值）
    ToggleTradMode { sid: u64 },
    /// 从注册表重载引擎侧设置（模糊音/回车/每页等）
    ReloadConfig,
    /// 删除一条自学习词条（内存 + 磁盘同时生效）。
    ///
    /// 【为何要有这条】`ime_settings` 的「删除自学习词条/清空词库」原先靠
    /// "先杀 dada_engine，再改文件"来避免内存态把词写回，但实机引擎由
    /// `DadaIME_GuardSvc`（LocalSystem）看着拉起，普通权限甚至管理员都杀不掉
    /// ⇒ 那两个功能在真实安装上是「删了等于没删」。改成走引擎自己删：
    /// 内存唯一一份（单会话模型，见 dada_engine.rs 的 `create_session`），
    /// 删完立刻落盘，没有任何写回者。
    DeleteUserEntry { mode: u8, key: String, word: String },
    /// 清空整个自学习词库（同上，内存 + 磁盘）
    ClearUserDict,
    /// 【v399】合并自学习词库里的重复/冗余词条（同字叠词归一 + 唯一长句前缀链合并）
    CompactUserDict {},
    /// 切换输入方案（全拼 ⇄ 双拼；PC 端不做五笔/笔画/九键，2026-10-12 定）
    CycleSchema,
    /// 设置输入方案 id：0 全拼 1 双拼（2 五笔 / 3 笔画已退役，序号保留空档不复用）
    SetSchema { sid: u64, schema: u8 },
    /// 获取当前状态（重连后恢复 UI）
    GetState { sid: u64 },
    /// 【v349 退格回溯】把拼音缓冲整体设为给定串并重新解码。
    ///
    /// 场景：一句话打了一半已经上屏（如 lanxing 选了「蓝」），发现选错，按退格
    /// 要把已上屏的字撤回候选区重选。前端删掉正文里那几个字之后，用本请求把
    /// **那次提交前的完整拼音**（"lanxing"）放回引擎，引擎重新解码出候选，
    /// 用户就能在原位置重选。
    ///
    /// 为什么不让前端逐字母重放 KeyDown：
    ///   · 每个字母都会走一次完整解码 + 联想/学习记账，回退一次要 6~8 次往返；
    ///   · 重放会触发 `note_commit` 之类的学习副作用，把错误选择记进词库。
    /// 直接设缓冲只有一次往返，且不产生学习记录。
    SetPreedit { sid: u64, pinyin: String },
    /// 【v385】候选右键「固定到首位」：把当前拼音下的候选 `word` 固定到第一位。
    PinCandidate { sid: u64, word: String },
    /// 【v385】候选右键「删除」：把当前拼音下的候选 `word` 从候选列表隐藏。
    BlockCandidate { sid: u64, word: String },
    /// 【v388】跨端词库同步：把对端词条合并进引擎内存态个人词库并落盘，
    /// 响应携带合并后的完整快照（供 dada_sync 广播）。空 entries 可用于只取快照。
    MergeUserDict {
        entries: Vec<crate::decoder::user_dict::UserDictEntry>,
    },
}

impl TsfRequest {
    /// 取该请求所属的会话 id（无会话语义的请求返回 None）。
    ///
    /// 【为什么需要】引擎原来是 `sid=0` 单会话，多个进程/多个 TSF 实例的按键
    /// 全写进同一个拼音缓冲，产生 `nikeyi`→`nikjeyi`、`jihu`→`jixhu` 这类
    /// "凭空多一个字母"的串扰（双线程实发 `nikeyi`+`zzzzzz` 得到
    /// `nzizkzezyziz` 可确定性复现）。现在引擎按 sid 惰性建会话，本方法
    /// 让 `Engine::handle` 能在分发前统一补齐缺失的会话。
    pub fn sid(&self) -> Option<u64> {
        use TsfRequest::*;
        match self {
            Ping | CreateSession | ReloadConfig | ClearUserDict | CycleSchema => None,
            DeleteUserEntry { .. } | MergeUserDict { .. } | CompactUserDict { .. } => None,
            KeyDown { sid, .. }
            | KeyUp { sid, .. }
            | SelectCandidate { sid, .. }
            | SetSchema { sid, .. }
            | SetAsciiMode { sid, .. } => Some(*sid),
            PageUp { sid }
            | PageDown { sid }
            | Reset { sid }
            | Commit { sid }
            | ToggleFullShape { sid }
            | TogglePunctMode { sid }
            | ToggleTradMode { sid }
            | GetState { sid }
            | SetPreedit { sid, .. }
            | PinCandidate { sid, .. }
            | BlockCandidate { sid, .. }
            | DestroySession { sid } => Some(*sid),
        }
    }
}

/// daemon → TSF 响应
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TsfResponse {
    /// 按键是否被输入法消费（true=吞键）
    pub handled: bool,
    /// 需要上屏的文本（组词提交/标点/常用语）
    pub commit_text: String,
    /// 组词显示文本（拼音音节分词，如 "ni hao"）
    pub preedit: String,
    /// 候选词（与注释同序）
    pub candidates: Vec<String>,
    /// 候选词拼音注释（与候选同序，可为空）
    pub comments: Vec<String>,
    /// preedit 中光标位置（字符索引）
    pub caret: usize,
    /// 是否需要显示候选窗
    pub show_candidates: bool,
    /// 候选窗翻页位置（当前页起始索引）
    pub page_start: usize,
    /// 【v350】本次提交**之前**的完整拼音缓冲（如 "zhenbucuo"），供 DLL 的
    /// 「退格回溯」把整串拼音放回去重选。空串表示这一轮没有可回溯的输入。
    #[serde(default)]
    pub full_pinyin: String,
    /// 会话是否在中文模式
    pub ascii_mode: bool,
    /// 组词是否激活（候选窗/预编辑显示控制）
    pub composing: bool,
    /// 全角模式
    pub full_shape: bool,
    /// 中文标点模式
    pub punct_mode: bool,
    /// 繁体输出
    pub trad_mode: bool,
    /// 当前方案名（全拼/双拼）
    pub schema: String,
    /// 候选高亮下标（方向键/Tab）
    #[serde(default)]
    pub highlight: usize,
    /// 管理类请求（DeleteUserEntry / ClearUserDict）的成功标志；按键路径恒为 false
    #[serde(default)]
    pub ok: bool,
    /// 【v222】常用语触发态（已吞掉 `@` / `152` 这类触发词）。
    ///
    /// TSF 侧据此**不再把数字键本地当成「选第 N 个候选」**：触发词是数字时
    /// 下一个数字往往是在续打更长的触发词（`15` → `152`），本地截胡会让
    /// 用户「按一个和触发词第二位不同的数字打不出东西」（2026-10-21 实测：
    /// 存了 `152` → 手机号，按 `1` 出候选后按 `3` 被 SelectCandidate(2)
    /// 越界吞掉）。有该标志时数字一律转发给 daemon 由它决定。
    #[serde(default)]
    pub phrase: bool,
    /// 【v280】当前候选是「上屏后联想」而不是拼音候选。
    /// TSF 侧据此把**空格放行**（用户要打空格），联想词只认数字键。
    #[serde(default)]
    pub assoc: bool,
    /// 【v363】候选版本号：候选列表每变一次 +1。前端选词时原样带回，
    /// 使「前端看到的候选」和「引擎当前的候选」可以对齐。
    #[serde(default)]
    pub cand_gen: u64,
    /// 【v363】本次 SelectCandidate 因版本不一致被拒绝（前端不应上屏任何字）。
    #[serde(default)]
    pub stale: bool,
    /// 【v388】MergeUserDict 响应：合并后的个人词库完整快照（空时不序列化，保持按键响应体体积不变）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub user_dict_snapshot: Vec<crate::decoder::user_dict::UserDictEntry>,
    /// 中文拼音是否改为只在候选窗显示（true 时 preedit 仍原样下发，由 DLL 决定是否写入应用）。
    #[serde(default)]
    pub preedit_in_candidate: bool,
}

impl Default for TsfResponse {
    fn default() -> Self {
        Self {
            handled: false,
            commit_text: String::new(),
            preedit: String::new(),
            candidates: Vec::new(),
            comments: Vec::new(),
            caret: 0,
            show_candidates: false,
            page_start: 0,
            full_pinyin: String::new(),
            ascii_mode: false,
            composing: false,
            full_shape: false,
            punct_mode: true,
            trad_mode: false,
            schema: "全拼".into(),
            highlight: 0,
            ok: false,
            phrase: false,
            assoc: false,
            cand_gen: 0,
            stale: false,
            user_dict_snapshot: Vec::new(),
            preedit_in_candidate: false,
        }
    }
}

// ==================== 【v365】纠错词表 ====================
//
// 数据来源：DLL 从 v357 起在 `data/correction.jsonl` 里记样本 ——
// 「这一串被退格改过几次」+「最后上屏的是什么词」。
//
// 这里只做**排序提示**：同一串下次再被完整打出时，上次改对的那个词提到最前。
// 不动解码器、不动候选池、不改词频统计，出错最多是"首位不是首选"，
// 退回原顺序即可。这也是薄荷「错字纠错」那类做法的轻量版。

use std::collections::HashMap;

struct CorrLex {
    map: HashMap<String, Vec<(String, u32)>>,
}

static CORR_LEX: std::sync::OnceLock<std::sync::Mutex<CorrLex>> = std::sync::OnceLock::new();

fn corr_lex() -> &'static std::sync::Mutex<CorrLex> {
    CORR_LEX.get_or_init(|| {
        std::sync::Mutex::new(CorrLex {
            map: HashMap::new(),
        })
    })
}

/// 从 `correction.jsonl` 重建词表。返回条目数（日志用）。
pub fn correction_lex_load(path: &std::path::Path) -> usize {
    let txt = std::fs::read_to_string(path).unwrap_or_default();
    let mut agg: HashMap<String, HashMap<String, u32>> = HashMap::new();
    for line in txt.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let wrong = v.get("wrong").and_then(|x| x.as_str()).unwrap_or("").trim();
        let word = v.get("word").and_then(|x| x.as_str()).unwrap_or("").trim();
        // 退格一次就上屏的不算「打错」——那多半是正常改字（`xuexi` → 的 这种
        // 噪声样本会把不相干的词顶到首位）。两次以上才收。
        let backs = v.get("backs").and_then(|x| x.as_u64()).unwrap_or(0);
        if backs < 2 {
            continue;
        }
        // 只收「像拼音的低短串」：长串多半是乱按，超长词不适合顶到首位
        if wrong.len() < 2 || wrong.len() > 24 || word.is_empty() {
            continue;
        }
        if !wrong.chars().all(|c| c.is_ascii_alphabetic()) {
            continue;
        }
        if word.chars().count() > 12 {
            continue;
        }
        *agg.entry(wrong.to_string())
            .or_default()
            .entry(word.to_string())
            .or_insert(0) += 1;
    }
    let mut map = HashMap::new();
    for (k, m) in agg {
        let mut v: Vec<(String, u32)> = m.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        v.truncate(3);
        map.insert(k, v);
    }
    let n = map.len();
    *corr_lex().lock().unwrap_or_else(|e| e.into_inner()) = CorrLex { map };
    n
}

/// 某个拼音串的纠错提升词（次数降序，最多 3 个）。
/// 【v375】全拼输入规范化。
///
/// 处理的是**硬规则**，不是模糊音、也不是纠错：
/// * `jv/qv/xv/yv` → `ju/qu/xu/yu` —— j/q/x 后面的 u 本来就念 ü，用户按 v
///   完全符合"v 代表 ü"的习惯，但音节表里没有 `jv` 这种拼法，于是一串
///   字母全废（实测 `jv` 只有原样回显，一个候选都没有）。
/// * `nue/lue` → `nve/lve` —— nüe/lüe 的规范写法是 nue/lue，但解码器会把
///   它切成 `nu + e`（怒 + 呃）。`nve/lve` 才是词库里 üe 的键（虐/略）。
///
/// 长度一律不变（v→u、u→v 都是单字符替换），所以退格、光标位置不受影响。
/// 只作用于全拼；双拼的 v 另有含义，不能动。
fn normalize_full_pinyin(s: &str) -> String {
    if !s.contains('v') && !s.contains('u') {
        return s.to_string();
    }
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0usize;
    while i < b.len() {
        let c = b[i].to_ascii_lowercase();
        // nue / lue → nve / lve
        if (c == b'n' || c == b'l') && i + 2 < b.len() {
            if b[i + 1].eq_ignore_ascii_case(&b'u') && b[i + 2].eq_ignore_ascii_case(&b'e') {
                out.push(b[i]);
                out.push(if b[i + 1].is_ascii_uppercase() { b'V' } else { b'v' });
                out.push(b[i + 2]);
                i += 3;
                continue;
            }
        }
        // jv / qv / xv / yv → ju / qu / xu / yu
        if c == b'v' && i > 0 {
            let p = b[i - 1].to_ascii_lowercase();
            if matches!(p, b'j' | b'q' | b'x' | b'y') {
                out.push(if b[i].is_ascii_uppercase() { b'U' } else { b'u' });
                i += 1;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// 【v371】纠错提升总开关。默认关，见 build_response_inner 里的说明：
/// 采集端把「退格后放弃的串」和「15 秒内下一次上屏」配成对，噪声远高于收益。
pub fn correction_boost_enabled() -> bool {
    false
}

pub fn correction_boost(pinyin: &str) -> Vec<String> {
    if pinyin.is_empty() {
        return Vec::new();
    }
    let g = corr_lex().lock().unwrap_or_else(|e| e.into_inner());
    match g.map.get(pinyin) {
        Some(v) => v.iter().map(|(w, _)| w.clone()).collect(),
        None => Vec::new(),
    }
}

/// 判定一串「无候选」的字母是否疑似用户故意输入的英文。
///
/// 背景：v51 防乱码规则把「无候选 + 长度>=5」的字母串一律丢弃
/// （防乱按串原样上屏，见 52778d0）。但真实英文单词（comfyui /
/// photoshop 这类切不出音节的专有名词）同样无候选，会被误杀
/// ——中文态打英文按 Enter/空格/标点什么都不上屏（用户 2026-10-13 报）。
///
/// 英文单词特征（2026-10-13 实测：所有乱按无候选串均不满足，所有
/// 英文单词无候选串均满足）：
/// - 元音（aeiou，y 在英文里常作元音如 comfy/happy，故计入）>= 2：
///   zxcvbnm / mnbvcxz / zzzzzzzz / jjjjjjjjjj 全是 0 元音
/// - 无 3+ 连续辅音：qazwsxedc 的 zwsx 是 4 连辅；gjangjgangj 的 jgj 是 3 连辅
/// - 长度 < 16：超长串几乎必为乱按（真实英文单词极少 16+ 字母；
///   且 internationalization 这类长词有候选，走不到丢弃分支）
fn looks_like_english(s: &str) -> bool {
    crate::decoder::engine::looks_like_english_word(s)
}

/// 编码请求为帧（magic + version + len + json）
pub fn encode_request(req: &TsfRequest) -> Vec<u8> {
    let body = serde_json::to_vec(req).unwrap_or_default();
    let mut buf = Vec::with_capacity(12 + body.len());
    buf.extend_from_slice(&PROTO_MAGIC.to_le_bytes());
    buf.extend_from_slice(&PROTO_VERSION.to_le_bytes());
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(&body);
    buf
}

/// 解码响应帧（从缓冲中取一帧；不足返回 None）
pub fn decode_response(buf: &[u8]) -> Option<(TsfResponse, usize)> {
    if buf.len() < 12 {
        return None;
    }
    let magic = u32::from_le_bytes(buf[0..4].try_into().ok()?);
    if magic != PROTO_MAGIC {
        return None;
    }
    let len = u32::from_le_bytes(buf[8..12].try_into().ok()?) as usize;
    if buf.len() < 12 + len {
        return None;
    }
    let resp: TsfResponse = serde_json::from_slice(&buf[12..12 + len]).ok()?;
    Some((resp, 12 + len))
}

/// 编码响应帧
pub fn encode_response(resp: &TsfResponse) -> Vec<u8> {
    let body = serde_json::to_vec(resp).unwrap_or_default();
    let mut buf = Vec::with_capacity(12 + body.len());
    buf.extend_from_slice(&PROTO_MAGIC.to_le_bytes());
    buf.extend_from_slice(&PROTO_VERSION.to_le_bytes());
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(&body);
    buf
}

/// 解码请求帧
pub fn decode_request(buf: &[u8]) -> Option<(TsfRequest, usize)> {
    if buf.len() < 12 {
        return None;
    }
    let magic = u32::from_le_bytes(buf[0..4].try_into().ok()?);
    if magic != PROTO_MAGIC {
        return None;
    }
    let len = u32::from_le_bytes(buf[8..12].try_into().ok()?) as usize;
    if buf.len() < 12 + len {
        return None;
    }
    let req: TsfRequest = serde_json::from_slice(&buf[12..12 + len]).ok()?;
    Some((req, 12 + len))
}


/// 方案名。0 全拼 / 1 双拼 / 2 五笔（2026-12-09 在 PC 端恢复）。
/// 3（笔画）仍退役、序号保留不复用；老会话里若残留 3 直接落到全拼。
fn schema_name(id: u8) -> &'static str {
    match id {
        1 => "双拼",
        2 => "五笔",
        _ => "全拼",
    }
}

/// 桌面会话：把 DecoderSession 的整串拼音模型包装成逐键状态机
/// 【单键自学习排序修复】精确键命中的学习额外加权。
/// 取值远大于任何真实累计次数（实测最高几百），保证「精确键」压过「仅前缀相关」的键。
const EXACT_LEARN_PRIORITY: u64 = 1_000_000;
/// 【临时诊断】短输入的自学习分数日志计数上限（每次引擎运行最多记这么多行，防刷屏）
static BOOST_LOG_BUDGET: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(60);
/// 是否还有日志额度
fn boost_log_ok() -> bool {
    use std::sync::atomic::Ordering;
    BOOST_LOG_BUDGET.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
        if v > 0 { Some(v - 1) } else { None }
    }).is_ok()
}

/// 全角 ASCII（U+FF01..U+FF5E）→ 半角。
///
/// 【v217 常用语】设置界面在中文态下可能把触发词存成全角（`＠`），而用户按键
/// 送来的是半角 `@`（或反之）。两侧都过一遍这个函数才能命中同一条 `word_by_code`。
fn halfwidth_trigger(s: &str) -> String {
    s.chars()
        .map(|c| {
            let u = c as u32;
            if (0xFF01..=0xFF5E).contains(&u) {
                char::from_u32(u - 0xFEE0).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

/// 中文标点模式下的标点映射（英文标点模式原样返回）。
///
/// 【v379】改 pub：DLL 侧的 OnTestKeyDown 要用它判断「这个键会不会被中文标点
/// 映射改写」，从而决定认不认领。两边共用同一张表，避免第二份映射表漂移。
pub fn map_punct(ch: char, punct_mode: bool) -> char {
    if !punct_mode {
        return ch;
    }
    match ch {
        ',' => '，',
        '.' => '。',
        '?' => '？',
        '!' => '！',
        ';' => '；',
        ':' => '：',
        '(' => '（',
        ')' => '）',
        '~' => '…',
        _ => ch,
    }
}

/// 会话的「界面/行为配置」快照。仅纯字段，**不含**解码器（词库/自学习）。
#[derive(Clone, Debug)]
pub struct UiSnapshot {
    pub page_size: usize,
    pub enter_selects: bool,
    pub trad_mode: bool,
    pub quick_translate: bool,
    pub translate_lang: String,
    pub sentence_enabled: bool,
    pub schema: u8,
    pub dp_scheme: i32,
    pub input_lang: String,
    pub full_shape: bool,
    pub punct_mode: bool,
    /// 【v387】中英之间自动补空格（默认关，注册表 `CnEnSpace`）
    pub cn_en_space: bool,
    pub ascii_mode: bool,
    /// 英文补全候选（注册表 EnglishCandidate，默认开）
    pub en_completion: bool,
    /// 中文拼音显示在候选窗而不是应用输入框（注册表 PinyinInCandidate，默认关）
    pub preedit_in_candidate: bool,
}

pub struct DesktopSession {
    /// 【多会话】解码器（词库/自学习）由所有会话**共享**：`sid=0` 单会话模型
    /// 会让多个进程/多个 TSF 实例的按键写进同一个拼音缓冲，出现
    /// `nikeyi`→`nikjeyi`、`jihu`→`jixhu` 这种"多插一个字母"的串扰。
    /// 现在每个 sid 只独占输入缓冲（pinyin/candidates/翻页），词库仍只有一份。
    pub dec: std::sync::Arc<std::sync::Mutex<crate::decoder::session::DecoderSession>>,
    /// 拼音缓冲（逐键累积）
    pub pinyin: String,
    /// 本会话的组字区显示串（音节空格分隔，如 "ni hao"）。
    ///
    /// 【必须每会话独占】原先 preedit 直接调 `dec.pinyin_preedit()`，而
    /// `DecoderSession.last_pinyin` 是**共享**的"上次解码结果" —— 别的窗口
    /// 打一个字就会把它覆盖掉，于是本窗口的组字区显示成别人的拼音
    /// （实测两个 sid 并发打字后两边 preedit 完全相同）。
    pub preedit_cache: String,
    /// 【v248】本会话独占的"上一次解码结果"快照（音节 / 残串 / 纠错 / 英文词）。
    ///
    /// 为什么不能再读 `d.last_pinyin`：那是 `DecoderSession` 上的**共享**字段，
    /// 同一引擎里所有 sid 共用一个解码器实例 —— 你在 Qoder 打 `wu`、同时在微信
    /// 打 `wuwu`，两边会互相把对方的解码结果写进去。`preedit_cache` 早就因此
    /// 改成本会话独占（见上一字段注释），但候选排序/英文判定/纠错置顶这一堆
    /// 逻辑仍在读共享的 `last_pinyin`：
    ///   · 「打标定物冒出 naked 字母 `wuwu`」（源码层实测 commit="wuwu"）——
    ///     英文直输判据 `syllables_pinyin.is_empty() && remainder == raw` 一旦
    ///     读到**别的窗口**的解码结果就可能成立，于是原串被当成英文插到首位，
    ///     空格一按就把字母上屏了；
    ///   · 「有时候首位候选和输入不匹配」同源。
    /// 现在 `redecode` 解完立刻把这四个字段固化下来，本函数后续一律读它们。
    pub last_sylls: Vec<String>,
    /// 本会话解码的未解析尾部（如 wozhid 的 "d"）
    pub last_rem: String,
    /// 本会话是否走了纠错通道
    pub last_edit_fix: bool,
    /// 本会话纠错得到的推荐词（顺序即推荐顺序）
    pub last_edit_words: Vec<String>,
    /// 本会话判定的常用英文词（原串）
    pub last_en_lit: Option<String>,
    /// 中文/英文模式
    pub ascii_mode: bool,
    /// 常用语触发中（已输入触发词但未选择）
    pub phrase_active: bool,
    /// 触发常用语的那串字符（符号/数字，如 `@`）：仅用于组字区显示。
    /// 【v217】此前 `phrase_active` 从头到尾没有一处置 true，符号触发词
    /// （出厂模板的 `@`、`152`）被当普通标点直接上屏 = 常用语在 PC 端完全
    /// 触发不了。本字段与下面的接线一起补上。
    pub phrase_trigger: String,
    /// 当前解码的候选+注释缓存
    pub candidates: Vec<(String, String)>,
    /// 【v350】最近一次提交**之前**的完整拼音缓冲。
    ///
    /// 退格回溯要用它：部分选词后 `self.pinyin` 只剩残余（"cu"），而用户想退回的
    /// 是整串（"zhenbucuo"）。DLL 那边只能看到残余，所以必须由引擎在这里留一份
    /// 提交前的全串，随响应下发（`TsfResponse::full_pinyin`）。
    pub last_full_pinyin: String,
    /// 候选窗翻页位置（当前页起始索引）
    pub page_offset: usize,
    /// 上次按键是否有处理
    pub last_handled: bool,
    /// 待上屏文本（选择候选/提交后暂存，由下一次响应带出）
    pub pending_commit: Option<String>,
    /// 上次落盘个人词库的时间戳（ms）：按键路径只标脏不写盘，daemon 后台线程据此
    /// 合并节流（见 dada_engine.rs 的 spawn_user_dict_saver），避免每次选词都在引擎
    /// 全局锁内同步写 300KB 拖慢下一次按键。
    pub last_save_ms: u64,
    /// 自学习有未落盘变更
    pub user_dict_dirty: bool,
    /// 【v279】诊断用：上一个 (preedit, 首位候选)。    ///
    /// 用户报「第一次上屏的不是我要的，第二次打首位就对了」。引擎侧探针实测
    /// 同一串连续 5 次首位恒定（`jielun` 5/5「杰伦」、`nihao` 5/5「你好」），
    /// 说明排序本身不随机 ⇒ 现象只能来自**会话/词频状态变化**。
    /// 这里只在「同一个 preedit 的首位变了」时打一行日志，频率极低，
    /// 下次复现时日志里能直接看到前后两个值，不必再靠用户回忆。
    pub last_rank_probe: (String, String),
    /// 【v363】候选版本号：候选列表内容每变一次 +1，随响应下发。
    /// 前端选词时把它带回来，引擎发现不一致就拒绝这次选择 —— 治的是
    /// 「屏幕上还是 nihao 的候选，手指按下去引擎那边已经变成 nie 了」这类错位。
    pub cand_gen: u64,
    /// 上次下发过的候选快照（只用来判断 cand_gen 要不要 +1）
    last_cand_snapshot: Vec<(String, String)>,
    /// 误选降权：上一次选词记录（同一 key 短时间内改选其它词 → 前词判定误选移除）
    pub last_choice_key: String,
    pub last_choice_word: String,
    pub last_choice_ms: u64,
    /// 【联想 v249】上一段上屏的文本（片段）与时刻。
    ///
    /// 用来记「上一段 → 这一段」的搭配历史（`UserDict::seq`）。词库没有句子
    /// 搭配信息，用户自己怎么连着打是唯一能让联想给出「我 → 知道」的来源。
    pub last_commit_text: String,
    pub last_commit_ms: u64,
    /// 【v385】标点智能：中文双引号 `“`/`”` 当前是否处于「已开未合」状态。
    /// 每按一次 `"` 交替输出左右引号；句末标点（。！？）或 Reset 自动合上。
    pub cn_quote_open: bool,
    /// 【v385】同上，单引号 `‘`/`’` 的开合状态。
    pub cn_quote_single_open: bool,
    /// 【v385】离光标最近的正文末尾字符（最多留 16 个），来源 = 本会话上屏的
    /// 文本 + 放行给宿主插入的数字/符号。只用于少量上下文判断（例如数字后的
    /// `.` / `:` 保持半角、时间冒号不该变成全角）。
    pub raw_tail: String,
    /// 【v385】`raw_tail` 最近一次更新的时刻（ms）；过期后不再当上下文用。
    pub raw_tail_ms: u64,
    /// 【v285】内联联想的缓存：上一段上屏文本 -> 它的联想词。
    /// 每敲一个键都重算 `associate()` 是一次全词库扫描，缓存在上屏那一刻算好的结果，
    /// 键入期间直接取，避免热路径变慢。
    pub inline_assoc_for: String,
    pub inline_assoc_list: Vec<String>,
    /// 全角模式（Shift+Space）
    pub full_shape: bool,
    /// 中文标点（默认开；Ctrl+. 切换）
    pub punct_mode: bool,
    /// 【v387】中英之间自动补空格（注册表 `CnEnSpace`，**默认关**）。
    /// 打开后中文后接英文/数字（或反向）会在交界处补一个半角空格；
    /// 用户 2026-12-18 反馈「打完中文接着打英文会凭空多一个空格」，
    /// 所以默认关闭，需要排版习惯的用户自己去设置页开。
    pub cn_en_space: bool,
    /// 繁体输出
    pub trad_mode: bool,
    /// 每页候选数（设置 PageSize，默认 5，3..=9）
    pub page_size: usize,
    /// 【已废弃 v247】曾控制"回车是否选候选"。用户 2026-11-01 定案：
    /// 「回车就是直接输出拼音」，不存在第二种行为，0x0D 不再读本字段。
    /// 字段保留只为协议/注册表兼容（DLL 的 Update 结构里还有它），别再用它分流。
    pub enter_selects: bool,
    /// 候选直翻（QuickTranslate）
    pub quick_translate: bool,
    /// 翻译目标语言（TranslateTargetLang，默认 en）
    pub translate_lang: String,
    /// 0 全拼 1 双拼（2 五笔 / 3 笔画已退役，序号保留空档不复用）
    pub schema: u8,
    /// 双拼方案序号 0 小鹤 1 自然码 2 智能ABC 3 微软 4 搜狗 5 紫光 6 星空
    /// （注册表 DoublePinyinScheme；set_schema/循环切换只翻 schema，不动它）
    pub dp_scheme: i32,
    /// 输入语言（注册表 InputLang）：zh=拼音；ja/ko/ru/ug/bo=多语言转写；
    /// en/fr/de/es=直输（与默认行为一致）
    pub input_lang: String,
    /// 显示层插入的「第 2 个=译文」（仅首页）；选中即上屏译文
    pub pending_translate: Option<String>,
    /// 首页末位才显示的模糊音候选（翻页不含）
    pub fuzzy_tail: Vec<String>,
    /// 【纠错】首页末位显示键序纠错候选（如 shaung→shuang 相邻交换），标注"纠错"
    pub correct_tail: Vec<String>,
    /// 逐字/分段选词时的拼接缓存：选完后若拼成已知词，整词自学习一次学会
    /// （wei mei 连选 唯+美 → 学成 weimei→唯美，而不是只学单字）
    phrase_accum: String,
    phrase_key: String,
    /// 候选高亮下标（方向键/Tab 移动；空格/数字选中）
    pub highlight: usize,
    /// 【联想态】整词上屏后进入：候选窗显示"接下来可能要打的内容"，直到用户打字清空。
    /// 仅作状态标记，防止联想候选被当成普通拼音候选处理（如回车/空格语义）。
    pub association_active: bool,
    /// 【P1 语言模型重排】每会话独立的 chinese-ime-lm 推理器（共享只读模型权重 + 前缀缓存）。
    pub lm_reranker: Option<chinese_ime_lm::Reranker>,
    /// 【准确率统计 20261227】最近一次 P1 重排把哪个词提到了首位（输入码, 词）。
    /// 用户随后选中的正是该词 ⇒ 记为一次「重排采纳」；每次重排评估先清空，防陈旧命中。
    rerank_pending: Option<(String, String)>,
    /// 是否产出联想候选。桌面（TSF）默认开；**游戏通道（sid=0）关**：
    /// 游戏里没有"挑候选"的心智，上屏后候选窗继续挂着联想词，用户按数字想输数字、
    /// 按空格想打空格，却被当成"选联想词" ⇒ 输入框里不断冒出毫不相干的词。
    pub association_enabled: bool,
    /// 句级组合自学习（输入框内容组合）：每上屏一个片段记一笔，遇断句/空闲结算。
    /// 注册表 SentenceLearn=0 可整体关掉（见 dada_engine 的 apply_registry_config）。
    pub sentence: crate::decoder::sentence::SentenceLearner,
    pub sentence_enabled: bool,
    /// 英文补全是否开启（默认开）
    pub en_completion: bool,
    /// 英文模式当前输入的字母（组字 + 候选前缀）
    pub en_input: String,
    /// 中文拼音是否显示在候选窗（默认关＝显示在应用输入框）
    pub preedit_in_candidate: bool,
}

/// 【联想】上屏后候选窗最多展示的联想条数（与安卓 `ASSOCIATION_MAX` 对齐）。
const ASSOC_WINDOW: usize = 12;

/// 【v285 联想内联】组词中额外并进主候选尾部的联想词条数。
///
/// 用户 2026-11-16 定的新方案：**不再在上屏后挂一个"只装联想词"的候选窗**，
/// 那样候选窗会一直占着视线、还要用户按 Ctrl 去收。改为——打字时顺手在候选列表
/// 尾部给几个联想词（带「联」标记，选中即追加），**上屏后候选窗立刻收起**。
const ASSOC_INLINE: usize = 3;
/// 【v289】「当前输入的延伸」占几个位（与 `ASSOC_INLINE` 的上文联想共用第 1 页尾部）。
const ASSOC_EXT: usize = 2;

/// 【联想 v249】两次上屏间隔超过这个时长就不记「搭配」（隔久了不算一句话）。
const SENTENCE_GAP_MS: u64 = 10_000;
/// 【联想 v249】联想态存活时长：与 DLL 侧候选窗「无操作 2 秒收起」对齐。
/// 窗口都收起来了，就不能还按空格选联想词。
const ASSOC_IDLE_MS: u64 = 2000;

impl DesktopSession {
    pub fn new(dec: crate::decoder::session::DecoderSession) -> Self {
        Self::new_shared(std::sync::Arc::new(std::sync::Mutex::new(dec)))
    }

    /// 【外部入口】自己加锁再调内部实现。
    ///
    /// `sentence_*` 的内部实现要求调用方已持有解码器锁（避免 Mutex 重入死锁），
    /// 引擎那边是"外部"调用、手上没有锁，所以给这三个各留一个自锁包装。
    pub fn sentence_push_own(&mut self, text: &str, pinyin: &str, explicit: bool) -> bool {
        let dec_arc = self.dec.clone();
        let mut g = dec_arc.lock().unwrap_or_else(|e| e.into_inner());
        self.sentence_push(&mut g, text, pinyin, explicit)
    }

    pub fn sentence_tick_own(&mut self, now_ms: u64) {
        let dec_arc = self.dec.clone();
        let mut g = dec_arc.lock().unwrap_or_else(|e| e.into_inner());
        self.sentence_tick(&mut g, now_ms)
    }

    pub fn sentence_flush_own(&mut self) {
        let dec_arc = self.dec.clone();
        let mut g = dec_arc.lock().unwrap_or_else(|e| e.into_inner());
        self.sentence_flush(&mut g)
    }

    /// 取「界面/行为配置」快照（不含解码器状态）。
    pub fn ui_snapshot(&self) -> UiSnapshot {
        UiSnapshot {
            page_size: self.page_size,
            enter_selects: self.enter_selects,
            trad_mode: self.trad_mode,
            quick_translate: self.quick_translate,
            translate_lang: self.translate_lang.clone(),
            sentence_enabled: self.sentence_enabled,
            schema: self.schema,
            dp_scheme: self.dp_scheme,
            input_lang: self.input_lang.clone(),
            full_shape: self.full_shape,
            punct_mode: self.punct_mode,
            cn_en_space: self.cn_en_space,
            ascii_mode: self.ascii_mode,
            en_completion: self.en_completion,
            preedit_in_candidate: self.preedit_in_candidate,
        }
    }

    /// 套用配置快照。
    ///
    /// 【为什么不用 apply_registry_config】后者会重建**共享**词库的模糊音索引
    /// （~180ms）和用户词库索引（~140ms）。多会话下每建一个新会话就重建一次
    /// 全量索引 —— 每次首键卡 300ms+，而且是反复重写同一份共享数据。
    /// 新会话只需继承这些**纯字段**配置，解码器状态本来就是共享的。
    pub fn apply_ui_snapshot(&mut self, u: &UiSnapshot) {
        self.page_size = u.page_size;
        self.enter_selects = u.enter_selects;
        self.trad_mode = u.trad_mode;
        self.quick_translate = u.quick_translate;
        self.translate_lang = u.translate_lang.clone();
        self.sentence_enabled = u.sentence_enabled;
        self.schema = u.schema;
        self.dp_scheme = u.dp_scheme;
        self.input_lang = u.input_lang.clone();
        self.full_shape = u.full_shape;
        self.punct_mode = u.punct_mode;
        self.cn_en_space = u.cn_en_space;
        self.ascii_mode = u.ascii_mode;
        self.en_completion = u.en_completion;
        self.preedit_in_candidate = u.preedit_in_candidate;
        if !self.ascii_mode {
            self.en_input.clear();
        }
    }

    /// 取解码器锁（引擎侧便捷入口）。锁只保护共享词库/自学习，
    /// `Engine::handle` 本身已全局串行，这里不会产生额外竞争。
    #[inline]
    pub fn d(&self) -> std::sync::MutexGuard<'_, crate::decoder::session::DecoderSession> {
        self.dec.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 【v349】退格回溯：把拼音缓冲整体设为给定串并重新解码。
    ///
    /// 与「逐字母重放 KeyDown」相比：一次往返、不产生学习副作用、不污染
    /// `note_commit` 的搭配统计。详见 `TsfRequest::SetPreedit` 的说明。
    ///
    /// 缓冲只接受字母（全拼的拼音、双拼的键码都是纯字母）；空格等一律滤掉，
    /// 避免把非键码字符塞进解码器。
    pub fn set_preedit(&mut self, pinyin: &str) -> TsfResponse {
        let dec_arc = self.dec.clone();
        let mut dec_guard = dec_arc.lock().unwrap_or_else(|e| e.into_inner());
        let d = &mut *dec_guard;
        self.pinyin = pinyin
            .chars()
            .filter(|c| c.is_ascii_alphabetic())
            .collect();
        self.page_offset = 0;
        self.highlight = 0;
        self.association_active = false;
        self.last_handled = true;
        if self.multilang_mode() {
            self.redecode_multilang();
        } else {
            self.redecode(d);
        }
        self.build_response_inner(d)
    }

    /// 用**共享**解码器创建会话：各 sid 只独占输入缓冲，词库/自学习只有一份。
    pub fn new_shared(
        dec: std::sync::Arc<std::sync::Mutex<crate::decoder::session::DecoderSession>>,
    ) -> Self {
        Self {
            dec,
            pinyin: String::new(),
            preedit_cache: String::new(),
            last_sylls: Vec::new(),
            last_rem: String::new(),
            last_edit_fix: false,
            last_edit_words: Vec::new(),
            last_en_lit: None,
            ascii_mode: false,
            phrase_active: false,
            phrase_trigger: String::new(),
            candidates: Vec::new(),
            last_full_pinyin: String::new(),
            page_offset: 0,
            last_handled: false,
            pending_commit: None,
            last_save_ms: 0,
            user_dict_dirty: false,
            last_rank_probe: (String::new(), String::new()),
            cand_gen: 0,
            last_cand_snapshot: Vec::new(),
            last_choice_key: String::new(),
            last_choice_word: String::new(),
            last_choice_ms: 0,
            last_commit_text: String::new(),
            last_commit_ms: 0,
            cn_quote_open: false,
            cn_quote_single_open: false,
            raw_tail: String::new(),
            raw_tail_ms: 0,
            inline_assoc_for: String::new(),
            inline_assoc_list: Vec::new(),
            full_shape: false,
            punct_mode: true,
            cn_en_space: false,
            trad_mode: false,
            page_size: 5,
            enter_selects: false,
            quick_translate: true,
            translate_lang: "en".into(),
            schema: 0,
            dp_scheme: 0,
            input_lang: "zh".into(),
            pending_translate: None,
            fuzzy_tail: Vec::new(),
            correct_tail: Vec::new(),
            phrase_accum: String::new(),
            phrase_key: String::new(),
            highlight: 0,
            association_active: false,
            // 【v230】默认**关**。引擎按注册表 `Association` 显式开启（默认 0）。
            // 之前默认 true，结果每个会话一建出来就带联想，连"没配置"也逃不掉。
            association_enabled: false,
            sentence: crate::decoder::sentence::SentenceLearner::new(),
            sentence_enabled: true,
            en_completion: true,
            en_input: String::new(),
            preedit_in_candidate: false,
            lm_reranker: crate::lm_rerank::new_reranker(),
            rerank_pending: None,
        }
    }

    /// 若有未落盘的自学习变更则写盘（组词结束 / 会话销毁时调用，保证不丢词）。
    pub fn flush_user_dict(&mut self) {
        let dec_arc = self.dec.clone();
        let mut dec_guard = dec_arc.lock().unwrap_or_else(|e| e.into_inner());
        let d = &mut *dec_guard;
        if self.user_dict_dirty {
            d.save_user_dict();
            self.user_dict_dirty = false;
        }
    }

    // ---- 句级组合自学习（输入框内容组合）----

    /// 记录一次上屏提交（内部按断句符自动分句）。返回是否学到新东西。
    pub fn sentence_push(&mut self, d: &mut crate::decoder::session::DecoderSession, text: &str, pinyin: &str, explicit: bool) -> bool {
        if !self.sentence_enabled {
            return false;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let learned = self
            .sentence
            .push_commit(text, pinyin, explicit, now, d);
        if learned {
            self.user_dict_dirty = true;
        }
        learned
    }

    pub fn sentence_due(&self, now_ms: u64) -> bool {
        self.sentence_enabled && self.sentence.idle_due(now_ms)
    }

    /// 空闲 tick（daemon 后台线程 1s 一次）：用户打完点鼠标发送/切窗，
    /// 没有 Enter/Reset 也能在空闲 10s 后学到。
    pub fn sentence_tick(&mut self, d: &mut crate::decoder::session::DecoderSession, now_ms: u64) {
        if !self.sentence_enabled {
            return;
        }
        if self.sentence.maybe_flush_step(now_ms, d) {
            self.user_dict_dirty = true;
        }
    }

    /// 立即结算（回车 / Esc / Reset / 退出前）。
    pub fn sentence_flush(&mut self, d: &mut crate::decoder::session::DecoderSession) {
        if !self.sentence_enabled {
            return;
        }
        if self.sentence.flush(d) {
            self.user_dict_dirty = true;
        }
    }

    /// 【v382】五笔（schema 2）解码：`self.pinyin` 是字根码串，候选直接来自码表。
    ///
    /// 与拼音管线彻底隔离：不走 DP、不走整句、不走模糊音、不走英文直输、不进自学习
    /// （五笔候选没有拼音 key 可归位）。候选顺序由 `decode_wubi` 决定：
    /// 精确码最前 → 其余前缀按码长升序 → 同长按词频。
    fn redecode_wubi(&mut self, d: &mut crate::decoder::session::DecoderSession) {
        self.pending_translate = None;
        self.fuzzy_tail.clear();
        self.correct_tail.clear();
        self.phrase_active = false;
        self.phrase_trigger.clear();
        self.last_edit_fix = false;
        self.last_edit_words.clear();
        self.last_en_lit = None;
        self.last_sylls.clear();
        self.last_rem.clear();
        if self.pinyin.is_empty() {
            self.candidates.clear();
            self.page_offset = 0;
            self.highlight = 0;
            self.preedit_cache.clear();
            d.reset();
            return;
        }
        let words = d.input_wubi(&self.pinyin);
        self.candidates = words.into_iter().map(|w| (w, String::new())).collect();
        // 组字区显示字根码（大写更接近五笔输入习惯）
        self.preedit_cache = self.pinyin.to_uppercase();
        self.page_offset = 0;
        self.highlight = 0;
        // 【v382】86 版惯例：四码全码且该码位只有一条候选 → 直接上屏，省一次空格。
        // 码表实测 93032 个四码码位里 71244 个（76.6%）只有一条；有重码的码位
        // （khlg 的中国/跨国/跑车）照旧留给用户选，不抢。
        if self.pinyin.chars().count() >= 4 && self.candidates.len() == 1 {
            let w = self.candidates[0].0.clone();
            log::info!("[Wubi] auto commit: {w}");
            self.pinyin.clear();
            self.preedit_cache.clear();
            self.candidates.clear();
            self.page_offset = 0;
            self.highlight = 0;
            d.reset();
            self.pending_commit = Some(w);
        }
    }

    /// 当前有效拼音串：双拼模式 = 键码展开后的全拼（nihc→nihao），全拼 = 原始缓冲。
    /// DP 分词/整句排序/拼音长度过滤等所有"按拼音长度语义"的路径都必须用它——
    /// 双拼下 self.pinyin 是键码，长度语义全错（nihc 只有 4 键却是 2 音节）。
    fn effective_pinyin(&self, d: &crate::decoder::session::DecoderSession) -> String {
        if self.schema == 1 {
            // 【v248】会话快照取代共享的 `d.last_pinyin`
            let _ = d;
            self.last_sylls.concat()
        } else {
            self.pinyin.replace(' ', "")
        }
    }

    /// 是否处于多语言转写模式（ja 罗马字→假名 / ko 韩文组字 / ru 键位 / ug 拉丁→阿拉伯 /
    /// bo Wylie→藏文）。zh 走拼音；en/fr/de/es 是直输，与默认行为一致故不单列。
    pub fn multilang_mode(&self) -> bool {
        matches!(self.input_lang.as_str(), "ja" | "ko" | "ru" | "ug" | "bo")
    }

    /// 多语言转写解码：把字母缓冲交给 ime-core 的转写器，产出 `|` 分隔候选。
    /// 候选是"假候选"（非词典词），选中直接上屏，不进自学习/不走解码器续打。
    fn redecode_multilang(&mut self) {
        self.pending_translate = None;
        self.fuzzy_tail.clear();
        self.correct_tail.clear();
        self.phrase_active = false;
        self.phrase_trigger.clear();
        let out = crate::decoder::multilang::multilang_input(&self.pinyin, &self.input_lang);
        self.candidates = out
            .split('|')
            .filter(|s| !s.is_empty())
            .map(|s| (s.to_string(), String::new()))
            .collect();
        self.page_offset = 0;
        self.highlight = 0;
    }

    /// 把共享解码器的 `last_pinyin`（刚由本会话的输入产生）固化成会话私有快照。
    /// 只拷四个小字段，不整份 clone `PinyinResult`（里面有几十上百条候选）。
    fn snapshot_result(&mut self, d: &crate::decoder::session::DecoderSession) {
        match &d.last_pinyin {
            Some(r) => {
                self.last_sylls.clone_from(&r.syllables_pinyin);
                self.last_rem.clone_from(&r.remainder);
                self.last_edit_fix = r.edit_fix;
                self.last_edit_words.clone_from(&r.edit_words);
                self.last_en_lit.clone_from(&r.en_literal);
            }
            None => {
                self.last_sylls.clear();
                self.last_rem.clear();
                self.last_edit_fix = false;
                self.last_edit_words.clear();
                self.last_en_lit = None;
            }
        }
    }

    /// 重新解码当前拼音缓冲，刷新候选缓存
    fn redecode(&mut self, d: &mut crate::decoder::session::DecoderSession) {
        // 【v382】五笔（schema 2）：字母串就是字根码，直接查码表，不经过任何拼音管线。
        if self.schema == 2 {
            self.redecode_wubi(d);
            return;
        }
        self.pending_translate = None;
        if self.pinyin.is_empty() {
            self.candidates.clear();
            self.page_offset = 0;
            self.highlight = 0;
            self.phrase_active = false;
        self.phrase_trigger.clear();
            self.last_sylls.clear();
            self.last_rem.clear();
            self.last_edit_fix = false;
            self.last_edit_words.clear();
            self.last_en_lit = None;
            // 必须 reset 解码器：否则 last_pinyin 里仍留着旧 preedit，
            // 退格删空后 build_response 还报 preedit="w"，前端永远清不掉
            d.reset();
            return;
        }
        // 双拼：键码串（每 2 键一音节）按方案展开成全拼再组词；
        // 全拼：键序列本身就是拼音。两条路都落到 dec.last_pinyin。
        if self.schema == 0 {
            // 【v375】先按硬规则归一（jv→ju、nue→nve），长度不变
            let fixed = normalize_full_pinyin(&self.pinyin);
            if fixed != self.pinyin {
                log::info!("[v375] pinyin normalize {:?} -> {:?}", self.pinyin, fixed);
                self.pinyin = fixed;
            }
        }
        if self.schema == 1 {
            d.input_double_pinyin(&self.pinyin);
            self.preedit_cache = d.pinyin_preedit();
        } else {
            d.input_pinyin(&self.pinyin);
            // 解码刚完成 ⇒ d.last_pinyin 此刻确实是本会话的结果，立刻固化成
            // 会话私有缓存，之后任何地方都不再读共享的 last_pinyin。
            self.preedit_cache = d.pinyin_preedit();
        }
        // 【v248】把这次的音节/残串/纠错/英文词锁进本会话（见字段注释）。
        // 不这么做，别的窗口一打字就能改写本窗口的排序与"英文直输"判定。
        self.snapshot_result(d);
        // 长句排序：整句 → 长分词 → 短词 → 单字；模糊音进 fuzzy_tail
        // 双拼的 pinyin 缓冲是键码（如 nihc）不是拼音，DP/整句必须用展开后的音节串
        let raw = self.effective_pinyin(d);
        // 完整单音节输入（xian/tian/jian…）：必须由该音节的单字结果占前排。
        // 无声调拼音同键的两字词（西安/西岸/西案 xi+an、提案 ti+an…）后续仍可露出，
        // 但不能借 DP 钉回、自学习 boost 或整串精确词通道压到单字前面。
        let single_syllable_full =
            self.last_sylls.len() == 1 && self.last_rem.is_empty();
        // 最优切分 DP：nijintian → 你+今天（不是 泥金+天池）
        let (exact_dp, fuzzy) = {
            let segs = crate::decoder::engine::best_cover_segments(&raw, &d.dict);
            let sent = segs.concat();
            let mut e: Vec<String> = Vec::new();
            // 【整句头名不能是"薄证据自学习串"】DP 的整串精确命中短路会把只被选过
            // 1~2 次、静态词库查无此词的串（yekaishi →「叶凯士」）当成整句占住首位，
            // 压过现有词库组合得出的「也 + 开始」。用户 2026-10-17：「词库没有就应该
            // 用现有词去组合，不该给我整出一个垃圾词」。
            // 只在**比较成立**时让位：现有词库能组合出另一个多段结果（≥2 段、含真词）。
            // 全单字拆分的 DP 结果不动——core.dict 稀疏，贪心最长匹配常把冷僻词
            // （泥金/天池）摆在常用字之上，改了反而更差（nijintianchileshenme 回归过）。
            let mut sent_head = sent.clone();
            let junk_head = segs.len() == 1
                && self.last_rem.is_empty()
                && crate::decoder::engine::learned_junk_outranked(
                    &d.dict,
                    &self.last_sylls,
                    &sent,
                    crate::decoder::engine::word_weight_on_key(&d.dict, &raw, &sent),
                );
            if junk_head {
                if let Some((sc, _, _)) =
                    crate::decoder::engine::static_word_composition(&d.dict, &self.last_sylls)
                {
                    sent_head = sc;
                }
            }
            if sent_head.chars().count() >= 2 {
                e.push(sent_head.clone());
            }
            for w in &segs {
                if !e.contains(w) {
                    e.push(w.clone());
                }
            }
            let mut e = e;
            // 兜底：旧 sentence_candidates
            if e.len() < 3 {
                let (e2, f) = crate::decoder::engine::sentence_candidates(&raw, &d.dict);
                if !single_syllable_full {
                    for w in e2 {
                        if !e.contains(&w) {
                            e.push(w);
                        }
                    }
                }
                (e, f)
            } else {
                let (_, f) = crate::decoder::engine::sentence_candidates(&raw, &d.dict);
                (e, f)
            }
        };
        self.fuzzy_tail = fuzzy;
        // 【纠错】精确候选不足时，尝试相邻字母交换(转置)纠错：打字快把 shuang 打成
        // shaung → 交换 a/u 还原。只取能解出词/句的变体，最多 3 个，避免干扰正常输入。
        let mut correct_tail: Vec<String> = Vec::new();
        // 【v374】首键误触：第一个字母按成了隔壁键。
        //
        // 用户 2026-12-06：「有时候打字，第一个按键就按错了，然后导致后边按对的
        // 也不匹配了，直接一堆拼音」。首字符一错，整串从根上就切不出音节，
        // 后面的字母全对也没用 —— 只能靠替换首字符把它救回来。
        //
        // 只试 **QWERTY 邻键**，不试 26 个字母：
        // · 真实误触几乎都是按到旁边的键（b/n、v/c、j/k 这类）；
        // · 26 字母全枚举会把英文误伤成中文（"the" 的 t 换成 s 就成了 she→蛇），
        //   邻键表天然把这种隔得远的替换挡在外面。
        const KEY_NEIGHBORS: &[(u8, &[u8])] = &[
            (b'q', b"wa"),
            (b'w', b"qeasd"),
            (b'e', b"wrsdf"),
            (b'r', b"etdfg"),
            (b't', b"ryfgh"),
            (b'y', b"tughj"),
            (b'u', b"yihjk"),
            (b'i', b"uojkl"),
            (b'o', b"ipkl"),
            (b'p', b"ol"),
            (b'a', b"qwsz"),
            (b's', b"qweadzx"),
            (b'd', b"wersfxc"),
            (b'f', b"ertdgcv"),
            (b'g', b"rtyfhvb"),
            (b'h', b"tyugjbn"),
            (b'j', b"yuihknm"),
            (b'k', b"uiojlm"),
            (b'l', b"iopk"),
            (b'z', b"asx"),
            (b'x', b"zsdc"),
            (b'c', b"xdfv"),
            (b'v', b"cfgb"),
            (b'b', b"vghn"),
            (b'n', b"bhjm"),
            (b'm', b"njk"),
        ];
        // 【v374】纠错一律在「去空格的连写串」上做。
        // `raw` 是带空格的音节串（`bi hao` / `sha ung`），拿它换字母会连空格一起
        // 参与索引：`bihao` 的 b 换成 n 得到 `ni hao`（中间带空格），
        // `split_syllable_count` / `sentence_candidates` 都当它非法 ——
        // 首键纠错因此一次都没生效过（诊断 diag_firstkey 实测）。
        let rb_compact: Vec<u8> = raw
            .bytes()
            .filter(|c| c.is_ascii_alphabetic())
            .collect();
        let rb = rb_compact.as_slice();
        // 这一段**不挂在「候选不足」的条件上**：首键错的串往往还能凑出几个垃圾
        // 主候选（`bihao` → 比好/比/好），`exact_dp.len() < 5` 直接把它挡在门外，
        // 用户就永远看不到本来想打的「你好」。邻键变体绝大多数切不出合法音节，
        // 廉价预筛（~40µs/个）把成本压住，所以可以每个按键都试一遍。
        if rb.len() >= 3 && rb[0].is_ascii_alphabetic() {
            let first = rb[0].to_ascii_lowercase();
            if let Some((_, nbrs)) = KEY_NEIGHBORS.iter().find(|(k, _)| *k == first) {
                // 首键纠错单独给 4ms：它排在最前面，输错首键时正是最需要它的时候，
                // 不能被后面的交换变体把总预算吃光。
                let budget = std::time::Instant::now();
                for &nb in nbrs.iter() {
                    if budget.elapsed().as_millis() >= 4 {
                        break;
                    }
                    let mut v = rb.to_vec();
                    v[0] = nb;
                    let var = String::from_utf8_lossy(&v).into_owned();
                    if crate::decoder::engine::split_syllable_count(&var, &d.dict).is_none() {
                        continue;
                    }
                    let (e2, _) = crate::decoder::engine::sentence_candidates(&var, &d.dict);
                    for w in e2 {
                        if !exact_dp.contains(&w) && !correct_tail.contains(&w) {
                            correct_tail.push(w);
                            if correct_tail.len() >= 2 {
                                break;
                            }
                        }
                    }
                    if correct_tail.len() >= 2 {
                        break;
                    }
                }
            }
        }
        if exact_dp.len() < 5 {
            let mut variants: Vec<(usize, String)> = Vec::new();
            for i in 0..rb.len().saturating_sub(1) {
                if rb[i].is_ascii_alphabetic() && rb[i + 1].is_ascii_alphabetic() {
                    let mut v = rb.to_vec();
                    v.swap(i, i + 1);
                    variants.push((rb.len() - 1 - i, String::from_utf8_lossy(&v).into_owned()));
                }
            }
            variants.sort_by_key(|(dist, _)| *dist);
            // 总预算：一次按键最多在这里花 6ms。纠错是「锦上添花」，宁可少纠一个
            // 也不能让正常打字的每个中间态都被拖住（实测 `jiel` 单变体就要 15ms，
            // 因为 `sentence_candidates` 是整句 DP）。
            let budget = std::time::Instant::now();
            for (_, var) in variants {
                if budget.elapsed().as_millis() >= 6 {
                    break;
                }
                // 只接受能完整切分为合法拼音音节的变体（shaung→shuang 合法，
                // sahung 这类非法音节会被滤掉，避免垃圾纠错候选抢名额）
                //
                // 【v279 性能护栏】先用**便宜**的音节 DP 筛掉绝大多数变体，通过了才
                // 做完整解码。此前对每个变体都跑 `decode_pinyin` + `sentence_candidates`
                // 两遍完整解码 —— 而正常打字的**每一个中间态**都会走到这里
                // （`dong` / `dongh` 这种"完整音节 + 半截"的串，4 个交换变体全部
                // 白烧一遍），实测单次按键因此多花 **16~20ms**，日志里 >=40ms 的
                // 慢请求 57 次几乎全是这一类。预筛成本 ~40µs/变体，两个数量级之差。
                if crate::decoder::engine::split_syllable_count(&var, &d.dict).is_none() {
                    continue;
                }
                let (e2, _) = crate::decoder::engine::sentence_candidates(&var, &d.dict);
                for w in e2 {
                    if !exact_dp.contains(&w) && !correct_tail.contains(&w) {
                        correct_tail.push(w);
                        if correct_tail.len() >= 3 {
                            break;
                        }
                    }
                }
                if correct_tail.len() >= 3 {
                    break;
                }
            }
        }
        // 【准确率方向③】双拼键位纠错：交换/尾键邻键误触/多打一键。
        // 结果只追加到 correct_tail（显示在首页末尾），不覆盖精确首选。
        if self.schema == 1 && correct_tail.len() < 3 && self.pinyin.is_ascii() {
            let scheme = crate::decoder::double_pinyin_data::DoublePinyinScheme::from_i32(self.dp_scheme);
            let budget = std::time::Instant::now();
            for var in crate::decoder::aux_code::double_pinyin_typo_variants(&self.pinyin) {
                if budget.elapsed().as_millis() >= 5 {
                    break;
                }
                let r = crate::decoder::double_pinyin_data::decode_double_pinyin_scheme(
                    &var, scheme, &d.dict,
                );
                for (w, _) in r.candidates.iter().take(2) {
                    if w.chars().count() >= 2
                        && !exact_dp.contains(w)
                        && !correct_tail.contains(w)
                    {
                        correct_tail.push(w.clone());
                        if correct_tail.len() >= 3 {
                            break;
                        }
                    }
                }
                if correct_tail.len() >= 3 {
                    break;
                }
            }
        }
        self.correct_tail = correct_tail;
        let exact = exact_dp;
        let mut cands: Vec<(String, String)> = Vec::new();
        for w in exact {
            let c = d
                .dict
                .word_to_pinyin
                .get(&w)
                .map(|v| v.0.clone())
                .unwrap_or_default();
            cands.push((w, c));
        }
        // DP 原序（整句→长分词→短词）必须最终钉在最前，防止后续按
        // match_len/自学习重排时被「字数×3」的 decode 组合挤下去。
        let dp_list: Vec<(String, String)> = cands.clone();
        // 整串精确命中词库词：全部露出（含低频词如 唯美 294），选中一次即可学会
        // 完整单音节输入不在这里提前塞多字同键词：单字候选由 decode_pinyin 垫前，
        // 同键拆分两字词（西安/西案/提案…）随解码列表排在单字之后。
        if !single_syllable_full {
            if let Some(list) = d.dict.word_by_pinyin.get(&raw) {
                let mut extra: Vec<(String, String)> = Vec::new();
                for (wi, _) in list.iter().take(16) {
                    let w = d.dict.word_pool.get(*wi as usize).cloned().unwrap_or_default();
                    if w.is_empty() || cands.iter().any(|(x, _)| x == &w) {
                        continue;
                    }
                    // raw 是用户当时的缓冲串（打到一半也算），读音不符的脏词条不露出
                    if !d.dict.pinyin_key_plausible(&w, &raw) {
                        continue;
                    }
                    let c = d
                        .dict
                        .word_to_pinyin
                        .get(&w)
                        .map(|v| v.0.clone())
                        .unwrap_or_default();
                    extra.push((w, c));
                }
                cands.extend(extra);
            }
        }
        // 补足 decode 原列表里还没出现的（保持可选）
        for c in d.pinyin_candidates_with_comments() {
            if !cands.iter().any(|(x, _)| x == &c.0) {
                cands.push(c);
            }
        }
        // 按「词拼音与输入的前缀匹配长度」降序：zuguo→祖国(5) 优先 zugu→阻固(4)
        // 简拼（wm）按音节首字母序列匹配；无拼音词不再拿「字数×3」压过简拼。
        // （打错拼音的纠错候选不靠这里排位：它读音与输入本就不同，`match_len` 只能算 0，
        //   放到后面会被单字淹没 —— 改在候选定稿前用 `edit_words` 强制置顶，见下文。）
        {
            let raw2 = self.effective_pinyin(d);
            // 【v242】`effective_pinyin` 是**带空格**的音节串（`ti me` / `de si gn`），
            // 而英文直输回显的候选是连写的原串（`time` / `design`）。比较前必须去空格，
            // 否则永远比不等 —— 实测 `time` 的原串因此停在「题么」后面第 2 位。
            let raw_exact: String = raw2.chars().filter(|c| !c.is_whitespace()).collect();
            // 单条读音（或整词按空格分音节）与输入串的匹配置信度：
            // 全拼共同前缀长度优先；其次完整首字母串匹配。
            let reading_match_len = |s: &str| -> usize {
                let k: String = s.chars().filter(|c| !c.is_whitespace()).collect();
                if k.is_empty() {
                    return 0;
                }
                let mut n = 0usize;
                for i in 1..=k.len().min(raw2.len()) {
                    if raw2.starts_with(&k[..i]) {
                        n = i;
                    } else {
                        break;
                    }
                }
                if n > 0 {
                    return n;
                }
                // 简拼：每音节首字母序列（women→wm）与输入互相前缀则算命中
                let firsts: String = s
                    .split_whitespace()
                    .filter(|p| !p.is_empty())
                    .map(|p| p.chars().next().unwrap_or(' '))
                    .collect();
                if firsts == raw2 {
                    return raw2.len() * 20 + 10;
                }
                if firsts.starts_with(&raw2) || raw2.starts_with(&firsts) {
                    return raw2.len() * 10;
                }
                0
            };
            let match_len = |w: &str| -> usize {
                // 多音字（行=xing/hang）：按【所有读音里与输入最合的那个】算匹配度。
                // 旧实现只读 word_to_pinyin 里的单一读音（行=xing），打 hang 时
                // 行 match_len=0，被航/杭/绗/夯等字压到很后甚至消失。
                if w.chars().count() == 1 {
                    let readings = d.dict.syllable_readings_of(w);
                    if !readings.is_empty() {
                        return readings
                            .iter()
                            .map(|r| reading_match_len(r))
                            .max()
                            .unwrap_or(0);
                    }
                }
                let Some(v) = d.dict.word_to_pinyin.get(w) else {
                    return 0;
                };
                reading_match_len(&v.0)
            };
            // 【v248】匹配档次：**读音与输入完全对得上**的排前面。
            //
            // 用户 2026-11-01 报障：「`da` 有时候第一个是 到。首位候选只能是和输入
            // 高度匹配的项，联想的必须放后边啊。」
            //
            // 根因：旧的排序只按「读音与输入的共同前缀**字母数**」+ 词频，而
            //   大(da) 与 到(dao) 的共同前缀都是 "da" = 2 个字母，同分；
            //   于是一个"输入音节只打了一半、靠词频猜后半截"的 到 就凭 1e9 级词频
            //   压过了读音恰好就是 `da` 的 大/打/达。（诊断实测 `da` 首位=到、
            //   第 2 位还是 到 的英文直译 `reach`。）
            //
            // 现在先分档再看字母数：
            //   0 = 词的读音**恰好**是输入（大 da / 打 da / 知道 zhi dao）
            //   1 = 词的读音以输入的音节序列开头（大家 da jia，输入已完整吃掉前面的音节）
            //   2 = 读音对不齐音节边界（到 dao，输入 da 只打在音节内部）
            //   3 = 词库里没有读音
            // 输入尾部还有半截音节时（`zho` 想打 zhong）不分档 —— 那时"半截拼音猜
            // 完整音节"本身就是正常行为（中/重/种 必须在前），不能拿它降权。
            let in_sylls: Vec<String> = self.last_sylls.clone();
            let in_rem = self.last_rem.clone();
            let tier_of = |w: &str| -> u8 {
                if in_sylls.is_empty() || !in_rem.is_empty() {
                    return 0;
                }
                // 多音字按全部读音判档：打 hang 时「行」有 hang 读音，应与航/杭同档 0，
                // 不能因为 word_to_pinyin 只存了首选读音 xing 被降成 2 档沉底。
                if w.chars().count() == 1 {
                    let readings = d.dict.syllable_readings_of(w);
                    if !readings.is_empty() {
                        let first_ok = readings.iter().any(|r| r == &in_sylls[0]);
                        return if first_ok {
                            if in_sylls.len() == 1 { 0 } else { 1 }
                        } else {
                            2
                        };
                    }
                }
                let Some(v) = d.dict.word_to_pinyin.get(w) else {
                    return 3;
                };
                // 逐个音节比，不建临时 Vec（单键 z 有近千候选，避免近千次小分配）
                let mut it = v.0.split_whitespace();
                for s in in_sylls.iter() {
                    if it.next() != Some(s.as_str()) {
                        return 2;
                    }
                }
                if it.next().is_none() {
                    0
                } else {
                    1
                }
            };
            let tiers: std::collections::HashMap<String, u8> = cands
                .iter()
                .map(|(w, _)| (w.clone(), tier_of(w)))
                .collect();
            // 单音节完整输入时，多音字按【本次读音】的 char_by_syll 词频参与排序，
            // 并叠加多音字温和加成；否则 hang 的「行」会拿 xing 的封顶词频压过「航」，
            // 或拿不到对应读音的词频。
            let single_syll = if in_sylls.len() == 1 && in_rem.is_empty() {
                Some(in_sylls[0].as_str())
            } else {
                None
            };
            let weights: std::collections::HashMap<String, u64> = cands
                .iter()
                .map(|(w, _)| {
                    let base = if w.chars().count() == 1 {
                        single_syll
                            .and_then(|s| {
                                w.chars()
                                    .next()
                                    .and_then(|ch| d.dict.char_weight_in_syllable(ch, s))
                            })
                            .or_else(|| d.dict.word_to_pinyin.get(w).map(|v| v.1))
                            .unwrap_or(0)
                    } else {
                        d.dict.word_to_pinyin.get(w).map(|v| v.1).unwrap_or(0)
                    };
                    (w.clone(), d.dict.char_rank_weight(w, base))
                })
                .collect();
            let weight_of = |w: &str| -> u64 { weights.get(w).copied().unwrap_or(0) };
            // 【v322】简拼（nzbc/wm/wh 这类没有完整音节、只剩残串的输入）必须让
            // **词库里真有的整词**压过 assoc 拼出来的伪整词。
            //
            // 症状：打 nzbc 候选是「1 你这不出 2 你真不错」——`你真不错` 在
            // custom_core_extra.dict.yaml 里有（词频 7000），`你这不出` 是 assoc
            // 用「你这/不出」拼出来的，词库查无此词。引擎 `initials_candidates`
            // 已经把真词钉到 MAX/2+1e6，可**这一层排序把分数丢掉了**（只看
            // tier/match_len/weight），伪整词和真词 match_len 都是 0，谁先插进来谁在前。
            //
            // 只在简拼态加这条：正常拼音/整句时，词库外的自学习词、英文串也会出现，
            // 全局按「是否入库」排序会把它们压到单字后面，属于另一类回归。
            let initials_mode = in_sylls.is_empty() && !in_rem.is_empty();
            let in_dict = |w: &str| -> u8 {
                if d.dict.word_to_pinyin.contains_key(w) {
                    1
                } else {
                    0
                }
            };
            let tier = |w: &str| -> u8 { tiers.get(w).copied().unwrap_or(3) };
            // 【v327】"候选首字声母"：直接查 `word_to_pinyin` 里单字的读音首字母
            // （每个汉字都有单字读音条目，O(1)，不必扫 `char_by_syll` 建表——
            // 那会在每次按键都做上万次插入，输入法不能这么花时间）。
            let raw_lead = in_rem.chars().next();
            let head_init = |w: &str| -> u8 {
                let Some(first) = w.chars().next() else {
                    return 0;
                };
                let Some(lead) = raw_lead else { return 0 };
                let key = first.to_string();
                if w.chars().count() == 1 {
                    let readings = d.dict.syllable_readings_of(w);
                    if !readings.is_empty() {
                        return u8::from(readings.iter().any(|r| r.starts_with(lead)));
                    }
                }
                match d.dict.word_to_pinyin.get(&key) {
                    Some((sp, _)) => {
                        let reading: String =
                            sp.chars().filter(|c| !c.is_whitespace()).collect();
                        u8::from(reading.starts_with(lead))
                    }
                    // 查不到读音（英文串、生僻字）：不做惩罚，避免误伤 design 之类
                    None => 1,
                }
            };
            cands.sort_by(|a, b| {
                // 【v242】与原串**完全相同**的那条永远第一。
                //
                // 为什么必须单独加这一条：上面的 `match_len` 算的是「词库中文词的拼音
                // 与输入串的前缀匹配长度」，英文串在 `word_to_pinyin` 里根本查不到 ⇒
                // 恒为 0 分。于是用户打英文 `design` 时，「的死」(`de si`，前缀 4 分)
                // 把真正想要的 `design` 压到后面；`android` 被「案」(`an`，2 分) 压；
                // `chrome`/`world` 同理。用户报障原话：「打英文出来全是中文」。
                //
                // 安全性：候选里能和输入串一字不差的，只可能是引擎主动回显的原串
                //（中文候选不会等于 ASCII 输入串）。打错拼音的纠错不靠这里排位 ——
                // 它在下面用 `edit_words` 强制置顶，会覆盖本条的结论。
                (b.0.as_str() == raw_exact.as_str())
                    .cmp(&(a.0.as_str() == raw_exact.as_str()))
                    .then_with(|| tier(&a.0).cmp(&tier(&b.0)))
                    // 【v327】先看"到底吃掉了输入多少个字母"，再看"是否在词库里"。
                    //
                    // 用户真机报障（截图 `mssha`）：组字区完整显示 `mssha`，候选却是
                    // 还/哈/好/行/还是/还有 —— 全是 `ha` 系的字，前面的 `mss` 一个字母
                    // 都没参与匹配（他描述为"单字母后边继续拼音会被吞"）。
                    // 根因：v322 为了修 `nzbc`（你真不错 vs assoc 伪词 你这不出）加的
                    // 「简拼态词库真词优先」档，排在 match_len **之前** —— 于是只要
                    // `ha` 的字在词库里就赢，哪怕它只对上了输入的最后两个字母。
                    // 移到 match_len 之后：`秘书杀`(mi shu sha → 与 mssha 共同前缀 "m")
                    // 先赢过 `还`(hai，共同前缀 0)；而 nzbc 场景两个候选 match_len 相同，
                    // 仍然由 in_dict 决定真词优先，回归不破。
                    .then_with(|| match_len(&b.0).cmp(&match_len(&a.0)))
                    // 【v327·第二刀】简拼态：候选**首字的声母**必须和输入串首字母对得上。
                    //
                    // 上面那条 match_len 救不了 mssha 里的「美术啥」——它是 assoc 拼出来的
                    // 组合，`word_to_pinyin` 查不到，match_len 恒为 0，于是又和「还」(hai，
                    // 0 分) 打平，紧接着被 in_dict 那一档按"在词库里"判给「还」。
                    // 用户看到的正是这个：打 `mssha`，`mss` 白打了，只剩 ha 系候选。
                    //
                    // 判据很朴素：简拼串的第一个字母就是首字声母。`还`(h) 对不上输入首字母
                    // `m` ⇒ 降级；`美术啥`(m) 对得上 ⇒ 留下。非简拼态（有已解析音节）不启用，
                    // duoge/duogejian 等排序完全不受影响。
                    .then_with(|| {
                        if initials_mode {
                            head_init(&b.0).cmp(&head_init(&a.0))
                        } else {
                            std::cmp::Ordering::Equal
                        }
                    })
                    .then_with(|| {
                        if initials_mode {
                            in_dict(&b.0).cmp(&in_dict(&a.0))
                        } else {
                            std::cmp::Ordering::Equal
                        }
                    })
                    .then_with(|| weight_of(&b.0).cmp(&weight_of(&a.0)))
            });
        }
        // 尾部半截候选在 DP 置顶之后插入（见文末）
        self.candidates = cands;

        // 丢掉拼音明显长于输入的生僻组合（知道亮/知道鹭 等）。
        // 简拼（wm/wh，pylen≤4）时整词拼音必然更长（women=5），不得按 pylen+1 误杀。
        {
            let pylen = self.effective_pinyin(d).len();
            let max_py = if pylen <= 4 { pylen * 3 } else { pylen + 1 };
            // 【单字读音前缀豁免】多音字长读音曾是单键候选的隐形杀手：
            // 「了」有 le/liao 两读，word_to_pinyin 一旦是 "liao"（4 字母），单键 l
            // （max_py=3）就把它当"拼音长于输入"删掉——可输入 "l" 本就是 "liao"
            // 的前缀，是合法候选。x→行(xing)/星(xing)/小(xiao)、h→行(hang)/
            // 还(hai) 等同理。只豁免单字（读音以输入开头 = 前缀候选语义），
            // 多字词仍按原长度规则，「知道亮」这类照杀。
            let input = self.effective_pinyin(d);
            self.candidates.retain(|(w, _)| {
                if w.chars().count() == 1 {
                    // 多音字任一读音符合输入都保留（如 ha 下的「行」hang，
                    // 旧实现只看 word_to_pinyin 的 xing，长度 4 > max_py=3 被误删）。
                    let readings = d.dict.syllable_readings_of(w);
                    if readings.iter().any(|r| {
                        r.starts_with(&input) || input.starts_with(r.as_str())
                    }) {
                        return true;
                    }
                    if let Some((sp, _)) = d.dict.word_to_pinyin.get(w) {
                        let reading: String =
                            sp.chars().filter(|c| !c.is_whitespace()).collect();
                        if reading.starts_with(&input) {
                            return true;
                        }
                    }
                }
                let n = d
                    .dict
                    .word_to_pinyin
                    .get(w)
                    .map(|v| {
                        let s: &str = &v.0;
                        s.chars().filter(|c| !c.is_whitespace()).count()
                    });
                match n {
                    Some(n) => n <= max_py,
                    None => w.chars().count() * 2 <= pylen + 4,
                }
            });
        }
        // 按「覆盖的拼音长度」重排：zhidaol 时 知道了(8) > 知道(6) > 治达(5)
        {
            let py = self.effective_pinyin(d);
            let cov = |w: &str| -> usize {
                let p = d.dict.word_to_pinyin.get(w).map(|v| {
                    let s: &str = &v.0;
                    s.chars().filter(|c| !c.is_whitespace()).count()
                });
                match p {
                    Some(n) if n > 0 => n.min(py.len()),
                    _ => w.chars().count() * 2,
                }
            };
            // 词长（音节覆盖）优先，同长度保持原相对顺序
            let scored: Vec<(usize, usize, (String, String))> = self
                .candidates
                .drain(..)
                .enumerate()
                .map(|(i, c)| (cov(&c.0), i, c))
                .collect();
            // 不再按覆盖长度重排：会打乱「整句→长分词」顺序
            self.candidates = scored.into_iter().map(|(_, _, c)| c).collect();
        }
        // 自学习：同一拼音下，选中次数最高的词排最前（覆盖长度只作次级）
        {
            let raw = self.pinyin.replace(' ', "");
            // (学习键, 该键下的词→次数)。带上键是为了逐条校验「词的读音 ↔ 键」：
            // 旧版把"打到一半的选择"记在残键上（`P nengbun 能不不能`，真读音
            // nengbubuneng），下面的"互为前缀即收"会把这种脏词条请进 boosted 插到首位
            // （用户：打 nengbun 首位永远是多了个「不」的能不不能）。
            let mut maps: Vec<(String, &std::collections::HashMap<String, u64>)> = Vec::new();
            if let Some(m) = d.user_dict.pinyin.get(&self.pinyin) {
                maps.push((self.pinyin.clone(), m));
            }
            if raw != self.pinyin {
                if let Some(m) = d.user_dict.pinyin.get(&raw) {
                    maps.push((raw.clone(), m));
                }
            }
            // 前缀键（zhidao→zhidaol）也要吃到；单键 l 必须吃到 le→了(52)，
            // 否则真实次数被埋，和其它 l* 候选一样只拿前缀分
            if raw.len() >= 3 {
                for i in (3..raw.len()).rev() {
                    if let Some(m) = d.user_dict.pinyin.get(&raw[..i]) {
                        maps.push((raw[..i].to_string(), m));
                    }
                }
            }
            // 所有与输入互为前缀的学习键：l ↔ le/lai/…，weimei ↔ wei
            for (k, m) in d.user_dict.pinyin.iter() {
                if k.starts_with(raw.as_str()) || raw.starts_with(k.as_str()) {
                    maps.push((k.clone(), m));
                }
            }
            // 【单键自学习排序修复】必须让「精确键」的学习压过「仅前缀相关」的学习。
            //
            // 现象：打单键 d 时，上面的循环会把**所有以 "d" 开头的学习键**（d / de / dou …）
            // 全收进 maps 再取 max，于是
            //     都（学自 "dou"，133 次）盖过 的（学自精确键 "d"，81 次）→ 首位永远是 都；
            //     打 l 时同理（好在 了 的次数更高，所以看起来"正常"）。
            // 用户视角就是「我明明打了几十次 的，首位却一直是 都」。
            //
            // 修法：精确键命中时额外加大常数，使其必然高于任何"仅前缀相关"的项；
            // 精确键没有记录时，仍退回原有的前缀 max 语义（多音节输入如 zhidaol 依赖它）。
            let exact_map = d.user_dict.pinyin.get(&raw);
            // 【首键卡顿】旧写法对每个候选遍历全部 maps 再逐键 plausible()：
            // 单键 z 有 963 候选 × 788 个 z* 学习键 ≈ 76 万次（每次分配音节表），
            // 实测首键 380ms、zh 214ms，直接顶穿 TSF 的 200ms 超时吞键。
            // 反过来只扫一遍 maps 里的词条，先按候选集过滤，再做读音校验；
            // 与「候选 × 键」结果等价，开销降到「学习词条数」。
            let cand_set: std::collections::HashSet<&str> =
                self.candidates.iter().map(|(w, _)| w.as_str()).collect();
            let mut learned: std::collections::HashMap<String, u64> =
                std::collections::HashMap::new();
            let plausible = |w: &str, k: &str| d.dict.pinyin_key_plausible(w, k);
            for (k, m) in &maps {
                for (w, cnt) in m.iter() {
                    if !cand_set.contains(w.as_str()) || !plausible(w, k) {
                        continue;
                    }
                    let e = learned.entry(w.clone()).or_insert(0);
                    if *cnt > *e {
                        *e = *cnt;
                    }
                }
            }
            if let Some(m) = exact_map {
                for (w, cnt) in m.iter() {
                    if !cand_set.contains(w.as_str()) || !plausible(w, &raw) {
                        continue;
                    }
                    let e = learned.entry(w.clone()).or_insert(0);
                    *e = (*e).max(cnt.saturating_add(EXACT_LEARN_PRIORITY));
                }
            }
            let user_score = |w: &str| -> u64 {
                let mut s = learned.get(w).copied().unwrap_or(0);
                // 词的拼音是当前输入前缀也算（women 词 → womenzuguo）
                if s == 0 {
                    if w.chars().count() == 1
                        && d.dict.syllable_readings_of(w).iter().any(|r| {
                            raw.starts_with(r.as_str()) || r.starts_with(raw.as_str())
                        })
                    {
                        // 多音字按任一读音命中当前输入都算前缀候选，不能只看 word_to_pinyin
                        // 的首选读音（否则 hang 下的「行」xing 拿不到 s=1，被其它单字提权挤后）。
                        s = 1;
                    } else if let Some(v) = d.dict.word_to_pinyin.get(w) {
                        let py: &str = &v.0;
                        let key: String = py.chars().filter(|c| !c.is_whitespace()).collect();
                        if raw.starts_with(&key) || key.starts_with(&raw) {
                            s = 1;
                        } else {
                            // 简拼：women 的首字母 wm 命中输入 wm
                            let firsts: String = py
                                .split_whitespace()
                                .filter(|p| !p.is_empty())
                                .map(|p| p.chars().next().unwrap_or(' '))
                                .collect();
                            if firsts == raw || firsts.starts_with(&raw) {
                                s = 1;
                            }
                        }
                    }
                }
                s
            };
            // 自学习：仅把选过的词插到最前，不按覆盖长度重排（会破坏整句顺序）
            // 提权闸门用的音节切分：只在整串无残键时参与比较
            let mut boosted: Vec<(String, String)> = Vec::new();
            // 【v248】改读会话快照（原来读共享的 d.last_pinyin）
            let boost_sylls: Vec<String> = if self.last_rem.is_empty() {
                self.last_sylls.clone()
            } else {
                Vec::new()
            };
            for c in self.candidates.iter() {
                // 薄证据（选过 <3 次）+ 静态词库查无此词 + 现有词库能把它组合成另一个
                // 多段结果（叶凯士 → 也+开始）时不参与提权：它留在候选里（整串曝光层
                // 给得出），但不许把现有词组合挤下首位；选满 3 次自动转正。
                // 组合不出多段结果的（唯美 只能盖出冷僻单词 微没）不提权。
                if user_score(&c.0) == 0 {
                    continue;
                }
                // 完整单音节输入：只允许该音节的单字按学习次数提权，
                // 同键拆分的两字词（西安/西案）不能靠学习次数越过单字。
                if single_syllable_full && c.0.chars().count() > 1 {
                    continue;
                }
                let wwt = crate::decoder::engine::word_weight_on_key(&d.dict, &raw, &c.0);
                if !crate::decoder::engine::learned_junk_outranked(
                    &d.dict,
                    &boost_sylls,
                    &c.0,
                    wwt,
                ) {
                    boosted.push(c.clone());
                }
            }
            // 【临时诊断】单键/双键输入时打印自学习分数，定位「引擎与库层诊断不一致」的原因。
            // 用 log::info!（进引擎日志文件），不用 println!（println 不进日志）。
            if (raw == "l" || raw == "d") && boost_log_ok() {
                let has_exact = d.user_dict.pinyin.contains_key(&raw);
                let nmap = maps.len();
                let top: Vec<String> = self
                    .candidates
                    .iter()
                    .take(6)
                    .map(|(w, _)| format!("{w}={}", user_score(w)))
                    .collect();
                log::info!(
                    "[boost] pinyin={:?} raw={:?} 精确键存在={} maps数={} 候选分数: {}",
                    self.pinyin,
                    raw,
                    has_exact,
                    nmap,
                    top.join("  ")
                );
            }
            boosted.sort_by(|a, b| user_score(&a.0).cmp(&user_score(&b.0)).reverse());
            if (raw == "l" || raw == "d") && boost_log_ok() {
                let bs: Vec<String> = boosted
                    .iter()
                    .take(6)
                    .map(|(w, _)| format!("{w}={}", user_score(w)))
                    .collect();
                log::info!("[boost]   boosted(降序,截断前)={}", bs.join("  "));
            }
            boosted.truncate(3);
            // 整句候选在首位时，自学习只插到其后，不抢「我们祖国真伟大」
            let mut at = 0usize;
            if let Some((w0, _)) = self.candidates.first() {
                if w0.chars().count() >= 4 {
                    at = 1;
                }
            }
            for item in boosted.into_iter().rev() {
                self.candidates.retain(|(x, _)| x != &item.0);
                // retain 可能把首位自己删掉（boosted 就是首位时），此时 at=1 会越界；
                // 夹到当前长度，保证永不 panic。
                let at = at.min(self.candidates.len());
                self.candidates.insert(at, item);
            }

        }
        // DP 序钉回最前：整句 → 各分词。
        // 仅当含多字词/整句时才钉；单键 l 的 DP 产物是前缀单字，钉顶会把
        // 自学习「了」又挤下去（表现为选了很多次排名不动）。
        if dp_list.iter().any(|(w, _)| w.chars().count() >= 2) {
            // 【v325】钉回 DP 之前先看自学习分数。
            //
            // 用户报障：「打了很多次 继续，但打 jix 首位是 机械」。
            // jix = 音节 ji + 单字母残键 x。引擎侧 `diag_wt` 给的候选里
            // `继续`（自学习 504 次）就在首位，可这一层 DP 钉回是**在自学习 boost 之后**
            // 做的，DP 的 `机械` 直接插回 index 0，把 boost 结果整个盖掉。
            //
            // 现在按自学习分数决定落点：只越过高分自学习词，分数相同的仍按 DP 原序。
            let learn_of = |w: &str| -> u64 {
                let key = d
                    .dict
                    .word_to_pinyin
                    .get(w)
                    .map(|v| v.0.chars().filter(|c| !c.is_whitespace()).collect::<String>())
                    .or_else(|| {
                        d.user_dict
                            .pinyin_spaced
                            .get(w)
                            .map(|s| s.chars().filter(|c| !c.is_whitespace()).collect::<String>())
                    });
                key.and_then(|k| {
                    d.user_dict
                        .pinyin
                        .get(&k)
                        .and_then(|m| m.get(w).copied())
                })
                .unwrap_or(0)
            };
            // 只钉多字/整句 DP 项：单字顺序已经过上面的匹配/多音字权重排序，
            // 这里再按 dp_list 原序钉一遍会把「行(hang)」重新压到「杭/绗」后面。
            let mut dp_pos = 0usize;
            for item in dp_list.iter() {
                if item.0.chars().count() < 2 {
                    continue;
                }
                self.candidates.retain(|(x, _)| x != &item.0);
                let pos = if self.last_rem.is_empty() {
                    // 完整音节输入：保持原语义（DP 顺序直接钉最前）。
                    dp_pos
                } else {
                    // 带残键（jix/wom）：别让静态 DP 词越过高分自学习词。
                    let own = learn_of(&item.0);
                    self.candidates
                        .iter()
                        .take_while(|(w, _)| learn_of(w) > own)
                        .count()
                };
                let pos = pos.min(self.candidates.len());
                self.candidates.insert(pos, item.clone());
                dp_pos += 1;
            }
        }
        // 尾部半截（wom→m）：仅当存在未完成音节时补 men/ma/… 的高频字（们/吗），
        // 插在首选之后。完整拼音（jintian）不得再塞 恩/那。
        {
            if !self.last_rem.is_empty() {
                let rem = self.last_rem.clone();
                self.insert_tail_candidates(d, &rem);
            }
        }
        if std::env::var_os("DADA_BOOST_DEBUG").is_some() && !self.pinyin.is_empty() && self.pinyin.replace(' ', "").chars().count() <= 2 {
            let fin: Vec<String> = self.candidates.iter().take(6).map(|(w, _)| w.clone()).collect();
            log::info!("[boost]   最终前6={}", fin.join(" "));
        }
        // 【音节序·候选左到右】出屏前顺序归一 —— 保证「优先显示第一个分词的结果」。
        //
        // 为什么必须放在最后：候选来自多个来源（`decode_pinyin` 的分层、
        // `best_cover_segments` 的 DP 分词、整串词、自学习 boost、DP 序钉回、
        // 尾部补字），**每一步都按各自的权重/规则重排**，音节序必然被打乱。
        // 实测 pianyi：第二音节 yi 的 应/硬/音/引/一/以 跑到第一音节 pian 的
        // 片/骗/偏/篇 之前（用户报「候选不优先显示第一个分词的结果」）。
        // 三点探针证据：赋值后列表干净（词→pian 字），boost/DP 钉回后即被污染。
        //
        // 归一规则（只改**显示顺序**，不动任何过滤/权重/去重语义）：
        //   · 多字词候选：保持原有相对顺序，统一置前（DP 已把整句/长分词钉最前）；
        //   · 单字候选  ：按输入的音节先后分组（第一音节全部 → 第二音节 → …），
        //                组内保持原相对顺序；
        //   · 不属于任何音节的单字（模糊/前缀产生，如 ying→应/硬）：置于最后。
        // 仅当**已切分出 ≥2 个完整音节**时启用：单音节/单键输入（d/l/w）的字序
        // 由自学习排序决定（的/了/我 必须在首位），这里绝不能干预。
        {
            let sylls: Vec<String> = self.last_sylls.clone();
            if sylls.len() >= 2 {
                // 单字 → 所属音节序号；多字词 / 无归属单字返回 None
                let rank = |w: &str| -> Option<usize> {
                    let mut it = w.chars();
                    let ch = it.next()?;
                    if it.next().is_some() {
                        return None; // 多字词
                    }
                    sylls.iter().position(|sy| {
                        d
                            .dict
                            .char_by_syll
                            .get(sy)
                            .map_or(false, |cs| {
                                cs.iter().any(|(c, _)| c.chars().eq(std::iter::once(ch)))
                            })
                    })
                };
                let mut words: Vec<(String, String)> = Vec::new();
                let mut grouped: Vec<(usize, usize, (String, String))> = Vec::new();
                let mut orphan: Vec<(String, String)> = Vec::new();
                for (i, item) in self.candidates.drain(..).enumerate() {
                    match rank(&item.0) {
                        Some(k) => grouped.push((k, i, item)),
                        None => {
                            if item.0.chars().count() == 1 {
                                orphan.push(item)
                            } else {
                                words.push(item)
                            }
                        }
                    }
                }
                grouped.sort_by_key(|(k, i, _)| (*k, *i));
                // 【v326】每个音节先露 2 个字，再轮到下一个音节 —— 然后才是"每个音节剩下的"。
                //
                // 用户报障：「打多个键，一开始词库没这个组合，只有多个，轮到 jian 时
                // 需要我翻页找」。上面的纯分组把第一音节的高频字（多/夺/躲/朵/度/垜/
                // 舵/跺/堕…）全部堆在第一页，第二、第三音节的「个 / 见」要翻页才看得到
                // —— 用户打多音节词时反而选不到后面音节的字。
                //
                // 保留「第一音节优先」（pianyi 的老要求：片/骗/偏 要在 应/硬 前面），
                // 只把每音节的**前 2 个**做两轮铺开：第一轮每音节第 1 个（多、个、见），
                // 第二轮每音节第 2 个（夺、各、件），其余按原音节序接在后面。
                let mut pass1: Vec<(usize, usize, (String, String))> = Vec::new();
                let mut pass2: Vec<(usize, usize, (String, String))> = Vec::new();
                let mut rest: Vec<(usize, usize, (String, String))> = Vec::new();
                // 每音节已放出的个数（音节序只有 ≤ 十来个，用 Vec 比 HashMap 划算）
                let mut seen_cnt: Vec<usize> = vec![0; sylls.len()];
                for (k, i, item) in grouped.into_iter() {
                    let c = seen_cnt.get_mut(k).map(|x| {
                        let v = *x;
                        *x += 1;
                        v
                    }).unwrap_or(2);
                    match c {
                        0 => pass1.push((k, i, item)),
                        1 => pass2.push((k, i, item)),
                        _ => rest.push((k, i, item)),
                    }
                }
                let mut o: Vec<(String, String)> = Vec::with_capacity(
                    words.len() + pass1.len() + pass2.len() + rest.len() + orphan.len(),
                );
                o.extend(words);
                o.extend(pass1.into_iter().map(|(_, _, x)| x));
                o.extend(pass2.into_iter().map(|(_, _, x)| x));
                o.extend(rest.into_iter().map(|(_, _, x)| x));
                o.extend(orphan);
                self.candidates = o;
            }
        }
        // 【v240】打错拼音：引擎纠错出的中文词**强制置顶**。
        //
        // 为什么必须在这里再顶一次：上面几段重排（match_len 前缀匹配、音节归属分组、
        // 自学习 boost）都是按"词读音与输入的关系"排序，而纠错词的读音天生与输入
        // 不匹配（`xuiianjukumulu` 纠成 `xu bian ju ku mu lu`）—— 引擎侧置顶后，
        // 到了这一层照样被单字淹没（v240 实测首位变回「需」）。
        // 用户诉求原话：「这种打错的拼音，应该按照能匹配到的来匹配，自动去适应离错误
        // 最小的结果」—— 所以纠错词就是这时候最该被看到的候选。
        if self.last_edit_fix {
            let ew = self.last_edit_words.clone();
            let mut front: Vec<(String, String)> = Vec::new();
            for w in &ew {
                if let Some(pos) = self.candidates.iter().position(|(x, _)| x == w) {
                    front.push(self.candidates.remove(pos));
                }
            }
            if !front.is_empty() {
                front.extend(self.candidates.drain(..));
                self.candidates = front;
            }
        }
        // 【快捷翻译·候选内直翻】把首选候选的译文插到第 2 位（v211 修复"失效"）。
        //
        // 历史：weasel 壳时代由 `DadaWithWeasel.cpp` 实现——源文本取首选候选，
        // 【英文直输】形态像英文单词、且拼音切不动（整串切不出，或尾部残留 ≥3 个
        // 字母切不动）：把原串作为**首选**候选并标注「英」。
        //
        // 道理：这类串在中文态下只会被简拼/容错兜底凑成无意义中文——
        // `python` →「拼音太红你」、`hello` →「和」(he + 残留 llo)，空格一按就上屏垃圾
        // （用户 2026-10-22 报「输入 python 时会有明显问题」）。
        // 判定不含「能完整切出拼音」的串（nihao/zhongguo/china/mango），拼音输入完全不受影响；
        // 也不影响真简拼（wm/wsm 元音不足 2 个）与「尾部只留 1 个字母」的进行中前缀（woshiy）。
        // 选中走 cmt=="英" 分支，不进自学习、不触发联想——假候选没有拼音 key 可归位。
        let english_literal = self.schema == 0
            && !self.pinyin.is_empty()
            && looks_like_english(&self.pinyin)
            // 【v248】判据改读**会话快照**：原来读共享的 `d.last_pinyin`，别的窗口
            // 一打字就可能把本会话判成英文 ⇒ 原串插回首位 ⇒ 空格上屏 naked 字母
            // （用户报的 `wuwu` 就是这个形态）。见字段 `last_sylls` 注释。
            && !self.last_edit_fix
            && ((self.last_sylls.is_empty() && self.last_rem == raw)
                || self.last_rem.chars().count() >= 3);
        if english_literal {
            let lit = self.pinyin.clone();
            self.candidates.retain(|(w, _)| w != &lit);
            self.candidates.insert(0, (lit, "英".to_string()));
        }
        // 【v242】常用英文词（引擎 `en_literal`）也必须在**这一层**再顶一次。
        //
        // 为什么引擎置顶不管用：本函数构建候选时**不沿用引擎的候选顺序** ——
        // 先用 `sentence_candidates` 重算 `exact_dp`，原串只在末尾由
        // `pinyin_candidates_with_comments` 追加，最后还有一段「DP 序钉回最前」
        // 把 `exact_dp` 的每一项逐个插到队首。实测：引擎日志里 `design`/`time`
        // 全部命中置顶，候选首位却仍是「的死」/「题么」。
        //
        // 判据在引擎侧（`en_words` 词表 + 整串切不出拼音 / 词库查无此整词），
        // 这里只负责把它摆到用户眼前。标「英」= 选中不进自学习、不触发联想。
        if let Some(lit) = self.last_en_lit.clone() {
            // 【v248】一致性自检：`en_literal` 只可能是**当前输入串**本身。
            // 一旦不等（读到别的窗口的解码结果、或字段残留），说明这条判定不可信，
            // 宁可不置顶也不要把原串顶上去 —— 否则空格一按就是 naked 字母。
            if lit != self.pinyin {
                log::info!(
                    "[EnGuard] en_literal={:?} != pinyin={:?} -> 丢弃",
                    lit,
                    self.pinyin
                );
            } else {
                self.candidates.retain(|(w, _)| w != &lit);
                self.candidates.insert(0, (lit, "英".to_string()));
            }
        }
        // 译文候选：显示「译: xxx」，选中直接上屏（不组词/不自学习）。
        // 自研 Rust 栈迁移时只落地了**显示端**（cand_window 的「N.译:」标签）和
        // **选中端**（下面 select_candidate 的 cmt=="译" 分支），注入端从未实现
        // → 用户 2026-10-19 报「候选快捷翻译功能好像失效了」。
        //
        // 【v382】位置回到**第 2 位**（用户 2026-12-09 明确要求）。
        //
        // 历史：v248 曾按 2026-11-01 那句「联想的必须放后边」把它挪到第 1 页末位
        // （`min(len, page*5-1)` ≈ 第 44 位）。但候选窗一屏只有 `page_size`(9) 个，
        // 44 位等于**永远看不见** —— 用户 2026-12-09 报「译文第二位还是没看到」。
        //
        // 语义澄清（同一句原话）：用户要的译文只是「**当前首位候选**的翻译」，
        // 组词态下跟着首位走；上屏之后候选清空，本来就不会再插，整段翻译交给
        // 三连空格（`box_translate`，Windows/安卓同语义）。所以这不是"联想"，
        // 而是"对首位的注释"，放第 2 位不会污染排序 —— 它只挤掉一个次优候选。
        //
        // 走本地词典（translate_local，HashMap 查找，无网络）：目标语言取注册表
        // TranslateTargetLang（默认 en，也支持 ja/ko/ru/ug/bo/fr/de/es）。
        if self.quick_translate && self.schema != 2 && !self.candidates.is_empty() {
            let src = self.candidates[0].0.clone();
            if !src.is_empty() {
                if let Some(tr) =
                    crate::decoder::translate::translate_local(&src, &self.translate_lang)
                {
                    if !tr.is_empty() && tr != src {
                        // 防御性去重：redecode 每次全量重建 candidates，正常不会
                        // 残留；万一首选自身就是译文串也不插第二次。
                        if let Some(pos) = self.candidates.iter().position(|(_, c)| c == "译") {
                            self.candidates.remove(pos);
                        }
                        let at = self.candidates.len().min(1);
                        self.candidates.insert(at, (tr, "译".to_string()));
                    }
                }
            }
        }
        self.page_offset = 0;
        self.phrase_active = false;
        self.phrase_trigger.clear();
    }

    /// 把未完成音节前缀对应的高频字插到首选之后（们/吗 优先）
    fn insert_tail_candidates(&mut self, d: &mut crate::decoder::session::DecoderSession, prefix: &str) {
        if prefix.is_empty() {
            return;
        }
        let mut tail_chars: Vec<(String, u64)> = Vec::new();
        for (k, chars) in d.dict.char_by_syll.iter() {
            if k.starts_with(prefix) {
                for (c, w) in chars.iter().take(3) {
                    if tail_chars.iter().any(|(x, _)| x == c) {
                        continue;
                    }
                    tail_chars.push((c.clone(), *w));
                }
            }
        }
        // 【非确定性修复】char_by_syll 是 HashMap，迭代序每次进程都不同；
        // 原 sort 只按权重，等权时顺序=迭代序 ⇒ 同一输入两次运行尾部补字顺序不同
        // （历史「时好时坏」bug 的最后一个非确定性源）。等权按字符定序，完全确定。
        tail_chars.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        tail_chars.sort_by_key(|(c, _)| {
            if c.chars()
                .next()
                .map(|ch| "们吗么嘛没".contains(ch))
                .unwrap_or(false)
            {
                0
            } else {
                1
            }
        });
        tail_chars.truncate(6);
        if tail_chars.is_empty() {
            return;
        }
        let at = if !self.candidates.is_empty() { 1 } else { 0 };
        // 【单键自学习排序修复·第二部分】只**补充**列表里还没有的尾部候选，
        // 绝不搬动已有候选的位置。
        //
        // 原实现是「retain 删掉 → insert 到 at+i」，而 `tail_chars` 里往往包含
        // **已经在列表中的高频字**（它就是按权重取 char_by_syll 各桶前 3 名）。
        // 后果：自学习刚把「的」顶到第 1 位，这一步又把「的」从第 1 位删掉、
        // 重新插到第 2 位 → 原本第 2 的「都」顺势升到第 1。
        // 现象就是「打了几十次 的，首位仍是 都」，且**平时看是好的、某些输入下又坏**
        // （取决于该次 tail_chars 是否恰好包含那个首选字）。
        // 实测证据：日志里 `boosted=的=1000081` 排第一，最终候选却是「都」第一。
        let mut pos = at;
        for c in tail_chars.into_iter().map(|(c, _)| c) {
            if self.candidates.iter().any(|(x, _)| x == &c) {
                continue; // 已在候选里 → 保持它现在的位置
            }
            if pos > self.candidates.len() {
                pos = self.candidates.len();
            }
            self.candidates.insert(pos, (c, String::new()));
            pos += 1;
        }
    }

    /// 生成当前响应（组词中状态）
    pub fn build_response(&mut self) -> TsfResponse {
        let dec_arc = self.dec.clone();
        let mut dec_guard = dec_arc.lock().unwrap_or_else(|e| e.into_inner());
        let d = &mut *dec_guard;
        self.build_response_inner(d)
    }

    /// 内部实现：解码器已由调用方加锁。
    /// 【为什么不用内部再 lock】`std::sync::Mutex` 不可重入 —— handle_key
    /// 持锁后调 build_response 会**死锁**（实测整条输入链路卡死无响应）。
    /// 英文补全重算：`input_english` 首项是用户原串，候选只保留补全词（去重、去掉原串本身）。
    fn en_redecode(&mut self, d: &mut crate::decoder::session::DecoderSession) {
        let raw = self.en_input.clone();
        if raw.is_empty() {
            self.candidates.clear();
            self.page_offset = 0;
            self.highlight = 0;
            return;
        }
        let lower = raw.to_ascii_lowercase();
        let mut seen = std::collections::HashSet::new();
        let mut out: Vec<(String, String)> = Vec::new();
        for w in d.input_english(&lower) {
            if w.is_empty() || w.eq_ignore_ascii_case(&raw) {
                continue;
            }
            // 英文候选绝不混入中文或其它非 ASCII 字符（之前纠错/模糊尾部残留把中文带进来了）。
            if !w.chars().any(|c| c.is_ascii_alphabetic())
                || !w
                    .chars()
                    .all(|c| c.is_ascii_alphabetic() || c == ' ' || c == '-' || c == '\'')
            {
                continue;
            }
            if !seen.insert(w.clone()) {
                continue;
            }
            out.push((w, String::new()));
        }
        self.candidates = out;
        self.page_offset = 0;
        self.highlight = 0;
    }

    /// 【P1】调用 4.5MB chinese-ime-lm 句子模型做上下文重排：只把更优候选提到首位。
    /// 自学习已学首选 / 完整按键上的精确词典首选 / 用户 pin 首选视为可信命中，不推翻；
    /// 门控规则遵循 crate 的 `best_where`（首选须覆盖整个按键，且至少两个候选可比）。
    fn apply_lm_rerank(&mut self, d: &crate::decoder::session::DecoderSession) {
        self.rerank_pending = None;
        if self.lm_reranker.is_none() {
            return;
        }
        if self.ascii_mode || self.phrase_active || self.association_active || self.pinyin.is_empty() {
            return;
        }
        if self.candidates.first().map(|(_, c)| c.as_str()) == Some("语") {
            return;
        }
        if !self.last_rem.is_empty() || self.last_sylls.len() < 2 || self.page_offset != 0 {
            return;
        }
        if self.candidates.len() < 2 {
            return;
        }
        if d.user_dict.pinned.get(&self.pinyin).map_or(false, |p| !p.is_empty()) {
            return;
        }
        let key_pinyin: String = self.last_sylls.join("");
        let leader_text = self.candidates[0].0.clone();
        let leader_learned = d
            .user_dict
            .pinyin
            .get(&key_pinyin)
            .and_then(|m| m.get(&leader_text))
            .copied()
            .unwrap_or(0)
            > 0
            || d
                .user_dict
                .pinyin
                .get(&self.pinyin)
                .and_then(|m| m.get(&leader_text))
                .copied()
                .unwrap_or(0)
                > 0;
        let leader_in_dict = d
            .dict
            .word_by_pinyin
            .get(&key_pinyin)
            .map_or(false, |list| {
                list.iter().any(|(wi, wt)| d.dict.word_at(*wi, *wt).0 == leader_text)
            });
        let expanded_key: String = if self.schema == 1 {
            key_pinyin.clone()
        } else {
            self.preedit_cache
                .chars()
                .filter(|c| c.is_ascii_alphabetic())
                .map(|c| c.to_ascii_lowercase())
                .collect()
        };
        let uncorrected_key = !self.last_edit_fix && expanded_key == self.pinyin;
        let trusted_leader = leader_learned || (uncorrected_key && leader_in_dict);

        let answers_key: Vec<bool> = self
            .candidates
            .iter()
            .map(|(w, c)| {
                if c == "英" || c == "联" || c == "延" || c == "语" || c == "译" {
                    return false;
                }
                w.chars().count() == self.last_sylls.len()
                    && w.chars().all(|ch| Self::is_cjk_char(ch))
            })
            .collect();
        if answers_key.iter().filter(|&&b| b).count() < 2 {
            return;
        }
        let trusted: Vec<bool> = (0..self.candidates.len()).map(|i| i == 0 && trusted_leader).collect();
        let texts: Vec<&str> = self.candidates.iter().map(|(w, _)| w.as_str()).collect();
        let now_ms = Self::now_ms_u64();
        let context: String = if now_ms.saturating_sub(self.raw_tail_ms) <= 60_000 {
            self.raw_tail
                .chars()
                .rev()
                .take(24)
                .collect::<Vec<char>>()
                .into_iter()
                .rev()
                .collect()
        } else {
            String::new()
        };
        let promoted = {
            let rr = self.lm_reranker.as_mut().unwrap();
            crate::lm_rerank::promote_best(rr, &context, &texts, &answers_key, &trusted)
        };
        if let Some(pos) = promoted {
            if pos > 0 && pos < self.candidates.len() {
                let item = self.candidates.remove(pos);
                self.candidates.insert(0, item);
                let promoted_word = self.candidates.first().map(|(w, _)| w.clone()).unwrap_or_default();
                self.rerank_pending = Some((self.pinyin.clone(), promoted_word));
                crate::stats::acc::on_rerank_trigger();
                log::info!("[LM] promote pos={} for key={} ctx={:?}", pos, key_pinyin, context);
            }
        }
    }

    fn build_response_inner(&mut self, d: &mut crate::decoder::session::DecoderSession) -> TsfResponse {
        // 【v285】组词中把联想词并进主候选尾部（旧的"上屏后常驻联想窗"已取消）。
        // 放在最前面：后续的 preedit/候选分页都基于 `self.candidates`，先并进去就不漏。
        if !self.ascii_mode {
            self.append_inline_association(d);
        }
        // 【v320 候选去重】真机曾出现同一条候选出现两次（`1 我们 … 5 我们`）：
        // 主候选层（词库/自学习/残键预测）与联想层各自插入，任何一层漏判就会重复。
        // 必须放在联想合并**之后**做：只在前面对主候选去重的话，联想层再插一条同名
        // 词仍会重复。保留首次出现的位置与注释。
        {
            let mut seen: std::collections::HashSet<String> =
                std::collections::HashSet::with_capacity(self.candidates.len());
            self.candidates.retain(|(w, _)| seen.insert(w.clone()));
        }

        // 【v385】候选右键「固定到首位 / 删除」：按当前原始输入串（self.pinyin）查表。
        //   · blocked：该输入串下被删除的词直接从候选里剔除（本次及以后同串输入都不再出现）；
        //   · pinned：被固定的词按置顶顺序提到最前面（翻译/联想等插入在后面的步骤里
        //     仍按各自规则工作，不影响「译文固定第 2 位」的既有约定）。
        if !self.pinyin.is_empty() && !self.phrase_active && !self.association_active {
            let blocked = d.user_dict.blocked.get(&self.pinyin).cloned();
            if let Some(bl) = blocked {
                if !bl.is_empty() {
                    self.candidates.retain(|(w, _)| !bl.contains(w));
                }
            }
            let pins = d.user_dict.pinned.get(&self.pinyin).cloned();
            if let Some(pins) = pins {
                if !pins.is_empty() && self.candidates.len() > 1 {
                    let mut front: Vec<(String, String)> = Vec::new();
                    for pw in &pins {
                        if let Some(pos) = self.candidates.iter().position(|(w, _)| w == pw) {
                            front.push(self.candidates.remove(pos));
                        }
                    }
                    if !front.is_empty() {
                        front.extend(self.candidates.drain(..));
                        self.candidates = front;
                    }
                }
            }
        }

        // 【v327·末刀】简拼态最终收敛：首字声母对不上输入首字母的候选一律后移。
        //
        // 上面 `cands.sort_by` 里已经加过同一判据，但那一层之后还有三处会再插候选：
        // 自学习 boost、DP 分词钉回、`append_inline_association`。真机实测（`mssha`）
        // 就是「还是/还有」被其中一处插到第 5、6 位，第一页又混进 ha 系。
        // 这里在全部插入、去重完成后做最后一次分区：能解释输入首字母的在前，
        // 其余按原相对次序殿后 —— 不删候选，只把"对不上首字母"的往后放。
        if self.last_sylls.is_empty() && !self.last_rem.is_empty() {
            if let Some(lead) = self.last_rem.chars().next() {
                let keeps_lead = |w: &str| -> bool {
                    let Some(first) = w.chars().next() else {
                        return false;
                    };
                    match d.dict.word_to_pinyin.get(&first.to_string()) {
                        Some((sp, _)) => {
                            let reading: String =
                                sp.chars().filter(|c| !c.is_whitespace()).collect();
                            reading.starts_with(lead)
                        }
                        // 英文串/生僻字查不到读音：不惩罚（design/android 这类要留在前）
                        None => true,
                    }
                };
                let mut keep: Vec<(String, String)> =
                    Vec::with_capacity(self.candidates.len());
                let mut moved: Vec<(String, String)> = Vec::new();
                for item in self.candidates.drain(..) {
                    if keeps_lead(&item.0) {
                        keep.push(item);
                    } else {
                        moved.push(item);
                    }
                }
                keep.extend(moved);
                self.candidates = keep;
            }
        }

        // 【v357】多音节输入：保证第一页有「按音节拆开的单字」可选。
        //
        // 用户实测（2026-12-06）：打 `meitichu`，第一页全是整句/多字词，没有一个
        // 单字，想改其中一个字（"没提出"→"每题出"）只能翻页碰运气。
        // 做法：第一页里一个单字都没有时，把每个音节的首选单字按音节序插到首位
        // 之后（首位保留解码最优整句）。已经在第一页的单字不动；排在后面页的
        // 同一个字从原位**抬**到前面，不复制（v320 去重）。
        if !self.last_sylls.is_empty() && self.last_sylls.len() >= 2 && !self.pinyin.is_empty() {
            // 判据取「第一页」（page_size 条），不是整批 5 行：用户报的正是
            // 「第一行候选一个单字都没有」。单字排在第二页也算没给到。
            let first_page = self.page_size.max(1);
            let has_single = self
                .candidates
                .iter()
                .take(first_page)
                .any(|(w, _)| w.chars().count() == 1);
            if !has_single {
                let mut ins: Vec<String> = Vec::new();
                for syl in self.last_sylls.iter().take(4) {
                    let Some(list) = d.dict.char_by_syll.get(syl) else {
                        continue;
                    };
                    let Some((ch, _)) = list.first() else {
                        continue;
                    };
                    if ins.iter().any(|w| w == ch) {
                        continue;
                    }
                    ins.push(ch.clone());
                }
                if !ins.is_empty() {
                    log::info!(
                        "[v357] single chars for preedit={:?} sylls={:?} -> {:?}",
                        self.preedit_cache,
                        self.last_sylls,
                        ins
                    );
                    for (i, ch) in ins.into_iter().enumerate() {
                        // 已在第一页：位置已经满足，不重复抬
                        if let Some(p) = self.candidates.iter().position(|(w, _)| w == &ch) {
                            if p < first_page {
                                continue;
                            }
                            self.candidates.remove(p);
                        }
                        let pos = (1 + i).min(self.candidates.len());
                        self.candidates.insert(pos, (ch, String::new()));
                    }
                }
            }
        }

        // preedit：双拼显示展开后的音节（ni'hao），多语言显示原始字母缓冲，
        // 全拼显示音节串
        let preedit = if self.ascii_mode {
            // 英文输入始终直接显示在应用输入框；有补全候选时同时列候选。
            self.en_input.clone()
        } else if self.phrase_active {
            // 常用语触发中：组字区显示触发词本身（如 `@`），用户能看到自己在触发什么
            self.phrase_trigger.clone()
        } else if self.pinyin.is_empty() {
            String::new()
        } else if self.multilang_mode() {
            self.pinyin.clone()
        } else {
            // 只用本会话缓存：共享解码器的 last_pinyin 随时会被别的窗口覆盖
            self.preedit_cache.clone()
        };
        // 【v279】诊断：同一个拼音串的首位候选变了 → 留一行。
        // 只在 preedit 长度 >= 3 且非空时比较，避免单字母阶段噪声刷屏。
        if !self.pinyin.is_empty() && preedit.chars().count() >= 3 && !self.candidates.is_empty() {
            let first = self.candidates[0].0.clone();
            if self.last_rank_probe.0 == preedit && self.last_rank_probe.1 != first {
                log::info!(
                    "[RankShift] preedit={:?} first {:?} -> {:?} (cand={})",
                    preedit, self.last_rank_probe.1, first, self.candidates.len()
                );
            }
            self.last_rank_probe = (preedit.clone(), first);
        }
        // 【v365】纠错词表：这一串以前被退格改过 → 把改好的词提到最前。
        // 只认「整串」匹配（不是前缀），避免打到一半就把不相关的词顶上来；
        // 新词插入只在第一页（page_offset==0），翻页时不打乱已有分页。
        //
        // 【v371】默认关闭。实测采集噪声极高：`bushi`→嗒嗒、`hai`→差交互性、
        // `kanbudao`→全选、`t`→按 —— 这些串和词毫无关系。采集端把
        // 「退格后放弃的串」与「15 秒内下一次上屏」硬配成对，而用户退格
        // 多半只是在改拼音、或者切窗口被打断。错的配对一旦进了表，就会把
        // 不相干的词顶到候选首位，用户完全无法理解。等采集重做再开。
        if correction_boost_enabled()
            && !self.pinyin.is_empty()
            && preedit.chars().count() >= 2
            && !self.phrase_active
        {
            let key_full = preedit.replace(' ', "");
            let mut boosts = correction_boost(&key_full);
            if boosts.is_empty() && key_full != self.pinyin {
                boosts = correction_boost(&self.pinyin);
            }
            if !boosts.is_empty() {
                for w in boosts.iter().rev() {
                    // 只重排、不新建：能进纠错表的词必须本来就是这串拼音的候选，
                    // 否则采集噪声（`xuexi` → 的）会把不相干的词硬塞到首位。
                    if let Some(pos) = self.candidates.iter().position(|(c, _)| c == w) {
                        if pos > 0 {
                            let item = self.candidates.remove(pos);
                            self.candidates.insert(0, item);
                        }
                    }
                }
                log::debug!("[v365] correction boost {:?} -> {:?}", key_full, boosts);
            }
        }
        // 【常用语字母码前缀联想】纯字母触发码（如 dz / wddh）：输入前几个字母即把
        // 对应常用语插到候选前列；数字/符号触发码仍保持 v222 整串精确命中规则。
        if self.schema != 2
            && self.pinyin.len() >= 2
            && self.pinyin.chars().all(|c| c.is_ascii_lowercase())
            && !self.phrase_active
            && !self.association_active
            && self.page_offset == 0
        {
            let q = self.pinyin.as_str();
            let mut seen_w: std::collections::HashSet<&str> =
                self.candidates.iter().map(|(w, _)| w.as_str()).collect();
            let mut phrase_front: Vec<(String, String)> = Vec::new();
            for (k, list) in d.dict.word_by_code.iter() {
                if k.starts_with(q) && k.chars().all(|c| c.is_ascii_lowercase()) {
                    for (w, _) in list {
                        if seen_w.insert(w.as_str()) {
                            phrase_front.push((w.clone(), "语".to_string()));
                            if phrase_front.len() >= 3 {
                                break;
                            }
                        }
                    }
                }
                if phrase_front.len() >= 3 {
                    break;
                }
            }
            if !phrase_front.is_empty() {
                phrase_front.extend(self.candidates.drain(..));
                self.candidates = phrase_front;
            }
        }
        // 【P1】句子语言模型上下文重排（放在常规重排之后、译文第 2 位钉死与 cand_gen 对比之前）
        self.apply_lm_rerank(d);

        // 【v382】译文落位：必须放在**所有**候选重排之后。
        //
        // 上面那段落位在 index 1，但后续还有两处会往首位后面插东西 ——
        // 音节序归一（多字词置前）、v357「第一页没有单字就按音节插单字」
        // （`zhi dao` 实测把 之/到 插到 1、2 位，把 guide 顶到第 4）。
        // 这里在出屏前再拉一次：只要列表里有「译」，就钉在 index 1。
        if let Some(pos) = self.candidates.iter().position(|(_, c)| c == "译") {
            if pos != 1 && self.candidates.len() > 1 {
                let item = self.candidates.remove(pos);
                self.candidates.insert(1, item);
            }
        }
        // 【v363】候选版本号：内容变了才 +1（不是每次响应都加）。
        // 前端选词时原样带回，引擎据此判断「他按的那一屏」还是不是「现在这一屏」。
        if self.candidates != self.last_cand_snapshot {
            self.cand_gen = self.cand_gen.wrapping_add(1);
            self.last_cand_snapshot = self.candidates.clone();
            log::debug!(
                "[v363] cand_gen -> {} (cand={}, preedit={:?})",
                self.cand_gen,
                self.candidates.len(),
                self.preedit_cache
            );
        }
        let cand_gen = self.cand_gen;
        let mut resp = TsfResponse {
            handled: self.last_handled,
            preedit: preedit.clone(),
            caret: if self.ascii_mode {
                self.en_input.chars().count()
            } else if self.phrase_active {
                preedit.chars().count()
            } else if self.schema == 1 && !self.pinyin.is_empty() {
                // 双拼 preedit 是展开后的音节串，光标按显示长度算
                preedit.chars().count()
            } else {
                self.pinyin.len()
            },
            ascii_mode: self.ascii_mode,
            composing: !self.pinyin.is_empty()
                || self.phrase_active
                || (self.ascii_mode && !self.en_input.is_empty()),
            preedit_in_candidate: self.preedit_in_candidate && !self.ascii_mode && !preedit.is_empty(),
            phrase: self.phrase_active,
            full_shape: self.full_shape,
            punct_mode: self.punct_mode,
            trad_mode: self.trad_mode,
            schema: schema_name(self.schema).to_string(),
            // 【v280】把联想态下发到 DLL：DLL 的空格分支必须知道窗里列的是联想词，
            // 否则它会照旧把空格换成 SelectCandidate（用户就没法"打完字加个空格"）。
            assoc: self.association_active,
            full_pinyin: self.last_full_pinyin.clone(),
            cand_gen,
            ..Default::default()
        };
        if !self.candidates.is_empty() {
            resp.show_candidates = true;
            resp.page_start = self.page_offset;
            resp.highlight = self.highlight;
            let page: Vec<(String, String)> = self
                .candidates
                .iter()
                .skip(self.page_offset)
                .take(self.page_size.max(1) * 5) // 5 行 × 每行 N
                .cloned()
                .collect();
            resp.candidates = page.iter().map(|(w, _)| w.clone()).collect();
            // 注释只透传「译」标记（快捷翻译候选，显示成「N.译:xxx」）；其余候选的
            // 拼音注释一律不上屏——候选窗右侧拼音注释已按设计移除（612dd60），
            // 这里若整体透传会让拼音注释全部复活。
            resp.comments = page
                .iter()
                .map(|(_, c)| {
                    if c == "译" {
                        "译".to_string()
                    } else {
                        String::new()
                    }
                })
                .collect();
            // 首页：末位塞纠错候选（最多 3 个，优先于模糊音）；翻页不带
            // 【v222】常用语候选页不塞：correct_tail/fuzzy_tail 是上一段拼音留下的
            // 残值（会话级字段，Reset 不清），混进手机号候选后面就是「打 152 出
            // 手机号 + 主 + 着」这种莫名条目。
            if self.page_offset == 0 && !self.phrase_active && !self.ascii_mode {
                // 【v374 改】纠错只补在「候选稀少」的时候，而且放末尾。
                //
                // 第一版把它插到第 2 位，用户 2026-12-06 立刻反问「候选第 2 位
                // 不是固定放英文翻译吗，怎么变了」—— 说明任何常态位置都不该被
                // 纠错挤占（译文在 v248 已按用户要求挪到首页末位，第 2 位是留给
                // 正常读音候选的）。纠错是**救急**：只有这串本来就打不出东西
                // （主候选 < 3）时才补，主候选充足的串一点都不动。
                let mut extra = 0;
                // 判据不是「候选少」，而是「首位就是原串本身」——那说明这一串
                // 根本没解出词（`vihao` 首位是 "vihao"，后面跟几个单字凑数）。
                // 只按数量判会把这种最该救的情况漏掉（它有 5 个候选 ≥ 3）。
                let compact_in: String = preedit.chars().filter(|c| c.is_ascii_alphabetic()).collect();
                let head_is_raw = match resp.candidates.first() {
                    Some(h) => h.eq_ignore_ascii_case(&compact_in),
                    None => true,
                };
                if resp.candidates.len() < 3 || head_is_raw {
                    for c in &self.correct_tail {
                        if extra >= 2 {
                            break;
                        }
                        // 只收多字词：单字纠错几乎没有价值（单字候选本来就一大把），
                        // 噪声却很大 —— 实测 `jintina`（多打一个 a）会纠出一个孤零零的
                        // 「音」挤在第 2 位，用户完全无法理解。
                        if c.chars().count() < 2 {
                            continue;
                        }
                        if !resp.candidates.iter().any(|x| x == c) {
                            resp.candidates.push(c.clone());
                            resp.comments.push("纠错".to_string());
                            extra += 1;
                        }
                    }
                }
                // 模糊音仍放末尾：它是「发音相近」的补充，不该挤掉正常候选的位置。
                let mut fextra = 0;
                for f in &self.fuzzy_tail {
                    if fextra >= 3 {
                        break;
                    }
                    if !resp.candidates.iter().any(|x| x == f) {
                        resp.candidates.push(f.clone());
                        resp.comments.push("模糊".to_string());
                        fextra += 1;
                    }
                }
            }
        }
        // 带上待上屏文本（选词/提交结果）；繁体模式做 s2t
        let mut commit = self.take_pending_commit();
        if !commit.is_empty() {
            // 【v387】中英自动空格改为**可选**（注册表 `CnEnSpace`，默认关）。
            // 用户实测：「打完中文接着打英文，输入法自己往中间塞了一个空格」。
            // 绝大多数场景下这个空格是干扰，只有中英混排排版时才想要，故默认关。
            if !self.ascii_mode && self.cn_en_space {
                commit = self.apply_cn_en_space(&commit);
            }
            resp.commit_text = if self.trad_mode {
                crate::decoder::s2t::s2t(&commit)
            } else {
                commit.clone()
            };
            // 记录尾部（下次标点/空格判断的上下文）；选词路径后面 note_commit 还会
            // 再写一次 last_commit_text，这里只维护 raw_tail，不覆盖联想上下文。
            self.note_raw_text(&commit);
            resp.handled = true;
        }
        resp
    }

    /// 处理按键
    pub fn handle_key(&mut self, vkey: u32, ch: char, ctrl: bool, _shift: bool, alt: bool) -> TsfResponse {
        let dec_arc = self.dec.clone();
        // 【v389 诊断】等解码器锁的时间（落盘线程快照克隆/句级学习 tick 时会占着它）。
        let t_lock = std::time::Instant::now();
        let mut dec_guard = dec_arc.lock().unwrap_or_else(|e| e.into_inner());
        let lock_wait = t_lock.elapsed().as_millis();
        if lock_wait >= 30 {
            log::info!("[SLOW-DEC] KeyDown vk=0x{vkey:02X} dec lock wait={lock_wait}ms");
        }
        let d = &mut *dec_guard;
        self.last_handled = false;
        // 【v249】联想态**超时失效**。
        //
        // 候选窗靠 DLL 侧的「无操作 2 秒自动收起」消失，而引擎这边不知道窗口
        // 已经收起来了。若不在这里同步失效，窗口没了之后按空格/数字**仍会**把
        // 联想词追加到正文 —— 用户看到的就是「候选项早不在了，空格却吐出个词」。
        // 计时起点用 `last_commit_ms`（进入联想态就是刚上屏那一刻）。
        if self.association_active && !self.last_commit_text.is_empty() {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            if now_ms.saturating_sub(self.last_commit_ms) > ASSOC_IDLE_MS {
                self.association_active = false;
                if self.pinyin.is_empty() {
                    self.candidates.clear();
                    self.page_offset = 0;
                    self.highlight = 0;
                }
            }
        }
        // 【v228】联想态**不在这里一刀清掉**。
        //
        // 上屏一个词后 `select_candidate_inner` 会把联想候选挂进 `self.candidates`
        // 并置 `association_active=true`，用户接下来按 1-9 的意图就是"选联想词"。
        // 旧实现在每个键的开头无条件清空它 ⇒ 数字分支看到
        // `pinyin.is_empty() && !association_active` 成立，就把数字当成普通字符
        // 放行（`handled=false`），联想候选永远选不上；在游戏通道里"放行"更等于
        // 被钩子吞掉 —— 用户看到的就是「候选窗明明列着 1.级别 2.级差…，按 1 没反应」。
        // 现在只在真正开始新输入（字母 / 英文直通）时退出联想，见下面两个分支。
        let _ = (ctrl, alt);
        // 英文模式：全角时把字母/数字/空格转全角再上屏，否则直通
        if self.ascii_mode {
            self.association_active = false;
            if self.full_shape && !ctrl && !alt && (ch.is_ascii_alphanumeric() || ch == ' ') {
                let wide = match ch {
                    'a'..='z' => char::from_u32(ch as u32 - 'a' as u32 + 0xFF41),
                    'A'..='Z' => char::from_u32(ch as u32 - 'A' as u32 + 0xFF21),
                    '0'..='9' => char::from_u32(ch as u32 - '0' as u32 + 0xFF10),
                    ' ' => Some('　'),
                    _ => None,
                };
                if let Some(w) = wide {
                    self.en_input.clear();
                    self.candidates.clear();
                    self.pending_commit = Some(w.to_string());
                    self.last_handled = true;
                    // 【句级学习】全角英文也是上屏内容：非中文 → 断句符
                    let _ = self.sentence_push(d, &w.to_string(), "", false);
                }
            } else if !ctrl && !alt && self.en_completion {
                // 英文补全：字母先进入本会话缓冲（组字显示在应用输入框，候选窗列补全词），
                // 空格提交原样字母 + 空格，不把候选词顶上去；数字/点击才选候选。
                if ch.is_ascii_alphabetic() {
                    self.en_input.push(ch);
                    self.en_redecode(d);
                    self.last_handled = true;
                    return self.build_response_inner(d);
                }
                // 数字 1-9：选中当前英文候选（按 2 选第 2 个）；超出候选数或 0 按原样字母数字继续输入。
                if !self.en_input.is_empty() && vkey >= 0x31 && vkey <= 0x39 && !self.candidates.is_empty() {
                    let idx = (vkey - 0x31) as usize;
                    if idx < self.candidates.len() {
                        self.select_candidate_inner(d, idx, true);
                        return self.build_response_inner(d);
                    }
                }
                if vkey >= 0x30 && vkey <= 0x39 {
                    self.en_input.push(ch);
                    self.en_redecode(d);
                    self.last_handled = true;
                    return self.build_response_inner(d);
                }
                if vkey == 0x08 {
                    if !self.en_input.is_empty() {
                        self.en_input.pop();
                        self.en_redecode(d);
                        self.last_handled = true;
                        return self.build_response_inner(d);
                    }
                } else if vkey == 0x1B {
                    if !self.en_input.is_empty() {
                        self.en_input.clear();
                        self.candidates.clear();
                        self.page_offset = 0;
                        self.highlight = 0;
                        self.last_handled = true;
                        return self.build_response_inner(d);
                    }
                } else if vkey == 0x20 {
                    if !self.en_input.is_empty() {
                        let raw = std::mem::take(&mut self.en_input);
                        self.candidates.clear();
                        self.page_offset = 0;
                        self.highlight = 0;
                        self.last_commit_text = raw.clone();
                        self.last_commit_ms = Self::now_ms_u64();
                        self.pending_commit = Some(format!("{raw} "));
                        self.last_handled = true;
                        return self.build_response_inner(d);
                    }
                } else if !self.en_input.is_empty() && !ch.is_ascii_alphanumeric() {
                    // 标点/回车：先把已敲的字母原样提交，本键继续交给应用处理。
                    let raw = std::mem::take(&mut self.en_input);
                    self.candidates.clear();
                    self.page_offset = 0;
                    self.highlight = 0;
                    self.pending_commit = Some(raw);
                    self.last_handled = false;
                    return self.build_response_inner(d);
                }
            }
            return self.build_response_inner(d);
        }
        // 常用语触发中的特殊处理（触发词本身是符号/字母，正常走拼音逻辑）
        // Ctrl/Alt 组合键不处理
        if ctrl || alt {
            return self.build_response_inner(d);
        }
        // 【v222】常用语触发态收到「不是触发词延续」的字母/符号：先把已吞掉的
        // 触发词结算掉，再按本键原语义走。否则 `@` / `152` 会凭空消失（旧版
        // 只在 Esc/退格清空状态、从不回填字符），或者触发态与拼音态混在一起
        // （组字区显示触发词、候选却来自刚敲的拼音）。
        // 数字由下面的 vkey 分支处理（可能是在续打更长的触发词）；`-`/`=` 留给翻页。
        if self.phrase_active
            && (ch.is_ascii_alphabetic()
                || (ch.is_ascii_punctuation()
                    && !ch.is_ascii_digit()
                    && ch != '-'
                    && ch != '='))
        {
            let trig = std::mem::take(&mut self.phrase_trigger);
            self.phrase_reset();
            if ch.is_ascii_alphabetic() {
                // 字母：触发词单独上屏，字母继续进拼音（commit 由 build_response 带出）
                self.pending_commit = Some(trig);
            } else {
                // 符号：触发词 + 本键映射后的标点一起上屏（与「组词中按符号」同语义）
                let committed = format!("{trig}{}", map_punct(ch, self.punct_mode));
                let _ = self.sentence_push(d, &committed, "", false);
                self.pending_commit = Some(committed);
                self.last_handled = true;
                return self.build_response_inner(d);
            }
        }
        // 【v379】未组词时的中文标点。
        //
        // 以前 `map_punct` 只有两条路会跑：组词中按符号（下面 2392）和常用语
        // 触发中按符号。**空状态**按 `,` `.` `?` `!` `(` `)` `:` `;` `~`
        // 一律落到 vkey 分支的「未组词放行」，由应用按键盘布局插半角 ——
        // 所以用户中文模式打出来的全是英文标点（用户 2026-12-07 报
        // 「现在中文模式一直输出英文标点」）。
        //
        // 放在联想分支之前：联想态按标点应该「退出联想 + 出全角标点」一步做完，
        // 若先走联想退出分支就会 early return 把标点漏给应用。
        if !self.ascii_mode
            && self.punct_mode
            && !self.phrase_active
            && self.pinyin.is_empty()
            && ch.is_ascii_punctuation()
        {
            // 【v385】改走 smart_punct：除原有全角映射外，还接管引号/方头括号配对、
            // 数字后 . / : 保持半角。返回 None（如 '-' '=' '@'）时照旧放行。
            if let Some(mapped) = self.smart_punct(ch) {
                self.association_active = false;
                self.candidates.clear();
                self.page_offset = 0;
                self.highlight = 0;
                // 标点成为最近一段文本：下一段若跨语言不该和标点补空格
                self.last_commit_text = mapped.clone();
                self.last_commit_ms = Self::now_ms_u64();
                // 【v398】标点是断句符：必须走 sentence_push 结算上一句，
                // 否则片段链无限累积，空闲 tick 一次学习上万片段会卡死引擎。
                let _ = self.sentence_push(d, &mapped, "", false);
                self.pending_commit = Some(mapped);
                self.last_handled = true;
                return self.build_response_inner(d);
            }
        }
        // 【联想 v249】联想态遇到不参与联想的字符（标点/符号）就退出联想。
        //
        // 打完一个词紧跟一个逗号，候选窗还挂着「知道 / 觉得」很怪；而且这些键
        // 本身不刷新窗口，联想会一直挂到 2 秒空闲才收。字母/数字/空格不在此列：
        // 字母走下面的新输入、数字选联想词、空格也有专门分支。
        if self.association_active
            && !ch.is_ascii_alphanumeric()
            && !ch.is_whitespace()
            && vkey != 0x0D
            && vkey != 0x1B
        {
            self.association_active = false;
            if self.pinyin.is_empty() {
                self.candidates.clear();
                self.page_offset = 0;
                self.highlight = 0;
            }
        }
        // 字母：按方案追加编码（全拼/双拼；PC 端不做五笔/笔画）
        if ch.is_ascii_alphabetic() {
            // 【v228】打字即退出联想态（联想候选只在"刚上屏完、还没接着打"时有效）
            self.association_active = false;
            // 多语言转写模式（ja/ko/ru/ug/bo）：字母缓冲 → 转写候选，不进拼音管线
            if self.multilang_mode() {
                self.pinyin.push(ch.to_ascii_lowercase());
                self.redecode_multilang();
                self.last_handled = true;
                return self.build_response_inner(d);
            }
            // 【v382】五笔：字根码最多 4 码，打满后再按字母不再追加（等同忽略，
            // 免得第 5 个字母把已完整的码串改坏）。
            if self.schema == 2 {
                if self.pinyin.chars().count() < 4 {
                    self.pinyin.push(ch.to_ascii_lowercase());
                }
                self.redecode(d);
                self.last_handled = true;
                return self.build_response_inner(d);
            }
            self.pinyin.push(ch.to_ascii_lowercase());
            // 全拼与双拼共用同一条 decode 路径（双拼在引擎内部按 scheme 展开）。
            self.redecode(d);
            self.last_handled = true;
            return self.build_response_inner(d);
        }
        // 【v217 常用语接线】非字母触发词（出厂模板 `@` → qq.com、`152` → 手机号）。
        // 此前 `phrase_active` 在整条链路上**没有任何一处置 true**，符号触发词被当
        // 普通标点直接上屏 ⇒ 设置里配了常用语也永远触发不了（用户实测"触发不了"）。
        // 字母触发词仍走 decode_pinyin 里 word_by_code 的精确命中（那条路是通的），
        // 这里只补非字母入口。仅在**未组词**时触发：组词中按符号的语义是
        // 「上屏首选词+标点」，不能抢（见紧接着的分支）。
        if self.pinyin.is_empty() && !ch.is_ascii_alphanumeric() && !ch.is_whitespace() {
            let trig = halfwidth_trigger(&ch.to_string());
            if let Some(list) = d.dict.word_by_code.get(&trig) {
                let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
                let hits: Vec<(String, String)> = list
                    .iter()
                    .filter(|(w, _)| seen.insert(w.clone()))
                    .take(32)
                    .map(|(w, _)| (w.clone(), "语".to_string()))
                    .collect();
                if !hits.is_empty() {
                    self.candidates = hits;
                    self.page_offset = 0;
                    self.highlight = 0;
                    self.phrase_active = true;
                    self.phrase_trigger = trig;
                    self.last_handled = true;
                    return self.build_response_inner(d);
                }
            }
        }
        // 组词中按符号键：一次性提交「首选词+标点」并吞键。
        // 若放行给应用：符号按应用光标插入，与异步的组词提交会话竞态 →
        // 插错位；且拼音缓冲残留导致后续状态错乱（乱码累积根因之一）。
        // '-'/'=' 是翻页键，交给下面 vkey 分支。
        if !self.pinyin.is_empty() && ch.is_ascii_punctuation() && ch != '-' && ch != '=' {
            // 中文标点模式走 smart_punct（全角映射 + 引号配对 + 数字后半角）；英文标点原样
            let mapped: String = if self.punct_mode {
                self.smart_punct(ch).unwrap_or_else(|| ch.to_string())
            } else {
                ch.to_string()
            };
            let word = if !self.candidates.is_empty() {
                self.candidates[0].0.clone()
            } else if self.pinyin.chars().count() >= 5 && !looks_like_english(&self.pinyin) {
                // 【v51 乱码】无候选 + 长串 = 乱码：只上屏标点，丢弃乱码缓冲。
                // 英文单词（looks_like_english）不丢，原文+标点一起上屏。
                String::new()
            } else {
                self.pinyin.clone()
            };
            // 【句级学习】默认接受的首选词也是输入框里的一个片段；后面的标点
            // 是断句符（push_commit 内部按非中文字符断句结算）
            let py = std::mem::take(&mut self.pinyin);
            let commit_text = format!("{}{}", word, mapped);
            d.reset();
            self.candidates.clear();
            self.page_offset = 0;
            self.highlight = 0;
            self.pending_commit = Some(commit_text.clone());
            let _ = self.sentence_push(d, &commit_text, &py, false);
            // 标点成为最近一段文本（联想不再接在标点后；引号开合已在 smart_punct 里更新）
            self.last_commit_text = mapped;
            self.last_commit_ms = Self::now_ms_u64();
            self.last_handled = true;
            return self.build_response_inner(d);
        }
        match vkey {
            // 空格：候选选择（无候选则上屏拼音）
            0x20 => {
                // 【v284】联想态空格已由 DLL 侧直接发 SelectCandidate（tsf.rs 的
                // space 分支恢复 v249 语义），**本分支现在只是旧 DLL / 游戏通道的
                // 兜底**：正常 PC 路径不会再收到联想态的 0x20 KeyDown。
                //
                // 历史：v280 曾改成放行（用户 2026-11-04 报「打完字没法快速加空格」）；
                // v284 恢复空格选联想词，并改由「单按 Ctrl」显式退出联想态
                // （DLL 侧 0x11 分支：hide_now + Reset，不认领、不改正文），
                // 于是空格既能选词，也能在关窗后回归本义，不必猜用户意图。
                // 这里保留放行语义：万一换回旧 DLL，行为自动回到 v280，不会出现
                // 「DLL 已放行、引擎却又上屏一个词」的错配。
                if self.association_active && self.pinyin.is_empty() && !self.phrase_active {
                    self.association_active = false;
                    self.candidates.clear();
                    self.page_offset = 0;
                    self.highlight = 0;
                    // handled 保持 false ⇒ DLL 侧放行空格，宿主插入真正的空格
                    self.note_raw_char(' ');
                    return self.build_response_inner(d);
                }
                // 【v228】游戏通道（联想恒关）仍保留"空格吃联想首选"的兜底语义，
                // 那里空格被钩子吞掉，没人接手就会卡住候选窗。
                if self.pinyin.is_empty() && !self.phrase_active && !self.association_active {
                    self.note_raw_char(' ');
                    return self.build_response_inner(d);
                }
                // 【v222】触发词只打了前缀（未精确命中，候选为空）时按空格：
                // 把已经吞掉的数字/符号原样上屏，别让「1」凭空消失。
                if self.phrase_active && self.candidates.is_empty() {
                    let lit = std::mem::take(&mut self.phrase_trigger);
                    self.phrase_reset();
                    self.pending_commit = Some(lit);
                    self.last_handled = true;
                    return self.build_response_inner(d);
                }
                if !self.candidates.is_empty() {
                    self.select_candidate_inner(d, self.page_offset + self.highlight, false);
                    self.build_response_inner(d)
                } else {
                    // 【v248】裸拼音护栏（用户 2026-11-01：「打标定物出现了 wuwu」）。
                    //
                    // 走到这里 = 空格时**候选是空的**。旧版二话不说把缓冲原样上屏，
                    // 于是正文里凭空多出一串字母。而"合法拼音却没有候选"本身就该是
                    // 异常态（缓存被清、会话串了、解码没跟上），不是"用户想打英文"。
                    //
                    // 修法：先重算一次候选（幂等，一次解码 ~2ms），
                    //   · 有了 → 就当这次空格是正常选词，上屏首选；
                    //   · 还是空，但整串能**完整切分**成拼音音节 → 吐中文组词结果，
                    //     绝不吐字母（`wuwu` 给「无误」而不是 `wuwu`）；
                    //   · 切不完整（真英文/乱按）→ 下面的老逻辑照旧。
                    let raw = self.pinyin.clone();
                    let ascii_alpha =
                        !raw.is_empty() && raw.chars().all(|c| c.is_ascii_alphabetic());
                    if ascii_alpha {
                        self.redecode(d);
                        if !self.candidates.is_empty() {
                            log::info!(
                                "[RawGuard] 空格时候选为空，重算得到 {} 条（raw={raw:?}）-> 选首选",
                                self.candidates.len()
                            );
                            self.page_offset = 0;
                            self.highlight = 0;
                            self.select_candidate_inner(d, 0, false);
                            return self.build_response_inner(d);
                        }
                        let pr = crate::decoder::engine::decode_pinyin(&raw, &d.dict);
                        if pr.remainder.is_empty() && !pr.syllables_pinyin.is_empty() {
                            let text = if pr.composition.is_empty() {
                                pr.syllables_pinyin.concat()
                            } else {
                                pr.composition.clone()
                            };
                            log::info!(
                                "[RawGuard] 空格+无候选+合法拼音 {raw:?} -> 组词上屏 {text:?}（不吐字母）"
                            );
                            self.pinyin.clear();
                            self.preedit_cache.clear();
                            d.reset();
                            self.reset_candidate_state();
                            self.pending_commit = Some(text.clone());
                            let _ = self.sentence_push(d, &text, "", false);
                            self.last_handled = true;
                            return self.build_response_inner(d);
                        }
                    }
                    if self.pinyin.chars().count() >= 5 && !looks_like_english(&self.pinyin) {
                        // 【v51 乱码】无候选 + 长串 = 乱码清理判定（整串切不出音节）。
                        // 旧版把乱码原文整个上屏 = "下一次打字出现一堆英文"（实测
                        // commit="gjangjgangjgajgjagajgjag"）。改为丢弃缓冲并吞掉空格，
                        // 乱按后回到干净状态；短串（w/zh 等英文输入场景）与英文单词
                        // （comfyui/photoshop 等，looks_like_english）仍走原文上屏。
                        self.pinyin.clear();
                        self.preedit_cache.clear();
                        d.reset();
                        self.reset_candidate_state();
                        self.last_handled = true;
                        return self.build_response_inner(d);
                    }
                    // 无候选：提交拼音原文
                    let text = std::mem::take(&mut self.pinyin);
                    log::info!("[RawGuard] 空格+无候选+非拼音 -> 原文上屏 {text:?}");
                    d.reset();
                    // 【v238】同上：原文上屏后不留残留候选，否则下一次空格会把它吐出来
                    self.reset_candidate_state();
                    self.pending_commit = Some(text.clone());
                    // 【句级学习】原文是字母串 → 纯断句符（结算上一句）
                    let _ = self.sentence_push(d, &text, "", false);
                    self.last_handled = true;
                    self.build_response_inner(d)
                }
            }
            // Backspace
            0x08 => {
                // 【v217】常用语触发中退格：触发词不在拼音缓冲里（是符号/数字），
                // 不能走下面的删拼音逻辑。
                // 【v222】改成**逐位删除**：数字触发词是累积的（1→15→152），
                // 一按退格就整个退出的话用户没法改中间那位数字；删空才退出。
                if self.phrase_active {
                    self.phrase_trigger.pop();
                    if self.phrase_trigger.is_empty() {
                        self.phrase_reset();
                    } else {
                        // 回到前缀态：候选按新的累积串重算（可能为空 = 仍在累积）
                        let t = self.phrase_trigger.clone();
                        self.candidates = self.phrase_exact_hits(d, &t);
                        self.page_offset = 0;
                        self.highlight = 0;
                    }
                    self.last_handled = true;
                    return self.build_response_inner(d);
                }
                if self.pinyin.is_empty() {
                    // 【v228】联想态按退格 = 删正文（本键不接管，交给宿主/游戏），
                    // 顺带把联想候选收起来；否则候选窗会僵在原地挡着屏幕。
                    if self.association_active {
                        self.association_active = false;
                        self.candidates.clear();
                        self.page_offset = 0;
                        self.highlight = 0;
                    }
                    return self.build_response_inner(d);
                }
                self.pinyin.pop();
                if self.multilang_mode() {
                    self.redecode_multilang();
                } else {
                    self.redecode(d);
                }
                self.last_handled = true;
                self.build_response_inner(d)
            }
            // Enter：默认提交拼音原文；EnterSelectsCandidate=1 时选高亮/首选
            0x0D => {
                // 【v238】回车必须和空格同义 —— 只要"有候选、没拼音缓冲"是在
                // 联想态 / 常用语触发态里，回车就是「选高亮候选」。
                //
                // 用户 2026-10-29 报障原话：「输入后回车没法输出⋯空格才是输出字」。
                // 日志实证的链条：裸拼音上屏后 `candidates` 没被清（见下面 raw dump
                // 分支），于是出现「拼音空 + 候选 39 条」的僵尸态：
                //   · 空格走进 `0x20` 的 `!candidates.is_empty()` ⇒ 上屏一条**残留旧词**；
                //   · 回车走进本分支的 `pinyin.is_empty()` 早退 ⇒ 什么都不发生。
                // 两者行为分叉，用户看到的就是「回车没反应、空格却吐字」。
                // 常用语候选态同理：旧实现会 `take(pinyin)` 得到空串，把触发词吞掉
                // 却不上屏任何东西。
                // 【联想 v249】联想态按回车 = **换行**，不是选联想词。
                //
                // v247 已经把回车定案成「只输出打的字母串」。联想态下没有字母串
                // 可输出，那就把回车原样交给宿主，顺便把联想窗收起来 ——
                // 不能让"候选窗里挂着几个词"把换行吞掉（用户会以为回车坏了）。
                if self.association_active
                    && !self.phrase_active
                    && self.pinyin.is_empty()
                    && !self.candidates.is_empty()
                {
                    self.association_active = false;
                    self.candidates.clear();
                    self.page_offset = 0;
                    self.highlight = 0;
                    self.last_handled = false;
                    return self.build_response_inner(d);
                }
                if self.pinyin.is_empty()
                    && (self.association_active || self.phrase_active)
                    && !self.candidates.is_empty()
                {
                    self.select_candidate_inner(d, self.page_offset + self.highlight, true);
                    self.sentence_flush(d);
                    return self.build_response_inner(d);
                }
                if self.pinyin.is_empty() && !self.phrase_active {
                    // 非联想/非常用语的**残留候选**：直接扔掉。
                    // 留着它就是下一次空格的"随机吐词"来源（v238 根因）。
                    self.candidates.clear();
                    self.page_offset = 0;
                    self.highlight = 0;
                    self.association_active = false;
                    return self.build_response_inner(d);
                }
                // 【v222】触发词前缀累积中（无候选）按回车 = 上屏字面数字/符号
                if self.phrase_active && self.candidates.is_empty() {
                    let lit = std::mem::take(&mut self.phrase_trigger);
                    self.phrase_reset();
                    self.pending_commit = Some(lit);
                    self.last_handled = true;
                    return self.build_response_inner(d);
                }
                // 【v247】回车 = 原样输出拼音，**没有第二态**（用户 2026-11-01：
                // 「不需要猜回车内容啊，回车就是直接输出拼音」）。
                //
                // 演进史（每次"更聪明"都换来一次报障）：
                //   · 2026-10-13「comfyui 回车后组字区消失、什么都没上屏」⇒ v51 的吞键是 bug
                //   · 2026-10-28「juese 回车 → 出了 juese（本意角色）」⇒ v235 加"有候选就选"
                //   · 2026-10-30「donghau 回车无法输出拼音」⇒ v241 又补 `edit_fix` 分支
                //   · 2026-11-01「仍然会偶尔按回车后输出文字」⇒ v246 清掉全部 cn_like
                //   · 2026-11-01 稍后「不需要猜回车内容」⇒ v247 连 `EnterSelectsCandidate`
                //     这条开关也一并摘掉，回车只剩"吐原文"一个动作
                //
                // 病根：只要存在第二种可能，用户就得在下一次按键前猜"这次会怎样"。
                // 上屏中文的路径是空格 / 数字 / 点候选，它们不经过 0x0D。
                // 🔴 以后不要再往这里加任何判据或开关。
                let text = std::mem::take(&mut self.pinyin);
                // 【v248】留痕：回车原样上屏是**设计行为**（用户定案），但用户报障时
                // 无法区分"我按了回车"和"输入法自己吐字母"。打一条日志，下次看
                // 引擎日志就知道这串字母是哪条路出来的。
                log::info!("[RawGuard] 回车原样上屏 {text:?}");
                d.reset();
                // 【v238 根因】裸拼音（英文原文）上屏后必须把**候选一起清掉**。
                // 不清的话就留下「拼音空 + 候选 N 条」的僵尸态：下一次回车什么都不做、
                // 下一次空格却把第一条残留候选当"选词"吐进正文（用户 2026-10-29 报障：
                // 「回车没法输出⋯空格才是输出字」）。日志实证：commit="maya" 之后
                // 响应里 candidates 仍然是 39 条。
                self.reset_candidate_state();
                self.pending_commit = Some(text.clone());
                // 【句级学习】原文是字母串 → 纯断句符；回车再显式结算一次
                let _ = self.sentence_push(d, &text, "", false);
                self.sentence_flush(d);
                self.last_handled = true;
                self.build_response_inner(d)
            }
            // Esc：清除组词
            0x1B => {
                // 【v217】常用语候选态按 Esc：放弃候选回到干净状态。
                // 【v222】改成**字面还原**：触发词（`@` / `152`）已经被吞进触发态，
                // 只清状态不上屏就是字符凭空消失（`@` 按 Esc 后 @ 没了）。
                // 现在 Esc = 不用常用语，但打出来的字符照常留在正文里。
                if self.phrase_active {
                    let lit = std::mem::take(&mut self.phrase_trigger);
                    self.phrase_reset();
                    if !lit.is_empty() {
                        let _ = self.sentence_push(d, &lit, "", false);
                        self.pending_commit = Some(lit);
                    }
                    self.last_handled = true;
                    return self.build_response_inner(d);
                }
                if self.pinyin.is_empty() {
                    // 联想态 Esc = 收起联想，然后**放行**（Esc 归宿主：关弹窗/取消）
                    if self.association_active {
                        self.association_active = false;
                        self.candidates.clear();
                        self.page_offset = 0;
                        self.highlight = 0;
                        self.last_handled = false;
                    }
                    return self.build_response_inner(d);
                }
                self.pinyin.clear();
            self.preedit_cache.clear();
                self.phrase_accum.clear();
                self.phrase_key.clear();
                d.reset();
                self.redecode(d);
                // 【句级学习】Esc = 放弃当前句，已上屏片段照样结算
                self.sentence_flush(d);
                self.last_handled = true;
                self.build_response_inner(d)
            }
            // 数字：候选选择 / 常用语数字触发词
            0x30..=0x39 => {
                let digit = char::from_u32(vkey).unwrap_or('0');
                // 【v218】数字触发词按需接管：未组词时先看这串数字是不是某条
                // 常用语触发词的前缀。命中才进候选态；不命中一律原样下发，
                // 数字键在别处（输入数量、选候选）的语义完全不变。
                // 用户 2026-10-20 的要求原话：「数字键如果有常用语，那就显示候选，
                // 没有就不显示好了」。
                //
                // 【v222 修正】「命中」现在指**精确命中才出候选**（见
                // `phrase_step_digit`）。旧的「前缀命中就出候选」让用户打一个 `1`
                // 就弹手机号候选，体验是「我没打完怎么就出来了」。
                if self.phrase_active {
                    // 还能往更长的触发词上接 → 继续接（优先于「数字选中候选」，
                    // 否则 152 这种触发词的候选永远凑不全）
                    if let Some(resp) = self.phrase_step_digit(d, digit) {
                        return resp;
                    }
                    // 接不下去 → 当前串若精确命中，数字就是选候选（0 不选；
                    // 越界不选——绝不能像旧逻辑那样静默吞键）
                    let idx = (vkey - 0x30) as usize;
                    if idx >= 1 && self.page_offset + idx - 1 < self.candidates.len() {
                        self.select_candidate_inner(d, self.page_offset + idx - 1, true);
                        return self.build_response_inner(d);
                    }
                    // 既接不下去也不是有效候选位 → 说明这串数字不是常用语，
                    // 把已经吞掉的触发词 + 这个数字原样还回去（否则前半截数字
                    // 凭空消失；用户实测「按和触发词第二位不同的数字打不出东西」）
                    let lit = format!("{}{}", self.phrase_trigger, digit);
                    self.phrase_reset();
                    let _ = self.sentence_push(d, &lit, "", false);
                    self.pending_commit = Some(lit);
                    self.last_handled = true;
                    return self.build_response_inner(d);
                }
                if self.pinyin.is_empty() && !self.association_active {
                    if let Some(resp) = self.phrase_step_digit(d, digit) {
                        return resp;
                    }
                    // 不是触发词前缀 → 放行给应用（数字原样输入）；记进尾部上下文
                    self.note_raw_char(digit);
                    return self.build_response_inner(d);
                }
                let idx = (vkey - 0x30) as usize;
                if idx == 0 {
                    // 数字 0：不选（直通）
                    return self.build_response_inner(d);
                }
                self.select_candidate_inner(d, self.page_offset + idx - 1, true);
                self.build_response_inner(d)
            }
            // 翻页：- 上一页 / = 下一页；PgUp/PgDn；方向键移动高亮
            0xBD | 0x21 => {
                if self.pinyin.is_empty() && !self.association_active {
                    return self.build_response_inner(d);
                }
                self.page_offset = self.page_offset.saturating_sub(self.page_size.max(1) * 5);
                self.last_handled = true;
                self.build_response_inner(d)
            }
            0xBB | 0x22 => {
                if self.pinyin.is_empty() && !self.association_active {
                    return self.build_response_inner(d);
                }
                let ps = self.page_size.max(1) * 5;
                if self.page_offset + ps < self.candidates.len() {
                    self.page_offset += ps;
                }
                self.last_handled = true;
                self.build_response_inner(d)
            }
            // 左右/上下/Tab：移动候选高亮；到头则翻页
            0x25 | 0x27 | 0x26 | 0x28 | 0x09 => {
                if self.pinyin.is_empty() && !self.association_active {
                    return self.build_response_inner(d);
                }
                let n = self.candidates.len();
                let step = self.page_size.clamp(3, 9).max(1);
                match vkey {
                    0x25 | 0x26 => {
                        // Left / Up
                        if self.highlight == 0 {
                            let ps = step * 5;
                            self.page_offset = self.page_offset.saturating_sub(ps);
                            self.highlight = step.saturating_sub(1);
                        } else {
                            self.highlight -= 1;
                        }
                    }
                    0x27 | 0x28 | 0x09 => {
                        // Right / Down / Tab
                        if self.highlight + 1 < step && self.page_offset + self.highlight + 1 < n {
                            self.highlight += 1;
                        } else {
                            let ps = step * 5;
                            if self.page_offset + ps < n {
                                self.page_offset += ps;
                                self.highlight = 0;
                            } else if self.page_offset + self.highlight + 1 < n {
                                self.highlight += 1;
                            }
                        }
                    }
                    _ => {}
                }
                self.last_handled = true;
                self.build_response_inner(d)
            }
            _ => {
                // 【v385】放行给宿主的可打印 ASCII（数字/符号等）：记进尾部上下文，
                // 让下一次标点判断知道光标前是什么字符（如时间冒号半角）。
                if ch.is_ascii() && !ch.is_ascii_control() {
                    self.note_raw_char(ch);
                }
                self.build_response_inner(d)
            }
        }
    }

    /// 常用语**精确命中**的候选：只认 `word_by_code` 里整串相等的键。
    ///
    /// 【v222】此前用的是「前缀匹配就出候选」：存了 `152` → 手机号时按一个
    /// `1` 就弹候选，用户第一反应就是「我只打了一个数字怎么就有候选了」。
    /// 现在的语义按用户要求改成「**完全打出触发词才出候选**」：前缀阶段只
    /// 在组字区累积（可见但不弹窗），整串命中才弹。
    fn phrase_exact_hits(&self, d: &crate::decoder::session::DecoderSession, code: &str) -> Vec<(String, String)> {
        let Some(list) = d.dict.word_by_code.get(code) else {
            return Vec::new();
        };
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let mut out: Vec<(String, String)> = Vec::new();
        for (w, _) in list {
            if seen.insert(w.as_str()) {
                out.push((w.clone(), "语".to_string()));
                if out.len() >= 32 {
                    break;
                }
            }
        }
        out
    }

    /// 是否存在**以 `prefix` 开头**的触发词（含精确）。
    ///
    /// `word_by_code` 只装自定义常用语（`load_custom_phrases_path` 写入），
    /// 不是几十万条的拼音表，所以这里直接遍历键做前缀匹配是安全的
    /// （条目数为个位数~几十，单次按键微秒级）。
    fn phrase_has_prefix(&self, d: &crate::decoder::session::DecoderSession, prefix: &str) -> bool {
        !prefix.is_empty() && d.dict.word_by_code.keys().any(|k| k.starts_with(prefix))
    }

    /// 退出常用语触发态（不动 `pending_commit`）。
    /// 清空候选列表与翻页/高亮游标（不含拼音缓冲）。
    ///
    /// 【v238】这是一组必须**成组**清掉的量：`candidates` / `page_offset` /
    /// `highlight` 三个是一份"当前候选视图"，留下任何一份都会让后续的空格/回车
    /// 按旧视图行为 —— 见 0x0D 分支的报障注释。
    fn reset_candidate_state(&mut self) {
        self.candidates.clear();
        self.page_offset = 0;
        self.highlight = 0;
    }

    fn phrase_reset(&mut self) {
        self.phrase_active = false;
        self.phrase_trigger.clear();
        self.candidates.clear();
        self.page_offset = 0;
        self.highlight = 0;
    }

    /// 数字触发词步进：把 `digit` 接到当前触发词后面。
    ///
    /// 返回 `Some(响应)` = 已消费该数字键；`None` = 与常用语无关，
    /// 调用方按原语义处理（直通数字 / 选候选 / 还原字面）。
    ///
    /// 【v222】候选只在**整串精确命中**时填充：`1`→`15` 这种前缀阶段
    /// `candidates` 为空（组字区仍显示累积串），避免「按一个数字就弹候选」。
    fn phrase_step_digit(&mut self, d: &mut crate::decoder::session::DecoderSession, digit: char) -> Option<TsfResponse> {
        let next = format!("{}{}", self.phrase_trigger, digit);
        if !self.phrase_has_prefix(d, &next) {
            return None;
        }
        self.phrase_trigger = next.clone();
        self.phrase_active = true;
        self.candidates = self.phrase_exact_hits(d, &next);
        self.page_offset = 0;
        self.highlight = 0;
        self.last_handled = true;
        Some(self.build_response_inner(d))
    }

    /// 选择候选：整词上屏或选词续打
    pub fn select_candidate(&mut self, index: usize) {
        let dec_arc = self.dec.clone();
        let mut dec_guard = dec_arc.lock().unwrap_or_else(|e| e.into_inner());
        let d = &mut *dec_guard;
        self.select_candidate_inner(d, index, true);
    }

    fn select_candidate_inner(
        &mut self,
        d: &mut crate::decoder::session::DecoderSession,
        index: usize,
        // 是否用户**显式**选择（数字键 / 回车 / 鼠标点击）。
        // 空格上屏第一候选 = false —— 那是引擎自己的默认判断，不是用户的选择。
        explicit: bool,
    ) {
        // 【v350】先留一份「提交前的完整拼音」再动缓冲，供 DLL 的退格回溯使用：
        // 部分选词后 `self.pinyin` 只剩残余（"cu"），而用户要退回的是整串
        // （"zhenbucuo"）。放在所有分支之前，常用语/英文/联想这些分支也会带上，
        // 它们本来就没有残余拼音，多带一份不会误伤。
        self.last_full_pinyin = self.pinyin.clone();
        // 英文补全候选：选中后只提交单词（不追加空格），清空英文缓冲；空格键不会走这里。
        if self.ascii_mode && self.en_completion && !self.en_input.is_empty() {
            let chosen = self
                .candidates
                .get(index)
                .map(|(w, _)| w.clone())
                .unwrap_or_else(|| self.en_input.clone());
            self.en_input.clear();
            self.candidates.clear();
            self.page_offset = 0;
            self.highlight = 0;
            self.last_commit_text = chosen.clone();
            self.last_commit_ms = Self::now_ms_u64();
            self.pending_commit = Some(chosen);
            self.last_handled = true;
            return;
        }
        // 【v238】下标越界必须回落到首选，不能静默 return。
        // 旧实现 `let Some(..) = self.candidates.get(index) else { return }`：一旦
        // `page_offset + highlight` 越界（翻页后候选变少、或者状态被别的分支改过），
        // 回车/空格就"按了没反应"且拼音原地不动 —— 用户看到的就是「回车没法输出」。
        let index = if index < self.candidates.len() { index } else { 0 };
        let Some((word, cmt)) = self.candidates.get(index) else {
            return;
        };
        // 【v217】常用语候选：整条直接上屏，不进自学习、不走续打。
        // 触发词是符号/数字，没有拼音 key 可归位，混进自学习会污染词库。
        if cmt == "语" || self.phrase_active {
            let w = word.clone();
            let trig = std::mem::take(&mut self.phrase_trigger);
            // 【v218】符号触发词要跟正文一起上屏：配了 `@` → qq.com，用户按下的
            // `@` 被输入法吃掉后如果只上屏 `qq.com`，邮箱就少了 `@`（这就是
            // 「@ 会被吞」的实际观感）。数字触发词（152 → 152xxxxxxxx）词条本身
            // 已带前缀，不重复拼。
            let symbol_trigger = !trig.is_empty()
                && !trig.chars().all(|c| c.is_ascii_alphanumeric());
            let text = if symbol_trigger && !w.starts_with(&trig) {
                format!("{trig}{w}")
            } else {
                w
            };
            log::info!("[Phrase] commit phrase via trigger={trig}: {text}");
            self.pinyin.clear();
            self.preedit_cache.clear();
            d.reset();
            self.candidates.clear();
            self.page_offset = 0;
            self.highlight = 0;
            self.phrase_active = false;
            // 常用语文本按断句符结算：不含中文时等价于断句
            let _ = self.sentence_push(d, &text, "", true);
            self.pending_commit = Some(text);
            self.last_handled = true;
            return;
        }
        // 多语言转写候选：直接上屏，不进自学习（假候选没有拼音 key 可归位）
        if self.multilang_mode() {
            let w = word.clone();
            log::info!("[Multilang] commit transliteration: {w}");
            self.pinyin.clear();
            self.preedit_cache.clear();
            self.candidates.clear();
            self.page_offset = 0;
            self.highlight = 0;
            self.pending_commit = Some(w);
            self.last_handled = true;
            return;
        }
        // 【v382】五笔候选：整词直接上屏，清空码串；不进自学习（没有拼音 key 可归位）
        if self.schema == 2 {
            let w = word.clone();
            log::info!("[Wubi] commit: {w}");
            self.pinyin.clear();
            self.preedit_cache.clear();
            d.reset();
            self.candidates.clear();
            self.page_offset = 0;
            self.highlight = 0;
            self.pending_commit = Some(w);
            self.last_handled = true;
            return;
        }
        // 英文直输项（python/photoshop 等）：原样上屏，不进自学习（假候选没有
        // 拼音 key 可归位，混进去会在 user_dict 里生成一条 python→python 的垃圾）。
        if cmt == "英" {
            let w = word.clone();
            log::info!("[English] commit literal word: {w}");
            self.pinyin.clear();
            self.preedit_cache.clear();
            d.reset();
            self.candidates.clear();
            self.page_offset = 0;
            self.highlight = 0;
            // 英文单词 = 句中的独立片段，按断句符结算上一句
            let _ = self.sentence_push(d, &w, "", true);
            self.pending_commit = Some(w);
            self.last_handled = true;
            return;
        }
        // 【v289】「当前输入的延伸」候选：当前拼音还没上屏，选中即**整词上屏**。
        //
        // 不能走下面的「联」分支：那条分支会把上文词前缀剥掉只追加后缀 ——
        // 对「你好」这种整词来说，剥完就只剩「好」，正文里冒出一个孤零零的「好」。
        if cmt == "延" {
            let w = word.clone();
            log::info!("[Assoc] commit input extension: {w}");
            self.pinyin.clear();
            self.preedit_cache.clear();
            d.reset();
            self.phrase_accum.clear();
            self.phrase_key.clear();
            // 用户是"打拼音选中了这个词"，按正常选词学习（key 用词自身拼音）
            self.note_commit(d, &w);
            let _ = self.sentence_push(d, &w, "", true);
            self.candidates.clear();
            self.page_offset = 0;
            self.highlight = 0;
            self.association_active = false;
            self.pending_commit = Some(w);
            self.last_handled = true;
            return;
        }
        // 【联想 v249】联想候选：**追加**到正文，不进自学习、不碰拼音缓冲。
        //
        // 不能落进下面的通用选词逻辑：那条路要拿 `pinyin` 反推学习 key、判剩余
        // 拼音、拼句级片段，而联想态下 `pinyin` 是空的 —— 混进去就会生成
        // `key=""` 的垃圾词条，或者把已经上屏的词再学一遍。
        if cmt == "联" {
            // 【v287】联想候选显示为「上文词 + 联想词」，而上文词早就上屏了 ——
            // 这里只能追加**后缀**，否则正文变成「我我知道」。
            let prefix = self.last_commit_text.clone();
            let w = match word.strip_prefix(prefix.as_str()) {
                Some(s) if !s.is_empty() => s.to_string(),
                _ => word.clone(),
            };
            self.pinyin.clear();
            self.preedit_cache.clear();
            d.reset();
            self.phrase_accum.clear();
            self.phrase_key.clear();
            log::info!("[Assoc] commit continuation: {w}");
            // 句级学习：联想词是输入框里的一个片段（显式选择），但没拼音可学，
            // 只让片段链保持连续，方便后续组合判断
            let _ = self.sentence_push(d, &w, "", true);
            self.note_commit(d, &w);
            // 链式联想：拿刚上屏的这个词继续猜下一个
            // 【v285】上屏后不再挂联想窗（用户 2026-11-16 定案）：清空候选，
            // 候选窗在提交完成的那一刻就收起；联想词改为下次组词时内联进主候选，
            // 见 `append_inline_association`。
            self.candidates.clear();
            self.association_active = false;
            self.pending_commit = Some(w);
            self.last_handled = true;
            return;
        }
        // 译文项：直接上屏，不进自学习
        if cmt == "译" {            let w = word.clone();
            log::info!("[QuickTranslate] commit translation: {w}");
            self.pinyin.clear();
            self.preedit_cache.clear();
            d.reset();
            self.candidates.clear();
            self.page_offset = 0;
            self.highlight = 0;
            // 【句级学习】译文通常是英文 → 断句符（结算上一句）
            let _ = self.sentence_push(d, &w, "", true);
            self.pending_commit = Some(w);
            self.last_handled = true;
            return;
        }
        let word = word.clone();
        // 【v53 自学习】记录用户选词到个人词库并落盘。桌面路径此前从未调用
        // record_user_choice（只有 Android JNI / 测试调用），导致 user_dict.yaml
        // 根本不生成、自学习全部丢失（用户："连之前自学习的词库都丢失了"）。
        // key 传当前完整输入缓冲，canonical_pinyin_key 会按词反推规范读音
        // （单字 你→ni、多字 你好→nihao），部分选词也能正确归位。
        let full_input = self.pinyin.clone();
        // 【v233】单字 + 空格自动上屏 ⇒ **不学习**。
        //
        // 空格默认上屏第一候选，那是引擎自己的判断，用户并没有"选"它。
        // 旧行为把它当成一次显式选择记进个人词库（EXACT_LEARN_PRIORITY 优先级
        // 远高于主词库词频），于是：某次首选是错字（如 tian→填）→ 被记住
        // → 下次还排第 1 → 再被记住 …… 自我强化成死循环，用户体感就是
        // "打字越来越乱、尽出莫名其妙的字"。单字首选交给主词库词频决定。
        let skip_single_char_learn = word.chars().count() == 1 && !explicit;
        // 【准确率统计 20261227】选词前采样三个口径（只读哈希查询，不写盘、不抢统计锁）：
        //  - 首选命中：用户选的是当前候选第 1 位；
        //  - 自学习命中：这个词在本次选择之前已在自学习词库中（自学习排名帮到了这次选择）；
        //  - 重排采纳：本次首位正是 P1 语言模型重排刚提上来的词。
        {
            let stat_learned = d.learned_before(0, &full_input, &word);
            crate::stats::acc::on_pick(index == 0, stat_learned);
            if let Some((rk, rw)) = self.rerank_pending.take() {
                if rk == full_input && rw == word {
                    crate::stats::acc::on_rerank_hit();
                }
            }
        }
        let mut trace_misselect_of: Option<String> = None;
        let learn_signal = if explicit {
            crate::decoder::user_dict::LearningSignal::Explicit
        } else {
            crate::decoder::user_dict::LearningSignal::DefaultAccept
        };
        if !word.is_empty() && !full_input.is_empty() && !skip_single_char_learn {
            d.record_user_choice_with_signal(0, &full_input, &word, "", learn_signal);
            // 内存即时生效（record_user_choice 内已 apply_entry），磁盘写限频 3s。
            self.user_dict_dirty = true;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            // 【v-s1 误选降权】同一 key 30 秒内连续选择不同词 → 判定前词为误选
            // （用户选了 A 发现不对又选 B），从个人词库移除 A，避免垃圾词恶性循环。
            if !self.last_choice_key.is_empty()
                && self.last_choice_key == full_input
                && self.last_choice_word != word
                && now.saturating_sub(self.last_choice_ms) < 30_000
            {
                trace_misselect_of = Some(self.last_choice_word.clone());
                crate::stats::acc::on_misselect();
                d.user_dict.remove(0, &self.last_choice_key, &self.last_choice_word);
                self.user_dict_dirty = true;
            }
            self.last_choice_key = full_input.clone();
            self.last_choice_word = word.clone();
            self.last_choice_ms = now;
            // 按键路径【不写盘】：只标脏，由 daemon 的后台线程按 USER_DICT_SAVE_INTERVAL
            // 合并落盘（Reset / 空闲复位仍会立即 flush）。此前这里同步 save 一次，
            // 300KB 写盘发生在引擎全局锁内、直接拖慢下一次按键。
        }
        // 【PC 选择轨迹】记录按键码、当时候选序列、选中项、上文尾部与误选负反馈信号（非阻塞异步入队）
        {
            let trace_cands: Vec<String> =
                self.candidates.iter().take(10).map(|(w, _)| w.clone()).collect();
            let trace_ctx = if Self::now_ms_u64().saturating_sub(self.raw_tail_ms) <= 60_000 {
                self.raw_tail.clone()
            } else {
                String::new()
            };
            crate::lm_rerank::trace_event(serde_json::json!({
                "platform": "pc",
                "code": full_input,
                "preedit": self.preedit_cache,
                "cands": trace_cands,
                "index": index,
                "word": word,
                "explicit": explicit,
                "context": trace_ctx,
                "misselect_of": trace_misselect_of,
                "schema": self.schema,
                "dp_scheme": self.dp_scheme,
                "keyboard": if self.schema == 1 { "double_pinyin" } else { "full_pinyin" },
                "signal": learn_signal.code(),
            }));
        }
        // 判断剩余拼音（选词续打）
        let remaining = d.pinyin_input_remaining(&word);
        if remaining.is_empty() {
            // 整词结束：拼接学习（唯+美 → weimei→唯美）
            if !self.phrase_accum.is_empty() {
                let whole = format!("{}{}", self.phrase_accum, word);
                let key = if self.phrase_key.is_empty() {
                    full_input.clone()
                } else {
                    self.phrase_key.clone()
                };
                if whole.chars().count() >= 2 && !key.is_empty() {
                    d.record_user_choice_with_signal(
                        0,
                        &key,
                        &whole,
                        "",
                        crate::decoder::user_dict::LearningSignal::SentenceCombo,
                    );
                    self.user_dict_dirty = true;
                }
                self.phrase_accum.clear();
                self.phrase_key.clear();
            }
            let commit = word;
            self.pinyin.clear();
            self.preedit_cache.clear();
            // 【v373】整串已经全部上屏 —— 立刻丢掉「提交前整串」。
            //
            // 这个字段原本只给 DLL 的退格回溯用（`TsfResponse::full_pinyin`），
            // 但以前从不清理，于是**上一轮**的整串会挂到后面每一次响应上：
            // 用户打完「输入法」全部上屏，再打新的一段、上屏一个词，DLL 拿到的
            // full_pinyin 还是 "shurufa" ⇒ 建了一个指向旧整串的快照 ⇒ 退格把
            // 早已输出完毕的结果又回溯出来（用户 2026-12-06 复报的正是这个）。
            // 部分选词（remaining 非空）不清，那种情况**才**需要回溯整串。
            self.last_full_pinyin.clear();
            d.reset();
            // 【句级学习】整词上屏 = 输入框里多了一个片段（显式选择）
            let _ = self.sentence_push(d, &commit, &full_input, true);
            // 【联想 v249】记「上一段 → 这一段」，联想靠它越用越准
            self.note_commit(d, &commit);
            // 【联想】整词上屏后进入联想态：用刚上屏的词触发"短词匹配长句"，
            // 候选窗保留联想结果（composing=false 但 candidates 非空 → 候选窗仍显示）。
            // 打字即清：下一次按键 redecode 会清空 candidates、退出联想态。
            //
            // 【v229】游戏通道关掉联想（`association_enabled=false`，由引擎按 sid=0 设置）：
            // 游戏里上屏后候选窗挂着联想词，用户按数字想输数字、按空格想打空格，
            // 却被当成"选联想词" ⇒ 输入框里不断冒出毫不相干的词（用户实测：
            // 「模拟农场吧」之后每按一下数字/空格就多出一串莫名其妙的内容）。
            // 组词中按 1-9 选候选不受影响，这条只关"上屏之后的联想"。
            // 【v285】上屏即收窗：不再 refill_association（旧方案会留下一个
            // "只装联想词"的候选窗，用户明确不要）。联想词改在下次组词时
            // 内联进主候选（见 `append_inline_association`）。
            self.candidates.clear();
            self.association_active = false;
            self.last_handled = true;
            self.pending_commit = Some(commit);
        } else {
            // 续打剩余拼音：累积拼接学习
            if self.phrase_accum.is_empty() {
                self.phrase_key = full_input.clone();
            }
            self.phrase_accum.push_str(&word);
            // 【句级学习】续打的每一段也是输入框里的一个片段（显式选择）。
            // 片段拼音取「本次输入被该词消费掉的前缀」（wuh 选 芜湖 → wuhu，
            // 由 canonical_fragment_key 规范化），剩余部分留给下一段。
            let consumed = if !remaining.is_empty() && full_input.ends_with(&remaining) {
                full_input[..full_input.len() - remaining.len()].to_string()
            } else {
                full_input.clone()
            };
            let _ = self.sentence_push(d, &word, &consumed, true);
            self.pinyin = remaining;
            self.redecode(d);
            self.last_handled = true;
            self.pending_commit = Some(word);
        }
    }

    // ── 【v385】标点智能 ────────────────────────────────────────────────
    //
    // 引擎看不到宿主编辑框里的原文，只能看到经过自己的按键与提交。这里维护
    // 一份「离光标最近的尾部文本」(raw_tail) 作为最小上下文，支撑三件事：
    //   1) 中文引号/书名号配对：`"` 交替输出 “ / ”，`'` 交替 ‘/’，句末复位；
    //   2) 数字后的 `.` / `:` 保持半角（3.14、12:30 不该变成 3。14 / 12：30）；
    //   3) 中英之间自动补空格（上屏片段紧邻中英边界时在交界处补一个半角空格）。
    fn now_ms_u64() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    }

    fn note_raw_char(&mut self, ch: char) {
        let mut s = String::new();
        s.push(ch);
        self.note_raw_text(&s);
    }

    /// 记下刚上屏/放行到正文的一段文本的尾部（最多保留 16 个字符）。
    fn note_raw_text(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.raw_tail.push_str(s);
        let n = self.raw_tail.chars().count();
        if n > 16 {
            self.raw_tail = self.raw_tail.chars().skip(n - 16).collect();
        }
        self.raw_tail_ms = Self::now_ms_u64();
    }

    /// 当前尾部是否以半角数字结尾（且足够新，避免几分钟前打的数字干扰）。
    fn tail_ends_with_digit(&self) -> bool {
        let now = Self::now_ms_u64();
        now.saturating_sub(self.raw_tail_ms) <= 15_000
            && self.raw_tail.chars().last().map_or(false, |c| c.is_ascii_digit())
    }

    /// 中文字符判断（CJK 统一表意文字 + 扩展 A + 兼容区，足够覆盖日常输入）。
    fn is_cjk_char(c: char) -> bool {
        matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
    }

    /// 中文标点模式下的「智能标点」：返回 Some(实际要上屏的字符串) 表示引擎接管，
    /// None 表示该符号不归标点智能管（照旧放行给宿主）。
    ///
    /// 与 `map_punct` 的区别：
    ///   · `"` `'` `[` `]` 也纳入映射（此前这几个在中文态原样输出半角）；
    ///   · `"` `'` 按开合交替（配对）；
    ///   · 数字后的 `.` / `:` 保持半角（时间 12:30、小数 3.14）。
    fn smart_punct(&mut self, ch: char) -> Option<String> {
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
                if self.tail_ends_with_digit() {
                    "."
                } else {
                    "。"
                }
            }
            ':' => {
                if self.tail_ends_with_digit() {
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
        // 句末标点关闭引号态：下一句的第一个引号应重新从左引号开始
        if matches!(out, "。" | "！" | "？") {
            self.cn_quote_open = false;
            self.cn_quote_single_open = false;
        }
        let out = out.to_string();
        self.note_raw_text(&out);
        Some(out)
    }

    /// 记一笔「刚刚上屏了一段非选词文本（标点/触发词等）」：更新联想上下文与尾部，
    /// 不写 seq 搭配（标点和词的搭配对联想没用）。
    fn note_text_emit(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.last_commit_text = s.to_string();
        self.last_commit_ms = Self::now_ms_u64();
        self.note_raw_text(s);
    }

    /// 【v385】中英之间自动补空格：当上一次上屏的末尾与本次开头恰好跨语言边界时，
    /// 在交界处补一个半角空格（中文后接英文/数字、英文/数字后接中文）。
    /// 返回补好空格后的文本；不满足条件原样返回。
    fn apply_cn_en_space(&mut self, commit: &str) -> String {
        let now = Self::now_ms_u64();
        // 间隔太久（>15s）不当成同一段连续文本，避免把两次无关输入拼上空格
        if self.last_commit_text.is_empty() || now.saturating_sub(self.last_commit_ms) > 15_000 {
            return commit.to_string();
        }
        let prev_ch = match self.last_commit_text.chars().last() {
            Some(c) => c,
            None => return commit.to_string(),
        };
        let cur_ch = match commit.chars().next() {
            Some(c) => c,
            None => return commit.to_string(),
        };
        let prev_cjk = Self::is_cjk_char(prev_ch);
        let prev_ascii = prev_ch.is_ascii_alphanumeric();
        let cur_cjk = Self::is_cjk_char(cur_ch);
        let cur_ascii = cur_ch.is_ascii_alphanumeric();
        if (prev_cjk && cur_ascii) || (prev_ascii && cur_cjk) {
            return format!(" {commit}");
        }
        commit.to_string()
    }

    /// 【联想 v249】记一笔「上一段 → 这一段」的搭配。
    ///
    /// 只在**时间上连续**的两次上屏（≤ `SENTENCE_GAP_MS`）之间记：隔了半分钟
    /// 的两段话硬凑成"搭配"只会污染联想。非中文/超长片段由 `record_seq` 自己挡。
    fn note_commit(&mut self, d: &mut crate::decoder::session::DecoderSession, word: &str) {
        if word.is_empty() {
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        if !self.last_commit_text.is_empty() && now.saturating_sub(self.last_commit_ms) <= SENTENCE_GAP_MS
        {
            let prev = self.last_commit_text.clone();
            d.user_dict.record_seq(&prev, word);
            self.user_dict_dirty = true;
        }
        self.last_commit_text = word.to_string();
        self.last_commit_ms = now;
    }

    /// 【v285】把联想词内联进当前候选列表尾部（替代旧的"上屏后常驻联想窗"）。
    ///
    /// 三个约束：
    /// 1) 只在**组词中**追加（`pinyin` 非空）。上屏后 `pinyin` 为空、`candidates`
    ///    也被清空，候选窗随之收起 —— 不会再出现"上屏完还挂着一个只装联想词的窗"。
    /// 2) 只追加到**尾部**，绝不插到高位：打 `da` 要的是「大/打/达」，联想词必须
    ///    排后面（与 v248「首位只给高度匹配项」一致）。
    /// 3) 带「联」标记：选中它走 `select_candidate_inner` 的追加分支
    ///    （不重算拼音、不进自学习、不覆盖已上屏内容）。
    ///
    /// 性能：联想是全词库扫描，同一段上屏文本只算一次并缓存，键入期间直接取缓存。
    fn append_inline_association(&mut self, d: &mut crate::decoder::session::DecoderSession) {
        // 注意：不再要求 `last_commit_text` 非空 —— 「当前输入的延伸」不需要上文，
        // 刚打开输入法第一次打 `ni` 也应该看到「你好/你们」这类延伸词。
        if !self.association_enabled {
            return;
        }
        if self.pinyin.is_empty() || self.phrase_active {
            return;
        }
        // 只有中文拼音态才给联想：英文/多语言直输时往英文候选里塞中文词是干扰。
        if !matches!(self.schema, 0 | 1) || self.input_lang != "zh" {
            return;
        }
        // 上文词为空时 `associate("")` 会直接返回空，不需要额外判空。
        if self.inline_assoc_for != self.last_commit_text {
            self.inline_assoc_list = d.associate(&self.last_commit_text, ASSOC_INLINE);
            self.inline_assoc_for = self.last_commit_text.clone();
        }
        // 【关键】插在**第 1 页最后一行**，而不是整个候选列表的末尾。
        //
        // 踩过的坑（v285 第一版就是这么错的）：`build_response_inner` 只回传
        // `page_size * 5` 条候选，而单字母（`h`/`x`）的候选动辄 45 条 —— 追加到
        // 列表最末尾的联想词直接落在回传窗口之外，DLL 根本收不到，用户看到的
        // 就是"联想开着但一个联想词都没有"。
        //
        // 放在第 1 页最后一行：不需要翻页就能看到，代价只是挤掉第 1 页末三位的
        // 低概率候选（它们顺延到第 2 页，仍然可选）。
        let insert_at = self
            .page_size
            .max(1)
            .saturating_sub(ASSOC_INLINE + ASSOC_EXT)
            .min(self.candidates.len());
        let mut pos = insert_at;
        let mut added = 0usize;

        // ── 源 B（v289 用户要求）：「当前输入的延伸」 ────────────────────────────
        //
        // 用户原话："我们要联想的是两部分，一部分是当前输入框中已经输入部分的
        // 后续延伸，还有一部分是当前输入的延伸"。
        //
        // 上一版只有后者（`associate(last_commit)`），所以打 `ni` 时尾部挂的是
        // 「了但是/了吗/了啊」—— 全是上文「了」的延续，和用户此刻打的 `ni`
        // **毫无关系**，看起来就像"乱塞的"。
        //
        // 现在补上「当前输入的延伸」：拿当前拼音的头两个字位（你/拟…），列出以它
        // 开头的常用整词（你好/你们…），显示**整词**、选中即整词上屏。
        // 顺序上放在上文联想**前面**：用户正在打的字，相关性永远高于上文延续。
        let heads: Vec<char> = self
            .candidates
            .iter()
            .filter(|(w, cm)| {
                w.chars().count() == 1 && cm != "联" && cm != "延" && cm != "译"
            })
            .take(2)
            .filter_map(|(w, _)| w.chars().next())
            .collect();
        let heads_len = heads.len();
        let mut ext_added = 0usize;
        for &h in &heads {
            if ext_added >= ASSOC_EXT {
                break;
            }
            for w in d.words_starting_with(h, ASSOC_EXT) {
                if ext_added >= ASSOC_EXT {
                    break;
                }
                if self.candidates.iter().any(|(x, _)| x == &w) {
                    continue;
                }
                self.candidates.insert(pos, (w, "延".to_string()));
                pos += 1;
                ext_added += 1;
            }
        }
        // 【v356】降为 debug：这一行**每个按键**都要打（单日上万条），而它只是
        // 联想扩展计数，没有任何故障判据价值。留 info 的代价是日志量翻倍。
        log::debug!(
            "[AssocExt] pinyin={:?} heads={} ext={} cand_before_insert={}",
            self.pinyin,
            heads_len,
            ext_added,
            self.candidates.len()
        );
        // 【v290 用户报障】"打了 wo 没上屏，直接按数字选联想词，上屏后发现不一致"。
        //
        // 根因：v287 起「上文联想」显示成 `前缀+后缀`（我希望），但上屏只追加后缀
        // （希望）—— 这套"显示≠上屏"的写法本来只适用于**已取消的独立联想窗**
        // （那时前缀早就躺在正文里）。现在联想并进了组词中的候选列表，用户看到的
        // 是候选 `我希望`，选完正文里只多出 `希望`，自然觉得"不一致"。
        //
        // 而且前缀是否真的在正文末尾，引擎其实无法保证（用户可能已经退格过），
        // 一旦对不上就是实打实的错字。所以：**组词中的联想一律显示后缀原文**，
        // 显示即上屏，不玩前缀戏法。
        let prefix = String::new();
        for w in self.inline_assoc_list.clone() {
            if added >= ASSOC_INLINE {
                break;
            }
            // 联想词本身已以上文词开头（学到了「我知道了」这种整串）→ 不再叠前缀
            let disp = if prefix.is_empty() || w.starts_with(&prefix) {
                w
            } else {
                format!("{prefix}{w}")
            };
            if self.candidates.iter().any(|(x, _)| x == &disp) {
                continue;
            }
            self.candidates.insert(pos, (disp, "联".to_string()));
            pos += 1;
            added += 1;
        }
    }

    /// 【联想 v249】用 `base` 重算联想候选并进入联想态。
    ///
    /// 注意：v285 起主流程**不再调用**本函数（改为"上屏后清候选 + 下次组词内联"）。
    /// 保留它是为了在需要时能一键切回"独立联想窗"方案，别当作死代码直接删。
    #[allow(dead_code)]

    ///
    /// 候选统一带 `"联"` 标记：选中它就是**追加**到正文末尾（不重算拼音、
    /// 不进自学习），选完继续拿新词联想（链式，可以一路「我 → 知道 → 了」）。
    /// 标记不能省：`pinyin.is_empty()` 无法区分「刚上屏完在等联想」和
    /// 「上屏后残留了一批候选」，只能靠显式标记。
    fn refill_association(&mut self, d: &mut crate::decoder::session::DecoderSession, base: &str) {        let assoc = d.associate(base, ASSOC_WINDOW);
        self.candidates = assoc.into_iter().map(|w| (w, "联".to_string())).collect();
        self.page_offset = 0;
        self.highlight = 0;
        self.association_active = !self.candidates.is_empty();
    }

    /// 取并清除待上屏文本
    pub fn take_pending_commit(&mut self) -> String {
        self.pending_commit.take().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::dict::Dict;
    use crate::decoder::session::DecoderSession;
    use std::path::Path;

    fn type_pinyin(sess: &mut DesktopSession, s: &str) -> Vec<String> {
        sess.handle_key(0x1B, '\u{1b}', false, false, false);
        let mut r = TsfResponse::default();
        for ch in s.chars() {
            r = sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
        }
        r.candidates
    }

    /// 回归测试：**薄证据的自学习垃圾词不得占整句首位**（用户 2026-10-17：打
    /// yekaishi 首位是「叶凯士」，词库根本没有这个词，应该用现有词组合出
    /// 「也 + 开始」）。个人词库用临时文件构造，不依赖机器上的 user_dict.yaml。
    #[test]
    fn test_learned_junk_yields_head_to_existing_words() {
        let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
        if !dir.exists() {
            return;
        }
        let ud_path = std::env::temp_dir().join("dada_learned_junk_test.tsv");
        std::fs::write(
            &ud_path,
            "P\tyekaishi\t叶凯士\t2\t\nP\tyekaishi\t也开始\t1\t\nP\tweimei\t唯美\t2\t\n",
        )
        .unwrap();
        let dict = Dict::from_rime_dict_dir(dir);
        let mut dec = DecoderSession::new(dict);
        dec.load_user_dict(ud_path.to_string_lossy().as_ref());
        let mut sess = DesktopSession::new(dec);

        let cands = type_pinyin(&mut sess, "yekaishi");
        assert_eq!(
            cands.first().map(|s| s.as_str()),
            Some("也开始"),
            "yekaishi 首位应由现有词组合得出: {:?}",
            &cands[..cands.len().min(8)]
        );
        assert!(
            cands.iter().take(4).any(|c| c == "叶凯士"),
            "叶凯士 仍应留在候选里（他还要能选它）: {:?}",
            &cands[..cands.len().min(8)]
        );

        // 反面：现有词库组合不出多段结果时不得误伤已学词 —— weimei 只盖得出冷僻
        // 单词 微没，用户学过的 唯美 必须仍在首位。
        let cands = type_pinyin(&mut sess, "weimei");
        assert_eq!(
            cands.first().map(|s| s.as_str()),
            Some("唯美"),
            "weimei 不该被组合规则误伤: {:?}",
            &cands[..cands.len().min(8)]
        );
        let _ = std::fs::remove_file(&ud_path);
    }

    /// 回归测试：**组合只能用「现有词库里的常用词」，不许拿偏僻库的冷僻词拼话**。
    ///
    /// 用户 2026-10-17：「zhenbucuo 就有问题，禁止直接给我编造词库」——首位出的是
    /// 「振怖挫」，即用偏僻库的 振怖(词频 245) + 挫 拼出来的，把正确的 真+不错 挤了下去。
    /// 实机引擎启动后会并 `core_rare.dict`（45.7 万条），所以这条必须**带着偏僻库**跑，
    /// 否则测的就不是实机那份库（上一版离线诊断正是漏了这步才没发现问题）。
    #[test]
    fn test_composition_never_uses_rare_words() {
        let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
        if !dir.exists() {
            return;
        }
        let ud_path = std::env::temp_dir().join("dada_rare_compose_test.tsv");
        std::fs::write(&ud_path, "P\tzhenbucuo\t真不错\t2\t\n").unwrap();
        let dict = Dict::from_rime_dict_dir(dir);
        let mut dec = DecoderSession::new(dict);
        dec.load_user_dict(ud_path.to_string_lossy().as_ref());
        // 与引擎同序：常用库 → 个人词库 → 偏僻库并进 → 重排
        if let Ok(content) = std::fs::read_to_string(dir.join("core_rare.dict")) {
            let mut idx = dec.dict.word_pool_index();
            let lines: Vec<&str> = content.lines().collect();
            for chunk in lines.chunks(20_000) {
                let block: String = chunk.iter().map(|l| format!("{l}\n")).collect();
                crate::decoder::dict::parse_dict_lines(&mut dec.dict, &mut idx, &block);
            }
            dec.dict.reap_after_append();
        }
        let mut sess = DesktopSession::new(dec);

        let cands = type_pinyin(&mut sess, "zhenbucuo");
        assert_eq!(
            cands.first().map(|s| s.as_str()),
            Some("真不错"),
            "zhenbucuo 首位应是 真+不错 的组合，不许是冷僻词拼的振怖挫: {:?}",
            &cands[..cands.len().min(9)]
        );
        let _ = std::fs::remove_file(&ud_path);
    }

    /// 回归测试：**整句首位要给用户学过的「词」，不是他学过的「字」串**。
    ///
    /// 用户 2026-10-17：打 nibuzhidao 出现「你不祖哟玩hi到」。个人词库里那条是旧版
    /// 把组句噪声整串学进去的脏数据（`P nibuzhidao 你不祖哟玩hi到`），同族还有
    /// `P buz 不祖哟玩`（3 个字母配 4 个字）、`P nengbun 能不嗯`（残尾 n 被当音节）。清掉它们之后又暴露出第二个问题：
    /// DP 的词频项原来**按段累加**，段越多白拿的分越多，于是
    /// 你不(学 2 次)+只(学 38 次)+到(学 109 次) 三段拆字压过 你+不知道(学 111 次)，
    /// 首位成了「你不只到」。现在一条路径的频率只取最强的一段。
    #[test]
    fn test_learned_word_beats_learned_char_split() {
        let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
        if !dir.exists() {
            return;
        }
        let ud_path = std::env::temp_dir().join("dada_dp_freq_test.tsv");
        std::fs::write(
            &ud_path,
            "P\tnibuzhidao\t你不祖哟玩hi到\t1\t\n\
             P\tbuz\t不祖哟玩\t1\t\n\
             P\tzhi\t只\t38\t\n\
             P\tdao\t到\t109\t\n\
             P\tnibu\t你不\t2\t\n\
             P\tbuzhidao\t不知道\t111\t\n\
             P\tbuzhidao\t不知到\t12\t\n\
             P\tnengbun\t能不嗯\t1\t\n",
        )
        .unwrap();
        let dict = Dict::from_rime_dict_dir(dir);
        let mut dec = DecoderSession::new(dict);
        dec.load_user_dict(ud_path.to_string_lossy().as_ref());
        let mut sess = DesktopSession::new(dec);

        let cands = type_pinyin(&mut sess, "nibuzhidao");
        assert!(
            !cands.iter().any(|c| c.contains('祖')),
            "字母片段/字母数不够的脏学习词条不得进候选: {:?}",
            &cands[..cands.len().min(9)]
        );
        assert_eq!(
            cands.first().map(|s| s.as_str()),
            Some("你不知道"),
            "nibuzhidao 首位应是学过 111 次的 你+不知道，不是拆成 你不+只+到: {:?}",
            &cands[..cands.len().min(9)]
        );

        // 同一份脏词库里的 `P nengbun 能不嗯`：打到一半的残尾 n 被当成一个音节
        // 吃掉（嗯读作 n），于是"打 nengbun 首位一直多一个字"（用户报过两次）。
        // 单个辅音字母不成音节，这条必须在首位消失。
        let cands = type_pinyin(&mut sess, "nengbun");
        assert_eq!(
            cands.first().map(|s| s.as_str()),
            Some("能不"),
            "nengbun 首位应是打出来的前缀 能不，不该有 嗯: {:?}",
            &cands[..cands.len().min(9)]
        );
        let _ = std::fs::remove_file(&ud_path);
    }

    /// 回归测试（v283）：**证据不足的自学习"分段词"不得改写整句组词**。
    ///
    /// 实录：PC 用户词库里 `P fanle 反了 4`（反了 词库根本查无此词，只被误选过 4 次）
    /// 让「反了」拿到了自学习分层权重 `USER_TIER(1e9)+次数×1000`。分层权重只是
    /// "候选列表里排前面"的标记，被当成词频用之后：
    ///   · `pick_dp_word` 的 `WORD_FLOOR`(4000) 门槛失效 → 反了 成为 DP 词节点；
    ///   · 所有学习词的频率分都变成 `ln(1e9)*25 = 518`，频率维不分胜负；
    /// 于是 `woxiangchifanle` 首位成了 **我想吃反了**（本该是 我想吃饭了）。
    /// 修复：门槛与打分统一走 `eff_weight`（静态词频 ×(1+ln 次数)，查无此词=次数），
    /// 且分段词要求主动选择次数 ≥ `LEARN_SEG_MIN_PICKS`。
    #[test]
    fn test_thin_learned_segment_word_does_not_rewrite_sentence() {
        let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
        if !dir.exists() {
            return;
        }
        let ud_path = std::env::temp_dir().join("dada_thin_seg_test.tsv");
        std::fs::write(
            &ud_path,
            "P\tfanle\t反了\t4\t\nP\tchifan\t吃饭\t3\t\nP\twoxiang\t我想\t6\t\n",
        )
        .unwrap();
        let dict = Dict::from_rime_dict_dir(dir);
        let mut dec = DecoderSession::new(dict);
        dec.load_user_dict(ud_path.to_string_lossy().as_ref());
        let mut sess = DesktopSession::new(dec);

        let cands = type_pinyin(&mut sess, "woxiangchifanle");
        assert_eq!(
            cands.first().map(|s| s.as_str()),
            Some("我想吃饭了"),
            "薄证据的「反了」(4 次) 不得把整句改成 我想吃反了: {:?}",
            &cands[..cands.len().min(8)]
        );
        let _ = std::fs::remove_file(&ud_path);
    }

    /// 回归测试：**选中单字后必须保留剩余拼音**（用户报「kuaile 无法单个分别选字组词」）。
    ///
    /// 场景：输入 kuaile（音节 kuai + le），想先选「快/块」再选「了」拼出"快了"。
    /// 期望：选中一个只消费首音节 kuai 的单字后，`pinyin` 应剩 `le`（不能清空）。
    /// 若此测试失败 → 确认是解码层/会话层的逻辑 bug；
    /// 若通过 → 说明逻辑正确，问题在候选窗翻页/交互层（需另查 UI）。
    #[test]
    fn test_partial_select_keeps_remaining_pinyin() {
        let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
        if !dir.exists() {
            return;
        }
        let dict = Dict::from_rime_dict_dir(dir);
        let dec = DecoderSession::new(dict);
        let mut sess = DesktopSession::new(dec);

        for ch in "kuaile".chars() {
            sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
        }
        assert_eq!(sess.pinyin, "kuaile", "输入后拼音缓冲应为 kuaile");

        let cands: Vec<String> = sess.candidates.iter().map(|(w, _)| w.clone()).collect();
        println!("kuaile 的候选: {:?}", cands);

        // 找一个「只消费首音节 kuai」的单字候选（块/快/跨/库…）
        const KUAI_CHARS: &str = "快块跨库筷蒯脍狯";
        let idx = cands
            .iter()
            .position(|w| {
                w.chars().count() == 1 && KUAI_CHARS.contains(w.chars().next().unwrap())
            })
            .or_else(|| cands.iter().position(|w| w.chars().count() == 1));
        let Some(idx) = idx else {
            println!("候选里没有单字，跳过（词库差异）");
            return;
        };
        let word = cands[idx].clone();
        sess.select_candidate(idx);
        println!("选中单字 {word:?} 后 pinyin 剩余 = {:?}", sess.pinyin);

        assert!(
            !sess.pinyin.is_empty(),
            "选中单字 {word:?} 后拼音被清空了 —— 这正是用户报的 bug"
        );
        // kuai 被消费后，应剩 le；若选的是 le 的字，则应剩 kuai
        let rest_no_space = sess.pinyin.replace(' ', "");
        assert!(
            rest_no_space == "le" || rest_no_space == "kuai",
            "剩余拼音应为 le 或 kuai，实际 = {:?}",
            sess.pinyin
        );
    }

    #[test]
    fn test_hang_polyphonic_rank_and_explicit_learning() {
        let dir = Path::new(r"F:\work\vswin\dadashurufa\dadaime\dadaime-sdk\src\main\assets\decoder");
        if !dir.exists() {
            return;
        }
        let dict = Dict::from_rime_dict_dir(dir);
        let dec = DecoderSession::new(dict);
        let mut sess = DesktopSession::new(dec);
        for ch in "hang".chars() {
            sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
        }
        let cands: Vec<String> = sess.candidates.iter().map(|(w, _)| w.clone()).collect();
        println!("hang 初始候选: {:?}", cands.iter().take(8).collect::<Vec<_>>());
        let idx = cands.iter().position(|w| w == "行").expect("hang 候选里应有 行");
        println!("行 初始位置 = {}", idx);
        assert!(idx <= 3, "行 初始应靠前，实际位置 {idx}");
        // 显式选择「行」→ 自学习记到 hang→行；同会话重新输入 hang 应升到首位
        sess.select_candidate(idx);
        sess.handle_key(0x1B, '\u{1b}', false, false, false);
        for ch in "hang".chars() {
            sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
        }
        let after: Vec<String> = sess.candidates.iter().take(5).map(|(w, _)| w.clone()).collect();
        println!("选择一次后 hang 候选: {:?}", after);
        assert_eq!(after.first().map(|s| s.as_str()), Some("行"), "显式选过 行 后应升首位");
    }

    #[test]
    /// 诊断：用**安装目录词库 + 机器上的 user_dict.yaml** 走完整 TSF 管道（含联想合并），
    /// 复现真机候选窗内容。默认 ignore：`cargo test --release --lib -- --ignored diag_installed`
    #[test]
    #[ignore]
    fn diag_installed_zh_wom() {
        let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
        let ud_path = Path::new(r"D:\Program Files\DadaIME\data\user_dict.yaml");
        if !dir.exists() {
            return;
        }
        let dict = Dict::from_rime_dict_dir(dir);
        let mut dec = DecoderSession::new(dict);
        if ud_path.exists() {
            dec.load_user_dict(ud_path.to_string_lossy().as_ref());
        }
        let mut sess = DesktopSession::new(dec);
        for input in ["wom", "nih", "wo"] {
            sess.handle_key(0x1B, '\u{1b}', false, false, false);
            let mut r = TsfResponse::default();
            for ch in input.chars() {
                r = sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
            }
            eprintln!("[diag] {input} preedit={:?} cands={:?}", r.preedit, r.candidates);
        }
    }

    fn test_redecode_dp_sentence_first() {
        let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
        if !dir.exists() {
            return;
        }
        let dict = Dict::from_rime_dict_dir(dir);
        let mut dec = DecoderSession::new(dict);
        dec.load_user_dict(r"D:\Program Files\DadaIME\data\user_dict.yaml");
        // 与引擎一致：注册表模糊拼音（apply_fuzzy 后重放 user_dict）
        dec.set_fuzzy_config(crate::decoder::engine::FuzzyConfig {
            z_zh: true,
            c_ch: true,
            s_sh: true,
            g_k: true,
            h_f: true,
            n_l: true,
            r_l: true,
            an_ang: true,
            en_eng: true,
            in_ing: true,
            an_ai: true,
            eng_ong: true,
            ian_iang: true,
            on_ong: true,
            uan_uang: true,
            un_ong: true,
            un_iong: true,
            hui_fei: true,
            huang_wang: true,
        });
        let mut sess = DesktopSession::new(dec);
        for (py, expect0) in [
            ("nijintianchileshenme", "你今天吃了什么"),
            ("jintiantianqizhenzaogao", "今天天气真糟糕"),
            ("womenzuguozhenweida", "我们祖国真伟大"),
            ("jintian", "今天"),
            ("zaogao", "糟糕"),
            ("xiexie", "谢谢"),
            ("nizhenhao", "你真好"),
            ("tianqi", "天气"),
        ] {
            let cands = type_pinyin(&mut sess, py);
            assert!(
                !cands.is_empty(),
                "{py} 无候选"
            );
            assert_eq!(cands[0], expect0, "py={py} cands={:?}", &cands[..cands.len().min(8)]);
        }
        // 未完成音节：wom → 我（首位必须是已解析音节 wo 的高频字）
        //
        // 【2026-11-17】旧断言"们/吗 进前 4"来自 GPL 词库下 m 键的预测字；
        // 自研 core.dict 的 m 键高频字是 没/名/明…，硬编码 们/吗 等于断言词库内容。
        // 这里改为断言**结构**：首位是 我、组字串保留尾部残键 "wom"（不能丢成 "wo"），
        // 且候选里仍有 m 开头的后续预测字（任一即可）。
        let cands = type_pinyin(&mut sess, "wom");
        // 引擎侧「单字母残键」修复后：wom 会直接给出整词 我们（wo men 的前缀），
        // 退一步至少是 我；两者都代表"不会再是 我呣 这种硬拼垃圾"。
        assert!(
            cands[0] == "我们" || cands[0] == "我",
            "wom={:?}",
            &cands[..cands.len().min(6)]
        );
        assert!(
            !cands.iter().any(|c| c.contains('呣')),
            "wom 不应出现 我呣: {:?}",
            &cands[..cands.len().min(6)]
        );
        let preedit = sess.preedit_cache.clone();
        // preedit 按音节组字，可能是 "wo m"（尾残键用空格分隔）
        assert!(
            preedit.contains("wo") && preedit.trim_end().ends_with('m'),
            "wom 组字串应保留尾部残键 m，实际 {preedit:?}"
        );
        assert!(
            cands.len() > 3,
            "wom 应给出后续音节预测候选，实际 {cands:?}"
        );
        // 自学习：dayouxi→打游戏 必须压过 大+游戏
        {
            let segs = crate::decoder::engine::best_cover_segments("dayouxi", &sess.d().dict);
            assert_eq!(segs.concat(), "打游戏", "dayouxi segs={segs:?}");
            let segs2 = crate::decoder::engine::best_cover_segments("nijintiandayouxima", &sess.d().dict);
            assert_eq!(segs2.concat(), "你今天打游戏吗", "full segs={segs2:?}");
        }
        // 简拼 wm → 我们 应进前排
        let cands = type_pinyin(&mut sess, "wm");
        assert!(
            cands.iter().take(6).any(|c| c == "我们"),
            "wm 应含我们: {:?}",
            &cands[..cands.len().min(10)]
        );
        // 低频词 唯美(294) 必须在候选里，且逐字选完能拼接学习
        {
            let cands = type_pinyin(&mut sess, "weimei");
            assert!(
                cands.iter().any(|c| c == "唯美"),
                "weimei 应含唯美: {:?}",
                &cands[..cands.len().min(12)]
            );
        }
        // 用户已学 使命召唤：必须压过 尼姑庵 污染
        {
            let segs = crate::decoder::engine::best_cover_segments("shimingzhaohuan", &sess.d().dict);
            eprintln!("DBG shimingzhaohuan segs={segs:?}");
            let cands = type_pinyin(&mut sess, "shimingzhaohuan");
            eprintln!("DBG shiming cands={:?}", &cands[..cands.len().min(10)]);
            assert!(
                cands[0] == "使命召唤",
                "shimingzhaohuan 首选应为使命召唤: {:?}",
                &cands[..cands.len().min(10)]
            );
        }
        // 用户已学 地下城与勇士：整词不得被 地下+成语+勇士 拆散
        {
            let segs = crate::decoder::engine::best_cover_segments("dixiachengyuyongshi", &sess.d().dict);
            eprintln!("DBG dx segs={segs:?}");
            let cands = type_pinyin(&mut sess, "dixiachengyuyongshi");
            eprintln!("DBG dx cands={:?}", &cands[..cands.len().min(10)]);
            assert_eq!(
                cands[0], "地下城与勇士",
                "dixiachengyuyongshi 首选应为地下城与勇士: {:?}",
                &cands[..cands.len().min(10)]
            );
        }
        // 单键 l 选「了」多次后，l 首选必须是 了（自学习键在 le 上）
        {
            let cands = type_pinyin(&mut sess, "l");
            assert_eq!(cands[0], "了", "l 首选应为了: {:?}", &cands[..cands.len().min(10)]);
        }
        // 完整拼音优先：dian→点 等单音节，不得拆成 的+按 / 习+按
        for (py, expect0) in [("dian", "点"), ("xian", "先"), ("nian", "年")] {
            let cands = type_pinyin(&mut sess, py);
            assert_eq!(
                cands[0].chars().count(),
                1,
                "{py} 应整音节出字: {:?}",
                &cands[..cands.len().min(8)]
            );
            assert_eq!(
                cands[0], expect0,
                "{py} 首选应为{expect0}: {:?}",
                &cands[..cands.len().min(8)]
            );
        }
    }

    #[test]
    fn test_aiyou_no_leftover_u() {
        let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
        if !dir.exists() {
            return;
        }
        let dict = Dict::from_rime_dict_dir(dir);
        let mut sess = DesktopSession::new(DecoderSession::new(dict));
        let cands = type_pinyin(&mut sess, "aiyou");
        let idx = cands
            .iter()
            .position(|c| c == "哎哟")
            .unwrap_or_else(|| panic!("应有哎哟: {cands:?}"));
        sess.select_candidate(idx);
        let r = sess.build_response();
        assert!(
            r.preedit.is_empty(),
            "选哎哟后不应残留 u: preedit={:?} commit={:?}",
            r.preedit,
            r.commit_text
        );
    }

    /// 双拼接线回归：schema=1 + 小鹤方案时，键码串必须走
    /// decode_double_pinyin_scheme（nihc → ni hao → 你好），
    /// 而不是把 nihc 当拼音去 decode_pinyin。
    #[test]
    fn test_double_pinyin_wiring_nihc() {
        use crate::decoder::double_pinyin_data::DoublePinyinScheme;
        let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
        if !dir.exists() {
            return;
        }
        let dict = Dict::from_rime_dict_dir(dir);
        let mut sess = DesktopSession::new(DecoderSession::new(dict));
        sess.schema = 1;
        sess.dp_scheme = 0; // 小鹤
        sess.d().set_scheme(DoublePinyinScheme::from_i32(0));
        let mut r = TsfResponse::default();
        for ch in "nihc".chars() {
            r = sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
        }
        // preedit 必须是展开后的音节（ni hao），不是原始键码 nihc
        assert!(
            r.preedit.contains("ni") && r.preedit.contains("hao"),
            "preedit 应为展开音节: {:?}",
            r.preedit
        );
        assert!(
            r.candidates.iter().take(8).any(|c| c == "你好"),
            "nihc 应出 你好: {:?}",
            &r.candidates[..r.candidates.len().min(10)]
        );

        // 同样的键码在全拼模式下不应出「你好」（拼音 nihc 语义完全不同）
        let mut sess2 = DesktopSession::new(DecoderSession::new(
            Dict::from_rime_dict_dir(dir),
        ));
        let mut r2 = TsfResponse::default();
        for ch in "nihc".chars() {
            r2 = sess2.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
        }
        assert!(
            !r2.candidates.iter().take(8).any(|c| c == "你好"),
            "全拼模式 nihc 不应出 你好: {:?}",
            &r2.candidates[..r2.candidates.len().min(8)]
        );
    }

    /// 多语言接线回归：InputLang=ja 时字母按罗马字转写，候选为假名；
    /// 选中直接上屏，不进自学习。
    #[test]
    fn test_multilang_ja_romaji() {
        let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
        if !dir.exists() {
            return;
        }
        let dict = Dict::from_rime_dict_dir(dir);
        let mut sess = DesktopSession::new(DecoderSession::new(dict));
        sess.input_lang = "ja".into();
        let mut r = TsfResponse::default();
        for ch in "konnichiha".chars() {
            r = sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
        }
        // preedit 显示原始罗马字
        assert_eq!(r.preedit, "konnichiha", "多语言 preedit 应为原始字母");
        assert!(
            r.candidates.iter().any(|c| c == "こんにちは"),
            "konnichiha 应出 こんにちは: {:?}",
            r.candidates
        );
        // 空格选首选 → 上屏假名，且不进自学习（user_dict_dirty 不置位）
        sess.user_dict_dirty = false;
        let r2 = sess.handle_key(0x20, ' ', false, false, false);
        assert_eq!(r2.commit_text, "こんにちは");
        assert!(!sess.user_dict_dirty, "转写候选不应写自学习");
        assert!(sess.pinyin.is_empty(), "上屏后缓冲应清空");
    }

    /// 【v322】简拼候选：词库真词必须压过 assoc 拼出来的伪整词。
    ///
    /// 真机复现（Edge / 记事本，v320）：打 `nzbc` 显示 `1 你这不出 2 你真不错`。
    /// 引擎侧 `diag_wt` 已经是 `你真不错` 首位（钉 MAX/2+1e6），但 TSF 这一层
    /// 的排序只看 tier/match_len/词频，把引擎给的分数丢了；两者 match_len 都是 0，
    /// 于是先插进来的 `你这不出`（assoc 用「你这/不出」拼的，词库查无此词）留在首位。
    /// 修复：简拼态下把「词库里真有读音」的候选整体提到「词库外」前面。
    #[test]
    fn test_initials_real_word_first_in_proto() {
        let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
        if !dir.exists() {
            return;
        }
        let dict = Dict::from_rime_dict_dir(dir);
        let mut dec = DecoderSession::new(dict);
        dec.load_user_dict(r"D:\Program Files\DadaIME\data\user_dict.yaml");
        let mut sess = DesktopSession::new(dec);

        let cands = type_pinyin(&mut sess, "nzbc");
        assert!(!cands.is_empty(), "nzbc 无候选");
        assert_eq!(
            cands[0],
            "你真不错",
            "nzbc 首位必须是词库真词，实际 {:?}",
            &cands[..cands.len().min(9)]
        );

        // wsm 同理：`为什么` 是词库词，不该被拼出来的伪整词顶掉
        let cands = type_pinyin(&mut sess, "wsm");
        assert_eq!(
            cands[0],
            "为什么",
            "wsm 首位应为 为什么，实际 {:?}",
            &cands[..cands.len().min(9)]
        );

        // 【v325】完整音节 + 单字母残键（jix = ji + x）：自学习过很多次的
        // 「继续」(jixu, 504 次) 必须在首位，不能被 DP 分词钉回来的静态词
        // 「机械」(jixie, 6 次) 盖掉。用户原话：「打了很多次继续，但打 jix 首位是机械」。
        let cands = type_pinyin(&mut sess, "jix");
        assert_eq!(
            cands[0],
            "继续",
            "jix 首位应为自学习的 继续，实际 {:?}",
            &cands[..cands.len().min(9)]
        );
        assert!(
            cands.iter().any(|c| c == "机械"),
            "jix 仍应保留 机械 候选: {:?}",
            &cands[..cands.len().min(9)]
        );

        // 【v326】多音节、词库无整词时，第一页必须能看到后面音节的字。
        // 旧序：第一音节的字把 9 个位置全占满（多/夺/躲/朵/度/垜/舵/跺/堕），
        // 「个」「见」要翻页 —— 用户报「轮到 jian 时，需要我翻页找」。
        let cands = type_pinyin(&mut sess, "duoge");
        let page1: Vec<&String> = cands.iter().take(9).collect();
        assert!(
            page1.iter().any(|c| *c == "个"),
            "duoge 第一页必须出现 个: {:?}",
            page1
        );
        let cands = type_pinyin(&mut sess, "duogejian");
        let page1: Vec<&String> = cands.iter().take(9).collect();
        // 「个」通常已被整词候选「多个」吃掉，这里断言结构：第一页除了第一音节的
        // 「多」，还必须能看到第三音节的字（见/件/间），否则用户依旧要翻页。
        assert!(
            page1.iter().any(|c| *c == "多"),
            "duogejian 第一页应保留第一音节 多: {:?}",
            page1
        );
        assert!(
            page1.iter().any(|c| *c == "见" || *c == "件" || *c == "间"),
            "duogejian 第一页必须有第三音节的 见/件/间: {:?}",
            page1
        );

        // 【v327】单字母简拼前缀 + 尾部完整音节（mssha）：前面的 mss 不能被吞。
        // 旧序把 `ha` 系的 还/哈/好 排在最前（它们只在词库里，只对上末尾 2 个字母），
        // 用户看到的就是"单字母后面继续打的拼音被吞了"。
        let cands = type_pinyin(&mut sess, "mssha");
        assert!(
            cands[0] != "还" && cands[0] != "哈" && cands[0] != "好",
            "mssha 首位不应只是 ha 系的字: {:?}",
            &cands[..cands.len().min(9)]
        );
        assert!(
            cands.iter().take(9).any(|c| c == "没说啥"
                || c == "没啥啥"
                || c == "美术啥"
                || c == "没事啥"
                || c == "描述啥"
                || c == "秘书杀"),
            "mssha 第一页应出现覆盖 m+s+sha 的拼词: {:?}",
            &cands[..cands.len().min(9)]
        );
    }
}
