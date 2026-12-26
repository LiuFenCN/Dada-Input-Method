//! 九键双拼（T9 Double Pinyin）解码。
//!
//! 商业手机输入法的「九键双拼」并不是另造一套 26 键键位图，而是：
//! 1. 先按所选双拼方案（小鹤 / 自然码 / 微软 / 搜狗 / 智能ABC / 紫光 / 首道）
//!    把每个音节编码成 2 个字母；
//! 2. 再把这 2 个字母按标准九宫格（2=abc ... 9=wxyz）折叠成 2 个数字；
//! 3. 每个 2 位数字段对应一组同音码音节，靠词库词频与整词/组句消歧。
//!
//! 分号韵母（微软 / 搜狗 / 紫光的 ing=;）在九键里由「分词」键输入，
//! 内部用数字 `1` 表示 `;`（与搜狗手机版「九键用 1 分词键代替 ; 键」一致）。

use crate::decoder::dict::Dict;
use crate::decoder::double_pinyin_data::{table_for, DoublePinyinScheme};
use crate::decoder::engine::T9Result;
use crate::decoder::keypad::letter_to_digit;
use std::collections::{HashMap, HashSet};

/// 与 `engine.rs` 内的整词 / 同切分组句权重档位保持一致。
const W_WHOLE: u64 = u64::MAX / 2;
const W_SAME_SEG: u64 = u64::MAX / 3;
const W_CROSS_SEG: u64 = u64::MAX / 4;

/// 单个双拼方案在九键下的只读索引。
pub struct DpT9Index {
    pub scheme: DoublePinyinScheme,
    /// 全拼音节 -> 方案双拼码（2 字符，可能含 ';'）
    pub syll_to_code: HashMap<String, String>,
    /// 2 位九键数字码 -> 全拼音节（按单字词频降序）
    pub code_to_sylls: HashMap<String, Vec<String>>,
    /// 双拼九键数字串 -> 整词候选（按词频降序，单键最多保留 40 条）
    pub word_by_dp: HashMap<String, Vec<(String, u64)>>,
}

fn code_to_digits(code: &str) -> Option<String> {
    let mut out = String::with_capacity(2);
    for c in code.chars() {
        if c == ';' {
            out.push('1');
        } else {
            out.push(letter_to_digit(c)?);
        }
    }
    if out.chars().count() == 2 {
        Some(out)
    } else {
        None
    }
}

fn syll_freq(syll: &str, dict: &Dict) -> u64 {
    dict.char_by_syll
        .get(syll)
        .and_then(|l| l.first())
        .map(|(_, w)| *w)
        .unwrap_or(0)
}

fn key_letters(d: char) -> &'static [&'static str] {
    match d {
        '1' => &[";"],
        '2' => &["a", "b", "c"],
        '3' => &["e", "d", "f"],
        '4' => &["h", "g", "i"],
        '5' => &["j", "k", "l"],
        '6' => &["n", "m", "o"],
        '7' => &["s", "r", "q", "p"],
        '8' => &["t", "u", "v"],
        '9' => &["x", "w", "y", "z"],
        _ => &[],
    }
}

/// 构建指定双拼方案的九键索引。
///
/// 词条只取 `word_to_pinyin`（加载时已按词频裁剪到约 3 万条常用词 + 全部单字，
/// 外加自学习词），兼顾首屏命中率与手机内存；未收录的低频词仍可由单字 + Viterbi 组句拼出。
pub fn build_dp_t9_index(dict: &Dict, scheme: DoublePinyinScheme) -> DpT9Index {
    let table = table_for(scheme);
    let mut syll_to_code: HashMap<String, String> = HashMap::new();
    let mut code_to_sylls: HashMap<String, Vec<String>> = HashMap::new();
    let mut seen: HashMap<String, HashSet<String>> = HashMap::new();

    for (code, sylls) in table.iter() {
        let Some(digits) = code_to_digits(code) else {
            continue;
        };
        for &s in sylls.iter() {
            // 只保留词典确实认可的音节，避免方案表里的废弃码/生僻码出空候选。
            if !dict.syll_set.contains(s) && !dict.char_by_syll.contains_key(s) {
                continue;
            }
            syll_to_code
                .entry(s.to_string())
                .or_insert_with(|| (*code).to_string());
            let entry = seen.entry(digits.clone()).or_default();
            if entry.insert(s.to_string()) {
                code_to_sylls
                    .entry(digits.clone())
                    .or_default()
                    .push(s.to_string());
            }
        }
    }
    for list in code_to_sylls.values_mut() {
        list.sort_by(|a, b| syll_freq(b, dict).cmp(&syll_freq(a, dict)));
    }

    let mut word_by_dp: HashMap<String, Vec<(String, u64)>> = HashMap::new();
    for (word, (py, wt)) in dict.word_to_pinyin.iter() {
        if word.chars().count() < 2 {
            continue;
        }
        let sylls: Vec<&str> = py.split_whitespace().collect();
        if sylls.len() < 2 {
            continue;
        }
        let mut key = String::with_capacity(sylls.len() * 2);
        let mut ok = true;
        for s in &sylls {
            match syll_to_code.get(*s).and_then(|c| code_to_digits(c)) {
                Some(d) => key.push_str(&d),
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            word_by_dp
                .entry(key)
                .or_default()
                .push((word.clone(), *wt));
        }
    }
    for list in word_by_dp.values_mut() {
        list.sort_by(|a, b| b.1.cmp(&a.1));
        list.truncate(40);
    }

    DpT9Index {
        scheme,
        syll_to_code,
        code_to_sylls,
        word_by_dp,
    }
}

impl DpT9Index {
    /// 把自学习新增词增量补进当前方案索引（已有词只更新查询时的动态权重，不重复插入）。
    pub fn add_learned_word(&mut self, word: &str, py: &str) {
        if word.chars().count() < 2 {
            return;
        }
        let sylls: Vec<&str> = py.split_whitespace().collect();
        if sylls.len() < 2 {
            return;
        }
        let mut key = String::with_capacity(sylls.len() * 2);
        for s in &sylls {
            match self
                .syll_to_code
                .get(*s)
                .and_then(|c| code_to_digits(c))
            {
                Some(d) => key.push_str(&d),
                None => return,
            }
        }
        let list = self.word_by_dp.entry(key).or_default();
        if let Some(e) = list.iter_mut().find(|(w, _)| w == word) {
            e.1 = e.1.saturating_add(1);
        } else {
            list.push((word.to_string(), 1_000_000_000));
        }
        list.sort_by(|a, b| b.1.cmp(&a.1));
        list.truncate(40);
    }

    fn encode_syllable(&self, syll: &str) -> Option<String> {
        self.syll_to_code
            .get(syll)
            .and_then(|c| code_to_digits(c))
    }
}

fn current_weight(dict: &Dict, word: &str, fallback: u64) -> u64 {
    dict.word_to_pinyin
        .get(word)
        .map(|(_, w)| *w)
        .unwrap_or(fallback)
}

fn sylls_equiv(dict: &Dict, a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    dict.fuzzy_syll_map
        .get(a)
        .map_or(false, |v| v.iter().any(|x| x == b))
}

fn word_matches_forced_prefix(
    word: &str,
    dict: &Dict,
    forced: &[String],
    seg_count: usize,
) -> bool {
    let Some((py, _)) = dict.word_to_pinyin.get(word) else {
        return !forced.iter().take(seg_count).any(|f| !f.is_empty());
    };
    let sylls: Vec<&str> = py.split_whitespace().collect();
    if sylls.len() < seg_count {
        return false;
    }
    for i in 0..seg_count {
        let f = match forced.get(i) {
            Some(f) if !f.is_empty() => f,
            _ => continue,
        };
        if f.len() == 1 {
            // 进行中尾音节：强制首字母
            if !sylls[i].starts_with(f.as_str()) {
                return false;
            }
        } else if !sylls_equiv(dict, f.as_str(), sylls[i]) {
            return false;
        }
    }
    true
}

fn push_unique_word(ws: &mut Vec<(String, u64)>, seen: &mut HashSet<String>, word: &str, wt: u64) {
    if seen.insert(word.to_string()) {
        ws.push((word.to_string(), wt));
    }
}

/// 单字 + 多字词的 Viterbi 组句。返回（汉字串，逐音节全拼读音）。
fn compose_dp(
    seg_codes: &[String],
    provisional: &[String],
    forced: &[String],
    index: &DpT9Index,
    dict: &Dict,
) -> Option<(String, Vec<String>)> {
    let n = seg_codes.len();
    if n < 2 {
        return None;
    }
    let mut best = vec![f64::NEG_INFINITY; n + 1];
    let mut step = vec![0usize; n + 1];
    let mut tok = vec![String::new(); n + 1];
    let mut tok_py: Vec<Vec<String>> = vec![Vec::new(); n + 1];
    best[0] = 0.0;
    for i in 0..n {
        if !best[i].is_finite() {
            continue;
        }
        // 单字
        if let Some((c, w)) = dict
            .char_by_syll
            .get(&provisional[i])
            .and_then(|v| v.first())
        {
            let sc = best[i] + (*w as f64 + 1.0).ln();
            if sc > best[i + 1] {
                best[i + 1] = sc;
                step[i + 1] = 1;
                tok[i + 1] = c.clone();
                tok_py[i + 1] = vec![provisional[i].clone()];
            }
        }
        // 多字词（最多 4 个字，足够覆盖常见成语/短语）
        let max_l = (n - i).min(4);
        for l in 2..=max_l {
            let key = seg_codes[i..i + l].concat();
            let Some(list) = index.word_by_dp.get(&key) else {
                continue;
            };
            for (word, stored_wt) in list.iter().take(4) {
                let Some((py, _)) = dict.word_to_pinyin.get(word) else {
                    continue;
                };
                let pys: Vec<&str> = py.split_whitespace().collect();
                if pys.len() != l {
                    continue;
                }
                let ok = (0..l).all(|k| match forced.get(i + k) {
                    Some(f) if !f.is_empty() && f.len() > 1 => {
                        sylls_equiv(dict, f.as_str(), pys[k])
                    }
                    Some(f) if !f.is_empty() => pys[k].starts_with(f.as_str()),
                    _ => true,
                });
                if !ok {
                    continue;
                }
                let wt = current_weight(dict, word, *stored_wt);
                let sc = best[i] + (wt as f64 + 1.0).ln() + 1.2 * (l as f64 - 1.0);
                if sc > best[i + l] {
                    best[i + l] = sc;
                    step[i + l] = l;
                    tok[i + l] = word.clone();
                    tok_py[i + l] = pys.iter().map(|s| s.to_string()).collect();
                }
            }
        }
    }
    if !best[n].is_finite() {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    let mut pys: Vec<String> = Vec::new();
    let mut pos = n;
    while pos > 0 {
        let s = step[pos];
        if s == 0 {
            return None;
        }
        parts.push(tok[pos].clone());
        let mut chunk = tok_py[pos].clone();
        chunk.reverse();
        pys.extend(chunk);
        pos -= s;
    }
    parts.reverse();
    pys.reverse();
    Some((parts.concat(), pys))
}

/// 九键双拼解码主入口。`forced` 按段保存强制音节；存在进行中尾键时，
/// `forced[完整段数]` 可保存单个首字母（左侧栏点击选择）。
pub fn decode_dp_t9(
    digits: &str,
    forced: &[String],
    index: &DpT9Index,
    dict: &Dict,
) -> T9Result {
    let cleaned: String = digits
        .chars()
        .filter(|c| c.is_ascii_digit() && ('1'..='9').contains(c))
        .collect();
    let dchars: Vec<char> = cleaned.chars().collect();
    let full_n = dchars.len() / 2;
    let pending_digit: Option<char> = if dchars.len() % 2 == 1 {
        dchars.last().copied()
    } else {
        None
    };
    let mut seg_codes: Vec<String> = Vec::with_capacity(full_n);
    for i in 0..full_n {
        seg_codes.push(format!("{}{}", dchars[2 * i], dchars[2 * i + 1]));
    }

    let raw_alts: Vec<Vec<String>> = seg_codes
        .iter()
        .map(|c| index.code_to_sylls.get(c).cloned().unwrap_or_default())
        .collect();

    // 完整段强制拼音（必须属于本段码的合法备选，否则视为自动）。
    let forced_seg: Vec<String> = (0..full_n)
        .map(|i| {
            forced
                .get(i)
                .filter(|f| !f.is_empty() && raw_alts[i].iter().any(|a| a == *f))
                .cloned()
                .unwrap_or_default()
        })
        .collect();

    // 进行中尾音节的首字母强制（左侧栏点选 h/g/i 等）。
    let pending_forced: Option<String> = pending_digit.and_then(|_| {
        forced
            .get(full_n)
            .filter(|f| f.chars().count() == 1)
            .cloned()
    });

    let provisional: Vec<String> = (0..full_n)
        .map(|i| {
            if !forced_seg[i].is_empty() {
                forced_seg[i].clone()
            } else {
                raw_alts[i].first().cloned().unwrap_or_default()
            }
        })
        .collect();

    let mut ws: Vec<(String, u64)> = Vec::new();
    let mut word_seen: HashSet<String> = HashSet::new();
    let full_key: String = seg_codes.concat();

    if pending_digit.is_none() {
        // 1) 整串同码词（最高优先级）
        if let Some(list) = index.word_by_dp.get(&full_key) {
            for (word, stored_wt) in list.iter() {
                if !word_matches_forced_prefix(word, dict, &forced_seg, full_n) {
                    continue;
                }
                let wt = current_weight(dict, word, *stored_wt);
                push_unique_word(&mut ws, &mut word_seen, word, wt.saturating_add(W_WHOLE));
            }
        }
        // 2) Viterbi 组句（整串不在词库时仍能拼出整句）
        let composed = compose_dp(&seg_codes, &provisional, &forced_seg, index, dict);
        if let Some((comp_str, comp_py)) = &composed {
            if !comp_str.is_empty() && word_seen.insert(comp_str.clone()) {
                ws.push((comp_str.clone(), W_SAME_SEG));
            }
            // 3) 首位置多长度前缀词，供按任意粒度选词续打
            for l in (2..full_n).rev() {
                let key = seg_codes[..l].concat();
                if let Some(list) = index.word_by_dp.get(&key) {
                    for (word, stored_wt) in list.iter().take(4) {
                        if !word_matches_forced_prefix(word, dict, &forced_seg[..l], l) {
                            continue;
                        }
                        let wt = current_weight(dict, word, *stored_wt);
                        push_unique_word(
                            &mut ws,
                            &mut word_seen,
                            word,
                            wt.saturating_add(W_CROSS_SEG),
                        );
                    }
                }
            }
            let _ = comp_py;
        } else {
            // 组句失败时也保留前缀词
            for l in (2..full_n).rev() {
                let key = seg_codes[..l].concat();
                if let Some(list) = index.word_by_dp.get(&key) {
                    for (word, stored_wt) in list.iter().take(4) {
                        if !word_matches_forced_prefix(word, dict, &forced_seg[..l], l) {
                            continue;
                        }
                        let wt = current_weight(dict, word, *stored_wt);
                        push_unique_word(
                            &mut ws,
                            &mut word_seen,
                            word,
                            wt.saturating_add(W_CROSS_SEG),
                        );
                    }
                }
            }
        }
    } else {
        // 尾音节只按下第一键：枚举第二键补齐，把「再按一键就能出的词」前置。
        let pd = pending_digit.unwrap();
        let mut tail_words: Vec<(String, u64)> = Vec::new();
        let mut tail_seen: HashSet<String> = HashSet::new();
        for d2 in ['1', '2', '3', '4', '5', '6', '7', '8', '9'] {
            let key = format!("{}{}{}", full_key, pd, d2);
            if let Some(list) = index.word_by_dp.get(&key) {
                for (word, stored_wt) in list.iter().take(6) {
                    if !word_matches_forced_prefix(word, dict, &forced_seg, full_n) {
                        continue;
                    }
                    if let Some(pf) = &pending_forced {
                        let ok = dict
                            .word_to_pinyin
                            .get(word)
                            .and_then(|(p, _)| p.split_whitespace().nth(full_n))
                            .map_or(false, |s| s.starts_with(pf.as_str()));
                        if !ok {
                            continue;
                        }
                    }
                    let wt = current_weight(dict, word, *stored_wt);
                    push_unique_word(&mut tail_words, &mut tail_seen, word, wt);
                }
            }
        }
        tail_words.sort_by(|a, b| b.1.cmp(&a.1));
        for (w, wt) in tail_words.into_iter().take(24) {
            push_unique_word(&mut ws, &mut word_seen, &w, wt.saturating_add(W_SAME_SEG));
        }
        // 已完成部分的整词也保留在前缀候选里（若尾键尚未补全）
        if full_n >= 2 {
            if let Some(list) = index.word_by_dp.get(&full_key) {
                for (word, stored_wt) in list.iter().take(6) {
                    if !word_matches_forced_prefix(word, dict, &forced_seg, full_n) {
                        continue;
                    }
                    let wt = current_weight(dict, word, *stored_wt);
                    push_unique_word(
                        &mut ws,
                        &mut word_seen,
                        word,
                        wt.saturating_add(W_CROSS_SEG),
                    );
                }
            }
        }
    }
    ws.sort_by(|a, b| b.1.cmp(&a.1));

    // 当前生效读音：先尊重用户强制选择，其次跟随首位整词读音，再退回码表最高频音节。
    let top_word_py: Vec<String> = ws
        .first()
        .and_then(|(w, _)| dict.word_to_pinyin.get(w))
        .map(|(p, _)| p.split_whitespace().map(|s| s.to_string()).collect())
        .unwrap_or_default();
    let mut active: Vec<String> = Vec::with_capacity(full_n);
    for i in 0..full_n {
        if !forced_seg[i].is_empty() {
            active.push(forced_seg[i].clone());
            continue;
        }
        let from_top = top_word_py.get(i).cloned().filter(|s| {
            index
                .encode_syllable(s)
                .map_or(false, |d| d == seg_codes[i])
        });
        active.push(
            from_top
                .or_else(|| raw_alts[i].first().cloned())
                .unwrap_or_default(),
        );
    }

    // 段拼音备选：active 排首位，其余按词频降序。
    let mut syllables: Vec<Vec<String>> = Vec::with_capacity(full_n + 1);
    for i in 0..full_n {
        let act = active[i].clone();
        let mut ordered: Vec<String> = Vec::new();
        let mut seen_s: HashSet<String> = HashSet::new();
        if !act.is_empty() && seen_s.insert(act.clone()) {
            ordered.push(act);
        }
        for s in &raw_alts[i] {
            if seen_s.insert(s.clone()) {
                ordered.push(s.clone());
            }
        }
        syllables.push(ordered);
    }

    // 进行中尾音节的候选首字母：按用户按键字母偏好排序。
    let pending_alts: Vec<String> = if let Some(pd) = pending_digit {
        let mut letters: Vec<String> = key_letters(pd).iter().map(|s| s.to_string()).collect();
        if let Some(freq) = dict.t9_letter_freq.get(&pd) {
            letters.sort_by(|a, b| {
                let fa = freq
                    .get(&a.chars().next().unwrap_or(' '))
                    .copied()
                    .unwrap_or(0);
                let fb = freq
                    .get(&b.chars().next().unwrap_or(' '))
                    .copied()
                    .unwrap_or(0);
                fb.cmp(&fa)
            });
        }
        letters
    } else {
        Vec::new()
    };
    if !pending_alts.is_empty() {
        syllables.push(pending_alts.clone());
    }

    let mut chars: Vec<(String, u64)> = Vec::new();
    let per_seg: usize = if full_n >= 8 { 24 } else { 72 };
    for i in 0..full_n {
        if let Some(list) = dict.char_by_syll.get(&active[i]) {
            chars.extend(list.iter().take(per_seg).cloned());
        }
    }
    // 尾音节单字：按当前首字母（未选则全键聚合）取高频字
    if let Some(pd) = pending_digit {
        let want_letter = pending_forced.clone().or_else(|| pending_alts.first().cloned());
        let mut pend_chars: Vec<(String, u64)> = Vec::new();
        for (syll, code) in index.syll_to_code.iter() {
            let mut code_chars = code.chars();
            let Some(first) = code_chars.next() else {
                continue;
            };
            let first_digit = if first == ';' {
                Some('1')
            } else {
                letter_to_digit(first)
            };
            if first_digit != Some(pd) {
                continue;
            }
            if let Some(wl) = &want_letter {
                if first.to_string() != *wl {
                    continue;
                }
            }
            if let Some(list) = dict.char_by_syll.get(syll) {
                pend_chars.extend(list.iter().take(8).cloned());
            }
        }
        pend_chars.sort_by(|a, b| b.1.cmp(&a.1));
        let mut seen_c: HashSet<String> = HashSet::new();
        let mut added = 0usize;
        for (c, w) in pend_chars {
            if added >= per_seg {
                break;
            }
            if seen_c.insert(c.clone()) {
                chars.push((c, w));
                added += 1;
            }
        }
    }
    let mut char_seen: HashSet<String> = HashSet::new();
    let chars: Vec<(String, u64)> = chars
        .into_iter()
        .filter(|(c, _)| char_seen.insert(c.clone()))
        .collect();

    let mut comp_parts: Vec<String> = active.clone();
    if pending_digit.is_some() {
        let p = pending_forced
            .clone()
            .or_else(|| pending_alts.first().cloned())
            .or_else(|| pending_digit.map(|c| c.to_string()))
            .unwrap_or_default();
        comp_parts.push(p);
    }
    let composition = comp_parts.join(" ");

    T9Result {
        composition,
        words: ws,
        chars,
        syllables,
        pending_alts,
        seg_extra: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::dict::Dict;

    fn load_dict() -> Dict {
        let dir = std::path::Path::new("dadaime/dadaime-sdk/src/main/assets/decoder");
        Dict::from_rime_dict_dir(dir)
    }

    fn digits_of(scheme: DoublePinyinScheme, pys: &[&str], dict: &Dict) -> String {
        let idx = build_dp_t9_index(dict, scheme);
        let mut out = String::new();
        for s in pys {
            out.push_str(&idx.encode_syllable(s).expect("syllable encodable"));
        }
        out
    }

    #[test]
    fn flypy_nihao_and_zhuyi() {
        let dict = load_dict();
        let idx = build_dp_t9_index(&dict, DoublePinyinScheme::Flypy);
        // 你好 = ni + hao = 64 42
        let r = decode_dp_t9("6442", &[], &idx, &dict);
        assert_eq!(r.words.first().map(|(w, _)| w.as_str()), Some("你好"));
        assert!(r.chars.iter().any(|(c, _)| c == "你"));
        // 注意 = zhu + yi = 88 94
        let d = digits_of(DoublePinyinScheme::Flypy, &["zhu", "yi"], &dict);
        let r = decode_dp_t9(&d, &[], &idx, &dict);
        assert!(
            r.words.iter().take(12).any(|(w, _)| ["注意", "主席", "主意", "主义", "逐一"].contains(&w.as_str())),
            "words={:?}",
            r.words.iter().take(12).collect::<Vec<_>>()
        );
        // 左侧锁定 zhu 后仍应保留整词（不能只剩单字）
        let r2 = decode_dp_t9(&d, &["zhu".into(), "".into()], &idx, &dict);
        assert!(
            r2.words.iter().any(|(w, _)| w == "注意" || w == "主意" || w == "主义"),
            "forced zhu words={:?}",
            r2.words
        );
    }

    #[test]
    fn semicolon_ing_key() {
        let dict = load_dict();
        let idx = build_dp_t9_index(&dict, DoublePinyinScheme::Mspy);
        // 明 = ming = m; -> 61（九键分词键=1）
        let r = decode_dp_t9("61", &[], &idx, &dict);
        assert!(
            r.chars.iter().any(|(c, _)| c == "明" || c == "名"),
            "chars={:?}",
            &r.chars.iter().take(20).collect::<Vec<_>>()
        );
    }

    #[test]
    fn pending_first_key_has_chars() {
        let dict = load_dict();
        let idx = build_dp_t9_index(&dict, DoublePinyinScheme::Flypy);
        let r = decode_dp_t9("6", &[], &idx, &dict);
        assert!(!r.pending_alts.is_empty());
        assert!(!r.chars.is_empty());
    }
}