//! 多语言词库输入方案（InputLang）
//!
//! 按注册表 `InputLang` 提供"转写 → 目标文字"候选：
//! - ja: 日语罗马字 → 假名（规则完整，确定性）
//! - ug: 维吾尔语新维文 ULY → 阿拉伯字母（贪心最长匹配）
//! - bo: 藏语 Wylie → 藏文字母（基础版：基字+元音+后加字，不处理叠写）
//! - en/fr/de/es/ru/ko/zh: 直输方案（英文模式/拼音/T9），不走本模块
//!
//! 输出统一为 `|` 分隔候选字符串，由 FFI 层包装。

/// 输入语言白名单（与设置端 INPUT_LANG_CODES 一致）
pub const INPUT_LANG_CODES: [&str; 10] = [
    "zh", "en", "ja", "ko", "ru", "ug", "bo", "fr", "de", "es",
];

// ---------------------------------------------------------------------------
// 日语罗马字 → 假名（Wāpuro rōmaji 全规则）
// ---------------------------------------------------------------------------

/// 罗马字 → 假名映射表（按 key 长度降序匹配）
const ROMAJI_TABLE: &[(&str, &str)] = &[
    // 拗音（3 字符）
    ("kya", "きゃ"), ("kyu", "きゅ"), ("kyo", "きょ"),
    ("gya", "ぎゃ"), ("gyu", "ぎゅ"), ("gyo", "ぎょ"),
    ("sha", "しゃ"), ("shu", "しゅ"), ("sho", "しょ"),
    ("ja", "じゃ"), ("ju", "じゅ"), ("jo", "じょ"),
    ("cha", "ちゃ"), ("chu", "ちゅ"), ("cho", "ちょ"),
    ("nya", "にゃ"), ("nyu", "にゅ"), ("nyo", "にょ"),
    ("hya", "ひゃ"), ("hyu", "ひゅ"), ("hyo", "ひょ"),
    ("bya", "びゃ"), ("byu", "びゅ"), ("byo", "びょ"),
    ("pya", "ぴゃ"), ("pyu", "ぴゅ"), ("pyo", "ぴょ"),
    ("mya", "みゃ"), ("myu", "みゅ"), ("myo", "みょ"),
    ("rya", "りゃ"), ("ryu", "りゅ"), ("ryo", "りょ"),
    // 清音・浊音・半浊音（2 字符）
    ("ka", "か"), ("ki", "き"), ("ku", "く"), ("ke", "け"), ("ko", "こ"),
    ("ga", "が"), ("gi", "ぎ"), ("gu", "ぐ"), ("ge", "げ"), ("go", "ご"),
    ("sa", "さ"), ("shi", "し"), ("su", "す"), ("se", "せ"), ("so", "そ"),
    ("za", "ざ"), ("ji", "じ"), ("zu", "ず"), ("ze", "ぜ"), ("zo", "ぞ"),
    ("ta", "た"), ("chi", "ち"), ("tsu", "つ"), ("te", "て"), ("to", "と"),
    ("da", "だ"), ("di", "ぢ"), ("du", "づ"), ("de", "で"), ("do", "ど"),
    ("na", "な"), ("ni", "に"), ("nu", "ぬ"), ("ne", "ね"), ("no", "の"),
    ("ha", "は"), ("hi", "ひ"), ("fu", "ふ"), ("he", "へ"), ("ho", "ほ"),
    ("ba", "ば"), ("bi", "び"), ("bu", "ぶ"), ("be", "べ"), ("bo", "ぼ"),
    ("pa", "ぱ"), ("pi", "ぴ"), ("pu", "ぷ"), ("pe", "ぺ"), ("po", "ぽ"),
    ("ma", "ま"), ("mi", "み"), ("mu", "む"), ("me", "め"), ("mo", "も"),
    ("ya", "や"), ("yu", "ゆ"), ("yo", "よ"),
    ("ra", "ら"), ("ri", "り"), ("ru", "る"), ("re", "れ"), ("ro", "ろ"),
    ("wa", "わ"), ("wo", "を"),
    ("n'", "ん"), ("nn", "ん"),
    // 单字符（1 字符，仅元音与拨音；单辅音不成音节）
    ("a", "あ"), ("i", "い"), ("u", "う"), ("e", "え"), ("o", "お"),
    ("n", "ん"),
];

/// 长音：双元音 → 长音假名组合（罗马字习惯）
const LONG_VOWEL: &[(&str, &str)] = &[
    ("aa", "ああ"), ("ii", "いい"), ("uu", "うう"), ("ee", "ええ"),
    ("ou", "おう"), ("oo", "おお"), ("ei", "えい"),
];

/// 罗马字 → 假名候选列表。错误输入返回空。
pub fn ja_romaji_to_kana(input: &str) -> Vec<String> {
    let s: Vec<char> = input.to_lowercase().chars().collect();
    if s.is_empty() || !s.iter().all(|c| c.is_ascii_alphabetic() || *c == '\'') {
        return Vec::new();
    }
    // 逐位置贪心最长匹配；支持促音（双写辅音）与长音（双元音）
    let mut i = 0usize;
    let mut out = String::new();
    while i < s.len() {
        // 促音：连续两个相同辅音（或 tch/tss 等），输出 っ 后跳过首个辅音
        if i + 1 < s.len() && s[i] == s[i + 1] && !is_vowel(s[i]) && s[i] != 'n' {
            out.push('っ');
            i += 1; // 跳过第一个，后续正常匹配
            continue;
        }
        // 长音：双元音
        if i + 1 < s.len() && is_vowel(s[i]) && s[i] == s[i + 1] {
            if let Some((_, k)) = LONG_VOWEL.iter().find(|(k, _)| *k == format!("{}{}", s[i], s[i + 1])) {
                out.push_str(k);
                i += 2;
                continue;
            }
        }
        // 长音 ou / ei
        if i + 1 < s.len() {
            let pair: String = s[i..i + 2].iter().collect();
            if let Some((_, k)) = LONG_VOWEL.iter().find(|(k, _)| *k == pair) {
                out.push_str(k);
                i += 2;
                continue;
            }
        }
        // n 边界：n 后接元音或 y 时，n 不作为独立拨音（交给后续组合）
        if s[i] == 'n' {
            if i + 1 < s.len() && (is_vowel(s[i + 1]) || s[i + 1] == 'y') {
                // n 是 na/ni/nu/ne/no 或 nya 等开头，交给表匹配
            } else {
                out.push('ん');
                i += 1;
                continue;
            }
        }
        // 最长匹配（3 → 2 → 1）
        let mut matched = false;
        for len in (1..=3).rev() {
            if i + len > s.len() {
                continue;
            }
            let cand: String = s[i..i + len].iter().collect();
            if let Some((_, kana)) = ROMAJI_TABLE.iter().find(|(k, _)| *k == cand) {
                out.push_str(kana);
                i += len;
                matched = true;
                break;
            }
        }
        if !matched {
            return Vec::new(); // 非法序列
        }
    }
    vec![out]
}

fn is_vowel(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u')
}

// ---------------------------------------------------------------------------
// 维吾尔语：新维文 ULY → 阿拉伯字母
// ---------------------------------------------------------------------------

/// ULY 转写 → 阿拉伯字母（贪心最长匹配）
const ULY_TABLE: &[(&str, &str)] = &[
    ("gh", "غ"), ("ch", "چ"), ("sh", "ش"), ("ng", "ڭ"), ("zh", "ژ"),
    ("a", "ا"), ("b", "ب"), ("c", "چ"), ("d", "د"), ("e", "ە"),
    ("f", "ف"), ("g", "گ"), ("h", "ھ"), ("i", "ى"), ("j", "ج"),
    ("k", "ك"), ("l", "ل"), ("m", "م"), ("n", "ن"), ("o", "و"),
    ("p", "پ"), ("q", "ق"), ("r", "ر"), ("s", "س"), ("t", "ت"),
    ("u", "ۇ"), ("v", "ۋ"), ("w", "ۋ"), ("x", "خ"), ("y", "ي"),
    ("z", "ز"), ("é", "ې"), ("ö", "ۆ"), ("ü", "ۈ"),
];

/// 新维文 → 阿拉伯字母。非法输入返回空。
pub fn ug_uly_to_arabic(input: &str) -> String {
    let s: Vec<char> = input.to_lowercase().chars().collect();
    if s.is_empty() {
        return String::new();
    }
    let mut i = 0usize;
    let mut out = String::new();
    while i < s.len() {
        let mut matched = false;
        for len in (1..=2).rev() {
            if i + len > s.len() {
                continue;
            }
            let cand: String = s[i..i + len].iter().collect();
            if let Some((_, ar)) = ULY_TABLE.iter().find(|(k, _)| *k == cand) {
                out.push_str(ar);
                i += len;
                matched = true;
                break;
            }
        }
        if !matched {
            return String::new();
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 藏语：Wylie 转写 → 藏文字母（基础版）
// ---------------------------------------------------------------------------

/// Wylie 基字/辅音 → 藏文字母
const WYLIE_TABLE: &[(&str, &str)] = &[
    ("kh", "ཁ"), ("th", "ཐ"), ("ph", "ཕ"), ("tsh", "ཚ"), ("dz", "ཛ"),
    ("ch", "ཆ"), ("sh", "ཤ"), ("zh", "ཞ"), ("ny", "ཉ"), ("ng", "ང"),
    ("ts", "ཙ"),
    ("k", "ཀ"), ("g", "ག"), ("c", "ཅ"), ("j", "ཇ"), ("t", "ཏ"),
    ("d", "ད"), ("n", "ན"), ("p", "པ"), ("b", "བ"), ("m", "མ"),
    ("w", "ཝ"), ("z", "ཟ"), ("'", "འ"), ("y", "ཡ"), ("r", "ར"),
    ("l", "ལ"), ("s", "ས"), ("h", "ཧ"), ("a", "ཨ"),
];

/// 藏文元音（组合符，附加到前一基字）
const WYLIE_VOWEL: &[(&str, &str)] = &[
    ("i", "ི"), ("u", "ུ"), ("e", "ེ"), ("o", "ོ"),
];

/// Wylie 转写 → 藏文。音节以空格分隔；音节内基字+元音+后加字（不处理叠写）。
pub fn bo_wylie_to_tibetan(input: &str) -> String {
    let mut out = String::new();
    for syl in input.split_whitespace() {
        let s: Vec<char> = syl.to_lowercase().chars().collect();
        if s.is_empty() {
            continue;
        }
        let mut i = 0usize;
        while i < s.len() {
            // 元音附着到前一个基字
            let one = s[i].to_string();
            if let Some((_, v)) = WYLIE_VOWEL.iter().find(|(k, _)| *k == one) {
                out.push_str(v);
                i += 1;
                continue;
            }
            // a 作为内建元音标记：独立音节 a 输出 ཨ，否则跳过
            if one == "a" {
                if s.len() == 1 {
                    out.push('ཨ');
                }
                i += 1;
                continue;
            }
            let mut matched = false;
            for len in (1..=3).rev() {
                if i + len > s.len() {
                    continue;
                }
                let cand: String = s[i..i + len].iter().collect();
                if let Some((_, tb)) = WYLIE_TABLE.iter().find(|(k, _)| *k == cand) {
                    out.push_str(tb);
                    i += len;
                    matched = true;
                    break;
                }
            }
            if !matched {
                return String::new();
            }
        }
        out.push('་');
    }
    out.trim_end_matches('་').to_string()
}


// ---------------------------------------------------------------------------
// 俄语：QWERTY 键位 → ЙЦУКЕН 西里尔字母（标准俄罗斯布局）
// ---------------------------------------------------------------------------

/// QWERTY 物理键 → 西里尔小写字母（ЙЦУКЕН）。按键即出字母，无候选选择。
const RU_KEYMAP: &[(char, char)] = &[
    ('q', 'й'), ('w', 'ц'), ('e', 'у'), ('r', 'к'), ('t', 'е'), ('y', 'н'),
    ('u', 'г'), ('i', 'ш'), ('o', 'щ'), ('p', 'з'), ('[', 'х'), (']', 'ъ'),
    ('a', 'ф'), ('s', 'ы'), ('d', 'в'), ('f', 'а'), ('g', 'п'), ('h', 'р'),
    ('j', 'о'), ('k', 'л'), ('l', 'д'), (';', 'ж'), ('\'', 'э'),
    ('z', 'я'), ('x', 'ч'), ('c', 'с'), ('v', 'м'), ('b', 'и'), ('n', 'т'),
    ('m', 'ь'), (',', 'б'), ('.', 'ю'), ('/', '.'),
];

/// QWERTY 键码串 → 西里尔字母串。非法键返回空。
pub fn ru_keymap(input: &str) -> String {
    let mut out = String::new();
    for ch in input.to_lowercase().chars() {
        match RU_KEYMAP.iter().find(|(k, _)| *k == ch) {
            Some((_, c)) => out.push(*c),
            None => return String::new(),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 韩语：QWERTY 键位 → 谚文 2-set 布局，Jamo 组合成方块字
// ---------------------------------------------------------------------------

/// 2-set 键 → 初声索引（19 个：ㄱ0 ㄲ1 ㄴ2 ㄷ3 ㄸ4 ㄹ5 ㅁ6 ㅂ7 ㅃ8 ㅅ9 ㅆ10 ㅇ11 ㅈ12 ㅉ13 ㅊ14 ㅋ15 ㅌ16 ㅍ17 ㅎ18）
const KO_CHO: &[(char, i32)] = &[
    ('q', 7), ('w', 12), ('e', 3), ('r', 0), ('t', 9), ('a', 6), ('s', 2),
    ('d', 11), ('f', 5), ('g', 18), ('z', 15), ('x', 16), ('c', 14), ('v', 17),
];

/// 2-set 键 → 中声索引（21 个：ㅏ0 ㅐ1 ㅑ2 ㅒ3 ㅓ4 ㅔ5 ㅕ6 ㅖ7 ㅗ8 ㅘ9 ㅙ10 ㅚ11 ㅛ12 ㅜ13 ㅝ14 ㅞ15 ㅟ16 ㅠ17 ㅡ18 ㅢ19 ㅣ20）
const KO_JUNG: &[(char, i32)] = &[
    ('y', 12), ('u', 6), ('i', 2), ('o', 1), ('p', 5), ('h', 8), ('j', 4),
    ('k', 0), ('l', 20), ('b', 17), ('n', 13), ('m', 18),
];

/// 复元音合并：(现有中声, 新中声) → 合并后中声索引
const KO_MERGE: &[((i32, i32), i32)] = &[
    ((8, 0), 9), ((8, 1), 10), ((8, 20), 11),  // ㅗ+ㅏ→ㅘ ㅗ+ㅐ→ㅙ ㅗ+ㅣ→ㅚ
    ((13, 4), 14), ((13, 5), 15), ((13, 20), 16),  // ㅜ+ㅓ→ㅝ ㅜ+ㅔ→ㅞ ㅜ+ㅣ→ㅟ
    ((18, 20), 19),  // ㅡ+ㅣ→ㅢ
    ((2, 5), 3), ((6, 5), 7),  // ㅑ+ㅔ→ㅒ ㅕ+ㅔ→ㅖ
];

/// 初声索引 → 终声索引（ㄸ/ㅃ/ㅉ 无终声，复合终声本轮不处理）
const KO_CHO_TO_JONG: [i32; 19] = [
    1, 2, 4, 7, 0, 8, 16, 17, 0, 19, 20, 21, 22, 0, 23, 24, 25, 26, 27,
];
/// 终声索引 → 初声索引（复合终声不可转移返回 -1）
const KO_JONG_TO_CHO: [i32; 28] = [
    -1, 0, 1, -1, 2, -1, -1, 3, 5, -1, -1, -1, -1, -1, -1, -1, 6, 7, -1, 9,
    10, 11, 12, 14, 15, 16, 17, 18,
];

/// 组合一个音节（cho/jung/jong 索引；-1 表示缺省）
fn ko_syllable(cho: i32, jung: i32, jong: i32) -> String {
    if jung < 0 {
        // 只有初声（悬空 jamo，等待元音）
        if cho >= 0 {
            return char::from_u32(0x1100 + cho as u32).unwrap_or('?').to_string();
        }
        return String::new();
    }
    let c = if cho < 0 { 11 } else { cho }; // 无初声自动 ㅇ（初声索引 0-10 必须保留）
    let j = jung.max(0);
    let k = jong.max(0);
    char::from_u32(0xAC00 + (c as u32 * 21 + j as u32) * 28 + k as u32)
        .unwrap_or('?')
        .to_string()
}

/// QWERTY 键码串 → 谚文（标准 2-set 组合：初声/中声/终声动态组合 + 复元音 + 终声转移）。
pub fn ko_compose(keybuf: &str) -> String {
    let mut out = String::new();
    let mut cho: i32 = -1;
    let mut jung: i32 = -1;
    let mut jong: i32 = -1;

    macro_rules! flush {
        ($keep_jong:expr) => {{
            out.push_str(&ko_syllable(cho, jung, if $keep_jong { jong } else { -1 }));
        }};
    }

    for ch in keybuf.to_lowercase().chars() {
        if let Some((_, idx)) = KO_JUNG.iter().find(|(k, _)| *k == ch) {
            // 中声
            if jung < 0 {
                // 新音节中声：无初声自动 ㅇ
                if cho < 0 {
                    cho = 11;
                }
                jung = *idx;
            } else if jong < 0 {
                // 已有中声：尝试复元音合并，否则新音节（ㅇ+新中声）
                if let Some((_, m)) = KO_MERGE.iter().find(|(k, _)| *k == (jung, *idx)) {
                    jung = *m;
                } else {
                    flush!(false);
                    cho = 11;
                    jung = *idx;
                }
            } else {
                // 有终声：终声转移到下音节作初声（如 핫+ㅔ → 하+세）
                let prev_jong = jong;
                flush!(false);
                cho = KO_JONG_TO_CHO[prev_jong as usize];
                jung = *idx;
                jong = -1;
            }
        } else if let Some((_, idx)) = KO_CHO.iter().find(|(k, _)| *k == ch) {
            // 初声
            if jung < 0 {
                // 无中声：悬空初声（连续初声时覆盖前一个）
                if cho >= 0 {
                    flush!(false);
                }
                cho = *idx;
            } else if jong < 0 {
                // 有中声无终声 → 作终声（初声索引 → 终声索引）
                jong = KO_CHO_TO_JONG[*idx as usize];
            } else {
                // 有终声 → 当前音节完整输出（含终声），新音节开始
                flush!(true);
                cho = *idx;
                jung = -1;
                jong = -1;
            }
        } else {
            return String::new(); // 非法键
        }
    }
    flush!(true);
    out
}

// ---------------------------------------------------------------------------
// 统一入口
// ---------------------------------------------------------------------------// ---------------------------------------------------------------------------
// 统一入口
// ---------------------------------------------------------------------------

/// 多语言转写入口：返回 `|` 分隔候选；ja 返回多候选，ug/bo 返回单候选。
pub fn multilang_input(input: &str, lang: &str) -> String {
    match lang {
        "ja" => ja_romaji_to_kana(input).join("|"),
        "ug" => ug_uly_to_arabic(input),
        "bo" => bo_wylie_to_tibetan(input),
        "ru" => ru_keymap(input),
        "ko" => ko_compose(input),
        _ => String::new(), // zh/en/fr/de/es 走直输方案
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ja_basic() {
        // wa→わ（助词 は 打 ha：konnichiha → こんにちは）
        assert_eq!(ja_romaji_to_kana("konnichiwa"), vec!["こんにちわ"]);
        assert_eq!(ja_romaji_to_kana("konnichiha"), vec!["こんにちは"]);
        assert_eq!(ja_romaji_to_kana("arigatou"), vec!["ありがとう"]);
        assert_eq!(ja_romaji_to_kana("sushi"), vec!["すし"]);
        assert_eq!(ja_romaji_to_kana("shinjuku"), vec!["しんじゅく"]);
        assert_eq!(ja_romaji_to_kana("watashi"), vec!["わたし"]);
    }

    #[test]
    fn ja_sokuon_chouon() {
        assert_eq!(ja_romaji_to_kana("nippon"), vec!["にっぽん"]);
        assert_eq!(ja_romaji_to_kana("gakkou"), vec!["がっこう"]);
        assert_eq!(ja_romaji_to_kana("chotto"), vec!["ちょっと"]);
        assert_eq!(ja_romaji_to_kana("katta"), vec!["かった"]);
        assert_eq!(ja_romaji_to_kana("kyouto"), vec!["きょうと"]);
    }

    #[test]
    fn ug_basic() {
        assert_eq!(ug_uly_to_arabic("rehmet"), "رەھمەت");
        assert_eq!(ug_uly_to_arabic("salam"), "سالام");
        assert_eq!(ug_uly_to_arabic("uyghur"), "ۇيغۇر");
        assert_eq!(ug_uly_to_arabic("dostum"), "دوستۇم");
    }

    #[test]
    fn ru_keymap_basic() {
        // ghbatn = привет（QWERTY 键位对应 ЙЦУКЕН）
        assert_eq!(ru_keymap("ghbdtn"), "привет");
        assert_eq!(ru_keymap("dctv"), "всем");
        assert_eq!(ru_keymap("fn"), "ат");
        assert_eq!(ru_keymap("privet"), "зкшмуе");
    }

    #[test]
    fn ko_compose_basic() {
        for (s, exp) in [("gksrmf", "한글"), ("dkssudgktpdy", "안녕하세요"), ("dks", "안"), ("gktpdy", "하세요"), ("rkskek", "가나다")] {
            let got = ko_compose(s);
            let gc: Vec<String> = got.chars().map(|x| format!("{:X}", x as u32)).collect();
            let ec: Vec<String> = exp.chars().map(|x| format!("{:X}", x as u32)).collect();
            eprintln!("case={} got={:?} exp={:?}", s, gc, ec);
        }
        assert_eq!(ko_compose("gksrmf"), "한글");
        assert_eq!(ko_compose("gksrmf"), "한글");
        assert_eq!(ko_compose("dkssudgktpdy"), "안녕하세요");
        assert_eq!(ko_compose("dks"), "안");
        assert_eq!(ko_compose("gktpdy"), "하세요");
        assert_eq!(ko_compose("rkskek"), "가나다");
    }
    #[test]
    fn bo_basic() {
        assert_eq!(bo_wylie_to_tibetan("bod"), "བོད");
        assert_eq!(bo_wylie_to_tibetan("a"), "ཨ");
        // 基础版不处理叠写：rgyal → ར+ག+ཡ+ལ（a 内建不输出）
        assert_eq!(bo_wylie_to_tibetan("rgyal"), "རགཡལ");
        assert_eq!(bo_wylie_to_tibetan("bsam"), "བསམ");
    }
}
