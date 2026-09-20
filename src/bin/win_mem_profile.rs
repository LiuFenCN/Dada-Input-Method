// 词库内存分布统计：加载真实词库后打印各结构条目数与估算内存
use std::time::Instant;

fn mb(b: usize) -> f64 { b as f64 / 1048576.0 }

fn main() {
    let dir = std::path::Path::new(r"D:\Program Files\DadaIME\data\decoder");
    let t = Instant::now();
    let dict = ime_core::decoder::dict::Dict::from_rime_dict_dir(dir);
    println!("load={:?}", t.elapsed());

    let d = &dict;
    let mut total = 0usize;
    let mut line = |name: &str, items: usize, bytes: usize| {
        total += bytes;
        println!("{:<24} {:>10} 项  {:>8.1} MB", name, items, mb(bytes));
    };

    // 粗略估算：HashMap 每条目 ~48B 桶+表项开销（std HashMap），String heap 按 len*1（ASCII）+16B 头
    // char_by_syll: HashMap<String, Vec<(String,u64)>>
    let cbs_items: usize = d.char_by_syll.values().map(|v| v.len()).sum();
    let cbs_keys: usize = d.char_by_syll.iter().map(|(k, _)| 16 + k.len()).sum();
    let cbs_vals: usize = cbs_items * (16 + 8 + 8); // String(16+len) + u64
    line("char_by_syll(键值)", d.char_by_syll.len(), cbs_keys + cbs_vals + d.char_by_syll.len() * 48);

    // word_by_pinyin: HashMap<String, Vec<(u32,u64)>>
    let wbp_items: usize = d.word_by_pinyin.values().map(|v| v.len()).sum();
    let wbp_keys: usize = d.word_by_pinyin.iter().map(|(k, _)| 16 + k.len()).sum();
    line("word_by_pinyin(词池索引)", d.word_by_pinyin.len(), wbp_keys + wbp_items * 16 + d.word_by_pinyin.len() * 48);

    // word_by_t9
    let wbt_items: usize = d.word_by_t9.values().map(|v| v.len()).sum();
    let wbt_keys: usize = d.word_by_t9.iter().map(|(k, _)| 16 + k.len()).sum();
    line("word_by_t9(词池索引)", d.word_by_t9.len(), wbt_keys + wbt_items * 16 + d.word_by_t9.len() * 48);

    // word_pool（构建期反查表 word_pool_idx 已惰性化，不常驻）
    let pool_bytes: usize = d.word_pool.iter().map(|s| 16 + s.len()).sum();
    line("word_pool(字符串池)", d.word_pool.len(), pool_bytes);

    // word_to_pinyin（降采样后）
    let wtp: usize = d.word_to_pinyin.iter().map(|(k, v)| 16 + k.len() + 16 + v.0.len() + 8).sum();
    line("word_to_pinyin", d.word_to_pinyin.len(), wtp + d.word_to_pinyin.len() * 48);

    // syll_set / syll_by_t9 / char_by_t9
    let ss: usize = d.syll_set.iter().map(|s| 16 + s.len()).sum();
    line("syll_set", d.syll_set.len(), ss + d.syll_set.len() * 48);
    let sbt_items: usize = d.syll_by_t9.values().map(|v| v.len()).sum();
    let sbt_keys: usize = d.syll_by_t9.iter().map(|(k, _)| 16 + k.len()).sum();
    line("syll_by_t9", d.syll_by_t9.len(), sbt_keys + sbt_items * (16 + 8) + d.syll_by_t9.len() * 48);
    let cbt_items: usize = d.char_by_t9.values().map(|v| v.len()).sum();
    let cbt_keys: usize = d.char_by_t9.iter().map(|(k, _)| 16 + k.len()).sum();
    line("char_by_t9", d.char_by_t9.len(), cbt_keys + cbt_items * 24 + d.char_by_t9.len() * 48);

    // syll_to_t9
    let stt: usize = d.syll_to_t9.iter().map(|(k, v)| 16 + k.len() + 16 + v.len()).sum();
    line("syll_to_t9", d.syll_to_t9.len(), stt + d.syll_to_t9.len() * 48);

    // assoc: HashMap<char, HashMap<char, u64>>
    let assoc_inner: usize = d.assoc.values().map(|m| m.len() * (8 + 8 + 48) + m.len() * 4).sum();
    let assoc_outer: usize = d.assoc.len() * 48;
    line("assoc(字间关联)", d.assoc.iter().map(|(_, v)| v.len()).sum::<usize>(), assoc_outer + assoc_inner);

    // user_substr
    let us_items: usize = d.user_substr.values().map(|v| v.len()).sum();
    let us_keys: usize = d.user_substr.iter().map(|(k, _)| 16 + k.len()).sum();
    line("user_substr", d.user_substr.len(), us_keys + us_items * 24 + d.user_substr.len() * 48);

    // 其他
    let fsm: usize = d.fuzzy_syll_map.iter().map(|(k, v)| 16 + k.len() + v.len() * 16).sum();
    line("fuzzy_syll_map", d.fuzzy_syll_map.len(), fsm + d.fuzzy_syll_map.len() * 48);
    let ft9: usize = d.fuzzy_t9_map.iter().map(|(k, v)| 16 + k.len() + v.len() * 16).sum();
    line("fuzzy_t9_map", d.fuzzy_t9_map.len(), ft9 + d.fuzzy_t9_map.len() * 48);
    let cw: usize = d.char_weight.len() * (8 + 8 + 48);
    line("char_weight", d.char_weight.len(), cw);
    let kc: usize = d.known_common.len() * (8 + 48);
    line("known_common", d.known_common.len(), kc);

    // Vec 结构
    let wubi: usize = d.wubi_entries.iter().map(|(a, b, _)| 16 + a.len() + 16 + b.len() + 8).sum();
    line("wubi_entries", d.wubi_entries.len(), wubi);
    let en: usize = d.english_words.iter().map(|(a, b, _)| 16 + a.len() + 16 + b.len() + 8).sum();
    line("english_words", d.english_words.len(), en);
    let ee: usize = d.english_extra.iter().map(|(a, b, _)| 16 + a.len() + 16 + b.len() + 8).sum();
    line("english_extra", d.english_extra.len(), ee);
    let st: usize = d.stroke_entries.iter().map(|(_, b)| 8 + 16 + b.len()).sum();
    line("stroke_entries", d.stroke_entries.len(), st);
    let wbc_items: usize = d.word_by_code.values().map(|v| v.len()).sum();
    let wbc_keys: usize = d.word_by_code.iter().map(|(k, _)| 16 + k.len()).sum();
    line("word_by_code", d.word_by_code.len(), wbc_keys + wbc_items * 24 + d.word_by_code.len() * 48);
    let ebi: usize = d.emoji_by_key.values().map(|v| v.len()).sum();
    let ebk: usize = d.emoji_by_key.iter().map(|(k, _)| 16 + k.len()).sum();
    line("emoji_by_key", d.emoji_by_key.len(), ebk + ebi * 24 + d.emoji_by_key.len() * 48);
    let tlf: usize = d.t9_letter_freq.iter().map(|(_, m)| m.len() * 16).sum();
    line("t9_letter_freq", d.t9_letter_freq.len(), tlf);

    println!("{:-<50}", "");
    println!("估算合计: {:>8.1} MB (不含 HashMap 桶数组精确值/分配器保留)", mb(total));

    // 进程实际内存
    let _ss = ime_core::decoder::session::DecoderSession::new(dict);
    println!("session 建立后保持 60s（外部测 PRIV）");
    std::thread::sleep(std::time::Duration::from_secs(60));
}
