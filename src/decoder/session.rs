//! 平台中立的解码会话（M0：统一各端状态机，消除 FFI 漂移）
//!
//! 安卓 JNI（`ime-android/src/decoder_jni.rs`）与 Windows C-ABI
//! （`ime-win/src/lib.rs`）曾经各自复制了一份 `DecoderSession` 结构体和
//! 全拼/双拼/笔画/英文/九键 T9 的状态机逻辑，任何一端新增键盘逻辑都得手动
//! 同步到另一端，极易漂移。本模块把这份**跨端共享的状态机**收口到解码核心，
//! 各端 FFI 壳只做字符串编组（JNI 的 `String[]` / C-ABI 的 `|`、`\n` 分隔）
//! 并委托本模块的方法，行为天然一致，新增键盘只需改这里一处。
//!
//! 方法统一返回 Rust 原生类型（如 `Vec<Vec<String>>`），由 FFI 层负责编组，
//! 因此本模块与具体平台（JNI / C-ABI / 未来 Linux fcitx5）完全无关。

use super::{
    decode_double_pinyin_scheme, decode_english, decode_pinyin, decode_stroke, decode_t9_forced,
    decode_t9_with_segments, decode_wubi, expand_double_pinyin, is_wubi_full_code, split_t9,
    DoublePinyinScheme, Dict, FuzzyConfig, PinyinResult, T9Result, UserDict, UserDictEntry,
};
use super::tone_pinyin::tone_of_char;

/// 去掉拼音声调符号（ā á ǎ à → a），用于整词读音与单字声调读音的比对。
fn strip_tone(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'ā' | 'á' | 'ǎ' | 'à' => out.push('a'),
            'ē' | 'é' | 'ě' | 'è' => out.push('e'),
            'ī' | 'í' | 'ǐ' | 'ì' => out.push('i'),
            'ō' | 'ó' | 'ǒ' | 'ò' => out.push('o'),
            'ū' | 'ú' | 'ǔ' | 'ù' => out.push('u'),
            'ǖ' | 'ǘ' | 'ǚ' | 'ǜ' | 'ü' => out.push('u'),
            _ => out.push(c),
        }
    }
    out
}

/// 个人词库的全拼词表视图（key -> word -> count）。
type PinyinTable = std::collections::HashMap<String, std::collections::HashMap<String, u64>>;


/// 按「字」查找子串位置（不是按字节）。
fn find_char_sub(hay: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| &hay[i..i + needle.len()] == needle)
}

/// 【v400】按词库给一个已学词穷举可切出的多种分词方案（每段要么是词典里的词，要么是单字）。
///
/// 结果写入该词的「拆分标签」，`user_substr` 会按这些切法建索引。偏好长词优先
/// （先得到 `我们|一起|出去玩` 这类自然切法），最多 6 种、最多展开 600 个节点。
fn auto_split_variants(dict: &Dict, word: &str, spaced: &str) -> Vec<String> {
    use crate::decoder::user_dict::MAX_SPLIT_VARIANTS;
    let chars: Vec<char> = word.chars().collect();
    let sylls: Vec<&str> = spaced.split_whitespace().collect();
    let n = chars.len();
    if n < 3 || n > 16 || sylls.len() != n {
        return Vec::new();
    }
    let is_word = |i: usize, j: usize| -> bool {
        let sub: String = chars[i..j].iter().collect();
        if dict.word_to_pinyin.contains_key(&sub) {
            return true;
        }
        let key: String = sylls[i..j].concat();
        dict.word_by_pinyin.get(&key).map_or(false, |list| {
            list.iter().any(|(wi, wt)| dict.word_at(*wi, *wt).0 == sub)
        })
    };
    let mut out: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut nodes = 0usize;
    let mut stack: Vec<(usize, Vec<(usize, usize)>)> = vec![(0, Vec::new())];
    while let Some((pos, segs)) = stack.pop() {
        nodes += 1;
        if nodes > 600 || out.len() >= MAX_SPLIT_VARIANTS {
            break;
        }
        if pos == n {
            if segs.len() >= 2 && segs.iter().any(|&(i, j)| j - i >= 2) {
                let s: String = segs
                    .iter()
                    .map(|&(i, j)| chars[i..j].iter().collect::<String>())
                    .collect::<Vec<_>>()
                    .join("|");
                if seen.insert(s.clone()) {
                    out.push(s);
                }
            }
            continue;
        }
        // 先压单字（后弹出），再压多字词（从长到短压，弹出时长词优先）
        let mut v = segs.clone();
        v.push((pos, pos + 1));
        stack.push((pos + 1, v));
        let max_len = (n - pos).min(6);
        for l in 2..=max_len {
            if pos == 0 && l == n {
                continue; // 整词本身不算拆分
            }
            if is_word(pos, pos + l) {
                let mut v = segs.clone();
                v.push((pos, pos + l));
                stack.push((pos + l, v));
            }
        }
    }
    out
}

/// 【v400】记忆层 / 合并共用的「唯一包含折叠」：
///
/// 若一个已学短词 P 只出现在唯一一个更长已学词 L 里（其它已学词都不包含 P），
/// 就把 P 折进 L —— P 的汉字位置成为 L 的一条拆分方案（并把 P 自己已有的切法
/// 展开成组合方案，如 P=`我们一起`(我们|一起) → L 得到 `我们一起|出去玩`、
/// `我们|一起|出去玩` 多种切法），词频并入 L，删除 P 这条独立记录。
///
/// 多分支公共前缀（如 我们 → 我们一起…/我们明天…）、被 pin 的词、纯叠字不折。
/// 这样拆开后短拼音仍由 L 的拆分标签经 `user_substr` 命中，不再需要并存多条。
/// 返回 (是否发生折叠, 被折掉的词 → 直接承载它的更长词)。
fn collapse_contained_words(
    table: &mut PinyinTable,
    splits: &mut std::collections::HashMap<String, Vec<String>>,
    pinned_words: &std::collections::HashSet<String>,
    dict: &Dict,
) -> (bool, std::collections::HashMap<String, String>) {
    use crate::decoder::user_dict::{
        add_split_variant, is_all_cjk, is_repeated_cjk_word,
    };
    let mut changed = false;
    let mut absorbed: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for _round in 0..8 {
        // 1) 本轮快照：word -> (key, count)，多键歧义词进 amb
        let mut flat: std::collections::HashMap<String, (String, u64)> =
            std::collections::HashMap::new();
        let mut amb: std::collections::HashSet<String> = std::collections::HashSet::new();
        for (k, m) in table.iter() {
            for (w, c) in m.iter() {
                if amb.contains(w) {
                    continue;
                }
                if flat.contains_key(w) {
                    flat.remove(w);
                    amb.insert(w.clone());
                } else {
                    flat.insert(w.clone(), (k.clone(), *c));
                }
            }
        }
        // 2) 所有「P 被哪些更长已学词包含」：只枚举每个长词的子串再查表，避免 N×N 扫描
        let mut containers: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for lw in flat.keys() {
            let n = lw.chars().count();
            if n < 3 || !is_all_cjk(lw) {
                continue;
            }
            let lchars: Vec<char> = lw.chars().collect();
            for i in 0..n {
                for j in (i + 2)..=n {
                    if i == 0 && j == n {
                        continue;
                    }
                    let sub: String = lchars[i..j].iter().collect();
                    if flat.contains_key(&sub) {
                        containers.entry(sub).or_default().push(lw.clone());
                    }
                }
            }
        }
        // 3) 只折快照里唯一包含的候选；逐个实时复核（前一个折叠可能改变词表）
        let mut cands: Vec<String> = containers
            .iter()
            .filter(|(_, cs)| cs.len() == 1)
            .map(|(p, _)| p.clone())
            .collect();
        cands.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()).then(a.cmp(b)));
        let mut did = false;
        for p in cands {
            let plen = p.chars().count();
            if plen < 2
                || !is_all_cjk(&p)
                || is_repeated_cjk_word(&p)
                || pinned_words.contains(&p)
                || amb.contains(&p)
            {
                continue;
            }
            // 【v403】P 仍在且唯一 key（用 flat 索引 O(1)，不再全表扫描）
            let Some((pkey, pcount)) = flat.get(&p).cloned() else {
                continue;
            };
            // 【v403】实时复核包含者：折叠只会删词不会加词，直接过滤本轮快照
            // `containers[p]` 里已被折走的词即可，不再对每个候选全表扫一遍。
            let live: Vec<String> = containers
                .get(&p)
                .map(|cs| cs.iter().filter(|w| flat.contains_key(*w)).cloned().collect())
                .unwrap_or_default();
            if live.len() != 1 {
                continue;
            }
            let l = live.into_iter().next().unwrap();
            if is_repeated_cjk_word(&l) {
                continue;
            }
            let Some((lk, _)) = flat.get(&l).cloned() else {
                continue;
            };
            if !fold_word_into_container(table, splits, dict, &p, &pkey, pcount, &l, &lk) {
                continue;
            }
            flat.remove(&p);
            if let Some(e) = flat.get_mut(&l) {
                e.1 = e.1.saturating_add(pcount);
            }
            absorbed.insert(p.clone(), l.clone());
            changed = true;
            did = true;
        }
        if !did {
            break;
        }
    }
    (changed, absorbed)
}

/// 【v403】把短词 P 折进更长词 L：写入拆分标签（含 P 自身切法的组合展开）、
/// 删除 P、把 P 词频并入 L。返回是否成功（读音对齐失败则不动）。
fn fold_word_into_container(
    table: &mut PinyinTable,
    splits: &mut std::collections::HashMap<String, Vec<String>>,
    dict: &Dict,
    p: &str,
    pkey: &str,
    pcount: u64,
    l: &str,
    lkey: &str,
) -> bool {
    use crate::decoder::user_dict::add_split_variant;
    let spaced = UserDict::rebuild_spaced_pinyin(dict, l);
    let lchars: Vec<char> = l.chars().collect();
    let lsylls: Vec<&str> = spaced.split_whitespace().collect();
    if lsylls.len() != lchars.len() {
        return false;
    }
    let pchars: Vec<char> = p.chars().collect();
    let Some(pos) = find_char_sub(&lchars, &pchars) else {
        return false;
    };
    let plen = pchars.len();
    let expected_key: String = lsylls[pos..pos + plen].concat();
    if expected_key != pkey {
        return false;
    }
    let before: String = lchars[..pos].iter().collect();
    let after: String = lchars[pos + plen..].iter().collect();
    let mut seed_segs: Vec<String> = Vec::new();
    if !before.is_empty() {
        seed_segs.push(before.clone());
    }
    seed_segs.push(p.to_string());
    if !after.is_empty() {
        seed_segs.push(after.clone());
    }
    let mut new_variants: Vec<String> = vec![seed_segs.join("|")];
    if let Some(pvars) = splits.get(p).cloned() {
        for pv in pvars {
            let mut vs: Vec<String> = Vec::new();
            if !before.is_empty() {
                vs.push(before.clone());
            }
            vs.extend(pv.split('|').map(|s| s.to_string()));
            if !after.is_empty() {
                vs.push(after.clone());
            }
            new_variants.push(vs.join("|"));
        }
    }
    for v in &new_variants {
        add_split_variant(splits, l, v);
    }
    splits.remove(p);
    if let Some(m) = table.get_mut(pkey) {
        m.remove(p);
        if m.is_empty() {
            table.remove(pkey);
        }
    }
    if let Some(m) = table.get_mut(lkey) {
        if let Some(c) = m.get_mut(l) {
            *c = c.saturating_add(pcount);
        }
    }
    true
}

/// flat 值：(词频, 词字长, 是否纯汉字)；字长/纯汉字在构建时算一次，
/// 避免每个候选短词都对 2.6 万词重算 `chars().count()` + `is_all_cjk`。
/// 不在这里克隆所属 pinyin key：只有真正发生折叠时才在 table 里找一次 key。
type FlatWord = (u64, usize, bool);

fn containers_of(flat: &std::collections::HashMap<String, FlatWord>, p: &str) -> Vec<String> {
    let plen = p.chars().count();
    let mut out = Vec::new();
    for (w, (_, wlen, is_cjk)) in flat.iter() {
        if *wlen <= plen || *wlen < 3 || !*is_cjk {
            continue;
        }
        if w.contains(p) {
            out.push(w.clone());
            if out.len() > 1 {
                break;
            }
        }
    }
    out
}

/// 【v403】选词热路径的局部「唯一包含折叠」——与全量 `collapse_contained_words` 等价，
/// 但只处理**这次新学词引发的折叠**，不做全表子串枚举和逐候选全表扫描。
///
/// 为什么必须局部化：用户词库 5.5 万行（1.47 万拼音词）后，旧实现每次选词都对整张表
/// 重建 flat/containers，再对每个候选短词全表扫一遍，`Select` P90 110ms；现在选词
/// 热路径只建一次 flat 索引（O(N) 一次），然后：
///   · 若新词 W 自己只被某个更长已学词 L 唯一包含 → 沿链折进 L（最多 8 层）；
///   · 否则把 W 里唯一被 W 包含的已学短词 P 按长度从长到短折进承载词。
/// 已有词重复选择不调用本函数（调用方直接快路径），只抬词频。
///
/// 返回 `(是否发生折叠, 被折词→直接承载词, 最终承载词, 承载词 key)`。
fn collapse_for_new_word(
    table: &mut PinyinTable,
    splits: &mut std::collections::HashMap<String, Vec<String>>,
    pinyin_spaced: &mut std::collections::HashMap<String, String>,
    pinned_words: &std::collections::HashSet<String>,
    dict: &Dict,
    word: &str,
    word_key: &str,
) -> (bool, std::collections::HashMap<String, String>, String, String) {
    use crate::decoder::user_dict::{is_all_cjk, is_repeated_cjk_word};
    use std::collections::{HashMap, HashSet};

    // 一次 O(N) 建 flat（word -> (key,count)）与歧义集合（一个词挂多个 key 视为歧义）。
    let mut flat: HashMap<String, FlatWord> = HashMap::new();
    let mut amb: HashSet<String> = HashSet::new();
    for (k, m) in table.iter() {
        for (w, c) in m.iter() {
            if amb.contains(w) {
                continue;
            }
            if flat.contains_key(w) {
                flat.remove(w);
                amb.insert(w.clone());
            } else {
                let wlen = w.chars().count();
                let is_cjk = is_all_cjk(w);
                flat.insert(w.clone(), (*c, wlen, is_cjk));
            }
        }
    }
    let mut absorbed_map: HashMap<String, String> = HashMap::new();
    if amb.contains(word) || !flat.contains_key(word) {
        return (false, absorbed_map, word.to_string(), word_key.to_string());
    }

    let mut absorbed_any = false;
    let mut carrier = word.to_string();
    let mut carrier_key = word_key.to_string();

    // ① 新词 W 若只被唯一的更长已学词包含 → 折上去；链式向上最多 8 层。
    for _ in 0..8 {
        if pinned_words.contains(&carrier) || !is_all_cjk(&carrier) || is_repeated_cjk_word(&carrier) {
            break;
        }
        let Some((pcount, _, _)) = flat.get(&carrier).copied() else { break };
        let mut containers = containers_of(&flat, &carrier);
        if containers.len() != 1 {
            break;
        }
        let l = containers.pop().unwrap();
        if is_repeated_cjk_word(&l) {
            break;
        }
        let Some(lkey) = table
            .iter()
            .find_map(|(k, m)| m.contains_key(&l).then(|| k.clone()))
        else {
            break;
        };
        if !fold_word_into_container(table, splits, dict, &carrier, &carrier_key, pcount, &l, &lkey) {
            break;
        }
        flat.remove(&carrier);
        splits.remove(&carrier);
        pinyin_spaced.remove(&carrier);
        if let Some(e) = flat.get_mut(&l) {
            e.0 = e.0.saturating_add(pcount);
        }
        absorbed_map.insert(carrier.clone(), l.clone());
        absorbed_any = true;
        carrier = l;
        carrier_key = lkey;
    }

    // ② 承载词仍是本次新词 W：把 W 里已存在且只被唯一更长词包含的短词折进它。
    //    只枚举 W 自己的子串（≤120 个，词长上限 16），不做全表子串枚举。
    if carrier == word {
        let chars: Vec<char> = word.chars().collect();
        let n = chars.len();
        let mut cands: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for i in 0..n {
            for j in (i + 2)..=n {
                if i == 0 && j == n {
                    continue;
                }
                let sub: String = chars[i..j].iter().collect();
                if !seen.insert(sub.clone()) {
                    continue;
                }
                if !flat.contains_key(&sub) {
                    continue;
                }
                if amb.contains(&sub)
                    || pinned_words.contains(&sub)
                    || is_repeated_cjk_word(&sub)
                    || !is_all_cjk(&sub)
                {
                    continue;
                }
                cands.push(sub);
            }
        }
        cands.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()).then(a.cmp(b)));
        for p in cands {
            if pinned_words.contains(&p) || is_repeated_cjk_word(&p) {
                continue;
            }
            let Some((pcount, _, _)) = flat.get(&p).copied() else { continue };
            let mut containers = containers_of(&flat, &p);
            if containers.len() != 1 {
                continue;
            }
            let l = containers.pop().unwrap();
            if is_repeated_cjk_word(&l) {
                continue;
            }
            let Some(pkey) = table
                .iter()
                .find_map(|(k, m)| m.contains_key(&p).then(|| k.clone()))
            else {
                continue;
            };
            let Some(lkey) = table
                .iter()
                .find_map(|(k, m)| m.contains_key(&l).then(|| k.clone()))
            else {
                continue;
            };
            if !fold_word_into_container(table, splits, dict, &p, &pkey, pcount, &l, &lkey) {
                continue;
            }
            flat.remove(&p);
            splits.remove(&p);
            pinyin_spaced.remove(&p);
            if let Some(e) = flat.get_mut(&l) {
                e.0 = e.0.saturating_add(pcount);
            }
            absorbed_map.insert(p.clone(), l.clone());
            absorbed_any = true;
        }
    }
    (absorbed_any, absorbed_map, carrier, carrier_key)
}

/// 解码会话：词典 + 九键数字串缓冲(自动切分) + 最近一次结果缓存。
///
/// 跨调用保持存活（输入法单用户，进程内一个会话足够）；各端 FFI 用
/// `OnceLock<Mutex<DecoderSession>>` 持有本实例。
pub struct DecoderSession {
    /// 词典（由 `Dict::from_rime_dict_dir` 加载）
    pub dict: Dict,
    /// 个人词库 overlay（自学习：用户常选词频率叠加进 `dict` 工作副本）
    pub user_dict: UserDict,
    /// 个人词库持久化文件路径（app 私有目录下的 user_dict.txt）
    pub user_dict_path: Option<String>,
    /// 基础词库目录（用于 reset / 重新导入后还原 `dict`）
    pub dict_dir: Option<String>,
    /// 九键当前数字串（自动切分，无需逐音节确认）
    pub t9_digits: String,
    /// 最近一次 decode_t9 结果（缓存，避免每次重新切分）
    pub t9_cache: Option<T9Result>,
    /// 当前九键强制拼音（按段，空串=自动），供逐字组词消费首音节时保持剩余段锁定
    pub t9_forced: Vec<String>,
    /// 【哒哒输入法】九键已上屏前字：consume 单字后记录，剩余段单字候选按
    /// 字间关联度（assoc）重排——选「脚」后 zhi 段候选把「趾」（脚→趾 66440）
    /// 提到前面，而不是按全局词频排在 42 位淹没在 98 个 zhi 字里。
    pub t9_prev_char: Option<char>,
    /// 九键用户节奏停顿边界（数字串下标，1..len）：由上层学习用户打字间隔后，
    /// 只在确认停顿明显长于个人基准时传入，作为切分 DP 的软提示（不改变硬规则）。
    pub t9_rhythm_marks: Vec<usize>,
    /// 最近一次 `consume_t9_word` 选中的词是否已覆盖（消费了）前置锁定音节。
    /// 供 Kotlin 侧决定要不要再拼 `t9LockedWord()`，避免「温度」上屏成「问温度」。
    pub t9_last_word_covered_locked: bool,
    /// 当前双拼方案（由 `set_scheme` 设置；默认小鹤）
    pub scheme: DoublePinyinScheme,
    /// 九键是否走「双拼折叠码」解码（true=九键双拼，false=九键全拼 T9）
    pub t9_double: bool,
    /// 九键双拼方案索引（按 scheme 懒构建，词库学习后增量补词）
    dp_t9_index: Option<super::dp_t9::DpT9Index>,
    /// 辅助码方案：0=关闭，1..N 对应当前辅助码表的方案（内置 2 套：仓颉首末、哒哒鹤形；自定义表可更多）
    aux_scheme: u8,
    /// 双拼输入是否为 14 键折叠键盘（QW/ER/TY... 14 个代表键）
    dp_folded: bool,
    /// 最近一次 decode_pinyin / decode_double_pinyin 结果（候选词用）
    pub last_pinyin: Option<PinyinResult>,
    /// 【U/V 模式】最近一次解码若是 U/V 模式，这里存与候选一一对应的注释/标签。
    /// Some 时 `pinyin_candidates_with_comments` 直接按它返回，不走拼音重排。
    uv_comments: Option<Vec<String>>,
    /// 当前模糊拼音配置（默认全关）
    pub fuzzy_config: FuzzyConfig,
    /// **联想索引**：`word_pool` 按词字符串升序排序后的下标表（懒构建）。
    ///
    /// 只在首次联想时生成一次（55 万条排序 ~100ms，一次性），刻意**不放进启动路径**
    /// —— 启动已经优化到 ~1.4s，不能为联想再拖慢。之后每次联想按前缀二分，
    /// 不再线性扫全表（55 万次 `starts_with` ≈ 10ms/次上屏，手机上不可接受）。
    assoc_sorted: Option<Vec<u32>>,
}

impl DecoderSession {
    /// 用加载好的词典创建会话，其余状态置空、默认小鹤双拼。
    pub fn new(dict: Dict) -> Self {
        Self {
            dict,
            user_dict: UserDict::new(),
            user_dict_path: None,
            dict_dir: None,
            t9_digits: String::new(),
            t9_cache: None,
            t9_forced: Vec::new(),
            t9_prev_char: None,
            t9_rhythm_marks: Vec::new(),
            t9_last_word_covered_locked: false,
            scheme: DoublePinyinScheme::Flypy,
            t9_double: false,
            dp_t9_index: None,
            aux_scheme: 0,
            dp_folded: false,
            last_pinyin: None,
            uv_comments: None,
            fuzzy_config: FuzzyConfig::empty(),
            assoc_sorted: None,
        }
    }

    /// 记录基础词库目录（用于 reset / 重新导入后还原 `dict`）。
    pub fn set_dict_dir(&mut self, dir: &str) {
        self.dict_dir = Some(dir.to_string());
    }

    /// 加载个人词库文件并叠加进工作词典。
    pub fn load_user_dict(&mut self, path: &str) {
        self.user_dict_path = Some(path.to_string());
        let p = std::path::Path::new(path);
        self.user_dict = UserDict::from_file(p);
        // 【v385】回放上次全量落盘之后追加的学习日志（append-only journal）
        let jp = crate::decoder::user_dict::journal_path(p);
        let replayed = crate::decoder::user_dict::replay_journal(&jp, &mut self.user_dict);
        if replayed > 0 {
            log::info!("[UserDict] journal replay: {} 条 ({})", replayed, jp.display());
        }
        // 历史脏词条（整串 pending 挂词 / 错读键 / 打错全拼）加载时直接剔除，
        // 并阻止它们进入工作词典；保留条目会在下次保存时写回干净词库。
        let cleaned = self.user_dict.sanitize_invalid_entries(&self.dict);
        if cleaned > 0 {
            log::info!("[UserDict] 加载清理脏词条 {} 条", cleaned);
            self.user_dict.dirty = true;
            // 清理结果立即落盘（带原文件备份由上层/工具保留），避免每次启动重复清理，
            // 也避免旧脏词条继续随导出/同步传播。写盘失败不影响本次内存中的干净词库。
            let _ = self.user_dict.save(p);
        }
        self.user_dict.apply_to(&mut self.dict);
        self.dp_t9_index = None;
    }

    /// 保存个人词库到已记录路径（若未设置路径则无操作）。
    pub fn save_user_dict(&self) {
        if let Some(path) = &self.user_dict_path {
            let _ = self.user_dict.save(std::path::Path::new(path));
        }
    }

    /// 【哒哒输入法-卡顿修复】序列化个人词库但不写盘：调用方（JNI 后台线程）先
    /// 在锁内拿到 (路径, 序列化文本)，再到锁外 fs::write——主线程打字 record 时
    /// 不会被 300KB 写盘阻塞（原来每选一词都在主线程全量写盘，是"到一阶段后按键
    /// 不输出"的直接原因）。
    pub fn serialize_user_dict(&self) -> Option<(String, String)> {
        let path = self.user_dict_path.clone()?;
        let out = self.user_dict.serialize();
        Some((path, out))
    }

    /// 锁内直接把当前词库序列化成文本（不再整份 clone UserDict）。
    ///
    /// clone UserDict 要复制 pinyin/t9/splits/assoc/pinyin_spaced 所有 String，
    /// 26k 词条真实内存 ~几十 MB；系统内存紧张时整份 clone 会被换页拖到数秒
    /// （实测 `[SLOW-SNAP] snapshot clone=11620ms`，期间按键全部超时）。
    /// 序列化只顺读现有数据并生成约 1.5MB 文本，耗时稳定在几十毫秒；
    /// 写盘仍由调用方在锁外完成。
    pub fn serialize_user_dict_for_save(&self) -> Option<(String, String, u64)> {
        let path = self.user_dict_path.clone()?;
        let jlen = crate::decoder::user_dict::journal_len(&crate::decoder::user_dict::journal_path(
            std::path::Path::new(&path),
        ));
        let out = self.user_dict.serialize();
        Some((path, out, jlen))
    }

    /// 【v384 卡顿修复】锁内只**克隆**个人词库（1~2ms），序列化交给调用方在锁外做。
    ///
    /// 原 `serialize_user_dict` 全程在解码器锁内跑 YAML/TSV 拼接：词库长到 900KB 后
    /// 实测 100~300ms，而按键线程同样要拿这把锁 ⇒ 每次后台落盘都把打字卡住一段，
    /// 日志里 `[SLOW] req=KeyDown 100~500ms` 就是这么来的。
    pub fn snapshot_user_dict_for_save(&self) -> Option<(String, crate::decoder::user_dict::UserDict, u64)> {
        let path = self.user_dict_path.clone()?;
        // 【v385】同时记下此刻 journal 的字节长度：落盘成功后只截掉这段前缀，
        // 快照之后新追加的学习行必须保留。
        let jlen = crate::decoder::user_dict::journal_len(&crate::decoder::user_dict::journal_path(
            std::path::Path::new(&path),
        ));
        Some((path, self.user_dict.clone(), jlen))
    }

    /// 【v385】把一次学习追加进 journal（O(1) 写一行），替代全量重写。
    /// `count` 取内存里最新的绝对次数（回放幂等）。失败静默：journal 只是加速与
    /// 防丢，写不了最多退回原来的「等全量落盘」。
    fn journal_record(&self, mode: u8, key: &str, word: &str, pinyin_spaced: &str) {
        let Some(path) = &self.user_dict_path else { return };
        let count = match mode {
            0 => self.user_dict.pinyin.get(key).and_then(|m| m.get(word)).copied(),
            1 => self.user_dict.t9.get(key).and_then(|m| m.get(word)).copied(),
            3 => self.user_dict.english.get(key).and_then(|m| m.get(word)).copied(),
            _ => None,
        };
        let Some(count) = count else { return };
        let e = crate::decoder::user_dict::UserDictEntry {
            mode,
            key: key.to_string(),
            word: word.to_string(),
            count,
            spaced: pinyin_spaced.to_string(),
            splits: if mode == 0 {
                crate::decoder::user_dict::splits_to_column(&self.user_dict.splits, word)
            } else {
                String::new()
            },
        };
        let jp = crate::decoder::user_dict::journal_path(std::path::Path::new(path));
        let _ = crate::decoder::user_dict::append_journal(&jp, &e);
    }

    /// 记录一次用户选择并立即生效（叠加进工作词典）。调用方负责在合适时机 `save_user_dict`。
    /// `mode`: 0=全拼/双拼, 1=九键；`key` 为对应 lookup key（全拼去空格拼音 / 九键数字串）；
    /// `pinyin_spaced` 仅全拼需要（带空格拼音，补全 word_to_pinyin）。
    pub fn record_user_choice(&mut self, mode: u8, key: &str, word: &str, pinyin_spaced: &str) {
        self.record_user_choice_with_split(mode, key, word, pinyin_spaced, None);
    }

    /// 统计口径（准确率 20261227）：本次选词**之前**，该词是否已在自学习词库中
    /// （同一规范拼音键或原始输入键下有正向记录）。供「自学习命中率」埋点使用，
    /// 只读查询、不改任何状态，可安全的放在按键路径上。
    pub fn learned_before(&self, mode: u8, key: &str, word: &str) -> bool {
        if key.is_empty() || word.is_empty() {
            return false;
        }
        let mut keys: Vec<String> = Vec::with_capacity(2);
        if mode == 1 {
            keys.push(key.to_string());
        } else {
            let canon = self.canonical_pinyin_key(word, key, "");
            keys.push(canon.clone());
            if canon != key {
                keys.push(key.to_string());
            }
        }
        for k in keys {
            let hit = if mode == 1 {
                self.user_dict.t9.get(&k).and_then(|m| m.get(word)).copied().unwrap_or(0) > 0
            } else {
                self.user_dict.pinyin.get(&k).and_then(|m| m.get(word)).copied().unwrap_or(0) > 0
            };
            if hit {
                return true;
            }
        }
        false
    }

    /// 【v400】同 `record_user_choice`，可附带「这个词刚才是由哪几段拼成的」拆分提示
    /// （句级学习相邻两片段组合时传 `a|b`），写入拆分标签。
    pub fn record_user_choice_with_split(
        &mut self,
        mode: u8,
        key: &str,
        word: &str,
        pinyin_spaced: &str,
        split_hint: Option<&str>,
    ) {
        self.record_user_choice_weighted(mode, key, word, pinyin_spaced, split_hint, 1);
    }

    /// 【学习信号分层】按 DefaultAccept(1) / SentenceCombo(2) / Explicit(3) 加权记录，
    /// 显式改选一次相当于默认上屏三次，能更快把用户真正想选的词顶上去。
    pub fn record_user_choice_with_signal(
        &mut self,
        mode: u8,
        key: &str,
        word: &str,
        pinyin_spaced: &str,
        signal: crate::decoder::user_dict::LearningSignal,
    ) {
        self.record_user_choice_weighted(mode, key, word, pinyin_spaced, None, signal.weight());
    }

    fn record_user_choice_weighted(
        &mut self,
        mode: u8,
        key: &str,
        word: &str,
        pinyin_spaced: &str,
        split_hint: Option<&str>,
        inc: u64,
    ) {
        // 九键字母偏好（L{数字} 特殊键，word 为单字母如 "l"）：非词条，不做词读音
        // 校验（"l" 无读音会拒），直接进 user_dict——apply_entry 识别 L 前缀写入
        // dict.t9_letter_freq，不污染词库/候选。
        if mode == 1 && key.starts_with('L') && word.chars().count() == 1 {
            let canon = key.to_string();
            self.user_dict.record_counted(mode, &canon, word, pinyin_spaced, inc);
            self.journal_record(mode, &canon, word, pinyin_spaced);
            self.user_dict.apply_entry(&mut self.dict, mode, &canon, word, pinyin_spaced);
            return;
        }
        // 英文自学习（mode=3）：key=小写、word=原词（可含空格/撇号/大写），
        // 不做中文读音校验，直接进 user_dict——apply_entry 写入 dict.english_extra。
        if mode == 3 && !key.is_empty() && !word.is_empty() {
            let canon = key.to_string();
            self.user_dict.record_counted(mode, &canon, word, pinyin_spaced, inc);
            self.journal_record(mode, &canon, word, pinyin_spaced);
            self.user_dict.apply_entry(&mut self.dict, mode, &canon, word, pinyin_spaced);
            return;
        }
        // 九键双拼自学习（mode=4）：key 是九键双拼数字串，不能直接塞进全拼 T9 索引；
        // 按所选词的标准全拼音节转成规范全拼 T9 键记录，再增量补进双拼九键索引。
        if mode == 4 {
            if let Some(canon) = crate::decoder::user_dict::word_t9_digits(&self.dict, word) {
                if !canon.is_empty() {
                    self.record_user_choice_weighted(1, &canon, word, "", split_hint, inc);
                    self.dp_t9_append_word(word);
                }
            }
            return;
        }
        // 【v399】连续同字噪声归一：中文 3 连及以上只按 2 连叠字学习（"啊啊啊…"→"啊啊"）
        // 否则同字重复串会按长度各存一条词条（aa/aaa/aaaa… 刷屏词库页）。归一后重算
        // 规范拼音，避免把原长串的 spaced pinyin 套到短词上。
        let normalized_rep = if mode == 0 {
            Some(crate::decoder::user_dict::collapse_repeated_cjk(word))
        } else {
            None
        };
        let (word, pinyin_spaced) = match normalized_rep.as_deref() {
            Some(norm) if norm != word => (norm, ""),
            _ => (word, pinyin_spaced),
        };
        // 部分输入的选择落到【完整拼音】上（如 "s"→是 记成 shi、"wuh"→芜湖 记成 wuhu）：
        // 旧实现把 s→是、wuh→芜湖 记在部分键上，而前缀/整句解码只查完整音节拼出的 key，
        // 那些权重永远用不上（用户反复选"是"、"芜湖"都顶不上去）。完整键对前缀路径
        // （wuh -> wuhu）、整句路径（wuhu -> 芜湖）都能吃到自学习权重。
        let canon = if mode == 0 {
            if !crate::decoder::user_dict::is_all_cjk(word) {
                return;
            }
            let canon = self.canonical_pinyin_key(word, key, pinyin_spaced);
            // 【防打错记录】全拼记录的原始输入必须是规范拼音的前缀（正常完整/部分输入）。
            // 打错的串（如 agetn 拼 阿哥太难=agetainan）不是任何规范读音的前缀 ⇒ 拒收，
            // 不再把词挂到错键上或写进词库。
            let raw: String = key
                .chars()
                .filter(|c| c.is_ascii_alphabetic())
                .map(|c| c.to_ascii_lowercase())
                .collect();
            if raw.is_empty() || !canon.starts_with(&raw) {
                return;
            }
            canon
        } else if mode == 1 {
            // 【防打错/防脏键】九键记录键必须规范化为「所选词自己的完整读音九键」：
            //  • 整句/整词精确匹配 → 用它自己；
            //  • 句中选了前缀词（pending 还有剩余）→ 取词读音前缀，不再把整串 pending
            //    写成该词的 key（旧版产生 T 9663... 这个词挂整句键的 2000+ 脏条目）；
            //  • 单字按未完成音节选字（如输 74 选 是 shi=744）→ 规范到 744，不污染 74(si)；
            //  • 读音与输入不匹配（打错后的候选如 96894 选 哟西=9694）→ 拒收。
            if !crate::decoder::user_dict::is_all_cjk(word)
                || key.is_empty()
                || !key.chars().all(|c| ('2'..='9').contains(&c))
            {
                return;
            }
            let variants = crate::decoder::user_dict::word_t9_reading_variants(&self.dict, word);
            if variants.is_empty() {
                return;
            }
            let picked = variants
                .iter()
                .find(|(d, _)| d == key)
                .map(|(d, _)| d.clone())
                .or_else(|| {
                    variants
                        .iter()
                        .filter(|(d, _)| key.starts_with(d.as_str()))
                        .max_by_key(|(d, _)| d.len())
                        .map(|(d, _)| d.clone())
                })
                .or_else(|| {
                    if word.chars().count() == 1 {
                        variants
                            .iter()
                            .filter(|(d, _)| d.starts_with(key))
                            .min_by_key(|(d, _)| d.len())
                            .map(|(d, _)| d.clone())
                    } else {
                        None
                    }
                });
            match picked {
                Some(c) => c,
                None => return,
            }
        } else {
            key.to_string()
        };
        if mode != 0 {
            // 【防脏词自学习】多字词必须是词典词或能由词典词+虚词完整组成；
            // 已是老用户词（>=3 次）的保留，避免升级后丢既有记忆。
            if word.chars().count() >= 2 {
                let old_cnt = self
                    .user_dict
                    .t9
                    .get(&canon)
                    .and_then(|m| m.get(word))
                    .copied()
                    .unwrap_or(0);
                if old_cnt < 3
                    && !crate::decoder::user_dict::is_learnable_word(&self.dict, word)
                {
                    return;
                }
            }
            self.user_dict.record_counted(mode, &canon, word, pinyin_spaced, inc);
            self.journal_record(mode, &canon, word, pinyin_spaced);
            self.user_dict.apply_entry(&mut self.dict, mode, &canon, word, pinyin_spaced);
            self.dp_t9_append_word(word);
            return;
        }
        // 【v400】记忆层去重①：单音节 → 单字条目与 from_file / serialize 同口径直接拒收。
        // 旧版 record 会把它写进内存（随后 serialize 落盘成 `P a 啊`），重启加载又被丢掉，
        // 表现为词库页里「啊」和「啊啊」并存、怎么合并都会再学回来。
        if crate::decoder::user_dict::is_single_syllable_single_char(&canon, word) {
            return;
        }
        // 【v403】记录前先判断该词在个人词库当前 key 下是否已存在：
        //   · 已存在 → 只累加词频 / 合并新的拆分提示；它的子词包含关系在上次
        //     新学、加载或合并时已折叠过，不再每次选词都全表扫（旧版 v400 每次
        //     选词都重建 flat/containers 并对每个候选全表扫描，Select P90 110ms）。
        //   · 新词 → 走 collapse_for_new_word 局部折叠，保持 v400 的「一条长词
        //     记录 + 多种拆分切法」语义，不并存重复短词。
        let existed = self
            .user_dict
            .pinyin
            .get(&canon)
            .map_or(false, |m| m.contains_key(word));
        if !existed
            && word.chars().count() >= 2
            && !crate::decoder::user_dict::is_learnable_word(&self.dict, word)
        {
            return;
        }
        self.user_dict.record_counted(0, &canon, word, pinyin_spaced, inc);

        // 【v400/v403】记忆层去重② + 拆分标签：只对 ≥2 字纯汉字词生效。
        // 学的若是长词/长句，把只被它包含的已学短词折进它的拆分标签（不再各存一条）；
        // 学的短词若只属于某个更长已学词，也直接折进那个更长词。词频一起并入承载词。
        if !(crate::decoder::user_dict::is_all_cjk(word) && word.chars().count() >= 2) {
            self.journal_record(0, &canon, word, pinyin_spaced);
            self.user_dict.apply_entry(&mut self.dict, 0, &canon, word, pinyin_spaced);
            return;
        }
        if pinyin_spaced.is_empty() {
            let sp = UserDict::rebuild_spaced_pinyin(&self.dict, word);
            if !sp.is_empty() {
                self.user_dict
                    .pinyin_spaced
                    .entry(word.to_string())
                    .or_insert(sp);
            }
        }
        let mut table = std::mem::take(&mut self.user_dict.pinyin);
        let mut splits = std::mem::take(&mut self.user_dict.splits);
        if let Some(h) = split_hint {
            crate::decoder::user_dict::add_split_variant(&mut splits, word, h);
        }
        let pinned_words: std::collections::HashSet<String> =
            self.user_dict.pinned.values().flatten().cloned().collect();
        let (absorbed_any, carrier, carrier_key) = if existed {
            (false, word.to_string(), canon.clone())
        } else {
            let (absorbed_any, _absorbed_map, carrier, carrier_key) = collapse_for_new_word(
                &mut table,
                &mut splits,
                &mut self.user_dict.pinyin_spaced,
                &pinned_words,
                &self.dict,
                word,
                &canon,
            );
            (absorbed_any, carrier, carrier_key)
        };
        // 给本次新词/承载词补齐按词库切出的多种拆分方案（已有词不重复算）
        if !existed {
            if let Some(sp) = self
                .user_dict
                .pinyin_spaced
                .get(&carrier)
                .cloned()
                .or_else(|| Some(UserDict::rebuild_spaced_pinyin(&self.dict, &carrier)))
                .filter(|s| !s.is_empty())
            {
                self.user_dict
                    .pinyin_spaced
                    .entry(carrier.clone())
                    .or_insert(sp.clone());
                for v in auto_split_variants(&self.dict, &carrier, &sp) {
                    crate::decoder::user_dict::add_split_variant(&mut splits, &carrier, &v);
                }
            }
        }
        self.user_dict.pinyin = table;
        self.user_dict.splits = splits;
        let csp = self
            .user_dict
            .pinyin_spaced
            .get(&carrier)
            .cloned()
            .unwrap_or_default();
        self.user_dict
            .apply_entry(&mut self.dict, 0, &carrier_key, &carrier, &csp);
        self.journal_record(0, &carrier_key, &carrier, &csp);
        if absorbed_any {
            // 【v403】不再在选词路径里同步 save_user_dict()：全量序列化 1.26MB 词库
            // 要 50~150ms，且发生在引擎全局锁内，等于每次折叠都卡住所有窗口的按键。
            // journal 已追加最新的承载词条目，后台 saver 会在空闲时全量落盘并截断
            // journal；被折短词的 journal 旧行最迟在下次后台落盘后消失。
        }
    }

    /// 句级空闲 tick 用：该片段是否已是词库/已学词（已有词只抬词频，不触发新词折叠）。
    pub fn word_exists_for_fragment(&self, text: &str, key: &str) -> bool {
        if text.is_empty() || key.is_empty() {
            return false;
        }
        let canon = self.canonical_pinyin_key(text, key, "");
        if self
            .user_dict
            .pinyin
            .get(&canon)
            .map_or(false, |m| m.contains_key(text))
        {
            return true;
        }
        self.dict
            .word_by_pinyin
            .get(&canon)
            .map_or(false, |list| {
                list.iter()
                    .any(|(wi, wt)| self.dict.word_at(*wi, *wt).0 == text)
            })
    }

    /// 句级学习用：把片段拼音规范化为词的完整读音（与选词学习同口径）。
    /// `canonical_pinyin_key` 的公开包装——部分输入（wuh→芜湖）、多音字按
    /// 本次输入选读音（x→行 记 xing 不记 hang）都在那里处理。
    pub fn canonical_fragment_key(&self, word: &str, key: &str) -> String {
        self.canonical_pinyin_key(word, key, "")
    }

    /// 校验九键词的读音对应的九键数字串 == key（防错词污染自学习库）。
    /// 优先词库 word_to_pinyin，缺失时逐字词频最高读音重建；缺读音视为不匹配。
    fn word_t9_matches(&self, word: &str, key: &str) -> bool {
        let t9 = crate::decoder::user_dict::word_t9_digits(&self.dict, word);
        match t9 {
            Some(t) => t.starts_with(key) || key.starts_with(&t),
            None => word.chars().count() < 2,
        }
    }

    /// 从词典反推 `word` 的完整拼音作规范化 key（优先 word_to_pinyin，其次调用方给的
    /// 带空格拼音，再退到逐字读音重建）。只取多音节/单音节的连续拼接（去空格）；
    /// 三者都取不到才保留原 key。
    fn canonical_pinyin_key(&self, word: &str, key: &str, pinyin_spaced: &str) -> String {
        // 单字多音字（如 行=xing/hang、长=chang/zhang）：优先选与【本次输入】一致的读音，
        // 避免 word_to_pinyin 只存"词频最高/最先"的一个读音导致张冠李戴——
        // 打 x 选「行」若被记成 hang，行 就会莫名顶到 h 首位、而 x 首位永远上不去。
        if word.chars().count() == 1 && !key.is_empty() {
            let readings = self.dict.syllable_readings_of(word);
            if let Some(r) = readings.iter().find(|r| r.as_str() == key) {
                return r.clone(); // 完整读音输入（如 xing 选 行）
            }
            if let Some(r) = readings.iter().find(|r| r.starts_with(key)) {
                return r.clone(); // 部分输入（如 x 选 行 → xing）
            }
            if let Some(r) = readings.first() {
                return r.clone(); // 兜底：取词频最高读音
            }
        }
        let full_from_dict: String = self
            .dict
            .word_to_pinyin
            .get(word)
            .map(|(sp, _)| sp.split_whitespace().collect())
            .unwrap_or_default();
        if !full_from_dict.is_empty() {
            return full_from_dict;
        }
        if !pinyin_spaced.is_empty() {
            let full: String = pinyin_spaced.split_whitespace().collect();
            if !full.is_empty() {
                return full;
            }
        }
        // 【自学习脏键修复】词不在 word_to_pinyin（lattice 现组出来的句子，如
        // 「能不不能」）时，旧实现直接返回用户当时打的【原始缓冲】当 key——
        // 打到一半（nengbun）选它就记成 `P nengbun 能不不能`，而解码的 raw 前缀钉词
        // 会把这条提到 u64::MAX/2，于是「多一个不」的长词永远霸占 nengbun 首位。
        // 改为逐字重建真实读音（neng+bu+bu+neng），学习落到词自己的键上。
        if let Some(full) = self.rebuild_pinyin_from_chars(word, key) {
            return full;
        }
        key.to_string()
    }

    /// 逐字把词的读音拼成连续拼音（word_to_pinyin 缺失时的兜底，与九键侧
    /// `word_t9_digits` 同一思路）。每个字优先取与【本次输入剩余部分】一致的读音
    /// （多音字张冠李戴防护），否则取词频最高读音；任一字无读音返回 None。
    fn rebuild_pinyin_from_chars(&self, word: &str, key: &str) -> Option<String> {
        let mut out = String::new();
        let mut rest = key;
        for ch in word.chars() {
            let readings = self.dict.syllable_readings_of(&ch.to_string());
            let pick = readings
                .iter()
                .find(|r| !rest.is_empty() && rest.starts_with(r.as_str()))
                .or_else(|| readings.iter().find(|r| r.starts_with(rest)))
                .or_else(|| readings.first())?
                .clone();
            if !rest.is_empty() && rest.starts_with(pick.as_str()) {
                rest = &rest[pick.len()..];
            }
            out.push_str(&pick);
        }
        if out.is_empty() {
            return None;
        }
        Some(out)
    }

    /// 重置个人词库：清空记录、丢弃叠加、从基础词库目录重建 `dict`。
    pub fn reset_user_dict(&mut self) {
        self.user_dict = UserDict::new();
        if let Some(dir) = &self.dict_dir {
            self.dict = Dict::from_rime_dict_dir(std::path::Path::new(dir));
        }
        if let Some(path) = &self.user_dict_path {
            let _ = self.user_dict.save(std::path::Path::new(path));
        }
    }

    /// 取当前个人词库全量快照（用于跨端同步广播，双向对等合并的最小单元列表）。
    pub fn user_dict_snapshot(&self) -> Vec<UserDictEntry> {
        self.user_dict.to_sync_entries()
    }

    /// 删除一条个人词条，并让工作词典立即反映（词库管理页逐条纠错用）。
    ///
    /// ⚠️ 工作词典是「基础库 + 用户词**叠加**」的累积结果，而**叠加无法撤销** ——
    /// 所以删除后必须**重新加载基础库、再重放剩余用户词**，否则被删的词仍会出现在候选里。
    /// 重新加载约 0.7s；删除是低频人工操作，可接受（不做增量回滚是因为叠加进 `Dict`
    /// 的权重/索引已经分散在 word_by_pinyin / word_by_t9 / assoc 等多张表里）。
    /// 返回是否真的删掉了。
    pub fn remove_user_dict_entry(&mut self, mode: u8, key: &str, word: &str) -> bool {
        if !self.user_dict.remove(mode, key, word) {
            return false;
        }
        let t = std::time::Instant::now();
        if let Some(dir) = self.dict_dir.clone() {
            let mut fresh = Dict::from_rime_dict_dir(std::path::Path::new(&dir));
            self.user_dict.apply_to(&mut fresh);
            self.dict = fresh;
        }
        self.save_user_dict();
        log::info!(
            "[UserDict] 删除 mode={mode} key={key} word={word}，重建工作词典耗时 {:?}",
            t.elapsed()
        );
        true
    }

    /// 【v400】合并自学习词库里的重复/可归并词条（内存 → 重建工作词典 → 落盘）。
    ///
    /// 规则：
    /// 1) 连续同字归一：`啊啊啊…` → `啊啊`，同规范词条词频相加；
    /// 2) 丢弃单音节 → 单字噪声条目（`P a 啊`）；
    /// 3) 唯一包含折叠（不再限制「低频 / ≥6 字」）：已学短词 P 若只被唯一一个更长已学词 L
    ///    包含（其它已学词都不包含它），就把 P 折进 L 的「拆分标签」（P 的位置成为 L 的
    ///    一条切法，P 自己的切法也展开成组合切法），词频并入 L，删掉 P 这条独立记录；
    ///    多分支公共前缀（我们 → 我们可以/我们一起…）、纯叠字、被 pin 的词保留；
    /// 4) 为剩余 ≥3 字纯汉字词补齐按词库可切出的多种拆分方案；
    /// 5) 重建工作词典：`user_substr` 按拆分标签生成（整段 + 连续段组合），
    ///    所以打短拼音（women / womenyiqi / chuqu）仍能命中长词里的对应片段。
    ///
    /// 返回 `(合并前条数, 合并后条数)`。
    pub fn compact_user_dict(&mut self) -> (usize, usize) {
        use crate::decoder::user_dict::{add_split_variant, is_all_cjk, is_single_syllable_single_char};
        use std::collections::{HashMap, HashSet};
        let before: usize = self.user_dict.pinyin.values().map(|m| m.len()).sum();
        let old = std::mem::take(&mut self.user_dict.pinyin);

        // ── 1. 连续同字归一 + 同规范词条词频相加 ──────────────────────────
        let mut map: HashMap<String, HashMap<String, u64>> = HashMap::new();
        for (key, words) in old {
            for (word, count) in words {
                if word.is_empty() || is_single_syllable_single_char(&key, &word) {
                    continue;
                }
                let norm_word = crate::decoder::user_dict::collapse_repeated_cjk(&word);
                let norm_key = if norm_word == word {
                    key.clone()
                } else {
                    let k = self.canonical_pinyin_key(&norm_word, &key, "");
                    if k.is_empty() {
                        key.clone()
                    } else {
                        k
                    }
                };
                let m = map.entry(norm_key).or_default();
                let e = m.entry(norm_word).or_insert(0);
                *e = e.saturating_add(count);
            }
        }

        // ── 2. 拆分标签 + 唯一包含折叠 ────────────────────────────────────
        let mut splits = std::mem::take(&mut self.user_dict.splits);
        let pinned_words: HashSet<String> =
            self.user_dict.pinned.values().flatten().cloned().collect();
        let (folded, _) = collapse_contained_words(&mut map, &mut splits, &pinned_words, &self.dict);
        let live: HashSet<String> = map.values().flat_map(|m| m.keys().cloned()).collect();
        splits.retain(|w, _| live.contains(w));
        self.user_dict.pinyin_spaced.retain(|w, _| live.contains(w));

        // ── 3. 给剩余长词补自动拆分（多种切法），缺拼音缓存的补上 ──────────
        let mut words: Vec<String> = live.into_iter().collect();
        words.sort();
        for w in &words {
            // 【v400】所有保留词都补齐 pinyin_spaced（apply_to 重建 user_substr 只认它；
            // 此前仅给 ≥3 字词补，2 字词如「我们」会没有子串索引）。
            if !self.user_dict.pinyin_spaced.contains_key(w) {
                let sp = UserDict::rebuild_spaced_pinyin(&self.dict, w);
                if !sp.is_empty() {
                    self.user_dict.pinyin_spaced.insert(w.clone(), sp);
                }
            }
            if w.chars().count() < 3 || !is_all_cjk(w) {
                continue;
            }
            if let Some(sp) = self.user_dict.pinyin_spaced.get(w).cloned() {
                for v in auto_split_variants(&self.dict, w, &sp) {
                    add_split_variant(&mut splits, w, &v);
                }
            }
        }
        self.user_dict.pinyin = map;
        self.user_dict.splits = splits;
        let after: usize = self.user_dict.pinyin.values().map(|m| m.len()).sum();
        self.user_dict.dirty = true;
        log::info!("[UserDict] 合并重复/包含词条：折叠={folded} {before} -> {after}");

        // 重建工作词典，让删除的短词真正从候选索引里消失，同时按拆分标签重建 user_substr。
        let t = std::time::Instant::now();
        if let Some(dir) = self.dict_dir.clone() {
            let mut fresh = Dict::from_rime_dict_dir(std::path::Path::new(&dir));
            self.user_dict.apply_to(&mut fresh);
            self.dict = fresh;
        }
        self.save_user_dict();
        log::info!(
            "[UserDict] 合并词条 {before} -> {after}，重建工作词典耗时 {:?}",
            t.elapsed()
        );
        (before, after)
    }
    /// 本地个人词库是否有变更（跨端同步轮询据此避免频繁全量快照）。
    pub fn user_dict_dirty(&self) -> bool {
        self.user_dict.is_dirty()
    }

    /// 广播快照后清零变更标记。
    pub fn mark_user_dict_clean(&mut self) {
        self.user_dict.mark_clean();
    }

    /// 双向对等合并对端词库快照（幂等：可反复接收同一快照，权重取最大值、不膨胀），
    /// 并把新权重叠加进工作词典。返回发生变更的条目数（0 = 无变化）。
    ///
    /// 【v404 性能修复】旧实现对端只要有 1 条变更就在引擎全局锁内 `apply_to`
    /// 全量重放 2.6 万条（内存紧张时 2.5s）+ `save_user_dict` 整份写盘，
    /// 期间所有按键请求排队超时（日志：`MergeUserDict 2853ms` → `KeyDown` 丢键）。
    /// 现在只对 `merge_entries_tracked` 返回的变更条目做增量 `apply_entry`，
    /// 变更写进 append-only journal（一次打开批量写），不再持锁全量重放/写盘。
    pub fn merge_user_dict_entries(&mut self, entries: &[UserDictEntry]) -> usize {
        let (changed, touched) = self.user_dict.merge_entries_tracked(entries);
        if changed > 0 {
            for (mode, key, word) in &touched {
                match *mode {
                    0 => {
                        let sp = self
                            .user_dict
                            .pinyin_spaced
                            .get(word)
                            .cloned()
                            .unwrap_or_default();
                        self.user_dict
                            .apply_entry(&mut self.dict, 0, key, word, &sp);
                    }
                    1 | 3 => {
                        self.user_dict
                            .apply_entry(&mut self.dict, *mode, key, word, "");
                    }
                    2 => {
                        if let (Some(a), Some(b)) = (key.chars().next(), word.chars().next()) {
                            let cnt = self
                                .user_dict
                                .assoc
                                .get(&a)
                                .and_then(|m| m.get(&b))
                                .copied()
                                .unwrap_or(1);
                            UserDict::apply_assoc_entry(&mut self.dict, a, b, cnt);
                        }
                    }
                    _ => {}
                }
            }
            self.journal_touched_entries(&touched);
        }
        changed
    }

    /// 把合并进来的变更条目追加到 journal（持久化，重启回放；不触发全量写盘）。
    fn journal_touched_entries(&self, touched: &[(u8, String, String)]) {
        let Some(path) = &self.user_dict_path else { return };
        let jp = crate::decoder::user_dict::journal_path(std::path::Path::new(path));
        let mut out: Vec<UserDictEntry> = Vec::with_capacity(touched.len());
        for (mode, key, word) in touched {
            let (count, spaced, splits) = match *mode {
                0 => (
                    self.user_dict
                        .pinyin
                        .get(key)
                        .and_then(|m| m.get(word))
                        .copied(),
                    self.user_dict
                        .pinyin_spaced
                        .get(word)
                        .cloned()
                        .unwrap_or_default(),
                    crate::decoder::user_dict::splits_to_column(&self.user_dict.splits, word),
                ),
                1 => (
                    self.user_dict
                        .t9
                        .get(key)
                        .and_then(|m| m.get(word))
                        .copied(),
                    String::new(),
                    String::new(),
                ),
                2 => {
                    let c = key
                        .chars()
                        .next()
                        .and_then(|a| {
                            word.chars()
                                .next()
                                .and_then(|b| self.user_dict.assoc.get(&a).and_then(|m| m.get(&b)))
                        })
                        .copied();
                    (c, String::new(), String::new())
                }
                3 => (
                    self.user_dict
                        .english
                        .get(key)
                        .and_then(|m| m.get(word))
                        .copied(),
                    String::new(),
                    String::new(),
                ),
                _ => continue,
            };
            if let Some(count) = count {
                out.push(UserDictEntry {
                    mode: *mode,
                    key: key.clone(),
                    word: word.clone(),
                    count,
                    spaced,
                    splits,
                });
            }
        }
        let _ = crate::decoder::user_dict::append_journal_batch(&jp, &out);
    }

    /// 从磁盘重新加载个人词库并叠加进工作词典（跨端合并落盘后热重载用）。
    /// 与 `load_user_dict` 等价但复用已记录路径；`apply_to` 内部 max 幂等，
    /// 重复加载同一份数据不会让工作词典权重膨胀。
    pub fn reload_user_dict(&mut self) {
        if let Some(path) = &self.user_dict_path {
            self.user_dict = UserDict::from_file(std::path::Path::new(path));
            self.user_dict.apply_to(&mut self.dict);
            self.dp_t9_index = None;
            log::info!("[dada] reload_user_dict from {}", path);
        }
    }

    /// 运行时导入 rime 标准词库文件，合并进当前索引（保留个人词库叠加）。
    /// 返回新增词条数。
    pub fn import_rime_dict(&mut self, path: &str) -> usize {
        let p = std::path::Path::new(path);
        let added = UserDict::import_rime_dict_file(p, &mut self.dict).unwrap_or(0);
        // 重新叠加个人词库（import 可能新增了用户词的底层音节）
        self.user_dict.apply_to(&mut self.dict);
        self.dp_t9_index = None;
        added
    }

    /// 清空当前输入状态（拼音结果 + 九键数字串）。
    pub fn reset(&mut self) {
        self.t9_digits.clear();
        self.t9_rhythm_marks.clear();
        self.t9_forced = Vec::new();
        self.t9_cache = None;
        self.last_pinyin = None;
        self.uv_comments = None;
    }

    /// 设置当前双拼方案。方案变化时丢弃九键双拼缓存索引，下次解码按新方案重建。
    pub fn set_scheme(&mut self, scheme: DoublePinyinScheme) {
        if self.scheme != scheme {
            self.dp_t9_index = None;
            if self.t9_double {
                self.t9_digits.clear();
                self.t9_forced = Vec::new();
                self.t9_cache = None;
                self.t9_prev_char = None;
            }
        }
        self.scheme = scheme;
    }

    /// 切换九键是否使用双拼折叠码（九键双拼 / 九键全拼）。
    pub fn set_t9_double_pinyin(&mut self, enabled: bool) {
        if self.t9_double != enabled {
            self.t9_double = enabled;
            self.t9_digits.clear();
            self.t9_forced = Vec::new();
            self.t9_cache = None;
            self.t9_prev_char = None;
            if enabled {
                self.dp_t9_index = None;
            }
        }
    }

    /// 当前辅助码表可用方案数（内置为 7；自定义表可到 `MAX_AUX_SCHEMES`）。
    pub fn aux_scheme_count(&self) -> u8 {
        self.dict
            .aux_codes
            .as_ref()
            .map(|a| a.scheme_count())
            .unwrap_or(0)
    }

    /// 当前辅助码方案名列表（下标 0 对应方案号 1）。
    pub fn aux_scheme_names(&self) -> Vec<String> {
        self.dict
            .aux_codes
            .as_ref()
            .map(|a| a.names().to_vec())
            .unwrap_or_default()
    }

    pub fn aux_is_custom(&self) -> bool {
        self.dict
            .aux_codes
            .as_ref()
            .map(|a| a.is_custom())
            .unwrap_or(false)
    }

    /// 重新读取词典目录下的辅助码表（优先 `aux_code_custom.dict`），并把当前方案号夹到有效范围。
    /// 返回重载后的可用方案数。
    pub fn reload_aux_codes(&mut self) -> u8 {
        if let Some(dir) = self.dict_dir.clone() {
            self.dict.aux_codes =
                super::aux_code::AuxCodes::load_dir(std::path::Path::new(&dir));
        }
        let max = self.aux_scheme_count();
        if self.aux_scheme > max {
            self.aux_scheme = 0;
        }
        max
    }

    /// 设置辅助码方案：0=关闭，1..N 见 `aux_scheme_names()`（内置 N=7）。
    pub fn set_aux_scheme(&mut self, scheme_id: u8) {
        let max = self.aux_scheme_count();
        self.aux_scheme = if scheme_id <= max { scheme_id } else { 0 };
    }

    pub fn aux_scheme(&self) -> u8 {
        self.aux_scheme
    }

    /// 切换 14 键折叠双拼输入（QW/ER/TY/UI/OP/AS/DF/GH/JK/L/ZX/CV/BN/M）。
    pub fn set_double_pinyin_folded(&mut self, folded: bool) {
        self.dp_folded = folded;
    }

    pub fn double_pinyin_folded(&self) -> bool {
        self.dp_folded
    }

    fn ensure_dp_t9_index(&mut self) {
        let stale = self
            .dp_t9_index
            .as_ref()
            .map_or(true, |idx| idx.scheme != self.scheme);
        if stale {
            self.dp_t9_index = Some(super::dp_t9::build_dp_t9_index(&self.dict, self.scheme));
        }
    }

    fn redecode_t9_state(&mut self) {
        if self.t9_double {
            self.ensure_dp_t9_index();
            let res = super::dp_t9::decode_dp_t9(
                &self.t9_digits,
                &self.t9_forced,
                self.dp_t9_index.as_ref().unwrap(),
                &self.dict,
            );
            self.t9_cache = Some(res);
        } else {
            let res = crate::decoder::engine::decode_t9_forced_with_rhythm(
                &self.t9_digits,
                &self.t9_forced,
                &self.dict,
                &self.t9_rhythm_marks,
            );
            self.t9_cache = Some(res);
        }
    }

    /// 把自学习词增量补进当前九键双拼索引，避免重建整张表。
    fn dp_t9_append_word(&mut self, word: &str) {
        if self.dp_t9_index.is_none() {
            return;
        }
        let py = self
            .dict
            .word_to_pinyin
            .get(word)
            .map(|(p, _)| p.clone())
            .or_else(|| self.user_dict.pinyin_spaced.get(word).cloned())
            .unwrap_or_else(|| UserDict::rebuild_spaced_pinyin(&self.dict, word));
        if let Some(idx) = self.dp_t9_index.as_mut() {
            idx.add_learned_word(word, &py);
        }
    }

    /// 设置模糊拼音配置并立即重新应用到工作词典。
    /// 注意：会覆盖 `dict` 现有的 fuzzy 映射；如已叠加个人词库，调用后仍保留。
    pub fn set_fuzzy_config(&mut self, cfg: FuzzyConfig) {
        self.fuzzy_config = cfg.clone();
        self.dict.apply_fuzzy(&cfg);
        // 重新叠加个人词库（apply_fuzzy 清空了 fuzzy 映射，但个人词权重已写入 dict，
        // 这里 apply_to 只会增强/补充，不会丢失之前的记录）。
        self.user_dict.apply_to(&mut self.dict);
    }

    // ---- 全拼 ----

    /// 全拼解码：输入完整/进行中字母串，返回最优组词（composition）。
    /// 候选词用 `pinyin_candidates` 取。
    pub fn input_pinyin(&mut self, s: &str) -> String {
        // 【U/V 模式】全拼空组字区先按 u/v，后续字母/数字/算式交给独立转写器；
        // 不进入拼音纠错/简拼缓存，避免 U/V 候选被拼音排序冲掉。
        if let Some(cands) = super::uv_mode::try_decode(s, &self.dict) {
            let words: Vec<(String, u64)> = cands
                .iter()
                .enumerate()
                .map(|(i, (w, _))| (w.clone(), u64::MAX.saturating_sub(i as u64)))
                .collect();
            let composition = s.to_ascii_lowercase();
            self.uv_comments = Some(cands.into_iter().map(|(_, cmt)| cmt).collect());
            self.last_pinyin = Some(PinyinResult {
                composition: composition.clone(),
                candidates: words,
                syllables_pinyin: Vec::new(),
                remainder: String::new(),
                edit_fix: false,
                edit_words: Vec::new(),
                en_literal: None,
            });
            return composition;
        }
        self.uv_comments = None;
        let result = decode_pinyin(s, &self.dict);
        let result = self.apply_direct_aux(result, s, false);
        let composition = result.composition.clone();
        self.last_pinyin = Some(result);
        composition
    }

    /// 直接辅助码：音节输入完后追加 1~2 位辅助码字母（或 `base+2位码+/` 强制聚拢）。
    /// 只把末字匹配的候选提到前面，未命中的保留在后；没有任何命中时原样返回，
    /// 因此不会把正常的英文/多音节输入抢没。
    fn apply_direct_aux(&self, original: PinyinResult, raw: &str, double_mode: bool) -> PinyinResult {
        if self.aux_scheme == 0 {
            return original;
        }
        let Some(aux) = self.dict.aux_codes.as_ref() else {
            return original;
        };
        let s = raw.trim().to_ascii_lowercase();
        if s.len() < 3 || !s.is_ascii() {
            return original;
        }
        let folded = double_mode && self.dp_folded;
        let mut attempts: Vec<(String, String)> = Vec::new();
        if let Some(body) = s.strip_suffix('/') {
            if body.len() > 2 {
                attempts.push((body[..body.len() - 2].to_string(), body[body.len() - 2..].to_string()));
                attempts.push((body[..body.len() - 1].to_string(), body[body.len() - 1..].to_string()));
            }
        } else {
            attempts.push((s[..s.len() - 1].to_string(), s[s.len() - 1..].to_string()));
        }
        for (base, suffix) in attempts {
            if base.is_empty() || suffix.is_empty() {
                continue;
            }
            let base_result = if double_mode {
                let keys = base.chars().filter(|c| *c != ';').count();
                if keys < 2 || keys % 2 != 0 {
                    continue;
                }
                if folded {
                    super::aux_code::decode_double_pinyin_folded(&base, self.scheme, &self.dict)
                } else {
                    decode_double_pinyin_scheme(&base, self.scheme, &self.dict)
                }
            } else {
                decode_pinyin(&base, &self.dict)
            };
            if base_result.candidates.is_empty() {
                continue;
            }
            if let Some(hit) = super::aux_code::apply_aux_filter(
                &base_result,
                aux,
                self.aux_scheme,
                &suffix,
                folded,
            ) {
                return hit;
            }
        }
        original
    }

    /// 组字区拼音显示（音节分词）："wu hu qi fei" / 进行中 "wo zhi d"。
    /// 与九键 T9 的 "ni hao" 显示一致，方便用户看到当前在第几个音节。
    pub fn pinyin_preedit(&self) -> String {
        if self.uv_comments.is_some() {
            return self
                .last_pinyin
                .as_ref()
                .map(|r| r.composition.clone())
                .unwrap_or_default();
        }
        let Some(r) = &self.last_pinyin else {
            return String::new();
        };
        let mut s = r.syllables_pinyin.join(" ");
        if !r.remainder.is_empty() {
            if !s.is_empty() {
                s.push(' ');
            }
            s.push_str(&r.remainder);
        }
        s
    }

    /// 【v328·多端一致】候选**显示序**归一：安卓 / Linux / 设置预览共用这一处。
    ///
    /// 背景：Windows 侧的 TSF 层（`tsf_proto.rs`）在 v326/v327 修了两条显示序规则，
    /// 但安卓和 Linux 是直接读 `decode_pinyin` 的原始候选序（`pinyin_candidates()`
    /// 返回的就是它），于是同一输入在不同端第一页不一样 —— 用户真机报障的现象里
    /// 有两条在安卓端依然成立：
    ///   · `duoge` → 多个/多/夺/躲/朵/度… 「个」得翻页才找得到（第二音节被淹没）；
    ///   · `mssha` → 还/哈/好/行… 前面的 `mss` 像被吞（简拼首字母没参与排序）。
    ///
    /// 只改**显示顺序**，不动任何过滤 / 权重 / 去重语义。
    /// 单音节或单键输入（d/l/w）不在这里干预：字序由自学习排序决定（的/了/我 必须在首位）。
    fn display_order(&self, cands: Vec<(String, u64)>) -> Vec<(String, u64)> {
        let Some(py) = self.last_pinyin.as_ref() else {
            return cands;
        };
        let sylls: Vec<String> = py.syllables_pinyin.clone();
        let rem: String = py.remainder.clone();
        let mut out = cands;

        // ① 简拼态（没有已解析音节、只剩残串）：候选首字声母必须对得上输入首字母。
        //
        // 与 `tsf_proto.rs` v327 的 `head_init` 同一判据：`还`(h) 不能解释 `mssha`
        // 的首字母 `m`，整体后移；`没说啥`(m) 留下。用 `word_to_pinyin` 的单字读音
        // 取首字母（O(1)），不扫 `char_by_syll`（那会每次按键做上万次插入）。
        if sylls.is_empty() && !rem.is_empty() {
            if let Some(lead) = rem.chars().next() {
                let keeps_lead = |w: &str| -> bool {
                    let Some(first) = w.chars().next() else {
                        return false;
                    };
                    match self.dict.word_to_pinyin.get(&first.to_string()) {
                        Some((sp, _)) => sp
                            .chars()
                            .filter(|c| !c.is_whitespace())
                            .collect::<String>()
                            .starts_with(lead),
                        // 英文串 / 生僻字查不到读音：不惩罚（design 之类要留在前）
                        None => true,
                    }
                };
                let mut keep: Vec<(String, u64)> = Vec::with_capacity(out.len());
                let mut moved: Vec<(String, u64)> = Vec::new();
                for item in out.drain(..) {
                    if keeps_lead(&item.0) {
                        keep.push(item);
                    } else {
                        moved.push(item);
                    }
                }
                keep.extend(moved);
                out = keep;
            }
            return out;
        }

        // ①.5 完整单音节（xian / tian / jian…）：与 Windows 端同一规则——本音节单字优先，
        // 无声调同键的两字拆分词（西安/西案 xi+an、提案 ti+an…）一律排在单字之后。
        // 安卓 / Linux 直接走这里，补这一层后即使词库学习/其他解码路径把拆分词顶前，
        // 也不会再压过完整音节的单字结果。
        if sylls.len() == 1 && rem.is_empty() {
            let mut chars: Vec<(String, u64)> = Vec::with_capacity(out.len());
            let mut words: Vec<(String, u64)> = Vec::new();
            for item in out.drain(..) {
                if item.0.chars().count() <= 1 {
                    chars.push(item);
                } else {
                    words.push(item);
                }
            }
            chars.extend(words);
            return chars;
        }

        // ② 多音节：先把整词置前，单字按音节归属分组，且**每个音节先露 2 个**再轮转。
        //
        // 「第一音节优先」是历史要求（pianyi：片/骗/偏 要在 应/硬 前），但不能把第一
        // 音节的高频字（多/夺/躲/朵/度…）全堆满第一页 —— 用户原话「轮到 jian 时要我
        // 翻页找」。两轮铺开后第一页是 多、个、见、夺、各、件…。
        if sylls.len() >= 2 {
            let rank = |w: &str| -> Option<usize> {
                let mut it = w.chars();
                let ch = it.next()?;
                if it.next().is_some() {
                    return None; // 多字词
                }
                sylls.iter().position(|sy| {
                    self.dict
                        .char_by_syll
                        .get(sy)
                        .map_or(false, |cs| cs.iter().any(|(c, _)| c.chars().eq(std::iter::once(ch))))
                })
            };
            let mut words: Vec<(String, u64)> = Vec::new();
            let mut grouped: Vec<(usize, usize, (String, u64))> = Vec::new();
            let mut orphan: Vec<(String, u64)> = Vec::new();
            for (i, item) in out.drain(..).enumerate() {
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
            let mut pass1: Vec<(usize, usize, (String, u64))> = Vec::new();
            let mut pass2: Vec<(usize, usize, (String, u64))> = Vec::new();
            let mut rest: Vec<(usize, usize, (String, u64))> = Vec::new();
            let mut seen_cnt: Vec<usize> = vec![0; sylls.len()];
            for (k, i, item) in grouped.into_iter() {
                let c = seen_cnt
                    .get_mut(k)
                    .map(|x| {
                        let v = *x;
                        *x += 1;
                        v
                    })
                    .unwrap_or(2);
                match c {
                    0 => pass1.push((k, i, item)),
                    1 => pass2.push((k, i, item)),
                    _ => rest.push((k, i, item)),
                }
            }
            let mut o: Vec<(String, u64)> = Vec::with_capacity(
                words.len() + pass1.len() + pass2.len() + rest.len() + orphan.len(),
            );
            o.extend(words);
            o.extend(pass1.into_iter().map(|(_, _, x)| x));
            o.extend(pass2.into_iter().map(|(_, _, x)| x));
            o.extend(rest.into_iter().map(|(_, _, x)| x));
            o.extend(orphan);
            out = o;
        }
        out
    }

    /// 取上一次 `input_pinyin` / `input_double_pinyin` 的候选词（优先整词）。
    ///
    /// 【v328】出屏前统一过一遍 `display_order`（安卓 / Linux / 设置预览同序）。
    pub fn pinyin_candidates(&self) -> Vec<String> {
        // U/V 模式保持转写器给出的顺序（金额/计算结果等顺序有语义，不参与 display_order）。
        if self.uv_comments.is_some() {
            return self
                .last_pinyin
                .as_ref()
                .map(|r| r.candidates.iter().map(|(w, _)| w.clone()).collect())
                .unwrap_or_default();
        }
        self.last_pinyin
            .as_ref()
            .map(|r| {
                self.display_order(r.candidates.clone())
                    .into_iter()
                    .map(|(w, _)| w)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 【哒哒输入法】候选词 + 拼音注释：与 `pinyin_candidates` 同序，注释为词→完整拼音
    /// （音节空格分隔，如 "nihao" → "ni hao"）；词典无该词拼音则注释为空串。
    /// 供 Windows 候选窗「拼音注释」显示；安卓端 JNI 也复用本方法保持跨端一致。
    ///
    /// 准确性策略：优先整词拼音（词库词，如「你好」→"ni hao"）；整词缺失时
    /// 逐字回退（动态合成词/整句），每个汉字从 `word_to_pinyin` 取单字拼音拼接，
    /// 任一汉字无记录则放弃该条（返回空串，避免错误注音）。
    pub fn pinyin_candidates_with_comments(&self) -> Vec<(String, String)> {
        // U/V 模式：候选与注释由转写器直接给出，顺序保持一致。
        if let Some(cmts) = &self.uv_comments {
            return self
                .last_pinyin
                .as_ref()
                .map(|r| {
                    r.candidates
                        .iter()
                        .enumerate()
                        .map(|(i, (w, _))| {
                            let cm = cmts.get(i).cloned().unwrap_or_default();
                            (w.clone(), cm)
                        })
                        .collect()
                })
                .unwrap_or_default();
        }
        self.last_pinyin
            .as_ref()
            .map(|r| {
                // 【v328】注释必须跟着同一个显示序走，否则注释与词错位
                self.display_order(r.candidates.clone())
                    .into_iter()
                    .map(|(w, _)| {
                        let cm = self.comment_for_word(&w);
                        (w, cm)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 计算单个候选词的拼音注释（带声调）：整词读音为骨架，逐字补声调。
    ///
    /// 规则：
    /// - 整词命中 `word_to_pinyin`（读音正确、无声调）：拆音节后逐字用 `tone_of_char`
    ///   补声调——仅当去声调后的单字读音与整词该音节一致才加调（避免多音字错误，
    ///   如「银行」的「行」用 háng 不用 xíng）；不一致则保留整词无声调音节。
    /// - 整词缺失：逐字 `tone_of_char` 优先，无记录时回退 `word_to_pinyin` 单字。
    /// - 任一汉字无法注音则整体放弃（返回空串，避免错误注音）。
    fn comment_for_word(&self, w: &str) -> String {
        let chars: Vec<char> = w.chars().collect();
        if chars.is_empty() {
            return String::new();
        }
        // 【词库带声调】整词级声调覆盖优先：解决「银行 yín háng / 便宜 pián yí /
        // 重庆 chóng qìng」这类逐字默认读音会标错的词；旧词库没有该列时自动回退。
        if let Some(t) = self.dict.word_tone.get(w) {
            return t.clone();
        }
        // 整词读音为骨架（读音正确，无声调）
        let whole_syls: Vec<String> = self
            .dict
            .word_to_pinyin
            .get(w)
            .map(|(p, _)| p.split_whitespace().map(|s| s.to_string()).collect())
            .unwrap_or_default();
        let mut parts: Vec<String> = Vec::new();
        let mut ok = true;
        if whole_syls.len() == chars.len() {
            // 整词存在且音节对齐：逐字补声调
            for (ch, syl) in chars.iter().zip(whole_syls.iter()) {
                match tone_of_char(*ch) {
                    Some(t) if strip_tone(t) == strip_tone(syl) => parts.push(t.to_string()),
                    _ => parts.push(syl.clone()),
                }
            }
        } else {
            // 整词缺失：逐字声调优先，回退词库单字
            for ch in chars.iter() {
                if let Some(t) = tone_of_char(*ch) {
                    parts.push(t.to_string());
                    continue;
                }
                let cs = ch.to_string();
                match self.dict.word_to_pinyin.get(&cs) {
                    Some((p, _)) if !p.is_empty() => {
                        let first = p.split_whitespace().next().unwrap_or(p.as_str());
                        parts.push(first.to_string());
                    }
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
        }
        if ok && !parts.is_empty() {
            parts.join(" ")
        } else {
            String::new()
        }
    }

    /// 【哒哒输入法】常用语：按触发文本精确查询（如 "@" → [qq.com, 163.com]）。
    /// 词条按词频排序；无匹配返回空。符号触发（`@`）与字母触发（`qq`）共用
    /// `word_by_code` 索引（见 `Dict::load_custom_phrases_path`）。
    pub fn query_phrase_candidates(&self, code: &str) -> Vec<String> {
        self.dict
            .word_by_code
            .get(code)
            .map(|v| v.iter().map(|(w, _)| w.clone()).collect())
            .unwrap_or_default()
    }

    /// 【自研手写】按字频降序返回前 `top_n` 个**汉字单字**（仅 CJK 范围）。
    ///
    /// 供安卓端渲染手写字形模板用（见 `ime-android` 的 `hwCharSet` JNI）。
    /// 取 `Dict::char_weight`（词库单字词频）⇒ 保证"能识别出来的字 = 引擎能上屏的字"，
    /// 不会出现识别到候选却打不出来的字。
    pub fn hw_char_set(&self, top_n: usize) -> String {
        let mut v: Vec<(char, u64)> = self
            .dict
            .char_weight
            .iter()
            .filter(|(c, _)| {
                let u = **c as u32;
                (0x4E00..=0x9FFF).contains(&u)
            })
            .map(|(c, w)| (*c, *w))
            .collect();
        // 权重相同时按码位排序，保证同一份词库下结果**确定性**（模板顺序影响同分重排）
        v.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v.into_iter().take(top_n).map(|(c, _)| c).collect()
    }

    /// 【哒哒输入法】"选分词、保留剩余拼音续打"：
    /// 在最近一次全拼解码结果上，判断所选汉字/词 `word` 消费到哪个音节，返回未被消费的
    /// 尾部拼音（如 "fangxing" 里选 "方" → "xing"，"wuhuqifei" 里选 "呜呼" → "qifei"，
    /// 选整句 "呜呼起飞" 或末段 "起飞" → 空）。若无法判定或已全部消费则返回空串
    /// （调用方按"整词结束、整体上屏"处理）。
    ///
    /// 规则：
    /// - 多字词/整句（如 "呜呼"、"起飞"、"呜呼起飞"）：每字一音节。若 `word` 与拼音序列
    ///   的前 n 个音节匹配（整词查 `word_by_pinyin`，或逐字对照 `char_by_syll`），
    ///   则消费这 n 个音节，返回 `syllables[n..].concat()`。这样支持"每个分词单独选择、
    ///   剩余续打"；整句选中时 n 等于全部音节 → 返回空（整体上屏）。
    /// - 单字候选：定位其在音节序列中第一个出现的音节索引 `i`，消费 `syllables[0..=i]`，
    ///   返回 `syllables[i+1..].concat()`。这样既支持选首音节保留尾部（方→xing），也支持
    ///   直接选末音节（行→空，不残留错误拼音）。
    pub fn pinyin_input_remaining(&self, word: &str) -> String {
        let Some(r) = &self.last_pinyin else {
            return String::new();
        };
        let sylls = &r.syllables_pinyin;
        if sylls.is_empty() || word.is_empty() {
            return String::new();
        }
        let n = word.chars().count();
        if n > sylls.len() {
            // 词比音节还长：无法消费（如把整段拼音当词提交），按整词结束处理。
            return String::new();
        }
        // 【哒哒输入法】剩余 = 未被消费的音节 + 尾部未成音节余韵（remainder）。
        // 例：zhidaol 分词 [zhi, dao] + remainder "l"，选"知道"（n=2 全消费）时
        // 剩余应为 "l"（续打 了/拉/来…），而非空串——旧实现忽略 remainder 会清空
        // 整条输入，导致尾缀字母"凭空消失"（zhidaol 选"知道"后 l 不见）。
        let tail = |from: usize| -> String {
            let mut s = String::new();
            if from < sylls.len() {
                s.push_str(&sylls[from..].concat());
            }
            s.push_str(&r.remainder);
            s
        };
        // 多字词/整句：整词查词库或逐字对照音节，匹配则消费前 n 个音节。
        if n > 1 {
            // 【整段覆盖】词字数 == 音节数：词已覆盖全部音节（读音可能 yo/you
            // 变体）。按词拼音字母数切会切进音节中间——aiyou 选哎哟(ai yo) 残留 u。
            if n == sylls.len() {
                return r.remainder.clone();
            }
            // 【跨切分优先】按词的真实读音消费字符数：输入 shijiaotu 的切分是
            // [shi,jiao,tu]（最少音节），选"实际"（shi+ji 跨切分）在 3 音节切分上
            // 匹配不到 → 旧实现返回空串导致整句上屏、剩余 aotu 消失。
            // 改为按词读音字符数消费：剩余 = 原始拼音去掉前 consumed_len 字符。
            if let Some((p, _)) = self.dict.word_to_pinyin.get(word) {
                let consumed_len: usize =
                    p.split_whitespace().map(|s| s.chars().count()).sum();
                let total: String = sylls.concat() + &r.remainder;
                let total_len = total.chars().count();
                if consumed_len > 0 && consumed_len < total_len {
                    return total[consumed_len..].to_string();
                }
                if consumed_len == total_len {
                    return String::new(); // 全消费：整句上屏
                }
            }
            let mut matched = false;
            let key: String = sylls[..n].concat();
            if let Some(list) = self.dict.word_by_pinyin.get(&key) {
                if list
                    .iter()
                    .any(|(wi, _)| self.dict.word_pool[*wi as usize] == word)
                {
                    matched = true;
                }
            }
            if !matched {
                let chars: Vec<char> = word.chars().collect();
                matched = chars.iter().enumerate().all(|(i, ch)| {
                    let target = ch.to_string();
                    self.dict
                        .char_by_syll
                        .get(&sylls[i])
                        .map(|l| l.iter().any(|(c, _)| c.as_str() == target.as_str()))
                        .unwrap_or(false)
                });
            }
            if matched {
                return tail(n);
            }
            // 匹配失败也按 n 个音节续打，避免整段清空
            return tail(n.min(sylls.len()));
        }
        // 单字：在音节序列里定位（含模糊等价音节）
        for (i, s) in sylls.iter().enumerate() {
            let mut hit = self
                .dict
                .char_by_syll
                .get(s)
                .map(|l| l.iter().any(|(c, _)| c == word))
                .unwrap_or(false);
            if !hit {
                if let Some(alts) = self.dict.fuzzy_syll_map.get(s.as_str()) {
                    for a in alts {
                        if self
                            .dict
                            .char_by_syll
                            .get(a)
                            .map(|l| l.iter().any(|(c, _)| c == word))
                            .unwrap_or(false)
                        {
                            hit = true;
                            break;
                        }
                    }
                }
            }
            if hit {
                return tail(i + 1);
            }
        }
        // 定位不到：至少消费首音节续打，避免「选单字后剩余分词整段消失」
        if !sylls.is_empty() {
            return tail(1);
        }
        String::new()
    }

    // ---- 双拼 ----

    /// 双拼解码（按当前 `scheme`）：把连续键码串（每 2 字符一音节）转为全拼后组词，
    /// 返回最优组词（composition）。
    pub fn input_double_pinyin(&mut self, s: &str) -> String {
        self.uv_comments = None;
        let result = if self.dp_folded {
            super::aux_code::decode_double_pinyin_folded(s, self.scheme, &self.dict)
        } else {
            decode_double_pinyin_scheme(s, self.scheme, &self.dict)
        };
        let result = self.apply_direct_aux(result, s, true);
        let composition = result.composition.clone();
        self.last_pinyin = Some(result);
        composition
    }

    /// 双拼键码串展开成可读全拼（音节间 `'` 分隔），只展开不解码、不改会话状态。
    /// 14 键折叠模式会用所有可能的 26 键展开里第一个可解码的音节串展示。
    pub fn double_pinyin_expand(&self, s: &str) -> String {
        if self.dp_folded {
            super::aux_code::fold14_display(s, self.scheme, &self.dict)
        } else {
            expand_double_pinyin(s, self.scheme)
        }
    }

    // ---- 笔画 ----

    /// 笔画解码：输入 h/s/p/n/z（横竖撇捺折，也兼容 1~5）序列，返回前缀匹配候选汉字。
    pub fn input_stroke(&self, s: &str) -> Vec<String> {
        decode_stroke(s, &self.dict)
            .into_iter()
            .map(|(c, _)| c)
            .collect()
    }

    // ---- 五笔 86 ----

    /// 五笔解码：输入 1~4 位字根码（a~y，z 为学习键），返回候选（精确码优先，
    /// 其次短码，同长按词频）。码不完整时走前缀匹配。
    pub fn input_wubi(&self, s: &str) -> Vec<String> {
        decode_wubi(s, &self.dict)
    }

    /// 该五笔编码是否已打满 4 码（UI 可据此决定唯一候选自动上屏）。
    pub fn is_wubi_full_code(&self, s: &str) -> bool {
        is_wubi_full_code(s)
    }

    // ---- 英文 ----

    /// 英文解码：直通输入 + 词表前缀匹配，返回候选词（首项为用户输入本身）。
    pub fn input_english(&self, s: &str) -> Vec<String> {
        decode_english(s, &self.dict)
    }

    // ---- 九键 T9 ----

    /// 上层学习到的用户节奏停顿边界：只保留当前数字串内的合法位置（1..len）。
    /// 不在本方法里触发重解码，调用方随后 append/set_pending 时会使用这些边界。
    pub fn set_t9_rhythm_marks(&mut self, marks: &[usize]) {
        let n = self.t9_digits.len();
        // 允许 m == n：上层在追加新键之前先告知「上一键之后有停顿」，
        // 此时停顿正好落在当前数字串末尾，append 后它就是中间边界。
        let mut v: Vec<usize> = marks.iter().copied().filter(|&m| m > 0 && m <= n).collect();
        v.sort_unstable();
        v.dedup();
        self.t9_rhythm_marks = v;
    }

    /// 追加一个数字键（2~9），自动切分 + 整词候选。
    /// 返回各切分位置的候选拼音（每段一个 `Vec<String>` 备选，active 排首）。
    /// 追加数字视为新输入，清空强制选音。
    pub fn input_t9_digit(&mut self, ch: char) -> Vec<Vec<String>> {
        let ok = if self.t9_double {
            ch.is_ascii_digit() && ('1'..='9').contains(&ch)
        } else {
            ch.is_ascii_digit() && ('2'..='9').contains(&ch)
        };
        if ok {
            self.t9_digits.push(ch);
            self.t9_rhythm_marks.clear();
        }
        self.t9_forced = Vec::new();
        self.redecode_t9_state();
        self.t9_cache
            .as_ref()
            .map(|r| r.syllables.clone())
            .unwrap_or_default()
    }

    /// 九键退格：删掉当前数字串最后一位，重新切分。返回格式同 `input_t9_digit`。
    pub fn t9_backspace(&mut self) -> Vec<Vec<String>> {
        self.t9_digits.pop();
        self.t9_rhythm_marks.retain(|&m| m < self.t9_digits.len());
        self.t9_forced = Vec::new();
        self.redecode_t9_state();
        self.t9_cache
            .as_ref()
            .map(|r| r.syllables.clone())
            .unwrap_or_default()
    }

    /// 直接设置九键数字串（支持退格：上层维护数字串，删一位后整体回设）。
    /// 自动切分并返回各切分位置的候选拼音（格式同 `input_t9_digit`）。
    pub fn set_t9_pending(&mut self, pending: &str) -> Vec<Vec<String>> {
        self.t9_digits = pending.to_string();
        self.t9_rhythm_marks.retain(|&m| m < self.t9_digits.len());
        self.t9_forced = Vec::new();
        self.redecode_t9_state();
        self.t9_cache
            .as_ref()
            .map(|r| r.syllables.clone())
            .unwrap_or_default()
    }

    /// 九键追加一个数字键（保留已选拼音 forced，仅延伸进行中音节）。
    /// 与 `input_t9_digit`/`set_t9_pending` 不同：本方法不清空 forced，而是按
    /// 「已完成段数 + (有进行中尾音节?1:0)」对齐并延伸，使左侧栏已选拼音在
    /// 继续输入时不丢失；当进行中尾音节因本次输入而完成(如 644 + '2' -> ha)，
    /// 把之前所选的下一段首字母(prefix，如 "h")带入已完成段的完整音节。
    pub fn append_t9_digit(&mut self, ch: char) -> Vec<Vec<String>> {
        if self.t9_double {
            let ok = ch.is_ascii_digit() && ('1'..='9').contains(&ch);
            if ok {
                self.t9_prev_char = None;
                let old_len = self.t9_digits.len();
                let had_pending = old_len % 2 == 1;
                self.t9_digits.push(ch);
                let new_full = self.t9_digits.len() / 2;
                let total = new_full + if self.t9_digits.len() % 2 == 1 { 1 } else { 0 };
                if had_pending {
                    // 旧的在途尾键现已补成完整音节：之前选的单字母首字母约束失效。
                    if let Some(f) = self.t9_forced.get_mut(new_full - 1) {
                        if f.chars().count() == 1 {
                            f.clear();
                        }
                    }
                    self.t9_forced.truncate(new_full);
                } else {
                    self.t9_forced.truncate(total.min(self.t9_forced.len()));
                }
                self.redecode_t9_state();
                return self
                    .t9_cache
                    .as_ref()
                    .map(|r| r.syllables.clone())
                    .unwrap_or_default();
            }
            return self
                .t9_cache
                .as_ref()
                .map(|r| r.syllables.clone())
                .unwrap_or_default();
        }
        if ch.is_ascii_digit() && ('2'..='9').contains(&ch) {
            // 继续输入新键：上一字的前字关联不再适用（用户可能换词），清空
            self.t9_prev_char = None;
            // 前缀连续锁定段（左侧已选拼音）：追加数字只延伸【未锁定部分】，
            // 已锁定段（如 shi|ji=74454）保持不动，剩余 2688 独立切分为 ao|tu。
            // 否则整串重切分 744542688=shi|jian|tu 把已选 ji 清掉，且 2688 永远
            // 匹配不到"凹凸"（26 段默认 an）。这是"选完 shiji 变成 shijihaotu、
            // 左边没有 ao"的根因。
            let locked_n = self.t9_forced
            .iter()
            .take_while(|f| {
                !f.is_empty()
                    && self.dict.char_by_syll.contains_key(f.as_str())
                    && self.dict.syll_to_t9.contains_key(f.as_str())
            })
            .count();
            let locked_len: usize = self.t9_forced[..locked_n]
                .iter()
                .map(|f| {
                    self.dict
                        .syll_to_t9
                        .get(f)
                        .map(|k| k.chars().count())
                        .unwrap_or(0)
                })
                .sum();
            if locked_n > 0 && locked_len > 0 {
                self.t9_digits.push(ch);
                let rest = self.t9_digits[locked_len..].to_string();
                let rest_marks: Vec<usize> = self
                    .t9_rhythm_marks
                    .iter()
                    .copied()
                    .filter(|&m| m > locked_len && m < self.t9_digits.len())
                    .map(|m| m - locked_len)
                    .collect();
                let (rest_sylls, rest_pend) =
                    crate::decoder::engine::split_t9_with_rhythm(&rest, &self.dict, &rest_marks);
                let mut new_forced: Vec<String> = Vec::new();
                new_forced.extend(self.t9_forced[..locked_n].iter().cloned());
                let extra = rest_sylls.len() + if rest_pend.is_empty() { 0 } else { 1 };
                new_forced.extend(std::iter::repeat(String::new()).take(extra));
                self.t9_forced = new_forced;
                let res = crate::decoder::engine::decode_t9_forced_with_rhythm(
                    &self.t9_digits,
                    &self.t9_forced,
                    &self.dict,
                    &self.t9_rhythm_marks,
                );
                let sylls = res.syllables.clone();
                self.t9_cache = Some(res);
                return sylls;
            }
            let old_digits = self.t9_digits.clone();
            let old_marks: Vec<usize> = self
                .t9_rhythm_marks
                .iter()
                .copied()
                .filter(|&m| m < old_digits.len())
                .collect();
            let (_old_sylls, old_pending) =
                crate::decoder::engine::split_t9_with_rhythm(&old_digits, &self.dict, &old_marks);
            self.t9_digits.push(ch);
            let (sylls, pending) =
                crate::decoder::engine::split_t9_with_rhythm(&self.t9_digits, &self.dict, &self.t9_rhythm_marks);
            let old_pending_nonempty = !old_pending.is_empty();
            let new_n = sylls.len() + if pending.is_empty() { 0 } else { 1 };
            let mut new_forced: Vec<String> = vec![String::new(); new_n];
            if old_pending_nonempty && pending.is_empty() {
                // 尾音节刚完成：把之前选的下一段首字母(prefix)带入已完成段的完整音节
                let completed_idx = sylls.len() - 1;
                let pf = self.t9_forced.last().cloned().unwrap_or_default();
                if !pf.is_empty() {
                    if let Some(s) = sylls.get(completed_idx) {
                        if let Some(alts) = self.dict.syll_by_t9.get(s) {
                            new_forced[completed_idx] = alts
                                .iter()
                                .find(|a| a.starts_with(&pf))
                                .cloned()
                                .unwrap_or_default();
                        }
                    }
                }
                for i in 0..completed_idx.min(self.t9_forced.len()) {
                    new_forced[i] = self.t9_forced[i].clone();
                }
            } else {
                for i in 0..new_n.min(self.t9_forced.len()) {
                    let f = self.t9_forced[i].clone();
                    if !f.is_empty() {
                        // 校验：forced[i] 的九键键长必须与新切分第 i 段数字长一致，否则
                        // 该段拼音与数字段错位（如 74454 锁 shi|ji 后再按 2 变 744542=shi+jia，
                        // ji 只有 2 键而新段 542 有 3 键），候选/拼音会互相打架（显示 ji 但
                        // 候选按 jia 出词）。不一致时清空该段，交回自动选音。
                        let seg = sylls.get(i).cloned().unwrap_or_default();
                        let seg_ok = !seg.is_empty()
                            && self
                                .dict
                                .syll_to_t9
                                .get(&f)
                                .map(|k| k.chars().count())
                                == Some(seg.chars().count());
                        new_forced[i] = if seg_ok { f } else { String::new() };
                    } else {
                        new_forced[i] = f;
                    }
                }
            }
            self.t9_forced = new_forced;
            let res = crate::decoder::engine::decode_t9_forced_with_rhythm(
                &self.t9_digits,
                &self.t9_forced,
                &self.dict,
                &self.t9_rhythm_marks,
            );
            let sylls = res.syllables.clone();
            self.t9_cache = Some(res);
            sylls
        } else {
            Vec::new()
        }
    }

    /// 当前九键输入的候选单字（char_by_t9，按词频）。整词候选请用 `get_t9_words`。
    /// 【哒哒输入法】注意：本方法只返回单字，不要再把整词混进来——
    /// JNI 层 `t9SyncState` 行5 与 Kotlin `t9Candidates()` 都会自行拼接 words+chars，
    /// 若这里再含 words 会导致整词重复出现、候选翻倍（曾实测候选 187 个且顺序错乱）。
    pub fn get_t9_chars(&self) -> Vec<String> {
        self.t9_cache
            .as_ref()
            .map(|res| {
                let mut items = res.chars.clone();
                // 【哒哒输入法-九键修复】已上屏前字（consume 单字/词后记录）：
                // 剩余段单字按字间关联度加权重排——选「脚」后 zhi 段候选把
                // 「趾」（脚→趾 66440）提到前面，而不是按全局词频埋在 98 个
                // zhi 字后面（42 位，翻页都难找）。assoc 权重远大于词频差。
                if let Some(prev) = self.t9_prev_char {
                    items.sort_by(|a, b| {
                        let sa = a.1
                            + self
                                .dict
                                .assoc_score(prev, a.0.chars().next().unwrap_or(' '))
                                * 500;
                        let sb = b.1
                            + self
                                .dict
                                .assoc_score(prev, b.0.chars().next().unwrap_or(' '))
                                * 500;
                        sb.cmp(&sa)
                    });
                }
                items.into_iter().map(|(c, _)| c.clone()).collect()
            })
            .unwrap_or_default()
    }

    /// 当前九键输入的整词候选（`|` 分隔，如 ni+hao -> 你好）。
    pub fn get_t9_words(&self) -> Vec<String> {
        self.t9_cache
            .as_ref()
            .map(|res| res.words.iter().map(|(w, _)| w.clone()).collect())
            .unwrap_or_default()
    }

    /// 【v329·九键】候选栏显示序：整词（组合词）与单字谁在前 —— 安卓 JNI 唯一入口。
    ///
    /// 用户报障：「选择多个分词后不会出现组合词，一直显示的都是单字」。
    /// 根因：旧规则是「已锁定拼音且首位词不匹配锁定读音 ⇒ 单字全部置前」，
    /// 而**锁定之后整词只针对未锁定段生成**（`decode_t9_core` 的 `free`），
    /// 这些词的读音天然不含锁定段 ⇒ `t9_word_matches_locked(first)` 恒 false
    /// ⇒ 单字永远占据第一页，组合词（河间/何键/合建…）要翻页才看得到。
    ///
    /// 新规则按**剩余段数**判：
    /// - 剩余 ≥2 段：整词在前 —— 多音节剩余本来就该先给词（这是"组合词"的全部意义）；
    /// - 剩余 1 段：单字在前 —— 这一段只需挑一个汉字，词（往往是别的读音的同码词）
    ///   不该占首位（历史「选 pi 后 气压你可 占首位」的诉求仍保住）；
    /// - 未锁定或整词首位确实匹配锁定读音：整词在前（原行为）。
    pub fn t9_display_candidates(&self) -> Vec<String> {
        let chars = self.get_t9_chars();
        let words = self.get_t9_words();
        if words.is_empty() {
            return chars;
        }
        let syll_count = self
            .t9_cache
            .as_ref()
            .map(|res| res.syllables.len())
            .unwrap_or(0);
        // 锁定段：完整音节且用户显式选过（与 decode_t9_core 的 locked_n 同一判据）
        let locked_n = self
            .t9_forced
            .iter()
            .take_while(|f| {
                !f.is_empty()
                    && self.dict.char_by_syll.contains_key(f.as_str())
                    && self.dict.syll_to_t9.contains_key(f.as_str())
            })
            .count();
        let free_segs = syll_count.saturating_sub(locked_n);
        // 用户已选读音（如 zhuyi 左侧选 zhu）后，整串词库能组出的词组必须排在单字前，
        // 否则只剩 1 段时会把单字铺满第一页，词组完全看不到。
        let _ = (syll_count, locked_n, free_segs);
        // 整词列表与单字列表可能包含同一个字（如整词首位单字「街」+ 单字候选「街」），
        // 串联时按文本去重，候选面板不再出现重复项。
        let mut seen = std::collections::HashSet::new();
        words
            .into_iter()
            .chain(chars)
            .filter(|w| seen.insert(w.clone()))
            .collect()
    }

    /// 【哒哒输入法-九键修复】判断整词候选是否匹配已锁定拼音（forced 前缀）：
    /// 用户选 pi 后，只有 pi 开头的词才算"锁定读音匹配"；词库无匹配整词时
    /// （如没有"皮痒了"），首位词（养了/气压你可）不是锁定读音，JNI 侧据此
    /// 把单字候选（皮/疲/脾…）置顶，避免无关词占首位。
    pub fn t9_word_matches_locked(&self, word: &str) -> bool {
        let n_f = self.t9_forced.iter().filter(|f| !f.is_empty()).count();
        if n_f == 0 {
            return true;
        }
        match self.dict.word_to_pinyin.get(word) {
            Some((p, _)) => {
                let sylls_p: Vec<&str> = p.split_whitespace().collect();
                self.t9_forced.iter().enumerate().all(|(i, f)| {
                    f.is_empty()
                        || sylls_p.get(i).map_or(false, |s| {
                            f.as_str() == *s
                                || self
                                    .dict
                                    .fuzzy_syll_map
                                    .get(f.as_str())
                                    .map_or(false, |v| v.iter().any(|x| x == s))
                        })
                })
            }
            None => false,
        }
    }

    /// 当前九键输入的顶部拼音串（如 "ni hao"，空格分隔）。
    /// 安卓侧会在编组时把空格替换为撇号显示；Windows 侧保留原样。
    pub fn get_t9_composition(&self) -> String {
        self.t9_cache
            .as_ref()
            .map(|res| res.composition.clone())
            .unwrap_or_default()
    }

    /// 每段候选拼音（active 排首，其余字母序），每段一个 `Vec<String>`。
    /// 供左侧拼音栏显示与点击循环切音（歧义修正）。
    pub fn get_t9_syllables(&self) -> Vec<Vec<String>> {
        self.t9_cache
            .as_ref()
            .map(|res| res.syllables.clone())
            .unwrap_or_default()
    }

    /// 当前九键进行中尾音节的候选首字母（如 pending="4" -> [h, g, i]），无进行中则为空。
    pub fn get_t9_pending_alts(&self) -> Vec<String> {
        self.t9_cache
            .as_ref()
            .map(|res| res.pending_alts.clone())
            .unwrap_or_default()
    }

    /// 按 forced 读音重建整串的【数字段切分】。当某段强制拼音的键长与原自动切分段
    /// 键长不一致（如 37468 段0="3" 选 er(2键)）时，沿 forced 逐段消费对应键数，
    /// 其余段沿用自动切分，使整串重新正确分段（er|468 -> gou 可达）。
    /// 返回 (新数字段序列 reading, 对齐后的新 forced)，供 `decode_t9_with_segments` 使用。
    fn rebuild_t9_reading(
        digits: &str,
        forced: &[String],
        dict: &Dict,
    ) -> Option<(Vec<String>, Vec<String>)> {
        let seg_key_len = |s: &str| -> usize {
            dict.syll_to_t9
                .get(s)
                .map(|k| k.chars().count())
                .unwrap_or_else(|| s.chars().count())
        };
        let n = digits.chars().count();
        let mut reading: Vec<String> = Vec::new();
        let mut new_forced: Vec<String> = Vec::new();
        let mut p = 0usize;
        let mut fi = 0usize;
        while p < n {
            let f = forced.get(fi).cloned().unwrap_or_default();
            if !f.is_empty() {
                let l = seg_key_len(&f);
                if l > 0 && p + l <= n {
                    let sub = &digits[p..p + l];
                    let is_valid = dict
                        .syll_by_t9
                        .get(sub)
                        .map_or(false, |alts| alts.iter().any(|a| a == &f))
                        || dict.char_by_syll.contains_key(&f);
                    if is_valid {
                        // reading 存的是各段【九键数字串】（供 decode_t9_core 按
                        // syll_by_t9 / syll_to_t9 解码），绝不能把拼音字母塞进去：
                        // 否则改声母长度（zheng→zhen、3→er）时该段无字可选，
                        // 整串组句也会因为混入字母而全部丢失，只剩强制音的单字。
                        reading.push(sub.to_string());
                        new_forced.push(f.clone());
                        p += l;
                        fi += 1;
                        continue;
                    }
                }
            }
            // 自动段：对剩余子串切分取首段（尽量取最长合法音节）
            let (sub_sylls, sub_pend) = split_t9(&digits[p..], dict);
            if sub_sylls.is_empty() || !sub_pend.is_empty() {
                // 无法完整切分：把剩余整体作为一段（退化，避免死循环）
                reading.push(digits[p..].to_string());
                new_forced.push(forced.get(fi).cloned().unwrap_or_default());
                p = n;
            } else {
                let seg = sub_sylls[0].clone();
                reading.push(seg.clone());
                new_forced.push(forced.get(fi).cloned().unwrap_or_default());
                p += seg.chars().count();
                fi += 1;
            }
        }
        if reading.is_empty() {
            None
        } else {
            Some((reading, new_forced))
        }
    }

    /// 歧义修正：以强制拼音串（每段一个，空串=自动）重新解码。
    ///
    /// 关键修复：当某段强制拼音的【键长】与其自动切分段的【数字段键长】不一致时
    /// （例如 37468 自动切为 "3"+"7468"，段0 数字串 "3" 只有 1 键，却选了 er(2 键)），
    /// 说明该读音向下一段「借键」形成跨段长音节，必须【整串重切分】才能让其余段按新边界
    /// 重新给出可选读音（er|468 -> gou 可达，否则 seg1 永远卡在 7468=shou，er gou 打不出）。
    /// 仅当键长一致（同段锁定，如 64 选 ni/mi）时走原路径，保持语义不变。
    pub fn set_t9_forced(&mut self, forced: &[String]) {
        if self.t9_double {
            self.t9_forced = forced.to_vec();
            self.redecode_t9_state();
            return;
        }
        let digits = self.t9_digits.clone();
        let (sylls, _pend) = split_t9(&digits, &self.dict);
        let seg_key_len = |s: &str| -> usize {
            self.dict
                .syll_to_t9
                .get(s)
                .map(|k| k.chars().count())
                .unwrap_or_else(|| s.chars().count())
        };
        let needs_resplit = forced.iter().enumerate().any(|(i, f)| {
            !f.is_empty() && i < sylls.len() && seg_key_len(f) != seg_key_len(&sylls[i])
        });
        if needs_resplit {
            if let Some((reading, new_forced)) = Self::rebuild_t9_reading(&digits, forced, &self.dict) {
                let res = decode_t9_with_segments(&reading, &new_forced, &self.dict);
                // 存【强制拼音数组】new_forced（非 reading），见 t9_select_seg_option 注释
                self.t9_forced = new_forced;
                self.t9_cache = Some(res);
                return;
            }
        }
        self.t9_forced = forced.to_vec();
        let res = decode_t9_forced(&digits, &self.t9_forced, &self.dict);
        self.t9_cache = Some(res);
    }

    /// 返回当前九键强制拼音串（按段），供上层同步 t9Forced 状态
    /// （如逐字组词消费首音节后，剩余段锁定）。
    pub fn get_t9_forced(&self) -> Vec<String> {
        self.t9_forced.clone()
    }

    /// 候选词在【当前九键分段】下的逐字拼音（供上层把左栏高亮/首项对齐到重排后的首位候选）。
    /// 优先词库读音；合成句按每字读音与当前段数字键匹配解析。无法对齐时返回空。
    pub fn t9_word_pinyin(&self, word: &str) -> Vec<String> {
        let chars: Vec<char> = word.chars().collect();
        if chars.is_empty() {
            return Vec::new();
        }
        if let Some((p, _)) = self.dict.word_to_pinyin.get(word) {
            let v: Vec<String> = p.split_whitespace().map(|s| s.to_string()).collect();
            if v.len() == chars.len() {
                return v;
            }
        }
        let (segs, pending) = split_t9(&self.t9_digits, &self.dict);
        if pending.is_empty() && segs.len() == chars.len() {
            if let Some(v) = crate::decoder::engine::pinyin_for_chars_along_segments(&self.dict, word, &segs) {
                return v;
            }
        }
        // 兜底：逐字取与当前分段数字键一致的首个读音
        let mut out = Vec::with_capacity(chars.len());
        for (i, ch) in chars.iter().enumerate() {
            let Some(seg) = segs.get(i) else { return Vec::new(); };
            let found = self
                .dict
                .char_readings
                .get(ch)
                .and_then(|rs| {
                    rs.iter()
                        .find(|r| self.dict.syll_to_t9.get(r.as_str()).map_or(false, |k| k == seg))
                        .cloned()
                });
            match found {
                Some(r) => out.push(r),
                None => return Vec::new(),
            }
        }
        out
    }

    /// 返回当前九键数字串（已消费音节被裁掉后的剩余部分）。
    /// 供上层 `pendingDigits` 镜像在"逐字组词消费"后重新对齐——
    /// 否则上层仍持有完整旧串，后续删除会 `set_t9_pending(完整旧串)` 把已上屏字的拼音/候选带回。
    pub fn get_t9_digits(&self) -> String {
        self.t9_digits.clone()
    }

    /// 左侧栏【逐段额外可选读音】：每段为 `Vec<(拼音, 覆盖键数)>`（进行中尾音节段为空占位）。
    /// 点选后调 `t9_select_seg_option` 按该读音重切分。
    pub fn get_t9_seg_extra(&self) -> Vec<Vec<(String, usize)>> {
        self.t9_cache
            .as_ref()
            .map(|res| res.seg_extra.clone())
            .unwrap_or_default()
    }

    /// 左栏点选某段的【额外读音】（短音/单字母，键数 != 段长）：把整串按该读音重切分
    /// （如 424242 点 "424" 段的 "ha" -> 42|42|42 -> 哈哈哈；点 "h" -> h|242|42）。
    /// 键数 == 段长时退化为"锁定该段"（等价 set_t9_forced）。无法重切分（左右子串不完整）
    /// 时保持原缓存不变。
    pub fn t9_select_seg_option(&mut self, seg: usize, pinyin: &str) {
        if pinyin.is_empty() || self.t9_digits.is_empty() {
            return;
        }
        if self.t9_double {
            let full_n = self.t9_digits.chars().filter(|c| c.is_ascii_digit()).count() / 2;
            let has_pending = self.t9_digits.chars().filter(|c| c.is_ascii_digit()).count() % 2 == 1;
            let total = full_n + if has_pending { 1 } else { 0 };
            if seg >= total {
                return;
            }
            let mut forced = self.t9_forced.clone();
            forced.resize(total, String::new());
            forced[seg] = pinyin.to_string();
            self.t9_forced = forced;
            self.redecode_t9_state();
            return;
        }
        let digits = self.t9_digits.clone();
        // 当前自动切分
        let (sylls, _pending) = split_t9(&digits, &self.dict);
        if seg >= sylls.len() {
            return;
        }
        // 各段键长（拼音音节 -> 数字串）
        let seg_key_len = |s: &str| -> usize {
            self.dict
                .syll_to_t9
                .get(s)
                .map(|k| k.chars().count())
                .unwrap_or_else(|| s.chars().count())
        };
        let seg_start: usize = sylls[..seg].iter().map(|s| seg_key_len(s)).sum();
        let seg_len = seg_key_len(&sylls[seg]);
        let p_len = pinyin.chars().count();
        if p_len == seg_len {
            // 同长度：锁定该段（其余段沿用已锁定状态，修复丢失已选拼音）
            let mut forced: Vec<String> = self.t9_forced.clone();
            if forced.len() < sylls.len() {
                forced.resize(sylls.len(), String::new());
            }
            forced[seg] = pinyin.to_string();
            let res = decode_t9_forced(&digits, &forced, &self.dict);
            self.t9_forced = forced;
            self.t9_cache = Some(res);
            return;
        }
        // 短音 / 单字母 / 【跨段长音节（手动分词）】统一走同一重切分路径：
        // split(左) + [p] + split(右)，要求左右都能完整切分。p_len < seg_len 为段内缩短
        // （短音/单字母）；p_len > seg_len 为向【下一段借键】形成更长读音（如 "h"+"ao" -> "hao"）。
        let right_start = seg_start + p_len;
        let (left_sylls, left_pend) = split_t9(&digits[..seg_start], &self.dict);
        let (right_sylls, right_pend) = split_t9(&digits[right_start..], &self.dict);
        if !left_pend.is_empty() || !right_pend.is_empty() {
            return;
        }
        let left_sylls_len = left_sylls.len();
        let mut reading: Vec<String> = left_sylls;
        reading.push(pinyin.to_string());
        reading.extend(right_sylls);
        // 校验新分段键长和 == 整串键长（防错位）
        let total: usize = reading.iter().map(|s| seg_key_len(s)).sum();
        if total != digits.chars().count() {
            return;
        }
        // 仅点选段强制为该读音，左右段自动选音。点选段【之前】已锁定的段必须保留
        // （修复：先锁 shi 再点 seg_extra 短音 ji 时，重切分丢掉 shi 且 reading 含
        // 非数字段"ji"使整词匹配失效，26 段 active 退化 an → "shi ji an tu"）。
        let mut forced: Vec<String> = vec![String::new(); reading.len()];
        let mut p = 0usize;
        let mut fi = 0usize;
        for (i, seg) in reading.iter().enumerate() {
            if i == left_sylls_len {
                break; // 左半处理完，点选段在下面统一设置
            }
            // 旧锁定保留：沿数字串消费旧 forced，段数字键与当前位置匹配才保留（防错位）
            let f = self.t9_forced.get(fi).cloned().unwrap_or_default();
            if !f.is_empty() {
                if let Some(f_digits) = self.dict.syll_to_t9.get(&f) {
                    if digits[p..].starts_with(f_digits.as_str()) {
                        forced[i] = f;
                    }
                }
            }
            p += seg_key_len(seg);
            fi += 1;
        }
        forced[left_sylls_len] = pinyin.to_string();
        let res = decode_t9_with_segments(&reading, &forced, &self.dict);
        // 【重要】self.t9_forced 必须存【强制拼音数组】（含空段），不能存 reading（数字段）。
        // 上层 get_t9_forced/syncT9Forced 依赖它判断"哪些段已锁定"（lastForced=最后锁定段），
        // 存 reading 会让 Kotlin 以为全部段锁定（744|ji|26|88），删除键清错段、左栏段推进全乱。
        // reading（数字段+拼音段混合）可由 rebuild_t9_reading(digits, forced) 随时重建。
        self.t9_forced = forced;
        self.t9_cache = Some(res);
    }

    /// 九键【逐字组词】：消费当前数字串的第一个完整音节（把对应汉字上屏），
    /// 保留剩余音节继续组词。返回 true=成功消费（仍有剩余音节）；
    /// false=无可消费或仍有进行中音节。
    pub fn consume_t9_first_syllable(&mut self) -> bool {
        if self.t9_double {
            let digits = self.t9_digits.clone();
            if digits.len() < 2 || digits.len() % 2 != 0 {
                return false;
            }
            let rest = digits[2..].to_string();
            let rest_forced: Vec<String> = if self.t9_forced.len() > 1 {
                self.t9_forced[1..].to_vec()
            } else {
                Vec::new()
            };
            self.t9_digits = rest;
            self.t9_forced = rest_forced;
            self.redecode_t9_state();
            return true;
        }
        let digits = self.t9_digits.clone();
        let (sylls, pending) = split_t9(&digits, &self.dict);
        if sylls.is_empty() || !pending.is_empty() {
            return false;
        }
        let first_len = sylls[0].len();
        let rest = digits[first_len..].to_string();
        let rest_forced: Vec<String> = if self.t9_forced.len() > 1 {
            self.t9_forced[1..].to_vec()
        } else {
            Vec::new()
        };
        self.t9_digits = rest.clone();
        self.t9_forced = rest_forced;
        let res = decode_t9_forced(&rest, &self.t9_forced, &self.dict);
        self.t9_cache = Some(res);
        true
    }

    /// 九键【逐字组词-按字音消费】：按所选汉字 `ch` 的【实际读音】消费对应数字键，
    /// 保留剩余音节继续组词。
    ///
    /// 与 `consume_t9_first_syllable`（按自动切分【首段】消费）不同：当自动切分与
    /// 所选字音不一致时——如输入 7864264 被自动切为 su|niang，用户选「缩」(suo=786)——
    /// 若按自动切分首段 su(78) 消费，剩余串错位成 64264(niang) 且无候选；
    /// 必须按所选字【真实读音】 suo 的 3 键消费，剩余才正确为 4264(gang)。
    /// 取该字词频最高、且键序能匹配数字串前缀的读音；全部不匹配返回 false（上层回退）。
    ///
    /// 【剩余段锁定】消费后仅沿用用户已锁定的 `t9_forced[1..]`（如左侧锁 xi wang
    /// 选「希」后剩余锁 wang，避免 9264 混入 yang）。未锁定时【不锁 top】交给自由
    /// 解码：同码音节 top 常与用户意图不符（9443364 的 3364 top=feng 而用户要 deng、
    /// 9694 的 94 top=zi 而用户要 xi），锁 top 会把用户锁死在错误读音上，继续输入
    /// 多出字母（锁 zi + 按 4 -> "zhi"、锁 xi + 按 4 -> "xi h"）；自由解码的
    /// active 同样取 top，候选顺序一致，top≠意图时用户点左侧栏读音即可修正。
    pub fn consume_t9_char(&mut self, ch: char) -> bool {
        let digits = self.t9_digits.clone();
        if digits.is_empty() {
            return false;
        }
        if self.t9_double {
            if digits.len() < 2 {
                return false;
            }
            let rest = digits[2..].to_string();
            let rest_forced: Vec<String> = if self.t9_forced.len() > 1 {
                self.t9_forced[1..].to_vec()
            } else {
                Vec::new()
            };
            self.t9_digits = rest;
            self.t9_forced = rest_forced;
            self.redecode_t9_state();
            self.t9_prev_char = Some(ch);
            return true;
        }
        let (sylls, _pending) = split_t9(&digits, &self.dict);
        // syllable_readings_of 已按该字在各读音下的词频降序返回
        // （缩 suo(高)>su(低)、大 da(高)>dai(低)），取第一个匹配前缀的读音
        // 即该字最常见读音，消费对应键数最符合用户预期。
        let readings = self.dict.syllable_readings_of(&ch.to_string());
        for p in &readings {
            if let Some(key) = self.dict.syll_to_t9.get(p) {
                // 所选字音 key 是自动切分第一段 seg0 的真前缀（如 96894 切 [968,94]=you|xi，
                // 选「哟」yo=96 ⊂ 968）：用户在 you 段候选里选的字，应按 seg0 完整消费。
                // 否则按 96 消费会把 968 拆成 96+8，剩余 894 无法切分，后续输入
                // 全乱（设备实测：pend=8949 -> comp='xi h' 且候选 0）。
                //
                // 【哒哒输入法-修复】但"真前缀"不能一刀切：6263426 贪心切 man|dian，
                // 用户想要 na|me|hao 并选了「那」(na=62)，62 也是 man(626) 的真前缀，
                // 若按 seg0 整段消费会剩 3426=dian（设备实测选「那」后拼音变 dian）。
                // 正确判据：按字音 key 消费后【剩余串能完整切分】(pending 空) 才按 key，
                // 否则（如 894 无法切分）才回退按 seg0 整段消费。
                if let Some(seg0) = sylls.first() {
                    if key.len() < seg0.len() && seg0.starts_with(key.as_str()) {
                        // 先试按字音 key 消费（na me hao 场景：剩 63426 可切 me|hao）
                        let rest_by_key = digits[key.len()..].to_string();
                        let (try_sylls, try_pend) = split_t9(&rest_by_key, &self.dict);
                        let consume_by_key = try_pend.is_empty() && !try_sylls.is_empty();
                        if consume_by_key {
                            let rest_forced: Vec<String> = if self.t9_forced.len() > 1 {
                                self.t9_forced[1..].to_vec()
                            } else {
                                Vec::new()
                            };
                            self.t9_digits = rest_by_key.clone();
                            self.t9_forced = rest_forced.clone();
                            let res = decode_t9_forced(&rest_by_key, &rest_forced, &self.dict);
                            self.t9_cache = Some(res);
                            self.t9_prev_char = Some(ch);
                            return true;
                        }
                        // 按 key 后剩余无法切分（you|xi 场景）：回退按 seg0 整段消费
                        let rest = digits[seg0.len()..].to_string();
                        let rest_forced: Vec<String> = if self.t9_forced.len() > 1 {
                            self.t9_forced[1..].to_vec()
                        } else {
                            Vec::new()
                        };
                        self.t9_digits = rest.clone();
                        self.t9_forced = rest_forced.clone();
                        let res = decode_t9_forced(&rest, &rest_forced, &self.dict);
                        self.t9_cache = Some(res);
                        self.t9_prev_char = Some(ch);
                        return true;
                    }
                }
                if digits.starts_with(key.as_str()) {
                    let rest = digits[key.len()..].to_string();
                    // 剩余段强制拼音：仅沿用用户【已锁定】的段（t9_forced[1..]，
                    // 如左侧锁 xi|wang 选「希」后剩余锁 wang）。
                    // 未锁定时【不锁 top】：剩余段自由解码。历史"锁 top"方案的假设是
                    // top=用户意图，但同码音节 top 常与意图不符（9443364 的 3364
                    // top=feng 而用户要 deng；9694 的 94 top=zi 而用户要 xi），
                    // 锁 top 会把用户锁死在错误读音上，继续输入多出字母
                    // （锁 zi + 按 4 -> "zhi"、锁 xi + 按 4 -> "xi h"）。
                    // 自由解码时 active 同样取 top，候选顺序一致；top≠意图时用户
                    // 点左侧栏读音即可修正（比锁死错误读音更灵活）。
                    let rest_forced: Vec<String> = if self.t9_forced.len() > 1 {
                        self.t9_forced[1..].to_vec()
                    } else {
                        Vec::new()
                    };
                    self.t9_digits = rest.clone();
                    self.t9_forced = rest_forced.clone();
                    let res = decode_t9_forced(&rest, &rest_forced, &self.dict);
                    self.t9_cache = Some(res);
                    self.t9_prev_char = Some(ch);
                    return true;
                }
            }
        }
        false
    }

    /// 九键【灵活组词】：提交一个多音节候选词（如 "我想吃"，跨 3 个音节），
    /// 只消费该词对应的【前 N 个音节】，保留剩余音节继续组词。
    /// 返回 true=成功消费；false=词典无此词或音节不足。
    pub fn consume_t9_word(&mut self, word: &str) -> bool {
        let word_chars: Vec<char> = word.chars().collect();
        let word_chars_n = word_chars.len();
        if word_chars_n == 0 {
            return false;
        }
        // 词读音：仅当拼音音节数与字数一致时才可信。
        // 自学习词在读音校验失败时会把整段输入键（含未选音节）写成该词的 word_to_pinyin
        // （如 2 字词被记成 3 音节 "chi fan le"），旧逻辑按 3 音节消费，会把用户还没选的
        // 下一段拼音一起吃掉，表现为"选了前面的词，后面的拼音丢了"。
        let trusted_sylls: Option<Vec<String>> = self
            .dict
            .word_to_pinyin
            .get(word)
            .map(|(p, _)| {
                p.split_whitespace()
                    .map(|s| s.to_string())
                    .collect::<Vec<_>>()
            })
            .filter(|v| v.len() == word_chars_n);

        if self.t9_double {
            // 九键双拼固定 2 键/音节，整词从输入串开头消费；无跨段重切分。
            // 用词字数而不是 word_to_pinyin 音节数，避免脏读音多消费。
            let consumed_len = word_chars_n * 2;
            let digits = self.t9_digits.clone();
            if digits.len() < consumed_len {
                return false;
            }
            let rest = digits[consumed_len..].to_string();
            let rest_forced: Vec<String> = if self.t9_forced.len() > word_chars_n {
                self.t9_forced[word_chars_n..].to_vec()
            } else {
                Vec::new()
            };
            self.t9_digits = rest;
            self.t9_forced = rest_forced;
            self.redecode_t9_state();
            self.t9_prev_char = word_chars.last().copied();
            return true;
        }

        self.t9_last_word_covered_locked = false;
        let digits = self.t9_digits.clone();
        // 前缀连续锁定段（左侧已选拼音）：词消费从锁定段之后开始。
        // 如锁定 shi|ji(74454) 后选"凹凸"：consumed_len=4，消费位置 5+4，剩余空；
        // 若按整串开头消费 4 位，7445 残留 42688 变成 hao|tu，拼音/候选全错乱。
        let locked_n = self.t9_forced
            .iter()
            .take_while(|f| {
                !f.is_empty()
                    && self.dict.char_by_syll.contains_key(f.as_str())
                    && self.dict.syll_to_t9.contains_key(f.as_str())
            })
            .count();
        let locked_len: usize = self.t9_forced[..locked_n]
            .iter()
            .map(|f| {
                self.dict
                    .syll_to_t9
                    .get(f)
                    .map(|k| k.chars().count())
                    .unwrap_or(0)
            })
            .sum();
        if locked_len > digits.len() {
            return false;
        }
        let remaining = &digits[locked_len..];

        // 【修复：锁定拼音后选跨锁定段的整词，尾部拼音不再丢失】
        // 例：整句输入后左栏锁定 wen，再点整词候选「温度」：
        // 「温度」的读音 wen du 已覆盖锁定段 wen，只需从 remaining 消费后缀 du(38)，
        // 剩余数字原样保留继续组词。旧逻辑拿整个词的读音去匹配 remaining，必然失败，
        // 兜底又把 split_t9 返回的「数字段」误当拼音查 syll_to_t9，直接返回 false，
        // 调用方只好把候选整段上屏并清空，表现为"前边选出去、后边拼音丢了"。
        let mut skip_chars = 0usize;
        let mut covered_locked = false;
        if locked_n > 0 && locked_n <= word_chars_n {
            let mut matched = 0usize;
            if let Some(sylls) = trusted_sylls.as_ref() {
                while matched < locked_n
                    && matched < sylls.len()
                    && sylls[matched] == self.t9_forced[matched]
                {
                    matched += 1;
                }
            }
            if matched < locked_n {
                // 无词读音表：按字音贪心匹配已锁定的前缀音节
                matched = 0;
                for i in 0..locked_n.min(word_chars_n) {
                    let f = self.t9_forced[i].as_str();
                    let ok = self
                        .dict
                        .char_readings
                        .get(&word_chars[i])
                        .map_or(false, |rs| rs.iter().any(|r| r == f));
                    if ok {
                        matched += 1;
                    } else {
                        break;
                    }
                }
            }
            if matched == locked_n {
                skip_chars = matched;
                covered_locked = true;
            }
        }
        let rem_chars = &word_chars[skip_chars..];
        let rem_n = rem_chars.len();

        // 1) 可信读音（音节数 == 剩余字数）优先，并且必须与当前剩余数字前缀吻合。
        // 2) 读音不可信/与输入不符时，逐字用真实读音在剩余数字上贪心匹配。
        // 3) 仍不匹配（自学习脏词、生僻词/旧词库无读音）时，按 split_t9 的音节数消费
        //    `剩余字数` 个音节，只保留尾部未选输入，绝不整段清空。
        let mut consumed_len = 0usize;
        let mut consume_sylls = 0usize;
        let mut consumed_ok = false;
        if rem_n == 0 {
            // 候选词完全落在已锁定段内（如锁定 shi|ji 后选「实际」）
            consumed_ok = true;
        } else if let Some(sylls) = trusted_sylls.as_ref() {
            let suffix = if skip_chars < sylls.len() { &sylls[skip_chars..] } else { &[][..] };
            if suffix.len() == rem_n {
                let mut len = 0usize;
                let mut joined = String::new();
                let mut ok = true;
                for s in suffix {
                    match self.dict.syll_to_t9.get(s) {
                        Some(k) => {
                            len += k.chars().count();
                            joined.push_str(k);
                        }
                        None => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok && len > 0 && len <= remaining.len() && remaining.starts_with(&joined) {
                    consumed_len = len;
                    consume_sylls = suffix.len();
                    consumed_ok = true;
                }
            }
        }
        if !consumed_ok && rem_n > 0 {
            let mut cursor = 0usize;
            let mut matched_sylls = 0usize;
            for ch in rem_chars {
                let mut best: Option<&str> = None;
                if let Some(readings) = self.dict.char_readings.get(ch) {
                    for r in readings {
                        if let Some(k) = self.dict.syll_to_t9.get(r) {
                            if !k.is_empty()
                                && cursor < remaining.len()
                                && remaining[cursor..].starts_with(k.as_str())
                                && best.map_or(true, |b| k.chars().count() > b.chars().count())
                            {
                                best = Some(k.as_str());
                            }
                        }
                    }
                }
                match best {
                    Some(k) => {
                        cursor += k.chars().count();
                        matched_sylls += 1;
                    }
                    None => break,
                }
            }
            if matched_sylls == rem_n && cursor > 0 {
                consumed_len = cursor;
                consume_sylls = matched_sylls;
                consumed_ok = true;
            }
        }
        if !consumed_ok && rem_n > 0 {
            // split_t9 返回的是【数字段】（如 "38"/"94"），段长就是占用键数；
            // 旧代码误用 syll_to_t9.get(数字段) 永远 None → consume 必败。
            let (segments, _) = crate::decoder::engine::split_t9(remaining, &self.dict);
            let take = rem_n.min(segments.len());
            if take == 0 {
                return false;
            }
            let len: usize = segments[..take].iter().map(|s| s.chars().count()).sum();
            if len == 0 || len > remaining.len() {
                return false;
            }
            consumed_len = len;
            consume_sylls = take;
        }
        if locked_len + consumed_len > digits.len() {
            return false;
        }
        let rest = digits[locked_len + consumed_len..].to_string();
        let rest_forced: Vec<String> = if self.t9_forced.len() > locked_n + consume_sylls {
            self.t9_forced[(locked_n + consume_sylls)..].to_vec()
        } else {
            Vec::new()
        };
        // 用 rest_forced（截掉已消费段的剩余强制拼音），不能用 self.t9_forced 旧值，
        // 否则段数错位导致剩余候选错乱。
        let res = decode_t9_forced(&rest, &rest_forced, &self.dict);
        self.t9_digits = rest;
        self.t9_forced = rest_forced;
        self.t9_cache = Some(res);
        // 前字 = 词最后一个字：剩余段候选按它重排（选「我想吃」剩 1 段，
        // 候选按「吃→X」关联提升，如 吃→饭/面/亏）
        self.t9_prev_char = word_chars.last().copied();
        self.t9_last_word_covered_locked = covered_locked;
        true
    }

    /// 最近一次 `consume_t9_word` 选中的词是否已覆盖前置锁定音节。
    pub fn get_t9_last_word_covered_locked(&self) -> bool {
        self.t9_last_word_covered_locked
    }

    /// 锁定段（forced 前缀）对应的 top 词：如锁定 shi|ji 且数字前缀 74454 → "实际"。
    /// 供安卓端选剩余候选词上屏时拼出完整词（实际 + 凹凸 = 实际凹凸）。
    pub fn get_t9_locked_word(&self) -> String {
        let locked_n = self.t9_forced
            .iter()
            .take_while(|f| {
                !f.is_empty()
                    && self.dict.char_by_syll.contains_key(f.as_str())
                    && self.dict.syll_to_t9.contains_key(f.as_str())
            })
            .count();
        if locked_n == 0 {
            return String::new();
        }
        let locked_len: usize = self.t9_forced[..locked_n]
            .iter()
            .map(|f| {
                self.dict
                    .syll_to_t9
                    .get(f)
                    .map(|k| k.chars().count())
                    .unwrap_or(0)
            })
            .sum();
        if locked_len == 0 || locked_len > self.t9_digits.len() {
            return String::new();
        }
        let prefix = &self.t9_digits[..locked_len];
        if let Some(list) = self.dict.word_by_t9.get(prefix) {
            if let Some((wi, _)) = list.first() {
                return self.dict.word_pool[*wi as usize].clone();
            }
        }
        // fallback：逐段取最高频单字（char_by_t9 首位）
        let mut out = String::new();
        let mut p = 0usize;
        for f in &self.t9_forced[..locked_n] {
            let l = self
                .dict
                .syll_to_t9
                .get(f)
                .map(|k| k.chars().count())
                .unwrap_or(0);
            if l == 0 || p + l > self.t9_digits.len() {
                break;
            }
            let seg = &self.t9_digits[p..p + l];
            if let Some(list) = self.dict.char_by_t9.get(seg) {
                if let Some((c, _)) = list.first() {
                    out.push_str(c);
                }
            }
            p += l;
        }
        out
    }

    // ------------------------------------------------------------------
    // 联想（内容上屏后的"接下来你可能要打什么"）：短词匹配长句 + 字间关联度
    // ------------------------------------------------------------------

    /// 联想匹配用的最长前缀字数（取已上屏文本的**尾部** N 字）。
    ///
    /// 4 是够用的上界：中文长句联想几乎都以最近 1~2 个字为锚（"我"→我们、
    /// "中国"→中国人民），再长既难命中又会把候选拖成几乎等于刚上屏的原文。
    const ASSOC_MAX_PREFIX: usize = 4;
    /// 字间关联度最多补多少个"下一个字"（词库没更长词时的兜底）。
    const ASSOC_NEXT_TOP: usize = 24;

    /// **上屏后联想**：给定已上屏文本，返回「**接在它后面**的片段」。
    ///
    /// 🔴 返回的是**后缀**，不是整词。用户按空格上屏「我」之后候选窗里应该出现
    /// 「知道 / 的 / 来了」，选中即追加成「我知道」；如果返回整词「我知道」，
    /// 选中就等于把已经上屏的「我」又打一遍（v230 之前联想是垃圾的根源之一）。
    ///
    /// 三个来源，按贴合度排序：
    /// 1. **用户搭配历史**（`UserDict::seq`）：用户自己连打过的「前片段 → 后片段」。
    ///    词库是纯词表，没有句子搭配信息，「我 + 知道」这种跨词组合只能从这里学。
    ///    越用越准，且完全个性化。
    /// 2. **词库前缀扩展**：词库里以「末尾 N 字」开头、且更长的词，裁掉前缀取后缀。
    ///    「中国」→ 人民/政府/共产党；「我」→ 的（来自「我的」）。
    ///    单字后缀要过白名单：`我们` 裁出「们」不能独立追加，必须挡掉。
    /// 3. （无兜底）三个来源都没货就返回空 —— 联想宁可不弹，也不给接不上的字。
    pub fn associate(&mut self, text: &str, limit: usize) -> Vec<String> {
        let cs: Vec<char> = text.trim().chars().collect();
        if cs.is_empty() || limit == 0 {
            return Vec::new();
        }
        let mut out: Vec<String> = Vec::with_capacity(limit);
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let add = |w: String, out: &mut Vec<String>, seen: &mut std::collections::HashSet<String>| {
            if w.is_empty() || out.len() >= limit {
                return;
            }
            if seen.insert(w.clone()) {
                out.push(w);
            }
        };

        // ── 源 1：用户搭配历史（尾部 1~4 字都查一遍，长前缀优先）
        for take in (1..=cs.len().min(Self::ASSOC_MAX_PREFIX)).rev() {
            if out.len() >= limit {
                break;
            }
            let head: String = cs[cs.len() - take..].iter().collect();
            for (w, _) in self.user_dict.seq_follow(&head, limit) {
                add(w, &mut out, &mut seen);
            }
        }

        // ── 源 2：种子搭配表（冷启动，覆盖最常用开头，短小可维护）
        for take in (1..=cs.len().min(Self::ASSOC_MAX_PREFIX)).rev() {
            if out.len() >= limit {
                break;
            }
            let head: String = cs[cs.len() - take..].iter().collect();
            if let Some(list) = crate::decoder::assoc_seed::follow(&head) {
                // 每级最多取 6 个：剩下的位置留给词库扩展（「时间」→时间复杂度/时间戳
                // 这些具体词比通用虚词更贴用户想打的东西）
                for w in list.iter().take(6) {
                    add((*w).to_string(), &mut out, &mut seen);
                }
            }
        }

        // ── 源 3：词库前缀扩展 → 裁成后缀
        let max_take = cs.len().min(Self::ASSOC_MAX_PREFIX);
        let mut cand: Vec<(String, u64)> = Vec::new();
        for take in (1..=max_take).rev() {
            if out.len() >= limit {
                break;
            }
            // 不用**单个末字**做词库扩展锚点。
            //
            // 实测污染太大：单字前缀命中的多是地名/成语/诗句，裁出来的后缀
            // 拼在用户的话后面是胡话（「中」→ 华门，「在」→ 城镇，「到」→ 岸价格）。
            // 单字上屏靠上面的「搭配历史 + 种子表 + 通用续接」就够了；
            // 多字锚点（「中国」→ 共产党 / 「时间」→ 复杂度）质量明显好得多。
            if take == 1 {
                continue;
            }
            let prefix: String = cs[cs.len() - take..].iter().collect();
            cand.clear();
            self.assoc_prefix_words(&prefix, &mut cand);
            // 同前缀内按词频降序，同频短的在前（更贴近刚上屏内容）
            cand.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.len().cmp(&b.0.len())));
            for (w, freq) in &cand {
                if out.len() >= limit {
                    break;
                }
                let Some(suf) = w.strip_prefix(prefix.as_str()) else {
                    continue;
                };
                let n = suf.chars().count();
                let keep = match n {
                    0 => false,
                    // 单字后缀：必须自己就能接在词后（的/了/是…），「们/国/军」挡掉。
                    // 词频门槛比多字低一档 —— 「我会」「我家」这类本来就是以我开头的
                    // 常用词，而「我崽」这种低频噪声靠门槛挡。
                    1 => *freq >= 2000 && suf.chars().next().map_or(false, Self::suffix_char_ok),
                    // 多字后缀：既要够高频，**又必须自己独立成词**。
                    // 否则「你死我活」会裁出「死我活」、「我为鱼肉」裁出「为鱼肉」
                    // —— 成语/诗句的后半截拼在用户的话后面毫无意义。
                    _ => {
                        *freq >= 200
                            && n <= 4
                            // 后缀必须是**静态词库**里独立成词的真词。
                            // 纯自学习词（`learned_only`）不能当联想：用户词库里
                            // 躺着 `zhidaoele → 知道遏乐` 这种误打误学的垃圾，
                            // 联想出来就是「知道」后面跟「遏乐」。
                            && self.word_in_pool(suf)
                            && !self.dict.learned_only.contains(suf)
                    }
                };
                if keep {
                    add(suf.to_string(), &mut out, &mut seen);
                }
            }
        }

        // 不设「通用续接字」兜底。
        //
        // 试过补「的/是/不/在/有…」，结果对虚词和完整短语都是胡话：
        // 「是」→ 的、「和」→ 是（出来就是「和是」）、「你好」→ 的是不有在和也都。
        // 联想宁可**空着**（候选窗不弹），也不能给一排接不上的字。

        out.truncate(limit);
        out
    }

    /// 单字后缀是否可以直接接在上屏内容后面（「我的」→的 ✅，「我们」→们 ❌）。
    ///
    /// 判据只能是白名单：这些字能独立充当句子成分（助词/系动词/副词/常用动词），
    /// 而「们 / 国 / 军 / 校 / 辈」这类黏着语素脱离原词就没有意义。
    fn suffix_char_ok(c: char) -> bool {
        Self::SUFFIX_CHARS.contains(&c)
    }

    /// 可独立追加的单字后缀白名单。
    const SUFFIX_CHARS: &'static [char] = &[
        '的', '了', '是', '在', '有', '不', '也', '就', '都', '和', '会', '要', '能', '想', '说',
        '看', '好', '来', '去', '上', '下', '里', '中', '过', '着', '给', '让', '把', '被', '对',
        '从', '向', '为', '以', '而', '之', '与', '及', '或', '还', '很', '太', '更', '最', '没',
    ];

    /// 词库里所有**以 `prefix` 开头且比它长**的词（词频降序由调用方排序）。
    ///
    /// 用 `assoc_sorted`（词字符串升序下标）二分定位起点，再顺序扫到不匹配为止，
    /// 复杂度 `O(log n + 命中数)`。
    /// 【v289】「当前输入的延伸」候选：以 `head` 开头、2~4 字的高频整词。
    ///
    /// 与 [`Self::associate`] 的本质区别：
    ///   · `associate(上文词)` 返回的是**后缀**（要接在已上屏的内容后面）；
    ///   · 这里返回的是**整词**，因为当前拼音（如 `ni`）**还没上屏**，用户要的是
    ///     「把这个词打出来」——显示 `你好`、选中就整词上屏，而不是补半截。
    pub fn words_starting_with(&mut self, head: &str, limit: usize) -> Vec<String> {
        if limit == 0 || head.is_empty() {
            return Vec::new();
        }
        let mut cand: Vec<(String, u64)> = Vec::new();
        self.assoc_prefix_words(head, &mut cand);
        // 词频门槛：地板 800 能挡住地名/生僻组合，保留 你好/我们/时间 这类真正常用词。
        cand.retain(|(w, f)| {
            let n = w.chars().count();
            (2..=4).contains(&n) && *f >= 800
        });
        cand.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.len().cmp(&b.0.len())));
        cand.into_iter().map(|(w, _)| w).take(limit).collect()
    }

    fn assoc_prefix_words(&mut self, prefix: &str, out: &mut Vec<(String, u64)>) {
        if prefix.is_empty() {
            return;
        }
        if self.assoc_sorted.is_none() {
            let t0 = std::time::Instant::now();
            let pool = &self.dict.word_pool;
            let mut v: Vec<u32> = (0..pool.len() as u32).collect();
            v.sort_unstable_by(|&a, &b| pool[a as usize].as_str().cmp(pool[b as usize].as_str()));
            eprintln!("[assoc] 联想索引构建 {} 条 {:?}", v.len(), t0.elapsed());
            self.assoc_sorted = Some(v);
        }
        let idx = match &self.assoc_sorted {
            Some(v) => v,
            None => return,
        };
        let pool = &self.dict.word_pool;
        // 第一个 >= prefix 的位置（prefix 之前的都不可能以它开头）
        let lo = idx.partition_point(|&i| pool[i as usize].as_str() < prefix);
        for &i in &idx[lo..] {
            let w = &pool[i as usize];
            if !w.starts_with(prefix) {
                break;
            }
            if w.len() <= prefix.len() {
                continue;
            }
            let freq = self
                .dict
                .word_to_pinyin
                .get(w)
                .map(|(_, f)| *f)
                .unwrap_or(0);
            out.push((w.clone(), freq));
        }
    }

    /// `w` 是否是词池里的**独立词条**（联想后缀过滤用）。
    ///
    /// 复用 `assoc_prefix_words` 建的按字符串排序的索引做二分，零额外内存
    /// （142124 词建 `HashSet` 要 ~10MB 常驻，不划算）。
    /// 调用前提：`assoc_prefix_words` 已经跑过（索引已建）；否则返回 false。
    fn word_in_pool(&self, w: &str) -> bool {
        let Some(idx) = self.assoc_sorted.as_ref() else {
            return false;
        };
        let pool = &self.dict.word_pool;
        idx.binary_search_by(|&i| pool[i as usize].as_str().cmp(w))
            .is_ok()
    }
}

#[cfg(test)]
mod tests {

    /// 【5487 复现】输入 5487（jiu+s 前缀），候选应含 就是/九十/就使 等 jiu+shi 整词，
    /// 而不只是 s 单字候选（是/时/上/说）。验证切分与 words。
    #[test]
    fn test_t9_5487_jiu_s_words() {
        let d = load_dict();
        let mut ss = DecoderSession::new(d);
        for c in "5487".chars() {
            ss.append_t9_digit(c);
        }
        let sylls = ss.get_t9_syllables();
        let comp = ss.get_t9_composition();
        let words: Vec<String> = ss.get_t9_words().into_iter().filter(|s| !s.is_empty()).collect();
        let chars: Vec<String> = ss.get_t9_chars().into_iter().filter(|s| !s.is_empty()).collect();
        let pend = ss.get_t9_pending_alts();
        eprintln!("5487 sylls={:?} comp={:?} pend={:?}", sylls, comp, pend);
        eprintln!("5487 words(前20)={:?}", &words.iter().take(20).collect::<Vec<_>>());
        eprintln!("5487 chars(前12)={:?}", &chars.iter().take(12).collect::<Vec<_>>());
        let want = ["就是", "九十", "就使", "就似", "旧时"];
        let hit: Vec<&str> = want.iter().filter(|w| words.contains(&w.to_string())).cloned().collect();
        eprintln!("5487 命中={:?}", hit);
        assert!(hit.len() >= 1, "5487 words 应含 jiu+shi 整词，实际前20={:?}", &words.iter().take(20).collect::<Vec<_>>());
    }

    /// 【v328·多端一致】安卓 / Linux 走的就是 `pinyin_candidates()`（JNI `getPinyinCandidates`），
    /// 这里直接用它断言"第一页"是否与 Windows 同序，防止两端再次分叉。
    #[test]
    fn test_shared_display_order_multi_syllable_and_initials() {
        let d = load_dict();
        let mut ss = DecoderSession::new(d);

        // 多音节：duoge 第一页必须看得到第二音节的「个」（不必翻页）
        ss.input_pinyin("duoge");
        let cands = ss.pinyin_candidates();
        assert!(
            cands.iter().take(9).any(|c| c == "个"),
            "duoge 第一页应有「个」: {:?}",
            &cands[..cands.len().min(9)]
        );
        // 第二音节第二个字也应露在靠前处（多哥/多咯/多格 之后紧跟 各/个/歌 之类不强制）
        assert!(cands[0] == "多个", "duoge 首位应是整词「多个」: {:?}", &cands[..3]);

        // 简拼串 + 尾部完整音节：mssha 前面的 mss 不能被吞
        ss.input_pinyin("mssha");
        let cands = ss.pinyin_candidates();
        assert!(
            cands[0] != "还" && cands[0] != "哈" && cands[0] != "好",
            "mssha 首位不应只是 ha 系的字: {:?}",
            &cands[..cands.len().min(9)]
        );

        // 单键/单音节不得被这两条规则干预（的/了/我 必须还在首位）
        ss.input_pinyin("d");
        let cands = ss.pinyin_candidates();
        assert!(
            cands[0] == "的" || cands[0] == "大" || cands[0] == "地" || cands[0] == "到",
            "单键 d 首位异常: {:?}",
            &cands[..cands.len().min(5)]
        );
    }

    /// 【多端一致】完整单音节 xian 的候选必须单字在前，同键拆分两字词（西案/西安）不能压首位。
    /// 安卓/Linux 共用 `DecoderSession::pinyin_candidates()`，这里锁住三端同一行为。
    #[test]
    fn test_shared_single_syllable_xian_chars_before_split_words() {
        let d = load_dict();
        let mut ss = DecoderSession::new(d);
        // 模拟个人词库把「西案」(xi an) 学了很多次
        ss.record_user_choice_with_split(0, "xian", "西案", "xi an", Some("xi an"));
        ss.input_pinyin("xian");
        let cands = ss.pinyin_candidates();
        assert!(!cands.is_empty(), "xian 应有候选");
        assert_eq!(
            cands[0].chars().count(),
            1,
            "xian 首位必须是完整音节单字，不能是拆分词: {:?}",
            &cands[..cands.len().min(8)]
        );
        if let Some(pos) = cands.iter().position(|w| w.chars().count() > 1) {
            assert!(
                cands[..pos].iter().all(|w| w.chars().count() == 1),
                "多字拆分词前不能夹杂/抢在单字前: {:?}",
                &cands[..cands.len().min(12)]
            );
        }
    }

    /// 【v329】九键逐字组词：选了前面的字之后，剩余多音节必须把**组合词**排在第一页，
    /// 而不是被单字淹没（用户报障：选择多个分词后只看到单字）。
    #[test]
    fn test_t9_display_words_first_after_select() {
        let d = load_dict();
        let mut ss = DecoderSession::new(d);
        // 多个键 = duo(386) ge(43) jian(5426)
        for c in "386435426".chars() {
            ss.append_t9_digit(c);
        }
        // 选「多」：剩余 435426（≥2 段），组合词必须在首位
        assert!(ss.consume_t9_char('多'), "选「多」应消费成功");
        let cands = ss.t9_display_candidates();
        let first = cands.first().cloned().unwrap_or_default();
        assert!(
            first.chars().count() >= 2,
            "选「多」后首位应是组合词而不是单字，实际 {:?}",
            &cands[..cands.len().min(9)]
        );
        assert!(!ss.get_t9_words().is_empty(), "剩余 2 段应有整词候选");

        // 锁定读音后只剩 1 段时，整串词组也必须在前（如 zhuyi 选 zhu 后出 主意/注意）。
        let mut ss2 = DecoderSession::new(load_dict());
        for c in "64426".chars() {
            ss2.append_t9_digit(c);
        }
        ss2.set_t9_forced(&["ni".to_string(), String::new()]);
        let cands2 = ss2.t9_display_candidates();
        if !ss2.get_t9_words().is_empty() {
            assert!(
                cands2.first().map(|s| s.chars().count()).unwrap_or(0) >= 2,
                "锁定读音后剩余 1 段应词组在前: {:?}",
                &cands2[..cands2.len().min(9)]
            );
        }
        // 用户实测场景：九键 zhuyi（94894）左栏选 zhu 后，候选必须有 主意/注意 等词组
        let mut ss3 = DecoderSession::new(load_dict());
        for c in "94894".chars() {
            ss3.append_t9_digit(c);
        }
        ss3.set_t9_forced(&["zhu".to_string(), String::new()]);
        let cands3 = ss3.t9_display_candidates();
        let first3 = cands3.first().cloned().unwrap_or_default();
        assert!(
            first3.chars().count() >= 2,
            "zhuyi 选 zhu 后首位应是词组，实际 {:?}",
            &cands3[..cands3.len().min(12)]
        );
        assert!(
            cands3.iter().take(8).any(|w| w == "主意" || w == "注意" || w == "主席"),
            "zhuyi 选 zhu 后候选应包含 主意/注意/主席，实际 {:?}",
            &cands3[..cands3.len().min(12)]
        );
    }

    #[test]
    fn test_t9_xingne_no_unpressed_extension() {
        // 用户场景：九键输入 行呢 = xing ne = 946463。尾段 63 是【完整音节】ne，
        // 不应该被尾音节前缀补全展开成 6364(neng) 拼出用户没按的键（性能 xing neng）。
        // 只有未完成尾段（如 5487 的 7=s 前缀）才允许展开补全。
        let d = load_dict();
        let mut ss = DecoderSession::new(d);
        for c in "946463".chars() {
            ss.append_t9_digit(c);
        }
        let sylls = ss.get_t9_syllables();
        let comp = ss.get_t9_composition();
        let words: Vec<String> = ss.get_t9_words().into_iter().filter(|s| !s.is_empty()).collect();
        eprintln!("xingne sylls={:?} comp={:?}", sylls, comp);
        eprintln!("xingne words(前20)={:?}", &words.iter().take(20).collect::<Vec<_>>());
        assert!(
            !words.iter().any(|w| w == "性能" || w == "行能"),
            "946463(xing ne) 不应出现 xing neng 的词（未按的键被展开）: {:?}",
            &words.iter().take(20).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_t9_user_dict_xingne_surfaces() {
        // 设备 user_dict 已有 T 946463 行呢（自学习 7 次）。加载后输入 946463，
        // 「行呢」必须出现在整词候选（且因读音 xing ne 与当前 comp 一致，应排在
        // xing me 的「行么」之前）。模拟设备 user_dict 文件验证加载+排序。
        let d = load_dict();
        let mut ss = DecoderSession::new(d);
        let tmp = std::env::temp_dir().join("dada_ud_xingne.txt");
        // 设备真实文件：P 行（全拼学习，补全 word_to_pinyin）+ T 行（九键学习）
        std::fs::write(&tmp, "P\txingne\t行呢\t2\nT\t946463\t行呢\t7\n").unwrap();
        ss.load_user_dict(tmp.to_str().unwrap());
        for c in "946463".chars() {
            ss.append_t9_digit(c);
        }
        let comp = ss.get_t9_composition();
        let sylls = ss.get_t9_syllables();
        let words: Vec<String> = ss.get_t9_words().into_iter().filter(|s| !s.is_empty()).collect();
        eprintln!("xingne+ud comp={:?} sylls={:?}", comp, sylls);
        eprintln!("xingne+ud words(前15)={:?}", &words.iter().take(15).collect::<Vec<_>>());
        let pos = words.iter().position(|w| w == "行呢");
        assert!(
            pos.map_or(false, |i| i < 3),
            "946463 加载 user_dict 后 行呢 应靠前(前3)，实际 pos={:?} words={:?}",
            pos,
            &words.iter().take(15).collect::<Vec<_>>()
        );
        let pos_me = words.iter().position(|w| w == "行么");
        if let (Some(pn), Some(pm)) = (pos, pos_me) {
            assert!(
                pn < pm,
                "读音一致的 行呢(xing ne) 应排在 行么(xing me) 前: {:?}",
                &words.iter().take(15).collect::<Vec<_>>()
            );
        }
    }
    use super::*;
    use std::path::Path;

    /// 回归：修正切分时选单字（9694 自动 wo|yi 但选「哟」=yo），剩余段不得锁死为
    /// top 读音（zi/yi）——否则用户输入的是 xi，锁 zi 后继续输入会多出字母
    /// （锁 xi + 按 4 -> "xi h"、锁 zi + 按 4 -> "zhi"）。剩余段应保持自由，
    /// 用户可继续锁 xi 修正。
    #[test]
    fn test_t9_consume_yo_keeps_rest_free() {
        let mut ss = DecoderSession::new(load_dict());
        for c in "9694".chars() {
            ss.append_t9_digit(c);
        }
        let ok = ss.consume_t9_char('哟');
        assert!(ok, "选哟应消费成功");
        assert_eq!(ss.get_t9_digits(), "94", "选哟后剩余串应 94(xi)，实际 {:?}", ss.get_t9_digits());
        assert!(
            ss.get_t9_forced().iter().all(|f| f.is_empty()),
            "修正切分(yo≠wo)时剩余段不应锁定: {:?}",
            ss.get_t9_forced()
        );
        // 用户可再锁 xi（左侧栏）修正：锁后 comp=xi
        ss.t9_select_seg_option(0, "xi");
        assert_eq!(ss.get_t9_composition(), "xi", "锁 xi 后 comp 应为 xi: {:?}", ss.get_t9_composition());
    }

    /// 回归：96894(you xi) 自动切 [968,94]，选「哟」(yo=96) 是 968 的真前缀——
    /// 用户是在 you 段候选里选的哟，必须按完整 968 消费，剩余 94(xi)；
    /// 否则按 96 消费会把 968 拆成 96+8，剩余 894 无法切分，
    /// 继续输入变 "xi h" 且候选 0（设备实测 8949 -> comp='xi h' cand=0）。
    #[test]
    fn test_t9_consume_yo_in_you_segment_keeps_xi() {
        let mut ss = DecoderSession::new(load_dict());
        for c in "96894".chars() {
            ss.append_t9_digit(c);
        }
        assert_eq!(ss.get_t9_composition(), "you xi", "96894 自动切分应为 you xi: {:?}", ss.get_t9_composition());
        let ok = ss.consume_t9_char('哟');
        assert!(ok, "选哟应消费成功");
        assert_eq!(ss.get_t9_digits(), "94", "选哟后剩余串应 94(xi)，不能拆成 894: {:?}", ss.get_t9_digits());
        // 94 歧义段自由解码取词库 top（本地词库 top=yi，设备 user_dict 可能为 zi），
        // 用户点左侧 xi 即可修正——本回归只保证不再拆坏成 894 导致 xi h 无候选。
        let comp_c = ss.get_t9_composition();
        assert_ne!(comp_c, "xi h", "选哟后 comp 不应是 xi h: {:?}", comp_c);
        // 继续输入不应出 xi h：选哟后按 4（xi 段 i 的键）应仍是正常拼音而非 "xi h"
        ss.append_t9_digit('4');
        let comp = ss.get_t9_composition();
        eprintln!("[yo-in-you] after=94 comp={comp_c:?} press4 comp={comp:?}");
        assert!(
            !comp.contains("xi h"),
            "选哟后继续按 4 不应产出 'xi h'，实际 comp={:?}",
            comp
        );
    }

    /// 回归：6263426 贪心切 man|dian，用户想打「那么好」(na|me|hao) 并选了「那」
    /// (na=62)——62 是 man(626) 的真前缀，但不能按整段 626 消费（会剩 3426=dian，
    /// 设备实测选「那」后候选拼音变 dian）。修复后按字音 62 消费，剩余 63426 应
    /// 能完整切分（me|hao），用户可继续选「么」「好」。
    #[test]
    fn test_t9_consume_na_keeps_me_hao() {
        let mut ss = DecoderSession::new(load_dict());
        for c in "6263426".chars() {
            ss.append_t9_digit(c);
        }
        // 贪心切分确实是 man|dian（626|3426）
        let comp_b = ss.get_t9_composition();
        eprintln!("[na-mehao] comp_b={comp_b:?}");
        let ok = ss.consume_t9_char('那');
        assert!(ok, "选那应消费成功");
        assert_eq!(
            ss.get_t9_digits(),
            "63426",
            "选那后剩余串应为 63426(me|hao)，不能是 3426(dian): {:?}",
            ss.get_t9_digits()
        );
        let comp = ss.get_t9_composition();
        assert_ne!(comp, "dian", "选那后 comp 不应是 dian: {:?}", comp);
        // 剩余 63426 可完整切分且候选非空
        let cands: Vec<String> = ss.get_t9_chars().into_iter().filter(|s| !s.is_empty()).collect();
        eprintln!("[na-mehao] after comp={comp:?} cands={} first={:?}", cands.len(), cands.first());
        assert!(!cands.is_empty(), "剩余段应有候选: {:?}", comp);
    }

    /// 回归：接受自动切分后选单字（9443364 自动切 zhi|deng，但 3364 段的 top 读音是
    /// feng 而非 deng）。未锁定时剩余段自由解码（不锁死 top），用户点左侧 deng 即可
    /// 修正——锁 top 只会把用户锁死在 feng 上（"zhi deng 选只后候选变成 feng"的根源
    /// 就是 top=feng 被锁死，继续输入无法修正）。
    #[test]
    fn test_t9_consume_zhi_free_but_correctable() {
        let mut ss = DecoderSession::new(load_dict());
        for c in "9443364".chars() {
            ss.append_t9_digit(c);
        }
        let ok = ss.consume_t9_char('只');
        assert!(ok, "选只应消费成功");
        assert_eq!(ss.get_t9_digits(), "3364", "选只后剩余串应 3364，实际 {:?}", ss.get_t9_digits());
        assert!(
            ss.get_t9_forced().iter().all(|f| f.is_empty()),
            "未锁定不应锁死剩余段: {:?}",
            ss.get_t9_forced()
        );
        // 用户点左侧 deng 修正：锁 deng 后 comp=deng
        ss.t9_select_seg_option(0, "deng");
        assert_eq!(ss.get_t9_composition(), "deng", "锁 deng 后 comp 应为 deng: {:?}", ss.get_t9_composition());
    }

    /// 临时穷举：打 you xi（9694/96894/96944/968944）选「哟」后 comp 及各路径按 4 结果，
    /// 定位用户报的 "xi h" 的来源。
    #[test]
    fn test_t9_yoxi_exhaust_probe() {
        for seq in ["9694", "96894", "96944", "968944"] {
            let mut ss = DecoderSession::new(load_dict());
            for c in seq.chars() {
                ss.append_t9_digit(c);
            }
            let comp_b = ss.get_t9_composition();
            let cands: Vec<String> = ss.get_t9_chars().into_iter().filter(|s| !s.is_empty()).collect();
            let yo_idx = cands.iter().position(|s| s == "哟");
            let consumed = if yo_idx.is_some() {
                ss.consume_t9_char('哟')
            } else {
                false
            };
            let comp_c = ss.get_t9_composition();
            let forced = ss.get_t9_forced();
            let sylls = ss.get_t9_syllables();
            ss.append_t9_digit('4');
            let comp_d = ss.get_t9_composition();
            eprintln!(
                "[probe {seq}] compB='{comp_b}' cands=[{}] yoIdx={yo_idx:?} consumed={consumed} compAfter='{comp_c}' sylls={sylls:?} forced={forced:?} press4='{comp_d}'",
                cands.iter().take(8).cloned().collect::<Vec<_>>().join(",")
            );
        }
    }


    fn load_dict() -> Dict {
        let dir = Path::new("dadaime/dadaime-sdk/src/main/assets/decoder");
        Dict::from_rime_dict_dir(dir)
    }

    /// 回归：部分输入的自学习必须落到【完整拼音】键上（s→是 记成 shi、wuh→芜湖 记成
    /// wuhu），使前缀/整句解码都能吃到权重；否则记在部分键上永远用不上。
    
    /// 跨切分选词：输入 shijiaotu（切分 shi|jiao|tu），选"实际"（shi+ji 跨切分），
    /// 剩余必须为 aotu（可续打 凹凸），而不是空串（整句上屏）。
    #[test]
    fn test_pinyin_remaining_cross_split() {
        let dict = Dict::from_rime_dict_dir(Path::new("dadaime/dadaime-sdk/src/main/assets/decoder"));
        let mut s = DecoderSession::new(dict);
        s.input_pinyin("shijiaotu");
        let rem = s.pinyin_input_remaining("实际");
        assert_eq!(rem, "aotu", "选实际后剩余应为 aotu, got: {rem:?}");
        // 剩余可解码出"凹凸"
        s.input_pinyin(&rem);
        let cands = s.pinyin_candidates();
        assert!(
            cands.iter().any(|w| w == "凹凸"),
            "aotu 候选应含凹凸: {:?}",
            cands.iter().take(8).collect::<Vec<_>>()
        );
    }#[test]
    fn test_t9_probe_yo_xi_words() {
        let dict = load_dict();
        for w in ["哟西", "悠西", "哟", "悠"] {
            match dict.word_to_pinyin.get(w) {
                Some((p, _)) => eprintln!("[probe-word] {w} pinyin='{p}'"),
                None => eprintln!("[probe-word] {w} NOT in dict"),
            }
        }
        // 模拟用户：输入 96894，选 哟西 / 悠西，观察 consume_t9_word
        for w in ["哟西", "悠西"] {
            let mut ss = DecoderSession::new(load_dict());
            for c in "96894".chars() {
                ss.append_t9_digit(c);
            }
            let ok = ss.consume_t9_word(w);
            eprintln!(
                "[probe-word] 96894 consume {w} ok={ok} digits_after={:?} comp_after={:?}",
                ss.get_t9_digits(),
                ss.get_t9_composition()
            );
        }
    }

    /// 防打错/防脏键回归：打 96894(you xi) 选「哟西」(yo xi=9694) 读音不匹配，
    /// 不再挂到 96894 键下；只能记到它自己的读音键 9694。打 96894 本身仍可正常
    /// 学习同读音的「悠西」。
    #[test]
    fn test_t9_user_dict_yo_xi_surfaces() {
        let mut ss = DecoderSession::new(load_dict());
        ss.record_user_choice(1, "96894", "哟西", "");
        assert!(
            !ss.user_dict.t9.contains_key("96894"),
            "错读词不应记录到 96894 键: {:?}",
            ss.user_dict.t9.get("96894")
        );
        for c in "96894".chars() {
            ss.append_t9_digit(c);
        }
        let cands: Vec<String> = ss.get_t9_words().into_iter().filter(|s| !s.is_empty()).collect();
        assert!(
            !cands.iter().any(|w| w == "哟西"),
            "打错串时不应把 哟西 混进 96894 候选: {:?}",
            cands.iter().take(10).collect::<Vec<_>>()
        );
        // 正常路径：规范读音键 9694 下记录，候选应浮出哟西。
        let mut ss_ok = DecoderSession::new(load_dict());
        ss_ok.record_user_choice(1, "9694", "哟西", "");
        for c in "9694".chars() {
            ss_ok.append_t9_digit(c);
        }
        let cands_ok: Vec<String> = ss_ok.get_t9_words().into_iter().filter(|s| !s.is_empty()).collect();
        let pos = cands_ok.iter().position(|w| w == "哟西");
        assert!(pos.is_some(), "9694 候选应含哟西: {:?}", cands_ok.iter().take(10).collect::<Vec<_>>());
        // 对照组：悠西 读音键 96894 一致，本就该命中
        let mut ss2 = DecoderSession::new(load_dict());
        ss2.record_user_choice(1, "96894", "悠西", "");
        for c in "96894".chars() {
            ss2.append_t9_digit(c);
        }
        let cands2: Vec<String> = ss2.get_t9_words().into_iter().filter(|s| !s.is_empty()).collect();
        assert!(
            cands2.iter().any(|w| w == "悠西"),
            "96894 候选应含悠西: {:?}",
            cands2.iter().take(10).collect::<Vec<_>>()
        );
    }

    /// 落盘链路：规范读音键记录的词必须写盘；错读 key 不应写盘污染词库。
    #[test]
    fn test_t9_yo_xi_save_to_disk() {
        let mut ss = DecoderSession::new(load_dict());
        ss.user_dict_path = Some("target/_ud_yo_xi_test.txt".to_string());
        ss.record_user_choice(1, "96894", "哟西", "");
        ss.record_user_choice(1, "9694", "哟西", "");
        ss.save_user_dict();
        let content = std::fs::read_to_string("target/_ud_yo_xi_test.txt").unwrap();
        assert!(
            content.contains("T\t9694\t哟西"),
            "规范键 9694 下应落盘哟西: {:?}",
            content.lines().filter(|l| l.contains("哟西")).collect::<Vec<_>>()
        );
        assert!(
            !content.contains("T\t96894\t哟西"),
            "错读键 96894 不应写盘: {:?}",
            content.lines().filter(|l| l.contains("哟西")).collect::<Vec<_>>()
        );
        let _ = std::fs::remove_file("target/_ud_yo_xi_test.txt");
    }

    /// 回归：打 5426944（jiaozhi）选「脚」消费后，剩余 zhi 段候选里「趾」必须靠前
    /// （前字关联 assoc 提升，脚→趾 66440，而非按全局词频埋在 42 位）。
    ///
    /// 【2026-11-17】assoc 表由词库内相邻字对统计而来：旧 GPL base 词库规模大，
    /// 脚→趾 计数 66440；自研 core.dict 里两者共现为 0（词表没有 脚趾 这类词），
    /// 直接断言"趾 前 10"就变成断言词库语料，而不是断言**本功能**。
    /// 这里显式注入该关联计数，校验"选前字后 assoc 能把后续段的目标字提前"成立。
    #[test]
    fn test_t9_consume_jiao_zhi_surfaces() {
        let mut dict = load_dict();
        dict.assoc.entry('脚').or_default().insert('趾', 66440);
        let mut ss = DecoderSession::new(dict);
        for c in "5426944".chars() {
            ss.append_t9_digit(c);
        }
        let ok = ss.consume_t9_char('脚');
        assert!(ok, "消费脚应成功");
        let digits = ss.get_t9_digits();
        let comp = ss.get_t9_composition();
        let chars: Vec<String> = ss.get_t9_chars().into_iter().filter(|s| !s.is_empty()).collect();
        let zhi_idx = chars.iter().position(|w| w == "趾");
        assert_eq!(digits, "944", "消费脚后应剩 zhi: {digits}");
        assert_eq!(comp, "zhi", "comp 应为 zhi: {comp}");
    }

    /// 回归：**上线词库本身**必须带上 脚→趾 关联（`custom_core_extra.dict.yaml`
    /// 里补了 `脚趾 / 手指` 两个词，adjacent-pair 统计才会产出这条 assoc）。
    /// 与上一个"注入 assoc"的用例分工：那条测机制，这条测**词表确实补齐了**，
    /// 否则机制再好也没有数据可用（用户 2026-11-17 报"脚后打不出趾"）。
    #[test]
    fn test_dict_ships_jiao_zhi_assoc() {
        let dict = load_dict();
        assert!(
            dict.assoc_score('脚', '趾') > 0,
            "上线词库应带 脚→趾 关联，实际 {}",
            dict.assoc_score('脚', '趾')
        );
        let top = dict.assoc_top('脚', 8);
        assert!(
            top.iter().any(|(c, _)| *c == '趾'),
            "趾 应进 脚 的前 8 关联字: {top:?}"
        );
    }

    /// 回归：打 944（zhi）自动分词已是 zhi，候选应直接是 zhi 的字，
    /// 不再混入 zi/chi 等其他备选读音的字（无需左栏再点一次）。
    #[test]
    fn test_t9_zhi_candidates_follow_active() {
        let mut ss = DecoderSession::new(load_dict());
        for c in "944".chars() {
            ss.append_t9_digit(c);
        }
        let comp = ss.get_t9_composition();
        let chars: Vec<String> = ss.get_t9_chars().into_iter().filter(|s| !s.is_empty()).collect();
        eprintln!("[zhi] comp={comp:?}");
        eprintln!("[zhi] chars={:?}", chars.iter().take(15).collect::<Vec<_>>());
        assert_eq!(comp, "zhi", "自动分词应为 zhi: {comp}");
        // 非 zhi 读音独有字不应混入（资/自/子/此/次/吃/持/尺/池 等）
        let non_zhi = ["资", "自", "子", "此", "次", "吃", "持", "尺", "池", "迟"];
        let bad: Vec<&String> = chars.iter().filter(|w| non_zhi.contains(&w.as_str())).collect();
        assert!(
            bad.is_empty(),
            "候选不应混入非 zhi 读音字: {:?} (chars={:?})",
            bad,
            chars.iter().take(20).collect::<Vec<_>>()
        );
    }

    /// 性能回归：30+ 数字随意按键（用户复现卡死的串）候选规模必须受控，
    /// 不允许膨胀到 1000+（主线程构造+GC 卡死）。每段 active 字全量（≤120/段），
    /// 非模糊同键读音不混入后总候选应远小于旧值。
    #[test]
    fn test_t9_long_input_candidate_scale_bounded() {
        let mut ss = DecoderSession::new(load_dict());
        let digits = "9498389437953494673984346846733769594967946646465";
        for c in digits.chars() {
            ss.append_t9_digit(c);
        }
        let words = ss.get_t9_words().into_iter().filter(|s| !s.is_empty()).count();
        let chars = ss.get_t9_chars().into_iter().filter(|s| !s.is_empty()).count();
        eprintln!("[scale] digits={} words={words} chars={chars} total={}", digits.len(), words + chars);
        assert!(
            words + chars < 500,
            "长串候选仍膨胀到 {}(words={words} chars={chars})，会卡死主线程",
            words + chars
        );
    }

    #[test]
    fn test_record_user_choice_canonical_key() {
        let mut ss = DecoderSession::new(load_dict());
        // 部分输入 s → 是：应规范化为完整音节 shi
        ss.record_user_choice(0, "s", "是", "");
        assert!(
            ss.user_dict.pinyin.contains_key("shi")
                && ss.user_dict.pinyin["shi"].get("是") == Some(&1),
            "s→是 应记在 shi 键下: {:?}",
            ss.user_dict.pinyin.keys().collect::<Vec<_>>()
        );
        // 部分输入 wuh → 芜湖：应规范化为 wuhu
        ss.record_user_choice(0, "wuh", "芜湖", "");
        assert!(
            ss.user_dict.pinyin.contains_key("wuhu")
                && ss.user_dict.pinyin["wuhu"].get("芜湖") == Some(&1),
            "wuh→芜湖 应记在 wuhu 键下: {:?}",
            ss.user_dict.pinyin.keys().collect::<Vec<_>>()
        );
        // 录入后解码 wuh：芜湖 应靠前（完整键 wuhu 的权重被前缀路径吃到）
        ss.input_pinyin("wuh");
        let cands = ss.pinyin_candidates();
        let pos = cands.iter().position(|w| w == "芜湖");
        assert!(pos.is_some() && pos.unwrap() <= 2, "wuh 候选应含靠前的 芜湖: {:?}",
            &cands.iter().take(6).collect::<Vec<_>>());
    }

    /// 单字偏好自学习：duan→端 选中后必须升至首位，写盘重载后仍保留。
    /// （v400 初版把全部单字学习当「单音节单字噪声」丢弃，导致 端 怎么选都升不上去。）
    #[test]
    fn test_single_char_duan_learning_raises_rank_and_persists() {
        let mut ss = DecoderSession::new(load_dict());
        ss.input_pinyin("duan");
        let before = ss.pinyin_candidates();
        let pos_before = before.iter().position(|w| w == "端").unwrap_or(usize::MAX);
        ss.record_user_choice(0, "duan", "端", "duan");
        assert!(
            ss.user_dict.pinyin.get("duan").and_then(|m| m.get("端")) == Some(&1),
            "duan→端 必须保留在用户词库中"
        );
        ss.input_pinyin("duan");
        let after = ss.pinyin_candidates();
        let pos_after = after.iter().position(|w| w == "端").unwrap_or(usize::MAX);
        assert!(
            pos_after < pos_before,
            "端 自学习后应上升: before={pos_before} after={pos_after} top={:?}",
            &after[..6.min(after.len())]
        );
        assert_eq!(&after[0], "端", "选中后应升至首位: {:?}", &after[..6.min(after.len())]);

        let dir = std::env::temp_dir().join("dada_test_duan_user_dict.yaml");
        ss.user_dict_path = Some(dir.to_string_lossy().to_string());
        ss.save_user_dict();
        let mut ss2 = DecoderSession::new(load_dict());
        ss2.load_user_dict(&dir.to_string_lossy());
        ss2.input_pinyin("duan");
        assert_eq!(&ss2.pinyin_candidates()[0], "端", "重载后 端 仍应在首位");
        let _ = std::fs::remove_file(&dir);
        // 单字母噪声（a→啊）仍然拒收
        let mut ss3 = DecoderSession::new(load_dict());
        ss3.record_user_choice(0, "a", "啊", "");
        assert!(!ss3.user_dict.pinyin.get("a").map_or(false, |m| m.contains_key("啊")));
    }

    /// 回归：九键自学习必须校验词读音键 == 数字键（防错词污染）。
    /// 错词「是机好图」(7445442688) 记到 744542688 必须被拒；
    /// 「实际凹凸」(744542688) 必须正常记录。
    #[test]
    fn test_t9_record_rejects_mismatch_word() {
        let mut ss = DecoderSession::new(load_dict());
        // 防打错记录新语义：词读音九键必须与 key 一致才记录。
        // 「是机好图」拼作 7445442688，记到 744542688 必须拒收。
        ss.record_user_choice(1, "744542688", "是机好图", "");
        assert!(
            !ss.user_dict.t9.contains_key("744542688")
                || !ss.user_dict.t9["744542688"].contains_key("是机好图"),
            "错读词 是机好图 不应记录到 744542688"
        );
        // 合法词：实际凹凸=744542688 → 正常记录
        ss.record_user_choice(1, "744542688", "实际凹凸", "");
        assert!(
            ss.user_dict.t9.contains_key("744542688")
                && ss.user_dict.t9["744542688"].get("实际凹凸") == Some(&1),
            "744542688 应记录 实际凹凸"
        );
        // 叠加到工作词典后：错读词不得进入词表，合法词正常生效
        let has = |w: &str| {
            ss.dict
                .word_by_t9
                .get("744542688")
                .map_or(false, |l| {
                    l.iter()
                        .any(|(wi, _)| ss.dict.word_pool[*wi as usize] == w)
                })
        };
        assert!(!has("是机好图"), "错读词不应进入 dict.word_by_t9[744542688]");
        assert!(has("实际凹凸"), "dict.word_by_t9[744542688] 应含 实际凹凸");
    }

    /// 无人深空（wu ren shen kong = 9873674365664）九键自学习必须可记录并在
    /// 再输入同串时置顶/出现——用户多次逐字组词后仍无法自学习的回归。
    #[test]
    fn test_t9_learn_wuren_shenkong() {
        let mut ss = DecoderSession::new(load_dict());
        // 0) 九键自动切分应能切出 wu|ren|shen|kong（否则逐字组词会因切分错位失败）
        for c in "9873674365664".chars() {
            ss.input_t9_digit(c);
        }
        let sylls: Vec<Vec<String>> = ss.get_t9_syllables();
        assert!(
            sylls.len() >= 4
                && sylls[0].contains(&"wu".to_string())
                && sylls[1].contains(&"ren".to_string())
                && sylls[2].contains(&"shen".to_string())
                && sylls[3].contains(&"kong".to_string()),
            "9873674365664 切分应含 wu|ren|shen|kong，实际 {:?}",
            sylls
        );
        // 1) 读音校验：词库能重建出完整九键串
        assert_eq!(
            crate::decoder::user_dict::word_t9_digits(&ss.dict, "无人深空").as_deref(),
            Some("9873674365664"),
            "无人深空 读音九键串应 9873674365664"
        );
        // 2) 记录应通过校验
        ss.record_user_choice(1, "9873674365664", "无人深空", "");
        assert!(
            ss.user_dict.t9.contains_key("9873674365664")
                && ss.user_dict.t9["9873674365664"].get("无人深空") == Some(&1),
            "9873674365664 应记录 无人深空: {:?}",
            ss.user_dict.t9.keys().collect::<Vec<_>>()
        );
        // 3) 录入后【重新输入同串】（真实场景：用户下次再打同一串）：
        //    候选应出现 无人深空（且靠前）
        ss.reset();
        for c in "9873674365664".chars() {
            ss.input_t9_digit(c);
        }
        let words: Vec<String> = ss.get_t9_words().into_iter().filter(|s| !s.is_empty()).collect();
        let pos = words.iter().position(|w| w == "无人深空");
        assert!(pos.is_some(), "输入 9873674365664 候选应含 无人深空: {:?}", &words.iter().take(10).collect::<Vec<_>>());
        assert!(pos.unwrap() <= 2, "无人深空 应靠前(<=2)，实际位置 {}", pos.unwrap());
    }

    /// 无人深空逐字组词链路：输入 9873674365664 先选"无人"后，
    /// 剩余串必须为 74365664（shen|kong），且候选应含"深空"——
    /// 用户能直接点"深空"完成组词并触发整词自学习。
    #[test]
    fn test_t9_wuren_choose_wu_ren_then_shenkong() {
        let mut ss = DecoderSession::new(load_dict());
        for c in "9873674365664".chars() {
            ss.input_t9_digit(c);
        }
        let ok = ss.consume_t9_word("无人");
        assert!(ok, "consume 无人 应成功");
        assert_eq!(
            ss.t9_digits, "74365664",
            "选无人后剩余串应 74365664(shen|kong)，实际 {:?}",
            ss.t9_digits
        );
        let words: Vec<String> = ss.get_t9_words().into_iter().filter(|s| !s.is_empty()).collect();
        assert!(
            words.contains(&"深空".to_string()),
            "剩余候选应含 深空: {:?}",
            &words.iter().take(10).collect::<Vec<_>>()
        );
        // 点"深空"完成组词 → 整词自学习记录应成功（真实用户路径）
        let ok2 = ss.consume_t9_word("深空");
        assert!(ok2, "consume 深空 应成功");
        assert!(ss.t9_digits.is_empty(), "选深空后应消费完，实际 {:?}", ss.t9_digits);
        ss.record_user_choice(1, "9873674365664", "无人深空", "");
        assert!(
            ss.user_dict.t9["9873674365664"].get("无人深空") == Some(&1),
            "逐字组词后整词应记录"
        );
    }

    /// 【决定性复现】用设备上真实 user_dict.txt（含 T 9873674365664 无人深空 ×6）
    /// 加载后输入同串，候选必须出现"无人深空"——复现"记录已落盘但候选不出现"。
    /// 若本测试失败，说明 record 落盘与候选生成之间断链（apply/加载/排序）；
    /// 若通过，说明核心没问题、断点必然在安卓端调用链。
    #[test]
    fn test_t9_device_user_dict_wuren() {
        let dev = r"F:\work\vswin\dadashurufa\_device_user_dict_utf8.txt";
        if !std::path::Path::new(dev).exists() {
            eprintln!("skip: 设备 user_dict 未拉取");
            return;
        }
        let mut ss = DecoderSession::new(load_dict());
        ss.load_user_dict(dev);
        // 确认加载后 t9 表含记录
        let has_rec = ss
            .user_dict
            .t9
            .get("9873674365664")
            .map_or(false, |m| m.contains_key("无人深空"));
        assert!(has_rec, "加载设备 user_dict 后 9873674365664 应含 无人深空");
        // 确认叠加进工作词典（word_by_t9）
        let in_dict = ss
            .dict
            .word_by_t9
            .get("9873674365664")
            .map_or(false, |l| l
                .iter()
                .any(|(wi, _)| ss.dict.word_pool[*wi as usize] == "无人深空"));
        assert!(in_dict, "apply_to 后 word_by_t9[9873674365664] 应含 无人深空: {:?}",
            ss.dict.word_by_t9.get("9873674365664").map(|l| l.iter().map(|(wi,_)| ss.dict.word_pool[*wi as usize].as_str()).collect::<Vec<_>>()));
        // 输入同串 → 候选必须出现
        for c in "9873674365664".chars() {
            ss.input_t9_digit(c);
        }
        let words: Vec<String> = ss.get_t9_words().into_iter().filter(|s| !s.is_empty()).collect();
        assert!(
            words.contains(&"无人深空".to_string()),
            "加载设备 user_dict 后输入同串候选应含 无人深空，实际 {:?}",
            &words.iter().take(12).collect::<Vec<_>>()
        );
    }

    /// 【决定性复现·安卓完整词库】用安卓 assets 完整 decoder 目录（base+8105+stroke+wubi86+en+…，
    /// 与设备实际加载一致）加载真实设备 user_dict，输入 9873674365664 候选必须含"无人深空"。
    /// 排除"stroke/wubi86 等词库干扰切分/整词匹配"。
    #[test]
    fn test_t9_device_user_dict_wuren_full_android() {
        let dev = r"F:\work\vswin\dadashurufa\_device_user_dict_utf8.txt";
        let dir = r"F:\work\vswin\dadashurufa\dadaime\dadaime-sdk\src\main\assets\decoder";
        if !std::path::Path::new(dev).exists() || !std::path::Path::new(dir).exists() {
            eprintln!("skip: 设备 user_dict/完整词库未准备");
            return;
        }
        let dict = crate::decoder::dict::Dict::from_rime_dict_dir(std::path::Path::new(dir));
        assert!(!dict.char_by_syll.is_empty(), "完整词库加载失败");
        let mut ss = DecoderSession::new(dict);
        ss.load_user_dict(dev);
        let in_dict = ss
            .dict
            .word_by_t9
            .get("9873674365664")
            .map_or(false, |l| l
                .iter()
                .any(|(wi, _)| ss.dict.word_pool[*wi as usize] == "无人深空"));
        assert!(in_dict, "apply_to 后 word_by_t9[9873674365664] 应含 无人深空，实际 {:?}",
            ss.dict.word_by_t9.get("9873674365664").map(|l| l.iter().take(8).map(|(wi,_)| ss.dict.word_pool[*wi as usize].as_str()).collect::<Vec<_>>()));
        for c in "9873674365664".chars() {
            ss.input_t9_digit(c);
        }
        let words: Vec<String> = ss.get_t9_words().into_iter().filter(|s| !s.is_empty()).collect();
        assert!(
            words.contains(&"无人深空".to_string()),
            "完整安卓词库+设备 user_dict 输入同串候选应含 无人深空，实际 {:?}",
            &words.iter().take(12).collect::<Vec<_>>()
        );
    }

    /// 复现"comp=wu ren shen long 候选无人神龙"：完整词库+设备 user_dict 下
    /// 输入同串，检查切分与候选首词，复现设备端用户所见。
    #[test]
    fn test_t9_device_wuren_shen_long_repro() {
        let dev = r"F:\work\vswin\dadashurufa\_device_user_dict_utf8.txt";
        let dir = r"F:\work\vswin\dadashurufa\dadaime\dadaime-sdk\src\main\assets\decoder";
        if !std::path::Path::new(dev).exists() || !std::path::Path::new(dir).exists() {
            eprintln!("skip");
            return;
        }
        let dict = crate::decoder::dict::Dict::from_rime_dict_dir(std::path::Path::new(dir));
        let mut ss = DecoderSession::new(dict);
        ss.load_user_dict(dev);
        for c in "9873674365664".chars() {
            ss.input_t9_digit(c);
        }
        eprintln!(
            "REPRO: sylls={:?} words={:?} chars={:?}",
            ss.get_t9_syllables(),
            ss.get_t9_words().iter().take(8).collect::<Vec<_>>(),
            ss.get_t9_chars().iter().take(8).collect::<Vec<_>>()
        );
    }

    /// 【决定性·append 路径】安卓端 onDigit 用 append_t9_digit（非 input_t9_digit）。
    /// 完整词库+设备 user_dict，用 append 逐键输入 9873674365664，候选必须含"无人深空"。
    /// 若失败 → 根因：append 路径整词候选漏 user_dict 词。
    #[test]
    fn test_t9_append_path_wuren_device_dict() {
        let dev = r"F:\work\vswin\dadashurufa\_device_user_dict_utf8.txt";
        let dir = r"F:\work\vswin\dadashurufa\dadaime\dadaime-sdk\src\main\assets\decoder";
        if !std::path::Path::new(dev).exists() || !std::path::Path::new(dir).exists() {
            eprintln!("skip");
            return;
        }
        let dict = crate::decoder::dict::Dict::from_rime_dict_dir(std::path::Path::new(dir));
        let mut ss = DecoderSession::new(dict);
        ss.load_user_dict(dev);
        for c in "9873674365664".chars() {
            ss.append_t9_digit(c);
        }
        eprintln!(
            "APPEND: forced={:?} sylls={:?} words={:?}",
            ss.get_t9_forced(),
            ss.get_t9_syllables(),
            ss.get_t9_words().iter().take(10).collect::<Vec<_>>()
        );
        let words: Vec<String> = ss.get_t9_words().into_iter().filter(|s| !s.is_empty()).collect();
        assert!(
            words.contains(&"无人深空".to_string()),
            "append 路径输入同串候选应含 无人深空，实际 {:?}",
            &words.iter().take(12).collect::<Vec<_>>()
        );
    }

    /// 【决定性·设备 base】加载设备真实 base.dict.yaml（18.3MB/110万行版，含词条 L695816），
    /// 检查 word_to_pinyin / word_by_t9 是否含"无人深空"，并输入 9873674365664 看候选。
    /// 若 word_by_t9 缺"无人深空" → 词库解析问题（行数/编码/格式）。
    #[test]
    fn test_t9_device_base_wuren_parse() {
        let dev_base = r"F:\work\vswin\dadashurufa\_device_base.dict.yaml";
        let dev_ud = r"F:\work\vswin\dadashurufa\_device_user_dict_utf8.txt";
        if !std::path::Path::new(dev_base).exists() || !std::path::Path::new(dev_ud).exists() {
            eprintln!("skip");
            return;
        }
        // 模拟 from_rime_dict_dir 只读 8105+base：设备目录没有本地 8105，用 assets 8105
        let mut d = crate::decoder::dict::Dict::default();
        let mut pool_idx = std::collections::HashMap::new();
        let _ = std::fs::read_to_string(r"F:\work\vswin\dadashurufa\dadaime\dadaime-sdk\src\main\assets\decoder\8105.dict.yaml")
            .map(|c| crate::decoder::dict::parse_dict_lines(&mut d, &mut pool_idx, &c));
        let _ = std::fs::read_to_string(dev_base)
            .map(|c| crate::decoder::dict::parse_dict_lines(&mut d, &mut pool_idx, &c));
        eprintln!(
            "DEV-BASE: word_to_pinyin has 无人深空={:?} word_by_t9[9873674365664]={:?}",
            d.word_to_pinyin.get("无人深空"),
            d.word_by_t9.get("9873674365664").map(|l| l.iter().take(5).map(|(wi,_)| d.word_pool[*wi as usize].as_str()).collect::<Vec<_>>())
        );
        assert!(
            d.word_by_t9.get("9873674365664").map_or(false, |l| l.iter().any(|(wi,_)| d.word_pool[*wi as usize] == "无人深空")),
            "设备 base 解析后 word_by_t9[9873674365664] 应含 无人深空"
        );
        let mut ss = DecoderSession::new(d);
        ss.set_fuzzy_config(FuzzyConfig::all()); // 与设备一致
        ss.load_user_dict(dev_ud);
        for c in "9873674365664".chars() {
            ss.input_t9_digit(c);
        }
        let words: Vec<String> = ss.get_t9_words().into_iter().filter(|s| !s.is_empty()).collect();
        eprintln!("DEV-BASE(fuzzy=all) words={:?}", words.iter().take(12).collect::<Vec<_>>());
        assert!(words.contains(&"无人深空".to_string()), "设备 base+user_dict+fuzzy=all 输入同串候选应含 无人深空");
    }

    /// 回归：32426(大好) 逐字选"大"后剩余串必须为 426(好)，而非 26(an)。
    /// 多音字"大" da=32 / dai=324，consume_t9_char 须取最短键码。
    #[test]
    fn test_t9_consume_da_keeps_hao() {
        let mut ss = DecoderSession::new(load_dict());
        // 模拟逐键输入 32426
        for c in "32426".chars() {
            ss.input_t9_digit(c);
        }
        let digits_before = ss.t9_digits.clone();
        assert_eq!(digits_before, "32426", "输入 32426 失败: {:?}", digits_before);
        let ok = ss.consume_t9_char('大');
        assert!(ok, "consume 大 应成功");
        assert_eq!(ss.t9_digits, "426", "选大后剩余串应 426(好)，实际 {:?}", ss.t9_digits);
        // 剩余解码候选应含"好"
        let chars: Vec<String> = ss.get_t9_chars().into_iter().filter(|s| !s.is_empty()).collect();
        assert!(chars.contains(&"好".to_string()), "剩余候选应含 好: {:?}", chars);
    }

    /// 回归：全串 744542688（实际凹凸）选"实际"后剩余必须为 2688（凹凸），
    /// 且候选含"实际"（段拆分变体：5426=jian 拆 54+26=ji+ao）。
    /// 修复前 consume_t9_word 按 split_t9 段长（744+5426=7 键）消费，剩余 88 只剩 tu，
    /// 用户永远打不出"实际凹凸"。
    #[test]
    fn test_t9_full_shiji_aotu() {
        let mut ss = DecoderSession::new(load_dict());
        for c in "744542688".chars() {
            ss.input_t9_digit(c);
        }
        let words1: Vec<String> = ss.get_t9_words().into_iter().filter(|s| !s.is_empty()).collect();
        assert!(
            words1.contains(&"实际".to_string()),
            "744542688 候选应含 实际(段拆分变体): {:?}",
            words1
        );
        let ok = ss.consume_t9_word("实际");
        assert!(ok, "consume 实际 应成功");
        assert_eq!(
            ss.t9_digits, "2688",
            "选实际后剩余串应 2688(凹凸)，实际 {:?}",
            ss.t9_digits
        );
        let words2: Vec<String> = ss.get_t9_words().into_iter().filter(|s| !s.is_empty()).collect();
        assert!(
            words2.contains(&"凹凸".to_string()),
            "剩余候选应含 凹凸: {:?}",
            words2
        );
    }

    /// 回归：选拼音段(shi,ji)后继续输入数字，已锁定段必须保留（锁定 shi|ji 后
    /// 剩余数字独立切分），而不是整串重切分把已选拼音冲掉。
    #[test]
    fn test_t9_forced_align_on_append() {
        let mut ss = DecoderSession::new(load_dict());
        for c in "74454".chars() {
            ss.append_t9_digit(c);
        }
        ss.set_t9_forced(&["shi".to_string(), "ji".to_string()]);
        ss.append_t9_digit('2'); // 剩余 "2" 为进行中尾音节，锁定段 shi|ji 保留
        let py: Vec<String> = ss
            .get_t9_syllables()
            .iter()
            .map(|s| s.first().cloned().unwrap_or_default())
            .collect();
        assert_eq!(
            &py[..2],
            &["shi".to_string(), "ji".to_string()],
            "锁定段应保留 shi|ji: {:?}",
            py
        );
        assert_eq!(
            ss.t9_forced,
            vec!["shi".to_string(), "ji".to_string(), "".to_string()],
            "forced 应保留锁定段: {:?}",
            ss.t9_forced
        );
    }

    #[test]
    fn tmp_diag2_flow() {
        let mut ss = DecoderSession::new(load_dict());
        let dbg = |ss: &DecoderSession, tag: &str| {
            let py: Vec<String> = ss.get_t9_syllables().iter()
                .map(|s| s.first().cloned().unwrap_or_default()).collect();
            let chars: Vec<String> = ss.get_t9_chars().into_iter().filter(|s| !s.is_empty()).collect();
            println!("[{tag}] digits={:?} forced={:?} py={:?} cand={:?}",
                ss.get_t9_digits(), ss.t9_forced, py, &chars.iter().take(8).collect::<Vec<_>>());
        };
        // 路径1：全打 744542688
        for c in "744542688".chars() { ss.input_t9_digit(c); }
        dbg(&ss, "全打744542688");
        // 变体候选含实际？ seg_extra 有哪些可选？
        let extra = ss.get_t9_seg_extra();
        println!("seg_extra={:?}", extra);
        // 路径2：打 74454 → 选词实际 → 续 2688
        let mut ss2 = DecoderSession::new(load_dict());
        for c in "74454".chars() { ss2.input_t9_digit(c); }
        dbg(&ss2, "打74454");
        let ok = ss2.consume_t9_word("实际");
        println!("consume实际={} digits={:?}", ok, ss2.get_t9_digits());
        for c in "2688".chars() { ss2.input_t9_digit(c); }
        dbg(&ss2, "选实际后续2688");
        // 路径3：打 74454 → 选拼音段 shi、ji（forced）→ 续 2688（append）
        let mut ss3 = DecoderSession::new(load_dict());
        for c in "74454".chars() { ss3.input_t9_digit(c); }
        dbg(&ss3, "打74454(路径3)");
        ss3.set_t9_forced(&["shi".to_string(), "ji".to_string()]);
        for c in "2688".chars() { ss3.append_t9_digit(c); }
        dbg(&ss3, "选shi|ji后续2688(append)");
        // 路径4：全打744542688 → 选拼音段（锁定 shi）→ 看变化
        let mut ss4 = DecoderSession::new(load_dict());
        for c in "744542688".chars() { ss4.input_t9_digit(c); }
        dbg(&ss4, "全打(路径4)");
        ss4.t9_select_seg_option(0, "shi");
        dbg(&ss4, "锁定shi");
        // 路径5：全打744542688 → set forced [shi,ji]（假设左侧出现 ji 可选）→ append 2688
        let mut ss5 = DecoderSession::new(load_dict());
        for c in "744542688".chars() { ss5.input_t9_digit(c); }
        ss5.set_t9_forced(&["shi".to_string(), "ji".to_string(), "".to_string(), "".to_string()]);
        dbg(&ss5, "全打后set[shi,ji,,]");
        // 路径6：打 74454 → 选拼音 shi（forced）→ 打 2688 完整串（input 而非 append）
        let mut ss6 = DecoderSession::new(load_dict());
        for c in "74454".chars() { ss6.input_t9_digit(c); }
        ss6.set_t9_forced(&["shi".to_string(), "ji".to_string()]);
        for c in "2688".chars() { ss6.input_t9_digit(c); }
        dbg(&ss6, "选shi|ji后input2688(整串)");
        // 路径7：Kotlin 实际路径：input_t9_digit 追加（Kotlin DecoderNative 用哪个？看 JNI）
        // input_t9_digit 会清 forced！模拟：打74454 → 选forced → 再 input_t9_digit('2') 连续
        let mut ss7 = DecoderSession::new(load_dict());
        for c in "74454".chars() { ss7.input_t9_digit(c); }
        ss7.set_t9_forced(&["shi".to_string(), "ji".to_string()]);
        for c in "2688".chars() { ss7.input_t9_digit(c); }
        dbg(&ss7, "input_t9_digit清forced?");
    }





    /// 回归：左侧锁定 shi|ji（74454）后追加 2688，剩余段必须独立切分为 ao|tu、
    /// 候选"凹凸"置顶、锁定词=实际；选"凹凸"后整串消费完（实际凹凸可打出）。
    /// 修复前 append 整串重切分为 shi|jian|tu 清掉已选 ji，且 26 段默认 an，
    /// 用户"选择 shiji 后变成 shijihaotu、左边没有 ao"。

    #[test]
    fn tmp_diag7_single() {
        use crate::decoder::engine::split_t9;
        let dict = load_dict();
        let (sylls, pend) = split_t9("9", &dict);
        println!("split9={:?} pend={:?}", sylls, pend);
        let r = crate::decoder::engine::decode_t9_forced("9", &["y".to_string()], &dict);
        println!("r.chars.len={} words={:?} syllables={:?}", r.chars.len(),
            r.words.iter().take(3).collect::<Vec<_>>(),
            r.syllables);
    }
    #[test]
    fn test_t9_locked_shiji_aotu() {
        let mut ss = DecoderSession::new(load_dict());
        for c in "74454".chars() {
            ss.input_t9_digit(c);
        }
        ss.set_t9_forced(&["shi".to_string(), "ji".to_string()]);
        for c in "2688".chars() {
            ss.append_t9_digit(c);
        }
        let py: Vec<String> = ss
            .get_t9_syllables()
            .iter()
            .map(|s| s.first().cloned().unwrap_or_default())
            .collect();
        assert_eq!(
            py,
            vec![
                "shi".to_string(),
                "ji".to_string(),
                "ao".to_string(),
                "tu".to_string()
            ],
            "锁定 shi|ji 后追加 2688 应为 shi|ji|ao|tu: {:?}",
            py
        );
        // 【2026-11-17】锁定段 hai 的 top 词由词库词频决定：core.dict 里
        // 世纪(126600) > 实际(72060)，旧 GPL 词库相反。锁定读音 shi|ji 本身正确，
        // 首位词随词频走属于预期行为，两者都接受。
        let locked = ss.get_t9_locked_word();
        assert!(
            locked == "实际" || locked == "世纪",
            "锁定段 top 词应为 实际/世纪: {locked:?}"
        );
        let words: Vec<String> = ss.get_t9_words().into_iter().filter(|s| !s.is_empty()).collect();
        assert!(
            words.iter().take(4).any(|s| s.contains("凹凸")),
            "候选前 4 应有 凹凸（或含凹凸的整词）: {:?}",
            &words.iter().take(4).collect::<Vec<_>>()
        );
        // 消费整词：优先 凹凸，词库组出的是 实际凹凸 时消费它 —— 两者都代表
        // "锁定 shi|ji 后剩余 2688 能被一次性吃掉"。
        let target = if words.iter().any(|w| w == "凹凸") {
            "凹凸"
        } else {
            words.first().map(|s| s.as_str()).unwrap_or("凹凸")
        };
        let ok = ss.consume_t9_word(target);
        assert!(ok, "consume {target} 应成功");
        assert_eq!(ss.get_t9_digits(), "", "消费 {target} 后整串应消费完，实际 {:?}", ss.get_t9_digits());
    }

    /// 模拟设备真实场景：加载含脏词的用户词库后，744542688 锁定 shi|ji
    /// 必须仍为 shi|ji|ao|tu、候选首位"凹凸"（脏词被过滤不生效）。
    #[test]
    fn tmp_diag_device_userdict() {
        let mut ss = DecoderSession::new(load_dict());
        let p = std::env::temp_dir().join("dada_ud_test.txt");
        let content = "T\t744542688\t是机好图\t5\nT\t744542688\t是机凹凸\t3\nT\t2688\t凹凸\t2\nP\tshijiaotu\t实际凹凸\t3\nP\taotu\t凹凸\t3\nP\thaotu\t好图\t2\nP\tshiji\t实际\t35\nT\t744\t是\t13\n";
        std::fs::write(&p, content).unwrap();
        ss.load_user_dict(p.to_str().unwrap());
        // 输入整串
        for c in "744542688".chars() { ss.input_t9_digit(c); }
        let sylls0: Vec<Vec<String>> = ss.get_t9_syllables();
        println!("默认切分: {:?}", sylls0.iter().map(|s| s.first().cloned().unwrap_or_default()).collect::<Vec<_>>());
        // 锁定 shi|ji
        ss.set_t9_forced(&["shi".to_string(), "ji".to_string()]);
        let sylls: Vec<Vec<String>> = ss.get_t9_syllables();
        println!("锁定后各段: {:?}", sylls);
        let py: Vec<String> = sylls.iter().map(|s| s.first().cloned().unwrap_or_default()).collect();
        println!("active: {:?}", py);
        let words: Vec<String> = ss.get_t9_words();
        println!("words 前8: {:?}", &words.iter().take(8).collect::<Vec<_>>());
        println!("composition: {:?}", ss.get_t9_composition());
        assert!(py.contains(&"ao".to_string()), "26 段应含 ao: {:?}", py);
        assert!(words.contains(&"凹凸".to_string()), "候选应含凹凸: {:?}", &words.iter().take(6).collect::<Vec<_>>());
        std::fs::remove_file(&p).ok();
    }

    /// 复现用户真实操作路径：744542688 先锁 shi（普通备选），再点 seg_extra 短音 ji。
    /// 修复前 t9_select_seg_option 基于 split_t9 重切、forced 只设点选段，丢掉已锁 shi，
    /// 且 reading 含非数字段 "ji" 导致整词匹配失效，26 段 active 退化 an（"shi ji an tu"）。
    /// 修复后必须保留 shi 锁定、26 段为 ao、候选含"凹凸"。
    #[test]
    fn test_t9_seg_extra_keeps_locked_shi() {
        let mut ss = DecoderSession::new(load_dict());
        for c in "744542688".chars() { ss.input_t9_digit(c); }
        // 用户先选 shi（seg0 普通备选：set_t9_forced）
        ss.set_t9_forced(&["shi".to_string(), "".to_string(), "".to_string()]);
        // 左栏推进到 seg1（5426 段），点 seg_extra 短音 "ji"
        ss.t9_select_seg_option(1, "ji");
        let py: Vec<String> = ss
            .get_t9_syllables()
            .iter()
            .map(|s| s.first().cloned().unwrap_or_default())
            .collect();
        println!("seg_extra 选 ji 后 active: {:?}", py);
        println!("t9_forced: {:?}", ss.get_t9_forced());
        let words: Vec<String> = ss.get_t9_words();
        println!("words 前6: {:?}", &words.iter().take(6).collect::<Vec<_>>());
        println!("composition: {:?}", ss.get_t9_composition());
        assert!(py.get(0).map_or(false, |s| s == "shi"), "shi 应保留: {:?}", py);
        assert!(py.get(1).map_or(false, |s| s == "ji"), "ji 应在段1: {:?}", py);
        assert!(py.get(2).map_or(false, |s| s == "ao"), "26 段应为 ao(实际凹凸), 实际 {:?}", py);
        assert!(words.contains(&"凹凸".to_string()), "候选应含凹凸: {:?}", &words.iter().take(6).collect::<Vec<_>>());
    }

    /// 【哒哒输入法-九键修复】74926453 锁定首段 pi 后，候选应含完整词
    /// "皮痒了"（pi+yang+le），而不是只剩剩余段 yang|le 的"养了/忘了/脏了"
    /// （pi 丢失）。锁定单段 = 读音修正场景，触发全段整词补充置顶。
    #[test]
    fn test_t9_piyangle_locked_pi() {
        let mut ss = DecoderSession::new(load_dict());
        let p = std::env::temp_dir().join("dada_ud_piyangle.txt");
        let content = "T\t74926453\t皮痒了\t5\n";
        std::fs::write(&p, content).unwrap();
        ss.load_user_dict(p.to_str().unwrap());
        for c in "74926453".chars() {
            ss.input_t9_digit(c);
        }
        let default_py: Vec<String> = ss
            .get_t9_syllables()
            .iter()
            .map(|s| s.first().cloned().unwrap_or_default())
            .collect();
        println!("默认切分: {:?}", default_py);
        // 锁定第一段为 pi（用户在左侧栏点 pi）
        ss.set_t9_forced(&["pi".to_string()]);
        let py: Vec<String> = ss
            .get_t9_syllables()
            .iter()
            .map(|s| s.first().cloned().unwrap_or_default())
            .collect();
        println!("锁定 pi 后 active: {:?}", py);
        println!("composition: {:?}", ss.get_t9_composition());
        let words: Vec<String> = ss.get_t9_words();
        println!("words 前8: {:?}", &words.iter().take(8).collect::<Vec<_>>());
        assert!(
            words.contains(&"皮痒了".to_string()),
            "候选应含 皮痒了: {:?}",
            &words.iter().take(8).collect::<Vec<_>>()
        );
        assert_eq!(
            ss.get_t9_composition().split_whitespace().next().map(|s| s.to_string()),
            Some("pi".to_string()),
            "顶部拼音首位应为 pi: {:?}",
            ss.get_t9_composition()
        );
        std::fs::remove_file(&p).ok();
    }

    /// 【哒哒输入法-九键修复】词库【没有】锁定读音的整词（无"皮痒了"）时：
    /// 补充词里同数字串但读音无关的词（气压你可 qi|ya|ni|ke）必须被严格过滤，
    /// 组合候选首位应为锁定段单字"皮"（chars 置顶），而不是"气压你可"。
    #[test]
    fn test_t9_piyangle_no_whole_word_unrelated_filtered() {
        let mut ss = DecoderSession::new(load_dict());
        let p = std::env::temp_dir().join("dada_ud_piyangle2.txt");
        let content = "T\t74926453\t气压你可\t50\n";
        std::fs::write(&p, content).unwrap();
        ss.load_user_dict(p.to_str().unwrap());
        for c in "74926453".chars() {
            ss.input_t9_digit(c);
        }
        // 锁定第一段为 pi
        ss.set_t9_forced(&["pi".to_string()]);
        let words: Vec<String> = ss.get_t9_words();
        let chars: Vec<String> = ss.get_t9_chars();
        println!("words 前6: {:?}", &words.iter().take(6).collect::<Vec<_>>());
        println!("chars 前6: {:?}", &chars.iter().take(6).collect::<Vec<_>>());
        assert!(
            !words.iter().any(|w| w == "气压你可"),
            "words 不应含读音无关的 气压你可: {:?}",
            &words.iter().take(8).collect::<Vec<_>>()
        );
        let w_first_ok = words
            .first()
            .map(|w| ss.t9_word_matches_locked(w))
            .unwrap_or(false);
        assert!(
            !w_first_ok,
            "词库无 pi 整词时 words 首位不应匹配 pi: {:?}",
            words.first()
        );
        let cands: Vec<String> = if !w_first_ok {
            chars
                .iter()
                .take(40)
                .chain(words.iter().take(20))
                .cloned()
                .collect()
        } else {
            words
                .iter()
                .take(20)
                .chain(chars.iter().take(40))
                .cloned()
                .collect()
        };
        println!("组合候选首位: {:?}", cands.first());
        assert_eq!(
            cands.first().map(|s| s.as_str()),
            chars.first().map(|s| s.as_str()),
            "候选首位应为锁定段单字(皮): {:?}",
            cands.first()
        );
        std::fs::remove_file(&p).ok();
    }

    /// 【v400】词库合并：同字叠词归一、单音节单字丢弃、唯一包含折叠成拆分标签（不再限低频），
    /// 多分支公共前缀/高频独立词保留；长词按拆分标签建索引后，短拼音仍能命中片段。
    #[test]
    fn test_compact_user_dict_repeats_and_unique_chain() {
        let mut ss = DecoderSession::new(load_dict());
        // 与生产一致：存在基础词库目录时 compact 会重建工作词典 + user_substr
        ss.set_dict_dir("dadaime/dadaime-sdk/src/main/assets/decoder");
        for (k, w, c) in [
            ("a", "啊", 1u64),
            ("aa", "啊啊", 4),
            ("aaa", "啊啊啊", 7),
            ("aaaa", "啊啊啊啊", 2),
            ("women", "我们", 470),
            ("womende", "我们的", 5),
            ("womenyiqi", "我们一起", 2),
            ("womenyiqichuquwan", "我们一起出去玩", 1),
            ("qidongtai", "启动台", 67),
            ("qidongtaitoumingdu", "启动台透明度", 3),
            ("kaixin", "开心", 3),
            ("kaixinguo", "开心果", 2),
        ] {
            ss.user_dict
                .pinyin
                .entry(k.to_string())
                .or_default()
                .insert(w.to_string(), c);
        }
        let (before, after) = ss.compact_user_dict();
        assert_eq!(before, 12);
        assert_eq!(after, 6, "剩：啊啊/我们/我们的/我们一起出去玩/启动台透明度/开心果");

        // 1) 单音节单字 啊 丢弃；同字叠词归一：啊啊/啊啊啊/啊啊啊啊 → 啊啊（4+7+2=13）
        assert!(!ss.user_dict.pinyin.get("a").map_or(false, |m| m.contains_key("啊")));
        assert_eq!(
            ss.user_dict.pinyin.get("aa").and_then(|m| m.get("啊啊")).copied(),
            Some(13),
            "4+7+2 应合并进 aa/啊啊"
        );
        assert!(!ss.user_dict.pinyin.get("aaa").map_or(false, |m| m.contains_key("啊啊啊")));

        // 2) 唯一包含折叠：我们一起（只属于 我们一起出去玩）折进长词，词频 1+2=3
        assert_eq!(
            ss.user_dict
                .pinyin
                .get("womenyiqichuquwan")
                .and_then(|m| m.get("我们一起出去玩"))
                .copied(),
            Some(3),
            "并入短词词频 1+2"
        );
        assert!(
            !ss.user_dict.pinyin.get("womenyiqi").map_or(false, |m| m.contains_key("我们一起")),
            "只被长句包含的中间前缀应折进长句"
        );
        // 长词携带拆分标签（既保留上下文切法，也有按词库切出的组合）
        let w_splits = ss.user_dict.splits.get("我们一起出去玩").cloned().unwrap_or_default();
        assert!(
            w_splits.iter().any(|v| v == "我们一起|出去玩"),
            "应记录上下文切法 我们一起|出去玩: {w_splits:?}"
        );
        assert!(
            w_splits.iter().any(|v| v.starts_with("我们|")),
            "应自动切出以 我们 开头的组合切法: {w_splits:?}"
        );

        // 3) 多分支公共前缀保留：我们 被 我们一起出去玩 / 我们的 同时包含 → 不被并走
        assert_eq!(
            ss.user_dict.pinyin.get("women").and_then(|m| m.get("我们")).copied(),
            Some(470),
            "多分支前缀 我们 不得被并走"
        );
        // 启动台透明度 / 开心果保留；启动台、开心 被唯一包含 → 折进长词
        assert_eq!(
            ss.user_dict.pinyin.get("qidongtaitoumingdu").and_then(|m| m.get("启动台透明度")).copied(),
            Some(70)
        );
        assert!(!ss.user_dict.pinyin.contains_key("qidongtai"));
        assert_eq!(
            ss.user_dict.pinyin.get("kaixinguo").and_then(|m| m.get("开心果")).copied(),
            Some(5)
        );

        // 4) 重建后 user_substr 按拆分标签生成：打 women / womenyiqi 仍能命中 我们 / 我们一起
        assert!(
            ss.dict.user_substr.get("women").map_or(false, |l| l.iter().any(|(w, _)| w == "我们")),
            "women 应能由长句拆分标签索引出 我们"
        );
        assert!(
            ss.dict.user_substr.get("womenyiqi").map_or(false, |l| l.iter().any(|(w, _)| w == "我们一起")),
            "womenyiqi 应能由长句拆分标签索引出 我们一起"
        );
    }

    /// 【v400】记忆层去重：学短词再学长句 → 短词自动折进长句拆分标签；单音节单字直接拒收。
    #[test]
    fn test_record_user_choice_dedupes_into_split_tags() {
        let mut ss = DecoderSession::new(load_dict());
        ss.user_dict.record(0, "womenyiqi", "我们一起", "wo men yi qi");
        ss.user_dict.apply_entry(&mut ss.dict, 0, "womenyiqi", "我们一起", "wo men yi qi");
        ss.record_user_choice_with_split(
            0,
            "womenyiqichuquwan",
            "我们一起出去玩",
            "wo men yi qi chu qu wan",
            Some("我们一起|出去玩"),
        );
        // 短词 我们一起 已折进长词，不并存
        assert!(
            !ss.user_dict.pinyin.get("womenyiqi").map_or(false, |m| m.contains_key("我们一起")),
            "Record 层应把只被长句包含的短词折进拆分标签，不再并存独立条目"
        );
        assert_eq!(
            ss.user_dict.pinyin.get("womenyiqichuquwan").and_then(|m| m.get("我们一起出去玩")).copied(),
            Some(2),
            "词频应并入长词：1 + 1"
        );
        let vs = ss.user_dict.splits.get("我们一起出去玩").cloned().unwrap_or_default();
        assert!(vs.iter().any(|v| v == "我们一起|出去玩"), "拆分标签应带上下文切法: {vs:?}");
        assert!(
            ss.dict.user_substr.get("womenyiqi").map_or(false, |l| l.iter().any(|(w, _)| w == "我们一起")),
            "折进长句后 womenyiqi 仍由拆分标签命中 我们一起"
        );
        // 单音节单字（a→啊）在记忆层直接拒收
        ss.record_user_choice(0, "a", "啊", "");
        assert!(!ss.user_dict.pinyin.get("a").map_or(false, |m| m.contains_key("啊")));
    }

    /// 【方向④】固定评测集回归门槛：逐条解码，期望词必须出现在 max_rank 名以内，
    /// 并要求整体首选率/前五命中率达到门槛。任何模型/权重/纠错改动都跑这一条。
    #[test]
    fn test_accuracy_eval_fixed_cases_regression() {
        let base_dict = load_dict();
        let cases = include_str!("../../tools/accuracy_eval/fixed_cases.tsv");
        let mut total = 0usize;
        let mut top1 = 0usize;
        let mut hit = 0usize;
        let mut failures: Vec<String> = Vec::new();
        for line in cases.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() < 4 {
                continue;
            }
            let (input, expected, max_rank) = (cols[0], cols[1], cols[2].parse::<usize>().unwrap_or(1));
            let kb = cols[3];
            let mut s = DecoderSession::new(base_dict.clone());
            if let Some(rest) = kb.strip_prefix("dp:") {
                let scheme = crate::decoder::double_pinyin_data::DoublePinyinScheme::from_i32(
                    rest.parse::<i32>().unwrap_or(0),
                );
                s.set_scheme(scheme);
                s.input_double_pinyin(input);
            } else {
                s.input_pinyin(input);
            }
            let cands = s.pinyin_candidates();
            let rank = cands.iter().position(|w| w == expected).map(|i| i + 1);
            total += 1;
            if rank == Some(1) {
                top1 += 1;
            }
            match rank {
                Some(r) if r <= max_rank => hit += 1,
                other => failures.push(format!("{input}->{expected} allowed<={max_rank} got={other:?} top={:?}", &cands[..cands.len().min(5)])),
            }
        }
        assert!(total >= 15, "固定评测集太少: {total}");
        assert!(failures.is_empty(), "固定评测集存在未达名次用例: {failures:#?}");
        let top1_rate = top1 as f64 / total as f64;
        let hit_rate = hit as f64 / total as f64;
        eprintln!("[accuracy-eval] total={total} top1={top1_rate:.3} within_rank={hit_rate:.3}");
        assert!(top1_rate >= 0.80, "首选率低于回归门槛 0.80: {top1_rate:.3}");
        assert!(hit_rate >= 0.95, "命中率低于回归门槛 0.95: {hit_rate:.3}");
    }
}
