use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::FuzzyConfig;
use ime_core::decoder::session::DecoderSession;
use std::path::Path;

fn load() -> DecoderSession {
    let dir = Path::new(r"F:\work\vswin\dadashurufa\dadaime\dadaime-sdk\src\main\assets\decoder");
    let mut s = DecoderSession::new(Dict::from_rime_dict_dir(dir));
    s.set_fuzzy_config(FuzzyConfig::all());
    s
}

/// 回归：xiang rang zhong wei ni kan kan 首位必须是「想让 + 真实词（中卫/中尉）…」，
/// 不能拼出「像让 / 中为」；局部纠错变体不能出现「牢牢 / 姥姥」这种叠词噪声。
#[test]
fn t9_compose_prefers_word_pairs_and_left_rail_matches_top() {
    let mut s = load();
    s.set_t9_pending("9426472649466493464526526");
    let words = s.get_t9_words();
    let top = words.first().expect("top candidate");
    assert!(top.starts_with("想让中"), "top={top} words={:?}", &words[..words.len().min(8)]);
    assert!(!top.contains("像让") && !top.contains("中为"), "top={top}");
    assert!(!top.contains("牢牢") && !top.contains("姥姥"), "top={top}");
    assert!(words.iter().take(6).any(|w| w.contains("中尉") || w.contains("中卫") || w.contains("中位") || w.contains("雄伟")));

    s.set_t9_pending("4263252432544829454642892496882482654");
    let top2 = s.get_t9_words().first().cloned().unwrap_or_default();
    assert!(top2.starts_with("高大开发计划"), "top2={top2}");
    let py = s.t9_word_pinyin(&top2);
    assert_eq!(py.len(), 14, "py={:?}", py);
    assert_eq!(py[0], "gao");
    assert_eq!(py[1], "da");
    // 选中左栏当前高亮（首位拆分读音）不应改变首位
    let n = s.get_t9_syllables().len();
    let mut f = vec![String::new(); n];
    f[0] = "gao".into();
    s.set_t9_forced(&f);
    let mut f2 = vec![String::new(); n];
    f2[0] = "gao".into();
    f2[1] = "da".into();
    s.set_t9_forced(&f2);
    assert_eq!(s.get_t9_composition().split_whitespace().take(2).collect::<Vec<_>>(), vec!["gao", "da"]);
    assert!(s.get_t9_words().first().map(|w| w.starts_with("高大开发计划")).unwrap_or(false));
}

#[test]
fn probe_xiang_select() {
    let mut s = load();
    s.set_t9_pending("9426472649466493464526526");
    let n = s.get_t9_syllables().len();
    let mut f = vec![String::new(); n]; f[0] = "xiang".into();
    s.set_t9_forced(&f);
    println!("after xiang segs={:?}", s.get_t9_syllables());
    println!("forced={:?} comp={:?} words={:?}", s.get_t9_forced(), s.get_t9_composition(), s.get_t9_words().iter().take(6).collect::<Vec<_>>());
    let n2 = s.get_t9_syllables().len();
    let mut f2 = vec![String::new(); n2]; f2[0]="xiang".into(); f2[1]="rang".into();
    s.set_t9_forced(&f2);
    println!("after rang segs={:?}", s.get_t9_syllables());
    println!("forced={:?} comp={:?} words={:?}", s.get_t9_forced(), s.get_t9_composition(), s.get_t9_words().iter().take(6).collect::<Vec<_>>());
}
#[test]
fn probe_consume() {
    for forced in [vec![], vec!["xiang","rang","zhong","wei"]] {
        let mut s = load();
        s.set_t9_pending("9426472649466493464526526");
        let n = s.get_t9_syllables().len();
        let mut f = vec![String::new(); n];
        for (i, p) in forced.iter().enumerate() { f[i] = p.to_string(); }
        if !forced.is_empty() { s.set_t9_forced(&f); }
        let ok = s.consume_t9_word("想让中尉");
        println!("forced={:?} ok={} digits={:?} forced_after={:?} segs={:?} comp={:?} words={:?} chars={:?}", forced, ok, s.get_t9_digits(), s.get_t9_forced(), s.get_t9_syllables(), s.get_t9_composition(), s.get_t9_words().iter().take(5).collect::<Vec<_>>(), s.get_t9_chars().iter().take(5).collect::<Vec<_>>());
    }
}
#[test]
fn probe_zhen_mid() {
    let mut s = load();
    let digits = "28486645394364685826524";
    s.set_t9_pending(digits);
    let segs0: Vec<String> = s.get_t9_syllables().iter().map(|v| v.first().cloned().unwrap_or_default()).collect();
    println!("AUTO segs={:?} comp={:?} words={:?}", segs0, s.get_t9_composition(), s.get_t9_words().iter().take(6).collect::<Vec<_>>());
    let n = s.get_t9_syllables().len();
    let idx = segs0.iter().position(|x| x == "zheng").unwrap_or(4);
    let mut f = vec![String::new(); n]; f[idx] = "zhen".into();
    s.set_t9_forced(&f);
    println!("ZHEN idx={} segs={:?} forced={:?} comp={:?} words={:?} chars={:?}", idx, s.get_t9_syllables(), s.get_t9_forced(), s.get_t9_composition(), s.get_t9_words().iter().take(8).collect::<Vec<_>>(), s.get_t9_chars().iter().take(8).collect::<Vec<_>>());
    let comp = s.get_t9_composition();
    assert_eq!(comp, "bu guo ni ke zhen gou luan lai");
    let words = s.get_t9_words();
    assert_eq!(words.first().map(|x| x.as_str()), Some("不过你可真够乱来"), "words={:?}", &words[..words.len().min(4)]);
}

#[test]
fn probe_key468() {
    let dir = Path::new(r"F:\work\vswin\dadashurufa\dadaime\dadaime-sdk\src\main\assets\decoder");
    let dict = Dict::from_rime_dict_dir(dir);
    if let Some(l) = dict.char_by_t9.get("468") {
        let pos = l.iter().position(|(c, _)| c == "够");
        println!("468 len={} gou_pos={:?} top20={:?}", l.len(), pos, l.iter().take(20).map(|x| x.0.as_str()).collect::<Vec<_>>());
    }
    if let Some(l) = dict.char_by_syll.get("gou") {
        println!("gou len={} top10={:?}", l.len(), l.iter().take(10).map(|x| x.0.as_str()).collect::<Vec<_>>());
    }
}
