//! 联想流程端到端离线诊断：上屏 → 联想候选 → 选联想词 → 链式联想。
//!
//! 用法：`cargo run --release --bin diag_assoc_flow -- [dict_dir] [wo nizhidao...]`

use ime_core::decoder::{DecoderSession, Dict};
use ime_core::tsf_proto::DesktopSession;
use std::path::Path;

fn fresh(dir: &Path, udp: &str) -> DesktopSession {
    let dict = Dict::from_rime_dict_dir(dir);
    let mut dec = DecoderSession::new(dict);
    dec.load_user_dict(udp);
    let mut sess = DesktopSession::new(dec);
    sess.handle_key(0x1B, '\u{1b}', false, false, false);
    sess
}

fn type_keys(sess: &mut DesktopSession, s: &str) {
    for ch in s.chars() {
        sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
    }
}

fn show_cands(sess: &DesktopSession, tag: &str) {
    let v: Vec<String> = sess
        .candidates
        .iter()
        .take(12)
        .map(|(w, c)| if c.is_empty() { w.clone() } else { format!("{w}[{c}]") })
        .collect();
    println!("   {tag}: {}", if v.is_empty() { "(空)".to_string() } else { v.join(" ") });
}

fn main() {
    let mut args = std::env::args().skip(1);
    let first = args.next().unwrap_or_default();
    let (dir, inputs) = if first.contains(':') || first.contains('/') || first.contains('\\') {
        (first, args.collect::<Vec<_>>())
    } else {
        (
            r"D:\Program Files\DadaIME\data\decoder".to_string(),
            std::iter::once(first).filter(|s| !s.is_empty()).chain(args).collect(),
        )
    };
    let dir = Path::new(&dir);
    let udp = r"D:\Program Files\DadaIME\data\user_dict.yaml";
    let inputs: Vec<String> = if inputs.is_empty() {
        vec!["wo".into(), "nizhidao".into(), "jintian".into(), "zhongguo".into()]
    } else {
        inputs
    };

    // ---- 搭配历史回归：打一遍「我+觉得」，再打「我」时「觉得」应排第一 ----
    if std::env::var("ASSOC_HIST").is_ok() {
        println!("
================ 搭配历史回归 ================");
        let mut sess = fresh(dir, udp);
        sess.association_enabled = true;
        type_keys(&mut sess, "wo");
        let _ = sess.handle_key(0x20, ' ', false, false, false); // 上屏「我」
        type_keys(&mut sess, "juede");
        let r = sess.handle_key(0x20, ' ', false, false, false); // 上屏「觉得」
        println!("   训练: 我 + {:?}", r.commit_text);
        type_keys(&mut sess, "wo");
        let _ = sess.handle_key(0x20, ' ', false, false, false);
        show_cands(&sess, "再打「我」的联想");
        let top = sess.candidates.first().map(|c| c.0.clone()).unwrap_or_default();
        println!(
            "   结果: 首位={:?} {}",
            top,
            if top == "觉得" { "OK（历史生效）" } else { "<<历史没排到首位>>" }
        );
    }

    for input in &inputs {
        println!("\n================ {input} ================");
        let mut sess = fresh(dir, udp);
        // 引擎给桌面会话开着联想；这里显式打开，避免依赖注册表默认值
        sess.association_enabled = true;
        type_keys(&mut sess, input);
        show_cands(&sess, "组词中");
        // 空格 = 上屏首选
        let r = sess.handle_key(0x20, ' ', false, false, false);
        println!("   ① 空格上屏: {:?}", r.commit_text);
        println!("   association_active = {}", sess.association_active);
        show_cands(&sess, "联想");
        // 空格 = 选联想首选（追加）
        if sess.association_active {
            let r2 = sess.handle_key(0x20, ' ', false, false, false);
            println!("   ② 选联想: {:?}", r2.commit_text);
            show_cands(&sess, "链式联想");
            if sess.association_active {
                let r3 = sess.handle_key(0x31, '1', false, false, false);
                println!("   ③ 数字选联想: {:?}", r3.commit_text);
                show_cands(&sess, "再链式");
            }
            // 回车在联想态必须放行（不选词、不吞键）
            let r4 = sess.handle_key(0x0D, '\r', false, false, false);
            println!(
                "   ④ 联想态回车: handled={} commit={:?}（应 handled=false 且 commit 空）",
                r4.handled, r4.commit_text
            );
        }
    }
}
