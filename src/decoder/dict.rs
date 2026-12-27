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

#[derive(Clone, Default)]
pub struct Dict {
    pub syll_set: std::collections::HashSet<String>,
    pub char_by_syll: HashMap<String, Vec<(String, u64)>>,
    /// **字 → 该字的所有读音（音节）**，按该读音下此字的词频降序。
    ///
    /// `char_by_syll` 的**反向索引**。原先 `syllable_readings_of` 是直接遍历
    /// `char_by_syll`（400+ 个音节 × 每音节几十~几百字）来找出某个字的读音，
    /// 单次调用就是几万次字符串比较；用户词库回放时对**每个字**都要调一次，
    /// 实测 `apply_to t9(8003 条)` 因此烧掉 **683ms**（占整个 apply_to 的 92%，
    /// 见 `cargo run --release --bin diag_startup`）。建索引后为 O(1)。
    /// 由 [`Dict::rebuild_char_readings`] 构建，生僻库追加后需重建。
    pub char_readings: HashMap<char, Vec<String>>,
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
    /// 【v282】搭配词索引：词库第 4 列标 `c` 的条目（见 dictgen 的
    /// `data/collocations.txt`，由 `scripts/gen_collocations.py` 生成）。
    ///
    /// 搭配词（我想 / 你敢 / 可以去）**只作九键整句 Viterbi 的组句粘合剂**，
    /// 不参与整词候选 / 前缀候选的竞争。因为它们是「代词 × 助动词」交叉生成的
    /// 口语搭配，权重由几何平均**估算**而来，不是语料统计；拿去跟 jieba 比较
    /// 必然顶掉同音真词 —— 实测 `64426` 首位从「你好」变成「你敢」（「你好」
    /// 在 jieba 里只有 725，而搭配权重必须 > 3200 才够修正 Viterbi，两者无解）。
    /// 全拼路径不受影响：`woxiang` 依然能直接打出「我想」。
    pub colloc_words: HashSet<u32>,
    /// 【v283】词池索引 -> **叠加用户词库之前**的静态词频。只记录被自学习条目
    /// 覆盖过的词（≤ 用户词条数量级，几十 KB），不是全量 65 万词的平行数组。
    ///
    /// 为什么必须留底：自学习权重是 `USER_TIER(1e9) + 次数×USER_BUMP`，那个 1e9
    /// 只是「候选排序时稳压静态词频」的**分层标记**，不代表真出现过十亿次。
    /// `apply_*` 用 `e.1 = e.1.max(w)` 覆盖后，该词的真实词频就**永久丢失**了，
    /// 于是九键 Viterbi 打分只能读到这个假频次：
    ///   真机 `T 32653 到了 15` / `T 244326 吃饭 10` 把「到了」「吃饭」抬到 1e9 档，
    ///   `ln(1e9)=20.72` 与静态量纲（ln(18492)=9.8）完全不可比；
    ///   而单字节点没有还原（`T 53 了 405`、`T 244 吃 18`）反而各自吃到 20.72，
    ///   于是「我想吃饭了」被解成「我想吃到了」（两路径仅差 0.4 分）。
    /// 有了本表，打分才能还原成「静态词频 + 学习次数带来的温和加成」，
    /// PC（无用户词库）与真机（12950 条用户词条）结果一致。
    pub static_weight: HashMap<u32, u64>,
    /// 词 -> (带空格拼音, 词频)：解码时反推九键顶部拼音串（按词频取最高频拼音）。
    pub word_to_pinyin: HashMap<String, (String, u64)>,
    /// 自定义短语：编码(小写字母/数字) -> 短语列表（来自 custom_phrases.dict.yaml）。
    /// 全拼输入时按原始输入串精确命中（如 `hz` -> 好的），速记码置顶于候选。
    pub word_by_code: HashMap<String, Vec<(String, u64)>>,
    /// 黑话词库：缩写(小写字母/数字) -> 黑话释义列表（来自 slang.dict.yaml）。
    /// 与 `word_by_code` 不同：候选顺序是「原样英文回显」在前、中文释义紧随其后，
    /// 空格直接上屏英文，数字键选择中文释义（避免影响英文直输）。
    pub slang_by_code: HashMap<String, Vec<(String, u64)>>,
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
    /// 【v240】「一位之差音节」索引：把音节某一位换成占位符 `#` 得到的模式 → 该音节。
    ///
    /// 用途：打错的拼音按**最接近**的合法音节解释（用户 2026-10-30 报
    /// 「xuiianjukumulu 这种打错的拼音，应该按能匹配到的来匹配，自动适应离错误最小的结果」）。
    /// 例：`iian` → 模式 `#ian`/`i#an`/`ii#n`/`iia#`，其中 `#ian` 命中 `xian`？不 —— 是
    /// `iian` 的 `#ian` 命中 `xian`（长度相同、只差首位）；`xuiian` 删掉一个 i 才成 `xuian`。
    /// 见 `engine::fuzzy_edit_correct`。
    ///
    /// 为什么需要索引：纠错 DP 每个子串都要问"有没有只差一位的真实音节"，直接遍历
    /// 400+ 音节 × 每键 6 个候选子串 = 每次上千次字符串比较，连打会累积成迟滞。
    pub syll_wild: HashMap<String, String>,
    /// 【v241】「交换相邻两位音节」索引：把音节里某对相邻字符对调得到的串 → 原音节。
    ///
    /// 用途：打错键的另一种高频形态是**两指滚键顺序反了**，用户肉眼一看就知道是哪个音。
    /// 用户 2026-10-30 报障原话：「打动画，打成了 donghau。很明显第二个分词话 hua 成了
    /// hau。这时可以先尝试调换字母顺序来匹配正确分词。」
    /// 例：`hua` → 交换末两位 → `hau` ⇒ `syll_swap["hau"] = "hua"`。
    ///
    /// 与 `syll_wild`（一位替换）并列，但**优先级更高**：交换不改变串长、只调内部顺序，
    /// 比"改掉某一个键"更贴合「手速太快两指换位」这种真实成因。见
    /// `engine::fuzzy_edit_correct`。
    pub syll_swap: HashMap<String, String>,
    /// 模糊拼音：精确音节 -> 等价音节列表（含自身），供全拼与九键候选扩展。
    pub fuzzy_syll_map: HashMap<String, Vec<String>>,
    /// 模糊拼音：T9 数字串 -> 等价目标数字串列表（不含自身），供九键整词查询扩展。
    pub fuzzy_t9_map: HashMap<String, Vec<String>>,
    /// 字间关联度（bigram）：前字 -> 后字 -> 共现强度。
    /// 词/句子只是字的组合，记录字间关联比堆积整词更省更通用：
    /// 由基础词库（多字词相邻字对）静态种子 + 个人词库自学习动态叠加，
    /// 任意不在词典里的新组合也能据此即时拼出（见 `engine::assoc_compose`）。
    pub assoc: HashMap<char, HashMap<char, u64>>,
    /// 首字母索引：多音节词的「每音节首字母串」→ 词池 id 列表（按词频降序，每键 ≤8）。
    ///
    /// 【v320】为什么需要：`initials_candidates` 原来的做法是把每个字母枚举成
    /// 「以该字母开头的音节」，再把组合拼起来查 `word_by_pinyin`。4 个字母时
    /// 组合数 ≈ 20⁴ 直接撞上 4096 的组合上限 → 整条简拼路径被放弃，`nzbc`
    /// 只能退回「逐字母取首位单字」的拼接（`能走保持` 这类伪整词），「你真不错」
    /// 永远出不来。改成建索引：加载时按行内**空格分隔的拼音**取每段首字母，
    /// 查询 O(1)，与字母数无关，5~6 字母简拼也能命中。
    /// 只收词频 ≥1000 的词（简拼要的是常用整词，不收冷僻词省内存）。
    pub initials_index: HashMap<String, Vec<(u32, u64)>>,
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
    /// 【只存在于个人词库的词条】静态词库里查无此词、纯靠自学习进来的多字词。
    ///
    /// 判定用**词池序号**：静态词库先把全部词条入池，自学习新词只会追加在池尾
    /// （`UserDict::apply_pinyin` 取 `pool_word*` 时比较入池前的长度）。不能用
    /// `word_to_pinyin` 判——它在加载末尾做过 `trim_word_to_pinyin(300)` 降采样，
    /// 低频真词（唯美 294）本来就不在表里，会被误判成「学来的垃圾词」。
    /// 用途：薄证据（选过不到 3 次）又没有静态词库支撑的词条，不许占整句/整词首位
    /// 去压过「用现有词库组合出来的话」——见 `engine::thin_learned_junk`。
    pub learned_only: HashSet<String>,
    /// 辅助码表（`aux_code.dict`，8 套音形辅助码）；文件不存在时为 None。
    pub aux_codes: Option<super::aux_code::AuxCodes>,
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
    ("slang", "黑话词库"),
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
pub fn parse_dict_lines(d: &mut Dict, pool_idx: &mut HashMap<String, u32>, content: &str) {
    // [启动优化] 大词库按条目量级预分配，避免 65 万条 HashMap 反复 rehash（每次 O(n) 搬迁）。
    // 实测 core.dict 13.5MB -> 566,794 有效行，故按 len/22 估算条目数。
    // 预分配反而降低峰值：不预留时最后一次 rehash 的容量会涨到约 1.3M。
    if content.len() > 5_000_000 {
        let est = content.len() / 22;
        d.word_pool.reserve(est);
        d.word_by_pinyin.reserve(est);
        d.word_by_t9.reserve(est);
        d.word_to_pinyin.reserve(est / 3);
        pool_idx.reserve(est);
        d.assoc.reserve(4096);
        d.char_by_syll.reserve(1024);
        d.char_by_t9.reserve(1024);
    }
    // 【启动优化·诊断】解析段占 1.4s，但消除百万次分配后耗时未变 → 必须定位真正的大头。
    // 只在内容 >5MB（即 core.dict）时输出，避免可选词库刷屏。
    let t_loop = std::time::Instant::now();
    let mut t_pairs = std::time::Duration::ZERO;
    let mut t_single = std::time::Duration::ZERO;
    let mut t_multi = std::time::Duration::ZERO;
    let (mut n_lines, mut n_single, mut n_multi) = (0usize, 0usize, 0usize);
    // 【v239】繁体条目清洗。
    //
    // `core.dict` 里混着 416 条**纯繁体**条目且词频不低（`簡` 70464、`鏈` 64755、
    // `後` 26449、`氣` 20608、`淨` 3325…），用户打 jian/qi/jing 时候选里就会冒繁体字
    // （用户报障原话：「有时候我打字的候选中混入了繁体字」）。词库本该只存简体，
    // 繁体输出由 `s2t` 在提交时单独转换 —— 所以进引擎前洗一遍：
    //   · 转成简体后**与已有条目重名** → 这条繁体孪生就是纯垃圾，直接丢掉；
    //   · 转成简体后不重名（如 `黃凱芹`→`黄凯芹`）→ 以简体形式收录。
    // 只处理"纯繁体专用字"，`乾隆/狼藉/魏徵/於梨华` 这类正确简体的不动（见 s2t::t2s_dict）。
    let word_set: std::collections::HashSet<&str> = if content.chars().any(crate::decoder::s2t::is_trad_only) {
        content
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter_map(|l| l.split('\t').next())
            .filter(|w| !w.is_empty())
            .collect()
    } else {
        std::collections::HashSet::new()
    };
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
        // 【启动优化】原实现 `line.split('\t').collect::<Vec<&str>>()` 每行一次堆分配。
        // 64 万行 = 64 万次分配。改为流式 next()，零分配。
        // 语义等价：原代码只读 parts[0..3]，且用 `len()<2` 判短路。
        let mut parts = line.split('\t');
        let word = parts.next().unwrap_or("");
        // 【v239】繁体 → 简体（无变化时零开销借用原串）
        let word_norm: std::borrow::Cow<str> = match crate::decoder::s2t::t2s_dict(word) {
            Some(conv) => {
                if word_set.contains(conv.as_str()) {
                    continue; // 简体同形条目已存在，繁体那条是重复垃圾
                }
                std::borrow::Cow::Owned(conv)
            }
            None => std::borrow::Cow::Borrowed(word),
        };
        let word = word_norm.as_ref();
        let Some(pinyin) = parts.next() else {
            continue;
        };
        if !pinyin
            .chars()
            .all(|c| c.is_ascii_lowercase() || c == ' ')
        {
            continue;
        }
        let weight: u64 = parts
            .next()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(1);
        // 【v282】第 4 列来源标记：`c` = 搭配词，只作九键 Viterbi 粘合剂、不进候选。
        // 老词库没有第 4 列，map_or 得 false，行为与之前完全一致。
        let is_colloc = parts.next().map_or(false, |s| s.trim() == "c");
        // 字间关联度种子：多字词的相邻字对按词频累计（词是字的组合）
        let t_pairs_one = std::time::Instant::now();
        d.add_word_pairs(word, weight);
        t_pairs += t_pairs_one.elapsed();
        n_lines += 1;
        // 【启动优化】原实现 `pinyin.split_whitespace().collect::<Vec<_>>()` 又一次每行分配。
        // 改为流式取前两个音节判断是否单音节，绝大多数行走单音节分支、零 Vec。
        let mut syll_it = pinyin.split_whitespace();
        let first = syll_it.next();
        let has_more = syll_it.next().is_some();
        // 严格等价原 `if sylls.len() == 1`：只有「恰好 1 个音节」走单音节分支；
        // 空拼音（0 个音节）与多音节一样走 else，行为不变。
        let single_syll = first.is_some() && !has_more;
        if single_syll {
            let t_branch = std::time::Instant::now();
            n_single += 1;
            // ---- 单音节分支（绝大多数行）----
            // 【启动优化】原来这段对 syll 克隆 5 次、word 克隆 2 次，64 万行即数百万次 String 分配。
            // 改为「先用 &str 查、命中原地 push，未命中才克隆插入」——语义与原实现等价：
            //   · entry().or_default().push()  ⇔  get_mut→push / 不存在则建空再 push
            //   · syll_to_t9 的 or_insert（先到者胜）保持 entry() 语义不变
            let syll = first.unwrap_or_default().to_string();
            if !d.syll_set.contains(syll.as_str()) {
                d.syll_set.insert(syll.clone());
            }
            if let Some(v) = d.char_by_syll.get_mut(syll.as_str()) {
                v.push((word.to_string(), weight));
            } else {
                d.char_by_syll
                    .entry(syll.clone())
                    .or_default()
                    .push((word.to_string(), weight));
            }
            let t9 = pinyin_to_t9(&syll);
            if let Some(v) = d.syll_by_t9.get_mut(t9.as_str()) {
                v.push(syll.clone());
            } else {
                d.syll_by_t9
                    .entry(t9.clone())
                    .or_default()
                    .push(syll.clone());
            }
            d.syll_to_t9.entry(syll.clone()).or_insert(t9.clone());
            if let Some(v) = d.char_by_t9.get_mut(t9.as_str()) {
                v.push((word.to_string(), weight));
            } else {
                d.char_by_t9
                    .entry(t9)
                    .or_default()
                    .push((word.to_string(), weight));
            }
            insert_word_pinyin(&mut d.word_to_pinyin, word, &syll, weight);
            t_single += t_branch.elapsed();
        } else {
            let t_branch = std::time::Instant::now();
            n_multi += 1;
            // 多音节：`sylls.concat()` 等价于去掉所有空白，直接用流式 collect，省一次 Vec
            let pnospace: String = pinyin.split_whitespace().collect();
            let wi = pool_word_fast(&mut d.word_pool, pool_idx, word);
            if is_colloc {
                d.colloc_words.insert(wi);
            }
            // [启动优化] 先算 t9 再把 pnospace move 进 map，省掉原来的 pnospace.clone()。
            // 两张表互相独立，插入先后不影响最终内容。
            let t9 = pinyin_to_t9(&pnospace);
            d.word_by_t9
                .entry(t9)
                .or_default()
                .push((wi, weight));
            d.word_by_pinyin
                .entry(pnospace)
                .or_default()
                .push((wi, weight));
            insert_word_pinyin(&mut d.word_to_pinyin, word, pinyin, weight);
            // 【v320】首字母索引：词频够高的 2~4 音节词按「首字母串」入索引，
            // 让 nzbc 这类纯简拼直接查到整词（见 `initials_index` 的说明）。
            // 这里复用上面同一次 `split_whitespace`，不额外分配 Vec。
            if weight >= 1000 {
                let n_syll = pinyin.split_whitespace().count();
                if (2..=4).contains(&n_syll) {
                    let mut init = String::with_capacity(n_syll);
                    for s in pinyin.split_whitespace() {
                        if let Some(c) = s.chars().next() {
                            init.push(c);
                        }
                    }
                    d.initials_index.entry(init).or_default().push((wi, weight));
                }
            }
            t_multi += t_branch.elapsed();
        }
    }
    if content.len() > 5_000_000 {
        log::info!(
            "[DictLoad]   parse 细分: 有效行={} 单音节={} 多音节={} | add_word_pairs={:?} 单音节段={:?} 多音节段={:?} | 循环总={:?} (含计时开销)",
            n_lines, n_single, n_multi, t_pairs, t_single, t_multi, t_loop.elapsed()
        );
    }
}

impl Dict {
    /// 【启动优化】按当前 `word_pool` 构建词→索引反查表。
    ///
    /// 供「偏僻库后台增量加载」使用：加载器**建一次、跨多个分块复用**，
    /// 避免每块都重建一张 20 万条的表（那会让后台加载本身变成瓶颈）。
    pub fn word_pool_index(&self) -> HashMap<String, u32> {
        self.word_pool
            .iter()
            .enumerate()
            .map(|(i, w)| (w.clone(), i as u32))
            .collect()
    }

    /// 【启动优化】增量追加词库内容之后的**收敛**步骤。
    ///
    /// `from_rime_dict_dir` 末尾做过的两件事（word_to_pinyin 降采样、
    /// assoc 每头字 Top-16 截断）在增量追加后必须重做一次，否则：
    ///   · `word_to_pinyin` 会保留全部低频词 → 内存回升（该表是内存大头之一）
    ///   · `assoc` 会突破每头字 16 个的上限 → 同样回升
    /// 不做 fuzzy 重放：模糊音索引按**音节**建立，而音节的单字集合在
    /// 「单字全部留在常用库」的设计下从一开始就是完整的。
    pub fn reap_after_append(&mut self) {
        const ASSOC_MAX_PER_HEAD: usize = 16;
        // 【启动优化·修正】追加之后**必须重新排序**。
        //
        // 实测问题：「自检」权重 108、「自建」权重 18（更低），但打 zijian 时
        // 自建排第 1、自检排第 220/231 —— 因为 `parse_dict_lines` 是**push 追加**，
        // 而排序只在 `from_rime_dict_dir` 里做过一次；偏僻库是**启动后**才追加的，
        // 于是**全部偏僻词都按文件顺序排**，权重完全不参与排序。
        // 影响面：所有偏僻词（45.7 万条）的候选位置都是错的，不只是某一个词。
        //
        // 这里镜像 `from_rime_dict_dir` 末尾的排序步骤，让权重重新生效。
        for v in self.char_by_syll.values_mut() {
            v.sort_by(|a, b| b.1.cmp(&a.1));
            v.dedup_by(|a, b| a.0 == b.0);
        }
        for v in self.char_by_t9.values_mut() {
            v.sort_by(|a, b| b.1.cmp(&a.1));
            v.truncate(CHAR_PER_T9);
        }
        for v in self.word_by_pinyin.values_mut() {
            v.sort_by(|a, b| b.1.cmp(&a.1));
            v.truncate(WORD_PER_KEY);
        }
        for v in self.word_by_t9.values_mut() {
            v.sort_by(|a, b| b.1.cmp(&a.1));
            v.truncate(WORD_PER_KEY);
        }
        for v in self.initials_index.values_mut() {
            v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            v.truncate(8);
        }
        self.trim_word_to_pinyin(300);
        for m in self.assoc.values_mut() {
            if m.len() > ASSOC_MAX_PER_HEAD {
                let mut v: Vec<(char, u64)> = m.drain().collect();
                v.sort_by(|a, b| b.1.cmp(&a.1));
                v.truncate(ASSOC_MAX_PER_HEAD);
                for (ch, w) in v {
                    m.insert(ch, w);
                }
            }
        }
        // `char_by_syll` 刚被重排/去重，字→读音反向索引必须跟着重建。
        self.rebuild_char_readings();
    }
}

/// 【哒哒输入法-内存优化】词入池（构建期快速版）：返回词在 word_pool 的索引
/// （幂等——同词复用索引）。`idx` 是构建期的**局部**反查表，构建完成后即
/// drop 释放（约 35MB），解码路径不依赖它。
/// 词串 → 64 位哈希。**仅供 `diag_hashcol` 量化碰撞率用，不用于 `pool_idx`。**
///
/// 曾经把 `pool_idx` 的键从 `String` 换成它（想省掉建表时对 21.6 万条词的 `s.clone()`），
/// 随后回退。**注意当时的因果判断是错的**：改完有测试挂，我用 `git stash` 对比 HEAD 判定
/// "是我引入的回归"，但 `git stash` 连**被故意删除的 GPL 词库**（`assets/decoder/*.dict.yaml`，
/// `git status` 里 835 个 `D`）一起恢复了，所以那次"HEAD 通过"是假象。回退后测试照样挂，
/// 才查出真因是词库文件缺失。
/// 另据 `diag_startup` 实测：建索引本身只占 **35.6ms**，根本不是瓶颈 —— 这条优化本来也没必要做。
#[inline]
pub fn word_hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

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
        // 【启动耗时诊断】引擎冷启动实测要 36~64 秒（热缓存仅 3 秒），必须知道时间花在哪一段。
        // 此前引擎只用 println! 打印总耗时，而 println 不会进日志文件（日志走 log::info!/dlog），
        // 导致这条关键数据一直看不到。这里改用 log::info! 分阶段打点，便于定位后优化。
        let t_all = std::time::Instant::now();
        let mut t_phase = std::time::Instant::now();
        macro_rules! mark {
            ($name:expr) => {{
                log::info!("[DictLoad] {} = {:?}", $name, t_phase.elapsed());
                t_phase = std::time::Instant::now();
            }};
        }
        let mut d = Dict::default();
        // 构建期局部反查表：多字词入池幂等用，构建完即 drop（省 ~35MB 常驻）
        let mut pool_idx: HashMap<String, u32> = HashMap::new();
        // 【启动优化】把"读文件"与"解析"拆开计时：core.dict 段共 1.68s，
        // 但若大头是磁盘读（13MB），优化解析毫无意义；反之才值得动解析。
        let t_read = std::time::Instant::now();
        let core_txt = std::fs::read_to_string(dir.join("core.dict"));
        log::info!(
            "[DictLoad]   core.dict 文件读取 = {:?} ({} B)",
            t_read.elapsed(),
            core_txt.as_ref().map(|c| c.len()).unwrap_or(0)
        );
        let t_parse = std::time::Instant::now();
        match core_txt {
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
        log::info!("[DictLoad]   core.dict 解析 = {:?}", t_parse.elapsed());
        mark!("core.dict 读取+解析");
        // 辅助码表：独立文件，不参与拼音词库构建；加载失败不影响主词库。
        d.aux_codes = super::aux_code::AuxCodes::load(&dir.join("aux_code.dict"));
        if let Some(a) = &d.aux_codes {
            log::info!("[DictLoad]   aux_code.dict = {} 字", a.len());
        }
        // 可选分类词库：按启用配置加载（未配置时全部启用）
        for (id, _name) in OPTIONAL_DICTS {
            if !optional_dict_enabled(id) {
                continue;
            }
            for fname in [format!("{}.dict", id), format!("{}.dict.yaml", id)] {
                if let Ok(content) = std::fs::read_to_string(dir.join(&fname)) {
                    if *id == "slang" {
                        parse_slang_dict_lines(&mut d, &content);
                    } else {
                        parse_dict_lines(&mut d, &mut pool_idx, &content);
                    }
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
        mark!("可选+自定义词库");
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
        // 【v320】首字母索引收敛：同一简拼键下按词频降序，只留前 8 个整词。
        for v in d.initials_index.values_mut() {
            v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            v.truncate(8);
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
        mark!("排序+截断+去重");
        load_stroke_path(&mut d, dir);
        mark!("stroke 笔画");
        // 五笔索引：Android 端无五笔键盘，跳过加载省 ~25MB native 内存
        // （Windows 端在 dada_init 前 set_skip_wubi(false) 保持全量）。
        if !skip_wubi() {
            load_wubi_path(&mut d, dir);
        }
        mark!("wubi 五笔");
        // 英文索引（同目录下的 en.dict.yaml / en_ext.dict.yaml，缺失则跳过）
        load_english_path(&mut d, dir);
        mark!("english 英文");
        // 自定义短语（同目录下的 custom_phrases.dict.yaml，缺失则跳过）
        load_custom_phrases_path(&mut d, &mut pool_idx, dir);
        mark!("custom_phrases 自定义短语");
        // emoji/颜文字：内置默认表 + 同目录 emoji.dict.yaml 追加
        init_default_emoji(&mut d);
        load_emoji_path(&mut d, dir);
        mark!("emoji 颜文字");
        // 【哒哒输入法-内存优化】word_to_pinyin 降采样：55 万条（含大量低频多字词）
        // 压缩为「全部单字 + 词频≥10 的多字词」。低频词拼音缺失仅影响其候选拼音
        // 显示/T9锁定匹配（极端低频词罕见，无感知损失）。输入法进程被杀根因是
        // totalPss 563MB + 设备可用内存仅 2GB，此表结构开销 ~150MB 必须压缩。
        d.trim_word_to_pinyin(300);
        mark!("trim_word_to_pinyin(300)");
        // 默认不开启模糊拼音（空配置），调用方通过 apply_fuzzy 启用。
        d.apply_fuzzy(&crate::decoder::engine::FuzzyConfig::empty());
        mark!("apply_fuzzy");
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
        mark!("assoc 降采样(Top-16)");
        log::info!("[DictLoad] ==== 阶段合计 = {:?} ====", t_all.elapsed());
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
        let t_cr = std::time::Instant::now();
        d.rebuild_char_readings();
        log::info!("[DictLoad] 建字→读音反向索引 = {:?}", t_cr.elapsed());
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
        // 只接受单字（调用方一律传单字）；多字返回空，与旧实现"遍历找不到"的语义一致。
        let mut it = word.chars();
        let Some(ch) = it.next() else {
            return Vec::new();
        };
        if it.next().is_some() {
            return Vec::new();
        }
        self.char_readings.get(&ch).cloned().unwrap_or_default()
    }

    /// 单字是否多音字（有两个及以上读音）。
    pub fn is_polyphonic(&self, word: &str) -> bool {
        let mut it = word.chars();
        let Some(ch) = it.next() else { return false };
        if it.next().is_some() {
            return false;
        }
        self.char_readings.get(&ch).map_or(false, |v| v.len() > 1)
    }

    /// 多音字排序权重：在当前读音的词频基础上给多音字一个温和加成（+12.5%）。
    /// 多音字在非首选读音下常被「只认 word_to_pinyin 单一读音」的排序误伤/沉底，
    /// 略微加权后既能回到合理位置（如 hang 的「行」回到「航」之后），又不会
    /// 越过该音节真正的高频首选字。
    pub fn char_rank_weight(&self, word: &str, weight: u64) -> u64 {
        if self.is_polyphonic(word) {
            weight.saturating_add(weight / 8)
        } else {
            weight
        }
    }

    /// 某单字在指定音节下的词频（`char_by_syll` 里该字的原始权重）。
    /// 多音字不同读音权重差异很大（行：xing 封顶，hang 268946），
    /// 排序/校验必须用当前输入音节对应的权重，而不是 word_to_pinyin 里那一个。
    pub fn char_weight_in_syllable(&self, ch: char, syll: &str) -> Option<u64> {
        let list = self.char_by_syll.get(syll)?;
        let mut best: Option<u64> = None;
        for (c, w) in list {
            if c.chars().eq(std::iter::once(ch)) {
                best = Some(best.map_or(*w, |b| b.max(*w)));
            }
        }
        best
    }

    /// 词的读音与查询键是否「互相是前缀」——即这个词确实可能由该键打出来。
    /// 用于**不完整键**（用户当时打的残串）上的自学习提权：旧版把"打到一半的选择"
    /// 记在残键上（`P nengbun 能不不能`，词真实读音 nengbubuneng），解码按残键查词
    /// 时会把它提到 u64::MAX/2，表现为「打 nengbun 首位永远多一个不」。
    /// 规范化后的学习（wuh→芜湖：wuhu 以 wuh 开头）不受影响。
    /// 查不到读音时不否决，避免误杀生僻字组成的词。
    pub fn pinyin_key_plausible(&self, word: &str, key: &str) -> bool {
        // 单字多音字（行=xing/hang、长=chang/zhang）必须以【本次输入对应的读音】
        // 做校验：word_to_pinyin 只保留该字词频最高的一个读音，打 hang 选「行」
        // 会因此被判成“读音不符”，自学习永远记不进去、位置怎么选都上不来。
        let single = word.chars().count() == 1;
        let sylls: Vec<String> = if single && !key.is_empty() {
            let readings = self.syllable_readings_of(word);
            if let Some(pick) = readings.iter().find(|r| {
                let rs = r.as_str();
                rs == key || key.starts_with(rs) || rs.starts_with(key)
            }) {
                vec![pick.clone()]
            } else if let Some((sp, _)) = self.word_to_pinyin.get(word) {
                sp.split_whitespace().map(|s| s.to_string()).collect()
            } else {
                Vec::new()
            }
        } else {
            // 逐音节而不是逐字母：下面两条否决都要看"每个字各自用掉哪个音节"。
            match self.word_to_pinyin.get(word) {
                Some((sp, _)) => sp.split_whitespace().map(|s| s.to_string()).collect(),
                None => {
                    let mut out: Vec<String> = Vec::with_capacity(word.chars().count());
                    for ch in word.chars() {
                        match self.syllable_readings_of(&ch.to_string()).first() {
                            Some(r) => out.push(r.clone()),
                            None => {
                                // 【拉丁片段不是拼音】旧版把组句噪声整串学成了
                                // `P nibuzhidao 你不祖哟玩hi到`，那个 `hi` 没有汉字读音。
                                // 原来"查不到读音就不否决"正好被它钻过去，让垃圾串在所有
                                // 提权通道上都是"读音相符"的（用户 2026-10-17 报首位是它）。
                                // 汉字生僻字仍放行（char_readings 可能没收全），字母不放。
                                if ch.is_ascii_alphabetic() {
                                    return false;
                                }
                                return true;
                            }
                        }
                    }
                    out
                }
            }
        };
        let full: String = sylls.concat();
        if full.is_empty() {
            return true;
        }
        let n_chars = word.chars().count();
        if n_chars > 1 {
            // 【单个辅音字母不成一个音节】嗯(n/ng)、呣(m) 这类字被塞进多字学习词，
            // 是旧版把残尾当音节学的产物：`P nengbun 能不嗯`（用户报"打 nengbun 首位
            // 一直多一个字"）。真拼音里音节最少含一个元音，a/e/o 可单独成音。
            if sylls
                .iter()
                .any(|s| s.chars().count() == 1 && !matches!(s.as_str(), "a" | "e" | "o"))
            {
                return false;
            }
            // 【一个汉字至少吃掉一个字母】`P buz 不祖哟玩`（真读音 buzuoyowan）是旧版把
            // 打到一半的残键当成词学进去的：3 个字母配 4 个字。它靠 `full.starts_with(key)`
            // 混过校验，被分段 DP 当成"bu+z 这一段"的整词，拼出「你不祖哟玩hi」。
            if key.chars().count() < n_chars {
                return false;
            }
        }
        full.starts_with(key) || key.starts_with(&full)
    }

    /// 由 `char_by_syll` 重建**字 → 读音**反向索引（见字段 `char_readings` 的说明）。
    ///
    /// 调用时机：`from_rime_dict_dir` 收尾、以及生僻库 `reap_after_append` 之后
    /// —— 那两处都会改动 `char_by_syll`，索引必须跟着更新，否则自学习校验会
    /// 查不到生僻字的读音而误拒。
    pub fn rebuild_char_readings(&mut self) {
        let mut tmp: HashMap<char, Vec<(String, u64)>> = HashMap::new();
        for (syll, list) in &self.char_by_syll {
            for (c, w) in list {
                if let Some(ch) = c.chars().next() {
                    tmp.entry(ch).or_default().push((syll.clone(), *w));
                }
            }
        }
        let mut out: HashMap<char, Vec<String>> = HashMap::with_capacity(tmp.len());
        for (ch, mut v) in tmp {
            // 读音按该字在此读音下的词频降序（与旧实现 out.sort_by 的顺序一致）
            v.sort_by(|a, b| b.1.cmp(&a.1));
            out.insert(ch, v.into_iter().map(|(s, _)| s).collect());
        }
        self.char_readings = out;
        // char_by_syll 变了，「一位之差音节」索引也必须跟着重建（同一时机）。
        self.rebuild_syll_wild();
    }

    /// 重建「一位之差音节」索引（见字段 `syll_wild` 的说明）。
    ///
    /// 单字符音节（a/o/e 与 n/d/w 这类"成音节辅音"）不参与：长度 1 的串"替换一位"
    /// 等于任意字符，只会把纠错拉向无意义单字。
    /// **遍历顺序必须确定**（先按音节字典序排序）：HashMap 迭代序每个进程不同，
    /// 同一模式可能对应多个音节（`#ian` → xian/bian/pian…），不排序的话纠错结果
    /// 每次启动都不一样 —— 与 v233/v234 的"排序必须有 tiebreaker"是同一条铁律。
    pub fn rebuild_syll_wild(&mut self) {
        let mut keys: Vec<&String> = self
            .char_by_syll
            .keys()
            .filter(|k| k.chars().count() >= 2 && k.chars().count() <= 6)
            .collect();
        keys.sort();
        let mut m: HashMap<String, String> = HashMap::with_capacity(keys.len() * 4);
        for k in keys {
            let cs: Vec<char> = k.chars().collect();
            for i in 0..cs.len() {
                let mut p = cs.clone();
                p[i] = '#';
                let pat: String = p.into_iter().collect();
                // 先到先得（字典序最小者），保证跨进程一致
                m.entry(pat).or_insert_with(|| k.clone());
            }
        }
        self.syll_wild = m;
        self.rebuild_syll_swap();
    }

    /// 重建「交换相邻两位音节」索引（见字段 `syll_swap` 的说明）。
    ///
    /// 与 `rebuild_syll_wild` 同一批键（长度 2~6 的真实音节），遍历顺序同样**先排序**：
    /// 同一模式可能对应多个音节（`anha` 交换末两位 = `ahna`? 不 —— 是 `naha` 这种），
    /// HashMap 迭代序每进程不同，不排序会让纠错结果每次启动都不一样。
    pub fn rebuild_syll_swap(&mut self) {
        let mut keys: Vec<&String> = self
            .char_by_syll
            .keys()
            .filter(|k| k.chars().count() >= 2 && k.chars().count() <= 6)
            .collect();
        keys.sort();
        let mut m: HashMap<String, String> = HashMap::with_capacity(keys.len() * 3);
        for k in keys {
            let cs: Vec<char> = k.chars().collect();
            for i in 0..cs.len() - 1 {
                // 两位相同（`aa`/`ii`）交换后还是原串，无意义
                if cs[i] == cs[i + 1] {
                    continue;
                }
                let mut p = cs.clone();
                p.swap(i, i + 1);
                let pat: String = p.into_iter().collect();
                // 先到先得（字典序最小者），保证跨进程一致
                m.entry(pat).or_insert_with(|| k.clone());
            }
        }
        self.syll_swap = m;
    }

    /// 找与 `sub` **长度相同、只差一对相邻字符互换**的真实音节（两指滚键的典型形态）。
    ///
    /// `donghau` 的 `hau` → `hua`（交换 `a`/`u`），就是用户 2026-10-30 举的例子。
    /// 返回 `None` 表示没有这种"换位"音节。
    pub fn swap_syllable(&self, sub: &str) -> Option<&str> {
        let len = sub.chars().count();
        if len < 2 || len > 6 {
            return None;
        }
        // 精确音节已先行，命中自身说明 sub 本来就是音节 —— 与 near_syllable 同口径跳过
        match self.syll_swap.get(sub) {
            Some(alt) if alt != sub => Some(alt.as_str()),
            _ => None,
        }
    }

    /// 找与 `sub` **长度相同、只差一位**的真实音节（打错一个键的典型形态）。
    ///
    /// 返回 `None` 表示没有这种"一位之差"的音节（那就只能靠删除/换位纠错）。
    pub fn near_syllable(&self, sub: &str) -> Option<&str> {
        let cs: Vec<char> = sub.chars().collect();
        if cs.len() < 2 || cs.len() > 6 {
            return None;
        }
        for i in 0..cs.len() {
            let mut p = cs.clone();
            p[i] = '#';
            let pat: String = p.into_iter().collect();
            if let Some(alt) = self.syll_wild.get(&pat) {
                // 模式里只有第 i 位是通配，其余位必然与 sub 相同 ⇒ alt 与 sub 只差一位。
                // `alt == sub` 说明 sub 自己就是音节（精确匹配已先行，这里跳过）。
                if alt != sub && self.char_by_syll.contains_key(alt.as_str()) {
                    return Some(alt.as_str());
                }
            }
        }
        None
    }
}

/// 把 (词, 带空格拼音, 词频) 写入 word_to_pinyin，保留词频最高者。
fn insert_word_pinyin(
    map: &mut HashMap<String, (String, u64)>,
    word: &str,
    pinyin: &str,
    weight: u64,
) {
    // [启动优化] 原签名收 pinyin: String（按值）→ 调用方必须先分配一个 String，
    // 即使走 Some((_, w)) if *w >= weight 分支把值丢掉。多音节分支有 55 万行，
    // 绝大多数命中「已有更优值」→ 等于白分配几十万个 String。
    // 改为 &str，只在真正插入时才分配。
    match map.get(word) {
        Some((_, w)) if *w >= weight => {}
        _ => {
            map.insert(word.to_string(), (pinyin.to_string(), weight));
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

/// 解析黑话词库 `slang.dict.yaml`：每行 `缩写 \t 释义 \t 权重`。
/// 缩写仅接受小写字母/数字（2..=14 位），只登记到 `slang_by_code`，
/// 不进入拼音词表，避免污染正常中文候选。
fn parse_slang_dict_lines(d: &mut Dict, content: &str) {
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
        let meaning = parts[1].trim();
        if !(2..=14).contains(&key.len())
            || !key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            || meaning.is_empty()
            || !meaning.chars().any(|c| c as u32 > 0x7f)
        {
            continue;
        }
        let weight: u64 = parts
            .get(2)
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(100);
        d.slang_by_code
            .entry(key)
            .or_default()
            .push((meaning.to_string(), weight));
    }
    for v in d.slang_by_code.values_mut() {
        v.sort_by(|a, b| b.1.cmp(&a.1));
        v.dedup_by(|a, b| a.0 == b.0);
    }
}

/// 从同目录加载英文词表（缺失跳过）。
///
/// 加载顺序 / 优先级：
/// - `en_builtin.dict.yaml`：**自建基础词表**（v382 起，项目自有数据，
///   `lib/dicts/en_builtin.dict.yaml` + `src/decoder/en_common.txt` 同源）；
/// - `en.dict.yaml` / `en_ext.dict.yaml`：旧 rime-ice 表的名字，GPL 来源已从
///   发行包删除，这里只保留读取路径，兼容用户本地残留的大词表（有则用、无则跳过）。
pub(crate) fn load_english_path(d: &mut Dict, dir: &Path) {
    for fname in ["en_builtin.dict.yaml", "en.dict.yaml", "en_ext.dict.yaml"] {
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
    // 【v385】收集本次显式条目，供循环结束后补「首字母触发」自动编码
    let mut phrase_rows: Vec<(String, String, u64)> = Vec::new();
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
        phrase_rows.push((code.clone(), text.to_string(), weight));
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
    // 【v385】首字母触发：中文常用语自动补一条「每字拼音首字母」编码
    // （例：今天天气不错 → jttqbc），和显式触发码并存。仅在：
    //   · 文本 2~12 个字符且每字都能查到读音（纯中文短语）；
    //   · 自动码没有被任何显式条目占用、也没有重复挂同一文本；
    // 才追加，且权重比显式码低 1，命中时显式码仍排在前面。
    for (code, text, weight) in &phrase_rows {
        let chars: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
        if chars.len() < 2 || chars.len() > 12 {
            continue;
        }
        let mut initials = String::new();
        let mut ok = true;
        for ch in &chars {
            let key = ch.to_string();
            match d.word_to_pinyin.get(&key) {
                Some((sp, _)) => match sp.chars().next() {
                    Some(c) if c.is_ascii_alphabetic() => {
                        initials.push(c.to_ascii_lowercase());
                    }
                    _ => {
                        ok = false;
                        break;
                    }
                },
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok || initials.is_empty() || &initials == code {
            continue;
        }
        // 显式码优先：自动首字母码不能顶替用户手配的触发码
        if phrase_rows.iter().any(|(c2, _, _)| c2 == &initials) {
            continue;
        }
        let list = d.word_by_code.entry(initials).or_default();
        if list.iter().any(|(w, _)| w == text) {
            continue;
        }
        list.push((text.clone(), weight.saturating_sub(1).max(1)));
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
