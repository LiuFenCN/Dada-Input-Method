//! 进程内非确定性探针：同一进程连调 N 次，看库层 decode_pinyin 与
//! 会话层 DesktopSession 哪一层的结果在变。
use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::{decode_pinyin, FuzzyConfig};
use ime_core::decoder::session::DecoderSession;
use ime_core::tsf_proto::DesktopSession;
use std::path::Path;

const DIR: &str = r"D:\Program Files\DadaIME\data\decoder";
const LIVE_UDP: &str = r"D:\Program Files\DadaIME\data\user_dict.yaml";
const SNAP_UDP: &str = r"F:\work\vswin\dadashurufa\_nondet_snapshot.yaml";

fn main() {
    let n: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(30);
    // 先快照，排除引擎实时写盘造成的混杂因素
    std::fs::copy(LIVE_UDP, SNAP_UDP).expect("snapshot");

    // ---------- 库层：同 dict 连调 ----------
    let dict = Dict::from_rime_dict_dir(Path::new(DIR));
    let ud = ime_core::decoder::user_dict::UserDict::from_file(Path::new(SNAP_UDP));
    let mut dict_ud = Dict::from_rime_dict_dir(Path::new(DIR));
    ud.apply_to(&mut dict_ud);
    let mut lib_variants: std::collections::BTreeMap<String, usize> = Default::default();
    for i in 0..n {
        let r = decode_pinyin("l", &dict);
        let pos = r.candidates.iter().position(|(w, _)| w == "了");
        let sig = format!(
            "了@{:?} top8={:?}",
            pos,
            r.candidates.iter().take(8).map(|(w, _)| w.as_str()).collect::<Vec<_>>()
        );
        *lib_variants.entry(sig.clone()).or_insert(0) += 1;
        if i < 3 {
            println!("[lib {i}] {sig}");
        }
    }
    println!("[lib] {} 种不同结果 / {} 次", lib_variants.len(), n);
    for (k, c) in lib_variants.iter().take(6) {
        println!("   ×{c}  {k}");
    }

    // ---------- 会话层：同 dict，每轮新会话 ----------
    let mut sess_variants: std::collections::BTreeMap<String, usize> = Default::default();
    for i in 0..n {
        let dict2 = Dict::from_rime_dict_dir(Path::new(DIR));
        let mut dec = DecoderSession::new(dict2);
        dec.load_user_dict(SNAP_UDP);
        dec.set_fuzzy_config(FuzzyConfig::all());
        let mut sess = DesktopSession::new(dec);
        sess.handle_key(0x1B, '\u{1b}', false, false, false);
        sess.handle_key('L' as u32, 'l', false, false, false);
        let sig = format!(
            "top6={:?}",
            sess.candidates.iter().take(6).map(|(w, _)| w.as_str()).collect::<Vec<_>>()
        );
        *sess_variants.entry(sig.clone()).or_insert(0) += 1;
        if i < 3 {
            println!("[sess {i}] {sig}");
        }
    }
    println!("[sess] {} 种不同结果 / {} 次", sess_variants.len(), n);
    for (k, c) in sess_variants.iter().take(6) {
        println!("   ×{c}  {k}");
    }
}
