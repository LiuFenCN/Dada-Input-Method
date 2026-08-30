//! 五笔字型（86 版）解码
//!
//! 数据来源：`wubi86.dict.yaml`（Rime 表格式，单字与词组同表），由
//! [`crate::decoder::dict::load_wubi_path`] 装入 `Dict::wubi_entries`，
//! 并已按「编码升序 + 同码词频降序」排好，因此前缀区间是连续的、可二分定位。
//!
//! 与拼音不同，五笔是**确定性编码**：一个字最多 4 码，不存在切分歧义，
//! 所以这里不需要 lattice / Viterbi，只做一次前缀区间扫描 + 排序。
//!
//! 候选排序规则（贴近主流五笔输入法习惯）：
//! 1. **精确匹配**当前编码的条目最优先（简码就该第一时间出字）；
//! 2. 其余前缀候选按**编码长度升序**（短码先出，即离打完更近的先出）；
//! 3. 同长度按**词频降序**。

use super::Dict;
use std::collections::HashSet;

/// 五笔最长码长（86 版：一~四码，超出部分丢弃）
pub const WUBI_MAX_CODE_LEN: usize = 4;

/// 单次返回的最大候选数
const MAX_WUBI_CANDIDATES: usize = 200;

/// 前缀区间最多扫描多少条（单字母前缀如 "a" 区间可达数千条，需设上限防卡顿）
const MAX_SCAN: usize = 2000;

/// 规范化五笔编码：转小写、丢弃非字母、截断到 4 码。
pub fn normalize_wubi(input: &str) -> String {
    input
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_lowercase())
        .take(WUBI_MAX_CODE_LEN)
        .collect()
}

/// 五笔解码：给定编码串，返回候选词（已排序、已去重）。
///
/// 编码可以不完整（1~4 码），不完整时走前缀匹配。
pub fn decode_wubi(code: &str, dict: &Dict) -> Vec<String> {
    let code = normalize_wubi(code);
    if code.is_empty() || dict.wubi_entries.is_empty() {
        return Vec::new();
    }
    let entries = &dict.wubi_entries;
    // 编码升序 ⇒ 所有以 code 为前缀的条目构成一段连续区间，二分定位起点
    let start = entries.partition_point(|(c, _, _)| c.as_str() < code.as_str());

    let mut exact: Vec<(&str, u64)> = Vec::new();
    let mut prefix: Vec<(&str, usize, u64)> = Vec::new();
    for (c, word, weight) in entries[start..].iter().take(MAX_SCAN) {
        if !c.starts_with(&code) {
            break; // 区间结束
        }
        if c.as_str() == code {
            exact.push((word.as_str(), *weight));
        } else {
            prefix.push((word.as_str(), c.chars().count(), *weight));
        }
    }

    exact.sort_by(|a, b| b.1.cmp(&a.1));
    prefix.sort_by(|a, b| a.1.cmp(&b.1).then(b.2.cmp(&a.2)));

    let mut out: Vec<String> = Vec::with_capacity(MAX_WUBI_CANDIDATES);
    let mut seen: HashSet<&str> = HashSet::new();
    for (word, _) in exact {
        if seen.insert(word) {
            out.push(word.to_string());
        }
    }
    for (word, _, _) in prefix {
        if out.len() >= MAX_WUBI_CANDIDATES {
            break;
        }
        if seen.insert(word) {
            out.push(word.to_string());
        }
    }
    out.truncate(MAX_WUBI_CANDIDATES);
    out
}

/// 返回该编码是否已「打满」（4 码）。UI 可据此决定是否自动上屏唯一候选。
pub fn is_wubi_full_code(code: &str) -> bool {
    normalize_wubi(code).chars().count() >= WUBI_MAX_CODE_LEN
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mini_dict() -> Dict {
        let mut d = Dict::default();
        d.wubi_entries = vec![
            ("a".to_string(), "工".to_string(), 99_454_797),
            ("aa".to_string(), "式".to_string(), 71_453_053),
            ("aaa".to_string(), "工".to_string(), 551_000_000),
            ("aaaa".to_string(), "工".to_string(), 551_000_000),
            ("aad".to_string(), "封".to_string(), 100),
            ("khlg".to_string(), "中国".to_string(), 1_220_000_000),
        ];
        d.wubi_entries
            .sort_by(|x, y| x.0.cmp(&y.0).then(y.2.cmp(&x.2)));
        d
    }

    #[test]
    fn exact_code_first() {
        let d = mini_dict();
        // "aa" 精确命中「式」，应排第一，其后才是 aaa/aaaa/aad 的前缀候选
        let got = decode_wubi("aa", &d);
        assert_eq!(got.first().map(String::as_str), Some("式"));
        assert!(got.contains(&"封".to_string()));
    }

    #[test]
    fn prefix_sorted_by_code_len() {
        let d = mini_dict();
        let got = decode_wubi("a", &d);
        // 精确的「工」(码 a) 第一；随后 2 码「式」优先于 3/4 码
        assert_eq!(got.first().map(String::as_str), Some("工"));
        let idx_shi = got.iter().position(|w| w == "式").unwrap();
        let idx_feng = got.iter().position(|w| w == "封").unwrap();
        assert!(idx_shi < idx_feng, "短码应先于长码: {got:?}");
    }

    #[test]
    fn word_entry_hit() {
        let d = mini_dict();
        assert_eq!(decode_wubi("khlg", &d), vec!["中国".to_string()]);
    }

    #[test]
    fn normalize_and_empty() {
        assert_eq!(normalize_wubi("KH-LG!!"), "khlg");
        assert_eq!(normalize_wubi("abcdefg"), "abcd"); // 截断到 4 码
        assert!(decode_wubi("123", &mini_dict()).is_empty());
        assert!(is_wubi_full_code("khlg"));
        assert!(!is_wubi_full_code("kh"));
    }
}
