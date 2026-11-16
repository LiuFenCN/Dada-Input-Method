//! 诊断：`shide` 在 **proto 层**（DesktopSession）的首位为什么是「似的」。
//! 只读：不做 Select，不写用户词库。
use ime_core::decoder::dict::Dict;
use ime_core::decoder::session::DecoderSession;
use ime_core::tsf_proto::DesktopSession;
use std::path::Path;

fn build(with_ud: bool) -> DesktopSession {
    let dict = Dict::from_rime_dict_dir(Path::new(r"D:\Program Files\DadaIME\data\decoder"));
    let mut dec = DecoderSession::new(dict);
    if with_ud {
        dec.load_user_dict(r"D:\Program Files\DadaIME\data\user_dict.yaml");
    }
    DesktopSession::new(dec)
}

fn run(tag: &str, with_ud: bool, word: &str) {
    let mut s = build(with_ud);
    for c in word.chars() {
        let _ = s.handle_key(c.to_ascii_uppercase() as u32, c, false, false, false);
    }
    let resp = s.build_response();
    println!(
        "[{tag}] {word:<8} preedit={:?} 前 8: {}",
        resp.preedit,
        resp.candidates
            .iter()
            .take(8)
            .enumerate()
            .map(|(i, c)| format!("{}.{}{}", i + 1, c, if resp.comments.get(i).map(|s| s.as_str()) == Some("译") { "(译)" } else { "" }))
            .collect::<Vec<_>>()
            .join("  ")
    );
}

fn main() {
    for w in ["shide", "shi", "de", "side", "shidao"] {
        run("无词库", false, w);
        run("含词库", true, w);
        println!();
    }
}
