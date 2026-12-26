// -*- coding: utf-8 -*-
// 诊断：打印 "大"/"缩" 的读音、split_t9 切分结果
use ime_core::decoder::{DecoderSession, Dict};
use ime_core::decoder::engine::split_t9;

#[test]
fn diag_t9_readings() {
    let dir = std::path::Path::new("dadaime/dadaime-sdk/src/main/assets/decoder");
    let dict = Dict::from_rime_dict_dir(dir);
    let mut s = DecoderSession::new(dict);
    for digits in ["32426", "7864264", "32", "324"] {
        let (sylls, pending) = split_t9(digits, &s.dict);
        eprintln!("split_t9({}) = sylls={:?} pending={:?}", digits, sylls, pending);
    }
    for ch in ['大', '缩', '好', '安'] {
        eprintln!("readings({}) = {:?}", ch, s.dict.syllable_readings_of(&ch.to_string()));
    }
    for ch in ['大', '缩'] {
        let rs = s.dict.syllable_readings_of(&ch.to_string());
        for p in &rs {
            eprintln!("  {} -> t9 {:?}", p, s.dict.syll_to_t9.get(p));
        }
    }
}
