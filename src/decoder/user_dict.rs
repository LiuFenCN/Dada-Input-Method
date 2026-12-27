//! 个人词库 / 自学习（C 功能）
//!
//! 把用户常选词的频率叠加进工作词典，使候选随输入习惯偏置——"打字越多，候选越偏常用"。
//!
//! 设计要点：
//! - `UserDict` 是一个 overlay，记录每个 `(lookup_key, word)` 的选中次数。
//!   `lookup_key` 在「全拼」模式为去空格连续拼音（如 `nihao`），在「九键」模式为数字串（如 `64426`）。
//! - 加载/记录时把次数折算成高权重，直接改写 `Dict` 工作副本里对应词条的 `weight`
//!   （不重建整个词典，零延迟），解码函数（`decode_pinyin` / `decode_t9_core` 等）**无需任何改动即生效**。
//! - 文件格式为 TSV（便于导出分享、人工编辑、换机导入）：
//!   - 全拼行：`P\t<key>\t<word>\t<count>\t<带空格拼音>`
//!   - 九键行：`T\t<key>\t<word>\t<count>`
//! - 另支持运行时导入 rime 标准 `词\t拼音\t权重` 词库（`import_rime_dict_file`），合并进当前索引。

use crate::decoder::dict::Dict;
use crate::decoder::keypad::pinyin_to_t9;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// 用户词权重下限：稳定压过静态词（rime 词频通常 < 1e6）。
const USER_TIER: u64 = 1_000_000_000;
/// 每多选中一次追加的权重。
const USER_BUMP: u64 = 1_000;
/// 用户权重上限（远低于 T9 整串短语哨兵 u64::MAX/2，避免喧宾夺主）。
const USER_CAP: u64 = u64::MAX / 4;

/// 【联想 v249】单个前片段最多保留多少个后继搭配。
const SEQ_PER_HEAD: usize = 12;
/// 【联想 v249】搭配表最多保留多少个前片段（超限按累计次数裁剪到 3/4）。
const SEQ_CAP_HEADS: usize = 4000;

/// CJK 统一表意文字（联想搭配只收中文片段）。
fn is_cjk_char(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF)
}

/// 连续同字压缩：中文同一字连续出现 3 次及以上时只保留 2 个。
///
/// 例：「啊啊啊啊啊」→「啊啊」、「啊啊…这个」→「啊啊这个」。
/// 自学习里连续重复的「啊」按长度各存一条（aa/aaa/aaaa…）没有检索价值，
/// 只会在词库页刷屏；保留 2 连叠字即可满足「啊啊」「哈哈」这类真正候选。
pub fn collapse_repeated_cjk(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    let mut prev: Option<char> = None;
    let mut run = 0usize;
    for ch in word.chars() {
        if is_cjk_char(ch) {
            if prev == Some(ch) {
                run += 1;
            } else {
                prev = Some(ch);
                run = 1;
            }
            if run <= 2 {
                out.push(ch);
            }
        } else {
            prev = None;
            run = 1;
            out.push(ch);
        }
    }
    out
}

/// 是否全部为汉字（用于词库合并时排除夹带拉丁/符号的偶发串）。
pub fn is_all_cjk(word: &str) -> bool {
    !word.is_empty() && word.chars().all(is_cjk_char)
}

/// 是否纯叠字词（所有字相同且长度 ≥2，如「啊啊」「哈哈哈」）。
/// 合并长句前缀时跳过它：叠字通常是独立语气词，不应被并进「啊啊这个」。
pub fn is_repeated_cjk_word(word: &str) -> bool {
    let mut it = word.chars();
    let Some(first) = it.next() else {
        return false;
    };
    is_cjk_char(first) && it.next().is_some() && word.chars().all(|c| c == first)
}

/// 【v400】拆分标签里一条记录最多保留几种切法（防索引膨胀）。
pub(crate) const MAX_SPLIT_VARIANTS: usize = 6;

/// 【v400】噪声条目：单字母音节 → 单字（如 a→啊、o→哦）。这类条目只是单键默认首字，
/// 学习无意义且会刷出「啊」类噪声，加载、合并、记忆层统一丢弃/拒收。
///
/// 注意：**不能**把多字母完整音节（duan→端、shi→是）当成噪声 —— 单字偏好完全靠这些
/// 条目持久化并抬高 char_by_syll 权重；v400 初版误删全部单字学习，导致「duan 端」
/// 选多少次都升不上去且重启后清零（用户真机反馈）。
pub fn is_single_syllable_single_char(key: &str, word: &str) -> bool {
    key.chars().count() == 1 && word.chars().count() == 1
}

/// 规范化并校验一条拆分方案：片段非空、至少两段、拼起来恰好等于词本身。
/// 返回用 `|` 连接的标准串；不合法返回 None。
pub(crate) fn normalize_split_variant(word: &str, variant: &str) -> Option<String> {
    let segs: Vec<&str> = variant.split('|').map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
    if segs.len() < 2 {
        return None;
    }
    if segs.concat() != word {
        return None;
    }
    Some(segs.join("|"))
}

/// 往 splits 表里加一种切法（幂等，去重，超过上限不再加）。返回是否新增。
pub(crate) fn add_split_variant(
    splits: &mut HashMap<String, Vec<String>>,
    word: &str,
    variant: &str,
) -> bool {
    let Some(norm) = normalize_split_variant(word, variant) else {
        return false;
    };
    let list = splits.entry(word.to_string()).or_default();
    if list.iter().any(|v| v == &norm) {
        return false;
    }
    if list.len() >= MAX_SPLIT_VARIANTS {
        return false;
    }
    list.push(norm);
    true
}

/// 解析 `A|B;C|D|E` 形式的拆分标签列。
pub(crate) fn parse_splits_str(s: &str) -> Vec<String> {
    s.split(';').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

/// 把某词的 splits 序列化为 TSV 第 6 列内容。
pub fn splits_to_column(splits: &HashMap<String, Vec<String>>, word: &str) -> String {
    splits.get(word).map(|v| v.join(";")).unwrap_or_default()
}

/// 权重落在自学习档（`USER_TIER` 之上）时反查它的选中次数；静态词返回 `None`。
/// 静态词频上限远低于 `USER_TIER`（`core.dict` 最大 2000 万），两者不会混淆。
pub fn user_learn_count(wt: u64) -> Option<u64> {
    wt.checked_sub(USER_TIER).map(|x| x / USER_BUMP)
}

/// 词库同步条目（跨端双向对等合并的最小单元，序列化传输用）。
/// `mode`: 0=全拼, 1=九键, 2=字间关联度。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserDictEntry {
    /// 0=全拼, 1=九键, 2=字间关联度（key=前字，word=后字）
    pub mode: u8,
    /// lookup key（全拼去空格拼音 / 九键数字串 / 关联度前字）
    pub key: String,
    /// 词（关联度模式为后字）
    pub word: String,
    /// 选中次数（关联度模式为累计次数）
    pub count: u64,
    /// 带空格拼音（仅全拼行需要，可为空）
    #[serde(default)]
    pub spaced: String,
    /// 【v400】拆分标签（仅全拼行使用）：多套切法用 `;` 分隔，每套内部片段用 `|` 连接。
    /// 例："我们一起|出去玩;我们|一起|出去玩;我们|一起|出去|玩"
    #[serde(default)]
    pub splits: String,
}

#[derive(Default, Clone)]
pub struct UserDict {
    /// 全拼：key(去空格拼音) -> word -> 选中次数
    pub pinyin: HashMap<String, HashMap<String, u64>>,
    /// 九键：key(数字串) -> word -> 选中次数
    pub t9: HashMap<String, HashMap<String, u64>>,
    /// 英文：key(小写) -> 原词 -> 选中次数（mode=3）。
    /// 英文候选自学习：选中的英文词（含 No Man's Sky 等带空格/撇号词）记到这里，
    /// decode_english 精确/前缀命中时置顶（比静态词表优先）。
    pub english: HashMap<String, HashMap<String, u64>>,
    /// word -> 带空格拼音（补全 word_to_pinyin，便于组词拼音反推/左栏分段）
    pub pinyin_spaced: HashMap<String, String>,
    /// 【v400】拆分标签：word -> 多套切法（每套是一串片段，如 "我们|一起|出去玩"）。
    ///
    /// 目的：让一条长词记录同时承载多种分词方式 ——
    ///   · `user_substr` 按这些切法的「整段 + 连续段组合」建索引，
    ///     打 `women` / `womenyiqi` / `chuqu` 仍能命中长词里的 `我们` / `我们一起` / `出去`；
    ///   · 不再依赖「把每个前缀/子词单独存一条」来维持短拼音候选，
    ///     记忆层和合并时就能把只被长词包含的子词折进长词并打上拆分标签。
    pub splits: HashMap<String, Vec<String>>,
    /// 字间关联度自学习：前字 -> 后字 -> 出现次数。
    /// 多字词/组词提交时累计相邻字对——词是字的组合，记关联比堆整词更省，
    /// 且任何新组合都能按关联度即时拼出（与 `Dict::assoc` 叠加生效）。
    pub assoc: HashMap<char, HashMap<char, u64>>,
    /// 【联想 v249】上屏搭配历史：前一个上屏片段 -> 后一个上屏片段 -> 次数。
    ///
    /// 与 `assoc`（字间关联度）的区别：`assoc` 记的是**词内**相邻字（我+们），
    /// 只能给"下一个字"；这里记的是**跨片段**的真实搭配（我 → 知道、今天 → 先）。
    /// 词库是纯词表，天然没有句子搭配信息，所以「我」后面该接什么只能从
    /// **用户自己怎么打的**里学——这也是唯一能给出「知道 / 来了」这类开放搭配的
    /// 来源（词库前缀扩展只能给「我们 / 我国」这类词内扩展）。
    ///
    /// 上限见 `SEQ_CAP_*`：超限按计数淘汰，避免长期使用后无限膨胀。
    pub seq: HashMap<String, HashMap<String, u64>>,
    /// 本地词库是否有变更（自学习/合并对端后置 true，广播快照后清零）。
    /// 跨端同步轮询据此避免每次轮询都全量序列化词库造成打字锁竞争。
    pub dirty: bool,
    /// 【v385】候选右键「固定到首位」：lookup key -> 按置顶顺序排列的词。
    pub pinned: HashMap<String, Vec<String>>,
    /// 【v385】候选右键「删除」：lookup key -> 不再出现在该输入候选里的词。
    pub blocked: HashMap<String, std::collections::HashSet<String>>,
}

/// 学习信号分层：不同来源的选择对自学习词频贡献不同权重，避免默认上屏/拼接词
/// 与用户明确改选混在一起（改选一次应比默认接受一次上升更快）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LearningSignal {
    /// 空格/首选默认接受：弱正向信号。
    DefaultAccept,
    /// 用户显式点选/数字选词（尤其非首位改选）：最强信号。
    Explicit,
    /// 多段拼接整词（由若干已选片段合成）：中等信号，不覆盖显式选择。
    SentenceCombo,
}

impl LearningSignal {
    pub fn weight(self) -> u64 {
        match self {
            LearningSignal::DefaultAccept => 1,
            LearningSignal::Explicit => 3,
            LearningSignal::SentenceCombo => 2,
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            LearningSignal::DefaultAccept => "default",
            LearningSignal::Explicit => "explicit",
            LearningSignal::SentenceCombo => "combo",
        }
    }
}


impl UserDict {
    pub fn new() -> Self {
        Self::default()
    }

    // ── 【v385】候选右键：固定到首位 / 删除 ──────────────────────────────
    //
    // 语义按「输入串」维度记：`key` 取用户当前敲的原始拼音串（全拼/双拼字母）。
    //   · pin(key, word)：把 word 放到该 key 的置顶列表最前面（再次 pin 会提到最前）；
    //   · block(key, word)：把 word 加入该 key 的黑名单，并从自学习词条里移除；
    //   · 两者的作用点在 DesktopSession 的候选后处理（tsf_proto.rs），不改静态词库。
    /// 把 `word` 固定到 `key` 的首位。重复固定会把该词提到最前。
    pub fn pin(&mut self, key: &str, word: &str) {
        if key.is_empty() || word.is_empty() {
            return;
        }
        let list = self.pinned.entry(key.to_string()).or_default();
        list.retain(|w| w != word);
        list.insert(0, word.to_string());
        // 置顶的词同时解除屏蔽（否则候选过滤会把它删掉）
        if let Some(bl) = self.blocked.get_mut(key) {
            bl.remove(word);
        }
        self.dirty = true;
    }

    /// 取消置顶（供设置页/测试使用）。
    pub fn unpin(&mut self, key: &str, word: &str) {
        if let Some(list) = self.pinned.get_mut(key) {
            list.retain(|w| w != word);
            if list.is_empty() {
                self.pinned.remove(key);
            }
            self.dirty = true;
        }
    }

    /// 把 `word` 从 `key` 的候选中隐藏（删除），并移出置顶与自学习词条。
    pub fn block(&mut self, key: &str, word: &str) {
        if key.is_empty() || word.is_empty() {
            return;
        }
        self.blocked
            .entry(key.to_string())
            .or_default()
            .insert(word.to_string());
        if let Some(list) = self.pinned.get_mut(key) {
            list.retain(|w| w != word);
            if list.is_empty() {
                self.pinned.remove(key);
            }
        }
        // 自学习里若有该词（全拼/双拼 canonical key 形式），一并去掉，避免下次又被学回来置顶
        if let Some(m) = self.pinyin.get_mut(key) {
            m.remove(word);
        }
        self.dirty = true;
    }

    /// 解除屏蔽（供设置页/测试使用）。
    pub fn unblock(&mut self, key: &str, word: &str) {
        if let Some(bl) = self.blocked.get_mut(key) {
            bl.remove(word);
            if bl.is_empty() {
                self.blocked.remove(key);
            }
            self.dirty = true;
        }
    }


    /// 【联想 v249】记录一对**跨片段**上屏搭配（前一个上屏片段 → 后一个）。
    ///
    /// 只收 CJK 片段、长度 ≤ 6 字，避免把标点/英文/长串灌进来。
    /// 容量控制：单前词最多 `SEQ_PER_HEAD` 个后继，前词总数最多 `SEQ_CAP_HEADS`；
    /// 超限时丢"只出现过 1 次"的，仍超限按次数保留头部。
    pub fn record_seq(&mut self, prev: &str, next: &str) {
        let ok = |s: &str| {
            let n = s.chars().count();
            n >= 1 && n <= 6 && s.chars().all(|c| is_cjk_char(c))
        };
        if !ok(prev) || !ok(next) || prev == next {
            return;
        }
        let m = self.seq.entry(prev.to_string()).or_default();
        let c = m.entry(next.to_string()).or_insert(0);
        *c = c.saturating_add(1);
        if m.len() > SEQ_PER_HEAD {
            // 保留计数最高的 SEQ_PER_HEAD-2 个，给新搭配留位置
            let mut v: Vec<(String, u64)> = m.iter().map(|(k, n)| (k.clone(), *n)).collect();
            v.sort_by(|a, b| b.1.cmp(&a.1));
            m.clear();
            for (k, n) in v.into_iter().take(SEQ_PER_HEAD - 2) {
                m.insert(k, n);
            }
        }
        if self.seq.len() > SEQ_CAP_HEADS {
            let mut heads: Vec<(String, u64)> = self
                .seq
                .iter()
                .map(|(k, m)| (k.clone(), m.values().copied().sum::<u64>()))
                .collect();
            heads.sort_by(|a, b| b.1.cmp(&a.1));
            let keep: std::collections::HashSet<String> = heads
                .into_iter()
                .take(SEQ_CAP_HEADS * 3 / 4)
                .map(|x| x.0)
                .collect();
            self.seq.retain(|k, _| keep.contains(k));
        }
        self.dirty = true;
    }

    /// 【联想 v249】查「`prev` 之后用户打过什么」，按次数降序返回后继片段。
    ///
    /// 【v303】重复出现过的搭配优先，只出现过一次的排后面：
    /// 实测用户词库 5,410 条搭配里有 5,024 条是 1 次（93%），它们多是
    /// "句子恰好这么连了一次"的偶然相邻，不代表搭配习惯。若直接按次数排，
    /// 高频前缀（我/你/的）会被大量一次项挤满，联想就成了复读用户最近一句话。
    /// 重复 ≥2 次的先出，剩下的空位才用一次项补。
    pub fn seq_follow(&self, prev: &str, limit: usize) -> Vec<(String, u64)> {
        let Some(m) = self.seq.get(prev) else {
            return Vec::new();
        };
        let mut v: Vec<(String, u64)> = m.iter().map(|(k, n)| (k.clone(), *n)).collect();
        // HashMap 迭代序每进程不同种子 ⇒ 必须有 tiebreaker（次数相同按词排序）
        v.sort_by(|a, b| {
            (b.1 >= 2)
                .cmp(&(a.1 >= 2))
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a.0.cmp(&b.0))
        });
        v.truncate(limit);
        v
    }

/// 记录一次用户选择。
    /// `mode`: 0=全拼, 1=九键, 3=英文；`key` 为对应模式的 lookup key（英文=小写）；
    /// `pinyin_spaced` 仅全拼需要（用于 word_to_pinyin）。
    pub fn record(&mut self, mode: u8, key: &str, word: &str, pinyin_spaced: &str) {
        self.record_counted(mode, key, word, pinyin_spaced, 1);
    }

    /// 学习信号分层后的加权记录：显式选择/拼接整词/默认接受分别加不同权重。
    pub fn record_signal(&mut self, mode: u8, key: &str, word: &str, pinyin_spaced: &str, signal: LearningSignal) {
        self.record_counted(mode, key, word, pinyin_spaced, signal.weight());
    }

    pub fn record_counted(&mut self, mode: u8, key: &str, word: &str, pinyin_spaced: &str, inc: u64) {
        let inc = inc.max(1);
        let map = if mode == 1 {
            &mut self.t9
        } else if mode == 3 {
            &mut self.english
        } else {
            &mut self.pinyin
        };
        map.entry(key.to_string())
            .or_default()
            .entry(word.to_string())
            .and_modify(|c| *c = c.saturating_add(inc))
            .or_insert(inc);
        if mode != 1 && !pinyin_spaced.is_empty() {
            self.pinyin_spaced
                .entry(word.to_string())
                .or_insert(pinyin_spaced.to_string());
        }
        // 字间关联度：多字词/组词的相邻字对累计（词是字的组合）
        self.record_assoc(word);
        self.dirty = true;
    }

    /// 移除一条学习记录（误选降权：用户在同键下改选其它词，判定前词为误选）。
    /// 返回是否确有删除；同步清理 pinyin_spaced（若该词无其它键引用）。
    ///
    /// `mode`：0=全拼 1=九键 2=字间关联 3=英文（词库管理页「逐条删除」也走这里）。
    pub fn remove(&mut self, mode: u8, key: &str, word: &str) -> bool {
        // 【词库管理】mode=2 的 key/word 是「前字→后字」，与另三种的「编码→词」语义不同。
        // 此前它没进 if/else 链，会落到最后那个 `self.pinyin` 分支 —— 在「逐条删除」界面上
        // 表现为"删联想项却删掉了同键的全拼词"。必须单独处理。
        if mode == 2 {
            let (Some(head), Some(tail)) = (key.chars().next(), word.chars().next()) else {
                return false;
            };
            let mut gone = false;
            if let Some(m) = self.assoc.get_mut(&head) {
                gone = m.remove(&tail).is_some();
                if m.is_empty() {
                    self.assoc.remove(&head);
                }
            }
            if gone {
                self.dirty = true;
            }
            return gone;
        }
        let map = if mode == 1 {
            &mut self.t9
        } else if mode == 3 {
            &mut self.english
        } else {
            &mut self.pinyin
        };
        let removed = match map.get_mut(key) {
            Some(m) => m.remove(word).is_some(),
            None => false,
        };
        if removed {
            if mode != 1 {
                // 若该词在所有键下都不再被引用，才清除其拼音缓存
                let still_used = self.pinyin.values().any(|m| m.contains_key(word))
                    || self.t9.values().any(|m| m.contains_key(word))
                    || self.english.values().any(|m| m.contains_key(word));
                if !still_used {
                    self.pinyin_spaced.remove(word);
                    self.splits.remove(word);
                }
            }
            self.dirty = true;
        }
        removed
    }

    /// 把多字词的相邻字对计入关联度自学习表（单字无相邻对，跳过）。
    fn record_assoc(&mut self, word: &str) {
        let chars: Vec<char> = word.chars().collect();
        for w in chars.windows(2) {
            let e = self
                .assoc
                .entry(w[0])
                .or_default()
                .entry(w[1])
                .or_insert(0);
            *e = e.saturating_add(1);
        }
    }

    /// 是否空（无学习记录）。
    pub fn is_empty(&self) -> bool {
        self.pinyin.is_empty() && self.t9.is_empty() && self.english.is_empty() && self.assoc.is_empty()
    }

    // ---- 跨端同步：序列化 / 双向对等合并 ----

    /// 展平为同步条目列表（全拼 + 九键 + 字间关联度）。
    pub fn to_sync_entries(&self) -> Vec<UserDictEntry> {
        let mut out = Vec::new();
        for (key, words) in &self.pinyin {
            for (word, count) in words {
                out.push(UserDictEntry {
                    mode: 0,
                    key: key.clone(),
                    word: word.clone(),
                    count: *count,
                    spaced: self.pinyin_spaced.get(word).cloned().unwrap_or_default(),
                    splits: splits_to_column(&self.splits, word),
                });
            }
        }
        for (key, words) in &self.t9 {
            for (word, count) in words {
                out.push(UserDictEntry {
                    mode: 1,
                    key: key.clone(),
                    word: word.clone(),
                    count: *count,
                    spaced: String::new(),
                    splits: String::new(),
                });
            }
        }
        for (key, words) in &self.english {
            for (word, count) in words {
                out.push(UserDictEntry {
                    mode: 3,
                    key: key.clone(),
                    word: word.clone(),
                    count: *count,
                    spaced: String::new(),
                    splits: String::new(),
                });
            }
        }
        for (a, m) in &self.assoc {
            for (b, cnt) in m {
                out.push(UserDictEntry {
                    mode: 2,
                    key: a.to_string(),
                    word: b.to_string(),
                    count: *cnt,
                    spaced: String::new(),
                    splits: String::new(),
                });
            }
        }
        out
    }

    /// 双向对等合并对端快照（幂等，可反复接收同一快照）。
    /// - 词频（全拼/九键）：次数取最大值 —— 两端各自累计，合并后收敛到更高者；
    /// - 字间关联度：次数取最大值 —— 与词频一致，避免整包快照反复同步导致无限累加；
    /// - `pinyin_spaced`：本地缺失时补全。
    /// 返回发生变更的条目数（0 表示无变化，调用方可不落盘）。
    pub fn merge_entries(&mut self, entries: &[UserDictEntry]) -> usize {
        self.merge_entries_tracked(entries).0
    }

    /// 同 `merge_entries`，同时返回本次真正发生变化的条目 (mode, key, word)。
    /// 引擎合并对端快照后只对这几条做增量 apply_entry，避免整份用户词库
    /// `apply_to` 全量重放（数万条时持锁数秒，直接卡住所有按键）。
    pub fn merge_entries_tracked(
        &mut self,
        entries: &[UserDictEntry],
    ) -> (usize, Vec<(u8, String, String)>) {
        let mut changed = 0usize;
        let mut touched: Vec<(u8, String, String)> = Vec::new();
        let mut seen: std::collections::HashSet<(u8, String, String)> =
            std::collections::HashSet::new();
        for e in entries {
            let mut did = false;
            match e.mode {
                0 => {
                    if is_single_syllable_single_char(&e.key, &e.word) {
                        continue;
                    }
                    let m = self.pinyin.entry(e.key.clone()).or_default();
                    let cur = m.entry(e.word.clone()).or_insert(0);
                    if e.count > *cur {
                        *cur = e.count;
                        did = true;
                    }
                    if !e.spaced.is_empty() {
                        let entry = self.pinyin_spaced.entry(e.word.clone()).or_default();
                        if entry.is_empty() {
                            *entry = e.spaced.clone();
                            did = true;
                        }
                    }
                    for v in parse_splits_str(&e.splits) {
                        if add_split_variant(&mut self.splits, &e.word, &v) {
                            did = true;
                        }
                    }
                }
                1 => {
                    let m = self.t9.entry(e.key.clone()).or_default();
                    let cur = m.entry(e.word.clone()).or_insert(0);
                    if e.count > *cur {
                        *cur = e.count;
                        did = true;
                    }
                }
                2 => {
                    let a = match e.key.chars().next() {
                        Some(c) => c,
                        None => continue,
                    };
                    let b = match e.word.chars().next() {
                        Some(c) => c,
                        None => continue,
                    };
                    let m = self.assoc.entry(a).or_default();
                    let cur = m.entry(b).or_insert(0);
                    if e.count > *cur {
                        *cur = e.count;
                        did = true;
                    }
                }
                3 => {
                    let m = self.english.entry(e.key.clone()).or_default();
                    let cur = m.entry(e.word.clone()).or_insert(0);
                    if e.count > *cur {
                        *cur = e.count;
                        did = true;
                    }
                }
                _ => {}
            }
            if did {
                changed += 1;
                let k = (e.mode, e.key.clone(), e.word.clone());
                if seen.insert(k.clone()) {
                    touched.push(k);
                }
            }
        }
        if changed > 0 {
            self.dirty = true;
        }
        (changed, touched)
    }

    /// 本地词库是否有变更（跨端同步轮询据此决定是否需要全量快照）。
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// 广播快照后清零变更标记。
    pub fn mark_clean(&mut self) {
        self.dirty = false;
    }

    /// 对同步条目列表做内容哈希（广播去重：内容未变则不重复广播）。
    pub fn user_dict_hash(entries: &[UserDictEntry]) -> String {
        let mut h: u64 = 0xcbf29ce484222325;
        // 稳定序列化：按 (mode,key,word) 排序后逐字节混入
        let mut sorted: Vec<&UserDictEntry> = entries.iter().collect();
        sorted.sort_by(|a, b| (a.mode, &a.key, &a.word).cmp(&(b.mode, &b.key, &b.word)));
        for e in sorted {
            for b in e.key.bytes().chain(e.word.bytes()).chain(e.spaced.bytes()).chain(e.splits.bytes()) {
                h ^= b as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
            h ^= e.count;
            h = h.wrapping_mul(0x100000001b3);
            h ^= e.mode as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        format!("{:016x}", h)
    }

    /// 把全部记录折算权重后叠加进工作词典（加载后 / 重置后调用一次）。
    pub fn apply_to(&self, dict: &mut Dict) {
        let t_all = std::time::Instant::now();
        // 【启动性能修复 —— 引擎重启从 42 秒降到 1 秒级】
        //
        // 原先每条用户词条都调 `pool_word`（**线性扫描**整个词池）。该函数的注释写着
        // "自学习插入为单条低频操作，线性查重 ~1ms 可接受" —— 这个假设在**批量**路径
        // 上不成立：启动时 `apply_to` 要把 2 万条全量重放一遍，
        //   20,930 条 × 646,725 词 ≈ 1.35×10¹⁰ 次字符串比较 ≈ **40 秒**
        // （实测引擎从进程启动到端口就绪 42s，且词库加载本身只占 2.3s，全额对得上）。
        //
        // 这里改为**先建一次 HashMap 反查表**，全部条目走 O(1) 的 `pool_word_fast`。
        // 关键：`pool_idx` 是**函数局部变量，`apply_to` 返回即释放** ——
        // 既拿到 O(1)，又不违反原设计"不常驻 35MB 反查表"的内存目标。
        // 建表本身只遍历一次 word_pool（数十毫秒）。
        let mut pool_idx: HashMap<String, u32> = dict
            .word_pool
            .iter()
            .enumerate()
            .map(|(i, s)| (s.clone(), i as u32))
            .collect();
        log::info!("[Startup]     apply_to 建索引 = {:?}", t_all.elapsed());
        // 【非确定性修复】self.pinyin / self.t9 / self.english 都是 HashMap，
        // 迭代序每进程随机（RandomState 种子不同）。等权条目（同 count 的不同词）
        // 进入 word_by_pinyin / char_by_syll / word_by_t9 / user_substr 等列表的
        // **推送序**随之随机，而各列表的 sort_by 只按权重（Rust 稳定排序保序）
        // ⇒ 等权候选的相对顺序跨进程不同——这是「时好时坏」类 bug 的深层来源。
        // 改为先按键、再按词名定序后应用：推送序完全确定，等权次序=字典序。
        // 语义不受影响：已有条目更新都是 max（幂等），唯一定序敏感的是
        // insert_word_pinyin 的等权首写者与各列表的等权相邻次序。
        // 词条定序遍历助手：键内按词名排序，消除内层 HashMap 迭代序。
        fn sorted_words<'a>(words: &'a HashMap<String, u64>) -> Vec<(&'a String, &'a u64)> {
            let mut wk: Vec<(&'a String, &'a u64)> = words.iter().collect();
            wk.sort_by(|a, b| a.0.cmp(b.0));
            wk
        }
        let mut t = std::time::Instant::now();
        let mut n_p = 0usize;
        let mut pkeys: Vec<&String> = self.pinyin.keys().collect();
        pkeys.sort();
        for key in pkeys {
            for (word, count) in sorted_words(&self.pinyin[key]) {
                Self::apply_pinyin(
                    dict,
                    key,
                    word,
                    *count,
                    &self.pinyin_spaced,
                    Some(&mut pool_idx),
                );
                n_p += 1;
            }
        }
        log::info!("[Startup]     apply_to pinyin({n_p} 条) = {:?}", t.elapsed());
        t = std::time::Instant::now();
        let mut n_t = 0usize;
        let mut tkeys: Vec<&String> = self.t9.keys().collect();
        tkeys.sort();
        for key in tkeys {
            for (word, count) in sorted_words(&self.t9[key]) {
                Self::apply_t9_entry(dict, key, word, *count, Some(&mut pool_idx));
                n_t += 1;
            }
        }
        log::info!("[Startup]     apply_to t9({n_t} 条) = {:?}", t.elapsed());
        t = std::time::Instant::now();
        let mut n_e = 0usize;
        let mut ekeys: Vec<&String> = self.english.keys().collect();
        ekeys.sort();
        for key in ekeys {
            for (word, count) in sorted_words(&self.english[key]) {
                Self::apply_english(dict, key, word, *count, Some(&mut pool_idx));
                n_e += 1;
            }
        }
        log::info!("[Startup]     apply_to english({n_e} 条) = {:?}", t.elapsed());
        t = std::time::Instant::now();
        Self::apply_assoc_to(dict, &self.assoc);
        log::info!(
            "[Startup]     apply_to assoc({} 头字) = {:?}",
            self.assoc.len(),
            t.elapsed()
        );
        t = std::time::Instant::now();
        // 自学习词字串索引：由 pinyin_spaced 全量重建（幂等，可反复 apply）。
        // 【非确定性修复】同样按键/词定序遍历（user_substr 列表推送序确定）。
        dict.user_substr.clear();
        let mut uskeys: Vec<&String> = self.pinyin.keys().collect();
        uskeys.sort();
        for key in uskeys {
            let mut wk: Vec<(&String, &u64)> = self.pinyin[key].iter().collect();
            wk.sort_by(|a, b| a.0.cmp(b.0));
            for (word, count) in wk {
                if let Some(spaced) = self.pinyin_spaced.get(word) {
                    Self::add_user_substr(dict, word, spaced, *count, self.splits.get(word));
                }
            }
        }
        log::info!("[Startup]     apply_to user_substr 重建 = {:?}", t.elapsed());
        log::info!("[Startup]     apply_to 合计 = {:?}", t_all.elapsed());
    }

    /// 单条立即生效（记录时调用，避免每次重放全量）。
    /// 传入 user_dict 中该 (key, word) 的【实际累计次数】而非硬编码 1——
    /// 否则 apply_pinyin/t9 用 count 计算权重后取 max，每次选择都只会停留在
    /// count=1 档位，重复选同一词也不会抬高权重（自学习永远压不过静态词）。
    pub fn apply_entry(&self, dict: &mut Dict, mode: u8, key: &str, word: &str, pinyin_spaced: &str) {
        let count = if mode == 1 {
            self.t9
                .get(key)
                .and_then(|m| m.get(word))
                .copied()
                .unwrap_or(1)
        } else if mode == 3 {
            self.english
                .get(key)
                .and_then(|m| m.get(word))
                .copied()
                .unwrap_or(1)
        } else {
            self.pinyin
                .get(key)
                .and_then(|m| m.get(word))
                .copied()
                .unwrap_or(1)
        };
        if mode == 1 {
            Self::apply_t9_entry(dict, key, word, count, None);
        } else if mode == 3 {
            Self::apply_english(dict, key, word, count, None);
        } else {
            Self::apply_pinyin(dict, key, word, count, &self.pinyin_spaced, None);
        }
        // 关联度单条立即叠加：多字词相邻字对（用累计次数 → 与 apply_to 同语义，
        // 幂等：重复应用/热重载不会膨胀工作词典里的 assoc 权重）
        if word.chars().count() >= 2 {
            let mut a: HashMap<char, HashMap<char, u64>> = HashMap::new();
            let chars: Vec<char> = word.chars().collect();
            for w in chars.windows(2) {
                let cnt = self
                    .assoc
                    .get(&w[0])
                    .and_then(|m| m.get(&w[1]))
                    .copied()
                    .unwrap_or(1);
                a.entry(w[0]).or_default().insert(w[1], cnt);
            }
            Self::apply_assoc_to(dict, &a);
        }
        // 自学习词字串索引：单条立即生效（与 apply_to 同语义，幂等）。
        if word.chars().count() >= 2 {
            // 【v-s1 长句学短词】生产路径(tsf_proto select_candidate)此前把 pinyin_spaced
            // 传空串 → 子串学习条件(非空)从不满足，长句/长词选词后打短拼音永远命中不了
            // 已学词段。空串时从词典重建：整词读音表优先，缺则逐字最高频读音拼接。
            let spaced = if pinyin_spaced.is_empty() {
                Self::rebuild_spaced_pinyin(dict, word)
            } else {
                pinyin_spaced.to_string()
            };
            if !spaced.is_empty() {
                Self::add_user_substr(dict, word, &spaced, count, self.splits.get(word));
            }
        }
    }

    /// 从词典重建词的带空格拼音（子串学习用）：整词 `word_to_pinyin` 优先；
    /// 缺则逐字 `syllable_readings_of` 最高频读音拼接；重建失败返回空串。
    pub(crate) fn rebuild_spaced_pinyin(dict: &Dict, word: &str) -> String {
        if let Some((sp, _)) = dict.word_to_pinyin.get(word) {
            let sylls: Vec<&str> = sp.split_whitespace().collect();
            if sylls.len() == word.chars().count() {
                return sp.clone();
            }
        }
        let mut out = Vec::new();
        for c in word.chars() {
            let rs = dict.syllable_readings_of(&c.to_string());
            match rs.first() {
                Some(s) => out.push(s.clone()),
                None => return String::new(),
            }
        }
        out.join(" ")
    }

    /// 【v400】按拆分标签把「整段 + 连续段组合」写入 `Dict::user_substr`。
    ///
    /// 例：`我们一起出去玩` 的拆分是 `我们|一起|出去玩` / `我们|一起|出去|玩` 时，
    /// 写入 `women→我们`、`yiqi→一起`、`chuqu→出去`、`womenyiqi→我们一起`、
    /// `chuquwan→出去玩`、`yiqichuquwan→一起出去玩` …（不再写入「们一」「起出」这类
    /// 横跨词边界的噪声子串）；没有拆分标签的旧条目仍走全子串回退，保持兼容。
    /// 权重取 max（幂等，热重载/多次 apply 不膨胀）；音节与字数必须对齐。
    fn add_user_substr(
        dict: &mut Dict,
        word: &str,
        spaced: &str,
        count: u64,
        splits: Option<&Vec<String>>,
    ) {
        let sylls: Vec<&str> = spaced.split_whitespace().collect();
        let chars: Vec<char> = word.chars().collect();
        if sylls.len() != chars.len() || chars.len() < 2 {
            return;
        }
        let w = USER_TIER.saturating_add(count.saturating_mul(USER_BUMP)).min(USER_CAP);
        // 先收集要索引的 (key, sub)，去重后一次写入。
        let mut pairs: Vec<(String, String)> = Vec::new();
        let mut used_splits = 0usize;
        if let Some(variants) = splits {
            for var in variants {
                let segs: Vec<&str> = var.split('|').filter(|s| !s.is_empty()).collect();
                if segs.len() < 2 {
                    continue;
                }
                // 片段 → 汉字区间 [bounds[i], bounds[i+1])
                let mut bounds: Vec<usize> = Vec::with_capacity(segs.len() + 1);
                bounds.push(0);
                let mut ok = true;
                for s in &segs {
                    let start = *bounds.last().unwrap();
                    let end = start + s.chars().count();
                    if end > chars.len() {
                        ok = false;
                        break;
                    }
                    let piece: String = chars[start..end].iter().collect();
                    if piece != *s {
                        ok = false;
                        break;
                    }
                    bounds.push(end);
                }
                if !ok || bounds.last() != Some(&chars.len()) {
                    continue;
                }
                used_splits += 1;
                for a in 0..segs.len() {
                    for b in (a + 1)..=segs.len() {
                        let ci = bounds[a];
                        let cj = bounds[b];
                        if cj - ci < 2 {
                            continue;
                        }
                        pairs.push((sylls[ci..cj].concat(), chars[ci..cj].iter().collect()));
                    }
                }
            }
        }
        if used_splits == 0 {
            // 旧数据/无拆分标签：保留原全子串回退（星露谷物语 → 星露/露谷/物语…）
            for i in 0..chars.len() {
                for j in (i + 1)..=chars.len() {
                    if j - i < 2 {
                        continue;
                    }
                    pairs.push((sylls[i..j].concat(), chars[i..j].iter().collect()));
                }
            }
        }
        pairs.sort();
        pairs.dedup();
        for (key, sub) in pairs {
            let list = dict.user_substr.entry(key).or_default();
            match list.iter_mut().find(|(x, _)| x == &sub) {
                Some((_, ww)) => *ww = (*ww).max(w),
                None => list.push((sub, w)),
            }
        }
    }

    /// 把用户关联度以高权重叠加进 `Dict::assoc`。
    /// 取 max 而非累加 —— 保证「整份 user_dict 重复 apply（热重载/多次广播）」幂等不膨胀，
    /// 自学习靠累计次数（count 随选择递增）驱动权重上升。
    ///
    /// 【v303】**权重必须反映"用过几次"**。旧实现是 `USER_TIER + count×BUMP`：
    /// tier(1e9) 远大于任何静态字对（常见字对是词频求和，量级 1e7），于是
    /// "只拼过一次的偶然组合"和"用过几百次的固定搭配"拿到几乎相同的分数
    /// （1.000000e9 与 1.0003e9，`ln` 之后只差 0.0003）。
    /// 结果就是自学习对"哪个组合更恰当"几乎没有分辨力——正好是用户要的
    /// "按使用频率最高的组合"的反面。
    ///
    /// 现在改成按次数平方增长（单位 1e6）：
    /// - 1 次 = 1e6（弱证据，低于常见静态字对，不会凭一次误拼改写组句）
    /// - 2 次 = 4e6，5 次 = 25e6（与常见字对同量级），10 次 = 1e8（稳定压过静态）
    /// - 上限 1e12，避免老大难数据无限膨胀
    ///
    /// 用平方而不是线性，是因为打分走 `ln`：平方让"次数"在 `ln` 空间里仍保持
    /// 可分辨的差距（ln(1)=13.8 / ln(25)=17.0 / ln(100)=18.4）。
    fn assoc_weight(count: u64) -> u64 {
        const UNIT: u64 = 1_000_000;
        const CAP: u64 = 1_000_000_000_000;
        let c = count.min(4096);
        UNIT.saturating_mul(c.saturating_mul(c)).min(CAP)
    }

    pub(crate) fn apply_assoc_entry(dict: &mut Dict, a: char, b: char, count: u64) {
        let w = Self::assoc_weight(count);
        let e = dict.assoc.entry(a).or_default().entry(b).or_insert(0);
        *e = (*e).max(w);
    }

    fn apply_assoc_to(dict: &mut Dict, assoc: &HashMap<char, HashMap<char, u64>>) {
        for (a, m) in assoc {
            for (b, cnt) in m {
                Self::apply_assoc_entry(dict, *a, *b, *cnt);
            }
        }
    }

    /// 应用一条拼音词条。
    ///
    /// `idx`：词池反查表。**批量启动路径必须传 `Some`** —— 见 `apply_to` 的说明：
    /// 逐条调线性版 `pool_word` 会退化成 O(条数 × 词池)，两万条要 40 秒。
    /// 运行时单条（`apply_entry`）传 `None` 即可（一次线性查重 ~1ms，符合原设计）。
    fn apply_pinyin(
        dict: &mut Dict,
        key: &str,
        word: &str,
        count: u64,
        spaced: &HashMap<String, String>,
        idx: Option<&mut HashMap<String, u32>>,
    ) {
        // 单字用户词：key 必须是【完整合法音节】（如 "le"）。若 key 是不完整键（如单字母 "l"，或
        // "fang" 这类未拼完的音节），把它写进 word_by_pinyin 会让 decode_pinyin 误判该输入为"已完整
        // 成词"，从而把原本该走"前缀匹配"（数百候选）的单键输入压缩成只剩该词——表现为"打不出字"。
        // 优先从 word_to_pinyin 还原完整音节（如 "s" 选 是 -> "shi"、"d" 选 的 -> "de"），
        // 使旧版"部分输入自学习"也能正确叠加到完整音节上；实在还原不了才忽略。
        let mut eff_keys: Vec<String> = Vec::new();
        let mut eff_key = key.to_string();
        if word.chars().count() == 1 && !dict.char_by_syll.contains_key(&eff_key) {
            // 单字 + key 不是完整音节（如 "x"）：按读音反查恢复与本次输入一致的完整音节
            // （x → xing），而不是 word_to_pinyin 里词频最高/最先的一个（行 可能是 hang）。
            let readings = dict.syllable_readings_of(word);
            let recovered: String = readings
                .iter()
                .find(|r| r.starts_with(key))
                .or_else(|| readings.first())
                .cloned()
                .unwrap_or_default();
            if !recovered.is_empty() && dict.char_by_syll.contains_key(&recovered) {
                eff_key = recovered;
            } else {
                return;
            }
        }
        eff_keys.push(eff_key.clone());
        // 多字词：key 是不完整键时（如旧版 "wuh"→芜湖），除了原键再补一份到完整拼音键
        // （wuhu），使完整拼 wuhu、首字母 wh 也能吃到这部分输入的自学习权重——
        // 否则用户反复选"芜湖"只对 wuh 生效，打 wuhu/wh 时依然顶不掉静态的"呜呼"。
        if word.chars().count() > 1 {
            let recovered: String = dict
                .word_to_pinyin
                .get(word)
                .map(|(sp, _)| sp.split_whitespace().collect())
                .unwrap_or_default();
            if !recovered.is_empty() && recovered != eff_key {
                eff_keys.push(recovered);
            }
        }
        let w = USER_TIER.saturating_add(count.saturating_mul(USER_BUMP)).min(USER_CAP);
        // 【启动性能修复】有反查表时走 O(1)；运行时单条也先查当前 key 的候选表，
        // 避免 pool_word 线性扫 50 万词池（内存紧张时扫 13MB 指针表会硬缺页卡顿）。
        // 静态库里已有但挂在别的读音键上的词才回退线性查重。
        let pool_len_before = dict.word_pool.len() as u32;
        let wi = match idx {
            Some(ix) => crate::decoder::dict::pool_word_fast(&mut dict.word_pool, ix, word),
            None => {
                let found = eff_keys.iter().find_map(|ek| {
                    dict.word_by_pinyin.get(ek).and_then(|list| {
                        list.iter().find_map(|(wi, _)| {
                            dict.word_pool
                                .get(*wi as usize)
                                .filter(|s| s.as_str() == word)
                                .map(|_| *wi)
                        })
                    })
                });
                if let Some(wi) = found {
                    wi
                } else if !dict.word_to_pinyin.contains_key(word) {
                    let wi = dict.word_pool.len() as u32;
                    dict.word_pool.push(word.to_string());
                    wi
                } else {
                    crate::decoder::dict::pool_word(&mut dict.word_pool, word)
                }
            }
        };
        // 词池只追加：入池前没有、现在拿到尾部序号的，就是静态词库里查无此词的
        // 自学习串（叶凯士）。记下来给 `engine::thin_learned_junk` 用——低频真词
        // （唯美 294）不能误记，`word_to_pinyin` 被 trim 降采样过，不能拿它判存在性。
        if wi >= pool_len_before && word.chars().count() >= 2 {
            dict.learned_only.insert(word.to_string());
        }
        for ek in &eff_keys {
            // 【v283】覆盖前留底静态词频（见 `Dict::static_weight`）。
            let mut static_seen: Option<u64> = None;
            if let Some(list) = dict.word_by_pinyin.get_mut(ek) {
                if let Some(e) = list.iter_mut().find(|(x, _)| *x == wi) {
                    if e.1 < USER_TIER {
                        static_seen = Some(e.1);
                    }
                    e.1 = e.1.max(w);
                } else {
                    list.push((wi, w));
                }
                // 等权时按词池序号定序：基础词库先入池（序号小）、自学习新词后入池，
                // 于是「同一次学习次数」的真词（第一发）压过组句噪声（的一发），
                // 且顺序不再随 HashMap 迭代序漂移。
                list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            } else {
                dict.word_by_pinyin.insert(ek.clone(), vec![(wi, w)]);
            }
            if let Some(old) = static_seen {
                dict.static_weight.entry(wi).or_insert(old);
            }
        }
        // 单字：同步 char_by_syll（key 即音节，仅用第一个规范化键）
        if word.chars().count() == 1 {
            if let Some(list) = dict.char_by_syll.get_mut(&eff_key) {
                if let Some(e) = list.iter_mut().find(|(x, _)| x == word) {
                    e.1 = e.1.max(w);
                } else {
                    list.push((word.to_string(), w));
                }
                list.sort_by(|a, b| b.1.cmp(&a.1));
            }
        }
        // word_to_pinyin：仅当缺失，便于组词拼音反推
        {
            // word_to_pinyin 权重也要抬上去：否则排序仍用静态词频，
            // 自学习「选了一次」在按词频比较时顶不掉旧词（用户：学习太慢）。
            let raw = spaced
                .get(word)
                .cloned()
                // 无拼音列时按音节切分重建（"xingne" → "xing ne"）：
                // 否则无空格拼音会让 top_pinyin 解析成 1 个"音节"，被 active 过滤后
                // 回退到最高频字读音（行→hang），rank 按错误读音删掉行呢/行么。
                .or_else(|| split_pinyin_sylls(dict, &key))
                .unwrap_or_else(|| key.to_string());
            // 【#23 九键"整句分词当一个候选"】读音的音节数必须与字数对齐。
            // 全拼打 "zhongmodi" 选单字「终」时，key 是【整串输入】，split_pinyin_sylls
            // 会切出 "zhong mo di" 挂到一个字上。九键据此把 12 键当成一段的读音
            // （左栏首项变成 "chen bai jin qu"、顶部拼音串同步错乱）。
            // 单字退回本次规范化出的 eff_key（已验证是 char_by_syll 的真音节）；
            // 多字退回逐字重建；重建不出来就不写，让基础词库的读音保留。
            let n_chars = word.chars().count();
            // 【读音校验】split_pinyin_sylls 只按「合法音节表」贪婪切分，残键的尾巴
            // 可能被切成另一个真音节：`P nengbun 尼奥你` 切出 "neng bu n"（n=嗯 是合法
            // 音节），3 音节恰好对上 3 个字，于是把假读音写进 word_to_pinyin
            // （尼奥你 真读音 niaoni）。假读音让「尼奥你」在 nengbun 上通过键位校验、
            // 顶着 MAX/2 常驻首位。校验每个切出的音节确实是对应汉字的读音，
            // 不一致就逐字重建。
            let sylls_match_word = |s: &str| -> bool {
                let sylls: Vec<&str> = s.split_whitespace().collect();
                sylls.len() == n_chars
                    && word
                        .chars()
                        .zip(sylls)
                        .all(|(ch, syl)| dict.syllable_readings_of(&ch.to_string()).iter().any(|r| r == syl))
            };
            let sp = if sylls_match_word(&raw) {
                raw
            } else if n_chars == 1 {
                eff_key.clone()
            } else {
                Self::rebuild_spaced_pinyin(dict, word)
            };
            if !sp.is_empty() {
                insert_word_pinyin(&mut dict.word_to_pinyin, word, sp, w);
            }
        }
    }

    /// t9 词条应用入口：键以 "L" 开头的是【九键字母偏好】记录（L5 -> 5 键偏好字母），
    /// 写入 `Dict::t9_letter_freq`（不污染词库、不进候选）；普通键走 `apply_t9`。
    fn apply_t9_entry(
        dict: &mut Dict,
        key: &str,
        word: &str,
        count: u64,
        idx: Option<&mut HashMap<String, u32>>,
    ) {
        if let Some(d) = key.strip_prefix('L') {
            if let (Some(dc), Some(wc)) = (d.chars().next(), word.chars().next()) {
                let m = dict.t9_letter_freq.entry(dc).or_default();
                let e = m.entry(wc).or_insert(0);
                *e = (*e).max(count);
            }
            return;
        }
        // 【启动性能修复】必须把 idx 透传下去 —— 第一版这里写死 None，
        // 导致 T9 路径仍走线性 pool_word，实测 4206 条耗 8.66s（每条约 2ms）。
        Self::apply_t9(dict, key, word, count, idx);
    }

    /// 英文自学习应用：小写 key -> 原词 -> 次数，写入 `Dict::english_extra`
    /// （decode_english 命中时置顶）。取 max 保证幂等（热重载/重复 apply 不膨胀）。
    fn apply_english(
        dict: &mut Dict,
        key: &str,
        word: &str,
        count: u64,
        _idx: Option<&mut HashMap<String, u32>>,
    ) {
        if key.is_empty() || word.is_empty() {
            return;
        }
        if let Some(e) = dict
            .english_extra
            .iter_mut()
            .find(|(l, o, _)| l == key && o == word)
        {
            e.2 = e.2.max(count);
        } else {
            dict.english_extra
                .push((key.to_string(), word.to_string(), count));
        }
    }

    fn apply_t9(
        dict: &mut Dict,
        key: &str,
        word: &str,
        count: u64,
        idx: Option<&mut HashMap<String, u32>>,
    ) {
        // 【哒哒】防错词污染自学习库：词的读音九键必须与 key 匹配（全等或互为前缀）
        // 才叠加。历史脏词「是机好图」(shiji+haotu=7445442688) 被记到 744542688 键上，
        // 导致该串 top 词/top 拼音/候选/删除键状态全被污染；「实际凹凸」(744542688)
        // 正常放行。多字词查不到读音视为无法校验 → 拒绝；单字查不到读音放行
        // （单字记录是前缀语义，危害极小）。
        // 【多音字校验修复】逐字重建只取词频最高读音会误拒：行呢 的 行 取 hang(426)
        // → 426463 ≠ 946463 被拒，自学习词从文件加载时进不了九键候选。改用
        // 多音全枚举（任一读音组合匹配即放行），并用匹配的带空格读音修正
        // word_to_pinyin（apply_pinyin 在无拼音列时兜底了无空格 key "xingne"，
        // 会污染 top_pinyin/组词使 comp 错乱）。
        let w = USER_TIER.saturating_add(count.saturating_mul(USER_BUMP)).min(USER_CAP);
        // 【非确定性修复】word_to_pinyin 必须走权重守卫的 insert_word_pinyin，
        // 不能用裸 insert。裸 insert 的危害实录（单键 l 首位 来/了 时好时坏）：
        //   P le 了 653 → 权重 1_000_653_000，word_to_pinyin[了]="le"
        //   T 5426468 了 1 → 经 liao 读音匹配（"liao"→54268 是 key 5426468 前缀）
        //     返回 "liao"，裸 insert 把 了 的读音覆写成 "liao"（权重反而降到 1_000_001_000）
        //   T9 各键在 apply_to 里按 HashMap 迭代序（每进程随机种子）竞争，
        //     最后写入者胜出 ⇒ word_to_pinyin[了] 随机 = "le"/"liao"。
        //   tsf_proto 的 pylen 过滤（单键 max_py=3）把 "liao"(4 字母) 的「了」当
        //   "拼音长于输入"删掉 ⇒ boost 精确键加分无从施加 ⇒ 「来」借尾部补字居首。
        // 加了守卫后 T9 低权重条目再也压不过 P 条目，读音恢复确定性。
        match word_t9_matching_reading(dict, word, key) {
            Some(spaced) => {
                insert_word_pinyin(&mut dict.word_to_pinyin, word, spaced, w);
            }
            None => {
                // 多字词读音键与 key 不一致（如打 96894=you xi 选「哟西」yo xi=9694）
                // 也放行：key 是用户【真实输入串】，词由用户在该串候选中主动选出，
                // 下次打同串应直接命中。仅跳过读音校验，但必须用 key 重建带空格拼音
                // （split_pinyin_sylls，如 96894 -> "you xi"）：否则词无 word_to_pinyin，
                // rank_words_by_active 按最低分排到候选末尾，用户感知"自学习没生效"——
                // 悠西读音键恰=96894 有拼音能排前、哟西 9694 没拼音被压后。
                if word.chars().count() >= 2 {
                    if let Some(sp) = split_pinyin_sylls(dict, key) {
                        insert_word_pinyin(&mut dict.word_to_pinyin, word, sp, w);
                    }
                }
            }
        }
        // 【启动性能修复】同 apply_pinyin：批量路径传 idx 走 O(1)
        let pool_len_before = dict.word_pool.len() as u32;
        let wi = match idx {
            Some(ix) => crate::decoder::dict::pool_word_fast(&mut dict.word_pool, ix, word),
            None => crate::decoder::dict::pool_word(&mut dict.word_pool, word),
        };
        // 【v283】与 `apply_pinyin` 对齐：词池里本来没有、现在拿到尾部序号的多字词，
        // 就是词库查无此词的自学习串，必须登记进 `learned_only`。
        // 此前只有全拼路径登记，T9 学习来的新词（实测 `T 969426424432653 我想吃 5`）
        // 被当成静态真词 ⇒ 拿到 `W_WHOLE` 档，把整句解读挤成「我想吃」，
        // 打 woxiangchifanle 再也出不来「我想吃饭了」，`thin_learned_junk` 也失效。
        if wi >= pool_len_before && word.chars().count() >= 2 {
            dict.learned_only.insert(word.to_string());
        }
        // 【v283】覆盖前留底静态词频（见 `Dict::static_weight`）。
        let mut static_seen: Option<u64> = None;
        if let Some(list) = dict.word_by_t9.get_mut(key) {
            if let Some(e) = list.iter_mut().find(|(x, _)| *x == wi) {
                if e.1 < USER_TIER {
                    static_seen = Some(e.1);
                }
                e.1 = e.1.max(w);
            } else {
                list.push((wi, w));
            }
            list.sort_by(|a, b| b.1.cmp(&a.1));
            if list.len() > 1024 {
                list.truncate(1024);
            }
        } else {
            dict.word_by_t9.insert(key.to_string(), vec![(wi, w)]);
        }
        if let Some(old) = static_seen {
            dict.static_weight.entry(wi).or_insert(old);
        }
        if word.chars().count() == 1 {
            if let Some(list) = dict.char_by_t9.get_mut(key) {
                if let Some(e) = list.iter_mut().find(|(x, _)| x == word) {
                    e.1 = e.1.max(w);
                } else {
                    list.push((word.to_string(), w));
                }
                list.sort_by(|a, b| b.1.cmp(&a.1));
            }
            // 单字自学习还必须叠加到该字读音的 char_by_syll / word_by_pinyin：
            // 九键【单键/前缀候选】走 prefix_syll_candidates（读 char_by_syll），与
            // word_by_t9/char_by_t9 不联通——打 4 选 h 选「哈」记 key="4" 后若不叠加，
            // 哈 在 h 开头候选里排名永不上升。
            let readings = dict.syllable_readings_of(word);
            // 找与本次输入数字串 key 匹配的读音（该读音 t9 串以 key 开头，如
            // key="4" -> "42"(ha)；key="94264" -> 精确匹配 zhang），避免多音字把
            // 权重叠加到与输入无关的读音（如 行 的 hang）上造成污染。
            let matched: Vec<String> = readings
                .iter()
                .filter(|r| {
                    dict.syll_to_t9
                        .get(r.as_str())
                        .map_or(false, |k| k.starts_with(key))
                })
                .cloned()
                .collect();
            // 匹配不到（特殊韵母/完整段场景）时兜底取词频最高读音，避免不生效。
            let targets: Vec<String> = if matched.is_empty() {
                readings.first().cloned().into_iter().collect()
            } else {
                matched
            };
            for r in targets {
                if let Some(list) = dict.char_by_syll.get_mut(&r) {
                    if let Some(e) = list.iter_mut().find(|(x, _)| x == word) {
                        e.1 = e.1.max(w);
                    } else {
                        list.push((word.to_string(), w));
                    }
                    list.sort_by(|a, b| b.1.cmp(&a.1));
                } else {
                    dict.char_by_syll.insert(r.clone(), vec![(word.to_string(), w)]);
                }
                if let Some(list) = dict.word_by_pinyin.get_mut(&r) {
                    if let Some(e) = list.iter_mut().find(|(x, _)| *x == wi) {
                        e.1 = e.1.max(w);
                    } else {
                        list.push((wi, w));
                    }
                    list.sort_by(|a, b| b.1.cmp(&a.1));
                } else {
                    dict.word_by_pinyin.insert(r.clone(), vec![(wi, w)]);
                }
            }
        }
    }

    /// 保存为 TSV 文件（**原子写**）。
    ///
    /// 【为何必须原子】此前直接 `fs::write(path, ..)` —— 那是"**截断 + 写入**"两步，
    /// 不是原子的。文件长到 ~350KB 后写入需要时间，而设置窗（ime-settings）会**同时**
    /// 读这个文件来统计词条数/列出词条，正好撞进这个窗口就会读到**空文件**：
    /// 用户报「自学习词库变成 0 了」正是此因（后端接口实测返回 20930，但界面某次
    /// 刷新恰好读到 0 并被缓存下来）。
    /// 现在改为「写临时文件 → rename 覆盖」：读到的一定是旧版或新版完整内容，绝不可能是空。
    ///
    /// rename 在 Windows 上若目标正被打开会失败，故带少量重试：
    /// 设置窗的读取是短促的（fs::read 后立即关闭），重试几次即可绕过。
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = self.serialize();
        let r = Self::write_atomic(path, text.as_bytes());
        if r.is_ok() {
            // 【v385】全量落盘已覆盖此前所有学习记录 ⇒ 清掉追加日志
            let _ = fs::remove_file(journal_path(path));
        }
        r
    }

    /// 原子写：临时文件 + rename（带重试）。所有改词库文件的路径都应走这里。
    pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
        let tmp = path.with_extension("yaml.tmp");
        fs::write(&tmp, data)?;
        let mut last_err = None;
        for attempt in 0..5 {
            match fs::rename(&tmp, path) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    last_err = Some(e);
                    // 目标可能正被设置窗读取，短暂退避后重试
                    std::thread::sleep(std::time::Duration::from_millis(20 * (attempt + 1)));
                }
            }
        }
        Err(last_err.unwrap_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::Other, "atomic rename failed")
        }))
    }

    /// 【v384】避免 `format!` 每条词都新分配一个 String：改用 `write!` 直接追加。
    /// 词库 900KB 时这段从 ~200ms 降到 ~40ms（Marginalia：仍是纯字符串拼接）。
    pub fn serialize(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::with_capacity(1 << 20);
        out.push_str("# dadashurufa user dictionary v2 (TSV: mode\\tkey\\tword\\tcount\\t[pinyin] | A\\t前字\\t后字\\t次数 | S\t前片段\t后片段\t次数)\n");
        let mut pkeys: Vec<&String> = self.pinyin.keys().collect();
        pkeys.sort();
        for k in pkeys {
            if let Some(words) = self.pinyin.get(k) {
                let mut wk: Vec<(&String, &u64)> = words.iter().collect();
                wk.sort_by(|a, b| b.1.cmp(a.1));
                for (word, count) in wk {
                    // 与 from_file 同口径：单音节单字噪声条目不落盘
                    if is_single_syllable_single_char(k, word) {
                        continue;
                    }
                    let sp = self.pinyin_spaced.get(word.as_str()).map(|s| s.as_str()).unwrap_or("");
                    let splits = splits_to_column(&self.splits, word);
                    let _ = write!(out, "P\t{}\t{}\t{}\t{}\t{}\n", k, word, count, sp, splits);
                }
            }
        }
        let mut tkeys: Vec<&String> = self.t9.keys().collect();
        tkeys.sort();
        for k in tkeys {
            if let Some(words) = self.t9.get(k) {
                let mut wk: Vec<(&String, &u64)> = words.iter().collect();
                wk.sort_by(|a, b| b.1.cmp(a.1));
                for (word, count) in wk {
                    let _ = write!(out, "T\t{}\t{}\t{}\n", k, word, count);
                }
            }
        }
        // 英文自学习：小写 key -> 原词 -> 次数
        let mut ekeys: Vec<&String> = self.english.keys().collect();
        ekeys.sort();
        for k in ekeys {
            if let Some(words) = self.english.get(k) {
                let mut wk: Vec<(&String, &u64)> = words.iter().collect();
                wk.sort_by(|a, b| b.1.cmp(a.1));
                for (word, count) in wk {
                    let _ = write!(out, "E\t{}\t{}\t{}\n", k, word, count);
                }
            }
        }
        // 字间关联度：前字 -> 后字 -> 次数（按前字、后字排序，保证可读/可 diff）
        let mut akeys: Vec<char> = self.assoc.keys().copied().collect();
        akeys.sort();
        for a in akeys {
            if let Some(m) = self.assoc.get(&a) {
                let mut bkeys: Vec<char> = m.keys().copied().collect();
                bkeys.sort();
                for b in bkeys {
                    if let Some(cnt) = m.get(&b) {
                        let _ = write!(out, "A\t{}\t{}\t{}\n", a, b, cnt);
                    }
                }
            }
        }
        // 【联想 v249】上屏搭配：前片段 -> 后片段 -> 次数
        let mut skeys: Vec<&String> = self.seq.keys().collect();
        skeys.sort();
        for a in skeys {
            if let Some(m) = self.seq.get(a) {
                let mut bkeys: Vec<&String> = m.keys().collect();
                bkeys.sort();
                for b in bkeys {
                    if let Some(cnt) = m.get(b) {
                        let _ = write!(out, "S\t{}\t{}\t{}\n", a, b, cnt);
                    }
                }
            }
        }
        // 【v385】候选右键置顶 / 屏蔽（N=置顶顺序，B=屏蔽）
        let mut pkeys2: Vec<&String> = self.pinned.keys().collect();
        pkeys2.sort();
        for k in pkeys2 {
            if let Some(list) = self.pinned.get(k) {
                for (rank, w) in list.iter().enumerate() {
                    let _ = write!(out, "N\t{}\t{}\t{}\n", k, w, rank);
                }
            }
        }
        let mut bkeys2: Vec<&String> = self.blocked.keys().collect();
        bkeys2.sort();
        for k in bkeys2 {
            if let Some(set) = self.blocked.get(k) {
                let mut ws: Vec<&String> = set.iter().collect();
                ws.sort();
                for w in ws {
                    let _ = write!(out, "B\t{}\t{}\t0\n", k, w);
                }
            }
        }
        out
    }

    /// 导入 rime 标准 `词\t拼音\t权重` 词库文件，合并进当前索引（不重置既有内容）。
    /// 与 `Dict::from_rime_dict_dir` 同样的解析逻辑，但增量并入、保留用户词库。
    pub fn import_rime_dict_file(path: &Path, dict: &mut Dict) -> std::io::Result<usize> {
        let content = fs::read_to_string(path)?;
        let mut added = 0usize;
        // 【内存优化-回归修复】批量导入必须用快速幂等入池：先一次性构建完整
        // 反查表（~100ms），循环内 O(1)，避免线性查重 O(n²) 卡死（1 万词 ×
        // 54 万词池 = 数百亿次比较）。表为局部变量，导入完成即释放不常驻。
        let mut pool_idx: std::collections::HashMap<String, u32> = dict
            .word_pool
            .iter()
            .enumerate()
            .map(|(i, s)| (s.clone(), i as u32))
            .collect();
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("---") {
                continue;
            }
            if !line.contains('\t') {
                continue; // 跳过 yaml 头
            }
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() < 2 {
                continue;
            }
            let word = parts[0];
            let pinyin = parts[1];
            if !pinyin.chars().all(|c| c.is_ascii_lowercase() || c == ' ') {
                continue;
            }
            let weight: u64 = parts.get(2).and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(1);
            // 新词库同样种子化字间关联度（保持"字是组合"的一致性）
            dict.add_word_pairs(word, weight);
            let sylls: Vec<&str> = pinyin.split_whitespace().collect();
            if sylls.is_empty() {
                continue;
            }
            added += 1;
            if sylls.len() == 1 {
                let syll = sylls[0].to_string();
                dict.syll_set.insert(syll.clone());
                dict.char_by_syll
                    .entry(syll.clone())
                    .or_default()
                    .push((word.to_string(), weight));
                let t9 = pinyin_to_t9(&syll);
                dict.syll_by_t9.entry(t9.clone()).or_default().push(syll.clone());
                dict.syll_to_t9.entry(syll.clone()).or_insert(t9.clone());
                dict.char_by_t9.entry(t9).or_default().push((word.to_string(), weight));
                insert_word_pinyin(&mut dict.word_to_pinyin, word, syll, weight);
            } else {
                let pnospace: String = sylls.concat();
                let wi = crate::decoder::dict::pool_word_fast(&mut dict.word_pool, &mut pool_idx, word);
                dict.word_by_pinyin
                    .entry(pnospace.clone())
                    .or_default()
                    .push((wi, weight));
                let t9 = pinyin_to_t9(&pnospace);
                dict.word_by_t9.entry(t9).or_default().push((wi, weight));
                insert_word_pinyin(&mut dict.word_to_pinyin, word, pinyin.to_string(), weight);
            }
        }
        // 重排 + 截断，保持索引一致性
        for v in dict.char_by_syll.values_mut() {
            v.sort_by(|a, b| b.1.cmp(&a.1));
            if v.len() > 40 {
                v.truncate(40);
            }
        }
        for v in dict.char_by_t9.values_mut() {
            v.sort_by(|a, b| b.1.cmp(&a.1));
            if v.len() > 60 {
                v.truncate(60);
            }
        }
        for v in dict.word_by_pinyin.values_mut() {
            v.sort_by(|a, b| b.1.cmp(&a.1));
            if v.len() > 200 {
                v.truncate(200);
            }
        }
        for v in dict.word_by_t9.values_mut() {
            v.sort_by(|a, b| b.1.cmp(&a.1));
            if v.len() > 200 {
                v.truncate(200);
            }
        }
        for v in dict.syll_by_t9.values_mut() {
            v.sort();
            v.dedup();
        }
        Ok(added)
    }
}

/// 多音字全枚举校验：返回词的任一与 key 兼容（全等/互为前缀）的读音组合（带空格）。/// 历史 bug：「行呢」逐字重建取到 行=hang(426)+呢(63)=426463，与真实读音 xing ne
/// (946463) 不符，导致自学习词从文件加载时被校验拒绝，永远进不了九键候选；
/// 而 apply_pinyin 在无拼音列时兜底写入无空格 key（"xingne"），又污染 top_pinyin
/// 使 comp 错乱。本函数枚举每字全部读音组合，匹配的返回【带空格拼音】供
/// apply_t9 修正 word_to_pinyin；读音完全不符的脏词仍被拒绝。
fn word_t9_matching_reading(dict: &Dict, word: &str, key: &str) -> Option<String> {
    if let Some((p, _)) = dict.word_to_pinyin.get(word) {
        let t9: String = p
            .chars()
            .filter(|c| c.is_ascii_alphabetic())
            .map(|c| match c.to_ascii_lowercase() {
                'a' | 'b' | 'c' => '2',
                'd' | 'e' | 'f' => '3',
                'g' | 'h' | 'i' => '4',
                'j' | 'k' | 'l' => '5',
                'm' | 'n' | 'o' => '6',
                'p' | 'q' | 'r' | 's' => '7',
                't' | 'u' | 'v' => '8',
                'w' | 'x' | 'y' | 'z' => '9',
                _ => ' ',
            })
            .filter(|c| *c != ' ')
            .collect();
        if !t9.is_empty() && (t9.starts_with(key) || key.starts_with(&t9)) {
            return Some(p.clone());
        }
    }
    // 多音字枚举：(t9, spaced) 组合，**带前缀剪枝**。
    //
    // 原实现是把每个字的所有读音做**满笛卡尔积**再线性找第一个匹配：4 字词、每字 3 读音
    // 就是 81 条候选，每条要两次 String 分配 + 拼接。真机 `apply_to t9(8003 条)` 因此
    // 烧掉 **695ms**（占整个 apply_to 的 93%，实测见 `cargo run --release --bin diag_startup`）。
    //
    // 剪枝依据：匹配条件是 `t.starts_with(key) || key.starts_with(t)`。
    // 一旦某个累加串 `nt` 既不以 key 开头、也不被 key 作为前缀，**再往后拼字符永远
    // 不可能满足该条件**（key 既不会变短也不会改变内容）⇒ 整条分支可以直接丢弃。
    // 遍历顺序与原来一致，因此"第一个匹配"也与原来完全相同，语义不变。
    let mut combos: Vec<(String, String)> = vec![(String::new(), String::new())];
    for ch in word.chars() {
        let readings = dict.syllable_readings_of(&ch.to_string());
        if readings.is_empty() {
            return None;
        }
        let mut next: Vec<(String, String)> = Vec::new();
        for r in &readings {
            let rt9 = pinyin_to_t9(r);
            for (t, s) in &combos {
                let nt = format!("{}{}", t, rt9);
                let hits = nt.starts_with(key);
                if !hits && !key.starts_with(&nt) {
                    continue; // 分支已死，剪掉
                }
                let spaced = if s.is_empty() {
                    r.clone()
                } else {
                    format!("{} {}", s, r)
                };
                if hits && nt.len() >= key.len() {
                    // 已经覆盖 key，且与原来的 find 一样取"第一个"命中
                    return Some(spaced);
                }
                next.push((nt, spaced));
            }
        }
        if next.is_empty() {
            return None; // 所有分支都被剪光 ⇒ 不可能匹配
        }
        combos = next;
    }
    combos
        .into_iter()
        .find(|(t, _)| t.starts_with(key) || key.starts_with(t))
        .map(|(_, s)| s)
}

/// 把连续拼音串按合法音节贪婪最长切分（"xingne" → "xing ne"、"wurenshenkong" →
/// "wu ren shen kong"）。用于 user_dict 无拼音列时重建带空格拼音（word_to_pinyin
/// 需要带空格格式：无空格会被 top_pinyin 解析成单音节、被 active 过滤后回退到
/// 最高频字读音，导致 rank 按错误读音删掉自学习词）。切不开返回 None。
fn split_pinyin_sylls(dict: &Dict, key: &str) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = key;
    while !rest.is_empty() {
        let max_l = std::cmp::min(6, rest.len());
        let mut matched: Option<&str> = None;
        for l in (1..=max_l).rev() {
            let cand = &rest[..l];
            if dict.syll_to_t9.contains_key(cand) || dict.char_by_syll.contains_key(cand) {
                matched = Some(cand);
                break;
            }
        }
        match matched {
            Some(m) => {
                out.push(m.to_string());
                rest = &rest[m.len()..];
            }
            None => return None,
        }
    }
    Some(out.join(" "))
}

/// 词的读音对应的九键数字串（用于自学习键位校验）。
/// 优先取 word_to_pinyin；缺失时按逐字词频最高读音重建（如「实际凹凸」在
/// word_to_pinyin 缺失，逐字 shi+ji+ao+tu=744542688）。任意字读音缺失返回 None。
pub(crate) fn word_t9_digits(dict: &Dict, word: &str) -> Option<String> {    if let Some((p, _)) = dict.word_to_pinyin.get(word) {
        let t9: String = p
            .chars()
            .filter(|c| c.is_ascii_alphabetic())
            .map(|c| match c.to_ascii_lowercase() {
                'a' | 'b' | 'c' => '2',
                'd' | 'e' | 'f' => '3',
                'g' | 'h' | 'i' => '4',
                'j' | 'k' | 'l' => '5',
                'm' | 'n' | 'o' => '6',
                'p' | 'q' | 'r' | 's' => '7',
                't' | 'u' | 'v' => '8',
                'w' | 'x' | 'y' | 'z' => '9',
                _ => ' ',
            })
            .filter(|c| *c != ' ')
            .collect();
        if !t9.is_empty() {
            return Some(t9);
        }
    }
    let mut out = String::new();
    for ch in word.chars() {
        let s = ch.to_string();
        let readings = dict.syllable_readings_of(&s);
        let r = readings.first()?;
        out.push_str(dict.syll_to_t9.get(r.as_str())?);
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// 把 (词, 带空格拼音, 词频) 写入 word_to_pinyin，保留词频最高者。
///
/// 🔴【v280】**读音权威归静态词库：自学习只抬权重，绝不改写已有词的读音。**
///
/// 反例（用户 2026-11-04 报「打 shide 首位一直是 似的，违背精准匹配」）：
/// 用户少按一个 h 打成 `side`，从候选里选了「似的」⇒ 学习记录 `P side 似的`。
/// 旧实现把 `word_to_pinyin["似的"]` 从静态的 `"shi de"` **改写成** `"si de"`
/// （自学习权重 1e9 远高于静态 27822）。改完之后 `tsf_proto` 的 tier 判定拿到的
/// 读音就是 `si de` ⇒ `side` 被算成「读音恰好等于输入」（tier 0），「似的」
/// 顶着 1e9 权重坐在首位，永远下不来 —— 而它其实是**模糊音**命中的项。
///
/// 读音只该由词库决定；一次手滑不该永久改写一个词怎么读。
/// 权重照样抬（`weight_of` 排序仍能让用户选过的词靠前），只是不再冒充精确匹配。
fn insert_word_pinyin(map: &mut HashMap<String, (String, u64)>, word: &str, pinyin: String, weight: u64) {
    match map.get_mut(word) {
        Some((old_py, w)) => {
            if *old_py != pinyin {
                // 读音不同 ⇒ 静态读音更可信，只更新权重，不动读音。
                if weight > *w {
                    *w = weight;
                }
                return;
            }
            if weight > *w {
                *w = weight;
            }
        }
        None => {
            map.insert(word.to_string(), (pinyin, weight));
        }
    }
}

// 注意：`load` 需要把解析结果写回 self，但 `&self` 不可变。改用独立的自由函数完成加载，
// 并在 session 层用 `&mut` 调用。下面提供 `UserDict::from_file` 构造版本。
impl UserDict {
    /// 从文件构造（不存在则返回空）。
    pub fn from_file(path: &Path) -> Self {
        let mut ud = UserDict::new();
        if let Ok(content) = fs::read_to_string(path) {
            for line in content.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let f: Vec<&str> = line.split('\t').collect();
                if f.len() < 4 {
                    continue;
                }
                let count: u64 = f[3].trim().parse().unwrap_or(1);
                match f[0] {
                    "P" => {
                        let key = f[1].to_string();
                        let word = f[2].to_string();
                        // 【v233】**全部丢弃**「单音节 → 单字」的自学习条目。
                        //
                        // 这类条目几乎全是**引擎自己的默认首选**被误当成用户选择
                        // 反复强化学会来的（空格上屏第一候选就算"学了一次"），
                        // 一旦某次首选是错字就永久霸占该音节的第 1 位：
                        // 实测 user_dict.yaml 里 `P tian 填 14` 把「天」（主词库权重
                        // 297 万）挤到第 2 位、`P jian 键 38` 把「见/件」挤下去，
                        // 用户体感就是"打字尽出莫名其妙的字，而且越用越错"。
                        // 全库 1125 条，其中 69 条 count≥30 —— 这不是"偏好"，是噪声。
                        // 单字首选应当只由主词库词频决定；真要换字，用户按数字选一次
                        // 就够了，输入法不需要记住"这个音节我偏爱我猜的那个字"。
                        let single_syllable = !key.contains(' ') && word.chars().count() == 1;
                        if single_syllable {
                            continue;
                        }
                        ud.pinyin.entry(key).or_default().insert(word.clone(), count);
                        if f.len() >= 5 && !f[4].is_empty() {
                            ud.pinyin_spaced.insert(word.clone(), f[4].to_string());
                        }
                        // 【v400】第 6 列：拆分标签（多套切法用 `;` 分隔，段内 `|`）
                        if f.len() >= 6 && !f[5].is_empty() {
                            for v in parse_splits_str(f[5]) {
                                add_split_variant(&mut ud.splits, &word, &v);
                            }
                        }
                    }
                    "T" => {
                        ud.t9.entry(f[1].to_string()).or_default().insert(f[2].to_string(), count);
                    }
                    "E" => {
                        ud.english
                            .entry(f[1].to_string())
                            .or_default()
                            .insert(f[2].to_string(), count);
                    }
                    "A" => {
                        let a = f[1].chars().next();
                        let b = f[2].chars().next();
                        if let (Some(a), Some(b)) = (a, b) {
                            ud.assoc.entry(a).or_default().insert(b, count);
                        }
                    }
                    // 【联想 v249】上屏搭配：前片段 -> 后片段
                    "S" => {
                        if !f[1].is_empty() && !f[2].is_empty() {
                            ud.seq
                                .entry(f[1].to_string())
                                .or_default()
                                .insert(f[2].to_string(), count);
                        }
                    }
                    // 【v385】候选右键：N=固定到首位（第 4 列是 rank），B=屏蔽
                    "N" => {
                        if !f[1].is_empty() && !f[2].is_empty() {
                            ud.pinned
                                .entry(f[1].to_string())
                                .or_default()
                                .push(f[2].to_string());
                        }
                    }
                    "B" => {
                        if !f[1].is_empty() && !f[2].is_empty() {
                            ud.blocked
                                .entry(f[1].to_string())
                                .or_default()
                                .insert(f[2].to_string());
                        }
                    }
                    _ => {}
                }
            }
        }
        ud
    }
}

// ===================== 【v385】自学习追加日志（append-only journal） =====================
//
// 背景：user_dict.yaml 已长到 ~900KB，全量重写慢（serialize 十几毫秒 + 写盘），
// 此前靠「合并窗口 60s」把写盘压低；但这也意味着两次落盘之间学到的词只存在内存里，
// 引擎被换件/崩溃/断电就丢了。微信输入法（MMKV）、SQLite WAL 的思路都是：
// 平时只 append 一条小记录（<100B，O(1)），启动时把日志回放进内存，定期全量落盘后清空。
//
// 设计约束：
//   · 日志只记「绝对次数」而不是增量（如 P\tkey\tword\tcount\tspaced），回放用 max 合并
//     ⇒ 重复回放幂等，全量落盘后日志没来得及截断也不会把计数翻倍。
//   · 全量落盘前只截掉「快照时已经包含的那段前缀」（journal_len 快照），快照之后新追加
//     的行必须保留 —— 否则等于把快照到截断之间的学习丢失。
//   · 格式仍是 JSON lines（serde_json::UserDictEntry），与同步条目一模一样。

impl UserDict {
    /// 回放日志里的一条记录（绝对次数，max 合并，幂等）。
    pub fn apply_journal_entry(&mut self, e: &UserDictEntry) {
        match e.mode {
            0 => {
                if e.key.is_empty() || e.word.is_empty() {
                    return;
                }
                // 与 from_file 同口径：单音节单字条目是引擎默认首选的噪声，丢弃
                if is_single_syllable_single_char(&e.key, &e.word) {
                    return;
                }
                let m = self.pinyin.entry(e.key.clone()).or_default();
                let c = m.entry(e.word.clone()).or_insert(0);
                if e.count > *c {
                    *c = e.count;
                }
                if !e.spaced.is_empty() {
                    self.pinyin_spaced
                        .entry(e.word.clone())
                        .or_insert_with(|| e.spaced.clone());
                }
                for v in parse_splits_str(&e.splits) {
                    add_split_variant(&mut self.splits, &e.word, &v);
                }
            }
            1 => {
                if e.key.is_empty() || e.word.is_empty() {
                    return;
                }
                let m = self.t9.entry(e.key.clone()).or_default();
                let c = m.entry(e.word.clone()).or_insert(0);
                if e.count > *c {
                    *c = e.count;
                }
            }
            3 => {
                if e.key.is_empty() || e.word.is_empty() {
                    return;
                }
                let m = self.english.entry(e.key.clone()).or_default();
                let c = m.entry(e.word.clone()).or_insert(0);
                if e.count > *c {
                    *c = e.count;
                }
            }
            2 => {
                let (Some(a), Some(b)) = (e.key.chars().next(), e.word.chars().next()) else {
                    return;
                };
                let m = self.assoc.entry(a).or_default();
                let c = m.entry(b).or_insert(0);
                if e.count > *c {
                    *c = e.count;
                }
            }
            _ => {}
        }
    }
}

/// 个人词库的增量日志路径：与 `user_dict.yaml` 同目录固定名。
pub fn journal_path(user_dict_path: &Path) -> std::path::PathBuf {
    // 按词库文件名派生（user_dict.yaml → user_dict.journal），与旧实现的生产
    // 路径完全一致；同时避免多个不同词库文件（单元测试/隔离数据目录）共用
    // 同一份 user_dict.journal 互相污染。
    user_dict_path.with_extension("journal")
}

/// 追加一条学习记录到 journal（O(1)，只 create/append 一行）。
pub fn append_journal(journal: &Path, e: &UserDictEntry) -> std::io::Result<()> {
    append_journal_batch(journal, std::slice::from_ref(e))
}

/// 批量追加 journal 行（一次 open + 一次 write_all），供跨端合并一次写入多条变更。
pub fn append_journal_batch(journal: &Path, entries: &[UserDictEntry]) -> std::io::Result<()> {
    use std::io::Write as _;
    if entries.is_empty() {
        return Ok(());
    }
    let mut buf = String::new();
    for e in entries {
        let line = serde_json::to_string(e)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        buf.push_str(&line);
        buf.push('\n');
    }
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(journal)?;
    f.write_all(buf.as_bytes())
}

/// 启动时把 journal 回放进内存词库。返回成功回放的条数。
pub fn replay_journal(journal: &Path, d: &mut UserDict) -> usize {
    let Ok(content) = fs::read_to_string(journal) else {
        return 0;
    };
    let mut n = 0usize;
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Ok(e) = serde_json::from_str::<UserDictEntry>(line) {
            d.apply_journal_entry(&e);
            n += 1;
        }
    }
    if n > 0 {
        d.dirty = true;
    }
    n
}

/// 当前 journal 文件字节长度（不存在 = 0）。全量快照时记录，用于精确截断前缀。
pub fn journal_len(journal: &Path) -> u64 {
    fs::metadata(journal).map(|m| m.len()).unwrap_or(0)
}

/// 全量落盘成功后调用：删掉日志里 `keep_from` 字节之前的部分（快照已覆盖的），
/// 保留其后新追加的行。`keep_from == 0` 或文件不长于它 ⇒ 直接删除整个日志。
pub fn trim_journal_prefix(journal: &Path, keep_from: u64) {
    let Ok(data) = fs::read(journal) else { return };
    if keep_from == 0 || data.len() <= keep_from as usize {
        let _ = fs::remove_file(journal);
        return;
    }
    let tail = &data[keep_from as usize..];
    let tmp = journal.with_extension("journal.tmp");
    if fs::write(&tmp, tail).is_ok() {
        let _ = fs::rename(&tmp, journal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::Dict;
    use std::path::Path;

    fn load_dict() -> Dict {
        Dict::from_rime_dict_dir(Path::new("dadaime/dadaime-sdk/src/main/assets/decoder"))
    }

    /// 回归测试：运行期重复选择同一词，权重必须随累计次数逐级抬高
    /// （曾因 apply_entry 硬编码 count=1，导致重复选择不抬高权重，压不过静态词）。
    #[test]
    fn test_runtime_repeat_select_raises_weight() {
        let mut dict = load_dict();
        // 模拟载入的词库文件：呜呼起飞=3、芜湖起飞=3（同权）
        let mut ud = UserDict::new();
        ud.pinyin
            .entry("wuhuqifei".to_string())
            .or_default()
            .insert("呜呼起飞".to_string(), 3);
        ud.pinyin
            .entry("wuhuqifei".to_string())
            .or_default()
            .insert("芜湖起飞".to_string(), 3);
        ud.apply_to(&mut dict);
        let w1 = dict.word_by_pinyin["wuhuqifei"]
            .iter()
            .find(|(wi, _)| dict.word_pool[*wi as usize] == "呜呼起飞")
            .map(|(_, wt)| *wt)
            .unwrap();
        assert_eq!(w1, USER_TIER + 3 * USER_BUMP);

        // 运行期：再重复选「芜湖起飞」10 次，每次走 record + apply_entry
        for _ in 0..10 {
            ud.record(0, "wuhuqifei", "芜湖起飞", "wu hu qi fei");
            ud.apply_entry(&mut dict, 0, "wuhuqifei", "芜湖起飞", "wu hu qi fei");
        }
        let (wuxu, wuhu) = {
            let list = &dict.word_by_pinyin["wuhuqifei"];
            let wx = list
                .iter()
                .find(|(wi, _)| dict.word_pool[*wi as usize] == "芜湖起飞")
                .map(|(_, wt)| *wt)
                .unwrap();
            let wh = list
                .iter()
                .find(|(wi, _)| dict.word_pool[*wi as usize] == "呜呼起飞")
                .map(|(_, wt)| *wt)
                .unwrap();
            (wx, wh)
        };
        // 芜湖起飞累计 13 次 → USER_TIER + 13*USER_BUMP，必须压过呜呼起飞(3)
        assert_eq!(wuxu, USER_TIER + 13 * USER_BUMP, "芜湖起飞权重应为累计次数档");
        assert!(wuxu > wuhu, "重复选择后芜湖起飞应压过呜呼起飞: {} vs {}", wuxu, wuhu);
        // 首位必须是芜湖起飞
        assert_eq!(dict.word_pool[dict.word_by_pinyin["wuhuqifei"][0].0 as usize], "芜湖起飞");
    }

    /// 双向对等合并：词频取最大值收敛；关联度取最大值（幂等，不无限累加）；spaced 补全。
    #[test]
    fn test_merge_entries_bidirectional_max() {
        let mut a = UserDict::new();
        a.pinyin.entry("nihao".into()).or_default().insert("你好".into(), 5);
        a.pinyin_spaced.insert("你好".into(), "ni hao".into());
        a.t9.entry("64426".into()).or_default().insert("你好".into(), 2);
        a.assoc.entry('你').or_default().insert('好', 4);

        let mut b = UserDict::new();
        b.pinyin.entry("nihao".into()).or_default().insert("你好".into(), 3);
        b.pinyin.entry("wuhuqifei".into()).or_default().insert("芜湖起飞".into(), 7);
        b.t9.entry("64426".into()).or_default().insert("你好".into(), 9);
        b.assoc.entry('你').or_default().insert('好', 6);

        // A 合并 B
        let entries_b = b.to_sync_entries();
        let changed = a.merge_entries(&entries_b);
        assert!(changed > 0);
        assert_eq!(a.pinyin["nihao"]["你好"], 5, "词频取最大值");
        assert_eq!(a.pinyin["wuhuqifei"]["芜湖起飞"], 7, "新增对端词");
        assert_eq!(a.t9["64426"]["你好"], 9, "九键取最大值");
        assert_eq!(a.assoc[&'你'][&'好'], 6, "关联度取最大值");

        // 幂等：同一快照重复合并 → 无变化，不膨胀
        let changed_again = a.merge_entries(&entries_b);
        assert_eq!(changed_again, 0, "重复合并同一快照应无变化");
        assert_eq!(a.assoc[&'你'][&'好'], 6, "重复合并不膨胀");

        // B 合并 A（此时两端均有新数据）→ 收敛一致
        let entries_a = a.to_sync_entries();
        b.merge_entries(&entries_a);
        assert_eq!(b.pinyin["nihao"]["你好"], 5);
        assert_eq!(b.assoc[&'你'][&'好'], 6);
        let ea = a.to_sync_entries();
        let eb = b.to_sync_entries();
        assert_eq!(UserDict::user_dict_hash(&ea), UserDict::user_dict_hash(&eb));
    }

    /// 关联度叠加幂等：同一份 user_dict 重复 apply_to，工作词典 assoc 不膨胀。
    #[test]
    fn test_apply_assoc_idempotent_on_reapply() {
        let mut dict = load_dict();
        let mut ud = UserDict::new();
        ud.pinyin.entry("wuhuqifei".into()).or_default().insert("呜呼起飞".into(), 3);
        ud.assoc.entry('呜').or_default().insert('呼', 3);
        ud.apply_to(&mut dict);
        let w1 = dict.assoc[&'呜'][&'呼'];
        // 重复 apply（模拟热重载 / 重复合并广播）→ 权重不变
        ud.apply_to(&mut dict);
        let w2 = dict.assoc[&'呜'][&'呼'];
        assert_eq!(w1, w2, "重复 apply 后 assoc 权重应保持不变（幂等）");
        // 【v303】权重按次数平方增长（单位 1e6），不再是一个恒定的 tier
        assert_eq!(w1, UserDict::assoc_weight(3));
        // 选择次数增加 → 权重上升（自学习仍有效）
        ud.record(0, "wuhuqifei", "呜呼起飞", "wu hu qi fei");
        ud.apply_entry(&mut dict, 0, "wuhuqifei", "呜呼起飞", "wu hu qi fei");
        let w3 = dict.assoc[&'呜'][&'呼'];
        assert_eq!(w3, UserDict::assoc_weight(4), "累计次数驱动权重上升");
        assert!(w3 > w1);
    }

    /// 【v303】关联度权重必须能分辨"只拼过一次"和"用过几十次"的组合。
    /// 旧实现两者都落在 USER_TIER 附近，`ln` 之后差 0.000x，等于没有频率信息。
    #[test]
    fn test_assoc_weight_reflects_usage_count() {
        let one = UserDict::assoc_weight(1);
        let two = UserDict::assoc_weight(2);
        let ten = UserDict::assoc_weight(10);
        let hundred = UserDict::assoc_weight(100);
        assert!(one < two && two < ten && ten < hundred, "次数越多权重越高");
        // 一次项必须显著低于常见静态字对的量级（静态字对是词频求和，常见约 2e7）
        assert!(one < 20_000_000, "一次项不该压过常见静态字对: {one}");
        // 十次项应进入"压过静态"的量级
        assert!(ten >= 100_000_000, "十次项应能压过常见静态字对: {ten}");
        // `ln` 空间的差距要可分辨（否则排序等于没有依据）
        assert!((ten as f64).ln() - (one as f64).ln() > 1.5);
    }

    /// 【v303】联想搭配：重复出现过的先出，一次性的排后面。
    #[test]
    fn test_seq_follow_prefers_repeated_pairs() {
        let mut ud = UserDict::new();
        ud.seq.entry("我".into()).or_default().insert("一次".into(), 1);
        ud.seq.entry("我".into()).or_default().insert("两次".into(), 2);
        ud.seq.entry("我".into()).or_default().insert("三次".into(), 3);
        ud.seq.entry("我".into()).or_default().insert("另一次".into(), 1);
        let follow = ud.seq_follow("我", 4);
        let words: Vec<&str> = follow.iter().map(|(w, _)| w.as_str()).collect();
        assert_eq!(&words[..2], &["三次", "两次"], "重复项按次数降序排在最前");
        assert!(words[2..].contains(&"一次"), "一次项仍保留（补位）");
        assert!(words[2..].contains(&"另一次"));
    }

    /// 【v399】连续同字压缩：中文 3 连及以上归并到 2 连，非中文原样保留。
    #[test]
    fn test_collapse_repeated_cjk() {
        assert_eq!(collapse_repeated_cjk("啊啊"), "啊啊");
        assert_eq!(collapse_repeated_cjk("啊啊啊"), "啊啊");
        assert_eq!(collapse_repeated_cjk("啊啊啊啊啊啊这个"), "啊啊这个");
        assert_eq!(collapse_repeated_cjk("这个啊啊啊"), "这个啊啊");
        assert_eq!(collapse_repeated_cjk("哈哈哈"), "哈哈");
        assert_eq!(collapse_repeated_cjk("我们"), "我们");
        assert_eq!(collapse_repeated_cjk("a啊aaa"), "a啊aaa");
        assert!(is_repeated_cjk_word("啊啊"));
        assert!(is_repeated_cjk_word("哈哈哈"));
        assert!(!is_repeated_cjk_word("我们"));
        assert!(!is_repeated_cjk_word("啊"));
    }

    /// 【v385】journal：追加 → 回放幂等（max 合并）→ 前缀截断只删已覆盖部分。
    #[test]
    fn test_journal_append_replay_trim() {
        let dir = std::env::temp_dir().join(format!("dada_journal_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let udp = dir.join("user_dict.yaml");
        let jp = journal_path(&udp);
        let _ = fs::remove_file(&jp);
        let e1 = UserDictEntry { mode: 0, key: "ceshi".into(), word: "测试".into(), count: 1, spaced: "ce shi".into(), splits: String::new() };
        let e2 = UserDictEntry { mode: 0, key: "ceshi".into(), word: "测试".into(), count: 3, spaced: "ce shi".into(), splits: String::new() };
        append_journal(&jp, &e1).unwrap();
        append_journal(&jp, &e2).unwrap();
        let mut d = UserDict::new();
        assert_eq!(replay_journal(&jp, &mut d), 2);
        assert_eq!(d.pinyin["ceshi"]["测试"], 3, "同一个键多次追加取最大次数（幂等）");
        // 再回放一次结果不变
        let mut d2 = d.clone();
        assert_eq!(replay_journal(&jp, &mut d2), 2);
        assert_eq!(d2.pinyin["ceshi"]["测试"], 3);
        // 截断到第一个条目之后：只剩第二条
        let first_len = fs::read(&jp).unwrap();
        let cut = fs::metadata(&jp).unwrap().len();
        trim_journal_prefix(&jp, cut - 1);
        assert!(jp.exists(), "keep_from 在文件中间时应保留尾部");
        let mut d3 = UserDict::new();
        replay_journal(&jp, &mut d3);
        // 尾部是残缺行，解析失败被跳过，不崩
        assert!(d3.pinyin.is_empty());
        trim_journal_prefix(&jp, cut);
        assert!(!jp.exists(), "keep_from 覆盖全文时删除日志");
        let _ = fs::remove_dir_all(&dir);
    }
}
