//! 候选内直翻（快捷翻译）端到端测试：走真实按键路径
//! （`DesktopSession::handle_key` → redecode 注入 → build_response 透传注释 →
//! select_candidate 直接上屏），验证：
//!   · 译文插在候选第 2 位、注释为「译」、首选仍是下标 0（空格语义不变）；
//!   · 选中译文直接上屏，不进自学习、不组词；
//!   · QuickTranslate=0 整体关闭；目标语言可配（ja/ko…）；
//!   · 词典未命中不插候选。
//!
//! 背景：weasel 壳时代由 DadaWithWeasel.cpp 实现，自研 Rust 栈迁移时注入端
//! 从未落地（只剩显示端「N.译:」标签和选中端 cmt=="译" 分支）→ 功能"失效"。

use ime_core::decoder::dict::Dict;
use ime_core::decoder::session::DecoderSession;
use ime_core::tsf_proto::DesktopSession;

/// 迷你词库（与 sentence_flow_test 同形状，自给自足不依赖装机词库）。
fn mini_dict() -> Dict {
    let mut d = Dict::default();
    let chars = [
        ("ni", "你", 100u64),
        ("hao", "好", 100),
        ("ming", "明", 100),
        ("tian", "天", 100),
        ("wo", "我", 100),
        ("men", "们", 100),
    ];
    for (syll, ch, w) in chars {
        d.char_by_syll
            .entry(syll.to_string())
            .or_default()
            .push((ch.to_string(), w));
    }
    for (word, spaced) in [("你好", "ni hao"), ("明天", "ming tian"), ("我们", "wo men")] {
        d.word_to_pinyin
            .insert(word.to_string(), (spaced.to_string(), 1000));
        d.word_pool.push(word.to_string());
        let wi = (d.word_pool.len() - 1) as u32;
        let key: String = spaced.split_whitespace().collect();
        d.word_by_pinyin.entry(key).or_default().push((wi, 1000));
    }
    d.rebuild_char_readings();
    d
}

fn fresh() -> DesktopSession {
    let mut dec = DecoderSession::new(mini_dict());
    let p = std::env::temp_dir().join(format!(
        "dada_quicktr_{}_{}.tsv",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    dec.load_user_dict(p.to_string_lossy().as_ref());
    DesktopSession::new(dec)
}

/// 逐键输入一串字母，返回最后一次按键的响应（带候选列表）。
fn type_keys(sess: &mut DesktopSession, keys: &str) -> ime_core::tsf_proto::TsfResponse {
    let mut last = ime_core::tsf_proto::TsfResponse::default();
    for ch in keys.chars() {
        last = sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
    }
    last
}

/// 候选列表里「译」项的位置（没有则 None）。
fn trans_pos(sess: &DesktopSession) -> Option<usize> {
    sess.candidates.iter().position(|(_, c)| c == "译")
}

#[test]
fn translation_sits_at_position_two_with_mark() {
    let mut sess = fresh();
    let r = type_keys(&mut sess, "nihao");
    // 首选必须是 你好（空格语义不被翻译候选改变）
    assert_eq!(r.candidates[0], "你好", "首选候选应保持不变");
    // 译文插在第 2 位，注释「译」
    assert_eq!(r.candidates[1], "hello", "译文应插在候选第 2 位");
    assert_eq!(r.comments[1], "译", "译文候选必须带「译」注释（显示层靠它画 N.译:）");
    assert_eq!(trans_pos(&sess), Some(1), "内部候选表的译项也应在 index 1");
}

#[test]
fn selecting_translation_commits_directly_without_learning() {
    let mut sess = fresh();
    type_keys(&mut sess, "nihao");
    sess.user_dict_dirty = false; // 清掉打字过程的杂音
    // 数字键 2 → 引擎映射 page_offset(0) + 1 → select_candidate(1)
    sess.select_candidate(1);
    let r = sess.build_response();
    assert_eq!(r.commit_text, "hello", "选中译文应原文上屏");
    assert!(sess.pinyin.is_empty(), "译文上屏后拼音缓冲应清空");
    assert!(
        !sess.user_dict_dirty,
        "译文上屏不得触发自学习落盘（译文不是用户选的词）"
    );
    // 再打一个字：候选窗应回到正常拼音候选（无残留译项）
    let r2 = type_keys(&mut sess, "nihao");
    assert_eq!(r2.candidates[0], "你好");
    assert_eq!(r2.candidates[1], "hello", "重新解码后译项应重新注入（不累积）");
}

#[test]
fn space_still_selects_first_candidate() {
    let mut sess = fresh();
    type_keys(&mut sess, "nihao");
    // 空格仍选下标 0（你好），译项不劫持默认上屏
    let r = sess.handle_key(0x20, ' ', false, false, false);
    assert_eq!(r.commit_text, "你好", "空格必须仍上屏首选词");
}

#[test]
fn switch_off_disables_injection() {
    let mut sess = fresh();
    sess.quick_translate = false;
    let r = type_keys(&mut sess, "nihao");
    assert_eq!(trans_pos(&sess), None, "QuickTranslate=0 时不得插译项");
    assert!(
        r.candidates.iter().all(|c| c != "hello"),
        "关闭后候选列表里不应出现译文"
    );
}

#[test]
fn target_lang_configurable() {
    let mut sess = fresh();
    sess.translate_lang = "ja".into();
    let r = type_keys(&mut sess, "nihao");
    assert_eq!(r.candidates[1], "こんにちは", "目标语言 ja 应出日语译文");
    assert_eq!(r.comments[1], "译");

    let mut sess2 = fresh();
    sess2.translate_lang = "ko".into();
    let r2 = type_keys(&mut sess2, "nihao");
    assert_eq!(r2.candidates[1], "안녕하세요", "目标语言 ko 应出韩语译文");
}

#[test]
fn no_dict_hit_no_injection() {
    let mut sess = fresh();
    // 目标语言设成无对应词典的合法码（zh-CN 在 LANG_CODES 里但没有 zh→zh 词典）
    sess.translate_lang = "zh-CN".into();
    let r = type_keys(&mut sess, "nihao");
    assert_eq!(trans_pos(&sess), None, "词典未命中不得插译项");
    assert_eq!(r.comments.iter().filter(|c| *c == "译").count(), 0);
}

#[test]
fn translation_tracks_first_candidate_after_backspace() {
    let mut sess = fresh();
    // nihao → 你好(hello)；退格成 niha → 首选变成什么就译什么
    let r = type_keys(&mut sess, "nihao");
    assert_eq!(r.candidates[1], "hello");
    // 退格一位：niha 的首选若不再是 你好，译项必须跟着换/消失
    sess.handle_key(0x08, '\x08', false, false, false);
    let r2 = sess.build_response();
    let first = r2.candidates[0].clone();
    let expect = ime_core::decoder::translate::translate_local(&first, "en");
    match expect {
        Some(t) => {
            assert_eq!(r2.candidates.get(1).map(|s| s.as_str()), Some(t.as_str()),
                "退格后译项应跟着首选候选走");
            assert_eq!(r2.comments.get(1).map(|s| s.as_str()), Some("译"));
        }
        None => {
            assert_eq!(trans_pos(&sess), None, "新首选无译文时译项应消失");
        }
    }
}
