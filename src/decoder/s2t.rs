//! 简繁转换（简体 → 繁体为主，附带繁体 → 简体）
//!
//! 策略：**常用词级优先 + 字符级兜底**。
//! - 词级表 `s2t_words.txt` 优先匹配多字词，解决"发/發/髮、后/後、干/幹/乾"等
//!   一字多繁的歧义（如 头发→頭髮、后来→後來、干部→幹部、干燥→乾燥）。
//! - 字符级表 `s2t_map.txt` 逐字转换，覆盖未进词表的简化字。
//! 两表均为 UTF-8、每行 `简=繁`，`#` 开头为注释。

use std::collections::HashMap;
use std::sync::OnceLock;

const S2T_MAP: &str = include_str!("s2t_map.txt");
const S2T_WORDS: &str = include_str!("s2t_words.txt");
const T2S_MAP: &str = include_str!("s2t_map.txt");      // 复用：简=繁 行反向构建繁→简
const T2S_MAP_EXTRA: &str = include_str!("t2s_map.txt"); // 补充：一字多繁无法反向推导的字

/// 词级最大长度（防止超长词拖慢扫描）
const MAX_WORD_LEN: usize = 8;

fn parse_pairs(data: &str) -> Vec<(String, String)> {
    data.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let eq = l.find('=')?;
            let (k, v) = (l[..eq].trim(), l[eq + 1..].trim());
            if k.is_empty() || v.is_empty() {
                return None;
            }
            Some((k.to_string(), v.to_string()))
        })
        .collect()
}

/// 字符级 简→繁 映射（懒解析一次）
fn s2t_chars() -> &'static HashMap<char, char> {
    static M: OnceLock<HashMap<char, char>> = OnceLock::new();
    M.get_or_init(|| {
        parse_pairs(S2T_MAP)
            .into_iter()
            .filter_map(|(k, v)| {
                let mut kc = k.chars();
                let mut vc = v.chars();
                let (a, b) = (kc.next()?, vc.next()?);
                if kc.next().is_some() || vc.next().is_some() {
                    return None; // 单字符对才进字符表
                }
                Some((a, b))
            })
            .collect()
    })
}

/// 词级 简→繁 映射（多字词优先）
fn s2t_words() -> &'static HashMap<String, String> {
    static M: OnceLock<HashMap<String, String>> = OnceLock::new();
    M.get_or_init(|| {
        parse_pairs(S2T_WORDS)
            .into_iter()
            .filter(|(k, _)| k.chars().count() >= 2)
            .collect()
    })
}

/// 字符级 繁→简 映射（由 s2t_map.txt 反向 + t2s_map.txt 补充构建）
fn t2s_chars() -> &'static HashMap<char, char> {
    static M: OnceLock<HashMap<char, char>> = OnceLock::new();
    M.get_or_init(|| {
        let mut m: HashMap<char, char> = HashMap::new();
        for (k, v) in parse_pairs(T2S_MAP) {
            let mut kc = k.chars();
            let mut vc = v.chars();
            let (a, b) = match (kc.next(), vc.next()) {
                (Some(a), Some(b)) => (a, b),
                _ => continue,
            };
            if kc.next().is_some() || vc.next().is_some() {
                continue;
            }
            m.insert(b, a); // 反向：繁 → 简
        }
        // 补充一字多繁（s2t_map 反向推导不出的字），t2s_map.txt 直接为 繁=简
        for (k, v) in parse_pairs(T2S_MAP_EXTRA) {
            let mut kc = k.chars();
            let mut vc = v.chars();
            let (a, b) = match (kc.next(), vc.next()) {
                (Some(a), Some(b)) => (a, b),
                _ => continue,
            };
            if kc.next().is_some() || vc.next().is_some() {
                continue;
            }
            m.insert(a, b);
        }
        m
    })
}

/// 词级 繁→简 映射（由 s2t_words.txt 反向构建，修正"頭髪/麪包"等词内歧义）
fn t2s_words() -> &'static HashMap<String, String> {
    static M: OnceLock<HashMap<String, String>> = OnceLock::new();
    M.get_or_init(|| {
        parse_pairs(S2T_WORDS)
            .into_iter()
            .filter(|(_, v)| v.chars().count() >= 2)
            .map(|(k, v)| (v, k)) // 反向：繁词 → 简词
            .collect()
    })
}

/// 简体 → 繁体
pub fn s2t(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let words = s2t_words();
    let map = s2t_chars();
    let mut out = String::with_capacity(text.len() + text.len() / 3);
    let mut i = 0;
    while i < chars.len() {
        // 词级优先：从当前字符起尝试最长匹配
        let mut replaced = false;
        for len in (2..=MAX_WORD_LEN).rev() {
            if i + len <= chars.len() {
                let w: String = chars[i..i + len].iter().collect();
                if let Some(t) = words.get(&w) {
                    out.push_str(t);
                    i += len;
                    replaced = true;
                    break;
                }
            }
        }
        if replaced {
            continue;
        }
        match map.get(&chars[i]) {
            Some(t) => out.push(*t),
            None => out.push(chars[i]),
        }
        i += 1;
    }
    out
}

/// 繁体 → 简体（词级反转 + 字符级兜底）
pub fn t2s(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let words = t2s_words();
    let map = t2s_chars();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        // 词级优先：从当前字符起尝试最长匹配
        let mut replaced = false;
        for len in (2..=MAX_WORD_LEN).rev() {
            if i + len <= chars.len() {
                let w: String = chars[i..i + len].iter().collect();
                if let Some(t) = words.get(&w) {
                    out.push_str(t);
                    i += len;
                    replaced = true;
                    break;
                }
            }
        }
        if replaced {
            continue;
        }
        out.push(map.get(&chars[i]).copied().unwrap_or(chars[i]));
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_priority() {
        // 词级歧义修正
        assert_eq!(s2t("头发"), "頭髮");
        assert_eq!(s2t("后来"), "後來");
        assert_eq!(s2t("干部"), "幹部");
    }

    #[test]
    fn char_fallback() {
        assert_eq!(s2t("你好"), "你好");
        assert_eq!(s2t("我爱中国"), "我愛中國");
        assert_eq!(t2s("我愛中國"), "我爱中国");
    }

    #[test]
    fn t2s_ambiguous_reverse() {
        // 词级反转 + 字符级补充表
        assert_eq!(t2s("軟件開發後麵頭髮"), "软件开发后面头发");
        assert_eq!(t2s("麵包、方便麵"), "面包、方便面");
        assert_eq!(t2s("乾燥"), "干燥");
        assert_eq!(t2s("幹部"), "干部");
        assert_eq!(t2s("臺北"), "台北");
    }
}
