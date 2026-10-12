//! 验证假设：引擎多了一步 `set_fuzzy_config`（模糊拼音），它破坏了学习项的排序。
//!
//! 引擎启动顺序：from_rime_dict_dir → Engine::new{ load_user_dict(apply_to) }
//!              → apply_registry_config{ set_fuzzy_config(0x53F7) }
//! 我的上一个诊断只到 apply_to，结果 的 在首位（正确）。
//! 这里补上 apply_fuzzy，看 的 是否掉到第二位（复现引擎现象）。
use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::{decode_pinyin, FuzzyConfig};
use ime_core::decoder::user_dict::UserDict;
use std::path::Path;

fn show(tag: &str, v: &[(String, u64)], n: usize) {
    println!("  {tag}:");
    for (i, (c, w)) in v.iter().take(n).enumerate() {
        println!("     {i:>2}. {c:<4} 权重 {w}");
    }
}

fn main() {
    let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
    let udp = r"D:\Program Files\DadaIME\data\user_dict.yaml";
    let ud = UserDict::from_file(Path::new(udp));

    let mut dict = Dict::from_rime_dict_dir(dir);
    ud.apply_to(&mut dict);

    println!("=== A. 仅 apply_to（无模糊拼音）===");
    show("decode_pinyin(\"d\") 前4", &decode_pinyin("d", &dict).candidates, 4);
    println!(
        "   char_by_syll[\"de\"] 前2: {:?}",
        dict.char_by_syll
            .get("de")
            .map(|l| l.iter().take(2).collect::<Vec<_>>())
    );

    // 引擎在 apply_registry_config 里做的：set_fuzzy_config(0x53F7) → apply_fuzzy
    let cfg = FuzzyConfig {
        z_zh: true, c_ch: true, s_sh: true, g_k: true, h_f: true,
        n_l: true, r_l: true, an_ang: true, en_eng: true, in_ing: true,
        an_ai: true, eng_ong: true, ian_iang: true, on_ong: true,
        uan_uang: true, un_ong: true, un_iong: true, hui_fei: true,
        huang_wang: true,
    };
    dict.apply_fuzzy(&cfg);

    println!("\n=== B. apply_fuzzy 之后（= 引擎实际状态）===");
    show("decode_pinyin(\"d\") 前4", &decode_pinyin("d", &dict).candidates, 4);
    println!(
        "   char_by_syll[\"de\"] 前2: {:?}",
        dict.char_by_syll
            .get("de")
            .map(|l| l.iter().take(2).collect::<Vec<_>>())
    );

    println!("\n=== 判读 ===");
    println!("  A 的 在首位、B 变成都在前 → 确认 apply_fuzzy 破坏了学习项排序");
    println!("  A/B 一致 → 假设不成立，需换方向查（如引擎运行期状态）");
}
