//! 离线复现 Windows 引擎的候选排序：库层 + 会话层（`DesktopSession`）一起打出来。
//!
//! 用法：`diag_poly_check <词库目录> <user_dict> [--rare] [--fuzzy <bits>] <拼音>...`
//!
//! 【为什么必须有 --rare / --fuzzy】实机引擎启动后会把 `core_rare.dict`（45.7 万条）
//! 并进词库，模糊音按注册表 bitmask 开。不带这两个开关的离线诊断看到的是**另一份库**：
//! 只在偏僻库里的词（真不错 18）、偏僻词的排序位置全对不上 —— 用户 2026-10-17 报
//! 「zhenbucuo 首位是振怖挫」时离线却出正确的 真不错，就是这么错开的。
use ime_core::decoder::dict::{self, Dict};
use ime_core::decoder::engine::{decode_pinyin, sentence_candidates, FuzzyConfig};
use ime_core::decoder::session::DecoderSession;
use ime_core::tsf_proto::DesktopSession;
use std::path::Path;

/// 与 `dada_engine.exe::spawn_rare_loader` 同口径：按块把偏僻库并进词库，再重排。
fn merge_rare(dict: &mut Dict, dir: &Path) {
    let path = dir.join("core_rare.dict");
    let Ok(content) = std::fs::read_to_string(&path) else {
        println!("[diag] 未发现 core_rare.dict，偏僻库未合并");
        return;
    };
    let mut idx = dict.word_pool_index();
    let lines: Vec<&str> = content.lines().collect();
    for chunk in lines.chunks(20_000) {
        let block: String = chunk.iter().map(|l| format!("{l}\n")).collect();
        dict::parse_dict_lines(dict, &mut idx, &block);
    }
    dict.reap_after_append();
}

/// 与 `dada_engine.exe::fuzzy_from_bits` 一致（注册表 FuzzyConfig bitmask）
fn fuzzy_from_bits(bits: u32) -> FuzzyConfig {
    FuzzyConfig {
        z_zh: bits & 1 != 0,
        c_ch: bits & 2 != 0,
        s_sh: bits & 4 != 0,
        h_f: bits & 16 != 0,
        n_l: bits & 32 != 0,
        r_l: bits & 64 != 0,
        an_ang: bits & 128 != 0,
        en_eng: bits & 256 != 0,
        in_ing: bits & 512 != 0,
        ian_iang: bits & 4096 != 0,
        uan_uang: bits & 16384 != 0,
        ..FuzzyConfig::empty()
    }
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut rare = false;
    let mut fuzzy_bits: Option<u32> = None;
    let mut rest: Vec<String> = Vec::new();
    let mut it = argv.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--rare" => rare = true,
            "--fuzzy" => {
                let v = it.next().unwrap_or_default();
                let bits = u32::from_str_radix(v.trim_start_matches("0x"), 16)
                    .or_else(|_| v.parse::<u32>())
                    .unwrap_or(0);
                fuzzy_bits = Some(bits);
            }
            _ => rest.push(a),
        }
    }
    let dir_s = rest
        .first()
        .cloned()
        .unwrap_or_else(|| "tools/dictgen/out".to_string());
    let dir = Path::new(&dir_s);
    let udp = rest.get(1).cloned().unwrap_or_default();

    // 只建一份库，口径与实机引擎完全一致：常用库 → 个人词库 → 偏僻库（引擎是后台线程并的）。
    // 会话层每条输入要一个干净的 DecoderSession，所以建好 master 再逐条 clone。
    let mut mdec = DecoderSession::new(Dict::from_rime_dict_dir(dir));
    if !udp.is_empty() {
        mdec.load_user_dict(&udp);
    }
    if rare {
        merge_rare(&mut mdec.dict, dir);
    }
    let dict = mdec.dict;
    println!(
        "[diag] dict = {}  偏僻库合并={}  模糊bits={:?}",
        dir.display(),
        rare,
        fuzzy_bits.unwrap_or(u32::MAX)
    );

    let mut inputs: Vec<String> = [
        "dyifa",
        "dyanjing",
        "diyifa",
        "yifa",
        "nengbun",
        "nijintianchileshenme",
        "wozhidaole",
        "jintiantianqi",
        "nihao",
        "dashu",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    // 词库目录 + user_dict 之后的参数都是要临时加的输入串
    inputs.extend_from_slice(&rest.into_iter().skip(2).collect::<Vec<_>>());
    for input in &inputs {
        let input = input.as_str();
        let r = decode_pinyin(input, &dict);
        print!(
            "\n== {input}  composition={:?} syllables={:?} remainder={:?}",
            r.composition, r.syllables_pinyin, r.remainder
        );
        for (w, wt) in r.candidates.iter().take(8) {
            println!("   库 {w}\t{wt}");
        }
        if input.chars().count() > 4 {
            let (e, _) = sentence_candidates(input, &dict);
            println!("   句: {:?}", e.iter().take(3).collect::<Vec<_>>());
            let segs = ime_core::decoder::engine::best_cover_segments(input, &dict);
            println!("   DP段: {:?}  拼接={}", segs, segs.concat());
        }

        // 会话层 = Windows 前端真正看到的顺序。
        // 【顺序必须和引擎一致】引擎是 from_rime_dict_dir → load_user_dict → **后台线程
        // 才并进偏僻库**。先并库再学词，`learned_only`（按入池序号判定）和词条权重都会变，
        // 离线就会得到一个实机根本不存在的首位 —— zhenbucuo 首次离线复现出「真不错」而
        // 实机是「振怖挫」，差的就是这个顺序。
        // 建库太慢（core+rare 约 45 万条）， master 只建一次，每条输入 clone 一份。
        let sdict = dict.clone();
        let mut dec = DecoderSession::new(sdict);
        dec.set_fuzzy_config(match fuzzy_bits {
            Some(b) => fuzzy_from_bits(b),
            None => FuzzyConfig::all(),
        });
        let mut sess = DesktopSession::new(dec);
        sess.handle_key(0x1B, '\u{1b}', false, false, false);
        for ch in input.chars() {
            sess.handle_key(ch.to_ascii_uppercase() as u32, ch, false, false, false);
        }
        // dec 自 v24x 起改为 Arc<Mutex<DecoderSession>>（多 sid 共享一份词库），
        // 这里必须取锁后再借用词库；拿锁失败（中毒）时退化为空段列表，诊断程序不 panic。
        let segs = match sess.dec.lock() {
            Ok(g) => ime_core::decoder::engine::best_cover_segments(input, &g.dict),
            Err(_) => Vec::new(),
        };
        println!(
            "   会话 pinyin={:?} DP段={:?} 拼接={} → {:?}",
            sess.pinyin,
            segs,
            segs.concat(),
            sess.candidates.iter().take(9).collect::<Vec<_>>()
        );
    }
}
