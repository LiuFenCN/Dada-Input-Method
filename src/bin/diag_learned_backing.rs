//! 取证：个人词库（自学习）里，哪些词条在现有词库中「有词支撑」、哪些是纯单字拼串。
//! 用于判断 yekaishi→叶凯士 这类垃圾词为什么能压在「也+开始」组合之上。
use ime_core::decoder::dict::Dict;
use ime_core::decoder::session::DecoderSession;
use std::path::Path;

fn backed(dict: &Dict, w: &str) -> &'static str {
    let chars: Vec<char> = w.chars().collect();
    if dict.word_to_pinyin.contains_key(w) {
        return "DICT";
    }
    for l in (2..=chars.len()).rev() {
        for i in 0..=chars.len() - l {
            let sub: String = chars[i..i + l].iter().collect();
            if dict.word_to_pinyin.contains_key(&sub) {
                return "COMPOSED";
            }
        }
    }
    "JUNK"
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = Path::new(args.first().map(|s| s.as_str()).unwrap_or("tools/dictgen/out"));
    let udp = args.get(1).cloned().unwrap_or_default();
    // 基线词库单独加载一份：load_user_dict 会把学来的词写进 dict.word_to_pinyin，
    // 用 dec.dict 判「有词支撑」会把自学习词自己算成支撑。
    let base = Dict::from_rime_dict_dir(dir);
    let mut dec = DecoderSession::new(Dict::from_rime_dict_dir(dir));
    if !udp.is_empty() {
        dec.load_user_dict(&udp);
    }
    let mut buckets: std::collections::HashMap<&str, usize> = Default::default();
    let mut junk: Vec<(u64, String, String)> = Vec::new();
    let mut comp: Vec<(u64, String, String)> = Vec::new();
    for (key, m) in dec.user_dict.pinyin.iter() {
        for (w, c) in m.iter() {
            let b = backed(&base, w);
            *buckets.entry(b).or_default() += 1;
            match b {
                "JUNK" if *c >= 2 => junk.push((*c, key.clone(), w.clone())),
                "COMPOSED" if *c >= 2 => comp.push((*c, key.clone(), w.clone())),
                _ => {}
            }
        }
    }
    println!("分类统计: {:?}", buckets);
    junk.sort_by(|a, b| b.0.cmp(&a.0));
    comp.sort_by(|a, b| b.0.cmp(&a.0));
    println!("\n-- COMPOSED(有双字词支撑) 前 15:");
    for (c, k, w) in comp.iter().take(15) {
        println!("  {:3}  {:16} {}", c, k, w);
    }
    println!("\n-- JUNK(纯单字拼串) 前 40:");
    for (c, k, w) in junk.iter().take(40) {
        println!("  {:3}  {:16} {}", c, k, w);
    }
    let n = junk.len();
    println!("\nJUNK 且次数>=2 共 {n} 条");
}
