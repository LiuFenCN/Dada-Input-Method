//! 单键自学习诊断（对比版）：单字母 'd' 的候选到底由哪条路径产出、谁在压「的」。
//!
//! 打印内容：
//!   1. 用户词典单字母键
//!   2. apply_to 后 的/都/了/来 在各 word_by_pinyin 键的权重
//!   3. char_by_syll 里各音节前 3 字的真实权重（决定 prefix 排序）
//!   4. 【关键】decode_pinyin("d") 与 prefix_syll_candidates("d") 的实际输出+权重对比
use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::{decode_pinyin, prefix_syll_candidates};
use ime_core::decoder::user_dict::UserDict;
use std::path::Path;

fn show(tag: &str, v: &[(String, u64)], n: usize) {
    println!("  {tag}:");
    if v.is_empty() {
        println!("     (空)");
    }
    for (i, (c, w)) in v.iter().take(n).enumerate() {
        println!("     {i:>2}. {c:<6} 权重 {w}");
    }
}

fn main() {
    let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
    let udp = r"D:\Program Files\DadaIME\data\user_dict.yaml";

    let ud = UserDict::from_file(Path::new(udp));
    println!("=== 1. 用户词典单字母键 ===");
    for k in ["d", "l", "a"] {
        if let Some(m) = ud.pinyin.get(k) {
            let mut v: Vec<_> = m.iter().collect();
            v.sort_by(|a, b| b.1.cmp(a.1));
            let s: Vec<String> = v.iter().take(4).map(|(w, c)| format!("{w}×{c}")).collect();
            println!("    {k:?} -> {}", s.join(", "));
        }
    }

    let mut dict = Dict::from_rime_dict_dir(dir);
    ud.apply_to(&mut dict);

    println!("\n=== 2. apply_to 后 的/都/了/来 在各键的权重（≥1e9 即学习已生效）===");
    for ch in ["的", "都", "了", "来"] {
        let mut hits = Vec::new();
        for k in ["d", "de", "di", "dou", "du", "l", "le", "liao", "lai"] {
            if let Some(list) = dict.word_by_pinyin.get(k) {
                for (wi, w) in list.iter() {
                    if dict.word_at(*wi, 0).0 == ch {
                        hits.push(format!("{k}={w}"));
                    }
                }
            }
        }
        println!(
            "    {ch}: {}",
            if hits.is_empty() { "(无)".to_string() } else { hits.join("  ") }
        );
    }

    println!("\n=== 3. char_by_syll 各音节前 3 字权重（prefix 排序依据）===");
    for k in ["de", "di", "dou", "du", "le", "lai", "liao"] {
        if let Some(list) = dict.char_by_syll.get(k) {
            let top: Vec<String> = list.iter().take(3).map(|(c, w)| format!("{c}={w}")).collect();
            println!("    char_by_syll[{k:?}] -> {}", top.join(", "));
        }
    }

    println!("\n=== 4. 【关键对比】单字母 'd' 的候选来自哪条路径 ===");
    let r = decode_pinyin("d", &dict);
    println!(
        "  decode_pinyin(\"d\"): composition={:?} remainder={:?} syllables={:?}",
        r.composition, r.remainder, r.syllables_pinyin
    );
    show("decode_pinyin 候选前12", &r.candidates, 12);

    let p = prefix_syll_candidates("d", &dict);
    show("prefix_syll_candidates(\"d\") 前12", &p, 12);

    println!("\n  对照 'l':");
    let r2 = decode_pinyin("l", &dict);
    show("decode_pinyin(\"l\") 前6", &r2.candidates, 6);
}
