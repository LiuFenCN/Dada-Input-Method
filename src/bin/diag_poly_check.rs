use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::{decode_pinyin, sentence_candidates};
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = Path::new(args.first().map(|s| s.as_str()).unwrap_or("tools/dictgen/out"));
    let dict = Dict::from_rime_dict_dir(dir);
    println!("[diag] dict = {}", dir.display());
    for input in ["di", "diyifa", "nengbun", "nijintianchileshenme", "wozhidaole", "shijiaotu"] {
        let r = decode_pinyin(input, &dict);
        print!("\n== {input}  composition={:?}\n", r.composition);
        for (w, wt) in r.candidates.iter().take(8) {
            println!("   {w}\t{wt}");
        }
        if input.chars().count() > 4 {
            let (e, _) = sentence_candidates(input, &dict);
            println!("   句: {:?}", e.iter().take(3).collect::<Vec<_>>());
        }
    }
}
