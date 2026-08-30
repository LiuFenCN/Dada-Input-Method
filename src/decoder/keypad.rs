//! T9 九键键位映射与拼音→数字投影

/// 数字键 -> 对应字母（标准九键布局）
pub const KEYPAD: &[(&str, &str)] = &[
    ("2", "abc"),
    ("3", "def"),
    ("4", "ghi"),
    ("5", "jkl"),
    ("6", "mno"),
    ("7", "pqrs"),
    ("8", "tuv"),
    ("9", "wxyz"),
];

/// 字母 -> 数字键（'v' 视作 ü，落在 8 键）
pub fn letter_to_digit(c: char) -> Option<char> {
    let c = c.to_ascii_lowercase();
    for (d, letters) in KEYPAD {
        if letters.contains(c) {
            return d.chars().next();
        }
    }
    None
}

/// 拼音（可多音节，空格分隔）-> T9 数字串
pub fn pinyin_to_t9(pinyin: &str) -> String {
    pinyin
        .chars()
        .filter_map(letter_to_digit)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_letter_to_digit() {
        assert_eq!(letter_to_digit('n'), Some('6'));
        assert_eq!(letter_to_digit('i'), Some('4'));
        assert_eq!(letter_to_digit('h'), Some('4'));
        assert_eq!(letter_to_digit('a'), Some('2'));
        assert_eq!(letter_to_digit('o'), Some('6'));
    }

    #[test]
    fn test_pinyin_to_t9() {
        assert_eq!(pinyin_to_t9("ni"), "64");
        assert_eq!(pinyin_to_t9("hao"), "426");
        assert_eq!(pinyin_to_t9("ni hao"), "64426");
    }
}
