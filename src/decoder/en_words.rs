//! 常用英文词表（编译期内嵌，`en_common.txt` 一行一空格分隔）。
//!
//! 【为什么需要它：v241】
//! 用户在中文态打英文，命中词库里的英文词本该原样上屏，但旧判据是
//! `parsed_end == 0 && looks_like_english_word(...)` —— 要求"整串开头就切不出音节"，
//! 于是 `server`（开头能切 `se`）、`design`（`de`）、`render`（`ren`）、`shader`（`sha`）、
//! `world`（`wo`）全被判成拼音，首位出「色驴儿 / 的死 / 认得 / 啥的 / 我」；
//! `chrome`（`chr` 三连辅）、`android`（`ndr`）、`vscode`（`vsc`）则被形态规则否掉。
//!
//! 光靠形态猜是死路：放宽辅音簇会把 `xuiianjukumulu`（打错的拼音）也判成英文。
//! 所以改成**查表**：命中常用英文词才是英文，然后由调用方在原串**切不完整**时才置顶 ——
//! 切得完整的一律按拼音走，`long`(龙)/`hen`(很)/`man`(慢) 这类同形词不受影响。
//!
//! ⚠️ 表里允许出现合法拼音（`long`/`most`/`more`），因为调用方已用 `!full_match` 挡住：
//! 这些串都能完整切分，永远走不到查表这一步。
use std::collections::HashSet;
use std::sync::OnceLock;

static RAW: &str = include_str!("en_common.txt");

fn table() -> &'static HashSet<&'static str> {
    static TAB: OnceLock<HashSet<&'static str>> = OnceLock::new();
    TAB.get_or_init(|| {
        RAW.split_whitespace()
            .filter(|w| w.len() >= 4 && w.bytes().all(|b| b.is_ascii_lowercase()))
            .collect()
    })
}

/// `s` 是否为常用英文单词（调用方保证已小写、且整串切不出拼音）。
pub fn is_common_english(s: &str) -> bool {
    let n = s.len();
    if !(4..=24).contains(&n) {
        return false;
    }
    if !s.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    table().contains(s)
}

/// 词表规模（诊断用，日志里打一次）。
pub fn table_size() -> usize {
    table().len()
}
