// 诊断：独立进程加载【真实 decoder 词库】，测峰值与稳定内存
use std::time::{Duration, Instant};
fn main() {
    let dir = std::path::Path::new(r"D:\Program Files\DadaIME\data\decoder");
    let t = Instant::now();
    let dict = ime_core::decoder::dict::Dict::from_rime_dict_dir(dir);
    println!("load elapsed={:?} word_pool={} chars={} words={}",
             t.elapsed(), dict.word_pool.len(),
             dict.char_by_syll.len(), dict.word_by_pinyin.len());
    let _ss = ime_core::decoder::session::DecoderSession::new(dict);
    println!("STABLE_REAL sleeping 20s... (外部测内存)");
    std::thread::sleep(Duration::from_secs(20));
}
