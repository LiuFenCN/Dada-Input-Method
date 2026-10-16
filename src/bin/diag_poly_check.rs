use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::{decode_pinyin, sentence_candidates, FuzzyConfig};
use ime_core::decoder::session::DecoderSession;
use ime_core::tsf_proto::DesktopSession;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir_s = args
        .first()
        .cloned()
        .unwrap_or_else(|| "tools/dictgen/out".to_string());
    let dir = Path::new(&dir_s);
    let udp = args.get(1).cloned().unwrap_or_default();
    let udp = udp.as_str();
    let dict = Dict::from_rime_dict_dir(dir);
    println!("[diag] dict = {}", dir.display());
    let mut inputs: Vec<String> = [
        "dyifa",
        "dyanjing",
        "diyifa",
        "yifa",
        "nengbun",
        "nijintianchileshenme",
        "wozhidaole",
        "jintiantianqi",
        "nihao",
        "dashu",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    // 第 3 个参数起是要临时加的输入串：diag_poly_check <词库目录> <user_dict> yekaishi ...
    inputs.extend_from_slice(&args.into_iter().skip(2).collect::<Vec<_>>());
    for input in &inputs {
        let input = input.as_str();
        let r = decode_pinyin(input, &dict);
        print!(
            "\n== {input}  composition={:?} syllables={:?} remainder={:?}",
            r.composition, r.syllables_pinyin, r.remainder
        );
        for (w, wt) in r.candidates.iter().take(8) {
            println!("   库 {w}\t{wt}");
        }
        if input.chars().count() > 4 {
            let (e, _) = sentence_candidates(input, &dict);
            println!("   句: {:?}", e.iter().take(3).collect::<Vec<_>>());
            let segs = ime_core::decoder::engine::best_cover_segments(input, &dict);
            println!("   DP段: {:?}  拼接={}", segs, segs.concat());
        }

        // 会话层 = Windows 前端真正看到的顺序
        let mut dec = DecoderSession::new(Dict::from_rime_dict_dir(dir));
        if !udp.is_empty() {
            dec.load_user_dict(udp);
        }
        dec.set_fuzzy_config(FuzzyConfig::all());
        dec.set_fuzzy_config(FuzzyConfig::all());
        let mut sess = DesktopSession::new(dec);
        sess.handle_key(0x1B, '\u{1b}', false, false, false);
        for ch in input.chars() {
            sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
        }
        println!(
            "   会话 pinyin={:?} → {:?}",
            sess.pinyin,
            sess.candidates.iter().take(8).collect::<Vec<_>>()
        );
    }
}
