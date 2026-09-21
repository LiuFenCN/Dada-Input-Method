//! 词典索引：从 Rime 的 cn_dicts/*.dict.yaml 构建内存索引
//!
//! 复用现有 rime-ice 词库数据（~190 万行），按词频截断后生成：
//! - syll_set:          所有合法拼音音节集合
//! - char_by_syll:      音节 -> Top-N 汉字(+词频)
//! - syll_by_t9:        T9 数字串 -> 该串能表示的合法音节（精确匹配）
//! - char_by_t9:        T9 数字串 -> Top-N 汉字（单音节候选）
//! - word_by_pinyin:    连续拼音(去空格) -> Top-N 词(+词频)  （全拼用词）
//! - word_by_t9:        T9 数字串 -> Top-N 词(+词频)          （九键用词）

use crate::decoder::keypad::pinyin_to_t9;
use std::collections::{HashMap, HashSet};
use std::path::Path;

#[derive(Default)]
pub struct Dict {
    pub syll_set: std::collections::HashSet<String>,
    pub char_by_syll: HashMap<String, Vec<(String, u64)>>,
    pub syll_by_t9: HashMap<String, Vec<String>>,
    /// 拼音音节 -> 其九键数字串（如 "ha" -> "42"）。用于"按完整读音重切分"：
    /// 用户在左栏点选某读音(可能把一段拆成多音节)时，反推数字分段并重解码。
    pub syll_to_t9: HashMap<String, String>,
    pub char_by_t9: HashMap<String, Vec<(String, u64)>>,
    /// 【哒哒输入法-内存优化】词字符串池：word_by_pinyin / word_by_t9 的多字词
    /// 字符串唯一存储于此，索引表只存 (u32 池索引, 权重)——同一个词不再在
    /// 多张索引表里各克隆一份 String（55 万词 × 2 表 × ~40B ≈ 省 100MB+ native
    /// 内存，降低系统 LMK 杀输入法进程概率）。
    pub word_pool: Vec<String>,
    pub word_by_pinyin: HashMap<String, Vec<(u32, u64)>>,
    pub word_by_t9: HashMap<String, Vec<(u32, u64)>>,
    /// 词 -> (带空格拼音, 词频)：解码时反推九键顶部拼音串（按词频取最高频拼音）。
    pub word_to_pinyin: HashMap<String, (String, u64)>,
    /// 自定义短语：编码(小写字母/数字) -> 短语列表（来自 custom_phrases.dict.yaml）。
    /// 全拼输入时按原始输入串精确命中（如 `hz` -> 好的），速记码置顶于候选。
    pub word_by_code: HashMap<String, Vec<(String, u64)>>,
    /// emoji/颜文字：拼音关键词 -> 表情列表（内置默认表 + emoji.dict.yaml 追加）。
    /// 全拼输入命中关键词时（如 haha -> 😂），附在整词层之后、单字之前。
    pub emoji_by_key: HashMap<String, Vec<(String, u64)>>,
    /// 笔画：字符 + 其 h/s/p/n/z 笔画序列（来自 stroke.dict.yaml）
    pub stroke_entries: Vec<(char, String)>,
    /// 五笔 86：(编码, 词, 词频)，按编码字典序升序、同码词频降序，供前缀二分
    /// （来自 wubi86.dict.yaml，单字与词组同表）
    pub wubi_entries: Vec<(String, String, u64)>,
    /// 英文：(小写, 原样, 词频) 词表（来自 en.dict.yaml / en_ext.dict.yaml）。
    /// 词频来自词库第三列（sort: by_weight，权重越高越常用），英文候选排序用。
    pub english_words: Vec<(String, String, u64)>,
    /// 英文自学习词：(小写, 原样, 选中次数)。用户选中的英文词（含带空格/撇号词），
    /// decode_english 精确/前缀命中时置顶（优先于静态词表，词频=选中次数）。
    pub english_extra: Vec<(String, String, u64)>,
    /// 常用字集合（笔画候选优先展示）
    pub known_common: HashSet<char>,
    /// 单字权重：字 -> 各读音下的最大词频。用于笔画等"无频次索引"的候选排序
    /// （`known_common` 是二值标记，而 8105 字表连生僻的扩展 A 区字都收录，
    /// 仅靠它排序等于不排序，故必须用真实词频）。
    pub char_weight: HashMap<char, u64>,
    /// 模糊拼音：精确音节 -> 等价音节列表（含自身），供全拼与九键候选扩展。
    pub fuzzy_syll_map: HashMap<String, Vec<String>>,
    /// 模糊拼音：T9 数字串 -> 等价目标数字串列表（不含自身），供九键整词查询扩展。
    pub fuzzy_t9_map: HashMap<String, Vec<String>>,
    /// 字间关联度（bigram）：前字 -> 后字 -> 共现强度。
    /// 词/句子只是字的组合，记录字间关联比堆积整词更省更通用：
    /// 由基础词库（多字词相邻字对）静态种子 + 个人词库自学习动态叠加，
    /// 任意不在词典里的新组合也能据此即时拼出（见 `engine::assoc_compose`）。
    pub assoc: HashMap<char, HashMap<char, u64>>,
    /// 用户自学习词的字串索引：连续拼音子串(去空格) -> (汉字子串, 权重)。
    /// 学习「星露谷物语」(xing lu gu wu yu) 后，打 xinglugu 直接命中「星露谷」、
    /// wuyu 命中「物语」——解决"短拼音与已学长词不匹配"（自学习词不必等整串重拼，
    /// 前缀/中段/后缀子串都能直接命中；与 `assoc` 大词库方案互补）。
    pub user_substr: HashMap<String, Vec<(String, u64)>>,
    /// 九键按键字母偏好：按键数字 -> 字母 -> 使用次数。
    /// 用户在九键按 5 后点选 l（而非默认 j），累计 l 的偏好；`pending_alts`
    /// 候选字母排序时按此频率降序（选 l 多 → 按 5 默认先出 l）。
    /// 来源：UserDict 的 t9 表 "L{数字}" 特殊键（word 为单字母）。
    pub t9_letter_freq: HashMap<char, HashMap<char, u64>>,
}

const CHAR_PER_T9: usize = 60;
/// 每拼音/数字串索引的最大词数：词库加载后全量 HashMap 结构膨胀达 10-30 倍，
/// WORD_PER_KEY=200 使 native 堆吃 800MB（Android 输入法卡死/被杀根因）。
/// 单字候选（char_by_syll）不截断仍全量；整词候选 60 词/键已足够（九键整词
/// 通常只有几个到几十个），低频词退化为单字候选仍可达。
const WORD_PER_KEY: usize = 60;
/// 每个拼音子串最多保留的词典长词子串数（按词频降序截断，控制噪声）。
const SUBSTR_PER_KEY: usize = 12;

/// 是否跳过五笔码表加载：Android 端无五笔键盘，跳过省 ~25MB native 内存。
/// Windows 端在加载前显式 set_skip_wubi(false) 保持全量五笔能力。
static SKIP_WUBI: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn set_skip_wubi(v: bool) {
    SKIP_WUBI.store(v, std::sync::atomic::Ordering::Relaxed);
}
fn skip_wubi() -> bool {
    SKIP_WUBI.load(std::sync::atomic::Ordering::Relaxed)
}

/// 可选分类词库：设置程序「词库管理」页可开关。
/// 数据文件放在词典目录下，文件名 `{id}.dict.yaml`；未显式设置启用列表时默认全部启用
/// （Android 端未接入开关前同样受益）。词频给的较低（10..60），保证常用字词仍优先。
const OPTIONAL_DICTS: &[(&str, &str)] = &[
    ("idiom", "成语俗语"),
    ("place", "地名"),
    ("name", "人名"),
    ("net", "网络流行语"),
    ("poem", "诗词名句"),
    ("tech", "专业术语"),
];

/// 启用的可选词库 id 集合（None = 未配置，默认全部启用）。
static OPTIONAL_DICT_ENABLED: std::sync::OnceLock<
    std::sync::Mutex<Option<HashSet<String>>>,
> = std::sync::OnceLock::new();

/// 启用的自定义词库 id 集合（None = 未配置，默认加载目录下全部 `custom_*.dict.yaml`）。
/// 自定义词库由设置程序「添加词库」导入到词典目录，id = 文件名去掉 `custom_` 前缀。
static CUSTOM_DICT_ENABLED: std::sync::OnceLock<
    std::sync::Mutex<Option<HashSet<String>>>,
> = std::sync::OnceLock::new();

/// 设置启用的可选词库 id 列表（逗号/空格/分号分隔）。调用方（Windows 端）在
/// `dada_init` 前从注册表读取启用列表后调用；未调用则全部启用。
pub fn set_enabled_optional_dicts(ids: &str) {
    let set: HashSet<String> = ids
        .split(|c: char| c == ',' || c == ' ' || c == ';')
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect();
    *OPTIONAL_DICT_ENABLED
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
        .unwrap() = Some(set);
}

/// 某分类词库是否启用。
fn optional_dict_enabled(id: &str) -> bool {
    let g = OPTIONAL_DICT_ENABLED
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
        .unwrap();
    match g.as_ref() {
        None => true,
        Some(set) => set.contains(id),
    }
}

/// 设置启用的自定义词库 id 列表（逗号/空格/分号分隔）。Windows 端在 `dada_init`
/// 前从注册表 CustomDicts 读取后调用；未调用则加载目录下全部 `custom_*.dict.yaml`。
pub fn set_enabled_custom_dicts(ids: &str) {
    let set: HashSet<String> = ids
        .split(|c: char| c == ',' || c == ' ' || c == ';')
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect();
    *CUSTOM_DICT_ENABLED
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
        .unwrap() = Some(set);
}

/// 某自定义词库 id 是否启用（未显式配置则全部启用）。
fn custom_dict_enabled(id: &str) -> bool {
    let g = CUSTOM_DICT_ENABLED
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
        .unwrap();
    match g.as_ref() {
        None => true,
        Some(set) => set.contains(id),
    }
}

/// 自有词库格式首行魔数（`DADADICT\t<版本>`，由 tools/dictgen 生成）。
pub const OWN_DICT_MAGIC: &str = "DADADICT";

/// 解析一份词表（`词 \t 拼音 \t 词频`）并入字典：
/// 单音节 → 音节/汉字/T9 索引；多音节 → 整词拼音/T9 索引；并累积字间关联度种子。
/// `pool_idx` 为构建期局部反查表（多字词入池幂等用），构建完成后由调用方释放。
///
/// 同时兼容自有格式（`core.dict` 等，首行 `DADADICT\t1` 魔数，直接跳过）
/// 与用户导入的 Rime 格式 `custom_*.dict.yaml`（含 yaml 头，无 tab 行自动跳过）。
pub(crate) fn parse_dict_lines(d: &mut Dict, pool_idx: &mut HashMap<String, u32>, content: &str) {
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("---") {
            continue;
        }
        if line.starts_with(OWN_DICT_MAGIC) {
            continue; // 自有格式魔数行
        }
        if !line.contains('\t') {
            continue; // 跳过 yaml 头（name:/version: 等）
        }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 2 {
            continue;
        }
        let word = parts[0];
        let pinyin = parts[1];
        if !pinyin
            .chars()
            .all(|c| c.is_ascii_lowercase() || c == ' ')
        {
            continue;
        }
        let weight: u64 = parts
            .get(2)
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(1);
        // 字间关联度种子：多字词的相邻字对按词频累计（词是字的组合）
        d.add_word_pairs(word, weight);
        let sylls: Vec<&str> = pinyin.split_whitespace().collect();
        if sylls.len() == 1 {
            let syll = sylls[0].to_string();
            d.syll_set.insert(syll.clone());
            d.char_by_syll
                .entry(syll.clone())
                .or_default()
                .push((word.to_string(), weight));
            let t9 = pinyin_to_t9(&syll);
            d.syll_by_t9
                .entry(t9.clone())
                .or_default()
                .push(syll.clone());
            d.syll_to_t9.entry(syll.clone()).or_insert(t9.clone());
            d.char_by_t9
                .entry(t9)
                .or_default()
                .push((word.to_string(), weight));
            insert_word_pinyin(&mut d.word_to_pinyin, word, syll.clone(), weight);
        } else {
            let pnospace: String = sylls.concat();
            let wi = pool_word_fast(&mut d.word_pool, pool_idx, word);
            d.word_by_pinyin
                .entry(pnospace.clone())
                .or_default()
                .push((wi, weight));
            let t9 = pinyin_to_t9(&pnospace);
            d.word_by_t9
                .entry(t9)
                .or_default()
                .push((wi, weight));
            insert_word_pinyin(&mut d.word_to_pinyin, word, pinyin.to_string(), weight);
        }
    }
}

/// 【哒哒输入法-内存优化】词入池（构建期快速版）：返回词在 word_pool 的索引
/// （幂等——同词复用索引）。`idx` 是构建期的**局部**反查表，构建完成后即
/// drop 释放（约 35MB），解码路径不依赖它。
pub fn pool_word_fast(
    pool: &mut Vec<String>,
    idx: &mut HashMap<String, u32>,
    w: &str,
) -> u32 {
    if let Some(&i) = idx.get(w) {
        return i;
    }
    let i = pool.len() as u32;
    pool.push(w.to_string());
    idx.insert(w.to_string(), i);
    i
}

/// 【哒哒输入法-内存优化】词入池（动态期线性版）：user_dict 自学习插入为
/// 单条低频操作（一次选词插一个词），线性查重 ~1ms 可接受，换取不常驻
/// 54 万条反查表（省 ~35MB native 内存）。
pub fn pool_word(pool: &mut Vec<String>, w: &str) -> u32 {
    if let Some(i) = pool.iter().position(|s| s == w) {
        return i as u32;
    }
    let i = pool.len() as u32;
    pool.push(w.to_string());
    i
}

impl Dict {
    /// 加载词库目录（clean-room 自有格式为主）。
    ///
    /// 核心词库：优先 `core.dict`（tools/dictgen 生成的自有紧凑格式）；
    /// 缺失时回退 Rime 的 `8105.dict.yaml` + `base.dict.yaml`（过渡期兼容，
    /// 例如 Android assets 尚未用新管线重新生成时）。
    ///
    /// 可选分类词库（成语/地名/人名/网络/诗词/专业术语）：优先 `{id}.dict`，
    /// 回退 `{id}.dict.yaml`；按启用配置加载（未配置时全部启用）。
    pub fn from_rime_dict_dir(dir: &Path) -> Dict {
        let mut d = Dict::default();
        // 构建期局部反查表：多字词入池幂等用，构建完即 drop（省 ~35MB 常驻）
        let mut pool_idx: HashMap<String, u32> = HashMap::new();
        match std::fs::read_to_string(dir.join("core.dict")) {
            Ok(content) => parse_dict_lines(&mut d, &mut pool_idx, &content),
            Err(_) => {
                // 过渡期回退：旧 Rime 字表 + 基础词库
                for fname in ["8105.dict.yaml", "base.dict.yaml"] {
                    let p = dir.join(fname);
                    if let Ok(content) = std::fs::read_to_string(&p) {
                        parse_dict_lines(&mut d, &mut pool_idx, &content);
                    }
                }
            }
        }
        // 可选分类词库：按启用配置加载（未配置时全部启用）
        for (id, _name) in OPTIONAL_DICTS {
            if !optional_dict_enabled(id) {
                continue;
            }
            for fname in [format!("{}.dict", id), format!("{}.dict.yaml", id)] {
                if let Ok(content) = std::fs::read_to_string(dir.join(&fname)) {
                    parse_dict_lines(&mut d, &mut pool_idx, &content);
                    break;
                }
            }
        }
        // 自定义词库：扫描 `custom_*.dict.yaml`（设置程序「添加词库」导入）。
        // id = 文件名去掉 `custom_` 前缀；未显式配置启用列表时全部加载。
        if let Ok(rd) = std::fs::read_dir(dir) {
            let mut custom_files: Vec<std::path::PathBuf> = rd
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| n.starts_with("custom_") && n.ends_with(".dict.yaml"))
                        .unwrap_or(false)
                })
                .collect();
            custom_files.sort();
            for p in custom_files {
                let id = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| {
                        n.trim_start_matches("custom_")
                            .trim_end_matches(".dict.yaml")
                            .to_string()
                    })
                    .unwrap_or_default();
                if id.is_empty() || !custom_dict_enabled(&id) {
                    continue;
                }
                if let Ok(content) = std::fs::read_to_string(&p) {
                    parse_dict_lines(&mut d, &mut pool_idx, &content);
                }
            }
        }
        // 排序 + 截断 + 去重
        // 【哒哒输入法】char_by_syll 不做条数截断：仅按词频降序排序保留全部汉字，
        // 否则音节候选被砍到前 40 字（如 qi 的 40 位后是 柒 1055），生僻/低频字
        // 永远打不出来。全部候选由前端滚动分页逐行呈现，不增加渲染开销。
        for v in d.char_by_syll.values_mut() {
            v.sort_by(|a, b| b.1.cmp(&a.1));
            v.dedup_by(|a, b| a.0 == b.0);
        }
        for v in d.char_by_t9.values_mut() {
            v.sort_by(|a, b| b.1.cmp(&a.1));
            v.truncate(CHAR_PER_T9);
        }
        for v in d.word_by_pinyin.values_mut() {
            v.sort_by(|a, b| b.1.cmp(&a.1));
            v.truncate(WORD_PER_KEY);
        }
        for v in d.word_by_t9.values_mut() {
            v.sort_by(|a, b| b.1.cmp(&a.1));
            v.truncate(WORD_PER_KEY);
        }
        // 词典长词子串：已整体移除（内存优化），user_substr/assoc 兜底。
        for v in d.syll_by_t9.values_mut() {
            v.sort();
            v.dedup();
        }
        // 单字母 -> 数字键（h/g/i -> "4"，a/b/c -> "2" …）：单字母不是拼音音节、
        // 不在 syll_by_t9，但左栏"拆成单字母"重切分需要把它反推回数字键。
        let letter_map: &[(&str, &[&str])] = &[
            ("2", &["a", "b", "c"]),
            ("3", &["e", "d", "f"]),
            ("4", &["h", "g", "i"]),
            ("5", &["j", "k", "l"]),
            ("6", &["n", "m", "o"]),
            ("7", &["s", "r", "q", "p"]),
            ("8", &["t", "u", "v"]),
            ("9", &["x", "w", "y", "z"]),
        ];
        for (digit, letters) in letter_map {
            for letter in *letters {
                d.syll_to_t9.entry(letter.to_string()).or_insert(digit.to_string());
            }
        }
        // 常用字集合 + 单字权重（笔画候选按真实词频排序）
        let mut known = HashSet::new();
        let mut cw: HashMap<char, u64> = HashMap::new();
        for v in d.char_by_syll.values() {
            for (ch, w) in v {
                for c in ch.chars() {
                    known.insert(c);
                    let e = cw.entry(c).or_insert(0);
                    if *w > *e {
                        *e = *w;
                    }
                }
            }
        }
        d.known_common = known;
        d.char_weight = cw;
        // 笔画索引（同目录下的 stroke.dict.yaml，缺失则跳过）
        load_stroke_path(&mut d, dir);
        // 五笔索引：Android 端无五笔键盘，跳过加载省 ~25MB native 内存
        // （Windows 端在 dada_init 前 set_skip_wubi(false) 保持全量）。
        if !skip_wubi() {
            load_wubi_path(&mut d, dir);
        }
        // 英文索引（同目录下的 en.dict.yaml / en_ext.dict.yaml，缺失则跳过）
        load_english_path(&mut d, dir);
        // 自定义短语（同目录下的 custom_phrases.dict.yaml，缺失则跳过）
        load_custom_phrases_path(&mut d, &mut pool_idx, dir);
        // emoji/颜文字：内置默认表 + 同目录 emoji.dict.yaml 追加
        init_default_emoji(&mut d);
        load_emoji_path(&mut d, dir);
        // 【哒哒输入法-内存优化】word_to_pinyin 降采样：55 万条（含大量低频多字词）
        // 压缩为「全部单字 + 词频≥10 的多字词」。低频词拼音缺失仅影响其候选拼音
        // 显示/T9锁定匹配（极端低频词罕见，无感知损失）。输入法进程被杀根因是
        // totalPss 563MB + 设备可用内存仅 2GB，此表结构开销 ~150MB 必须压缩。
        d.trim_word_to_pinyin(300);
        // 默认不开启模糊拼音（空配置），调用方通过 apply_fuzzy 启用。
        d.apply_fuzzy(&crate::decoder::engine::FuzzyConfig::empty());
        // 【哒哒输入法-内存优化】字间关联度降采样：每前字最多保留 Top-64 后字（按权重）。
        // base 词库 55 万词的全部相邻字对使 assoc 表膨胀 ~100MB；词频最低的后字
        // 基本只影响生僻组合的自然度排序，截断后候选质量无感知损失，native 堆省 60-70%。
        const ASSOC_MAX_PER_HEAD: usize = 16;
        for m in d.assoc.values_mut() {
            if m.len() > ASSOC_MAX_PER_HEAD {
                let mut v: Vec<(char, u64)> = m.drain().collect();
                v.sort_by(|a, b| b.1.cmp(&a.1));
                v.truncate(ASSOC_MAX_PER_HEAD);
                for (ch, w) in v {
                    m.insert(ch, w);
                }
            }
        }
        // 【哒哒输入法-内存诊断】打印各表规模，定位 native 堆内存大头。
        let est = |v: &Vec<(u32, u64)>| v.len() * 16;
        log::info!(
            "[DictMem] word_pool={} syll_set={} char_by_syll={} syll_by_t9={} syll_to_t9={} char_by_t9={} word_by_pinyin={} word_by_t9={} word_to_pinyin={} word_by_code={} emoji={} assoc={} assoc_heads={}",
            d.word_pool.len(),
            d.syll_set.len(),
            d.char_by_syll.values().map(|v| v.len()).sum::<usize>(),
            d.syll_by_t9.values().map(|v| v.len()).sum::<usize>(),
            d.syll_to_t9.len(),
            d.char_by_t9.values().map(|v| v.len()).sum::<usize>(),
            d.word_by_pinyin.values().map(|v| v.len()).sum::<usize>(),
            d.word_by_t9.values().map(|v| v.len()).sum::<usize>(),
            d.word_to_pinyin.len(),
            d.word_by_code.values().map(|v| v.len()).sum::<usize>(),
            d.emoji_by_key.values().map(|v| v.len()).sum::<usize>(),
            d.assoc.values().map(|v| v.len()).sum::<usize>(),
            d.assoc.len(),
        );
        log::info!(
            "[DictMem] approx_bytes word_by_pinyin={} word_by_t9={} word_to_pinyin={}",
            d.word_by_pinyin.values().map(&est).sum::<usize>(),
            d.word_by_t9.values().map(&est).sum::<usize>(),
            d.word_to_pinyin
                .iter()
                .map(|(k, (p, _))| k.len() + p.len() + 24)
                .sum::<usize>(),
        );
        d
    }

    /// 【哒哒输入法-内存优化】词池索引 + 权重 -> (词 String, 权重)。
    /// 所有 word_by_pinyin / word_by_t9 查询消费方统一走这里（池化后索引表只存
    /// u32 索引，取词时经词池还原）。
    #[inline]
    pub fn word_at(&self, wi: u32, wt: u64) -> (String, u64) {
        (self.word_pool[wi as usize].clone(), wt)
    }

    /// 【哒哒输入法-内存优化】降采样 word_to_pinyin：保留全部单字 + 词频 ≥ min_weight
    /// 的多字词（重建 HashMap 释放低频词占用的容量/结构开销，压缩 native 内存，
    /// 降低系统 LMK 杀输入法进程概率）。
    pub fn trim_word_to_pinyin(&mut self, min_weight: u64) {
        if min_weight <= 1 {
            return;
        }
        let kept: std::collections::HashMap<String, (String, u64)> = self
            .word_to_pinyin
            .iter()
            .filter(|(w, (_, wt))| w.chars().count() == 1 || *wt >= min_weight)
            .map(|(w, v)| (w.clone(), v.clone()))
            .collect();
        let before = self.word_to_pinyin.len();
        self.word_to_pinyin = kept;
        log::info!(
            "[DictMem] trim_word_to_pinyin {} -> {} (min_weight={})",
            before,
            self.word_to_pinyin.len(),
            min_weight
        );
    }

    /// 根据模糊拼音配置生成音节/数字串等价映射。开启后 `decode_pinyin` 与
    /// 九键候选扩展会自动消费这些映射。调用方修改配置后需重新调用。
    pub fn apply_fuzzy(&mut self, cfg: &crate::decoder::engine::FuzzyConfig) {
        use crate::decoder::engine::FuzzyRule;
        self.fuzzy_syll_map.clear();
        self.fuzzy_t9_map.clear();
        if cfg.is_empty() {
            return;
        }
        let rules: Vec<FuzzyRule> = cfg.rules();
        let all_sylls: Vec<String> = self.syll_set.iter().cloned().collect();
        // 收集所有等价音节对 (a,b)，a != b，且 a/b 均为合法音节。
        let mut pairs: Vec<(String, String)> = Vec::new();
        for s in &all_sylls {
            for rule in &rules {
                for &(from, to) in &[(rule.0, rule.1), (rule.1, rule.0)] {
                    if let Some(pos) = s.find(from) {
                        let mut replaced = s.clone();
                        replaced.replace_range(pos..pos + from.len(), to);
                        if replaced != *s && self.syll_set.contains(&replaced) {
                            pairs.push((s.clone(), replaced.clone()));
                        }
                    }
                }
            }
        }
        // fuzzy_syll_map：精确音节 -> 自身 + 所有等价音节（去重）。
        for s in &all_sylls {
            let mut v = vec![s.clone()];
            for (a, b) in &pairs {
                if a == s && !v.contains(b) {
                    v.push(b.clone());
                } else if b == s && !v.contains(a) {
                    v.push(a.clone());
                }
            }
            self.fuzzy_syll_map.insert(s.clone(), v);
        }
        // fuzzy_t9_map：等价音节对的数字串互相映射（不含自身）。
        for (a, b) in &pairs {
            let da = pinyin_to_t9(a);
            let db = pinyin_to_t9(b);
            if da == db {
                continue;
            }
            self.fuzzy_t9_map
                .entry(db.clone())
                .or_default()
                .push(da.clone());
            self.fuzzy_t9_map
                .entry(da.clone())
                .or_default()
                .push(db.clone());
        }
        for v in self.fuzzy_t9_map.values_mut() {
            v.sort();
            v.dedup();
        }
    }

    /// 把某词的【相邻字对】计入关联度表（2 字以上才有贡献）。
    /// 词是字的组合——"你好"只记录 你→好 一对，而不是堆一整条词条。
    pub fn add_word_pairs(&mut self, word: &str, weight: u64) {
        let chars: Vec<char> = word.chars().collect();
        for w in chars.windows(2) {
            let e = self
                .assoc
                .entry(w[0])
                .or_default()
                .entry(w[1])
                .or_insert(0);
            *e = e.saturating_add(weight);
        }
    }

    /// 前字 a 后接 b 的关联度（未记录则为 0）。
    pub fn assoc_score(&self, a: char, b: char) -> u64 {
        self.assoc
            .get(&a)
            .and_then(|m| m.get(&b))
            .copied()
            .unwrap_or(0)
    }

    /// 前字 a 后接最可能的 n 个后字（关联度降序），供新词生成/候选加权。
    pub fn assoc_top(&self, a: char, n: usize) -> Vec<(char, u64)> {
        let mut v: Vec<(char, u64)> = self
            .assoc
            .get(&a)
            .map(|m| m.iter().map(|(c, w)| (*c, *w)).collect())
            .unwrap_or_default();
        v.sort_by(|x, y| y.1.cmp(&x.1));
        v.truncate(n);
        v
    }

    /// 多音字反查：返回 `word` 出现的所有读音（音节），按该字在各音节中的词频降序。
    /// 用于自学习规范化：用户打 `x` 选「行」时，应记到与本次输入一致的读音 `xing`，
    /// 而不是 word_to_pinyin 里词频最高/最先的 `hang`——否则选一次就污染另一个读音。
    pub fn syllable_readings_of(&self, word: &str) -> Vec<String> {
        let mut out: Vec<(String, u64)> = Vec::new();
        for (syll, list) in &self.char_by_syll {
            if let Some((_, w)) = list.iter().find(|(c, _)| c == word) {
                out.push((syll.clone(), *w));
            }
        }
        out.sort_by(|a, b| b.1.cmp(&a.1));
        out.into_iter().map(|(s, _)| s).collect()
    }
}

/// 把 (词, 带空格拼音, 词频) 写入 word_to_pinyin，保留词频最高者。
fn insert_word_pinyin(map: &mut HashMap<String, (String, u64)>, word: &str, pinyin: String, weight: u64) {
    match map.get(word) {
        Some((_, w)) if *w >= weight => {}
        _ => {
            map.insert(word.to_string(), (pinyin, weight));
        }
    }
}

/// 从同目录 `stroke.dict.yaml` 加载笔画序列索引（缺失跳过）。
fn load_stroke_path(d: &mut Dict, dir: &Path) {
    let p = dir.join("stroke.dict.yaml");
    let content = match std::fs::read_to_string(&p) {
        Ok(c) => c,
        Err(_) => return,
    };
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("---") {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 2 {
            continue;
        }
        let ch = parts[0].chars().next();
        let code = parts[1].trim();
        if code.is_empty() || code.chars().any(|c| !"hspnzHSPNZ".contains(c)) {
            continue;
        }
        if let Some(ch) = ch {
            d.stroke_entries.push((ch, code.to_lowercase()));
        }
    }
    d.stroke_entries.sort_by_key(|(c, _)| *c);
}

/// 从同目录 `wubi86.dict.yaml` 加载五笔 86 码表（缺失跳过）。
///
/// Rime 表格式：`词 \t 编码 \t 词频 \t 全码(stem)`。
/// - `#` 开头的行是被注释掉的重码条目，跳过；
/// - 全码本身已有独立条目（如「工 a」外另有「工 aaa」「工 aaaa」），故不索引 stem 列；
/// - 编码只接受 a-z（`z` 在 86 版是学习/通配键，表里的 `z*` 条目一并收下，
///   由 `encoder.exclude_patterns` 语义决定是否造词，与查询无关）。
pub(crate) fn load_wubi_path(d: &mut Dict, dir: &Path) {
    for fname in ["wubi86.dict.yaml", "wubi.dict.yaml"] {
        let p = dir.join(fname);
        let content = match std::fs::read_to_string(&p) {
            Ok(c) => c,
            Err(_) => continue,
        };
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("---") {
                continue;
            }
            if !line.contains('\t') {
                continue; // 跳过 yaml 头（name:/version:/columns: 等）
            }
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() < 2 {
                continue;
            }
            let word = parts[0].trim();
            let code = parts[1].trim();
            if word.is_empty() || code.is_empty() {
                continue;
            }
            if code.chars().any(|c| !c.is_ascii_lowercase()) {
                continue;
            }
            let weight: u64 = parts
                .get(2)
                .and_then(|s| s.trim().parse::<u64>().ok())
                .unwrap_or(1);
            d.wubi_entries
                .push((code.to_string(), word.to_string(), weight));
        }
        break; // 命中一份码表即可
    }
    // 主键编码升序（前缀区间连续，可二分）；次键词频降序（区间内已按频排好）
    d.wubi_entries
        .sort_by(|a, b| a.0.cmp(&b.0).then(b.2.cmp(&a.2)));
    d.wubi_entries.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
}

/// 从同目录 `en.dict.yaml` / `en_ext.dict.yaml` 加载英文词表（缺失跳过）。
pub(crate) fn load_english_path(d: &mut Dict, dir: &Path) {
    for fname in ["en.dict.yaml", "en_ext.dict.yaml"] {
        let p = dir.join(fname);
        let content = match std::fs::read_to_string(&p) {
            Ok(c) => c,
            Err(_) => continue,
        };
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("---") {
                continue;
            }
            let parts: Vec<&str> = line.split('\t').collect();
            let word = if parts.len() >= 2 { parts[1] } else { parts[0] };
            let word = word.trim();
            if word.is_empty() {
                continue;
            }
            if !word
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
            {
                continue;
            }
            let lower = word.to_lowercase();
            if lower.chars().any(|c| !c.is_ascii_lowercase()) {
                continue;
            }
            // 词频：第三列权重（en.dict.yaml 为 by_weight 排序，越靠前越常用）。
            // 无权重列/非法时给 1，保证顺序稳定；词频只用于候选排序不参与权重体系。
            let weight: u64 = parts
                .get(2)
                .and_then(|w| w.trim().parse().ok())
                .unwrap_or(1);
            d.english_words.push((lower, word.to_string(), weight));
        }
    }
    // 按 (小写, 原样) 去重：词频高的排前、保留（en 与 en_ext 可能重复）。
    d.english_words.sort_by(|a, b| {
        (&a.0, &a.1).cmp(&(&b.0, &b.1)).then(b.2.cmp(&a.2))
    });
    d.english_words
        .dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
    // 再按小写字典序（decode 时按词频排序，此处只为确定性输出）
    d.english_words.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
}

/// 从同目录 `custom_phrases.dict.yaml` 加载自定义短语（缺失跳过）。
///
/// 设置程序写入的表：`编码 \t 文本 \t 词频`，编码仅限小写字母/数字
/// （如 `hz	好的	100`，见 ConfigStore::apply_custom_phrases）。
/// 加载后：
/// - `word_by_code`：全拼输入按原始串精确命中（速记码 `hz` -> 好的），
///   由 `decode_pinyin` 置于候选顶部；
/// - `word_by_pinyin` / `word_by_t9`：编码若恰为合法拼音串或纯字母，
///   顺带并入整词层与九键整词查询，使全拼整词与九键也能命中。
/// 全角→半角归一化：U+FF01~U+FF5E（全角 ASCII 区）映射回对应半角字符。
/// 用于触发文本/速记码，兼容设置界面中文态下被转成全角保存的数据（如 ＠→@）。
fn normalize_halfwidth(s: &str) -> String {
    s.chars()
        .map(|c| {
            let u = c as u32;
            if (0xFF01..=0xFF5E).contains(&u) {
                char::from_u32(u - 0xFEE0).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

pub(crate) fn load_custom_phrases_path(
    d: &mut Dict,
    pool_idx: &mut HashMap<String, u32>,
    dir: &Path,
) {
    let p = dir.join("custom_phrases.dict.yaml");
    let content = match std::fs::read_to_string(&p) {
        Ok(c) => c,
        Err(_) => return,
    };
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("---")
            || line.starts_with("...") {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 2 {
            continue;
        }
        let code = parts[0].trim().to_lowercase();
        // 触发码全角→半角归一化：用户在设置界面用输入法输入 @ 时，中文态全角
        // 逻辑会把 @ 存成全角 ＠（U+FF20），导致解码器查半角 @ 永不命中。
        // 这里把全角 ASCII 区（U+FF01~U+FF5E）统一映射回半角，保证符号/字母/数字
        // 触发码无论以全角还是半角保存都能命中。
        let code = normalize_halfwidth(&code);
        let text = parts[1].trim();
        if code.is_empty() || text.is_empty() {
            continue;
        }
        // 触发文本允许任意非空白、非 # 字符（含 @ 等符号），使「@ → qq.com」
        // 这类符号触发可用；仅字母/数字编码才并入拼音/九键索引，避免污染整词层。
        if code.chars().any(|c| c.is_whitespace() || c == '#') {
            continue;
        }
        let weight: u64 = parts
            .get(2)
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(100);
        let is_alnum_code = code.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
        // 速记码精确匹配索引（decode_pinyin 置顶 / 符号触发查询）
        d.word_by_code
            .entry(code.clone())
            .or_default()
            .push((text.to_string(), weight));
        // 整词拼音索引：编码是拼音串时（如 nihao）全拼整词层也能命中
        if is_alnum_code {
            let wi = pool_word_fast(&mut d.word_pool, pool_idx, text);
            d.word_by_pinyin
                .entry(code.clone())
                .or_default()
                .push((wi, weight));
        }
        // 九键整词索引：纯字母编码换算数字串
        if code.chars().all(|c| c.is_ascii_lowercase()) {
            let t9 = pinyin_to_t9(&code);
            let wi = pool_word_fast(&mut d.word_pool, pool_idx, text);
            d.word_by_t9
                .entry(t9)
                .or_default()
                .push((wi, weight));
        }
    }
    for v in d.word_by_code.values_mut() {
        v.sort_by(|a, b| b.1.cmp(&a.1));
        v.dedup_by(|a, b| a.0 == b.0);
    }
    for v in d.word_by_pinyin.values_mut() {
        v.sort_by(|a, b| b.1.cmp(&a.1));
        v.dedup_by(|a, b| a.0 == b.0);
    }
    for v in d.word_by_t9.values_mut() {
        v.sort_by(|a, b| b.1.cmp(&a.1));
        v.dedup_by(|a, b| a.0 == b.0);
    }
}

/// 内置 emoji/颜文字默认表：拼音关键词 -> (表情文本, 权重)。
/// 只收录表情/颜文字符号，中文词交给正常词库（避免与引擎重复字展开等规则冲突）。
const DEFAULT_EMOJI: &[(&str, &[(&str, u64)])] = &[
    ("haha", &[("😂", 200), ("😆", 120), ("(≧∇≦)ﾉ", 80), ("٩(๑´3｀๑)۶", 60)]),
    ("xixi", &[("😄", 150), ("(๑•̀ㅂ•́)و✧", 60)]),
    ("hehe", &[("😏", 150), ("(¬‿¬)", 60)]),
    ("ku", &[("😭", 200), ("(╥﹏╥)", 70)]),
    ("nanguo", &[("😔", 180), ("(´･_･`)", 70)]),
    ("shengqi", &[("😡", 180), ("(｀⌒´メ)", 70)]),
    ("ai", &[("❤️", 200), ("😍", 150), ("(๑ơ ₃ ơ)♥", 60)]),
    ("zan", &[("👍", 200), ("(๑•̀ㅂ•́)و✧", 70)]),
    ("cuo", &[("❌", 150), ("(ㆆ_ㆆ)", 60)]),
    ("jiayou", &[("💪", 180), ("(๑•̀ㅂ•́)و✧", 70)]),
    ("wuliao", &[("😑", 150), ("(￣▽￣)", 60)]),
    ("kexin", &[("😢", 150), ("(´;ω;`)", 70)]),
    ("wunai", &[("😅", 150), ("(￣▽￣*)ゞ", 60)]),
    ("jingya", &[("😲", 150), ("(⊙o⊙)", 70)]),
    ("lihai", &[("😎", 150), ("(๑•̀ㅂ•́)و✧", 60)]),
];

/// 内置默认 emoji 表写入 `emoji_by_key`。
fn init_default_emoji(d: &mut Dict) {
    for (k, list) in DEFAULT_EMOJI {
        let v = d.emoji_by_key.entry((*k).to_string()).or_default();
        for (e, w) in *list {
            v.push(((*e).to_string(), *w));
        }
    }
}

/// 从同目录 `emoji.dict.yaml` 追加自定义 emoji 词条（缺失跳过）。
/// 表格式：`关键词 \t 表情/颜文字 \t 权重`。
fn load_emoji_path(d: &mut Dict, dir: &Path) {
    let p = dir.join("emoji.dict.yaml");
    let content = match std::fs::read_to_string(&p) {
        Ok(c) => c,
        Err(_) => return,
    };
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("---")
            || line.starts_with("...") {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 2 {
            continue;
        }
        let key = parts[0].trim().to_lowercase();
        let emoji = parts[1].trim();
        if key.is_empty() || emoji.is_empty()
            || key.chars().any(|c| !c.is_ascii_lowercase())
        {
            continue;
        }
        let weight: u64 = parts
            .get(2)
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(100);
        d.emoji_by_key
            .entry(key)
            .or_default()
            .push((emoji.to_string(), weight));
    }
    for v in d.emoji_by_key.values_mut() {
        v.sort_by(|a, b| b.1.cmp(&a.1));
        v.dedup_by(|a, b| a.0 == b.0);
    }
}

/// 输入串命中 emoji 关键词时返回表情列表（无命中返回 None）。
/// - 精确命中任意关键词都返回；
/// - 前缀命中仅允许 len>=3 的关键词（如 hahaha 命中 haha），避免 "ai" 这类
///   短键污染 "aixue" 等正常拼音输入。
pub(crate) fn emoji_match<'a>(input: &str, d: &'a Dict) -> Option<&'a Vec<(String, u64)>> {
    if let Some(v) = d.emoji_by_key.get(input) {
        return Some(v);
    }
    for (k, v) in &d.emoji_by_key {
        if k.len() >= 3 && input.starts_with(k.as_str()) {
            return Some(v);
        }
    }
    None
}
