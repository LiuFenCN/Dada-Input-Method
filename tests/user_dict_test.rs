//! 个人词库 / 自学习（C 功能）回归测试

use ime_core::decoder::dict::pool_word;
use ime_core::decoder::{DecoderSession, Dict};
use std::io::Write;

/// 经词池还原某拼音键下的候选列表（词, 权重）。
/// `word_by_pinyin` 存的是 (word_pool 下标, 权重)，断言前先取回词字符串。
fn candidates(d: &Dict, key: &str) -> Vec<(String, u64)> {
    d.word_by_pinyin
        .get(key)
        .map(|l| l.iter().map(|&(wi, wt)| d.word_at(wi, wt)).collect())
        .unwrap_or_default()
}

fn mini_dict() -> Dict {
    let mut d = Dict::default();
    d.char_by_syll
        .insert("ni".to_string(), vec![("你".to_string(), 10u64)]);
    d.char_by_syll
        .insert("hao".to_string(), vec![("好".to_string(), 10u64)]);
    // 默认静态权重：你号(50) > 你好(30)
    let (nh_idx, ni_hao_idx) = (
        pool_word(&mut d.word_pool, "你号"),
        pool_word(&mut d.word_pool, "你好"),
    );
    d.word_by_pinyin
        .insert("nihao".to_string(), vec![(nh_idx, 50u64), (ni_hao_idx, 30u64)]);
    d.word_to_pinyin
        .insert("你好".to_string(), ("ni hao".to_string(), 30u64));
    d.word_to_pinyin
        .insert("你号".to_string(), ("ni hao".to_string(), 50u64));
    d
}

#[test]
fn user_choice_floats_to_top() {
    let mut sess = DecoderSession::new(mini_dict());
    // 默认顺序：你号(50) 排 你好(30) 前
    assert_eq!(candidates(&sess.dict, "nihao")[0].0, "你号");

    // 用户连选「你好」3 次
    for _ in 0..3 {
        sess.record_user_choice(0, "nihao", "你好", "ni hao");
    }

    let after = candidates(&sess.dict, "nihao");
    assert_eq!(
        after[0].0, "你好",
        "用户常选词应浮到首位, 实际={:?}",
        after.iter().map(|x| &x.0).collect::<Vec<_>>()
    );
    assert!(
        after[0].1 >= 1_000_000_000,
        "用户权重应进入 USER_TIER, 实际={}",
        after[0].1
    );
}

#[test]
fn save_and_load_roundtrip() {
    let mut sess = DecoderSession::new(mini_dict());
    for _ in 0..3 {
        sess.record_user_choice(0, "nihao", "你好", "ni hao");
    }
    sess.record_user_choice(1, "64426", "你好", "");

    let tmp = std::env::temp_dir().join("dadashurufa_userdict_test.txt");
    sess.user_dict_path = Some(tmp.to_string_lossy().to_string());
    sess.save_user_dict();

    // 新会话从文件加载
    let mut sess2 = DecoderSession::new(mini_dict());
    sess2.load_user_dict(&tmp.to_string_lossy());
    assert_eq!(
        sess2.user_dict.pinyin.get("nihao").and_then(|m| m.get("你好")).copied(),
        Some(3)
    );
    assert_eq!(
        sess2.user_dict.t9.get("64426").and_then(|m| m.get("你好")).copied(),
        Some(1)
    );
    // 加载后工作词典应已叠加
    let w = candidates(&sess2.dict, "nihao");
    assert_eq!(w[0].0, "你好");
    let _ = std::fs::remove_file(&tmp);
}

#[test]
fn import_rime_dict_merges() {
    let mut sess = DecoderSession::new(mini_dict());
    let tmp = std::env::temp_dir().join("dadashurufa_rime_test.dict.yaml");
    {
        let mut f = std::fs::File::create(&tmp).unwrap();
        writeln!(f, "name: test").unwrap();
        writeln!(f, "---").unwrap();
        writeln!(f, "早安\tzao an\t120").unwrap();
        writeln!(f, "我\two\t200").unwrap();
    }
    let added = sess.import_rime_dict(&tmp.to_string_lossy());
    assert!(added >= 2, "应至少合并 2 条, 实际={added}");
    assert!(sess.dict.word_by_pinyin.contains_key("zaoan"));
    assert!(sess.dict.char_by_syll.contains_key("wo"));
    let _ = std::fs::remove_file(&tmp);
}

/// #23 回归：全拼打「整串」却只选了一个单字时，不能把整串的分词挂到这个字上。
/// 污染后九键会把 12 键当成「一段」的读音（左栏首项变成 "chen bai jin qu"）。
#[test]
fn single_char_never_gets_phrase_pinyin() {
    let mut d = mini_dict();
    d.char_by_syll
        .insert("zhong".to_string(), vec![("终".to_string(), 10u64)]);
    d.rebuild_char_readings();
    let mut sess = DecoderSession::new(d);

    // 上层把整个输入缓冲当拼音传进来（"zhongmodi" 选「终」）
    sess.record_user_choice(0, "zhongmodi", "终", "zhong mo di");

    let p = sess
        .dict
        .word_to_pinyin
        .get("终")
        .map(|(p, _)| p.clone())
        .unwrap_or_default();
    assert_eq!(p, "zhong", "单字读音被写成整串分词: {p}");
}
