//! 诊断：给定若干字母串，打印拼音解码的分词/剩余、以及候选来源。
//! cargo run --bin diag_decode -- <dict_dir> python pyth pyt nihao
use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::{decode_pinyin, sentence_candidates, best_cover_segments};

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args.next().unwrap_or_else(|| {
        r"D:\Program Files\DadaIME\data\decoder".to_string()
    });
    let mut dict = Dict::from_rime_dict_dir(std::path::Path::new(&dir));
    // 可选：叠加一份用户词库（复现"真机/PC 装了自学习词后组句变味"）。
    // 用法：环境变量 DADA_UDICT 指向 user_dict.yaml / user_dict.txt
    if let Ok(udp) = std::env::var("DADA_UDICT") {
        let ud = ime_core::decoder::user_dict::UserDict::from_file(std::path::Path::new(&udp));
        ud.apply_to(&mut dict);
        println!("[用户词库] {udp} static_weight={}", dict.static_weight.len());
        for w in ["fanle", "反了", "chifan", "吃饭"] {
            println!(
                "   {w}: word_by_pinyin={:?} word_to_pinyin={:?}",
                dict.word_by_pinyin.get(w).map(|l| l
                    .iter()
                    .take(3)
                    .map(|(i, wt)| (dict.word_pool[*i as usize].clone(), *wt))
                    .collect::<Vec<_>>()),
                dict.word_to_pinyin.get(w).cloned()
            );
        }
    }
    let words = [
        ("a", "a"),
        ("an", "an"),
        ("pyth", "pyth"),
        ("pytho", "pytho"),
        ("python", "python"),
        ("pythonic", "pythonic"),
        ("nihao", "nihao"),
        ("zhongg", "zhongg"),
        ("wm", "wm"),
    ];
    let inputs: Vec<String> = {
        let v: Vec<String> = args.collect();
        if v.is_empty() {
            words.iter().map(|(_, b)| b.to_string()).collect()
        } else {
            v
        }
    };
    for s in inputs {
        println!("--- {s} ---");
        let pr = decode_pinyin(&s, &dict);
        println!(
            "  syllables={:?} remainder={:?}",
            pr.syllables_pinyin, pr.remainder
        );
        println!(
            "  decode_cands={:?}",
            pr.candidates
                .iter()
                .map(|(w, _)| w.clone())
                .take(8)
                .collect::<Vec<_>>()
        );
        let segs = best_cover_segments(&s, &dict);
        println!("  best_cover={:?}", segs);
        let (sent, fuzzy) = sentence_candidates(&s, &dict);
        println!("  sentence={:?}", sent.iter().take(6).collect::<Vec<_>>());
        println!("  fuzzy={:?}", fuzzy.iter().take(4).collect::<Vec<_>>());
        println!(
            "  exact_in_word_by_pinyin={:?}",
            dict.word_by_pinyin
                .get(&s)
                .map(|l| l.iter().take(4).count())
        );
    }
}
