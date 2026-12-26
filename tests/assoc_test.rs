//! 字间关联度（bigram）回归测试
//!
//! 设计思想：词/句子是字的组合，记录【相邻字对关联度】比堆积整词词库更省更通用，
//! 任何不在词典里的新组合都能按关联度即时拼出。覆盖：
//! - 基础词库静态种子（Dict::assoc）
//! - 自学习关联度记录 + TSV 持久化 + 叠加（UserDict）
//! - 引擎消费：assoc_compose 生成新词候选（全拼 + T9）

use ime_core::decoder::{
    decode_pinyin, decode_t9_with_segments, Dict, UserDict,
};
use std::path::Path;

/// 测试用词库目录（与 engine.rs 内部测试同一路径）
fn load_dict() -> Dict {
    let dir = Path::new("dadaime/dadaime-sdk/src/main/assets/decoder");
    Dict::from_rime_dict_dir(dir)
}

/// 手工构造的最小词典：高频单字（无/湖/起）与低频关联对（呜→呼→起）
fn custom_dict() -> Dict {
    let mut d = Dict::default();
    d.syll_set.insert("wu".into());
    d.syll_set.insert("hu".into());
    d.syll_set.insert("qi".into());
    d.char_by_syll.insert(
        "wu".into(),
        vec![("无".into(), 100), ("五".into(), 90), ("呜".into(), 10)],
    );
    d.char_by_syll.insert(
        "hu".into(),
        vec![("湖".into(), 50), ("胡".into(), 40), ("呼".into(), 10)],
    );
    d.char_by_syll.insert(
        "qi".into(),
        vec![("起".into(), 100), ("气".into(), 80), ("七".into(), 70)],
    );
    // 字间关联度种子：呜→呼、呼→起
    d.add_word_pairs("呜呼", 10);
    d.add_word_pairs("呼起", 10);
    // T9 侧：数字段 -> 最高频单字 + 字->拼音 反推
    d.char_by_t9.insert("98".into(), vec![("无".into(), 100)]);
    d.char_by_t9.insert("48".into(), vec![("湖".into(), 50)]);
    d.char_by_t9.insert("74".into(), vec![("起".into(), 100)]);
    for (c, p) in [
        ("无", "wu"),
        ("五", "wu"),
        ("呜", "wu"),
        ("湖", "hu"),
        ("呼", "hu"),
        ("起", "qi"),
        ("气", "qi"),
    ] {
        d.word_to_pinyin.insert(c.to_string(), (p.to_string(), 100));
    }
    d
}

// ---- 1. 基础词库静态种子 ----

#[test]
fn seed_assoc_from_base_dict() {
    let dict = load_dict();
    // 你好 是基础词库常见词：你→好 关联度必须 > 0
    assert!(dict.assoc_score('你', '好') > 0, "你→好 关联度应为正");
    // assoc_top 按关联度降序返回，且 好 应在 你 后接字中（权重可能被 你的/你们 等高频词压后）
    let top = dict.assoc_top('你', 100);
    assert!(top.windows(2).all(|w| w[0].1 >= w[1].1), "assoc_top 应按关联度降序");
    assert!(
        top.iter().any(|(c, _)| *c == '好'),
        "你 的后接 Top100 应含 好: {:?}",
        top
    );
}

// ---- 2. 自学习：记录 + TSV 持久化往返 ----

#[test]
fn user_assoc_roundtrip_persist() {
    let mut ud = UserDict::new();
    // 多字词记录应同时累计相邻字对关联
    ud.record(0, "wuhuqifei", "呜呼起飞", "wu hu qi fei");
    assert_eq!(ud.assoc.get(&'呜').and_then(|m| m.get(&'呼')).copied(), Some(1));
    assert_eq!(ud.assoc.get(&'呼').and_then(|m| m.get(&'起')).copied(), Some(1));
    assert_eq!(ud.assoc.get(&'起').and_then(|m| m.get(&'飞')).copied(), Some(1));

    // 保存到临时文件再读回，关联度应完整保留
    let path = std::env::temp_dir().join(format!(
        "dada_assoc_test_{}.txt",
        std::process::id()
    ));
    ud.save(&path).unwrap();
    let loaded = UserDict::from_file(&path);
    let _ = std::fs::remove_file(&path);
    assert_eq!(loaded.assoc.get(&'呜').and_then(|m| m.get(&'呼')).copied(), Some(1));
    assert_eq!(loaded.assoc.get(&'呼').and_then(|m| m.get(&'起')).copied(), Some(1));
    assert_eq!(loaded.assoc.get(&'起').and_then(|m| m.get(&'飞')).copied(), Some(1));
}

// ---- 3. 自学习：关联度叠加进工作词典 ----

#[test]
fn user_assoc_applies_to_dict_overlay() {
    let mut dict = custom_dict();
    let mut ud = UserDict::new();
    ud.record(0, "wuhuqi", "呜呼起", "wu hu qi");
    ud.apply_to(&mut dict);
    // 用户关联以 USER_TIER 量级压过静态种子（10）
    assert!(
        dict.assoc_score('呜', '呼') >= 1_000_000_000,
        "用户关联应压过静态种子: {}",
        dict.assoc_score('呜', '呼')
    );
    // 单条立即生效
    let mut dict2 = custom_dict();
    ud.apply_entry(&mut dict2, 0, "wuhuqi", "呜呼起", "wu hu qi");
    assert!(dict2.assoc_score('呜', '呼') >= 1_000_000_000);
}

// ---- 4. 引擎消费：全拼新词生成 ----

#[test]
fn assoc_compose_new_word_full_pinyin() {
    let dict = custom_dict();
    // 整串 wuhuqi 无词典词；字频最高是 无湖起，但关联度把 呜呼起 拼出来
    let r = decode_pinyin("wuhuqi", &dict);
    assert!(
        r.candidates.iter().any(|(w, _)| w == "呜呼起"),
        "全拼应拼出新词 呜呼起: {:?}",
        &r.candidates.iter().take(10).collect::<Vec<_>>()
    );
}

// ---- 5. 引擎消费：T9 新词生成 ----

#[test]
fn assoc_compose_new_word_t9() {
    let dict = custom_dict();
    // 数字段 98|48|74（wu hu qi）无词典短语；Viterbi 合成 无湖起，
    // 关联度再补一个 呜呼起 新词候选。
    let segs: Vec<String> = ["98", "48", "74"].iter().map(|s| s.to_string()).collect();
    let r = decode_t9_with_segments(&segs, &[], &dict);
    assert!(
        r.words.iter().any(|(w, _)| w == "呜呼起"),
        "T9 应拼出新词 呜呼起: {:?}",
        &r.words.iter().take(10).collect::<Vec<_>>()
    );
}

// ---- 6. 真实词典词不被关联度干扰（回归） ----

#[test]
fn real_word_not_overshadowed_by_assoc() {
    let dict = load_dict();
    // yichu 有词典整词（一处/溢出/异处），关联度组词【不启用】，
    // 真实词典词必须仍在候选里。
    let r = decode_pinyin("yichu", &dict);
    assert!(
        r.candidates.iter().any(|(w, _)| w == "一处"),
        "yichu 应含词典词 一处: {:?}",
        &r.candidates.iter().take(10).collect::<Vec<_>>()
    );
    assert!(
        r.candidates.iter().any(|(w, _)| w == "溢出"),
        "yichu 应含词典词 溢出: {:?}",
        &r.candidates.iter().take(10).collect::<Vec<_>>()
    );
    // nihao 首位仍是 你好
    let r = decode_pinyin("nihao", &dict);
    assert_eq!(
        r.candidates.first().map(|(w, _)| w.as_str()),
        Some("你好"),
        "nihao 首候选应为 你好: {:?}",
        &r.candidates.iter().take(5).collect::<Vec<_>>()
    );
}

/// 输入优化：整串 meiguanxi 无完整词典/自学习结果时，用已学子串贪心覆盖直接拼词。
/// 已学 meiguan(没关)+xi(系) 或 mei(没)+guanxi(关系) 都能拼出 没关系，
/// 免去"选完 mei 后 guanxi 被拆成 guan+xi 单独选字"。
#[test]
fn substr_compose_uses_learned_substrings() {
    let mut d = custom_dict();
    // 补充 meiguanxi 三个音节
    for s in ["mei", "guan", "xi"] {
        d.syll_set.insert(s.into());
    }
    d.char_by_syll.insert("mei".into(), vec![("没".into(), 100), ("每".into(), 90), ("美".into(), 80)]);
    d.char_by_syll.insert("guan".into(), vec![("关".into(), 100), ("管".into(), 90)]);
    d.char_by_syll.insert("xi".into(), vec![("系".into(), 100), ("西".into(), 90), ("细".into(), 80)]);
    // 字间关联：关→系（关系 的种子），让单音节回退 xi 选 系 而非 西
    d.add_word_pairs("关系", 10);
    for (c, p) in [("没", "mei"), ("每", "mei"), ("美", "mei"), ("关", "guan"), ("管", "guan"), ("系", "xi"), ("西", "xi"), ("细", "xi")] {
        d.word_to_pinyin.insert(c.to_string(), (p.to_string(), 100));
    }
    // 已学子串：meiguan→没关、guanxi→关系（整串 meiguanxi 不学）
    d.user_substr.insert("meiguan".into(), vec![("没关".into(), 1_000_000_000)]);
    d.user_substr.insert("guanxi".into(), vec![("关系".into(), 1_000_000_000)]);
    let r = decode_pinyin("meiguanxi", &d);
    let top: Vec<String> = r.candidates.iter().take(8).map(|(w, _)| w.clone()).collect();
    assert!(
        top.iter().any(|w| w == "没关系"),
        "meiguanxi 应由已学子串贪心覆盖直接拼出 没关系: {:?}",
        top
    );
}
