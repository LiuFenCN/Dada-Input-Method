//! 哒哒输入法 · clean-room 词库生成器（dictgen）
//!
//! 目的：彻底替代 rime-ice（GPL-3.0）词库内容，用全宽松许可数据自建
//! 「词 + 拼音 + 词频」，支撑闭源商用。
//!
//! 输入（`tools/dictgen/data/raw`，由 `tools/dictgen/scripts/fetch_raw.py` 采集）：
//!   - `jieba_dict.txt`     `词 词频 词性`          （jieba，MIT）
//!   - `pinyin_char.txt`    `字\t读音1,读音2,...`   （pypinyin / pinyin-data，MIT）
//!   - `pinyin_phrase.txt`  `词\t读1 读2 ...`       （pypinyin / phrase-pinyin-data，MIT）
//!   - `thuocl/*.txt`       `词\t词频`              （THUOCL 清华开放词库，MIT）
//!   - `mapull_word.txt`    `词\t读1 读2 ...`       （mapull 词表 + pypinyin 重注音，MIT）
//!                          **只用来补注音，不整表收词**（词表本身混入大量拼音拼合伪词）
//!   - `data/blocklist.txt` `词`（一行一词）         手工垃圾黑名单（随代码入库，不从网络采集）
//!   - `data/collocations.txt` `词<TAB>词频`        高频跨词性搭配（scripts/gen_collocations.py 生成）
//!   - `data/reading_overrides.txt` `字\t读音1,读音2` 手工读音修正（整行替换单字表读音）
//!
//! 管线：合并去重 → 注音（词组最长匹配 + 单字读音先验）→ 多音字展开 → 词频归一
//! 输出：
//!   - `core.dict`          核心词库（单字 + jieba 词 + 词组补充），引擎必载
//!   - `{id}.dict`          可选分类词库（idiom/place/name/tech/poem），可开关
//!
//! 用法：
//!   dictgen                                   # 默认 raw = data/raw，out = out
//!   dictgen --raw <目录> --out <目录>
//!   dictgen --check <rime词库目录>             # 追加输出对 rime 高频词的覆盖率

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// 自有权重上限：与旧 rime-ice 词库量级（~1.9e7）对齐，便于下游阈值沿用。
const MAX_WEIGHT: u64 = 20_000_000;
/// jieba 词频 → 自有权重 的线性放大系数（jieba 最高频 ≈ 3.19e6，×6 后逼近上限）。
const FREQ_SCALE: u64 = 6;
/// 【词库分层】多音节词进入「常用库」的词频门槛；低于此值写入 `core_rare.dict`。
/// 实测 core.dict 566,795 条中，阈值 1000 时常用库 109,943 条（19.4%）
/// 即覆盖 96.5% 的实际使用量 —— 启动解析从 1.16s 降到 0.21s。
/// 单音节条目**不受此阈值影响**，一律留在常用库（原因见 write_core_split）。
const RARE_SPLIT_WEIGHT: u64 = 1000;
/// 仅见于词组注音表（不在 jieba 词表）的词条权重：约等于 jieba 词频 20 的词。
/// 这类词多为成语/固定短语，收录但不喧宾夺主。
const PHRASE_ONLY_WEIGHT: u64 = 120;
/// mapull 独有词经「前缀/精确证据」确认后的权重。
/// mapull 是无词频的辞海型词表，独有 21.4 万条；只有被更长真实词借用作前缀
/// （微信 → 微信支付）或被 THUOCL 精确收录的词才算真词，给一个低于常用库门槛的
/// 权重，保证能打出来但不压过语料里有频次的词。
const MAPULL_CONFIRMED_WEIGHT: u64 = 300;
/// 可选分类词库的权重上限：保证分类词排在核心常用词之后，只作领域补充。
const CATEGORY_MAX_WEIGHT: u64 = 3_000;
/// 词条最大字数：超长词对候选无益，且会撑大字间关联（bigram）表。
const MAX_WORD_LEN: usize = 8;
/// 词组注音最长匹配窗口。
const MAX_PHRASE_LEN: usize = 8;
/// 覆盖率检查取 rime 高频词条数。
const CHECK_TOP_N: usize = 50_000;

/// 可选分类词库 → THUOCL 词表映射（id 与引擎 `OPTIONAL_DICTS` 一一对应）。
/// `net`（网络流行语）来自人工整理、自带注音的 `data/net_words.txt`（见 build_net_category）。
const CATEGORY_SOURCES: &[(&str, &[&str])] = &[
    ("idiom", &["chengyu"]),
    ("place", &["diming"]),
    ("name", &["lishimingren"]),
    ("tech", &["IT", "medical", "caijing", "car", "law"]),
    ("poem", &["poem"]),
];

/// 自有词库格式魔数（首行 `DADADICT\t1`），供引擎校验与版本演进。
const FORMAT_MAGIC: &str = "DADADICT";
const FORMAT_VERSION: u32 = 1;

fn main() {
    let mut raw_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/raw");
    let mut out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("out");
    let mut check_dir: Option<PathBuf> = None;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--raw" => {
                i += 1;
                raw_dir = PathBuf::from(args.get(i).expect("--raw 需要目录参数"));
            }
            "--out" => {
                i += 1;
                out_dir = PathBuf::from(args.get(i).expect("--out 需要目录参数"));
            }
            "--check" => {
                i += 1;
                check_dir = Some(PathBuf::from(args.get(i).expect("--check 需要目录参数")));
            }
            other => {
                eprintln!("未知参数：{}", other);
                std::process::exit(2);
            }
        }
        i += 1;
    }

    println!("[dictgen] 原始数据目录：{}", raw_dir.display());
    println!("[dictgen] 输出目录　　：{}", out_dir.display());

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut chars = load_char_table(&raw_dir.join("pinyin_char.txt"));
    let overrides = load_reading_overrides(&manifest_dir.join("data/reading_overrides.txt"));
    let n_overrides = overrides.len();
    for (c, rs) in overrides {
        chars.insert(c, rs);
    }
    println!("[dictgen] 单字注音表：{} 字（读音修正 {} 条）", chars.len(), n_overrides);

    let phrases = load_phrase_table(&raw_dir.join("pinyin_phrase.txt"));
    println!("[dictgen] 词组注音表：{} 词", phrases.len());

    let mapull = load_phrase_table(&raw_dir.join("mapull_word.txt"));
    println!("[dictgen] mapull 词语表：{} 词", mapull.len());

    let mut words = load_jieba(&raw_dir.join("jieba_dict.txt"));
    println!("[dictgen] jieba 词表：{} 词（去重后）", words.len());

    // 注音查表用合并表：pypinyin 自带词组表优先，mapull 仅补齐其缺失的条目。
    let mut lookup_phrases = phrases.clone();
    for (w, r) in &mapull {
        lookup_phrases.entry(w.clone()).or_insert_with(|| r.clone());
    }

    // 单字权重：由「词频 / 词长」聚合的字频代理，再归一化到 MAX_WEIGHT。
    // 先算：mapull 补充词（无词频）借它按「最生僻字」打分。
    let char_weight = build_char_weight(&words, &chars);

    // ---- 高频搭配表（`data/collocations.txt`，由 scripts/gen_collocations.py 生成）----
    // 词库是纯词表，只有「我+们=我们」这类**词内**组合，没有"我后面常接什么"的句法
    // 信息。于是 `woxiangchifanle` 的九键 Viterbi 里，「我+向+吃饭+了」与
    // 「我+想+吃饭+了」的差别只剩「向」(2189761) 和「想」(2176429)——差 0.01 个
    // log 单位，纯 unigram 分不开，首位就成了「我向吃饭了」。
    // 把搭配物化成词条后，「我想」从 2 个 token 变 1 个，省下的 token 惩罚
    // (22.5) 就是 P(想|我)/P(想) 的近似对数值，Viterbi 才有依据选对。
    //
    // 🔴 必须放在 `build_char_weight` **之后**：字频代理是「词频/词长」按字聚合，
    // 若把搭配表也算进去，1476 条新词会让「我」（出现在 400+ 条搭配里）的字频代理
    // 从 8.6M 暴涨到 15.5M、「想」涨 3.7 倍，进而改变 `normalize_single_chars` 的
    // 缩放因子 —— 实测连带 12091 条**无关**单字权重被重算（如 渐 276593→258355）。
    // 搭配表只该贡献词条，不该动单字的地基。
    let collocations = load_freq_table(&manifest_dir.join("data/collocations.txt"));
    // 只有【jieba 未收录】的词才是真正需要标记的"搭配词"（第 4 列 `c`）：
    // jieba 已有的（的时候 / 我要 / 其实）是语料里的真实词，标了会禁止它们
    // 作为九键候选，那是倒退。
    let mut colloc_new: HashSet<String> = HashSet::new();
    for (w, f) in &collocations {
        match words.get_mut(w) {
            // jieba 已有该词：词频取较大者，绝不压低真实词频
            Some(cur) => {
                if *f > *cur {
                    *cur = *f;
                }
            }
            None => {
                words.insert(w.clone(), *f);
                colloc_new.insert(w.clone());
            }
        }
    }
    println!(
        "[dictgen] 搭配表：{} 条，其中 {} 条 jieba 未收录（标记为搭配词，只作 Viterbi 粘合剂）",
        collocations.len(),
        colloc_new.len()
    );

    // ---- 人工裁决词条（`data/manual_words.txt`，无条件覆盖词频）----
    // 优先级 manual > collocations > jieba。只用于自动方法做不对的判断，
    // 例如 jieba 根本没收录「是的」（只有「似的」4637）⇒ 全拼 shide 首位是「似的」。
    // 必须写在源文件里：手工改 `out/core.dict` 下次重跑就没了（11-04 就这么丢过）。
    let manual = load_freq_table(&manifest_dir.join("data/manual_words.txt"));
    for (w, f) in &manual {
        words.insert(w.clone(), *f);
    }
    println!("[dictgen] 人工裁决词条：{} 条（无条件覆盖词频）", manual.len());

    // 补充词条：jieba 未收录、但词组注音表确认过的成语/固定短语。
    // mapull 只进上面的 lookup_phrases 补注音，**不整表收词**：该表 31.8 万词里
    // 21.4 万条只出现在 mapull（jieba / 词组表都没有），抽样多为「一上手 / 一书 /
    // 案土 / 振怖」这类拼音拼合伪词，且按字频代理打分能顶到 6000、挤进常用库首位。
    let mut extras: HashMap<String, (Vec<String>, u64)> = HashMap::new();
    for (w, r) in &phrases {
        if words.contains_key(w) {
            continue;
        }
        extras.insert(w.clone(), (r.clone(), PHRASE_ONLY_WEIGHT));
    }

    // mapull 独有词只保留有「真词证据」的少数（约 1 万条）：被 THUOCL 精确收录，
    // 或作为更长真实词的前缀（微信 → 微信支付）。权重压在常用库门槛之下。
    let thuocl_words = load_thuocl_words(&raw_dir.join("thuocl"));
    let confirmed = confirm_mapull_words(&mapull, &words, &phrases, &thuocl_words);
    for (w, r) in &mapull {
        if confirmed.contains(w) {
            extras.insert(w.clone(), (r.clone(), MAPULL_CONFIRMED_WEIGHT));
        }
    }
    println!(
        "[dictgen] mapull：独有词 {} 条，真词证据保留 {} 条（THUOCL {} 词）",
        mapull
            .keys()
            .filter(|w| !words.contains_key(*w) && !phrases.contains_key(*w))
            .count(),
        confirmed.len(),
        thuocl_words.len()
    );

    let blocklist = load_blocklist(&manifest_dir.join("data/blocklist.txt"));

    // 单字读音先验：词组表里逐字统计真实用读音，供多音字消歧。
    let prior = build_reading_prior(&lookup_phrases);

    // 常用字集合：只把 jieba / 词组表真正用到的字放进核心词库单字表。
    // pypinyin 单字表有 4.2 万字（含大量扩展区生僻字），全量入库会让每个音节的
    // 单字候选暴增（char_by_syll 8652 -> 50567），拖慢候选生成导致打字卡顿。
    let mut common_chars: HashSet<char> = HashSet::new();
    for w in words.keys() {
        common_chars.extend(w.chars());
    }
    for w in phrases.keys() {
        common_chars.extend(w.chars());
    }
    println!(
        "[dictgen] 常用字集合：{} 字（pypinyin 单字表 {} 字）",
        common_chars.len(),
        chars.len()
    );

    let core = build_core(
        &chars,
        &common_chars,
        &char_weight,
        &words,
        &lookup_phrases,
        &extras,
        &prior,
        &blocklist,
        &colloc_new,
    );
    println!("[dictgen] 核心词库：{} 条", core.len());

    if let Err(e) = fs::create_dir_all(&out_dir) {
        eprintln!("[dictgen] 创建输出目录失败：{}", e);
        std::process::exit(1);
    }
    write_core_split(&out_dir, &core, RARE_SPLIT_WEIGHT);

    for (id, files) in CATEGORY_SOURCES {
        let entries = build_category(
            &raw_dir.join("thuocl"),
            files,
            &chars,
            &lookup_phrases,
            &prior,
            &blocklist,
        );
        println!("[dictgen] 分类词库 {}：{} 条", id, entries.len());
        write_dict(&out_dir.join(format!("{}.dict", id)), &entries);
    }

    // 网络热词（人工整理词表 + 手写拼音，不依赖外部许可数据）
    let net_entries = build_net_category(&manifest_dir.join("data/net_words.txt"), &blocklist);
    println!("[dictgen] 分类词库 net：{} 条", net_entries.len());
    if !net_entries.is_empty() {
        write_dict(&out_dir.join("net.dict"), &net_entries);
    }

    if let Some(dir) = check_dir {
        check_coverage(&dir, &core, &words);
    }
}

/// 一条词库记录。
struct Entry {
    word: String,
    /// 带空格拼音（单字为单个音节）
    pinyin: String,
    weight: u64,
    /// 【v282】搭配词标记：写出时在第 4 列追加 `c`。
    /// 引擎据此把该词只用作九键整句 Viterbi 的组句粘合剂，不放进候选区
    /// （否则 64426 首位会从「你好」变成搭配词「你敢」，见 data/collocations.txt）。
    colloc: bool,
}

/// jieba 词频 → 自有权重（线性放大 + 钳制）。
fn norm_weight(freq: u64) -> u64 {
    freq.saturating_mul(FREQ_SCALE).clamp(1, MAX_WEIGHT)
}

/// 读音合法性：只接受 ASCII 小写字母（ü 已由 pypinyin 记作 v）。
fn valid_reading(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase())
}

/// 按行读取文本：兼容 LF / CRLF / CR-only（部分 THUOCL 词表是纯 CR 换行），
/// 并剥掉 UTF-8 BOM（否则首个词会带上 U+FEFF 导致注音失败）。
fn read_lines(path: &Path) -> Vec<String> {
    let raw = match fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("[dictgen] 读取 {} 失败：{}", path.display(), e);
            std::process::exit(1);
        }
    };
    let text = String::from_utf8_lossy(&raw);
    let body = text.strip_prefix('\u{feff}').unwrap_or_else(|| text.as_ref());
    body.split(|c| c == '\n' || c == '\r')
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .map(|l| l.to_string())
        .collect()
}

/// 载入单字注音表：`字\t读音1,读音2,...`（读音已按常用度降序）。
fn load_char_table(path: &Path) -> HashMap<char, Vec<String>> {
    let mut m: HashMap<char, Vec<String>> = HashMap::new();
    for line in read_lines(path) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut it = line.splitn(2, '\t');
        let ch = match it.next().and_then(|s| s.chars().next()) {
            Some(c) => c,
            None => continue,
        };
        let rs = it.next().unwrap_or("");
        let mut list: Vec<String> = Vec::new();
        for r in rs.split(',') {
            let r = r.trim().to_lowercase();
            if valid_reading(&r) && !list.contains(&r) {
                list.push(r);
            }
        }
        if !list.is_empty() {
            m.insert(ch, list);
        }
    }
    m
}

/// 手工读音修正：`字\t读音1,读音2`（整行替换单字表读音；文件可缺省）。
/// 单字表对个别字与现代输入习惯不一致（「嗯」只有 n，实际按 en 打），读音错了
/// 会让 DP 拿它当相邻音节的填充字往整句里插。
fn load_reading_overrides(path: &Path) -> HashMap<char, Vec<String>> {
    let mut m: HashMap<char, Vec<String>> = HashMap::new();
    if !path.exists() {
        return m;
    }
    for line in read_lines(path) {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut it = line.splitn(2, '\t');
        let ch = match it.next().and_then(|s| s.chars().next()) {
            Some(c) => c,
            None => continue,
        };
        let mut list: Vec<String> = Vec::new();
        for r in it.next().unwrap_or("").split(',') {
            let r = r.trim().to_lowercase();
            if valid_reading(&r) && !list.contains(&r) {
                list.push(r);
            }
        }
        if !list.is_empty() {
            m.insert(ch, list);
        }
    }
    m
}

/// 载入词组注音表：`词\t读1 读2 ...`（音节数必须等于字数，否则丢弃防错位）。
fn load_phrase_table(path: &Path) -> HashMap<String, Vec<String>> {
    let mut m: HashMap<String, Vec<String>> = HashMap::new();
    for line in read_lines(path) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut it = line.splitn(2, '\t');
        let word = match it.next() {
            Some(w) if !w.is_empty() => w,
            _ => continue,
        };
        let rs = it.next().unwrap_or("");
        let sylls: Vec<String> = rs
            .split_whitespace()
            .map(|s| s.trim().to_lowercase())
            .collect();
        if sylls.len() != word.chars().count() {
            continue;
        }
        if !sylls.iter().all(|s| valid_reading(s)) {
            continue;
        }
        m.insert(word.to_string(), sylls);
    }
    m
}

/// 载入 jieba 词表：`词 词频 词性`（同词取最大词频；词性不参与筛选，见文件头说明）。
fn load_jieba(path: &Path) -> HashMap<String, u64> {
    let mut m: HashMap<String, u64> = HashMap::new();
    for line in read_lines(path) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut it = line.split_whitespace();
        let word = match it.next() {
            Some(w) => w,
            None => continue,
        };
        let freq: u64 = it.next().and_then(|s| s.parse().ok()).unwrap_or(1);
        let e = m.entry(word.to_string()).or_insert(0);
        if freq > *e {
            *e = freq;
        }
    }
    m
}

/// 高频搭配表（`data/collocations.txt`）：`词<TAB>词频`，`#` 开头为注释；文件可缺省。
/// 词频是 jieba 量级，由 `scripts/gen_collocations.py` 按组成字词信的**几何平均**估出
/// （几何平均体现"搭配频率受两端共同约束"：我 再高频，我鼾 也不会常用）。
fn load_freq_table(path: &Path) -> HashMap<String, u64> {
    let mut out: HashMap<String, u64> = HashMap::new();
    if !path.exists() {
        return out;
    }
    for line in read_lines(path) {
        if line.starts_with('#') {
            continue;
        }
        let mut it = line.splitn(2, '\t');
        let w = match it.next() {
            Some(w) if !w.is_empty() => w,
            _ => continue,
        };
        let f = match it.next().and_then(|s| s.trim().parse::<u64>().ok()) {
            Some(f) => f,
            None => continue,
        };
        // 只收 2..=MAX_WORD_LEN 字的纯汉字词条：单字搭配无意义，含非汉字的
        // （AT&T / B超 之类）交给英文表处理，混进来会让 phonize_word 失败。
        let n = w.chars().count();
        if n < 2 || n > MAX_WORD_LEN || !w.chars().all(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
        {
            continue;
        }
        let e = out.entry(w.to_string()).or_insert(0);
        if f > *e {
            *e = f;
        }
    }
    out
}

/// 手工垃圾黑名单（`blocklist.txt`，一行一词，`#` 开头为注释；文件可缺省）。
/// jieba 长尾里仍有个别读音键位都成立、但在中文里不成词的条目（如「叶凯士」），
/// 无法用通用规则识别，只能按用户反馈逐条收录。
fn load_blocklist(path: &Path) -> HashSet<String> {
    let mut m: HashSet<String> = HashSet::new();
    if !path.exists() {
        return m;
    }
    for line in read_lines(path) {
        let w = line.trim();
        if w.is_empty() || w.starts_with('#') {
            continue;
        }
        m.insert(w.to_string());
    }
    m
}

/// 载入一份 THUOCL 词表：`词\t词频`。
fn load_thuocl(path: &Path) -> HashMap<String, u64> {
    let mut m: HashMap<String, u64> = HashMap::new();
    for line in read_lines(path) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.is_empty() {
            continue;
        }
        let word = parts[0];
        let freq: u64 = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
        let e = m.entry(word.to_string()).or_insert(0);
        if freq > *e {
            *e = freq;
        }
    }
    m
}

/// 汇总全部 THUOCL 词表，供 mapull 独有词做「被真实词表收录」的证据。
fn load_thuocl_words(dir: &Path) -> HashSet<String> {
    let mut out: HashSet<String> = HashSet::new();
    for (_, files) in CATEGORY_SOURCES {
        for name in *files {
            out.extend(load_thuocl(&dir.join(format!("{}.txt", name))).into_keys());
        }
    }
    out
}

/// mapull 独有词的真词证据：被 THUOCL 精确收录，或作为更长真实词的前缀
/// （微信 → 微信支付 / 官网 → 官方网站）。
///
/// 只认「前缀」：后缀和任意子串证据误伤太大 —— 实测「德举」「一世界」都能被后缀
/// 救回，而「案土 / 振怖 / 一上手」不会被前缀救回。
fn confirm_mapull_words(
    mapull: &HashMap<String, Vec<String>>,
    words: &HashMap<String, u64>,
    phrases: &HashMap<String, Vec<String>>,
    thuocl: &HashSet<String>,
) -> HashSet<String> {
    let only: HashSet<&str> = mapull
        .keys()
        .filter(|w| !words.contains_key(*w) && !phrases.contains_key(*w))
        .map(|w| w.as_str())
        .collect();

    let mut confirmed: HashSet<String> = HashSet::new();
    for w in &only {
        if thuocl.contains(*w) {
            confirmed.insert((*w).to_string());
        }
    }
    for w in words.keys().chain(thuocl.iter()) {
        let bounds: Vec<usize> = w.char_indices().map(|(i, _)| i).collect();
        // 前缀至少 2 字，且必须是**更短**的严格前缀（k < 字数）
        for k in 2..bounds.len() {
            let p = &w[..bounds[k]];
            if only.contains(p) {
                confirmed.insert(p.to_string());
            }
        }
    }
    confirmed
}

/// 单字读音先验：词组表中每个字实际用到的读音计数（多音字消歧依据）。
fn build_reading_prior(phrases: &HashMap<String, Vec<String>>) -> HashMap<char, HashMap<String, u32>> {
    let mut m: HashMap<char, HashMap<String, u32>> = HashMap::new();
    for (w, rs) in phrases {
        for (c, r) in w.chars().zip(rs.iter()) {
            *m.entry(c).or_default().entry(r.clone()).or_insert(0) += 1;
        }
    }
    m
}

/// 单字权重：以 `Σ(词频 / 词长)` 作为字频代理（长词不因多字而虚高），
/// 再按全局最大值归一化到 `MAX_WEIGHT`，保证排序铺满整个量程不被钳制压平。
fn build_char_weight(
    words: &HashMap<String, u64>,
    chars: &HashMap<char, Vec<String>>,
) -> HashMap<char, u64> {
    let mut acc: HashMap<char, f64> = HashMap::new();
    for (w, f) in words {
        let n = w.chars().count() as f64;
        if n <= 0.0 {
            continue;
        }
        let share = *f as f64 / n;
        for c in w.chars() {
            *acc.entry(c).or_insert(0.0) += share;
        }
    }
    let max = acc.values().cloned().fold(0.0f64, f64::max);
    let mut out: HashMap<char, u64> = HashMap::new();
    for c in chars.keys() {
        let v = acc.get(c).copied().unwrap_or(0.0);
        let w = if v <= 0.0 || max <= 0.0 {
            1
        } else {
            ((v / max) * MAX_WEIGHT as f64)
                .round()
                .clamp(1.0, MAX_WEIGHT as f64) as u64
        };
        out.insert(*c, w);
    }
    out
}

/// 构建核心词库：单字（多音字展开）+ jieba 词（带词频）+ 补充词（词组表 / 少量 mapull）。
fn build_core(
    chars: &HashMap<char, Vec<String>>,
    common_chars: &HashSet<char>,
    char_weight: &HashMap<char, u64>,
    words: &HashMap<String, u64>,
    lookup: &HashMap<String, Vec<String>>,
    extras: &HashMap<String, (Vec<String>, u64)>,
    prior: &HashMap<char, HashMap<String, u32>>,
    blocklist: &HashSet<String>,
    colloc: &HashSet<String>,
) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    let mut skipped_no_reading = 0usize;
    let mut skipped_blocked = 0usize;
    let mut added_jieba = 0usize;
    let mut added_char = 0usize;

    // ---- 单字：多音字展开为多行（每读音一行，权重按读音先验分账，见 reading_weight）----
    // 只收「常用字」（jieba/词组表真正用到的字）。pypinyin 单字表含 4.2 万字
    // （大量扩展区生僻字），全量入库会让每个音节的单字候选暴增
    // （实测 char_by_syll 8652 -> 50567），每按一键都要遍历全部候选 → 打字卡顿。
    for (c, readings) in chars {
        if !common_chars.contains(c) {
            continue;
        }
        let w = char_weight.get(c).copied().unwrap_or(1);
        for r in readings {
            out.push(Entry {
                colloc: false,
                word: c.to_string(),
                pinyin: r.clone(),
                weight: reading_weight(w, *c, r, readings, prior),
            });
            added_char += 1;
        }
    }

    // ---- jieba 词：注音 → 词频归一 ----
    let mut keys: Vec<&String> = words.keys().collect();
    keys.sort(); // 输出确定性
    for w in keys {
        let n = w.chars().count();
        if n < 2 || n > MAX_WORD_LEN {
            continue;
        }
        if blocklist.contains(w) {
            skipped_blocked += 1;
            continue;
        }
        match phonize_word(w, lookup, chars, prior) {
            Some(s) => {
                added_jieba += 1;
                out.push(Entry {
                    colloc: colloc.contains(w),
                    word: w.clone(),
                    pinyin: s.join(" "),
                    weight: norm_weight(words[w]),
                });
            }
            // 含非汉字（如 AT&T / B超）→ 交由英文词表处理
            None => skipped_no_reading += 1,
        }
    }

    // ---- 补充词：jieba 未收录（词组表补成语/惯用语，mapull 只留真词证据）----
    let mut ekeys: Vec<&String> = extras.keys().collect();
    ekeys.sort();
    let mut added_extra = 0usize;
    for w in ekeys {
        let n = w.chars().count();
        if n < 2 || n > MAX_WORD_LEN {
            continue;
        }
        if blocklist.contains(w) {
            skipped_blocked += 1;
            continue;
        }
        let (sylls, weight) = &extras[w];
        out.push(Entry {
            colloc: false,
            word: w.clone(),
            pinyin: sylls.join(" "),
            weight: *weight,
        });
        added_extra += 1;
    }

    println!(
        "[dictgen] 核心：单字读音 {} 条 / jieba 词 {} 条 / 补充词 {} 条（跳过无注音 {} 条 / 黑名单 {} 条）",
        added_char, added_jieba, added_extra, skipped_no_reading, skipped_blocked
    );

    sort_entries(&mut out);
    out
}

/// 构建一份可选分类词库：多个 THUOCL 词表合并，逐文件归一化到 `CATEGORY_MAX_WEIGHT`。
fn build_category(
    thuocl_dir: &Path,
    files: &[&str],
    chars: &HashMap<char, Vec<String>>,
    phrases: &HashMap<String, Vec<String>>,
    prior: &HashMap<char, HashMap<String, u32>>,
    blocklist: &HashSet<String>,
) -> Vec<Entry> {
    let mut merged: HashMap<String, u64> = HashMap::new();
    for name in files {
        let m = load_thuocl(&thuocl_dir.join(format!("{}.txt", name)));
        let max = m.values().copied().max().unwrap_or(0);
        if max == 0 {
            continue;
        }
        for (w, f) in m {
            // 逐文件归一化：各词表量级互不相干，直接比大小会失真
            let scaled = ((f as f64 / max as f64) * CATEGORY_MAX_WEIGHT as f64)
                .round()
                .clamp(1.0, CATEGORY_MAX_WEIGHT as f64) as u64;
            let e = merged.entry(w).or_insert(0);
            if scaled > *e {
                *e = scaled;
            }
        }
    }

    let mut out: Vec<Entry> = Vec::new();
    let mut keys: Vec<&String> = merged.keys().collect();
    keys.sort();
    for w in keys {
        let n = w.chars().count();
        if n < 2 || n > MAX_WORD_LEN || blocklist.contains(w) {
            continue;
        }
        if let Some(s) = phonize_word(w, phrases, chars, prior) {
            out.push(Entry {
                colloc: false,
                word: w.clone(),
                pinyin: s.join(" "),
                weight: merged[w],
            });
        }
    }
    sort_entries(&mut out);
    out
}

/// 构建可选分类词库 `net.dict`：读取 `data/net_words.txt`（每行 `词\t拼音\t权重`）。
/// 只收纯汉字词条、拼音音节数必须与字数一致，权重钳制在分类词库上限内。
fn build_net_category(path: &Path, blocklist: &HashSet<String>) -> Vec<Entry> {
    let Ok(content) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out: Vec<Entry> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split('\t').map(|s| s.trim()).collect();
        if f.len() < 3 {
            continue;
        }
        let word = f[0];
        let n = word.chars().count();
        if n < 2 || n > MAX_WORD_LEN || blocklist.contains(word) || !seen.insert(word.to_string()) {
            continue;
        }
        // 只收纯汉字（跳过含英文/符号的词条，避免拼音与字形不匹配）
        if !word.chars().all(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) {
            continue;
        }
        let syllables: Vec<&str> = f[1].split_whitespace().collect();
        if syllables.len() != n || !syllables.iter().all(|s| valid_reading(s)) {
            eprintln!("[dictgen] net 跳过（拼音不匹配）: {}", word);
            continue;
        }
        let weight: u64 = f[2]
            .parse::<u64>()
            .unwrap_or(100)
            .clamp(1, CATEGORY_MAX_WEIGHT);
        out.push(Entry {
            word: word.to_string(),
            pinyin: syllables.join(" "),
            weight,
            colloc: false,
        });
    }
    sort_entries(&mut out);
    out
}

/// 输出确定性：权重降序 → 词长降序 → 词面字典序。
fn sort_entries(v: &mut [Entry]) {
    v.sort_by(|a, b| {
        b.weight
            .cmp(&a.weight)
            .then_with(|| b.word.chars().count().cmp(&a.word.chars().count()))
            .then_with(|| a.word.cmp(&b.word))
    });
}

/// 给一个词注音：优先词组表，其次「最长词组匹配」逐段切分，
/// 未命中段回退单字表（多音字按读音先验选常用读音）。
/// 任一字无读音（非汉字）→ 返回 None（交由英文词表处理）。
fn phonize_word(
    word: &str,
    phrases: &HashMap<String, Vec<String>>,
    chars: &HashMap<char, Vec<String>>,
    prior: &HashMap<char, HashMap<String, u32>>,
) -> Option<Vec<String>> {
    // 整词命中词组表：直接采用
    if let Some(r) = phrases.get(word) {
        if r.len() == word.chars().count() {
            return Some(r.clone());
        }
    }
    let cs: Vec<char> = word.chars().collect();
    let mut out: Vec<String> = Vec::with_capacity(cs.len());
    let mut i = 0usize;
    while i < cs.len() {
        let mut matched = false;
        let maxlen = MAX_PHRASE_LEN.min(cs.len() - i);
        let mut l = maxlen;
        while l >= 2 {
            let seg: String = cs[i..i + l].iter().collect();
            if let Some(r) = phrases.get(&seg) {
                if r.len() == l {
                    out.extend(r.iter().cloned());
                    i += l;
                    matched = true;
                    break;
                }
            }
            l -= 1;
        }
        if matched {
            continue;
        }
        let c = cs[i];
        let rs = chars.get(&c)?;
        out.push(pick_reading(c, rs, prior));
        i += 1;
    }
    Some(out)
}

/// 多音字各读音的权重分账：整字字频按「词组表里该字实际用这个读音的次数」切分
/// （拉普拉斯平滑：该读音计数 +1，除以所有读音计数之和 + 读音数）。
///
/// 旧版每个读音直接沿用整字字频（与旧 8105 字表约定一致），于是「的」在 `di` 上
/// 顶满 747 万、压过「第」的 147 万 —— 用户打**完整**音节 `diyifa` 时首位组出「的一发」。
/// 分账后次要读音回落到它真实的使用量级；单读音字原样返回，任何读音权重 ≥1
/// （翻几页仍能找到），且不会超过整字权重。
fn reading_weight(
    char_w: u64,
    c: char,
    r: &str,
    readings: &[String],
    prior: &HashMap<char, HashMap<String, u32>>,
) -> u64 {
    if readings.len() <= 1 {
        return char_w;
    }
    let m = prior.get(&c);
    let cnt = |x: &str| m.and_then(|mm| mm.get(x)).copied().unwrap_or(0) as u64;
    let total: u64 = readings.iter().map(|x| cnt(x)).sum();
    let share = (cnt(r) + 1) as f64 / (total + readings.len() as u64) as f64;
    ((char_w as f64 * share).round() as u64).clamp(1, char_w)
}

/// 多音字消歧：按词组表统计的读音先验取最高；无先验则取单字表首项（最常用）。
fn pick_reading(c: char, rs: &[String], prior: &HashMap<char, HashMap<String, u32>>) -> String {
    if rs.len() == 1 {
        return rs[0].clone();
    }
    if let Some(m) = prior.get(&c) {
        let mut best = &rs[0];
        let mut best_n = 0u32;
        for r in rs {
            let n = m.get(r).copied().unwrap_or(0);
            if n > best_n {
                best_n = n;
                best = r;
            }
        }
        if best_n > 0 {
            return best.clone();
        }
    }
    rs[0].clone()
}

/// 【词库分层】把核心词库同时写成 `core.dict`（常用）与 `core_rare.dict`（偏僻）。
///
/// 分层规则（**第一条是硬性约束，不是优化取舍**）：
///   1. **单音节条目（单个汉字）无条件进常用库**。
///      `syll_set` / `char_by_syll` / `syll_by_t9` / `syll_to_t9` / `char_by_t9`
///      这些索引**只由单字条目构建**。若某个读音的单字全被划进偏僻库，
///      那串拼音会**整个音节识别不出来 → 直接打不出字**。
///   2. 多音节词按词频：`weight >= rare_threshold` 进常用库，否则进偏僻库。
///
/// 引擎侧：启动只**同步**加载 `core.dict`，`core_rare.dict` 由后台线程分块追加
/// （见 `src/bin/dada_engine.rs::spawn_rare_loader`）。追加完成后与拆分前等价。
///
/// 注意本函数取 `&[Entry]` 而非消费它 —— 调用方之后还要用完整 `core` 做覆盖率检查。
fn write_core_split(dir: &Path, entries: &[Entry], rare_threshold: u64) {
    use std::io::Write;
    let p_common = dir.join("core.dict");
    let p_rare = dir.join("core_rare.dict");
    let (fc, fr) = match (fs::File::create(&p_common), fs::File::create(&p_rare)) {
        (Ok(a), Ok(b)) => (a, b),
        _ => {
            eprintln!("[dictgen] 创建分层词库文件失败");
            std::process::exit(1);
        }
    };
    let mut wc = std::io::BufWriter::new(fc);
    let mut wr = std::io::BufWriter::new(fr);
    let mut n_common = 0usize;
    let mut n_rare = 0usize;
    let mut n_single = 0usize;
    let r = (|| -> std::io::Result<()> {
        writeln!(wc, "{}\t{}", FORMAT_MAGIC, FORMAT_VERSION)?;
        writeln!(wr, "{}\t{}", FORMAT_MAGIC, FORMAT_VERSION)?;
        for e in entries {
            let single = e.pinyin.split_whitespace().count() <= 1;
            // 第 4 列 `c` = 搭配词（见 Entry::colloc）。引擎只把它当九键 Viterbi
            // 的组句粘合剂，不放进候选区。
            let tag = if e.colloc { "\tc" } else { "" };
            if single || e.weight >= rare_threshold {
                if single {
                    n_single += 1;
                }
                writeln!(wc, "{}\t{}\t{}{}", e.word, e.pinyin, e.weight, tag)?;
                n_common += 1;
            } else {
                writeln!(wr, "{}\t{}\t{}{}", e.word, e.pinyin, e.weight, tag)?;
                n_rare += 1;
            }
        }
        wc.flush()?;
        wr.flush()
    })();
    if let Err(e) = r {
        eprintln!("[dictgen] 写分层词库失败：{}", e);
        std::process::exit(1);
    }
    let mb = |p: &Path| fs::metadata(p).map(|m| m.len() as f64 / 1048576.0).unwrap_or(0.0);
    println!(
        "[dictgen] 词库分层：core.dict {} 条（{:.2} MB，含单字 {}）/ core_rare.dict {} 条（{:.2} MB），阈值 多音节词频 >= {}",
        n_common, mb(&p_common), n_single, n_rare, mb(&p_rare), rare_threshold
    );
}

/// 写出自有紧凑格式：首行魔数 + 版本，其后 `词\t拼音\t权重`。
fn write_dict(path: &Path, entries: &[Entry]) {
    use std::io::Write;
    let f = match fs::File::create(path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("[dictgen] 创建 {} 失败：{}", path.display(), e);
            std::process::exit(1);
        }
    };
    let mut w = std::io::BufWriter::new(f);
    let mut write = || -> std::io::Result<()> {
        writeln!(w, "{}\t{}", FORMAT_MAGIC, FORMAT_VERSION)?;
        for e in entries {
            writeln!(w, "{}\t{}\t{}", e.word, e.pinyin, e.weight)?;
        }
        w.flush()
    };
    if let Err(e) = write() {
        eprintln!("[dictgen] 写 {} 失败：{}", path.display(), e);
        std::process::exit(1);
    }
    let mb = fs::metadata(path).map(|m| m.len() as f64 / 1048576.0).unwrap_or(0.0);
    println!("[dictgen] 已写出 {}（{:.2} MB）", path.display(), mb);
}

/// 质量度量。
///
/// 主指标：**常用词覆盖** —— jieba 词频 Top-N 词（jieba 是 MIT 的权威常用度来源）
/// 有多少进入了核心词库；这是防回归底线，正常应接近 100%。
///
/// 参考指标：对 rime-ice 高频词的覆盖率。该数字**不能作为验收标准**：
/// rime-ice 的 base 词库由语料 n-gram 统计而来，Top5 万里大量是
/// 「了吧 / 指的是 / 我的 / 注册时间」这类非词串，任何干净的词典数据源
/// 都无法也不应覆盖它们（实测补入 31.8 万词的 mapull 词典只多覆盖 439 条）。
fn check_coverage(rime_dir: &Path, entries: &[Entry], words: &HashMap<String, u64>) {
    let have: HashSet<&str> = entries.iter().map(|e| e.word.as_str()).collect();

    // ---- 主指标：jieba 常用词覆盖 ----
    let mut common: Vec<(&String, u64)> = words.iter().map(|(w, f)| (w, *f)).collect();
    common.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    common.truncate(CHECK_TOP_N);
    let hit = common.iter().filter(|(w, _)| have.contains(w.as_str())).count();
    println!(
        "[check] 常用词覆盖（jieba 词频 Top{}）：{}/{} = {:.2}%",
        common.len(),
        hit,
        common.len(),
        hit as f64 * 100.0 / common.len().max(1) as f64
    );

    // ---- 参考指标：rime-ice 高频词覆盖率 ----
    let mut cands: Vec<PathBuf> = Vec::new();
    for name in ["base.dict.yaml", "8105.dict.yaml"] {
        let p = rime_dir.join(name);
        if p.exists() {
            cands.push(p);
        }
    }
    if cands.is_empty() {
        println!("[check] {} 下未找到 rime 词库，跳过参考指标", rime_dir.display());
        return;
    }
    let mut rime: Vec<(String, u64)> = Vec::new();
    for p in cands {
        for line in read_lines(&p) {
            if line.starts_with('#') || line.starts_with("---") {
                continue;
            }
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() < 2 {
                continue;
            }
            let w = parts[0].trim();
            if w.is_empty() {
                continue;
            }
            let wt: u64 = parts.get(2).and_then(|s| s.trim().parse().ok()).unwrap_or(1);
            rime.push((w.to_string(), wt));
        }
    }
    rime.sort_by(|a, b| b.1.cmp(&a.1));
    rime.truncate(CHECK_TOP_N);
    if rime.is_empty() {
        println!("[check] rime 词库无有效词条，跳过参考指标");
        return;
    }
    let hit = rime.iter().filter(|(w, _)| have.contains(w.as_str())).count();
    println!(
        "[check][参考] rime 高频 Top{} 覆盖率：{}/{} = {:.2}%（含语料 n-gram 噪声，非验收标准）",
        rime.len(),
        hit,
        rime.len(),
        hit as f64 * 100.0 / rime.len() as f64
    );
}
