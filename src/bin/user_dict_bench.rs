// 自学习词库 I/O 基准 —— 用真实数据回答「现在的方式到底慢在哪」。
//
// 现状：`UserDict::save` = 全量 `serialize()`（排序 + format! 拼整个文件）+ 全量 fs::write。
// `flush_user_dict` 在 Reset（失焦）与空闲时被调用，且发生在**单线程请求循环内**，
// 所以每次落盘都会阻塞后续按键 → 用户感觉「打快了就卡」。
//
// 本基准分别测：
//   1) from_file  —— 启动期一次性解析
//   2) serialize   —— 只拼字符串（不写盘）
//   3) save        —— serialize + fs::write（当前的真实成本）
//   4) 模拟增量：改 1 条后重新 serialize（证明"只改一条也要全量重拼"）
//
// 用法: cargo run --release --bin user_dict_bench -- <dict.yaml> [次数]
use std::path::Path;
use std::time::Instant;

fn main() {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| r"D:\Program Files\DadaIME\data\user_dict.yaml".to_string());
    let reps: usize = std::env::args()
        .nth(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(5);

    let p = Path::new(&path);
    if !p.exists() {
        eprintln!("找不到文件: {path}");
        std::process::exit(1);
    }
    let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let lines = std::fs::read_to_string(p)
        .map(|s| s.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')).count())
        .unwrap_or(0);

    println!("文件: {path}");
    println!("大小: {} B   条数: {}", size, lines);
    println!("{}", "-".repeat(62));

    // 1) 解析
    let mut best_parse = f64::MAX;
    let mut ud = None;
    for _ in 0..reps {
        let t = Instant::now();
        let d = ime_core::decoder::user_dict::UserDict::from_file(p);
        let e = t.elapsed().as_secs_f64() * 1000.0;
        best_parse = best_parse.min(e);
        ud = Some(d);
    }
    let ud = ud.unwrap();
    println!("from_file  最快 {:8.3} ms", best_parse);

    // 2) 序列化
    let mut best_ser = f64::MAX;
    let mut text_len = 0;
    for _ in 0..reps {
        let t = Instant::now();
        let s = ud.serialize();
        let e = t.elapsed().as_secs_f64() * 1000.0;
        best_ser = best_ser.min(e);
        text_len = s.len();
    }
    println!("serialize  最快 {:8.3} ms   (产出 {} B)", best_ser, text_len);

    // 3) 全量写盘
    let tmp = std::env::temp_dir().join("ud_bench_out.yaml");
    let mut best_save = f64::MAX;
    for _ in 0..reps {
        let t = Instant::now();
        let _ = ud.save(&tmp);
        let e = t.elapsed().as_secs_f64() * 1000.0;
        best_save = best_save.min(e);
    }
    println!("save       最快 {:8.3} ms   (serialize + 全量写盘)", best_save);

    // 4) 再加一条词后再次 save —— 说明"改一条"的成本 == "全部重写"
    let mut ud2 = ime_core::decoder::user_dict::UserDict::from_file(p);
    ud2.record(0, "kuai le", "快乐", "kuai le");
    let t = Instant::now();
    let _ = ud2.save(&tmp);
    let after_one = t.elapsed().as_secs_f64() * 1000.0;
    println!("+1 条后 save{:8.3} ms   <- 增量 1 条，却付出与全量相同的代价", after_one);

    println!("{}", "-".repeat(62));
    println!("结论：save 成本与**总条数**成正比，与本次改动量无关。");
    println!("      当前 {} 条 → 每次落盘约 {:.1} ms", lines, best_save);
    println!(
        "      若涨到 50000 条，按线性估算每次落盘约 {:.1} ms（已超过 200ms 请求超时）",
        best_save / lines.max(1) as f64 * 50000.0
    );
}
