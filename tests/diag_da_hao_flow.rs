// -*- coding: utf-8 -*-
use ime_core::decoder::{DecoderSession, Dict};

#[test]
fn diag_da_hao_flow() {
    let dir = std::path::Path::new("dadaime/dadaime-sdk/src/main/assets/decoder");
    let dict = Dict::from_rime_dict_dir(dir);
    let mut s = DecoderSession::new(dict);
    for c in "32426".chars() {
        s.input_t9_digit(c);
    }
    eprintln!("digits={:?}", s.get_t9_digits());
    eprintln!("chars(top25)={:?}", s.get_t9_chars().into_iter().take(25).collect::<Vec<_>>());
    eprintln!("words(top10)={:?}", s.get_t9_words().into_iter().take(10).collect::<Vec<_>>());
    eprintln!("sylls={:?}", s.get_t9_syllables());
    eprintln!("comp={:?}", s.get_t9_composition());

    // 选"大"
    let ok = s.consume_t9_char('大');
    eprintln!("consume 大 -> ok={} digits_after={:?}", ok, s.get_t9_digits());
    eprintln!("chars_after(top25)={:?}", s.get_t9_chars().into_iter().take(25).collect::<Vec<_>>());
}
