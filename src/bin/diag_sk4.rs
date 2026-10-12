//! 会话层对比诊断：隔离「谁把 的 挤出首位」。
//!
//! 已知：库层 `decode_pinyin("d")` 首位是 的（正确）；
//!       部署的引擎首位是 都（错误）。
//! 本程序**按引擎的真实装配顺序**驱动 `DesktopSession`（引擎就是用它）：
//!   Dict::from_rime_dict_dir
//!   → DecoderSession::new
//!   → dec.load_user_dict(USER_DICT)          （= Engine::new 里做的）
//!   → dec.set_fuzzy_config(0x53F7)           （= apply_registry_config 里做的）
//!   → DesktopSession::new → handle_key('d')
//! 然后把 sess.candidates 与 decode_pinyin("d") 的输出对比：
//!   · 若二者一致 → 差异在引擎运行期状态（另查）
//!   → 若不一致   → 差异就在 opts 装配层，再往下挖具体函数
use ime_core::decoder::dict::Dict;
use ime_core::decoder::engine::{decode_pinyin, FuzzyConfig};
use ime_core::decoder::session::DecoderSession;
use ime_core::tsf_proto::DesktopSession;
use std::path::Path;

fn show(tag: &str, v: &[(String, u64)], n: usize) {
    println!("  {tag}:");
    for (i, (c, w)) in v.iter().take(n).enumerate() {
        println!("     {i:>2}. {c:<4} {w}");
    }
}

fn main() {
    let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
    let udp = r"D:\Program Files\DadaIME\data\user_dict.yaml";

    let dict = Dict::from_rime_dict_dir(dir);
    let mut dec = DecoderSession::new(dict);
    // 引擎在 Engine::new 里无条件 load（与 v53 注释一致）
    dec.load_user_dict(udp);
    // 引擎在 apply_registry_config 里按注册表开模糊拼音（0x53F7）
    dec.set_fuzzy_config(FuzzyConfig {
        z_zh: true, c_ch: true, s_sh: true, g_k: true, h_f: true,
        n_l: true, r_l: true, an_ang: true, en_eng: true, in_ing: true,
        an_ai: true, eng_ong: true, ian_iang: true, on_ong: true,
        uan_uang: true, un_ong: true, un_iong: true, hui_fei: true,
        huang_wang: true,
    });

    // 库层基准（用同一个已 load 用户词库的 dec 内部 dict 不行，dict 已 move；
    // 这里重新构造一份只做 apply_to 的，作为基准）
    let mut dict2 = Dict::from_rime_dict_dir(dir);
    let ud = ime_core::decoder::user_dict::UserDict::from_file(Path::new(udp));
    ud.apply_to(&mut dict2);
    println!("=== 基准：库层 decode_pinyin(\"d\") ===");
    show("前6", &decode_pinyin("d", &dict2).candidates, 6);

    // 会话层：完全按引擎的调用方式驱动
    let mut sess = DesktopSession::new(dec);
    sess.handle_key(0x1B, '\u{1b}', false, false, false); // Reset
    let resp = sess.handle_key(0x44, 'd', false, false, false);
    println!("\n=== 会话层 DesktopSession.handle_key('d') ===");
    println!("  preedit = {:?}", sess.pinyin);
    println!("  response.candidates 前 8:");
    for (i, c) in resp.candidates.iter().take(8).enumerate() {
        println!("     {i:>2}. {c}");
    }
    println!("  sess.candidates(带高亮标记) 前 8:");
    for (i, (c, tag)) in sess.candidates.iter().take(8).enumerate() {
        println!("     {i:>2}. {c:<6} tag={tag:?}");
    }

    println!("\n=== 判读 ===");
    println!("  会话层首位是 的 → 引擎与外层无关，差异在别处（如 DLL 或运行期状态）");
    println!("  会话层首位是 都 → 差异就在这一层，继续往下挖 redecode/装配代码");
}
