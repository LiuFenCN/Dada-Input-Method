// 临时诊断：验证超长串 998766988555 的 T9 解码行为（为何 cand=0 / 按键失灵现场）
use std::time::Instant;
fn main() {
    let dir = std::path::Path::new(r"F:\work\vswin\dadashurufa\dadaime\dadaime-sdk\src\main\assets\decoder");
    let dict = ime_core::decoder::dict::Dict::from_rime_dict_dir(dir);
    let dict2 = ime_core::decoder::dict::Dict::from_rime_dict_dir(dir);
    // 998 切分内部状态
    for s in ["998", "99", "98", "9"] {
        let (sylls, pend) = ime_core::decoder::engine::split_t9(s, &dict2);
        println!("split {s} => sylls={sylls:?} pending={pend:?}");
    }
    let d2 = &dict2;
    for s in ["98", "998"] {
        let has_98 = d2.syll_by_t9.get(s);
        println!("syll_by_t9[{s}] = {has_98:?}");
    }
    println!("char_by_syll has x={} xu={}", d2.char_by_syll.contains_key("x"), d2.char_by_syll.contains_key("xu"));
    let mut ss = ime_core::decoder::session::DecoderSession::new(dict);
    let seq = "998766988555";
    for (i, c) in seq.chars().enumerate() {
        let t0 = Instant::now();
        ss.append_t9_digit(c);
        let el = t0.elapsed();
        let comp = ss.get_t9_composition();
        let chars = ss.get_t9_chars();
        let n = chars.iter().filter(|s| !s.is_empty()).count();
        let digits = ss.get_t9_digits();
        let forced = ss.get_t9_forced();
        let sylls = ss.get_t9_syllables();
        println!(
            "i={} digit={} elapsed={:?} comp={:?} chars={} digits={:?} sylls={:?} forced={:?}",
            i + 1,
            c,
            el,
            comp,
            n,
            digits,
            sylls,
            forced
        );
        if n == 0 {
            println!("  >>> CAND_EMPTY at i={} (keyboard would freeze UI updates)", i + 1);
        }
    }
    // 删除路径验证：从末尾删除 3 位看是否恢复候选
    for _ in 0..3 {
        let r = ss.t9_backspace();
        println!("delete comp={:?} chars={} sylls={:?}", ss.get_t9_composition(), ss.get_t9_chars().iter().filter(|s| !s.is_empty()).count(), ss.get_t9_syllables());
    }
}
