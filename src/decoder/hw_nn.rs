//! 手写识别神经网络（MobileNetV2，weight-only INT8）。
//!
//! 权重来源：HuggingFace `Ismantic/Handwritten`（**Apache-2.0**），由 `_hw_pt_export.py`
//! 从 `best.pt` 折叠 `BN`、按 **per-output-channel 对称量化**成 int8 后导出。
//!
//! bin 布局（按层顺序）：`int8 权重(count 字节, 4 字节对齐)` → `scale(f32×O)` → `bias(f32×O)`。
//! 前向：`y[o] = scale[o] · Σ w_q[o,i]·x[i] + b[o]`，ReLU6 激活；
//! 残差 skip 由 JSON 的 `blk`/`res` 描述（同一 `blk` 的首层记录块输入，`res` 层输出与之相加）。
//!
//! **为什么要它**：旧的字形模板匹配（HOG+弹性网格）在合成评测里工整/潦草 top1 是
//! 74.4% / 62.9%，潦草档每 3 个字错 1 个 —— 那是模板匹配路线的天花板。本模型在
//! 同口径（印刷体渲染，比训练集更苛刻）实测 top1 黑体 93.5% / 楷体 100%，是**质变**。
//! 未命中的生僻字仍由旧模板匹配兜底（`HandWriting` 侧按需回退）。

use serde::Deserialize;

use super::handwriting::rasterize;

/// 模型输入边长（与 `normalize.py` 的 `CANVAS_SIZE` 一致）。
pub const GRID: usize = 64;
/// 内容缩放边长（长边对齐 56，四周留 4px 白边）。
const CONTENT: usize = 56;
/// 渲染笔迹用的高分辨率画布（再下采样到 GRID，等效反走样）。
const HI: usize = 96;

#[derive(Deserialize)]
struct ModelJson {
    #[allow(dead_code)]
    num_classes: usize,
    layers: Vec<LayerJson>,
}

#[derive(Deserialize)]
struct LayerJson {
    op: String,
    w: Vec<usize>,
    #[serde(default = "one")]
    s: usize,
    #[serde(default)]
    p: usize,
    #[serde(default)]
    act: String,
    wo: usize,
    #[serde(default)]
    wso: usize,
    bo: usize,
    #[serde(default)]
    blk: Option<i32>,
    #[serde(default)]
    res: bool,
}

fn one() -> usize {
    1
}

#[derive(Deserialize)]
struct CharsetJson {
    char_to_idx: std::collections::HashMap<String, usize>,
}

enum Op {
    Conv {
        o: usize,
        c: usize,
        kh: usize,
        kw: usize,
        s: usize,
        p: usize,
        act: bool,
        wo: usize,
        wso: usize,
        bo: usize,
        blk: Option<i32>,
        res: bool,
    },
    Linear {
        o: usize,
        c: usize,
        wo: usize,
        wso: usize,
        bo: usize,
    },
}

/// 一个可识别的手写网络。
pub struct HwNet {
    ops: Vec<Op>,
    blob: Vec<u8>,
    chars: Vec<char>,
}

fn f32_at(b: &[u8], i: usize) -> f32 {
    f32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

fn read_f32(b: &[u8], n: usize) -> Vec<f32> {
    (0..n).map(|i| f32_at(b, i * 4)).collect()
}

impl HwNet {
    /// 从模型 JSON（结构）、权重 bin、以及 charset.json 构造。
    /// 任一环节不合法返回 `None`（调用方回退旧模板匹配）。
    pub fn new(model_json: &str, blob: Vec<u8>, charset_json: &str) -> Option<Self> {
        let m: ModelJson = serde_json::from_str(model_json).ok()?;
        let cs: CharsetJson = serde_json::from_str(charset_json).ok()?;
        let n = cs.char_to_idx.values().copied().max().map(|v| v + 1).unwrap_or(0);
        if n == 0 || n != m.num_classes {
            log::warn!("[HwNN] charset 类别数 {n} 与模型 {} 不一致", m.num_classes);
            return None;
        }
        let mut chars = vec!['?'; n];
        for (ch, &i) in cs.char_to_idx.iter() {
            if let Some(c) = ch.chars().next() {
                chars[i] = c;
            }
        }
        let mut ops = Vec::with_capacity(m.layers.len());
        for l in &m.layers {
            let end = l.w.iter().product::<usize>();
            if l.wo + end > blob.len() || l.bo + l.w[0] * 4 > blob.len() {
                log::warn!("[HwNN] 层权重越界，模型文件可能损坏");
                return None;
            }
            let o = l.w[0];
            match l.op.as_str() {
                "linear" => ops.push(Op::Linear {
                    o,
                    c: l.w[1],
                    wo: l.wo,
                    wso: l.wso,
                    bo: l.bo,
                }),
                _ => ops.push(Op::Conv {
                    o,
                    c: l.w[1],
                    kh: l.w[2],
                    kw: l.w[3],
                    s: l.s,
                    p: l.p,
                    act: l.act == "relu6",
                    wo: l.wo,
                    wso: l.wso,
                    bo: l.bo,
                    blk: l.blk,
                    res: l.res,
                }),
            }
        }
        log::info!(
            "[HwNN] 模型就绪: {} 层, {} 类, {} 字节",
            ops.len(),
            n,
            blob.len()
        );
        Some(Self { ops, blob, chars })
    }

    /// 笔迹 → 64×64 归一化灰度（前景=1，背景=0），与 `normalize.py` 口径一致。
    pub fn preprocess(&self, strokes: &[Vec<(f32, f32)>]) -> Vec<f32> {
        let img = rasterize(strokes, HI);
        let (mut x0, mut y0, mut x1, mut y1) = (HI, HI, 0usize, 0usize);
        let mut any = false;
        for y in 0..HI {
            for x in 0..HI {
                if img[y * HI + x] > 8 {
                    any = true;
                    if x < x0 {
                        x0 = x;
                    }
                    if y < y0 {
                        y0 = y;
                    }
                    if x > x1 {
                        x1 = x;
                    }
                    if y > y1 {
                        y1 = y;
                    }
                }
            }
        }
        if !any {
            return vec![0.0; GRID * GRID];
        }
        let (bw, bh) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32);
        let s = CONTENT as f32 / bw.max(bh);
        let nw = ((bw * s).round() as usize).clamp(1, GRID);
        let nh = ((bh * s).round() as usize).clamp(1, GRID);
        let (ox, oy) = ((GRID - nw) / 2, (GRID - nh) / 2);
        let mut out = vec![0f32; GRID * GRID];
        for y in 0..nh {
            for x in 0..nw {
                let sx = x0 as f32 + (x as f32 + 0.5) / s - 0.5;
                let sy = y0 as f32 + (y as f32 + 0.5) / s - 0.5;
                let v = bilinear(&img, HI, sx, sy);
                out[(oy + y) * GRID + ox + x] = (v / 255.0).clamp(0.0, 1.0);
            }
        }
        out
    }

    /// 完整前向：输入 (1,64,64) → logits[num_classes]。
    pub fn forward(&self, input: &[f32]) -> Vec<f32> {
        self.forward_impl(input, None)
    }

    /// 诊断用：额外返回每层输出的形状与数值范围（定位"输出与输入无关"这类故障）。
    pub fn forward_trace(&self, input: &[f32]) -> (Vec<f32>, Vec<String>) {
        let mut t = Vec::new();
        let out = self.forward_impl(input, Some(&mut t));
        (out, t)
    }

    fn forward_impl(&self, input: &[f32], mut trace: Option<&mut Vec<String>>) -> Vec<f32> {
        let mut x = input.to_vec();
        let (mut h, mut w) = (GRID, GRID);
        let mut cur_c = 1usize; // 当前特征图的通道数（灰度输入 = 1）
        let mut cur_blk: Option<i32> = None;
        let mut saved: Vec<f32> = Vec::new();
        let mut li = 0usize;
        if let Some(t) = trace.as_mut() {
            let mn = input.iter().copied().fold(f32::INFINITY, f32::min);
            let mx = input.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let mean = input.iter().sum::<f32>() / input.len().max(1) as f32;
            t.push(format!("input min={mn:.4} max={mx:.4} mean={mean:.4}"));
        }
        for op in &self.ops {
            match op {
                Op::Conv {
                    o,
                    c,
                    kh,
                    kw,
                    s,
                    p,
                    act,
                    wo,
                    wso,
                    bo,
                    blk,
                    res,
                } => {
                    if *blk != cur_blk {
                        cur_blk = *blk;
                        saved = x.clone();
                    }
                    let (out, oh, ow) = self.conv(
                        &x, cur_c, h, w, *o, *c, *kh, *kw, *s, *p, *wo, *wso, *bo, *act,
                    );
                    cur_c = *o;
                    h = oh;
                    w = ow;
                    x = out;
                    if *res {
                        for (v, s0) in x.iter_mut().zip(saved.iter()) {
                            *v += *s0;
                        }
                    }
                }
                Op::Linear { o, c, wo, wso, bo } => {
                    // GAP：(C,H,W) → (C,)
                    let mut v = vec![0f32; *c];
                    let hw = (h * w) as f32;
                    for ci in 0..*c {
                        let mut acc = 0f32;
                        for i in 0..h * w {
                            acc += x[ci * h * w + i];
                        }
                        v[ci] = acc / hw;
                    }
                    let q = &self.blob[*wo..*wo + o * c];
                    let sc = read_f32(&self.blob[*wso..], *o);
                    let bias = read_f32(&self.blob[*bo..], *o);
                    let mut out = vec![0f32; *o];
                    for oi in 0..*o {
                        let qs = &q[oi * c..oi * c + c];
                        let mut acc = 0f32;
                        for ci in 0..*c {
                            acc += (qs[ci] as i8) as f32 * v[ci];
                        }
                        out[oi] = acc * sc[oi] + bias[oi];
                    }
                    x = out;
                    h = 1;
                    w = 1;
                }
            }
            if let Some(t) = trace.as_mut() {
                if li < 3 || li + 2 >= self.ops.len() {
                    let mn = x.iter().copied().fold(f32::INFINITY, f32::min);
                    let mx = x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                    let mean = x.iter().sum::<f32>() / x.len().max(1) as f32;
                    t.push(format!(
                        "L{li} out=({h},{w}) len={} min={mn:.4} max={mx:.4} mean={mean:.4}",
                        x.len()
                    ));
                }
                li += 1;
            }
        }
        x
    }

    /// 卷积/深度卷积。
    ///
    /// `cin` 是**实际输入通道数**，`c` 是权重 shape[1]（分组卷积时为 1）。
    /// 两者必须分开：深度卷积的权重是 `[O,1,kh,kw]`，若直接拿 `c` 当输入通道数，
    /// 就只会读第 0 个输入通道 —— 症状是"所有输入得到同一个输出"（前向等于失效）。
    #[allow(clippy::too_many_arguments)]
    fn conv(
        &self,
        x: &[f32],
        cin: usize,
        h: usize,
        w: usize,
        o: usize,
        c: usize,
        kh: usize,
        kw: usize,
        s: usize,
        p: usize,
        wo: usize,
        wso: usize,
        bo: usize,
        act: bool,
    ) -> (Vec<f32>, usize, usize) {
        let oh = (h + 2 * p - kh) / s + 1;
        let ow = (w + 2 * p - kw) / s + 1;
        let nk = c * kh * kw;
        let q = &self.blob[wo..wo + o * nk];
        let sc = read_f32(&self.blob[wso..], o);
        let bias = read_f32(&self.blob[bo..], o);
        let mut out = vec![0f32; o * oh * ow];
        let depthwise = c == 1 && o == cin;
        let citer = if depthwise { 1 } else { cin };
        for oi in 0..o {
            let qs = &q[oi * nk..oi * nk + nk];
            let scale = sc[oi];
            let b = bias[oi];
            let oout = &mut out[oi * oh * ow..(oi + 1) * oh * ow];
            for yy in 0..oh {
                let iy0 = yy * s;
                for xx in 0..ow {
                    let ix0 = xx * s;
                    let mut acc = 0f32;
                    for ci in 0..citer {
                        // 深度卷积：第 oi 个输出通道只吃第 oi 个输入通道，权重组恒为 0。
                        let xc = if depthwise { oi } else { ci };
                        let xbase = xc * h * w;
                        let qbase = if depthwise { 0 } else { ci * kh * kw };
                        for ky in 0..kh {
                            let iy = iy0 + ky;
                            if iy < p {
                                continue;
                            }
                            let y0 = iy - p;
                            if y0 >= h {
                                continue;
                            }
                            let xrow = xbase + y0 * w;
                            let qrow = qbase + ky * kw;
                            for kx in 0..kw {
                                let ix = ix0 + kx;
                                if ix < p {
                                    continue;
                                }
                                let x0 = ix - p;
                                if x0 >= w {
                                    continue;
                                }
                                // 注意：权重是 **有符号** int8，必须先 `as i8` 再转 f32。
                                // 直接 `u8 as f32` 会把 -128..127 当成 0..255 的正数，
                                // 症状是**所有输入得到完全相同的输出**（前向等于失效）。
                                acc += (qs[qrow + kx] as i8) as f32 * x[xrow + x0];
                            }
                        }
                    }
                    let mut v = acc * scale + b;
                    if act {
                        v = v.clamp(0.0, 6.0);
                    }
                    oout[yy * ow + xx] = v;
                }
            }
        }
        (out, oh, ow)
    }

    /// 识别：返回 top-k 字符（按得分降序）。
    pub fn recognize(&self, strokes: &[Vec<(f32, f32)>], top_k: usize) -> Vec<char> {
        self.recognize_scored(strokes, top_k)
            .into_iter()
            .map(|(c, _)| c)
            .collect()
    }

    /// 与 [`recognize`](Self::recognize) 相同，但同时返回原始 logits（供组合英数结果时观察置信度）。
    pub fn recognize_scored(&self, strokes: &[Vec<(f32, f32)>], top_k: usize) -> Vec<(char, f32)> {
        let input = self.preprocess(strokes);
        let logits = self.forward(&input);
        let mut idx: Vec<usize> = (0..logits.len()).collect();
        let k = top_k.clamp(1, logits.len());
        idx.select_nth_unstable_by(k - 1, |&a, &b| {
            logits[b].partial_cmp(&logits[a]).unwrap_or(std::cmp::Ordering::Equal)
        });
        idx.truncate(k);
        idx.sort_unstable_by(|&a, &b| {
            logits[b].partial_cmp(&logits[a]).unwrap_or(std::cmp::Ordering::Equal)
        });
        idx.into_iter().map(|i| (self.chars[i], logits[i])).collect()
    }

    pub fn num_classes(&self) -> usize {
        self.chars.len()
    }

    /// 类别下标 → 字符（供离线诊断/UI 展示）。
    pub fn char_at(&self, i: usize) -> char {
        self.chars.get(i).copied().unwrap_or('?')
    }
}

fn bilinear(img: &[u8], grid: usize, x: f32, y: f32) -> f32 {
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = x - x0;
    let fy = y - y0;
    let mut acc = 0f32;
    for (dx, dy, wgt) in [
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
        acc += img[py as usize * grid + px as usize] as f32 * wgt;
    }
    acc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load() -> Option<HwNet> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("models");
        let json = std::fs::read_to_string(dir.join("hw_mbv2_int8.json")).ok()?;
        let blob = std::fs::read(dir.join("hw_mbv2_int8.bin")).ok()?;
        let cs = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("models/handwritten-ncnn/charset.json"),
        )
        .ok()?;
        HwNet::new(&json, blob, &cs)
    }

    /// 用最简单的"横"笔迹检查前向能跑通且输出维度正确。
    #[test]
    fn forward_runs_and_outputs_classes() {
        let Some(net) = load() else {
            eprintln!("模型文件缺失，跳过");
            return;
        };
        assert_eq!(net.num_classes(), 3755);
        let strokes = vec![vec![(0.2f32, 0.5f32), (0.8f32, 0.5f32)]];
        let logits = net.forward(&net.preprocess(&strokes));
        assert_eq!(logits.len(), 3755);
        assert!(logits.iter().all(|v| v.is_finite()), "出现 NaN/Inf");
        let r = net.recognize(&strokes, 5);
        assert_eq!(r.len(), 5);
        // 横笔迹最像的应当是「一」（charset 含该字）
        assert_eq!(r[0], '一', "横笔迹首选应为「一」，实际 {:?}", r);
    }

    /// 空白输入不应 panic。
    #[test]
    fn empty_strokes_safe() {
        let Some(net) = load() else { return };
        let logits = net.forward(&net.preprocess(&[]));
        assert_eq!(logits.len(), 3755);
    }
}
