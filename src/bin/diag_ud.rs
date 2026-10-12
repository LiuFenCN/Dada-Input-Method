//! 用户词库「读入 → 写出」往返保真度诊断。
//!
//! 背景：实测 `user_dict.yaml` 出现过 360294 B → 268941 B 的**缩小**，
//! 说明某次 flush 写回的条目比读入少。本程序直接量化：
//!   输入行数 / 各模式内存条数 / 写出行数 —— 差距即为丢失量。
//!
//! 只读原文件、写到独立临时文件，**绝不触碰真实词库**。
use ime_core::decoder::user_dict::UserDict;
use std::path::Path;

fn count_lines(p: &Path) -> (usize, Vec<(char, usize)>) {
    let txt = std::fs::read_to_string(p).unwrap_or_default();
    let mut n = 0usize;
    let mut by_mode: std::collections::BTreeMap<char, usize> = Default::default();
    let mut short_lines = 0usize;
    let mut five_col = 0usize;
    for l in txt.lines() {
        let t = l.trim_end();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        n += 1;
        let f: Vec<&str> = t.split('\t').collect();
        if f.len() < 4 {
            short_lines += 1;
        }
        if f.len() >= 5 {
            five_col += 1;
        }
        if let Some(c) = f[0].chars().next() {
            *by_mode.entry(c).or_insert(0) += 1;
        }
    }
    println!("   （列数<4 的行 {short_lines}；含第5列的行 {five_col}）");
    (n, by_mode.into_iter().collect())
}

fn main() {
    let src = Path::new(r"D:\Program Files\DadaIME\data\user_dict.yaml");
    let out = Path::new(r"F:\work\vswin\dadashurufa\_ud_roundtrip.yaml");

    let (in_n, in_modes) = count_lines(src);
    println!("=== 输入：{} 行 ===", in_n);
    println!("   按模式: {:?}", in_modes);

    let ud = UserDict::from_file(src);
    let np: usize = ud.pinyin.values().map(|m| m.len()).sum();
    let nt: usize = ud.t9.values().map(|m| m.len()).sum();
    let ne: usize = ud.english.values().map(|m| m.len()).sum();
    let na: usize = ud.assoc.values().map(|m| m.len()).sum();
    println!("\n=== 内存态（解析后）===");
    println!("   pinyin(P)  = {np}");
    println!("   t9(T)      = {nt}");
    println!("   english(E) = {ne}");
    println!("   assoc(A)   = {na}");
    println!("   合计       = {}", np + nt + ne + na);

    match ud.save(out) {
        Ok(()) => {}
        Err(e) => {
            println!("写出失败: {e}");
            return;
        }
    }
    let (out_n, out_modes) = count_lines(out);
    println!("\n=== 输出：{} 行 ===", out_n);
    println!("   按模式: {:?}", out_modes);
    println!("\n=== 结论 ===");
    println!("   行数差: {} - {} = {}", in_n as i64, out_n as i64, in_n as i64 - out_n as i64);
    if in_n == out_n {
        println!("   往返**无丢失** —— 磁盘格式保真，之前观察到的缩小另有原因（如另一引擎实例写回）");
    } else {
        println!(
            "   ⚠️ 往返**丢失 {} 行** —— 说明 from_file 或 save 有损",
            in_n as i64 - out_n as i64
        );
    }
}
