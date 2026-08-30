//! 临时诊断：复现用户报告的三个打字问题（wozhid 截断 / jieduan 翻页 / 单键 l 首位"你"）。
//! 运行：`cargo test --test pinyin_diag -- --nocapture`

use ime_core::decoder::{DecoderSession, Dict, FuzzyConfig};
use std::path::Path;

fn run(tag: &str, fuzzy: &FuzzyConfig, inputs: &[&str]) {
    let dict = Dict::from_rime_dict_dir(Path::new("rime-ice/cn_dicts"));
    let mut sess = DecoderSession::new(dict);
    sess.set_fuzzy_config(fuzzy.clone());
    for s in inputs {
        let comp = sess.input_pinyin(s);
        let cands = sess.pinyin_candidates();
        let syls = sess
            .last_pinyin
            .as_ref()
            .map(|r| r.syllables_pinyin.clone())
            .unwrap_or_default();
        println!("[{tag}] input={s} comp={comp} sylls={:?}", syls);
        println!("  top12 = {:?}", &cands.iter().take(12).collect::<Vec<_>>());
        if s.contains("wozhid") || *s == "l" {
            println!("  ALL  = {:?}", cands.iter().take(30).collect::<Vec<_>>());
        }
    }
}

#[test]
fn diag_word_keys() {
    let dict = Dict::from_rime_dict_dir(Path::new("rime-ice/cn_dicts"));
    for k in ["wozhidao", "wozhidaole", "wozhi", "wozhid", "zhidao"] {
        println!("word_by_pinyin[{k}] = {:?}", dict.word_by_pinyin.get(k).map(|v| v.iter().take(4).collect::<Vec<_>>()));
    }
    // 找出所有以 wozhid 开头的词键（验证前缀匹配需要）
    let mut hits: Vec<(&String, u64)> = Vec::new();
    for (k, v) in dict.word_by_pinyin.iter() {
        if k.starts_with("wozhid") {
            if let Some((w, wt)) = v.first() {
                hits.push((k, *wt));
            }
        }
    }
    println!("keys starting with wozhid: {:?}", hits);
    println!("total word keys = {}", dict.word_by_pinyin.len());
}

#[test]
fn diag_pinyin_win() {
    // Windows 默认 0x53F7：z/zh c/ch s/sh h/f n/l r/l an/ang en/eng in/ing ian/iang uan/uang
    let win = FuzzyConfig {
        z_zh: true,
        c_ch: true,
        s_sh: true,
        g_k: false,
        h_f: true,
        n_l: true,
        r_l: true,
        an_ang: true,
        en_eng: true,
        in_ing: true,
        an_ai: false,
        eng_ong: false,
        ian_iang: true,
        on_ong: false,
        uan_uang: true,
        un_ong: false,
        un_iong: false,
        hui_fei: false,
        huang_wang: false,
    };
    run("win", &win, &["wozhid", "wozhidaole", "jieduan", "l", "wozhi"]);

    // 用户新增反馈：haha 后接一串 h 不续接、wuhuqifei 翻页分词不一致
    run("win", &win, &["hahahhhhhhhhhh", "wuhuqifei", "wuhuqi", "haha", "hahahhhh"]);
}

#[test]
fn diag_remainder_chain() {
    let win = FuzzyConfig {
        z_zh: true,
        c_ch: true,
        s_sh: true,
        h_f: true,
        n_l: true,
        r_l: true,
        an_ang: true,
        en_eng: true,
        in_ing: true,
        ian_iang: true,
        uan_uang: true,
        ..Default::default()
    };
    let dict = Dict::from_rime_dict_dir(Path::new("rime-ice/cn_dicts"));
    let mut sess = DecoderSession::new(dict);
    sess.set_fuzzy_config(win);
    for s in ["hahahhhhhhhhhh", "hahahhhh", "wuhuqifei", "wuhuqi"] {
        let comp = sess.input_pinyin(s);
        let cands = sess.pinyin_candidates();
        let syls = sess
            .last_pinyin
            .as_ref()
            .map(|r| r.syllables_pinyin.clone())
            .unwrap_or_default();
        println!("input={s} comp={comp} sylls={:?}", syls);
        println!("  ALL = {:?}", cands.iter().take(20).collect::<Vec<_>>());
    }
}

#[test]
fn diag_pinyin_all() {
    let dict = Dict::from_rime_dict_dir(Path::new("rime-ice/cn_dicts"));
    let mut sess = DecoderSession::new(dict);
    sess.set_fuzzy_config(FuzzyConfig::all());
    for s in ["wozhid", "wozhidaole", "jieduan", "l"] {
        let comp = sess.input_pinyin(s);
        let cands = sess.pinyin_candidates();
        println!("[all] input={s} comp={comp}");
        println!("  top12 = {:?}", &cands.iter().take(12).collect::<Vec<_>>());
    }
}

#[test]
fn diag_pinyin_nofuzzy() {
    let dict = Dict::from_rime_dict_dir(Path::new("rime-ice/cn_dicts"));
    let mut sess = DecoderSession::new(dict);
    for s in ["wozhid", "wozhidaole", "jieduan", "l"] {
        let comp = sess.input_pinyin(s);
        let cands = sess.pinyin_candidates();
        println!("[no-fuzzy] input={s} comp={comp}");
        println!("  top12 = {:?}", &cands.iter().take(12).collect::<Vec<_>>());
    }
}
