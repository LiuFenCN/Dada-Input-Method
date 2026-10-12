//! 联想（上屏后候选）离线诊断：加载真实词库，对若干样例文本调用 `associate()`，
//! 直接打印"短词 → 接下来可能要打的长句/词"，用于确认逻辑与召回质量。
//!
//! 用法：`cargo run --release --bin diag_assoc <dict_dir>`

use ime_core::decoder::{DecoderSession, Dict};
use std::path::Path;

fn main() {
    let dir = std::env::args()
        .nth(1)
        .expect("用法: diag_assoc <dict_dir>");
    eprintln!("[diag_assoc] 加载词库: {dir}");
    let t0 = std::time::Instant::now();
    let dict = Dict::from_rime_dict_dir(Path::new(&dir));
    eprintln!(
        "[diag_assoc] 词池 {} 词, 关联头字 {} 个, 耗时 {:?}",
        dict.word_pool.len(),
        dict.assoc.len(),
        t0.elapsed()
    );
    let mut s = DecoderSession::new(dict);

    let tests = [
        "我", "你", "他", "中国", "我们", "北京", "今天", "学习", "工作", "电脑", "手机",
        "你好", "谢谢", "人民", "社会主义", "时间", "问题", "因为", "所以", "如果", "但是",
        "一", "不", "在", "有", "和", "是", "中", "大", "上", "国", "个", "到", "说", "要",
        "为", "这", "那", "与", "及", "之", "其", "而", "以", "于",
    ];
    for t in tests {
        let r = s.associate(t, 12);
        println!("{:>6} -> {}", t, if r.is_empty() { "(空)".into() } else { r.join(" / ") });
    }
}
