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
    // 精确音节优先：用户输入完整音节只取该音节（不走模糊，避免 "kuang" 混进
    // "kuan" 的 宽/款…）。
    if let Some(list) = dict.char_by_syll.get(full) {
        if let Some((c, _w)) = list.first() {
            comp = c.clone();
            cands.push((c.clone(), u64::MAX / 4)); // 默认提交=最高频单字，置顶
        }
        for (c, w) in list.iter().skip(1) {
            cands.push((c.clone(), *w));
        }
        if let Some(words) = dict.word_by_pinyin.get(full) {
            for (wi, ww) in words.iter() {
                cands.push(dict.word_at(*wi, *ww));
            }
        }
        // 模糊等价音节候选殿后：zang(z~zh) 补 zhang 的字（长/张…）、lan(an~ang)
        // 补 lang 的字（狼/浪…）。精确音节仍在最前；模糊关闭时 fuzzy_syll_map 为空，
        // 自然不混入，故 "kuang" 不会被 "kuan" 的 宽/款 淹没。
        if let Some(alts) = dict.fuzzy_syll_map.get(full) {
            for alt in alts {
                if alt == full {
                    continue;
                }
                if let Some(l) = dict.char_by_syll.get(alt) {
                    for (c, w) in l.iter() {
                        cands.push((c.clone(), *w));
                    }
                }
                if let Some(ws) = dict.word_by_pinyin.get(alt) {
                    for (wi, wt) in ws.iter() {
                        cands.push(dict.word_at(*wi, *wt));
                    }
                }
            }
        }
    } else if let Some(alts) = dict.fuzzy_syll_map.get(full) {
        // 精确查不到、只能靠模糊等价（罕见但合法音节）时，合并各等价音节候选。
        for alt in alts {
            if let Some(list) = dict.char_by_syll.get(alt) {
                if let Some((c, _w)) = list.first() {
                    if comp.is_empty() {
                        comp = c.clone();
                    }
                }
                for (c, w) in list.iter() {
                    cands.push((c.clone(), *w));
                }
                if let Some(words) = dict.word_by_pinyin.get(alt) {
                    for (wi, ww) in words.iter() {
                        cands.push(dict.word_at(*wi, *ww));
                    }
                }
            }
        }
        if !comp.is_empty() {
            cands.push((comp.clone(), u64::MAX / 4));
        }
    }
    if cands.is_empty() {
        return None;
    }
    // 【非确定性修复】等权候选（同静态词频的单字）若只按权重排，相对顺序
    // 取决于各来源列表的推送序；补字定序保证跨进程一致。
    cands.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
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
    // 插到最前（句首词优先）
    for (i, (w, wt)) in pins.into_iter().enumerate() {
        cands.insert(i, (w, wt));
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
    let mut push = |exact: &mut Vec<String>,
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
    const COMMON: [char; 15] = [
        '我', '你', '他', '她', '它', '的', '了', '是', '在', '有', '真', '吃', '什', '么', '们',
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
        let floor = if is_full_input { EXACT_FLOOR } else { WORD_FLOOR };
        if *wt < floor {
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
        return Some((w, *wt));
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
    // 整串精确命中词库/自学习词：直接整词返回，不再拆段。
    // 否则 3 个自学习短词（地下+成语+勇士）分会压过 1 个整词（地下城与勇士）。
    if let Some((w, _)) = pick_dp_word(dict, raw, true) {
        return vec![w];
    }
    // 【完整拼音优先】整串就是一个合法音节：直接出该音节字（dian→点），
    // 绝不拆成 di+an（的+按 两段高词频加总会压过 点）。
    if (2..=6).contains(&n) {
        if let Some(chars) = dict.char_by_syll.get(raw) {
            if let Some((c, _)) = pick_syll_char(chars) {
                return vec![c.clone()];
            }
        }
    }
    const SEG_PEN: i64 = 400;
    /// 句末/虚词尾：词若以这些字结尾且可拆出独立虚词，则略降权，
    /// 避免「游戏吗」与「打游戏+吗」同分时抢走语气词（da you xi ma）。
    const FUNC_TAIL: [char; 12] = ['的', '了', '吗', '呢', '吧', '啊', '呀', '么', '着', '过', '把', '被'];
    #[derive(Clone)]
    struct St {
        score: i64,
        /// 路径中**最强那一段**的词频得分。原来每段各加一次 `ln(wt)*25`，于是
        /// 段数越多、白拿的频率分越多：`P zhi 只 38`、`P dao 到 109` 这类高频单字
        /// 拆成三段，能盖过整段命中的 `P buzhidao 不知道 111`，打 nibuzhidao 首位
        /// 就成了「你不只到」（用户 2026-10-17）。频率是「这条路径有多可信」的证据，
        /// 不该随切分碎片数量复利，所以取路径上的最大值。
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
                let freq = cur.freq.max((wt as f64).ln() as i64 * 25);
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
        // 单音节字（2..6）：完整音节优先（dian > di+an）
        for l in 2..=(n - i).min(6) {
            let sub: String = b[i..i + l].iter().collect();
            if let Some(chars) = dict.char_by_syll.get(sub.as_str()) {
                if let Some((c, wt)) = pick_syll_char(chars) {
                    let common = if is_common_char(c) { 150 } else { 0 };
                    // 更长音节加成：整音节要压过被拆成两段的高词频单字
                    let syl_bonus = if l >= 3 { (l as i64) * 80 } else { 0 };
                    let sc = cur.score + (l as i64) * 200
                        + common
                        + syl_bonus
                        - SEG_PEN;
                    let freq = cur.freq.max((*wt as f64).ln() as i64 * 25);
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
    let mut push = |out: &mut Vec<String>, seen: &mut std::collections::HashSet<String>, w: &str| {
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

/// 全拼解码：对字母串做音节 DP 分词，优先整词
pub fn decode_pinyin(input: &str, dict: &Dict) -> PinyinResult {
    let input = input.to_lowercase();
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
    let remainder: String = chars[parsed_end..].iter().collect();
    let full_match = parsed_end == n;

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
                let (_path, composed) = word_lattice(&sylls_pinyin, &path_word, &path_char);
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
                    seg_cands.sort_by(|a, b| b.1.cmp(&a.1));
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
            // 只用「完整音节 remainder」查整词，禁止 l→liang/lao… 无限扩展（知道亮/知道老 刷屏根因）
            if dict.char_by_syll.contains_key(remainder.as_str()) {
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
                grp.sort_by(|a, b| b.1.cmp(&a.1)); // 段内降序
                cand.extend(grp);
            }
        }
        // 英文兜底层：u / i / v 无法作为拼音首字母（无对应音节），在候选顶部直接回显
        // 输入字母，允许在中文模式下把 u/i/v 当作英文输入。
        if remainder.chars().count() == 1 && matches!(remainder.as_str(), "u" | "i" | "v") {
            cand.insert(0, (remainder.clone(), u64::MAX));
        }
        if cand.is_empty() {
            // 【v50 乱码】整串一个音节都切不出（parsed_end==0）且长度≥5：判定为连打误触
            // 的乱码（jhlkdjwa / xyzzzzqq / kliqklwjojdialwkjfkla）。旧版把乱码整串作为
            // 唯一候选塞进候选窗，用户按空格直接上屏进正文 = "连续输入乱码"。返回空候选：
            // 候选窗不再显示乱码词；preedit 仍回显输入便于退格；空格/回车透传原文（保留英文）。
            if parsed_end == 0 && full.chars().count() >= 5 {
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
            // 下一音节前缀候选兜底：追加到已解析候选之后，不参与全局权重竞争，
            // 避免"的/到/大"这类超高权重的下一个音节预测反超已解析内容
            // （wozhid 的"的"不再跳首位）。prefix 内部已按 direct 优先、模糊等价殿后。
            if !remainder.is_empty() {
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
        if !full_match && (2..=7).contains(&full_len) {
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
    pin_prefix_words(&mut candidates, &sylls_pinyin, dict);
    inject_tail_words(&mut candidates, &sylls_pinyin, &remainder, dict);
    // 再钉一次：若解析把首段拆碎，用 raw 前缀查词（wozhidao -> 我知道了）
    {
        let raw: String = sylls_pinyin.concat() + &remainder;
        let mut pins: Vec<(usize, String, u64)> = Vec::new();
        let mut seen: std::collections::HashSet<String> =
            candidates.iter().map(|(w, _)| w.clone()).collect();
        // 长前缀优先：zhidaol → 先 知道了/知道，后 治达（zhida）
        let mut pins: Vec<(usize, String, u64)> = Vec::new();
        for k in 4..=raw.len().min(8) {
            let head: &str = &raw[..k];
            if let Some(list) = dict.word_by_pinyin.get(head) {
                // 取【读音与残键相符】的最高权词：列表按权重降序，跳过记错键位的历史
                // 脏词条（nengbun 下的「能不不能」），否则脏词会被永久钉在首位。
                let best = list.iter().find(|(wi, _)| {
                    dict.pinyin_key_plausible(&dict.word_pool[*wi as usize], head)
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


    PinyinResult {
        composition,
        candidates,
        syllables_pinyin: sylls_pinyin,
        remainder,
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

/// 唯一化汉字候选（按已排序的词频，保留首次出现）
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
    let n = digits.len();
    // best[i] = (到达位置 i 的最少段数, 各段长度序列)。偏好：段数更少；段数相同则
    // 段长序列按「前面段更短」优先（lex_lt）。这能在歧义处选对音节边界：
    // 例如 "9694432642"(wozhidaoha) 在 段数同为 4 时，[96,944,326,42](dao+ha) 优于
    // [96,944,3264,2](fang+a)——后者把 "3264" 误并成 fang，下游组词拼不出「我知道哈」。
    // 而 er|gou 这类需要左栏选 er 的场景，由 decode_t9_core 的「延展音节 alts」补全，
    // 不依赖本函数把 37 强行合并成一段。
    let mut best: Vec<Option<(usize, Vec<usize>)>> = vec![None; n + 1];
    best[0] = Some((0, Vec::new()));
    for i in 0..n {
        let cur = match &best[i] {
            Some(c) => c.clone(),
            None => continue,
        };
        let max_l = std::cmp::min(6, n - i);
        for l in 1..=max_l {
            let seg = &digits[i..i + l];
            if dict.syll_by_t9.contains_key(seg) {
                let mut lens = cur.1.clone();
                lens.push(l);
                let cand = (cur.0 + 1, lens);
                let better = match &best[i + l] {
                    None => true,
                    Some(b) => cand.0 < b.0 || (cand.0 == b.0 && lex_lt(&cand.1, &b.1)),
                };
                if better {
                    best[i + l] = Some(cand);
                }
            }
        }
    }
    // 取最长可达 end：从 n 往回第一个 best 非空（避免尾段不可达时截断）
    let mut end = n;
    while end > 0 && best[end].is_none() {
        end -= 1;
    }
    let lens: Vec<usize> = best[end].as_ref().map(|(_, v)| v.clone()).unwrap_or_default();
    let mut sylls = Vec::new();
    let mut pos = 0;
    for l in lens {
        sylls.push(digits[pos..pos + l].to_string());
        pos += l;
    }
    (sylls, digits[end..].to_string())
}

/// 段长序列按「前面段更短」优先（lexicographic less，元素越小越优，等长比较）。
/// 用于 split_t9 的段数相同 tie-break，使音节边界选对（dao+ha 优于 fang+a）。
fn lex_lt(a: &[usize], b: &[usize]) -> bool {
    let k = a.len().min(b.len());
    for i in 0..k {
        if a[i] != b[i] {
            return a[i] < b[i];
        }
    }
    a.len() < b.len()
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
    res.sort_by(|a, b| b.1.cmp(&a.1));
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
    let mut direct: Vec<(String, u64)> = Vec::new();
    let mut fuzzy: Vec<(String, u64)> = Vec::new();
    for (k, chars) in dict.char_by_syll.iter() {
        if k.starts_with(prefix) {
            direct.extend(chars.iter().cloned());
            // 【单键自学习修复】用户词库的学习项写在 `word_by_pinyin` 而非
            // `char_by_syll`，而本函数此前只读后者 → 单个字母的输入永远吃不到
            // 学习权重（用户打 81 次 d→的，首位仍是静态最高频的 都）。
            // 这里对**以 prefix 开头的音节**补取该音节键下的词：
            //   · 键 k 恰为单音节（如 "de"）时，其下只能是单字，正是需要的；
            //   · 学习权重 1e9 量级，经下方 sort_by 自然浮到最前，
            //     unique_chars 去重时也会保留权重更高的那一份。
            // 开销可控：只多查以 prefix 开头的少数音节（"d" 约 30 个），不扫全表。
            if let Some(ws) = dict.word_by_pinyin.get(k) {
                for (wi, w) in ws.iter() {
                    direct.push(dict.word_at(*wi, *w));
                }
            }
        } else if !dict.fuzzy_syll_map.is_empty() {
            // 模糊拼音：k 的等价音节若以 prefix 开头，也把 k 的汉字加入候选。
            if let Some(alts) = dict.fuzzy_syll_map.get(k) {
                if alts.iter().any(|a| a.starts_with(prefix)) {
                    fuzzy.extend(chars.iter().cloned());
                }
            }
        }
    }
    // 【非确定性修复】char_by_syll 是 HashMap，迭代序每进程随机；等权汉字
    // （连/老 这类同静态词频）的相对顺序=迭代序 ⇒ 单键候选第 7/8 位跨进程跳。
    // 等权按字定序，完全确定。
    direct.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    direct = unique_chars(direct);
    fuzzy.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    fuzzy = unique_chars(fuzzy);
    direct.extend(fuzzy);
    direct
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
    // 校验每个字母都能作为某音节的（首个字母），并分桶收集各字母的候选音节。
    let mut buckets: Vec<Vec<&String>> = Vec::with_capacity(letters.len());
    let mut combos: usize = 1;
    for &c in &letters {
        if !c.is_ascii_lowercase() {
            return Vec::new();
        }
        let b: Vec<&String> = dict.syll_set.iter().filter(|s| s.starts_with(c)).collect();
        if b.is_empty() {
            return Vec::new();
        }
        combos = combos.saturating_mul(b.len());
        if combos > 4096 {
            return Vec::new(); // 组合爆炸（如 "wwwwww"）不进入简拼，避免卡键
        }
        buckets.push(b);
    }
    let mut out: Vec<(String, u64)> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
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
            if dict.char_by_syll.contains_key(&sub) {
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
fn t9_compose(sylls: &[String], dict: &Dict) -> (String, Vec<(String, u64)>) {
    let m = sylls.len();
    if m == 0 {
        return (String::new(), Vec::new());
    }
    const MAX_W: usize = 8;
    // 词路径大奖励：单字权重 ln 累积（高频字可达 17+）会压过词权重 ln+6，
    // 导致 Viterbi 永远拼单字（744542688 -> 是里按突 而非 实际凹凸）。
    // 词路径必须获得远超单字路径的奖励，多字词才可能胜出。
    const WORD_BONUS: f64 = 1_000_000_000.0;
    let mut best: Vec<f64> = vec![f64::NEG_INFINITY; m + 1];
    let mut back: Vec<Option<(usize, String, u64)>> = vec![None; m + 1];
    best[0] = 0.0;
    for i in 0..m {
        if best[i] == f64::NEG_INFINITY {
            continue;
        }
        for k in 1..=MAX_W.min(m - i) {
            let (text, wt, score) = if k >= 2 {
                let key: String = sylls[i..i + k].concat();
                match dict.word_by_t9.get(&key).and_then(|l| l.first()) {
                    Some((wi, ww)) => (
                        dict.word_pool[*wi as usize].clone(),
                        *ww,
                        best[i] + (*ww as f64).ln().max(0.0) + WORD_BONUS,
                    ),
                    None => continue,
                }
            } else {
                let s = &sylls[i];
                let entry = dict
                    .char_by_t9
                    .get(s)
                    .or_else(|| dict.char_by_syll.get(s));
                match entry.and_then(|l| l.first()) {
                    Some((c, cw)) => (
                        c.clone(),
                        *cw,
                        best[i] + (*cw as f64).ln().max(0.0),
                    ),
                    None => continue,
                }
            };
            if score > best[i + k] {
                best[i + k] = score;
                back[i + k] = Some((i, text, wt));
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
    (composed, path)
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
    // 打分：多字词数量优先（词库组合 > 单字拼凑），其次权重和。
    // 例：744542688 的 实际凹凸(2 词) 应胜过 时间图(时间+单字图)。
    // 多字词数量奖励必须远超权重差（单字权重和可达数千万，1e6 会被压过）。
    const MULTI_BONUS: f64 = 1_000_000_000_000_000.0;
    let mut best: Option<(String, u64)> = None;
    let mut best_score = f64::NEG_INFINITY;
    let mut extras: Vec<(String, u64)> = Vec::new();
    for p in &plans {
        let (composed, path) = t9_compose(p, dict);
        // 收集该切分组合路径中的全部多字词（如 里凹凸 的 path 含 凹凸），
        // 供候选区单独呈现（锁定 shi 后用户可直接选 凹凸）。
        for (w, wt) in &path {
            if w.chars().count() >= 2 && !extras.iter().any(|(x, _)| x == w) {
                extras.push((w.clone(), *wt));
            }
        }
        if composed.is_empty() || !path.iter().any(|(w, _)| w.chars().count() >= 2) {
            continue;
        }
        let multi = path.iter().filter(|(w, _)| w.chars().count() >= 2).count();
        // 只统计多字词权重：单字是填充位，其高频权重（如 大=1e7）会压过真实词的
        // 权重和，导致 大你啊哦(wt_sum 1490万) 压过 蛋糕(81万) 成为最优组合。
        let wsum: u64 = path
            .iter()
            .filter(|(w, _)| w.chars().count() >= 2)
            .map(|(_, wt)| *wt)
            .sum();
        let wt_sum: u64 = path.iter().map(|(_, wt)| *wt).sum();
        let score = multi as f64 * MULTI_BONUS + wsum as f64;
        if score > best_score {
            best_score = score;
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
                if let Some((wi, wt)) = list.first() {
                    let w = &dict.word_pool[*wi as usize];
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
            // 动态合成整句/关联组词不在词库拼音表（word_to_pinyin 无记录），
            // 视为与当前分词兼容，直接按最低匹配分保留，避免整句被误过滤。
            None => min_match as i32,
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
fn syll_equiv(dict: &Dict, a: &str, b: &str) -> bool {
    if a == b {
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
pub fn decode_t9_forced(digits: &str, forced: &[String], dict: &Dict) -> T9Result {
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
            let (rs, rp) = split_t9(rest, dict);
            rebuilt.extend(rs);
            return decode_t9_core(rebuilt, rp, forced, dict);
        }
    }
    let (sylls, pending) = split_t9(&cleaned, dict);
    decode_t9_core(sylls, pending, forced, dict)
}

/// 九键解码核心（已切分后）：与 `decode_t9_forced` 共享，供"按完整读音重切分"复用。
/// `sylls` 为各段数字串，`pending` 为进行中尾音节数字，`forced` 为按段强制拼音。
fn decode_t9_core(sylls: Vec<String>, pending: String, forced: &[String], dict: &Dict) -> T9Result {
    // 前缀连续锁定段（用户在左侧已选定的拼音段）：这些段不再参与整词匹配/自动选音，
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
    let match_sylls: Vec<String> = if all_locked { sylls.clone() } else { free.clone() };
    let joined = match_sylls.concat();
    // 在音节数字段序列上做最大匹配组词：整串非词典词（如 wozhidaoha）时，
    // 也能把子词拼出（我知道 + 哈），不退化成单字候选。
    // 单音节（m<=1）不在此组词，沿用旧的 char_by_t9 单字候选，避免把单字当整词。
    let mut words = if match_sylls.is_empty() || match_sylls.len() == 1 {
        Vec::new()
    } else {
        // 1) 词优先 Viterbi 求最优整句组词（如 我想吃饭了 压过 我想吃+犯+了）。
        //    多字词额外加 SPAN_BONUS，稳定压过其等价单字组合。
        let (composed, _p) = t9_compose(&match_sylls, dict);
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
                for (wi, wt) in list.iter().take(whole_limit) {
                    let w = &dict.word_pool[*wi as usize];
                    if whole_seen.insert(w.clone()) {
                        ws.push((w.clone(), wt.saturating_add(u64::MAX / 2)));
                    }
                }
            }
        }
        // Viterbi 合成整句：仅当它【不是】整串短语时才置顶（否则上面已加入）。
        // 避免无意义的合成短语(我只到了)压过真实整串短语(我知道了)。
        let composed_is_whole = ws.iter().any(|(w, _)| w == &composed);
        if !composed_is_whole {
            ws.push((composed.clone(), u64::MAX / 4));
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
        // shi|ji|ao|tu -> 实际凹凸）补进候选。权重与整串短语同级，由 rank 读音
        // 匹配决定最终次序（自动分词读音匹配的词仍在前）。
        if let Some((ew, ewt, extras)) = enum_t9_compose(&joined, dict) {
            if !ws.iter().any(|(w, _)| w == &ew) {
                ws.push((ew.clone(), ewt.saturating_add(u64::MAX / 4)));
            }
            // 组合路径中的独立多字词（凹凸）也加入候选，供直接选词上屏
            for (xw, xwt) in extras {
                if xw != ew && !ws.iter().any(|(w, _)| w == &xw) {
                    ws.push((xw, xwt.saturating_add(u64::MAX / 4)));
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

    // top 词的拼音，但仅当音节数 == 匹配段数时才采用（避免被同数字串的多音节词
    // 干扰，例如 94264 既可能是单音节 zhang，也可能是多音节 xia+ni）。
    // 已锁定段（前 locked_n 段）用 forced 拼音，不参与 top 词拼音匹配。
    let top_pinyin: Vec<String> = words
        .first()
        .and_then(|(w, _)| dict.word_to_pinyin.get(w))
        .map(|(p, _)| p.split_whitespace().map(|s| s.to_string()).collect::<Vec<_>>())
        .filter(|v| v.len() == match_sylls.len() || v.len() == sylls.len())
        .unwrap_or_default();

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
        let mut letters: Vec<String> =
            t9_key_letters(first).iter().map(|s| s.to_string()).collect();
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
        let (r_active, r_forced): (Vec<String>, Vec<String>) = if all_locked {
            (active.clone(), seg_forced.clone())
        } else {
            (active[locked_n..].to_vec(), seg_forced[locked_n..].to_vec())
        };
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
    let words = if locked_n == 1 && free.len() >= 2 {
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
                                .map_or(false, |s| syll_equiv(dict, &active[i], s))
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
                        grp.sort_by(|a, b| b.1.cmp(&a.1));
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
                    active_others.extend(c.iter().cloned());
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
                            rest_others.extend(c.iter().cloned());
                        }
                    }
                }
            }
        }
        // 【九键·从左到右】selected 在收集时已**按段序分组**排好（见上方 per-group sort），
        // 此处**不能**再全局按词频排序 —— 那会把段序重新打乱（yi 段的 一/以 会跑到最前）。
        active_others.sort_by(|a, b| b.1.cmp(&a.1));
        rest_others.sort_by(|a, b| b.1.cmp(&a.1));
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
                        grp.sort_by(|a, b| b.1.cmp(&a.1));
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
                    active_others.extend(c.iter().cloned());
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
                            rest_others.extend(c.iter().cloned());
                        }
                    }
                }
            }
        }
        // 【九键·从左到右】selected 在收集时已**按段序分组**排好（见上方 per-group sort），
        // 此处**不能**再全局按词频排序 —— 那会把段序重新打乱（yi 段的 一/以 会跑到最前）。
        active_others.sort_by(|a, b| b.1.cmp(&a.1));
        rest_others.sort_by(|a, b| b.1.cmp(&a.1));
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
        // 单字母：本段每键的候选字母（key_len=1）
        for &k in &kchars {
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
        let dir = Path::new("yuyanime/yuyansdk/src/main/assets/decoder");
        Dict::from_rime_dict_dir(dir)
    }

    /// 自定义短语：`custom_phrases.dict.yaml` 中 `hz -> 好的` 必须随引擎加载，
    /// 输入 hz 时速记码置顶；合法拼音编码（nihao）同时进入整词层与九键整词索引。
    #[test]
    fn test_custom_phrases_surface() {
        let src = Path::new("yuyanime/yuyansdk/src/main/assets/decoder");
        let tmp = std::env::temp_dir().join("dada_custom_phrase_test");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        for f in ["8105.dict.yaml", "base.dict.yaml"] {
            std::fs::copy(src.join(f), tmp.join(f)).unwrap();
        }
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
        // 纯单声母重复输入（如 "hhhh"）：直接出该首字母的首位单字组合（h→或→或或或…），
        // 不再只剩原样回显；w→我→我我我。
        for (inp, ch) in [("hhhhh", '或'), ("wwwww", '我'), ("ssss", '是')] {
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
                    .all(|(w, _)| w.chars().count() <= 2 || !w.chars().all(|c| c == '或')),
                "{} 不应含 或 长重复候选: {:?}",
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
        assert_eq!(r.composition, "呜呼起飞", "composition={:?}", r.composition);
        // 整句层：整串组词置顶
        let first = r.candidates.first().map(|(w, _)| w.as_str()).unwrap_or("");
        assert_eq!(first, "呜呼起飞", "wuhuqifei 首候选应为整串组词: {:?}",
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
        // 自动分词一致性：测试词库中 326426 自动分词为 [dan, gao]（蛋糕 高频），
        // 候选须与自动选中的 top 拼音一致 -> 蛋糕 保留、发面(fa mian) 被滤除。
        let r2 = decode_t9("326426", &dict);
        assert!(
            r2.words.iter().any(|(w, _)| w == "蛋糕"),
            "自动分词应为 dan|gao，蛋糕 应在候选: {:?}",
            r2.words
        );
        assert!(
            !r2.words.iter().any(|(w, _)| w == "发面"),
            "自动分词 dan|gao 时 发面(fa mian) 应被滤除: {:?}",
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
        assert!(
            r.words.iter().any(|(w, _)| w == "我想吃"),
            "九键应暴露前缀词 我想吃 供选词: {:?}",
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
        // 1) 424242 默认贪心切成 [424,242]（hai cha），但每段额外读音里必须有短音 "ha"（覆盖 2 键），
        //    点它 → 整串重切成 [ha,ha,ha] → 哈哈哈。
        let r = decode_t9("424242", &dict);
        assert!(
            r.seg_extra.first().map_or(false, |ex| ex.contains(&("ha".to_string(), 2))),
            "seg0 缺少短音 ha(2)：{:?}",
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

        // 2) "ming"(6464)：active 读音为 ming，段内短音有 mi/ni，且含单字母
        let rm = decode_t9("6464", &dict);
        assert_eq!(rm.syllables.first().map(|s| s.first().map(|x| x.as_str())).flatten(), Some("ming"));
        let ex0 = rm.seg_extra.first().cloned().unwrap_or_default();
        assert!(
            ex0.contains(&("mi".to_string(), 2)) && ex0.contains(&("ni".to_string(), 2)),
            "ming 段缺少短音 mi/ni(2)：{:?}",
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
        let dict = load_dict();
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
        let dict = load_dict();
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
        let r2 = decode_t9_forced("744542688", &["shi", "", ""].iter().map(|s| s.to_string()).collect::<Vec<_>>(), &dict);
        assert!(
            r2.words.iter().any(|(w, _)| w == "凹凸"),
            "锁定 shi 后应出 凹凸：{:?}",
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
}
