//! 复现安卓冷启动的「词库加载 + 用户词库应用」两段，打印各步耗时。
//!
//! 动机：真机日志显示 `core.dict 解析` 之后到 `initUserDict` 完成之间有 **1.81s**，
//! 但不知道具体花在哪。`user_dict::apply_to` 内部已有 `[Startup]` 打点，
//! 只要用**真实的** `user_dict.txt` 跑一遍就能看到逐项耗时。
//!
//! 用法：
//!   cargo run --release --bin diag_startup
//!   cargo run --release --bin diag_startup <词库目录> <user_dict.txt>

use ime_core::decoder::dict::Dict;
use ime_core::decoder::session::DecoderSession;
use std::path::Path;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args: Vec<String> = std::env::args().collect();
    let dir = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "dadaime/dadaime-sdk/src/main/assets/decoder".to_string());
    let ud = args
        .get(2)
        .cloned()
        .unwrap_or_else(|| "_probe_user_dict.txt".to_string());

    let t = std::time::Instant::now();
    let dict = Dict::from_rime_dict_dir(Path::new(&dir));
    println!(
        "[diag] 词库加载合计 = {:?}    word_pool={}",
        t.elapsed(),
        dict.word_pool.len()
    );

    let t = std::time::Instant::now();
    let mut s = DecoderSession::new(dict);
    s.load_user_dict(&ud);
    println!("[diag] load_user_dict(含 apply_to) = {:?}", t.elapsed());
    println!("[diag]   user_dict: t9={} pinyin={} assoc={} english={}",
        s.user_dict.t9.len(),
        s.user_dict.pinyin.len(),
        s.user_dict.assoc.len(),
        s.user_dict.english.len(),
    );
}
