//! 【许可替换】自研手写识别核心（**替代搜狗手写 SDK**）
//!
//! ## 为什么要有这个模块
//!
//! 安卓侧手写原先调用搜狗 SDK：`libhandwriting` / `libSogouShell` / `libgpen_handwriter` /
//! `libhwInterface` 四个闭源 `.so`（合计 11.3 MB）+ `assets/hw/**` 模型与授权文件（8.46 MB）。
//! 更严重的是 `HandWriting.kt` 里用 `ContextWrapper` 覆写 `getPackageName()` **伪装成
//! 搜狗白名单包名 `第三方手写库包名` 去绕过其原生 license 校验**——这属于"规避技术措施"，
//! 闭源商用发行不能这么带（详见 `docs/COMPLIANCE.md`）。
//!
//! ## 方案：字形模板匹配（零第三方依赖）
//!
//! ```text
//!   离线/首启一次（Kotlin 侧，用系统字体渲染，不打包任何字体文件）
//!       常用字集合 -> grid×grid 灰度位图 -> hwLoadTemplates() -> Rust 算特征 -> 常驻内存
//!
//!   每次手写（Rust 侧）
//!       笔迹轨迹 -> 归一化(保长宽比+居中) -> 栅格化 -> 非线性归一化(NLM)
//!                -> 骨架化 -> 定宽还原 -> HOG + 墨迹密度
//!                -> 与模板做余弦相似度 -> 字频微调 -> topK 候选
//! ```
//!
//! 特征取 **8 方向梯度直方图**（HOG）：`CELLS×CELLS` 弹性网格 × 8 个方向 bin，
//! 另加每 cell 的墨迹密度。梯度方向取 180° 周期（横线向上/向下梯度同向）。
//!
//! ## 精度：有数可查（`cargo run --release --bin diag_hweval`）
//!
//! 之前只能靠真机手感，改一个参数要打包、推手机、手装，而**手感分不出 3% 的差别**。
//! 现在有离线评测集（模板=黑体、查询=楷体+弹性形变，800 常用字），数字如下
//! （GRID=64 / CELLS=8，查询侧叠加仿射+弹性形变；自匹配天花板 100%）：
//!
//! ```text
//!                        top1   top3   top5   top10
//!   工整（轻微形变）     74.4%  88.2%  92.4%  96.5%   ← 模板增强后（基线 71.5/86.1/90.2/94.6）
//!   一般                 71.1%  85.6%  90.0%  94.7%   ← 模板增强后（基线 68.0/83.6/88.0/93.1）
//!   潦草                 62.9%  78.7%  84.0%  89.2%   ← 模板增强后（基线 57.7/75.2/81.0/86.4）
//! ```
//!
//! 四个改动贡献了绝大部分提升，都是**靠评测发现的**（手感完全看不出来）：
//! 1. **字频加成 220 → 20**：加成与 `cos*1000` 同一量纲，220 意味着
//!    高频字可以只靠"常用"就压过真正像的字 —— 自匹配（同图当查询）只有 61% top1。
//! 2. **非线性归一化 NLM**：按行列墨迹密度把字形拉匀，消掉"局部疏密随心所欲"
//!    这个手写最大的变量。工整书写 top1 **16.6% → 54.8%**。
//! 3. **栅格 48→64 + 弹性网格 6→8**（GRID/CELLS）：特征更细，自匹配天花板回到 100%、
//!    工整/一般/潦草 top1 再各 +13/+15/+15 点（相对 GRID48/CELLS6 基线）。
//! 4. **模板侧增强（2026-10-08）**：每个字取 [`TEMPLATE_AUG`] 多张仿射变体取均值，
//!    模板从"一个刚体印刷形"变成"一团写法"，匹配 basin 从查询侧单侧放宽变成**两侧同时放宽**。
//!    潦草档 top1 **+5.2 点**（57.7→62.9）为最大收益；识别路径 `recognize` 完全不变，零回归。
//!
//! 实测无效/有害、因此**没有**采纳的：多尺度线宽、梯度预平滑（NLM 之后反而降精度）、
//! 更细的弹性网格（CELLS 8 已封顶）。查询侧仿射形变在**潦草**档有效、工整档略降，
//! 因成本很低（每次识别多算 4 张 64×64）而保留。
//!
//! ⚠️ **模板增强的代价与对策**：特征提取变 7×（`new_augmented` 每字多算 6 张仿射变体）。
//! 若每次冷启动都重算，3500 字会从 ~1.5s 涨到 ~9s。对策：**特征落盘缓存**
//! （`export_features` / `from_features` + Kotlin 侧 `hw_feat_v3_*.bin`）——
//! 增强特征只算一次，之后每次启动 `hwLoadFeatures` 毫秒级热启动。离线评测见 `diag_hweval taug`。
//!
//! 期望管理：工整书写可用；潦草连笔仍弱于搜狗那套神经网络。下一步若要再提，
//! 优先级是「按笔画数/部件粗筛」（降候选规模）与「多字体模板投票」（接口不变，多渲染几套模板取投票）。

/// 归一化栅格边长（正方形）。64 是精度/速度折中：模板 8000 字 × 576 维（512 HOG + 64 密度）
/// ≈ 4.6 M 次乘加，实测 < 5ms；相比 48 把工整/一般/潦草 top1 各提约 13/15/15 点、自匹配天花板回 100%。
pub const GRID: usize = 64;
/// 弹性网格边长（CELLS×CELLS 个 cell）
pub const CELLS: usize = 8;
/// 梯度方向 bin 数（180° 周期）
pub const DIRS: usize = 8;

/// **统一线宽半径**（骨架定宽还原的宽度）。
///
/// 取值权衡：过细则量化噪声大（一个像素抖动就改变直方图），过粗则相邻笔画糊在一起、
/// 丢失结构。8.0 看着大得离谱，但它是**在 NLM 之后**用的：NLM 已经把疏密拉匀，
/// 此时更粗的线宽等价于"更强的低通"，实测 800 字评测 top1/top10 随半径单调上升
/// 到 8 才见顶（1.6→16.6%/40.8%，3.5→58.1%，8.0→60.6%/90.1%，13→57.0%）。
pub const STROKE_RADIUS: f32 = 8.0;

/// 方向直方图维度
const HOG_DIM: usize = CELLS * CELLS * DIRS;
/// 每个 cell 的**墨迹密度**（骨架/定宽还原后的平均值），与梯度互补：
/// 纯 HOG 只看"边缘朝哪"，会把笔画密度差异很大的字看得很像（如「日」vs「曰」的差别
/// 主要在密度分布而不在方向）。36 维，与梯度拼接。
const DENS_DIM: usize = CELLS * CELLS;

/// 是否做**多尺度**（同一骨架按两种线宽还原，各算一份 HOG 后拼接）。
///
/// 细线宽保细节（笔画间距、断点），粗线宽抗抖动（整体走势）。
/// 只多一次 HOG（骨架化等重活只做一遍），代价是特征维数翻倍。
const MULTI_SCALE: bool = false;
/// 多尺度用的两个线宽半径（单尺度时只取 [0]）
const RADII: [f32; 2] = [8.0, 2.5];
const N_SCALE: usize = if MULTI_SCALE { 2 } else { 1 };
/// 特征总维度
pub const FEAT_DIM: usize = HOG_DIM * N_SCALE + DENS_DIM;

/// 字频重排的最大加成（同分档内偏好常用字，不改变"形状明显更像"的排序）。
///
/// ⚠️ 量纲与 `cos * 1000` 是同一把尺子 ⇒ **必须远小于字与字之间的相似度差距**，
/// 否则高频字会纯靠加成把真正的字挤下去。
///
/// 实测（800 字，`diag_hweval` 扫参，指标=自匹配 top1 / 工整书写 top1）：
/// ```text
///   220 →  61.1% /  4.8%   ← 旧值，加成完全盖过形状（真机"几乎认不出"的元凶之一）
///    80 →  97.5% /  8.4%
///    20 →  99.9% / 12.1%
///     0 → 100.0% / 12.4%
/// ```
/// 取 20：形状基本不受影响，只在真的同分时让常用字优先。
pub const FREQ_BONUS: f32 = 20.0;

/// HOG 是否做**逐 cell L2 归一化**（`false` = 只做整体归一化）。离线调参开关，见 `diag_hweval`。
const PER_CELL_NORM: bool = true;

/// 取梯度前先做几次 3×3 高斯平滑（0 = 不平滑）。离线调参开关，见 `diag_hweval`。
const GRAD_BLUR: u32 = 0;

/// 查询侧变形的**惩罚**（量纲同 `cos * 1000`，见 `HwTemplates::aug_penalty` 注释）。
pub const AUG_PENALTY: f32 = 25.0;

/// 在 `img` 的 `(cx,cy)` 处盖一个半径 `r` 的软边圆点（取最大值，避免重叠处叠加过亮）。
fn stamp(img: &mut [u8], grid: usize, cx: f32, cy: f32, r: f32) {
    let ri = r.ceil() as i32;
    let x0 = (cx.floor() as i32 - ri).max(0);
    let x1 = (cx.floor() as i32 + ri).min(grid as i32 - 1);
    let y0 = (cy.floor() as i32 - ri).max(0);
    let y1 = (cy.floor() as i32 + ri).min(grid as i32 - 1);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let d = (dx * dx + dy * dy).sqrt();
            if d > r {
                continue;
            }
            let v = ((1.0 - d / r.max(1e-3)) * 255.0) as u8;
            let idx = y as usize * grid + x as usize;
            if img[idx] < v {
                img[idx] = v;
            }
        }
    }
}

/// 归一化：全部笔画点按**统一缩放**（保持长宽比）映射进栅格并居中。
///
/// 保持长宽比是刻意的：`一` 这类扁字不应被拉伸成方块（否则与模板的细横线对不上）。
fn normalize(strokes: &[Vec<(f32, f32)>], grid: usize) -> Vec<Vec<(f32, f32)>> {
    let (mut minx, mut miny, mut maxx, mut maxy) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    let mut any = false;
    for s in strokes {
        for &(x, y) in s {
            if !x.is_finite() || !y.is_finite() {
                continue;
            }
            minx = minx.min(x);
            miny = miny.min(y);
            maxx = maxx.max(x);
            maxy = maxy.max(y);
            any = true;
        }
    }
    if !any {
        return Vec::new();
    }
    let w = (maxx - minx).max(1.0);
    let h = (maxy - miny).max(1.0);
    let g = grid as f32;
    let margin = (g * 0.08).max(1.0);
    let inner = g - margin * 2.0;
    let scale = inner / w.max(h);
    let cx = (minx + maxx) * 0.5;
    let cy = (miny + maxy) * 0.5;
    strokes
        .iter()
        .map(|s| {
            s.iter()
                .map(|&(x, y)| {
                    (
                        if x.is_finite() { (x - cx) * scale + g * 0.5 } else { g * 0.5 },
                        if y.is_finite() { (y - cy) * scale + g * 0.5 } else { g * 0.5 },
                    )
                })
                .collect()
        })
        .collect()
}

/// 笔迹 → `grid×grid` 灰度图（0..=255）。沿每段折线按 1px 步长盖软边圆点。
pub fn rasterize(strokes: &[Vec<(f32, f32)>], grid: usize) -> Vec<u8> {
    let mut img = vec![0u8; grid * grid];
    let pts = normalize(strokes, grid);
    // 笔宽：保证细线也有足够梯度响应（grid=48 → r≈1.5）
    let r = (grid as f32 / 32.0).max(1.2);
    for stroke in &pts {
        match stroke.len() {
            0 => {}
            1 => stamp(&mut img, grid, stroke[0].0, stroke[0].1, r),
            _ => {
                for w in stroke.windows(2) {
                    let (x0, y0) = w[0];
                    let (x1, y1) = w[1];
                    let dx = x1 - x0;
                    let dy = y1 - y0;
                    let len = (dx * dx + dy * dy).sqrt();
                    let steps = (len.ceil() as i32).max(1);
                    for s in 0..=steps {
                        let t = s as f32 / steps as f32;
                        stamp(&mut img, grid, x0 + dx * t, y0 + dy * t, r);
                    }
                }
            }
        }
    }
    img
}

/// 双线性采样（`x,y` 可落在格子外，越界按 0 处理）。
fn sample(img: &[u8], grid: usize, x: f32, y: f32) -> f32 {
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = x - x0;
    let fy = y - y0;
    let mut acc = 0f32;
    for (dx, dy, w) in [
        (0i32, 0i32, (1.0 - fx) * (1.0 - fy)),
        (1, 0, fx * (1.0 - fy)),
        (0, 1, (1.0 - fx) * fy),
        (1, 1, fx * fy),
    ] {
        let px = x0 as i32 + dx;
        let py = y0 as i32 + dy;
        if px < 0 || py < 0 || px >= grid as i32 || py >= grid as i32 {
            continue;
        }
        acc += img[py as usize * grid + px as usize] as f32 * w;
    }
    acc
}

/// 按**逐目标像素的源坐标**重采样（`sx`/`sy` 各 `grid*grid` 个）。
///
/// 抽成"坐标数组"这一层是为了让仿射错切和**弹性形变**（手写的主要变形来源）
/// 共用同一套采样代码 —— 后者无法写成单个 2×3 矩阵。
pub fn remap(img: &[u8], grid: usize, sx: &[f32], sy: &[f32]) -> Vec<u8> {
    let mut out = vec![0u8; grid * grid];
    for y in 0..grid {
        for x in 0..grid {
            let i = y * grid + x;
            let v = sample(img, grid, sx[i], sy[i]);
            out[i] = v.clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// **仿射变形**（以格子中心为原点）：`[a,b,tx, c,d,ty]`
/// 意为 `src = (a·dx + b·dy + tx, c·dx + d·dy + ty) + center`，其中 `dx,dy` 是目标像素相对中心的偏移。
///
/// 用来生成"同一字形的不同写法"（见 `AUG_M`）：手写与印刷体的差别主要是
/// **整体倾斜/长宽比/笔势**，而不是局部细节，用几个小仿射就能覆盖大部分。
pub fn warp_affine(img: &[u8], grid: usize, m: &[f32; 6]) -> Vec<u8> {
    let c = grid as f32 * 0.5;
    let n = grid * grid;
    let mut sx = vec![0f32; n];
    let mut sy = vec![0f32; n];
    for y in 0..grid {
        for x in 0..grid {
            let i = y * grid + x;
            let dx = x as f32 + 0.5 - c;
            let dy = y as f32 + 0.5 - c;
            sx[i] = m[0] * dx + m[1] * dy + m[2] + c;
            sy[i] = m[3] * dx + m[4] * dy + m[5] + c;
        }
    }
    remap(img, grid, &sx, &sy)
}

/// **查询侧形变集合**：识别时把笔迹按这些仿射各变形一次，取与模板的**最高分**。
///
/// 为什么放在查询侧而不是"给每个模板多存几个变体"：
/// - 模板 3500 个 × 5 个变体 = 首启要多算 17500 张图的骨架化+特征（手机上十几秒），
///   而查询侧只是**每次识别多算 5 张 48×48 的图**，代价小两个数量级；
/// - 小仿射近似可逆 ⇒ "模板变形去配查询"与"查询变形去配模板"效果等价，
///   但后者不占内存、不改首启耗时、模板缓存格式也不用变。
///
/// 恒等变形**必须排在第一位**：保证工整书写时结果与不变形一致（取 max 只会更好）。
pub const AUG_M: &[[f32; 6]] = &[
    [1.0, 0.0, 0.0, 0.0, 1.0, 0.0], // 恒等
    [1.0, 0.13, 0.0, 0.0, 1.0, 0.0], // 横向错切 +
    [1.0, -0.13, 0.0, 0.0, 1.0, 0.0], // 横向错切 -
    [1.0, 0.0, 0.0, 0.13, 1.0, 0.0], // 纵向错切 +
    [1.0, 0.0, 0.0, -0.13, 1.0, 0.0], // 纵向错切 -
];

/// **模板侧增强**的仿射变体：比查询侧 `AUG_M`（仅错切）更"实"——含小旋转 + 缩放，
/// 覆盖手写"整体歪、方圆不一"的主要变量。
///
/// 手写与印刷体的差别主要是**整体倾斜/长宽比/笔势**，同一个字每个人写出来都不同。
/// 若模板只有印刷体那一个刚体形状，手写查询就得靠 `AUG_M` 把自己掰成印刷体才认得出；
/// 模板侧也铺开成"一团写法"，相当于把匹配 basin 从两侧同时放宽（见 [`HwTemplates::new_augmented`]）。
///
/// 幅度刻意保守（旋转 ≤6°、缩放 ±8%）：铺太开会把「日/曰」「未/末」这类**形状接近但笔画位置不同**
/// 的字糊到一起，反而降精度。具体取值由 `diag_hweval taug` 实测权衡。
pub const TEMPLATE_AUG: &[[f32; 6]] = &[
    [1.0, 0.0, 0.0, 0.0, 1.0, 0.0], // 恒等
    [0.9962, 0.1045, 0.0, -0.1045, 0.9962, 0.0], // 旋转 +6°
    [0.9962, -0.1045, 0.0, 0.1045, 0.9962, 0.0], // 旋转 -6°
    [1.08, 0.0, 0.0, 0.0, 1.08, 0.0], // 放大 8%
    [0.926, 0.0, 0.0, 0.0, 0.926, 0.0], // 缩小 8%
    [1.0, 0.08, 0.0, 0.0, 1.0, 0.0], // 横向错切 +
    [1.0, 0.0, 0.0, 0.08, 1.0, 0.0], // 纵向错切 +
];

/// 二值化 + **骨架化 + 定宽再膨胀**：模板与笔迹的**必备对齐步骤**。
///
/// ## 为什么必须有这一步（真机"几乎无法识别"的根因）
///
/// 两侧输入形态完全不同：
/// - **模板**：系统字体渲染 ⇒ 笔画是**实心块**，宽 8~12 px，笔画内部平坦（梯度 ≈ 0）；
/// - **笔迹**：`rasterize` 按 `r ≈ 1.5` 画的软边线 ⇒ 笔画只有 ~3 px，梯度散布全线宽。
///
/// HOG 是**边缘**响应特征：粗笔画只有两侧有响应、中间一大片是零；细线则处处有响应。
/// 两者算出来的直方图几乎是两个世界的量 ⇒ 余弦相似度失去判别力，候选全是随机字。
///
/// 解法是让两边都变成**同一宽度的细线**再做 HOG：
/// ```text
///   灰度 -> 二值化 -> Zhang-Suen 细化 -> 距离场 -> 按固定半径软化 -> HOG
/// ```
/// 骨架化抹掉"笔画多粗"，定宽膨胀再把线宽还原成统一值 ⇒ 剩下的差别只剩"形状"。
pub fn preprocess(img: &[u8], grid: usize) -> Vec<u8> {
    let bin = binarize(img, 60);
    let skeleton = thin(&bin, grid);
    let dt = chamfer_dt(&skeleton, grid);
    soften(&dt, STROKE_RADIUS)
}

/// 二值化：`>= thr` 记前景 255，否则 0。
fn binarize(img: &[u8], thr: u8) -> Vec<u8> {
    img.iter().map(|&v| if v >= thr { 255u8 } else { 0u8 }).collect()
}

/// **Zhang-Suen 细化**：反复剥离边界像素，把任意宽度的笔画压成 1px 骨架。
///
/// 每轮两个子迭代（分别保护东南/西北角），直到没有任何像素可删。
/// 边界外一律视作背景（这样可以正确处理贴边的笔画）。
fn thin(bin: &[u8], grid: usize) -> Vec<u8> {
    let mut b = bin.to_vec();
    let on = |v: u8| v != 0;
    loop {
        let mut changed = false;
        for step in 0..2 {
            let mut del: Vec<usize> = Vec::new();
            for y in 0..grid {
                for x in 0..grid {
                    let i = y * grid + x;
                    if !on(b[i]) {
                        continue;
                    }
                    // P2..P8：正上起顺时针一圈
                    let p = |dx: i32, dy: i32| -> bool {
                        let nx = x as i32 + dx;
                        let ny = y as i32 + dy;
                        nx >= 0
                            && ny >= 0
                            && nx < grid as i32
                            && ny < grid as i32
                            && on(b[ny as usize * grid + nx as usize])
                    };
                    let p2 = p(0, -1);
                    let p3 = p(1, -1);
                    let p4 = p(1, 0);
                    let p5 = p(1, 1);
                    let p6 = p(0, 1);
                    let p7 = p(-1, 1);
                    let p8 = p(-1, 0);
                    // (a) 邻居数 2..=6
                    let n = p2 as u8 + p3 as u8 + p4 as u8 + p5 as u8 + p6 as u8 + p7 as u8 + p8 as u8;
                    if n < 2 || n > 6 {
                        continue;
                    }
                    // (b) 顺时针一圈的 0→1 跳变恰好一次（环形遍历最后一项绕回 P2）
                    let ring = [p2, p3, p4, p5, p6, p7, p8];
                    let mut transitions = 0u8;
                    for k in 0..ring.len() {
                        if !ring[k] && ring[(k + 1) % ring.len()] {
                            transitions += 1;
                        }
                    }
                    if transitions != 1 {
                        continue;
                    }
                    // (c) 两个子迭代各自的保留条件
                    let keep = if step == 0 {
                        !(p2 && p4 && p6) && !(p4 && p6 && p8)
                    } else {
                        !(p2 && p4 && p8) && !(p2 && p6 && p8)
                    };
                    if keep {
                        del.push(i);
                        changed = true;
                    }
                }
            }
            for i in del {
                b[i] = 0;
            }
        }
        if !changed {
            break;
        }
    }
    b
}

/// Chamfer 距离场：每个像素到**最近前景像素**的近似欧氏距离（0 = 就在骨架上）。
///
/// 两遍扫描（左上→右下、右下→左上），O(n)。比在每个骨架点盖圆盘的朴素做法快一个量级，
/// 3500 个模板 × 48×48 也能在一两秒内跑完。
fn chamfer_dt(fg: &[u8], grid: usize) -> Vec<f32> {
    const D1: f32 = 1.0;
    // 斜向距离 = √2×D1：直接取标准库常量，别写近似字面量（clippy 会把近似值当错误）。
    const D2: f32 = std::f32::consts::SQRT_2;
    let big = f32::MAX / 4.0;
    let mut d = vec![big; grid * grid];
    for i in 0..grid * grid {
        if fg[i] != 0 {
            d[i] = 0.0;
        }
    }
    for y in 0..grid {
        for x in 0..grid {
            let i = y * grid + x;
            let mut v = d[i];
            if x > 0 {
                v = v.min(d[i - 1] + D1);
            }
            if y > 0 {
                v = v.min(d[i - grid] + D1);
                if x > 0 {
                    v = v.min(d[i - grid - 1] + D2);
                }
                if x + 1 < grid {
                    v = v.min(d[i - grid + 1] + D2);
                }
            }
            d[i] = v;
        }
    }
    for y in (0..grid).rev() {
        for x in (0..grid).rev() {
            let i = y * grid + x;
            let mut v = d[i];
            if x + 1 < grid {
                v = v.min(d[i + 1] + D1);
            }
            if y + 1 < grid {
                v = v.min(d[i + grid] + D1);
                if x > 0 {
                    v = v.min(d[i + grid - 1] + D2);
                }
                if x + 1 < grid {
                    v = v.min(d[i + grid + 1] + D2);
                }
            }
            d[i] = v;
        }
    }
    d
}

/// 距离场 → **统一线宽**的软化笔迹（骨架上 255，距骨架 `r` 处 0，线性过渡）。
///
/// 软化（而非硬二值）是为了避免锯齿让 HOG 产生方向混叠。
fn soften(dt: &[f32], r: f32) -> Vec<u8> {
    let rr = r.max(1e-3);
    dt.iter()
        .map(|&d| ((1.0 - d / rr).clamp(0.0, 1.0) * 255.0) as u8)
        .collect()
}
/// 是否做**非线性归一化**（NLM，按行列墨迹密度把字形"拉匀"）。见 [`nlm`]。
const NLM: bool = true;
/// NLM 的背景密度系数：给每条扫描线加 `系数 × 平均密度` 的"底"，
/// 防止 `一` 这种笔画集中在一个窄带的字被拉伸到充满整格（那样结构就毁了）。
const NLM_ALPHA: f32 = 0.35;
/// NLM 强度：0 = 不归一化（线性），1 = 完全按密度拉匀。
const NLM_STRENGTH: f32 = 1.0;

/// **非线性归一化（NLM）**：按行列墨迹密度重新分配坐标，把字形"拉匀"。
///
/// 手写最大的问题不是整体倾斜（仿射能覆盖），而是**部件大小/疏密随心所欲**：
/// 同一个字，有人把左边写得很挤、右边很松。线性归一化（缩放+居中）对这种
/// **局部疏密**无能为力，NLM 是中文手写识别里的经典一招：让每一行/每一列
/// 分到相同的墨迹量，等于把"疏密"这个变量消掉。
///
/// 两个防失控设计（都是踩过的坑）：
/// 1. **加背景密度底**（`NLM_ALPHA`）：纯密度映射会把"只有一笔横"的字
///    拉成充满整格的粗块；加了底之后拉伸被限幅。
/// 2. **强度可调**（`NLM_STRENGTH`）：`out = mix(线性坐标, 密度坐标, 强度)`，
///    实测不收敛时可以退到 0.5 而不是全有全无。
fn nlm(img: &[u8], grid: usize) -> Vec<u8> {
    let mut row = vec![0f32; grid];
    let mut col = vec![0f32; grid];
    for y in 0..grid {
        for x in 0..grid {
            let w = img[y * grid + x] as f32 / 255.0;
            row[y] += w;
            col[x] += w;
        }
    }
    let inv_row = nlm_map(&row, grid);
    let inv_col = nlm_map(&col, grid);
    let n = grid * grid;
    let mut sx = vec![0f32; n];
    let mut sy = vec![0f32; n];
    for y in 0..grid {
        for x in 0..grid {
            let i = y * grid + x;
            sx[i] = inv_col[x];
            sy[i] = inv_row[y];
        }
    }
    remap(img, grid, &sx, &sy)
}

/// 由一维密度剖面求"输出坐标 → 源坐标"的逆映射。
fn nlm_map(prof: &[f32], grid: usize) -> Vec<f32> {
    let mean = prof.iter().sum::<f32>() / grid as f32;
    if mean <= 1e-6 {
        return (0..grid).map(|i| i as f32 + 0.5).collect();
    }
    let base = mean * NLM_ALPHA;
    let mut cum = vec![0f32; grid];
    let mut acc = 0f32;
    for i in 0..grid {
        acc += prof[i] + base;
        cum[i] = acc;
    }
    let total = acc;
    let mut out = vec![0f32; grid];
    let mut j = 0usize;
    for o in 0..grid {
        let target = ((o as f32 + 0.5) / grid as f32) * total;
        while j + 1 < grid && cum[j] < target {
            j += 1;
        }
        // 线性插值出源坐标（落在 [j, j+1) 之间）
        let prev = if j == 0 { 0.0 } else { cum[j - 1] };
        let seg = (cum[j] - prev).max(1e-6);
        let frac = ((target - prev) / seg).clamp(0.0, 1.0);
        let lin = if j == 0 { frac } else { j as f32 - 1.0 + frac };
        // 与"线性坐标"按强度混合
        out[o] = (o as f32 + 0.5) * (1.0 - NLM_STRENGTH) + lin * NLM_STRENGTH;
    }
    out
}

/// 3×3 高斯平滑，重复 `GRAD_BLUR` 次（0 次则原样返回）。
///
/// 抗抖动：手写笔迹边缘毛糙，梯度方向会到处跳；先抹平一点，方向直方图更稳。
/// 代价是丢细节（笔画间距小的字会糊），所以用常量开关，由 `diag_hweval` 实测决定。
fn blur(img: &[u8], grid: usize) -> Vec<u8> {
    if GRAD_BLUR == 0 {
        return img.to_vec();
    }
    let mut cur = img.to_vec();
    let mut next = vec![0u8; grid * grid];
    // `GRAD_BLUR` 是离线调参开关（当前为 0，已被上面的早退短路），
    // 上面那段 `for _ in 0..GRAD_BLUR` 在取 0 时是空 range —— 这是刻意的，不是笔误。
    #[allow(clippy::reversed_empty_ranges)]
    for _ in 0..GRAD_BLUR {
        for y in 0..grid {
            for x in 0..grid {
                let mut acc = 0f32;
                for dy in -1i32..=1 {
                    for dx in -1i32..=1 {
                        let px = x as i32 + dx;
                        let py = y as i32 + dy;
                        if px < 0 || py < 0 || px >= grid as i32 || py >= grid as i32 {
                            continue;
                        }
                        let w = if dx == 0 && dy == 0 { 4.0 } else if dx == 0 || dy == 0 { 2.0 } else { 1.0 };
                        acc += cur[py as usize * grid + px as usize] as f32 * w;
                    }
                }
                next[y * grid + x] = (acc / 16.0).clamp(0.0, 255.0) as u8;
            }
        }
        std::mem::swap(&mut cur, &mut next);
    }
    cur
}

/// 灰度图 → **笔画特征**（8 方向 HOG + 每 cell 墨迹密度），L2 归一化后量化成 u8。
///
/// ⚠️ 调用前必须先过 `preprocess`：模板侧 `HwTemplates::new`、笔迹侧 `feature_of_strokes`
/// 各自都做了，否则模板的粗实心笔画与笔迹的细线不可比（详见 `preprocess` 文档）。
///
/// 三处关键设计（都是踩坑换来的）：
/// 1. **双线性软分格**：梯度按到相邻 4 个 cell 的距离加权分摊。硬分格（像素只属于一个 cell）
///    对**位置**极度敏感 —— 同一形状平移 2px 就可能落进相邻 cell，直方图完全变样。
///    实测症状：十字模板 vs 略微倾斜的十字查询，`丨` 反而排到 `十` 前面（见 `diag_hw`）。
/// 2. **逐 cell L2 归一化**（再做整体归一化）：细笔画图像若只做整体归一化，能量集中在
///    少数 cell，相似度被那几个 cell 主导。逐 cell 归一化后，"每个格子里有没有朝某方向的笔画"
///    成为主信号 —— 这正是形状本身，对笔迹粗细/整体明暗不敏感。
/// 3. **墨迹密度**（后半段 `DENS_DIM` 维）：对同一张图再算每 cell 的平均灰度并整体归一化，
///    补 HOG 看不到的信息 ——「日」与「曰」的方向直方图几乎一样，差别全在密度分布上。
pub fn hog(img: &[u8], grid: usize) -> [u8; FEAT_DIM] {
    let img = blur(img, grid);
    let (h, d) = hog_parts(&img, grid);
    let mut out = [0u8; FEAT_DIM];
    write_block(&mut out[..HOG_DIM], &h);
    write_block(&mut out[HOG_DIM * N_SCALE..], &d);
    out
}

/// HOG + 密度的**未归一化**两段（拼装/归一化交给 `feature_of_bitmap`）。
fn hog_parts(img: &[u8], grid: usize) -> ([f32; HOG_DIM], [f32; DENS_DIM]) {
    let mut hist = [0f32; HOG_DIM];
    let mut dens = [0f32; DENS_DIM];
    let cell = grid as f32 / CELLS as f32;
    for y in 0..grid {
        let ym = y.saturating_sub(1);
        let yp = (y + 1).min(grid - 1);
        for x in 0..grid {
            // 墨迹密度：图已过 `preprocess` 统一线宽 ⇒ 灰度值只反映"这里有多少笔画经过"
            let v = img[y * grid + x] as f32 / 255.0;
            let dcx = ((x as f32 / cell) as usize).min(CELLS - 1);
            let dcy = ((y as f32 / cell) as usize).min(CELLS - 1);
            dens[dcy * CELLS + dcx] += v;

            let xm = x.saturating_sub(1);
            let xp = (x + 1).min(grid - 1);
            let gx = img[y * grid + xp] as f32 - img[y * grid + xm] as f32;
            let gy = img[yp * grid + x] as f32 - img[ym * grid + x] as f32;
            let mag = (gx * gx + gy * gy).sqrt();
            if mag < 1e-3 {
                continue;
            }
            // 梯度方向折到 [0, π)：笔画方向是"无向"的
            let mut ang = gy.atan2(gx);
            if ang < 0.0 {
                ang += std::f32::consts::PI;
            }
            if ang >= std::f32::consts::PI {
                ang -= std::f32::consts::PI;
            }
            let mut b = (ang / std::f32::consts::PI * DIRS as f32) as usize;
            if b >= DIRS {
                b = DIRS - 1;
            }
            // 双线性软分格：像素中心落在 cell 坐标系里的位置
            let fx = (x as f32 + 0.5) / cell;
            let fy = (y as f32 + 0.5) / cell;
            let x0 = fx.floor();
            let y0 = fy.floor();
            let wx = fx - x0;
            let wy = fy - y0;
            let xi = x0 as i32;
            let yi = y0 as i32;
            for (dx, dy, w) in [
                (0i32, 0i32, (1.0 - wx) * (1.0 - wy)),
                (1, 0, wx * (1.0 - wy)),
                (0, 1, (1.0 - wx) * wy),
                (1, 1, wx * wy),
            ] {
                let cx = xi + dx;
                let cy = yi + dy;
                if cx < 0 || cy < 0 || cx >= CELLS as i32 || cy >= CELLS as i32 || w <= 0.0 {
                    continue;
                }
                hist[(cy as usize * CELLS + cx as usize) * DIRS + b] += mag * w;
            }
        }
    }
    // 逐 cell L2 归一化（HOG 部分）
    if PER_CELL_NORM {
        for c in 0..CELLS * CELLS {
            let base = c * DIRS;
            let n = hist[base..base + DIRS].iter().map(|v| v * v).sum::<f32>().sqrt();
            if n > 1e-6 {
                for k in base..base + DIRS {
                    hist[k] /= n;
                }
            }
        }
    }
    // 整体归一化交给调用方（`feature_of_bitmap` 可能要把多尺度拼接后再各自归一化）
    (hist, dens)
}

/// 位图 → 特征：**（非线性归一化）+ 骨架 + 定宽还原 +（多尺度）HOG + 墨迹密度**。
///
/// 模板侧与笔迹侧都走这一条（差别只在输入的图怎么来的），两侧特征可比。
pub fn feature_of_bitmap(img: &[u8], grid: usize) -> [u8; FEAT_DIM] {
    let img = if NLM { nlm(img, grid) } else { img.to_vec() };
    let img = img.as_slice();
    let bin = binarize(img, 60);
    let skeleton = thin(&bin, grid);
    let dt = chamfer_dt(&skeleton, grid);
    let mut out = [0u8; FEAT_DIM];
    let mut off = 0usize;
    for s in 0..N_SCALE {
        let g = blur(&soften(&dt, RADII[s]), grid);
        let (h, d) = hog_parts(&g, grid);
        write_block(&mut out[off..off + HOG_DIM], &h);
        off += HOG_DIM;
        if s == 0 {
            // 密度只取一份（与线宽无关），放在末尾
            write_block(&mut out[HOG_DIM * N_SCALE..], &d);
        }
    }
    out
}

/// 把一段浮点向量 L2 归一化后量化进 `dst`（不归一化时全零段保持全零）。
fn write_block(dst: &mut [u8], src: &[f32]) {
    let n = src.iter().map(|v| v * v).sum::<f32>().sqrt();
    if n <= 1e-6 {
        return;
    }
    for (o, &v) in dst.iter_mut().zip(src.iter()) {
        *o = ((v / n) * 255.0).round().clamp(0.0, 255.0) as u8;
    }
}

/// 笔迹直接取特征（栅格化 → `preprocess` 统一线宽 → HOG）。
pub fn feature_of_strokes(strokes: &[Vec<(f32, f32)>], grid: usize) -> [u8; FEAT_DIM] {
    feature_of_bitmap(&rasterize(strokes, grid), grid)
}

/// 字形模板库。
pub struct HwTemplates {
    chars: Vec<char>,
    freq: Vec<u8>,
    feats: Vec<[u8; FEAT_DIM]>,
    norms: Vec<f32>,
    grid: usize,
    /// 字频加成上限（见 [`FREQ_BONUS`]）。做成字段是为了能用 `diag_hweval`
    /// **扫参**：默认值以外的取值只在离线评测里用。
    freq_bonus: f32,
    /// 变形惩罚（离线扫参）：非恒等变形的得分要先扣掉这么多，压住"取 max 的偏置"。
    ///
    /// 取 max 天然偏向**方差大的错误模板**（变形越多，越容易碰巧撞上一个高分），
    /// 实测无惩罚时工整书写 top1 从 16.6% 掉到 13.6%。惩罚让"必须明显更像才算"。
    aug_penalty: f32,
}

impl HwTemplates {
    /// `chars`（字串）与 `bitmaps`（每字 `grid*grid` 字节灰度，行优先）必须一一对应。
    /// `freq_rank` 可选（长度不足按 0 处理）：0..=255，越大越常用，用于同分重排。
    pub fn new(chars: &str, bitmaps: &[u8], grid: usize, freq_rank: &[i32]) -> Option<Self> {
        if grid == 0 {
            return None;
        }
        let cs: Vec<char> = chars.chars().collect();
        if cs.is_empty() || bitmaps.len() != cs.len() * grid * grid {
            return None;
        }
        let per = grid * grid;
        let mut feats = Vec::with_capacity(cs.len());
        let mut norms = Vec::with_capacity(cs.len());
        for i in 0..cs.len() {
            // 模板必须走**与查询完全同一条** `feature_of_bitmap`（含 NLM + 骨架化 + 定宽还原 + HOG）：
            // Kotlin 送来的是字体渲染的实心字形，直接取 HOG 会与 3px 细笔迹的梯度分布完全不同
            // （真机"几乎识别不出"的根因）；而**只做 preprocess 不做 NLM** 同样是错的 ——
            // 查询侧做了非线性归一化、模板侧没做，等于两侧被两套不同的坐标映射扭曲，
            // 实测自匹配（同图当查询）只有 83% top1，改成同一条后应回到 ~100%。
            let f = feature_of_bitmap(&bitmaps[i * per..(i + 1) * per], grid);
            // 用**量化后**的向量算模长，与识别时的算法保持一致（否则相似度有偏）
            let n = f.iter().map(|&v| (v as f32) * (v as f32)).sum::<f32>().sqrt();
            feats.push(f);
            norms.push(n);
        }
        let freq = (0..cs.len())
            .map(|i| freq_rank.get(i).copied().unwrap_or(0).clamp(0, 255) as u8)
            .collect();
        Some(Self { chars: cs, freq, feats, norms, grid, freq_bonus: FREQ_BONUS, aug_penalty: AUG_PENALTY })
    }

    /// **模板侧增强**版构造（见 [`TEMPLATE_AUG`] 注释）。
    ///
    /// 每个字取 `augs` 多张仿射变体，分别走与查询**完全相同**的 `feature_of_bitmap`
    /// （含 NLM + 骨架化 + 定宽还原 + HOG），把得到的特征（已是 L2 归一化的方向向量）
    /// 在 float 域**平均**，再归一化量化成一张"鲁棒均值模板"。
    ///
    /// 效果：手写查询不必精确掰成印刷体，模板本身已铺成一团写法 ⇒ 潦草档 top1 明显提升。
    /// 代价：**只在模板构建时**（离线评测 / 设备启动缓存），识别路径 `recognize` 完全不变，
    /// 运行时零开销、零回归风险。
    ///
    /// ⚠️ 与 `new` 的唯一区别是"每个字多取几个变体再平均"，其余（滤波、量化、`norms`）完全一致，
    /// 因此 `new_augmented(..., &[&IDENTITY])` 应≈ `new`（仅量化取整的微小差异）。
    pub fn new_augmented(
        chars: &str, bitmaps: &[u8], grid: usize, freq_rank: &[i32],
        augs: &[&[f32; 6]],
    ) -> Option<Self> {
        if grid == 0 || augs.is_empty() {
            return None;
        }
        let cs: Vec<char> = chars.chars().collect();
        if cs.is_empty() || bitmaps.len() != cs.len() * grid * grid {
            return None;
        }
        let per = grid * grid;
        let mut feats = Vec::with_capacity(cs.len());
        let mut norms = Vec::with_capacity(cs.len());
        for i in 0..cs.len() {
            let base = &bitmaps[i * per..(i + 1) * per];
            // 平均各变体的特征方向（float，避免量化误差在多次平均里累积）
            let mut acc = [0f32; FEAT_DIM];
            for m in augs {
                let f = feature_of_bitmap(&warp_affine(base, grid, m), grid);
                for k in 0..FEAT_DIM {
                    acc[k] += f[k] as f32;
                }
            }
            // 归一化 + 量化（与 `new` 完全一致的后处理：量化后的向量 L2 模 = 255）
            let n = acc.iter().map(|v| v * v).sum::<f32>().sqrt();
            let mut out = [0u8; FEAT_DIM];
            if n > 1e-6 {
                for (o, &v) in out.iter_mut().zip(acc.iter()) {
                    *o = ((v / n) * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
            let nq = out.iter().map(|&v| (v as f32) * (v as f32)).sum::<f32>().sqrt();
            feats.push(out);
            norms.push(nq);
        }
        let freq = (0..cs.len())
            .map(|i| freq_rank.get(i).copied().unwrap_or(0).clamp(0, 255) as u8)
            .collect();
        Some(Self { chars: cs, freq, feats, norms, grid, freq_bonus: FREQ_BONUS, aug_penalty: AUG_PENALTY })
    }

    /// 由**已算好的特征**直接重建（跳过 NLM + 骨架化 + HOG 提取）。
    ///
    /// 用于**设备侧特征缓存**：模板增强后的特征（见 [`new_augmented`]）只算一次，
    /// 之后把 [`export_features`] 的字节落盘，重启时直接 `from_features` 热启动，
    /// 避免每次冷启动都重跑 7× 的特征提取（否则 3500 字会从 ~1.5s 涨到 ~9s）。
    ///
    /// `feats` 必须为 `chars × FEAT_DIM` 字节（即 [`export_features`] 的输出）。
    pub fn from_features(chars: &str, feats: &[u8], grid: usize, freq_rank: &[i32]) -> Option<Self> {
        if grid == 0 {
            return None;
        }
        let cs: Vec<char> = chars.chars().collect();
        if cs.is_empty() || feats.len() != cs.len() * FEAT_DIM {
            return None;
        }
        let mut feats_vec = Vec::with_capacity(cs.len());
        let mut norms = Vec::with_capacity(cs.len());
        for i in 0..cs.len() {
            let sl = &feats[i * FEAT_DIM..(i + 1) * FEAT_DIM];
            let mut arr = [0u8; FEAT_DIM];
            arr.copy_from_slice(sl);
            // 量化特征已是单位向量 ×255 ⇒ norm ≈ 255（与 `new`/`new_augmented` 一致）
            let n = arr.iter().map(|&v| (v as f32) * (v as f32)).sum::<f32>().sqrt();
            feats_vec.push(arr);
            norms.push(n);
        }
        let freq = (0..cs.len())
            .map(|i| freq_rank.get(i).copied().unwrap_or(0).clamp(0, 255) as u8)
            .collect();
        Some(Self { chars: cs, freq, feats: feats_vec, norms, grid, freq_bonus: FREQ_BONUS, aug_penalty: AUG_PENALTY })
    }

    /// 导出所有模板特征为扁平字节（`chars × FEAT_DIM`），供 [`from_features`] 热启动。
    pub fn export_features(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.chars.len() * FEAT_DIM);
        for f in &self.feats {
            out.extend_from_slice(f);
        }
        out
    }

    /// 改字频加成上限（仅离线调参用；线上用 [`FREQ_BONUS`] 默认值）。
    pub fn set_freq_bonus(&mut self, v: f32) {
        self.freq_bonus = v;
    }

    /// 改变形惩罚（仅离线调参用；线上用 [`AUG_PENALTY`] 默认值）。
    pub fn set_aug_penalty(&mut self, v: f32) {
        self.aug_penalty = v;
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    /// 模板库是否只包含 ASCII 数字/字母（NN 模型外的轻量字符侧通道）。
    pub fn is_ascii_only(&self) -> bool {
        !self.chars.is_empty() && self.chars.iter().all(|c| c.is_ascii())
    }

    /// 识别：按得分降序取前 `top_k` 个字。
    ///
    /// 笔迹先栅格化，再按 [`AUG_M`] 各变形一次；每个模板取**所有变形里的最高分**
    /// （见 `AUG_M` 注释：查询侧变形比"模板多变体"便宜两个数量级）。
    pub fn recognize(&self, strokes: &[Vec<(f32, f32)>], top_k: usize) -> Vec<char> {
        self.recognize_scored(strokes, top_k).into_iter().map(|(c, _)| c).collect()
    }

    /// 与 [`Self::recognize`] 同分，但保留相似度得分（cos*1000 + 字频加成），
    /// 供多引擎融合时判断模板命中是否可信（例如数字/字母模板侧通道）。
    pub fn recognize_scored(&self, strokes: &[Vec<(f32, f32)>], top_k: usize) -> Vec<(char, i32)> {
        if self.chars.is_empty() || top_k == 0 {
            return Vec::new();
        }
        let base = rasterize(strokes, self.grid);
        let mut best: Vec<i32> = vec![i32::MIN; self.chars.len()];
        for m in AUG_M {
            let q = feature_of_bitmap(&warp_affine(&base, self.grid, m), self.grid);
            self.score_into(&q, &mut best);
        }
        Self::rank_scored(best, top_k, &self.chars)
    }

    /// **位图直接识别**（评测/调试用）：跳过笔迹栅格化，输入即 `grid×grid` 灰度图，不形变。
    pub fn recognize_bitmap(&self, img: &[u8], top_k: usize) -> Vec<char> {
        if self.chars.is_empty() || top_k == 0 || img.len() != self.grid * self.grid {
            return Vec::new();
        }
        let mut best: Vec<i32> = vec![i32::MIN; self.chars.len()];
        let q = feature_of_bitmap(img, self.grid);
        self.score_into(&q, &mut best);
        Self::rank(best, top_k, &self.chars)
    }

    /// 同上，但按 [`AUG_M`] 做查询侧形变后取最高分（与 `recognize` 一致，供 A/B 评测）。
    pub fn recognize_bitmap_aug(&self, img: &[u8], top_k: usize) -> Vec<char> {
        self.recognize_bitmap_aug_penalty(img, top_k, self.aug_penalty)
    }

    /// 同上，指定变形惩罚（离线扫参用）。
    pub fn recognize_bitmap_aug_penalty(&self, img: &[u8], top_k: usize, penalty: f32) -> Vec<char> {
        if self.chars.is_empty() || top_k == 0 || img.len() != self.grid * self.grid {
            return Vec::new();
        }
        let mut best: Vec<i32> = vec![i32::MIN; self.chars.len()];
        for (k, m) in AUG_M.iter().enumerate() {
            let q = feature_of_bitmap(&warp_affine(img, self.grid, m), self.grid);
            // 恒等变形（第一个）不罚：工整书写时结果与"不形变"完全一致
            let p = if k == 0 { 0.0 } else { penalty };
            self.score_into_with_penalty(&q, &mut best, p);
        }
        Self::rank(best, top_k, &self.chars)
    }

    /// 用一个查询特征给所有模板打分，逐模板取历史最高分（多变形取 max）。
    fn score_into(&self, q: &[u8; FEAT_DIM], best: &mut [i32]) {
        self.score_into_with_penalty(q, best, 0.0)
    }

    /// 同上，另扣 `penalty`（变形惩罚，见 [`AUG_PENALTY`]）。
    fn score_into_with_penalty(&self, q: &[u8; FEAT_DIM], best: &mut [i32], penalty: f32) {
        let qn = q.iter().map(|&v| (v as f32) * (v as f32)).sum::<f32>().sqrt();
        if qn < 1e-6 {
            return;
        }
        for i in 0..self.chars.len() {
            if self.norms[i] < 1e-6 {
                continue;
            }
            let f = &self.feats[i];
            let mut dot = 0f32;
            for k in 0..FEAT_DIM {
                dot += (f[k] as f32) * (q[k] as f32);
            }
            let cos = dot / (self.norms[i] * qn);
            // 字频加成：量级 0..FREQ_BONUS 对应 0..0.22 的相似度，只在"形状接近"时起作用
            let bonus = (self.freq[i] as f32) / 255.0 * self.freq_bonus;
            let s = ((cos * 1000.0) + bonus - penalty) as i32;
            if s > best[i] {
                best[i] = s;
            }
        }
    }

    fn rank(best: Vec<i32>, top_k: usize, chars: &[char]) -> Vec<char> {
        Self::rank_scored(best, top_k, chars).into_iter().map(|(c, _)| c).collect()
    }

    fn rank_scored(best: Vec<i32>, top_k: usize, chars: &[char]) -> Vec<(char, i32)> {
        let mut scored: Vec<(i32, usize)> = best
            .into_iter()
            .enumerate()
            .filter(|(_, s)| *s != i32::MIN)
            .map(|(i, s)| (s, i))
            .collect();
        scored.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        scored
            .into_iter()
            .take(top_k)
            .map(|(s, i)| (chars[i], s))
            .collect()
    }
}

/// 把扁平点序列 `[x0,y0,x1,y1,...,-1,0,...]` 切成笔画集合。
///
/// `-1`（x 坐标）是 `HandwritingKeyboard` 的抬手标记（见该文件 `mSBPoint.add(-1); add(0)`）。
pub fn split_strokes(points: &[i32]) -> Vec<Vec<(f32, f32)>> {
    let mut out: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut cur: Vec<(f32, f32)> = Vec::new();
    let mut i = 0usize;
    while i + 1 < points.len() {
        let x = points[i];
        let y = points[i + 1];
        i += 2;
        if x < 0 {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        cur.push((x as f32, y as f32));
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strokes_of(polys: &[&[(f32, f32)]]) -> Vec<Vec<(f32, f32)>> {
        polys.iter().map(|p| p.to_vec()).collect()
    }

    const H: &[(f32, f32)] = &[(6.0, 24.0), (42.0, 24.0)];
    const V: &[(f32, f32)] = &[(24.0, 6.0), (24.0, 42.0)];

    /// 画一条**实心粗块**（模拟字体渲染的笔画）。
    fn solid_rect(grid: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> Vec<u8> {
        let mut img = vec![0u8; grid * grid];
        for y in y0..=y1 {
            for x in x0..=x1 {
                img[y * grid + x] = 255;
            }
        }
        img
    }

    fn three_templates() -> HwTemplates {
        let mut bm = Vec::new();
        bm.extend(rasterize(&strokes_of(&[H]), GRID));
        bm.extend(rasterize(&strokes_of(&[V]), GRID));
        bm.extend(rasterize(&strokes_of(&[H, V]), GRID));
        HwTemplates::new("一丨十", &bm, GRID, &[0, 0, 0]).unwrap()
    }

    /// **真机失效场景的回归测试**：模板是字体渲染的**实心粗笔画**，查询是 3px 细笔迹。
    ///
    /// 这正是用户报"手写几乎无法识别正确"的根因 —— 两侧线宽差 3~4 倍，
    /// HOG 作为边缘特征在"粗块内部全零"和"细线处处有梯度"之间不可比。
    /// `preprocess` 必须把它抹平：模板自带哪种线宽，查询都对得上。
    fn thick_templates() -> HwTemplates {
        // ⚠️ 模板必须**居中于 GRID/2**：查询经 `rasterize`→`normalize` 后中心落在 (GRID/2, GRID/2)，
        // 若模板用硬编码像素坐标（旧版按 GRID=48 写成中心 24）在 GRID≠48 时会整体错位一格，
        // 略歪的查询就会被「十」的竖笔抢走。这里用 GRID 相对坐标，与任意 GRID 对齐。
        let c = GRID / 2; // 中心
        let o = GRID / 8; // 长边的内缩（≈ 0.125·GRID）
        let long = GRID - o - 1; // 长边远端
        let th = 2; // 短边半宽（px）
        let mut bm = Vec::new();
        // 与细笔迹 same 位置，但笔画宽得多（实心块 vs ~3px 线）
        bm.extend(solid_rect(GRID, o, c - th, long, c + th)); // 粗横 ≈ 一
        bm.extend(solid_rect(GRID, c - th, o, c + th, long)); // 粗竖 ≈ 丨
        {
            let mut cross = solid_rect(GRID, o, c - th, long, c + th);
            for y in o..=long {
                for x in c - th..=c + th {
                    cross[y * GRID + x] = 255;
                }
            }
            bm.extend(cross); // 粗十字 ≈ 十
        }
        HwTemplates::new("一丨十", &bm, GRID, &[0, 0, 0]).unwrap()
    }

    #[test]
    fn thick_template_matches_thin_stroke() {
        let t = thick_templates();
        // 查询全部用细笔迹（rasterize 的默认线宽）
        let cases: [(&[(f32, f32)], char); 3] = [(H, '一'), (V, '丨'), (&[], '\0')];
        assert_eq!(t.recognize(&strokes_of(&[H]), 1), vec!['一']);
        assert_eq!(t.recognize(&strokes_of(&[V]), 1), vec!['丨']);
        assert_eq!(t.recognize(&strokes_of(&[H, V]), 1), vec!['十']);
        // 略歪的查询同样成立（真实手写不可能笔直）
        assert_eq!(t.recognize(&strokes_of(&[&[(7.0, 25.0), (41.0, 23.0)]]), 1), vec!['一']);
        let _ = cases;
    }

    #[test]
    fn preprocess_normalizes_stroke_width() {
        // 同一形态：一条 11px 粗的实心横 vs 一条细线栅格化 —— 预处理后墨量应当接近
        let thick = preprocess(&solid_rect(GRID, 6, 22, 42, 26), GRID);
        let thinline = preprocess(&rasterize(&strokes_of(&[H]), GRID), GRID);
        let ink = |v: &[u8]| v.iter().map(|&p| p as u32).sum::<u32>();
        let a = ink(&thick) as f32;
        let b = ink(&thinline) as f32;
        let ratio = a / b.max(1.0);
        assert!(ratio > 0.5 && ratio < 2.0, "线宽未归一化: thick={a} thin={b} ratio={ratio}");
    }

    #[test]
    fn thin_produces_skeleton() {
        // 粗实心块细化后，墨迹像素应明显少于原块（被压成了 1px 骨架）
        let raw = solid_rect(GRID, 6, 22, 42, 26);
        let sk = thin(&binarize(&raw, 60), GRID);
        let cnt = |v: &[u8]| v.iter().filter(|&&p| p > 0).count();
        assert!(cnt(&sk) < cnt(&raw), "细化应减少前景像素: {} -> {}", cnt(&raw), cnt(&sk));
        assert!(cnt(&sk) > 0, "骨架不应为空");
    }

    #[test]
    fn rasterize_produces_ink() {
        let img = rasterize(&strokes_of(&[H]), GRID);
        assert_eq!(img.len(), GRID * GRID);
        let ink = img.iter().filter(|&&v| v > 40).count();
        assert!(ink > 20, "横线应留下足够墨迹，实际 {ink}");
        let f = hog(&img, GRID);
        assert!(f.iter().any(|&v| v > 0), "HOG 不应全零");
    }

    #[test]
    fn normalize_keeps_aspect() {
        // 一条很扁的横线：归一化后应仍是"扁的"（不拉伸成方块）
        let g = normalize(&strokes_of(&[&[(0.0, 100.0), (200.0, 100.0)]]), GRID);
        let xs: Vec<f32> = g[0].iter().map(|p| p.0).collect();
        let ys: Vec<f32> = g[0].iter().map(|p| p.1).collect();
        let w = xs[1] - xs[0];
        let h = (ys[0] - ys[1]).abs();
        assert!(w > h * 10.0, "长宽比应保留: w={w} h={h}");
        // 且居中
        assert!((xs[0] + xs[1]) / 2.0 - GRID as f32 / 2.0 < 1.0);
    }

    #[test]
    fn recognize_picks_matching_shape() {
        let t = three_templates();
        assert_eq!(t.len(), 3);
        // 略歪的横线 → 首选「一」
        let q = strokes_of(&[&[(7.0, 25.0), (41.0, 23.0)]]);
        assert_eq!(t.recognize(&q, 1), vec!['一']);
        // 略歪的竖线 → 首选「丨」
        let q2 = strokes_of(&[&[(25.0, 7.0), (23.0, 41.0)]]);
        assert_eq!(t.recognize(&q2, 1), vec!['丨']);
        // 十字 → 首选「十」
        let q3 = strokes_of(&[&[(6.0, 25.0), (43.0, 23.0)], &[(25.0, 6.0), (23.0, 43.0)]]);
        assert_eq!(t.recognize(&q3, 1), vec!['十']);
    }

    /// 真机最常见的失效形态：**整体写歪 + 长宽比不对**。NLM 之前这个用例会翻车。
    #[test]
    fn deformed_query_still_matches() {
        let t = three_templates();
        let q = strokes_of(&[&[(6.0, 25.0), (43.0, 23.0)], &[(25.0, 6.0), (23.0, 43.0)]]);
        let img = rasterize(&q, GRID);
        // 横向错切 + 压扁：手写里非常常见
        let sheared = warp_affine(&img, GRID, &[1.0, 0.14, 0.0, 0.0, 0.85, 0.0]);
        assert_eq!(t.recognize_bitmap_aug(&sheared, 1), vec!['十']);
        // 反向错切同样要认得
        let sheared2 = warp_affine(&img, GRID, &[1.0, -0.14, 0.0, 0.0, 1.15, 0.0]);
        assert_eq!(t.recognize_bitmap_aug(&sheared2, 1), vec!['十']);
    }

    /// NLM 的防失控断言。
    ///
    /// ⚠️ 注意"糊满"这件事要**在骨架化之后**看：NLM 会把只有一条横的「一」纵向拉成
    /// 一条粗带子（墨量涨十几倍），但 `preprocess` 的骨架化随即把它压回 1px 线，
    /// 所以真正喂给 HOG 的墨量应当是同量级的。直接拿 NLM 的输出查墨量会误报。
    #[test]
    fn nlm_keeps_ink_after_skeleton() {
        let thin = rasterize(&strokes_of(&[H]), GRID);
        let ink = |v: &[u8]| v.iter().map(|&p| p as u32).sum::<u32>();
        let a = ink(&preprocess(&thin, GRID)) as f32;
        let b = ink(&preprocess(&nlm(&thin, GRID), GRID)) as f32;
        let ratio = b / a.max(1.0);
        assert!(ratio > 0.3 && ratio < 3.0, "NLM 后墨量失衡: {a} -> {b} (ratio={ratio})");
    }

    /// 极端长宽比（手写里很常见：字写得又扁又歪）不应翻车。
    #[test]
    fn nlm_handles_extreme_aspect() {
        let t = three_templates();
        let img = rasterize(&strokes_of(&[H]), GRID);
        let flat = warp_affine(&img, GRID, &[1.25, 0.10, 0.0, 0.0, 0.55, 0.0]);
        assert_eq!(t.recognize_bitmap_aug(&flat, 1), vec!['一']);
        let tall = warp_affine(&rasterize(&strokes_of(&[V]), GRID), GRID, &[0.55, 0.0, 0.0, 0.10, 1.25, 0.0]);
        assert_eq!(t.recognize_bitmap_aug(&tall, 1), vec!['丨']);
    }

    #[test]
    fn empty_query_returns_empty() {
        let t = three_templates();
        assert!(t.recognize(&[], 5).is_empty());
    }

    #[test]
    fn split_strokes_handles_penup() {
        // [10,10, 20,20, -1,0, 30,30] → 两笔
        let s = split_strokes(&[10, 10, 20, 20, -1, 0, 30, 30]);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0], vec![(10.0, 10.0), (20.0, 20.0)]);
        assert_eq!(s[1], vec![(30.0, 30.0)]);
    }

    #[test]
    fn rejects_bad_payload() {
        assert!(HwTemplates::new("一", &vec![0u8; 10], GRID, &[]).is_none());
        assert!(HwTemplates::new("", &[], GRID, &[]).is_none());
    }

    /// **特征缓存往返**：`new_augmented` → `export_features` → `from_features` 必须给出
    /// 与原始模板**完全一致**的识别结果。这是设备侧"算一次增强特征、之后热启动"的正确性保证。
    #[test]
    fn feature_cache_roundtrip() {
        let c = GRID / 2;
        let o = GRID / 8;
        let long = GRID - o - 1;
        let th = 2;
        let mut bm = Vec::new();
        bm.extend(solid_rect(GRID, o, c - th, long, c + th)); // 一
        bm.extend(solid_rect(GRID, c - th, o, c + th, long)); // 丨
        {
            let mut cross = solid_rect(GRID, o, c - th, long, c + th);
            for y in o..=long {
                for x in c - th..=c + th {
                    cross[y * GRID + x] = 255;
                }
            }
            bm.extend(cross); // 十
        }
        let augs: Vec<&[f32; 6]> = TEMPLATE_AUG.iter().collect();
        let t = HwTemplates::new_augmented("一丨十", &bm, GRID, &[0, 0, 0], &augs).unwrap();
        let bytes = t.export_features();
        assert_eq!(bytes.len(), 3 * FEAT_DIM, "导出长度应为 chars×FEAT_DIM");
        let t2 = HwTemplates::from_features("一丨十", &bytes, GRID, &[0, 0, 0]).unwrap();
        for q in [
            strokes_of(&[H]),
            strokes_of(&[V]),
            strokes_of(&[H, V]),
            strokes_of(&[&[(7.0, 25.0), (41.0, 23.0)]]),
        ] {
            assert_eq!(
                t.recognize(&q, 3),
                t2.recognize(&q, 3),
                "模板增强特征缓存往返后识别结果必须一致"
            );
        }
    }
}
