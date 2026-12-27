//! 辅助码（音形）与 14 键双拼折叠。
//!
//! 辅助码是独立于拼音/双拼编码层的一张「字 → 1~2 位字母」查询表：
//! - 不改变词库拼音，也不参与整句语言模型打分；
//! - 只在用户已经输入完整音节后作为**过滤/保护**条件：命中的候选排在最前，
//!   未命中的候选保留在后面，因此误触发也不会把正常候选抢没。
//! - 14 键布局把 26 键按 `FOLD14_FROM → FOLD14_TO` 折叠成 14 个键；输入与
//!   辅助码都按折叠后的键位比较（与万象 14 键方案一致）。

use std::collections::HashMap;
use std::path::Path;

use crate::decoder::dict::Dict;
use crate::decoder::double_pinyin_data::{decode_double_pinyin_scheme, DoublePinyinScheme};
use crate::decoder::engine::PinyinResult;

pub const AUX_SCHEME_COUNT: u8 = 8;
pub const AUX_NAMES: [&str; 8] = [
    "墨奇", "鹤形", "自然码", "简单鹤", "仓颉首末", "虎码首末", "五笔前2", "汉心码",
];

/// 14 键双拼折叠表（与万象 `xlit/qwertyuiopasdfghjklzxcvbnm/qqeettuuooaaddggjjlzzccbbm/` 一致）
pub const FOLD14_FROM: &str = "qwertyuiopasdfghjklzxcvbnm";
pub const FOLD14_TO: &str = "qqeettuuooaaddggjjlzzccbbm";
/// 每个 14 键代表键对应的原始字母（用于把折叠输入展开回 26 键双拼码）
pub const FOLD14_GROUPS: [(char, &str); 14] = [
    ('q', "qw"),
    ('e', "er"),
    ('t', "ty"),
    ('u', "ui"),
    ('o', "op"),
    ('a', "as"),
    ('d', "df"),
    ('g', "gh"),
    ('j', "jk"),
    ('l', "l"),
    ('z', "zx"),
    ('c', "cv"),
    ('b', "bn"),
    ('m', "m"),
];

pub fn fold14_char(c: char) -> char {
    let lc = c.to_ascii_lowercase();
    if let Some(pos) = FOLD14_FROM.find(lc) {
        FOLD14_TO.as_bytes()[pos] as char
    } else {
        lc
    }
}

pub fn fold14(s: &str) -> String {
    s.chars().map(fold14_char).collect()
}

fn group_of_folded(c: char) -> Option<&'static str> {
    FOLD14_GROUPS
        .iter()
        .find(|(k, _)| *k == c)
        .map(|(_, v)| *v)
}

/// 把 14 键折叠输入展开为所有可能的 26 键原始编码（最多 `cap` 个）。
/// 非折叠字母原样保留（例如 `;` 分隔符）。
pub fn expand14(input: &str, cap: usize) -> Vec<String> {
    let lc = input.to_ascii_lowercase();
    let mut out = vec![String::new()];
    for c in lc.chars() {
        let alts: Vec<char> = match group_of_folded(c) {
            Some(g) => g.chars().collect(),
            None => vec![c],
        };
        let mut next = Vec::with_capacity(out.len() * alts.len());
        for prefix in &out {
            for a in &alts {
                if next.len() >= cap {
                    break;
                }
                let mut s = prefix.clone();
                s.push(*a);
                next.push(s);
            }
            if next.len() >= cap {
                break;
            }
        }
        out = next;
        if out.is_empty() {
            break;
        }
    }
    out
}

#[derive(Clone, Default)]
pub struct AuxCodes {
    /// 字 -> 8 套辅助码（每套两个字母，0 表示缺省）
    map: HashMap<char, [[u8; 2]; 8]>,
}

impl AuxCodes {
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// 读取 `aux_code.dict`（格式见 `tools/dictgen/scripts/gen_aux_code.py`）。
    pub fn load(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        let mut out = AuxCodes::default();
        for line in text.lines() {
            let line = line.trim_end_matches('\r');
            if line.is_empty() || line.starts_with('#') || line.starts_with("DADAAUX") || line.starts_with("schemes\t") {
                continue;
            }
            let mut parts = line.split('\t');
            let Some(ch) = parts.next() else { continue };
            let mut chars = ch.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else { continue };
            let mut slots = [[0u8; 2]; 8];
            for (i, cell) in parts.enumerate().take(8) {
                let bytes = cell.as_bytes();
                for j in 0..2 {
                    if let Some(&b) = bytes.get(j) {
                        if b.is_ascii_lowercase() {
                            slots[i][j] = b - b'a' + 1;
                        }
                    }
                }
            }
            out.map.insert(c, slots);
        }
        if out.map.is_empty() {
            None
        } else {
            Some(out)
        }
    }

    fn code_bytes_for(&self, ch: char, scheme_id: u8) -> Option<[u8; 2]> {
        if scheme_id == 0 || scheme_id > AUX_SCHEME_COUNT {
            return None;
        }
        let slots = self.map.get(&ch)?;
        let code = slots[(scheme_id - 1) as usize];
        if code[0] == 0 {
            None
        } else {
            Some(code)
        }
    }

    /// 返回某字某套辅助码（原始 26 键字母，1~2 位）。
    pub fn code_for(&self, ch: char, scheme_id: u8) -> Option<String> {
        let code = self.code_bytes_for(ch, scheme_id)?;
        let mut s = String::new();
        for b in code {
            if b != 0 {
                s.push((b'a' + b - 1) as char);
            }
        }
        Some(s)
    }

    /// 判断某字辅助码是否以 `suffix` 开头；`folded=true` 时两边都按 14 键折叠后比较。
    pub fn matches(&self, ch: char, scheme_id: u8, suffix: &str, folded: bool) -> bool {
        let Some(mut code) = self.code_for(ch, scheme_id) else {
            return false;
        };
        let mut sf = suffix.to_ascii_lowercase();
        if folded {
            code = fold14(&code);
            sf = fold14(&sf);
        }
        if sf.is_empty() || sf.len() > code.len() {
            return false;
        }
        code.starts_with(&sf)
    }
}

/// 把 14 键折叠输入解码：展开为所有可能的 26 键双拼码，逐个解码后合并候选。
/// 合并顺序按各候选最高词频降序；首选（composition/syllables）取命中候选权重最高的那个展开。
pub fn decode_double_pinyin_folded(
    input: &str,
    scheme: DoublePinyinScheme,
    dict: &Dict,
) -> PinyinResult {
    let variants = expand14(input, 128);
    let mut merged: HashMap<String, u64> = HashMap::new();
    let mut best_score: u64 = 0;
    let mut best_comp = String::new();
    let mut best_syllables: Vec<String> = Vec::new();
    let mut best_remainder = String::new();
    let mut edit_fix = false;
    for v in &variants {
        let r = decode_double_pinyin_scheme(v, scheme, dict);
        if r.candidates.is_empty() {
            continue;
        }
        let top = r.candidates[0].1;
        if top >= best_score || best_comp.is_empty() {
            best_score = top;
            best_comp = r.composition.clone();
            best_syllables = r.syllables_pinyin.clone();
            best_remainder = r.remainder.clone();
            edit_fix = r.edit_fix;
        }
        for (w, wt) in r.candidates {
            merged
                .entry(w)
                .and_modify(|e| *e = (*e).max(wt))
                .or_insert(wt);
        }
    }
    if merged.is_empty() {
        return PinyinResult {
            composition: String::new(),
            candidates: vec![],
            syllables_pinyin: vec![],
            remainder: String::new(),
            edit_fix: false,
            edit_words: Vec::new(),
            en_literal: None,
        };
    }
    let mut candidates: Vec<(String, u64)> = merged.into_iter().collect();
    candidates.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    PinyinResult {
        composition: best_comp,
        candidates,
        syllables_pinyin: best_syllables,
        remainder: best_remainder,
        edit_fix,
        edit_words: Vec::new(),
        en_literal: None,
    }
}

/// 对已解码结果应用「直接辅助码」：只把末字匹配 `suffix` 的候选提到前面，其余保留在后。
/// 返回 `Some(new_result)` 表示至少命中一个候选；未命中返回 `None`（调用方保持原结果）。
pub fn apply_aux_filter(
    result: &PinyinResult,
    aux: &AuxCodes,
    scheme_id: u8,
    suffix: &str,
    folded: bool,
) -> Option<PinyinResult> {
    if suffix.is_empty() || result.candidates.is_empty() {
        return None;
    }
    let mut hit = Vec::new();
    let mut rest = Vec::new();
    for (w, wt) in &result.candidates {
        let matched = w
            .chars()
            .last()
            .map(|c| aux.matches(c, scheme_id, suffix, folded))
            .unwrap_or(false);
        if matched {
            hit.push((w.clone(), *wt));
        } else {
            rest.push((w.clone(), *wt));
        }
    }
    if hit.is_empty() {
        return None;
    }
    let composition = hit[0].0.clone();
    hit.extend(rest);
    Some(PinyinResult {
        composition,
        candidates: hit,
        syllables_pinyin: result.syllables_pinyin.clone(),
        remainder: result.remainder.clone(),
        edit_fix: result.edit_fix,
        edit_words: result.edit_words.clone(),
        en_literal: result.en_literal.clone(),
    })
}

/// 14 键折叠输入的可读展开（给候选栏显示）：展开后挑第一个能解码的原始码，
/// 用其音节序列（`ni'hao`）展示；全部解不出时返回原始折叠串。
pub fn fold14_display(
    input: &str,
    scheme: DoublePinyinScheme,
    dict: &Dict,
) -> String {
    for v in expand14(input, 128) {
        let r = decode_double_pinyin_scheme(&v, scheme, dict);
        if !r.candidates.is_empty() && !r.syllables_pinyin.is_empty() {
            let mut s = r.syllables_pinyin.join("'");
            if !r.remainder.is_empty() {
                if !s.is_empty() {
                    s.push('\'');
                }
                s.push_str(&r.remainder);
            }
            return s;
        }
    }
    input.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fold14_maps_match_wanxiang() {
        assert_eq!(fold14("qwertyuiopasdfghjklzxcvbnm"), "qqeettuuooaaddggjjlzzccbbm");
        assert_eq!(fold14("vf"), "cd"); // 小鹤 zhen=vf -> CV/DF 两键
        assert_eq!(fold14("hj"), "gj"); // 简单鹤 镇 辅助码 df -> dd
        assert_eq!(fold14("df"), "dd");
    }

    #[test]
    fn aux_codes_loads_from_assets() {
        let p = Path::new("dadaime/dadaime-sdk/src/main/assets/decoder/aux_code.dict");
        if !p.exists() {
            return;
        }
        let aux = AuxCodes::load(p).expect("aux table");
        assert!(aux.len() > 20000);
        assert_eq!(aux.code_for('镇', 1).as_deref(), Some("jb")); // 墨奇
        assert_eq!(aux.code_for('镇', 3).as_deref(), Some("jv")); // 自然码
        assert_eq!(aux.code_for('镇', 4).as_deref(), Some("df")); // 简单鹤
        assert_eq!(aux.code_for('镇', 5).as_deref(), Some("oc")); // 仓颉首末
        assert!(aux.matches('镇', 1, "j", false));
        assert!(aux.matches('镇', 1, "jb", false));
        assert!(aux.matches('镇', 4, "d", true));
        assert!(!aux.matches('镇', 1, "z", false));
    }
}
/// 【方向③】双拼键位级纠错变体：相邻两键交换（同音节内）、尾键 QWERTY 邻键
/// 误触、多打一键（奇数长度删除尾键）。只返回变体，由调用方放到 `correct_tail`
///（绝不替换精确首选），因此正常输入的首选不会被纠错抢走。
pub fn double_pinyin_typo_variants(keys: &str) -> Vec<String> {
    let b: Vec<u8> = keys
        .bytes()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let mut out: Vec<String> = Vec::new();
    if b.len() < 2 {
        return out;
    }
    let mut push = |v: Vec<u8>| {
        if let Ok(s) = String::from_utf8(v) {
            if s != keys && !out.contains(&s) && out.len() < 24 {
                out.push(s);
            }
        }
    };
    // 1) 每个音节对内部相邻两键交换（打快了把声母/韵母键顺序按反）
    let mut i = 0;
    while i + 1 < b.len() {
        let mut v = b.clone();
        v.swap(i, i + 1);
        push(v);
        i += 2;
    }
    // 2) 尾键误触：只换最后一键到 QWERTY 邻键（保证已经打出的前缀音节不动）
    const NB: &[(u8, &[u8])] = &[
        (b'q', b"wa"), (b'w', b"qeasd"), (b'e', b"wrsdf"), (b'r', b"etdfg"),
        (b't', b"ryfgh"), (b'y', b"tughj"), (b'u', b"yihjk"), (b'i', b"uojkl"),
        (b'o', b"ipkl"), (b'p', b"ol"), (b'a', b"qwsz"), (b's', b"qweadzx"),
        (b'd', b"wersfxc"), (b'f', b"ertdgcv"), (b'g', b"rtyfhvb"), (b'h', b"tyugjbn"),
        (b'j', b"yuihknm"), (b'k', b"uiojlm"), (b'l', b"iopk"), (b'z', b"asx"),
        (b'x', b"zsdc"), (b'c', b"xdfv"), (b'v', b"cfgb"), (b'b', b"vghn"),
        (b'n', b"bhjm"), (b'm', b"njk"),
    ];
    if let Some(&(_, nbrs)) = NB.iter().find(|(k, _)| *k == b[b.len() - 1]) {
        for &nb in nbrs {
            let mut v = b.clone();
            v[b.len() - 1] = nb;
            push(v);
        }
    }
    // 3) 多打一键：奇数长度时删掉尾键（如 nihcc → nihc）
    if b.len() % 2 == 1 {
        let mut v = b.clone();
        v.pop();
        push(v);
    }
    out
}