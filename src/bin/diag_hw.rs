//! 手写识别诊断：打印各查询的 top-3 候选与相似度分数。
//!
//! 用法：`cargo run --bin diag_hw`
//!
//! 目的：`handwriting.rs` 的单测只断言"首选正确"，一旦失败只有 `left/right`，
//! 看不到分数分布，无法判断是特征提取得不好还是采样/归一化有偏。

use ime_core::decoder::handwriting::{rasterize, HwTemplates, GRID};

fn main() {
    let h: Vec<Vec<(f32, f32)>> = vec![vec![(6.0, 24.0), (42.0, 24.0)]];
    let v: Vec<Vec<(f32, f32)>> = vec![vec![(24.0, 6.0), (24.0, 42.0)]];
    let p: Vec<Vec<(f32, f32)>> = vec![
        vec![(6.0, 24.0), (42.0, 24.0)],
        vec![(24.0, 6.0), (24.0, 42.0)],
    ];

    let mut bm = Vec::new();
    for s in [&h, &v, &p] {
        let img = rasterize(s, GRID);
        println!(
            "template ink = {} / {}",
            img.iter().filter(|&&x| x > 40).count(),
            GRID * GRID
        );
        bm.extend(img);
    }
    let t = HwTemplates::new("一丨十", &bm, GRID, &[0, 0, 0]).expect("templates");

    let queries: Vec<(&str, Vec<Vec<(f32, f32)>>)> = vec![
        ("歪横", vec![vec![(7.0, 25.0), (41.0, 23.0)]]),
        ("歪竖", vec![vec![(25.0, 7.0), (23.0, 41.0)]]),
        (
            "歪十字",
            vec![vec![(6.0, 25.0), (43.0, 23.0)], vec![(25.0, 6.0), (23.0, 43.0)]],
        ),
        ("正横", h.clone()),
        ("正竖", v.clone()),
        ("正十字", p.clone()),
    ];

    for (name, q) in &queries {
        let top = t.recognize(q, 3);
        // 复用内部评分：这里直接调 recognize(topk=len) 再看顺序
        let all = t.recognize(q, t.len());
        println!("查询 {name}: top3 = {top:?} / 全序 = {all:?}");
    }
}
