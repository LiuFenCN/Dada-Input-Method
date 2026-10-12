//! 单键 `l` 首位归属对照：**生僻库追加**是否是元凶。
//!
//! 现象：
//!   · 诊断程序（只 core.dict）           → `l` 首位 了  ✓
//!   · 线上引擎（含 core_rare.dict 后台追加）→ `l` 首位 来  ✗
//! 两者代码相同，差异只在「是否追加了生僻库 + reap_after_append」。
//!
//! 本程序跑两遍：
//!   A) 只 core.dict
//!   B) core.dict + core_rare.dict（分块 2 万行 append，最后 reap_after_append）
//! 对比 `decode_pinyin("l")` 与 `DesktopSession` 的首位。
use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::{decode_pinyin, FuzzyConfig};
use ime_core::decoder::session::DecoderSession;
use ime_core::tsf_proto::DesktopSession;
use std::path::Path;

fn append_rare(dict: &mut Dict, dir: &Path) -> usize {
    let p = dir.join("core_rare.dict");
    let content = match std::fs::read_to_string(&p) {
        Ok(c) => c,
        Err(_) => {
            println!("   （未找到 core_rare.dict）");
            return 0;
        }
    };
    let mut idx = dict.word_pool_index();
    let lines: Vec<&str> = content.lines().collect();
    let mut done = 0usize;
    for chunk in lines.chunks(20_000) {
        let mut block = String::with_capacity(chunk.iter().map(|l| l.len() + 1).sum());
        for l in chunk {
            block.push_str(l);
            block.push('\n');
        }
        ime_core::decoder::dict::parse_dict_lines(dict, &mut idx, &block);
        done += chunk.len();
    }
    dict.reap_after_append();
    done
}

fn reg_fuzzy() -> FuzzyConfig {
    // 与 dada_engine.rs::fuzzy_from_bits(0x53F7) 一致
    // 开：z_zh c_ch s_sh h_f n_l r_l an_ang en_eng in_ing ian_iang uan_uang
    FuzzyConfig {
        z_zh: true, c_ch: true, s_sh: true, g_k: false, h_f: true,
        n_l: true, r_l: true, an_ang: true, en_eng: true, in_ing: true,
        an_ai: false, eng_ong: false, ian_iang: true, on_ong: false,
        uan_uang: true, un_ong: false, un_iong: false, hui_fei: false,
        huang_wang: false,
    }
}

fn probe(tag: &str, dir: &Path, udp: &str, with_rare: bool, exact_fuzzy: bool) {
    println!("\n==================================================");
    println!("{tag}（with_rare={with_rare} exact_fuzzy={exact_fuzzy}）");
    println!("==================================================");
    let mut dict = Dict::from_rime_dict_dir(dir);
    // 【顺序必须与真实引擎一致】Engine::new 先 load_user_dict(apply_to)，
    // 生僻库是**之后**由 spawn_rare_loader 分块 append + reap_after_append。
    let ud = ime_core::decoder::user_dict::UserDict::from_file(Path::new(udp));
    ud.apply_to(&mut dict);
    if with_rare {
        let n = append_rare(&mut dict, dir);
        println!("  已追加生僻库 {n} 行（在 user_dict 之后，与引擎一致）");
    }

    // 复刻会话层的 DP 列表（redecode 用它做「DP 序钉回」）
    {
        let segs = ime_core::decoder::engine::best_cover_segments("l", &dict);
        let mut e: Vec<String> = Vec::new();
        let sent = segs.concat();
        if sent.chars().count() >= 2 { e.push(sent.clone()); }
        for w in &segs { if !e.contains(w) { e.push(w.clone()); } }
        let has_multi = e.iter().any(|w| w.chars().count() >= 2);
        println!("  DP(segs)={:?}", segs);
        println!("  dp_list={:?}  含2+字={} ⇒ 钉回={}", e, has_multi, has_multi);
    }
    let r = decode_pinyin("l", &dict);
    println!("  库层 decode_pinyin(\"l\") 前6:");
    for (i, (c, w)) in r.candidates.iter().take(6).enumerate() {
        println!("      {i}. {c:<4} {w}");
    }

    let mut dec = DecoderSession::new(dict);
    dec.load_user_dict(udp);
    dec.set_fuzzy_config(if exact_fuzzy { reg_fuzzy() } else { FuzzyConfig::all() });
    let mut sess = DesktopSession::new(dec);
    sess.handle_key(0x1B, '\u{1b}', false, false, false);
    sess.handle_key(0x4C, 'l', false, false, false);
    let v: Vec<String> = sess.candidates.iter().take(6).map(|(w, _)| w.clone()).collect();
    println!("  会话层 handle_key('l') 前6: {v:?}");
    println!("  ==> 首位 = {:?}", v.first());
}

fn main() {
    let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
    let udp = r"D:\Program Files\DadaIME\data\user_dict.yaml";
    probe("A1 只 core.dict + fuzzy ALL", dir, udp, false, false);
    probe("A2 只 core.dict + fuzzy 0x53F7(注册表)", dir, udp, false, true);
    probe("B1 +core_rare + fuzzy ALL", dir, udp, true, false);
    probe("B2 +core_rare + fuzzy 0x53F7(注册表)", dir, udp, true, true);
}
