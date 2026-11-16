//! 联想召回质量探针：看「末字 → 后继字」的真实数据，决定联想算法怎么设计。
//!
//! 用法：`cargo run --release --bin diag_assoc2 -- <dict_dir> 我 你 知道`

use ime_core::decoder::{DecoderSession, Dict};
use std::path::Path;

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args.next().expect("用法: diag_assoc2 <dict_dir> [words...]");
    let words: Vec<String> = args.collect();
    let words = if words.is_empty() {
        vec!["我".into(), "你".into(), "知道".into(), "今天".into()]
    } else {
        words
    };

    let dict = Dict::from_rime_dict_dir(Path::new(&dir));
    eprintln!(
        "[probe] 词池 {} 词, assoc 头 {} 个",
        dict.word_pool.len(),
        dict.assoc.len()
    );
    let mut s = DecoderSession::new(dict);

    for w in &words {
        println!("\n================ {w} ================");
        let cs: Vec<char> = w.chars().collect();
        let last = *cs.last().unwrap();

        // 1) 末字后继字（assoc 表）
        let top = s.dict.assoc_top(last, 20);
        let top_s: Vec<String> = top.iter().map(|(c, n)| format!("{c}:{n}")).collect();
        println!("[后继字] {}", top_s.join(" "));

        // 2) 词池里以该字开头的多字词（按词频）
        let mut pre: Vec<(String, u64)> = Vec::new();
        for p in s.dict.word_pool.iter() {
            if p.chars().count() >= 2 && p.starts_with(last) {
                let f = s.dict.word_to_pinyin.get(p).map(|v| v.1).unwrap_or(0);
                pre.push((p.clone(), f));
            }
        }
        pre.sort_by(|a, b| b.1.cmp(&a.1));
        println!("[词池以{last}开头 前20] {:?}", &pre.iter().take(20).map(|x| (x.0.as_str(), x.1)).collect::<Vec<_>>());

        // 3) 「后继字 + 词」的组合联想：对 top 后继字 B，找 B 开头最高频词
        println!("[后继字→词]");
        for (c, _n) in top.iter().take(12) {
            let bs = c.to_string();
            let mut best: Vec<(String, u64)> = s
                .dict
                .word_pool
                .iter()
                .filter(|p| p.starts_with(&bs) && p.chars().count() >= 2)
                .map(|p| (p.clone(), s.dict.word_to_pinyin.get(p).map(|v| v.1).unwrap_or(0)))
                .collect();
            best.sort_by(|a, b| b.1.cmp(&a.1));
            let head: Vec<&str> = best.iter().take(3).map(|x| x.0.as_str()).collect();
            let single = s.dict.word_to_pinyin.get(&bs).map(|v| v.1).unwrap_or(0);
            println!("   {c} (单字频{single}) -> {head:?}");
        }

        // 4) 现有 associate 输出
        let r = s.associate(w, 12);
        println!("[现 associate] {}", r.join(" / "));
    }
}
