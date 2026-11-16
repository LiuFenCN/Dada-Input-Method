//! 常用语「数字触发词」行为诊断：模拟按键序列，打印会话层状态。
//!
//! 用法：cargo run --bin diag_phrase_digit [dict_dir] [keys...]
//!   keys 形如 1,3 → 依次按 1、3（只支持数字键与 Esc=b）
use ime_core::decoder::dict::Dict;
use ime_core::decoder::session::DecoderSession;
use ime_core::tsf_proto::DesktopSession;
use std::path::Path;

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args
        .next()
        .unwrap_or_else(|| r"D:\Program Files\DadaIME\data\decoder".to_string());
    let keys: Vec<char> = args
        .next()
        .map(|s| s.chars().collect())
        .unwrap_or_else(|| vec!['1', '3']);

    let dict = Dict::from_rime_dict_dir(Path::new(&dir));
    let dec = DecoderSession::new(dict);
    let mut s = DesktopSession::new(dec);
    // dec 已改为 Arc<Mutex<DecoderSession>>（多会话共享词库），读词库要取锁。
    let mut keys_all: Vec<String> = match s.dec.lock() {
        Ok(g) => g.dict.word_by_code.keys().cloned().collect(),
        Err(_) => Vec::new(),
    };
    keys_all.sort();
    println!("word_by_code keys = {keys_all:?}");

    for ch in keys {
        let (vkey, c) = match ch {
            'b' => (0x08u32, '\u{8}'),
            'e' => (0x1Bu32, '\u{1b}'),
            's' => (0x20u32, ' '),
            d => (d as u32, d),
        };
        let r = s.handle_key(vkey, c, false, false, false);
        println!(
            "按 {ch:?} -> handled={} preedit={:?} composing={} commit={:?} cands={:?} phrase_active={} trigger={:?}",
            r.handled, r.preedit, r.composing, r.commit_text, r.candidates,
            s.phrase_active, s.phrase_trigger
        );
    }
    let last = s.build_response();
    println!(
        "最终: preedit={:?} composing={} commit={:?} cands={:?}",
        last.preedit, last.composing, last.commit_text, last.candidates
    );
}
