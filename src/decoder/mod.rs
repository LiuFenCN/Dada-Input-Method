//! 输入法解码核心（替换 Rime 的解码层）
//!
//! 覆盖所有键盘的后端解码：全拼、双拼、笔画、五笔、T9、英文。
//! 当前已实现：全拼 lattice（`engine::decode_pinyin`）+ 九键 T9 逐音节（`engine::T9State`）。
//! 双拼/笔画/英文将在后续里程碑接入，统一走 `Dict` 索引。

pub mod keypad;
pub mod dict;
pub mod engine;
pub mod double_pinyin;
pub mod double_pinyin_data;
pub mod dp_t9;
pub mod aux_code;
pub mod shoudao_data;
pub mod stroke;
pub mod wubi;
pub mod english;
pub mod en_words;
pub mod session;
pub mod user_dict;
pub mod sentence;
pub mod s2t;
pub mod translate;
pub mod tone_pinyin;
pub mod pinyin_text;
pub mod handwriting;
pub mod hw_ascii;
pub mod hw_nn;
pub mod multilang;
pub mod assoc_seed;

// 便于 JNI / FFI 直接 `use ime_core::decoder::{...}` 引用
pub use dict::Dict;
pub use user_dict::{UserDict, UserDictEntry};
pub use engine::{decode_pinyin, PinyinResult, T9State, decode_t9, decode_t9_forced, decode_t9_with_segments, split_t9, T9Result, FuzzyConfig, FuzzyRule};
pub use double_pinyin::{flypy_encode};
pub use double_pinyin_data::{decode_double_pinyin_scheme, expand_double_pinyin, DoublePinyinScheme};
pub use stroke::{decode_stroke, normalize_stroke};
pub use wubi::{decode_wubi, is_wubi_full_code, normalize_wubi};
pub use english::decode_english;
// M0：跨端共享的解码会话（各 FFI 壳委托它，避免状态机漂移）
pub use session::DecoderSession;
// 句级组合自学习（输入框内容组合）
pub use sentence::SentenceLearner;
pub use s2t::{s2t, t2s};
pub use translate::{zh_to_en, en_to_zh};
pub use tone_pinyin::tone_of_char;
pub use pinyin_text::{head_chars, toned};
pub use multilang::{multilang_input, INPUT_LANG_CODES};
