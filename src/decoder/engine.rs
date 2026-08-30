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
            for (wt, ww) in words.iter() {
                cands.push((wt.clone(), *ww));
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
                    for (w, wt) in ws.iter() {
                        cands.push((w.clone(), *wt));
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
                    for (wt, ww) in words.iter() {
                        cands.push((wt.clone(), *ww));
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
    cands.sort_by(|a, b| b.1.cmp(&a.1));
    Some((comp, unique_chars(cands)))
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
                    dict.word_by_pinyin.get(&key).and_then(|l| l.first().cloned())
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
                // ① 整句层：整串组词结果置顶（word_lattice 合成的完整词句）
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
                // 【首音节单字前置】第一音节的单字候选紧跟整句层、排在连续子串词
                // （为啥）之前：输入 naweisha 时 那/哪/拿 直接可用，不再被 为啥 顶到
                // 后面（"跳过了第一位 na"）。其余音节的单字仍放在 span 层之后。
                if !sylls_pinyin.is_empty() {
                    push_seg(&mut cands, &mut seen, &sylls_pinyin[0]);
                }
                // 枚举所有连续音节子串匹配到的词典词（整串/前缀/中段/后缀）
                let mut spans: Vec<(usize, String, u64)> = Vec::new();
                for i in 0..m {
                    let mut key = String::new();
                    for j in i..m {
                        key.push_str(&sylls_pinyin[j]);
                        if let Some(list) = dict.word_by_pinyin.get(&key) {
                            for (w, wt) in list {
                                if w.chars().count() > 1 {
                                    spans.push((j - i + 1, w.clone(), *wt));
                                }
                            }
                        }
                    }
                }
                // 长 span 优先，同 span 内词频优先
                spans.sort_by(|a, b| b.0.cmp(&a.0).then(b.2.cmp(&a.2)));
                for (_len, w, wt) in spans {
                    if seen.insert(w.clone()) {
                        cands.push((w.clone(), u64::MAX / 2 + wt));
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
                // ② 分词层：其余音节的单字候选（第一音节已在整句层后提前给出）
                for seg in &sylls_pinyin[1..] {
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
            for s in dict.syll_set.iter() {
                if s.starts_with(&remainder) {
                    let key = format!("{}{}", pinyin_so_far, s);
                    if let Some(words) = dict.word_by_pinyin.get(&key) {
                        for (w, wt) in words.iter().take(6) {
                            cand.push((w.clone(), u64::MAX / 2 + *wt));
                        }
                    }
                }
            }
            // 直接按【原始部分输入】查用户词（如 wuh → 芜湖）：旧版自学习把"部分输入
            // 的选择"记在不完整键上（wuh、wozhi…），整串续接词查询只认完整音节拼出的
            // key，永远查不到。这里对不完整键兜底查询，兼容旧数据，让历史选择也能顶上来。
            let raw_key = format!("{}{}", pinyin_so_far, remainder);
            if let Some(words) = dict.word_by_pinyin.get(&raw_key) {
                for (w, wt) in words.iter().take(6) {
                    cand.push((w.clone(), u64::MAX / 2 + *wt));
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
                dict.word_by_pinyin.get(&key).and_then(|l| l.first().cloned())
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
        for seg in &sylls_pinyin {
            if let Some(chars) = dict.char_by_syll.get(seg) {
                cand.extend(chars.iter().cloned());
            }
        }
        // 英文兜底层：u / i / v 无法作为拼音首字母（无对应音节），在候选顶部直接回显
        // 输入字母，允许在中文模式下把 u/i/v 当作英文输入。
        if remainder.chars().count() == 1 && matches!(remainder.as_str(), "u" | "i" | "v") {
            cand.insert(0, (remainder.clone(), u64::MAX));
        }
        if cand.is_empty() {
            if !remainder.is_empty() {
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
            cand.sort_by(|a, b| b.1.cmp(&a.1));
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
        dict.word_by_t9.get(&t9).cloned().unwrap_or_default()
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
    if chs.len() < 2 || !chs.iter().all(|&c| c == first) {
        return Vec::new();
    }
    // 纯单声母重复输入（sylls 空，如 "hhhhh"）：用该首字母的首位单字重复。
    if sylls.is_empty() {
        if chs.len() < 3 {
            return Vec::new();
        }
        let pc = prefix_syll_candidates(&first.to_string(), dict);
        let Some((c, _)) = pc.first() else {
            return Vec::new();
        };
        let total = chs.len();
        let mut out = vec![(c.repeat(total), u64::MAX / 4)];
        if total > 2 {
            out.push((c.repeat(total - 1), u64::MAX / 4 - 1));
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
    let total = sylls.len() + chs.len();
    let mut out = vec![(c.repeat(total), u64::MAX / 4)];
    if total > 2 {
        out.push((c.repeat(total - 1), u64::MAX / 4 - 1));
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
fn prefix_syll_candidates(prefix: &str, dict: &Dict) -> Vec<(String, u64)> {
    if prefix.is_empty() {
        return Vec::new();
    }
    let mut direct: Vec<(String, u64)> = Vec::new();
    let mut fuzzy: Vec<(String, u64)> = Vec::new();
    for (k, chars) in dict.char_by_syll.iter() {
        if k.starts_with(prefix) {
            direct.extend(chars.iter().cloned());
        } else if !dict.fuzzy_syll_map.is_empty() {
            // 模糊拼音：k 的等价音节若以 prefix 开头，也把 k 的汉字加入候选。
            if let Some(alts) = dict.fuzzy_syll_map.get(k) {
                if alts.iter().any(|a| a.starts_with(prefix)) {
                    fuzzy.extend(chars.iter().cloned());
                }
            }
        }
    }
    direct.sort_by(|a, b| b.1.cmp(&a.1));
    direct = unique_chars(direct);
    fuzzy.sort_by(|a, b| b.1.cmp(&a.1));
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
            for (w, wt) in words.iter().take(3) {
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
    out.sort_by(|a, b| b.1.cmp(&a.1));
    // 首字母简拼也给出"第一个首字母"的单字兜底（如 wh -> 我/无/五/物），
    // 保证至少能出字；排在整词之后。
    for (c, w) in prefix_syll_candidates(&letters[0].to_string(), dict) {
        if seen.insert(c.clone()) {
            out.push((c.clone(), w));
        }
    }
    out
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
    const SPAN_BONUS: f64 = 6.0;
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
                    Some((w, ww)) => (
                        w.clone(),
                        *ww,
                        best[i] + (*ww as f64).ln().max(0.0) + SPAN_BONUS,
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

/// 九键首位置多长度前缀词：从音节序列起点 0 起，枚举长度 2..=m 的词典多字词
/// （如 [wo,xiang,chi,fan,le] -> 我想吃(3)/我想(2)），并补上起点单字（我）。
/// 供候选区按任意粒度选词：用户选 "我想吃" 后消费 3 音节、保留 "饭了" 续打；
/// 选 "我" 后保留 "想吃…" 续打。配合 `consumeT9Word` 实现"灵活组词"。
fn prefix_t9_words(sylls: &[String], dict: &Dict) -> Vec<(String, u64)> {
    let m = sylls.len();
    let mut out: Vec<(String, u64)> = Vec::new();
    for k in 2..=m {
        let key: String = sylls[0..k].concat();
        if let Some(list) = dict.word_by_t9.get(&key) {
            if let Some((w, wt)) = list.first() {
                out.push((w.clone(), *wt));
            }
        }
    }
    // 起点单字（允许先选单字再续打）
    if let Some(list) = dict.char_by_t9.get(&sylls[0]) {
        if let Some((c, wt)) = list.first() {
            out.push((c.clone(), *wt));
        }
    } else if let Some(list) = dict.char_by_syll.get(&sylls[0]) {
        if let Some((c, wt)) = list.first() {
            out.push((c.clone(), *wt));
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
/// 仅当 forced 含非空段或 pending_prefix 非空时启用，纯自动保持原词频排序不变。
fn rank_words_by_active(
    words: Vec<(String, u64)>,
    active: &[String],
    seg_forced: &[String],
    dict: &Dict,
    pending_prefix: Option<&str>,
) -> Vec<(String, u64)> {
    let mut scored: Vec<(String, u64, i32)> = words
        .into_iter()
        .map(|(w, wt)| {
            let score = dict
                .word_to_pinyin
                .get(&w)
                .map(|(p, _)| {
                    let sylls_p: Vec<&str> = p.split_whitespace().collect();
                    let mut cnt = 0;
                    for (i, a) in active.iter().enumerate() {
                        // 仅当用户显式强制了本段拼音时才计入匹配
                        if seg_forced.get(i).map_or(false, |f| !f.is_empty())
                            && sylls_p.get(i).map_or(false, |s| *s == a)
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
                })
                .unwrap_or(0);
            (w, wt, score)
        })
        .collect();
    scored.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.1.cmp(&a.1)));
    scored.into_iter().map(|(w, wt, _)| (w, wt)).collect()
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
    let (sylls, pending) = split_t9(&cleaned, dict);
    decode_t9_core(sylls, pending, forced, dict)
}

/// 九键解码核心（已切分后）：与 `decode_t9_forced` 共享，供"按完整读音重切分"复用。
/// `sylls` 为各段数字串，`pending` 为进行中尾音节数字，`forced` 为按段强制拼音。
fn decode_t9_core(sylls: Vec<String>, pending: String, forced: &[String], dict: &Dict) -> T9Result {
    let joined = sylls.concat();
    // 在音节数字段序列上做最大匹配组词：整串非词典词（如 wozhidaoha）时，
    // 也能把子词拼出（我知道 + 哈），不退化成单字候选。
    // 单音节（m<=1）不在此组词，沿用旧的 char_by_t9 单字候选，避免把单字当整词。
    let words = if sylls.is_empty() || sylls.len() == 1 {
        Vec::new()
    } else {
        // 1) 词优先 Viterbi 求最优整句组词（如 我想吃饭了 压过 我想吃+犯+了）。
        //    多字词额外加 SPAN_BONUS，稳定压过其等价单字组合。
        let (composed, _p) = t9_compose(&sylls, dict);
        // 2) 首位置多长度前缀词（我想吃饭了 / 我想吃 / 我想 / 我），
        //    供用户按任意粒度选词续打（选 我想吃 后保留 饭了 继续，选 我 后保留 想吃…）。
        let prefix = prefix_t9_words(&sylls, dict);
        // 整串词典短语（完整解读）：用户连续输入一整串时，能完整匹配整串的短语
        // 几乎总是其想要的解读（如 9694432653 -> 我知道了），应置顶，
        // 压过 Viterbi 可能合成的【无意义整句】（如 我只到了）——后者是单字拼凑、
        // 不在词库中，不该喧宾夺主。
        // 模糊拼音扩展：joined 也可能对应等价数字串的整词（如 z=zh 时 94 可对应 9）。
        let mut whole_keys = vec![joined.clone()];
        if let Some(alts) = dict.fuzzy_t9_map.get(&joined) {
            whole_keys.extend(alts.iter().cloned());
        }
        let mut whole_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut ws: Vec<(String, u64)> = Vec::new();
        for key in &whole_keys {
            if let Some(list) = dict.word_by_t9.get(key) {
                for (w, wt) in list.iter().take(20) {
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
            let seg_pys: Vec<String> = sylls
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
        ws.sort_by(|a, b| b.1.cmp(&a.1));
        unique_chars(ws)
    };

    // top 词的拼音，但仅当音节数 == 段数时才采用（避免被同数字串的多音节词
    // 干扰，例如 94264 既可能是单音节 zhang，也可能是多音节 xia+ni）。
    let top_pinyin: Vec<String> = words
        .first()
        .and_then(|(w, _)| dict.word_to_pinyin.get(w))
        .map(|(p, _)| p.split_whitespace().map(|s| s.to_string()).collect::<Vec<_>>())
        .filter(|v| v.len() == sylls.len())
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
        let seg_pinyin = dict
            .char_by_t9
            .get(s)
            .and_then(|cs| cs.first())
            .and_then(|(c, _)| dict.word_to_pinyin.get(c).map(|(p, _)| p.clone()));
        let a = seg_forced
            .get(i)
            .filter(|f| {
                !f.is_empty()
                    && (dict.char_by_syll.contains_key(f.as_str())
                        || dict.syll_to_t9.contains_key(f.as_str()))
            })
            .cloned()
            .or_else(|| top_pinyin.get(i).cloned())
            .or_else(|| seg_pinyin)
            .or_else(|| exact_alts.first().cloned())
            .unwrap_or_else(|| s.clone());
        active.push(a);
    }

    // 进行中尾音节的候选首字母（如 pending="4" -> [h, g, i]）
    let pending_alts: Vec<String> = if !pending.is_empty() {
        let first = pending.chars().next().unwrap_or('0');
        t9_key_letters(first).iter().map(|s| s.to_string()).collect()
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
    let words = if seg_forced.iter().any(|f| !f.is_empty()) || !pending_forced.is_empty() {
        let pp = if pending_forced.is_empty() {
            None
        } else {
            Some(pending_forced.as_str())
        };
        rank_words_by_active(words, &active, &seg_forced, dict, pp)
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
        let mut c = if pending.chars().count() == 1 && !letter.is_empty() {
            prefix_syll_candidates(&letter, dict)
        } else {
            prefix_chars(&pending, dict)
        };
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
        c
    } else {
        // 已完成段候选汉字：
        // 用户显式选中的音节(seg_forced 非空段)对应汉字优先置顶（如 94264 选 zhang
        // 后先显示 张长章…，而非按全局词频让 xiang 的 想向相… 混到前面）；
        // 其余未选中段的备选音节汉字放在其后，两组均按词频排序。
        // 全部未选(seg_forced 全空)时 selected 为空，等价于旧的全局合并行为。
        let mut selected: Vec<(String, u64)> = Vec::new();
        let mut others: Vec<(String, u64)> = Vec::new();
        for (i, alts) in seg_alts.iter().enumerate() {
            let forced = seg_forced.get(i).filter(|f| !f.is_empty());
            if let Some(f) = forced {
                if let Some(c) = dict.char_by_syll.get(f.as_str()) {
                    selected.extend(c.iter().cloned());
                }
            } else {
                for s in alts {
                    if let Some(c) = dict.char_by_syll.get(s) {
                        others.extend(c.iter().cloned());
                    }
                }
            }
        }
        selected.sort_by(|a, b| b.1.cmp(&a.1));
        others.sort_by(|a, b| b.1.cmp(&a.1));
        let mut out = unique_chars(selected);
        let mut seen: std::collections::HashSet<String> =
            out.iter().map(|(c, _)| c.clone()).collect();
        for (c, w) in unique_chars(others) {
            if seen.insert(c.clone()) {
                out.push((c, w));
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
            comp_parts.push(pending_top.clone());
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
    let mut seg_starts: Vec<usize> = Vec::with_capacity(sylls.len());
    {
        let mut acc = 0usize;
        for s in &sylls {
            seg_starts.push(acc);
            acc += s.chars().count();
        }
    }
    let mut seg_extra: Vec<Vec<(String, usize)>> = Vec::new();
    for (i, s) in sylls.iter().enumerate() {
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
            for letter in t9_key_letters(k) {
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
        let next_len = sylls.get(i + 1).map_or(0, |n| n.chars().count());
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
        assert!(
            top.iter().position(|w| w == "😂").unwrap_or(99) < 4,
            "😂 应靠前（整词层后）: {:?}",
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
        // 分词层：后段音节候选（允许对每个分词单独选择）
        assert!(
            r.candidates.iter().any(|(w, _)| w == "起" || w == "气" || w == "器"),
            "wuhuqifei 应含后段音节 qi 候选: {:?}",
            &r.candidates.iter().take(30).collect::<Vec<_>>()
        );
        assert!(
            r.candidates.iter().any(|(w, _)| w == "飞" || w == "非" || w == "肥"),
            "wuhuqifei 应含后段音节 fei 候选: {:?}",
            &r.candidates.iter().take(40).collect::<Vec<_>>()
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
        assert!(
            r.candidates.iter().any(|(w, _)| w == "好" || w == "号" || w == "毫"),
            "nihao 应含后段音节 hao 候选: {:?}",
            &r.candidates.iter().take(20).collect::<Vec<_>>()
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
}
