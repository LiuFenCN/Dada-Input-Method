//! 九键「一个候选 = 整串分词拼音」诊断（任务 #23）
//!
//! 手机截图：composition = "chen bai jin qu"，左侧候选栏**第一条候选**就是字面量
//! "chen bai jin qu"，后面才是 chen / bie / che。
//!
//! 本程序按 JNI `t9SyncState` 的真实装配路径驱动 `DecoderSession`，逐键喂数字，
//! 打印 words / chars / 拼接后的候选，看空格拼音串从哪一条路进候选。
use ime_core::decoder::engine::FuzzyConfig;
use ime_core::decoder::dict::Dict;
use ime_core::decoder::session::DecoderSession;
use std::path::Path;

fn dump(g: &DecoderSession, tag: &str) {
    let w = g.get_t9_words();
    let c = g.get_t9_chars();
    println!("\n----- {tag} -----");
    println!("  composition: {:?}", g.get_t9_composition());
    println!("  digits     : {:?}", g.get_t9_digits());
    println!(
        "  segs       : {:?}",
        g.get_t9_syllables()
            .iter()
            .map(|s| s.join("|"))
            .collect::<Vec<_>>()
    );
    println!("  forced     : {:?}", g.get_t9_forced());
    println!(
        "  segExtra   : {:?}",
        g.get_t9_seg_extra()
            .iter()
            .map(|e| e.iter().map(|(s, l)| format!("{s}:{l}")).collect::<Vec<_>>().join(","))
            .collect::<Vec<_>>()
    );
    println!("  words({}) : {:?}", w.len(), w.iter().take(8).collect::<Vec<_>>());
    println!("  chars({}) : {:?}", c.len(), c.iter().take(8).collect::<Vec<_>>());
    let junk_w: Vec<&String> = w.iter().filter(|s| s.contains(' ')).collect();
    let junk_c: Vec<&String> = c.iter().filter(|s| s.contains(' ')).collect();
    println!("  ▶ words 含空格: {junk_w:?}");
    println!("  ▶ chars 含空格: {junk_c:?}");
}

/// #23 症状判据：某段的备选拼音里出现「带空格的多音节」= 整句分词被当成一段的读音
fn report_space(g: &DecoderSession, seq: &str) -> bool {
    let bad: Vec<String> = g
        .get_t9_syllables()
        .iter()
        .enumerate()
        .flat_map(|(i, alts)| {
            alts.iter()
                .filter(|a| a.contains(' '))
                .map(move |a| format!("段{i}={a}"))
        })
        .collect();
    if bad.is_empty() {
        println!("  ✔ {seq}: 无空格读音");
        return false;
    }
    println!("  ✘ {seq}: comp={:?} 空格读音 {bad:?}", g.get_t9_composition());
    true
}

fn main() {
    let dir = Path::new(r"F:\work\vswin\dadashurufa\dadaime\dadaime-sdk\src\main\assets\decoder");
    // 手机 user_dict.txt（run-as 拉下来的原件）：#23 的复现关键就在这份自学习数据里
    let ud = std::env::args()
        .nth(1)
        .unwrap_or_else(|| r"F:\work\vswin\dadashurufa\__shots\phone_user_dict.txt".to_string());
    let mut dec = DecoderSession::new(Dict::from_rime_dict_dir(dir));
    dec.load_user_dict(&ud);
    dec.set_fuzzy_config(FuzzyConfig::all()); // 安卓 = 全开

    let mut hit = false;
    for seq in ["2436", "94664", "54678", "984874334", "243622454678"] {
        let mut d = DecoderSession::new(Dict::from_rime_dict_dir(dir));
        d.load_user_dict(&ud);
        d.set_fuzzy_config(FuzzyConfig::all());
        println!("\n\n================ 逐键输入 {seq} ================");
        for ch in seq.chars() {
            d.append_t9_digit(ch);
        }
        dump(&d, &format!("输入完毕 {seq}"));
        hit = hit || report_space(&d, seq);
    }

    dump(&dec, "对照：未输入");

    // ---- 词表污染扫描：音节表里混进「带空格的多音节拼音」= 一个"音节"其实是整句分词 ----
    let mut d2 = Dict::from_rime_dict_dir(dir);
    let ud_obj = ime_core::decoder::user_dict::UserDict::from_file(Path::new(&ud));
    ud_obj.apply_to(&mut d2);
    let bad_syll: Vec<&String> = d2.char_by_syll.keys().filter(|k| k.contains(' ')).collect();
    let bad_s2t: Vec<&String> = d2.syll_to_t9.keys().filter(|k| k.contains(' ')).collect();
    let bad_by_t9: Vec<(&String, &Vec<String>)> = d2
        .syll_by_t9
        .iter()
        .filter(|(_, v)| v.iter().any(|s| s.contains(' ')))
        .collect();
    let bad_w2p: Vec<(String, String)> = d2
        .word_to_pinyin
        .iter()
        .filter(|(w, (p, _))| w.chars().count() == 1 && p.split_whitespace().count() > 1)
        .map(|(w, (p, _))| (w.clone(), p.clone()))
        .take(20)
        .collect();
    println!("\n===== 污染扫描 =====");
    println!("  char_by_syll 带空格键 : {bad_syll:?}");
    println!("  syll_to_t9   带空格键 : {bad_s2t:?}");
    println!("  syll_by_t9   带空格值 : {bad_by_t9:?}");
    println!("  单字 word_to_pinyin 多音节: {bad_w2p:?}");

    // ---- 被污染的单字在九键里真正露头的数字段：char_by_t9 首位就是它 ----
    let mut hits: Vec<(String, String)> = Vec::new();
    for (c, (p, _)) in d2.word_to_pinyin.iter() {
        if c.chars().count() != 1 || !p.contains(' ') {
            continue;
        }
        for (k, list) in d2.char_by_t9.iter() {
            if list.first().map(|(w, _)| w == c).unwrap_or(false) {
                hits.push((k.clone(), p.clone()));
                break;
            }
        }
    }
    println!("\n===== 污染单字在九键的落点（{} 处）=====", hits.len());
    for (digits, bad) in hits.iter().take(12) {
        let mut d = DecoderSession::new(Dict::from_rime_dict_dir(dir));
        d.load_user_dict(&ud);
        d.set_fuzzy_config(FuzzyConfig::all());
        for ch in digits.chars() {
            d.append_t9_digit(ch);
        }
        println!("  {digits}（读音被写成 {bad:?}）:");
        hit = report_space(&d, digits) || hit;
    }
    println!("\n>>> 症状总体判定: {}", if hit { "✘ 仍存在空格读音" } else { "✔ 无空格读音" });

    // ---- 手机现场复刻：全拼打完整串却只选了一个单字，再切九键打同一串 ----
    // 截图状态：comp="chen bai jin qu"，左栏首项也是这串（= 一段的读音被写成了整句分词）
    let mut d = DecoderSession::new(Dict::from_rime_dict_dir(dir));
    d.load_user_dict(&ud);
    d.set_fuzzy_config(FuzzyConfig::all());
    d.record_user_choice(0, "chenbaijinqu", "尘", "chen bai jin qu");
    for ch in "243622454678".chars() {
        d.append_t9_digit(ch);
    }
    println!("\n===== 复刻：全拼 chenbaijinqu 选单字「尘」后，九键打 243622454678 =====");
    dump(&d, "九键 243622454678");
    report_space(&d, "243622454678(复刻)");
    println!(
        "  word_to_pinyin[尘] = {:?}",
        d.dict.word_to_pinyin.get("尘").map(|(p, _)| p.clone())
    );
}
