use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::{decode_pinyin, decode_t9, split_t9};
use ime_core::decoder::session::DecoderSession;
use ime_core::decoder::user_dict::{is_learnable_word, LearningSignal, UserDict};

fn load_dict() -> Dict {
    let dir = std::path::Path::new(
        r"F:\work\vswin\dadashurufa\dadaime\dadaime-sdk\src\main\assets\decoder",
    );
    Dict::from_rime_dict_dir(dir)
}

#[test]
fn dictgen_removes_long_tail_noise_and_adds_tones() {
    let dict = load_dict();
    // 原来被 jieba 长尾带进核心库的数字量词长串/低质长尾应已清理。
    assert!(!dict.word_to_pinyin.contains_key("一万三千五百二十颗"));
    assert!(!dict.word_to_pinyin.contains_key("仓库球"));

    // 所有词库带第 5 列声调；多音词在引擎中按词级声调覆盖。
    assert_eq!(dict.word_tone.get("银行").map(String::as_str), Some("yín háng"));
    assert_eq!(dict.word_tone.get("便宜").map(String::as_str), Some("pián yí"));
    assert_eq!(dict.word_tone.get("重庆").map(String::as_str), Some("chóng qìng"));
    assert!(dict.word_to_pinyin.contains_key("脏词条"));
    assert!(dict.word_to_pinyin.contains_key("很好"));
    assert!(dict.word_to_pinyin.contains_key("好的"));
}

#[test]
fn t9_long_sentences_keep_correct_split_and_top_candidate() {
    let dict = load_dict();

    let d = "54987464549264248426"; // ji xu qing li zang ci tiao
    let (sylls, pend) = split_t9(d, &dict);
    assert_eq!(pend, "");
    assert_eq!(sylls, vec!["54", "98", "7464", "54", "9264", "24", "8426"]);
    let r = decode_t9(d, &dict);
    assert_eq!(r.composition, "ji xu qing li zang ci tiao");
    assert_eq!(r.words.first().map(|x| x.0.as_str()), Some("继续清理脏词条"));

    let d2 = "96636544394944368436426"; // wo men ji ge yi zhi dou hen hao
    assert_eq!(
        decode_t9(d2, &dict).words.first().map(|x| x.0.as_str()),
        Some("我们几个一直都很好")
    );

    let d3 = "966369435484267428286"; // wo men zhe li tian qi bu cuo
    assert_eq!(
        decode_t9(d3, &dict).words.first().map(|x| x.0.as_str()),
        Some("我们这里天气不错")
    );
}

#[test]
fn learning_gate_rejects_nonword_junk_and_keeps_valid_sentences() {
    let dict = load_dict();
    assert!(is_learnable_word(&dict, "继续清理脏词条"));
    assert!(is_learnable_word(&dict, "我们几个一直都很好"));
    assert!(!is_learnable_word(&dict, "继续清理阳词条"));
    assert!(!is_learnable_word(&dict, "仓库球"));
    assert!(!is_learnable_word(&dict, "吧你这也者"));

    let mut ss = DecoderSession::new(dict);
    // 九键选错产生的非词组合不得进入自学习词库。
    ss.record_user_choice(1, "9264248426", "阳词条", "");
    assert!(!ss.user_dict.t9.values().any(|m| m.contains_key("阳词条")));

    // 词典词 / 词典组合可正常学习。
    ss.record_user_choice(1, "54987464549264248426", "继续清理脏词条", "");
    assert!(ss
        .user_dict
        .t9
        .values()
        .any(|m| m.contains_key("继续清理脏词条")));
}


#[test]
fn t9_difficult_sentence_top_and_split_combo_candidates() {
    let dict = load_dict();
    // 用户实测 484484237448664486：回归测试通过
    let d = "484484237448664486";
    let r = decode_t9(d, &dict);
    assert_eq!(r.composition, "hui gui ce shi tong guo");
    assert_eq!(r.words.first().map(|x| x.0.as_str()), Some("回归测试通过"));

    // 首位之后应把首位拆成 2~5 字自然词组合（回归 / 测试 / 通过 / 测试通过），
    // 不再把“整句只改一处”的近似长句排在前面；并且不得出现重复候选。
    let mut seen = std::collections::HashSet::new();
    for (w, _) in &r.words {
        assert!(seen.insert(w.clone()), "候选重复: {}", w);
    }
    let base_len = "回归测试通过".chars().count();
    assert!(
        r.words.iter().skip(1).take(8).all(|(w, _)| w.chars().count() < base_len),
        "首位之后不应再出现与整句几乎等长的变体: {:?}",
        r.words
    );
    assert!(
        r.words.iter().skip(1).take(8).any(|(w, _)| w == "回归")
            && r.words.iter().skip(1).take(8).any(|(w, _)| w == "测试通过" || w == "测试"),
        "首位之后缺少 2~5 字拆分组合: {:?}",
        r.words
    );
}

#[test]
fn full_pinyin_sentence_top_and_split_combo_candidates() {
    let dict = load_dict();
    let r = decode_pinyin("womenzhelitianqibucuo", &dict);
    let top = r.candidates.first().map(|x| x.0.as_str()).unwrap_or("");
    assert!(!top.is_empty());
    // 全键/14键/双拼共用全拼路径：完整长句首位之后同样给拆分组合，而不是近似整句。
    if top.chars().all(|c| !c.is_ascii()) && top.chars().count() >= 3 {
        let base_len = top.chars().count();
        assert!(
            r.candidates.iter().skip(1).take(8).all(|(w, _)| w.chars().count() < base_len),
            "全拼首位之后出现近似整句重复变体: top={} {:?}",
            top,
            r.candidates.iter().take(10).collect::<Vec<_>>()
        );
        assert!(
            r.candidates.iter().skip(1).take(10).any(|(w, _)| w == "天气" || w == "天气不错"),
            "全拼首位之后缺少拆分组合: top={} {:?}",
            top,
            r.candidates.iter().take(10).collect::<Vec<_>>()
        );
    }
}

#[test]
fn full_pinyin_shuo_prefers_exact_syllable_and_has_no_bad_reading() {
    let dict = load_dict();
    let r = decode_pinyin("shuo", &dict);
    let top = r.candidates.first().map(|x| x.0.as_str()).unwrap_or("");
    assert_eq!(top, "说", "全拼 shuo 首位必须是读音精确匹配的“说”: {:?}", r.candidates.iter().take(12).collect::<Vec<_>>());
    // 旧词库把“数”错误标成了 shuo（应为 shu/shǔ/shù），全拼精确匹配时不得把它混进来。
    assert!(
        !r.candidates.iter().any(|(w, _)| w == "数"),
        "shuo 候选里不应出现非本音字“数”: {:?}",
        r.candidates.iter().take(20).collect::<Vec<_>>()
    );
    assert!(dict.char_by_syll.get("shuo").map_or(false, |v| !v.iter().any(|(c, _)| c == "数")));
}


#[test]
fn user_dict_memory_metadata_roundtrip_and_recency_bonus() {
    let mut ud = UserDict::new();
    ud.record_signal(1, "54987464549264248426", "继续清理脏词条", "", LearningSignal::Explicit);
    let key = "54987464549264248426";
    let word = "继续清理脏词条";
    assert_eq!(ud.memory_bonus(1, key, word), 2, "显式选择近期记忆应获得奖励");
    let text = ud.serialize();
    assert!(text.lines().any(|l| l.starts_with("M\t")), "序列化应包含本地记忆 M 行");

    let path = std::env::temp_dir().join("dada_user_dict_memory_test.txt");
    std::fs::write(&path, &text).unwrap();
    let loaded = UserDict::from_file(&path);
    let _ = std::fs::remove_file(&path);
    assert_eq!(loaded.memory_bonus(1, key, word), 2);
    let mem = loaded.memory.get(&format!("1\t{}\t{}", key, word)).expect("记忆条目应恢复");
    assert!(mem.last_used > 0);
    assert_eq!(mem.explicit_hits, 1);
}
