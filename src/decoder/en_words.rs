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

/// 【v382】`s` 是否是**某个常用英文词的前缀**（4..=12 个字母）。
///
/// 用途：识别"正在往一个英文单词上打的中间态"。形态规则（`looks_like_english_word`
/// 的"无 3 连辅"）会把 `workbu`（rkb 三连辅）否掉，于是容错纠错把它当成打错的拼音，
/// 纠成「我热补」并顺手清掉 remainder —— 组字区从 `wo rkbu` 塌成 `wo`，用户看到
/// 的就是"拼音被吞"（实测 `workb` 完整、多打一个 `u` 就只剩 `wo`）。
///
/// 调用方必须先保证**整串切不出完整拼音**：能完整切分的串是拼音（`gongsi`/`nihao`），
/// 永远不该走这里。
pub fn is_common_english_prefix(s: &str) -> bool {
    let n = s.len();
    if !(4..=24).contains(&n) || !s.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    let tab = table();
    let max = n.min(12);
    (4..=max).any(|k| tab.contains(&s[..k]))
}

/// 词表规模（诊断用，日志里打一次）。
pub fn table_size() -> usize {
    table().len()
}
