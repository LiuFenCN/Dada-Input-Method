//! 双拼解码（候选生成）回归测试：用最小词典验证
//! (1) 单按声母 n 也能出候选（前缀匹配，否则零候选 -> 候选栏隐藏 -> 残留隐形 -> “按 n 出 nn”）
//! (2) nihc(小鹤) 正确解码为 你好

use ime_core::decoder::dict::{pool_word, Dict};
use ime_core::decoder::{decode_double_pinyin_scheme, expand_double_pinyin, DoublePinyinScheme};

fn mini_dict() -> Dict {
    let mut d = Dict::default();
    d.char_by_syll.insert("ni".to_string(), vec![("你".to_string(), 100), ("尼".to_string(), 50)]);
    d.char_by_syll.insert("na".to_string(), vec![("那".to_string(), 80)]);
    d.char_by_syll.insert("hao".to_string(), vec![("好".to_string(), 150)]);
    // word_by_pinyin 存 (word_pool 下标, 权重)，词字符串本身入池（内存优化后的表示）
    let nihao = pool_word(&mut d.word_pool, "你好");
    d.word_by_pinyin.insert("nihao".to_string(), vec![(nihao, 200)]);
    d
}

#[test]
fn flypy_single_n_yields_candidates() {
    let d = mini_dict();
    let f = DoublePinyinScheme::Flypy;
    let r = decode_double_pinyin_scheme("n", f, &d);
    assert!(
        !r.candidates.is_empty(),
        "单按 n 必须出候选（前缀匹配 ni/na/...），否则零候选且候选栏隐藏 -> 残留隐形 -> 按 n 出 nn"
    );
}

#[test]
fn flypy_nihc_decodes_to_nihao() {
    let d = mini_dict();
    let f = DoublePinyinScheme::Flypy;
    let r = decode_double_pinyin_scheme("nihc", f, &d);
    assert!(!r.candidates.is_empty(), "nihc 应解码出候选");
    assert_eq!(r.candidates[0].0, "你好", "nihc(小鹤) 顶部候选应为 你好");
    // 注：decode_pinyin 命中词组时 composition 返回的是词组本身(你好)，
    // 真实 UI 的 showComposition 由 DecoderEngine 用 doublePinyinExpandSafe 覆写为 ni'hao（见 dp_expand 测试）。
    assert!(!r.composition.is_empty(), "composition 不应为空");
}

#[test]
fn flypy_expand_nihc_readable() {
    assert_eq!(expand_double_pinyin("nihc", DoublePinyinScheme::Flypy), "ni'hao");
}

#[test]
fn shoudao_decodes_nihd_to_nihao() {
    let d = mini_dict();
    let r = decode_double_pinyin_scheme("nihd", DoublePinyinScheme::Shoudao, &d);
    assert!(!r.candidates.is_empty(), "nihd(首道) 应解码出候选");
    assert_eq!(r.candidates[0].0, "你好", "nihd(首道) 顶部候选应为 你好");
}

#[test]
fn shoudao_expand_and_numeric_scheme_id() {
    let s = DoublePinyinScheme::from_i32(7);
    assert_eq!(s, DoublePinyinScheme::Shoudao);
    assert_eq!(expand_double_pinyin("nihd", s), "ni'hao");
    assert_eq!(expand_double_pinyin("vhgo", s), "zhong'guo");
    // 首道特殊零声母与 ü 类韵母
    assert_eq!(expand_double_pinyin("ue", s), "e");
    assert_eq!(expand_double_pinyin("ui", s), "ei");
    assert_eq!(expand_double_pinyin("uf", s), "eng");
    assert_eq!(expand_double_pinyin("lb", s), "lve");
    assert_eq!(expand_double_pinyin("yl", s), "yue");
}
