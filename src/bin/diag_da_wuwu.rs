//! 用户报障复现：
//!  1. `da` 首位候选是「到」（应为 大/打 这类**高度匹配**的单字）
//!  2. 打「标定物」时冒出 `wuwu` 这种裸字母串
//!
//! 逐键喂 `DesktopSession`（与 TSF 同一条路），每键打印 preedit / 候选前 12。
use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::{best_cover_segments, decode_pinyin, FuzzyConfig};
use ime_core::decoder::session::DecoderSession;
use ime_core::tsf_proto::DesktopSession;
use std::path::Path;

fn main() {
    let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
    let udp = r"D:\Program Files\DadaIME\data\user_dict.yaml";

    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let check = args.iter().any(|a| a == "--check");
    let guard = args.iter().any(|a| a == "--guard");
    args.retain(|a| a != "--check" && a != "--guard");

    if check {
        run_check(dir, udp);
        return;
    }
    if guard {
        run_guard(dir, udp);
        return;
    }

    let inputs: Vec<&str> = std::env::args().skip(1).map(|s| Box::leak(s.into_boxed_str()) as &str).collect();
    let inputs: Vec<&str> = if inputs.is_empty() {
        vec!["da", "d", "wuwu", "wu", "biaodingwu", "biaoding"]
    } else {
        inputs
    };

    for input in inputs {
        println!("\n============================================================");
        println!("输入 {input}");
        println!("============================================================");

        // ---------- 库层 ----------
        let mut dict = Dict::from_rime_dict_dir(dir);
        let ud = ime_core::decoder::user_dict::UserDict::from_file(Path::new(udp));
        ud.apply_to(&mut dict);
        let segs = best_cover_segments(input, &dict);
        let r = decode_pinyin(input, &dict);
        println!(
            "【库层】segs={:?} comp={:?} sylls={:?} rem={:?} en_lit={:?} fix={}",
            segs,
            r.composition,
            r.syllables_pinyin,
            r.remainder,
            r.en_literal,
            r.edit_fix
        );
        for (i, (c, w)) in r.candidates.iter().take(12).enumerate() {
            println!("   lib {i:>2}. {c:<8} w={w}");
        }

        // ---------- 会话层（逐键） ----------
        let dict2 = Dict::from_rime_dict_dir(dir);
        let mut dec = DecoderSession::new(dict2);
        dec.load_user_dict(udp);
        dec.set_fuzzy_config(FuzzyConfig::all());
        let mut sess = DesktopSession::new(dec);
        sess.handle_key(0x1B, '\u{1b}', false, false, false);
        for ch in input.chars() {
            sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
        }
        println!("\n【会话层】pinyin={:?}", sess.pinyin);
        let top: Vec<String> = sess
            .candidates
            .iter()
            .take(12)
            .map(|(c, t)| format!("{c}[{t}]"))
            .collect();
        println!("   sess cands: {}", top.join(" "));
    }
}

/// 首位候选必须与输入**高度匹配**（用户 2026-11-01：「首位候选只能是和输入
/// 高度匹配的项，联想的必须放后边」）。这是排序回归的护栏。
fn run_check(dir: &Path, udp: &str) {
    // 汉字用例给 None = 只断言「首位候选的**读音**就是输入」（比硬编码某个字更稳，
    // 同音字里谁词频高本来就该谁先）；英文/纠错用例给 Some(期望文本)。
    let cases: &[(&str, Option<&str>)] = &[
        ("da", None),
        ("ba", None),
        ("ni", None),
        ("bi", None),
        ("zho", None),
        ("zhidao", None),
        ("nihao", None),
        ("women", None),
        ("dajia", None),
        ("biaodingwu", None),
        ("design", Some("design")),
        ("time", Some("time")),
        ("hello", Some("hello")),
        ("donghau", Some("动画")),
    ];
    let mut ro = Dict::from_rime_dict_dir(dir);
    let ud0 = ime_core::decoder::user_dict::UserDict::from_file(Path::new(udp));
    ud0.apply_to(&mut ro);

    let mut bad = 0usize;
    println!("{:<14} {:<14} {:<16} {}", "输入", "首位", "期望", "结果");
    println!("{}", "-".repeat(64));
    for (input, want) in cases {
        let dict = Dict::from_rime_dict_dir(dir);
        let mut dec = DecoderSession::new(dict);
        dec.load_user_dict(udp);
        dec.set_fuzzy_config(FuzzyConfig::all());
        let mut sess = DesktopSession::new(dec);
        sess.handle_key(0x1B, '\u{1b}', false, false, false);
        for ch in input.chars() {
            sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
        }
        let top = sess.candidates.first().map(|c| c.0.clone()).unwrap_or_default();
        let ok = match want {
            Some(w) => &top == w,
            None => {
                let reading = ro
                    .word_to_pinyin
                    .get(&top)
                    .map(|v| {
                        v.0.chars()
                            .filter(|c| !c.is_whitespace())
                            .collect::<String>()
                    })
                    .unwrap_or_default();
                // 输入是**完整音节**（da/ba/bi…）⇒ 首位读音必须一字不差；
                // 输入是半截音节（zho 想打 zhong）⇒ 读音以它为前缀就是对的。
                if ro.char_by_syll.contains_key(*input) {
                    reading == *input
                } else {
                    reading.starts_with(input)
                }
            }
        };
        let want_s = match want {
            Some(w) => w.to_string(),
            None => format!("读音={input}"),
        };
        if !ok {
            bad += 1;
        }
        println!(
            "{:<14} {:<14} {:<16} {}",
            input,
            top,
            want_s,
            if ok { "" } else { "<<首位不匹配>>" }
        );
    }
    println!("{}", "-".repeat(64));
    if bad == 0 {
        println!("ALL TIER OK ({} 例)", cases.len());
    } else {
        println!("不匹配 {} / {} 例", bad, cases.len());
        std::process::exit(1);
    }
}


/// 裸拼音护栏回归：构造「拼音缓冲有内容、候选却为空」的异常态（v248 之前
/// 这就是 naked 字母上屏的现场），断言空格**不吐字母**。
fn run_guard(dir: &Path, udp: &str) {
    let cases: &[(&str, &str)] = &[
        ("wuwu", "无误"),   // 合法拼音 -> 组词，绝不吐 wuwu
        ("biaodingwu", "标定物"),
        ("nihao", "你好"),
        ("hello", "hello"), // 真英文 -> 仍走原文
        ("python", "python"),
    ];
    let mut bad = 0usize;
    println!("{:<12} {:<14} {:<14} {}", "输入", "空格上屏", "期望上屏", "结果");
    println!("{}", "-".repeat(60));
    for (input, want) in cases {
        let dict = Dict::from_rime_dict_dir(dir);
        let mut dec = DecoderSession::new(dict);
        dec.load_user_dict(udp);
        dec.set_fuzzy_config(FuzzyConfig::all());
        let mut sess = DesktopSession::new(dec);
        sess.handle_key(0x1B, '\u{1b}', false, false, false);
        for ch in input.chars() {
            sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
        }
        // 人为制造"候选丢失"的异常态（不 clear 就不会走到护栏）
        sess.candidates.clear();
        sess.page_offset = 0;
        let r = sess.handle_key(0x20, ' ', false, false, false);
        let got = r.commit_text.clone();
        let ok = &got == want;
        if !ok {
            bad += 1;
        }
        println!(
            "{:<12} {:<14} {:<14} {}",
            input,
            got,
            want,
            if ok { "" } else { "<<吐了不该吐的>>" }
        );
    }
    println!("{}", "-".repeat(60));
    if bad == 0 {
        println!("ALL GUARD OK ({} 例)", cases.len());
    } else {
        println!("异常 {} / {} 例", bad, cases.len());
        std::process::exit(1);
    }
}
