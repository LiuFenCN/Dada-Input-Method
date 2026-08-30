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
}

#[derive(Default, Clone)]
pub struct UserDict {
    /// 全拼：key(去空格拼音) -> word -> 选中次数
    pub pinyin: HashMap<String, HashMap<String, u64>>,
    /// 九键：key(数字串) -> word -> 选中次数
    pub t9: HashMap<String, HashMap<String, u64>>,
    /// word -> 带空格拼音（补全 word_to_pinyin，便于组词拼音反推/左栏分段）
    pub pinyin_spaced: HashMap<String, String>,
    /// 字间关联度自学习：前字 -> 后字 -> 出现次数。
    /// 多字词/组词提交时累计相邻字对——词是字的组合，记关联比堆整词更省，
    /// 且任何新组合都能按关联度即时拼出（与 `Dict::assoc` 叠加生效）。
    pub assoc: HashMap<char, HashMap<char, u64>>,
    /// 本地词库是否有变更（自学习/合并对端后置 true，广播快照后清零）。
    /// 跨端同步轮询据此避免每次轮询都全量序列化词库造成打字锁竞争。
    pub dirty: bool,
}

impl UserDict {
    pub fn new() -> Self {
        Self::default()
    }

    /// 记录一次用户选择。
    /// `mode`: 0=全拼, 1=九键；`key` 为对应模式的 lookup key；`pinyin_spaced` 仅全拼需要（用于 word_to_pinyin）。
    pub fn record(&mut self, mode: u8, key: &str, word: &str, pinyin_spaced: &str) {
        let map = if mode == 1 { &mut self.t9 } else { &mut self.pinyin };
        map.entry(key.to_string())
            .or_default()
            .entry(word.to_string())
            .and_modify(|c| *c += 1)
            .or_insert(1);
        if mode != 1 && !pinyin_spaced.is_empty() {
            self.pinyin_spaced
                .entry(word.to_string())
                .or_insert(pinyin_spaced.to_string());
        }
        // 字间关联度：多字词/组词的相邻字对累计（词是字的组合）
        self.record_assoc(word);
        self.dirty = true;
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
        self.pinyin.is_empty() && self.t9.is_empty() && self.assoc.is_empty()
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
        let mut changed = 0usize;
        for e in entries {
            match e.mode {
                0 => {
                    let m = self.pinyin.entry(e.key.clone()).or_default();
                    let cur = m.entry(e.word.clone()).or_insert(0);
                    if e.count > *cur {
                        *cur = e.count;
                        changed += 1;
                    }
                    if !e.spaced.is_empty() {
                        let entry = self.pinyin_spaced.entry(e.word.clone()).or_default();
                        if entry.is_empty() {
                            *entry = e.spaced.clone();
                            changed += 1;
                        }
                    }
                }
                1 => {
                    let m = self.t9.entry(e.key.clone()).or_default();
                    let cur = m.entry(e.word.clone()).or_insert(0);
                    if e.count > *cur {
                        *cur = e.count;
                        changed += 1;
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
                        changed += 1;
                    }
                }
                _ => {}
            }
        }
        if changed > 0 {
            self.dirty = true;
        }
        changed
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
            for b in e.key.bytes().chain(e.word.bytes()).chain(e.spaced.bytes()) {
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
        for (key, words) in &self.pinyin {
            for (word, count) in words {
                Self::apply_pinyin(dict, key, word, *count, &self.pinyin_spaced);
            }
        }
        for (key, words) in &self.t9 {
            for (word, count) in words {
                Self::apply_t9(dict, key, word, *count);
            }
        }
        Self::apply_assoc_to(dict, &self.assoc);
        // 自学习词字串索引：由 pinyin_spaced 全量重建（幂等，可反复 apply）。
        dict.user_substr.clear();
        for (_key, words) in &self.pinyin {
            for (word, count) in words {
                if let Some(spaced) = self.pinyin_spaced.get(word) {
                    Self::add_user_substr(dict, word, spaced, *count);
                }
            }
        }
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
        } else {
            self.pinyin
                .get(key)
                .and_then(|m| m.get(word))
                .copied()
                .unwrap_or(1)
        };
        if mode == 1 {
            Self::apply_t9(dict, key, word, count);
        } else {
            Self::apply_pinyin(dict, key, word, count, &self.pinyin_spaced);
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
        if word.chars().count() >= 2 && !pinyin_spaced.is_empty() {
            Self::add_user_substr(dict, word, pinyin_spaced, count);
        }
    }

    /// 把"词 + 带空格拼音"的连续子串（长度≥2）写入 `Dict::user_substr`：
    /// 学「星露谷物语」(xing lu gu wu yu) → xinglu→星露、xinglugu→星露谷、
    /// lugu→露谷、wuyu→物语 …，打短拼音也能直接命中已学长词的前/中/后段。
    /// 权重取 max（幂等，热重载/多次 apply 不膨胀）；音节与字数必须对齐。
    fn add_user_substr(dict: &mut Dict, word: &str, spaced: &str, count: u64) {
        let sylls: Vec<&str> = spaced.split_whitespace().collect();
        let chars: Vec<char> = word.chars().collect();
        if sylls.len() != chars.len() || chars.len() < 2 {
            return;
        }
        let w = USER_TIER.saturating_add(count.saturating_mul(USER_BUMP)).min(USER_CAP);
        for i in 0..chars.len() {
            for j in (i + 1)..=chars.len() {
                if j - i < 2 {
                    continue;
                }
                let key: String = sylls[i..j].concat();
                let sub: String = chars[i..j].iter().collect();
                let list = dict.user_substr.entry(key).or_default();
                match list.iter_mut().find(|(x, _)| x == &sub) {
                    Some((_, ww)) => *ww = (*ww).max(w),
                    None => list.push((sub, w)),
                }
            }
        }
    }

    /// 把用户关联度以高权重叠加进 `Dict::assoc`（压过静态种子，同 USER_TIER 语义）。
    /// 取 max 而非累加 —— 保证「整份 user_dict 重复 apply（热重载/多次广播）」幂等不膨胀，
    /// 自学习靠累计次数（count 随选择递增）驱动权重上升。
    fn apply_assoc_to(dict: &mut Dict, assoc: &HashMap<char, HashMap<char, u64>>) {
        for (a, m) in assoc {
            for (b, cnt) in m {
                let w = USER_TIER.saturating_add(cnt.saturating_mul(USER_BUMP)).min(USER_CAP);
                let e = dict.assoc.entry(*a).or_default().entry(*b).or_insert(0);
                *e = (*e).max(w);
            }
        }
    }

    fn apply_pinyin(dict: &mut Dict, key: &str, word: &str, count: u64, spaced: &HashMap<String, String>) {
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
        for ek in &eff_keys {
            if let Some(list) = dict.word_by_pinyin.get_mut(ek) {
                if let Some(e) = list.iter_mut().find(|(x, _)| x == word) {
                    e.1 = e.1.max(w);
                } else {
                    list.push((word.to_string(), w));
                }
                list.sort_by(|a, b| b.1.cmp(&a.1));
            } else {
                dict.word_by_pinyin.insert(ek.clone(), vec![(word.to_string(), w)]);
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
        if !dict.word_to_pinyin.contains_key(word) {
            let sp = spaced.get(word).cloned().unwrap_or_else(|| key.to_string());
            dict.word_to_pinyin.insert(word.to_string(), (sp, w));
        }
    }

    fn apply_t9(dict: &mut Dict, key: &str, word: &str, count: u64) {
        let w = USER_TIER.saturating_add(count.saturating_mul(USER_BUMP)).min(USER_CAP);
        if let Some(list) = dict.word_by_t9.get_mut(key) {
            if let Some(e) = list.iter_mut().find(|(x, _)| x == word) {
                e.1 = e.1.max(w);
            } else {
                list.push((word.to_string(), w));
            }
            list.sort_by(|a, b| b.1.cmp(&a.1));
            if list.len() > 1024 {
                list.truncate(1024);
            }
        } else {
            dict.word_by_t9.insert(key.to_string(), vec![(word.to_string(), w)]);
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
                    if let Some(e) = list.iter_mut().find(|(x, _)| x == word) {
                        e.1 = e.1.max(w);
                    } else {
                        list.push((word.to_string(), w));
                    }
                    list.sort_by(|a, b| b.1.cmp(&a.1));
                } else {
                    dict.word_by_pinyin.insert(r.clone(), vec![(word.to_string(), w)]);
                }
            }
        }
    }

    /// 保存为 TSV 文件。
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut out = String::new();
        out.push_str("# dadashurufa user dictionary v2 (TSV: mode\\tkey\\tword\\tcount\\t[pinyin] | A\\t前字\\t后字\\t次数)\n");
        let mut pkeys: Vec<&String> = self.pinyin.keys().collect();
        pkeys.sort();
        for k in pkeys {
            if let Some(words) = self.pinyin.get(k) {
                let mut wk: Vec<(&String, &u64)> = words.iter().collect();
                wk.sort_by(|a, b| b.1.cmp(a.1));
                for (word, count) in wk {
                    let sp = self.pinyin_spaced.get(word.as_str()).map(|s| s.as_str()).unwrap_or("");
                    out.push_str(&format!("P\t{}\t{}\t{}\t{}\n", k, word, count, sp));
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
                    out.push_str(&format!("T\t{}\t{}\t{}\n", k, word, count));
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
                        out.push_str(&format!("A\t{}\t{}\t{}\n", a, b, cnt));
                    }
                }
            }
        }
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(path, out)
    }

    /// 导入 rime 标准 `词\t拼音\t权重` 词库文件，合并进当前索引（不重置既有内容）。
    /// 与 `Dict::from_rime_dict_dir` 同样的解析逻辑，但增量并入、保留用户词库。
    pub fn import_rime_dict_file(path: &Path, dict: &mut Dict) -> std::io::Result<usize> {
        let content = fs::read_to_string(path)?;
        let mut added = 0usize;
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
                dict.word_by_pinyin
                    .entry(pnospace.clone())
                    .or_default()
                    .push((word.to_string(), weight));
                let t9 = pinyin_to_t9(&pnospace);
                dict.word_by_t9.entry(t9).or_default().push((word.to_string(), weight));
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

/// 把 (词, 带空格拼音, 词频) 写入 word_to_pinyin，保留词频最高者。
fn insert_word_pinyin(map: &mut HashMap<String, (String, u64)>, word: &str, pinyin: String, weight: u64) {
    match map.get(word) {
        Some((_, w)) if *w >= weight => {}
        _ => {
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
                        ud.pinyin.entry(key).or_default().insert(word.clone(), count);
                        if f.len() >= 5 && !f[4].is_empty() {
                            ud.pinyin_spaced.insert(word, f[4].to_string());
                        }
                    }
                    "T" => {
                        ud.t9.entry(f[1].to_string()).or_default().insert(f[2].to_string(), count);
                    }
                    "A" => {
                        let a = f[1].chars().next();
                        let b = f[2].chars().next();
                        if let (Some(a), Some(b)) = (a, b) {
                            ud.assoc.entry(a).or_default().insert(b, count);
                        }
                    }
                    _ => {}
                }
            }
        }
        ud
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::Dict;
    use std::path::Path;

    fn load_dict() -> Dict {
        Dict::from_rime_dict_dir(Path::new("yuyanime/yuyansdk/src/main/assets/decoder"))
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
            .find(|(w, _)| w == "呜呼起飞")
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
                .find(|(w, _)| w == "芜湖起飞")
                .map(|(_, wt)| *wt)
                .unwrap();
            let wh = list
                .iter()
                .find(|(w, _)| w == "呜呼起飞")
                .map(|(_, wt)| *wt)
                .unwrap();
            (wx, wh)
        };
        // 芜湖起飞累计 13 次 → USER_TIER + 13*USER_BUMP，必须压过呜呼起飞(3)
        assert_eq!(wuxu, USER_TIER + 13 * USER_BUMP, "芜湖起飞权重应为累计次数档");
        assert!(wuxu > wuhu, "重复选择后芜湖起飞应压过呜呼起飞: {} vs {}", wuxu, wuhu);
        // 首位必须是芜湖起飞
        assert_eq!(dict.word_by_pinyin["wuhuqifei"][0].0, "芜湖起飞");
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
        assert_eq!(w1, USER_TIER + 3 * USER_BUMP);
        // 选择次数增加 → 权重上升（自学习仍有效）
        ud.record(0, "wuhuqifei", "呜呼起飞", "wu hu qi fei");
        ud.apply_entry(&mut dict, 0, "wuhuqifei", "呜呼起飞", "wu hu qi fei");
        let w3 = dict.assoc[&'呜'][&'呼'];
        assert_eq!(w3, USER_TIER + 4 * USER_BUMP, "累计次数驱动权重上升");
        assert!(w3 > w1);
    }
}
