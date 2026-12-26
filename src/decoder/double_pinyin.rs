//! 小鹤双拼解码：键码 -> 全拼音节 -> 复用 `decode_pinyin`
//!
//! 小鹤键位（与 `rime-ice/double_pinyin_flypy.schema.yaml` 的 `speller/algebra`
//! + `preedit_format` 完全一致，码表来源 https://shuangpin.xyz/scheme/xiaohe）：
//! - 首键 = 声母：b~z 同名字母；zh/ch/sh 用 v/i/u；零声母分两种——
//!   ① y/w 家族（yi/wu/yue…）首键为 y/w；② a/e/o 开头的音节（ai/an/ang…）
//!   首键就是韵母首字母本身。
//! - 次键 = 韵母：a/A, o/O, e/E, i/I, u/U, v/ü, d/ai, w/ei, c/ao, z/ou,
//!   j/an, f/en, h/ang, g/eng, r/er·uan·üan, x/ia·ua, p/ie, n/iao, q/iu,
//!   m/ian, b/in, l/iang·uang, k/ing·uai, s/iong·ong, t/üe, y/un·ün。
//!
//! 解码思路：把每个 2 键码反查为合法全拼音节（与 `Dict.syll_set` 求交，
//! 自然消解次键多义），拼接成连续全拼后交给 `decode_pinyin` 组词。

/// 把全拼音节编码为小鹤双拼键码（2 个字符）。非法/不支持音节返回 `None`。
pub fn flypy_encode(syll: &str) -> Option<String> {
    let raw = syll.to_lowercase();
    // j/q/x/y 后的 u 实为 ü：ju/qu/xu/yu -> jv/qv/xv/yv
    let s = if matches!(raw.as_str(), "ju" | "qu" | "xu" | "yu") {
        format!("{}v", &raw[..1])
    } else {
        raw
    };

    // 拆分 声母 / 韵母
    let (initial, finalpart, first_key_char): (&str, &str, Option<char>) =
        if let Some(rest) = s.strip_prefix("zh") {
            ("zh", rest, None)
        } else if let Some(rest) = s.strip_prefix("ch") {
            ("ch", rest, None)
        } else if let Some(rest) = s.strip_prefix("sh") {
            ("sh", rest, None)
        } else if let Some(rest) = s.strip_prefix('y') {
            ("y", rest, Some('y'))
        } else if let Some(rest) = s.strip_prefix('w') {
            ("w", rest, Some('w'))
        } else if let Some(first) = s.chars().next() {
            if "aoe".contains(first) {
                // 零声母 a/e/o 开头：韵母 = 整个音节，首键 = 起始字母
                ("", s.as_str(), Some(first))
            } else {
                // 普通声母：取首字母
                (s.get(..1).unwrap(), &s[1..], None)
            }
        } else {
            return None;
        };

    let first_key = if let Some(c) = first_key_char {
        c
    } else {
        initial_key(initial)?
    };
    let second_key = final_key(finalpart)?;
    Some(format!("{}{}", first_key, second_key))
}

fn initial_key(initial: &str) -> Option<char> {
    Some(match initial {
        "b" => 'b',
        "p" => 'p',
        "m" => 'm',
        "f" => 'f',
        "d" => 'd',
        "t" => 't',
        "n" => 'n',
        "l" => 'l',
        "g" => 'g',
        "k" => 'k',
        "h" => 'h',
        "j" => 'j',
        "q" => 'q',
        "x" => 'x',
        "r" => 'r',
        "z" => 'z',
        "c" => 'c',
        "s" => 's',
        "y" => 'y',
        "w" => 'w',
        "zh" => 'v',
        "ch" => 'i',
        "sh" => 'u',
        _ => return None,
    })
}

fn final_key(fin: &str) -> Option<char> {
    Some(match fin {
        "a" => 'a',
        "o" => 'o',
        "e" => 'e',
        "i" => 'i',
        "u" => 'u',
        "ü" | "v" => 'v',
        "ai" => 'd',
        "ei" => 'w',
        "ao" => 'c',
        "ou" => 'z',
        "an" => 'j',
        "en" => 'f',
        "ang" => 'h',
        "eng" => 'g',
        "er" => 'r',
        "ia" => 'x',
        "ie" => 'p',
        "iao" => 'n',
        "iu" => 'q',
        "ian" => 'm',
        "in" => 'b',
        "iang" => 'l',
        "ing" => 'k',
        "iong" => 's',
        "ua" => 'x',
        "uo" => 'o',
        "uai" => 'k',
        "ui" => 'v',
        "uan" => 'r',
        "un" => 'y',
        "uang" => 'l',
        "ong" => 's',
        "üe" | "ue" | "ve" => 't',
        "üan" => 'r',
        "ün" => 'y',
        _ => return None,
    })
}

/// 遍历 `syll_set`，反查构建 双拼码 -> 合法音节 的索引。
/// 多音节码按字符词频降序排列，使解码优先取常用音节。
#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::Dict;
    use crate::decoder::double_pinyin_data::{decode_double_pinyin_scheme, DoublePinyinScheme};

    #[test]
    fn test_flypy_encode() {
        assert_eq!(flypy_encode("ni"), Some("ni".to_string()));
        assert_eq!(flypy_encode("hao"), Some("hc".to_string()));
        assert_eq!(flypy_encode("yue"), Some("yt".to_string()));
        assert_eq!(flypy_encode("zhang"), Some("vh".to_string()));
        assert_eq!(flypy_encode("chuang"), Some("il".to_string()));
        assert_eq!(flypy_encode("qian"), Some("qm".to_string()));
        assert_eq!(flypy_encode("ming"), Some("mk".to_string()));
        assert_eq!(flypy_encode("yi"), Some("yi".to_string()));
        assert_eq!(flypy_encode("wu"), Some("wu".to_string()));
        assert_eq!(flypy_encode("ai"), Some("ad".to_string()));
        assert_eq!(flypy_encode("an"), Some("aj".to_string()));
        assert_eq!(flypy_encode("ang"), Some("ah".to_string()));
        assert_eq!(flypy_encode("lü"), Some("lv".to_string()));
        assert_eq!(flypy_encode("jun"), Some("jy".to_string()));
        assert_eq!(flypy_encode("shu"), Some("uu".to_string()));
    }

    fn load_dict() -> Dict {
        let dir = std::path::Path::new("dadaime/dadaime-sdk/src/main/assets/decoder");
        Dict::from_rime_dict_dir(dir)
    }

    #[test]
    fn test_decode_double_pinyin() {
        let dict = load_dict();
        // 两层候选模型：双拼同样走 decode_pinyin，整词 你好 置顶 + 逐音节候选。
        // 你好 = ni + hao = "ni" + "hc" = "nihc"
        let r = decode_double_pinyin_scheme("nihc", DoublePinyinScheme::Flypy, &dict);
        assert_eq!(r.composition, "你好", "composition={:?}", r.composition);
        assert_eq!(
            r.candidates.first().map(|(w, _)| w.as_str()),
            Some("你好"),
            "nihc 首候选应为整词: {:?}",
            &r.candidates.iter().take(5).collect::<Vec<_>>()
        );
        assert!(
            r.candidates.iter().any(|(w, _)| w == "你" || w == "尼" || w == "泥"),
            "candidates={:?}",
            &r.candidates.iter().take(10).collect::<Vec<_>>()
        );
        // 中国 = zhong + guo = "vs" + "go"
        let r2 = decode_double_pinyin_scheme("vsgo", DoublePinyinScheme::Flypy, &dict);
        assert_eq!(r2.composition, "中国", "composition={:?}", r2.composition);
        assert_eq!(
            r2.candidates.first().map(|(w, _)| w.as_str()),
            Some("中国"),
            "vsgo 首候选应为整词: {:?}",
            &r2.candidates.iter().take(5).collect::<Vec<_>>()
        );
        assert!(
            r2.candidates.iter().any(|(w, _)| w == "中"),
            "candidates={:?}",
            &r2.candidates.iter().take(10).collect::<Vec<_>>()
        );
        // 我们 = wo + men = "wo" + "mf"
        let r3 = decode_double_pinyin_scheme("womf", DoublePinyinScheme::Flypy, &dict);
        assert_eq!(r3.composition, "我们", "composition={:?}", r3.composition);
        assert!(
            r3.candidates.iter().any(|(w, _)| w == "我"),
            "candidates={:?}",
            &r3.candidates.iter().take(10).collect::<Vec<_>>()
        );
        assert_eq!(
            r3.candidates.first().map(|(w, _)| w.as_str()),
            Some("我们"),
            "womf 首候选应为整词: {:?}",
            &r3.candidates.iter().take(5).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_decode_device_dict_all_schemes() {
        let dir = std::path::Path::new("dadaime/dadaime-sdk/src/main/assets/decoder");
        let dict = Dict::from_rime_dict_dir(dir);
        eprintln!(
            "[device-dict] char_by_syll={} syll_set={}",
            dict.char_by_syll.len(),
            dict.syll_set.len()
        );
        let cases: &[(&str, DoublePinyinScheme)] = &[
            ("nihc", DoublePinyinScheme::Flypy),
            ("nihk", DoublePinyinScheme::Natural),
            ("nihk", DoublePinyinScheme::Abc),
            ("nihk", DoublePinyinScheme::Mspy),
            ("nihk", DoublePinyinScheme::Sogou),
            ("nihq", DoublePinyinScheme::Ziguang),
            ("njhb", DoublePinyinScheme::Ls17),
            ("nihd", DoublePinyinScheme::Shoudao),
        ];
        for (code, scheme) in cases {
            let r = decode_double_pinyin_scheme(code, *scheme, &dict);
            eprintln!(
                "[device-dict] code={} scheme={:?} composition={} candidates={:?}",
                code, scheme, r.composition, r.candidates
            );
        }
    }
}
