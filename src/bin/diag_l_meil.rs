//! 单键 l / meil 候选首位回归诊断（用户 2026-10-13 报）：
//!   ① 打 l 首位必须是「了」（用户已选过 23+652 次）
//!   ② 打 meil 首位不能是「没来」（没来只在 meilai 下学过 1 次，
//!      没了 在 meile 下学过 13 次 —— 反馈环曾把 没来 顶到首位）
//!   ③ 选词学习闭环：meil 选一次「没了」后，再打 meil 时「没了」必须排在
//!      「没来」之前（首位允许是单字「没」——单键 mei 学过 180 次，
//!      凭 boost 压过多字词是【设计行为】，用户诉求只是没来不在首位）
//!
//! 走引擎真实路径：DesktopSession（TSF 层 redecode 全链路：
//! DP 分词 → 自学习 boost → 尾部补字 → 音节序归一）。
//! 连跑多次可暴露 HashMap 迭代序依赖（历史「时好时坏」bug 的根因）。
//!
//! ⚠️ 用户真实 user_dict.yaml 是活数据，本诊断先复制到临时文件再加载，
//! 选词/落盘只写临时副本，绝不碰线上数据。
use ime_core::decoder::dict::Dict;
use ime_core::decoder::session::DecoderSession;
use ime_core::decoder::engine::FuzzyConfig;
use ime_core::tsf_proto::DesktopSession;
use std::path::Path;

const DIR: &str = r"D:\Program Files\DadaIME\data\decoder";
const LIVE_UDP: &str = r"D:\Program Files\DadaIME\data\user_dict.yaml";
const TMP_UDP: &str = r"F:\work\vswin\dadashurufa\_diag_l_meil_userdict.yaml";

fn fresh() -> DesktopSession {
    let dict = Dict::from_rime_dict_dir(Path::new(DIR));
    let mut dec = DecoderSession::new(dict);
    dec.load_user_dict(TMP_UDP);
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

fn top(sess: &DesktopSession, n: usize) -> Vec<String> {
    sess.candidates.iter().take(n).map(|(w, _)| w.clone()).collect()
}

fn main() {
    env_logger::init();
    let round = std::env::args().nth(1).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    // 复制线上词库到临时文件（只读线上，写只写临时）
    std::fs::copy(LIVE_UDP, TMP_UDP).expect("copy user dict");

    // ---------- ① 单键 l ----------
    let mut sess = fresh();
    type_input(&mut sess, "l");
    let l_top = top(&sess, 6);
    println!("[round {round}] l      -> {:?}", l_top);
    assert_eq!(l_top.first().map(String::as_str), Some("了"), "l 首位必须是「了」");

    // ---------- ② meil ----------
    let mut sess = fresh();
    type_input(&mut sess, "meil");
    let meil_top = top(&sess, 6);
    println!("[round {round}] meil   -> {:?}", meil_top);
    assert_ne!(
        meil_top.first().map(String::as_str),
        Some("没来"),
        "meil 首位不能是「没来」"
    );

    // ---------- ③ 自学习闭环 ----------
    let mut sess = fresh();
    type_input(&mut sess, "meil");
    let before = top(&sess, 6);
    let pos = before.iter().position(|w| w == "没了");
    println!("[round {round}] meil 选前 -> {:?}", before);
    if let Some(p) = pos {
        sess.select_candidate(p);
        sess.flush_user_dict(); // 落盘到临时副本
        let mut sess2 = fresh();
        type_input(&mut sess2, "meil");
        let after = top(&sess2, 6);
        println!("[round {round}] meil 选「没了」后再打 -> {:?}", after);
        // 设计行为：首位可以是单字「没」（mei 键 180 次 > 没了 13 次）。
        // 断言：没了 必须排在 没来 之前；没来 绝不占首位。
        let p_mle = after.iter().position(|w| w == "没了");
        let p_mlai = after.iter().position(|w| w == "没来");
        assert!(
            p_mle.zip(p_mlai).map_or(true, |(a, b)| a < b),
            "选过「没了」后，没了 必须排在 没来 之前"
        );
        assert_ne!(
            after.first().map(String::as_str),
            Some("没来"),
            "选过之后 meil 首位仍不能是「没来」"
        );
    } else {
        println!("[round {round}] ⚠️ meil 候选里没有「没了」");
    }

    // ---------- ④ 其它常见单键不被带坏 ----------
    for key in ["d", "w", "s", "z", "x", "h", "j", "l"] {
        let mut sess = fresh();
        type_input(&mut sess, key);
        let top = top(&sess, 8);
        let dropped: Vec<&str> = ["了", "小", "想", "行", "星", "的", "我", "是", "在"]
            .iter()
            .copied()
            .filter(|c| !top.iter().any(|w| w == c))
            .collect();
        println!("[round {round}] {key:5} -> {:?}  缺:{:?}", top, dropped);
    }

    let _ = std::fs::remove_file(TMP_UDP);
    println!("[round {round}] OK");
}
