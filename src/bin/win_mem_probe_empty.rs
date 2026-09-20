// 诊断：独立进程空词库初始化内存（对比 weasel 内 ime_core 的 700MB）
use std::time::{Duration, Instant};
fn main() {
    let dir = std::path::Path::new(r"F:\nonexistent_dict_dir_xyz");
    let t = Instant::now();
    let dict = ime_core::decoder::dict::Dict::from_rime_dict_dir(dir);
    println!("empty load elapsed={:?} word_pool={}", t.elapsed(), dict.word_pool.len());
    let mut ss = ime_core::decoder::session::DecoderSession::new(dict);
    let _ = ss;
    // 保持运行，外部测进程内存
    println!("STABLE_EMPTY sleeping 15s...");
    std::thread::sleep(Duration::from_secs(15));
}
