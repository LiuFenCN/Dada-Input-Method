//! 快捷翻译：内置常用中英互译词典（候选内直翻）
//!
//! 数据文件 `zh_en.txt`：UTF-8、每行 `中文词=english words`，`#` 开头为注释。
//! 同一份数据建两个索引：中文→英文（拼音候选直翻）、英文→中文（英文模式直翻）。

use std::collections::HashMap;
use std::sync::OnceLock;

const ZH_EN: &str = include_str!("zh_en.txt");

fn load() -> Vec<(String, String)> {
    ZH_EN.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let eq = l.find('=')?;
            let (zh, en) = (l[..eq].trim(), l[eq + 1..].trim());
            if zh.is_empty() || en.is_empty() {
                return None;
            }
            Some((zh.to_string(), en.to_string()))
        })
        .collect()
}

/// 中文 → 英文
fn zh_en() -> &'static HashMap<String, String> {
    static M: OnceLock<HashMap<String, String>> = OnceLock::new();
    M.get_or_init(|| load().into_iter().collect())
}

/// 英文（小写）→ 中文
fn en_zh() -> &'static HashMap<String, String> {
    static M: OnceLock<HashMap<String, String>> = OnceLock::new();
    M.get_or_init(|| {
        load()
            .into_iter()
            .map(|(zh, en)| (en.to_lowercase(), zh))
            .collect()
    })
}

/// 中文 → 英文翻译（整词精确匹配，未命中返回 None）
pub fn zh_to_en(text: &str) -> Option<String> {
    zh_en().get(text).cloned()
}

/// 英文 → 中文翻译（小写归一精确匹配）
pub fn en_to_zh(text: &str) -> Option<String> {
    en_zh().get(&text.to_lowercase()).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic() {
        assert_eq!(zh_to_en("你好").as_deref(), Some("hello"));
        assert_eq!(en_to_zh("hello").as_deref(), Some("你好"));
        assert_eq!(en_to_zh("HELLO").as_deref(), Some("你好"));
    }
}
