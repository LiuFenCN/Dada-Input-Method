//! 手写窗自测（v386：手写窗已搬到 `ime-core::hw_window`，供 dada_ui.exe 使用）。
//!
//! 用法：
//! ```text
//! set DADA_MODELS_DIR=F:\work\vswin\dadashurufa\models
//! cargo run --release -p ime-core --bin hw_demo
//! ```
//! 合成笔迹验证「模型加载 + 归一化 + 前向」链路，然后切一次手写窗看外观
//! （窗口是 NOACTIVATE，不影响你干活）。

use ime_core::hw_window;

fn line(a: (f32, f32), b: (f32, f32), n: usize) -> Vec<(f32, f32)> {
    (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
        })
        .collect()
}

fn show(name: &str, strokes: &[Vec<(f32, f32)>]) {
    let c = hw_window::recognize_for_test(strokes, 8);
    let s: String = c.iter().collect();
    println!("{name:<6} -> [{s}]  ({} 个笔画)", strokes.len());
}

fn main() {
    if std::env::var("DADA_MODELS_DIR").is_err() {
        std::env::set_var("DADA_MODELS_DIR", r"F:\work\vswin\dadashurufa\models");
    }
    println!("[demo] 先跑合成笔迹");
    show("一", &[line((60.0, 150.0), (240.0, 150.0), 20)]);
    show(
        "十",
        &[
            line((60.0, 150.0), (240.0, 150.0), 20),
            line((150.0, 60.0), (150.0, 240.0), 20),
        ],
    );
    show(
        "口",
        &[{
            let mut v = line((90.0, 90.0), (210.0, 90.0), 12);
            v.extend(line((210.0, 90.0), (210.0, 210.0), 12));
            v.extend(line((210.0, 210.0), (90.0, 210.0), 12));
            v.extend(line((90.0, 210.0), (90.0, 90.0), 12));
            v
        }],
    );
    show(
        "三",
        &[
            line((70.0, 80.0), (230.0, 80.0), 15),
            line((90.0, 150.0), (210.0, 150.0), 15),
            line((60.0, 220.0), (240.0, 220.0), 15),
        ],
    );

    println!("[demo] 起窗口（Ctrl+C 退出）");
    hw_window::toggle();
    let secs: u64 = std::env::var("DADA_HW_DEMO_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(600);
    std::thread::sleep(std::time::Duration::from_secs(secs));
}