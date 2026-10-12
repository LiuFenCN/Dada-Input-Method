//! 中文状态打英文串 + 终止键上屏行为诊断（用户 2026-10-13 报）：
//! 症状：中文状态输入 "comfyui" 按回车 → composition 消失，不上屏任何文本。
//!
//! 预期：无候选的真实英文单词（comfyui/photoshop 等切不出音节的）按
//! Enter/空格/标点应原文上屏；纯辅音/重复键乱按串仍按 v51 规则丢弃。
//!
//! 用法：diag_english_enter
use ime_core::decoder::dict::Dict;
use ime_core::decoder::session::DecoderSession;
use ime_core::decoder::engine::FuzzyConfig;
use ime_core::tsf_proto::DesktopSession;
use std::path::Path;

const DIR: &str = r"D:\Program Files\DadaIME\data\decoder";

fn fresh() -> DesktopSession {
    let dict = Dict::from_rime_dict_dir(Path::new(DIR));
    let mut dec = DecoderSession::new(dict);
    dec.set_fuzzy_config(FuzzyConfig::all());
    let mut sess = DesktopSession::new(dec);
    sess.handle_key(0x1B, '\u{1b}', false, false, false); // Reset
    sess
}

fn type_input(sess: &mut DesktopSession, input: &str) {
    for ch in input.chars() {
        sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
    }
}

/// 打一串字母后按一个终止键，返回（上屏文本, 是否被吞）
fn press(sess: &mut DesktopSession, vkey: u32, ch: char) -> (String, bool) {
    let resp = sess.handle_key(vkey, ch, false, false, false);
    let commit = resp.commit_text.clone();
    let swallowed = commit.is_empty() && sess.pinyin.is_empty() && resp.candidates.is_empty();
    (commit, swallowed)
}

fn main() {
    // 真实英文单词（无候选也必须原文上屏）
    let words = [
        "comfy", "comfyui", "photoshop", "happy", "world", "email", "midjourney",
        "blender", "obsidian", "github",
    ];
    // 乱按串（v51 保护对象：无候选必须继续丢弃，不能上屏垃圾）
    let junk = [
        "zxcvbnm", "qazwsxedc", "mnbvcxz", "zzzzzzzz", "jjjjjjjjjj", "gggggggggg",
        "gjangjgangjgajgjagajgjag",
    ];
    let terminators: [(u32, char, &str); 3] = [(0x0D, '\r', "Enter"), (0x20, ' ', "Space"), (0xBE, '.', "Dot")];
    let mut fail = 0usize;

    for input in words {
        let mut line = String::new();
        for (vk, ch, name) in terminators {
            let mut sess = fresh();
            type_input(&mut sess, input);
            let (commit, swallowed) = press(&mut sess, vk, ch);
            line.push_str(&format!(" {}={:?}", name, commit));
            if swallowed {
                fail += 1;
                line.push_str(" <<FAIL 被吞>>");
            }
        }
        println!("WORD {:12}{}", input, line);
    }
    for input in junk {
        // 先探候选：v51 只承诺「无候选」场景丢弃；有候选的串（当前引擎能切出
        // 昂刚伽伽）走既有设计路径——Enter 原文上屏（EnterSelectsCandidate=0
        // 的设计行为，windows 按 Enter 上屏 windows 正是用户想要的）。
        let mut probe = fresh();
        type_input(&mut probe, input);
        let has_cands = !probe.candidates.is_empty();
        let mut line = String::new();
        for (vk, ch, name) in terminators {
            let mut sess = fresh();
            type_input(&mut sess, input);
            let (commit, swallowed) = press(&mut sess, vk, ch);
            line.push_str(&format!(" {}={:?}", name, commit));
            if !has_cands && !swallowed && commit.to_lowercase().contains(input) {
                // 无候选的乱码串原文上屏 = v51 回归
                fail += 1;
                line.push_str(" <<FAIL 乱码上屏>>");
            }
        }
        println!("JUNK {:12}{}{}", input, line, if has_cands { " (有候选,设计路径)" } else { "" });
    }
    if fail == 0 {
        println!("ALL OK");
    } else {
        println!("FAILED {}", fail);
        std::process::exit(1);
    }
}
