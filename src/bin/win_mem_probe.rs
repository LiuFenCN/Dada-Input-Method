// 临时诊断：win 端词库真实内存占用（独立进程，模拟 weasel 内 ime_core 加载）
use std::time::{Duration, Instant};
fn main() {
    let dir = std::path::Path::new(r"D:\Program Files\DadaIME\data\decoder");
    let t = Instant::now();
    let dict = ime_core::decoder::dict::Dict::from_rime_dict_dir(dir);
    println!("load elapsed={:?}", t.elapsed());
    let d = &dict;
    println!("syll_set={} char_by_syll={} syll_by_t9={} syll_to_t9={}", d.syll_set.len(),
        d.char_by_syll.values().map(|v| v.len()).sum::<usize>(),
        d.syll_by_t9.values().map(|v| v.len()).sum::<usize>(), d.syll_to_t9.len());
    println!("word_pool={} word_by_pinyin keys={} items={} word_by_t9 keys={} items={}",
        d.word_pool.len(), d.word_by_pinyin.len(), d.word_by_pinyin.values().map(|v| v.len()).sum::<usize>(),
        d.word_by_t9.len(), d.word_by_t9.values().map(|v| v.len()).sum::<usize>());
    println!("word_to_pinyin={} assoc keys={} items={} t9_letter_freq={}",
        d.word_to_pinyin.len(), d.assoc.len(), d.assoc.values().map(|v| v.len()).sum::<usize>(), d.t9_letter_freq.len());
    // 跑一次解码（触发完整路径）
    let mut ss = ime_core::decoder::session::DecoderSession::new(dict);
    for c in "woxiangchifanle".chars() { ss.input_pinyin(&c.to_string()); }
    let cands = ss.pinyin_candidates();
    println!("decode cands={}", cands.len());
    // 保持 8 秒让内存稳定，外部测进程工作集
    println!("STABLE_NOW sleeping 8s...");
    std::thread::sleep(Duration::from_secs(8));
}
