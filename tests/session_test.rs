//! 共享 `DecoderSession`（M0）回归测试
//!
//! 守护两点：
//! 1. 九键逐字/灵活组词消费后，`get_t9_digits()` 必须返回**已裁掉已上屏音节**的剩余串——
//!    这是上一轮"删除带出已上屏字拼音/候选"修复的底层支撑（FFI 壳据此重新对齐 pendingDigits）。
//! 2. 各 `input_*` / `double_pinyin_expand` 委托链路正常（行为等价旧 JNI/C-ABI 实现）。

use ime_core::decoder::{DecoderSession, Dict};

/// 构造一个最小的可用词典（覆盖 T9 ni(64)+hao(426)、全拼、双拼展开所需字段）。
fn mini_dict() -> Dict {
    let mut d = Dict::default();
    d.char_by_syll
        .insert("ni".to_string(), vec![("你".to_string(), 1u64)]);
    d.char_by_syll
        .insert("hao".to_string(), vec![("好".to_string(), 1u64)]);
    d.word_by_pinyin.insert(
        "nihao".to_string(),
        vec![("你好".to_string(), 100u64)],
    );
    d.word_to_pinyin
        .insert("你好".to_string(), ("ni hao".to_string(), 100u64));
    d.syll_by_t9
        .insert("64".to_string(), vec!["ni".to_string()]);
    d.syll_by_t9
        .insert("426".to_string(), vec!["hao".to_string()]);
    d.syll_to_t9.insert("ni".to_string(), "64".to_string());
    d.syll_to_t9.insert("hao".to_string(), "426".to_string());
    // 五笔 86（D1）：一级简码 a=工，二级 aa=式，整词 khlg=中国
    d.wubi_entries = vec![
        ("a".to_string(), "工".to_string(), 99_454_797),
        ("aa".to_string(), "式".to_string(), 71_453_053),
        ("aaaa".to_string(), "工".to_string(), 551_000_000),
        ("khlg".to_string(), "中国".to_string(), 1_220_000_000),
    ];
    d.wubi_entries
        .sort_by(|x, y| x.0.cmp(&y.0).then(y.2.cmp(&x.2)));
    d
}

#[test]
fn t9_consume_word_trims_digits() {
    let mut s = DecoderSession::new(mini_dict());
    // 64426 = ni(64) + hao(426)
    for ch in ['6', '4', '4', '2', '6'] {
        s.input_t9_digit(ch);
    }
    // 消费整词"你好"（2 个音节），数字串应被完全裁掉
    assert!(s.consume_t9_word("你好"), "消费整词应成功");
    assert_eq!(
        s.get_t9_digits(),
        "",
        "消费整词后数字串应清空（否则 FFI 镜像会带回已上屏字的拼音）"
    );
}

#[test]
fn t9_consume_first_syllable_keeps_remainder() {
    let mut s = DecoderSession::new(mini_dict());
    for ch in ['6', '4', '4', '2', '6'] {
        s.input_t9_digit(ch);
    }
    // 只消费首音节"你"（ni，键 64），剩余 426 应保留
    assert!(s.consume_t9_first_syllable(), "消费首音节应成功");
    assert_eq!(
        s.get_t9_digits(),
        "426",
        "消费首音节后数字串应只剩剩余音节 426"
    );
}

#[test]
fn t9_input_yields_segments() {
    let mut s = DecoderSession::new(mini_dict());
    let segs = s.input_t9_digit('6');
    assert!(!segs.is_empty(), "输入 6 后应有切分结果");
    let segs2 = s.input_t9_digit('4');
    // 64 -> ni，至少一段、每段至少 ni 一个备选
    assert!(segs2.iter().flatten().any(|a| a == "ni"), "64 应切出 ni");
}

#[test]
fn double_pinyin_expand_delegates() {
    // 默认小鹤：nihc -> ni'hao（与旧 JNI 行为一致，不依赖 Dict）
    let s = DecoderSession::new(mini_dict());
    assert_eq!(s.double_pinyin_expand("nihc"), "ni'hao");
}

#[test]
fn input_wubi_delegates() {
    let s = DecoderSession::new(mini_dict());
    // 整词四码
    assert_eq!(s.input_wubi("khlg"), vec!["中国".to_string()]);
    // 一级简码：精确码「工」排第一，前缀候选「式」在后
    let a = s.input_wubi("a");
    assert_eq!(a.first().map(String::as_str), Some("工"));
    assert!(a.contains(&"式".to_string()));
    // 非字母输入不产生候选；码长判定
    assert!(s.input_wubi("42").is_empty());
    assert!(s.is_wubi_full_code("khlg"));
    assert!(!s.is_wubi_full_code("khl"));
}

#[test]
fn input_pinyin_delegates() {
    let mut s = DecoderSession::new(mini_dict());
    let comp = s.input_pinyin("ni");
    assert!(!comp.is_empty(), "全拼 ni 应解出候选");
    assert_eq!(s.pinyin_candidates().len(), 1);
}
