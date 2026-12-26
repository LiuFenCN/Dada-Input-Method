// 单串九键解码探针：打印 decode_t9 的完整候选与中间量，用于定位
// 「某个数字串打不出预期词」这类问题。
//
// 用法：cargo run --release --bin diag_t9_one -- 424242 969426424432653
use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::{decode_t9, split_t9};
use ime_core::decoder::user_dict::UserDict;

fn main() {
    let dir_owned = std::env::var("DADA_T9_DIR")
        .unwrap_or_else(|_| r"F:\work\vswin\dadashurufa\dadaime\dadaime-sdk\src\main\assets\decoder".to_string());
    let dir = std::path::Path::new(&dir_owned);
    let mut dict = Dict::from_rime_dict_dir(dir);
    // 可选：叠加一份用户词库，用来复现「真机（有自学习词）和 PC（无）结果不同」。
    // 用法：用户词库路径放环境变量 DADA_UDICT。
    if let Ok(udp) = std::env::var("DADA_UDICT") {
        let ud = UserDict::from_file(std::path::Path::new(&udp));
        let t = std::time::Instant::now();
        ud.apply_to(&mut dict);
        println!(
            "[用户词库] {} -> P{} T{} E{} assoc{}  static_weight={} 条  {:?}",
            udp,
            ud.pinyin.values().map(|m| m.len()).sum::<usize>(),
            ud.t9.values().map(|m| m.len()).sum::<usize>(),
            ud.english.values().map(|m| m.len()).sum::<usize>(),
            ud.assoc.len(),
            dict.static_weight.len(),
            t.elapsed()
        );
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    // 可选：DADA_T9_KEYS="9694264,244326" 直接 dump 这些九键键下的词条（含有效词频）
    if let Ok(keys) = std::env::var("DADA_T9_KEYS") {
        for k in keys.split(',') {
            println!("==== word_by_t9[{}] ====", k);
            if let Some(list) = dict.word_by_t9.get(k) {
                for (n, (wi, wt)) in list.iter().take(24).enumerate() {
                    println!(
                        "  {:>2}. {} raw={} eff={}{}",
                        n + 1,
                        dict.word_pool[*wi as usize],
                        wt,
                        ime_core::decoder::engine::eff_weight_pub(&dict, *wi, *wt),
                        if dict.colloc_words.contains(wi) { "  [c]" } else { "" }
                    );
                }
                println!("  (共 {} 条)", list.len());
            } else {
                println!("  None");
            }
        }
    }
    let cases: Vec<String> = if args.is_empty() {
        vec!["424242".into(), "4242".into()]
    } else {
        args
    };

    for digits in cases {
        println!("======== digits={} ========", digits);
        let (sylls, pending) = split_t9(&digits, &dict);
        println!("  split_t9 -> {:?} pending={:?}", sylls, pending);
        for s in &sylls {
            if let Some(v) = dict.syll_by_t9.get(s) {
                println!("    seg {} -> {:?}", s, &v.iter().take(6).collect::<Vec<_>>());
            }
        }
        // 整串直接查词库
        if let Some(list) = dict.word_by_t9.get(&digits) {
            println!("  word_by_t9[{}] 共 {} 条:", digits, list.len());
            let names: Vec<String> = list
                .iter()
                .take(40)
                .map(|(wi, wt)| {
                    format!(
                        "{}({}{})",
                        dict.word_pool[*wi as usize],
                        wt,
                        if dict.colloc_words.contains(wi) { ",c" } else { "" }
                    )
                })
                .collect();
            println!("    {:?}", names);
            let hit = list.iter().find(|(wi, _)| dict.word_pool[*wi as usize] == "发面");
            println!("    含「发面」? {:?}", hit.is_some());
        } else {
            println!("  word_by_t9[{}] = None", digits);
        }
        // 「发面」到底挂在哪个键下（诊断词库索引与读音表是否自洽）
        let keys: Vec<String> = dict
            .word_by_t9
            .iter()
            .filter(|(_, l)| {
                l.iter()
                    .any(|(wi, _)| dict.word_pool[*wi as usize] == "发面")
            })
            .map(|(k, _)| k.clone())
            .collect();
        println!(
            "  「发面」词表读音={:?} 九键键={:?}",
            dict.word_to_pinyin.get("发面"),
            keys
        );
        let r = decode_t9(&digits, &dict);
        println!("  composition = {:?}", r.composition);
        println!("  words ({} 条):", r.words.len());
        for (i, (w, wt)) in r.words.iter().take(12).enumerate() {
            let py = dict
                .word_to_pinyin
                .get(w)
                .map(|(p, _)| p.as_str())
                .unwrap_or("-");
            println!("     {}. {} wt={} py={}", i + 1, w, wt, py);
        }
    }
}
