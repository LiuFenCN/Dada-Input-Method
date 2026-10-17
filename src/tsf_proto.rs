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
    SelectCandidate { sid: u64, index: u32 },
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
    /// 切换输入方案（全拼 ⇄ 双拼；PC 端不做五笔/笔画/九键，2026-10-12 定）
    CycleSchema,
    /// 设置输入方案 id：0 全拼 1 双拼（2 五笔 / 3 笔画已退役，序号保留空档不复用）
    SetSchema { sid: u64, schema: u8 },
    /// 获取当前状态（重连后恢复 UI）
    GetState { sid: u64 },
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
            ascii_mode: false,
            composing: false,
            full_shape: false,
            punct_mode: true,
            trad_mode: false,
            schema: "全拼".into(),
            highlight: 0,
            ok: false,
        }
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
    let chars: Vec<char> = s.chars().collect();
    if chars.len() >= 16 {
        return false;
    }
    let is_vowel = |c: char| "aeiouy".contains(c);
    let vowels = chars.iter().filter(|c| is_vowel(**c)).count();
    if vowels < 2 {
        return false;
    }
    let mut run = 0usize;
    for c in &chars {
        if is_vowel(*c) {
            run = 0;
        } else {
            run += 1;
            if run >= 3 {
                return false;
            }
        }
    }
    true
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


/// 方案名。0 全拼 / 1 双拼。
/// 2（五笔）/ 3（笔画）已退役（2026-10-12：PC 端不做）——**序号保留空档不复用**，
/// 老会话里若残留 2/3 直接落到全拼，不会串到别的方案。
fn schema_name(id: u8) -> &'static str {
    match id {
        1 => "双拼",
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

pub struct DesktopSession {
    pub dec: crate::decoder::session::DecoderSession,
    /// 拼音缓冲（逐键累积）
    pub pinyin: String,
    /// 中文/英文模式
    pub ascii_mode: bool,
    /// 常用语触发中（已输入触发词但未选择）
    pub phrase_active: bool,
    /// 当前解码的候选+注释缓存
    pub candidates: Vec<(String, String)>,
    /// 候选翻页偏移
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
    /// 误选降权：上一次选词记录（同一 key 短时间内改选其它词 → 前词判定误选移除）
    pub last_choice_key: String,
    pub last_choice_word: String,
    pub last_choice_ms: u64,
    /// 全角模式（Shift+Space）
    pub full_shape: bool,
    /// 中文标点（默认开；Ctrl+. 切换）
    pub punct_mode: bool,
    /// 繁体输出
    pub trad_mode: bool,
    /// 每页候选数（设置 PageSize，默认 5，3..=9）
    pub page_size: usize,
    /// 回车是否选候选（EnterSelectsCandidate）；false=回车上屏拼音原文
    pub enter_selects: bool,
    /// 候选直翻（QuickTranslate）
    pub quick_translate: bool,
    /// 翻译目标语言（TranslateTargetLang，默认 en）
    pub translate_lang: String,
    /// 0 全拼 1 双拼（2 五笔 / 3 笔画已退役，序号保留空档不复用）
    pub schema: u8,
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
    highlight: usize,
    /// 【联想态】整词上屏后进入：候选窗显示"接下来可能要打的内容"，直到用户打字清空。
    /// 仅作状态标记，防止联想候选被当成普通拼音候选处理（如回车/空格语义）。
    pub association_active: bool,
}

/// 【联想】上屏后候选窗最多展示的联想条数（与安卓 `ASSOCIATION_MAX` 对齐）。
const ASSOC_WINDOW: usize = 12;

impl DesktopSession {
    pub fn new(dec: crate::decoder::session::DecoderSession) -> Self {
        Self {
            dec,
            pinyin: String::new(),
            ascii_mode: false,
            phrase_active: false,
            candidates: Vec::new(),
            page_offset: 0,
            last_handled: false,
            pending_commit: None,
            last_save_ms: 0,
            user_dict_dirty: false,
            last_choice_key: String::new(),
            last_choice_word: String::new(),
            last_choice_ms: 0,
            full_shape: false,
            punct_mode: true,
            trad_mode: false,
            page_size: 5,
            enter_selects: false,
            quick_translate: true,
            translate_lang: "en".into(),
            schema: 0,
            pending_translate: None,
            fuzzy_tail: Vec::new(),
            correct_tail: Vec::new(),
            phrase_accum: String::new(),
            phrase_key: String::new(),
            highlight: 0,
            association_active: false,
        }
    }

    /// 若有未落盘的自学习变更则写盘（组词结束 / 会话销毁时调用，保证不丢词）。
    pub fn flush_user_dict(&mut self) {
        if self.user_dict_dirty {
            self.dec.save_user_dict();
            self.user_dict_dirty = false;
        }
    }

    /// 重新解码当前拼音缓冲，刷新候选缓存
    fn redecode(&mut self) {
        self.pending_translate = None;
        if self.pinyin.is_empty() {
            self.candidates.clear();
            self.page_offset = 0;
            self.highlight = 0;
            self.phrase_active = false;
            // 必须 reset 解码器：否则 last_pinyin 里仍留着旧 preedit，
            // 退格删空后 build_response 还报 preedit="w"，前端永远清不掉
            self.dec.reset();
            return;
        }
        self.dec.input_pinyin(&self.pinyin);
        // 长句排序：整句 → 长分词 → 短词 → 单字；模糊音进 fuzzy_tail
        let raw = self.pinyin.replace(' ', "");
        // 最优切分 DP：nijintian → 你+今天（不是 泥金+天池）
        let (exact_dp, fuzzy) = {
            let segs = crate::decoder::engine::best_cover_segments(&raw, &self.dec.dict);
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
                && self.dec.last_pinyin.as_ref().map_or(false, |r| {
                    r.remainder.is_empty()
                        && crate::decoder::engine::learned_junk_outranked(
                            &self.dec.dict,
                            &r.syllables_pinyin,
                            &sent,
                            crate::decoder::engine::word_weight_on_key(&self.dec.dict, &raw, &sent),
                        )
                });
            if junk_head {
                if let Some(r) = &self.dec.last_pinyin {
                    if let Some((sc, _, _)) = crate::decoder::engine::static_word_composition(
                        &self.dec.dict,
                        &r.syllables_pinyin,
                    ) {
                        sent_head = sc;
                    }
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
            // 再用音节路径补
            let (sylls, rem) = match &self.dec.last_pinyin {
                Some(r) => (r.syllables_pinyin.clone(), r.remainder.clone()),
                None => (Vec::new(), String::new()),
            };
            let mut e = e;
            // 兜底：旧 sentence_candidates
            if e.len() < 3 {
                let (e2, f) = crate::decoder::engine::sentence_candidates(&raw, &self.dec.dict);
                for w in e2 {
                    if !e.contains(&w) {
                        e.push(w);
                    }
                }
                (e, f)
            } else {
                let (_, f) = crate::decoder::engine::sentence_candidates(&raw, &self.dec.dict);
                (e, f)
            }
        };
        self.fuzzy_tail = fuzzy;
        // 【纠错】精确候选不足时，尝试相邻字母交换(转置)纠错：打字快把 shuang 打成
        // shaung → 交换 a/u 还原。只取能解出词/句的变体，最多 3 个，避免干扰正常输入。
        let mut correct_tail: Vec<String> = Vec::new();
        if exact_dp.len() < 5 {
            let rb = raw.as_bytes();
            let mut variants: Vec<String> = Vec::new();
            for i in 0..rb.len().saturating_sub(1) {
                if rb[i].is_ascii_alphabetic() && rb[i + 1].is_ascii_alphabetic() {
                    let mut v = rb.to_vec();
                    v.swap(i, i + 1);
                    variants.push(String::from_utf8_lossy(&v).into_owned());
                }
            }
            for var in variants {
                // 只接受能完整切分为合法拼音音节的变体（shaung→shuang 合法，
                // sahung 这类非法音节会被滤掉，避免垃圾纠错候选抢名额）
                let pr = crate::decoder::engine::decode_pinyin(&var, &self.dec.dict);
                if !pr.remainder.is_empty() {
                    continue;
                }
                let (e2, _) = crate::decoder::engine::sentence_candidates(&var, &self.dec.dict);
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
        self.correct_tail = correct_tail;
        let exact = exact_dp;
        let mut cands: Vec<(String, String)> = Vec::new();
        for w in exact {
            let c = self
                .dec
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
        if let Some(list) = self.dec.dict.word_by_pinyin.get(&raw) {
            let mut extra: Vec<(String, String)> = Vec::new();
            for (wi, _) in list.iter().take(16) {
                let w = self.dec.dict.word_pool.get(*wi as usize).cloned().unwrap_or_default();
                if w.is_empty() || cands.iter().any(|(x, _)| x == &w) {
                    continue;
                }
                // raw 是用户当时的缓冲串（打到一半也算），读音不符的脏词条不露出
                if !self.dec.dict.pinyin_key_plausible(&w, &raw) {
                    continue;
                }
                let c = self
                    .dec
                    .dict
                    .word_to_pinyin
                    .get(&w)
                    .map(|v| v.0.clone())
                    .unwrap_or_default();
                extra.push((w, c));
            }
            cands.extend(extra);
        }
        // 补足 decode 原列表里还没出现的（保持可选）
        for c in self.dec.pinyin_candidates_with_comments() {
            if !cands.iter().any(|(x, _)| x == &c.0) {
                cands.push(c);
            }
        }
        // 按「词拼音与输入的前缀匹配长度」降序：zuguo→祖国(5) 优先 zugu→阻固(4)
        // 简拼（wm）按音节首字母序列匹配；无拼音词不再拿「字数×3」压过简拼。
        {
            let raw2 = self.pinyin.replace(' ', "");
            let match_len = |w: &str| -> usize {
                let Some(v) = self.dec.dict.word_to_pinyin.get(w) else {
                    return 0;
                };
                let s: &str = &v.0;
                let k: String = s.chars().filter(|c| !c.is_whitespace()).collect();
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
            let weight_of = |w: &str| -> u64 {
                self.dec
                    .dict
                    .word_to_pinyin
                    .get(w)
                    .map(|v| v.1)
                    .unwrap_or(0)
            };
            cands.sort_by(|a, b| {
                let la = match_len(&a.0);
                let lb = match_len(&b.0);
                lb.cmp(&la)
                    .then_with(|| weight_of(&b.0).cmp(&weight_of(&a.0)))
            });
        }
        // 尾部半截候选在 DP 置顶之后插入（见文末）
        self.candidates = cands;

        // 丢掉拼音明显长于输入的生僻组合（知道亮/知道鹭 等）。
        // 简拼（wm/wh，pylen≤4）时整词拼音必然更长（women=5），不得按 pylen+1 误杀。
        {
            let pylen = self.pinyin.replace(' ', "").len();
            let max_py = if pylen <= 4 { pylen * 3 } else { pylen + 1 };
            // 【单字读音前缀豁免】多音字长读音曾是单键候选的隐形杀手：
            // 「了」有 le/liao 两读，word_to_pinyin 一旦是 "liao"（4 字母），单键 l
            // （max_py=3）就把它当"拼音长于输入"删掉——可输入 "l" 本就是 "liao"
            // 的前缀，是合法候选。x→行(xing)/星(xing)/小(xiao)、h→行(hang)/
            // 还(hai) 等同理。只豁免单字（读音以输入开头 = 前缀候选语义），
            // 多字词仍按原长度规则，「知道亮」这类照杀。
            let input = self.pinyin.replace(' ', "");
            self.candidates.retain(|(w, _)| {
                if w.chars().count() == 1 {
                    if let Some((sp, _)) = self.dec.dict.word_to_pinyin.get(w) {
                        let reading: String =
                            sp.chars().filter(|c| !c.is_whitespace()).collect();
                        if reading.starts_with(&input) {
                            return true;
                        }
                    }
                }
                let n = self
                    .dec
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
            let py = self.pinyin.replace(' ', "");
            let cov = |w: &str| -> usize {
                let p = self.dec.dict.word_to_pinyin.get(w).map(|v| {
                    let s: &str = &v.0;
                    s.chars().filter(|c| !c.is_whitespace()).count()
                });
                match p {
                    Some(n) if n > 0 => n.min(py.len()),
                    _ => w.chars().count() * 2,
                }
            };
            // 词长（音节覆盖）优先，同长度保持原相对顺序
            let mut scored: Vec<(usize, usize, (String, String))> = self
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
            if let Some(m) = self.dec.user_dict.pinyin.get(&self.pinyin) {
                maps.push((self.pinyin.clone(), m));
            }
            if raw != self.pinyin {
                if let Some(m) = self.dec.user_dict.pinyin.get(&raw) {
                    maps.push((raw.clone(), m));
                }
            }
            // 前缀键（zhidao→zhidaol）也要吃到；单键 l 必须吃到 le→了(52)，
            // 否则真实次数被埋，和其它 l* 候选一样只拿前缀分
            if raw.len() >= 3 {
                for i in (3..raw.len()).rev() {
                    if let Some(m) = self.dec.user_dict.pinyin.get(&raw[..i]) {
                        maps.push((raw[..i].to_string(), m));
                    }
                }
            }
            // 所有与输入互为前缀的学习键：l ↔ le/lai/…，weimei ↔ wei
            for (k, m) in self.dec.user_dict.pinyin.iter() {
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
            let exact_map = self.dec.user_dict.pinyin.get(&raw);
            // 【首键卡顿】旧写法对每个候选遍历全部 maps 再逐键 plausible()：
            // 单键 z 有 963 候选 × 788 个 z* 学习键 ≈ 76 万次（每次分配音节表），
            // 实测首键 380ms、zh 214ms，直接顶穿 TSF 的 200ms 超时吞键。
            // 反过来只扫一遍 maps 里的词条，先按候选集过滤，再做读音校验；
            // 与「候选 × 键」结果等价，开销降到「学习词条数」。
            let cand_set: std::collections::HashSet<&str> =
                self.candidates.iter().map(|(w, _)| w.as_str()).collect();
            let mut learned: std::collections::HashMap<String, u64> =
                std::collections::HashMap::new();
            let plausible = |w: &str, k: &str| self.dec.dict.pinyin_key_plausible(w, k);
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
                    if let Some(v) = self.dec.dict.word_to_pinyin.get(w) {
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
            let boost_sylls: Vec<String> = self
                .dec
                .last_pinyin
                .as_ref()
                .filter(|r| r.remainder.is_empty())
                .map(|r| r.syllables_pinyin.clone())
                .unwrap_or_default();
            for c in self.candidates.iter() {
                // 薄证据（选过 <3 次）+ 静态词库查无此词 + 现有词库能把它组合成另一个
                // 多段结果（叶凯士 → 也+开始）时不参与提权：它留在候选里（整串曝光层
                // 给得出），但不许把现有词组合挤下首位；选满 3 次自动转正。
                // 组合不出多段结果的（唯美 只能盖出冷僻单词 微没）不提权。
                if user_score(&c.0) == 0 {
                    continue;
                }
                let wwt = crate::decoder::engine::word_weight_on_key(&self.dec.dict, &raw, &c.0);
                if !crate::decoder::engine::learned_junk_outranked(
                    &self.dec.dict,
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
                let has_exact = self.dec.user_dict.pinyin.contains_key(&raw);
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
                self.candidates.insert(at, item);
            }

        }
        // DP 序钉回最前：整句 → 各分词。
        // 仅当含多字词/整句时才钉；单键 l 的 DP 产物是前缀单字，钉顶会把
        // 自学习「了」又挤下去（表现为选了很多次排名不动）。
        if dp_list.iter().any(|(w, _)| w.chars().count() >= 2) {
            for (i, item) in dp_list.iter().enumerate() {
                self.candidates.retain(|(x, _)| x != &item.0);
                self.candidates.insert(i, item.clone());
            }
        }
        // 尾部半截（wom→m）：仅当存在未完成音节时补 men/ma/… 的高频字（们/吗），
        // 插在首选之后。完整拼音（jintian）不得再塞 恩/那。
        {
            let rem = self
                .dec
                .last_pinyin
                .as_ref()
                .map(|r| r.remainder.clone())
                .unwrap_or_default();
            if !rem.is_empty() {
                self.insert_tail_candidates(&rem);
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
            let sylls: Vec<String> = self
                .dec
                .last_pinyin
                .as_ref()
                .map(|r| r.syllables_pinyin.clone())
                .unwrap_or_default();
            if sylls.len() >= 2 {
                // 单字 → 所属音节序号；多字词 / 无归属单字返回 None
                let rank = |w: &str| -> Option<usize> {
                    let mut it = w.chars();
                    let ch = it.next()?;
                    if it.next().is_some() {
                        return None; // 多字词
                    }
                    sylls.iter().position(|sy| {
                        self.dec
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
                let mut o: Vec<(String, String)> =
                    Vec::with_capacity(words.len() + grouped.len() + orphan.len());
                o.extend(words);
                o.extend(grouped.into_iter().map(|(_, _, x)| x));
                o.extend(orphan);
                self.candidates = o;
            }
        }
        self.page_offset = 0;
        self.phrase_active = false;
    }

    /// 把未完成音节前缀对应的高频字插到首选之后（们/吗 优先）
    fn insert_tail_candidates(&mut self, prefix: &str) {
        if prefix.is_empty() {
            return;
        }
        let mut tail_chars: Vec<(String, u64)> = Vec::new();
        for (k, chars) in self.dec.dict.char_by_syll.iter() {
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
        let mut resp = TsfResponse {
            handled: self.last_handled,
            preedit: if self.pinyin.is_empty() {
                String::new()
            } else {
                self.dec.pinyin_preedit()
            },
            caret: self.pinyin.len(),
            ascii_mode: self.ascii_mode,
            composing: !self.pinyin.is_empty() || self.phrase_active,
            full_shape: self.full_shape,
            punct_mode: self.punct_mode,
            trad_mode: self.trad_mode,
            schema: schema_name(self.schema).to_string(),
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
            resp.comments = vec![String::new(); resp.candidates.len()];
            // 首页：末位塞纠错候选（最多 3 个，优先于模糊音）；翻页不带
            if self.page_offset == 0 {
                let mut extra = 0;
                for c in &self.correct_tail {
                    if extra >= 3 {
                        break;
                    }
                    if !resp.candidates.iter().any(|x| x == c) {
                        resp.candidates.push(c.clone());
                        resp.comments.push("纠错".to_string());
                        extra += 1;
                    }
                }
                for f in &self.fuzzy_tail {
                    if extra >= 3 {
                        break;
                    }
                    if !resp.candidates.iter().any(|x| x == f) {
                        resp.candidates.push(f.clone());
                        resp.comments.push("模糊".to_string());
                        extra += 1;
                    }
                }
            }
        }
        // 带上待上屏文本（选词/提交结果）；繁体模式做 s2t
        let commit = self.take_pending_commit();
        if !commit.is_empty() {
            resp.commit_text = if self.trad_mode {
                crate::decoder::s2t::s2t(&commit)
            } else {
                commit
            };
            resp.handled = true;
        }
        resp
    }

    /// 处理按键
    pub fn handle_key(&mut self, vkey: u32, ch: char, ctrl: bool, shift: bool, alt: bool) -> TsfResponse {
        self.last_handled = false;
        self.association_active = false;
        let _ = (ctrl, alt);
        // 英文模式：全角时把字母/数字/空格转全角再上屏，否则直通
        if self.ascii_mode {
            if self.full_shape && !ctrl && !alt && (ch.is_ascii_alphanumeric() || ch == ' ') {
                let wide = match ch {
                    'a'..='z' => char::from_u32(ch as u32 - 'a' as u32 + 0xFF41),
                    'A'..='Z' => char::from_u32(ch as u32 - 'A' as u32 + 0xFF21),
                    '0'..='9' => char::from_u32(ch as u32 - '0' as u32 + 0xFF10),
                    ' ' => Some('　'),
                    _ => None,
                };
                if let Some(w) = wide {
                    self.pending_commit = Some(w.to_string());
                    self.last_handled = true;
                }
            }
            return self.build_response();
        }
        // 常用语触发中的特殊处理（触发词本身是符号/字母，正常走拼音逻辑）
        // Ctrl/Alt 组合键不处理
        if ctrl || alt {
            return self.build_response();
        }
        // 字母：按方案追加编码（全拼/双拼；PC 端不做五笔/笔画）
        if ch.is_ascii_alphabetic() {
            self.pinyin.push(ch.to_ascii_lowercase());
            // 全拼与双拼共用同一条 decode 路径（双拼在引擎内部按 scheme 展开）。
            // 五笔（原 schema 2）/笔画（原 schema 3）档位已退役，落到这里即全拼。
            self.redecode();
            self.last_handled = true;
            return self.build_response();
        }
        // 组词中按符号键：一次性提交「首选词+标点」并吞键。
        // 若放行给应用：符号按应用光标插入，与异步的组词提交会话竞态 →
        // 插错位；且拼音缓冲残留导致后续状态错乱（乱码累积根因之一）。
        // '-'/'=' 是翻页键，交给下面 vkey 分支。
        if !self.pinyin.is_empty() && ch.is_ascii_punctuation() && ch != '-' && ch != '=' {
            // 中文标点模式才映射全角；英文标点原样
            let mapped = if self.punct_mode {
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
            } else {
                ch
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
            self.pinyin.clear();
            self.dec.reset();
            self.candidates.clear();
            self.page_offset = 0;
            self.highlight = 0;
            self.pending_commit = Some(format!("{}{}", word, mapped));
            self.last_handled = true;
            return self.build_response();
        }
        match vkey {
            // 空格：候选选择（无候选则上屏拼音）
            0x20 => {
                if self.pinyin.is_empty() && !self.phrase_active {
                    return self.build_response();
                }
                if !self.candidates.is_empty() {
                    self.select_candidate(self.page_offset + self.highlight);
                    self.build_response()
                } else if self.pinyin.chars().count() >= 5
                    && !looks_like_english(&self.pinyin)
                {
                    // 【v51 乱码】无候选 + 长串 = v50 乱码清理判定（整串切不出音节）。
                    // 旧版把乱码原文整个上屏 = "下一次打字出现一堆英文"（实测
                    // commit="gjangjgangjgajgjagajgjag"）。改为丢弃缓冲并吞掉空格，
                    // 乱按后回到干净状态；短串（w/zh 等英文输入场景）与英文单词
                    // （comfyui/photoshop 等，looks_like_english）仍走原文上屏。
                    self.pinyin.clear();
                    self.dec.reset();
                    self.last_handled = true;
                    self.build_response()
                } else {
                    // 无候选：提交拼音原文
                    let text = std::mem::take(&mut self.pinyin);
                    self.dec.reset();
                    self.pending_commit = Some(text);
                    self.last_handled = true;
                    self.build_response()
                }
            }
            // Backspace
            0x08 => {
                if self.pinyin.is_empty() {
                    return self.build_response();
                }
                self.pinyin.pop();
                self.redecode();
                self.last_handled = true;
                self.build_response()
            }
            // Enter：默认提交拼音原文；EnterSelectsCandidate=1 时选高亮/首选
            0x0D => {
                if self.pinyin.is_empty() && !self.phrase_active {
                    return self.build_response();
                }
                if self.candidates.is_empty()
                    && self.pinyin.chars().count() >= 5
                    && !looks_like_english(&self.pinyin)
                {
                    // 【v51 乱码】无候选 + 长串 = 乱码：丢弃缓冲（吞 Enter），不上屏英文
                    self.pinyin.clear();
                    self.dec.reset();
                    self.last_handled = true;
                    return self.build_response();
                }
                if self.enter_selects && !self.candidates.is_empty() {
                    self.select_candidate(self.page_offset + self.highlight);
                    return self.build_response();
                }
                let text = std::mem::take(&mut self.pinyin);
                self.dec.reset();
                self.pending_commit = Some(text);
                self.last_handled = true;
                self.build_response()
            }
            // Esc：清除组词
            0x1B => {
                if self.pinyin.is_empty() {
                    return self.build_response();
                }
                self.pinyin.clear();
                self.phrase_accum.clear();
                self.phrase_key.clear();
                self.dec.reset();
                self.redecode();
                self.last_handled = true;
                self.build_response()
            }
            // 数字：候选选择
            0x30..=0x39 => {
                if self.pinyin.is_empty() && !self.association_active {
                    return self.build_response();
                }
                let idx = (vkey - 0x30) as usize;
                if idx == 0 {
                    // 数字 0：不选（直通）
                    return self.build_response();
                }
                self.select_candidate(self.page_offset + idx - 1);
                self.build_response()
            }
            // 翻页：- 上一页 / = 下一页；PgUp/PgDn；方向键移动高亮
            0xBD | 0x21 => {
                if self.pinyin.is_empty() && !self.association_active {
                    return self.build_response();
                }
                self.page_offset = self.page_offset.saturating_sub(self.page_size.max(1) * 5);
                self.last_handled = true;
                self.build_response()
            }
            0xBB | 0x22 => {
                if self.pinyin.is_empty() && !self.association_active {
                    return self.build_response();
                }
                let ps = self.page_size.max(1) * 5;
                if self.page_offset + ps < self.candidates.len() {
                    self.page_offset += ps;
                }
                self.last_handled = true;
                self.build_response()
            }
            // 左右/上下/Tab：移动候选高亮；到头则翻页
            0x25 | 0x27 | 0x26 | 0x28 | 0x09 => {
                if self.pinyin.is_empty() && !self.association_active {
                    return self.build_response();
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
                self.build_response()
            }
            _ => self.build_response(),
        }
    }

    /// 选择候选：整词上屏或选词续打
    pub fn select_candidate(&mut self, index: usize) {
        let Some((word, cmt)) = self.candidates.get(index) else {
            return;
        };
        // 译文项：直接上屏，不进自学习
        if cmt == "译" {
            let w = word.clone();
            self.pinyin.clear();
            self.dec.reset();
            self.candidates.clear();
            self.page_offset = 0;
            self.highlight = 0;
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
        if !word.is_empty() && !full_input.is_empty() {
            self.dec.record_user_choice(0, &full_input, &word, "");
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
                self.dec.user_dict.remove(0, &self.last_choice_key, &self.last_choice_word);
                self.user_dict_dirty = true;
            }
            self.last_choice_key = full_input.clone();
            self.last_choice_word = word.clone();
            self.last_choice_ms = now;
            // 按键路径【不写盘】：只标脏，由 daemon 的后台线程按 USER_DICT_SAVE_INTERVAL
            // 合并落盘（Reset / 空闲复位仍会立即 flush）。此前这里同步 save 一次，
            // 300KB 写盘发生在引擎全局锁内、直接拖慢下一次按键。
        }
        // 判断剩余拼音（选词续打）
        let remaining = self.dec.pinyin_input_remaining(&word);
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
                    self.dec.record_user_choice(0, &key, &whole, "");
                    self.user_dict_dirty = true;
                }
                self.phrase_accum.clear();
                self.phrase_key.clear();
            }
            let commit = word;
            self.pinyin.clear();
            self.dec.reset();
            // 【联想】整词上屏后进入联想态：用刚上屏的词触发"短词匹配长句"，
            // 候选窗保留联想结果（composing=false 但 candidates 非空 → 候选窗仍显示）。
            // 打字即清：下一次按键 redecode 会清空 candidates、退出联想态。
            let assoc = self.dec.associate(&commit, ASSOC_WINDOW);
            self.candidates = assoc.into_iter().map(|w| (w, String::new())).collect();
            self.association_active = !self.candidates.is_empty();
            self.last_handled = true;
            self.pending_commit = Some(commit);
        } else {
            // 续打剩余拼音：累积拼接学习
            if self.phrase_accum.is_empty() {
                self.phrase_key = full_input.clone();
            }
            self.phrase_accum.push_str(&word);
            self.pinyin = remaining;
            self.redecode();
            self.last_handled = true;
            self.pending_commit = Some(word);
        }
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
        // 未完成音节：wom → 我，且 们/吗 进前排
        let cands = type_pinyin(&mut sess, "wom");
        assert_eq!(cands[0], "我", "wom={:?}", &cands[..cands.len().min(6)]);
        assert!(
            cands.iter().take(4).any(|c| c == "们" || c == "吗"),
            "wom 应含 们/吗: {:?}",
            &cands[..cands.len().min(6)]
        );
        // 自学习：dayouxi→打游戏 必须压过 大+游戏
        {
            let segs = crate::decoder::engine::best_cover_segments("dayouxi", &sess.dec.dict);
            assert_eq!(segs.concat(), "打游戏", "dayouxi segs={segs:?}");
            let segs2 = crate::decoder::engine::best_cover_segments("nijintiandayouxima", &sess.dec.dict);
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
            let segs = crate::decoder::engine::best_cover_segments("shimingzhaohuan", &sess.dec.dict);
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
            let segs = crate::decoder::engine::best_cover_segments("dixiachengyuyongshi", &sess.dec.dict);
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
}
