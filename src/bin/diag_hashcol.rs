//! 统计 `word_hash` 在真实词库上的碰撞数。
//!
//! 背景：`pool_idx` 的键从 `String` 改成 64 位哈希后，`test_t9_user_dict_yo_xi_surfaces`
//! 回归失败（HEAD 上通过）。若哈希碰撞，不同词会映射到同一个 `pool` 下标，
//! 导致自学习词的候选指向错误的词。本工具用真实 `core.dict` 直接量化碰撞率。

use ime_core::decoder::dict::word_hash;
use std::collections::HashMap;

fn main() {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "dadaime/dadaime-sdk/src/main/assets/decoder/core.dict".to_string());
    let txt = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("读取 {path} 失败: {e}");
            return;
        }
    };
    let mut seen: HashMap<u64, &str> = HashMap::new();
    let mut n = 0usize;
    let mut col = 0usize;
    let mut multi = 0usize;
    for line in txt.lines() {
        let w = line.split('\t').next().unwrap_or("").trim();
        if w.is_empty() || w == "DADADICT" {
            continue;
        }
        n += 1;
        if w.chars().count() > 1 {
            multi += 1;
        }
        if let Some(prev) = seen.insert(word_hash(w), w) {
            if prev != w {
                col += 1;
                if col <= 8 {
                    println!("  冲突: {prev:?} vs {w:?}");
                }
            }
        }
    }
    println!("{path}");
    println!("  总词(含单字)={n}  多字词={multi}");
    println!("  不同词之间的哈希冲突 = {col}");
    println!(
        "  64 位理论期望 = {:.2e}",
        (n as f64) * (n as f64) / 2f64.powi(65)
    );
}
