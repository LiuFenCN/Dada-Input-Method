// 诊断：九键「分词切分」与「候选整句」是否自洽。
//
// 现象（真机 2026-11-11）：9694432653 首位是「我一个博客」，而左侧音节栏按
// split_t9 显示的是 [wo, zhi, dao, le]（= 我知道了）。候选与分词对不上。
//
// 本探针打印：split_t9 切分、t9_compose 合成结果、enum_t9_compose 跨切分结果，
// 以及 decode_t9 最终候选前若干项，用来定位打分不自洽点。
use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::{decode_t9, split_t9};

fn main() {
    let dir = std::path::Path::new(r"F:\work\vswin\dadashurufa\dadaime\dadaime-sdk\src\main\assets\decoder");
    let dict = Dict::from_rime_dict_dir(dir);

    let cases = [
        ("9694432653", "我知道了"),
        ("969426424432653", "我想吃饭了/我想吃到了"),
        ("9694432642", "我知道哈"),
        ("744542688", "实际凹凸"),
        ("424242", "哈哈哈"),
        ("946463", "性能/智能"),
        ("64426", "你好"),
        ("944326", "知道"),
        ("326426", "发面"),
    ];

    for (digits, expect) in cases {        println!("============================================================");
        println!("digits={} expect≈{}", digits, expect);
        let (sylls, pending) = split_t9(digits, &dict);
        println!("  split_t9 -> sylls={:?} pending={:?}", sylls, pending);
        for s in &sylls {
            if let Some(v) = dict.syll_by_t9.get(s) {
                println!("     seg {} -> syllables {:?}", s, &v.iter().take(8).collect::<Vec<_>>());
            }
        }
        let r = decode_t9(digits, &dict);
        println!("  decode_t9 words(top10):");
        for (i, (w, wt)) in r.words.iter().take(10).enumerate() {
            let py = dict
                .word_to_pinyin
                .get(w)
                .map(|(p, _)| p.clone())
                .unwrap_or_else(|| "-".into());
            println!("    {:2}. {:<14} wt={:<22} py={}", i + 1, w, wt, py);
        }
        println!("  syllables per seg: {:?}", r.syllables);
    }

    println!("============================================================");
    println!("候选词频（用于判断整句打分是否合理）");
    for w in [
        "实际", "凹凸", "世纪", "安图", "时间", "博客", "一个", "知道", "移民", "行么", "知道了", "实际凹凸",
    ] {
        // 词频存在 word_by_t9 的列表里（按数字串索引）
        let t9 = dict
            .word_to_pinyin
            .get(w)
            .map(|(p, _)| p.clone())
            .unwrap_or_default();
        let key = ime_core::decoder::keypad::pinyin_to_t9(&t9);
        let freq = dict.word_by_t9.get(&key).and_then(|l| {
            l.iter()
                .find(|(wi, _)| dict.word_pool[*wi as usize] == w)
                .map(|(_, f)| *f)
        });
        println!("  {:<8} py={:<12} t9={:<12} freq={:?}", w, t9, key, freq);
    }

    println!("============================================================");
    println!("T9 键直接查词库（绕开 word_to_pinyin）");
    for key in ["2688", "74454", "5426", "54", "26", "88", "96944"] {
        let hit = dict.word_by_t9.get(key).map(|l| {
            l.iter()
                .take(6)
                .map(|(wi, f)| format!("{}({})", dict.word_pool[*wi as usize], f))
                .collect::<Vec<_>>()
        });
        let sylls = dict
            .syll_by_t9
            .get(key)
            .map(|v| v.iter().take(8).cloned().collect::<Vec<_>>());
        println!("  key={:<8} words={:?} sylls={:?}", key, hit, sylls);
    }
}
