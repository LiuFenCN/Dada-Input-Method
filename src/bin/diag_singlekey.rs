//! 单键自学习诊断：为什么 d→的 进不了候选排序？
//!
//! 逐段打印真实中间状态，而不是靠推理：
//!   1. 用户词典里 key="d" 的条目
//!   2. `syllable_readings_of("的")` 的还原读音顺序（apply_pinyin 就是取第一个以 key 开头的）
//!   3. apply_to 之后，的 到底落在 word_by_pinyin 的哪个键、权重多少
//!   4. 对照：key="l" 的 了（这条用户说已经生效）
use ime_core::decoder::dict::Dict;
use ime_core::decoder::user_dict::UserDict;
use std::path::Path;

fn main() {
    let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
    let udp = r"D:\Program Files\DadaIME\data\user_dict.yaml";

    let ud = UserDict::from_file(Path::new(udp));
    println!("=== 1. 用户词典 key=\"d\" 的条目 ===");
    if let Some(m) = ud.pinyin.get("d") {
        let mut v: Vec<_> = m.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        for (w, c) in v.iter().take(8) {
            println!("    d -> {w:?}  次数 {c}");
        }
    } else {
        println!("    (无 key=\"d\" 的条目)");
    }
    println!("=== 对照 key=\"l\" ===");
    if let Some(m) = ud.pinyin.get("l") {
        let mut v: Vec<_> = m.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        for (w, c) in v.iter().take(8) {
            println!("    l -> {w:?}  次数 {c}");
        }
    }

    let mut dict = Dict::from_rime_dict_dir(dir);

    println!("\n=== 2. 还原读音（按权重降序；apply_pinyin 取第一个以 key 开头的）===");
    for ch in ["的", "了"] {
        let r = dict.syllable_readings_of(ch);
        let key = if ch == "的" { "d" } else { "l" };
        let picked = r
            .iter()
            .find(|x| x.starts_with(key))
            .or_else(|| r.first())
            .cloned()
            .unwrap_or_default();
        println!("    {ch}: 全部读音 {:?}", r.iter().take(6).collect::<Vec<_>>());
        println!("       以 {key:?} 开头者 -> 选中 {picked:?}");
        println!(
            "       char_by_syll 是否含 {picked:?} = {}",
            dict.char_by_syll.contains_key(&picked)
        );
        println!(
            "       \"{key}\" 本身是否在 char_by_syll = {}",
            dict.char_by_syll.contains_key(key)
        );
    }

    println!("\n=== 3. apply_to 之后 的/了 落在哪个键、权重多少 ===");
    ud.apply_to(&mut dict);
    for ch in ["的", "了"] {
        println!("  -- {ch} --");
        for k in ["d", "de", "di", "l", "le", "liao"] {
            if let Some(list) = dict.word_by_pinyin.get(k) {
                if let Some(wi) = list.iter().find(|(wi, _)| dict.word_at(*wi, 0).0 == ch) {
                    println!(
                        "     word_by_pinyin[{k:?}] 有 {ch}  权重 {}",
                        dict.word_at(wi.0, wi.1).1
                    );
                }
            }
        }
    }
    println!("\n  （权重 ≥ 1_000_000_000 表示用户学习项已生效）");
}
