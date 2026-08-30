//! T9 诊断：加载真实 8105 词典（与安卓一致开启全部模糊拼音），
//! 在 Rust 侧逐字复刻 `DecoderEngine` 的 T9 状态机（pendingDigits / t9Forced /
//! t9ActiveSegment），复现用户报告的几类问题并打印解码结果。
//!
//! 运行：`cargo test --test t9_diag -- --nocapture`

use ime_core::decoder::{DecoderSession, Dict, FuzzyConfig};
use std::path::Path;

struct T9 {
    sess: DecoderSession,
    pending: String,
    alts: Vec<Vec<String>>,
    forced: Vec<String>,
    active: usize,
}

impl T9 {
    fn new() -> Self {
        let dict = Dict::from_rime_dict_dir(Path::new("rime-ice/cn_dicts"));
        let mut sess = DecoderSession::new(dict);
        sess.set_fuzzy_config(FuzzyConfig::all());
        T9 {
            sess,
            pending: String::new(),
            alts: Vec::new(),
            forced: Vec::new(),
            active: 0,
        }
    }

    /// 复刻 DecoderEngine.onDigit
    fn digit(&mut self, d: char) {
        if !('2'..='9').contains(&d) {
            return;
        }
        self.pending.push(d);
        let seg = self.sess.append_t9_digit(d);
        self.alts = seg;
        self.forced = self.sess.get_t9_forced();
        let pa = self.sess.get_t9_pending_alts();
        self.active = if !pa.is_empty() {
            self.alts.len().saturating_sub(1)
        } else {
            0
        };
    }

    /// 复刻 DecoderEngine.selectT9SyllableAt(seg, altIndex)
    fn select_at(&mut self, s: usize, alt: usize) {
        if self.alts.is_empty() {
            return;
        }
        let s = s.min(self.alts.len() - 1);
        let alts = self.alts[s].clone();
        if alt >= alts.len() {
            return;
        }
        let chosen = alts[alt].clone();
        let forced: Vec<String> = (0..self.alts.len())
            .map(|i| if i == s { chosen.clone() } else { self.forced.get(i).cloned().unwrap_or_default() })
            .collect();
        self.forced = forced;
        self.sess.set_t9_forced(&self.forced);
        self.alts = self.sess.get_t9_syllables();
        self.active = (s + 1).min(self.alts.len().saturating_sub(1));
    }

    /// 复刻 DecoderEngine.deleteT9
    fn delete(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        self.pending.pop();
        if self.pending.is_empty() {
            self.sess.reset();
            self.alts.clear();
            self.forced.clear();
            self.active = 0;
        } else {
            self.sess.set_t9_pending(&self.pending);
            self.alts = self.sess.get_t9_syllables();
            self.forced = vec![String::new(); self.alts.len()];
            let pa = self.sess.get_t9_pending_alts();
            self.active = if !pa.is_empty() {
                self.alts.len().saturating_sub(1)
            } else {
                0
            };
        }
    }

    fn show(&self, tag: &str) {
        let words = self.sess.get_t9_words();
        let chars = self.sess.get_t9_chars();
        let comp = self.sess.get_t9_composition();
        let pa = self.sess.get_t9_pending_alts();
        println!("--- {tag} | pending={} active={} forced={:?}", self.pending, self.active, self.forced);
        println!("    syllables(alts)={:?}", self.alts);
        println!("    pending_alts={:?}", pa);
        println!("    composition={:?}", comp);
        println!("    words(top12)={:?}", &words.iter().take(12).collect::<Vec<_>>());
        println!("    chars(top12)={:?}", &chars.iter().take(12).collect::<Vec<_>>());
    }
}

fn type_seq(t: &mut T9, seq: &str) {
    for c in seq.chars() {
        if ('2'..='9').contains(&c) {
            t.digit(c);
        }
    }
}

#[test]
fn diag_baseline_nihao() {
    let mut t = T9::new();
    type_seq(&mut t, "64426");
    t.show("baseline 64426 (nihao)");
}

#[test]
fn diag_er_gou() {
    let mut t = T9::new();
    // er = 3(e)7(r) ; gou = 4(g)6(o)8(u) -> 37468
    type_seq(&mut t, "37468");
    t.show("er gou typed 37468 (before selection)");
    // 基准切分为 3|7468（段0="3"）。左栏通过「延展音节 alts」在段0 补出 er(37)，
    // 用户点 er 即触发整串重切分为 er|gou。这里按 er 的索引选择（不固定 alt0=e）。
    let seg0 = &t.alts[0];
    let ei = seg0
        .iter()
        .position(|s| s == "er")
        .expect("Bug2 回归：段0 延展 alts 未提供 er（3+7->37），实际={:?}");
    t.select_at(0, ei);
    t.show("er gou after select seg0=er (extended alt)");
    // 关键回归：选了 er 后，段1 必须能给出 gou（之前卡在 7468=shou，gou 不可选）
    let seg1 = &t.alts[1];
    assert!(
        seg1.iter().any(|s| s == "gou"),
        "Bug2 回归：选 er 后段1 备选未含 gou，实际={:?}",
        seg1
    );
    // 选段1 的 gou -> 期望 "二狗" 进候选前三
    let gi = seg1.iter().position(|s| s == "gou").unwrap();
    t.select_at(1, gi);
    t.show("er gou after select seg1=gou");
    let words = t.sess.get_t9_words();
    // Bug2 核心修复点：选 er 后段1 能给出 gou（之前卡在 7468=shou，gou 永远选不到）。
    // 选 er+gou 后必出现 er-gou 读音的整词——词典里『而够』词频可能高于『二狗』，
    // 二者皆属 er gou 合法解读，断言出现其一即可证明 er gou 已可打出。
    assert!(
        words.iter().take(6).any(|w| w == "二狗" || w == "而够"),
        "Bug2 回归：选 er+gou 后未出现 er-gou 整词（二狗/而够），实际 top6={:?}",
        &words.iter().take(6).collect::<Vec<_>>()
    );
}

#[test]
fn test_split_t9_ergou() {
    use ime_core::decoder::split_t9;
    let dict = Dict::from_rime_dict_dir(Path::new("rime-ice/cn_dicts"));
    // wozhidaoha：段数同为 4 时须选 dao+ha(326|42) 而非 fang+a(3264|2)，
    // 否则下游组词拼不出「我知道哈」。
    let (sylls, _) = split_t9("9694432642", &dict);
    assert!(!sylls.iter().any(|s| s == "3264"), "wozhidaoha 不应把 3264 误并成 fang: {:?}", sylls);
    assert!(sylls.iter().any(|s| s == "326"), "wozhidaoha 应含 dao 段 326: {:?}", sylls);
    // er gou 的基准切分：段数最少+前面段更短 => 3|7468（左栏选 er 由延展 alts 提供，不靠强并 37）
    let (s2, p2) = split_t9("37468", &dict);
    assert_eq!(s2, vec!["3".to_string(), "7468".to_string()], "37468 基准切分应为 3|7468");
    assert!(p2.is_empty());
}

#[test]
fn diag_delete_then_empty() {
    let mut t = T9::new();
    type_seq(&mut t, "64426");
    t.show("before delete");
    t.delete();
    t.show("after delete 1 (-> 6442)");
    t.delete();
    t.show("after delete 2 (-> 644)");
    t.delete();
    t.show("after delete 3 (-> 64)");
    t.delete();
    t.show("after delete 4 (-> 6)");
    t.delete();
    t.show("after delete 5 (-> empty)");
}

#[test]
fn diag_four_key_segment() {
    // 用户：连续打多个子，第一个分词选了三个，还剩一个才对，但上边变成两个（模糊拼音）
    // 模拟：4 个键，默认切成 N 段；锁定第一段(覆盖3键)后观察段数变化
    let mut t = T9::new();
    type_seq(&mut t, "4686"); // g o u ?  -> gou? + ?
    t.show("4-key 4686 typed");
    // 选段0
    t.select_at(0, 0);
    t.show("4-key 4686 after select seg0");
}

#[test]
fn diag_probe_split() {
    use ime_core::decoder::split_t9;
    let dict = Dict::from_rime_dict_dir(Path::new("rime-ice/cn_dicts"));
    for s in ["37468", "4686", "468"] {
        let (sylls, pend) = split_t9(s, &dict);
        println!("split_t9({}) = {:?} pend={:?}", s, sylls, pend);
        for seg in &sylls {
            println!("    seg '{}' -> syll_by_t9 = {:?}", seg, dict.syll_by_t9.get(seg));
        }
    }
    // gou / hou 到底对应哪些数字
    for syl in ["gou", "hou", "er"] {
        println!("syll_to_t9[{}] = {:?}", syl, dict.syll_to_t9.get(syl));
    }
}

#[test]
fn diag_rank_after_select() {
    // 选段后候选是否按所选拼音排列（Bug3）
    let mut t = T9::new();
    type_seq(&mut t, "64426"); // nihao
    t.show("nihao typed");
    let before = t.sess.get_t9_words();
    // 把段0从 ni 改成 mi（64 也可读 mi）
    if let Some(i) = t.alts[0].iter().position(|x| x == "mi") {
        t.select_at(0, i);
        t.show("nihao after forcing seg0=mi");
        let after = t.sess.get_t9_words();
        // 关键回归：强制 mi 后，mi 开头的词（蜜柑/米糕…）必须排到『你好』之前
        assert!(
            after.iter().take(4).any(|w| w.starts_with('蜜') || w.starts_with('米') || w.starts_with('密')),
            "Bug3 回归：强制 mi 后 mi 词未优先，top6={:?}",
            &after.iter().take(6).collect::<Vec<_>>()
        );
        // 且『你好』应被挤到非首位
        assert!(
            after.first().map_or(false, |w| w != "你好"),
            "Bug3 回归：强制 mi 后『你好』仍排首位"
        );
        let _ = before;
    } else {
        panic!("mi not in alts[0]={:?}", t.alts[0]);
    }
}
