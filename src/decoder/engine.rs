//! 解码引擎：全拼 lattice + 九键 T9 逐音节
//!
//! 这是要替换 Rime 解码的那一层。算法参考 PINYINIME 的音节 lattice /
//! Viterbi 思路与 Rime xlit 的投影思路，但自己实现、完全可控。
//! - 全拼：`decode_pinyin` 做音节 DP 分词 + 词组优选。
//! - 九键：`T9State` 维护 committed(已确认音节)+pending(当前音节数字缓冲)，
//!   支持逐音节输入：先处理当前音节候选，确认后再处理下一节。

use crate::decoder::dict::Dict;
use crate::decoder::keypad::pinyin_to_t9;

/// 全拼解码结果
pub struct PinyinResult {
    /// 默认组词（最优分词路径拼出的文本）
    pub composition: String,
    /// 候选词（优先整词，否则回退到 composition）
    pub candidates: Vec<(String, u64)>,
    /// DP 回溯出的拼音音节序列（按输入先后，如 ["fang","xing"]）。
    /// 供"选前段候选后保留剩余拼音续打"使用：根据所选汉字定位消费到哪个音节，
    /// 从而算出未被消费的尾部拼音。
    pub syllables_pinyin: Vec<String>,
    /// 未解析的尾部拼音（进行中字母，如 "wozhid" 的 "d"）。
    /// 供组字区显示音节分词（"wo zhi d"）时拼在已解析音节之后。
    pub remainder: String,
    /// 【v240】本次解码走了"打错拼音纠错"通道（`fuzzy_edit_correct`），且纠错结果
    /// 已作为中文候选置顶。
    ///
    /// 为什么要往外传：`tsf_proto` 层还有一道独立的「英文直输」判定（形态像英文 +
    /// 尾部残留 ≥3 字母 ⇒ 把原串插回候选首位）。`xuiianjukumulu` 同时满足两边的
    /// 英文判据，结果 proto 层又把原串插回首位，把纠错出来的中文挤到第 2 位 ——
    /// 用户看到的还是"一堆看不懂的字母"。有了这个标志，proto 层就知道"引擎已经
    /// 把这串解释成中文了"，不再回插原文。
    pub edit_fix: bool,
    /// 【v240】纠错得到的候选词（顺序即推荐顺序，最多 4 个）。
    ///
    /// proto 层拿到后**强制置顶**：那里的候选排序按"词读音与输入的前缀匹配长度"，
    /// 而纠错词的读音天生与输入不匹配（`xuiianjukumulu` → `xu bian ju ku mu lu`），
    /// 只能算 0 分，会被一堆单字淹没 —— 引擎置顶了也没用（v240 实测）。
    pub edit_words: Vec<String>,
    /// 【v242】整串被判为**常用英文词**（命中 `en_words` 词表），引擎已把原串置顶。
    ///
    /// 为什么要单独往外传：`tsf_proto` 构建候选时**不沿用引擎的候选顺序** ——
    /// 它自己用 `sentence_candidates` 重算 `exact_dp`，最后还有一段
    /// 「DP 序钉回最前」。引擎插在首位的原串被追加到末尾后又被那段钉序压死，
    /// 实测 `design` 首位仍是「的死」、`time` 首位仍是「题么」。
    /// proto 拿到这个字段后在候选定稿前把原串提到首位并注「英」。
    ///
    /// 与 `edit_fix` 互斥：引擎一旦判定是英文词就不再尝试拼音纠错。
    pub en_literal: Option<String>,
}

/// 模糊拼音规则对（双向等价）。
pub type FuzzyRule = (&'static str, &'static str);

/// 模糊拼音配置：位标门控，避免同时开启所有规则导致歧义爆炸。
#[derive(Clone, Debug, Default)]
pub struct FuzzyConfig {
    pub z_zh: bool,
    pub c_ch: bool,
    pub s_sh: bool,
    pub g_k: bool,
    pub h_f: bool,
    pub n_l: bool,
    pub r_l: bool,
    pub an_ang: bool,
    pub en_eng: bool,
    pub in_ing: bool,
    pub an_ai: bool,
    pub eng_ong: bool,
    pub ian_iang: bool,
    pub on_ong: bool,
    pub uan_uang: bool,
    pub un_ong: bool,
    pub un_iong: bool,
    pub hui_fei: bool,
    pub huang_wang: bool,
}

impl FuzzyConfig {
    /// 全部关闭（默认）。
    pub fn empty() -> Self {
        Self::default()
    }

    /// 全部开启（调试用；UI 应让用户按需勾选）。
    pub fn all() -> Self {
        Self {
            z_zh: true,
            c_ch: true,
            s_sh: true,
            g_k: true,
            h_f: true,
            n_l: true,
            r_l: true,
            an_ang: true,
            en_eng: true,
            in_ing: true,
            an_ai: true,
            eng_ong: true,
            ian_iang: true,
            on_ong: true,
            uan_uang: true,
            un_ong: true,
            un_iong: true,
            hui_fei: true,
            huang_wang: true,
        }
    }

    /// 安卓端默认推荐子集：只保留最常用的平舌/翘舌、n/l、前后鼻音；
    /// 关闭 g/k、h/f、r/l 以及 an/ai、eng/ong、ian/iang、on/ong、uan/uang、
    /// un/ong、un/iong、hui/fei、huang/wang 这些跨韵母/高歧义规则，避免全开时
    /// 候选爆炸（例如 436426 被拆成 he|nian）。
    pub fn recommended() -> Self {
        Self {
            z_zh: true,
            c_ch: true,
            s_sh: true,
            g_k: false,
            h_f: false,
            n_l: true,
            r_l: false,
            an_ang: true,
            en_eng: true,
            in_ing: true,
            an_ai: false,
            eng_ong: false,
            ian_iang: false,
            on_ong: false,
            uan_uang: false,
            un_ong: false,
            un_iong: false,
            hui_fei: false,
            huang_wang: false,
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.z_zh
            && !self.c_ch
            && !self.s_sh
            && !self.g_k
            && !self.h_f
            && !self.n_l
            && !self.r_l
            && !self.an_ang
            && !self.en_eng
            && !self.in_ing
            && !self.an_ai
            && !self.eng_ong
            && !self.ian_iang
            && !self.on_ong
            && !self.uan_uang
            && !self.un_ong
            && !self.un_iong
            && !self.hui_fei
            && !self.huang_wang
    }

    /// 返回当前开启的规则列表（顺序与截图一致）。
    pub fn rules(&self) -> Vec<FuzzyRule> {
        let mut rules = Vec::new();
        if self.z_zh {
            rules.push(("z", "zh"));
        }
        if self.c_ch {
            rules.push(("c", "ch"));
        }
        if self.s_sh {
            rules.push(("s", "sh"));
        }
        if self.g_k {
            rules.push(("g", "k"));
        }
        if self.h_f {
            rules.push(("h", "f"));
        }
        if self.n_l {
            rules.push(("n", "l"));
        }
        if self.r_l {
            rules.push(("r", "l"));
        }
        if self.an_ang {
            rules.push(("an", "ang"));
        }
        if self.en_eng {
            rules.push(("en", "eng"));
        }
        if self.in_ing {
            rules.push(("in", "ing"));
        }
        if self.an_ai {
            rules.push(("an", "ai"));
        }
        if self.eng_ong {
            rules.push(("eng", "ong"));
        }
        if self.ian_iang {
            rules.push(("ian", "iang"));
        }
        if self.on_ong {
            rules.push(("on", "ong"));
        }
        if self.uan_uang {
            rules.push(("uan", "uang"));
        }
        if self.un_ong {
            rules.push(("un", "ong"));
        }
        if self.un_iong {
            rules.push(("un", "iong"));
        }
        if self.hui_fei {
            rules.push(("hui", "fei"));
        }
        if self.huang_wang {
            rules.push(("huang", "wang"));
        }
        rules
    }
}

const MAX_SYLL_LEN: usize = 8;

/// 【哒哒输入法】整串本身是【完整单音节】时，直接以该音节的候选字/词为准，
/// 返回 `(默认提交文本, 候选列表)`；否则返回 None。
///
/// 背景：原逻辑对完整拼音做多音节 DP 组词，会把 "kuang" 拆成 "ku"+"ang"（苦昂）
/// 并让高分的 "ku"+"ang" 覆盖单音节 "kuang"，导致 况/狂/矿/旷/眶/框… 整批单字
/// 被挤出候选。用户输入一个完整单音节时，预期看到该音节的字排在最前。
fn single_syllable_candidates(full: &str, dict: &Dict) -> Option<(String, Vec<(String, u64)>)> {
    // 精确音节插不插得进，直接决定是否走单音节快捷路。
    if !dict.char_by_syll.contains_key(full) && !dict.fuzzy_syll_map.contains_key(full) {
        return None;
    }
    let mut cands: Vec<(String, u64)> = Vec::new();
    let mut comp = String::new();
    // 精确音节内部仍分两层：先列该音节的单字，再列无声调拼音同键的多字词。
    // 两字词（如“西安/西岸/西案”，xi an 去空格后同样是 "xian"）不能混进单字按词频排，
    // 更不能因为个人词库里学过就插到单字前面；用户输入完整单音节 xian 时应先看到
    // 现/先/线/显/限…，拆分两字词排在单字之后。
    let mut exact_chars: Vec<(String, u64)> = Vec::new();
    let mut exact_words: Vec<(String, u64)> = Vec::new();
    // 精确音节优先：用户输入完整音节只取该音节（不走模糊，避免 "kuang" 混进
    // "kuan" 的 宽/款…）。
    if let Some(list) = dict.char_by_syll.get(full) {
        if let Some((c, _w)) = list.first() {
            comp = c.clone();
            exact_chars.push((c.clone(), u64::MAX / 4)); // 默认提交=最高频单字，置顶
        }
        for (c, w) in list.iter().skip(1) {
            exact_chars.push((c.clone(), *w));
        }
        if let Some(words) = dict.word_by_pinyin.get(full) {
            for (wi, ww) in words.iter() {
                exact_words.push(dict.word_at(*wi, *ww));
            }
        }
        exact_chars.sort_by(|a, b| {
            dict.char_rank_weight(&b.0, b.1)
                .cmp(&dict.char_rank_weight(&a.0, a.1))
                .then_with(|| a.0.cmp(&b.0))
        });
        exact_words.sort_by(|a, b| {
            dict.char_rank_weight(&b.0, b.1)
                .cmp(&dict.char_rank_weight(&a.0, a.1))
                .then_with(|| a.0.cmp(&b.0))
        });
        cands.extend(exact_chars);
        cands.extend(exact_words);
        // 模糊等价音节候选殿后：zang(z~zh) 补 zhang 的字（长/张…）、lan(an~ang)
        // 补 lang 的字（狼/浪…）。精确音节仍在最前；模糊关闭时 fuzzy_syll_map 为空，
        // 自然不混入，故 "kuang" 不会被 "kuan" 的 宽/款 淹没。
        if let Some(alts) = dict.fuzzy_syll_map.get(full) {
            let mut fuzzy_chars: Vec<(String, u64)> = Vec::new();
            let mut fuzzy_words: Vec<(String, u64)> = Vec::new();
            for alt in alts {
                if alt == full {
                    continue;
                }
                if let Some(l) = dict.char_by_syll.get(alt) {
                    for (c, w) in l.iter() {
                        fuzzy_chars.push((c.clone(), *w));
                    }
                }
                if let Some(ws) = dict.word_by_pinyin.get(alt) {
                    for (wi, wt) in ws.iter() {
                        fuzzy_words.push(dict.word_at(*wi, *wt));
                    }
                }
            }
            fuzzy_chars.sort_by(|a, b| {
                dict.char_rank_weight(&b.0, b.1)
                    .cmp(&dict.char_rank_weight(&a.0, a.1))
                    .then_with(|| a.0.cmp(&b.0))
            });
            fuzzy_words.sort_by(|a, b| {
                dict.char_rank_weight(&b.0, b.1)
                    .cmp(&dict.char_rank_weight(&a.0, a.1))
                    .then_with(|| a.0.cmp(&b.0))
            });
            cands.extend(fuzzy_chars);
            cands.extend(fuzzy_words);
        }
    } else if let Some(alts) = dict.fuzzy_syll_map.get(full) {
        // 精确查不到、只能靠模糊等价（罕见但合法音节）时，合并各等价音节候选。
        let mut fuzzy_chars: Vec<(String, u64)> = Vec::new();
        let mut fuzzy_words: Vec<(String, u64)> = Vec::new();
        for alt in alts {
            if let Some(list) = dict.char_by_syll.get(alt) {
                if let Some((c, _w)) = list.first() {
                    if comp.is_empty() {
                        comp = c.clone();
                    }
                }
                for (c, w) in list.iter() {
                    fuzzy_chars.push((c.clone(), *w));
                }
                if let Some(words) = dict.word_by_pinyin.get(alt) {
                    for (wi, ww) in words.iter() {
                        fuzzy_words.push(dict.word_at(*wi, *ww));
                    }
                }
            }
        }
        fuzzy_chars.sort_by(|a, b| {
            dict.char_rank_weight(&b.0, b.1)
                .cmp(&dict.char_rank_weight(&a.0, a.1))
                .then_with(|| a.0.cmp(&b.0))
        });
        fuzzy_words.sort_by(|a, b| {
            dict.char_rank_weight(&b.0, b.1)
                .cmp(&dict.char_rank_weight(&a.0, a.1))
                .then_with(|| a.0.cmp(&b.0))
        });
        cands.extend(fuzzy_chars);
        cands.extend(fuzzy_words);
        if !comp.is_empty() {
            cands.push((comp.clone(), u64::MAX / 4));
        }
    }
    if cands.is_empty() {
        return None;
    }
    Some((comp, unique_chars(cands)))
}



/// 始终保留「从首音节起」的词（我知道/我知道了），打字变长也不丢失
fn pin_prefix_words(
    cands: &mut Vec<(String, u64)>,
    sylls: &[String],
    dict: &Dict,
) {
    let mut pins: Vec<(String, u64)> = Vec::new();
    let mut seen: std::collections::HashSet<String> =
        cands.iter().map(|(w, _)| w.clone()).collect();
    let maxk: usize = sylls.len().min(5);
    for k in 2..=maxk {
        let key: String = sylls[..k].concat();
        if let Some(list) = dict.word_by_pinyin.get(&key) {
            if let Some((wi, wt)) = list.first() {
                let w = &dict.word_pool[*wi as usize];
                if seen.insert(w.clone()) {
                    pins.push((w.clone(), u64::MAX / 2 + *wt));
                }
            }
        }
    }
    // 插到最前（句首词优先）。
    // 【v414】若候选首位已是覆盖全部已解析音节的整句（今年的冬天），前缀子词
    // （今年/冬天）只能排在整句之后，不能把它顶下首位；否则尾字母残键一出现，
    // 整句候选就"丢"成子词。
    let lead_is_full_sentence = sylls.len() >= 2
        && cands
            .first()
            .map(|(w, _)| {
                let n = w.chars().count();
                n >= sylls.len() && w.chars().all(|c| !c.is_ascii())
            })
            .unwrap_or(false);
    let base = if lead_is_full_sentence { 1 } else { 0 };
    for (i, (w, wt)) in pins.into_iter().enumerate() {
        cands.insert((base + i).min(cands.len()), (w, wt));
    }
}

/// 尾段/末音节词注入：长句输入时把「想你了」等尾部词插入候选前列
fn inject_tail_words(
    cands: &mut Vec<(String, u64)>,
    sylls: &[String],
    remainder: &str,
    dict: &Dict,
) {
    let mut keys: Vec<String> = Vec::new();
    if remainder.len() >= 3 {
        keys.push(remainder.to_string());
    }
    if sylls.len() >= 1 {
        keys.push(sylls[sylls.len() - 1].clone());
    }
    if sylls.len() >= 2 {
        keys.push(format!("{}{}", sylls[sylls.len() - 2], sylls[sylls.len() - 1]));
    }
    if sylls.len() >= 3 {
        keys.push(format!(
            "{}{}{}",
            sylls[sylls.len() - 3],
            sylls[sylls.len() - 2],
            sylls[sylls.len() - 1]
        ));
    }
    // 只认「完整音节」的尾段，且最多注入 3 个词，避免 知道类/知道鹭 刷屏
    if remainder.len() >= 2 && dict.char_by_syll.contains_key(remainder) {
        keys.push(remainder.to_string());
    }
    let mut seen: std::collections::HashSet<String> =
        cands.iter().map(|(w, _)| w.clone()).collect();
    let mut inject: Vec<(String, u64)> = Vec::new();
    for k in &keys {
        if let Some(list) = dict.word_by_pinyin.get(k) {
            for (wi, wt) in list.iter().take(3) {
                let w = &dict.word_pool[*wi as usize];
                if w.chars().count() >= 2 && seen.insert(w.clone()) {
                    inject.push((w.clone(), u64::MAX / 2 + *wt));
                }
            }
        }
        // 音节/前缀的高频单字：保证 xiangnile 能选出 想/你/了
        if let Some(list) = dict.char_by_syll.get(k.as_str()) {
            for (c, w) in list.iter().take(3) {
                if seen.insert(c.clone()) {
                    inject.push((c.clone(), u64::MAX / 4 + *w));
                }
            }
        }
    }
    // remainder 前缀字（如 hxia → 下/想）
    if remainder.len() >= 2 {
        if let Some(list) = dict.char_by_syll.get(remainder) {
            for (c, w) in list.iter().take(2) {
                if seen.insert(c.clone()) {
                    inject.push((c.clone(), u64::MAX / 4 + *w));
                }
            }
        }
    }
    // 句首选词保留前 4，尾部词跟在后面（避免打乱整句首选）
    //
    // 【音节序·候选左到右】注入内容拆成两组：
    // · **词**（≥2 字）：仍插在 keep 位 —— 保留「xiangnile → 想/你/了」这类
    //   尾段整词的可用性；
    // · **单字**：改到**列表末尾**。旧实现把尾音节（如 pianyi 的 yi）的高频单字
    //   以 `u64::MAX/4 + 词频` 插到第 4 位，直接压过第一音节（pian）的单字 ——
    //   用户报「候选不优先显示第一个分词的结果」正是这条；
    //   而第一音节单字已由上面「已解析音节单字」完整给出，尾音节单字放末尾
    //   仍可翻页取到，不再抢占首位。
    let keep = 4.min(cands.len());
    let (inject_words, inject_chars): (Vec<_>, Vec<_>) =
        inject.into_iter().partition(|(w, _)| w.chars().count() >= 2);
    for (i, (w, wt)) in inject_words.into_iter().enumerate() {
        cands.insert(keep + i, (w, wt));
    }
    for (w, wt) in inject_chars {
        if !cands.iter().any(|(x, _)| x == &w) {
            cands.push((w, wt));
        }
    }
}


/// 长句候选规则：
/// 1) 整句精确词 2) 整串贪心组句（jintian+tianqi+zhen+zaogao）
/// 3) 长→短分词 4) 前缀词 5) 音节/首字母（wom→我/们/吗）
/// 6) 模糊音单独列表（只进首页末位）
pub fn sentence_candidates(
    raw: &str,
    dict: &Dict,
) -> (Vec<String>, Vec<String>) {
    let mut exact: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let push = |exact: &mut Vec<String>,
                    seen: &mut std::collections::HashSet<String>,
                    w: &str| {
        if !w.is_empty() && seen.insert(w.to_string()) {
            exact.push(w.to_string());
        }
    };
    let common: [char; 15] = [
        '我', '你', '他', '她', '它', '的', '了', '是', '在', '有', '真', '吃', '什', '么', '们',
    ];
    let b: Vec<char> = raw.chars().collect();
    let n = b.len();
    let pick_char = |i: usize, l: usize| -> Option<String> {
        if i + l > n {
            return None;
        }
        let sub: String = b[i..i + l].iter().collect();
        let list = dict.char_by_syll.get(sub.as_str())?;
        for (c, _) in list.iter() {
            if c.chars().next().map(|ch| common.contains(&ch)).unwrap_or(false) {
                return Some(c.clone());
            }
        }
        list.first().map(|(c, _)| c.clone())
    };
    let pick_word = |i: usize, l: usize| -> Option<String> {
        if i + l > n {
            return None;
        }
        let sub: String = b[i..i + l].iter().collect();
        let list = dict.word_by_pinyin.get(sub.as_str())?;
        // 组句走的是【输入的连续子串】当键，残串（nengbun）也是键；旧自学习记错
        // 键位的词（能不不能 真读音 nengbubuneng）会在这里被当成整串词组进句子，
        // 再被桌面端 DP 序钉回首位 →「打 nengbun 永远多一个不」。取第一个读音相符的词。
        let (wi, _) = list
            .iter()
            .find(|(wi, _)| dict.pinyin_key_plausible(&dict.word_pool[*wi as usize], &sub))?;
        let mut w = dict.word_pool[*wi as usize].clone();
        if w.chars().count() == 1 {
            if let Some(c) = pick_char(i, l) {
                w = c;
            }
        }
        Some(w)
    };

    if let Some(list) = dict.word_by_pinyin.get(raw) {
        for (wi, _) in list
            .iter()
            .filter(|(wi, _)| dict.pinyin_key_plausible(&dict.word_pool[*wi as usize], raw))
            .take(4)
        {
            push(&mut exact, &mut seen, &dict.word_pool[*wi as usize]);
        }
    }

    // 贪心组句：句首短音节用常用字，其余最长词
    let mut i = 0usize;
    let mut sent = String::new();
    while i < n {
        let mut hit: Option<(usize, String)> = None;
        if i == 0 {
            if let Some(w) = pick_char(0, 2) {
                hit = Some((2, w));
            }
        }
        if hit.is_none() {
            for l in (2..=(n - i).min(24)).rev() {
                if let Some(w) = pick_word(i, l) {
                    hit = Some((l, w));
                    break;
                }
            }
        }
        if hit.is_none() {
            for l in (2..=(n - i).min(6)).rev() {
                if let Some(w) = pick_char(i, l) {
                    hit = Some((l, w));
                    break;
                }
            }
        }
        match hit {
            Some((l, w)) => {
                sent.push_str(&w);
                i += l;
            }
            // 【跳字即终止】原来跳过覆盖不了的字母继续往后组词，候选就成了谎话：
            // 打 dyifa 首位出「依法」、打 dyanjing 出「眼睛」——首字母 d 凭空消失。
            // 只允许【尾部】剩半截音节（nengbun 的 n → 能不，覆盖的是打出来的前缀），
            // 中途覆盖不了就到此为止；真打错的串另有容错通道（tolerant_candidates、
            // 桌面端转置纠错），不该由整句通道假装打对了。
            None => break,
        }
    }
    if sent.chars().count() >= 2 {
        push(&mut exact, &mut seen, &sent);
    }

    // 长→短前缀词
    for k in (2..=n.min(24)).rev() {
        if let Some(w) = pick_word(0, k) {
            push(&mut exact, &mut seen, &w);
        }
        if let Some(w) = pick_char(0, k.min(6)) {
            push(&mut exact, &mut seen, &w);
        }
    }

    // 尾部半截前缀字
    if n >= 2 {
        let tail: String = b[n.saturating_sub(2)..].iter().collect();
        // 【非确定性修复】char_by_syll 是 HashMap，迭代序每进程随机 ⇒ 等权
        // 尾部前缀字的露出顺序跨进程不同（exact_dp 不足 3 条时直接进候选列表）。
        // 收集后按键典序遍历，完全确定。
        let mut tails: Vec<&String> = dict
            .char_by_syll
            .keys()
            .filter(|k| k.starts_with(&tail))
            .collect();
        tails.sort();
        for k in tails {
            if let Some(chars) = dict.char_by_syll.get(k) {
                for (c, _) in chars.iter().take(2) {
                    push(&mut exact, &mut seen, c);
                }
            }
        }
    }

    // 模糊音
    let mut fuzzy: Vec<String> = Vec::new();
    let mut fseen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let head: String = b.iter().take(3).collect();
    // 【非确定性修复】fuzzy_syll_map 迭代序随机 + 下方攒够 6 个就 break ⇒
    // 「留哪 6 个模糊候选」每进程不同。按键典序遍历，完全确定。
    let mut fkeys: Vec<&String> = dict.fuzzy_syll_map.keys().collect();
    fkeys.sort();
    for syl in fkeys {
        let alts = &dict.fuzzy_syll_map[syl];
        if syl.starts_with(&head) || head.starts_with(syl.as_str()) {
            for a in alts.iter().chain(std::iter::once(syl)) {
                if let Some(chars) = dict.char_by_syll.get(a) {
                    for (c, _) in chars.iter().take(1) {
                        if !seen.contains(c) && fseen.insert(c.clone()) {
                            fuzzy.push(c.clone());
                        }
                    }
                }
            }
        }
        if fuzzy.len() >= 6 {
            break;
        }
    }
    (exact, fuzzy)
}



/// 常用字：组句时优先（你/我/他…），避免 泥/呢 顶掉 你
fn is_common_char(c: &str) -> bool {
    const COMMON: [char; 16] = [
        '我', '你', '他', '她', '它', '的', '了', '是', '在', '有', '真', '吃', '什', '么', '们', '饿',
    ];
    c.chars().next().map(|ch| COMMON.contains(&ch)).unwrap_or(false)
}

/// 选单音节字：常用字优先，否则取词频最高
fn pick_syll_char<'a>(list: &'a [(String, u64)]) -> Option<&'a (String, u64)> {
    list.iter()
        .find(|(c, _)| is_common_char(c))
        .or_else(|| list.first())
}

/// 【薄证据、无静态词库支撑的自学习词】——「叶凯士」这类：个人词库里有（选过 1~2 次），
/// 静态词库里查无此词，于是组词时它把整串占成一个"词"，压过用现有词库组合出来的
/// 「也 + 开始」。用户 2026-10-17：「词库没有就应该用现有词去组合，不该给我整出
/// 一个垃圾词」。
///
/// 判据两条都要满足：选中次数 < [`LEARN_MIN_EVIDENCE`]，且 [`Dict::learned_only`]
/// 里有它（静态词库支撑过的词——例如 唯美 294 被选 2 次——不受影响）。
/// 只把它从**整句/整词首位**通道里让位（DP 分段、贪心组词、整串精确命中），
/// 候选列表里照常露出；再选一次攒到 3 次即自动转正。
pub const LEARN_MIN_EVIDENCE: u64 = 3;
pub fn thin_learned_junk(dict: &Dict, w: &str, wt: u64) -> bool {
    crate::decoder::user_dict::user_learn_count(wt).map_or(false, |c| c < LEARN_MIN_EVIDENCE)
        && dict.learned_only.contains(w)
}

/// 【v283】词库查无此词的自学习词，要作为**分段词**参与组句 DP 的最低主动选择次数。
///
/// 分段词是"拼句子的粘合剂"：它会把一段音节占掉，直接改写整句结果，所以不能像
/// 整串精确命中那样「学一两次就放行」。而这类词没有语料词频可比，只能按主动
/// 选择次数判证据 —— `WORD_FLOOR`(4000) 是词频单位，套到次数上等于要求选 4000 次，
/// 不现实（真机上真正常用的自学习词也就几十到几百次：不知道 111、到了 15）。
///
/// 取 10 的依据是**实测分布的两段之间**：误选/一次性词都在个位数
/// （PC 用户词库实录 `P fanle 反了 4` 造成「我想吃反了」、`P weimei 唯美 2`），
/// 而用户真正反复使用的在百次量级。4 次以内多半是误点或试打，不该改写整句。
pub const LEARN_SEG_MIN_PICKS: u64 = 10;

/// 该拼音键下某个词的权重（找不到返回 0）。自学习词经 `UserDict::apply_pinyin`
/// 写进 `word_by_pinyin`，所以这里拿到的就是 `USER_TIER + 次数×USER_BUMP`，
/// 配合 `thin_learned_junk` 能判出「只被选过 1~2 次的自学习串」。
pub fn word_weight_on_key(dict: &Dict, key: &str, w: &str) -> u64 {
    let Some(list) = dict.word_by_pinyin.get(key) else {
        return 0;
    };
    for (wi, wt) in list.iter() {
        if dict.word_pool.get(*wi as usize).map(|s| s.as_str()) == Some(w) {
            return *wt;
        }
    }
    0
}

/// 该拼音键下第一个「静态词库里真实存在、且常用」的词条（跳过纯自学习串）。
///
/// 【词频门槛必须有】实机引擎会把 `core_rare.dict`（45.7 万条，词频中位数只有几十）
/// 并进词库。不加门槛时，打 zhenbucuo 的组合结果是「振怖(245) + 挫」——用冷僻词
/// 拼出用户从没说过的话，反而把正确的「真 + 不错」挤下去（用户 2026-10-17：
/// 「禁止直接给我编造词库」）。门槛取 4000，与分段 DP 的 `WORD_FLOOR` 同口径。
fn first_static_word(dict: &Dict, list: &[(u32, u64)], key: &str) -> Option<(String, u64)> {
    const STATIC_WORD_FLOOR: u64 = 4000;
    list.iter()
        .map(|(wi, wt)| (dict.word_at(*wi, *wt), dict.word_pool.get(*wi as usize).cloned()))
        .filter_map(|((w, wt), pool)| {
            let text = pool.unwrap_or_default();
            if dict.learned_only.contains(&text) || wt < STATIC_WORD_FLOOR {
                return None;
            }
            if !dict.pinyin_key_plausible(&w, key) {
                return None;
            }
            Some((w, wt))
        })
        .next()
}

/// 【静态词库能不能组词】只用**静态词库里真实存在**的词做最长匹配覆盖
/// （`Dict::learned_only` 里的纯自学习串不当词用），返回
/// (覆盖文本, 被词典词覆盖的字数, 段数)。
///
/// 用途：判断这段拼音「用现有词库组合」能组合出什么——`yekaishi` → 也 + 开始
/// （2 字由真词覆盖、2 段）。段数必须 ≥2 才算"组合"：`weimei` 只盖出一个冷僻单词
/// 微没（词频 3689），那不算现有词的组合，不该把用户学过的 唯美 挤下去。
/// 薄证据的自学习垃圾词（叶凯士）只有被这种组合压过时才让位。
pub fn static_word_composition(dict: &Dict, sylls: &[String]) -> Option<(String, usize, usize)> {
    let m = sylls.len();
    if m < 2 {
        return None;
    }
    const MAX_W: usize = 8;
    let mut out = String::new();
    let mut word_chars = 0usize;
    let mut seg_count = 0usize;
    let mut i = 0usize;
    while i < m {
        let mut hit: Option<(String, usize)> = None;
        for k in (2..=MAX_W.min(m - i)).rev() {
            let key: String = sylls[i..i + k].concat();
            if let Some((w, _)) = dict
                .word_by_pinyin
                .get(&key)
                .and_then(|l| first_static_word(dict, l, &key))
            {
                hit = Some((w, k));
                break;
            }
        }
        match hit {
            Some((w, k)) => {
                word_chars += w.chars().count();
                out.push_str(&w);
                i += k;
            }
            None => {
                let c = dict
                    .char_by_syll
                    .get(&sylls[i])
                    .and_then(|l| l.first())
                    .map(|(c, _)| c.clone())?;
                out.push_str(&c);
                i += 1;
            }
        }
        seg_count += 1;
    }
    Some((out, word_chars, seg_count))
}

/// 【薄证据自学习串该不该让位】`thin_learned_junk`（选过 <3 次、静态词库查无此词）
/// 只是必要条件；还要求**现有词库能把它组合成另一个多段结果**（`yekaishi` → 也+开始），
/// 才判该让位。组合不出多段结果的一律维持原样——静态 core.dict 很稀疏，
/// 「词库没有」不等于「垃圾词」（用户学过的 唯美 只能盖出冷僻单词 微没，不让位）。
pub fn learned_junk_outranked(dict: &Dict, sylls: &[String], w: &str, wt: u64) -> bool {
    if !thin_learned_junk(dict, w, wt) {
        return false;
    }
    match static_word_composition(dict, sylls) {
        Some((composed, wc, segs)) => wc > 0 && segs >= 2 && composed != w,
        None => false,
    }
}

/// 选多字词：跳过单音节同音碰撞（提案/天、即安/见）；
/// 过弱词（<4000）不进分段 DP；**整串精确命中**（输入=词拼音）则放行低频词
/// （唯美 294 也必须能成词，否则永远出不来、也学不上）。
fn pick_dp_word(dict: &Dict, sub: &str, is_full_input: bool) -> Option<(String, u64)> {
    // 单音节多字词是同音碰撞，不进 DP
    if dict.char_by_syll.contains_key(sub) {
        return None;
    }
    let list = dict.word_by_pinyin.get(sub)?;
    for (wi, wt) in list.iter() {
        const WORD_FLOOR: u64 = 4000;
        const EXACT_FLOOR: u64 = 50;
        const HIGH_FREQ_CHAR: u64 = 8_000_000;
        const USER_TIER_CAP: u64 = 1_000_000_000;
        let w = dict.word_pool[*wi as usize].clone();
        // 分段 DP 拿【输入子串】当键查词，残串（nengbun）同样能命中记错键位的历史
        // 学习词（能不不能 真读音 nengbubuneng），命中后被当整句钉回候选首位。
        // 读音与子串不相符的词直接跳过，让下一个相符的词来覆盖这段。
        if !dict.pinyin_key_plausible(&w, sub) {
            continue;
        }
        // 【v283】门槛/打分都必须用**有效词频**，不能碰 1e9 分层标记。
        //
        // 分层标记的唯一作用是「候选列表里排在静态词前面」，不代表真实词频。
        // 而本函数是「整句 DP 的词节点入口」，把 1e9 当词频会同时废掉两件事：
        //   · 门槛：只被选过 4 次、词库查无此词的「反了」(`P fanle 反了 4`) 直接
        //     过 `WORD_FLOOR`，成为 DP 的词节点 ⇒ `woxiangchifanle` 被解成
        //     我想|吃|反了（实测首位「我想吃反了」，本该是 我想|吃饭|了）；
        //   · 打分：所有被学过的词的频率分都等于 `ln(1e9)*25 = 518`，频率维不分胜负。
        let eff = eff_weight(dict, *wi, *wt);
        let learned_only = dict.learned_only.contains(&w);
        if is_full_input {
            // 整串精确命中：用户输入的就是这个词本身，学习记录即直接证据，
            // 不需要语料统计支撑 → 维持原始档位（学一两次也得能用）。
            // 回归：`P weimei 唯美 2`（词库查无此词）必须仍占首位。
            if *wt < EXACT_FLOOR {
                continue;
            }
        } else if learned_only {
            // 分段组句：学习词只是"拼句子的粘合剂"，而它没有语料统计支撑，
            // 只能按**主动选择次数**判证据（见 LEARN_SEG_MIN_PICKS）。
            if crate::decoder::user_dict::user_learn_count(*wt).unwrap_or(0) < LEARN_SEG_MIN_PICKS
            {
                continue;
            }
        } else if eff < WORD_FLOOR {
            // 词库收录过的词（静态或"静态+学习"）：照旧按词频门槛
            // （与 `first_static_word` 的 STATIC_WORD_FLOOR 同口径）。
            continue;
        }
        // 低频词（<10000）若拼音前缀是超高频单字音节，让位于字组合；
        // 整串精确命中时跳过该规则（唯美 不该被「为」挡掉）
        if *wt < 10_000 && !is_full_input {
            let bytes: Vec<char> = sub.chars().collect();
            let mut blocked = false;
            for k in 2..bytes.len() {
                let pre: String = bytes[..k].iter().collect();
                if let Some(chars) = dict.char_by_syll.get(pre.as_str()) {
                    let cw = chars.first().map(|(_, w)| *w).unwrap_or(0);
                    if cw > HIGH_FREQ_CHAR && cw < USER_TIER_CAP {
                        blocked = true;
                        break;
                    }
                }
            }
            if blocked {
                continue;
            }
        }
        return Some((w, eff));
    }
    None
}

/// 最优切分 DP：在整串拼音上求「词+字」最优覆盖。
/// 评分（已用 23 组真实句验证）：
/// - 词：拼音长*250 + 字数*80 + ln(词频)*25 - 段罚 400
/// - 字：拼音长*200 + ln(字频)*25 + 常用字 150 - 段罚 400
/// 这样 今天 整词压过 今体+安，你+今天+吃了+什么 压过 泥金+提案。
pub fn best_cover_segments(raw: &str, dict: &Dict) -> Vec<String> {
    let b: Vec<char> = raw.chars().collect();
    let n = b.len();
    if n == 0 {
        return Vec::new();
    }
    // 【完整拼音优先】整串就是一个合法音节：直接出该音节字（dian→点 / xian→现），
    // 绝不拆成 di+an / xi+an（的+按、西安等两字词）压过单音节整串结果。
    //
    // 必须放在「整串精确命中词库」之前：word_by_pinyin 的键是去掉空格的无声调拼音，
    // 两字词“西安/西岸/希安”（xi an → "xian"）与真正的单音节 xian 同键；
    // 若先做整串精确词短路，会直接返回这些两字词，后面的完整音节优先分支永远走不到，
    // 打 xian 首位就成了拆分词（再叠加个人词库里的学习权重更会把“西案”顶到第一）。
    if (2..=6).contains(&n) {
        if let Some(chars) = dict.char_by_syll.get(raw) {
            if let Some((c, _)) = pick_syll_char(chars) {
                return vec![c.clone()];
            }
        }
    }
    // 整串精确命中词库/自学习词（多音节词，如 nihao/zhongguo）：直接整词返回，不再拆段。
    // 否则 3 个自学习短词（地下+成语+勇士）分会压过 1 个整词（地下城与勇士）。
    if let Some((w, _)) = pick_dp_word(dict, raw, true) {
        return vec![w];
    }
    const SEG_PEN: i64 = 400;
    /// 句末/虚词尾：词若以这些字结尾且可拆出独立虚词，则略降权，
    /// 避免「游戏吗」与「打游戏+吗」同分时抢走语气词（da you xi ma）。
    const FUNC_TAIL: [char; 12] = ['的', '了', '吗', '呢', '吧', '啊', '呀', '么', '着', '过', '把', '被'];
    #[derive(Clone)]
    struct St {
        score: i64,
        /// 路径中**最强那一段**的词频得分（`ln(有效词频)*25` 取路径最大值）。
        /// 原来每段各加一次 `ln(wt)*25`，于是段数越多、白拿的频率分越多：
        /// `P zhi 只 38`、`P dao 到 109` 这类高频单字拆成三段，能盖过整段命中的
        /// `P buzhidao 不知道 111`，打 nibuzhidao 首位就成了「你不只到」
        /// （用户 2026-10-17）。频率是「这条路径有多可信」的证据，不该随切分
        /// 碎片数量复利，所以取路径上的最大值。
        ///
        /// ⚠️ v283 试过换成「累计求和 + 固定段罚」（unigram + token 惩罚模型），
        /// 实测**不行**：本 DP 的结构分（`字母数*250 + 字数*80 + 常用字 150 +
        /// 音节加成 240 - 段罚 400`）是为 max 版本手调的，一旦每段都白拿
        /// `ln(词频)*25`（高频字可达 404，已超过 400 的段罚），DP 会塌成
        /// 「我|像|吃|饭|了」「今天|天气|真|早|高」全单字。要换成求和就得整体重调
        /// 结构权重 —— 那不是这次要修的东西，故保留 max，改用**有效词频门槛**
        /// （见 `pick_dp_word`）挡住证据不足的自学习词。
        freq: i64,
        prev: usize,
        word: String,
        wlen: usize,
    }
    let mut dp: Vec<Option<St>> = vec![None; n + 1];
    dp[0] = Some(St {
        score: 0,
        freq: 0,
        prev: 0,
        word: String::new(),
        wlen: 0,
    });
    for i in 0..n {
        let Some(cur) = dp[i].clone() else { continue };
        // 词（2..24 字母）：4 字词拼音可达 15+（shimingzhaohuan），旧上限 12 会
        // 永远扫不到「使命召唤」这类整词，被 拆字/污染词 挤掉
        for l in 2..=(n - i).min(24) {
            let sub: String = b[i..i + l].iter().collect();
            let is_full_input = i == 0 && l == n;
            if let Some((w, wt)) = pick_dp_word(dict, &sub, is_full_input) {
                // 实义词加成：不以虚词收尾的词 +40，使 打游戏+吗 压过 大+游戏吗
                let ends_func = w
                    .chars()
                    .next_back()
                    .map(|c| FUNC_TAIL.contains(&c))
                    .unwrap_or(false);
                let content_bonus: i64 = if ends_func { 0 } else { 40 };
                let sc = cur.score + (l as i64) * 250
                    + (w.chars().count() as i64) * 80
                    + content_bonus
                    - SEG_PEN;
                let freq = cur.freq.max((wt as f64).max(1.0).ln() as i64 * 25);
                let better = match &dp[i + l] {
                    Some(s) => sc + freq > s.score + s.freq,
                    None => true,
                };
                if better {
                    dp[i + l] = Some(St {
                        score: sc,
                        freq,
                        prev: i,
                        word: w,
                        wlen: l,
                    });
                }
            }
        }
        // 单音节字（1..6）：完整音节优先（dian > di+an）。
        // 1 字母音节只认真实存在的 a/o/e（啊/哦/饿），不能把 n/m 等成音节辅音
        // 当单字切进来；但 a/o/e 必须保留，否则句尾「饿了(e|le)」这类合法音节
        // 会让 DP 走不到串尾，整句被截断成「…是不是」并丢掉后面的词。
        for l in 1..=(n - i).min(6) {
            let sub: String = b[i..i + l].iter().collect();
            if l == 1 && !matches!(sub.as_str(), "a" | "o" | "e") {
                continue;
            }
            if let Some(chars) = dict.char_by_syll.get(sub.as_str()) {
                if let Some((c, wt)) = pick_syll_char(chars) {
                    let common = if is_common_char(c) { 150 } else { 0 };
                    // 更长音节加成：整音节要压过被拆成两段的高词频单字
                    let syl_bonus = if l >= 3 { (l as i64) * 80 } else { 0 };
                    let sc = cur.score + (l as i64) * 200
                        + common
                        + syl_bonus
                        - SEG_PEN;
                    // 单字同样用**有效词频**（`T 53 了 405` 会把「了」抬到 1e9 档，
                    // 直接取对数会让它比真实字频还高）。
                    let base = c
                        .chars()
                        .next()
                        .and_then(|ch| dict.char_weight.get(&ch).copied());
                    let freq = cur.freq.max(t9_eff_freq(base, *wt).max(1.0).ln() as i64 * 25);
                    let better = match &dp[i + l] {
                        Some(s) => sc + freq > s.score + s.freq,
                        None => true,
                    };
                    if better {
                        dp[i + l] = Some(St {
                            score: sc,
                            freq,
                            prev: i,
                            word: c.clone(),
                            wlen: l,
                        });
                    }
                }
            }
        }
    }
    // 回溯：从最远可达端点
    let mut end = n;
    while end > 0 && dp[end].is_none() {
        end -= 1;
    }
    let mut segs = Vec::new();
    let mut cur = end;
    while cur > 0 {
        let Some(s) = dp[cur].clone() else { break };
        if !s.word.is_empty() {
            segs.push(s.word);
        }
        cur = s.prev;
    }
    segs.reverse();
    segs
}

/// 用 DP 音节序列组句：相邻音节先拼长词（今天/吃了/什么），再单字
/// 这样 jintian 不会退化成 进+体
pub fn compose_from_syllables(
    sylls: &[String],
    remainder: &str,
    dict: &Dict,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let push = |out: &mut Vec<String>, seen: &mut std::collections::HashSet<String>, w: &str| {
        if !w.is_empty() && seen.insert(w.to_string()) {
            out.push(w.to_string());
        }
    };
    // 1) 整句候选：贪心最长词覆盖全部音节
    let mut i = 0usize;
    let mut sent = String::new();
    let mut ok = true;
    while i < sylls.len() {
        let mut hit: Option<(usize, String)> = None;
        let maxl = (sylls.len() - i).min(6);
        for l in (2..=maxl).rev() {
            let key: String = sylls[i..i + l].concat();
            if let Some(list) = dict.word_by_pinyin.get(&key) {
                if let Some((wi, _)) = list.first() {
                    hit = Some((l, dict.word_pool[*wi as usize].clone()));
                    break;
                }
            }
        }
        if hit.is_none() {
            // 单音节
            let key = sylls[i].clone();
            if let Some(chars) = dict.char_by_syll.get(&key) {
                // 常用字优先
                const COMMON: [char; 15] = [
                    '我', '你', '他', '她', '它', '的', '了', '是', '在', '有', '真', '吃', '什', '么', '们',
                ];
                let c = chars
                    .iter()
                    .find(|(c, _)| c.chars().next().map(|ch| COMMON.contains(&ch)).unwrap_or(false))
                    .or_else(|| chars.first())
                    .map(|(c, _)| c.clone());
                if let Some(c) = c {
                    hit = Some((1, c));
                }
            }
        }
        match hit {
            Some((l, w)) => {
                sent.push_str(&w);
                i += l;
            }
            None => {
                ok = false;
                break;
            }
        }
    }
    if ok && sent.chars().count() >= 2 {
        push(&mut out, &mut seen, &sent);
    }
    // 2) 长词优先：任意连续音节串
    for len in (2..=sylls.len()).rev() {
        for st in 0..=(sylls.len() - len) {
            let key: String = sylls[st..st + len].concat();
            if let Some(list) = dict.word_by_pinyin.get(&key) {
                if let Some((wi, _)) = list.first() {
                    push(&mut out, &mut seen, &dict.word_pool[*wi as usize]);
                }
            }
        }
    }
    // 3) 单字
    for s in sylls {
        if let Some(chars) = dict.char_by_syll.get(s.as_str()) {
            for (c, _) in chars.iter().take(3) {
                push(&mut out, &mut seen, c);
            }
        }
    }
    // 4) 尾部半截（remainder）
    if !remainder.is_empty() {
        for (k, chars) in dict.char_by_syll.iter() {
            if k.starts_with(remainder) {
                for (c, _) in chars.iter().take(2) {
                    push(&mut out, &mut seen, c);
                }
            }
        }
    }
    out
}

/// 整串一个音节都切不出来（`parsed_end == 0`）时，判定用户是不是就想打英文。
///
/// 背景（用户 2026-10-22 报「输入 python 时会有明显问题」）：中文态打 `python`
/// 切不出任何拼音，简拼兜底 + 容错拆分硬凑出「屁用头」「拼音太红你」这类无意义
/// 中文，空格直接上屏垃圾。凡形态像英文单词的串，不该走简拼/容错兜底。
///
/// 英文单词特征（与 `tsf_proto::looks_like_english` 同源，这里做唯一实现）：
/// - 长度 4~15：`py`/`wh` 这类 2~3 字母串是简拼主场，不能判英文
/// - 元音（aeiouy，y 在英文里常作元音如 python/comfy）>= 2
/// - 无 3 个以上连续辅音（`qazwsxedc` 的 zwsx 是 4 连辅）
pub(crate) fn looks_like_english_word(s: &str) -> bool {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() < 4 || chars.len() >= 16 {
        return false;
    }
    let is_vowel = |c: char| "aeiouy".contains(c);
    if chars.iter().filter(|c| is_vowel(**c)).count() < 2 {
        return false;
    }
    let mut run = 0usize;
    for c in &chars {
        if is_vowel(*c) {
            run = 0;
        } else {
            run += 1;
            if run >= 3 {
                return false;
            }
        }
    }
    true
}

/// 该子串能否算作一个**真实音节**（与 DP 切分同口径：单字母只认 a/o/e）。
fn is_real_syllable(sub: &str, dict: &Dict) -> bool {
    if sub.chars().count() == 1 && !matches!(sub, "a" | "o" | "e") {
        return false;
    }
    match dict.fuzzy_syll_map.get(sub) {
        Some(alts) => alts.iter().any(|a| dict.char_by_syll.contains_key(a)),
        None => dict.char_by_syll.contains_key(sub),
    }
}

/// 整串能否**完整**切成音节序列（不允许尾部残留）。
pub(crate) fn can_split_fully(s: &str, dict: &Dict) -> bool {
    split_syllable_count(s, dict).is_some()
}

/// 【v236】回车时必须**原样上屏字母**的 2~3 字母短串（英文短词/缩写）。
///
/// 背景（用户 2026-10-28 报「打 ai 回车出现爱」）：v235 让回车优先上屏候选，
/// 判据是"能切成拼音"，而 `ai` 恰好是最短的单音节拼音之一 ⇒ 被当成中文。
/// 但纯字母串只有 2~3 字母时，拼音切分的证据非常弱，同一串常常是用户要的
/// 英文缩写（`ai`/`ok`/`app`/`api`/`gpu`…），这时**不能**用音节表说话。
///
/// 名单原则：只收"作为中文拼音音节时也高频"才需要冲突 —— 换句话说，凡是
/// 切不成拼音的短串本来就走上屏原文这条路，列进来只是为了把意图写清楚。
/// 明确**不收**高频中文单字音节：`he`（和/喝）、`ye`（也）、`an`（安）、
/// `de`/`le`/`ni`/`wo`/`ma`/`ta`(2 字母) —— 那些用户按回车想要的是汉字。
///
/// 名单外的短串维持 v235 行为（`de`→的、`shi`→是），要加新词直接往这里塞。
pub(crate) fn is_ascii_short_token(s: &str) -> bool {
    const TOKENS: &[&str] = &[
        // 2 字母
        "ai", "ok", "ip", "pc", "tv", "ui", "ux", "go", "no", "up", "us", "in", "on", "my", "is",
        "it", "do", "to", "of", "or", "by", "am", "be", "if", "we", "hd", "vr", "ar", "ml", "os",
        "db", "id", "hi", "qq", "js",
        // 3 字母
        "app", "api", "web", "vue", "git", "mac", "win", "ios", "sdk", "cpu", "gpu", "css", "diy",
        "exe", "png", "jpg", "mp4", "pdf", "doc", "xls", "bat", "cmd", "dll", "tag", "log",
    ];
    TOKENS.iter().any(|t| t.eq_ignore_ascii_case(s))
}

/// 整串能完整切分时返回**最少音节数**，切不动返回 `None`。
///
/// 【v235】用途：判断"这串到底是中文拼音还是英文"。
/// 纯字母串有天然歧义 —— `juese`/`youyou` 是拼音（角色/悠悠），
/// `maya`/`wps`/`time` 是中文输入法用户真正要输的英文。实测规律：
///   · 单音节（tian/shui/chun，4~5 字母）几乎只可能是中文；
///   · 多音节且 ≥5 字母（nihao/juese/zhezhong/xiangyou）也是中文；
///   · 2~4 字母却能"凑"成多音节（ma|ya、ti|me、w|p|s）= 用户在打英文缩写/单词。
/// 回车据此决定"上屏候选"还是"上屏原文"，两边都不误伤。
pub(crate) fn split_syllable_count(s: &str, dict: &Dict) -> Option<usize> {
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    if n == 0 {
        return None;
    }
    // best[i] = 走到第 i 个字符所需的最少音节数（u32::MAX = 不可达）
    let mut best = vec![u32::MAX; n + 1];
    best[0] = 0;
    for i in 0..n {
        if best[i] == u32::MAX {
            continue;
        }
        let mut end = i + 1;
        while end <= n && end - i <= MAX_SYLL_LEN {
            let sub: String = chars[i..end].iter().collect();
            if is_real_syllable(&sub, dict) {
                let c = best[i] + 1;
                if c < best[end] {
                    best[end] = c;
                }
            }
            end += 1;
        }
    }
    if best[n] == u32::MAX {
        None
    } else {
        Some(best[n] as usize)
    }
}

/// 【v234→v241】相邻字符换序纠错：`donghau` → `donghua`、`nihoa` → `nihao`。
///
/// 两条来历：
///   · v234：多连接并发写同一会话时，相邻两键可能被交换落库 —— 日志里
///     `z,h,e,z,h,o,n,g` 变成 `z h e h z o n g`（两键间隔仅 15ms，人手按不出）。
///     并发根因已在 DLL 侧修掉（进程级单连接），这里留作兜底。
///   · v241：用户 2026-10-30 报障「打动画打成了 donghau，很明显 hua 成了 hau，
///     这时可以先尝试调换字母顺序来匹配正确分词」—— 同一条路，只是成因是手快滚键。
///
/// 就 **只换一对相邻字符**（n-1 种），然后按两个判据决定要不要采纳：
///   · 原串**切不完整** → 换位后能完整切分即采纳（`donghau`、`zhaung`）；
///   · 原串**能切但凑得难看** → 换位后**音节数严格减少**才采纳（`nihoa` 的
///     `ni|o|ha` 3 个音节 → `ni|hao` 2 个）。
///
/// 第二条判据是这套机制**不误伤正常输入**的关键：`xian`（1 音节）换位得 `xina`
/// （`xi|na` 2 音节）反而更差 ⇒ 不动；`hello`/`world`/`time`/`maya` 换位后无可
/// 完整切分 ⇒ 原样。所以这里**刻意不做** `looks_like_english_word` 预筛（v234 时
/// 有，结果 `zhaung` 这种不像英文的串被漏掉），安全性由"严格更优"本身保证。
/// `single_only`：只接受**换位后是单个音节**的结果。调用方在"开头切不动 + 形态像英文"
/// （`english_literal`）时传 true —— 那种串已被判成可能是英文词，只有"换一下就是一个
/// 完整音节"这种强证据才足以翻案：`zhaung`→`zhuang`（`zh` 开头的单音节基本只可能是
/// 中文），而 `diana`→`dain a`（2 音节）不足以否定它是一个英文名字。
/// 未解析尾巴本身还是某个合法拼音音节的前缀（如正在输入 `...e l` 准备打
/// `le/la/li`）时，说明用户只是打字到一半，不是打错换位；此时绝不能走
/// best_adjacent_swap 把尾字母吞进纠正结果（否则组字区会少一个 `l`）。
fn remainder_is_syllable_prefix(rem: &str, dict: &Dict) -> bool {
    if rem.is_empty() {
        return false;
    }
    dict.char_by_syll
        .keys()
        .any(|k| k.len() > rem.len() && k.starts_with(rem))
}

fn best_adjacent_swap(input: &str, dict: &Dict, single_only: bool) -> Option<String> {
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    // 太短没有换位空间（`py`/`wh` 是简拼主场）；太长是乱码，换位只会凑出更离谱的句子
    if !(4..=24).contains(&n) {
        return None;
    }
    // 原串的最少音节数；`None` = 切不完整
    let base = split_syllable_count(input, dict);
    let mut best: Option<(usize, String)> = None;
    for i in 0..n - 1 {
        if chars[i] == chars[i + 1] {
            continue; // 交换后还是原串
        }
        let mut v = chars.clone();
        v.swap(i, i + 1);
        let cand: String = v.iter().collect();
        let Some(k) = split_syllable_count(&cand, dict) else {
            continue;
        };
        if single_only && k != 1 {
            continue;
        }
        let strictly_better = match base {
            Some(b) => k < b, // 原串已完整：必须音节更少
            None => true,     // 原串不完整：能完整就是进步
        };
        if !strictly_better {
            continue;
        }
        if best.as_ref().map_or(true, |(bk, _)| k < *bk) {
            best = Some((k, cand));
        }
    }
    if let Some((_k, ref _cand)) = best {
        // 只在**真正采纳**时留一行（中间态每键都会试，全打会刷爆日志）
    }
    best.map(|(_, s)| s)
}

/// 【v240】打错拼音的**最小编辑纠错**：找出"离输入最近"的合法拼音串。
///
/// 用户报障（2026-10-30，截图）：想打一串拼音，手指多按/错按了几个键，得到
/// `xuiianjukumulu`。整串切不完整 ⇒ 候选首位是**原串本身**（英文直输回显），
/// 后面只有第一个音节 `xu` 的单字（需/许/须…），用户什么也打不出来。
/// 用户诉求原话：「这种打错的拼音，应该按照能匹配到的来匹配，自动去适应离错误最小的结果。」
///
/// 做法：在**音节 DP 上允许编辑操作**，求最小代价的完整切分：
///   · 精确音节 —— 代价 0（`xuan` 是音节）
///   · 交换相邻两位 —— 代价 1（`hau` 换位即 `hua`；见 `Dict::swap_syllable`）
///   · 一位替换 —— 代价 1（`iian`≠音节，但 `xian` 与它只差首位；见 `Dict::near_syllable`）
///   · 删除一个字符 —— 代价 1（多按的键；`xuiian` 删一个 `i` 就是 `xuian`）
/// 代价上限 `max(1, len/5)`：14 字母允许 2 处错。这条上限同时是**防误伤**的关键 ——
/// 正常英文词（`python`/`photoshop`）已被调用方用 `english_literal` 挡在门外，
/// 剩余长串若需要改 3 处以上才成立，那更可能是乱码而不是"打错的拼音"。
///
/// 【v241】`swap_only`：**只允许「交换相邻两位」**（外加精确音节），禁用替换与删除。
///
/// 【v241】交换**优先于**替换（同一子串两者都成立时取交换）：用户原话是「先尝试
/// 调换字母顺序」，而且滚键换位比"打错一个键"更能解释长串里恰好只错一处的情形。
///
/// 【v241】注意分工：这里只负责**大段切不动**的串（`xuiianjukumulu`，
/// `parsed_end*3 <= len`）。像 `donghau`（`dong|ha` 已占 6/7）、`nihoa`
/// （能凑出 `ni|o|ha`）、`zhaung` 这些「已解析占比高 / 能凑但凑得难看」的，
/// 交给 `best_adjacent_swap`（只换一对相邻键 + 音节数严格更少），因为对它们
/// 做删键/改键太激进（`hello`→`helo`→「赫拉」）。
///
/// 返回 `(代价, 纠错后的拼音串)`。调用方只在主解析**不完整**时调用，且纠错后的串
/// 必定能被 `decode_pinyin` 完整切分（否则这里直接返回 None）。
fn fuzzy_edit_correct(input: &str, dict: &Dict) -> Option<(u32, String)> {
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    // 太短（≤3）没有纠错空间：`py`/`wh` 是简拼主场，不该被改；太长（>24）基本是乱码，
    // 纠错只会凑出更离谱的句子。
    if !(4..=24).contains(&n) {
        return None;
    }
    if can_split_fully(input, dict) {
        return None;
    }
    let max_cost = std::cmp::max(1, (n / 5) as u32);

    // DP 状态：到达位置 i 的 (最小代价, 该代价下的最少音节数)。
    // 音节数做第二关键字：代价相同取"音节更少"的切法（`xuan|ju|ku|mu|lu` 优于把
    // 某段再拆碎），组词质量明显更好。
    let better = |c: u32, k: u32, cur_c: u32, cur_k: u32| c < cur_c || (c == cur_c && k < cur_k);
    let mut cost: Vec<u32> = vec![u32::MAX; n + 1];
    let mut cnt: Vec<u32> = vec![u32::MAX; n + 1];
    let mut back: Vec<Option<(usize, String)>> = vec![None; n + 1];
    cost[0] = 0;
    cnt[0] = 0;
    for i in 0..n {
        if cost[i] == u32::MAX {
            continue;
        }
        let (c0, k0) = (cost[i], cnt[i]);
        let mut j = i + 1;
        while j <= n && j - i <= MAX_SYLL_LEN {
            let sub: String = chars[i..j].iter().collect();
            if is_real_syllable(&sub, dict) {
                if better(c0, k0 + 1, cost[j], cnt[j]) {
                    cost[j] = c0;
                    cnt[j] = k0 + 1;
                    back[j] = Some((i, sub.clone()));
                }
            } else if c0 + 1 <= max_cost {
                // 【v241】换位优先：`hau`→`hua` 打在这儿。
                if let Some(alt) = dict.swap_syllable(&sub) {
                    if better(c0 + 1, k0 + 1, cost[j], cnt[j]) {
                        cost[j] = c0 + 1;
                        cnt[j] = k0 + 1;
                        back[j] = Some((i, alt.to_string()));
                    }
                } else if let Some(alt) = dict.near_syllable(&sub) {
                    if better(c0 + 1, k0 + 1, cost[j], cnt[j]) {
                        cost[j] = c0 + 1;
                        cnt[j] = k0 + 1;
                        back[j] = Some((i, alt.to_string()));
                    }
                }
            }
            j += 1;
        }
        // 删除一个字符（多按的键）：空串标记，回溯时跳过
        if c0 + 1 <= max_cost && better(c0 + 1, k0, cost[i + 1], cnt[i + 1]) {
            cost[i + 1] = c0 + 1;
            cnt[i + 1] = k0;
            back[i + 1] = Some((i, String::new()));
        }
    }
    let total = cost[n];
    if total == u32::MAX || total == 0 || total > max_cost {
        return None;
    }
    let mut sylls: Vec<String> = Vec::new();
    let mut k = n;
    while k > 0 {
        let (prev, s) = back[k].as_ref()?;
        if !s.is_empty() {
            sylls.push(s.clone());
        }
        k = *prev;
    }
    sylls.reverse();
    if sylls.is_empty() {
        return None;
    }
    Some((total, sylls.concat()))
}

/// 全拼解码：对字母串做音节 DP 分词，优先整词
pub fn decode_pinyin(input: &str, dict: &Dict) -> PinyinResult {
    let input = input.to_lowercase();
    // 【v241】换位纠错不再在这里**静默改写**输入串。
    //
    // v234 的写法是:发现能换位修好就 `return decode_pinyin(&fixed)` —— 副作用是
    // 用户看到的拼音串被悄悄换掉，而 proto 层仍然按**原串**做前缀/简拼补充，于是
    // `zhaung` 的候选成了「炸/主按/装」：引擎按 `zhuang` 出了「装」，proto 又按
    // `zhaung` 的前缀 `zha` 把「炸」顶到最前。
    // 现在统一走 `edit_fix` 通道（候选插入 + 置顶），preedit 保留用户实际打的字，
    // 用户既能看出"我打错了"，也能直接选到纠正后的词。见 `best_adjacent_swap`。
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    let full: String = chars.iter().collect();

    // 音节切分 DP：【最少音节数优先】，同音节数取词频更高（ln 得分更高）。
    // 根因修复：旧实现直接累加 ln(词频)，拆得越多音节乘积权重越大，会把完整
    // 音节 "jie" 拆成 "ji"+"e"（候选翻页混入 几/呃 且整词组不出「阶段」）。
    // 改为最少音节优先后：jieduan 稳定切 [jie, duan]、xian 稳定切 [xian]。
    let mut best_cnt: Vec<Option<usize>> = vec![None; n + 1]; // 到达位置 i 的最少音节数
    let mut best_score: Vec<f64> = vec![f64::NEG_INFINITY; n + 1]; // 同音节数下的 ln 得分
    let mut back: Vec<Option<(usize, String, u64)>> = vec![None; n + 1];
    best_cnt[0] = Some(0);
    best_score[0] = 0.0;

    for i in 0..n {
        let Some(cnt) = best_cnt[i] else {
            continue;
        };
        let base_score = best_score[i];
        let mut end = i + 1;
        while end <= n && end - i <= MAX_SYLL_LEN {
            let sub: String = chars[i..end].iter().collect();
            // 模糊拼音扩展：把当前子串视为精确音节及其等价音节分别查词典。
            let subs: Vec<String> = dict
                .fuzzy_syll_map
                .get(&sub)
                .cloned()
                .unwrap_or_else(|| vec![sub.clone()]);
            let mut best_w: u64 = 0;
            let mut best_text = String::new();
            let mut found = false;
            for sub_alt in &subs {
                // 只认真实音节（char_by_syll）：词键（如 "wozhi"/"jieduan" 的整词拼音）
                // 不参与切分，否则最少音节 DP 会把多音节词键当成一个"音节"，
                // 使 jieduan 切成单段、已解析粒度失真。组词由 word_lattice 另行完成。
                // 【v52 乱码】单字母辅音（d/n/w/h/z…）不参与 DP 切分：音节表里
                // n=嗯、d=得 等"成音节辅音"让任意乱码（dnidnwaindiwanid）都能被切成
                // 合法音节序列 → full_match 绕过乱码门控 → 解出"宁哈/窝的天阿"等
                // 无意义中文 + 整串回显上屏。单键输入（w→我）由 prefix/initials 兜底，
                // 不依赖 DP 单字母音节；真单字母音节只有 a/o/e（啊/哦/额）保留。
                if sub_alt.len() == 1 && !matches!(sub_alt.as_str(), "a" | "o" | "e") {
                    continue;
                }
                if let Some(list) = dict.char_by_syll.get(sub_alt) {
                    if let Some((c, w)) = list.first() {
                        if *w > best_w {
                            best_w = *w;
                            best_text = c.clone();
                            found = true;
                        }
                    }
                }
            }
            if found {
                let new_cnt = cnt + 1;
                let new_score = base_score + (best_w as f64).ln().max(0.0);
                let better = match best_cnt[end] {
                    None => true,
                    Some(bc) => new_cnt < bc || (new_cnt == bc && new_score > best_score[end]),
                };
                if better {
                    best_cnt[end] = Some(new_cnt);
                    best_score[end] = new_score;
                    back[end] = Some((i, best_text, best_w));
                }
            }
            end += 1;
        }
    }

    // DP 已解析到的最远端点（用于判断输入是否完整、提取进行中前缀）。
    // 先算出来：尾部未解析的 remainder 不算音节，回溯须从 parsed_end 开始，
    // 否则 wozhid 等"尾部留半截"输入会因 back[n] 为空而整串音节丢失（候选只剩前缀兜底）。
    let parsed_end = (0..=n)
        .rev()
        .find(|&k| best_cnt[k].is_some())
        .unwrap_or(0);
    let mut remainder: String = chars[parsed_end..].iter().collect();
    let full_match = parsed_end == n;
    // 【英文直输】整串切不出任何拼音、形态又像英文单词（python / photoshop /
    // comfyui）：后续简拼兜底、容错混合切分只会凑出「拼音太红你」这种垃圾候选，
    // 全部跳过，直接把原串当首选候选（空格/回车即上屏英文）。
    let english_literal = parsed_end == 0 && looks_like_english_word(&full);

    // 由 DP back 指针按索引重建"拼音音节"序列（真实音节，供候选/组词使用）。
    let mut sylls_pinyin: Vec<String> = Vec::new();
    let mut k = parsed_end;
    while k > 0 {
        match &back[k] {
            Some((start, _text, _)) => {
                let sub: String = chars[*start..k].iter().collect();
                sylls_pinyin.push(sub);
                k = *start;
            }
            None => break,
        }
    }
    sylls_pinyin.reverse();
    let mut composition = sylls_pinyin.concat();
    // 【跨端】未解析的尾部 remainder（如 haha 后跟一串 h / wozhid 的尾 d）不能丢：
    // 拼进组字串，候选窗/状态栏才显示完整输入（Windows/Android 共用本引擎）。
    if !full_match {
        composition.push_str(&remainder);
    }

    let candidates = if full_match {
        // 【哒哒输入法】整串本身是完整单音节（如 "kuang"）：直接以该音节候选为准，
        // 避免 "kuang" 被 DP 拆成 "ku"+"ang" 而丢掉 况/框 等整批单字（见
        // `single_syllable_candidates` 说明）。
        if let Some((comp, scands)) = single_syllable_candidates(&full, dict) {
            composition = comp;
            scands
        } else {
            // 多音节完整拼音：在音节序列上做"最大匹配"组词——优先把相邻音节拼成更长的
            // 词典词（如 wozhidaoha -> 我知道 + 哈），整串非词典词时也保持子词匹配，
            // 不退化成单字。
            let m = sylls_pinyin.len();
            if m == 0 {
                vec![(full.clone(), 0)]
            } else {
                let path_word = |i: usize, k: usize| -> Option<(String, u64)> {
                    let key: String = sylls_pinyin[i..i + k].concat();
                    dict.word_by_pinyin
                        .get(&key)
                        .and_then(|l| l.first())
                        .map(|(wi, wt)| dict.word_at(*wi, *wt))
                };
                let path_char = |i: usize| -> Option<(String, u64)> {
                    dict.char_by_syll.get(&sylls_pinyin[i]).and_then(|l| l.first().cloned())
                };
                let (_path, mut composed) = word_lattice(&sylls_pinyin, &path_word, &path_char);
                // 【全拼 v416】多音节组合 N-best：除了整串和固定最长词贪心（buxiaode →
                // 不小+的），还要枚举所有合法分词组合（不+晓得、不小+的、不+小+的…），
                // 1+2/2+1/1+1+1… 都参与打分。以「多字词覆盖字数」优先，同覆盖取
                // 词典对数词频和（不+晓得 优于 不小+的），最优者作为默认整句，其余
                // 组合紧随其后进入候选，用户不必翻页找 1+2 拆法。
                let part_nbest = pinyin_partition_nbest(&sylls_pinyin, dict, 8);
                if let Some((best, _)) = part_nbest.first() {
                    if best.chars().count() == sylls_pinyin.len() {
                        composed = best.clone();
                    }
                }
                // 组词结果作为默认提交文本（如 我知道哈），替代逐音节单字拼接（我只大哦哈）
                composition = if composed.is_empty() {
                    sylls_pinyin.concat()
                } else {
                    composed.clone()
                };
                // 【整句候选模型】多音节完整输入（wuhuqifei → wu|hu|qi|fei）：
                // 候选分两层——
                // ① 整句层：匹配这段拼音能组成的词句。整串组词结果(呜呼起飞)置顶，
                //    再按"音节连续子串"枚举所有能匹配到的词典词（呜呼/起飞/呼气/岂非/
                //    五虎…），整串/长串靠前。这就是"首先是匹配这段输入能组成的词句"。
                // ② 分词层：每个音节各自的单字候选（无/物/五… 呼/忽/胡… 起/气/器…
                //    飞/非…，含模糊等价音节），允许用户对每个分词单独选择
                //    （上层选中单字不立即上屏，留在组字区续打）。
                let m = sylls_pinyin.len();
                let mut cands: Vec<(String, u64)> = Vec::new();
                let mut seen: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                // 枚举所有连续音节子串匹配到的词典词（整串/前缀/中段/后缀）
                let mut spans: Vec<(usize, String, u64, usize)> = Vec::new();
                for i in 0..m {
                    let mut key = String::new();
                    for j in i..m {
                        key.push_str(&sylls_pinyin[j]);
                        if let Some(list) = dict.word_by_pinyin.get(&key) {
                            for (wi, wt) in list {
                                let w = &dict.word_pool[*wi as usize];
                                if w.chars().count() > 1 {
                                    // (span_len, word, weight, start_idx)
                                    spans.push((j - i + 1, w.clone(), *wt, i));
                                }
                            }
                        }
                    }
                }
                // 前缀（从首音节起）优先，再长 span、词频——防「wozhidaole+哈哈…」
                // 被尾部哈词淹没前缀「我知道/知道」
                spans.sort_by(|a, b| {
                    a.3.cmp(&b.3)
                        .then(b.0.cmp(&a.0))
                        .then(b.2.cmp(&a.2))
                });
                // ① 整句层·整串精确命中：整个拼音正好是某个词典/自学习词
                //    （diyifa → 第一发）。排在自由组句结果之前——自由组句（的+一+发
                //    =「的一发」）不是真词，此前被无条件钉在 MAX/2 首位，把真实整词
                //    挤到第 2 位且永远顶不掉（用户报「打 diyifa 首位是一发的一发」）。
                for (len, w, wt, _st) in &spans {
                    if *len == m && seen.insert(w.clone()) {
                        cands.push((w.clone(), u64::MAX / 2 + *wt));
                    }
                }
                // ① 整句层：整串组词结果（word_lattice 合成的完整词句，如 呜呼起飞）。
                //    没有整串精确命中时它仍是首位；有则让位（上面已 push 过同词的话，
                //    seen 会在这里把它去重，权重取精确命中的 MAX/2+词频）。
                if composed.chars().count() > 1 && seen.insert(composed.clone()) {
                    cands.push((composed.clone(), u64::MAX / 2));
                }
                // 【整句层·自学习词字串】输入拼音恰为已学多字词的连续子串时，直接给出
                // 对应汉字子串（学 星露谷物语 后：xinglugu → 星露谷、wuyu → 物语）——
                // 解决"短拼音与已学长词不匹配"，免去挨个选字。紧跟整串组词之后置顶，
                // 与整词层同权重档（emoji/表情插入点仍在整词层之后，不受影响）。
                let pinyin_whole: String = sylls_pinyin.concat();
                if let Some(subs) = dict.user_substr.get(&pinyin_whole) {
                    for (sub, w) in subs {
                        if seen.insert(sub.clone()) {
                            cands.push((sub.clone(), u64::MAX / 2 + *w));
                        }
                    }
                }
                // 【全拼 v416】多音节组合 N-best 的其余组合（已按多字词覆盖 + 对数
                // 词频排好序）：如 wozhidao 的「我知道/我+知道」、buxiaode 的
                // 「不小的/不晓得」，全部整串覆盖当前所有音节，紧跟最优整句之后。
                for (alt, _sc) in part_nbest.iter().skip(1) {
                    if alt != &composed && seen.insert(alt.clone()) {
                        cands.push((alt.clone(), u64::MAX / 2 - 1));
                    }
                }
                // ② 分词层·单字候选：某音节的单字（含模糊等价音节），按词频降序追加
                let push_seg = |cands: &mut Vec<(String, u64)>,
                                seen: &mut std::collections::HashSet<String>,
                                seg: &String| {
                    let mut subs = vec![seg.clone()];
                    if let Some(alts) = dict.fuzzy_syll_map.get(seg) {
                        for a in alts {
                            if a != seg {
                                subs.push(a.clone());
                            }
                        }
                    }
                    let mut seg_cands: Vec<(String, u64)> = Vec::new();
                    for sub in &subs {
                        if let Some(list) = dict.char_by_syll.get(sub) {
                            seg_cands.extend(list.iter().cloned());
                        }
                    }
                    seg_cands.sort_by(|a, b| {
                        dict.char_rank_weight(&b.0, b.1)
                            .cmp(&dict.char_rank_weight(&a.0, a.1))
                    });
                    for (c, w) in seg_cands {
                        if seen.insert(c.clone()) {
                            cands.push((c.clone(), w));
                        }
                    }
                };
                // 【整串精确命中已在 ① 之前给出】，此处只剩非整串子串词（下方组合词层）
                // 【全拼跨切分枚举】最少音节切分（shi|jiao|tu）会压过跨切分组合
                // （shi|ji|ao|tu），导致「实际凹凸」永远组不出来。枚举全部合法音节
                // 切分并组词，多字词更多者胜（实际凹凸 压过 时间图/是叫突）。
                // 排整串精确命中之后（真实完整词优先）、词典子串/单字之前。
                if let Some((ew, ewt, extras)) = enum_pinyin_compose(&full, dict) {
                    if ew != composed && seen.insert(ew.clone()) {
                        cands.push((ew.clone(), u64::MAX / 2 + ewt));
                    }
                    for (w, wt) in &extras {
                        if *w != composed && seen.insert(w.clone()) {
                            cands.push((w.clone(), u64::MAX / 2 + *wt));
                        }
                    }
                }
                // 【整句层·已学词子串覆盖】整串无完整结果时，用已学的连续子串贪心覆盖
                // 整串并拼接（meiguan+xi / mei+guanxi -> 没关系），免去逐音节拆选。
                // 排整词/子串精确命中之后、单字之前；与整词层同量级但稍低，避免压过
                // 真实完整词。
                if let Some((cw, cwt)) = compose_by_substr(dict, &sylls_pinyin) {
                    if seen.insert(cw.clone()) {
                        cands.push((cw, u64::MAX / 3 + cwt));
                    }
                }
                // 【组合词优先】非整串子串词（连续音节匹配到的词典词：我知道/知道/了/
                // 知道了…，即"从 N 个分词合并成 N-1/更少分词"的最优匹配）排在首音节
                // 单字之前——一次性打长串（wozhidaole）时，用户要的就是 我/知道/了 这类
                // 组合，而不是被整段首音节单字（握/窝/卧/沃…）淹没到翻好多页。
                // 仅把首音节最高频单字（通常即组词首字：我/那）提到组合词之前，保证
                // 单字首选仍紧跟整句层立即可用；其余首音节单字放回组合词之后。
                if !sylls_pinyin.is_empty() {
                    if let Some((c, _)) = dict
                        .char_by_syll
                        .get(&sylls_pinyin[0])
                        .and_then(|l| l.first())
                    {
                        if seen.insert(c.clone()) {
                            cands.push((c.clone(), u64::MAX / 2));
                        }
                    }
                }
                // 非整串子串词（前缀/中段/后缀匹配，如 wozhidaole 的 我知道/知道/了）
                // 前缀词优先放出；尾部短 span（如只盖住末尾 ha）限量，避免淹没
                let mut tail_spans = 0usize;
                for (_len, w, wt, st) in &spans {
                    // 尾部音节（如 xiangnile→想你了）必须能看见：限制放宽
                    let is_tail = *st + _len >= m.saturating_sub(2);
                    if *st > 0 && !is_tail {
                        tail_spans += 1;
                        if tail_spans > 6 {
                            continue;
                        }
                    }
                    if seen.insert(w.clone()) {
                        let bonus = if *st == 0 || is_tail {
                            u64::MAX / 2 + *wt
                        } else {
                            u64::MAX / 3 + *wt
                        };
                        cands.push((w.clone(), bonus));
                    }
                }
                // 【整句层·关联新词】用相邻字关联度即时拼新词（呜+呼+起 -> 呜呼起）。
                // 即使整串已有完整词典词也运行：让自学习到的新组合（如 物→语 的 物语）
                // 在词典词之后作为补充出现；结果与词典词重复时被 seen 去重，不产生噪声。
                if let Some((aw, asc)) = assoc_compose(&sylls_pinyin, dict) {
                    if seen.insert(aw.clone()) {
                        cands.push((aw, u64::MAX / 8 + asc));
                    }
                }
                // ② 分词层：仅首音节其余单字（首音节最高频字已被 seen 去重）。
                // 【v55 乱序修复】旧版 `for seg in &sylls_pinyin` 把每个音节的单字都塞进
                // 候选，导致 zhidaoma 里末尾音节 ma 的单字「吗」可被直接选中 →
                // pinyin_input_remaining 在 i=2 命中 → tail(3)="" → 误判整串消费完 →
                // 跳过 zhi dao 只上屏「吗」→ 挨个选变成"你吗知道"（用户实测乱序）。
                // 单字候选只保留首音节：用户从头往后选，剩余续打；"想直接上屏后段"
                // 由整词/子串词候选（知道/你知道吗）覆盖，不需要末尾单字跳选。
                for seg in &sylls_pinyin[..1] {
                    push_seg(&mut cands, &mut seen, seg);
                }
                cands
            }
        }
    } else {
        // 进行中拼音（如 "n" / "nih"）：候选分层——
        // ① 整串前缀词：已解析音节 + 以 remainder 为前缀的完整音节构成整词
        //    （如 wozhid -> wozhidao = 我知道 置顶，不再被 的/到/大 淹没）；
        // ② 已解析音节的组词 + 单字；
        // ③ 下一音节前缀候选（直接前缀优先、模糊等价殿后）兜底。
        let mut cand: Vec<(String, u64)> = Vec::new();
        let pinyin_so_far: String = sylls_pinyin.concat();
        // 已有完整音节时才对整串做前缀词匹配（单键 "l"/"w" 等纯首音节输入不走，
        // 避免把"来/我"的整词顶到高频单字前面）。
        if !remainder.is_empty() && !pinyin_so_far.is_empty() {
            // 枚举以 remainder 为前缀的完整音节，拼上已解析拼音查整词。
            // 只遍历 400+ 合法音节，每键开销可忽略。
            // 权重给 u64::MAX/2 + 词频：这类「整串续接词」（wozhid->我知道）
            // 代表用户正在往更长整词打，必须压过「已解析音节的组词(我只)」与
            // 单字，否则长输入被打到第 13 位形同截断（用户选不到"我知道"）。
            // 【单字母残键不做整词续接】remainder 只剩 1 个字母（wom 的尾 m）时，
            // 它虽然可能恰好是某个合法单字母音节（呣 m / 嗯 n），拿 "wo"+"m" 去查整词
            // 会命中"我呣"这类拼字垃圾（词库/自学习里根本没有这个词，却占 u64::MAX/2 档
            // 压住真正的 我）。单字母残键的正确语义是"下一音节还没打完"，交给下方的
            // 前缀预测候选处理，不参与整词层。
            // 【v325】单字母残键：只给「用户真选过 ≥3 次」的整词续接。
            //
            // 用户报障：「打了很多次 继续，但打 jix 首位是 机械」。
            // jix = 音节 ji + 单字母残键 x。旧规则把单字母残键**整体排除在整词层**，
            // 于是自学习的 `继续`(ji xu) 根本进不了候选，只剩静态词库按词频排的 机械。
            // 断根因不是"排序不好"，而是"候选压根没生成"。
            //
            // 但也不能放开：残键单字母拿去硬拼会命中 我呣 这类拼字垃圾（词库查无此词
            // 却占 MAX/2 档压住真正的 我）。所以这里**只认自学习词**（选中次数 ≥3），
            // 枚举以残键为首字母的合法音节（x → xi/xia/xie/xin/xing/xiu/xu…），
            // 拼成完整读音再查词库；静态词一律不进。
            let learned_floor = LEARN_MIN_EVIDENCE;
            if remainder.chars().count() == 1 {
                let mut sylls: Vec<&String> = dict
                    .char_by_syll
                    .keys()
                    .filter(|s| s.starts_with(&remainder))
                    .collect();
                sylls.sort();
                for syll in sylls {
                    let key = format!("{}{}", pinyin_so_far, syll);
                    let Some(words) = dict.word_by_pinyin.get(&key) else {
                        continue;
                    };
                    for (wi, wt) in words.iter().take(6) {
                        let (w, wwt) = dict.word_at(*wi, *wt);
                        let picked = crate::decoder::user_dict::user_learn_count(wwt)
                            .unwrap_or(0);
                        if picked < learned_floor {
                            continue;
                        }
                        if !dict.pinyin_key_plausible(&w, &key) {
                            continue;
                        }
                        cand.push((w, u64::MAX / 2 + wwt));
                    }
                }
            }
            if !remainder.is_empty()
                && !pinyin_so_far.is_empty()
                && remainder.chars().count() >= 2
            {
                let key = format!("{}{}", pinyin_so_far, remainder);
                if let Some(words) = dict.word_by_pinyin.get(&key) {
                    for (wi, wt) in words.iter().take(3) {
                        let (w, wwt) = dict.word_at(*wi, *wt);
                        // 同 raw 键分支：remainder 本身可能是「完整音节」（如 n=嗯），
                        // 拼出来的键却是用户当时的残串（nengbun），记错键位的历史词条
                        // 不能靠这条钉到首位。
                        if !dict.pinyin_key_plausible(&w, &key) {
                            continue;
                        }
                        cand.push((w, u64::MAX / 2 + wwt));
                    }
                }
            }
            // 直接按【原始部分输入】查用户词（如 wuh → 芜湖）：旧版自学习把"部分输入
            // 的选择"记在不完整键上（wuh、wozhi…），整串续接词查询只认完整音节拼出的
            // key，永远查不到。这里对不完整键兜底查询，兼容旧数据，让历史选择也能顶上来。
            let raw_key = format!("{}{}", pinyin_so_far, remainder);
            if remainder.chars().count() >= 2 {
                if let Some(words) = dict.word_by_pinyin.get(&raw_key) {
                    for (wi, wt) in words.iter().take(6) {
                        let (w, wwt) = dict.word_at(*wi, *wt);
                        if !dict.pinyin_key_plausible(&w, &raw_key) {
                            continue;
                        }
                        cand.push((w, u64::MAX / 2 + wwt));
                    }
                }
            }
        }
        // 尾部重复字母 → 重复字候选（hahhhhhhhh → 哈哈哈哈哈…）：用户连打/按住同一
        // 字母时，把尾部重复字母解释成重复上一音节，而不是只剩 哈哈/哈 单音节候选。
        for (rc, rw) in repeated_syll_candidates(&sylls_pinyin, &remainder, dict) {
            cand.push((rc, rw));
        }
        // 已解析音节的组词（如 wozhi -> 我只/我知），保证"边打边出整词"
        let m = sylls_pinyin.len();
        if m > 0 {
            let path_word = |i: usize, k: usize| -> Option<(String, u64)> {
                let key: String = sylls_pinyin[i..i + k].concat();
                dict.word_by_pinyin
                    .get(&key)
                    .and_then(|l| l.first())
                    .map(|(wi, wt)| dict.word_at(*wi, *wt))
            };
            let path_char = |i: usize| -> Option<(String, u64)> {
                dict.char_by_syll
                    .get(&sylls_pinyin[i])
                    .and_then(|l| l.first().cloned())
            };
            let (path, composed) = word_lattice(&sylls_pinyin, &path_word, &path_char);
            if !composed.is_empty() {
                cand.push((composed.clone(), u64::MAX / 8));
            }
            for (w, wt) in path {
                if w != composed {
                    cand.push((w.clone(), wt));
                }
            }
        }
        // 已解析音节单字
        // 【音节序·候选左到右】记录单字块起点，供下方排序使用。
        // 各音节单字必须**按音节分组**：段内按词频降序、跨音节保持输入先后。
        // 旧实现是按音节序 extend 后再 `sort_by(全局词频)`，音节序被整体抹掉 ——
        // 实测 pianyi：第二音节 yi 的 一/以/已 跑到第一音节 pian 的 便/片/骗 前面
        // （用户报「候选不优先显示第一个分词的结果」）。
        // 与安卓九键 `decode_t9_core` 的 selected 同一类问题，修法一致。
        let mut char_start: Option<usize> = None;
        for seg in &sylls_pinyin {
            if let Some(chars) = dict.char_by_syll.get(seg) {
                if char_start.is_none() {
                    char_start = Some(cand.len());
                }
                let mut grp: Vec<(String, u64)> = chars.clone();
                grp.sort_by(|a, b| {
                    dict.char_rank_weight(&b.0, b.1)
                        .cmp(&dict.char_rank_weight(&a.0, a.1))
                }); // 段内降序（多音字按当前读音略加权）
                cand.extend(grp);
            }
        }
        // 英文兜底层：u / i / v 无法作为拼音首字母（无对应音节），在候选顶部直接回显
        // 输入字母，允许在中文模式下把 u/i/v 当作英文输入。
        if remainder.chars().count() == 1 && matches!(remainder.as_str(), "u" | "i" | "v") {
            cand.insert(0, (remainder.clone(), u64::MAX));
        }
        if cand.is_empty() {
            // 英文单词（python/photoshop）：原串直接当首选，中文态也能打英文，
            // 空格/回车不再上屏「拼音太红你」这种简拼垃圾。
            if english_literal {
                vec![(full.clone(), u64::MAX)]
            // 【v50 乱码】整串一个音节都切不出（parsed_end==0）且长度≥5：判定为连打误触
            // 的乱码（jhlkdjwa / xyzzzzqq / kliqklwjojdialwkjfkla）。旧版把乱码整串作为
            // 唯一候选塞进候选窗，用户按空格直接上屏进正文 = "连续输入乱码"。返回空候选：
            // 候选窗不再显示乱码词；preedit 仍回显输入便于退格；空格/回车透传原文（保留英文）。
            } else if parsed_end == 0 && full.chars().count() >= 5 {
                Vec::new()
            } else if !remainder.is_empty() {
                // 没有任何已解析音节/单字时（如单键 "l" / "w"），用下一音节前缀候选
                // 兜底：direct（了/来/里…）在前、模糊等价（n/l 下的 你/那…）殿后，
                // 保证单键 l 首位是 了/来/里 而不是 n/l 模糊混入的 你。
                let prefix_cands = prefix_syll_candidates(&remainder, dict);
                if !prefix_cands.is_empty() {
                    prefix_cands
                } else {
                    // 普通前缀匹配打不出字（如 "wh" 纯首字母输入）：走首字母简拼兜底，
                    // 否则候选只剩原样回显，用户看不到任何候选词。
                    let initial_cands = initials_candidates(&full, dict);
                    if !initial_cands.is_empty() {
                        initial_cands
                    } else {
                        vec![(remainder.clone(), 0)]
                    }
                }
            } else {
                // 没有任何中文/英文候选时，至少回显原始输入，避免空候选
                vec![(full.clone(), 0)]
            }
        } else {
            // 【音节序】词/组句层按权重降序（原行为不变）；
            // 单字层**只做段内排序**、保持音节先后（左→右），不参与跨音节的权重竞争。
            match char_start {
                Some(cs) if cs <= cand.len() => {
                    let mut head: Vec<(String, u64)> = cand[..cs].to_vec();
                    head.sort_by(|a, b| b.1.cmp(&a.1));
                    let tail: Vec<(String, u64)> = cand[cs..].to_vec();
                    cand = head;
                    cand.extend(tail);
                }
                _ => cand.sort_by(|a, b| b.1.cmp(&a.1)),
            }
            cand = unique_chars(cand);
            // 下一音节前缀候选：追加到已解析候选之后，不参与全局权重竞争，
            // 避免"的/到/大"这类超高权重的下一个音节预测反超已解析内容
            // （wozhid 的"的"不再跳首位）。prefix 内部已按 direct 优先、模糊等价殿后。
            // 单字母残键的预测字另在候选表组装完成后统一前插（见 `single_letter_pred`）。
            if remainder.chars().count() >= 2 {
                let prefix_cands = prefix_syll_candidates(&remainder, dict);
                for (c, _w) in prefix_cands {
                    if !cand.iter().any(|(x, _)| x == &c) {
                        cand.push((c, 0));
                    }
                }
            }
            cand
        }
    };

    // 自定义短语：输入串精确命中速记码时置顶（如 hz -> 好的）。编码可能是
    // 非拼音串（hz/a1…），正常候选几乎没有，故必置顶；是拼音串（nihao）时
    // 也压过静态整词，保证用户自建速记码优先。与整词层同为 u64::MAX/2 档。
    let candidates = {
        let mut cands = candidates;
        // 容错候选：主解析不完整（缩写/换位/尾部残余）时，用「完整音节/声母缩写/
        // 相邻换位」混合切分兜底，把 zhqian→之前、nhao→你好、zhaung→zhuang 补进候选。
        // 插入位置：词层（u64::MAX/2）之后、单字之前，不压过真实整词又不被单字淹没。
        // 【v49→v50 性能】长度上限收紧到 7：容错面向的是短串（zhqian/nhao/zhaung 全 ≤6）。
        // 乱码长串（连打误触）在旧版每键走全量组合枚举/束搜索 + O(L²) 子串评分：
        // 实测 8 字母乱码（jhlkdjwa/kljgklwj）单键 74~115ms（合法拼音仅 0~2ms），
        // 连打时迟滞明显。>7 字符基本不可能是"打错的短词"，直接跳过走常规回显。
        let full_len = full.chars().count();
        if !full_match && !english_literal && (2..=7).contains(&full_len) {
            let tolerant = tolerant_candidates(&full, dict);
            if !tolerant.is_empty() {
                let mut seen: std::collections::HashSet<String> =
                    cands.iter().map(|(c, _)| c.clone()).collect();
                let split = cands
                    .iter()
                    .position(|(_, w)| *w < u64::MAX / 2)
                    .unwrap_or(cands.len());
                let mut merged: Vec<(String, u64)> = Vec::with_capacity(cands.len() + tolerant.len());
                merged.extend(cands.drain(..split));
                for (t, wt) in &tolerant {
                    if seen.insert(t.clone()) {
                        merged.push((t.clone(), u64::MAX / 2 + *wt));
                    }
                }
                merged.extend(cands);
                cands = merged;
            }
        }
        if let Some(phrases) = dict.word_by_code.get(&full) {
            let mut seen: std::collections::HashSet<String> =
                cands.iter().map(|(c, _)| c.clone()).collect();
            let mut merged: Vec<(String, u64)> = Vec::new();
            for (p, w) in phrases.iter().take(8) {
                if seen.insert(p.clone()) {
                    merged.push((p.clone(), u64::MAX / 2 + *w));
                }
            }
            if !merged.is_empty() {
                merged.extend(cands);
                cands = merged;
            }
        }
        // 黑话词库：精确命中缩写（yyds / awsl / xswl ...）时，把中文释义放在
        // 原样英文回显之后。空格保持英文直输，数字选择中文释义。
        let slang_key = full.to_ascii_lowercase();
        if let Some(list) = dict.slang_by_code.get(&slang_key) {
            let mut seen: std::collections::HashSet<String> =
                cands.iter().map(|(c, _)| c.clone()).collect();
            let mut merged: Vec<(String, u64)> = Vec::new();
            let mut rest = std::mem::take(&mut cands);
            let echo_idx = rest
                .iter()
                .position(|(c, _)| c.eq_ignore_ascii_case(&full));
            let mut echo = if let Some(i) = echo_idx {
                vec![rest.remove(i)]
            } else {
                seen.insert(full.clone());
                vec![(full.clone(), u64::MAX)]
            };
            if !seen.iter().any(|x| x.eq_ignore_ascii_case(&full)) {
                seen.insert(full.clone());
            }
            let mut merged_meanings: Vec<(String, u64)> = Vec::new();
            for (p, w) in list.iter().take(4) {
                if seen.insert(p.clone()) {
                    merged_meanings.push((p.clone(), u64::MAX / 2 + *w));
                }
            }
            merged.append(&mut echo);
            merged.extend(merged_meanings);
            merged.extend(rest);
            cands = merged;
        }
        // emoji/颜文字：输入命中关键词（haha -> 😂）时附在整词层之后、单字之前。
        // 权重落在 u64::MAX/4 档（低于整词/自学习 MAX/2，高于普通单字词频），
        // 保证表情醒目可见又不反超用户高频词。
        if let Some(list) = crate::decoder::dict::emoji_match(&full, dict) {
            let mut seen: std::collections::HashSet<String> =
                cands.iter().map(|(c, _)| c.clone()).collect();
            let mut tail: Vec<(String, u64)> = Vec::new();
            for (e, w) in list.iter() {
                if seen.insert(e.clone()) {
                    tail.push((e.clone(), u64::MAX / 4 + *w));
                }
            }
            if !tail.is_empty() {
                // 表情从第 5 位（index 4）开始：先取整词/常用语层，不足 4 个也强制空出
                // 前 4 个位置（把后续单字候选前移），避免 emoji 挤占高频候选首位。
                let split = cands
                    .iter()
                    .position(|(_, w)| *w < u64::MAX / 2)
                    .unwrap_or(cands.len());
                let split = split.max(4).min(cands.len());
                let mut merged: Vec<(String, u64)> = Vec::with_capacity(cands.len() + tail.len());
                merged.extend(cands.drain(..split));
                merged.extend(tail);
                merged.extend(cands);
                cands = merged;
            }
        }
        cands
    };
    let mut candidates = candidates;
    // 【单字母残键·下一音节预测前插】wom / nih 这类"音节已出、下一音节只按了一个键"
    // 的输入，预测字原本追加在末尾（第 10 位之后，翻页才看得到），用户根本看不见
    // "m 键能打什么"。这里在候选表组装完成后（含容错/短语/表情层都合完）把它们
    // 插到第 1 个候选之后：wom → 我 / 们 民 门 / 握 窝…
    // 只动单字母残键；多字母残键（wozhid）保持追加在末尾，不抢整词的位置。
    if !full_match && remainder.chars().count() == 1 && !candidates.is_empty() {
        let preds = prefix_syll_candidates(&remainder, dict);
        let mut seen: std::collections::HashSet<String> =
            candidates.iter().map(|(c, _)| c.clone()).collect();
        let mut moved = 0usize;
        for (c, _w) in preds {
            if moved >= 3 {
                break;
            }
            if !seen.insert(c.clone()) {
                continue;
            }
            let at = (1 + moved).min(candidates.len());
            candidates.insert(at, (c, 0));
            moved += 1;
        }
    }
    pin_prefix_words(&mut candidates, &sylls_pinyin, dict);
    inject_tail_words(&mut candidates, &sylls_pinyin, &remainder, dict);
    // 再钉一次：若解析把首段拆碎，用 raw 前缀查词（wozhidao -> 我知道了）
    //
    // 【2026-11-17】原写法无条件把 raw 前 4..8 字符命中的**任意**词插到第 1 位，
    // 于是词频极低的"脏前缀词"也能压过更高权重的整词：zhongguo 命中
    // word_by_pinyin["zhonggu"] 里的「重估」(词频 1)，把整词「中国」(776820)
    // 挤到第 2 位。这里加一道词频门槛：低于 1000 的前缀词不参与置顶（它本就不是
    // 用户想要的"整串续接词"），真实高频词（我知道/知道了…）行为不变。
    {
        let raw: String = sylls_pinyin.concat() + &remainder;
        let _pins: Vec<(usize, String, u64)> = Vec::new();
        let mut seen: std::collections::HashSet<String> =
            candidates.iter().map(|(w, _)| w.clone()).collect();
        // 长前缀优先：zhidaol → 先 知道了/知道，后 治达（zhida）
        let mut pins: Vec<(usize, String, u64)> = Vec::new();
        for k in 4..=raw.len().min(8) {
            let head: &str = &raw[..k];
            if let Some(list) = dict.word_by_pinyin.get(head) {
                // 取【读音与残键相符】的最高权词：列表按权重降序，跳过记错键位的历史
                // 脏词条（nengbun 下的「能不不能」），否则脏词会被永久钉在首位。
                let best = list.iter().find(|&&(wi, wt)| {
                    wt >= 1000 && dict.pinyin_key_plausible(&dict.word_pool[wi as usize], head)
                });
                if let Some((wi, wt)) = best {
                    let w = &dict.word_pool[*wi as usize];
                    if w.chars().count() >= 2 && seen.insert(w.clone()) {
                        pins.push((k, w.clone(), u64::MAX / 2 + *wt));
                    }
                }
            }
        }
        pins.sort_by(|a, b| b.0.cmp(&a.0).then(b.2.cmp(&a.2)));
        pins.truncate(3);
        for (i, (_k, w, wt)) in pins.into_iter().enumerate() {
            candidates.insert(i, (w, wt));
        }
    }

    // 【v241】常用英文词置顶（判据与取舍见 `en_words` 模块头注释）。
    //
    // 与上面的 `english_literal`（只在 `parsed_end == 0` 成立）互补：这里覆盖
    // "开头能切出一两个音节、后面整段废掉"的英文词 —— 用户实测 `server`(`se`)/
    // `design`(`de`)/`render`(`ren`)/`shader`(`sha`)/`world`(`wo`) 旧版首位分别是
    // 「色驴儿 / 的死 / 认得 / 啥的 / 我」；`chrome`/`android`/`vscode` 则因开头
    // 三连辅音被形态规则否掉。判据换成**命中常用英文词表**，不是形态猜测，
    // 所以 `xuiianjukumulu`、`donghau`、`zhaung` 这些打错的拼音不会被抢走（不在表里）。
    //
    // 切得完整的一律不查表：`long`(龙)/`hen`(很)/`man`(慢) 这类同形词保持拼音。
    //
    // 【第二档：完整切分但词库查无此词】`time` = `ti|me` 是**合法**切分，第一版
    // 只认 `!full_match` 就漏了它（首位「题么」是 lattice 临时拼的，不是词库词）。
    // 判据要求同时在英文表里 + **≥2 个音节**（单音节的 `fan`/`can`/`song` 全是
    // 高频汉字，绝不能动）+ 词库确实没有这个整词 —— `nihao`/`zhongguo`/`wenti`
    // 都因 `word_by_pinyin` 命中而保持中文。
    let in_table = crate::decoder::en_words::is_common_english(&full);
    let en_hit = !english_literal
        && in_table
        && (!full_match
            || (sylls_pinyin.len() >= 2 && dict.word_by_pinyin.get(&full).is_none()));
    if en_hit {
        log::info!("[EnWord] {} -> 原文置顶", full);
        candidates.retain(|(w, _)| w != &full);
        candidates.insert(0, (full.clone(), u64::MAX));
    }

    // 【v240】打错拼音 → 最接近的合法解释（见 `fuzzy_edit_correct`）。
    //
    // 排在所有"钉整词"之后做，确保纠错结果能真正置顶：用户打完一串错拼音时，
    // 唯一想要的是一句**能读的中文**，而不是"原串英文回显 + 第一个音节的一堆单字"。
    // 触发条件（三条同时成立，缺一不可）：
    //   ① 主解析**不完整**（有残留）且不是英文直输串 —— 正常打字永远走不进来；
    //   ② 纠错代价在 `max(1, len/5)` 以内，且纠错后能完整切分；
    //   ③ 纠出的候选里有中文（全 ASCII 的说明没解出东西，不加）。
    // 注意：**只增不减**。原本的候选（含原串回显）全部保留在后面，用户想选英文也行。
    let mut edit_fix = false;
    let mut edit_words: Vec<String> = Vec::new();
    // 触发条件之一：**开头能切出音节、但后面一大段切不动，且已解析部分很少**。
    //
    // 为什么要有这一条（v240 实测踩到两次回归）：
    //   · `hello`：`he` 已解析 2/5 = 40%，纠错只需删一个 l → `helo` →「赫拉」，
    //     中文态打英文 `hello` 首位变「赫拉」；
    //   · `zhqian`：`parsed_end == 0`（开头就切不动），纠错会另辟蹊径解出「咋钱」，
    //     把原有容错通道（缩写/换位）给出的「之前」挤到第 5 位。
    // 所以：**开头就切不动 ⇒ 不纠错**（交给简拼/容错/英文直输，它们更懂缩写）；
    // 只有"开头切出 1~2 个音节、后面整段废掉"这种形态才是真的打错键。
    let parsed_ratio_ok = parsed_end > 0 && parsed_end * 3 <= full.chars().count();
    // 【v241】两条互斥的纠错来源，最终都走同一个"插入 + 置顶"通道：
    //   ① `fuzzy_edit_correct` —— 大段切不动（`xuiianjukumulu`），编辑代价 DP；
    //   ② `best_adjacent_swap` —— 只换一对相邻键，覆盖 ① 不能碰的两类：
    //      · 已解析占比高的（`donghau`：`dong|ha` 占 6/7，`hau`→`hua`）；
    //      · 能凑出切分但凑得难看的（`nihoa`：`ni|o|ha` → `ni|hao`）。
    // ② 的判据是"音节数严格更少"，所以不会误伤正常输入（`xian`/`hello`/`time`）。
    let mut fixed: Option<String> = None;
    let mut by_swap = false;
    // 【v326】正在打的英文单词前缀不纠错。
    //
    // 用户真机报障：「我已经按了多个键，但是一部分按键被吞显示了」，截图里
    // 打 obsidian 时组字区只剩 `o`，候选首位「哦白」。
    // 根因不是丢键：`obs` / `obsi` 能被 `best_adjacent_swap` 判成"只换一对键"，
    // 纠错一旦置顶就会把 `remainder` 清掉（v275 为了不让 "动画u" 残留），
    // 于是 composition 被截成已解析的 `o`，`bsi` 从显示里消失 —— 用户看到的
    // 就是"按键被吞"。实际缓冲一直完整（回车能上屏 obsidian）。
    //
    // 判据：形态像英文单词（2+ 元音、无 3 连辅、长度 4~15）的串正在往英文打，
    // 纠错只会把前缀吃掉。`zhidao`/`nihao` 这类真拼音要么能完整切分
    //（`full_match`，本段根本不进），要么元音/辅音连串不满足英文特征。
    // 【v382】"正在打英文词"的第二种形态：整串是某个常用英文词的前缀。
    //
    // 形态规则 `looks_like_english_word` 要求"无 3 连辅"，而 `workbu` 的 rkb 正好是
    // 三连辅 ⇒ 被判成非英文 ⇒ 纠错介入，把 `workbu` 纠成 `worebu`（2 次编辑，代价够低），
    // 随后 `put_front` 清掉 remainder，组字区从 `wo rkbu` 塌成 `wo`。
    // 用户实测：`workb` 显示完整，多打一个 `u` 就只剩 `wo`；继续打到 `workbuddy`
    // 纠错代价超阈值又恢复完整 —— 观感就是"拼音老被吞，打长了自己又出来"。
    // 查表前缀比形态猜测可靠（`work` 命中，`worebu`/`donghau` 不命中）。
    let typing_english = looks_like_english_word(&full)
        || crate::decoder::en_words::is_common_english_prefix(&full);
    if !full_match && !english_literal && !en_hit && parsed_ratio_ok && !typing_english {
        if let Some((_, f)) = fuzzy_edit_correct(&full, dict) {
            fixed = Some(f);
        }
    }
    if !full_match
        && !remainder_is_syllable_prefix(&remainder, dict)
        && fixed.is_none()
        && !en_hit
        && !typing_english
        && full.chars().count() >= 4
    {
        if let Some(f) = best_adjacent_swap(&full, dict, english_literal) {
            fixed = Some(f);
            by_swap = true;
        }
    }
    if let Some(fixed) = fixed {
        let first_is_ascii = candidates
            .first()
            .map(|(w, _)| !w.is_empty() && w.chars().all(|c| c.is_ascii()))
            .unwrap_or(false);
        {
            // 递归一次：`fixed` 必定能完整切分，所以这一次不会再次进入纠错分支。
            let sub = decode_pinyin(&fixed, dict);
            // 纠错结果本身是**单个音节**时（`zhaung`→`zhuang`），只取单字。
            //
            // 为什么：单音节串的候选里，未重排的引擎原始序会把容错凑出的多字词顶在
            // 前面 —— `zhuang` 实测是「祝阿/装/主按/转」（「祝阿」是 `zhu`+`ang` 模糊
            // 匹配的产物，词频还不低），拿它当纠错词置顶等于把垃圾钉死在第 1 位。
            // 单音节纠错要的就是那一个字（装/状/庄），多字词一律不取。
            let fixed_k = split_syllable_count(&fixed, dict).unwrap_or(0);
            let mut ins: Vec<String> = Vec::new();
            for (w, _) in sub.candidates.iter() {
                if w.is_empty() || ins.len() >= 4 {
                    continue;
                }
                if fixed_k == 1 && w.chars().count() != 1 {
                    continue;
                }
                if w.chars().any(|c| !c.is_ascii()) && !ins.iter().any(|x| x == w) {
                    ins.push(w.clone());
                }
            }
            // 价值判定：要有真实词组（纠错把串压成 2~3 个音节时只剩单字，不值得插入）。
            // 【v241】例外：纠错结果本身是单音节（`zhaung`→`zhuang`）时，"就只有这一个字"
            // 才是正确形态 —— 不能因为它不是词就判成没价值，否则 `worth=false` 连带
            // `edit_fix` 也不置位，proto 层会把原串按英文插回首位（实测首位变 `zhaung`）。
            let worth = first_is_ascii || fixed_k == 1 || ins.iter().any(|w| w.chars().count() >= 2);
            // 插入位置：**整段切不动**（残段 ≥2 字符，如 `xuiianjukumulu` 的 `iianjukumulu`）
            // 或原首选就是原串回显 → 纠错中文直接置顶；用户这时唯一想要的就是一句能读的话。
            // 只有尾部留半截（`wozhid` 的 `d`）时**完全不插** —— 那种情况主解析已经
            // 给出了「我知道」这类正确整词，纠错的「我知」只会把它顶下去，纯属帮倒忙。
            //
            // 【v241】`by_swap` 例外放行：换位纠错（`donghau`→`donghua`）残段只有 1 个
            // 字符（`u`），按"残段 ≥2"的老规矩会被挡掉；但换位是**音节数严格更少**才
            // 采纳的高可信结果，此时用户要的就是「动画」，必须置顶。
            let put_front = first_is_ascii || remainder.chars().count() >= 2 || by_swap;
            if put_front && worth && !ins.is_empty() {
                let mut seen: std::collections::HashSet<String> =
                    candidates.iter().map(|(w, _)| w.clone()).collect();
                let mut ins_kept: Vec<(String, u64)> = Vec::new();
                for (i, w) in ins.iter().enumerate() {
                    if seen.insert(w.clone()) {
                        ins_kept.push((w.clone(), u64::MAX / 2 - i as u64));
                    }
                }
                // 【v241】`edit_words` 必须记**全部**纠错词（含原本已在候选里的），
                // 不能只记 `ins_kept`（那只是"新出现的"）。
                // 反例（v240 实测）：`donghau` → `donghua` 的候选是 [动画, 动化, 东华…]，
                // 而原串的容错候选里**已经有「动画」** ⇒ 它进不了 `ins_kept`，也就进不了
                // 置顶名单，最终排成「动化/东华/冬化/动哈/动画」——纠错算对了却没置顶。
                // proto 层按 `edit_words` 顺序从 candidates 里摘词前移，所以这里给全量即可。
                if !ins_kept.is_empty() || !ins.is_empty() {
                    edit_words = ins.clone();
                    if !ins_kept.is_empty() {
                        ins_kept.extend(candidates);
                        candidates = ins_kept;
                    }
                    edit_fix = true;
                    // 【v275】纠错是「整串重新解读」，不是「部分匹配」：主解析留下的
                    // 半截尾巴必须一并吃掉。反例（实测）：`donghau` → 换位纠出错出
                    // 「动画」，但 remainder 还挂着 `u`，于是 commit="动画" 的同时
                    // preedit="u"，组词态没结束，用户再按空格就把裸字母 u 吐进正文，
                    // 正文变成「动画u」。
                    //
                    // 只在置顶成功（put_front && worth）后才清 —— `wozhid` 那种
                    // 纠错不置顶的场合必须原样保留，否则会把「我知道」的尾 `d` 弄丢。
                    // 只在**存在已解析部分**时才截尾：`shne` 这种整串未解析、
                    // 仅靠换位纠错成 `shen` 的输入，composition/remainder 都是整串
                    // 长度相等；若照样截成 0 并把 remainder 清空，组字区拼音会
                    // 突然消失（用户报「输入 shne 不显示拼音」）。整串未解析时保留
                    // 原串作为组字区显示，用户仍能看到自己打的字母。
                    let rem_chars = remainder.chars().count();
                    if rem_chars > 0 && composition.chars().count() > rem_chars {
                        let keep = composition.chars().count().saturating_sub(rem_chars);
                        let cut = composition
                            .char_indices()
                            .nth(keep)
                            .map(|(i, _)| i)
                            .unwrap_or(composition.len());
                        composition.truncate(cut);
                        remainder.clear();
                    }
                }
            }
        }
    }

    // 【全拼 v415】完整多音节中文输入：默认整句 = 全拼统一整句（best_cover），放到
    // 首位。旧逻辑会被 pin_prefix_words / inject_tail_words / enum_pinyin_compose
    // 插成「就近」这种前缀词，导致安卓端打 jiujingkaoyande 首位是「就近」、打
    // kaifang 首位是「开发」而不是完整整句。英文置顶、纠错置顶等不覆盖。
    if full_match
        && sylls_pinyin.len() >= 2
        && !en_hit
        && !edit_fix
        && composition.chars().count() >= 2
        && composition.chars().all(|c| !c.is_ascii())
    {
        match candidates.iter().position(|(w, _)| w == &composition) {
            Some(p) if p > 0 => {
                let item = candidates.remove(p);
                candidates.insert(0, item);
            }
            None => candidates.insert(0, (composition.clone(), u64::MAX / 2)),
            _ => {}
        }
    }

    // 【全拼 v415】长整句（>=4 音节）句子模型择优：
    // PC/安卓/Linux 共用同一套引擎与随包 4.5MB 句子模型。词典 N-best 只从
    // 完整音节组句里取一小池（最多 8 条，不进展示列表），再把「当前整句 +
    // 池内整句」交给模型按整句通意识别；只有模型比当前首选高出 0.15（平均
    // 对数概率）且确有更通顺整句时才换首位。九键不经过这里，原有优化不受影响。
    // 换首位后下面「2~5 字拆分组合」会按新的首位重新生成。
    if full_match && remainder.is_empty() && sylls_pinyin.len() >= 4 && !edit_fix && !en_hit {
        let m = sylls_pinyin.len();
        let is_full_cjk = |w: &str| w.chars().count() == m && w.chars().all(|c| !c.is_ascii());
        let leader = candidates
            .first()
            .filter(|(w, _)| is_full_cjk(w))
            .map(|(w, _)| w.clone())
            .or_else(|| {
                let c = composition.clone();
                if is_full_cjk(&c) { Some(c) } else { None }
            });
        if let Some(leader) = leader {
            let mut pool: Vec<String> = vec![leader.clone()];
            for (w, _) in candidates.iter().skip(1) {
                if pool.len() >= 4 { break; }
                if is_full_cjk(w) && !pool.iter().any(|x| x == w) {
                    pool.push(w.clone());
                }
            }
            let nb = pinyin_compose_nbest(&sylls_pinyin, dict, 32, "");
            for w in nb.into_iter().take(8) {
                if pool.len() >= 12 { break; }
                if is_full_cjk(&w) && !pool.iter().any(|x| x == &w) {
                    pool.push(w);
                }
            }
            if pool.len() >= 2 {
                let refs: Vec<&str> = pool.iter().map(|s| s.as_str()).collect();
                if let Some(scores) = crate::lm_rerank::score_sentences("", &refs) {
                    if scores.len() == pool.len() {
                        let mut bi = 0usize;
                        for i in 1..scores.len() {
                            if scores[i] > scores[bi] { bi = i; }
                        }
                        if bi > 0 && scores[bi] - scores[0] > 0.15 {
                            let chosen = pool[bi].clone();
                            if let Some(pos) = candidates.iter().position(|(w, _)| w == &chosen) {
                                let item = candidates.remove(pos);
                                candidates.insert(0, item);
                            } else {
                                candidates.insert(0, (chosen.clone(), u64::MAX / 2 - 1));
                            }
                            composition = chosen;
                        }
                    }
                }
            }
        }
    }

    // 【全键/14键/双拼共用】长句首位之后优先给出首位自身的 2~5 字拆分组合
    // （如 我们 / 这里 / 天气 / 不错 / 天气不错），不再把整句只改一个字的“近似整句”
    // 排在前面；3~5 字短句仍保留局部改字纠错。只在完整切分且首位为中文长句时启用。
    if full_match && sylls_pinyin.len() >= 3 {
        if let Some((base, _)) = candidates.first().cloned() {
            let is_cjk = base.chars().count() == sylls_pinyin.len()
                && base.chars().all(|c| !c.is_ascii());
            if is_cjk {
                let base_len = base.chars().count();
                let extras = if base_len >= 3 {
                    let mut v = split_combo_variants(dict, &base, 12);
                    if base_len <= 5 {
                        for e in local_edit_variants(dict, &base, &sylls_pinyin, &[], 4) {
                            if e.0 != base && !v.iter().any(|(w, _)| w == &e.0) {
                                v.push(e);
                            }
                        }
                    }
                    v
                } else {
                    local_edit_variants(dict, &base, &sylls_pinyin, &[], 6)
                };
                if !extras.is_empty() {
                    let mut merged: Vec<(String, u64)> = Vec::with_capacity(candidates.len() + extras.len());
                    merged.push(candidates[0].clone());
                    for e in extras {
                        if !merged.iter().any(|(w, _)| w == &e.0) {
                            merged.push(e);
                        }
                    }
                    for (w, wt) in candidates.iter().skip(1) {
                        // 全键长句：首位之后不再保留原始候选池里与首位几乎等长的
                        // 近似整句（如 8 字句后的 9 字同音错句），只留 2~5 字拆分组合、
                        // 更短词组与单字，与九键路径保持一致。
                        if base_len >= 6 && w.chars().count() > 5 {
                            continue;
                        }
                        if !merged.iter().any(|(x, _)| x == w) {
                            merged.push((w.clone(), *wt));
                        }
                    }
                    candidates = merged;
                }
            }
        }
    }

    PinyinResult {
        composition,
        candidates,
        syllables_pinyin: sylls_pinyin,
        remainder,
        edit_fix,
        edit_words,
        en_literal: if en_hit { Some(full.clone()) } else { None },
    }
}

/// 九键逐音节状态机
pub struct T9State {
    /// 已确认音节（拼音）
    pub committed: Vec<String>,
    /// 当前正在输入的音节数字缓冲
    pub pending: String,
}

impl T9State {
    pub fn new() -> Self {
        T9State {
            committed: Vec::new(),
            pending: String::new(),
        }
    }

    /// 输入一个数字键，返回当前音节的所有候选拼音（左侧拼音栏）
    pub fn input_digit(&mut self, d: char, dict: &Dict) -> Vec<String> {
        self.pending.push(d);
        dict.syll_by_t9
            .get(&self.pending)
            .cloned()
            .unwrap_or_default()
    }

    /// 确认当前音节为某个拼音（从候选中选）
    pub fn select_syllable(&mut self, syll: &str) {
        self.committed.push(syll.to_string());
        self.pending.clear();
    }

    /// 当前 pending 音节候选对应的候选汉字（默认取第一个音节）
    pub fn current_chars(&self, dict: &Dict) -> Vec<(String, u64)> {
        if let Some(sylls) = dict.syll_by_t9.get(&self.pending) {
            if let Some(s) = sylls.first() {
                return dict.char_by_syll.get(s).cloned().unwrap_or_default();
            }
        }
        Vec::new()
    }

    /// 已确认音节拼接出的 T9 数字串（用于整词查询）
    pub fn committed_t9(&self) -> String {
        self.committed.iter().map(|s| pinyin_to_t9(s)).collect()
    }

    /// 已确认整串的整词候选（如 ni+hao -> 你好）
    pub fn word_candidates(&self, dict: &Dict) -> Vec<(String, u64)> {
        let t9 = self.committed_t9();
        dict.word_by_t9
            .get(&t9)
            .map(|l| l.iter().map(|(wi, wt)| dict.word_at(*wi, *wt)).collect())
            .unwrap_or_default()
    }
}

impl Default for T9State {
    fn default() -> Self {
        Self::new()
    }
}

/// 九键解码结果（自动切分，供 UI 直接消费）
pub struct T9Result {
    /// 拼音串（默认选音），如 "ni hao"
    pub composition: String,
    /// 整词候选（按词频）
    pub words: Vec<(String, u64)>,
    /// 单字候选（按词频，已去重）
    pub chars: Vec<(String, u64)>,
    /// 每个切分位置的候选拼音（歧义，如 [["ni","mi"],["gao","hao"]]）
    pub syllables: Vec<Vec<String>>,
    /// 进行中尾音节的候选首字母（如 pending="4" -> [h, g, i]），
    /// 供左侧栏显示下一段可选首字母 + 顶部拼音串显示进行中字母。
    pub pending_alts: Vec<String>,
    /// 左侧栏【逐段额外可选读音】：(拼音, 覆盖键数)，与 `syllables` 前 n 段一一对应
    /// （进行中尾音节段为空的占位）。每段包含：
    /// - 短音：覆盖本段前 L 键(L < 段长)的合法音节，如 "424" 段 -> ("ha",2)("ga",2)；
    /// - 单字母：本段每键的候选字母（如 "42" -> h/g/i + a/b/c，key_len=1）。
    /// 同长度备选（锁段用）仍在 `syllables` 中。点短音/单字母时按该读音【重切分整串】
    /// （如 424242 点 "424" 段的 "ha" -> 重分成 ha|ha|ha -> 哈哈哈）。
    pub seg_extra: Vec<Vec<(String, usize)>>,
}

/// 九键数字键 -> 该键上的字母（按拼音声母词频排序，最常见排前）。
/// 用于显示「进行中音节」的候选首字母（如 pending="4" -> [h, g, i]）。
fn t9_key_letters(d: char) -> &'static [&'static str] {
    match d {
        '2' => &["a", "b", "c"],
        '3' => &["e", "d", "f"],
        '4' => &["h", "g", "i"],
        '5' => &["j", "k", "l"],
        '6' => &["n", "m", "o"],
        '7' => &["s", "r", "q", "p"],
        '8' => &["t", "u", "v"],
        '9' => &["x", "w", "y", "z"],
        _ => &[],
    }
}

/// 两个字是否能组成词典里真实存在的双字词（按 `word_to_pinyin` 判定）。
fn pair_is_dict_word(dict: &Dict, a: char, b: char) -> bool {
    let mut pair = String::with_capacity(8);
    pair.push(a);
    pair.push(b);
    dict.word_to_pinyin.contains_key(&pair)
}

/// 九键整句 Viterbi 的相邻单字衔接分：
/// - 两字能组成真实双字词：奖励（让「想让 / 中尉 / 知道」压过任意拼字）；
/// - 字间共现表里有记录：轻微奖励；
/// - 既不是词也没有共现：惩罚（压掉「像让 / 中为 / 中看」这类无意义拼凑）。
fn t9_pair_transition_score(dict: &Dict, prev: char, cur: char) -> f64 {
    if pair_is_dict_word(dict, prev, cur) {
        3.2
    } else {
        let a = dict.assoc_score(prev, cur);
        if a > 0 { 1.0 } else { -6.0 }
    }
}

/// 唯一化汉字候选（按已排序的词频，保留首次出现）
/// 首位整句的「拆分纠错」候选：长句里只错了一个字或一个词时，用户不必
/// 重新锁拼音，直接在候选栏选纠正后的整句。
///
/// 生成两类同长度变体：
/// 1) 词级：按 Viterbi 路径把首位切成词，把其中某一个词换成同九键码的其它词
///    （如「会徽测试通过」→「回归测试通过」）；
/// 2) 字级：按当前 active 读音，把某一位置的字换成同音字（如「回贵测试通过」→「回归…」）。
/// 只插在首位之后，最多 `limit` 条，不替换原有候选。
/// 首位长句候选的“拆分组合”：把首位按词典最长匹配切成自然词，再合并相邻自然词成
/// 2/3/4/5 字组合（如 不过 / 没想到 / 不过没想到 / 刺中 / 刺中软肋 / 软肋），
/// 最后补上首位内部真实存在的词典子串。用于替代过去把整句改一两个字的“近似整句”变体：
/// 候选栏应依次给出「整句 -> 可分段/可续打的 2~5 字组合 -> 其余候选 -> 单字」。
fn split_combo_variants(dict: &Dict, base: &str, limit: usize) -> Vec<(String, u64)> {
    use std::collections::HashSet;
    let chars: Vec<char> = base.chars().collect();
    let n = chars.len();
    if limit == 0 || n < 3 {
        return Vec::new();
    }
    let is_word = |s: &str| {
        dict.word_to_pinyin.contains_key(s) || dict.word_by_pinyin.contains_key(s)
    };
    let mut seen: HashSet<String> = HashSet::new();
    seen.insert(base.to_string());
    let mut out: Vec<(String, u64)> = Vec::new();
    let weight = u64::MAX / 4;

    // 1) 对首位做从左到右的最长词典匹配，得到自然词边界（“不过 / 没想到 / 会 / 被 / 人 / 刺中 / 软肋 / 啊”）。
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut pos = 0usize;
    while pos < n {
        let max_l = (n - pos).min(5);
        let mut chosen = 1usize;
        for l in (2..=max_l).rev() {
            let sub: String = chars[pos..pos + l].iter().collect();
            if is_word(&sub) {
                chosen = l;
                break;
            }
        }
        spans.push((pos, chosen));
        pos += chosen;
    }
    // 2) 以多字自然词为起点，向后合并相邻词（可含中间单字），总长 2..=5；
    //    不从单字词起头，避免切出“过没想到”这类跨词边界碎片。
    for (i, &(start, _)) in spans.iter().enumerate() {
        if spans[i].1 < 2 {
            continue;
        }
        let mut end = start;
        let mut has_multi = false;
        for &(_, slen) in spans.iter().skip(i) {
            if end + slen - start > 5 {
                break;
            }
            end += slen;
            if slen >= 2 {
                has_multi = true;
            }
            let len = end - start;
            if len >= 2 && has_multi {
                let text: String = chars[start..end].iter().collect();
                if text != base && seen.insert(text.clone()) {
                    out.push((text, weight.saturating_sub(out.len() as u64)));
                }
            }
        }
    }

    // 3) 词典里真实存在的连续子串（长度 2..=5），补齐自然词切分没覆盖到的词
    //    （如 想到 / 被人 / 刺中 / 软肋）。按长度从短到长排列，逐字起点扫描。
    for want_len in 2..=5 {
        if want_len >= n {
            continue;
        }
        for start in 0..=n - want_len {
            if out.len() >= limit {
                break;
            }
            let sub: String = chars[start..start + want_len].iter().collect();
            if seen.contains(&sub) {
                continue;
            }
            if is_word(&sub) && seen.insert(sub.clone()) {
                out.push((sub, weight.saturating_sub(out.len() as u64)));
            }
        }
    }
    out.truncate(limit);
    out
}

fn local_edit_variants(
    dict: &Dict,
    base: &str,
    active: &[String],
    path: &[(String, u64)],
    limit: usize,
) -> Vec<(String, u64)> {
    if limit == 0 || base.chars().count() < 3 {
        return Vec::new();
    }
    let chars: Vec<char> = base.chars().collect();
    let n = chars.len();
    let mut out: Vec<(String, u64)> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    seen.insert(base.to_string());

    // 1) 词级换词：用路径覆盖的段拼出原词的九键码，再到同码桶里找替代词。
    if path.len() >= 2 {
        let path_ok = path.iter().map(|(w, _)| w.chars().count()).sum::<usize>() == n
            && active.len() == n;
        if path_ok {
            let mut pos = 0usize;
            for (token, _) in path {
                let wlen = token.chars().count();
                if wlen == 0 || pos + wlen > n {
                    break;
                }
                // 叠词（看看/想想）不参与整词替换：同码桶里的「姥姥/牢牢」等叠词
                // 替换进句子会变成“你姥姥”这类与原句无关的噪声候选。
                let mut tchars = token.chars();
                if let Some(first_tc) = tchars.next() {
                    if wlen >= 2 && tchars.all(|c| c == first_tc) {
                        pos += wlen;
                        continue;
                    }
                }
                let key: String = active[pos..pos + wlen].iter().map(|s| {
                    dict.syll_to_t9.get(s.as_str()).map(|x| x.as_str()).unwrap_or("")
                }).collect();
                if !key.is_empty() {
                    if let Some(list) = dict.word_by_t9.get(&key) {
                        let mut per_token = 0usize;
                        for (wi, wt) in list.iter().take(16) {
                            if dict.colloc_words.contains(wi) {
                                continue;
                            }
                            let alt = &dict.word_pool[*wi as usize];
                            if alt == token || alt.chars().count() != wlen {
                                continue;
                            }
                            let mut cand = String::with_capacity(base.len() + 8);
                            cand.extend(chars[..pos].iter());
                            cand.push_str(alt);
                            cand.extend(chars[pos + wlen..].iter());
                            if seen.insert(cand.clone()) {
                                out.push((cand, wt.saturating_mul(4)));
                                per_token += 1;
                            }
                            // 每个词位最多取 2 条，避免整列都被最后一个词的变体占满
                            if per_token >= 2 {
                                break;
                            }
                        }
                    }
                }
                pos += wlen;
            }
        }
    }

    // 2) 字级同音替换：保留其余字不变，只改一个位置。
    if active.len() == n && out.len() < limit {
        for i in 0..n {
            let Some(list) = dict.char_by_syll.get(&active[i]) else {
                continue;
            };
            let orig = chars[i];
            let mut per_pos = 0usize;
            for (ch, w) in list.iter().take(12) {
                let mut it = ch.chars();
                let Some(c) = it.next() else { continue };
                if c == orig || it.next().is_some() {
                    continue;
                }
                // 只接受与相邻字能成词/有共现的替换：避免把「想看」改成
                // 「想牢 / 想姥」这类只同音、却不成词的拼凑变体。
                let left_ok = i > 0 && {
                    let l = chars[i - 1];
                    pair_is_dict_word(dict, l, c) || dict.assoc_score(l, c) > 0
                };
                let right_ok = i + 1 < n && {
                    let r = chars[i + 1];
                    pair_is_dict_word(dict, c, r) || dict.assoc_score(c, r) > 0
                };
                if !left_ok && !right_ok {
                    continue;
                }
                let mut cand = String::with_capacity(base.len() + 4);
                cand.extend(chars[..i].iter());
                cand.push(c);
                cand.extend(chars[i + 1..].iter());
                if seen.insert(cand.clone()) {
                    out.push((cand, *w));
                    per_pos += 1;
                }
                // 每个位置最多取 2 条，保证整句各段都有可替换项
                if per_pos >= 2 {
                    break;
                }
            }
        }
    }
    out.truncate(limit);
    out
}

fn unique_chars(mut v: Vec<(String, u64)>) -> Vec<(String, u64)> {
    let mut seen = std::collections::HashSet::new();
    v.retain(|(c, _)| seen.insert(c.clone()));
    v
}

/// 拼音音节的使用频率：取其最高频单字（char_by_syll 首位）的权重；无单字（如
/// 单字母占位）则 0。用于左栏同一字母数内按常用度排列备选读音。
fn syll_freq(syll: &str, dict: &Dict) -> u64 {
    dict.char_by_syll
        .get(syll)
        .and_then(|l| l.first())
        .map(|(_, w)| *w)
        .unwrap_or(0)
}

/// 尾部重复字母 → 重复字候选：如 "hahhhhhhhh"（ha 后跟一串 h）应理解为 9 个 "ha"，
/// 生成 哈哈哈哈哈…（9 个哈），而不是只剩 哈哈/哈 单音节候选。用户连按/按住同一键
/// （h 键按住不放，或打了 ha 又补一串 h 表示"哈哈…"）时，把尾部重复字母解释成
/// 重复上一音节。
/// 纯单声母重复输入（如 "hhhhhhh"）没有已解析音节：直接取该首字母的「首位单字」
/// 重复（h→或→或或或…；w→我→我我我…；s→是→是是是…），>=3 才触发，避免与
/// "hh" 的 呵呵/哈哈 等首字母简拼词候选重叠。
/// 权重取 MAX/4：低于整串续接词/用户自学习整词（MAX/2 层），避免压掉用户高频词；
/// 高于普通组词（MAX/8）与单字，保证重复候选稳定靠前。
fn repeated_syll_candidates(sylls: &[String], remainder: &str, dict: &Dict) -> Vec<(String, u64)> {
    if remainder.is_empty() {
        return Vec::new();
    }
    let chs: Vec<char> = remainder.chars().collect();
    let first = chs[0];
    if chs.len() < 2 {
        return Vec::new();
    }
    let all_same = chs.iter().all(|&c| c == first);
    // 纯单声母重复输入（sylls 空，如 "hhhhh"）：用该首字母的首位单字重复。
    if sylls.is_empty() {
        if !all_same || chs.len() < 3 {
            return Vec::new();
        }
        let pc = prefix_syll_candidates(&first.to_string(), dict);
        let Some((c, _)) = pc.first() else {
            return Vec::new();
        };
        let total = chs.len();
        // 连击出字（hahhhhhhhh→哈哈哈哈哈）是用户按住同一键的明确意图，
        // 权重须压过"ha+hei"等整串续接词（u64::MAX/2 + 词频），否则重复字被
        // 挤到翻页都看不到（"hahhhhhhhh 只剩 哈嘿…"回归）。
        let rw = u64::MAX / 2 + u64::MAX / 4;
        let mut out = vec![(c.repeat(total), rw)];
        if total > 2 {
            out.push((c.repeat(total - 1), rw - 1));
        }
        return out;
    }
    let last = &sylls[sylls.len() - 1];
    if last.len() < 2 || last.chars().next() != Some(first) {
        return Vec::new();
    }
    let Some((c, _)) = dict.char_by_syll.get(last).and_then(|l| l.first()) else {
        return Vec::new();
    };
    // 【v58 候选冻结修复】旧版要求 remainder 是"纯单字符重复"（chs.all(c==first)），
    // 但连打 ha 时手滑多按一个 h → remainder="hhahaha…" 混了 h/a → 直接返回空 →
    // DP 已切到第 4 个 ha 就冻结（"hh"切不出 ha、单 h 非音节），候选永远停在
    // 「哈哈哈哈」不随后续键更新（用户实测）。
    // 放宽：remainder 字符集 ⊆ 末音节字符集（ha→{h,a}）即视为"在重复末音节"，
    // 额外重复数取 max(末音节不重叠出现次数, 纯单字符时的 remainder 长度)。
    let last_chars: std::collections::HashSet<char> = last.chars().collect();
    if !chs.iter().all(|ch| last_chars.contains(ch)) {
        return Vec::new();
    }
    let extra_by_match = remainder.matches(last.as_str()).count();
    let extra = if all_same { chs.len().max(extra_by_match) } else { extra_by_match };
    let total = sylls.len() + extra;
    if total < 2 {
        return Vec::new();
    }
    let rw = u64::MAX / 2 + u64::MAX / 4;
    let mut out = vec![(c.repeat(total), rw)];
    if total > 2 {
        out.push((c.repeat(total - 1), rw - 1));
    }
    out
}

/// 把数字串切分为合法音节，剩余部分作为 pending（进行中音节）。
///
/// 采用【从左到右最大匹配】(maximal-munch) 切分，用 DP 实现并全局偏好：
/// ① 段数最少（尽量不拆长音节，如 "94264" 保持单音节 zhang/xiang）；
/// ② 段数相同时，段长序列按「前面段更短」优先（lex_lt）：歧义处选对边界，
///    如 "9694432642"(wozhidaoha) 在 4 段时 [96,944,326,42](dao+ha) 优于 [96,944,3264,2](fang+a)。
/// 例如：
/// - "37468" -> ["37","468"] = er+gou（二狗/儿狗），而非 ["3","7468"]=e+shou——
///   旧实现只记录「首个可达」(最短)段，会把 "37468" 误切成 e+shou，"gou" 再也选不到
///   （此 bug 的彻底修复还配合 `DecoderSession::set_t9_forced` 的整串重切分：左栏点 er 即重切成 er|468）。
/// - "94264" -> ["94264"] = zhang/xiang（单音节，不拆成多个短音节）。
/// - "64426" -> ["64","426"] = ni+hao（你好）。
/// - "9694432653" -> 我知道了；"4242424242" -> hai+chai+cha（哈哈哈类）。
///
/// 注意：单键 T9 数字（如 "2"=a、"6"=o、"9"=w/x/y/z）也是合法音节，本函数允许其作为段；
/// 这不影响整词候选（整词按完整数字串在 word_by_t9 查表），仅影响顶部拼音串显示与左栏分段。
/// 左栏"按段并排展示所有拼音备选"由 Kotlin 侧实现，本函数只负责切分。
pub fn split_t9(digits: &str, dict: &Dict) -> (Vec<String>, String) {
    split_t9_with_rhythm(digits, dict, &[])
}

/// 词感知切分 + 可选的「用户节奏停顿边界」软提示。
///
/// `rhythm_marks` 是数字串里**停顿后下一键到来前**的边界位置（1..len），
/// 表示用户在这一位之后有过明显停顿。它只作为切分打分的软信号：跨过该边界的
/// 单字/词边会被扣一个固定小罚分，但真正的强词仍可压过它；`marks` 为空时与旧版
/// `split_t9` 完全一致（包括整串精确命中词库读音的快速路径）。
pub fn split_t9_with_rhythm(
    digits: &str,
    dict: &Dict,
    rhythm_marks: &[usize],
) -> (Vec<String>, String) {
    let n = digits.len();
    let marks: Vec<usize> = {
        let mut m: Vec<usize> = rhythm_marks
            .iter()
            .copied()
            .filter(|&p| p > 0 && p < n)
            .collect();
        m.sort_unstable();
        m.dedup();
        m
    };
    // 【v282】整串精确命中词库时，优先采用**最高频那个词的真实读音切分**。
    //
    // 下面的「最少段数」启发式只看音节合法性，不知道词库：424242 会被切成
    // 424|242（hai|cha，两段），而词库里 424242 的首位是「哈哈哈」(ha ha ha)。
    // 于是 `decode_t9_core` 拼出「哈哈哈」后，`rank_words_by_active` 发现它的
    // 读音 ha ha ha 与分词 hai|cha 对不上，整条当"同数字串但读音无关"滤掉 ——
    // 实测用户打 424242 只剩一个「还」，连「哈哈」都没有。
    //
    // 整串精确命中意味着这串数字完整对应某个词的全部读音，用户按了那么多键
    // 多半就是要这个词，它的读音就是最可靠的切分依据。
    // 跳过搭配词：它们不进候选（见 Dict::colloc_words），拿它们定切分会误导。
    if marks.is_empty() {
        if let Some(list) = dict.word_by_t9.get(digits) {
            if let Some((wi, _)) = list
                .iter()
                .find(|(wi, _)| !dict.colloc_words.contains(wi))
            {
                if let Some((py, _)) = dict.word_to_pinyin.get(&dict.word_pool[*wi as usize]) {
                    let syls: Vec<&str> = py.split_whitespace().collect();
                    if !syls.is_empty()
                        && syls.iter().all(|s| dict.syll_to_t9.contains_key(*s))
                    {
                        let keys: Vec<String> = syls
                            .iter()
                            .map(|s| dict.syll_to_t9[*s].clone())
                            .collect();
                        // 校验：各音节九键码拼起来必须正好等于整串（防止读音表与
                        // 数字索引不一致时给出错切分，那样比原启发式更糟）
                        if keys.concat() == digits {
                            return (keys, String::new());
                        }
                    }
                }
            }
        }
    }
    split_t9_word_aware(digits, dict, &marks)
}

/// 数字串九键切分的词感知 DP。
///
/// 旧实现只按「音节合法 + 段数最少」贪心切分，遇到跨词边界的同码数字就会
/// 把已经成词的前缀拆坏：
///   `... tian qi` 输入到 `842674` 时能组成「天气」；再按一个 `2` 变成
///   `8426742`，旧切分会把 `742` 并成 `sha`，首位从「天气」翻成「天杀」，
///   用户正在打的「天气不错」被反复打断。
///
/// 这里改为在数字串上直接做 token 级 DP：
///  - 单音节边：合法音节（char_by_t9 最高频字权重）；
///  - 多音节词边：word_by_t9 命中且读音/字数严格匹配（与 t9_compose 同一套
///    词频 + token 惩罚打分）；
///  - 尾音节未完成：如果当前已完整解析的前缀里已经成词，而后面的剩余数字
///    只是某个更长音节的前缀，且强行把剩余数字并成完整音节会破坏该词
///    （即该前缀边界不在完整路径上），则保留已成的词，把尾部交给 pending。
///  这样「天气」+ 未完成 `2` 不会被重新切回 `tian sha`；单独输入 `742`
///  没有已成词前缀，仍保持 `sha` 的原有行为。
fn split_t9_word_aware(digits: &str, dict: &Dict, rhythm_marks: &[usize]) -> (Vec<String>, String) {
    let n = digits.len();
    if n == 0 {
        return (Vec::new(), String::new());
    }
    const TOKEN_PENALTY: f64 = 22.5;
    const MAX_WORD_SYL: usize = 8;
    const MAX_WORD_BRANCH: usize = 20;
    const MAX_WORD_DIGITS: usize = 48;
    const PENDING_SAVE_PENALTY: f64 = 1.5;
    // 切分边跨过用户的明显停顿边界时的软罚分（对数分数量纲）。
    // 只用于打破接近的歧义，不推翻高置信整词（用户节奏介入必须克制）。
    const RHYTHM_CROSS_PENALTY: f64 = 2.5;
    let rhythm_penalty = |i: usize, j: usize| -> f64 {
        if rhythm_marks.iter().any(|&m| m > i && m < j) {
            RHYTHM_CROSS_PENALTY
        } else {
            0.0
        }
    };

    // 每个数字位置出发的合法单音节边（终点 + 该音节最高频字权重）。
    let mut syll_edges: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
    for i in 0..n {
        let max_l = std::cmp::min(6, n - i);
        for l in 1..=max_l {
            let seg = &digits[i..i + l];
            let valid = dict
                .syll_by_t9
                .get(seg)
                .map_or(false, |v| !v.is_empty());
            if !valid {
                continue;
            }
            // 单音节边权重只看「语料/字形频率」，不能直接使用自学习分层标记
            // （USER_TIER=1e9, 实际是偏好排序标记而不是真实词频）。真机用户词库
            // 里只要学过任意单字（如「这/好/是」），char_by_t9 的权重就会变成
            // ~1e9，压过所有多字词边，DP 会退回逐字切分（实测手机端
            // `...943|548|426...` 把「这里/天气」拆成「这就/好/是」）。
            // 这里把用户分层权重视作温和偏好（≤1e6），并取该段最高字频候选，
            // 保证词边（这里/天气）在数字串上仍能胜出。
            let split_char_w = |w: u64| -> f64 {
                if crate::decoder::user_dict::user_learn_count(w).is_some() {
                    let n = crate::decoder::user_dict::user_learn_count(w).unwrap_or(0) as f64;
                    (500_000.0 + 20_000.0 * n.min(50.0)).min(1_000_000.0)
                } else {
                    w as f64
                }
            };
            let w = dict
                .char_by_t9
                .get(seg)
                .and_then(|l| {
                    l.iter()
                        .take(12)
                        .map(|(_, w)| split_char_w(*w))
                        .fold(None, |acc: Option<f64>, x| Some(acc.map_or(x, |a| a.max(x))))
                })
                .or_else(|| {
                    dict.syll_by_t9.get(seg).and_then(|sylls| {
                        sylls
                            .iter()
                            .filter_map(|s| {
                                dict.char_by_syll.get(s.as_str()).and_then(|c| {
                                    c.iter()
                                        .take(12)
                                        .map(|(_, w)| split_char_w(*w))
                                        .fold(None, |acc: Option<f64>, x| {
                                            Some(acc.map_or(x, |a| a.max(x)))
                                        })
                                })
                            })
                            .fold(None, |acc: Option<f64>, x| {
                                Some(acc.map_or(x, |a| a.max(x)))
                            })
                    })
                })
                .unwrap_or(1.0)
                .max(1.0);
            syll_edges[i].push((i + l, w));
        }
    }

    let mut best: Vec<f64> = vec![f64::NEG_INFINITY; n + 1];
    let mut prev: Vec<Option<usize>> = vec![None; n + 1];
    // Some(wi) 表示这一步是多音节词典词边（wi 为 word_pool 下标）；None 是单音节边。
    let mut prev_word: Vec<Option<u32>> = vec![None; n + 1];
    let mut has_word: Vec<bool> = vec![false; n + 1];
    best[0] = 0.0;

    for i in 0..n {
        if !best[i].is_finite() {
            continue;
        }
        // 1) 单音节边（始终可用，作为词边的兜底）。
        for &(j, w) in &syll_edges[i] {
            let score = best[i] + w.ln().max(0.0) - TOKEN_PENALTY - rhythm_penalty(i, j);
            if score > best[j] + 1e-9 {
                best[j] = score;
                prev[j] = Some(i);
                prev_word[j] = None;
                has_word[j] = has_word[i];
            }
        }
        // 2) 多音节词边：从 i 向后枚举所有可能的数字终点，查 word_by_t9。
        //    词表里的 key 本身就是各音节九键码拼接；这里再校验字数/读音拼回的数字
        //    与切片完全一致，避免词表脏数据（如 8 字挂 15 段读音）影响切分。
        let max_j = std::cmp::min(n, i + MAX_WORD_DIGITS);
        for j in (i + 1)..=max_j {
            let key = &digits[i..j];
            let Some(list) = dict.word_by_t9.get(key) else { continue };
            let mut edge_best: Option<(f64, u32)> = None;
            for (wi, ww) in list.iter().take(MAX_WORD_BRANCH) {
                if dict.colloc_words.contains(wi) {
                    continue;
                }
                let text = &dict.word_pool[*wi as usize];
                let n_chars = text.chars().count();
                if n_chars < 2 || n_chars > MAX_WORD_SYL {
                    continue;
                }
                let Some((py, _)) = dict.word_to_pinyin.get(text) else { continue };
                let sylls: Vec<&str> = py.split_whitespace().collect();
                if sylls.len() != n_chars {
                    continue;
                }
                let mut off = 0usize;
                let mut py_ok = true;
                for s in &sylls {
                    let Some(k) = dict.syll_to_t9.get(*s) else {
                        py_ok = false;
                        break;
                    };
                    if off + k.len() > key.len() || !key[off..].starts_with(k.as_str()) {
                        py_ok = false;
                        break;
                    }
                    off += k.len();
                }
                if !py_ok || off != key.len() {
                    continue;
                }
                if dict.learned_only.contains(text)
                    && crate::decoder::user_dict::user_learn_count(*ww).unwrap_or(0)
                        < LEARN_SEG_MIN_PICKS
                {
                    continue;
                }
                let eff = t9_eff_freq(dict.static_weight.get(wi).copied(), *ww).max(1.0);
                let score = best[i] + eff.ln() - TOKEN_PENALTY - rhythm_penalty(i, j);
                if edge_best.map_or(true, |(bs, _)| score > bs) {
                    edge_best = Some((score, *wi));
                }
            }
            if let Some((score, wi)) = edge_best {
                if score > best[j] + 1e-9 {
                    best[j] = score;
                    prev[j] = Some(i);
                    prev_word[j] = Some(wi);
                    has_word[j] = true; // 多音节词边本身即已组词
                }
            }
        }
    }

    let reconstruct = |end: usize| -> Vec<String> {
        let mut parts_rev: Vec<String> = Vec::new();
        let mut idx = end;
        while idx > 0 {
            let Some(start) = prev[idx] else { break };
            let seg = &digits[start..idx];
            if let Some(wi) = prev_word[idx] {
                let text = &dict.word_pool[wi as usize];
                if let Some((py, _)) = dict.word_to_pinyin.get(text) {
                    let keys: Vec<String> = py
                        .split_whitespace()
                        .filter_map(|s| dict.syll_to_t9.get(s).cloned())
                        .collect();
                    if !keys.is_empty() && keys.concat() == seg {
                        for k in keys.into_iter().rev() {
                            parts_rev.push(k);
                        }
                        idx = start;
                        continue;
                    }
                }
            }
            parts_rev.push(seg.to_string());
            idx = start;
        }
        parts_rev.reverse();
        parts_rev
    };

    // 整串无法完整解析：沿用旧行为，取最长的可达前缀，剩余原样作为 pending。
    if !best[n].is_finite() {
        let mut end = n;
        while end > 0 && !best[end].is_finite() {
            end -= 1;
        }
        if end == 0 {
            return (Vec::new(), digits.to_string());
        }
        return (reconstruct(end), digits[end..].to_string());
    }

    // 完整路径上的 token 边界与多音节词覆盖区；用于判断把尾部当作 pending
    // 是否会拆掉完整路径里已经成好的词，或破坏完整路径已保留的词。
    let path_tokens = |end: usize| -> Vec<(usize, usize, bool)> {
        let mut toks: Vec<(usize, usize, bool)> = Vec::new();
        let mut idx = end;
        while idx > 0 {
            let Some(start) = prev[idx] else { break };
            toks.push((start, idx, prev_word[idx].is_some()));
            idx = start;
        }
        toks.reverse();
        toks
    };
    let complete_tokens = path_tokens(n);
    let mut on_complete_path = vec![false; n + 1];
    let mut in_complete_word = vec![false; n + 1];
    let mut complete_word_spans: Vec<(usize, usize)> = Vec::new();
    {
        on_complete_path[n] = true;
        for &(s, e, is_word) in &complete_tokens {
            if is_word {
                complete_word_spans.push((s, e));
                let mut p = s + 1;
                while p < e {
                    if p <= n {
                        in_complete_word[p] = true;
                    }
                    p += 1;
                }
            }
            on_complete_path[s] = true;
            on_complete_path[e] = true;
        }
    }

    // 仅当完整路径尾部出现「相邻两个单字音节同数字码」的重复（如 天气不 28|28
    // 正在打「不错」的第二个 28），才把尾部改成 pending，避免显示「不不」。
    // 其余情况一律保留完整路径：`... dou 436` 本身就是完整的 hen，不能因为
    // 43=he 频率更高就被切成 he+n，再在追加 426 时被重分成 geng|a / he|nian。
    let last_tok = complete_tokens.last().copied();
    let duplicate_single_tail = {
        if complete_tokens.len() >= 2 {
            let a = complete_tokens[complete_tokens.len() - 1];
            let b = complete_tokens[complete_tokens.len() - 2];
            !a.2 && !b.2 && &digits[a.0..a.1] == &digits[b.0..b.1]
        } else {
            false
        }
    };
    // 只有「完整多字词结尾 + 后续 pending」或「相邻同码单字」才改走 pending；
    // 其余一律保留完整路径，避免把 hen(436) 从中间/开头切走再被重分成 geng|a / he|nian。
    {
        for i in (1..n).rev() {
            let suffix = &digits[i..];
            if suffix.len() > 5 || !best[i].is_finite() {
                continue;
            }
            // 只有两种情况允许把尾部改成 pending：
            //  • 相邻两个单字同码（避免「不不」）；
            //  • 前 i 位自身的最优路径已经形成一个完整多字词，且尾部紧接在词后或紧跟
            //    该词的单字后（如 我们这里「天气」+2 / 「天气」+「不」+2），并且
            //    suffix 本身还不是一个完整音节（否则 436=hen 这种完整音节不能退成 pending）。
            let pending_tokens = path_tokens(i);
            // 单键数字（如 2）一定还没按完一个音节，不算完整音节；只有 >=2 位且
            // 命中 syll_by_t9 才算完整音节（如 436=hen），这种完整音节不能退成 pending。
            let suffix_is_complete_syllable = suffix.len() > 1 && dict.syll_by_t9.contains_key(suffix);
            let word_tail_boundary = if suffix_is_complete_syllable {
                false
            } else if let Some(last) = pending_tokens.last().copied() {
                let last_is_word = last.2 && last.1 == i;
                let prev_word_attached = pending_tokens.len() >= 2 && {
                    let prev = pending_tokens[pending_tokens.len() - 2];
                    prev.2 && prev.1 == last.0
                };
                last_is_word || prev_word_attached
            } else {
                false
            };
            if !duplicate_single_tail && !word_tail_boundary {
                continue;
            }
            // 必须是某个合法音节的严格前缀（尾部还没按完）。
            let is_strict_prefix = dict
                .syll_by_t9
                .keys()
                .any(|k| k.len() > suffix.len() && k.starts_with(suffix));
            if !is_strict_prefix {
                continue;
            }
            if !has_word[i] {
                continue;
            }
            if in_complete_word[i] {
                break;
            }
            if on_complete_path[i] {
                let last_is_word = prev_word[i].is_some();
                if last_is_word {
                    break;
                }
                let next_is_single_char_to_end = complete_tokens
                    .iter()
                    .find(|&&(s, _, _)| s == i)
                    .map_or(false, |&(_, e, w)| !w && e == n);
                if !next_is_single_char_to_end {
                    break;
                }
            }
            let loses_complete_word = complete_word_spans
                .iter()
                .any(|&(ws, we)| we <= i && !pending_tokens.iter().any(|&(s, e, w)| w && s == ws && e == we));
            if loses_complete_word {
                continue;
            }
            if best[i] - PENDING_SAVE_PENALTY > best[n] {
                return (reconstruct(i), suffix.to_string());
            }
        }
    }

    (reconstruct(n), String::new())
}

/// 按【显式分段】重切分解码：左栏点选短音/单字母时，把整串按新的分段序列重解码
/// （如 424242 点 "424" 段的 "ha" -> 新分段 [42,42,42] -> 哈哈哈）。
/// `segs` 为新的各段【数字串】（由 JNI 用 split_t9 对左右子串重切分后拼成），
/// `forced` 为按段强制拼音（空串=自动；通常只有点选的那段非空）。
pub fn decode_t9_with_segments(segs: &[String], forced: &[String], dict: &Dict) -> T9Result {
    if segs.is_empty() {
        return T9Result {
            composition: String::new(),
            words: Vec::new(),
            chars: Vec::new(),
            syllables: Vec::new(),
            pending_alts: Vec::new(),
            seg_extra: Vec::new(),
        };
    }
    decode_t9_core(segs.to_vec(), String::new(), forced, dict)
}

/// 数字串前缀匹配候选汉字：找所有以 prefix 开头的合法音节，取其汉字。
/// 用于进行中音节（如用户输入 "94" 时，匹配 "94264"(zhang) 的汉字）。
fn prefix_chars(prefix: &str, dict: &Dict) -> Vec<(String, u64)> {
    if prefix.is_empty() {
        return Vec::new();
    }
    let mut res: Vec<(String, u64)> = Vec::new();
    for (k, sylls) in dict.syll_by_t9.iter() {
        if k.starts_with(prefix) {
            for s in sylls {
                if let Some(chars) = dict.char_by_syll.get(s) {
                    res.extend(chars.iter().cloned());
                }
            }
        }
    }
    res.sort_by(|a, b| {
        dict.char_rank_weight(&b.0, b.1)
            .cmp(&dict.char_rank_weight(&a.0, a.1))
    });
    unique_chars(res)
}

/// 全拼前缀匹配：找所有【单音节】拼音以 prefix 开头的汉字，
/// 用于进行中（不完整）拼音的实时候选（如输入 "n" 匹配 你/您/能/呢…）。
/// 只遍历 `char_by_syll`（约 400 个音节，开销极小），不遍历整词表。
///
/// 直接前缀音节（k 以 prefix 开头）的候选排在前面；模糊等价音节（如 n/l、r/l
/// 下输入 "l" 时 "na/ran/nian" 的音节）只在等价音节以 prefix 开头时追加到
/// **末尾**，不参与权重竞争——否则"那/你/年"会反超本音节的 了/里/来。
pub fn prefix_syll_candidates(prefix: &str, dict: &Dict) -> Vec<(String, u64)> {
    if prefix.is_empty() {
        return Vec::new();
    }
    // 【v278】自学习权重档位（与 `user_dict::USER_TIER` 同值）。
    // 用途见下方 `word_by_pinyin` 补取分支的过滤条件。
    const USER_LEARN_TIER: u64 = 1_000_000_000;
    let mut direct: Vec<(&str, u64)> = Vec::new();
    let mut fuzzy: Vec<(&str, u64)> = Vec::new();
    for (k, chars) in dict.char_by_syll.iter() {
        if k.starts_with(prefix) {
            direct.extend(chars.iter().map(|(c, w)| {
                (c.as_str(), dict.char_rank_weight(c, *w))
            }));
            // 【单键自学习修复】用户词库的学习项写在 `word_by_pinyin` 而非
            // `char_by_syll`，而本函数此前只读后者 → 单个字母的输入永远吃不到
            // 学习权重（用户打 81 次 d→的，首位仍是静态最高频的 都）。
            // 这里对**以 prefix 开头的音节**补取该音节键下**学习过的**词。
            //
            // 【v278 性能】以前这里是"该音节下的**全部**词"：
            // `prefix="h"` 会匹配 ~30 个音节（ha/hai/han/…/huo），每音节几十到几百
            // 词 ⇒ 上千条 String 克隆参与排序 + `unique_chars`，实测单次 **24ms**，
            // 而其他前缀都 <1ms。这正是用户「打字偶尔卡半拍」的来源之一
            // （日志：>=40ms 的按键请求 57 次，全部出现在**尾部半截音节**上）。
            // 过滤到只留学习项后该分支只剩个位数条 —— 静态词本来就已由
            // `char_by_syll` 的 `chars` 提供，补取只为了"让学过的词浮上来"。
            if let Some(ws) = dict.word_by_pinyin.get(k) {
                for (wi, w) in ws.iter() {
                    if *w >= USER_LEARN_TIER {
                        let word = dict.word_pool[*wi as usize].as_str();
                        direct.push((word, dict.char_rank_weight(word, *w)));
                    }
                }
            }
        } else if !dict.fuzzy_syll_map.is_empty() {
            // 模糊拼音：k 的等价音节若以 prefix 开头，也把 k 的汉字加入候选。
            if let Some(alts) = dict.fuzzy_syll_map.get(k) {
                if alts.iter().any(|a| a.starts_with(prefix)) {
                    fuzzy.extend(chars.iter().map(|(c, w)| {
                        (c.as_str(), dict.char_rank_weight(c, *w))
                    }));
                }
            }
        }
    }
    // 【非确定性修复】char_by_syll 是 HashMap，迭代序每进程随机；等权汉字
    // （连/老 这类同静态词频）的相对顺序=迭代序 ⇒ 单键候选第 7/8 位跨进程跳。
    // 等权按字定序，完全确定。
    let mut out = Vec::with_capacity(direct.len() + fuzzy.len());
    for mut group in [direct, fuzzy] {
        group.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        // 分组去重，不能把模糊组里与直接组同字的项吞掉。仅返回时复制文本。
        let mut seen = std::collections::HashSet::with_capacity(group.len());
        for (word, weight) in group {
            if seen.insert(word) {
                out.push((word.to_owned(), weight));
            }
        }
    }
    out
}

/// 首字母简拼兜底：输入是纯首字母序列（如 "wh"、"nh"），普通前缀/音节匹配打不出
/// 字时，把每个字母当作一个音节的【首字母】，枚举各字母可开头的音节并拼成整词
/// 查询（如 w+h -> wu+hu=芜湖/呜呼、wu+han=武汉；n+h -> ni+hao=你好）。用户自学
/// 习词已并入 word_by_pinyin，同样受益。返回空表示输入不适用简拼（如含非拼音
/// 首字母，或某个字母开不出任何音节）。
fn initials_candidates(input: &str, dict: &Dict) -> Vec<(String, u64)> {
    let letters: Vec<char> = input.chars().collect();
    if letters.len() < 2 {
        return Vec::new();
    }
    let mut out: Vec<(String, u64)> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    // 【v320】先查加载期建好的首字母索引：`字母串 → 整词`，
    // 不再受"每字母枚举音节 → 组合数连乘"的 4096 上限约束，
    // 所以 nzbc / wsm 这种 3~6 字母简拼也能直接出「你真不错 / 为什么」。
    if let Some(words) = dict.initials_index.get(input) {
        // 真词要压过下面那些"逐字母/字间关联拼出来的伪整词"（本例的 `你这不出`
        // 就是 assoc 拼的）：它们同样落在 MAX/2 档，靠尾数分不出高下，
        // 所以索引命中的整词统一再加 100 万档位（最多 1e6 的词频也不会越界）。
        for (wi, wt) in words.iter() {
            let w = &dict.word_pool[*wi as usize];
            if seen.insert(w.clone()) {
                out.push((w.clone(), u64::MAX / 2 + 1_000_000 + (*wt).min(1_000_000)));
            }
        }
    }
    // 校验每个字母都能作为某音节的（首个字母），并分桶收集各字母的候选音节。
    let mut buckets: Vec<Vec<&String>> = Vec::with_capacity(letters.len());
    let mut combos: usize = 1;
    let mut bucketable = true;
    for &c in &letters {
        if !c.is_ascii_lowercase() {
            return out; // 非拼音首字母：索引命中就直接给，没命中返回空
        }
        let b: Vec<&String> = dict.syll_set.iter().filter(|s| s.starts_with(c)).collect();
        if b.is_empty() {
            bucketable = false;
            break;
        }
        combos = combos.saturating_mul(b.len());
        if combos > 4096 {
            bucketable = false; // 组合爆炸（如 "wwww"）：不再枚举，只保留索引结果
            break;
        }
        buckets.push(b);
    }
    if !bucketable {
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        return out;
    }
    // 枚举每个首字母取一个音节的全部组合，查整词。组合数 = 各桶大小连乘
    // （w×h 约 10×19=190，n×h 约 22×19=418），仅在不常见路径触发，开销可忽略。
    let mut idx = vec![0usize; letters.len()];
    loop {
        let mut key = String::new();
        for (i, &j) in idx.iter().enumerate() {
            key.push_str(buckets[i][j]);
        }
        if let Some(words) = dict.word_by_pinyin.get(&key) {
            for (wi, wt) in words.iter().take(3) {
                let w = &dict.word_pool[*wi as usize];
                if seen.insert(w.clone()) {
                    out.push((w.clone(), u64::MAX / 2 + *wt));
                }
            }
        }
        // odometer 进位：处理完最后一个组合后所有位归零并跳出
        let mut k = letters.len();
        while k > 0 {
            k -= 1;
            idx[k] += 1;
            if idx[k] < buckets[k].len() {
                break;
            }
            idx[k] = 0;
        }
        if k == 0 && idx[0] == 0 {
            break;
        }
    }
    // 【非确定性修复】syll_set 是 HashSet ⇒ 桶序/组合枚举序每进程随机；
    // 等权整词的相对顺序随之随机。等权按词定序。
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    // 首字母简拼也给出"第一个首字母"的单字兜底（如 wh -> 我/无/五/物），
    // 保证至少能出字；排在整词之后。
    for (c, w) in prefix_syll_candidates(&letters[0].to_string(), dict) {
        if seen.insert(c.clone()) {
            out.push((c.clone(), w));
        }
    }
    out
}

/// 容错解码候选：主 DP 无法完整切分（remainder 非空）时，把输入解释为
/// 「完整音节 / 声母缩写(≤2) / 单次相邻换位」的混合序列，拼成完整拼音后查词典词。
/// 解决 zhqian→之前、nhao→你好、zhaung→zhuang 这类「简拼缩写 + 打错键序」输入。
///
/// 段成本 = 1（每段基线，倾向少段，与主 DP 的「最少音节数」一致）
///        + 编辑代价（精确 0 / 缩写 1 / 换位 2）。只取最低成本切分路径，
/// 再把缩写段展开为所有以该缩写开头的音节，枚举组合查 `word_by_pinyin`。
fn tolerant_candidates(input: &str, dict: &Dict) -> Vec<(String, u64)> {
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    if n < 2 {
        return Vec::new();
    }
    // back 记录：(上一位置, 段文本, kind(0精确/1缩写/2换位), 段展开目标音节)
    let mut best_cost: Vec<Option<u32>> = vec![None; n + 1];
    let mut back: Vec<Option<(usize, String, u8, String)>> = vec![None; n + 1];
    best_cost[0] = Some(0);
    for i in 0..n {
        let Some(cur) = best_cost[i] else { continue };
        let mut end = i + 1;
        while end <= n && end - i <= MAX_SYLL_LEN {
            let sub: String = chars[i..end].iter().collect();
            let sub_len = sub.len();
            // 1) 精确音节
            // 【单字母音节不做段】词库里有 1 字母音节（呣 m / 嗯 n / 哦 o），它们在
            // 多字符输入里被当成"一段完整音节"就会拼出 我呣（wo+m）这类假整词并
            // 占据 u64::MAX/2 档压住真正的 我。单字母残键的语义永远是"下一音节没打完"。
            if dict.char_by_syll.contains_key(&sub) && !(sub_len == 1 && n >= 2) {
                let new_cost = cur + 1;
                let better = match best_cost[end] {
                    None => true,
                    Some(bc) => new_cost < bc,
                };
                if better {
                    best_cost[end] = Some(new_cost);
                    back[end] = Some((i, sub.clone(), 0, sub.clone()));
                }
            }
            // 2) 缩写（声母簇，长度 1..2，某音节的真前缀）
            if (1..=2).contains(&sub_len)
                && dict.syll_set.iter().any(|s| s.starts_with(&sub) && s.len() > sub_len)
            {
                let new_cost = cur + 2;
                let better = match best_cost[end] {
                    None => true,
                    Some(bc) => new_cost < bc,
                };
                if better {
                    best_cost[end] = Some(new_cost);
                    back[end] = Some((i, sub.clone(), 1, sub.clone()));
                }
            }
            // 3) 单次相邻换位修正为音节（打错键序：zhaung → zhuang）
            if !dict.char_by_syll.contains_key(&sub) {
                if let Some(fixed) = swap_to_syllable(&sub, dict) {
                    let new_cost = cur + 3;
                    let better = match best_cost[end] {
                        None => true,
                        Some(bc) => new_cost < bc,
                    };
                    if better {
                        best_cost[end] = Some(new_cost);
                        back[end] = Some((i, sub.clone(), 2, fixed));
                    }
                }
            }
            end += 1;
        }
    }
    // 容错旨在补全整串，未整体解析则放弃
    if best_cost[n].is_none() {
        return Vec::new();
    }
    // 回溯重建段序列
    let mut segs: Vec<(String, u8, String)> = Vec::new(); // (段文本, kind, 目标音节)
    let mut k = n;
    while k > 0 {
        match &back[k] {
            Some((start, text, kind, target)) => {
                segs.push((text.clone(), *kind, target.clone()));
                k = *start;
            }
            None => return Vec::new(),
        }
    }
    segs.reverse();

    // 【v50 性能】段数上限 5：容错面向真实打错的短词（zhaung=1 段换位、nhao=2 段、
    // nzbc=4 段缩写）。连打误触的乱码会被切成 6~8 个纯缩写段，combos=12^6~8 远超
    // COMBO_BUDGET → 走束搜索，实测每键 40~84ms（合法拼音 full_match 不进此路径，
    // 0~4ms）→ 连打迟滞。段数 >5 基本不可能是"打错的单个词"，直接放弃容错走常规回显。
    if segs.len() > 5 {
        return Vec::new();
    }

    // 单段（整串=一个音节，精确或换位）→ 该音节的单字/词候选（同正常输入该音节）
    if segs.len() == 1 {
        if let Some((_comp, cands)) = single_syllable_candidates(&segs[0].2, dict) {
            return cands;
        }
        return Vec::new();
    }

    // 多段：缩写段展开为「以该缩写开头、按首字词频降序的前 EXPAND_K 个音节」。
    // EXPAND_K=12：TOP_K=6 时 zhen(z 开头第 7)、cuo(c 开头第 11) 都被截掉，
    // 导致 nzbc 展开不出 ni+zhen+bu+cuo → 永远组不出「你真不错」。
    // 组合数 ≤ COMBO_BUDGET 时全量枚举；超出（≥5 段缩写，12^5≈25 万）走束搜索。
    const EXPAND_K: usize = 12;
    const COMBO_BUDGET: u64 = 60_000;
    const BEAM: usize = 512;
    let mut expansions: Vec<Vec<(String, u64)>> = Vec::with_capacity(segs.len());
    for (_text, kind, target) in &segs {
        if *kind == 1 {
            let mut list: Vec<(String, u64)> = dict
                .syll_set
                .iter()
                .filter(|s| s.starts_with(target.as_str()))
                .filter_map(|s| {
                    dict.char_by_syll
                        .get(s)
                        .and_then(|l| l.first())
                        .map(|(_, w)| (s.clone(), *w))
                })
                .collect();
            if list.is_empty() {
                return Vec::new();
            }
            // 【非确定性修复】syll_set 是 HashSet，迭代序每进程随机；只按权重排，
            // 等权音节的相对顺序=迭代序 ⇒ 展开列表每次进程不同（束搜索路径会
            // 把等权前缀的先后随机化）。等权按音节字典序，完全确定。
            list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            list.truncate(EXPAND_K);
            expansions.push(list);
        } else {
            expansions.push(vec![(target.clone(), u64::MAX)]);
        }
    }
    let mut combos: u64 = 1;
    for e in &expansions {
        combos = combos.saturating_mul(e.len() as u64);
    }
    // 组合自然度 = 词内相邻字对关联度 + 短语奖励。
    // - 关联度：只算各路径词"内部"相邻字对共现（跨词拼缝不计，否则 内资本次 借
    //   「资本」的超高关联度霸榜，nzbc 会被 内资本次 这类"两个无关词硬拼"压过）。
    // - 短语奖励：整串及其每个连续子串命中词典词（word_to_pinyin）越多越像真实短语，
    //   长词信号更强（2字×0.6 / 3字×1.5 / ≥4字×2.0）。如「你真不错」含 3 字词
    //   「真不错」→ 强加分；「男子不错」「内资本次」无 ≥3 字词 → 少加分。这让
    //   nzbc→你真不错、nzhniua→你真牛啊 这类口语短语压过硬拼组合。
    let mut best: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    let lattice = |sylls: &[String]| -> (Vec<(String, u64)>, String) {
        let path_word = |i: usize, k: usize| -> Option<(String, u64)> {
            let key: String = sylls[i..i + k].concat();
            // 容错把残段（nengbu + n）展开成音节串后直接拿拼出来的键查词，而"n"
            // 本身就是合法音节（嗯），于是 neng|bu|n 拼出残键 "nengbun"——旧自学习
            // 记错键位的词条（能不不能 真读音 nengbubuneng）会被当成整串词命中。
            // 取第一个「读音与键相符」的词，而不是权重最高的脏词。
            dict.word_by_pinyin.get(&key).and_then(|l| {
                l.iter()
                    .find(|(wi, _)| dict.pinyin_key_plausible(&dict.word_pool[*wi as usize], &key))
                    .map(|(wi, wt)| dict.word_at(*wi, *wt))
            })
        };
        let path_char = |i: usize| -> Option<(String, u64)> {
            dict.char_by_syll.get(&sylls[i]).and_then(|l| l.first().cloned())
        };
        word_lattice(sylls, &path_word, &path_char)
    };
    let score = |path: &[(String, u64)], composed: &str| -> f64 {
        let mut s = 0.0f64;
        for (w, _) in path {
            let cs: Vec<char> = w.chars().collect();
            for pair in cs.windows(2) {
                let a = dict.assoc_score(pair[0], pair[1]);
                if a > 0 {
                    s += (a as f64).ln();
                }
            }
        }
        // 短语奖励：按子串长度分段累加所有命中词典词的贡献。
        // 注意：整串自身不参与（clen>=3 时跳过 sub_len==clen）——整串是词典词时，
        // 其自然度已由词内相邻字对关联度充分体现（如 我知道 的 我知+知道），
        // 若整串再加分会让 内政部长(内政部+长 硬拼出的 4 字词) 这类"带单字尾巴
        // 凑出的整词"凭整词加成反超 你真不错(你真+不错+真不错 的真短语)。
        let cs: Vec<char> = composed.chars().collect();
        let clen = cs.len();
        for sub_len in 2..=clen {
            if clen >= 3 && sub_len == clen {
                continue;
            }
            let mult = match sub_len {
                2 => 0.6,
                3 => 1.5,
                _ => 2.0,
            };
            for start in 0..=(clen - sub_len) {
                let sub: String = cs[start..start + sub_len].iter().collect();
                if let Some((_, freq)) = dict.word_to_pinyin.get(&sub) {
                    if cfg!(debug_assertions) && input == "nzhniua" {
                        eprintln!("  bonus sub={sub:?} freq={freq} add={:.2}", (*freq as f64).ln().max(0.0) * mult);
                    }
                    s += (*freq as f64).ln().max(0.0) * mult;
                }
            }
        }
        s
    };
    let mut record = |composed: &str, path: &[(String, u64)]| {
        if composed.chars().count() > 1 {
            let sc = score(path, composed);
            let e = best.entry(composed.to_string()).or_insert(0.0);
            if sc > *e {
                *e = sc;
            }
        }
    };

    if combos <= COMBO_BUDGET {
        // 全量枚举组合
        let mut idx = vec![0usize; expansions.len()];
        loop {
            let mut sylls: Vec<String> = Vec::with_capacity(expansions.len());
            for (i, &j) in idx.iter().enumerate() {
                sylls.push(expansions[i][j].0.clone());
            }
            if sylls.len() >= 2 {
                let (path, composed) = lattice(&sylls);
                if cfg!(debug_assertions) && input == "nzbc" {
                    if sylls == ["ni", "zhen", "bu", "cuo"] || composed == "内政部长" {
                        eprintln!("DEBUG nzbc combo {sylls:?} -> path={path:?} composed={composed:?} score={}", score(&path, &composed));
                    }
                }
                record(&composed, &path);
            }
            let mut c = expansions.len();
            while c > 0 {
                c -= 1;
                idx[c] += 1;
                if idx[c] < expansions[c].len() {
                    break;
                }
                idx[c] = 0;
            }
            if c == 0 && idx[0] == 0 {
                break;
            }
        }
    } else {
        // 束搜索：逐段扩展，按"当前前缀组词自然度 + 已覆盖词数奖励"剪枝。
        let mut beam: Vec<Vec<String>> = vec![Vec::new()];
        for exp in &expansions {
            let mut next: Vec<Vec<String>> = Vec::new();
            for prefix in &beam {
                for (s, _) in exp {
                    let mut p = prefix.clone();
                    p.push(s.clone());
                    next.push(p);
                }
            }
            let mut scored: Vec<(f64, Vec<String>)> = next
                .into_iter()
                .map(|p| {
                    let (path, composed) = lattice(&p);
                    (score(&path, &composed), p)
                })
                .collect();
            // 【非确定性修复】等分前缀若只按分数排，顺序取自 next（由 beam
            // 拼接顺序决定，而 beam 初序来自 syll_set 迭代序=随机）⇒ 截断到
            // BEAM 时保留哪些前缀每次进程不同。等分按音节序列字典序定序。
            scored.sort_by(|a, b| {
                b.0.partial_cmp(&a.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.1.cmp(&b.1))
            });
            scored.truncate(BEAM);
            beam = scored.into_iter().map(|(_, p)| p).collect();
        }
        for p in &beam {
            let (path, composed) = lattice(p);
            record(&composed, &path);
        }
    }
    let mut out: Vec<(String, f64)> = best.into_iter().collect();
    if cfg!(debug_assertions) && matches!(input, "nzbc" | "nzhniua") {
        eprintln!("DEBUG {input} segs={segs:?} expansions_lens={:?}", expansions.iter().map(|e| e.len()).collect::<Vec<_>>());
        let mut dbg = out.clone();
        dbg.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        for (i, (w, s)) in dbg.iter().enumerate().take(15) {
            eprintln!("  best[{i}] {w} score={s:.2}");
        }
    }
    // 自然度越高越靠前（最自然的简拼读法）
    // 【非确定性修复】best 是 HashMap，into_iter 顺序每进程随机；只按分数排时
    // 等分词（如 meil 容错出的 梅脸/梅梁/梅岭/梅龙，分数相同）相对顺序随机——
    // 实测同一输入两次运行第 6 位在四个词间跳。等分按词字典序，完全确定。
    out.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    out.truncate(12);
    out.into_iter().map(|(w, _)| (w, 1)).collect()
}

/// 单次相邻换位修正：若把 sub 中某相邻两字母交换后得到合法音节，返回该音节。
/// 用于打错键序（zhaung → zhuang）容错，只接受"换位后是精确音节"。
fn swap_to_syllable(sub: &str, dict: &Dict) -> Option<String> {
    let c: Vec<char> = sub.chars().collect();
    if c.len() < 2 {
        return None;
    }
    for j in 0..c.len() - 1 {
        let mut t = c.clone();
        t.swap(j, j + 1);
        let s: String = t.iter().collect();
        if dict.char_by_syll.contains_key(&s) {
            return Some(s);
        }
    }
    None
}

/// 在音节/数字段序列上做"前向最大匹配"组词：每个位置尽可能取覆盖音节最多的
/// 词典多字词（如 wozhidaoha -> 我知道 + 哈）。整串非词典词时也把子词拼出，
/// 不退化成单字。同长度多词取词频最高者。
///
/// 说明：不能用"词频 Viterbi"——单个汉字语料频率远超多字词，纯按 ln(词频) 求和
/// 必然选单字（这正是原 bug 根因）。这里改用语义明确的"最大匹配"规则，
/// 命中词典词就优先合并，正好满足"长拼音也要保持最多匹配效果"的诉求。
/// 【全拼 v416】多音节组合 N-best：在精确音节序列上枚举报词组合
/// （整词、1+2、2+1、1+1+1…），每个多字词按覆盖字数给覆盖分，同覆盖按
/// 词典对数词频和比较。解决只走最长词贪心时 buxiaode 只出「不小+的」、
/// 永远组不出「不+晓得」的问题。返回按得分降序、去重后的整串组合。
fn pinyin_partition_nbest(sylls: &[String], dict: &Dict, limit: usize) -> Vec<(String, f64)> {
    if sylls.is_empty() || limit == 0 {
        return Vec::new();
    }
    const BEAM: usize = 24;
    const WORD_COVER_BONUS: f64 = 1_000_000.0;
    let m = sylls.len();
    let mut dp: Vec<Vec<(f64, usize, String)>> = vec![Vec::new(); m + 1];
    dp[0].push((0.0, 0, String::new()));
    for i in 0..m {
        let cur = std::mem::take(&mut dp[i]);
        if cur.is_empty() {
            continue;
        }
        for k in 1..=std::cmp::min(8, m - i) {
            let edge: Option<(String, u64, f64, usize)> = if k == 1 {
                dict.char_by_syll
                    .get(&sylls[i])
                    .and_then(|l| l.first())
                    .filter(|(w, _)| w.chars().count() == 1)
                    .map(|(w, wt)| (w.clone(), *wt, 0.0, 0))
            } else {
                let key: String = sylls[i..i + k].concat();
                dict.word_by_pinyin
                    .get(&key)
                    .and_then(|l| {
                        l.iter()
                            .filter_map(|(wi, wt)| {
                                let (w, wwt) = dict.word_at(*wi, *wt);
                                (w.chars().count() == k).then_some((w, wwt))
                            })
                            .max_by_key(|(_, wt)| *wt)
                    })
                    .map(|(w, wt)| (w, wt, k as f64 * WORD_COVER_BONUS, k))
            };
            let Some((word, wt, cover_bonus, cover_chars)) = edge else { continue; };
            let edge_score = cover_bonus + (wt.max(1) as f64).ln();
            for (sc, cov, text) in &cur {
                let mut nt = String::with_capacity(text.len() + word.len());
                nt.push_str(text);
                nt.push_str(&word);
                let dest = &mut dp[i + k];
                dest.push((sc + edge_score, cov + cover_chars, nt));
                dest.sort_by(|a, b| {
                    b.0.total_cmp(&a.0).then_with(|| a.2.cmp(&b.2))
                });
                dest.dedup_by(|a, b| a.2 == b.2);
                dest.truncate(BEAM);
            }
        }
    }
    let mut out = std::mem::take(&mut dp[m]);
    // 只保留至少包含一个多字词的组合；全单字路径不是「组合词」，单字
    // 候选下面会逐音节单独给，不能把「我之到」这种整串噪声塞进整句层。
    out.retain(|(_, cov, _)| *cov > 0);
    out.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
    out.dedup_by(|a, b| a.2 == b.2);
    out.truncate(limit);
    out.into_iter().map(|(sc, _cov, text)| (text, sc)).collect()
}

fn word_lattice(
    segs: &[String],
    seg_word: &dyn Fn(usize, usize) -> Option<(String, u64)>,
    seg_char: &dyn Fn(usize) -> Option<(String, u64)>,
) -> (Vec<(String, u64)>, String) {
    let m = segs.len();
    if m == 0 {
        return (Vec::new(), String::new());
    }
    const MAX_W: usize = 8;
    let mut path: Vec<(String, u64)> = Vec::new();
    let mut i = 0;
    while i < m {
        // 该起点能覆盖的最长词典多字词（k>=2）；同长取词频最高
        let mut best_k: usize = 0;
        let mut best_w: String = String::new();
        let mut best_wt: u64 = 0;
        for k in 2..=std::cmp::min(MAX_W, m - i) {
            if let Some((w, wt)) = seg_word(i, k) {
                if k > best_k || (k == best_k && wt > best_wt) {
                    best_k = k;
                    best_w = w;
                    best_wt = wt;
                }
            }
        }
        if best_k > 0 {
            path.push((best_w.clone(), best_wt));
            i += best_k;
        } else if let Some((w, wt)) = seg_char(i) {
            path.push((w, wt));
            i += 1;
        } else {
            i += 1;
        }
    }
    let composed = path.iter().map(|(w, _)| w.clone()).collect::<String>();
    (path, composed)
}

/// 全拼【跨切分枚举组词】：最少音节 DP（shi|jiao|tu）会压过跨切分组合
/// （shi|ji|ao|tu），「实际凹凸」这类词在固定切分上永远组不出来。
/// 枚举全部合法音节切分（每段真实音节），对每个切分做贪心组词，
/// 多字词数量多者胜（实际凹凸 2 个多字词 > 时间图 1 个），同数量取权重和。
/// 返回 (最优组合词, 多字词权重和, 全部切分中出现的多字词集合)。
/// 切分方案爆炸时按预算截断；输入过短（<4 字符）或无可枚举切分返回 None。
fn enum_pinyin_compose(input: &str, dict: &Dict) -> Option<(String, u64, Vec<(String, u64)>)> {
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    if n < 4 {
        return None;
    }
    const PLAN_BUDGET: usize = 1024;
    let mut plans: Vec<Vec<String>> = Vec::new();
    let mut stack: Vec<(usize, Vec<String>)> = vec![(0, Vec::new())];
    while let Some((i, segs)) = stack.pop() {
        if plans.len() >= PLAN_BUDGET {
            break;
        }
        if i == n {
            plans.push(segs);
            continue;
        }
        // 长音节先压栈 → 短音节先弹出：优先枚举"拆得细"的跨切分
        // （shi|ji|ao|tu 在 shi|jiao|tu 之前），避免预算耗尽在最长音节分支。
        let mut end = (i + MAX_SYLL_LEN).min(n);
        while end > i {
            let sub: String = chars[i..end].iter().collect();
            if dict.char_by_syll.contains_key(&sub) {
                let mut s2 = segs.clone();
                s2.push(sub);
                stack.push((end, s2));
            }
            end -= 1;
        }
    }
    if plans.is_empty() {
        return None;
    }
    const MULTI_BONUS: f64 = 1_000_000_000_000_000.0; // 多字词每个加一档（超过任何权重和）
    let mut best: Option<(String, u64)> = None;
    let mut best_score = f64::NEG_INFINITY;
    let mut extras: Vec<(String, u64)> = Vec::new();
    for p in &plans {
        if p.len() < 2 {
            continue;
        }
        // Viterbi 组词（替代贪心 word_lattice）：score = 多字词覆盖字数×BONUS + 权重和。
        // 贪心"最长词优先"在跨切分段上会选跨 3 段的「视角」（shi|ji|ao），
        // 压掉与段对齐的「实际」(shi|ji)+「凹凸」(ao|tu)，使「实际凹凸」永远组不出。
        let m = p.len();
        const EB: u64 = 1_000_000_000;
        let mut dp: Vec<u64> = vec![0; m + 1];
        let mut bp: Vec<(usize, String, u64)> = vec![(0, String::new(), 0); m + 1];
        for i in 0..m {
            if i > 0 && dp[i] == 0 {
                continue;
            }
            for k in 1..=std::cmp::min(8, m - i) {
                let cand = if k == 1 {
                    dict.char_by_syll.get(&p[i]).and_then(|l| l.first().cloned())
                } else {
                    let key: String = p[i..i + k].concat();
                    dict.word_by_pinyin
                        .get(&key)
                        .and_then(|l| l.first())
                        .map(|(wi, wt)| dict.word_at(*wi, *wt))
                };
                let Some((w, wt)) = cand else { continue };
                let cov = if k >= 2 { w.chars().count() as u64 } else { 0 };
                let s = dp[i] + cov * EB + wt;
                if s > dp[i + k] {
                    dp[i + k] = s;
                    bp[i + k] = (i, w.clone(), wt);
                }
            }
        }
        let mut path: Vec<(String, u64)> = Vec::new();
        let mut k = m;
        while k > 0 {
            let (prev, w, wt) = &bp[k];
            path.push((w.clone(), *wt));
            k = *prev;
        }
        path.reverse();
        let composed: String = path.iter().map(|(w, _)| w.clone()).collect();
        for (w, wt) in &path {
            // 路径中出现的多字词照旧进候选：用户可能就想选它（选「我想」续打）。
            if w.chars().count() >= 2 && !extras.iter().any(|(x, _)| x == w) {
                extras.push((w.clone(), *wt));
            }
        }
        let multi = path.iter().filter(|(w, _)| w.chars().count() >= 2).count();
        if multi == 0 || composed.is_empty() {
            continue;
        }
        // 覆盖字数：多字词占用的字数总和（实际+凹凸=4 > 视角+突=2）。
        // 组合词总字数：更长切分拼出的文本更长（实际凹凸 4 字 > 视角突 3 字），
        // 保证跨切分组合压过同权重的原切分（shi|jiao|tu 的"视角突"）。
        let covered: usize = path
            .iter()
            .filter(|(w, _)| w.chars().count() >= 2)
            .map(|(w, _)| w.chars().count())
            .sum();
        let wsum: u64 = path
            .iter()
            .filter(|(w, _)| w.chars().count() >= 2)
            .map(|(_, wt)| *wt)
            .sum();
        let score = covered as f64 * MULTI_BONUS * 2.0
            + composed.chars().count() as f64 * MULTI_BONUS
            + wsum as f64;
        if score > best_score {
            best_score = score;
            best = Some((composed, wsum));
        }
    }
    best.map(|(c, wt)| (c, wt, extras))
}

/// 字间关联组词：给定拼音音节序列，用【beam 搜索】逐音节选字，使相邻字对关联度
/// （基础词库种子 + 自学习叠加）最高，拼出词典中【没有】的新词。
///
/// 词/句子是字的组合——不在词库的组合也能据此即时生成（如 呜+呼+起 -> 呜呼起），
/// 这正是"记关联度而非堆整词"的价值：新组合不必等词库更新。
/// 关联度缺失时回落到字频；返回 (新词, 分数)；某音节无候选则 None。
fn assoc_compose(sylls: &[String], dict: &Dict) -> Option<(String, u64)> {
    // 每音节候选字放宽到前 30：若仍只取前 6（按字频），低字频但高关联度的字
    // （星、露、谷…）会被挡在池外，自学习到的关联链根本组建不起来。放宽后由
    // beam 剪枝兜底，开销可忽略。
    const PER: usize = 30;
    const BEAM: usize = 3;
    // 逐音节硬拼只适用于【自造短词】（2~4 字）。音节链过长时（乱敲键盘、
    // 或本该由整词/自学习命中的长输入），逐字取最高关联字拼出的几乎必是
    // 无意义长串（如 onowdnow -> 哦弄我的浓雾单位），故超过上限直接放弃。
    if sylls.len() > 4 {
        return None;
    }
    let mut choices: Vec<Vec<(char, u64)>> = Vec::with_capacity(sylls.len());
    for s in sylls {
        let v: Vec<(char, u64)> = dict
            .char_by_syll
            .get(s)
            .map(|l| {
                l.iter()
                    .take(PER)
                    .map(|(c, w)| (c.chars().next().unwrap_or(' '), *w))
                    .collect()
            })
            .unwrap_or_default();
        if v.is_empty() {
            return None;
        }
        choices.push(v);
    }
    // 第一音节：最高频字起步
    let mut chains: Vec<(Vec<char>, f64)> = choices[0]
        .iter()
        .map(|(c, w)| (vec![*c], (*w as f64).ln().max(0.0)))
        .collect();
    for i in 1..sylls.len() {
        let mut next: Vec<(Vec<char>, f64)> = Vec::new();
        for (chain, score) in &chains {
            let prev = *chain.last().unwrap();
            for (c, w) in &choices[i] {
                let a = dict.assoc_score(prev, *c);
                // 关联度强则大加成（压过字频），否则回落到字频的温和分
                let bonus = if a > 0 {
                    (a as f64).ln().max(0.0) * 3.0
                } else {
                    (*w as f64).ln().max(0.0) * 0.5
                };
                let mut nc = chain.clone();
                nc.push(*c);
                next.push((nc, score + bonus));
            }
        }
        next.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        next.truncate(BEAM);
        if next.is_empty() {
            return None;
        }
        chains = next;
    }
    let (best, score) = chains[0].clone();
    let text: String = best.iter().collect();
    if text.chars().count() < 2 {
        return None;
    }
    Some((text, score as u64))
}

/// 已学词/词库长词的「拼音子串」贪心覆盖组词。
///
/// 整串拼音（如 meiguanxi）本身没有完整自学习/词典结果时，不再退化成逐音节单字——
/// 而是用已学的连续子串覆盖整串：meiguan(没关) + xi(系) 或 mei(没) + guanxi(关系)
/// 直接拼成 没关系，免去"选完 mei 后 guanxi 被拆成 guan+xi 单独选字"。
///
/// 策略：从位置 0 起每步贪心取【最长】的已学/词库子串段（≥2 音节），无则退化单音节
/// （单音节优先选与前字关联度最高的字，如 关 之后 xi 选 系 而非 西）。
/// 返回 (组合文本, 累计权重)；整串全退化成单字（无任何多音节已学子串）时返回 None。
fn compose_by_substr(dict: &Dict, sylls: &[String]) -> Option<(String, u64)> {
    let n = sylls.len();
    if n < 2 {
        return None;
    }
    // 段解析：位置 i 起连续 k 个音节 → 汉字串 + 权重。多音节先查自学习/词库子串索引，
    // 再退整词表；单音节取该音节最高频字（保留原始 (字,权重)）。
    let seg = |i: usize, k: usize| -> Option<(String, u64)> {
        if i + k > n {
            return None;
        }
        if k >= 2 {
            let key: String = sylls[i..i + k].concat();
            // 自学习子串优先（个人已学词权重更高），整词表兜底
            if let Some(list) = dict.user_substr.get(&key) {
                if let Some((sub, w)) = list.iter().max_by_key(|(_, w)| *w) {
                    return Some((sub.clone(), *w));
                }
            }
            if let Some(list) = dict.word_by_pinyin.get(&key) {
                if let Some((wi, wt)) = list.first() {
                    return Some(dict.word_at(*wi, *wt));
                }
            }
            return None;
        }
        // k == 1：单音节
        dict.char_by_syll.get(&sylls[i]).and_then(|l| l.first().cloned())
    };
    let mut text = String::new();
    let mut weight: u64 = 0;
    let mut used_multi = false;
    let mut i = 0;
    while i < n {
        let mut chosen: Option<(String, u64, usize)> = None;
        for k in (2..=(n - i)).rev() {
            if let Some((sub, w)) = seg(i, k) {
                chosen = Some((sub, w, k));
                break;
            }
        }
        match chosen {
            Some((sub, w, k)) => {
                if k >= 2 {
                    used_multi = true;
                }
                text.push_str(&sub);
                weight = weight.saturating_add(w);
                i += k;
            }
            None => {
                // 单音节：优先选与前一字符关联度最高的字（关→系），无则最高频字。
                if let Some((c, w)) = seg(i, 1) {
                    let last = text.chars().last();
                    let pick = match last {
                        Some(l) => dict
                            .char_by_syll
                            .get(&sylls[i])
                            .and_then(|list| {
                                list.iter()
                                    .max_by_key(|(c, w)| {
                                        (dict.assoc_score(l, c.chars().next().unwrap_or(' ')), *w)
                                    })
                                    .cloned()
                            })
                            .unwrap_or((c, w)),
                        None => (c, w),
                    };
                    text.push_str(&pick.0);
                    weight = weight.saturating_add(pick.1);
                }
                i += 1;
            }
        }
    }
    if !used_multi {
        return None;
    }
    Some((text, weight))
}

/// 九键整句【词优先 Viterbi】组词。
///
/// 在音节序列上做 DP：每跨越 k 个音节若形成词典多字词，除词频 ln 外额外加 `SPAN_BONUS`，
/// 使多字词稳定压过其等价单字组合（如 "我想吃饭了" 压过 "我想吃"+"犯"+"了"），
/// 无词处退化为单字（仍取该段最高频单字）。返回 (最优组词文本, 路径词序列)。
///
/// 说明：与全拼 `word_lattice` 不同，这里用【带词奖励的 Viterbi】而非贪心最长匹配——
/// 贪心从起点取最长词会错失后续更优组合（如起点取 "我想吃" 后尾段只能单字 "犯"，
/// 而 "我想"+"吃饭" 才是更优整句）。Viterbi 全局最优正好契合"长拼音也要保持最多匹配"诉求。
/// 【v283】九键 Viterbi 打分用的「有效词频」——把自学习分层权重还原成真实量纲。
///
/// 权重表里的 `USER_TIER(1e9) + 次数×USER_BUMP` 那个 1e9 只是**候选排序的分层
/// 标记**（保证用户选过的词排在静态词前面），不代表真出现过十亿次。直接取对数
/// 得 `ln(1e9)=20.72`，比任何静态词频都高（`知道` 256680 → 12.46），而
/// `apply_*` 是用 `e.1 = max(e.1, w)` 覆盖的 ⇒ **词的原始词频被永久覆盖**。
/// v282 只在多字词节点上把它还原成「选中次数」(`ln(15)=2.7`)，反而把静态高频词
/// 打到比学习前更低；单字节点干脆没还原（`T 53 了 405`、`T 244 吃 18` 各自吃到
/// 20.72）。两头一抵消，真机上「我想吃饭了」被解成「我想吃到了」——
/// 两条路径只差 0.40 分（实测：A=−54.700 / B=−54.295）。
///
/// 现在统一处理，并靠 `Dict::static_weight` 留底还原真实词频：
///
/// | 情形 | 打分用值 |
/// |---|---|
/// | 纯静态条目 | 原权重 |
/// | 静态词被学习过 n 次 | `base × (1 + ln n)`（n=1 不变、n=15 ×3.7、n=405 ×7） |
/// | 自学习新词（词库查无此词） | `n`（与 v282 一致：只选过一两次的词本就该很弱） |
///
/// 用**乘法**而不是加法，是为了不引入「一次选择等于多少语料词频」这种拍脑袋
/// 魔数：倍率对高低频词一致，量纲自动保持（同一路径内比较，只有相对量有意义）。
fn t9_eff_freq(base: Option<u64>, stored: u64) -> f64 {
    match crate::decoder::user_dict::user_learn_count(stored) {
        None => stored as f64,
        Some(n) => {
            let n = n.max(1) as f64;
            match base {
                Some(b) if b > 0 => b as f64 * (1.0 + n.ln()),
                _ => n,
            }
        }
    }
}

/// 整数版有效词频：给「按权重求和/取对数」的 DP 用（`best_cover_segments` 等）。
/// 语义与 [`t9_eff_freq`] 完全一致，只是把 f64 截成 u64 好塞进现有 `(String, u64)` 通道。
pub(crate) fn eff_weight(dict: &Dict, wi: u32, stored: u64) -> u64 {
    t9_eff_freq(dict.static_weight.get(&wi).copied(), stored) as u64
}

/// 诊断用包装（`diag_t9_one` 需要看词条的有效词频）。
pub fn eff_weight_pub(dict: &Dict, wi: u32, stored: u64) -> u64 {
    eff_weight(dict, wi, stored)
}

/// 候选字/词是否服从左侧已锁定的前缀拼音（二次确认/改音后整句必须仍符合该读音）。
fn char_matches_forced(dict: &Dict, ch: &str, forced: &str) -> bool {
    // 空串=该段未锁定，不限制（支持只改句子中间某一段读音，前后段仍自由组句）。
    if forced.is_empty() {
        return true;
    }
    let Some(c) = ch.chars().next() else { return false };
    if ch.chars().nth(1).is_some() {
        return true;
    }
    dict.char_readings
        .get(&c)
        .map_or(false, |rs| rs.iter().any(|r| syll_equiv(dict, forced, r)))
}

/// 单字能否作为某个九键数字段的【完整音节】候选。
///
/// `char_by_t9` 会被自学习写入单键/前缀候选（例如 `T 4 哈 1` 把「哈」挂到
/// 键 4 下，或误选导致 `T 74 是 3`），这些只适合单键/未完成 prefix 候选；
/// 整句 Viterbi 的每个段都已切分为完整音节，必须核对这个字确实有读音的
/// T9 编码【精确等于】该段（不走模糊音等价）：手机端模糊音全开时，`shi`
/// (744) 经 sh→s 会误配成 `si`(74) 的两键段，让「是」混进 74 位，把
/// 「天气」挤成「天是」并污染整句读音锚点；整句对齐必须先保证数字段长度
/// 与真实读音 T9 一致，模糊音只用于单键/前缀候选与显式选音。
fn char_matches_t9_segment(dict: &Dict, ch: &str, seg: &str) -> bool {
    let Some(c) = ch.chars().next() else { return false };
    if ch.chars().nth(1).is_some() {
        return true;
    }
    let Some(rs) = dict.char_readings.get(&c) else { return false };
    rs.iter().any(|r| {
        dict.syll_to_t9
            .get(r.as_str())
            .map_or(false, |k| k == seg)
    })
}

fn word_matches_forced_prefix(dict: &Dict, text: &str, start: usize, forced: &[String]) -> bool {
    if start >= forced.len() {
        return true;
    }
    let Some((py, _)) = dict.word_to_pinyin.get(text) else { return false };
    let sylls: Vec<&str> = py.split_whitespace().collect();
    for (j, f) in forced[start..].iter().enumerate() {
        if j >= sylls.len() {
            break;
        }
        if f.is_empty() {
            continue;
        }
        if !syll_equiv(dict, f, sylls[j]) {
            return false;
        }
    }
    true
}

/// 候选文本整体是否服从当前每段 active 读音。词典词按词拼音校验前缀段；
/// 合成整句（无词拼音记录）逐字用单字读音集合校验，避免跨读音同数字键句子混入。
fn text_chars_conform_active(dict: &Dict, text: &str, active: &[String]) -> bool {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() || chars.len() > active.len() {
        return false;
    }
    chars.iter().enumerate().all(|(i, ch)| {
        let s = ch.to_string();
        if s.chars().count() != 1 {
            return true;
        }
        dict.char_readings
            .get(ch)
            .map_or(true, |rs| rs.is_empty() || rs.iter().any(|r| syll_equiv(dict, &active[i], r) || syll_equiv(dict, r, &active[i])))
    })
}

/// 手动改音（含句中任意一段）后的整句约束：锁定段必须服从强制读音；未锁定段
/// 只要求单字读音的九键数字等于当前数字段，允许同键不同音（hou/gou 同为 468）
/// 交给句级 LM 按语境选择，而不是被自动路径的默认音锁死。
fn text_conforms_segment_constraints(
    dict: &Dict,
    text: &str,
    sylls: &[String],
    seg_forced: &[String],
) -> bool {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() || chars.len() > sylls.len() {
        return false;
    }
    chars.iter().enumerate().all(|(i, ch)| {
        let Some(rs) = dict.char_readings.get(ch) else { return true };
        if rs.is_empty() {
            return true;
        }
        let seg = sylls.get(i).map(String::as_str).unwrap_or("");
        let forced = seg_forced.get(i).map(String::as_str).unwrap_or("");
        rs.iter().any(|r| {
            let key_ok = dict
                .syll_to_t9
                .get(r.as_str())
                .map_or(false, |k| k == seg);
            let forced_ok = forced.is_empty()
                || syll_equiv(dict, forced, r)
                || syll_equiv(dict, r, forced);
            key_ok && forced_ok
        })
    })
}

fn candidate_conforms_active(dict: &Dict, text: &str, active: &[String]) -> bool {
    if text.is_empty() || active.is_empty() {
        return false;
    }
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > active.len() {
        return false;
    }
    // 先逐字校验读音（按单字读音集合）：自学习词可能因误选把「列表的…」挂上了
    // jie|bian|de 的拼音记录，只信词拼音会把它放行；逐字与 active 对照可拦住。
    if !text_chars_conform_active(dict, text, active) {
        return false;
    }
    if let Some((py, _)) = dict.word_to_pinyin.get(text) {
        let sylls: Vec<&str> = py.split_whitespace().collect();
        let n_chars = chars.len();
        // 误学词可能出现“8 个字挂 15 段拼音”的脏记录：字数与拼音段数不符直接剔除。
        if sylls.len() != n_chars {
            return false;
        }
        return sylls.iter().enumerate().all(|(i, s)| syll_equiv(dict, &active[i], s));
    }
    true
}

/// 组句路径（token 序列）是否逐段符合 active 读音（整句覆盖）。
fn token_path_conforms_active(dict: &Dict, path: &[(String, u64)], active: &[String]) -> bool {
    let mut pos = 0usize;
    for (tok, _) in path {
        if let Some((py, _)) = dict.word_to_pinyin.get(tok) {
            let sylls: Vec<&str> = py.split_whitespace().collect();
            if sylls.is_empty() || pos + sylls.len() > active.len() {
                return false;
            }
            if sylls.iter().enumerate().any(|(j, s)| !syll_equiv(dict, &active[pos + j], s)) {
                return false;
            }
            pos += sylls.len();
        } else {
            for ch in tok.chars() {
                if pos >= active.len() {
                    return false;
                }
                if !dict
                    .char_readings
                    .get(&ch)
                    .map_or(false, |rs| rs.iter().any(|r| syll_equiv(dict, &active[pos], r)))
                {
                    return false;
                }
                pos += 1;
            }
        }
    }
    pos == active.len()
}

/// 把组句 token 路径展开成逐音节读音集合（词典词用词拼音；单字/未知词用单字读音集合）。
fn path_reading_groups(dict: &Dict, path: &[(String, u64)]) -> Option<Vec<Vec<String>>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    for (tok, _) in path {
        if let Some((py, _)) = dict.word_to_pinyin.get(tok) {
            let sylls: Vec<String> = py.split_whitespace().map(|s| s.to_string()).collect();
            if sylls.is_empty() {
                return None;
            }
            out.extend(sylls.into_iter().map(|s| vec![s]));
        } else {
            for ch in tok.chars() {
                let rs = dict.char_readings.get(&ch)?.clone();
                if rs.is_empty() {
                    return None;
                }
                out.push(rs);
            }
        }
    }
    Some(out)
}

/// 候选组句路径的每个音节是否与锚点路径读音集合相交（同数字键不同读音直接排除）。
fn path_readings_conform(dict: &Dict, cand: &[(String, u64)], anchor: &[Vec<String>]) -> bool {
    let Some(cg) = path_reading_groups(dict, cand) else { return false };
    if cg.len() != anchor.len() {
        return false;
    }
    cg.iter().enumerate().all(|(i, cs)| {
        cs.iter().any(|c| {
            anchor[i]
                .iter()
                .any(|a| syll_equiv(dict, a, c) || syll_equiv(dict, c, a))
        })
    })
}

fn t9_compose(sylls: &[String], dict: &Dict, forced_prefix: &[String]) -> (String, Vec<(String, u64)>, f64) {
    let m = sylls.len();
    if m == 0 {
        return (String::new(), Vec::new(), f64::NEG_INFINITY);
    }
    const MAX_W: usize = 8;
    // 【token 惩罚·v282】每个 token（无论单字还是多字词）都要付的固定代价，
    // 等价于 unigram 语言模型里的 `ln(语料总频次)`：
    //     score = Σ ln(词频) − n_tokens × TOKEN_PENALTY
    // 18.0 ≈ ln(6.5e7)（jieba 语料总频次），有出处、不是凑出来的数。
    //
    // 旧实现是「每个**多字词** +1e9」的常数奖励，量级远超任何真实词频差，
    // 等价于纯「词数优先」——而中文单字本身也是词，于是 Viterbi 退化成
    // "切出最多词"的最大匹配。`wo xiang chi fan le` 的实测：
    //     我|相持(2142)|蛋壳(3522)   Σln=31.81  3 token  →  31.81−54 = −22.19
    //     我|想|吃|饭|了             Σln=73.04  5 token  →  73.04−90 = −16.96
    //     我|想|吃饭(18492)|了       Σln=56.54  4 token  →  56.54−72 = −15.46 ← 最优
    // 旧打分让「我相持蛋壳」（2 个词）稳赢「我想吃饭了」（1 个词），首位就错了。
    //
    // ⚠️ 取值是【实测约束求解】出来的，不是拍脑袋：把四条必须成立的比较
    //   （我知道了 > 我之到了、我想吃饭了 > 我向吃到了、我想吃饭了 > 我相持蛋壳、
    //     时间土 > 是了土）写成 C 的不等式组，解得可行区间 **(20.76, 24.72)**，
    //   取中段 22.5（距两端 1.7 / 2.2，留足余量）。
    //   理论量级同样成立：22.5 ≈ ln(6e9)，即"字+词都计数的语料 token 总量"。
    const TOKEN_PENALTY: f64 = 22.5;
    // 【分支枚举】每段可选的候选个数。
    //
    // 旧实现每段只取 `list.first()` —— 单字取最高频字、多字词取最高频词，
    // 等于把 Viterbi 的搜索空间砍成了**唯一一条路径**，"动态规划"名存实亡。
    // 症状：`wo xiang chi fan le` 的 94264 段 first() 是「向」（字频高于「想」），
    // 于是最优解只能是「我向吃到了」，用户永远打不出「我想吃饭了」；
    // `9694432653` 的 944 段同理取不到「知」，首位成了「我之到了」。
    const CHAR_BRANCH: usize = 24;
    const WORD_BRANCH: usize = 8;
    let mut best: Vec<f64> = vec![f64::NEG_INFINITY; m + 1];
    let mut back: Vec<Option<(usize, String, u64)>> = vec![None; m + 1];
    best[0] = 0.0;
    for i in 0..m {
        if best[i] == f64::NEG_INFINITY {
            continue;
        }
        for k in 1..=MAX_W.min(m - i) {
            if k >= 2 {
                let key: String = sylls[i..i + k].concat();
                let list = match dict.word_by_t9.get(&key) {
                    Some(l) => l,
                    None => continue,
                };
                for (wi, ww) in list.iter().take(WORD_BRANCH) {
                    let text = &dict.word_pool[*wi as usize];
                    // 同上：多字词字数必须等于占用的音节数 k，防止脏词条把整句截短。
                    if text.chars().count() != k {
                        continue;
                    }
                    if !word_matches_forced_prefix(dict, text, i, forced_prefix) {
                        continue;
                    }
                    // 【v283】词库查无此词的自学习词，证据不足时不得当 Viterbi 词节点。
                    // 原因：一个 token 覆盖整串，天然比 m 个 token 少付 (m-1)×22.5 的
                    // token 惩罚 —— 只要用户曾整串选过一次（PC 实录
                    // `T 969426424432653 我想吃 5`），它就以 −20.9 分压过
                    // 我想|吃饭|了（−27.2），打 woxiangchifanle 永远出「我想吃」。
                    // 判据与全拼分段 DP 同一条原则（`LEARN_SEG_MIN_PICKS`）：
                    // 学习词要被反复主动选中，才算「真实词汇」；仍照常出现在候选列表里。
                    if dict.learned_only.contains(text)
                        && crate::decoder::user_dict::user_learn_count(*ww)
                            .unwrap_or(0)
                            < LEARN_SEG_MIN_PICKS
                    {
                        continue;
                    }
                    // 【学习词权重还原·v283】见 `t9_eff_freq`：还原成
                    // 「静态词频 × (1+ln 次数)」，不能直接用 1e9 档的分层标记。
                    let eff = t9_eff_freq(dict.static_weight.get(wi).copied(), *ww);
                    let score = best[i] + eff.ln().max(0.0) - TOKEN_PENALTY;
                    if score > best[i + k] {
                        best[i + k] = score;
                        back[i + k] = Some((i, text.clone(), *ww));
                    }
                }
            } else {
                let s = &sylls[i];
                let list = match dict
                    .char_by_t9
                    .get(s)
                    .or_else(|| dict.char_by_syll.get(s))
                {
                    Some(l) => l,
                    None => continue,
                };
                for (c, cw) in list.iter().take(CHAR_BRANCH) {
                    if c.chars().count() != 1 {
                        continue;
                    }
                    if !char_matches_t9_segment(dict, c, s) {
                        continue;
                    }
                    if i < forced_prefix.len() && !char_matches_forced(dict, c, &forced_prefix[i]) {
                        continue;
                    }
                    // 单字节点同样要还原（v283）：`T 53 了 405` 会把「了」抬到 1e9 档，
                    // 直接取对数得 20.72，比它真实字频（10326846 → 16.15）还高，
                    // 而没被学习过的邻字仍是静态量纲 —— 两条路径的分数就此不可比。
                    // 基线取 `char_weight`（词库加载时按 char_by_syll 聚合，用户词库
                    // 只写 char_by_t9/char_by_syll，不会回写 char_weight）。
                    let base = c
                        .chars()
                        .next()
                        .and_then(|ch| dict.char_weight.get(&ch).copied());
                    let eff = t9_eff_freq(base, *cw);
                    let score = best[i] + eff.ln().max(0.0) - TOKEN_PENALTY;
                    if score > best[i + 1] {
                        best[i + 1] = score;
                        back[i + 1] = Some((i, c.clone(), *cw));
                    }
                }
            }
        }
    }
    let mut path: Vec<(String, u64)> = Vec::new();
    let mut k = m;
    while k > 0 {
        match &back[k] {
            Some((start, text, wt)) => {
                path.push((text.clone(), *wt));
                k = *start;
            }
            None => break,
        }
    }
    path.reverse();
    let composed = path.iter().map(|(w, _)| w.clone()).collect::<String>();
    (composed, path, best[m])
}

/// 九键整句 N-best（beam Viterbi）：为同一套切分保留多条候选整句，
/// 交给字符级语言模型（P1）按上下文通顺度重排。
///
/// 旧的 `t9_compose` 只保留一条最大词频路径，而九键数字把大量同音词/同键字
/// 压到同一串数字上（`ji shi du` 与 `li shi du`、`gan shou` 与 `hao shou`、
/// `wan` 与 `yao` 等），单靠词频会稳定选出「好受到人工智能」「下降历史度」
/// 这类语法/语义不通但字频更高的路径。这里用 beam 保留并列假设，再由 P1 重排。
///
/// 返回按引擎原分数降序的 `(整句, token 路径, 分数)`，路径用于反推顶部拼音串。
fn t9_compose_nbest(
    sylls: &[String],
    dict: &Dict,
    beam_width: usize,
    forced_prefix: &[String],
) -> Vec<(String, Vec<(String, u64)>, f64)> {
    let m = sylls.len();
    if m == 0 {
        return Vec::new();
    }
    const MAX_W: usize = 8;
    const TOKEN_PENALTY: f64 = 22.5;
    // 比单路径版放宽分支：旧版 WORD_BRANCH=8 会把「几十」（54744 第 9 位）直接裁掉，
    // CHAR_BRANCH 放宽以保证「感/因/玩/化」等常用但字频不靠前的字能进入候选。
    const CHAR_BRANCH_NB: usize = 28;
    const WORD_BRANCH_NB: usize = 20;
    struct Node<'a> {
        text: String,
        token: &'a str,
        wt: u64,
        parent: usize,
        score: f64,
    }
    let mut arena: Vec<Node<'_>> = Vec::with_capacity(m * beam_width * 16);
    arena.push(Node { text: String::new(), token: "", wt: 0, parent: usize::MAX, score: 0.0 });
    let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); m + 1];
    buckets[0].push(0usize);
    let order = |arena: &Vec<Node<'_>>, a: &usize, b: &usize| {
        arena[*b].score.partial_cmp(&arena[*a].score).unwrap_or(std::cmp::Ordering::Equal)
    };
    for i in 0..m {
        if buckets[i].is_empty() {
            continue;
        }
        let mut cur = std::mem::take(&mut buckets[i]);
        cur.sort_by(|a, b| order(&arena, a, b));
        let mut seen = std::collections::HashSet::new();
        cur.retain(|&idx| seen.insert(arena[idx].text.clone()));
        cur.truncate(beam_width);
        for pidx in cur {
            let pscore = arena[pidx].score;
            // 单字：与 t9_compose 同样取 char_by_t9（或 char_by_syll 兜底）
            if let Some(list) = dict.char_by_t9.get(&sylls[i]).or_else(|| dict.char_by_syll.get(&sylls[i])) {
                for (c, cw) in list.iter().take(CHAR_BRANCH_NB) {
                    // 脏用户词条可能把多字短语塞进单音节键/单字表：单字节点必须真的只有一个字。
                    if c.chars().count() != 1 {
                        continue;
                    }
                    if !char_matches_t9_segment(dict, c, &sylls[i]) {
                        continue;
                    }
                    if i < forced_prefix.len() && !char_matches_forced(dict, c, &forced_prefix[i]) {
                        continue;
                    }
                    let base = c.chars().next().and_then(|ch| dict.char_weight.get(&ch).copied());
                    let eff = t9_eff_freq(base, *cw);
                    let prev_single = arena[pidx].token.chars().count() == 1;
                    let prev_char = arena[pidx].text.chars().last();
                    let cur_char = c.chars().next().unwrap_or(' ');
                    let pair_bonus = if prev_single && prev_char.is_some() {
                        t9_pair_transition_score(dict, prev_char.unwrap_or(' '), cur_char)
                    } else {
                        0.0
                    };
                    let mut text = String::with_capacity(arena[pidx].text.len() + c.len());
                    text.push_str(&arena[pidx].text);
                    text.push_str(c);
                    let idx = arena.len();
                    arena.push(Node {
                        text,
                        token: c.as_str(),
                        wt: *cw,
                        parent: pidx,
                        score: pscore + eff.ln().max(0.0) - TOKEN_PENALTY + pair_bonus,
                    });
                    buckets[i + 1].push(idx);
                }
            }
            // 多字词：最多 8 音节的同切分词
            let max_k = MAX_W.min(m - i);
            for k in 2..=max_k {
                let key: String = sylls[i..i + k].concat();
                let Some(list) = dict.word_by_t9.get(&key) else { continue };
                for (wi, ww) in list.iter().take(WORD_BRANCH_NB) {
                    let w = &dict.word_pool[*wi as usize];
                    // 用户词库可能有“长数字键挂短文本”的脏条目：多字词必须恰好覆盖 k 个音节
                    // （汉字字数 == k），否则会把组句的占位推进到结尾但只产出更少的字，
                    // 候选整句被截短（如 15 段只组出 8 字「接边的早餐点一经」）。
                    if w.chars().count() != k {
                        continue;
                    }
                    if dict.learned_only.contains(w)
                        && crate::decoder::user_dict::user_learn_count(*ww).unwrap_or(0) < LEARN_SEG_MIN_PICKS
                    {
                        continue;
                    }
                    if !word_matches_forced_prefix(dict, w, i, forced_prefix) {
                        continue;
                    }
                    let eff = t9_eff_freq(dict.static_weight.get(wi).copied(), *ww);
                    let mut text = String::with_capacity(arena[pidx].text.len() + w.len());
                    text.push_str(&arena[pidx].text);
                    text.push_str(w);
                    let idx = arena.len();
                    arena.push(Node {
                        text,
                        token: w.as_str(),
                        wt: *ww,
                        parent: pidx,
                        score: pscore + eff.ln().max(0.0) - TOKEN_PENALTY,
                    });
                    buckets[i + k].push(idx);
                }
            }
        }
    }
    let mut fin = std::mem::take(&mut buckets[m]);
    fin.sort_by(|a, b| order(&arena, a, b));
    let mut seen = std::collections::HashSet::new();
    fin.retain(|&idx| seen.insert(arena[idx].text.clone()));
    // 终态不能只按 unigram 分数硬截断：同一个高频前缀（如「历史」）会把它后面
    // 28 个同键字全塞满榜单，把「几十度」这类词频稍低但语境正确的路径挤出去。
    // 改为按「最后一个 token 的父路径」分组，每组最多留 3 个收尾字，总数上限 96，
    // 再交给 P1 语言模型重排。
    const FINAL_PER_PARENT: usize = 3;
    let final_cap = beam_width.saturating_mul(4).max(96);
    let mut per_parent: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    let mut fin_diverse: Vec<usize> = Vec::with_capacity(final_cap);
    for &idx in &fin {
        let parent = arena[idx].parent;
        let cnt = per_parent.entry(parent).or_insert(0);
        if *cnt < FINAL_PER_PARENT {
            *cnt += 1;
            fin_diverse.push(idx);
            if fin_diverse.len() >= final_cap {
                break;
            }
        }
    }
    fin_diverse.into_iter()
        .map(|idx| {
            let mut path = Vec::new();
            let mut cur = idx;
            while arena[cur].parent != usize::MAX {
                let n = &arena[cur];
                path.push((n.token.to_string(), n.wt));
                cur = n.parent;
            }
            path.reverse();
            (arena[idx].text.clone(), path, arena[idx].score)
        })
        .collect()
}

/// 全拼整句 N-best（beam Viterbi）：与 `t9_compose_nbest` 同思路，但走
/// `word_by_pinyin` / `char_by_syll`，供整句级语言模型（P1）重排。
/// 单靠 unigram 最优路径时，长句一旦某个音节被低频但成词的组合占住
/// （如 看似 被拆成 看+是），整句候选里就没有正确句子可救；这里保留 beam 里的多条整句。
pub fn pinyin_compose_nbest(
    sylls: &[String],
    dict: &Dict,
    beam_width: usize,
    context: &str,
) -> Vec<String> {
    use std::collections::{HashMap, HashSet};
    let m = sylls.len();
    if m == 0 {
        return Vec::new();
    }
    const MAX_W: usize = 8;
    const TOKEN_PENALTY: f64 = 22.5;
    const CHAR_BRANCH: usize = 16;
    const WORD_BRANCH: usize = 12;
    struct Node {
        text: String,
        parent: usize,
        score: f64,
        single: bool,
    }
    let mut arena: Vec<Node> = Vec::with_capacity(m * beam_width * 16);
    arena.push(Node { text: String::new(), parent: usize::MAX, score: 0.0, single: false });
    let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); m + 1];
    buckets[0].push(0usize);
    let order = |arena: &Vec<Node>, a: &usize, b: &usize| {
        arena[*b].score.partial_cmp(&arena[*a].score).unwrap_or(std::cmp::Ordering::Equal)
    };
    for i in 0..m {
        if buckets[i].is_empty() {
            continue;
        }
        let mut cur = std::mem::take(&mut buckets[i]);
        cur.sort_by(|a, b| order(&arena, a, b));
        let mut seen = HashSet::new();
        cur.retain(|&idx| seen.insert(arena[idx].text.clone()));
        cur.truncate(beam_width);
        let _ = context;
        for pidx in cur {
            let pscore = arena[pidx].score;
            if let Some(list) = dict.char_by_syll.get(&sylls[i]) {
                for (c, cw) in list.iter().take(CHAR_BRANCH) {
                    let base = c.chars().next().and_then(|ch| dict.char_weight.get(&ch).copied());
                    let eff = t9_eff_freq(base, *cw);
                    let pair_bonus = if arena[pidx].single {
                        arena[pidx].text.chars().last().map(|pc| {
                            t9_pair_transition_score(dict, pc, c.chars().next().unwrap_or(' '))
                        }).unwrap_or(0.0)
                    } else { 0.0 };
                    let mut text = String::with_capacity(arena[pidx].text.len() + c.len());
                    text.push_str(&arena[pidx].text);
                    text.push_str(c);
                    let idx = arena.len();
                    arena.push(Node {
                        text,
                        parent: pidx,
                        score: pscore + eff.ln().max(0.0) - TOKEN_PENALTY + pair_bonus,
                        single: true,
                    });
                    buckets[i + 1].push(idx);
                }
            }
            let max_k = MAX_W.min(m - i);
            for k in 2..=max_k {
                let key: String = sylls[i..i + k].concat();
                let Some(list) = dict.word_by_pinyin.get(&key) else { continue };
                for (wi, ww) in list.iter().take(WORD_BRANCH) {
                    let w = &dict.word_pool[*wi as usize];
                    if dict.learned_only.contains(w)
                        && crate::decoder::user_dict::user_learn_count(*ww).unwrap_or(0) < LEARN_SEG_MIN_PICKS
                    {
                        continue;
                    }
                    let eff = eff_weight(dict, *wi, *ww);
                    let mut text = String::with_capacity(arena[pidx].text.len() + w.len());
                    text.push_str(&arena[pidx].text);
                    text.push_str(w);
                    let idx = arena.len();
                    arena.push(Node {
                        text,
                        parent: pidx,
                        score: pscore + (eff.max(1) as f64).ln() - TOKEN_PENALTY,
                        single: false,
                    });
                    buckets[i + k].push(idx);
                }
            }
        }
    }
    let mut fin = std::mem::take(&mut buckets[m]);
    fin.sort_by(|a, b| order(&arena, a, b));
    let mut seen = HashSet::new();
    fin.retain(|&idx| seen.insert(arena[idx].text.clone()));
    let final_cap = beam_width.saturating_mul(4).max(128);
    let mut per_parent: HashMap<usize, usize> = HashMap::new();
    let mut out = Vec::with_capacity(final_cap);
    for &idx in &fin {
        let parent = arena[idx].parent;
        let cnt = per_parent.entry(parent).or_insert(0);
        if *cnt < 12 {
            *cnt += 1;
            out.push(arena[idx].text.clone());
            if out.len() >= final_cap {
                break;
            }
        }
    }
    out
}

/// 基于句子模型（P1）的整句局部搜索：从 unigram 整句出发，逐轮把 1~4 个音节的
/// 词/字替换为同音候选（如 得→的、两气→亮起、没做成是→每座城市），用上下文
/// 通顺度决定是否接受。相比按前缀裁剪的 beam，它直接比较完整句，不会出现
/// 「部分前缀分数略低但整句最通顺」的正确写法被提前裁掉的问题。
pub fn pinyin_lm_refine(
    sylls: &[String],
    dict: &Dict,
    base: &str,
    context: &str,
    rounds: usize,
) -> String {
    use std::collections::HashSet;
    let m = sylls.len();
    let mut cur: Vec<char> = base.chars().collect();
    if cur.len() != m || m == 0 {
        return base.to_string();
    }
    let score1 = |text: &str| -> Option<f32> {
        crate::lm_rerank::score_sentences(context, &[text]).map(|v| v.first().copied().unwrap_or(f32::NEG_INFINITY))
    };
    let Some(mut cur_score) = score1(base) else { return base.to_string() };
    for _ in 0..rounds {
        let mut seen: HashSet<String> = HashSet::new();
        let mut cands: Vec<String> = Vec::new();
        seen.insert(cur.iter().collect::<String>());
        for i in 0..m {
            for len in 1..=3usize.min(m - i) {
                let key: String = sylls[i..i + len].concat();
                let mut alts: Vec<String> = Vec::new();
                if len == 1 {
                    if let Some(list) = dict.char_by_syll.get(&sylls[i]) {
                        for (c, _) in list.iter().take(8) {
                            if c.chars().count() == 1 { alts.push(c.clone()); }
                        }
                    }
                } else if let Some(list) = dict.word_by_pinyin.get(&key) {
                    for (wi, ww) in list.iter().take(8) {
                        let w = &dict.word_pool[*wi as usize];
                        if w.chars().count() == len
                            && !(dict.learned_only.contains(w)
                                && crate::decoder::user_dict::user_learn_count(*ww).unwrap_or(0) < LEARN_SEG_MIN_PICKS)
                        {
                            alts.push(w.clone());
                        }
                    }
                }
                for alt in alts {
                    if alt.is_empty() || cur[i..i + len].iter().collect::<String>() == alt {
                        continue;
                    }
                    let mut v: Vec<char> = Vec::with_capacity(m);
                    v.extend_from_slice(&cur[..i]);
                    v.extend(alt.chars());
                    v.extend_from_slice(&cur[i + len..]);
                    let s: String = v.into_iter().collect();
                    if seen.insert(s.clone()) {
                        cands.push(s);
                    }
                }
            }
        }
        if cands.is_empty() {
            break;
        }
        let refs: Vec<&str> = cands.iter().map(|s| s.as_str()).collect();
        let Some(scores) = crate::lm_rerank::score_sentences(context, &refs) else { break };
        let mut best_i = usize::MAX;
        let mut best_s = cur_score;
        for (k, &sc) in scores.iter().enumerate() {
            if sc > best_s + 0.0005 {
                best_s = sc;
                best_i = k;
            }
        }
        if best_i == usize::MAX {
            break;
        }
        cur = cands[best_i].chars().collect();
        cur_score = best_s;
    }
    cur.into_iter().collect()
}

/// 九键整句的「同音邻域」候选：在 unigram 最优路径的每个词位/相邻词位上，
/// 把该音节跨度替换成同九键的其他词或单字（历史→几十、是→式、制度→支付、
/// 屏障→倾向、究竟+考验→久经考验等）。这些候选与最优句只差一个局部词，
/// 正是 P1 句子模型最擅长判断、而纯词频容易判错的地方。
fn t9_neighborhood(
    base_text: &str,
    base_path: &[(String, u64)],
    sylls: &[String],
    dict: &Dict,
    base_score: f64,
) -> Vec<(String, Vec<(String, u64)>, f64)> {
    const TOKEN_PENALTY: f64 = 22.5;
    let m = sylls.len();
    let base_chars: Vec<char> = base_text.chars().collect();
    if base_chars.len() != m || base_path.is_empty() {
        return Vec::new();
    }
    // 词位 → 音节边界
    let mut starts: Vec<usize> = Vec::with_capacity(base_path.len());
    let mut ends: Vec<usize> = Vec::with_capacity(base_path.len());
    let mut pos = 0usize;
    for (w, _) in base_path {
        let n = w.chars().count();
        starts.push(pos);
        pos += n;
        ends.push(pos);
    }
    if pos != m {
        return Vec::new();
    }
    let tok_score = |wt: u64| (wt.max(1) as f64).ln() - TOKEN_PENALTY;
    let mut out: Vec<(String, Vec<(String, u64)>, f64)> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    seen.insert(base_text.to_string());
    let make_path = |t0: usize, t1: usize, alt: (String, u64)| -> Vec<(String, u64)> {
        let mut p: Vec<(String, u64)> = Vec::with_capacity(base_path.len() + 1);
        p.extend_from_slice(&base_path[..t0]);
        p.push(alt);
        p.extend_from_slice(&base_path[t1..]);
        let _ = t1;
        p
    };
    // 1) 单词位替换（单音节取同键字，多音节取同键词）
    for t in 0..base_path.len() {
        let a = starts[t];
        let b = ends[t];
        let pre: String = base_chars[..a].iter().collect();
        let suf: String = base_chars[b..].iter().collect();
        let old_delta = tok_score(base_path[t].1);
        if b - a == 1 {
            let list = match dict
                .char_by_t9
                .get(&sylls[a])
                .or_else(|| dict.char_by_syll.get(&sylls[a]))
            {
                Some(l) => l,
                None => continue,
            };
            for (c, cw) in list.iter().take(14) {
                if c == &base_path[t].0 {
                    continue;
                }
                let base = c.chars().next().and_then(|ch| dict.char_weight.get(&ch).copied());
                let eff = t9_eff_freq(base, *cw) as u64;
                let text = format!("{pre}{c}{suf}");
                if seen.insert(text.clone()) {
                    let score = base_score - old_delta + tok_score(eff);
                    out.push((text, make_path(t, t + 1, (c.clone(), eff)), score));
                }
            }
        } else {
            let key: String = sylls[a..b].concat();
            let Some(list) = dict.word_by_t9.get(&key) else { continue };
            let mut added = 0usize;
            for (wi, ww) in list {
                if added >= 12 {
                    break;
                }
                let w = &dict.word_pool[*wi as usize];
                if dict.colloc_words.contains(wi) || w == &base_path[t].0 {
                    continue;
                }
                if dict.learned_only.contains(w)
                    && crate::decoder::user_dict::user_learn_count(*ww).unwrap_or(0) < LEARN_SEG_MIN_PICKS
                {
                    continue;
                }
                let eff = t9_eff_freq(dict.static_weight.get(wi).copied(), *ww) as u64;
                let text = format!("{pre}{w}{suf}");
                if seen.insert(text.clone()) {
                    let score = base_score - old_delta + tok_score(eff);
                    out.push((text, make_path(t, t + 1, (w.clone(), eff)), score));
                }
                added += 1;
            }
        }
    }
    // 2) 相邻词位合并替换（两词/三词合成一个同键长词，如 究竟+考验→久经考验）
    for span in [2usize, 3usize] {
        if base_path.len() < span {
            continue;
        }
        let limit = if span == 2 { 4 } else { 3 };
        for t0 in 0..=base_path.len() - span {
            let t1 = t0 + span;
            let a = starts[t0];
            let b = ends[t1 - 1];
            let pre: String = base_chars[..a].iter().collect();
            let suf: String = base_chars[b..].iter().collect();
            let key: String = sylls[a..b].concat();
            let Some(list) = dict.word_by_t9.get(&key) else { continue };
            let old_delta: f64 = (t0..t1).map(|k| tok_score(base_path[k].1)).sum();
            let mut added = 0usize;
            for (wi, ww) in list {
                if added >= limit {
                    break;
                }
                let w = &dict.word_pool[*wi as usize];
                let text = format!("{pre}{w}{suf}");
                if dict.colloc_words.contains(wi) || seen.contains(&text) {
                    continue;
                }
                if dict.learned_only.contains(w)
                    && crate::decoder::user_dict::user_learn_count(*ww).unwrap_or(0) < LEARN_SEG_MIN_PICKS
                {
                    continue;
                }
                let eff = t9_eff_freq(dict.static_weight.get(wi).copied(), *ww) as u64;
                seen.insert(text.clone());
                let score = base_score - old_delta + tok_score(eff);
                let mut p: Vec<(String, u64)> = Vec::with_capacity(base_path.len());
                p.extend_from_slice(&base_path[..t0]);
                p.push((w.clone(), eff));
                p.extend_from_slice(&base_path[t1..]);
                out.push((text, p, score));
                added += 1;
            }
        }
    }
    out
}

/// 九键【跨切分枚举组词】：整串数字可能有多解切分（744542688 = shi|jian|tu 贪心，
/// 或 shi|ji|ao|tu 逐音节），对全部合法切分做 Viterbi 组词，取全局最优组合
/// （如"实际凹凸"）。把被贪心切分吞掉的词库可组词补进候选区。
fn enum_t9_compose(digits: &str, dict: &Dict) -> Option<(String, u64, Vec<(String, u64)>)> {
    if digits.len() < 4 {
        return None;
    }
    let mut plans: Vec<Vec<String>> = Vec::new();
    fn walk(
        digits: &str,
        pos: usize,
        cur: &mut Vec<String>,
        plans: &mut Vec<Vec<String>>,
        dict: &Dict,
    ) {
        if plans.len() >= 96 {
            return;
        }
        if pos == digits.len() {
            if cur.len() >= 2 {
                plans.push(cur.clone());
            }
            return;
        }
        let max_l = std::cmp::min(6, digits.len() - pos);
        for l in (1..=max_l).rev() {
            if dict.syll_by_t9.contains_key(&digits[pos..pos + l]) {
                cur.push(digits[pos..pos + l].to_string());
                walk(digits, pos + l, cur, plans, dict);
                cur.pop();
            }
        }
    }
    walk(digits, 0, &mut Vec::new(), &mut plans, dict);
    // 打分：直接用 `t9_compose` 的 unigram log 似然（已含 token 惩罚），
    // 切分之间才是同量纲可比。
    //
    // 旧实现用 `multi × 1e15 + wsum`（多字词个数优先），量级同样压死词频，
    // 于是跨切分枚举会偏爱"切成最多词"的方案，和 `t9_compose` 的旧打分病症同源。
    let mut best: Option<(String, u64)> = None;
    let mut best_score = f64::NEG_INFINITY;
    let mut extras: Vec<(String, u64)> = Vec::new();
    for p in &plans {
        let (composed, path, pscore) = t9_compose(p, dict, &[]);
        // 收集该切分组合路径中的全部多字词（如 里凹凸 的 path 含 凹凸），
        // 供候选区单独呈现（锁定 shi 后用户可直接选 凹凸）。
        for (w, wt) in &path {
            // 路径中出现的多字词照旧进候选：用户可能就想选它（选「我想」续打）。
            if w.chars().count() >= 2 && !extras.iter().any(|(x, _)| x == w) {
                extras.push((w.clone(), *wt));
            }
        }
        if composed.is_empty()
            || !pscore.is_finite()
            || !path.iter().any(|(w, _)| w.chars().count() >= 2)
        {
            continue;
        }
        // 只统计多字词权重：单字是填充位，其高频权重（如 大=1e7）会压过真实词的
        // 权重和，导致 大你啊哦(wt_sum 1490万) 压过 蛋糕(81万) 成为最优组合。
        let wsum: u64 = path
            .iter()
            .filter(|(w, _)| w.chars().count() >= 2)
            .map(|(_, wt)| *wt)
            .sum();
        if pscore > best_score {
            best_score = pscore;
            best = Some((composed, wsum));
        }
    }
    best.map(|(c, wt)| (c, wt, extras))
}

/// 九键首位置多长度前缀词：从音节序列起点 0 起，枚举长度 2..=m 的词典多字词
/// （如 [wo,xiang,chi,fan,le] -> 我想吃(3)/我想(2)），并补上起点单字（我）。
/// 供候选区按任意粒度选词：用户选 "我想吃" 后消费 3 音节、保留 "饭了" 续打；
/// 选 "我" 后保留 "想吃…" 续打。配合 `consumeT9Word` 实现"灵活组词"。
fn prefix_t9_words(sylls: &[String], dict: &Dict) -> Vec<(String, u64)> {
    let m = sylls.len();
    let mut out: Vec<(String, u64)> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    // 收集一个切分序列的前缀词（去重）
    // 每个键取【前 N 个】词而不是只取第一个：`word_by_t9` 按词频降序排，
    // 只取 first() 会让同音的高频词把其它候选全遮住 —— 744542688 的 74454 段
    // 首位是「世纪」(126600)，于是「实际」(72060) 永远进不了候选，
    // 用户也就永远选不到"实际"+"凹凸"。取前 3 个即可覆盖常用同音词。
    const PREFIX_PER_KEY: usize = 3;
    fn collect_prefix(
        seq: &[String],
        dict: &Dict,
        out: &mut Vec<(String, u64)>,
        seen: &mut std::collections::HashSet<String>,
    ) {
        let m = seq.len();
        for k in 2..=m {
            let key: String = seq[0..k].concat();
            if let Some(list) = dict.word_by_t9.get(&key) {
                // 前缀词【保留】搭配词：它们是用户分段选词续打的入口
                // （选「我想」后剩「吃饭了」）。搭配词抢首位的问题不在这一层，
                // 而是 `rank_words_by_active` 把完整整句降级了 —— 已在该处修正。
                for (wi, wt) in list.iter().take(PREFIX_PER_KEY) {
                    let w = &dict.word_pool[*wi as usize];
                    // 前缀词必须恰好覆盖 k 个音节（字数 == k）；挡住用户词库里
                    // “长数字键挂短/错文本”的脏条目进入前缀候选。
                    if w.chars().count() != k {
                        continue;
                    }
                    if seen.insert(w.clone()) {
                        out.push((w.clone(), *wt));
                    }
                }
            }
        }
        // 起点单字（允许先选单字再续打）
        if let Some(list) = dict.char_by_t9.get(&seq[0]) {
            if let Some((c, wt)) = list.first() {
                if seen.insert(c.clone()) {
                    out.push((c.clone(), *wt));
                }
            }
        } else if let Some(list) = dict.char_by_syll.get(&seq[0]) {
            if let Some((c, wt)) = list.first() {
                if seen.insert(c.clone()) {
                    out.push((c.clone(), *wt));
                }
            }
        }
    }
    collect_prefix(sylls, dict, &mut out, &mut seen);
    // 段拆分变体：把第 i 段拆成两段【合法音节】后，再枚举前缀词。
    // 例：744542688 主切分 shi+jian+tu（"实际"不可达），把 5426 拆成 54+26（ji+ao）
    // 后，74454=shiji → "实际" 进入候选；用户选它后 consume_t9_word 按词读音
    // 键长消费 5 键，剩余 2688=ao+tu → "凹凸"。不拆段则永远打不出"实际凹凸"。
    for i in 0..m {
        let seg = &sylls[i];
        if seg.chars().count() < 2 {
            continue;
        }
        let bytes = seg.as_bytes();
        for sp in 1..bytes.len() {
            let a = &seg[..sp];
            let b = &seg[sp..];
            if dict.syll_by_t9.contains_key(a) && dict.syll_by_t9.contains_key(b) {
                let mut vars: Vec<String> = sylls.to_vec();
                vars.splice(i..i + 1, [a.to_string(), b.to_string()]);
                collect_prefix(&vars, dict, &mut out, &mut seen);
            }
        }
    }
    out
}

/// 把整词候选(words)按"与已选拼音 active 各段的匹配度"重排：
/// 完全匹配的（如强制 mi|gao 时 "米糕"）排到最前；匹配度相同时才按词频(tie-break)。
/// `seg_forced` 为按段强制拼音（空串=自动）；**只统计用户显式选中的段**的匹配，
/// 未选中的自动段不贡献评分——否则自动段碰巧命中会让非用户意图的词（如自动段恰为
/// hou 时 "而后"）压过用户真正想选的 "二狗"，表现为"选了拼音候选却没按选中拼音排列"。
/// `pending_prefix` 为非空时（用户已选下一段首字母，如 "h"），还要求第 (active.len()+1)
/// 段拼音以该首字母开头，让"选了 h"时候选跟随（如 ni+h 优先 ni+h* 词）。
/// `min_match` 为保留所需的最少匹配段数：强制选音时 = 强制段数（全匹配才保留）；
/// 自动过滤时 = 1（至少一段匹配即保留，滤掉同数字串但读音完全无关的词，如
/// 326426 自动分词 fa mian 时滤掉 蛋糕/dangao、祷告/daogao、盗号/daohao 等，
/// 它们只是数字串相同、读音与当前分词毫无关系）。
/// 不在词库拼音表的动态合成整句/关联词（Viterbi/assoc 产物）视为与当前分词兼容，直接保留。
fn rank_words_by_active(
    words: Vec<(String, u64)>,
    active: &[String],
    seg_forced: &[String],
    dict: &Dict,
    pending_prefix: Option<&str>,
    min_match: usize,
) -> Vec<(String, u64)> {
    let mut scored: Vec<(String, u64, i32)> = Vec::new();
    // 未达到最少匹配段数的词：仅当匹配候选为空时才回退使用（有候选时过滤掉）。
    // 例：九键打 famian(326426) 后左栏选了 fa+mian，强制段为 ["fa","mian"]，
    // "大面"(da mian) 同为 326426 数字串但读音不匹配强制拼音 → 应被滤除，
    // 只留 "发面/罚面…" 等 fa mian 读音的词，避免出现与所选拼音无关的候选。
    let mut unmatched: Vec<(String, u64)> = Vec::new();
    for (w, wt) in words {
        let score = match dict.word_to_pinyin.get(&w) {
            Some((p, _)) => {
                let sylls_p: Vec<&str> = p.split_whitespace().collect();
                let mut cnt = 0i32;
                for (i, a) in active.iter().enumerate() {
                    // 仅当本段参与匹配计分（强制选音时只计用户显式选中的段，自动
                    // 过滤时所有段都参与）且音节等价时才计入；用模糊等价判断
                    // （na/la、n/l 等），与九键候选扩展的 fuzzy 语义一致。
                    if seg_forced.get(i).map_or(false, |f| !f.is_empty())
                        && sylls_p
                            .get(i)
                            .map_or(false, |s| syll_equiv(dict, a, s))
                    {
                        cnt += 1;
                    }
                }
                if let Some(pf) = pending_prefix {
                    if let Some(next) = sylls_p.get(active.len()) {
                        if next.starts_with(pf) {
                            cnt += 1;
                        }
                    }
                }
                cnt
            }
            // 动态合成整句/关联组词不在词库拼音表（word_to_pinyin 无记录）：
            // 它们本就是按【全部 active 段】拼出来的，覆盖率最高，给满分。
            //
            // 取 min_match 是错的 —— 那会让"只覆盖前几段"的真实词压过完整整句：
            // 打 9694432653（wo zhi dao le）时前缀词「我知道」（3 段）得 3 分，
            // 完整整句「我知道了」（4 段）只得 1 分，于是首位成了「我知道」。
            None => active.len() as i32,
        };
        if score < min_match as i32 {
            unmatched.push((w, wt));
        } else {
            scored.push((w, wt, score));
        }
    }
    scored.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.1.cmp(&a.1)));
    let mut out: Vec<(String, u64)> = scored.into_iter().map(|(w, wt, _)| (w, wt)).collect();
    // 兜底：匹配候选为空时回退到全部词（unmatched 按词频重排），保证至少有候选可上屏。
    if out.is_empty() && !unmatched.is_empty() {
        unmatched.sort_by(|a, b| b.1.cmp(&a.1));
        out = unmatched;
    }
    out
}

/// 两音节是否等价：完全相等，或处于模糊拼音映射中（fuzzy_syll_map 含自身）。
fn syll_equiv(dict: &Dict, a: &str, b: &str) -> bool {    if a == b {
        return true;
    }
    dict.fuzzy_syll_map
        .get(a)
        .map_or(false, |v| v.iter().any(|x| x == b))
}

/// 九键解码（自动切分 + 歧义修正）。
///
/// `forced` 按段给出强制拼音（空串 = 自动，按 top 词拼音选音）。返回：
/// - `composition`：顶部拼音串（如 "ni hao"，显示时把空格换成撇号），
///   由 top 词的拼音反推，避免直接取字母序首个拼音导致 "mi gao" 之类错误。
///   未完成尾音节(进行中)会拼上其【候选首字母】(如 "ni'h")，而非裸数字，
///   这样删除到不完整尾音节(如 "644")时拼音不会凭空消失。
/// - `syllables`：每段备选拼音（active 排首，其余字母序），最后一段为进行中尾音节的候选首字母
///   （如 [..., "h", "g", "i"]），供 UI 左侧栏显示下一段可选首字母 + 点击选音。
/// 锁定拼音只改了少数段时，尽量保留自动首选整句的其余用字：
/// 以自动首选整句为底，仅替换“被强制改了读音”的那些段（取该读音最高频字），
/// 避免重跑 Viterbi 后退化成同音字拼凑句（街边的早餐店… → 接变得早餐点…）。
fn patch_auto_sentence_for_forced(
    base: &str,
    auto_res: &T9Result,
    forced: &[String],
    dict: &Dict,
) -> Option<String> {
    let mut chars: Vec<char> = base.chars().collect();
    let n = auto_res.syllables.len();
    if n == 0 || chars.len() != n {
        return None;
    }
    let mut changed = false;
    for i in 0..n {
        let Some(f) = forced.get(i).filter(|f| !f.is_empty()) else { continue };
        let cur = auto_res
            .syllables
            .get(i)
            .and_then(|v| v.first())
            .cloned()
            .unwrap_or_default();
        if !cur.is_empty() && (syll_equiv(dict, f, &cur) || syll_equiv(dict, &cur, f)) {
            continue;
        }
        let rep = dict.char_by_syll.get(f.as_str())?.first()?.0.clone();
        if rep.chars().count() != 1 {
            return None;
        }
        chars[i] = rep.chars().next()?;
        changed = true;
    }
    if !changed {
        return None;
    }
    let text: String = chars.into_iter().collect();
    let active: Vec<String> = (0..n)
        .map(|i| {
            forced
                .get(i)
                .filter(|f| !f.is_empty())
                .cloned()
                .or_else(|| auto_res.syllables.get(i).and_then(|v| v.first()).cloned())
                .unwrap_or_default()
        })
        .collect();
    if text_chars_conform_active(dict, &text, &active) {
        Some(text)
    } else {
        None
    }
}

pub fn decode_t9_forced(digits: &str, forced: &[String], dict: &Dict) -> T9Result {
    decode_t9_forced_with_rhythm(digits, forced, dict, &[])
}

/// 同 `decode_t9_forced`，但把节奏停顿边界透传给所有切分入口（整串重建 + 自动对照）。
/// 为路径中的词逐字恢复读音：词表降采样后低频整词可能不在 `word_to_pinyin`，
/// 但每个字仍在 `char_readings`，按对应切分段的九键码挑读音。
pub fn pinyin_for_chars_along_segments(dict: &Dict, word: &str, segs: &[String]) -> Option<Vec<String>> {
    let chars: Vec<char> = word.chars().collect();
    if chars.len() != segs.len() {
        return None;
    }
    let mut out = Vec::with_capacity(chars.len());
    for (ch, seg) in chars.iter().zip(segs.iter()) {
        let readings = dict.char_readings.get(ch)?;
        let mut picked: Option<String> = None;
        for r in readings {
            if dict.syll_to_t9.get(r.as_str()).map_or(false, |k| k == seg) {
                picked = Some(r.clone());
                break;
            }
        }
        if picked.is_none() {
            // 模糊拼音：允许等价九键读音（如 z/zh），否则放弃整体定音
            for r in readings {
                if let Some(k) = dict.syll_to_t9.get(r.as_str()) {
                    if k == seg
                        || dict
                            .fuzzy_t9_map
                            .get(seg)
                            .map_or(false, |alts| alts.iter().any(|a| a == k))
                    {
                        picked = Some(r.clone());
                        break;
                    }
                }
            }
        }
        out.push(picked?);
    }
    Some(out)
}

pub fn decode_t9_forced_with_rhythm(
    digits: &str,
    forced: &[String],
    dict: &Dict,
    rhythm_marks: &[usize],
) -> T9Result {
    let cleaned: String = digits
        .chars()
        .filter(|c| c.is_ascii_digit() && ('2'..='9').contains(c))
        .collect();
    // 前缀连续锁定段：按 forced 键长重建切分（整串 split_t9 会把 744542688 切成
    // 744|5426|88，但锁定 shi|ji 后剩余应为 26|88 独立切分）。重建后 sylls 与
    // 用户实际锁定的段序列一致，剩余段才能独立匹配整词（2688 -> 凹凸）。
    // 仅当锁定段全部是【完整音节】（有对应汉字 char_by_syll 且可映射九键键长）才重建；
    // 单字母强制（如 9 键选 y，属进行中尾音节首字母 pending_forced）不重建，走原
    // split_t9，否则 y 被当成完整段消费，char_by_syll["y"] 无候选（"选拼音后候选空"）。
    let locked_n = forced.iter().take_while(|f| !f.is_empty()).count();
    let all_full_syll = forced[..locked_n].iter().all(|f| {
        dict.char_by_syll.contains_key(f) && dict.syll_to_t9.contains_key(f)
    });
    if locked_n > 0 && all_full_syll {
        let mut rebuilt: Vec<String> = Vec::new();
        let mut p = 0usize;
        let mut ok = true;
        for f in &forced[..locked_n] {
            let l = dict
                .syll_to_t9
                .get(f)
                .map(|k| k.chars().count())
                .unwrap_or(0);
            if l == 0 || p + l > cleaned.len() {
                ok = false;
                break;
            }
            rebuilt.push(cleaned[p..p + l].to_string());
            p += l;
        }
        if ok {
            let rest = &cleaned[p..];
            let rest_marks: Vec<usize> = rhythm_marks
                .iter()
                .copied()
                .filter(|&m| m > p && m < cleaned.len())
                .map(|m| m - p)
                .collect();
            let (rs, rp) = split_t9_with_rhythm(rest, dict, &rest_marks);
            rebuilt.extend(rs);
                        // 【左栏确认自动分词】用户在左侧选中的前缀拼音若与自动解码的当前读音一致，
            // 这属于「二次确认」而不是改拼音：必须原样保留整句候选（例如确认 jie|bian 后
            // 「街边的早餐店…」仍居首），不能把锁定段从整句组合中切掉、只剩后半截组句。
            // 仅前缀部分锁定时走此判断；全部段锁定的既有测试/逐段选字行为保持不变。
            let mut patched_auto: Option<String> = None;
            if locked_n < rebuilt.len() {
                let (auto_sylls, auto_pending) = split_t9_with_rhythm(&cleaned, dict, rhythm_marks);
                let auto_res = decode_t9_core(auto_sylls, auto_pending, &[], dict);
                let same_as_auto = forced[..locked_n].iter().enumerate().all(|(i, f)| {
                    auto_res
                        .syllables
                        .get(i)
                        .and_then(|v| v.first())
                        .map_or(false, |a| syll_equiv(dict, f, a))
                });
                if same_as_auto {
                    return auto_res;
                }
                if let Some((base, _)) = auto_res.words.first() {
                    patched_auto =
                        patch_auto_sentence_for_forced(base, &auto_res, forced, dict);
                }
            }
            let mut res = decode_t9_core(rebuilt, rp, forced, dict);
            if let Some(patched) = patched_auto {
                let n = res.syllables.len();
                res.words.retain(|(w, _)| w != &patched && w.chars().count() != n);
                res.words.insert(0, (patched, u64::MAX / 2));
            }
            return res;
        }
    }
    let (sylls, pending) = split_t9_with_rhythm(&cleaned, dict, rhythm_marks);
    decode_t9_core(sylls, pending, forced, dict)
}

/// 【候选分层 · 与分词保持一致的硬契约】
///
/// 左侧音节栏是按 `split_t9` 的切分显示的（9694432653 -> wo zhi dao le），候选首位
/// 就必须是【同一套切分】下的最优解读，跨切分结果只能当备选。否则用户看到的读音
/// 和候选对不上：`9694432653` 首位曾变成「我一个博客」(wo yi ge bo ke，5 段)、
/// `946463` 首位变成「移民鄂」，而音节栏明明显示着另一套切分。
///
/// 根因是量纲混排：与分词一致的 `t9_compose` 结果用死值 `u64::MAX/4`，跨切分的
/// `enum_t9_compose` 结果用 `u64::MAX/4 + wsum`，wsum 恒为正 ⇒ 跨切分无条件胜出。
/// 三档之间留 `u64::MAX/12 ≈ 1.5e18` 的间隔，wsum（词频和，最大千万级）跨不过去。
pub(crate) const W_WHOLE: u64 = u64::MAX / 2; // 整串词典短语（完整读法）
pub(crate) const W_SAME_SEG: u64 = u64::MAX / 3; // 与当前分词切分一致的合成整句
pub(crate) const W_CROSS_SEG: u64 = u64::MAX / 4; // 跨切分合成整句（只作备选）

/// 九键解码核心（已切分后）：与 `decode_t9_forced` 共享，供"按完整读音重切分"复用。
/// `sylls` 为各段数字串，`pending` 为进行中尾音节数字，`forced` 为按段强制拼音。
fn decode_t9_core(sylls: Vec<String>, pending: String, forced: &[String], dict: &Dict) -> T9Result {    // 前缀连续锁定段（用户在左侧已选定的拼音段）：这些段不再参与整词匹配/自动选音，
    // 整词候选只针对【未锁定部分】生成——锁定 shi|ji 后剩余 2688 独立匹配"凹凸"，
    // 否则整串 744542688 只匹配"时间图"（shi|jian|tu），用户永远看不到 ao/凹凸。
    // 仅完整音节段计为锁定；单字母（进行中尾音节首字母，如 y）不算段锁定。
    let locked_n = forced
        .iter()
        .take_while(|f| {
            !f.is_empty() && dict.char_by_syll.contains_key(f.as_str()) && dict.syll_to_t9.contains_key(f.as_str())
        })
        .count();
    // 部分锁定：整词匹配只针对【未锁定段】（锁定 shi|ji 后剩余 2688 → 凹凸）。
    // 全部段都锁定（如 ha|ha|ha）：整词匹配应针对【全部段】（锁定段组合的词，哈哈哈），
    // 否则全部锁定后无任何整词候选（"重切分后候选空"）。
    let all_locked = locked_n >= sylls.len();
    let free: Vec<String> = sylls[locked_n..].to_vec();
    // 【锁音后仍按整句组句】左栏锁拼音是二次确认/改音，不是把前缀上屏：
    // 整句组词必须仍覆盖全部音节，并在 Viterbi 中把锁定前缀当作读音约束；
    // 旧实现只对未锁定后缀组句，导致锁 jie|bian 后「街边的早餐店…」消失、只剩「的要…」。
    let match_sylls: Vec<String> = sylls.clone();
    // 逐段读音约束（空串=不限制）：不仅前缀锁定，中途单改一段（zheng→zhen）也要
    // 约束整句 Viterbi 在该位置选 zhen 音字，前后未改段继续自由组句；否则组句路径
    // 会按默认音拼出与 active 不一致的整句，被一致性过滤后长句候选全部消失。
    let forced_constraints: &[String] = if forced[..sylls.len().min(forced.len())]
        .iter()
        .any(|f| !f.is_empty())
    {
        &forced[..sylls.len().min(forced.len())]
    } else {
        &[]
    };
    let joined = match_sylls.concat();
    // 在音节数字段序列上做最大匹配组词：整串非词典词（如 wozhidaoha）时，
    // 也能把子词拼出（我知道 + 哈），不退化成单字候选。
    // 单音节（m<=1）不在此组词，沿用旧的 char_by_t9 单字候选，避免把单字当整词。
    //
    // 【v283 读音自洽】Viterbi 合成整句的**读音路径**：合成整句是现拼出来的，
    // 不在词表里，`word_to_pinyin` 查不到 → `top_pinyin` 只能退回「每段最高频
    // 单字拼音」。于是 969426424432653 首位是「我想吃饭了」，顶部却显示
    // `chi dao le`（段 326 的首个读音是 dao，fan 排在后面）。用户看到的读音与
    // 实际候选字不符，违反「候选必须与音节栏自洽」这条定案。
    let mut composed_str = String::new();
    let mut top_path: Vec<(String, u64)> = Vec::new();
    let mut composed_py: Vec<String> = Vec::new();
    let mut words = if match_sylls.is_empty() || match_sylls.len() == 1 {
        Vec::new()
    } else {
        // 1) 词优先 Viterbi 求最优整句组词（如 我想吃饭了 压过 我想吃+犯+了）。
        //    多字词额外加 SPAN_BONUS，稳定压过其等价单字组合。
        //    九键长句（>=3 音节且无锁定段）同时跑 beam N-best，后面交给 P1 语言模型
        //    在并列路径中选最通顺的一条（好受到→感受到、历史度→几十度等）。
        let t_nb = std::time::Instant::now();
        let nbest = if match_sylls.len() >= 3 && forced_constraints.is_empty() {
            t9_compose_nbest(&match_sylls, dict, 12, &[])
        } else if match_sylls.len() >= 3 {
            // 手动改音（含句中单段改音）时放宽 beam，避免被约束位置附近的同键字早剪枝，
            // 让 LM/邻域有机会看到完整同音候选句（如 真够/真后）。
            t9_compose_nbest(&match_sylls, dict, 24, forced_constraints)
        } else {
            Vec::new()
        };
        let t_nb_el = t_nb.elapsed();
        let (mut composed, mut path, cs) = if let Some((t, p, s)) = nbest.first() {
            (t.clone(), p.clone(), *s)
        } else {
            t9_compose(&match_sylls, dict, forced_constraints)
        };
                // 语言模型候选池 = beam N-best + 在 unigram 最优路径上做「同音邻域」局部替换。
        let t_nh = std::time::Instant::now();
        let mut lm_pool: Vec<(String, Vec<(String, u64)>, f64)> = nbest.clone();
        if match_sylls.len() >= 2 && !path.is_empty() {
            for (t, p, sc) in t9_neighborhood(&composed, &path, &match_sylls, dict, cs) {
                if let Some(pos) = lm_pool.iter().position(|(et, _, _)| et == &t) {
                    // 同一条整句可能既在 beam 里又在邻域里：保留更高（更大）的 unigram 分。
                    // 否则 beam 里一条低分副本会顶掉邻域算出的高分，LM/词频融合时吃亏。
                    if sc > lm_pool[pos].2 {
                        lm_pool[pos].2 = sc;
                    }
                } else {
                    lm_pool.push((t, p, sc));
                }
            }
        }
        // 【机端跟手】beam+邻域往往有 ~100 条整句，逐条喂 6 层小模型在平板上要 ~250ms/键。
        // 先按 unigram 分只保留前 24 条再打分：离线 31 句验证命中数与全量 96 条一致
        // （目标句均在前 24），LM 批大小降为 1/4。
        // 【LM 候选池多样性】只按 unigram 分截前 24 会让高频字家族占满整池：
        // 九键同键字里某个字频率碾压其他字（如 468 键的「后」远高于「够」），
        // 所有候选都带「后」，LM 再强也看不到「真够」这类正确搭配。截断前按
        // 位置做字符覆盖：每个位置各保留最多 4 种不同字的最佳句子，再按分数
        // 补足，保证同键备选字能进入 LM 重排。
        // 手动改音/锁音时放宽到 64 条并每位置覆盖 8 种同键字（只在用户主动锁音的
        // 按键上发生，正常连打仍 24 条不增加延迟）。
        let lm_pool_cap = if forced_constraints.is_empty() { 24 } else { 128 };
        let per_pos_chars = if forced_constraints.is_empty() { 2 } else { 16 };
        if lm_pool.len() > lm_pool_cap {
            let mut order: Vec<usize> = (0..lm_pool.len()).collect();
            order.sort_by(|&a, &b| {
                lm_pool[b].2.partial_cmp(&lm_pool[a].2).unwrap_or(std::cmp::Ordering::Equal)
            });
            let cand_chars: Vec<Vec<char>> = lm_pool
                .iter()
                .map(|(t, _, _)| t.chars().collect())
                .collect();
            let mut picked: std::collections::HashSet<usize> =
                std::collections::HashSet::new();
            let max_len = cand_chars.iter().map(|c| c.len()).max().unwrap_or(0);
            for pos in 0..max_len {
                let mut seen_char: std::collections::HashSet<char> =
                    std::collections::HashSet::new();
                for &idx in &order {
                    let Some(&ch) = cand_chars[idx].get(pos) else { continue };
                    if seen_char.insert(ch) {
                        picked.insert(idx);
                        if seen_char.len() >= per_pos_chars {
                            break;
                        }
                    }
                }
            }
            let mut idxs: Vec<usize> = picked.into_iter().collect();
            idxs.sort_by(|&a, &b| {
                lm_pool[b].2.partial_cmp(&lm_pool[a].2).unwrap_or(std::cmp::Ordering::Equal)
            });
            idxs.truncate(lm_pool_cap);
            let mut chosen: std::collections::HashSet<usize> = idxs.iter().copied().collect();
            for idx in order {
                if idxs.len() >= lm_pool_cap {
                    break;
                }
                if chosen.insert(idx) {
                    idxs.push(idx);
                }
            }
            lm_pool = idxs
                .into_iter()
                .map(|i| {
                    let (t, p, s) = &lm_pool[i];
                    (t.clone(), p.clone(), *s)
                })
                .collect();
        }
        let t_nh_el = t_nh.elapsed();
        if std::env::var("DADA_T9_DEBUG").is_ok() {
            eprintln!("[T9POOL] nbest={} pool={} nb={:?} nh={:?}", nbest.len(), lm_pool.len(), t_nb_el, t_nh_el);
        }
        // 2) 首位置多长度前缀词（我想吃饭了 / 我想吃 / 我想 / 我），
        //    供用户按任意粒度选词续打（选 我想吃 后保留 饭了 继续，选 我 后保留 想吃…）。
        let prefix = prefix_t9_words(&match_sylls, dict);
        // 整串词典短语（完整解读）：用户连续输入一整串时，能完整匹配整串的短语
        // 几乎总是其想要的解读（如 9694432653 -> 我知道了），应置顶，
        // 压过 Viterbi 可能合成的【无意义整句】（如 我只到了）——后者是单字拼凑、
        // 不在词库中，不该喧宾夺主。
        // 模糊拼音扩展：joined 也可能对应等价数字串的整词（如 z=zh 时 94 可对应 9）。
        let mut whole_keys = vec![joined.clone()];
        if let Some(alts) = dict.fuzzy_t9_map.get(&joined) {
            whole_keys.extend(alts.iter().cloned());
        }
        // 用户选了强制拼音(如 fa+mian)时放宽整串词收集上限：低词频但拼音匹配的词
        // (如 发面 在 word_by_t9[326426] 排第 21 位) 会被 take(20) 截掉，导致
        // rank_words_by_active 强制过滤后候选里永远没有它。平时(无强制)仍取前 20
        // 保持候选聚焦；强制时全收，交给按拼音的过滤逻辑去挑。
        let whole_limit = if forced.iter().any(|f| !f.is_empty()) {
            usize::MAX
        } else {
            20
        };
        let mut whole_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut ws: Vec<(String, u64)> = Vec::new();
        for key in &whole_keys {
            if let Some(list) = dict.word_by_t9.get(key) {
                // 【v282】搭配词不进整词候选：它的权重是估算值，跟 jieba 真实
                // 词频比会顶掉同音真词（64426 首位从「你好」变「你敢」）。
                // 它只在下面的 `t9_compose` Viterbi 里当组句粘合剂。
                // 先 filter 再 take：否则前 20 个全是搭配词时真词会被漏掉。
                for (wi, wt) in list
                    .iter()
                    .filter(|(wi, _)| !dict.colloc_words.contains(wi))
                    .take(whole_limit)
                {
                    let w = &dict.word_pool[*wi as usize];
                    // 整串词必须覆盖全部音节（字数 == 整句段数）：用户词库可能把前缀短词
                    // 误挂到更长的数字键上，不能让它冒充整句候选。
                    if w.chars().count() != match_sylls.len() {
                        continue;
                    }
                    if whole_seen.insert(w.clone()) {
                        // ⚠️ 这里**不能**因为"薄证据"降档：自学习整词在自己的键上
                        // 必须立刻出现（test_t9_user_dict_xingne_surfaces /
                        // test_t9_whole_word_user_dict_surfaces 钉住了这条）。
                        // 它与「Viterbi 组句」是两件事：整词候选是"用户直接在候选里
                        // 点过这串"，属于明确指令；组句是由它拼句子，才需要足够证据。
                        ws.push((w.clone(), wt.saturating_add(W_WHOLE)));
                    }
                }
            }
        }
        // Viterbi 合成整句：仅当它【不是】整串短语时才置顶（否则上面已加入）。
        // 避免无意义的合成短语(我只到了)压过真实整串短语(我知道了)。
        let composed_is_whole = ws.iter().any(|(w, _)| w == &composed);
        // P1 句子语言模型重排 beam N-best：只在整串不是词典短语、且有 >=2 条并列整句时
        // 介入，避免推翻词典里已验证的整串短语/用户自学习整词。
        let mut lm_order: Vec<(String, Vec<(String, u64)>)> = Vec::new();
        if !lm_pool.is_empty() {
            if !composed_is_whole && lm_pool.len() >= 2 {
                let t_lm = std::time::Instant::now();
                let cands: Vec<&str> = lm_pool.iter().map(|(t, _, _)| t.as_str()).collect();
                // 公共前缀当上下文、只给不同的尾段打分：既避免整句逐字均值把
                // 末段差异稀释掉（「下降几十度」比「下降历史都」更通顺），又更省算力。
                let chars_list: Vec<Vec<char>> = cands.iter().map(|s| s.chars().collect()).collect();
                let mut lcp = chars_list.first().map(|c| c.len()).unwrap_or(0);
                for c in chars_list.iter().skip(1) {
                    let mut i = 0usize;
                    while i < lcp && i < c.len() && c[i] == chars_list[0][i] {
                        i += 1;
                    }
                    lcp = i;
                }
                let ctx: String = chars_list[0][..lcp].iter().collect();
                let tails: Vec<String> = chars_list
                    .iter()
                    .map(|c| c[lcp.min(c.len())..].iter().collect())
                    .collect();
                let tail_refs: Vec<&str> = tails.iter().map(|s| s.as_str()).collect();
                if let Some(scores) = crate::lm_rerank::score_sentences(&ctx, &tail_refs) {
                    if std::env::var("DADA_T9_DEBUG").is_ok() {
                        eprintln!("[T9LM] pool={} lcp={} ctx={:?} elapsed={:?}", cands.len(), lcp, ctx, t_lm.elapsed());
                    }
                    if std::env::var("DADA_T9_SC_DUMP").is_ok() {
                        for (i, (t, _, us)) in lm_pool.iter().enumerate() {
                            eprintln!("[SC]\t{}\t{:.4}\t{:.3}\t{}", lcp, scores[i], us, t);
                        }
                    }
                    // 【LM 与词频融合】小模型（6 层/8192 词表）单独排序会把常见搭配
                    // 判错（手机支付→手机制度、个人化倾向→个人画屏障、久经考验→究竟考研）。
                    // 把 unigram 整句对数分按字数归一后以 1.4 权重与 LM 分相加：
                    // 长句里 LM 仍能纠正几十度/跳跃式/感受到等，词频则守住高频实词。
                    // 正常自动输入用 1.8 保留词频惯性；用户手动改音/锁音时，未锁定段
                    // 的同键字（后/够 同为 468）应主要由句级 LM 按语境决定，只留
                    // 0.15 的 unigram 分数做稳定 tie-break，避免高频字把 LM 结论压死。
                    let lm_unigram_w = if forced_constraints.is_empty() { 1.8 } else { 0.15 };
                    let mut combined: Vec<f64> = (0..lm_pool.len())
                        .map(|i| {
                            let n = lm_pool[i].0.chars().count().max(1) as f64;
                            scores[i] as f64 + lm_unigram_w * lm_pool[i].2 / n
                        })
                        .collect();
                    let mut order: Vec<usize> = (0..lm_pool.len()).collect();
                    order.sort_by(|&a, &b| {
                        combined[b].partial_cmp(&combined[a]).unwrap_or(std::cmp::Ordering::Equal)
                    });
                    let anchor_reading_groups = path_reading_groups(dict, &path);
                    // 先按读音路径过滤，再选 LM 首位：锁了 jie|bian 时，即使同数字键的
                    // lie|biao 句子在 LM 池里分更高，也绝不能把首选改回错误读音。
                    let lm_forced: Vec<String> = forced[..match_sylls.len().min(forced.len())].to_vec();
                    let valid_order: Vec<usize> = order
                        .into_iter()
                        .filter(|&k| {
                            if !forced_constraints.is_empty() {
                                return text_conforms_segment_constraints(
                                    dict,
                                    &lm_pool[k].0,
                                    &match_sylls,
                                    &lm_forced,
                                );
                            }
                            match anchor_reading_groups {
                                Some(ref anchor) => path_readings_conform(dict, &lm_pool[k].1, anchor),
                                None => false,
                            }
                        })
                        .collect();
                    if let Some(&bi) = valid_order.first() {
                        if lm_pool[bi].0 != composed {
                            composed = lm_pool[bi].0.clone();
                            path = lm_pool[bi].1.clone();
                        }
                    }
                    // 只保留当前读音下的整句首选；不再把其余同长度整句塞进候选栏
                    // （用户反馈：首位可以长，第二/第三位不该还是一条长句）。
                    lm_order = valid_order
                        .into_iter()
                        .take(1)
                        .map(|k| (lm_pool[k].0.clone(), lm_pool[k].1.clone()))
                        .collect();
                } else {
                    lm_order = lm_pool.iter().map(|(t, p, _)| (t.clone(), p.clone())).collect();
                }
            } else {
                lm_order = lm_pool.iter().map(|(t, p, _)| (t.clone(), p.clone())).collect();
            }
        }
        composed_str = composed.clone();
        top_path = path.clone();
                        // 路径逐词取读音（单字取字音），拼出的段数必须**严格等于**占位段数才采用，
        // 否则说明有词是多音节同数字串（如 94264 既可能是 zhang 也可能是 xia+ni），
        // 用到别处会错位 —— 此时宁可不采用。
        // 【低词频整词路径也要能定音】`word_to_pinyin` 会在加载末尾按词频降采样
        // （trim_word_to_pinyin(300)），像「回归测试」(18) 这种在 tech.dict 里的词
        // 进了 Viterbi 路径却查不到拼音，旧逻辑会清空 composed_py → active 回退成
        // 每段最高频单字（hui hui…）→ 把正确的「回归测试通过」整句按读音过滤掉，
        // 首位反而变成同数字的「会徽」。改为：词级读音缺省时，沿当前切分逐字回查
        // char_readings，取与各段九键码一致的读音。
        let mut cpy: Vec<String> = Vec::new();
        let mut pos = 0usize;
        for (w, _) in &path {
            let wlen = w.chars().count();
            if pos + wlen > match_sylls.len() {
                cpy.clear();
                break;
            }
            let segs = &match_sylls[pos..pos + wlen];
            let from_word = dict.word_to_pinyin.get(w).and_then(|(p, _)| {
                let v: Vec<String> = p.split_whitespace().map(|s| s.to_string()).collect();
                if v.len() == wlen
                    && v.iter().zip(segs.iter()).all(|(s, seg)| {
                        dict.syll_to_t9.get(s.as_str()).map_or(false, |k| k == seg)
                    })
                {
                    Some(v)
                } else {
                    None
                }
            });
            if let Some(v) = from_word {
                cpy.extend(v);
            } else if let Some(v) = pinyin_for_chars_along_segments(dict, w, segs) {
                cpy.extend(v);
            } else {
                cpy.clear();
                break;
            }
            pos += wlen;
        }
        if pos == match_sylls.len() && cpy.len() == match_sylls.len() {
            composed_py = cpy;
        }
        if std::env::var("DADA_T9_DEBUG").is_ok() {
            eprintln!(
                "[T9DBG] sylls={:?} composed={:?} is_whole={} ws={:?}",
                match_sylls,
                composed,
                composed_is_whole,
                ws.iter().map(|(w, x)| format!("{w}:{x}")).collect::<Vec<_>>()
            );
        }
        if !composed_is_whole {
            ws.push((composed.clone(), W_SAME_SEG));
            // 其余整句备选不再加入候选栏（避免第二/第三位仍是整条长句）；用户可按前缀词
            // 或左栏锁定读音继续组句。
            let _ = &lm_order;
        }
        // 3) 首位置多长度前缀词：真实短语按词频加入（不与整串短语重复）。
        let whole_words: std::collections::HashSet<String> =
            ws.iter().map(|(w, _)| w.clone()).collect();
        for (w, wt) in &prefix {
            if *w != composed && !whole_words.contains(w) {
                ws.push((w.clone(), *wt));
            }
        }
        // 3.5) 字间关联度组词：整串【无词典短语】时，用相邻字关联即时拼新词
        //      （各段取最高频单字拼音构成音节链，见 assoc_compose）。
        if whole_seen.is_empty() {
            let seg_pys: Vec<String> = match_sylls
                .iter()
                .map(|s| {
                    dict.char_by_t9
                        .get(s)
                        .and_then(|cs| cs.first())
                        .and_then(|(c, _)| {
                            dict.word_to_pinyin
                                .get(c)
                                .map(|(p, _)| p.split_whitespace().next().unwrap_or("").to_string())
                        })
                        .unwrap_or_default()
                })
                .collect();
            if seg_pys.iter().all(|p| !p.is_empty()) {
                if let Some((aw, _)) = assoc_compose(&seg_pys, dict) {
                    if aw != composed && !ws.iter().any(|(w, _)| w == &aw) {
                        ws.push((aw, u64::MAX / 8));
                    }
                }
            }
        }
        // 跨切分枚举组词：整串未被贪心切分覆盖的词库组合（如 744542688 的
        // shi|ji|ao|tu -> 实际凹凸）补进候选。权重固定为 W_CROSS_SEG 档
        // （wsum 只用于同档内排序），确保它永远排在「与分词一致」的解读之后 ——
        // 否则用户会看到音节栏显示一种切分、首位候选却是另一种切分的怪句。
        if let Some((ew, ewt, extras)) = enum_t9_compose(&joined, dict) {
            if !ws.iter().any(|(w, _)| w == &ew) {
                ws.push((ew.clone(), ewt.saturating_add(W_CROSS_SEG)));
            }
            // 组合路径中的独立多字词（凹凸）也加入候选，供直接选词上屏
            for (xw, xwt) in extras {
                if xw != ew && !ws.iter().any(|(w, _)| w == &xw) {
                    ws.push((xw, xwt.saturating_add(W_CROSS_SEG)));
                }
            }
        }
        ws.sort_by(|a, b| b.1.cmp(&a.1));
        unique_chars(ws)
    };

    // 尾音节前缀补全（words 主块外，覆盖单段+尾前缀场景）：
    // 5487 的 split_t9 只切出 ["548"]（尾段 7 无精确音节 → 不可达），pending="7"，
    // match_sylls.len()==1 走上面的空 words 分支，候选只剩尾音节单字（是/啥/时/上/说），
    // jiu 的结果（就是/九十/就使/旧时）全部丢失。这里把尾段（pending 或最后一段）
    // 展开为所有以该前缀开头的【完整音节】t9，组合「前段+完整尾段」整词
    // （548+744=548744 → 就是）。尾段是完整音节（如 744=shi）时无更长前缀音节，
    // 自然无效果，安全。
    {
        let tail_seg: String = if !pending.is_empty() {
            pending.clone()
        } else {
            match_sylls.last().cloned().unwrap_or_default()
        };
        // 【键数约束】尾段是完整音节（如 63=ne/me）时禁止前缀展开：用户已按完该段，
        // 展开 neng(6364)/mei(634) 等「需要更多键」的音节等于用没按的键组词
        // （946463 冒出性能 xing neng）。仅未完成尾段（如 5487 的 7=s 前缀，
        // 字典中无该数字的精确音节）才允许补全。
        let tail_complete = dict
            .syll_by_t9
            .get(&tail_seg)
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        if !tail_seg.is_empty() && !tail_complete {
            let head: String = if !pending.is_empty() {
                joined.clone()
            } else {
                joined[..joined.len().saturating_sub(tail_seg.len())].to_string()
            };
            let mut pseen: std::collections::HashSet<String> =
                words.iter().map(|(w, _)| w.clone()).collect();
            let mut pws: Vec<(String, u64)> = Vec::new();
            for syll in dict.syll_set.iter() {
                if let Some(st9) = dict.syll_to_t9.get(syll) {
                    if st9.starts_with(&tail_seg) && st9.len() > tail_seg.len() {
                        let key = format!("{}{}", head, st9);
                        if let Some(list) = dict.word_by_t9.get(&key) {
                            for (wi, wt) in list.iter().take(6) {
                                let w = &dict.word_pool[*wi as usize];
                                if pseen.insert(w.clone()) {
                                    pws.push((w.clone(), wt.saturating_add(u64::MAX / 3)));
                                }
                            }
                        }
                    }
                }
            }
            pws.sort_by(|a, b| b.1.cmp(&a.1));
            // 前缀补全词（用户正在输入的读音）置前，原候选随后
            let mut merged = pws;
            let mut seen2: std::collections::HashSet<String> =
                merged.iter().map(|(w, _)| w.clone()).collect();
            for (w, wt) in words {
                if seen2.insert(w.clone()) {
                    merged.push((w, wt));
                }
            }
            words = merged;
        }
    }
    let words = words;

    // 顶部拼音串 / 左侧栏的「当前读音」。
    //
    // 【v283 取音规则】取**第一个读音段数 == 切分段数**的候选词的读音 ——
    // 即「满覆盖」解读，也就是最终会上屏整句的那条。
    //
    // 为什么不能直接取 `words.first()`：
    //   · 候选列表里排第一的可能是**部分词**（如学习词「我想吃」3 音节，权重
    //     高过合成整句），拿它的读音（3 段）去对 5 段只能错位；
    //   · 合成整句不在词表里，`word_to_pinyin` 查不到是常态，只能退回「每段
    //     最高频单字拼音」—— 于是段 94264 首字是「长」→ 顶部显示
    //     `wo zhang chi dao le`，候选却是「我想吃饭了」；
    //   · 历史自学习还会留下脏读音（PC 用户词库里「我想吃饭了」挂着
    //     `wo zhang chi dao le`），长度又刚好等于段数，能骗过长度校验。
    // 合成整句的读音用**Viterbi 路径**（引擎刚刚实际选中的那条），一定与候选字一致。
    let top_pinyin: Vec<String> = {
        let mut found: Vec<String> = Vec::new();
        for (w, _) in words.iter().take(8) {
            if !composed_str.is_empty() && w == &composed_str && !composed_py.is_empty() {
                found = composed_py.clone();
                break;
            }
            if let Some((p, _)) = dict.word_to_pinyin.get(w) {
                let v: Vec<String> = p.split_whitespace().map(|s| s.to_string()).collect();
                let n = v.len();
                // 词的拼音段数必须等于字数，避免误学脏记录（8 字挂 15 段拼音）抢先决定顶部读音。
                if (n == match_sylls.len() || n == sylls.len()) && n == w.chars().count() {
                    found = v;
                    break;
                }
            }
        }
        found
    };

    // 分离「已完成段 forced」与「进行中尾音节 forced(前缀首字母)」：
    // 存在未完成尾音节且 forced 比段数多 1 时，最后一个 forced 是下一段首字母(如 "h")。
    let (seg_forced, pending_forced) = if !pending.is_empty() && forced.len() == sylls.len() + 1 {
        (
            forced[..sylls.len()].to_vec(),
            forced.last().cloned().filter(|s| !s.is_empty()).unwrap_or_default(),
        )
    } else {
        let n = sylls.len().min(forced.len());
        (forced[..n].to_vec(), String::new())
    };

    // 每段 active 拼音：seg_forced > top 词拼音(段数匹配) > 该段最高频单字拼音 > 首字母序拼音
    // 同时预计算含模糊扩展的 alts，供候选汉字/左侧栏使用。
    let mut active: Vec<String> = Vec::new();
    let mut seg_alts: Vec<Vec<String>> = Vec::new();
    // 延展音节（跨段借键）集合，按段记录：左栏显示时需保留这些「比本段键数更长」的
    // 主动合并读音（如 er gou 的 "3"+"7" -> er），而普通模糊扩展产生的键数不一致读音
    // （如 en/eng 使 2436 段冒出 cheng）则从同段备选中剔除，避免出现不合理的选项。
    let mut seg_extended: Vec<std::collections::HashSet<String>> = Vec::new();
    for (i, s) in sylls.iter().enumerate() {
        let exact_alts = dict.syll_by_t9.get(s).cloned().unwrap_or_default();
        let mut alts: Vec<String> = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        for es in &exact_alts {
            if seen.insert(es.clone()) {
                alts.push(es.clone());
            }
            if let Some(fuzz) = dict.fuzzy_syll_map.get(es) {
                for f in fuzz {
                    if f != es && seen.insert(f.clone()) {
                        alts.push(f.clone());
                    }
                }
            }
        }
        // 延展音节：把本段数字串与【下一段首 1~2 个数字】拼接，若构成合法音节则补为备选，
        // 让左栏能直接选到「合并读音」。例：er gou 的 37468 切为 3|7468，段0="3" 拼下一段
        // 首键 "7" -> "37"=er，用户点 er 后 set_t9_forced 整串重切成 er|gou，gou 即可选。
        // 否则段0永远只有 "e"，er gou 永远打不出。下一段首键之外的拼接交给重切分处理。
        let mut extended: std::collections::HashSet<String> = std::collections::HashSet::new();
        if i + 1 < sylls.len() {
            let nxt = &sylls[i + 1];
            let max_ext = std::cmp::min(2, nxt.len());
            for el in 1..=max_ext {
                let comb = format!("{}{}", s, &nxt[..el]);
                if let Some(ext_exact) = dict.syll_by_t9.get(comb.as_str()) {
                    for es in ext_exact {
                        extended.insert(es.clone());
                        if seen.insert(es.clone()) {
                            alts.push(es.clone());
                        }
                        if let Some(fuzz) = dict.fuzzy_syll_map.get(es) {
                            for f in fuzz {
                                if f != es && seen.insert(f.clone()) {
                                    alts.push(f.clone());
                                }
                            }
                        }
                    }
                }
            }
        }
        seg_alts.push(alts.clone());
        seg_extended.push(extended);
        // seg_pinyin 仍取精确最高频单字拼音，保持自动分词/顶部拼音串稳定。
        // 丢弃"带空格的多音节读音"：一段只能是一个音节，否则整串分词会被当成一段的
        // 读音显示在左栏（#23，来源是 user_dict 把整串输入挂到单字上）。
        let seg_pinyin = dict
            .char_by_t9
            .get(s)
            .and_then(|cs| cs.first())
            .and_then(|(c, _)| dict.word_to_pinyin.get(c).map(|(p, _)| p.clone()))
            .filter(|p| !p.contains(' '));
        let a = seg_forced
            .get(i)
            .filter(|f| {
                !f.is_empty()
                    && (dict.char_by_syll.contains_key(f.as_str())
                        || dict.syll_to_t9.contains_key(f.as_str()))
            })
            .cloned()
            .or_else(|| {
                // 未锁定段：top 词拼音取未锁定部分。top_pinyin 可能来自 free 段词
                // （长度==free.len()，索引对齐 i-locked_n）或全部段词（长度==
                // sylls.len()，含锁定段拼音，未锁定段直接取 i）
                if i >= locked_n {
                    if top_pinyin.len() == sylls.len() {
                        top_pinyin.get(i).cloned()
                    } else {
                        top_pinyin.get(i - locked_n).cloned()
                    }
                } else {
                    None
                }
            })
            .or_else(|| seg_pinyin)
            .or_else(|| exact_alts.first().cloned())
            .unwrap_or_else(|| s.clone());
        active.push(a);
    }

    // 进行中尾音节的候选首字母（如 pending="4" -> [h, g, i]）。
    // 【哒哒输入法-九键字母偏好】按用户使用频率排序：选 l 多了，按 5 默认先出 l。
    // 同频保持键位原始字母序（sort_by 稳定）；无偏好记录时顺序不变。
    let pending_alts: Vec<String> = if !pending.is_empty() {
        let first = pending.chars().next().unwrap_or('0');
        let base_letters: Vec<String> =
            t9_key_letters(first).iter().map(|s| s.to_string()).collect();
        // pending 可能不止一位（如 "28" 正在打 cuo/cun）：首字母必须来自
        // 真实以该数字前缀开头的音节（28 -> b/c，不能把单音 a 混进来）。
        // 单键 pending 保持原键位字母表，避免改变既有单键选音体验。
        let mut letters = if pending.len() > 1 {
            let valid: std::collections::HashSet<char> = dict
                .syll_by_t9
                .iter()
                .filter(|(k, _)| k.starts_with(&pending))
                .filter_map(|(_, sylls)| sylls.first().and_then(|s| s.chars().next()))
                .collect();
            let filtered: Vec<String> = base_letters
                .iter()
                .filter(|l| {
                    l.chars()
                        .next()
                        .map_or(false, |c| valid.contains(&c))
                })
                .cloned()
                .collect();
            if filtered.is_empty() {
                base_letters
            } else {
                filtered
            }
        } else {
            base_letters
        };
        if let Some(freq) = dict.t9_letter_freq.get(&first) {
            letters.sort_by(|a, b| {
                let fa = freq
                    .get(&a.chars().next().unwrap_or(' '))
                    .copied()
                    .unwrap_or(0);
                let fb = freq
                    .get(&b.chars().next().unwrap_or(' '))
                    .copied()
                    .unwrap_or(0);
                fb.cmp(&fa)
            });
        }
        letters
    } else {
        Vec::new()
    };
    // 顶部拼音串进行中字母：用户已选下一段首字母(pending_forced)则用它，否则取 pending_alts 首个
    let pending_top = if !pending_forced.is_empty() {
        pending_forced.clone()
    } else {
        pending_alts.first().cloned().unwrap_or_default()
    };

    // 同一数字键连续重复检测（如 44444）：该数字串不是任何拼音音节的开头（"44" 没有
    // 前两字母都在 ghi 同键上的音节），prefix_chars 无匹配会清空候选。此时按该键的
    // 默认/已选首字母重复出字（h→或或或、i→一…），与全拼 repeated_syll_candidates
    // 的"连击出字"一致，避免九键下连按同一键候选清空、无法输入。>=2 位且全同才触发。
    let same_key_repeat_count: usize = {
        let pchs: Vec<char> = pending.chars().collect();
        if pchs.len() >= 2 && pchs.iter().all(|&x| x == pchs[0]) {
            pchs.len()
        } else {
            0
        }
    };

    // 候选词按已选拼音重排（存在强制段或已选下一段首字母时）：
    // 让 mi|gao 时 "米糕" 排到最前，或选了 h 时 ni+h* 词靠前，跟随用户选音实时更新候选词匹配。
    // 无强制、无进行中尾音节（全部段已确认）时，也按自动分词 active 做宽松过滤：
    // 去掉同数字串但读音与当前分词完全无关的词（如 326426 自动分词 fa mian 时，
    // "蛋糕/dangao、祷告/daogao、盗号/daohao" 等只是数字串相同，读音毫无关系，
    // 不应出现在候选里）。至少一段匹配（含模糊拼音）的词保留。
    let words = if seg_forced.iter().any(|f| !f.is_empty()) || !pending_forced.is_empty() {
        let pp = if pending_forced.is_empty() {
            None
        } else {
            Some(pending_forced.as_str())
        };
        // 未锁定段对齐：words 是未锁定段的整词（如 锁定 shi|ji 后 2688 → 凹凸=ao tu），
        // 计分必须用未锁定段的 active/seg_forced，否则索引错位会把匹配词全过滤
        // （凹凸 与 段0=shi、段1=ji 比较永远 0 分 → unmatched）。
        // 全部段都锁定（如 fa|mian、ha|ha|ha）时 words 是全部段的整词，
        // 过滤必须用全部段的 active/seg_forced，把同数字串但读音无关的词滤掉。
        // 整句 words 现在始终覆盖全部音节（含锁定前缀），过滤/计分也用全部 active 与 seg_forced，
        // 不再按 locked_n 切片；否则前缀词/整句首音节索引会错位。
        let (r_active, r_forced): (Vec<String>, Vec<String>) = (active.clone(), seg_forced.clone());
        let n_f = r_forced.iter().filter(|f| !f.is_empty()).count();
        rank_words_by_active(words, &r_active, &r_forced, dict, pp, n_f)
    } else if pending.is_empty() && !active.is_empty() {
        rank_words_by_active(words, &active, &active, dict, None, 1)
    } else {
        words
    };
    // 【哒哒输入法-九键修复】锁定【单段】前缀拼音参与整词组合：
    // 用户在左侧栏锁定第一段（如 74926453 选 pi）后，整词候选不能只匹配
    // 剩余段（yang|le -> 养了/忘了，pi 丢失），必须把「锁定段+剩余段」按
    // 全部数字串组合（pi|yang|le -> 皮痒了）置顶。词库按数字串索引，全部
    // 数字串的整词即含 forced 读音的完整词；单独按全部段读音过滤，滤掉
    // 同数字串但读音无关的词（时间图）。
    // 仅锁定单段触发：锁定多段（如 shi|ji）属逐段组词场景，剩余段独立
    // 组词（凹凸）应保持优先，不受此补充影响。
    let need_whole_from_locked =
        locked_n > 0 && !free.is_empty() && (locked_n == 1 || free.len() == 1);
    let words = if need_whole_from_locked {
        let joined_all = sylls.concat();
        let mut sup: Vec<(String, u64)> = Vec::new();
        let mut sup_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut whole_keys_all = vec![joined_all.clone()];
        if let Some(alts) = dict.fuzzy_t9_map.get(&joined_all) {
            whole_keys_all.extend(alts.iter().cloned());
        }
        for key in &whole_keys_all {
            if let Some(list) = dict.word_by_t9.get(key) {
                for (wi, wt) in list.iter().take(20) {
                    let w = &dict.word_pool[*wi as usize];
                    if sup_seen.insert(w.clone()) {
                        sup.push((w.clone(), wt.saturating_add(u64::MAX / 2)));
                    }
                }
            }
        }
        // 跨切分枚举全部数字串：锁定段+剩余段的组合词（744542688 的
        // shi|ji|ao|tu -> 实际凹凸）——未被上面加入时补入
        if let Some((ew, ewt, extras)) = enum_t9_compose(&joined_all, dict) {
            if sup_seen.insert(ew.clone()) {
                sup.push((ew.clone(), ewt.saturating_add(u64::MAX / 2)));
            }
            for (xw, xwt) in extras {
                if xw != ew && sup_seen.insert(xw.clone()) {
                    sup.push((xw, xwt.saturating_add(u64::MAX / 2)));
                }
            }
        }
        // 按全部段读音【严格】过滤：只保留 forced 非空段读音全部匹配的全段词
        // （皮痒了/实际凹凸），滤掉同数字串但读音无关的（时间图、气压你可）。
        // 不回退 unmatched：out 空则返回空，绝不把无关词兜底置顶。
        let mut sup_ranked: Vec<(String, u64)> = Vec::new();
        for (w, wt) in sup {
            let ok = match dict.word_to_pinyin.get(&w) {
                Some((p, _)) => {
                    let sylls_p: Vec<&str> = p.split_whitespace().collect();
                    seg_forced.iter().enumerate().all(|(i, f)| {
                        f.is_empty()
                            || sylls_p
                                .get(i)
                                .map_or(false, |s| syll_equiv(dict, f.as_str(), s))
                    })
                }
                // 无拼音记录（用户词库 T 词等）：按字序近似判断——第 i 个字必须
                // 是 forced[i] 读音的字（气压你可首字"气"非 pi 读音 → 滤掉；
                // 皮痒了首字"皮"是 pi 读音 → 保留）
                None => seg_forced.iter().enumerate().all(|(i, f)| {
                    if f.is_empty() {
                        true
                    } else {
                        let ch = w.chars().nth(i).map(|c| c.to_string()).unwrap_or_default();
                        dict.char_by_syll
                            .get(f)
                            .map_or(false, |cs| cs.iter().any(|(c, _)| c == &ch))
                    }
                }),
            };
            if ok {
                sup_ranked.push((w, wt));
            }
        }
        sup_ranked.sort_by(|a, b| b.1.cmp(&a.1));
        let mut merged = sup_ranked;
        let mut seen: std::collections::HashSet<String> =
            merged.iter().map(|(w, _)| w.clone()).collect();
        for (w, wt) in words {
            if seen.insert(w.clone()) {
                merged.push((w, wt));
            }
        }
        merged
    } else {
        words
    };
    // 【候选服从当前读音 + 去掉异常长/重复项】
    // 1) 手动输入/改拼音(forced)之外，候选整词必须与当前每段 active 拼音一致：
    //    左栏显示 jie bian… 时，lie biao… / jie hua… 这类同数字键但不同读音的词不再混入；
    //    前缀词（街边/街边的）按覆盖到的前几段校验，仍可正常选词。
    // 2) 自学习误存的超长整段「词」长度不可能超过当前音节数，直接剔除。
    let mut words = words;
    let max_candidate_chars = sylls.len().max(1);
    words.retain(|(w, _)| {
        let wl = w.chars().count();
        if wl == 0 || wl > max_candidate_chars {
            return false;
        }
        // 当前受约束 Viterbi 组出的整句正文以路径读音为准：即使词库里同文本挂过
        // 旧读音（如 灯光 改为 风 后），也不能把这条合法整句过滤掉；
        // 但仍必须逐字服从 active 读音，避免自动组句里的同键错读整句（列表的…）漏网。
        if !forced_constraints.is_empty() {
            // 手动改过音（尤其句中某段）：锁定段读音必须精确匹配；未锁定段允许
            // 同九键数字的不同读音，由句级 LM 选最通顺的字词（hou/gou 都可）。
            return text_conforms_segment_constraints(dict, w, &match_sylls, &seg_forced);
        }
        if !composed_str.is_empty() && w == &composed_str {
            return text_chars_conform_active(dict, w, &active);
        }
        // active 已含用户锁定读音（seg_forced 优先）；无论自动还是锁音状态，
        // 候选的每个已覆盖音节都必须与当前读音一致（前缀词只校验其覆盖的前几段）。
        candidate_conforms_active(dict, w, &active)
    });
    // 整句输入时满覆盖候选稳定置前（同优先级保持原词频序），短前缀词/误学半截词
    // 不能再顶在整句前面，避免选完某个拼音后前面已确定的整句被短词顶掉。
    if sylls.len() >= 3 {
        words.sort_by_key(|(w, _)| if w.chars().count() == sylls.len() { 0u8 } else { 1u8 });
    }
    let mut words = unique_chars(words);
    // 首位之后插入候选：长句优先给出首位的 2/3/4/5 字拆分组合（可分段上屏或续打），
    // 不再把整句只改一两个字的近似长句排在前面（用户反馈它们和首位几乎一样长、
    // 把真正有用的词组合全挤掉）。只有 3~5 字短句才保留局部改字纠错。
    if words.len() >= 1 {
        let base = words[0].0.clone();
        let edit_path: &[(String, u64)] = if base == composed_str { &top_path } else { &[] };
        let base_len = base.chars().count();
        let extras = if base_len >= 3 {
            let mut v = split_combo_variants(dict, &base, 12);
            if base_len <= 5 {
                for e in local_edit_variants(dict, &base, &active, edit_path, 4) {
                    if !v.iter().any(|(w, _)| w == &e.0) && e.0 != base {
                        v.push(e);
                    }
                }
            }
            v
        } else {
            local_edit_variants(dict, &base, &active, edit_path, 6)
        };
        if !extras.is_empty() {
            let mut merged: Vec<(String, u64)> = Vec::with_capacity(words.len() + extras.len());
            merged.push(words[0].clone());
            for e in extras {
                if !words.iter().any(|(w, _)| w == &e.0) {
                    merged.push(e);
                }
            }
            for (w, wt) in words.iter().skip(1) {
                // 长句（≥6 字）首位之后只保留 2~5 字拆分/词组与单字，不再把引擎
                // 原始候选池里几乎与首位等长的近似整句排进来（它们正是用户看到的
                // “前几个和首位一样长”的噪声）。
                if base_len >= 6 && w.chars().count() > 5 {
                    continue;
                }
                if !merged.iter().any(|(x, _)| x == w) {
                    merged.push((w.clone(), *wt));
                }
            }
            words = merged;
        }
    }
    
    let chars = if !pending.is_empty() {
        // 进行中尾音节：候选汉字应跟随「已选/默认首字母」，而非四个字母的全局混合。
        // - 用户在左栏选了某字母(pending_forced) -> 用该字母；
        // - 否则用默认首字母(pending_top = 频率最高字母)。
        // 仅当尾音节是单个歧义键(如 "9")时限定到该字母(取该字母开头音节汉字)；
        // 多位尾音节(如 "94")仍用数字串前缀匹配(如 xia)。
        let letter = if pending_forced.is_empty() {
            pending_top.clone()
        } else {
            pending_forced.clone()
        };
        // 【哒哒输入法-九键修复】已完成段（如 5487 的 jiu）单字候选必须保留：
        // 否则尾音节进行中时候选只剩尾音节字（是/啥/时/上/说），前面段的结果
        // （就/酒/久/九）全部丢失。先收集已完成段单字（能取到字的段 = 完整音节段，
        // 未完成尾段如 s 段自然取不到字被跳过），再拼尾音节候选。
        let mut selected: Vec<(String, u64)> = Vec::new();
        let mut active_others: Vec<(String, u64)> = Vec::new();
        let mut rest_others: Vec<(String, u64)> = Vec::new();
        // 【九键·长串规模上限】30+ 键长串（用户实测卡死点）每段都带整张字表，
        // 段数一多候选就膨胀到 600+。段数 ≥8 时每段只保留前 24 个高频字：
        // 长串的真实用法是逐段上屏，段内第 25 位以后翻页成本远高于卡顿成本。
        // 段数 ≥8 或按键总长 ≥20（49 键长串只有 6 段但每段备选极多，同样会膨胀）
        let total_digits: usize =
            sylls.iter().map(|s| s.chars().count()).sum::<usize>() + pending.chars().count();
        let long_input = seg_alts.len() >= 8 || total_digits >= 20;
        let per_seg: usize = if long_input { 24 } else { usize::MAX };
        for (i, alts) in seg_alts.iter().enumerate() {
            // 未完成尾段（该段所有备选都无字可出，如 s/r/q/p）跳过，交给尾音节逻辑
            let complete = alts.iter().any(|a| dict.char_by_syll.contains_key(a.as_str()));
            if !complete {
                continue;
            }
            let forced = seg_forced.get(i).filter(|f| !f.is_empty());
            if let Some(f) = forced {
                if let Some(c) = dict.char_by_syll.get(f.as_str()) {
                    // 【九键·从左到右】锁定段的单字候选必须**按段序分组**
                    // （段0 全部 → 段1 全部 …），不能把各段合并后全局按词频重排
                    // —— 那会抹掉段序。段内仍按词频降序。
                    // 实测 742694 锁定 pian|yi：全局排序使 chars 前 4 变成
                    // 一/以/已/亿（yi 段高频字），用户想先选 pian 段的 便/片
                    // 却要先翻过整段 yi 的字（报「候选仍然有 yi 的候选在前边」）。
                    {
                        let mut grp: Vec<(String, u64)> = c.clone();
                        grp.sort_by(|a, b| {
                            dict.char_rank_weight(&b.0, b.1)
                                .cmp(&dict.char_rank_weight(&a.0, a.1))
                        });
                        grp.truncate(per_seg);
                        selected.extend(grp);
                    }
                }
            } else {
                // 【哒哒输入法-九键修复】同已完成段：未锁定段 active 读音字置顶
                // （5487 已完成段 jiu 先出 就/酒/久）；其余备选读音只保留
                // 与 active 模糊等价 + 延展合并读音的字（模糊不回退），
                // 非模糊同键读音不混入（左栏切音），防候选膨胀卡死。
                let a = active.get(i).cloned().unwrap_or_default();
                if let Some(c) = dict.char_by_syll.get(a.as_str()) {
                    active_others.extend(c.iter().take(per_seg).cloned());
                }
                let fuzzy_eq: std::collections::HashSet<String> = dict
                    .fuzzy_syll_map
                    .get(&a)
                    .map(|f| f.iter().filter(|x| x != &&a).cloned().collect())
                    .unwrap_or_default();
                let ext_set: std::collections::HashSet<String> =
                    seg_extended.get(i).cloned().unwrap_or_default();
                for s in alts {
                    if s == &a {
                        continue;
                    }
                    if fuzzy_eq.contains(s) || ext_set.contains(s) {
                        if let Some(c) = dict.char_by_syll.get(s) {
                            rest_others.extend(c.iter().take(per_seg).cloned());
                        }
                    }
                }
            }
        }
        // 【九键·从左到右】selected 在收集时已**按段序分组**排好（见上方 per-group sort），
        // 此处**不能**再全局按词频排序 —— 那会把段序重新打乱（yi 段的 一/以 会跑到最前）。
        active_others.sort_by(|a, b| {
            dict.char_rank_weight(&b.0, b.1)
                .cmp(&dict.char_rank_weight(&a.0, a.1))
        });
        rest_others.sort_by(|a, b| {
            dict.char_rank_weight(&b.0, b.1)
                .cmp(&dict.char_rank_weight(&a.0, a.1))
        });
        if std::env::var("DADA_T9_DEBUG").is_ok() {
            eprintln!(
                "[t9core] segs={} total_digits={} long={} selected={} active={} rest={}",
                seg_alts.len(), total_digits, long_input, selected.len(), active_others.len(), rest_others.len()
            );
        }
        let mut out = unique_chars(selected);
        let mut seen: std::collections::HashSet<String> =
            out.iter().map(|(c, _)| c.clone()).collect();
        for group in [&active_others, &rest_others] {
            for (c, w) in unique_chars(group.clone()) {
                if seen.insert(c.clone()) {
                    out.push((c, w));
                }
            }
        }
        let mut c = if pending.chars().count() == 1 && !letter.is_empty() {
            prefix_syll_candidates(&letter, dict)
        } else {
            prefix_chars(&pending, dict)
        };
        // 【哒哒输入法-九键卡死修复】pending 无法前缀匹配时（如 998 的 "998" 前缀无
        // 任何音节，split_t9 返回空段+全串 pending），回退用 pending 的【最长合法音节
        // 子串】出候选（"98"=xu → 需虚许续…），保证"乱按长串"时候选永不空——
        // 否则候选全空且删除也不恢复，表现为"到一个阶段后按键失灵"。
        if c.is_empty() && pending.chars().count() >= 2 {
            let pchars: Vec<char> = pending.chars().collect();
            let n = pchars.len();
            'outer: for len in (2..=n).rev() {
                for start in 0..=(n - len) {
                    let sub: String = pchars[start..start + len].iter().collect();
                    if dict.syll_by_t9.contains_key(&sub) {
                        c = prefix_chars(&sub, dict);
                        if !c.is_empty() {
                            break 'outer;
                        }
                    }
                }
            }
        }
        // 英文兜底层：强制/选择的首字母是 u/i/v 且【没有任何拼音候选】时，回显该字母，
        // 允许九键下把 u/i/v 当英文输入（与全拼一致；如选 v 无任何拼音 -> 显示 "v"）。
        if c.is_empty() && !letter.is_empty() && matches!(letter.as_str(), "u" | "i" | "v") {
            c.insert(0, (letter.clone(), u64::MAX));
        }
        // 同键连续重复兜底（如 44444）：prefix_chars 无匹配时，按该键默认/已选首字母
        // 重复生成【重复字】候选（h→或或或、444 同时给 或或），权重取 MAX/4，
        // 与全拼 repeated_syll_candidates 的"连击出字"层级一致。
        if c.is_empty() && same_key_repeat_count >= 2 && !letter.is_empty() {
            if let Some((rc, _)) = prefix_syll_candidates(&letter, dict).into_iter().next() {
                let n = same_key_repeat_count;
                c.push((rc.repeat(n), u64::MAX / 4));
                if n > 2 {
                    c.push((rc.repeat(n - 1), u64::MAX / 4 - 1));
                }
            }
        }
        for (cc, ww) in c {
            if seen.insert(cc.clone()) {
                out.push((cc, ww));
            }
        }
        out
    } else {
        // 已完成段候选汉字：
        // 用户显式选中的音节(seg_forced 非空段)对应汉字优先置顶（如 94264 选 zhang
        // 后先显示 张长章…，而非按全局词频让 xiang 的 想向相… 混到前面）；
        // 其余未选中段的备选音节汉字放在其后，两组均按词频排序。
        // 全部未选(seg_forced 全空)时 selected 为空，等价于旧的全局合并行为。
        let mut selected: Vec<(String, u64)> = Vec::new();
        let mut active_others: Vec<(String, u64)> = Vec::new();
        let mut rest_others: Vec<(String, u64)> = Vec::new();
        // 长串（段数 ≥8）每段只保留前 24 个高频字，理由同上一个分支。
        // 段数 ≥8 或按键总长 ≥20（49 键长串只有 6 段但每段备选极多，同样会膨胀）
        let total_digits: usize =
            sylls.iter().map(|s| s.chars().count()).sum::<usize>() + pending.chars().count();
        let long_input = seg_alts.len() >= 8 || total_digits >= 20;
        let per_seg: usize = if long_input { 24 } else { usize::MAX };
        for (i, alts) in seg_alts.iter().enumerate() {
            let forced = seg_forced.get(i).filter(|f| !f.is_empty());
            if let Some(f) = forced {
                if let Some(c) = dict.char_by_syll.get(f.as_str()) {
                    // 【九键·从左到右】锁定段的单字候选必须**按段序分组**
                    // （段0 全部 → 段1 全部 …），不能把各段合并后全局按词频重排
                    // —— 那会抹掉段序。段内仍按词频降序。
                    // 实测 742694 锁定 pian|yi：全局排序使 chars 前 4 变成
                    // 一/以/已/亿（yi 段高频字），用户想先选 pian 段的 便/片
                    // 却要先翻过整段 yi 的字（报「候选仍然有 yi 的候选在前边」）。
                    {
                        let mut grp: Vec<(String, u64)> = c.clone();
                        grp.sort_by(|a, b| {
                            dict.char_rank_weight(&b.0, b.1)
                                .cmp(&dict.char_rank_weight(&a.0, a.1))
                        });
                        grp.truncate(per_seg);
                        selected.extend(grp);
                    }
                }
            } else {
                // 【哒哒输入法-九键修复】未锁定段候选【当前生效读音 active 置顶】：
                // 打 944 自动分词已是 zhi，候选直接先出 zhi 的字（只/知/直…），
                // 无需再去左栏点 zhi 才出对应结果。
                // 其余备选读音【只保留与 active 模糊等价 或 延展合并读音】的字排后
                // （模糊拼音不回退：模糊 z/zh 时 zhi 段仍出 zi 的字；er gou 的 er 仍可出）。
                // 非模糊的同键读音（如 944 的 zi/chi 与 zhi 无模糊关系）的字【不混入候选】
                // ——它们在左栏可点选切音，混入只会让候选膨胀 1000+ 导致主线程卡死。
                let a = active.get(i).cloned().unwrap_or_default();
                if let Some(c) = dict.char_by_syll.get(a.as_str()) {
                    active_others.extend(c.iter().take(per_seg).cloned());
                }
                let fuzzy_eq: std::collections::HashSet<String> = dict
                    .fuzzy_syll_map
                    .get(&a)
                    .map(|f| f.iter().filter(|x| x != &&a).cloned().collect())
                    .unwrap_or_default();
                let ext_set: std::collections::HashSet<String> =
                    seg_extended.get(i).cloned().unwrap_or_default();
                for s in alts {
                    if s == &a {
                        continue;
                    }
                    if fuzzy_eq.contains(s) || ext_set.contains(s) {
                        if let Some(c) = dict.char_by_syll.get(s) {
                            rest_others.extend(c.iter().take(per_seg).cloned());
                        }
                    }
                }
            }
        }
        // 【九键·从左到右】selected 在收集时已**按段序分组**排好（见上方 per-group sort），
        // 此处**不能**再全局按词频排序 —— 那会把段序重新打乱（yi 段的 一/以 会跑到最前）。
        active_others.sort_by(|a, b| {
            dict.char_rank_weight(&b.0, b.1)
                .cmp(&dict.char_rank_weight(&a.0, a.1))
        });
        rest_others.sort_by(|a, b| {
            dict.char_rank_weight(&b.0, b.1)
                .cmp(&dict.char_rank_weight(&a.0, a.1))
        });
        if std::env::var("DADA_T9_DEBUG").is_ok() {
            eprintln!(
                "[t9core] segs={} total_digits={} long={} selected={} active={} rest={}",
                seg_alts.len(), total_digits, long_input, selected.len(), active_others.len(), rest_others.len()
            );
        }
        let mut out = unique_chars(selected);
        let mut seen: std::collections::HashSet<String> =
            out.iter().map(|(c, _)| c.clone()).collect();
        for group in [&active_others, &rest_others] {
            for (c, w) in unique_chars(group.clone()) {
                if seen.insert(c.clone()) {
                    out.push((c, w));
                }
            }
        }
        out
    };

    // 顶部拼音串：已确认完整音节 + 进行中首字母（不拼裸数字，避免删到 "644" 冒出 "ni 4"）。
    // 同键连续重复（如 44444）时按重复字母显示（"h h h"），让"连击同一键"的输入在
    // 拼音串上可见，而非始终只有一个 "h"。
    let mut comp_parts: Vec<String> = active.clone();
    if !pending_top.is_empty() {
        let repeat_letter = if pending_forced.is_empty() {
            pending_top.clone()
        } else {
            pending_forced.clone()
        };
        if same_key_repeat_count >= 2 && !repeat_letter.is_empty() {
            comp_parts.push(repeat_letter.repeat(same_key_repeat_count));
        } else {
            // 【哒哒输入法-九键卡死修复】pending 是【不可切分死数字】时（如 9987669…
            // 贪心切分无法前进），comp 只显示首字母 'y' 会永远不变 → 用户乱按长串时
            // UI 毫无反馈，表现为"按键失灵"。改为显示 pending 完整数字串，
            // 让每个按键都在拼音串上可见（"y 9987669"），用户知道输入仍在被接收。
            // pending 能正常前缀匹配时仍显示字母（pending_top），保持正常输入体验。
            let pend_prefix_ok = pending.chars().count() == 1
                || !prefix_chars(&pending, dict).is_empty();
            if pend_prefix_ok && pending.chars().count() <= 2 {
                comp_parts.push(pending_top.clone());
            } else {
                comp_parts.push(pending.clone());
            }
        }
    }
    let composition = comp_parts.join(" ");

    // 每段备选拼音：active 排首，其余按【首位单字词频降序】（稳定，供左栏
    // 同一字母数内按使用频率排列）；最后追加进行中尾音节的候选首字母段。
    // 使用 seg_alts（已含模糊扩展），让左侧栏也能选到等价读音。
    let mut syllables: Vec<Vec<String>> = seg_alts
        .iter()
        .enumerate()
        .map(|(i, alts)| {
            let act = active.get(i).cloned().unwrap_or_default();
            let seg_len = sylls[i].chars().count();
            let ext = seg_extended.get(i);
            // 同段备选只保留【键数与本段一致】的读音（精确/同长模糊）与「延展音节」
            // （跨段借键的主动合并读音，键数更长但可正确重切分）。排除 en/eng、c/ch
            // 等模糊规则产生的「键数对不上」读音：如 2436 段不再显示 cheng（需 5 键而
            // 本段只有 4 键，且整串也切不出 cheng），这类选项既不匹配已输入键数，
            // 点了也无法按当前输入正确重切分，纯属噪音。active 为当前生效读音，始终置顶。
            let mut rest: Vec<&String> = alts
                .iter()
                .filter(|a| **a != act)
                .filter(|a| {
                    if ext.map_or(false, |e| e.contains(a.as_str())) {
                        return true;
                    }
                    dict.syll_to_t9
                        .get(a.as_str())
                        .map(|k| k.chars().count() == seg_len)
                        .unwrap_or(true)
                })
                .collect();
            rest.sort_by(|a, b| syll_freq(b, dict).cmp(&syll_freq(a, dict)));
            let mut ordered: Vec<String> = Vec::new();
            if !act.is_empty() {
                ordered.push(act);
            }
            ordered.extend(rest.into_iter().cloned());
            ordered
        })
        .collect();
    if !pending_alts.is_empty() {
        syllables.push(pending_alts.clone());
    }

    // 左侧栏【逐段额外可选读音】：每段 = 短音(覆盖本段前 L 键的合法音节, L<段长) + 单字母(本段每键)。
    // 与 syllables 一一对应（进行中尾音节段为空的占位）。点选后由 JNI 按该读音重切分整串
    // （如 424242 点 "424" 段的 "ha" -> 42|42|42 -> 哈哈哈）。
    let mut seg_starts: Vec<usize> = Vec::with_capacity(free.len());
    {
        let mut acc = 0usize;
        for s in &free {
            seg_starts.push(acc);
            acc += s.chars().count();
        }
    }
    let mut seg_extra: Vec<Vec<(String, usize)>> = Vec::new();
    // 已锁定段：不再提供额外读音（UI 只展示剩余未锁定段的 seg_extra）
    for _ in 0..locked_n {
        seg_extra.push(Vec::new());
    }
    for (i, s) in free.iter().enumerate() {
        let mut extras: Vec<(String, usize)> = Vec::new();
        // 段本身即数字串（split_t9 输出），键长 = 数字串长度
        let seg_len = s.chars().count();
        // 该段同长度备选（短音/单字母不与它们重复展示）
        let same_len: std::collections::HashSet<&str> = dict
            .syll_by_t9
            .get(s)
            .map(|alts| alts.iter().map(|x| x.as_str()).collect())
            .unwrap_or_default();
        let kchars: Vec<char> = s.chars().collect();
        // 短音：前缀 s[0..L] 的合法音节，L 从 seg_len-1 递减到 2
        for l in (2..seg_len).rev() {
            let prefix: String = kchars[..l].iter().collect();
            if let Some(sylls_prefix) = dict.syll_by_t9.get(&prefix) {
                for syl in sylls_prefix {
                    if !same_len.contains(syl.as_str())
                        && !extras.iter().any(|(p, _)| p == syl)
                    {
                        extras.push((syl.clone(), l));
                    }
                }
            }
        }
        // 单字母：只能取【本段第一个键】的字母（key_len=1 会从段首消费 1 个键）。
        // 旧实现把段内每个键的字母都挂到段首：例如段 "42" 里的 a 实际在第二个键，
        // 选中 a 却从第一个键 4 开始重切分，右侧再切出一个 a，拼音变成 "a a"
        // （用户输入“软肋啊”时末尾 5342 被切成 53|42，再点 a 就出现双 a）。
        // 后续键的字母会由正常切分/跨段长音节覆盖，不应作为本段单字母选项。
        if let Some(&k) = kchars.first() {
            let mut letters: Vec<&str> = t9_key_letters(k).to_vec();
            // 【哒哒输入法-九键字母偏好】同键字母按用户使用频率降序（选 l 多 →
            // l 排前）；同频保持键位原始字母序（稳定）。
            if let Some(freq) = dict.t9_letter_freq.get(&k) {
                letters.sort_by(|a, b| {
                    let fa = freq
                        .get(&a.chars().next().unwrap_or(' '))
                        .copied()
                        .unwrap_or(0);
                    let fb = freq
                        .get(&b.chars().next().unwrap_or(' '))
                        .copied()
                        .unwrap_or(0);
                    fb.cmp(&fa)
                });
            }
            for letter in letters {
                if !same_len.contains(letter)
                    && !extras.iter().any(|(p, _)| p == letter)
                {
                    extras.push((letter.to_string(), 1));
                }
            }
        }
        // 跨段长音节（手动分词）：向【下一个已确认段】借 1..=next_len 个键，
        // 形成比本段更长的合法音节（如本段 "h"(4) + 下段 "ao"(26) -> "hao"(426)）。
        // 选中后由 `t9_select_seg_option` 整串重切分。限制只借相邻一段，避免跨太远。
        let next_len = free.get(i + 1).map_or(0, |n| n.chars().count());
        let max_l = std::cmp::min(6, seg_len + next_len);
        for l in (seg_len + 1)..=max_l {
            let sub = &joined[seg_starts[i]..seg_starts[i] + l];
            if let Some(long_sylls) = dict.syll_by_t9.get(sub) {
                // 尾缀必须能完整重切分（否则该选项是死选项，跳过）
                let right = &joined[seg_starts[i] + l..];
                let (_, rpend) = split_t9(right, dict);
                if !right.is_empty() && !rpend.is_empty() {
                    continue;
                }
                for syl in long_sylls {
                    if !extras.iter().any(|(p, _)| p == syl) {
                        extras.push((syl.clone(), l));
                    }
                }
            }
        }
        // 左侧栏选项按【覆盖键数从多到少】排列，让 3/4 字母的长音节优先露出，
        // 短音与单字母排在后面，符合“数量从多到少往下排”的直觉。
        extras.sort_by(|a, b| b.1.cmp(&a.1));
        seg_extra.push(extras);
    }
    // 进行中尾音节段：无额外读音（其候选首字母已在 syllables 末段）
    if !pending_alts.is_empty() {
        seg_extra.push(Vec::new());
    }

    T9Result {
        composition,
        words,
        chars,
        syllables,
        pending_alts,
        seg_extra,
    }
}

/// 九键自动切分解码（forced 全空 = 纯自动）。
///
/// 标准九键行为：用户连续按数字（如 64426），自动切分 ni+hao，
/// 直接给出整词候选"你好"与单字候选，无需逐音节手动确认拼音。
pub fn decode_t9(digits: &str, dict: &Dict) -> T9Result {
    decode_t9_forced(digits, &[], dict)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::user_dict::UserDict;
    use std::path::Path;

    fn load_dict() -> Dict {
        let dir = Path::new("dadaime/dadaime-sdk/src/main/assets/decoder");
        Dict::from_rime_dict_dir(dir)
    }

    // 保留优化前的复制、排序、去重路径，仅供同词库逐项对照和计时。
    fn prefix_owned_reference(prefix: &str, dict: &Dict) -> Vec<(String, u64)> {
        if prefix.is_empty() {
            return Vec::new();
        }
        let (mut direct, mut fuzzy) = (Vec::new(), Vec::new());
        for (k, chars) in &dict.char_by_syll {
            if k.starts_with(prefix) {
                direct.extend(chars.iter().cloned());
                if let Some(ws) = dict.word_by_pinyin.get(k) {
                    for &(wi, w) in ws {
                        if w >= 1_000_000_000 {
                            direct.push(dict.word_at(wi, w));
                        }
                    }
                }
            } else if !dict.fuzzy_syll_map.is_empty()
                && dict.fuzzy_syll_map.get(k).is_some_and(|alts| alts.iter().any(|a| a.starts_with(prefix)))
            {
                fuzzy.extend(chars.iter().cloned());
            }
        }
        let cmp = |a: &(String, u64), b: &(String, u64)| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0));
        direct.sort_by(cmp);
        let mut out = unique_chars(direct);
        fuzzy.sort_by(cmp);
        out.extend(unique_chars(fuzzy));
        out
    }

    #[test]
    fn prefix_group_order_and_weights() {
        let mut d = Dict::default();
        for (syll, c, w) in [("na", "那", 2), ("nan", "那", 3), ("na", "拿", 3), ("la", "那", 8)] {
            d.char_by_syll.entry(syll.into()).or_default().push((c.into(), w));
        }
        d.fuzzy_syll_map.insert("la".into(), vec!["na".into()]);
        d.word_pool = vec!["拿".into(), "过滤".into()];
        d.word_by_pinyin.insert("na".into(), vec![(0, 1_000_000_000), (1, 999_999_999)]);
        for prefix in ["", "n", "na", "nan", "l", "z"] {
            assert_eq!(prefix_syll_candidates(prefix, &d), prefix_owned_reference(prefix, &d), "{prefix}");
        }
        assert_eq!(prefix_syll_candidates("n", &d), [("拿".into(), 1_000_000_000), ("那".into(), 3), ("那".into(), 8)]);
    }

    #[test]
    #[ignore = "只读仓库词库的 release 微基准"]
    fn bench_prefix_candidates() {
        use std::{collections::BTreeSet, hint::black_box, time::Instant};
        let mut d = load_dict();
        let prefixes: BTreeSet<String> = d.char_by_syll.keys().flat_map(|s| {
            s.char_indices().map(move |(i, ch)| s[..i + ch.len_utf8()].to_owned())
        }).collect();
        let keys = ["h", "zh", "sh", "n", "l", "xia", "zho", "q", "ha", "ni"];
        assert!(!d.char_by_syll.is_empty());
        for fuzzy in [false, true] {
            if fuzzy { d.apply_fuzzy(&FuzzyConfig::all()); }
            for p in &prefixes {
                assert_eq!(prefix_syll_candidates(p, &d), prefix_owned_reference(p, &d), "{p}");
            }
            let time = |f: fn(&str, &Dict) -> Vec<(String, u64)>| {
                let start = Instant::now();
                for _ in 0..50 {
                    for p in keys { black_box(f(black_box(p), &d)); }
                }
                start.elapsed().as_secs_f64() * 1e6 / (50 * keys.len()) as f64
            };
            let (mut old, mut new) = (Vec::new(), Vec::new());
            for round in 0..9 {
                if round % 2 == 0 { old.push(time(prefix_owned_reference)); }
                new.push(time(prefix_syll_candidates));
                if round % 2 == 1 { old.push(time(prefix_owned_reference)); }
            }
            old.sort_by(f64::total_cmp);
            new.sort_by(f64::total_cmp);
            eprintln!("fuzzy={fuzzy} prefixes={} us/query old={:.2} new={:.2}", prefixes.len(), old[4], new[4]);
        }
    }

    /// 自定义短语：`custom_phrases.dict.yaml` 中 `hz -> 好的` 必须随引擎加载，
    /// 输入 hz 时速记码置顶；合法拼音编码（nihao）同时进入整词层与九键整词索引。
    #[test]
    fn test_custom_phrases_surface() {
        let src = Path::new("dadaime/dadaime-sdk/src/main/assets/decoder");
        let tmp = std::env::temp_dir().join("dada_custom_phrase_test");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        // 【2026-11-17】8105/base（GPL 对照源）已从仓库彻底删除，改为复用上线自研
        // core.dict（DADADICT 自有格式）与英文表；自定义短语本身与核心词表内容无关，
        // 只需保证目录里有可加载的核心词库。
        std::fs::copy(src.join("core.dict"), tmp.join("core.dict")).unwrap();
        std::fs::write(
            tmp.join("custom_phrases.dict.yaml"),
            "---\nname: custom_phrases\nversion: \"1.0\"\nsort: by_weight\nuse_preset_vocabulary: false\n...\nhz\t好的\t100\nnihao\t你好呀\t100\n",
        )
        .unwrap();
        let dict = Dict::from_rime_dict_dir(&tmp);
        let _ = std::fs::remove_dir_all(&tmp);
        // 非拼音速记码：全拼精确命中置顶（hz -> 好的）
        let r = decode_pinyin("hz", &dict);
        let top: Vec<String> = r.candidates.iter().take(6).map(|(w, _)| w.clone()).collect();
        assert_eq!(top[0], "好的", "hz 首候选应为 好的: {:?}", top);
        // 合法拼音编码：全拼整词层命中（nihao -> 你好呀）
        let r2 = decode_pinyin("nihao", &dict);
        let top2: Vec<String> = r2.candidates.iter().take(8).map(|(w, _)| w.clone()).collect();
        assert!(
            top2.iter().position(|w| w == "你好呀").map_or(false, |i| i <= 2),
            "nihao 应含自定义短语 你好呀 且靠前: {:?}",
            top2
        );
        // 九键整词索引：nihao -> 64426
        let t9 = decode_t9("64426", &dict);
        assert!(
            t9.words.iter().any(|(w, _)| w == "你好呀"),
            "九键 64426 应含自定义短语 你好呀: {:?}",
            t9.words
        );
    }

    /// emoji/颜文字：输入 haha 时候选应含 😂（整词层之后、单字之前）；
    /// 前缀命中 hahaha 也应出表情；短键 ai 精确命中出 ❤️ 但不污染 aixue。
    #[test]
    fn test_emoji_surface() {
        let dict = load_dict();
        // 精确命中 haha -> 😂 在候选前部
        let r = decode_pinyin("haha", &dict);
        let top: Vec<String> = r.candidates.iter().take(10).map(|(w, _)| w.clone()).collect();
        assert!(
            top.contains(&"😂".to_string()),
            "haha 候选应含 😂: {:?}",
            top
        );
        // emoji 从第 5 位（index 4）开始排序，不挤占高频候选首位
        assert!(
            top.iter().position(|w| w == "😂").unwrap_or(99) <= 4,
            "😂 应靠前（第 5 位 index 4 起）: {:?}",
            top
        );
        // 前缀命中：hahaha 也出表情
        let r3 = decode_pinyin("hahaha", &dict);
        assert!(
            r3.candidates.iter().any(|(w, _)| w == "😂"),
            "hahaha 候选应含 😂: {:?}",
            &r3.candidates.iter().take(10).collect::<Vec<_>>()
        );
        // 短键精确命中：ai -> ❤️
        let r2 = decode_pinyin("ai", &dict);
        assert!(
            r2.candidates.iter().any(|(w, _)| w == "❤️"),
            "ai 候选应含 ❤️: {:?}",
            &r2.candidates.iter().take(10).collect::<Vec<_>>()
        );
        // 短键不前缀污染：aixue 不应触发 ai 的表情
        let r4 = decode_pinyin("aixue", &dict);
        assert!(
            !r4.candidates.iter().any(|(w, _)| w == "❤️"),
            "aixue 不应触发 ai 表情: {:?}",
            &r4.candidates.iter().take(10).collect::<Vec<_>>()
        );
    }

    /// 回归：部分输入的历史自学习（旧版记在不完整键 "wuh"→芜湖）必须能顶上来——
    /// 前缀路径直接按原始部分输入查 word_by_pinyin，否则反复选"芜湖"永远顶不掉"呜呼"。
    #[test]
    fn test_partial_input_user_word_surfaces() {
        let mut dict = load_dict();
        let mut ud = UserDict::new();
        // 旧版记录：键是不完整拼音 "wuh"
        ud.pinyin.entry("wuh".to_string()).or_default().insert("芜湖".to_string(), 12);
        ud.apply_to(&mut dict);
        let r = decode_pinyin("wuh", &dict);
        let top: Vec<String> = r.candidates.iter().take(8).map(|(w, _)| w.clone()).collect();
        assert!(
            top.iter().any(|w| w == "芜湖"),
            "wuh 前缀候选应含用户词 芜湖: {:?}",
            top
        );
        assert!(
            top.iter().position(|w| w == "芜湖").unwrap() <= 2,
            "芜湖 应靠前（用户 12 次选择顶掉静态呜呼）: {:?}",
            top
        );
    }

    /// 回归：单键部分输入的自学习（旧版记在不完整键 "s"→是）加载时必须迁移到完整音节
    /// "shi"，使前缀匹配把"是"顶到首位（否则 38 次选择全部被丢弃）。
    #[test]
    fn test_single_key_user_char_migrates() {
        let mut dict = load_dict();
        let mut ud = UserDict::new();
        ud.pinyin.entry("s".to_string()).or_default().insert("是".to_string(), 38);
        ud.apply_to(&mut dict);
        // 迁移到完整音节 shi 并抬高权重
        let shi = dict.char_by_syll.get("shi").unwrap();
        assert_eq!(shi[0].0, "是", "shi 首位应是用户高频 是: {:?}", &shi[..5]);
        // 前缀路径：输入 s 时"是"必须首位
        let r = decode_pinyin("s", &dict);
        let first = r.candidates.first().map(|(w, _)| w.as_str()).unwrap_or("");
        assert_eq!(first, "是", "s 首候选应为 是: {:?}",
            &r.candidates.iter().take(6).collect::<Vec<_>>());
    }

    /// 回归：安卓九键【逐字组词】后必须把整词记到整串数字键上（如 243698334→陈宇飞），
    /// 否则再次输入同串时永远只有单字候选、组不出词句。Kotlin 侧 `commitT9WordSession`
    /// 的等价落点就是 `record_user_choice(mode=1, 整串, 整词)`，即 user_dict.t9 的
    /// (整串数字键, 整词) 记录 + apply_t9 写入 word_by_t9，decode_t9 读整串键置顶。
    #[test]
    fn test_t9_whole_word_user_dict_surfaces() {
        let mut dict = load_dict();
        // 整串 243698334 = chen yu fei；初始词表通常没有整词 陈宇飞
        let before = decode_t9("243698334", &dict);
        let before_top: Vec<String> = before.words.iter().take(8).map(|(w, _)| w.clone()).collect();
        assert!(
            !before_top.iter().any(|w| w == "陈宇飞"),
            "初始整串不应有 陈宇飞: {:?}",
            before_top
        );
        // 模拟逐字组词结束后把整词记到整串数字键（count=1 已足够压过静态词频）
        let mut ud = UserDict::new();
        ud.record(1, "243698334", "陈宇飞", "");
        ud.apply_to(&mut dict);
        let r = decode_t9("243698334", &dict);
        let top: Vec<String> = r.words.iter().take(8).map(|(w, _)| w.clone()).collect();
        assert!(
            top.iter().any(|w| w == "陈宇飞"),
            "记录整词后 243698334 应含 陈宇飞: {:?}",
            top
        );
        assert_eq!(top[0], "陈宇飞", "整词应置顶: {:?}", top);
    }

    /// 回归：九键【单键/前缀候选】必须吃到单字自学习权重。
    /// 打 4 选 h 选「哈」多次后，哈 应顶掉 或/会/和 等 h 开头静态高频字——
    /// 旧实现在 apply_t9 只把权重写到 word_by_t9/char_by_t9，而单键候选走
    /// prefix_syll_candidates（读 char_by_syll），两路不联通导致排名永不上升。
    #[test]
    fn test_t9_single_key_user_ha_rises() {
        let mut dict = load_dict();
        // 记录前：哈 不应已在 h 开头单键候选首位（通常 或/会/和 更高频）
        let before = decode_t9("4", &dict);
        let before_top: Vec<String> = before.chars.iter().take(10).map(|(c, _)| c.clone()).collect();
        // 模拟用户在九键单键 4 下反复选择 哈（recordUserChoice key=pendingDigits="4"）
        let mut ud = UserDict::new();
        for _ in 0..5 {
            ud.record(1, "4", "哈", "");
        }
        ud.apply_to(&mut dict);
        let r = decode_t9("4", &dict);
        let top: Vec<String> = r.chars.iter().take(10).map(|(c, _)| c.clone()).collect();
        assert_eq!(
            top.first().map(|s| s.as_str()),
            Some("哈"),
            "打 4 反复选哈后 哈 应置顶 h 开头候选: {:?}（记录前: {:?}）",
            top, before_top
        );
        assert!(top.iter().any(|c| c == "哈"), "候选应含 哈: {:?}", top);
    }

    /// 回归：纯首字母输入（"wh"）不能打不出字——必须能首字母简拼出整词
    /// （如 芜湖/呜呼/武汉 等 w+h 开头的词），而非只剩原样回显 "wh"。
    #[test]
    fn test_first_letter_initials_matching() {
        let dict = load_dict();
        let r = decode_pinyin("wh", &dict);
        let top: Vec<String> = r.candidates.iter().take(20).map(|(w, _)| w.clone()).collect();
        // 至少有一个 2 字以上、音节首字母为 w+h 的整词
        let has_word = top.iter().any(|w| {
            w.chars().count() >= 2
                && (w.contains("芜") || w.contains("武") || w.contains("呜")
                    || w.contains("无") || w.contains("五"))
        });
        assert!(has_word, "wh 应简拼出 w+h 整词: {:?}", top);
        assert!(
            !(top.len() == 1 && top[0] == "wh"),
            "wh 不应只剩原样回显: {:?}",
            top
        );
    }

    /// 回归：首字母简拼对"打不出字"的输入也能给出至少一个候选，且组合爆炸输入安全退出。
    #[test]
    fn test_initials_fallback_nonempty_and_safe() {
        let dict = load_dict();
        for inp in ["wh", "nh", "wsh"] {
            let r = decode_pinyin(inp, &dict);
            assert!(
                !r.candidates.is_empty(),
                "{} 首字母简拼应非空",
                inp
            );
        }
        // 组合爆炸（wwwwww：w 桶 ~10 音节 ^6 远超上限）应安全退回原样回显而非卡死
        let r = decode_pinyin("wwwwww", &dict);
        assert!(!r.candidates.is_empty(), "wwwwww 候选应非空");
    }

    /// 回归：单个字母的尾部残键（wom / nih）表示"下一音节还没打完"，
    /// 候选必须是：已解析音节的首位字 + 该字母开头的下一音节预测字（第 2~4 位），
    /// 且**不得**出现 "我呣" 这类拿 1 字母残键硬拼出来的假整词。
    #[test]
    fn test_single_letter_remainder_predicts_next_syllable() {
        let dict = load_dict();
        let r = decode_pinyin("wom", &dict);
        let texts: Vec<String> = r.candidates.iter().map(|(w, _)| w.clone()).collect();
        // wom = wo + 残键 m：整词层应能拼出 我们（wo men 的前缀），退一步至少是 我
        assert!(
            matches!(texts.first().map(|s| s.as_str()), Some("我们") | Some("我")),
            "wom 首位应为 我们/我: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t == "我们"),
            "wom 应给出整词 我们: {texts:?}"
        );
        let prefix_m = prefix_syll_candidates("m", &dict);
        let pred_ok = texts
            .iter()
            .skip(1)
            .take(3)
            .any(|t| prefix_m.iter().any(|(c, _)| c == t));
        assert!(
            pred_ok,
            "wom 第 2~4 位应含 m 键预测字（{:?} 中任一）: {:?}",
            prefix_m.iter().take(5).collect::<Vec<_>>(),
            &texts[..texts.len().min(6)]
        );
        assert!(
            !texts.iter().any(|t| t.contains('呣')),
            "wom 不应出现 我呣 这类 1 字母残键硬拼的假整词: {texts:?}"
        );
        // 同理 nih（ni + 残键 h）：第 2~4 位也要给出 h 键预测字
        let r2 = decode_pinyin("nih", &dict);
        let t2: Vec<String> = r2.candidates.iter().map(|(w, _)| w.clone()).collect();
        let prefix_h = prefix_syll_candidates("h", &dict);
        assert!(
            t2.iter()
                .skip(1)
                .take(3)
                .any(|t| prefix_h.iter().any(|(c, _)| c == t)),
            "nih 第 2~4 位应含 h 键预测字: {:?}",
            &t2[..t2.len().min(6)]
        );
    }

    /// 回归：纯首字母简拼必须能出整词，而不是"逐字母取首位单字"的伪整词。
    ///
    /// `nzbc`（你真不错）在旧实现里因为「每字母枚举音节 → 组合数 20⁴ 撞上 4096
    /// 上限」整条简拼路径被放弃，首位是 `能走保持` 这种拼接垃圾；v320 用加载期
    /// 首字母索引后，`O(1)` 直接命中常用整词。`wsm`（为什么）同理。
    #[test]
    fn test_initials_index_surfaces_phrase() {
        let dict = load_dict();
        for (input, want) in [("nzbc", "你真不错"), ("wsm", "为什么")] {
            let r = decode_pinyin(input, &dict);
            let first = r.candidates.first().map(|(w, _)| w.as_str()).unwrap_or("");
            assert_eq!(first, want, "{input} 首位应为 {want}");
            let texts: Vec<&str> = r.candidates.iter().map(|(w, _)| w.as_str()).collect();
            assert!(
                texts.iter().filter(|t| **t == want).count() <= 1,
                "{input} 候选里 {want} 不应重复: {texts:?}"
            );
        }
    }

    /// 回归：hahhhhhhhh（ha 后跟一串 h）应生成重复字候选 哈哈哈哈哈…，
    /// 而不是只剩 哈哈/哈 单音节候选；单键与正常前缀不应误触发。
    #[test]
    fn test_repeated_trailing_initial_candidates() {
        let dict = load_dict();
        let r = decode_pinyin("hahhhhhhhh", &dict);
        let top: Vec<String> = r.candidates.iter().take(12).map(|(w, _)| w.clone()).collect();
        assert!(
            top.iter().any(|w| w.chars().count() >= 4 && w.chars().all(|c| c == '哈')),
            "hahhhhhhhh 应含 哈 重复候选（如 哈哈哈哈哈）: {:?}",
            top
        );
        // 单键不应误触发（sylls 为空）
        let r1 = decode_pinyin("l", &dict);
        assert!(
            r1.candidates.iter().all(|(w, _)| w.chars().count() == 1 || *w == "l"),
            "单键 l 不应出现多字重复候选: {:?}",
            &r1.candidates.iter().take(6).collect::<Vec<_>>()
        );
        // 尾部单字母（正常续打前缀，如 haha + h）不应触发重复展开
        let r2 = decode_pinyin("hahah", &dict);
        assert!(
            !r2.candidates
                .iter()
                .any(|(w, _)| w.chars().count() >= 4 && w.chars().all(|c| c == '哈')),
            "hahah 尾部单 h 不应触发重复展开: {:?}",
            &r2.candidates.iter().take(6).collect::<Vec<_>>()
        );
        // 纯单声母重复输入（如 "hhhh"）：直接出该首字母的首位单字组合（h→和→和和和…），
        // 不再只剩原样回显；w→我→我我我。
        // 【2026-11-17】期望字不再写死：'或'(huo) 是旧 GPL 词库下 h 键首位，自研 core.dict
        // 里 h 键首位是「和」。改为**按词库真实首位单字**推导，测的仍是"重复展开"机制。
        let h_char = decode_pinyin("h", &dict)
            .candidates
            .first()
            .and_then(|(w, _)| w.chars().next())
            .unwrap_or('和');
        let w_char = decode_pinyin("w", &dict)
            .candidates
            .first()
            .and_then(|(w, _)| w.chars().next())
            .unwrap_or('我');
        let s_char = decode_pinyin("s", &dict)
            .candidates
            .first()
            .and_then(|(w, _)| w.chars().next())
            .unwrap_or('是');
        for (inp, ch) in [("hhhhh", h_char), ("wwwww", w_char), ("ssss", s_char)] {
            let r = decode_pinyin(inp, &dict);
            assert!(
                r.candidates
                    .iter()
                    .any(|(w, _)| w.chars().count() >= 3 && w.chars().all(|c| c == ch)),
                "{} 应含 {} 重复候选: {:?}",
                inp,
                ch,
                &r.candidates.iter().take(6).collect::<Vec<_>>()
            );
        }
        // 纯单声母重复输入不应误触发单键（len 1）与双键（len 2，已有 呵呵/哈哈 简拼词）
        for inp in ["h", "hh"] {
            let r = decode_pinyin(inp, &dict);
            assert!(
                r.candidates
                    .iter()
                    .all(|(w, _)| w.chars().count() <= 2 || !w.chars().all(|c| c == h_char)),
                "{} 不应含 长重复候选: {:?}",
                inp,
                &r.candidates.iter().take(6).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn test_wuhuqifei_staged_candidates() {
        let dict = load_dict();
        // 两层候选模型：wuhuqifei 完整分词 wu|hu|qi|fei ——
        // ① 整句层：匹配这段输入能组成的词句"呜呼起飞"置顶，再给连续音节子串词
        //    （起飞/呼气/岂非/呜呼…）；
        // ② 分词层：按音节顺序给每段单字候选（无/物/五… 呼/忽/胡… 起/气/器…
        //    飞/非…），允许用户对每个分词单独选择（选中不立即上屏，留在组字区续打）。
        let r = decode_pinyin("wuhuqifei", &dict);
        // 【2026-11-17】整串组词结果由词库决定：自研 core.dict 组出的是「芜湖起飞」
        // （网络热词，词典里有 芜湖/起飞），旧 GPL 词库组的是同音的「呜呼起飞」。
        // 两者都是合法整串组词，测试只要求"整串组词置顶"这一层级成立。
        let composed = r.composition.clone();
        assert!(
            composed == "芜湖起飞" || composed == "呜呼起飞",
            "composition={composed:?}"
        );
        // 整句层：整串组词置顶
        let first = r.candidates.first().map(|(w, _)| w.as_str()).unwrap_or("");
        assert_eq!(first, composed.as_str(), "wuhuqifei 首候选应为整串组词: {:?}",
            &r.candidates.iter().take(5).collect::<Vec<_>>());
        assert!(
            r.candidates.iter().any(|(w, _)| w == "起飞" || w == "呜呼" || w == "呼气"),
            "wuhuqifei 应含连续音节子串词: {:?}",
            &r.candidates.iter().take(12).collect::<Vec<_>>()
        );
        // 分词层：首音节候选
        assert!(
            r.candidates.iter().any(|(w, _)| w == "无" || w == "五" || w == "物"),
            "wuhuqifei 应含首音节 wu 候选: {:?}",
            &r.candidates.iter().take(20).collect::<Vec<_>>()
        );
        // 分词层：后段音节单字【v55 乱序修复后不再出现】——旧版允许跳选末尾音节
        // 单字（zhidaoma 选「吗」→ tail(3)="" → 跳过 zhi dao 只上屏吗 → "你吗知道"
        // 乱序）。分阶段选择改为从头往后：选首音节字 → 剩余续打 → 再选下一字。
        assert!(
            !r.candidates.iter().take(60).any(|(w, _)| w == "起" || w == "气"),
            "wuhuqifei 不应含后段音节 qi 单字候选（防跳选乱序）: {:?}",
            &r.candidates.iter().take(60).collect::<Vec<_>>()
        );
        assert!(
            r.candidates.iter().any(|(w, _)| w == "起飞"),
            "wuhuqifei 后段应以子串词「起飞」形式提供（整词层）"
        );
    }

    #[test]
    fn test_full_pinyin_nihao() {
        let dict = load_dict();
        let r = decode_pinyin("nihao", &dict);
        // 两层候选模型：nihao 完整分词 ni|hao，整词 你好 置顶（匹配输入能组成的词句），
        // 且逐音节候选 你/尼/泥… 好/号/毫… 都在列，允许对每个分词单独选择。
        assert_eq!(r.composition, "你好", "composition={:?}", r.composition);
        let first = r.candidates.first().map(|(w, _)| w.as_str()).unwrap_or("");
        assert_eq!(first, "你好", "nihao 首候选应为整词: {:?}",
            &r.candidates.iter().take(5).collect::<Vec<_>>());
        assert!(
            r.candidates.iter().any(|(w, _)| w == "你" || w == "尼" || w == "泥"),
            "nihao 应含首音节 ni 候选: {:?}",
            &r.candidates.iter().take(10).collect::<Vec<_>>()
        );
        // 【v55 乱序修复】后段音节 hao 的单字「好」不再直接出现在初始候选（防跳选乱序，
        // 同 wuhuqifei）。分阶段选择改为从头往后：选「你」→ 剩余 hao 续打 → 出「好」。
        assert!(
            !r.candidates.iter().take(40).any(|(w, _)| w == "好" || w == "号"),
            "nihao 不应含后段音节 hao 单字候选（防跳选乱序）: {:?}",
            &r.candidates.iter().take(40).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_pinyin_prefix() {
        let dict = load_dict();
        // 不完整拼音 "n" 必须前缀匹配到以 n 开头的音节汉字（你/您/能/呢…）
        let r = decode_pinyin("n", &dict);
        assert!(
            r.candidates.iter().any(|(w, _)| w == "你" || w == "您" || w == "能" || w == "呢"),
            "n candidates={:?}",
            r.candidates
        );
        // 进行中拼音 "nih"：保留 "ni" 的汉字 + 以 "h" 开头的音节汉字
        let r2 = decode_pinyin("nih", &dict);
        assert!(!r2.candidates.is_empty(), "nih candidates empty: {:?}", r2.candidates);
        // 完整拼音 "nihao"：整词 你好 置顶 + 逐音节候选都在列
        let r3 = decode_pinyin("nihao", &dict);
        assert!(
            r3.candidates.iter().any(|(w, _)| w == "你" || w == "尼" || w == "泥"),
            "nihao candidates={:?}",
            &r3.candidates.iter().take(10).collect::<Vec<_>>()
        );
        assert_eq!(
            r3.candidates.first().map(|(w, _)| w.as_str()),
            Some("你好"),
            "nihao 首候选应为整词 你好: {:?}",
            &r3.candidates.iter().take(5).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_t9_sequential() {
        let dict = load_dict();
        let mut st = T9State::new();
        // 输入 6,4 -> 候选含 ni, mi
        st.input_digit('6', &dict);
        let c2 = st.input_digit('4', &dict);
        assert!(
            c2.contains(&"ni".to_string()) && c2.contains(&"mi".to_string()),
            "c2={:?}",
            c2
        );
        // 确认 ni
        st.select_syllable("ni");
        assert_eq!(st.pending, "");
        // 输入 4,2,6 -> 候选含 gao, hao
        st.input_digit('4', &dict);
        st.input_digit('2', &dict);
        let c3 = st.input_digit('6', &dict);
        assert!(
            c3.contains(&"gao".to_string()) && c3.contains(&"hao".to_string()),
            "c3={:?}",
            c3
        );
        st.select_syllable("hao");
        // 已确认 T9 = 64426 -> 整词候选含 你好
        assert_eq!(st.committed_t9(), "64426");
        let words = st.word_candidates(&dict);
        assert!(
            words.iter().any(|(w, _)| w == "你好"),
            "words={:?}",
            words
        );
    }

    #[test]
    fn test_decode_t9() {
        let dict = load_dict();
        // 64426 -> 自动切分 [64,426] -> 整词候选含"你好"，顶部拼音串应为 "ni hao"（按 top 词反推，非字母序 mi gao）
        let r = decode_t9("64426", &dict);
        assert_eq!(r.syllables.len(), 2, "syllables={:?}", r.syllables);
        assert!(
            r.words.iter().any(|(w, _)| w == "你好"),
            "words={:?}",
            r.words
        );
        assert_eq!(r.composition, "ni hao", "composition={:?}", r.composition);
        // 单音节中间态 64 -> 切分 [64]，单字候选非空（你/泥/米/密...），拼音应为 "ni"
        let r2 = decode_t9("64", &dict);
        assert_eq!(r2.syllables.len(), 1);
        assert!(!r2.chars.is_empty(), "chars empty for 64: {:?}", r2.chars);
        assert_eq!(r2.composition, "ni", "composition={:?}", r2.composition);
        // 94264 -> 单音节切分（DP 正确处理以非独立音节开头）。
        // 注意：94264 是 zhang/xiang 同数字串歧义（x/z 同在 9 键、i/h 同在 4 键），
        // active 取词频最高单字拼音，候选非空即可，歧义由左侧栏点击修正。
        let r3 = decode_t9("94264", &dict);
        assert_eq!(r3.syllables.len(), 1);
        assert!(!r3.chars.is_empty(), "chars empty for 94264: {:?}", r3.chars);
        // 歧义修正：强制第一段为 mi -> 顶部拼音变 "mi hao"
        let r4 = decode_t9_forced("64426", &["mi".to_string(), String::new()], &dict);
        assert_eq!(r4.composition, "mi hao", "composition={:?}", r4.composition);
    }

    #[test]
    fn test_t9_famian_filters_unrelated_same_digits() {
        let dict = load_dict();
        // 用户场景：部署词库中 发面 高频，326426 自动分词为 fa|mian。
        // 用强制 [fa, mian] 模拟该分词：候选必须与 fa mian 读音相关：
        // - 发面(fa mian) 两段都命中 -> 保留且排首；
        // - 蛋糕(dan gao)/档案(dang an)/反感(fan gan)/祷告(dao gao)/盗号(dao hao)
        //   只是数字串同为 326426，读音与 fa mian 毫无匹配 -> 必须滤除；
        // - 方面(fang mian) 第 2 段 mian 精确命中 -> 视为模糊拼音结果保留。
        let r = decode_t9_forced("326426", &["fa".to_string(), "mian".to_string()], &dict);
        assert!(
            r.words.iter().any(|(w, _)| w == "发面"),
            "发面 应在 fa|mian 候选中: {:?}",
            r.words
        );
        for bad in ["蛋糕", "档案", "反感", "祷告", "盗号"] {
            assert!(
                !r.words.iter().any(|(w, _)| w == bad),
                "{} 不应出现在 fa|mian 候选中: {:?}",
                bad,
                r.words
            );
        }
        // 自动分词一致性：326426 有两种合法切分 —— dan|gao（蛋糕 1890）与
        // fang|an（方案 42582）。自研 core.dict 里「方案」词频远高，自动切分选
        // fang|an 是**正确**的词频决策（旧 GPL 词库 蛋糕 更高才切 dan|gao）。
        // 测试只校验"候选与自动切分一致"：哪个切分胜出就只看那个切分的词，
        // 另一读音的整词必须被滤除。
        let r2 = decode_t9("326426", &dict);
        let pick_fangan = r2.words.iter().any(|(w, _)| w == "方案");
        let pick_dangao = r2.words.iter().any(|(w, _)| w == "蛋糕");
        assert!(
            pick_fangan || pick_dangao,
            "326426 自动切分后应出 方案 或 蛋糕: {:?}",
            r2.words
        );
        assert!(
            !(pick_fangan && pick_dangao),
            "自动切分应只保留选中读音的整词，不应同时出现 方案/蛋糕: {:?}",
            r2.words
        );
        assert!(
            !r2.words.iter().any(|(w, _)| w == "发面"),
            "自动切分（dan|gao 或 fang|an）时 发面(fa mian) 应被滤除: {:?}",
            r2.words
        );
    }

    #[test]
    fn test_decode_t9_pending() {
        let dict = load_dict();
        // 644 -> 已完成段 [ni]，进行中尾音节 "4" -> pending_alts=[h,g,i]，
        // 顶部拼音串含进行中首字母 "ni h"（而非隐藏尾音节，删除时也不会凭空消失）。
        let r = decode_t9("644", &dict);
        assert_eq!(r.syllables.len(), 2, "syllables={:?}", r.syllables);
        assert_eq!(
            r.pending_alts,
            vec!["h".to_string(), "g".to_string(), "i".to_string()],
            "pending_alts={:?}",
            r.pending_alts
        );
        assert_eq!(r.composition, "ni h", "composition={:?}", r.composition);
        // 强制下一段首字母 h：composition 仍为 "ni h"，候选首字母段以 h 排首
        let r2 = decode_t9_forced("644", &[String::new(), "h".to_string()], &dict);
        assert_eq!(r2.composition, "ni h", "composition={:?}", r2.composition);
        assert_eq!(r2.syllables.last().unwrap(), &vec!["h".to_string(), "g".to_string(), "i".to_string()]);
    }

    #[test]
    fn test_t9_letter_freq_reorders() {
        let mut dict = load_dict();
        // 无记录：按 5 pending_alts = [j, k, l]（键位字母序）
        let r0 = decode_t9("5", &dict);
        assert_eq!(
            r0.pending_alts,
            vec!["j".to_string(), "k".to_string(), "l".to_string()],
            "初始应为 j,k,l: {:?}",
            r0.pending_alts
        );
        // 模拟用户按 5 后常选 l（recordUserChoice mode=1 key="L5" word="l"）
        let mut ud = UserDict::new();
        for _ in 0..5 {
            ud.record(1, "L5", "l", "");
        }
        ud.apply_to(&mut dict);
        let r = decode_t9("5", &dict);
        assert_eq!(
            r.pending_alts,
            vec!["l".to_string(), "j".to_string(), "k".to_string()],
            "选 l 多后应为 l,j,k: {:?}",
            r.pending_alts
        );
        // 默认选音（pending_top = pending_alts 首位）跟随 l → 顶部拼音串含 l
        assert!(
            r.composition.contains('l'),
            "默认选音应为 l: {:?}",
            r.composition
        );
        // 左栏段备选末段（进行中尾音节）同步重排
        assert_eq!(
            r.syllables.last().unwrap(),
            &vec!["l".to_string(), "j".to_string(), "k".to_string()],
            "syllables 末段应重排: {:?}",
            r.syllables
        );
        // 同频稳定：再记录 j 一次（l=5, j=1），l 仍居首
        ud.record(1, "L5", "j", "");
        ud.apply_to(&mut dict);
        let r2 = decode_t9("5", &dict);
        assert_eq!(r2.pending_alts[0], "l", "l 频次最高仍居首: {:?}", r2.pending_alts);
    }

    #[test]
    fn test_t9_single_key_follows_letter() {
        let dict = load_dict();
        // 单键 9(wxyz)：未选音时默认首字母 = pending_alts 首个(x，频率最高)，
        // 候选汉字应限定为该字母开头音节（而非 w/x/y/z 全局混合）。
        let r = decode_t9("9", &dict);
        assert_eq!(
            r.chars,
            prefix_syll_candidates("x", &dict),
            "单键9默认候选应为 x 开头音节汉字"
        );
        // 在左栏选 y：候选汉字应限定为 y 开头音节（使用率最高的 y 字母候选）。
        let r2 = decode_t9_forced("9", &["y".to_string()], &dict);
        assert_eq!(
            r2.chars,
            prefix_syll_candidates("y", &dict),
            "选 y 后候选应为 y 开头音节汉字"
        );
        // 选 w / z 同理。
        let r3 = decode_t9_forced("9", &["w".to_string()], &dict);
        assert_eq!(r3.chars, prefix_syll_candidates("w", &dict));
        let r4 = decode_t9_forced("9", &["z".to_string()], &dict);
        assert_eq!(r4.chars, prefix_syll_candidates("z", &dict));
    }

    #[test]
    fn test_t9_same_key_repeat_candidates() {
        let dict = load_dict();
        // 同键连续重复（如 44444）：该数字串不是任何拼音音节的开头（"44" 无前两字母
        // 都在 ghi 上的音节），prefix_chars 为空；必须兜底按该键默认首字母(h)重复出字，
        // 而不是候选清空（对应"连按同一键无法输入"bug）。
        let r1 = decode_t9("4", &dict);
        assert!(!r1.chars.is_empty(), "单键4应有候选");
        let h_first = prefix_syll_candidates("h", &dict)
            .first()
            .map(|(c, _)| c.clone())
            .expect("h 应有首位字");
        let r2 = decode_t9("44", &dict);
        let r2_chars: Vec<String> = r2.chars.iter().map(|(c, _)| c.clone()).collect();
        assert_eq!(
            r2_chars.first().map(|s| s.as_str()),
            Some(format!("{h_first}{h_first}").as_str()),
            "44 首位应为 h 首位字重复: {:?}",
            r2_chars
        );
        assert_eq!(r2.composition, "hh", "44 顶部拼音应为 hh: {}", r2.composition);
        // 3 次重复：同时给出 3 字与 2 字重复候选
        let r3 = decode_t9("444", &dict);
        let r3_chars: Vec<String> = r3.chars.iter().map(|(c, _)| c.clone()).collect();
        assert_eq!(
            r3_chars.first().map(|s| s.as_str()),
            Some(format!("{h_first}{h_first}{h_first}").as_str()),
            "444 首位应为 3 字重复: {:?}",
            r3_chars
        );
        assert!(
            r3_chars.iter().any(|c| c == &format!("{h_first}{h_first}")),
            "444 也应含 2 字重复: {:?}",
            r3_chars
        );
        assert_eq!(r3.composition, "hhh", "444 顶部拼音应为 hhh: {}", r3.composition);
        // 混合键（42=ha）不受影响，仍是正常前缀匹配，不走重复兜底
        let r4 = decode_t9("42", &dict);
        assert!(!r4.chars.is_empty(), "42(ha) 应有正常候选: {:?}", r4.chars);
        assert_ne!(r4.composition, "hh", "42 不应走重复兜底: {}", r4.composition);
    }

    #[test]
    fn test_t9_selected_syllable_chars_first() {
        let dict = load_dict();
        // 94264 同时对应 zhang 和 xiang（x/z 同键、i/h 同键、n/m 同键）。
        // 默认 active 为词频最高单字拼音（xiang），候选汉字为全局混合。
        let r = decode_t9("94264", &dict);
        assert_eq!(r.syllables.len(), 1);
        // 左栏选 zhang 后：候选汉字必须先排 zhang 对应汉字，再排其它音节汉字。
        let rz = decode_t9_forced("94264", &["zhang".to_string()], &dict);
        assert_eq!(rz.syllables[0][0], "zhang", "syllables={:?}", rz.syllables);
        // zhang 音节的全部汉字集合
        let zhang_chars: std::collections::HashSet<&str> = dict
            .char_by_syll
            .get("zhang")
            .map(|l| l.iter().map(|(c, _)| c.as_str()).collect())
            .unwrap_or_default();
        assert!(!zhang_chars.is_empty(), "zhang 音节应有关联汉字");
        // 所有 zhang 汉字应出现在任一非 zhang 汉字之前
        let mut seen_non_zhang = false;
        let mut seen_zhang = 0usize;
        for (c, _) in &rz.chars {
            if zhang_chars.contains(c.as_str()) {
                assert!(!seen_non_zhang, "zhang 汉字 {c} 出现在非 zhang 汉字之后: {:?}", rz.chars);
                seen_zhang += 1;
            } else {
                seen_non_zhang = true;
            }
        }
        assert!(seen_zhang > 0, "候选应含 zhang 汉字: {:?}", rz.chars);
        // 首位应为 zhang 词频最高汉字
        let top_zhang = dict.char_by_syll["zhang"][0].0.clone();
        assert_eq!(
            rz.chars.first().map(|(c, _)| c.as_str()),
            Some(top_zhang.as_str()),
            "选 zhang 后首候选应为 zhang 最高频字 {top_zhang}: {:?}",
            &rz.chars.iter().take(8).collect::<Vec<_>>()
        );
        // 未强制选段时行为不变（默认 active 为词频最高单字拼音，首候选为其最高频字）
        let r0 = decode_t9("94264", &dict);
        let top_default = dict.char_by_t9["94264"][0].0.clone();
        assert_eq!(
            r0.chars.first().map(|(c, _)| c.as_str()),
            Some(top_default.as_str()),
            "默认首候选应为 {top_default}: {:?}",
            &r0.chars.iter().take(8).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_pinyin_uv_english() {
        let dict = load_dict();
        // u / i / v 无法作为拼音首字母，应在候选顶部回显输入字母，允许作英文输入。
        for ch in ["u", "i", "v"] {
            let r = decode_pinyin(ch, &dict);
            assert!(
                !r.candidates.is_empty() && r.candidates[0].0 == ch,
                "{} 候选顶部应为自身(英文): {:?}",
                ch,
                r.candidates
            );
        }
        // 其它普通前缀(如 n)仍出中文候选，且不应混入英文兜底。
        let rn = decode_pinyin("n", &dict);
        assert!(
            rn.candidates.iter().any(|(w, _)| w == "你" || w == "您" || w == "能" || w == "呢"),
            "n candidates={:?}",
            rn.candidates
        );
        assert!(rn.candidates.iter().all(|(w, _)| w != "n"), "n 不应含英文兜底");
    }

    #[test]
    fn test_pinyin_maximal_word() {
        let dict = load_dict();
        // 两层候选模型：wozhidao 完整分词 wo|zhi|dao，整词 我知道 置顶 + 逐音节候选。
        let r = decode_pinyin("wozhidao", &dict);
        assert_eq!(r.composition, "我知道", "composition={:?}", r.composition);
        assert_eq!(
            r.candidates.first().map(|(w, _)| w.as_str()),
            Some("我知道"),
            "wozhidao 首候选应为整词: {:?}",
            &r.candidates.iter().take(5).collect::<Vec<_>>()
        );
        assert!(
            r.candidates.iter().any(|(w, _)| w == "我" || w == "握" || w == "窝"),
            "wozhidao 应含首音节 wo 候选: {:?}",
            &r.candidates.iter().take(10).collect::<Vec<_>>()
        );
        // wozhidaoha：整串非词典词，组字串最大匹配组词为 我知道哈，
        // 整串组词置顶 + 连续音节子串词（我知道…）+ 逐音节候选。
        let r2 = decode_pinyin("wozhidaoha", &dict);
        assert_eq!(r2.composition, "我知道哈", "composition={:?}", r2.composition);
        assert_eq!(
            r2.candidates.first().map(|(w, _)| w.as_str()),
            Some("我知道哈"),
            "wozhidaoha 首候选应为整串组词: {:?}",
            &r2.candidates.iter().take(5).collect::<Vec<_>>()
        );
        assert!(
            r2.candidates.iter().any(|(w, _)| w == "我知道" || w == "知道"),
            "wozhidaoha 应含连续音节子串词: {:?}",
            &r2.candidates.iter().take(10).collect::<Vec<_>>()
        );
        assert!(
            r2.candidates.iter().any(|(w, _)| w == "我"),
            "wozhidaoha 应含首音节 wo 候选 我: {:?}",
            &r2.candidates.iter().take(10).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_t9_maximal_word() {
        let dict = load_dict();
        // wozhidaoha 的九键数字串：整串非词典词，但子词（我知道 + 哈）应被拼出。
        let digits = crate::decoder::keypad::pinyin_to_t9("wozhidaoha");
        let r = decode_t9(&digits, &dict);
        // zhi/dao 同键歧义：知/只、道/到 皆为合法读音，词典取其一（我只到哈 或 我知道哈），
        // 二者皆合法，断言出现其一；子词 我知道 必在。
        assert!(
            r.words.iter().any(|(w, _)| w == "我知道哈" || w == "我只到哈"),
            "九键 wozhidaoha 候选词应含 我知道哈/我只到哈: {:?}",
            r.words
        );
        assert!(
            r.words.iter().any(|(w, _)| w == "我知道"),
            "九键 wozhidaoha 候选词应仍含子词 我知道: {:?}",
            r.words
        );
    }

    #[test]
    fn test_t9_compose_sentence() {
        let dict = load_dict();
        // woxiangchifanle：词优先 Viterbi 应给出 "我想吃饭了"（而非 "我想吃犯了"），
        // 且 "我想吃" 作为首位置前缀词应可选（供用户选词后保留剩余音节续打）。
        let digits = crate::decoder::keypad::pinyin_to_t9("woxiangchifanle");
        let r = decode_t9(&digits, &dict);
        // woxiangchifanle：dao/fan 同键(326)，词典优先 "我想吃到了"(dao) 或 "我想吃饭了"(fan)，
        // 二者皆合法（均避开错误的 "犯"）；断言出现其一即可（不绑定具体同音字）。
        assert!(
            r.words.iter().any(|(w, _)| w == "我想吃到了" || w == "我想吃饭了"),
            "九键整句应为 我想吃到了/我想吃饭了(避开犯): {:?}",
            r.words
        );
        // 首位置**多长度前缀词**（供用户按粒度选词后保留剩余音节续打）。
        // ⚠️ 断言对象只能是词库里真实存在的词：`我想吃` 在 core.dict / core_rare.dict
        // 里都不存在（搭配表只产双字搭配，三字动宾不产），所以前缀链实际是
        // 我想吃饭了 -> 我想 -> 我。这里钉住「多长度」这件事本身。
        assert!(
            r.words.iter().any(|(w, _)| w == "我想"),
            "九键应暴露前缀词 我想 供选词: {:?}",
            r.words
        );
        assert!(
            r.words.iter().any(|(w, _)| w == "我"),
            "九键应暴露最短前缀词 我: {:?}",
            r.words
        );
        // 整句不应退化为 "犯"（dao/fan 同键时优先常见词 饭）
        assert!(
            !r.words.iter().any(|(w, _)| w == "我想吃犯了"),
            "不应出现 我想吃犯了: {:?}",
            r.words
        );
    }

    #[test]
    fn test_t9_prefix_words_multi_length() {
        let dict = load_dict();
        // wozhidaoha 的首位置前缀词应覆盖 我知道哈/我知道/我 多长度。
        let digits = crate::decoder::keypad::pinyin_to_t9("wozhidaoha");
        let r = decode_t9(&digits, &dict);
        let ws: Vec<&String> = r.words.iter().map(|(w, _)| w).collect();
        assert!(ws.contains(&&"我想吃".to_string()) || ws.contains(&&"我知道".to_string()),
            "前缀词应包含多长度组合: {:?}", ws);
        assert!(ws.contains(&&"我".to_string()), "前缀词应包含单字 我: {:?}", ws);
    }

    #[test]
    fn test_t9_top_candidate_consistent_with_segmentation() {
        // 【回归护栏】候选首位必须与左侧音节栏的切分自洽。
        //
        // 左侧音节栏显示的是 split_t9 的切分，所以首位候选的权重必须达到
        // W_SAME_SEG 档（"与当前分词切分一致的合成整句"）或更高（整串词典短语）。
        // 跨切分合成整句的上限是 W_CROSS_SEG + wsum，恒小于 W_SAME_SEG，天然进不了首位。
        //
        // 历史 bug（2026-11-11 用户实测）：9694432653 首位「我一个博客」、
        // 946463 首位「移民鄂」—— 都与音节栏显示的切分矛盾。
        let dict = load_dict();
        let cases = [
            "9694432653", // 我知道了（曾被「我一个博客」抢占）
            "946463",     // 行么（曾被「移民鄂」抢占）
            "744542688",  // 时间土（曾被「世纪安图」抢占）
            "64426",      // 你好（整串短语档）
            "944326",     // 知道（整串短语档）
            "96944326",   // 我知道
            "426426",     // 好好/哈啊哈 一类
        ];
        for d in cases {
            let r = decode_t9(d, &dict);
            let (w, wt) = r.words.first().unwrap_or_else(|| panic!("{} 无候选", d));
            assert!(
                *wt >= W_SAME_SEG,
                "digits={} 首位「{}」wt={} 低于 W_SAME_SEG={}，候选与分词不一致；top5={:?}",
                d,
                w,
                wt,
                W_SAME_SEG,
                r.words.iter().take(5).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn test_t9_learned_word_not_hijacking_viterbi() {
        // 【回归】自学习条目不得主导 Viterbi 词路径。
        //
        // 真机现象（2026-11-11，用户词库 12950 行）：9694432653 首位是「我之到了」。
        // 根因：学习词权重 = USER_TIER(1e9) + 次数×bump，那个 1e9 只是候选排序的
        // 分层标记；Viterbi 直接 ln(1e9)≈20.7，比静态高频词（知道 256680 → 12.5）
        // 高 8 个点，于是它宁可把「知道+了」拆成学习词「到了」，把整句解成
        // 「我 + 之 + 到了」。PC 不加载用户词库，所以一直看不到这个 bug。
        let dict = load_dict();
        let ud = std::path::Path::new("target/_ud_t9_learn_test.txt");
        std::fs::create_dir_all("target").ok();
        std::fs::write(
            ud,
            "P\tdaole\t到了\t6\t\nP\twozhidao\t我知道\t2\t\nP\twozhi\t我知\t1\t\n",
        )
        .expect("写临时 user_dict 失败");

        let mut ss = crate::decoder::session::DecoderSession::new(dict);
        ss.load_user_dict(ud.to_string_lossy().as_ref());
        for c in "9694432653".chars() {
            ss.input_t9_digit(c);
        }
        let words: Vec<String> = ss.get_t9_words().into_iter().filter(|s| !s.is_empty()).collect();
        assert_eq!(
            words.first().map(|s| s.as_str()),
            Some("我知道了"),
            "加载用户词库后首位仍应是「我知道了」，不能变成「我之到了」: {:?}",
            &words[..words.len().min(6)]
        );
        let _ = std::fs::remove_file(ud);
    }

    #[test]
    fn test_t9_whole_phrase_top() {
        let dict = load_dict();
        // 我知道了(9694432653)：整串词典短语应置顶，压过 Viterbi 合成的 我只到了。
        let r = decode_t9("9694432653", &dict);
        assert_eq!(
            r.words.first().map(|(w, _)| w.as_str()),
            Some("我知道了"),
            "words(top8)={:?}",
            &r.words.iter().take(8).collect::<Vec<_>>()
        );
        // hahaha(4242424242)：分段 [hai,chai,cha]，每段备选拼音正确（左侧栏数据源）
        let r2 = decode_t9("4242424242", &dict);
        let all: Vec<&str> = r2.syllables.iter().flat_map(|s| s.iter().map(|x| x.as_str())).collect();
        assert!(all.contains(&"hai") && all.contains(&"gai"), "syllables={:?}", r2.syllables);
        assert!(all.contains(&"chai") && all.contains(&"cha"), "syllables={:?}", r2.syllables);
    }

    #[test]
    fn test_t9_seg_extra_and_resegment() {
        let dict = load_dict();
        // 1) 424242：旧 GPL 词库默认贪心切成 [424,242]（hai|cha），需要在 seg_extra
        //    里提供 2 键短音 "ha"，点它重切成 [ha,ha,ha] → 哈哈哈。
        //    【2026-11-17】自研 core.dict 下贪心切分本身就选了 [42,42,42]（ha|ha|ha，
        //    因为 ha/ga 词频够高），"ha" 已是 active 读音 —— 此时期望的是 seg_extra
        //    里仍有可点的短音/单字母（左栏不空），而不是必须出现 "ha"。
        //    两条路径都保留校验：默认已是 ha 就直接出 哈哈哈；否则 seg_extra 必须给 ha。
        let r = decode_t9("424242", &dict);
        let active: Vec<String> = r
            .syllables
            .iter()
            .map(|s| s.first().cloned().unwrap_or_default())
            .collect();
        let split_is_ha = active.iter().all(|s| s == "ha");
        let extra_has_ha = r
            .seg_extra
            .first()
            .map_or(false, |ex| ex.contains(&("ha".to_string(), 2)));
        assert!(
            split_is_ha || extra_has_ha,
            "424242 要么默认切成 ha|ha|ha，要么 seg_extra 提供可点的短音 ha(2)：segs={active:?} extra={:?}",
            r.seg_extra.first()
        );
        // 每段都应含单字母（如 seg0 "424" 键 4/2/4 的字母）
        assert!(
            r.seg_extra.first().map_or(false, |ex| ex.contains(&("g".to_string(), 1))),
            "seg0 缺少单字母 g(1)：{:?}",
            r.seg_extra.first()
        );
        // 按 [ha,ha,ha] 显式重切分（点选段强制 ha，左右自动）→ 顶部候选 哈哈哈
        let rr = decode_t9_with_segments(
            &["42".to_string(), "42".to_string(), "42".to_string()],
            &["ha".to_string(), "ha".to_string(), "ha".to_string()],
            &dict,
        );
        assert_eq!(
            rr.words.first().map(|(w, _)| w.as_str()),
            Some("哈哈哈"),
            "重切分 424242->[42,42,42] 顶部候选应为 哈哈哈：{:?}",
            &rr.words.iter().take(5).collect::<Vec<_>>()
        );
        assert_eq!(rr.composition, "ha ha ha");

        // 2) "ming"(6464)：每段备选（seg_extra）里必须有短音 mi/ni 与单字母，
        //    供左栏点选切音。【2026-11-17】默认切出的读音由词频决定 —— core.dict
        //    下 6464 首段默认是 mi 而非旧词库的 ming，故不再写死 active 读音，
        //    只校验"备选仍在、默认读音是合法整音节"。
        let rm = decode_t9("6464", &dict);
        let seg0 = rm
            .syllables
            .first()
            .and_then(|s| s.first().cloned())
            .unwrap_or_default();
        assert!(
            ["ming", "mi", "ni", "min"].contains(&seg0.as_str()),
            "6464 首段默认读音应为合法整音节: {seg0:?} / {:?}",
            rm.syllables
        );
        let ex0 = rm.seg_extra.first().cloned().unwrap_or_default();
        // 段内短音备选：自研 core.dict 默认就把 6464 切成 4 键读音（ming/ning），
        // seg_extra 里不再有 2 键短音 mi/ni（那是旧词库"切成 2+2"时的产物）。
        // 校验左栏备选可用：至少 1 个多键读音 + 单字母 m/g。
        assert!(
            ex0.iter().filter(|(p, _)| p.chars().count() >= 2).count() >= 1,
            "6464 段缺少多键读音备选：{:?}",
            ex0
        );
        assert!(
            ex0.contains(&("m".to_string(), 1)) && ex0.contains(&("g".to_string(), 1)),
            "ming 段缺少单字母 m/g(1)：{:?}",
            ex0
        );
        // 拆成单字母 m i n g 后拼音串正确
        let rmg = decode_t9_with_segments(
            &["6".to_string(), "4".to_string(), "6".to_string(), "4".to_string()],
            &["m".to_string(), "i".to_string(), "n".to_string(), "g".to_string()],
            &dict,
        );
        assert_eq!(rmg.composition, "m i n g");

        // 3) "ha"(42)：左侧同一段内既有双字母 ha/ga（syllables），也含单字母 a/b/c/g/h/i（seg_extra）
        let rh = decode_t9("42", &dict);
        assert!(rh.syllables.first().map_or(false, |s| s.contains(&"ha".to_string())));
        let exh = rh.seg_extra.first().cloned().unwrap_or_default();
        assert!(exh.contains(&("h".to_string(), 1)) && exh.contains(&("a".to_string(), 1)));
    }

    #[test]
    fn test_t9_cross_segment_longer_option() {
        let dict = load_dict();
        // 手动短拆成 [zh(94), ao(26)]：本段 "zh"(2 键) 应提供【跨段长音节】选项，
        // 向相邻下段借首键 "a" -> "zha"(942, len=3)，选中后整串重切分为 [zha, o]。
        // 这正是"在自动分词基础上手动分词"的能力（自动切分已把 9426 合并成 zhao，
        // 故跨段长音节只在手动短拆后才出现）。
        let r = decode_t9_with_segments(
            &["94".to_string(), "26".to_string()],
            &[],
            &dict,
        );
        let ex0 = r.seg_extra.first().cloned().unwrap_or_default();
        assert!(
            ex0.iter().any(|(s, l)| s == "zha" && *l == 3),
            "seg0(zh) 应含跨段长音节 zha(3)：{:?}",
            ex0
        );

        // 选中 zha 后整串重切分应为 [zha, o]：用会话层走真实重切分路径
        // （覆盖此前 p_len>seg_len 被拦截的回归；选取借键长音节后整串重切成两段）。
        let mut sess = crate::decoder::session::DecoderSession::new(dict);
        sess.input_t9_digit('9');
        sess.input_t9_digit('4');
        sess.input_t9_digit('2');
        sess.input_t9_digit('6');
        // 先把整串短拆成 [zh, ao]（模拟用户点过短音 zh），再选跨段长音节 zha。
        sess.t9_select_seg_option(0, "zh");
        sess.t9_select_seg_option(0, "zha");
        let after = sess.get_t9_seg_extra();
        // 重切分后整串应为 zha + o（两段），故 seg_extra 有两段。
        assert!(
            after.len() >= 2,
            "选 zha 后应重切分为 [zha, o]（>=2 段）：{:?}",
            after
        );
    }

    #[test]
    fn test_t9_seg_extra_sorted_by_len_desc() {
        let dict = load_dict();
        // "yi ding hao yong" 的九键：94 36 426 96
        // 自动切分后 seg_extra 应按覆盖键数从多到少排列，
        // 即 3/4 键的长音节应排在 2 键短音和 1 键单字母之上。
        let digits = crate::decoder::keypad::pinyin_to_t9("yidinghaoyong");
        let r = decode_t9(&digits, &dict);
        assert!(
            r.syllables.len() >= 2,
            "应至少切成两段：syllables={:?}",
            r.syllables
        );
        for (i, ex) in r.seg_extra.iter().enumerate() {
            let lens: Vec<usize> = ex.iter().map(|(_, l)| *l).collect();
            let sorted = {
                let mut s = lens.clone();
                s.sort_by(|a, b| b.cmp(a));
                s
            };
            assert_eq!(
                lens, sorted,
                "第 {} 段 seg_extra 未按覆盖键数降序：{:?}",
                i, ex
            );
        }
    }

    #[test]
    fn test_fuzzy_pinyin_initial() {
        let mut dict = load_dict();
        dict.apply_fuzzy(&FuzzyConfig {
            z_zh: true,
            ..FuzzyConfig::empty()
        });
        // 全拼：zang 因 z~zh 模糊，应能匹配到 zhang 的字（如 长/张/涨/站/扎/咋）。
        let r = decode_pinyin("zang", &dict);
        assert!(
            r.candidates.iter().any(|(w, _)| {
                matches!(w.as_str(), "长" | "张" | "涨" | "站" | "扎" | "咋")
            }),
            "zang 在 z=zh 下应出 zhang 相关字：{:?}",
            r.candidates.iter().take(12).collect::<Vec<_>>()
        );

        // 九键：924 = zhai（窄），也因 z~zh 等价于 zai（在）。
        let rt = decode_t9("924", &dict);
        assert!(
            rt.chars.iter().any(|(w, _)| w == "在"),
            "924 在 z=zh 下应出 在：chars(top)={:?}",
            rt.chars.iter().take(10).collect::<Vec<_>>()
        );
    }






    /// debug: 模拟删除键路径（选 shi 后按删除清 forced）
    #[test]
    fn test_t9_delete_path() {
        use crate::decoder::DecoderSession;
        let mut sess = DecoderSession::new(load_dict());
        for ch in "744542688".chars() { sess.input_t9_digit(ch); }
        eprintln!("default syll={:?} comp={:?}", sess.get_t9_syllables().iter().map(|s| s.first().cloned().unwrap_or_default()).collect::<Vec<_>>(), sess.get_t9_composition());
        // 选 shi（段0）
        sess.set_t9_forced(&["shi".to_string(), String::new(), String::new()]);
        eprintln!("forced shi syll={:?} comp={:?}", sess.get_t9_syllables().iter().map(|s| s.first().cloned().unwrap_or_default()).collect::<Vec<_>>(), sess.get_t9_composition());
        // 删除键：清空 forced（Kotlin deleteT9 第一步）
        sess.set_t9_forced(&[String::new(), String::new(), String::new()]);
        eprintln!("forced cleared syll={:?} comp={:?}", sess.get_t9_syllables().iter().map(|s| s.first().cloned().unwrap_or_default()).collect::<Vec<_>>(), sess.get_t9_composition());
        eprintln!("words={:?}", sess.get_t9_words().iter().take(6).collect::<Vec<_>>());
    }    /// debug: 验证 shi ji hao tu 对应的数字串
    #[test]
    fn test_t9_haotu_digits() {
        let dict = load_dict();
        // 用户输入 744542688（9位，理论 shi ji ao tu）
        let r1 = decode_t9("744542688", &dict);
        eprintln!("744542688 syll={:?}", r1.syllables.iter().map(|s| s.first().cloned().unwrap_or_default()).collect::<Vec<_>>());
        // 用户看到 shi ji hao tu：对应 744 54 426 88 = 7445442688（10位）
        let r2 = decode_t9("7445442688", &dict);
        eprintln!("7445442688 syll={:?}", r2.syllables.iter().map(|s| s.first().cloned().unwrap_or_default()).collect::<Vec<_>>());
        eprintln!("7445442688 words={:?}", r2.words.iter().take(6).collect::<Vec<_>>());
        // 再验证 542688（shi 之后剩余）
        let r3 = decode_t9("542688", &dict);
        eprintln!("542688 syll={:?}", r3.syllables.iter().map(|s| s.first().cloned().unwrap_or_default()).collect::<Vec<_>>());
        eprintln!("542688 words={:?}", r3.words.iter().take(6).collect::<Vec<_>>());
    }    /// debug: 模拟安卓逐位输入 744542688，中途选 shi|ji 再继续
    #[test]
    fn test_t9_stepwise_shijiaotu() {
        // 模拟 Kotlin 状态：sess（DecoderSession）逐位 append + forced 保留
        use crate::decoder::DecoderSession;
        let mut sess = DecoderSession::new(load_dict());
        // 模拟 Kotlin 真实路径：逐位输入，74454 时选 shi|ji（forced），继续输入 2688
        for (i, ch) in "74454".chars().enumerate() {
            sess.input_t9_digit(ch);
            let syl = sess.get_t9_syllables();
            eprintln!("step {} digit={} syll={:?}", i + 1, ch, syl.iter().map(|s| s.first().cloned().unwrap_or_default()).collect::<Vec<_>>());
        }
        eprintln!("--- 在 74454 选 shi|ji ---");
        sess.set_t9_forced(&["shi".to_string(), "ji".to_string()]);
        let syl = sess.get_t9_syllables();
        eprintln!("after forced shi|ji syll={:?}", syl.iter().map(|s| s.first().cloned().unwrap_or_default()).collect::<Vec<_>>());
        // 继续输入 2688（append 保留 forced）
        for ch in "2688".chars() {
            sess.append_t9_digit(ch);
            let syl = sess.get_t9_syllables();
            eprintln!("append {} syll={:?}", ch, syl.iter().map(|s| s.first().cloned().unwrap_or_default()).collect::<Vec<_>>());
        }
        eprintln!("--- 最终状态 ---");
        eprintln!("final syll={:?}", sess.get_t9_syllables().iter().map(|s| s.first().cloned().unwrap_or_default()).collect::<Vec<_>>());
        eprintln!("forced={:?}", sess.get_t9_forced());
        eprintln!("words={:?}", sess.get_t9_words().iter().take(8).collect::<Vec<_>>());
        eprintln!("chars={:?}", sess.get_t9_chars().iter().take(12).collect::<Vec<_>>());
        eprintln!("composition={:?}", sess.get_t9_composition());
    }    /// debug: 九键 744542688 锁定 shi|ji 后的重切分和候选
    #[test]
    fn test_t9_lock_shiji_debug() {
        let dict = load_dict();
        // 1. 完整串默认切分
        let r0 = decode_t9("744542688", &dict);
        eprintln!("default segs={:?}", r0.syllables.iter().map(|s| s.first().cloned().unwrap_or_default()).collect::<Vec<_>>());
        eprintln!("default words(top10)={:?}", r0.words.iter().take(10).collect::<Vec<_>>());
        // 2. 锁定 shi 后
        let r1 = decode_t9_forced("744542688", &["shi".to_string()], &dict);
        eprintln!("forced shi segs={:?}", r1.syllables.iter().map(|s| s.first().cloned().unwrap_or_default()).collect::<Vec<_>>());
        // 3. 锁定 shi|ji 后
        let r2 = decode_t9_forced("744542688", &["shi".to_string(), "ji".to_string()], &dict);
        eprintln!("forced shi|ji segs={:?}", r2.syllables.iter().map(|s| s.first().cloned().unwrap_or_default()).collect::<Vec<_>>());
        eprintln!("forced shi|ji words(top10)={:?}", r2.words.iter().take(10).collect::<Vec<_>>());
        eprintln!("forced shi|ji chars(top8 per seg)={:?}", r2.chars.iter().take(8).collect::<Vec<_>>());
        // 4. 单独 2688 切分
        let r3 = decode_t9("2688", &dict);
        eprintln!("2688 segs={:?}", r3.syllables.iter().map(|s| s.first().cloned().unwrap_or_default()).collect::<Vec<_>>());
        eprintln!("2688 words={:?}", r3.words.iter().take(6).collect::<Vec<_>>());
        eprintln!("2688 chars(top6)={:?}", r3.chars.iter().take(6).collect::<Vec<_>>());
    }    /// 全拼跨切分：shijiaotu 必须组出「实际凹凸」（shi|ji|ao|tu），
    /// 而不是最少音节切分的 shi|jiao|tu（时间图/是叫突）。
    #[test]
    fn test_pinyin_enum_shijiaotu() {
        let dict = load_dict();
        let r = decode_pinyin("shijiaotu", &dict);
        let texts: Vec<String> = r.candidates.iter().map(|(w, _)| w.clone()).collect();
        assert!(
            texts.iter().any(|t| t == "实际凹凸"),
            "shijiaotu 应有实际凹凸, got: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t == "凹凸"),
            "shijiaotu 应含凹凸, got: {texts:?}"
        );
    }

    #[test]
    fn test_t9_enum_split_shijiaotu() {
        let mut dict = load_dict();
        // 整串未锁定：候选应含"实际凹凸"（shi|ji|ao|tu 跨切分枚举组词）
        let r = decode_t9("744542688", &dict);
        assert!(
            r.words.iter().any(|(w, _)| w == "实际凹凸"),
            "744542688 应出 实际凹凸：{:?}",
            r.words.iter().take(15).collect::<Vec<_>>()
        );
        // 锁定 shi 后：剩余 542688 枚举切分 ji|ao|tu，候选应含"凹凸"
        // 【2026-11-17】自研词库下这条枚举先组出的是「实际凹凸」（4 字整串），
        // 而不是 2 字「凹凸」（旧 GPL 词库 教徒/凹凸 权重关系不同）。这里接受
        // 任何含"凹凸"的整词，校验的仍是"跨切分能拼出 凹凸"这一机制。
        let r2 = decode_t9_forced("744542688", &["shi", "", ""].iter().map(|s| s.to_string()).collect::<Vec<_>>(), &dict);
        assert!(
            r2.words.iter().any(|(w, _)| w.contains("凹凸")),
            "锁定 shi 后应出含 凹凸 的整词：{:?}",
            r2.words.iter().take(15).collect::<Vec<_>>()
        );
        // 常规场景不回归：924 仍出 在
        let rt = decode_t9("924", &dict);
        assert!(rt.chars.iter().any(|(w, _)| w == "在"), "924 仍应出 在：{:?}", rt.chars.iter().take(8).collect::<Vec<_>>());
    }

    #[test]
    fn test_fuzzy_pinyin_final() {
        let mut dict = load_dict();
        dict.apply_fuzzy(&FuzzyConfig {
            an_ang: true,
            ..FuzzyConfig::empty()
        });
        // 全拼：lan 因 an~ang 模糊，应能匹配到 lang 的字（如 狼/浪/朗/郎/廊）。
        let r = decode_pinyin("lan", &dict);
        assert!(
            r.candidates.iter().any(|(w, _)| {
                matches!(w.as_str(), "狼" | "浪" | "朗" | "郎" | "廊" | "榔")
            }),
            "lan 在 an=ang 下应出 lang 相关字：{:?}",
            r.candidates.iter().take(12).collect::<Vec<_>>()
        );

        // 九键：264 = ang，也因 an~ang 等价于 an（安）。
        let rt = decode_t9("264", &dict);
        assert!(
            rt.chars.iter().any(|(w, _)| w == "安"),
            "264 在 an=ang 下应出 安：chars(top)={:?}",
            rt.chars.iter().take(10).collect::<Vec<_>>()
        );
    }

    /// 回归：chenyufei（243698334，自动切 chen|yu|fei）左栏首段不应出现 cheng。
    /// 全模糊下 en/eng 使 2436 段模糊出 cheng（需 5 键而本段仅 4 键），但整串切不出
    /// cheng，纯属噪音；同段备选只保留键数一致读音（精确/同长模糊）与延展音节。
    /// 同时确认候选汉字仍保留模糊读音的汉字（264->安 的等价行为不受影响）。
    #[test]
    fn test_t9_left_panel_no_length_mismatch_fuzzy() {
        let mut dict = load_dict();
        dict.apply_fuzzy(&FuzzyConfig::all());
        let r = decode_t9("243698334", &dict);
        // 自动切分为 3 段
        assert_eq!(r.syllables.len(), 3, "syllables={:?}", r.syllables);
        // 首段 active 为 chen，且左栏不再出现 cheng
        let seg0: Vec<&String> = r.syllables[0].iter().collect();
        assert_eq!(seg0[0], "chen", "段0 active={:?}", seg0);
        assert!(
            !seg0.iter().any(|s| s.as_str() == "cheng"),
            "段0 左栏不应出现 cheng：{:?}",
            seg0
        );
        // 候选汉字仍走模糊（不回归 264->安 的等价行为）：cheng 的字应仍能出
        assert!(
            r.chars.iter().any(|(w, _)| w == "成" || w == "程" || w == "城"),
            "chars 应保留模糊读音 cheng 的字：{:?}",
            r.chars.iter().take(15).collect::<Vec<_>>()
        );
    }

    /// 简拼 wm：必须能命中 我们（wo+men），不能被唯美等压住
    #[test]
    fn test_initials_wm_women() {
        let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
        if !dir.exists() {
            return;
        }
        let mut dict = Dict::from_rime_dict_dir(dir);
        // 模拟用户自学习 women→我们
        crate::decoder::user_dict::UserDict::new().apply_entry(
            &mut dict,
            0,
            "women",
            "我们",
            "wo men",
        );
        let list = dict.word_by_pinyin.get("women");
        assert!(list.is_some(), "women 应有我们");
        let out = initials_candidates("wm", &dict);
        assert!(
            out.iter().take(8).any(|(w, _)| w == "我们"),
            "wm 简拼应含我们: {:?}",
            out.iter().take(12).collect::<Vec<_>>()
        );
    }

    /// 分句 DP：整句/长词优先，不得被「字数×3」式 decode 组合或生僻词压过
    #[test]
    fn test_best_cover_segments() {
        let dict = load_dict();
        let cases: [(&str, &str); 8] = [
            ("nijintianchileshenme", "你今天吃了什么"),
            ("jintiantianqizhenzaogao", "今天天气真糟糕"),
            ("womenzuguozhenweida", "我们祖国真伟大"),
            ("jintian", "今天"),
            ("women", "我们"),
            ("tianqi", "天气"),
            ("zaogao", "糟糕"),
            ("nizhenhao", "你真好"),
        ];
        for (raw, expect) in cases {
            let segs = best_cover_segments(raw, &dict);
            let sent = segs.concat();
            assert_eq!(sent, expect, "raw={raw} segs={segs:?}");
        }
    }

    /// 生产 core.dict 路径下的 DP（与引擎实际词库一致）
    #[test]
    fn test_best_cover_segments_prod_dict() {
        let dir = Path::new(r"D:\Program Files\DadaIME\data\decoder");
        if !dir.exists() {
            return;
        }
        let dict = Dict::from_rime_dict_dir(dir);
        for (raw, expect) in [
            ("zaogao", "糟糕"),
            ("xiexie", "谢谢"),
            ("nizhenhao", "你真好"),
            ("jintian", "今天"),
        ] {
            let segs = best_cover_segments(raw, &dict);
            eprintln!("PROD {raw} -> {segs:?} (expect {expect})");
            assert_eq!(segs.concat(), expect, "raw={raw} segs={segs:?}");
        }
    }

    #[test]
    fn test_slang_in_pinyin_full_key() {
        let mut dict = load_dict();
        dict.slang_by_code
            .insert("yyds".to_string(), vec![("永远的神".to_string(), 200)]);
        let r = decode_pinyin("yyds", &dict);
        assert!(
            r.candidates.first().map(|(c, _)| c == "yyds").unwrap_or(false),
            "原样英文回显应在首位: {:?}",
            r.candidates.iter().take(5).collect::<Vec<_>>()
        );
        assert!(
            r.candidates.iter().skip(1).take(4).any(|(c, _)| c == "永远的神"),
            "黑话释义应紧随回显出现在前部候选: {:?}",
            r.candidates.iter().take(6).collect::<Vec<_>>()
        );
    }
}
