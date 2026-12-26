//! 双拼键码诊断：报告一批键码在各方案下的实际解码结果。
//!
//! 用途：双拼键码**不能靠记忆写**。我第一次把「你好」的小鹤码写成 `nihk`
//! （`hk` 实际是 `huai`），被引擎自测当场打脸。这个工具把「我以为的键码」
//! 和「解码器真实行为」并排列出来，避免再猜。
//!
//! 用法：
//!   cargo run --release -p ime-linux --bin diag-dpkeys -- <词库目录> [键码...]

use std::path::Path;

use ime_core::decoder::double_pinyin_data::DoublePinyinScheme;
use ime_core::decoder::session::DecoderSession;

/// 方案名 + `from_i32` 编号（编号与安卓 JNI 的 `setDoublePinyinScheme` 一致）。
const ALL: [(&str, i32); 8] = [
    ("flypy", 0),
    ("natural", 1),
    ("abc", 2),
    ("mspy", 3),
    ("sogou", 4),
    ("ziguang", 5),
    ("ls17", 6),
    ("shoudao", 7),
];

/// 默认探测的键码。
///
/// `nihc` 是**有依据**的：小鹤飞shì下「你好」= `nihc`，见
/// `ime-win/tests/smoke.rs::test_double_pinyin_expand`（断言 `nihc` → `ni'hao`）。
/// 其余几个是我曾经**误以为**的键码，留着对照看解码器真实行为。
const DEFAULT_CODES: [&str; 6] = ["nihc", "nihk", "nih", "niho", "nihs", "nihg"];

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args
        .next()
        .unwrap_or_else(|| "dadaime/dadaime-sdk/src/main/assets/decoder".to_string());
    let codes: Vec<String> = args.collect();
    let codes: Vec<String> = if codes.is_empty() {
        DEFAULT_CODES.iter().map(|s| s.to_string()).collect()
    } else {
        codes
    };

    for (name, code) in ALL {
        // `Dict` 不实现 Clone，所以每个方案重新加载一次词库。
        let dict = ime_core::decoder::dict::Dict::from_rime_dict_dir(Path::new(&dir));
        let mut s = DecoderSession::new(dict);
        s.set_scheme(DoublePinyinScheme::from_i32(code));

        println!("=== {name} ===");
        for c in &codes {
            s.input_double_pinyin(c);
            let top: Vec<String> = s.pinyin_candidates().into_iter().take(3).collect();
            let exp = s.double_pinyin_expand(c);
            println!("  {c:>6} -> 展开 {exp:<16} 候选 {top:?}");
        }
        println!();
    }
}