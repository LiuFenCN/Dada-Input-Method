//! 哒哒输入法 · clean-room 词库生成器（dictgen）
//!
//! 目的：彻底替代 rime-ice（GPL-3.0）词库内容，用全宽松许可数据自建
//! 「词 + 拼音 + 词频」，支撑闭源商用。
//!
//! 输入（`tools/dictgen/data/raw`，由 `scripts/fetch_raw.py` 采集）：
//!   - `jieba_dict.txt`     `词 词频 词性`          （jieba，MIT）
//!   - `pinyin_char.txt`    `字\t读音1,读音2,...`   （pypinyin / pinyin-data，MIT）
//!   - `pinyin_phrase.txt`  `词\t读1 读2 ...`       （pypinyin / phrase-pinyin-data，MIT）
//!   - `thuocl/*.txt`       `词\t词频`              （THUOCL 清华开放词库，MIT）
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
/// 仅见于词组注音表（不在 jieba 词表）的词条权重：约等于 jieba 词频 20 的词。
/// 这类词多为成语/固定短语，收录但不喧宾夺主。
const PHRASE_ONLY_WEIGHT: u64 = 120;
/// 可选分类词库的权重上限：保证分类词排在核心常用词之后，只作领域补充。
const CATEGORY_MAX_WEIGHT: u64 = 3_000;
/// 词条最大字数：超长词对候选无益，且会撑大字间关联（bigram）表。
const MAX_WORD_LEN: usize = 8;
/// 词组注音最长匹配窗口。
const MAX_PHRASE_LEN: usize = 8;
/// 覆盖率检查取 rime 高频词条数。
const CHECK_TOP_N: usize = 50_000;

/// 可选分类词库 → THUOCL 词表映射（id 与引擎 `OPTIONAL_DICTS` 一一对应）。
/// `net`（网络流行语）暂无宽松许可数据源，待补；缺失时引擎自动跳过。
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

    let chars = load_char_table(&raw_dir.join("pinyin_char.txt"));
    println!("[dictgen] 单字注音表：{} 字", chars.len());

    let phrases = load_phrase_table(&raw_dir.join("pinyin_phrase.txt"));
    println!("[dictgen] 词组注音表：{} 词", phrases.len());

    let words = load_jieba(&raw_dir.join("jieba_dict.txt"));
    println!("[dictgen] jieba 词表：{} 词（去重后）", words.len());

    // 单字读音先验：词组表里逐字统计真实用读音，供多音字消歧。
    let prior = build_reading_prior(&phrases);
    // 单字权重：由「词频 / 词长」聚合的字频代理，再归一化到 MAX_WEIGHT。
    let char_weight = build_char_weight(&words, &chars);

    let core = build_core(&chars, &char_weight, &words, &phrases, &prior);
    println!("[dictgen] 核心词库：{} 条", core.len());

    if let Err(e) = fs::create_dir_all(&out_dir) {
        eprintln!("[dictgen] 创建输出目录失败：{}", e);
        std::process::exit(1);
    }
    write_dict(&out_dir.join("core.dict"), &core);

    for (id, files) in CATEGORY_SOURCES {
        let entries = build_category(&raw_dir.join("thuocl"), files, &chars, &phrases, &prior);
        println!("[dictgen] 分类词库 {}：{} 条", id, entries.len());
        write_dict(&out_dir.join(format!("{}.dict", id)), &entries);
    }

    if let Some(dir) = check_dir {
        check_coverage(&dir, &core);
    }
}

/// 一条词库记录。
struct Entry {
    word: String,
    /// 带空格拼音（单字为单个音节）
    pinyin: String,
    weight: u64,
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

/// 载入 jieba 词表：`词 词频 词性`（同词取最大词频）。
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

/// 构建核心词库：单字（多音字展开）+ jieba 词 + 词组注音表补充词。
fn build_core(
    chars: &HashMap<char, Vec<String>>,
    char_weight: &HashMap<char, u64>,
    words: &HashMap<String, u64>,
    phrases: &HashMap<String, Vec<String>>,
    prior: &HashMap<char, HashMap<String, u32>>,
) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    let mut emitted: HashSet<String> = HashSet::new();
    let mut skipped_no_reading = 0usize;

    // ---- 单字：多音字展开为多行（每个读音一行，权重相同，与旧 8105 字表约定一致）----
    for (c, readings) in chars {
        let w = char_weight.get(c).copied().unwrap_or(1);
        for r in readings {
            out.push(Entry {
                word: c.to_string(),
                pinyin: r.clone(),
                weight: w,
            });
        }
    }

    // ---- jieba 词：合并去重 → 注音 → 词频归一 ----
    let mut keys: Vec<&String> = words.keys().collect();
    keys.sort(); // 输出确定性
    for w in keys {
        let n = w.chars().count();
        if n < 2 || n > MAX_WORD_LEN {
            continue;
        }
        match phonize_word(w, phrases, chars, prior) {
            Some(s) => {
                emitted.insert(w.clone());
                out.push(Entry {
                    word: w.clone(),
                    pinyin: s.join(" "),
                    weight: norm_weight(words[w]),
                });
            }
            // 含非汉字（如 AT&T / B超）→ 交由英文词表处理
            None => skipped_no_reading += 1,
        }
    }

    // ---- 词组注音表补充：jieba 未收录的固定短语（成语/惯用语），给低权重 ----
    let mut pkeys: Vec<&String> = phrases.keys().collect();
    pkeys.sort();
    let mut added_phrase = 0usize;
    for w in pkeys {
        let n = w.chars().count();
        if n < 2 || n > MAX_WORD_LEN || emitted.contains(w) {
            continue;
        }
        let sylls = &phrases[w];
        out.push(Entry {
            word: w.clone(),
            pinyin: sylls.join(" "),
            weight: PHRASE_ONLY_WEIGHT,
        });
        emitted.insert(w.clone());
        added_phrase += 1;
    }

    println!(
        "[dictgen] 核心：单字读音 {} 条 / jieba 词 {} 条 / 词组补充 {} 条（跳过无注音 {} 条）",
        chars.values().map(|v| v.len()).sum::<usize>(),
        words.len().min(emitted.len()),
        added_phrase,
        skipped_no_reading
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
        if n < 2 || n > MAX_WORD_LEN {
            continue;
        }
        if let Some(s) = phonize_word(w, phrases, chars, prior) {
            out.push(Entry {
                word: w.clone(),
                pinyin: s.join(" "),
                weight: merged[w],
            });
        }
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

/// 覆盖率检查：取 rime 词库按权重降序的前 N 词，统计其中有多少已进入自有词库。
/// rime 词库仅作**度量基准**，不参与生成、不随产品分发。
fn check_coverage(rime_dir: &Path, entries: &[Entry]) {
    let mut cands: Vec<PathBuf> = Vec::new();
    for name in ["base.dict.yaml", "8105.dict.yaml"] {
        let p = rime_dir.join(name);
        if p.exists() {
            cands.push(p);
        }
    }
    if cands.is_empty() {
        println!("[check] {} 下未找到 rime 词库，跳过覆盖率检查", rime_dir.display());
        return;
    }
    let have: HashSet<&str> = entries.iter().map(|e| e.word.as_str()).collect();
    let mut rime: Vec<(String, u64)> = Vec::new();
    for p in cands {
        for line in read_lines(&p) {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("---") {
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
        println!("[check] rime 词库无有效词条，跳过");
        return;
    }
    let hit = rime.iter().filter(|(w, _)| have.contains(w.as_str())).count();
    println!(
        "[check] rime 高频 Top{} 覆盖率：{}/{} = {:.2}%",
        rime.len(),
        hit,
        rime.len(),
        hit as f64 * 100.0 / rime.len() as f64
    );
}
