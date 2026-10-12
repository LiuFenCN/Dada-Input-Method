//! 九键「分词选完后候选顺序」诊断。
//!
//! 用户报告：打 pianyi（742694），左栏选完分词（pian）后，
//! **候选仍然是 yi 的候选排在前面**。
//!
//! 本程序按 **JNI `t9SyncState` 的真实装配顺序** 驱动 `DecoderSession`：
//!   Dict::from_rime_dict_dir
//!   → DecoderSession::new → load_user_dict
//!   → set_fuzzy_config(FuzzyConfig::all())     （安卓 = 全开）
//!   → set_t9_pending("742694")
//!   → set_t9_forced(&["pian",""])              （左栏点 pian）
//! 然后打印 JNI 行5 的候选顺序（words/chars 的拼接规则与 JNI 一致）。
use ime_core::decoder::engine::FuzzyConfig;
use ime_core::decoder::dict::Dict;
use ime_core::decoder::session::DecoderSession;
use std::path::Path;

/// 复刻 JNI `t9SyncState` 行5 的候选拼接规则
fn jni_candidates(g: &DecoderSession) -> Vec<String> {
    let chars = g.get_t9_chars();
    let words = g.get_t9_words();
    let has_forced = g.get_t9_forced().iter().any(|f| !f.is_empty());
    let w_first_ok = words
        .first()
        .map(|w| g.t9_word_matches_locked(w))
        .unwrap_or(false);
    if has_forced && !w_first_ok {
        chars.iter().chain(words.iter()).cloned().collect()
    } else {
        words.iter().chain(chars.iter()).cloned().collect()
    }
}

fn dump(tag: &str, g: &DecoderSession) {
    let segs = g
        .get_t9_syllables()
        .iter()
        .map(|s| s.join("|"))
        .collect::<Vec<_>>()
        .join("\u{1}");
    println!("\n----- {tag} -----");
    println!("  段拼音    : {segs}");
    println!("  forced    : {:?}", g.get_t9_forced());
    println!("  composition: {:?}", g.get_t9_composition());
    let w = g.get_t9_words();
    let c = g.get_t9_chars();
    println!("  words({}) : {:?}", w.len(), w.iter().take(10).collect::<Vec<_>>());
    println!("  chars({}) : {:?}", c.len(), c.iter().take(10).collect::<Vec<_>>());
    let cands = jni_candidates(g);
    println!("  ▶ JNI 候选前12: {:?}", cands.iter().take(12).collect::<Vec<_>>());
}

fn main() {
    let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
    let udp = r"D:\Program Files\DadaIME\data\user_dict.yaml";

    let dict = Dict::from_rime_dict_dir(dir);
    let mut dec = DecoderSession::new(dict);
    dec.load_user_dict(udp);
    dec.set_fuzzy_config(FuzzyConfig::all()); // 安卓 = 全开

    // ===== 场景 A：742694（pianyi）左栏选 pian =====
    println!("========== 场景 A：742694 = pianyi ==========");
    dec.set_t9_pending("742694");
    dump("A0 刚打完 742694（未选分词）", &dec);

    // 左栏选第一段为 pian（Kotlin: t9Forced = ["pian", ""]）
    dec.set_t9_forced(&["pian".to_string(), String::new()]);
    dump("A1 左栏选段0=pian（forced=[pian, ]）", &dec);

    // 全部锁定
    dec.set_t9_forced(&["pian".to_string(), "yi".to_string()]);
    dump("A2 两段都锁定（forced=[pian, yi]）", &dec);

    // 另一端：只锁第二段
    dec.set_t9_forced(&[String::new(), "yi".to_string()]);
    dump("A3 只锁段1=yi（forced=[, yi]）", &dec);

    // ===== 场景 B：对照 64426（nihao）左栏选 mi =====
    println!("\n\n========== 场景 B：对照 64426 = nihao ==========");
    dec.set_t9_pending("64426");
    dump("B0 刚打完 64426", &dec);
    dec.set_t9_forced(&["mi".to_string(), String::new()]);
    dump("B1 左栏选段0=mi", &dec);

    // ===== 场景 C：三段 744542688 (shijiaotu) 锁前两段 =====
    println!("\n\n========== 场景 C：744542688 ==========");
    dec.set_t9_pending("744542688");
    dump("C0 刚打完", &dec);
    dec.set_t9_forced(&["shi".to_string(), "ji".to_string(), String::new(), String::new()]);
    dump("C1 锁 shi|ji", &dec);
}
