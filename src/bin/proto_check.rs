//! 一次性验证：DesktopSession 键序纠错逻辑(shaung→shuang)是否真实生效
use ime_core::decoder::dict::Dict;
use ime_core::decoder::session::DecoderSession;
use ime_core::tsf_proto::DesktopSession;
use std::path::Path;

fn main() {
    let dict = Dict::from_rime_dict_dir(Path::new(r"D:\Program Files\DadaIME\data\cn_dicts"));
    let dec = DecoderSession::new(dict);
    let mut s = DesktopSession::new(dec);
    // 模拟敲入 "shaung"
    for c in "shaung".chars() {
        let r = s.handle_key(c as u32, c, false, false, false);
        let _ = r;
    }
    let resp = s.build_response();
    println!("pinyin={}", s.pinyin);
    println!("correct_tail={:?}", s.correct_tail);
    println!("candidates={:?}", resp.candidates);
    println!("comments={:?}", resp.comments);
    // 对照组：正确输入 shuang
    let dict2 = Dict::from_rime_dict_dir(Path::new(r"D:\Program Files\DadaIME\data\cn_dicts"));
    let dec2 = DecoderSession::new(dict2);
    let mut s2 = DesktopSession::new(dec2);
    for c in "shuang".chars() {
        let _ = s2.handle_key(c as u32, c, false, false, false);
    }
    let resp2 = s2.build_response();
    println!("--- control shuang ---");
    println!("candidates={:?}", resp2.candidates);
}
