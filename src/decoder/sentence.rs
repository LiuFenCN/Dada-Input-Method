//! 句级组合自学习：直接学习「输入框里的内容组合」
//!
//! 【为什么要有这个模块】旧自学习只学「用户显式选中的词」——但一个长句是
//! 许多短词拼出来的，用户往往默认接受首选（或选几刀）就把整句发出去，那些
//! **相邻短词的组合**（我们明天 / 明天去 / 去公园）从来没被学过。下次打
//! "mingtianqu" 时，「明天去」仍然要现拼，甚至拼错。
//!
//! 思路：会话每上屏一个片段（text + 拼音 + 是否显式选择 + 时间）都记下来；
//! 遇到断句（标点 / 回车 / Reset）或空闲 10s 就把这一串片段当一句处理：
//! 1. **默认接受的片段**补一次分词学习（旧路径只学显式选择，见 tsf_proto
//!    符号提交分支——用户打「我们」后直接按逗号，这个词没人认领）；
//! 2. **相邻两个片段组合**成 2..=6 字的词：拼音逐字对齐校验 + 8s 时间窗 +
//!    每句至多 8 个组合；已有词立即 boost，新词要两次 sighting 才学
//!    （防一次手滑把「你。们」学成词）。
//!
//! 只覆盖 PC 全拼/双拼路径（mode=0）；九键/英文不走这里（安卓 T9 有自己的
//! 链路）。所有学习都走 `DecoderSession::record_user_choice`，与显式选词
//! 共用同一套权重/校验/落盘机制，不新开存储格式。

use std::collections::HashMap;

use super::session::DecoderSession;

/// 相邻两片段可组合的最大间隔（ms）：超过说明是两次独立输入，不组句。
const COMBO_WINDOW_MS: u64 = 8_000;
/// 空闲 flush 阈值（ms）：这么久没有新片段认为一句话打完/发送了
/// （用户打完点鼠标发送、切窗，没有 Enter/Reset 也能学到）。
const IDLE_FLUSH_MS: u64 = 10_000;
/// 组合词最大字数（2..=6）：再长就不是「词」而是句子，交给 DP 组句。
const COMBO_MAX_CHARS: usize = 6;
/// 每句最多学多少个组合：防止长句一次灌入太多组合把排序搅乱。
const COMBO_PER_SENTENCE: usize = 8;
/// 新词 sightings 计数表容量上限（防内存无界；超限先丢未达标的）。
const COMBO_CAP: usize = 4096;
/// 【v398】单个会话当前句最多保留的片段数。此前断句符（v385 smart_punct）漏调
/// `sentence_push`，片段链可无限累积；空闲 tick 一次结算几十个会话里的上万片段，
/// 引擎全局锁被占用近 40 秒，所有按键请求超时（用户报「输入法卡死」）。
/// 现在既补回断句，也在这里硬封顶，避免任何路径再次把句级学习拖成阻塞。
const MAX_FRAGS_PER_SESSION: usize = 16;

/// 一个已上屏片段。
#[derive(Clone, Debug)]
struct Fragment {
    /// 上屏的中文文本（CJK 连续段）
    text: String,
    /// 该片段的规范拼音（连续无空格；空 = 拼音未知，如联想选词）
    pinyin: String,
    /// 用户是否显式选择（false = 默认首选 / 原文上屏）
    explicit: bool,
    /// 上屏时间戳（ms）
    ms: u64,
}

/// 句级组合学习器。挂在 `DesktopSession` 上，随会话存活。
pub struct SentenceLearner {
    /// 当前句的片段链（遇 breaker 立即结算并清空）
    frags: Vec<Fragment>,
    /// 新组合词 sightings：词 → 见到次数（≥2 才学）
    combo_counts: HashMap<String, u32>,
    /// 最后一次 push 的时间（空闲判定用）
    last_ms: u64,
}

impl SentenceLearner {
    pub fn new() -> Self {
        Self {
            frags: Vec::new(),
            combo_counts: HashMap::new(),
            last_ms: 0,
        }
    }

    /// 当前是否持有未结算片段。
    pub fn is_empty(&self) -> bool {
        self.frags.is_empty()
    }

    /// 未结算片段数（诊断/测试用）。
    pub fn pending_len(&self) -> usize {
        self.frags.len()
    }

    /// 记录一次上屏提交。`text` 可含非中文（标点/英文/数字）：CJK 连续段成为
    /// 片段，非中文字符是**断句符**——先把已累积的片段链结算（学习），再开新句。
    /// `pinyin` 归该提交的第一个 CJK 段（整串输入就是这个片段的拼音）。
    /// 返回是否学到了新东西（调用方据此置 `user_dict_dirty`）。
    fn push_frag(&mut self, frag: Fragment) {
        // 硬封顶：超限时丢最旧的片段，保证任何一次 learn_group 的工作量有上界。
        if self.frags.len() >= MAX_FRAGS_PER_SESSION {
            let drop_n = self.frags.len() + 1 - MAX_FRAGS_PER_SESSION;
            self.frags.drain(..drop_n);
        }
        self.frags.push(frag);
    }

    pub fn idle_due(&self, now_ms: u64) -> bool {
        !self.frags.is_empty() && now_ms.saturating_sub(self.last_ms) >= IDLE_FLUSH_MS
    }

    pub fn push_commit(
        &mut self,
        text: &str,
        pinyin: &str,
        explicit: bool,
        now_ms: u64,
        dec: &mut DecoderSession,
    ) -> bool {
        self.last_ms = now_ms;
        let mut learned = false;
        let mut run = String::new();
        let mut run_py = String::new();
        let mut py_used = false;
        for ch in text.chars() {
            if is_cjk(ch) {
                run.push(ch);
                if !py_used && !pinyin.is_empty() {
                    run_py.push_str(pinyin);
                    py_used = true;
                }
            } else {
                // 断句符：先收下当前 CJK 段，再结算整句
                if !run.is_empty() {
                    let py = normalize_fragment_pinyin(dec, &run, std::mem::take(&mut run_py));
                    self.push_frag(Fragment {
                        text: std::mem::take(&mut run),
                        pinyin: py,
                        explicit,
                        ms: now_ms,
                    });
                    py_used = false;
                }
                learned |= self.learn_group(dec);
            }
        }
        if !run.is_empty() {
            let py = normalize_fragment_pinyin(dec, &run, run_py);
            self.push_frag(Fragment {
                text: run,
                pinyin: py,
                explicit,
                ms: now_ms,
            });
        }
        learned
    }

    /// 空闲检查：距最后一个片段超过 `IDLE_FLUSH_MS` → 结算。
    pub fn maybe_flush(&mut self, now_ms: u64, dec: &mut DecoderSession) -> bool {
        if self.frags.is_empty() {
            return false;
        }
        if now_ms.saturating_sub(self.last_ms) >= IDLE_FLUSH_MS {
            return self.learn_group(dec);
        }
        false
    }

    /// 【v404】空闲 tick 的增量结算：每次只消费最早一个片段 + 它与下一个片段的
    /// 组合（1s 一个 tick）。旧实现一个 tick 里最多学 16 片段 + 8 个新组合，
    /// 每个新词都要在引擎全局锁内做一次全词库折叠，积少成多会卡住随后到来的按键。
    /// 返回本次是否做出了新学习（驱动 user_dict_dirty）。
    pub fn maybe_flush_step(&mut self, now_ms: u64, dec: &mut DecoderSession) -> bool {
        if self.frags.is_empty() || now_ms.saturating_sub(self.last_ms) < IDLE_FLUSH_MS {
            return false;
        }
        // 【v404 安全门】空闲 tick 只结算「已有词」的词频提升（毫秒级），
        // 新词/新组合需要全词库折叠（数十到数百毫秒），一律留给显式 flush。
        // 否则后台 tick 持引擎锁跑折叠时，用户刚好重新敲下的第一个键就得排队。
        let a = self.frags[0].clone();
        if !a.explicit && !a.pinyin.is_empty() && !a.text.is_empty() {
            if !dec.word_exists_for_fragment(&a.text, &a.pinyin) {
                return false;
            }
        }
        self.frags.remove(0);
        let mut learned = false;
        if !a.explicit && !a.pinyin.is_empty() && !a.text.is_empty() {
            dec.record_user_choice(0, &a.pinyin, &a.text, "");
            learned = true;
        }
        if let Some(b) = self.frags.first().cloned() {
            let mut n_combo = 0usize;
            if self.learn_combo_pair(dec, &a, &b, &mut n_combo, true) {
                learned = true;
            }
        }
        self.trim_combo_counts();
        learned
    }

    /// 立即结算（回车 / Esc / Reset / 退出前）。
    pub fn flush(&mut self, dec: &mut DecoderSession) -> bool {
        self.learn_group(dec)
    }

    /// 把当前片段链当一句学习。
    fn learn_group(&mut self, dec: &mut DecoderSession) -> bool {
        let mut frags = std::mem::take(&mut self.frags);
        if frags.is_empty() {
            return false;
        }
        // 再兜一层：即便旧状态里残留超长片段链，也只结算最近的 MAX 个片段。
        if frags.len() > MAX_FRAGS_PER_SESSION {
            let skip = frags.len() - MAX_FRAGS_PER_SESSION;
            frags.drain(..skip);
        }
        let mut learned = false;
        // ① 默认接受的片段补学分词（显式选择在 select_candidate 里已学过，
        // 这里再学一次会把计数翻倍，只补没人认领的那部分）
        for f in &frags {
            if f.explicit || f.pinyin.is_empty() || f.text.is_empty() {
                continue;
            }
            dec.record_user_choice(0, &f.pinyin, &f.text, "");
            learned = true;
        }
        // ② 相邻两片段组合
        let mut n_combo = 0usize;
        for pair in frags.windows(2) {
            if n_combo >= COMBO_PER_SENTENCE {
                break;
            }
            if self.learn_combo_pair(dec, &pair[0], &pair[1], &mut n_combo, false) {
                learned = true;
            }
        }
        self.trim_combo_counts();
        learned
    }

    fn learn_combo_pair(
        &mut self,
        dec: &mut DecoderSession,
        a: &Fragment,
        b: &Fragment,
        n_combo: &mut usize,
        only_existing: bool,
    ) -> bool {
        if a.pinyin.is_empty() || b.pinyin.is_empty() {
            return false;
        }
        if b.ms.saturating_sub(a.ms) > COMBO_WINDOW_MS {
            return false;
        }
        let word: String = format!("{}{}", a.text, b.text);
        let n = word.chars().count();
        if n < 2 || n > COMBO_MAX_CHARS {
            return false;
        }
        let key: String = format!("{}{}", a.pinyin, b.pinyin);
        // 拼音逐字对齐：每个字都要能用掉自己片段拼音的一个真读音（多音字按
        // 本次输入选读音，不用词频最高读音——否则 行(xing)+书 会被 hang 否掉）。
        if !fragment_pinyin_aligns(&dec.dict, &a.text, &a.pinyin) {
            return false;
        }
        if !fragment_pinyin_aligns(&dec.dict, &b.text, &b.pinyin) {
            return false;
        }
        *n_combo += 1;
        // 【v400】把「相邻两片段」作为这条组合词的拆分提示一起学进去：
        // 之后记忆层去重把它折进更长的已学句时，切法会合并成多种（我们|一起|出去玩）
        let hint = format!("{}|{}", a.text, b.text);
        if dict_has_word_on_key(dec, &key, &word) {
            // 已有词：用户确实这么连打过，直接 boost
            dec.record_user_choice_with_split(0, &key, &word, "", Some(&hint));
            return true;
        }
        if only_existing {
            return false;
        }
        // 新词：两次 sighting 才学（防一次手滑）
        let cnt = self.combo_counts.entry(word.clone()).or_insert(0);
        *cnt += 1;
        if *cnt >= 2 {
            dec.record_user_choice_with_split(0, &key, &word, "", Some(&hint));
            return true;
        }
        false
    }

    fn trim_combo_counts(&mut self) {
        // 计数表容量控制：先丢没达标的，仍超限才整体清空
        if self.combo_counts.len() > COMBO_CAP {
            self.combo_counts.retain(|_, c| *c >= 2);
            if self.combo_counts.len() > COMBO_CAP {
                self.combo_counts.clear();
            }
        }
    }
}

impl Default for SentenceLearner {
    fn default() -> Self {
        Self::new()
    }
}

/// 把片段拼音规范化为词的完整读音（与选词学习同口径：部分输入 x→xing、
/// 多音字按本次输入选读音）。空拼音原样返回。
fn normalize_fragment_pinyin(dec: &DecoderSession, word: &str, pinyin: String) -> String {
    if pinyin.is_empty() {
        return pinyin;
    }
    dec.canonical_fragment_key(word, &pinyin)
}

/// 该 key 下是否已有这个 exact 词（词库静态词或已学词）。
fn dict_has_word_on_key(dec: &DecoderSession, key: &str, word: &str) -> bool {
    let Some(list) = dec.dict.word_by_pinyin.get(key) else {
        return false;
    };
    list.iter()
        .any(|(wi, wt)| dec.dict.word_at(*wi, *wt).0 == word)
}

/// 逐字对齐校验：`text` 的每个字按序消费 `pinyin` 的一个真读音，且必须恰好用完。
/// 生僻字（无读音记录）不否决，与 `Dict::pinyin_key_plausible` 同口径；但拉丁
/// 字母绝不放行（旧版把 `hi` 当音节学出过「你不祖哟玩hi到」）。
fn fragment_pinyin_aligns(dict: &super::dict::Dict, text: &str, pinyin: &str) -> bool {
    let mut rest = pinyin;
    for ch in text.chars() {
        if ch.is_ascii_alphabetic() {
            return false;
        }
        let readings = dict.syllable_readings_of(&ch.to_string());
        if readings.is_empty() {
            // 生僻字：无法校验读音，只要求剩余部分仍是合法小写字母串
            return !rest.is_empty() && rest.chars().all(|c| c.is_ascii_lowercase());
        }
        let Some(r) = readings.iter().find(|r| rest.starts_with(r.as_str())) else {
            return false;
        };
        rest = &rest[r.len()..];
    }
    rest.is_empty()
}

/// 是否汉字（CJK 统一表意文字基本区 + 扩展 A + 兼容区）。
/// 标点（，。！？）、全角空格、拉丁字母、数字都算断句符/非片段。
fn is_cjk(ch: char) -> bool {
    matches!(
        ch,
        '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' | '\u{F900}'..='\u{FAFF}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::dict::Dict;

    /// 迷你词库：你/好/明/天/去/公/园/们/我 + 常用词。
    fn mini_dict() -> Dict {
        let mut d = Dict::default();
        let chars = [
            ("ni", "你", 100u64),
            ("hao", "好", 100),
            ("ming", "明", 100),
            ("tian", "天", 100),
            ("qu", "去", 100),
            ("gong", "公", 100),
            ("yuan", "园", 100),
            ("men", "们", 100),
            ("wo", "我", 100),
            ("xing", "行", 50),
            ("hang", "行", 40),
            ("shu", "书", 100),
            ("yin", "银", 60),
        ];
        for (syll, ch, w) in chars {
            d.char_by_syll
                .entry(syll.to_string())
                .or_default()
                .push((ch.to_string(), w));
        }
        // 已知词（组合学习的「已有词立即 boost」分支用）
        for (word, spaced) in [("你好", "ni hao"), ("明天", "ming tian"), ("公园", "gong yuan")] {
            d.word_to_pinyin
                .insert(word.to_string(), (spaced.to_string(), 1000));
            d.word_pool.push(word.to_string());
            let wi = (d.word_pool.len() - 1) as u32;
            let key: String = spaced.split_whitespace().collect();
            d.word_by_pinyin.entry(key).or_default().push((wi, 1000));
        }
        d.rebuild_char_readings();
        d
    }

    fn dec_with(dict: Dict) -> DecoderSession {
        let mut dec = DecoderSession::new(dict);
        let p = std::env::temp_dir().join(format!(
            "dada_sentence_test_{}_{}.tsv",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        dec.load_user_dict(p.to_string_lossy().as_ref());
        dec
    }

    /// 某拼音键下是否已学到指定词。
    fn has_combo(dec: &DecoderSession, key: &str, word: &str) -> bool {
        dec.dict
            .word_by_pinyin
            .get(key)
            .map(|l| l.iter().any(|(wi, _)| dec.dict.word_pool[*wi as usize] == word))
            .unwrap_or(false)
    }

    #[test]
    fn combo_needs_two_sightings() {
        let mut sl = SentenceLearner::new();
        let mut dec = dec_with(mini_dict());
        let t = 1_000_000u64;
        // 第一句：我们 + 明天（默认接受），句末结算
        assert!(!sl.push_commit("我们", "women", false, t, &mut dec));
        assert!(!sl.push_commit("明天", "mingtian", false, t + 500, &mut dec));
        assert!(sl.flush(&mut dec));
        assert!(
            !has_combo(&dec, "womenmingtian", "我们明天"),
            "首次 sighting 不得学组合"
        );
        // 第二句：同样顺序再打一次 → 第 2 次 sighting → 学
        assert!(!sl.push_commit("我们", "women", false, t + 20_000, &mut dec));
        assert!(!sl.push_commit("明天", "mingtian", false, t + 20_500, &mut dec));
        assert!(sl.flush(&mut dec));
        assert!(
            has_combo(&dec, "womenmingtian", "我们明天"),
            "两次 sighting 后必须学到 我们明天"
        );
    }

    #[test]
    fn punctuation_breaks_group() {
        let mut sl = SentenceLearner::new();
        let mut dec = dec_with(mini_dict());
        let t = 2_000_000u64;
        // 「我们，」：片段 + 断句符 → 即时结算（单片段只补学 我们 本身）
        assert!(sl.push_commit("我们，", "women", false, t, &mut dec));
        assert!(sl.is_empty(), "断句符后片段链必须清空");
        // 新句「明天去」——跨标点的组合两轮也不得出现
        for base in [t, t + 30_000] {
            assert!(!sl.push_commit("明天", "mingtian", false, base + 100, &mut dec));
            assert!(!sl.push_commit("去", "qu", false, base + 200, &mut dec));
            assert!(sl.flush(&mut dec));
        }
        assert!(
            !has_combo(&dec, "womenmingtian", "我们明天"),
            "标点两侧不得组合"
        );
    }

    #[test]
    fn existing_word_boosts_immediately() {
        let mut sl = SentenceLearner::new();
        let mut dec = dec_with(mini_dict());
        let t = 3_000_000u64;
        // 你 + 好 → 你好（词库已有）→ 一次就 boost
        assert!(!sl.push_commit("你", "ni", false, t, &mut dec));
        assert!(!sl.push_commit("好", "hao", false, t + 300, &mut dec));
        assert!(sl.flush(&mut dec));
        let list = &dec.dict.word_by_pinyin["nihao"];
        let (wi, w) = list
            .iter()
            .find(|(wi, _)| dec.dict.word_pool[*wi as usize] == "你好")
            .expect("你好 应仍在 nihao 候选表里");
        assert_eq!(dec.dict.word_pool[*wi as usize], "你好");
        assert!(
            crate::decoder::user_dict::user_learn_count(*w).is_some(),
            "已有词应立即 boost 到自学习档，实际 w={w}"
        );
    }

    #[test]
    fn multi_reading_char_alignment() {
        let mut sl = SentenceLearner::new();
        let mut dec = dec_with(mini_dict());
        let t = 4_000_000u64;
        // 行 读 xing（不是另一个读音 hang）+ 书 → xingshu 必须过校验
        assert!(!sl.push_commit("行", "xing", false, t, &mut dec));
        assert!(!sl.push_commit("书", "shu", false, t + 300, &mut dec));
        assert!(sl.flush(&mut dec));
        assert!(!has_combo(&dec, "xingshu", "行书"), "首次 sighting 不学");
        assert!(!sl.push_commit("行", "xing", false, t + 10_000, &mut dec));
        assert!(!sl.push_commit("书", "shu", false, t + 10_300, &mut dec));
        assert!(sl.flush(&mut dec));
        assert!(
            has_combo(&dec, "xingshu", "行书"),
            "多音字按本次输入读音，行书 应被学到 xingshu 上"
        );
    }

    #[test]
    fn idle_flush_after_ten_seconds() {
        let mut sl = SentenceLearner::new();
        let mut dec = dec_with(mini_dict());
        let t = 5_000_000u64;
        assert!(!sl.push_commit("我们", "women", false, t, &mut dec));
        assert!(!sl.push_commit("明天", "mingtian", false, t + 500, &mut dec));
        // 9s 不到：不结算
        assert!(!sl.maybe_flush(t + 9_000, &mut dec));
        assert!(!sl.is_empty());
        // 10s 到：结算
        assert!(sl.maybe_flush(t + 10_500, &mut dec));
        assert!(sl.is_empty());
    }

    #[test]
    fn time_window_rejects_far_apart_fragments() {
        let mut sl = SentenceLearner::new();
        let mut dec = dec_with(mini_dict());
        let t = 6_000_000u64;
        // 两片段间隔 30s（超过 8s 组合窗）：即使打两轮也不组合
        for base in [t, t + 60_000] {
            assert!(!sl.push_commit("我们", "women", false, base, &mut dec));
            assert!(!sl.push_commit("明天", "mingtian", false, base + 30_000, &mut dec));
            assert!(sl.flush(&mut dec));
        }
        assert!(
            !has_combo(&dec, "womenmingtian", "我们明天"),
            "超过时间窗的相邻片段不得组合"
        );
    }

    #[test]
    fn partial_input_normalized_to_full_pinyin() {
        let mut sl = SentenceLearner::new();
        let mut dec = dec_with(mini_dict());
        let t = 7_000_000u64;
        // 部分输入：wom 选 我们（旧路径 canonical 化到完整读音）
        assert!(!sl.push_commit("我们", "wom", false, t, &mut dec));
        assert!(!sl.push_commit("明天", "mingtian", false, t + 400, &mut dec));
        assert!(sl.flush(&mut dec));
        assert!(
            !has_combo(&dec, "wommingtian", "我们明天"),
            "部分输入不得原样当组合键"
        );
        // 两次后学到的是规范键
        assert!(!sl.push_commit("我们", "wom", false, t + 20_000, &mut dec));
        assert!(!sl.push_commit("明天", "mingtian", false, t + 20_400, &mut dec));
        assert!(sl.flush(&mut dec));
        assert!(
            has_combo(&dec, "womenmingtian", "我们明天"),
            "部分输入应规范化到完整拼音键 womenmingtian"
        );
    }

    #[test]
    fn non_cjk_commit_is_breaker_only() {
        let mut sl = SentenceLearner::new();
        let mut dec = dec_with(mini_dict());
        let t = 8_000_000u64;
        // 英文提交：纯断句符，不产生片段、不学习
        assert!(!sl.push_commit("comfyui,", "", false, t, &mut dec));
        assert!(sl.is_empty());
    }
}
