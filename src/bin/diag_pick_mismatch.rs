//! 「我选的数字和看到的一致，但上屏的不是那个」复现诊断。
//!
//! 用户报：豆包里打「来自于」，选「来自」之后打 yu，候选窗里选第 N 项，
//! 出来的不是第 N 项那个词。
//!
//! 本程序直接驱动引擎真实用的 `DesktopSession`，把每一步的
//! `pinyin / preedit_cache / page_offset / candidates / pending_commit`
//! 全打出来，用来判断：
//!   1. 选完「来自」以后 candidates 是不是已经变成「联想词」（assoc 态）；
//!   2. 接着打 yu，联想词是被清掉、还是混在拼音候选前面 —— 混了就会让
//!      「显示的第 N 项」和引擎的 index N 对不上；
//!   3. SelectCandidate(N) 到底提交了什么。
use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::FuzzyConfig;
use ime_core::decoder::session::DecoderSession;
use ime_core::tsf_proto::DesktopSession;
use std::path::Path;

fn dump(tag: &str, s: &DesktopSession, n: usize) {
    println!(
        "\n[{tag}] pinyin={:?} preedit={:?} page_offset={} cands={} pending={:?}",
        s.pinyin,
        s.preedit_cache,
        s.page_offset,
        s.candidates.len(),
        s.pending_commit
    );
    for (i, (c, t)) in s.candidates.iter().take(n).enumerate() {
        println!("    {i:>2}. {c:<10} <{t}>");
    }
}

fn key(s: &mut DesktopSession, ch: char) {
    s.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
}

fn ty(s: &mut DesktopSession, text: &str) {
    for ch in text.chars() {
        key(s, ch);
    }
}

/// 找到第一个词面等于 word 的候选下标
fn idx_of(s: &DesktopSession, word: &str) -> Option<usize> {
    s.candidates.iter().position(|(c, _)| c == word)
}

fn new_session() -> DesktopSession {
    let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
    let udp = r"D:\Program Files\DadaIME\data\user_dict.yaml";
    let dict = Dict::from_rime_dict_dir(dir);
    let mut dec = DecoderSession::new(dict);
    dec.load_user_dict(udp);
    dec.set_fuzzy_config(FuzzyConfig::all());
    let mut s = DesktopSession::new(dec);
    s.handle_key(0x1B, '\u{1b}', false, false, false);
    s
}

fn main() {
    // ---------- 场景 A：打 laizi，选「来自」，再打 yu，再选第 2 项 ----------
    println!("\n================ 场景 A: laizi -> 选「来自」-> yu -> 选 1 ================");
    let mut s = new_session();
    ty(&mut s, "laizi");
    dump("laizi 之后", &s, 12);
    if let Some(i) = idx_of(&s, "来自") {
        println!("\n>>> 选「来自」 index={i}");
        s.select_candidate(i);
        dump("选「来自」之后", &s, 12);
    } else {
        println!("\n!!! 候选里没有「来自」");
    }
    ty(&mut s, "yu");
    dump("接着打 yu 之后", &s, 12);
    // 用户看到的第 2 项
    if s.candidates.len() > 1 {
        println!(
            "\n>>> 用户看到 1.{} 2.{}{}",
            s.candidates[0].0,
            s.candidates[1].0,
            if s.candidates.len() > 2 {
                format!(" 3.{}", s.candidates[2].0)
            } else {
                String::new()
            }
        );
        println!(">>> 按 2（index=1），期望上屏 {:?}", s.candidates[1].0);
        s.select_candidate(1);
        dump("按 2 之后", &s, 6);
    }

    // ---------- 场景 B：同上，但选 index=1 之前先看有没有 assoc 混入 ----------
    println!("\n================ 场景 B: lai->选「来」, zi->选「自」, yu->选「于」 ================");
    let mut s = new_session();
    ty(&mut s, "lai");
    dump("lai", &s, 10);
    if let Some(i) = idx_of(&s, "来") {
        s.select_candidate(i);
        dump("选「来」", &s, 10);
    }
    ty(&mut s, "zi");
    dump("zi", &s, 10);
    if let Some(i) = idx_of(&s, "自") {
        s.select_candidate(i);
        dump("选「自」", &s, 10);
    }
    ty(&mut s, "yu");
    dump("yu", &s, 10);
    if s.candidates.len() > 1 {
        println!(">>> 按 2（index=1），期望上屏 {:?}", s.candidates[1].0);
        s.select_candidate(1);
        dump("按 2 之后", &s, 6);
    }

    // ---------- 场景 C：一次打 laiziyu（用户可能这么打的） ----------
    println!("\n================ 场景 C: laiziyu 一次打完 ================");
    let mut s = new_session();
    ty(&mut s, "laiziyu");
    dump("laiziyu", &s, 14);
    if let Some(i) = idx_of(&s, "来自") {
        println!("\n>>> 选「来自」 index={i}");
        s.select_candidate(i);
        dump("选「来自」之后", &s, 14);
    }

    // ---------- 场景 D：翻页后按数字（v346 的核心验证） ----------
    //
    // 引擎给 DLL 的 resp.candidates 是 `skip(page_offset)` 的切片，而 SelectCandidate
    // 要的是**全表**下标。这里模拟 DLL 的显示：切片前 page_size 项，用户按第 2 项，
    // 正确做法是发 page_offset + 1，看提交的是不是切片里的第 2 项。
    println!("\n================ 场景 D: yu -> PageDown -> 按 2 ================");
    let mut s = new_session();
    ty(&mut s, "yu");
    let before = s.candidates.clone();
    println!(
        "yu 全表 {} 项，第 1 项 {:?} page_offset={}",
        before.len(),
        before.first().map(|x| x.0.clone()),
        s.page_offset
    );
    // PageDown（DLL 的 `=` 展开翻页走的就是 0x22/0xBB）
    s.handle_key(0x22, ' ', false, false, false);
    let off = s.page_offset;
    let slice: Vec<String> = s
        .candidates
        .iter()
        .skip(off)
        .take(s.page_size.max(1) * 5)
        .map(|x| x.0.clone())
        .collect();
    println!(
        "翻页后 page_offset={} 窗口显示前 5 项={:?}",
        off,
        &slice[..slice.len().min(5)]
    );
    if slice.len() > 1 {
        let want = slice[1].clone();
        // 【正确】按「显示第 2 项」换算成全表下标
        s.select_candidate(off + 1);
        println!(
            "按 2：看到 {:?}，提交 {:?}  => {}",
            want,
            s.pending_commit,
            if s.pending_commit.as_deref() == Some(want.as_str()) {
                "对"
            } else {
                "!!! 错"
            }
        );
    }
    // 【对照】旧逻辑：直接发页内下标 1（= 全表第 1 项），复现用户报的错位
    let mut s2 = new_session();
    ty(&mut s2, "yu");
    s2.handle_key(0x22, ' ', false, false, false);
    let off2 = s2.page_offset;
    let slice2: Vec<String> = s2
        .candidates
        .iter()
        .skip(off2)
        .take(s2.page_size.max(1) * 5)
        .map(|x| x.0.clone())
        .collect();
    s2.select_candidate(1);
    println!(
        "旧逻辑（发页内 1）：看到 {:?}，实际提交 {:?}",
        slice2.get(1),
        s2.pending_commit
    );

    // ---------- 场景 E：展开网格里「模糊音被过滤」造成的错位 ----------
    //
    // 微信日志实录（pid=25952）：打 lanxing 选「蓝」后剩 xing，按 `*` 展开 5 行，
    // 按 6（第 2 行第 6 个）→ 引擎 disp=14 → 上屏「姓」。用户以为自己选的是「星」。
    // 展开态构造显示列表时会**跳过 comments=="模糊" 的候选**，被跳过的位置让后面
    // 每一项在窗口里前移 → 看到的序号与引擎下标错开。
    println!("\n================ 场景 E: xing 展开后模糊音导致的序号错位 ================");
    let mut s3 = new_session();
    ty(&mut s3, "xing");
    let cols = s3.page_size.clamp(3, 9).max(1);
    let all: Vec<(String, String)> = s3.candidates.clone();
    println!("xing 全表 {} 项，每行 {cols} 个", all.len());
    println!("前 30 项（★=模糊音，展开态会被跳过）：");
    for (i, (w, c)) in all.iter().take(30).enumerate() {
        println!(
            "   引擎[{i:>2}] {w:<6} <{c}>{}{}",
            if c == "模糊" { " ★" } else { "" },
            if i == 14 || i == 15 || i == 16 {
                "   <= 微信日志里 disp=14 那一片"
            } else {
                ""
            }
        );
    }
    // 模拟展开态的显示列表（跳过模糊音）
    let shown: Vec<usize> = all
        .iter()
        .enumerate()
        .filter(|(_, (_, c))| c != "模糊")
        .map(|(i, _)| i)
        .collect();
    let pos = 1 * cols + 5; // 第 2 行第 6 个（0-based 行 1 列 5）
    println!(
        "\n展开态「第 2 行第 6 个」= 显示位 {pos} → 引擎下标 {:?}，即 {:?}",
        shown.get(pos),
        shown.get(pos).and_then(|i| all.get(*i)).map(|x| x.0.clone())
    );
    println!(
        "旧逻辑直接发 {pos} → 引擎实际取到 {:?}",
        all.get(pos).map(|x| x.0.clone())
    );
}
