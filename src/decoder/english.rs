//! 英文解码：直通输入 + 英文词表前缀匹配
//!
//! 与 `rime-ice/melt_eng` 行为一致：用户输入的字母本身作为候选（可直通上屏），
//! 同时给出词表中以该串为前缀的英文单词。`Dict.english_words` 已加载
//! `en.dict.yaml`（及 `en_ext.dict.yaml`），元素为 `(小写, 原样)`。

use crate::decoder::dict::Dict;

/// 英文解码：返回候选词列表（首项为用户输入本身的直通项）。
pub fn decode_english(input: &str, dict: &Dict) -> Vec<String> {
    let w = input.to_lowercase();
    if w.is_empty() {
        return vec![];
    }
    let mut out: Vec<String> = vec![w.clone()];
    for (low, orig) in &dict.english_words {
        if low.starts_with(&w) && orig != &w {
            out.push(orig.clone());
        }
    }
    out.truncate(200);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::dict::Dict;
    use std::path::Path;

    #[test]
    fn test_decode_english_echo() {
        let mut d = Dict::default();
        d.english_words
            .push(("hello".to_string(), "hello".to_string()));
        d.english_words
            .push(("help".to_string(), "help".to_string()));
        d.english_words
            .push(("world".to_string(), "world".to_string()));
        let r = decode_english("hel", &d);
        assert!(r.contains(&"hel".to_string()));
        assert!(r.contains(&"hello".to_string()));
        assert!(r.contains(&"help".to_string()));
        assert!(!r.contains(&"world".to_string()));
    }

    #[test]
    fn test_decode_english_from_dict() {
        let dir = Path::new("yuyanime/yuyansdk/src/main/assets/decoder");
        let mut d = Dict::from_rime_dict_dir(dir);
        let r = decode_english("hel", &d);
        assert!(
            r.iter().any(|w| w.eq_ignore_ascii_case("hello")),
            "candidates={:?}",
            r
        );
    }
}
