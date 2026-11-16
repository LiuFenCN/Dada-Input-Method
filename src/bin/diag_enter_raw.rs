//! 回车行为诊断：中文状态下打一串拼音/英文，按回车，看**实际**上屏了什么。
//!
//! 用户 2026-11-01 报障：「按回车直接输出拼音的功能仍然有问题，仍然会偶尔
//! 按回车后输出文字」——即回车本应吐出用户打的字母串，却时不时变成汉字。
//!
//! 用法：diag_enter_raw
use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::FuzzyConfig;
use ime_core::decoder::session::DecoderSession;
use ime_core::tsf_proto::DesktopSession;
use std::path::Path;

const DIR: &str = r"D:\Program Files\DadaIME\data\decoder";

fn fresh() -> DesktopSession {
    let dict = Dict::from_rime_dict_dir(Path::new(DIR));
    let mut dec = DecoderSession::new(dict);
    dec.set_fuzzy_config(FuzzyConfig::all());
    let mut sess = DesktopSession::new(dec);
    // 出厂默认：回车不选候选
    sess.enter_selects = false;
    sess
}

fn type_input(sess: &mut DesktopSession, input: &str) {
    for ch in input.chars() {
        sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
    }
}

fn main() {
    // (输入, 期望是否必须原样输出)
    let cases: &[(&str, &str)] = &[
        // 单音节：老逻辑必定上屏汉字
        ("tian", "单音节"),
        ("shui", "单音节"),
        ("chun", "单音节"),
        ("ren", "单音节"),
        // 多音节且 >=5 字母：老逻辑必定上屏汉字
        ("nihao", "多音节>=5"),
        ("juese", "多音节>=5"),
        ("youyou", "多音节>=5"),
        ("xiangyou", "多音节>=5"),
        ("zhongguo", "多音节>=5"),
        // 纠错通道（edit_fix）：老逻辑必定上屏汉字
        ("donghau", "edit_fix"),
        ("nihoa", "edit_fix"),
        ("zhaung", "edit_fix"),
        // 英文：老逻辑多半已是原文
        ("hello", "英文"),
        ("python", "英文"),
        ("world", "英文"),
        ("comfyui", "英文"),
        ("ai", "白名单短词"),
        ("ok", "白名单短词"),
        ("maya", "凑多音节"),
        ("time", "凑多音节"),
    ];

    let mut bad = 0usize;
    println!(
        "{:<12} {:<14} {:<10} {:<6} {:<8} {}",
        "输入", "类别", "回车上屏", "候选数", "edit_fix", "首位候选"
    );
    println!("{}", "-".repeat(86));
    for (input, kind) in cases {
        let mut sess = fresh();
        type_input(&mut sess, *input);
        let ncand = sess.candidates.len();
        let top = sess.candidates.first().map(|c| c.0.clone()).unwrap_or_default();
        let fix = {
            let g = sess.dec.lock().unwrap_or_else(|e| e.into_inner());
            g.last_pinyin.as_ref().map_or(false, |r| r.edit_fix)
        };
        let resp = sess.handle_key(0x0D, '\r', false, false, false);
        let commit = resp.commit_text.clone();
        // 原样输出 = 上屏文本大小写不敏感地等于输入（允许多余空白）
        let raw_ok = commit.trim().eq_ignore_ascii_case(input);
        if !raw_ok {
            bad += 1;
        }
        println!(
            "{:<12} {:<14} {:<10} {:<6} {:<8} {} {}",
            input,
            kind,
            if commit.is_empty() { "(空)".to_string() } else { commit.clone() },
            ncand,
            if fix { "true" } else { "false" },
            top,
            if raw_ok { "" } else { "<<应为原文>>" }
        );
    }
    // --- 第二组：v247 起 `EnterSelectsCandidate` 已废弃，置 1 也必须原样输出 ---
    let mut sel_bad = 0usize;
    println!("\n[EnterSelectsCandidate=1 也必须原样输出]");
    for input in ["nihao", "juese", "tian", "hello"] {
        let mut sess = fresh();
        sess.enter_selects = true;
        type_input(&mut sess, input);
        let resp = sess.handle_key(0x0D, '\r', false, false, false);
        let commit = resp.commit_text.clone();
        let ok = commit.trim().eq_ignore_ascii_case(input);
        if !ok {
            sel_bad += 1;
        }
        println!(
            "  {:<10} 回车上屏={:<10} {}",
            input,
            if commit.is_empty() { "(空)".into() } else { commit },
            if ok { "" } else { "<<仍有第二态>>" }
        );
    }
    if sel_bad > 0 {
        bad += sel_bad;
    }

    println!("{}", "-".repeat(86));
    if bad == 0 {
        println!("ALL RAW OK  ({} 例全部原样输出；开关已废弃，置 1 也无效)", cases.len());
    } else {
        println!("异常 {} 例", bad);
        std::process::exit(1);
    }
}
