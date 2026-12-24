//! 英数 / 符号手写识别（纯本地字体模板，不依赖额外模型文件）。
//!
//! 中文 NN 模型只训练了 3755 个汉字，写数字「7」只会返回「厂」这类形近字。
//! 这里补充一个轻量的字形模板匹配器：把笔迹栅格化到 64×64 → 高斯模糊 →
//! 4×4 均值下采样成 16×16 → 去均值并 L2 归一化，然后与 `models/hw_ascii.bin`
//! 里的本机字体模板（0-9、A-Z、a-z、常用符号与中文标点）做余弦匹配。
//!
//! 模板由 `_hw_ascii_gen.py` 离线生成（只使用 Windows 自带字体），
//! 通过 `include_bytes!` 编进可执行文件，运行时不读磁盘。

use std::sync::OnceLock;

use super::handwriting::{rasterize, warp_affine};

const G: usize = 64;
const S: usize = 16;
const CELL: usize = G / S;
const FEAT_N: usize = S * S;
const SCALE: f32 = 256.0;

const TEMPLATE_BYTES: &[u8] = include_bytes!("../../models/hw_ascii.bin");

/// 与 `_hw_ascii_gen.py` 的 `CHARS` 顺序严格一致（模板标签是这里的下标）。
pub const CHARS: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz.,!?:;'\"()-_+=/*%#@&<>[]{}~^\\|，。？！、；：（）《》【】“”…—";

/// 查询侧小幅形变（手写常见的歪斜 / 倾斜），与模板侧 ±4° 共同覆盖书写差异。
const QUERY_M: &[[f32; 6]] = &[
    [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
    [0.9962, 0.0872, 0.0, -0.0872, 0.9962, 0.0],
    [0.9962, -0.0872, 0.0, 0.0872, 0.9962, 0.0],
    [1.0, 0.08, 0.0, 0.0, 1.0, 0.0],
    [1.0, -0.08, 0.0, 0.0, 1.0, 0.0],
];

/// 一维高斯核（σ=1.0，7 tap，与生成脚本一致）。
const KERNEL: [f32; 7] = [
    0.004433, 0.054006, 0.242036, 0.398942, 0.242036, 0.054006, 0.004433,
];

/// 数字排序加成：0/O、1/l、9/q 这类形近字符并存时，优先把数字放前面。
const DIGIT_BONUS: f32 = 0.03;

pub struct HwAscii {
    chars: Vec<char>,
    /// 模板数 × FEAT_N，i8 量化（值 = round(v * SCALE)）。
    feats: Vec<i8>,
    /// 每个量化模板的逆范数（把余弦换算回 [-1,1]）。
    inv_norm: Vec<f32>,
}

impl HwAscii {
    /// 进程级单例：首次识别时解析内嵌模板，之后复用。
    pub fn embedded() -> Option<&'static HwAscii> {
        static INS: OnceLock<Option<HwAscii>> = OnceLock::new();
        INS.get_or_init(|| HwAscii::parse(TEMPLATE_BYTES))
            .as_ref()
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 12 || &bytes[..8] != b"DADAAS01" {
            return None;
        }
        let n = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
        let chars: Vec<char> = CHARS.chars().collect();
        let header = 12 + n;
        let need = header.checked_add(n.checked_mul(FEAT_N)?)?;
        if bytes.len() < need || n == 0 {
            return None;
        }
        let mut labels = Vec::with_capacity(n);
        for &b in &bytes[12..header] {
            let idx = b as usize;
            if idx >= chars.len() {
                return None;
            }
            labels.push(chars[idx]);
        }
        let raw = &bytes[header..need];
        let feats: Vec<i8> = raw.iter().map(|&b| b as i8).collect();
        let mut inv_norm = Vec::with_capacity(n);
        for t in 0..n {
            let row = &feats[t * FEAT_N..(t + 1) * FEAT_N];
            let mut sum = 0f32;
            for &v in row {
                let f = v as f32 / SCALE;
                sum += f * f;
            }
            let norm = sum.sqrt();
            inv_norm.push(if norm > 1e-6 { 1.0 / norm } else { 0.0 });
        }
        Some(Self {
            chars: labels,
            feats,
            inv_norm,
        })
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    /// 返回按相似度降序排列的 `(字符, 余弦相似度)`，同一字符只保留最高分。
    pub fn recognize(&self, strokes: &[Vec<(f32, f32)>], top_k: usize) -> Vec<(char, f32)> {
        if self.chars.is_empty() || top_k == 0 {
            return Vec::new();
        }
        let base = rasterize(strokes, G);
        let mut best: Vec<f32> = vec![f32::MIN; self.chars.len()];
        let n = self.chars.len();
        let mut q = vec![0f32; FEAT_N];
        for (mi, m) in QUERY_M.iter().enumerate() {
            let img = if mi == 0 {
                base.clone()
            } else {
                warp_affine(&base, G, m)
            };
            if !descriptor(&img, &mut q) {
                continue;
            }
            // 归一化后的 q 与模板做点积
            for t in 0..n {
                let inv = self.inv_norm[t];
                if inv <= 0.0 {
                    continue;
                }
                let row = &self.feats[t * FEAT_N..(t + 1) * FEAT_N];
                let mut dot = 0f32;
                for k in 0..FEAT_N {
                    dot += (row[k] as f32) * q[k];
                }
                let cos = dot * inv / SCALE;
                if cos > best[t] {
                    best[t] = cos;
                }
            }
        }
        // 同一字符在模板库里有多个字体/多姿态，取最高分
        let mut per_char: Vec<Option<f32>> = vec![None; CHARS.chars().count()];
        let chars: Vec<char> = CHARS.chars().collect();
        for (t, &ch) in self.chars.iter().enumerate() {
            if best[t] == f32::MIN {
                continue;
            }
            if let Some(ci) = chars.iter().position(|&c| c == ch) {
                per_char[ci] = Some(per_char[ci].map_or(best[t], |v: f32| v.max(best[t])));
            }
        }
        let mut ranked: Vec<(char, f32)> = per_char
            .into_iter()
            .zip(chars.iter())
            .filter_map(|(s, &c)| s.map(|v| (c, v)))
            .collect();
        for (ch, score) in ranked.iter_mut() {
            if ch.is_ascii_digit() {
                *score += DIGIT_BONUS;
            }
        }
        ranked.sort_unstable_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        ranked.truncate(top_k);
        ranked
    }
}

/// 64×64 灰度 → 可分离高斯模糊 → 4×4 均值池化到 16×16 → 去均值 + L2 归一化。
fn descriptor(img: &[u8], out: &mut [f32]) -> bool {
    let mut tmp = [0f32; G * G];
    // 横向卷积
    for y in 0..G {
        for x in 0..G {
            let mut acc = 0f32;
            for (k, &w) in KERNEL.iter().enumerate() {
                let sx = x as isize + k as isize - 3;
                if sx >= 0 && sx < G as isize {
                    acc += w * img[y * G + sx as usize] as f32;
                }
            }
            tmp[y * G + x] = acc;
        }
    }
    let mut blurred = [0f32; G * G];
    // 纵向卷积
    for y in 0..G {
        for x in 0..G {
            let mut acc = 0f32;
            for (k, &w) in KERNEL.iter().enumerate() {
                let sy = y as isize + k as isize - 3;
                if sy >= 0 && sy < G as isize {
                    acc += w * tmp[sy as usize * G + x];
                }
            }
            blurred[y * G + x] = acc;
        }
    }
    let mut mean = 0f32;
    for sy in 0..S {
        for sx in 0..S {
            let mut acc = 0f32;
            for dy in 0..CELL {
                for dx in 0..CELL {
                    acc += blurred[(sy * CELL + dy) * G + sx * CELL + dx];
                }
            }
            let v = acc / (CELL * CELL) as f32;
            out[sy * S + sx] = v;
            mean += v;
        }
    }
    mean /= FEAT_N as f32;
    let mut norm = 0f32;
    for v in out.iter_mut() {
        *v -= mean;
        norm += *v * *v;
    }
    let norm = norm.sqrt();
    if norm < 1e-6 {
        return false;
    }
    for v in out.iter_mut() {
        *v /= norm;
    }
    true
}