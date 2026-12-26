//! 简拼容错回归测试：zhqian / nhao / zhaung / 多音节简拼/纯缩写
use ime_core::decoder::{Dict, decode_pinyin};

fn load_dict() -> Dict {
    let dir = std::path::Path::new("dadaime/dadaime-sdk/src/main/assets/decoder");
    Dict::from_rime_dict_dir(dir)
}

fn top_cands(inp: &str, dict: &Dict, n: usize) -> Vec<String> {
    let r = decode_pinyin(inp, dict);
    r.candidates
        .iter()
        .take(n)
        .map(|(w, _)| w.clone())
        .collect()
}

#[test]
fn diag_zhqian_nhao_zhaung() {
    let dict = load_dict();
    let expect = [
        ("zhqian", "之前"),
        ("nhao", "你好"),
        ("zhaung", "装"),
        ("nzhenbucuo", "你真不错"),
        ("nzhenniua", "你真牛"),
        ("nzhniua", "你真牛"),
    ];
    for (inp, want) in expect {
        let top = top_cands(inp, &dict, 12);
        assert!(
            top.iter().any(|w| w.contains(&want.to_string())),
            "input={inp} 未命中 {want}: {top:?}"
        );
    }
}

#[test]
fn diag_multi_syllable_shorthand() {
    let dict = load_dict();
    for (inp, want) in [
        ("nzhenbucuo", "你真不错"),
        ("nzhenniua", "你真牛"),
        ("wzhd", "我知道"),
        ("wh", "武汉"),
    ] {
        let top = top_cands(inp, &dict, 12);
        assert!(
            top.iter().any(|w| w.contains(&want.to_string())),
            "input={inp} 未命中 {want}: {top:?}"
        );
    }
    let top = top_cands("nzbc", &dict, 12);
    assert!(
        top.iter().any(|w| w.chars().count() > 1 && w != "nzbc"),
        "nzbc 纯缩写无候选: {top:?}"
    );
}

#[test]
fn diag_print_short_syllables() {
    let dict = load_dict();
    for inp in ["n", "nz", "nzh", "nzbc", "nzhenb", "nzhenbu", "nzhenbuc", "nzhenbucuo", "nzhniua"] {
        let top = top_cands(inp, &dict, 20);
        println!("input={inp:?} -> {top:?}");
    }
}

#[test]
fn diag_nzbc_scores() {
    let dict = load_dict();
    for inp in ["nzbc", "nzhniua", "wzhd"] {
        let r = decode_pinyin(inp, &dict);
        println!("input={inp:?} 整词层+容错 candidates(with weight):");
        for (i, (w, wt)) in r.candidates.iter().enumerate() {
            if i >= 30 {
                break;
            }
            println!("  [{i}] {w}  wt={wt}");
        }
    }
}

#[test]
fn diag_word_weights() {
    let dict = load_dict();
    for key in ["neizi", "benci", "bucuo", "ziben", "nizhen", "zhenbu", "wozhidao", "wenzhang", "ni", "zhen", "bu", "cuo", "nei", "zi", "ben", "ci", "niuhua", "zhenniu", "nizhenbucuo", "zhenbucuo", "nizhenniu", "zhenniua", "nanzi", "nvzi", "neizhi", "nizai", "nanzhen"] {
        match dict.word_by_pinyin.get(key) {
            Some(l) => println!("word {key:?} -> {l:?}"),
            None => match dict.char_by_syll.get(key) {
                Some(l) => println!("char {key:?} -> {l:?}"),
                None => println!("{key:?} -> <none>"),
            },
        }
    }
}

#[test]
fn diag_assoc_values() {
    let dict = load_dict();
    for (a, b) in [
        ('你', '真'), ('真', '不'), ('不', '错'),
        ('内', '资'), ('资', '本'), ('本', '次'),
        ('你', '好'), ('好', '吃'), ('真', '牛'), ('牛', '啊'), ('知', '道'), ('我', '知'), ('武', '汉'),
        ('男', '子'), ('子', '不'), ('女', '子'), ('内', '置'), ('置', '不'), ('内', '这'), ('这', '不'),
        ('变', '成'), ('年', '中'), ('那', '种'), ('中', '不'), ('你', '在'), ('在', '变'),
    ] {
        println!("assoc({a},{b}) = {}", dict.assoc_score(a, b));
    }
}
#[test]
fn diag_expansion_ranks() {
    let dict = load_dict();
    for target in ["n", "z", "b", "c", "h", "zh"] {
        let mut list: Vec<(String, u64)> = dict
            .syll_set
            .iter()
            .filter(|s| s.starts_with(target) && s.len() > target.len())
            .filter_map(|s| {
                dict.char_by_syll
                    .get(s)
                    .and_then(|l| l.first())
                    .map(|(c, w)| (s.clone(), *w))
            })
            .collect();
        list.sort_by(|a, b| b.1.cmp(&a.1));
        let want = match target {
            "n" => "ni", "z" => "zhen", "b" => "bu", "c" => "cuo", "h" => "niu", "zh" => "zhen",
            _ => "",
        };
        let rank = list.iter().position(|(s, _)| s == want).map(|i| i + 1);
        println!(
            "target={target:?} len={} rank({want})={rank:?} top15={:?}",
            list.len(),
            list.iter().take(15).map(|(s, w)| (s.clone(), *w)).collect::<Vec<_>>()
        );
    }
}
