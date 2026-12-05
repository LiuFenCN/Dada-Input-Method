//! 【v357】多音节输入第一页是否出现「按音节拆开的单字」。
//!
//! 用户报障：打 `meitichu` 第一页全是词，没有一个单字可选。
//! 本工具走引擎真实路径（DesktopSession + build_response），
//! 把 build_response 之后的候选原样打出来，确认单字补位生效。
use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::FuzzyConfig;
use ime_core::decoder::session::DecoderSession;
use ime_core::tsf_proto::DesktopSession;
use std::path::Path;

fn main() {
    let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
    let udp = r"D:\Program Files\DadaIME\data\user_dict.yaml";
    let inputs: Vec<String> = std::env::args().skip(1).collect();
    let inputs = if inputs.is_empty() {
        vec![
            "meitichu".to_string(),
            "nihao".to_string(),
            "zhenbucuo".to_string(),
            "lanxing".to_string(),
        ]
    } else {
        inputs
    };
    for input in inputs {
        let dict = Dict::from_rime_dict_dir(dir);
        let mut dec = DecoderSession::new(dict);
        dec.load_user_dict(udp);
        dec.set_fuzzy_config(FuzzyConfig::all());
        let mut sess = DesktopSession::new(dec);
        sess.handle_key(0x1B, '\u{1b}', false, false, false); // Reset
        for ch in input.chars() {
            sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
        }
        let resp = sess.build_response();
        println!(
            "\n=== {input} preedit={:?} cand={}",
            resp.preedit,
            resp.candidates.len()
        );
        for (i, w) in resp.candidates.iter().take(12).enumerate() {
            println!("   {i:>2}. {w:<8}");
        }
    }
}
