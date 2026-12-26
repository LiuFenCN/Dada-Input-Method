//! 【许可替换】汉字 → 拼音文本工具（**替代 pinyin4j / GPL-2.0**）
//!
//! 背景：安卓侧 `dadaime-sdk/.../libs/pinyin4j/`（含 `ResourceHelper.java` 的 GNU GPL v2 头）
//! 是 GPL-2.0 组件，却随 APK 分发且被实际调用（`EditPhrasesView` 常用语简拼、
//! `HWEngine` 手写候选注音）。GPL-2 要求整体开源 ⇒ 与"闭源商用"直接冲突。
//!
//! 本模块用**自研 + 宽松许可数据**复刻它用到的两个函数：
//!   - `head_chars`        ≈ `pinyin4j.PinyinHelper.getPinYinHeadChar`
//!   - `toned`             ≈ `pinyin4j.PinyinHelper.toHanYuPinyin`（WITH_TONE_MARK）
//!
//! 数据来源：`tone_pinyin.rs`（由 pypinyin/**MIT** 生成，覆盖词库全部汉字），
//! 无任何 GPL 依赖 ⇒ 可闭源商用，同时体积从 1.2 MB(Java+数据) 降到 0（编进 .so 常量表）。
//!
//! 语义对齐说明：pinyin4j 的这两个函数**都是逐字符**在
//! `unicode_to_hanyu_pinyin.txt` 的 Trie 上取"该码位的最长匹配"，
//! **不做词组多音字消歧**。因此这里同样采用"逐字最常用读音"，
//! 与原实现行为一致（`银行` → `yín xíng`，与原实现相同，不是回归）。

use super::tone_pinyin::tone_of_char;

/// 把可能带声调符号的音节首字母折回 ASCII 小写字母。
///
/// ⚠️ 这里是必须的一步：`tone_pinyin.rs` 的音节是**带声调符号**的，
/// 而声调标在元音上。以元音开头的音节（`èr` 二、`ān` 安、`ài` 爱、`ōu` 欧、`ér` 儿…）
/// 首字符是 `è`/`ā`/`à` 这类**非 ASCII** 字符，直接 `is_ascii_alphabetic()` 会漏掉，
/// 导致退化成"原样输出汉字"。踩过：`head_chars("一二三四五六", 4)` 得到 `y二ss`。
///
/// 声调元音覆盖：a 系 `āáǎàà`、e 系 `ēéěè`、i 系 `īíǐì`、o 系 `ōóǒò`、u 系 `ūúǔù`，
/// 以及 `ü` 系 `ǖǘǚǜ`（折成 `v`，与拼音输入法的 `v`=ü 约定一致）。
fn fold_first(syl: &str) -> Option<char> {
    match syl.chars().next()? {
        c @ 'a'..='z' => Some(c),
        // a 系
        'ā' | 'á' | 'ǎ' | 'à' => Some('a'),
        // e 系（含 ê）
        'ē' | 'é' | 'ě' | 'è' | 'ê' | 'ế' | 'ề' => Some('e'),
        // i 系
        'ī' | 'í' | 'ǐ' | 'ì' => Some('i'),
        // o 系
        'ō' | 'ó' | 'ǒ' | 'ò' => Some('o'),
        // u 系
        'ū' | 'ú' | 'ǔ' | 'ù' => Some('u'),
        // ü 系
        'ü' | 'ǖ' | 'ǘ' | 'ǚ' | 'ǜ' => Some('v'),
        _ => None,
    }
}

/// 取带声调音节的首字母（`yī`→`y`，`zhōng`→`z`，`èr`→`e`）。
fn first_letter(syl: &str) -> Option<char> {
    fold_first(syl)
}

/// 汉字串 → 拼音首字母简拼（**替代 `PinyinHelper.getPinYinHeadChar`**）。
///
/// 规则与 pinyin4j 完全一致：
/// - 有读音的汉字 → 取该字读音首字母；
/// - 无读音记录但**是字母**的字符（含非 ASCII 字母）→ 原样保留；
/// - 其余（标点、数字、符号）→ 丢弃；
/// - 结果达到 `max` 个字符即截断（pinyin4j 硬编码为 4）。
///
/// 例：`"西湖"` → `"xh"`；`"qq.com"` → `"qqcom"`；`"@银行"` → `"yh"`。
pub fn head_chars(text: &str, max: usize) -> String {
    let mut out = String::with_capacity(max.min(8));
    let mut n = 0usize;
    for ch in text.chars() {
        if n >= max {
            break;
        }
        if let Some(c) = tone_of_char(ch).and_then(first_letter) {
            out.push(c);
            n += 1;
        } else if ch.is_alphabetic() {
            // 与 Java `Character.isLetter` 对齐：无拼音记录的字母原样保留
            out.push(ch);
            n += 1;
        }
    }
    out
}

/// 汉字串 → 带声调拼音，用 `sep` 连接（**替代 `PinyinHelper.toHanYuPinyin`**）。
///
/// 规则与 pinyin4j 一致：
/// - 有读音的汉字 → 该字带声调读音（`一`→`yī`，`西`→`xī`）；
/// - **无读音记录的字符一律跳过**（pinyin4j 同样不输出）；
/// - 全部字符都无法注音 → 返回空串（调用方自行回退，如显示原文）。
///
/// 例：`toned("西湖", "'")` → `"xī'hú"`；`toned("便宜", "'")` → `"biàn'yí"`。
pub fn toned(text: &str, sep: &str) -> String {
    let mut parts: Vec<&'static str> = Vec::new();
    for ch in text.chars() {
        if let Some(t) = tone_of_char(ch) {
            parts.push(t);
        }
    }
    parts.join(sep)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_basic() {
        assert_eq!(head_chars("西湖", 4), "xh");
        assert_eq!(head_chars("便宜", 4), "by");
    }

    #[test]
    fn head_ascii_and_punct() {
        // 字母保留、标点丢弃（与 Java Character.isLetter 行为一致）
        assert_eq!(head_chars("qq.com", 4), "qqco");
        assert_eq!(head_chars("a1b2", 4), "ab");
    }

    #[test]
    fn head_max_truncates() {
        // 一=yī 二=èr 三=sān 四=sì ⇒ 前 4 个字即 "yess"，第 5 个（五=wǔ）被截断
        assert_eq!(head_chars("一二三四五六", 4), "yess");
        assert_eq!(head_chars("一二三四五六", 2), "ye");
    }

    #[test]
    fn head_vowel_initial() {
        // 元音开头的音节，声调符号标在首字母上（è/ā/à/ō/ó…）——
        // 必须折回 ASCII，否则退化成"原样输出汉字"（曾得到 "y二ss"）
        assert_eq!(head_chars("二", 4), "e");
        assert_eq!(head_chars("爱我", 4), "aw");
        assert_eq!(head_chars("安全", 4), "aq");
        assert_eq!(head_chars("欧洲", 4), "oz");
        assert_eq!(head_chars("儿", 4), "e");
        assert_eq!(head_chars("藕", 4), "o");
        assert_eq!(head_chars("哦", 4), "o");
    }

    #[test]
    fn toned_basic() {
        assert_eq!(toned("西湖", "'"), "xī'hú");
        assert_eq!(toned("一", "'"), "yī");
    }

    #[test]
    fn toned_skips_non_chinese() {
        assert_eq!(toned("a一b", "'"), "yī");
        assert_eq!(toned("abc", "'"), "");
    }
}
