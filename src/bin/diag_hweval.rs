//! 手写识别**量化评测**（离线，供调参用，不参与 APK）。
//!
//! 用法：`cargo run --release --bin diag_hweval`
//!
//! ## 为什么需要它
//!
//! 手写精度此前只能靠"真机写几个字感觉一下"，改一个参数就得打包、推手机、手装，
//! 而且**手感分不出 3% 的差别**。本工具把精度变成可重复的数字：
//!
//! ```text
//!   模板字形（印刷体）  ──┐
//!                        ├─ 同一套 preprocess + HOG ── 余弦相似度 ── 排名 ── top1/5/10
//!   查询字形（手写体+形变）┘
//! ```
//!
//! 数据由 `_hw_eval_gen.py` 生成（`tools/hw_eval/`）：模板用**黑体**、查询用**楷体**
//! （与真机"系统字体模板 vs 手写"的差距同向），再由本程序叠加**仿射 + 弹性形变**
//! 模拟手写抖动。绝对数值不等于真机，但**改动前后的相对变化可靠**。

use ime_core::decoder::handwriting::{
    remap, warp_affine, HwTemplates, AUG_PENALTY, FREQ_BONUS, GRID, TEMPLATE_AUG,
};
use std::time::Instant;

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed ^ 0x9E3779B97F4A7C15)
    }
    /// [0,1)
    fn f(&mut self) -> f32 {
        self.0 = self.0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64 / (1u64 << 53) as f64) as f32
    }
    /// [a,b)
    fn r(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
}

/// 一档"书写难度"。
struct Level {
    name: &'static str,
    shear: f32,
    rot_deg: f32,
    scale: f32,
    shift: f32,
    elastic: f32,
}

/// 仿射 + 弹性形变：把印刷字形变成"手写"的查询图。
///
/// 弹性部分用 3×3 控制点的位移场做双线性插值 —— 手写的主要误差是**局部笔画走位**
/// （横写歪一点、竖短一点），纯仿射表达不了，必须上位移场。
fn deform(img: &[u8], grid: usize, rng: &mut Rng, lv: &Level) -> Vec<u8> {
    let rot = lv.rot_deg.to_radians() * rng.r(-1.0, 1.0);
    let (c, s) = (rot.cos(), rot.sin());
    let sx = 1.0 + rng.r(-lv.scale, lv.scale);
    let sy = 1.0 + rng.r(-lv.scale, lv.scale);
    let shx = rng.r(-lv.shear, lv.shear);
    let shy = rng.r(-lv.shear, lv.shear);
    let m = [
        sx * c,
        shx - sx * s,
        rng.r(-lv.shift, lv.shift),
        shy + sy * s,
        sy * c,
        rng.r(-lv.shift, lv.shift),
    ];
    let aff = warp_affine(img, grid, &m);

    // 弹性位移场：K×K 控制点，双线性插值到每个像素
    const K: usize = 3;
    let step = (grid - 1) as f32 / (K - 1) as f32;
    let mut cx = vec![0f32; K * K];
    let mut cy = vec![0f32; K * K];
    for i in 0..K * K {
        cx[i] = rng.r(-lv.elastic, lv.elastic);
        cy[i] = rng.r(-lv.elastic, lv.elastic);
    }
    let n = grid * grid;
    let mut mx = vec![0f32; n];
    let mut my = vec![0f32; n];
    for y in 0..grid {
        for x in 0..grid {
            let i = y * grid + x;
            let fx = x as f32 / step;
            let fy = y as f32 / step;
            let x0 = fx.floor() as usize;
            let y0 = fy.floor() as usize;
            let wx = fx - x0 as f32;
            let wy = fy - y0 as f32;
            let x1 = (x0 + 1).min(K - 1);
            let y1 = (y0 + 1).min(K - 1);
            let (dx, dy) = bilinear(&cx, &cy, K, x0, y0, x1, y1, wx, wy);
            mx[i] = x as f32 + 0.5 - dx;
            my[i] = y as f32 + 0.5 - dy;
        }
    }
    remap(&aff, grid, &mx, &my)
}

fn bilinear(
    cx: &[f32], cy: &[f32], k: usize, x0: usize, y0: usize, x1: usize, y1: usize, wx: f32, wy: f32,
) -> (f32, f32) {
    let g = |v: &[f32]| {
        let a = v[y0 * k + x0];
        let b = v[y0 * k + x1];
        let c = v[y1 * k + x0];
        let d = v[y1 * k + x1];
        (a * (1.0 - wx) + b * wx) * (1.0 - wy) + (c * (1.0 - wx) + d * wx) * wy
    };
    (g(cx), g(cy))
}

fn load(path: &str) -> (usize, Vec<u8>) {
    let raw = std::fs::read(path).unwrap_or_else(|e| panic!("读 {path} 失败: {e}"));
    let n = u32::from_le_bytes(raw[0..4].try_into().unwrap()) as usize;
    let grid = u32::from_le_bytes(raw[4..8].try_into().unwrap()) as usize;
    assert_eq!(grid, GRID, "{path} 的 grid={grid} 与 GRID={GRID} 不一致");
    (n, raw[8..].to_vec())
}

fn main() {
    let dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "tools/hw_eval".to_string());
    // 迭代调参时用小样本跑得快：`diag_hweval <dir> <字数> <每字试验次数>`
    let max_chars: usize = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(usize::MAX);
    let trials: usize = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(3);
    let chars_txt = std::fs::read_to_string(format!("{dir}/chars.txt")).expect("chars.txt");
    let mut chars: Vec<char> = chars_txt.chars().filter(|c| !c.is_whitespace()).collect();
    let (n1, mut tpl) = load(&format!("{dir}/tpl.bin"));
    let (n2, mut qry) = load(&format!("{dir}/qry.bin"));
    assert_eq!(n1, n2);
    assert_eq!(n1, chars.len(), "字数与位图数不一致");
    if max_chars < n1 {
        chars.truncate(max_chars);
        tpl.truncate(max_chars * GRID * GRID);
        qry.truncate(max_chars * GRID * GRID);
    }
    let n1 = chars.len();
    let per = GRID * GRID;

    let t0 = Instant::now();
    let freq: Vec<i32> = (0..n1).map(|i| (255 - (i * 255 / n1.max(1))) as i32).collect();
    // `taug` 参数：构建**模板侧增强**模板（每个字取 TEMPLATE_AUG 多张仿射变体取均值），
    // 用来量化"放宽模板 basin"对精度的真实影响，再决定要不要落到线上。
    let tpl_aug = std::env::args().any(|a| a == "taug");
    let mut t = if tpl_aug {
        let augs: Vec<&[f32; 6]> = TEMPLATE_AUG.iter().collect();
        HwTemplates::new_augmented(&chars.iter().collect::<String>(), &tpl, GRID, &freq, &augs)
            .expect("建增强模板失败")
    } else {
        HwTemplates::new(&chars.iter().collect::<String>(), &tpl, GRID, &freq)
            .expect("建模板失败")
    };
    if tpl_aug {
        println!("（模板侧增强 TEMPLATE_AUG ×{} 已启用）", TEMPLATE_AUG.len());
    }
    println!("模板 {} 字，特征提取耗时 {:?}", n1, t0.elapsed());

    let all_levels = [
        Level { name: "工整", shear: 0.05, rot_deg: 3.0, scale: 0.05, shift: 2.0, elastic: 1.2 },
        Level { name: "一般", shear: 0.10, rot_deg: 6.0, scale: 0.08, shift: 3.0, elastic: 2.2 },
        Level { name: "潦草", shear: 0.16, rot_deg: 10.0, scale: 0.12, shift: 4.0, elastic: 3.5 },
    ];
    // 第 4 个参数：只跑前 N 档难度（调参时只跑"工整"省时间）
    let nlv: usize = std::env::args().nth(4).and_then(|s| s.parse().ok()).unwrap_or(3);
    let levels = &all_levels[..nlv.min(all_levels.len())];
    // ① 字频加成扫参：先确认"加成有没有把正确字压下去"。
    //    判据是**自匹配**（拿模板同一张图当查询）—— 它应当 ~100%，
    //    若加成太大，高频字会靠加成把真正的同图字挤下去。
    if !std::env::args().any(|a| a == "sweep") {
        run_levels(&mut t, &chars, &tpl, &qry, per, n1, trials, levels, FREQ_BONUS);
        return;
    }
    println!("\n== 字频加成扫参（自匹配 = 同图当查询，应当接近 100%）==");
    println!("{:>8} {:>16} {:>16}", "bonus", "自匹配 top1/top10", "工整 top1/top10");
    for bonus in [0.0f32, 20.0, 40.0, 80.0, 160.0, 220.0] {
        t.set_freq_bonus(bonus);
        let (mut s1, mut s10) = (0usize, 0usize);
        for (i, &ch) in chars.iter().enumerate() {
            let r = t.recognize_bitmap(&tpl[i * per..(i + 1) * per], n1);
            if r.first() == Some(&ch) { s1 += 1; }
            if r.iter().take(10).any(|&c| c == ch) { s10 += 1; }
        }
        let lv = &levels[0];
        let mut rng = Rng::new(0x1234_5678);
        let (mut c1, mut c10) = (0usize, 0usize);
        let total = chars.len() * trials;
        for (i, &ch) in chars.iter().enumerate() {
            for _ in 0..trials {
                let img = deform(&qry[i * per..(i + 1) * per], GRID, &mut rng, lv);
                let r = t.recognize_bitmap(&img, n1);
                if r.first() == Some(&ch) { c1 += 1; }
                if r.iter().take(10).any(|&c| c == ch) { c10 += 1; }
            }
        }
        let f = chars.len() as f32;
        let tt = total as f32;
        println!(
            "{:>8} {:>8.1}%/{:6.1}% {:>8.1}%/{:6.1}%",
            bonus,
            s1 as f32 * 100.0 / f, s10 as f32 * 100.0 / f,
            c1 as f32 * 100.0 / tt, c10 as f32 * 100.0 / tt
        );
    }
    t.set_freq_bonus(FREQ_BONUS);

    run_levels(&mut t, &chars, &tpl, &qry, per, n1, trials, levels, FREQ_BONUS);
}

#[allow(clippy::too_many_arguments)]
fn run_levels(
    t: &mut HwTemplates, chars: &[char], tpl: &[u8], qry: &[u8], per: usize, n1: usize,
    trials: usize, levels: &[Level], bonus: f32,
) {
    t.set_freq_bonus(bonus);
    // 天花板自检：拿模板**同一张图**当查询，top1 应当接近 100%。
    let (mut s1, mut s10) = (0usize, 0usize);
    for (i, &ch) in chars.iter().enumerate() {
        let r = t.recognize_bitmap(&tpl[i * per..(i + 1) * per], n1);
        if r.first() == Some(&ch) { s1 += 1; }
        if r.iter().take(10).any(|&c| c == ch) { s10 += 1; }
    }
    let f = chars.len() as f32;
    println!(
        "自匹配(同图) top1={:5.1}% top10={:5.1}%  ← 天花板",
        s1 as f32 * 100.0 / f, s10 as f32 * 100.0 / f
    );
    // ② 变形惩罚扫参：无惩罚时"取 max"会偏向方差大的错误模板，这里找平衡点。
    if std::env::args().any(|a| a == "pen") {
        println!("\n== 变形惩罚扫参（top1 / top10）==");
        for pen in [0.0f32, 10.0, 25.0, 50.0, 100.0] {
            t.set_aug_penalty(pen);
            let mut line = format!("{pen:>6}  ");
            for lv in levels {
                let mut rng = Rng::new(0x1234_5678);
                let (mut a1, mut a10) = (0usize, 0usize);
                for (i, &ch) in chars.iter().enumerate() {
                    for _ in 0..trials {
                        let img = deform(&qry[i * per..(i + 1) * per], GRID, &mut rng, lv);
                        let r = t.recognize_bitmap_aug(&img, n1);
                        if r.first() == Some(&ch) { a1 += 1; }
                        if r.iter().take(10).any(|&c| c == ch) { a10 += 1; }
                    }
                }
                let tt = (chars.len() * trials) as f32;
                line += &format!(
                    "{} {:5.1}%/{:5.1}%   ", lv.name, a1 as f32 * 100.0 / tt, a10 as f32 * 100.0 / tt
                );
            }
            println!("{line}");
        }
        t.set_aug_penalty(AUG_PENALTY);
        println!("\n(参考：不做形变 = 下面的第一列)");
    }

    println!("\n{:<6} {:>22} {:>22}", "难度", "不变形(top1/3/5/10)", "查询形变(top1/3/5/10)");
    for lv in levels {
        let mut raw = [0usize; 4];
        let mut aug = [0usize; 4];
        let mut rng = Rng::new(0x1234_5678);
        let t1 = Instant::now();
        for (i, &ch) in chars.iter().enumerate() {
            let base = &qry[i * per..(i + 1) * per];
            for _ in 0..trials {
                let img = deform(base, GRID, &mut rng, lv);
                let a = t.recognize_bitmap(&img, n1);
                let b = t.recognize_bitmap_aug(&img, n1);
                for (acc, list) in [(&mut raw, a), (&mut aug, b)] {
                    if let Some(r) = list.iter().position(|&c| c == ch) {
                        if r < 1 { acc[0] += 1; }
                        if r < 3 { acc[1] += 1; }
                        if r < 5 { acc[2] += 1; }
                        if r < 10 { acc[3] += 1; }
                    }
                }
            }
        }
        let total = (chars.len() * trials) as f32;
        let pct = |a: &[usize; 4]| {
            format!(
                "{:5.1}% {:5.1}% {:5.1}% {:5.1}%",
                a[0] as f32 * 100.0 / total,
                a[1] as f32 * 100.0 / total,
                a[2] as f32 * 100.0 / total,
                a[3] as f32 * 100.0 / total
            )
        };
        println!(
            "{:<6} {:>22} {:>22}   ({:?})",
            lv.name,
            pct(&raw),
            pct(&aug),
            t1.elapsed()
        );
    }
}
