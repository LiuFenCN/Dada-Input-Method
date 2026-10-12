//! PC 端「候选里第一个分词的候选没有优先」诊断。
//!
//! 用户报：PC 打多音节拼音后，候选里**第一个音节的单字候选没有整体排在前面**，
//! 翻页后也看不到"第一分词优先"。
//!
//! 已定位到 `decode_pinyin` 末尾有 `cand.sort_by(|a,b| b.1.cmp(&a.1))` ——
//! 各音节单字是**按音节序**追加的，这一刀全局按词频重排会把音节序抹掉
//! （与安卓九键 `decode_t9_core` 的 `selected` 同一类 bug）。
//!
//! 本程序同时打印**库层**与**会话层**（引擎真实用的 `DesktopSession`）的候选，
//! 以确定「音/因/应/硬」这类第二音节的字是哪一层加进来的。
use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::{decode_pinyin, FuzzyConfig};
use ime_core::decoder::session::DecoderSession;
use ime_core::tsf_proto::DesktopSession;
use std::path::Path;

fn dump_w(tag: &str, v: &[(String, u64)], n: usize) {
    println!("\n----- {tag}（共 {}）-----", v.len());
    for (i, (c, w)) in v.iter().take(n).enumerate() {
        println!("   {i:>2}. {c:<6} w={w}");
    }
}

fn dump_s(tag: &str, v: &[(String, String)], n: usize) {
    println!("\n----- {tag}（共 {}）-----", v.len());
    for (i, (c, t)) in v.iter().take(n).enumerate() {
        println!("   {i:>2}. {c:<6} tag={t:?}");
    }
}

fn main() {
    let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
    let udp = r"D:\Program Files\DadaIME\data\user_dict.yaml";

    for input in ["pianyi", "l", "d"] {
        println!("\n============================================================");
        println!("输入 {input}");
        println!("============================================================");

        // ---------- 库层 ----------
        let mut dict = Dict::from_rime_dict_dir(dir);
        let ud = ime_core::decoder::user_dict::UserDict::from_file(Path::new(udp));
        ud.apply_to(&mut dict);
        let r = decode_pinyin(input, &dict);
        println!(
            "\n【库层】composition={:?} syllables={:?} remainder={:?}",
            r.composition, r.syllables_pinyin, r.remainder
        );
        dump_w("decode_pinyin 候选", &r.candidates, 22);

        // ---------- 会话层（引擎真实路径）----------
        let dict2 = Dict::from_rime_dict_dir(dir);
        let mut dec = DecoderSession::new(dict2);
        dec.load_user_dict(udp);
        dec.set_fuzzy_config(FuzzyConfig::all());
        let mut sess = DesktopSession::new(dec);
        sess.handle_key(0x1B, '\u{1b}', false, false, false); // Reset
        for ch in input.chars() {
            sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
        }
        println!("\n【会话层】pinyin={:?}", sess.pinyin);
        dump_s("sess.candidates 候选", &sess.candidates, 22);
    }
}
