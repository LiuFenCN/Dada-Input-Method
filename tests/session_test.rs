//! 共享 `DecoderSession`（M0）回归测试
//!
//! 守护两点：
//! 1. 九键逐字/灵活组词消费后，`get_t9_digits()` 必须返回**已裁掉已上屏音节**的剩余串——
//!    这是上一轮"删除带出已上屏字拼音/候选"修复的底层支撑（FFI 壳据此重新对齐 pendingDigits）。
//! 2. 各 `input_*` / `double_pinyin_expand` 委托链路正常（行为等价旧 JNI/C-ABI 实现）。

use ime_core::decoder::dict::pool_word;
use ime_core::decoder::{DecoderSession, Dict};

/// 构造一个最小的可用词典（覆盖 T9 ni(64)+hao(426)、全拼、双拼展开所需字段）。
fn mini_dict() -> Dict {
    let mut d = Dict::default();
    d.char_by_syll
        .insert("ni".to_string(), vec![("你".to_string(), 1u64)]);
    d.char_by_syll
        .insert("hao".to_string(), vec![("好".to_string(), 1u64)]);
    // word_by_pinyin 存 (word_pool 下标, 权重)，词字符串本身入池（内存优化后的表示）
    let nihao = pool_word(&mut d.word_pool, "你好");
    d.word_by_pinyin
        .insert("nihao".to_string(), vec![(nihao, 100u64)]);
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
fn tmp_t9_meihao_diag() {
    let dir = std::path::Path::new("dadaime/dadaime-sdk/src/main/assets/decoder");
    let dict = Dict::from_rime_dict_dir(dir);
    let mut s = DecoderSession::new(dict);
    // 美好 -> 634426
    for ch in ['6', '3', '4', '4', '2', '6'] {
        s.input_t9_digit(ch);
    }
    eprintln!(
        "digits={:?} words={:?} chars(top30)={:?}",
        s.get_t9_digits(),
        s.get_t9_words(),
        s.get_t9_chars().into_iter().take(30).collect::<Vec<_>>()
    );
    let ok = s.consume_t9_first_syllable();
    eprintln!(
        "consumed={} digits={:?} chars(top30)={:?}",
        ok,
        s.get_t9_digits(),
        s.get_t9_chars().into_iter().take(30).collect::<Vec<_>>()
    );
    assert!(true);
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
fn t9_consume_word_tolerates_dirty_pinyin_keeps_tail() {
    // 复现自学习脏读音：2 字词“吃饭”的 word_to_pinyin 被写成 3 音节 "chi fan le"，
    // 用户输入 24432653 选“吃饭”时只能消费 2 个音节，必须保留尾部 53(le)。
    let mut d = mini_dict();
    d.char_by_syll
        .insert("chi".to_string(), vec![("吃".to_string(), 1u64)]);
    d.char_by_syll
        .insert("fan".to_string(), vec![("饭".to_string(), 1u64)]);
    d.char_by_syll
        .insert("le".to_string(), vec![("了".to_string(), 1u64)]);
    d.syll_to_t9.insert("chi".to_string(), "244".to_string());
    d.syll_to_t9.insert("fan".to_string(), "326".to_string());
    d.syll_to_t9.insert("le".to_string(), "53".to_string());
    d.syll_by_t9
        .insert("53".to_string(), vec!["le".to_string()]);
    d.char_readings
        .insert('吃', vec!["chi".to_string()]);
    d.char_readings
        .insert('饭', vec!["fan".to_string()]);
    d.word_to_pinyin
        .insert("吃饭".to_string(), ("chi fan le".to_string(), 100u64));
    let mut s = DecoderSession::new(d);
    for ch in "24432653".chars() {
        s.input_t9_digit(ch);
    }
    assert!(s.consume_t9_word("吃饭"), "脏读音词应仍能消费成功");
    assert_eq!(
        s.get_t9_digits(),
        "53",
        "只能消费“吃饭”2 个音节，尾部 le(53) 必须保留"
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

/// 用户复现场景：九键输入 7864264（缩钢），自动切分可能为 su|niang，
/// 选「缩」(suo=786) 后必须按字音消费 786，剩余应为 4264(gang) 且有候选，
/// 而不是按自动切分首段 su(78) 消费导致剩余 64264(niang) 且无候选。
#[test]
fn t9_consume_char_aligns_digits() {
    let dir = std::path::Path::new("dadaime/dadaime-sdk/src/main/assets/decoder");
    let dict = Dict::from_rime_dict_dir(dir);
    let mut s = DecoderSession::new(dict);
    // 缩钢 -> s(7)u(8)o(6) g(4)a(2)n(6)g(4) = 7864264
    for ch in ['7', '8', '6', '4', '2', '6', '4'] {
        s.input_t9_digit(ch);
    }
    eprintln!(
        "before: digits={:?} chars(top20)={:?}",
        s.get_t9_digits(),
        s.get_t9_chars().into_iter().take(20).collect::<Vec<_>>()
    );
    // 选「缩」(suo=786)，按字音消费，剩余应为 4264 (gang)
    assert!(s.consume_t9_char('缩'), "按字音消费「缩」应成功");
    eprintln!(
        "after:  digits={:?} chars(top20)={:?}",
        s.get_t9_digits(),
        s.get_t9_chars().into_iter().take(20).collect::<Vec<_>>()
    );
    assert_eq!(
        s.get_t9_digits(),
        "4264",
        "消费 suo(786) 后剩余应为 4264(gang)，而非按自动切分 su(78) 消费后的 64264(niang)"
    );
    assert!(
        !s.get_t9_chars().is_empty(),
        "剩余 4264 应有候选(钢/刚/岗...)"
    );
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

/// 用户复现场景：安卓端输入 "zhidaol"（zhi dao + 尾缀 l）并选「知道」后，
/// 未被消费的尾缀 "l" 必须保留（可继续打 了/拉/来…），不能凭空消失。
#[test]
fn pinyin_remaining_keeps_remainder() {
    let dir = std::path::Path::new("dadaime/dadaime-sdk/src/main/assets/decoder");
    let dict = Dict::from_rime_dict_dir(dir);
    let mut s = DecoderSession::new(dict);
    s.input_pinyin("zhidaol");
    // 分词应为 [zhi, dao] + remainder "l"
    let cands = s.pinyin_candidates();
    eprintln!(
        "zhidaol cands(top10)={:?} preedit={:?}",
        cands.iter().take(10).collect::<Vec<_>>(),
        s.pinyin_preedit()
    );
    assert!(
        cands.contains(&"知道".to_string()),
        "zhidaol 候选应包含「知道」: {:?}",
        cands.iter().take(10).collect::<Vec<_>>()
    );
    let remaining = s.pinyin_input_remaining("知道");
    assert_eq!(
        remaining, "l",
        "输入 'zhidaol' 选「知道」后应剩余 'l'（旧实现忽略 remainder 会清空整条输入）"
    );
}


#[test]
fn diag_t9_multisyll_select() {
    let dir = std::path::Path::new("dadaime/dadaime-sdk/src/main/assets/decoder");
    // 场景1: zhi deng = 944 3364 -> "9443364"
    {
        let dict = Dict::from_rime_dict_dir(dir);
        let mut s = DecoderSession::new(dict);
        for ch in "9443364".chars() { s.input_t9_digit(ch); }
        eprintln!("[zhi-deng] input 9443364 digits={:?}", s.get_t9_digits());
        let ok = s.consume_t9_char('\u{53ea}'); // 只
        eprintln!("[zhi-deng] consume zhi ok={} digits={:?} chars(top20)={:?}",
            ok, s.get_t9_digits(),
            s.get_t9_chars().into_iter().take(20).collect::<Vec<_>>());
    }
    // 场景2: xi wang = 94 9264 -> "949264"
    {
        let dict = Dict::from_rime_dict_dir(dir);
        let mut s = DecoderSession::new(dict);
        for ch in "949264".chars() { s.input_t9_digit(ch); }
        eprintln!("[xi-wang] input 949264 digits={:?}", s.get_t9_digits());
        let ok = s.consume_t9_char('\u{5e0c}'); // 希
        eprintln!("[xi-wang] consume xi ok={} digits={:?} chars(top20)={:?}",
            ok, s.get_t9_digits(),
            s.get_t9_chars().into_iter().take(20).collect::<Vec<_>>());
    }
    assert!(true);
}
