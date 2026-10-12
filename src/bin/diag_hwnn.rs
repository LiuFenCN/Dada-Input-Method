//! 手写神经网络离线诊断：用 Python 侧生成的**对照输入**跑 Rust 前向，
//! 与 Python 结果比对，用来区分「前向实现错误」和「预处理不一致」。
//!
//! 用法：`cargo run --release --bin diag_hwnn`

use ime_core::decoder::hw_nn::HwNet;

fn main() {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = base.join("models");
    let json = match std::fs::read_to_string(dir.join("hw_mbv2_int8.json")) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("读模型 JSON 失败: {e}");
            return;
        }
    };
    let blob = std::fs::read(dir.join("hw_mbv2_int8.bin")).expect("读权重失败");
    let cs = std::fs::read_to_string(dir.join("handwritten-ncnn/charset.json")).expect("读 charset 失败");
    let net = HwNet::new(&json, blob, &cs).expect("模型构造失败");
    println!("模型: {} 类", net.num_classes());

    let raw = std::fs::read(dir.join("hw_test_in.f32")).expect("读对照输入失败");
    let labels: Vec<String> = std::fs::read_to_string(dir.join("hw_test_in.txt"))
        .expect("读标签失败")
        .lines()
        .map(|s| s.trim().to_string())
        .collect();
    let n = labels.len();
    let floats: Vec<f32> = raw
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    let per = 64 * 64;
    println!("对照样本: {n} 个 (每个 {per} 像素)");

    let mut ok = 0;
    for i in 0..n {
        let input = &floats[i * per..(i + 1) * per];
        let (logits, trace) = net.forward_trace(input);
        if i < 2 {
            for t in &trace {
                println!("      {t}");
            }
        }
        let mut idx: Vec<usize> = (0..logits.len()).collect();
        idx.sort_unstable_by(|&a, &b| logits[b].partial_cmp(&logits[a]).unwrap());
        idx.truncate(5);
        let top: Vec<String> = idx
            .iter()
            .map(|&k| {
                let c = net.char_at(k);
                format!("{c}({:.2})", logits[k])
            })
            .collect();
        let hit = net.char_at(idx[0]).to_string() == labels[i];
        if hit {
            ok += 1;
        }
        println!(
            "  [{}] 期望 '{}' -> {}",
            if hit { "OK" } else { "NG" },
            labels[i],
            top.join(" ")
        );
    }
    println!("Rust 前向命中 {ok}/{n}");
}
