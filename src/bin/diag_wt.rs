//! 诊断：打印候选与其权重（查排序异常/切分歧义）。
//! cargo run --release --bin diag_wt -- <dict_dir> [输入串...]
use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::{decode_pinyin, decode_t9};
use ime_core::decoder::user_dict::UserDict;

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args.next().unwrap_or_else(|| {
        r"D:\Program Files\DadaIME\data\decoder".to_string()
    });
    let mut dict = Dict::from_rime_dict_dir(std::path::Path::new(&dir));
    // 可选：叠加个人词库复现真机候选（DADA_UD=D:\Program Files\DadaIME\data\user_dict.yaml）
    if let Ok(ud_path) = std::env::var("DADA_UD") {
        let ud = UserDict::from_file(std::path::Path::new(&ud_path));
        ud.apply_to(&mut dict);
        println!("[user_dict] applied {ud_path}");
    }
    let inputs: Vec<String> = args.collect();
    for s in inputs {
        if s == "assoc:脚趾" {
            println!("assoc_score(脚,趾) = {}", dict.assoc_score('脚', '趾'));
            println!("assoc_top(脚,8) = {:?}", dict.assoc_top('脚', 8));
            continue;
        }
        if let Some(digits) = s.strip_prefix("syll:") {
            println!("=== syll_by_t9[{digits}] ===");
            println!("  {:?}", dict.syll_by_t9.get(digits));
            println!("  char_by_t9 len = {:?}", dict.char_by_t9.get(digits).map(|v| v.len()));
            println!("  syll_set 含 ha = {}", dict.syll_set.contains("ha"));
            continue;
        }
        println!("=== {s} ===");
        if s.chars().all(|c| c.is_ascii_digit()) {
            let r = decode_t9(&s, &dict);
            println!("  sylls={:?}", r.syllables);
            println!("  words(20)");
            for (w, wt) in r.words.iter().take(20) {
                println!("    {w}\t{wt}");
            }
            println!("  chars(10)");
            for (w, wt) in r.chars.iter().take(10) {
                println!("    {w}\t{wt}");
            }
        } else {
            let r = decode_pinyin(&s, &dict);
            println!("  sylls={:?} rem={:?} comp={:?}", r.syllables_pinyin, r.remainder, r.composition);
            for (w, wt) in r.candidates.iter().take(20) {
                println!("    {w}\t{wt}");
            }
        }
    }
}
