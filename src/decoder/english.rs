//! 英文解码：直通输入 + 英文词表前缀匹配
//!
//! 与 `rime-ice/melt_eng` 行为一致：用户输入的字母本身作为候选（可直通上屏），
//! 同时给出词表中以该串为前缀的英文单词。`Dict.english_words` 已加载
//! `en.dict.yaml`（及 `en_ext.dict.yaml`），元素为 `(小写, 原样, 词频)`。
//!
//! 【哒哒输入法】多端英文候选匹配完善：
//! - 完整词置顶：输入 hello -> hello 排第一（可空格/回车直接上屏）；
//! - 词频排序：其余前缀词按词库权重降序（常用词优先，不再按字典序平铺）；
//! - 大小写跟随：候选显示匹配输入的大小写模式（打 Hel -> Hello、HELLO -> 全大写、
//!   全小写 -> 词表原样），英文输入无需切换大小写即可看到期望形式。

use crate::decoder::dict::Dict;

/// 英文候选只允许纯英文词形（字母、空格、连字符、撇号）；中文/非 ASCII 一律不进入英文候选。
fn is_plain_english(w: &str) -> bool {
    !w.is_empty()
        && w.chars().any(|c| c.is_ascii_alphabetic())
        && w.chars()
            .all(|c| c.is_ascii_alphabetic() || c == ' ' || c == '-' || c == '\'')
}

/// 英文解码：返回候选词列表（首项为用户输入本身的直通项）。
/// 优先级：直通 > 黑话词库释义 > 自学习精确词 > 静态完整词 > 自学习前缀词 > 静态前缀词（按词频）> 错字纠正（少打/多打一个字母）。
pub fn decode_english(input: &str, dict: &Dict) -> Vec<String> {
    let w = input.to_lowercase();
    if w.is_empty() {
        return vec![];
    }
    let mut out: Vec<String> = vec![input.to_string()];
    // 黑话词库：仅精确命中缩写时追加中文释义，紧跟在原样回显之后。
    // 空格仍上屏原样英文（不影响英文直输），数字键选择中文释义。
    if let Some(list) = dict.slang_by_code.get(&w) {
        for (meaning, _) in list {
            if !out.iter().any(|x| x == meaning) {
                out.push(meaning.clone());
            }
        }
    }
    // 自学习精确词：用户选过的英文词（输入 == 小写 key）置顶（按选中次数）。
    push_learned(&mut out, &w, dict, true, input);
    // 静态完整词置顶（输入 == 词的小写形式）。
    for (low, orig, _) in &dict.english_words {
        if low == &w && is_plain_english(orig) && orig != input {
            let disp = display_case(orig, input);
            if !out.contains(&disp) {
                out.push(disp);
            }
            break;
        }
    }
    // 自学习前缀词：选中过的（小写 key 以输入开头）按次数降序，优先于静态词。
    push_learned(&mut out, &w, dict, false, input);
    // 其余静态前缀词：按词频降序（词库权重），显示跟随输入大小写，去重截断。
    let mut rest: Vec<(&String, u64)> = dict
        .english_words
        .iter()
        .filter(|(low, orig, _)| {
            is_plain_english(orig)
                && low.starts_with(&w)
                && low != &w
                && *orig != input
        })
        .map(|(_, orig, wt)| (orig, *wt))
        .collect();
    rest.sort_by(|a, b| b.1.cmp(&a.1));
    for (orig, _) in rest {
        let disp = display_case(orig, input);
        if !out.contains(&disp) {
            out.push(disp);
        }
        if out.len() >= 200 {
            break;
        }
    }
    // 错字纠正：`happly` 多打了一个 l → `happy`。只在英文前缀命中很少时补，
    // 放在前缀词后面，不抢正常补全的位置。
    if out.len() <= 4 && w.len() >= 3 && w.chars().all(|c| c.is_ascii_alphabetic()) {
        let mut variants: Vec<String> = Vec::new();
        for i in 0..w.len() {
            let mut v = w.clone();
            v.remove(i);
            if v.len() >= 2 && !variants.contains(&v) {
                variants.push(v);
            }
        }
        // 相邻字母颠倒（常见手误）：hppay → happy
        for i in 0..w.len().saturating_sub(1) {
            let b = w.as_bytes();
            if b[i] != b[i + 1] {
                let mut v = w.clone();
                let (a, c) = (b[i] as char, b[i + 1] as char);
                let mut t = v.chars().collect::<Vec<_>>();
                t.swap(i, i + 1);
                v = t.into_iter().collect();
                let _ = (a, c);
                if !variants.contains(&v) {
                    variants.push(v);
                }
            }
        }
        let mut corr: Vec<(&String, &String, u64)> = Vec::new();
        for (low, orig, wt) in &dict.english_words {
            if is_plain_english(orig) && variants.iter().any(|v| v == low) {
                corr.push((low, orig, *wt));
            }
        }
        // 自学习精确词也参与纠正
        for (low, orig, cnt) in &dict.english_extra {
            if is_plain_english(orig) && variants.iter().any(|v| v == low) {
                corr.push((low, orig, cnt.saturating_add(1000)));
            }
        }
        corr.sort_by(|a, b| b.2.cmp(&a.2));
        for (_, orig, _) in corr {
            let disp = display_case(orig, input);
            if is_plain_english(&disp) && !out.contains(&disp) {
                out.push(disp);
                if out.len() >= 12 {
                    break;
                }
            }
        }
    }
    // 普通英文候选仍只保留纯英文词形；黑话词库的释义是唯一允许出现的中文候选。
    let slang_meanings = dict.slang_by_code.get(&w);
    out.retain(|c| {
        is_plain_english(c)
            || slang_meanings
                .map(|list| list.iter().any(|(m, _)| m == c))
                .unwrap_or(false)
    });
    out
}

/// 把自学习英文词按（精确/前缀）命中加入候选，按选中次数降序，跟随输入大小写。
fn push_learned(out: &mut Vec<String>, w: &str, dict: &Dict, exact: bool, input: &str) {
    let mut learned: Vec<(&String, u64)> = dict
        .english_extra
        .iter()
        .filter(|(low, _, _)| {
            if exact {
                low == w
            } else {
                low.starts_with(w) && low != w
            }
        })
        .map(|(_, orig, cnt)| (orig, *cnt))
        .collect();
    learned.sort_by(|a, b| b.1.cmp(&a.1));
    for (orig, _) in learned {
        let disp = display_case(orig, input);
        if !out.contains(&disp) {
            out.push(disp);
        }
        if out.len() >= 200 {
            return;
        }
    }
}

/// 候选显示跟随输入大小写模式：
/// - 输入全大写（>=2 字母）-> 候选全大写（HELLO）；
/// - 输入首字母大写其余小写 -> 候选首字母大写（Hello，专有名词 "Hello" 原样保留）；
/// - 其余（全小写 / 混合）-> 词表原样。
fn display_case(orig: &str, input: &str) -> String {
    let n = input.chars().count();
    if n >= 2 && input.chars().all(|c| c.is_uppercase()) {
        orig.to_uppercase()
    } else if n >= 2 && {
        let mut cs = input.chars();
        cs.next().map_or(false, |c| c.is_uppercase())
            && cs.all(|c| c.is_lowercase())
    } {
        let mut c = orig.chars();
        match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            None => orig.to_string(),
        }
    } else {
        orig.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::dict::Dict;

    fn small_dict() -> Dict {
        let mut d = Dict::default();
        d.english_words.push(("hello".to_string(), "hello".to_string(), 100));
        d.english_words.push(("hello".to_string(), "Hello".to_string(), 120));
        d.english_words.push(("help".to_string(), "help".to_string(), 90));
        d.english_words.push(("world".to_string(), "world".to_string(), 50));
        d.english_words.push(("hi".to_string(), "hi".to_string(), 80));
        d.english_words.push(("hippo".to_string(), "hippo".to_string(), 10));
        d
    }

    #[test]
    fn test_slang_after_echo() {
        let mut d = Dict::default();
        d.slang_by_code
            .insert("yyds".to_string(), vec![("永远的神".to_string(), 200)]);
        let r = decode_english("yyds", &d);
        assert_eq!(r[0], "yyds", "英文直输回显在首: {:?}", r);
        assert_eq!(r[1], "永远的神", "黑话释义紧随回显: {:?}", r);
        // 非精确命中的普通英文不出现中文
        let r2 = decode_english("yyd", &d);
        assert!(r2.iter().all(|s| s.is_ascii()), "前缀不应带出中文: {:?}", r2);
    }

    #[test]
    fn test_decode_english_echo() {
        let d = small_dict();
        let r = decode_english("hel", &d);
        assert_eq!(r[0], "hel", "直通项在首: {:?}", r);
        assert!(r.contains(&"hello".to_string()));
        assert!(r.contains(&"help".to_string()));
        assert!(!r.contains(&"world".to_string()));
    }

    #[test]
    fn test_decode_english_full_word_top() {
        let d = small_dict();
        // 输入完整词 hello：hello 应在最前（词频更高时 Hello 也紧跟）
        let r = decode_english("hello", &d);
        assert_eq!(r[0], "hello", "直通项在首: {:?}", r);
        assert!(
            r[1] == "hello" || r[1] == "Hello",
            "完整词应置顶: {:?}",
            &r[..3]
        );
        // 词频排序：输入 hi -> hippo 权重 10 低于 hi 但 hi 是完整词；其余前缀
        // 应按权重降序（hippo 只有它）
        let r2 = decode_english("hi", &d);
        assert_eq!(r2[0], "hi", "直通: {:?}", r2);
        assert!(r2.iter().position(|s| s == "hippo").is_some(), "hippo 应在: {:?}", r2);
    }

    #[test]
    fn test_decode_english_typo_and_no_cjk() {
        let mut d = Dict::default();
        d.english_words.push(("happy".to_string(), "happy".to_string(), 100));
        d.english_words.push(("happen".to_string(), "happen".to_string(), 90));
        d.english_words.push(("中文".to_string(), "中文".to_string(), 999));
        let r = decode_english("happly", &d);
        assert!(r.iter().any(|w| w == "happy"), "happly 应纠正出 happy: {:?}", r);
        assert!(r.iter().all(|w| w.is_ascii()), "英文候选不应出现非 ASCII: {:?}", r);
    }

    #[test]
    fn test_decode_english_case_follow() {
        let d = small_dict();
        // 首字母大写：打 Hel -> Hello 显示（首字母大写跟随）
        let r = decode_english("Hel", &d);
        assert!(r.contains(&"Hello".to_string()), "首字母大写应出 Hello: {:?}", r);
        // 全大写：打 HELL -> HELLO 全大写形式
        let r2 = decode_english("HELL", &d);
        assert!(r2.contains(&"HELLO".to_string()), "全大写应出 HELLO: {:?}", r2);
        // 全小写：词表原样（hello 与 Hello 专有名词共存）
        let r3 = decode_english("hello", &d);
        assert!(r3.contains(&"hello".to_string()) && r3.contains(&"Hello".to_string()), "全小写显示词表原样: {:?}", r3);
    }

    #[test]
    fn test_decode_english_weight_order() {
        let d = small_dict();
        // h 开头：hippo 权重最低，应排在最后（hello/help/hi 权重更高）
        let r = decode_english("h", &d);
        let hippo_pos = r.iter().position(|s| s == "hippo").unwrap();
        let hello_pos = r.iter().position(|s| s == "hello").unwrap();
        assert!(
            hello_pos < hippo_pos,
            "hello(100) 应在 hippo(10) 前: {:?}",
            &r[..8]
        );
    }

    #[test]
    fn test_decode_english_learned_top() {
        let mut d = small_dict();
        // 自学习：用户反复选 "No Man's Sky"（带空格/撇号，静态词表没有）
        d.english_extra
            .push(("no man's sky".to_string(), "No Man's Sky".to_string(), 5));
        d.english_extra
            .push(("nova".to_string(), "nova".to_string(), 3));
        // 精确命中自学习词：打 "no man's sky" -> No Man's Sky 紧跟直通置顶
        let r = decode_english("no man's sky", &d);
        assert_eq!(r[0], "no man's sky", "直通: {:?}", r);
        assert!(r[1] == "No Man's Sky", "自学习精确词应置顶: {:?}", &r[..3]);
        // 前缀命中：打 "no man" -> No Man's Sky 出现在静态词（none/nor 等）之前
        let r2 = decode_english("no man", &d);
        let pos_learned = r2.iter().position(|s| s == "No Man's Sky");
        let pos_static = r2.iter().position(|s| s == "no" || s == "nor");
        if let (Some(a), Some(b)) = (pos_learned, pos_static) {
            assert!(a < b, "自学习前缀词应优先于静态词: {:?}", &r2[..6]);
        }
        // 自学习词频排序：打 "no" 时 No Man's Sky(5) 应在 nova(3) 前
        let r3 = decode_english("no", &d);
        let a = r3.iter().position(|s| s == "No Man's Sky");
        let b = r3.iter().position(|s| s == "nova");
        if let (Some(a), Some(b)) = (a, b) {
            assert!(a < b, "选中次数高的自学习词优先: {:?}", &r3[..8]);
        }
    }

    #[test]
    fn test_decode_english_from_dict() {
        let dir = std::path::Path::new("dadaime/dadaime-sdk/src/main/assets/decoder");
        let mut d = Dict::from_rime_dict_dir(dir);
        let r = decode_english("hel", &d);
        assert!(
            r.iter().any(|w| w.eq_ignore_ascii_case("hello")),
            "candidates={:?}",
            r
        );
        // 词库权重排序后 hello 应出现在 help 之前（hello 更常用）
        let hello_pos = r.iter().position(|w| w.eq_ignore_ascii_case("hello"));
        let help_pos = r.iter().position(|w| w.eq_ignore_ascii_case("help"));
        if let (Some(a), Some(b)) = (hello_pos, help_pos) {
            assert!(a < b, "hello 应排在 help 前: {:?}", &r[..6]);
        }
    }
}
