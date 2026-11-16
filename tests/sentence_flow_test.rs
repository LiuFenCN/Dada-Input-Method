//! 句级组合自学习的端到端流程测试：走真实按键路径
//! （`DesktopSession::handle_key` → select_candidate / 符号提交 / 回车），
//! 验证输入框片段链的累积、断句、组合学习与落盘脏标记。

use ime_core::decoder::dict::Dict;
use ime_core::decoder::session::DecoderSession;
use ime_core::tsf_proto::DesktopSession;

/// 迷你词库（与 src/decoder/sentence.rs 测试同形状，自给自足不依赖装机词库）。
fn mini_dict() -> Dict {
    let mut d = Dict::default();
    let chars = [
        ("ni", "你", 100u64),
        ("hao", "好", 100),
        ("ming", "明", 100),
        ("tian", "天", 100),
        ("qu", "去", 100),
        ("gong", "公", 100),
        ("yuan", "园", 100),
        ("men", "们", 100),
        ("wo", "我", 100),
    ];
    for (syll, ch, w) in chars {
        d.char_by_syll
            .entry(syll.to_string())
            .or_default()
            .push((ch.to_string(), w));
    }
    for (word, spaced) in [("你好", "ni hao"), ("明天", "ming tian"), ("公园", "gong yuan")] {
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
        "dada_sentence_flow_{}_{}.tsv",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    dec.load_user_dict(p.to_string_lossy().as_ref());
    DesktopSession::new(dec)
}

/// 逐键输入一串字母（走 handle_key 真实路径）。
fn type_keys(sess: &mut DesktopSession, keys: &str) {
    for ch in keys.chars() {
        sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
    }
}

/// 按空格选首选词，返回上屏文本。
fn press_space(sess: &mut DesktopSession) -> String {
    sess.handle_key(0x20, ' ', false, false, false).commit_text
}

fn has_combo(sess: &DesktopSession, key: &str, word: &str) -> bool {
    // dec 是 Arc<Mutex<DecoderSession>>，必须先取锁再读词库。
    let Ok(dec) = sess.dec.lock() else {
        return false;
    };
    dec.dict
        .word_by_pinyin
        .get(key)
        .map(|l| {
            l.iter()
                .any(|(wi, _)| dec.dict.word_pool[*wi as usize] == word)
        })
        .unwrap_or(false)
}

/// 结算句级学习。`sentence_flush` 现在需要解码器（要写用户词库），
/// 而 `dec` 是 `Arc<Mutex<..>>`：先 clone Arc 再取锁，避免与 `&mut sess` 借用冲突。
fn flush(sess: &mut DesktopSession) {
    let arc = sess.dec.clone();
    let mut d = arc.lock().unwrap_or_else(|e| e.into_inner());
    sess.sentence_flush(&mut d);
}

/// 空闲 tick（模拟 daemon 后台 1s 一次的结算）
fn tick(sess: &mut DesktopSession, now_ms: u64) {
    let arc = sess.dec.clone();
    let mut d = arc.lock().unwrap_or_else(|e| e.into_inner());
    sess.sentence_tick(&mut d, now_ms);
}

/// 完整打一句「我们明天」：两个词分别空格选，句末 flush。
fn type_sentence(sess: &mut DesktopSession) {
    type_keys(sess, "women");
    let w1 = press_space(sess);
    assert!(!w1.is_empty(), "women 空格应上屏首选词");
    type_keys(sess, "mingtian");
    let w2 = press_space(sess);
    assert!(!w2.is_empty(), "mingtian 空格应上屏首选词");
    flush(sess);
}

#[test]
fn two_selections_combo_learned_after_two_rounds() {
    let mut sess = fresh();
    // 第一轮：首次 sighting → 不学组合
    type_sentence(&mut sess);
    assert!(
        !has_combo(&sess, "womenmingtian", "我们明天"),
        "首次 sighting 不得学组合"
    );
    // 第二轮：第二次 sighting → 学到
    type_sentence(&mut sess);
    assert!(
        has_combo(&sess, "womenmingtian", "我们明天"),
        "两轮同样输入后必须学到 我们明天"
    );
    // 学到了要标脏（后台线程才会落盘）
    assert!(sess.user_dict_dirty, "句级学习必须置脏等落盘");
}

#[test]
fn punctuation_commit_breaks_and_learns_default_accept() {
    let mut sess = fresh();
    // 「我们，」：打 women 后直接按逗号 —— 首选词被默认接受 + 标点断句
    type_keys(&mut sess, "women");
    let r = sess.handle_key(0xBC, ',', false, false, false);
    assert_eq!(r.commit_text, "我们，", "符号应提交 首选词+中文逗号");
    // 单片段结算：默认接受的 我们 应被补学（旧路径只学显式选择）
    let w = {
        let Ok(dec) = sess.dec.lock() else {
            panic!("解码器锁中毒，无法校验词库");
        };
        dec.dict
            .word_by_pinyin
            .get("women")
            .map(|l| {
                l.iter()
                    .any(|(wi, _)| dec.dict.word_pool[*wi as usize] == "我们")
            })
            .unwrap_or(false)
    };
    assert!(w, "默认接受的首选词应补学（women → 我们）");
    // 断句后片段链清空：再打 明天 不会与 我们 组合
    type_keys(&mut sess, "mingtian");
    press_space(&mut sess);
    flush(&mut sess);
    assert!(
        !has_combo(&sess, "womenmingtian", "我们明天"),
        "标点两侧不得组合"
    );
}

#[test]
fn enter_commits_raw_pinyin_as_breaker() {
    let mut sess = fresh();
    // 第一句：我们 + 明天（空格选词）
    type_sentence(&mut sess);
    // 回车：输入框里只有拼音原文（字母）→ 断句符，不产生片段
    type_keys(&mut sess, "nihao");
    let r = sess.handle_key(0x0D, '\r', false, false, false);
    assert_eq!(r.commit_text, "nihao", "回车应原文上屏拼音");
    // 回车已触发 flush，片段链应为空（字母串没进链）
    assert_eq!(
        sess.sentence.pending_len(),
        0,
        "回车的原文上屏不应留下片段"
    );
    // 第二轮同样两句 → 组合学到（回车的字母串没污染片段链）
    type_sentence(&mut sess);
    assert!(
        has_combo(&sess, "womenmingtian", "我们明天"),
        "回车的原文上屏不应影响组合学习"
    );
}

#[test]
fn sentence_disabled_switch_works() {
    let mut sess = fresh();
    sess.sentence_enabled = false;
    type_sentence(&mut sess);
    type_sentence(&mut sess);
    assert!(
        !has_combo(&sess, "womenmingtian", "我们明天"),
        "SentenceLearn=0 时句级学习必须整体关闭"
    );
}

#[test]
fn idle_tick_flushes_without_enter() {
    let mut sess = fresh();
    type_keys(&mut sess, "women");
    press_space(&mut sess);
    type_keys(&mut sess, "mingtian");
    press_space(&mut sess);
    // 不发回车/Reset，直接空闲 tick
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    tick(&mut sess, now + 60_000);
    // 再来一轮 + tick
    type_keys(&mut sess, "women");
    press_space(&mut sess);
    type_keys(&mut sess, "mingtian");
    press_space(&mut sess);
    tick(&mut sess, now + 120_000);
    assert!(
        has_combo(&sess, "womenmingtian", "我们明天"),
        "空闲 tick 也应能学到组合"
    );
}
