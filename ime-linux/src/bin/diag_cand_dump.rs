//! 离线打印某个全拼/双拼输入的前 N 个候选（无需 IBus / 图形会话）。
//!
//! 用途：verify.py 的 S11 要「选一个非首位、且读音正好等于输入串的多字候选」
//! 来验证自学习。`canonical_pinyin_key` 会把**单字**规范到它自身的读音下
//! （打 nihao 选「呢」→ 记到 `ne`），所以拿第 3 候选当靶子必须先确认它是词。
//! 靠猜不行，得看真实词库的排序。
//!
//! 用法：`cargo run --release -p ime-linux --bin diag_cand_dump -- <词库目录> [输入...]`
//! 不传输入时用一组常见两音节串。
//!
//! 加 `--learn <词>` 会在打印后把该词按「用户选了一次」记进一个**临时**个人词库，
//! 再重打一遍同一串 —— 用来隔离 verify.py S11「置顶」失败到底是核心没重排，
//! 还是引擎侧 session 没共享（临时文件跑完即删，不碰真词库）。

use std::path::Path;

use ime_core::decoder::dict::Dict;
use ime_core::decoder::session::DecoderSession;

fn dump(s: &mut DecoderSession, input: &str) {
    s.input_pinyin(input);
    let cands = s.pinyin_candidates();
    println!("{input}:");
    for (i, c) in cands.iter().enumerate().take(9) {
        if c.is_empty() {
            continue;
        }
        let n = c.chars().count();
        println!(
            "   {:>2}. {c}  ({}字){}",
            i,
            n,
            if n == 1 {
                " ← 单字，会重键到自身读音"
            } else {
                ""
            }
        );
    }
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut take = |flag: &str| -> Option<String> {
        let i = args.iter().position(|a| a == flag)?;
        let val = args.remove(i + 1);
        args.remove(i);
        Some(val)
    };
    let learn = take("--learn");
    let ud = take("--ud");
    let dir = args
        .first()
        .cloned()
        .unwrap_or_else(|| panic!("用法: diag_cand_dump [--learn <词>] [--ud <个人词库路径>] <词库目录> [输入...]"));
    let inputs: Vec<String> = if args.len() <= 1 {
        ["nihao", "pengyou", "xiezhen", "shouji", "diannao", "youxiang", "laoshi", "tongxue"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    } else {
        args[1..].to_vec()
    };

    let mut s = DecoderSession::new(Dict::from_rime_dict_dir(Path::new(&dir)));

    for input in &inputs {
        dump(&mut s, input);
    }

    if let Some(word) = learn {
        let input = inputs.first().expect("--learn 需要一个输入串");
        let owned = ud.is_none();
        let tmp: std::path::PathBuf = match ud {
            Some(p) => p.into(),
            None => std::env::temp_dir()
                .join(format!("dada-diag-cand-dump-{}.txt", std::process::id())),
        };
        s.load_user_dict(&tmp.to_string_lossy());
        println!("\n-- 记一次选词：{input} → {word}（个人词库 {}）", tmp.display());
        s.record_user_choice(0, input, &word, "");
        dump(&mut s, input);
        println!("\n-- 落盘内容：");
        if let Ok(txt) = std::fs::read_to_string(&tmp) {
            print!("{txt}");
        } else {
            println!("   （文件没生成 = record 没触发写）");
        }
        if owned {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}
