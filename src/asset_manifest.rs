//! 【v385】安装资源清单校验（manifest）+ 安装版本标记。
//!
//! 词库（`data/decoder/*`）和手写/模型（`models/*`）是随安装包一起落盘的静态资源，
//! 被病毒、下载中断、增量覆盖不完整破坏时，引擎往往只是「候选变少」「手写失灵」
//! 之类的软故障，日志里什么也看不出来。这里在安装包里放一份 `data/manifest.txt`
//! （每行 `<md5>  <相对安装目录的路径>`），引擎启动时对一遍：
//!   · 缺文件 / 哈希对不上 → 明确写日志，一眼看出是哪份资源坏了；
//!   · 版本标记 `data/install_version.txt`（打包时间戳）顺带读出来进日志。
//!
//! 不引第三方 md5 依赖（ime-core 要交叉编译安卓/Linux，少一个 crate 少一份风险），
//! 自带一份标准 MD5 实现，下面有 RFC 1321 测试向量兜底。

use std::path::Path;

/// 安装资源清单文件名（相对安装目录）。
pub const MANIFEST_NAME: &str = "data/manifest.txt";
/// 安装版本标记文件名（相对安装目录）。
pub const INSTALL_VERSION_NAME: &str = "data/install_version.txt";

/// 标准 MD5（RFC 1321），返回 32 位小写十六进制串。
pub fn md5_hex(data: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6,
        10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    let (mut a0, mut b0, mut c0, mut d0) =
        (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    // 补位：0x80 + 0x00… 到 56 mod 64，再接 64 位小端原始比特长度
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut m = [0u32; 16];
        for (i, w) in m.iter_mut().enumerate() {
            *w = u32::from_le_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | (!b & d), i),
                16..=31 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let tmp = d;
            d = c;
            c = b;
            let sum = a
                .wrapping_add(f)
                .wrapping_add(K[i])
                .wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = tmp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = String::with_capacity(32);
    for word in [a0, b0, c0, d0] {
        for byte in word.to_le_bytes() {
            out.push_str(&format!("{byte:02x}"));
        }
    }
    out
}

/// 清单校验结果。
#[derive(Debug, Default, Clone)]
pub struct ManifestReport {
    /// 清单里登记的条目数
    pub total: usize,
    /// 校验通过数
    pub ok: usize,
    /// 文件缺失（相对路径）
    pub missing: Vec<String>,
    /// 哈希不一致（相对路径）
    pub mismatch: Vec<String>,
    /// 解析失败/格式不对的行数
    pub bad_lines: usize,
}

impl ManifestReport {
    pub fn is_clean(&self) -> bool {
        self.missing.is_empty() && self.mismatch.is_empty() && self.bad_lines == 0
    }
    /// 一行摘要（写日志用）
    pub fn summary(&self) -> String {
        format!(
            "manifest verify: ok {}/{} missing={} mismatch={} bad_lines={}",
            self.ok,
            self.total,
            self.missing.len(),
            self.mismatch.len(),
            self.bad_lines
        )
    }
}

/// 读 `root/<manifest_rel>`，逐条校验 `root/<relpath>` 的 md5。
/// 清单缺失返回 None（不视为错误：开发目录/旧安装包没有清单）。
pub fn verify_dir(root: &Path, manifest_rel: &str) -> Option<ManifestReport> {
    let content = std::fs::read_to_string(root.join(manifest_rel)).ok()?;
    Some(verify_manifest_text(root, &content))
}

/// 纯文本版本：方便单测直接喂清单内容。
pub fn verify_manifest_text(root: &Path, content: &str) -> ManifestReport {
    let mut rep = ManifestReport::default();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // 格式：`<32位hex>  <相对路径>`（md5sum 风格，也允许单个空格）
        let mut it = line.splitn(2, char::is_whitespace);
        let hash = it.next().unwrap_or("").trim().to_ascii_lowercase();
        let rel = it.next().unwrap_or("").trim().trim_start_matches('*');
        if hash.len() != 32 || !hash.chars().all(|c| c.is_ascii_hexdigit()) || rel.is_empty() {
            rep.bad_lines += 1;
            continue;
        }
        rep.total += 1;
        let path = root.join(rel);
        match std::fs::read(&path) {
            Ok(bytes) => {
                if md5_hex(&bytes) == hash {
                    rep.ok += 1;
                } else {
                    rep.mismatch.push(rel.to_string());
                }
            }
            Err(_) => rep.missing.push(rel.to_string()),
        }
    }
    rep
}

/// 读取安装版本标记（`data/install_version.txt`），缺失返回 None。
pub fn read_install_version(root: &Path) -> Option<String> {
    let s = std::fs::read_to_string(root.join(INSTALL_VERSION_NAME)).ok()?;
    let t = s.trim().to_string();
    if t.is_empty() {
        None
    } else {
        Some(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_md5_vectors() {
        // RFC 1321 标准测试向量
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"a"), "0cc175b9c0f1b6a831c399e269772661");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            md5_hex(b"message digest"),
            "f96b697d7cb7938d525a2f31aaf161d0"
        );
        assert_eq!(
            md5_hex(b"abcdefghijklmnopqrstuvwxyz"),
            "c3fcd3d76192e4007dfb496cca67e13b"
        );
    }

    #[test]
    fn test_verify_manifest_text() {
        let dir = std::env::temp_dir().join(format!("dada_manifest_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(dir.join("sub"));
        std::fs::write(dir.join("sub/a.txt"), b"hello").unwrap();
        std::fs::write(dir.join("sub/b.txt"), b"world").unwrap();
        let ha = md5_hex(b"hello");
        let hb_wrong = "0".repeat(32);
        let manifest = format!(
            "# comment\n{ha}  sub/a.txt\n{hb_wrong}  sub/b.txt\n{}  sub/c.txt\nnot-a-line\n",
            "1".repeat(32)
        );
        let rep = verify_manifest_text(&dir, &manifest);
        assert_eq!(rep.total, 3);
        assert_eq!(rep.ok, 1);
        assert_eq!(rep.missing, vec!["sub/c.txt".to_string()]);
        assert_eq!(rep.mismatch, vec!["sub/b.txt".to_string()]);
        assert_eq!(rep.bad_lines, 1);
        assert!(!rep.is_clean());
        let _ = std::fs::remove_dir_all(&dir);
    }
}