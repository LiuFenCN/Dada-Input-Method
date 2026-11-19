//! 输入统计：字数 / 词频 / 速度 / 日序列。
//!
//! 三条硬约束：
//! 1. **只落本机**：数据写在安装目录 `data/input_stats.json`，不出机器、不进同步通道。
//! 2. **不阻塞按键**：计数只在内存里做（一次哈希自增），落盘交给后台线程；
//!    按键路径上绝不做序列化或磁盘 I/O。
//! 3. **可关可清**：`enabled=false` 时一个字节都不记；清空接口直接丢弃内存与文件。
//!
//! 统计口径：
//! - `chars`：上屏文本里**非空白**字符数（中文/字母/标点都算，空格与换行不算）。
//! - `words`：按**上屏单元**计词频（中文一次上屏就是一个词，英文单词也可能整词上屏）。
//! - `keys`：引擎收到的 KeyDown 次数（含未上屏的按键），用来算「平均几键一字」。
//! - `selections`：候选点选次数，用来算「候选命中率」。
//! - `peak_cpm`：60 秒滚动窗口里的峰值字/分钟。
//! - `streak`：连续有输入的天数（今天没打字就从昨天往回数）。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// 词频表上限。超了就砍掉低频长尾，防止文件无限膨胀。
const MAX_WORDS: usize = 20_000;
/// 速度窗口：60 秒。
const LIVE_WINDOW_MS: u64 = 60_000;

fn default_version() -> u32 {
    1
}

fn default_true() -> bool {
    true
}

/// 单日统计。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DayStats {
    #[serde(default)]
    pub chars: u64,
    #[serde(default)]
    pub commits: u64,
    #[serde(default)]
    pub keys: u64,
    #[serde(default)]
    pub selections: u64,
    #[serde(default)]
    pub peak_cpm: u64,
    /// 0-23 点各自的字数（热力图直接用）。
    #[serde(default)]
    pub hours: [u64; 24],
    /// 这一天是**按历史词库推算**补出来的，不是真实逐键记录。
    /// 前端必须区别显示（深浅/斜纹 + "推算"标注），不然就是把猜测伪装成测量。
    #[serde(default)]
    pub estimated: bool,
}

/// 落盘结构。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StatsData {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub total_chars: u64,
    #[serde(default)]
    pub total_commits: u64,
    #[serde(default)]
    pub total_keys: u64,
    #[serde(default)]
    pub total_selections: u64,
    /// 第一次有记录的时间（毫秒时间戳，0 = 还没有）。
    #[serde(default)]
    pub first_ms: u64,
    #[serde(default)]
    pub updated_ms: u64,
    /// "2026-11-19" -> 当日统计
    #[serde(default)]
    pub days: BTreeMap<String, DayStats>,
    /// 上屏单元 -> 次数
    #[serde(default)]
    pub words: BTreeMap<String, u64>,
}

impl Default for StatsData {
    fn default() -> Self {
        Self {
            version: 1,
            enabled: true,
            total_chars: 0,
            total_commits: 0,
            total_keys: 0,
            total_selections: 0,
            first_ms: 0,
            updated_ms: 0,
            days: BTreeMap::new(),
            words: BTreeMap::new(),
        }
    }
}

/// 统计器。`Engine` 持 `Arc<Mutex<StatsStore>>`，HTTP 线程只读快照。
pub struct StatsStore {
    path: PathBuf,
    data: StatsData,
    dirty: bool,
    /// 本进程启动时间：算「本次使用」。
    started_ms: u64,
    /// 最近 60 秒的上屏 (时间戳, 字数)，算实时速度。
    recent: Vec<(u64, u64)>,
    /// 上屏序号（BongoCat 之类的外部消费者靠它判断「又打了一段」）。
    seq: u64,
    last_commit_ms: u64,
    /// 本次进程内上屏字数。
    session_chars: u64,
}

impl StatsStore {
    /// 从磁盘加载（文件缺失/损坏都退回空统计，绝不 panic）。
    pub fn load(path: PathBuf) -> Self {
        let data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<StatsData>(&s).ok())
            .unwrap_or_default();
        Self {
            path,
            data,
            dirty: false,
            started_ms: now_ms(),
            recent: Vec::new(),
            seq: 0,
            last_commit_ms: 0,
            session_chars: 0,
        }
    }

    /// 加载到某个目录下的 `input_stats.json`。
    pub fn load_from_dir(dir: impl AsRef<Path>) -> Self {
        Self::load(dir.as_ref().join("input_stats.json"))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn enabled(&self) -> bool {
        self.data.enabled
    }

    /// 开关。关闭时连「按键数」都不记。
    pub fn set_enabled(&mut self, enabled: bool) {
        if self.data.enabled != enabled {
            self.data.enabled = enabled;
            self.dirty = true;
        }
    }

    /// 一次 KeyDown。
    pub fn on_key(&mut self) {
        if !self.data.enabled {
            return;
        }
        let now = now_ms();
        self.data.total_keys = self.data.total_keys.saturating_add(1);
        let day = self.day_mut(now);
        day.keys = day.keys.saturating_add(1);
        self.dirty = true;
    }

    /// 一次候选点选。
    pub fn on_selection(&mut self) {
        if !self.data.enabled {
            return;
        }
        let now = now_ms();
        self.data.total_selections = self.data.total_selections.saturating_add(1);
        let day = self.day_mut(now);
        day.selections = day.selections.saturating_add(1);
        self.dirty = true;
    }

    /// 一次上屏。`text` 是真正落进输入框的内容。
    pub fn on_commit(&mut self, text: &str) {
        if !self.data.enabled {
            return;
        }
        let chars = text.chars().filter(|c| !c.is_whitespace()).count() as u64;
        if chars == 0 {
            return;
        }
        let now = now_ms();
        if self.data.first_ms == 0 {
            self.data.first_ms = now;
        }
        self.data.updated_ms = now;
        self.data.total_chars = self.data.total_chars.saturating_add(chars);
        self.data.total_commits = self.data.total_commits.saturating_add(1);
        self.session_chars = self.session_chars.saturating_add(chars);
        self.seq = self.seq.saturating_add(1);
        self.last_commit_ms = now;

        let hour = local_parts(now).3 as usize;
        let day = self.day_mut(now);
        day.chars = day.chars.saturating_add(chars);
        day.commits = day.commits.saturating_add(1);
        if hour < 24 {
            day.hours[hour] = day.hours[hour].saturating_add(chars);
        }

        // 词频：只收「像一个词」的上屏单元（去掉纯符号/超长串），
        // 单字母不上榜，否则英文逐键直通会把字母刷满榜。
        let key: String = text.trim().chars().take(32).collect();
        if !key.is_empty()
            && !key.chars().all(|c| c.is_ascii_punctuation() || c.is_whitespace())
            && (key.chars().count() > 1 || key.chars().any(is_cjk))
        {
            *self.data.words.entry(key).or_insert(0) += 1;
            if self.data.words.len() > MAX_WORDS {
                self.prune_words();
            }
        }

        // 速度窗口
        self.recent.push((now, chars));
        self.recent
            .retain(|(ts, _)| now.saturating_sub(*ts) <= LIVE_WINDOW_MS);
        let cpm = self.current_cpm(now);
        let day = self.day_mut(now);
        if cpm > day.peak_cpm {
            day.peak_cpm = cpm;
        }
        self.dirty = true;
    }

    /// 当前 60 秒窗口速度（字/分钟）。刚开打时按实际跨度折算，避免虚高。
    fn current_cpm(&self, now: u64) -> u64 {
        let chars: u64 = self.recent.iter().map(|(_, c)| *c).sum();
        if chars == 0 {
            return 0;
        }
        let oldest = self.recent.first().map(|(t, _)| *t).unwrap_or(now);
        // 至少按 5 秒折算，否则前两秒的爆发会把数字拉到天上。
        let span = now.saturating_sub(oldest).max(5_000);
        chars.saturating_mul(60_000) / span
    }

    /// 词频超限：保留次数 >= 2 的词，仍超就从最低频开始砍到 8 千。
    fn prune_words(&mut self) {
        let mut counts: Vec<u64> = self.data.words.values().copied().collect();
        counts.sort_unstable_by(|a, b| b.cmp(a));
        let cut = counts.get(counts.len().min(8_000)).copied().unwrap_or(2).max(2);
        self.data.words.retain(|_, c| *c >= cut);
        // 极端情况（比如全是 2 次的词）再兜一层硬上限。
        if self.data.words.len() > MAX_WORDS {
            let mut items: Vec<(String, u64)> =
                self.data.words.iter().map(|(k, v)| (k.clone(), *v)).collect();
            items.sort_unstable_by(|a, b| b.1.cmp(&a.1));
            items.truncate(MAX_WORDS);
            self.data.words = items.into_iter().collect();
        }
    }

    fn day_mut(&mut self, now: u64) -> &mut DayStats {
        let key = day_key(now);
        self.data.days.entry(key).or_default()
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// 序列化用于落盘（在锁外写文件，调用方负责）。
    pub fn serialize(&mut self) -> Option<String> {
        if !self.dirty {
            return None;
        }
        self.dirty = false;
        serde_json::to_string(&self.data).ok()
    }

    /// 原子落盘：同目录临时文件 + 替换，失败不破坏旧文件。
    pub fn save(&mut self) {
        let Some(json) = self.serialize() else {
            return;
        };
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = self.path.with_extension("json.tmp");
        if std::fs::write(&tmp, &json).is_ok() {
            // Windows 上 rename 覆盖已存在文件会失败，先删旧的再换。
            let _ = std::fs::remove_file(&self.path);
            if std::fs::rename(&tmp, &self.path).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }

    /// 清空（内存 + 文件），保留开关状态。
    pub fn clear(&mut self) {
        let enabled = self.data.enabled;
        self.data = StatsData {
            enabled,
            ..Default::default()
        };
        self.recent.clear();
        self.seq = 0;
        self.session_chars = 0;
        self.last_commit_ms = 0;
        self.dirty = true;
        self.save();
    }

    /// 完整快照（设置页与外部消费者共用）。字段名与前端 TS 类型一一对应。
    pub fn snapshot_json(&self) -> serde_json::Value {
        let now = now_ms();
        let today_key = day_key(now);
        let empty = DayStats::default();
        let today = self.data.days.get(&today_key).unwrap_or(&empty);

        let days: Vec<serde_json::Value> = self
            .data
            .days
            .iter()
            .map(|(k, v)| {
                serde_json::json!({
                    "date": k,
                    "chars": v.chars,
                    "commits": v.commits,
                    "keys": v.keys,
                    "selections": v.selections,
                    "peak_cpm": v.peak_cpm,
                    "hours": v.hours,
                    "estimated": v.estimated,
                })
            })
            .collect();

        // 词频榜：最多 40 条，次数降序、同次数按词排。
        let mut words: Vec<(&String, &u64)> = self.data.words.iter().collect();
        words.sort_unstable_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
        let words_json: Vec<serde_json::Value> = words
            .into_iter()
            .take(40)
            .map(|(w, c)| serde_json::json!({ "word": w, "count": c }))
            .collect();

        let span_days = if self.data.first_ms == 0 {
            0
        } else {
            (now.saturating_sub(self.data.first_ms) / 86_400_000).max(1)
        };
        let estimated_days = self.data.days.values().filter(|v| v.estimated).count();

        serde_json::json!({
            "version": self.data.version,
            "enabled": self.data.enabled,
            "total_chars": self.data.total_chars,
            "total_commits": self.data.total_commits,
            "total_keys": self.data.total_keys,
            "total_selections": self.data.total_selections,
            "first_ms": self.data.first_ms,
            "updated_ms": self.data.updated_ms,
            "span_days": span_days,
            "estimated_days": estimated_days,
            "streak": self.streak(now),
            "today": {
                "date": today_key,
                "chars": today.chars,
                "commits": today.commits,
                "keys": today.keys,
                "selections": today.selections,
                "peak_cpm": today.peak_cpm,
                "hours": today.hours,
            },
            "days": days,
            "words": words_json,
            "live": self.live_json(now),
        })
    }

    /// 轻量实时快照：外部挂件（BongoCat）每秒拉一次，别让它拉全量。
    pub fn live_json(&self, now: u64) -> serde_json::Value {
        let today = self
            .data
            .days
            .get(&day_key(now))
            .cloned()
            .unwrap_or_default();
        serde_json::json!({
            "enabled": self.data.enabled,
            "seq": self.seq,
            "cpm": self.current_cpm(now),
            "chars_last_60s": self.recent.iter().map(|(_, c)| *c).sum::<u64>(),
            "session_chars": self.session_chars,
            "session_ms": now.saturating_sub(self.started_ms),
            "last_commit_ms": self.last_commit_ms,
            "idle_ms": if self.last_commit_ms == 0 {
                0
            } else {
                now.saturating_sub(self.last_commit_ms)
            },
            "today_chars": today.chars,
            "today_peak_cpm": today.peak_cpm,
            "total_chars": self.data.total_chars,
        })
    }

    /// 连续有输入的天数。
    pub fn streak(&self, now: u64) -> u64 {        let today = ymd_to_days(day_key_ymd(now));
        let has = |days: i64| {
            let (y, m, d) = days_to_ymd(days);
            self.data
                .days
                .get(&format!("{:04}-{:02}-{:02}", y, m, d))
                .is_some_and(|s| s.chars > 0)
        };
        let start = if has(today) {
            today
        } else if has(today - 1) {
            today - 1
        } else {
            return 0;
        };
        let mut n = 0u64;
        let mut d = start;
        while has(d) {
            n += 1;
            d -= 1;
        }
        n
    }

    /// 【v332】按历史词库快照，推算「统计功能上线之前」的每日打字量。
    ///
    /// 为什么必须标成推算：真实逐键记录只有 2026-11-19 之后才有（`input_stats.json`
    /// 第一天才落盘）。更早的日序列没有任何真实计数器还能恢复，唯一剩下的信号是
    /// `user_dict.yaml` 的历史备份 —— 词库每次上屏都会给对应词 +1。
    ///
    /// 口径（刻意选最保守的那种）：
    /// * 只统计**两份快照里都存在**的词，看它计数涨了多少（交集增量）。
    ///   这样 2026-10-05 / 10-17 两次「导入 rime 词库」不会变成假高峰 ——
    ///   导入只灌新词，不会抬高已有词的计数。
    /// * 增量按区间天数均分（区间内没有更细的信号）。
    /// * 字数 = 词数 × 实测「字/词」比；按键/点选同理用实测比值外推。
    /// * 小时分布沿用真实日的作息曲线（只用于热力图配色，不参与总量）。
    /// * **真实日绝不覆盖**；重跑只重算自己写过的推算日，总量重新求和，幂等。
    pub fn backfill_from_lexicon(&mut self, dir: impl AsRef<Path>) -> BackfillReport {
        let dir = dir.as_ref();
        let mut snaps: Vec<DictSnap> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(dir) {
            for ent in rd.flatten() {
                let name = ent.file_name().to_string_lossy().to_string();
                // 备份文件名五花八门：`.yaml.bak_before_v233_20261028`、`.backup_20260926_003347.yaml`、
                // `.yaml.merged20839`…… 不能按扩展名筛（第一版就是这么漏掉了 14 份快照，
                // 只剩 4 份可用 → 区间太粗、增量被磨平）。只按前缀筛 + 内容形态校验。
                if !name.starts_with("user_dict") {
                    continue;
                }
                if name.ends_with(".reg") || name.ends_with(".txt") {
                    continue;
                }
                let size = ent.metadata().ok().map(|m| m.len()).unwrap_or(0);
                if size < 4096 {
                    continue;
                }
                let Some(counts) = parse_dict_counts(&ent.path()) else {
                    continue;
                };
                if counts.is_empty() {
                    continue;
                }
                let Some(day) = snap_day(&ent.path()) else {
                    continue;
                };
                snaps.push(DictSnap { day, counts });
            }
        }
        // 同一天可能有多份（合并前/合并后/回滚前）：按 (日期, 总词量) 升序排，
        // dedup 保留**词量最小**的那份 = 导入动作**之前**的真实状态。
        // 反过来会把一次「导入后又回滚」当成已经打过那么多字。
        snaps.sort_by(|a, b| {
            a.day
                .cmp(&b.day)
                .then_with(|| dict_mass(&a.counts).cmp(&dict_mass(&b.counts)))
        });
        snaps.dedup_by_key(|s| s.day);
        if snaps.len() < 2 {
            return BackfillReport::fail("词库快照不足 2 份（需要有历史备份才能推算）");
        }

        // 真实统计的起始日：第一个「非推算且有字数」的日子
        let measured: Option<i64> = self
            .data
            .days
            .iter()
            .filter(|(_, v)| !v.estimated && v.chars > 0)
            .filter_map(|(k, _)| parse_day_key(k))
            .min();
        let Some(measured_day) = measured else {
            return BackfillReport::fail("没有真实统计日可对照，无法外推口径");
        };

        // 外推用的比值全部来自真实测量
        let cpw = if self.data.total_commits > 0 {
            self.data.total_chars as f64 / self.data.total_commits as f64
        } else {
            1.9
        };
        let kpc = if self.data.total_chars > 0 {
            self.data.total_keys as f64 / self.data.total_chars as f64
        } else {
            2.9
        };
        let sel_pc = if self.data.total_commits > 0 {
            self.data.total_selections as f64 / self.data.total_commits as f64
        } else {
            0.9
        };
        let mut prof = [0u64; 24];
        let mut prof_total = 0u64;
        for (_, v) in self.data.days.iter() {
            if v.estimated || v.chars == 0 {
                continue;
            }
            for (h, c) in v.hours.iter().enumerate() {
                prof[h] += *c;
                prof_total += *c;
            }
        }

        // 交集增量 → 区间日均
        let mut per_day: BTreeMap<i64, f64> = BTreeMap::new();
        for w in snaps.windows(2) {
            let (a, b) = (&w[0], &w[1]);
            if b.day <= a.day {
                continue;
            }
            let mut typed = 0u64;
            for (word, &ca) in a.counts.iter() {
                if let Some(&cb) = b.counts.get(word) {
                    if cb > ca {
                        typed += cb - ca;
                    }
                }
            }
            let from = a.day;
            let to = b.day.min(measured_day);
            if to <= from {
                continue;
            }
            let each = typed as f64 / (to - from) as f64;
            for d in from..to {
                *per_day.entry(d).or_insert(0.0) += each;
            }
        }

        let mut written = 0usize;
        let mut total_words = 0u64;
        let mut total_chars = 0u64;
        let mut first_day: Option<i64> = None;
        for (&d, &w) in per_day.iter() {
            if d >= measured_day {
                continue;
            }
            let words = w.round() as u64;
            if words == 0 {
                continue;
            }
            let key = day_key_of(d);
            if self.data.days.get(&key).is_some_and(|v| !v.estimated) {
                continue; // 真实数据不动
            }
            let chars = (words as f64 * cpw).round() as u64;
            let mut hours = [0u64; 24];
            if prof_total > 0 {
                let mut acc = 0u64;
                for h in 0..24 {
                    hours[h] = (chars as f64 * prof[h] as f64 / prof_total as f64).round() as u64;
                    acc += hours[h];
                }
                if acc < chars {
                    let busiest = (0..24).max_by_key(|h| prof[*h]).unwrap_or(9);
                    hours[busiest] += chars - acc;
                } else if acc > chars {
                    let mut over = acc - chars;
                    for h in (0..24).rev() {
                        let take = hours[h].min(over);
                        hours[h] -= take;
                        over -= take;
                        if over == 0 {
                            break;
                        }
                    }
                }
            }
            self.data.days.insert(
                key,
                DayStats {
                    chars,
                    commits: words,
                    keys: (chars as f64 * kpc).round() as u64,
                    selections: (words as f64 * sel_pc).round() as u64,
                    peak_cpm: 0,
                    hours,
                    estimated: true,
                },
            );
            written += 1;
            total_words += words;
            total_chars += chars;
            first_day = Some(first_day.map_or(d, |f: i64| f.min(d)));
        }

        // 总量按日序列重算（真实日 + 推算日），避免重复累加
        let mut tc = 0u64;
        let mut tcm = 0u64;
        let mut tk = 0u64;
        let mut ts = 0u64;
        for v in self.data.days.values() {
            tc += v.chars;
            tcm += v.commits;
            tk += v.keys;
            ts += v.selections;
        }
        self.data.total_chars = tc;
        self.data.total_commits = tcm;
        self.data.total_keys = tk;
        self.data.total_selections = ts;
        if let Some(d) = first_day {
            let e = (d as u64).saturating_mul(86_400_000);
            if self.data.first_ms == 0 || self.data.first_ms > e {
                self.data.first_ms = e;
            }
        }
        self.dirty = true;
        self.save();

        BackfillReport {
            ok: written > 0,
            from: first_day.map(day_key_of).unwrap_or_default(),
            to: day_key_of(measured_day - 1),
            days: written,
            words: total_words,
            chars: total_chars,
            snapshots: snaps.len(),
            method: "词库快照交集增量 → 日均 → × 实测字词比".to_string(),
            reason: String::new(),
        }
    }
}

/// 词库快照（从 `user_dict*.yaml` 恢复的累计词频）。
struct DictSnap {
    day: i64,
    counts: BTreeMap<String, u64>,
}

fn dict_mass(counts: &BTreeMap<String, u64>) -> u64 {
    counts.values().copied().sum()
}

/// 推算结果（HTTP 直接回给设置页）。
#[derive(Debug, Clone, Serialize)]
pub struct BackfillReport {
    pub ok: bool,
    pub from: String,
    pub to: String,
    pub days: usize,
    pub words: u64,
    pub chars: u64,
    pub snapshots: usize,
    pub method: String,
    pub reason: String,
}

impl BackfillReport {
    fn fail(reason: &str) -> Self {
        Self {
            ok: false,
            from: String::new(),
            to: String::new(),
            days: 0,
            words: 0,
            chars: 0,
            snapshots: 0,
            method: String::new(),
            reason: reason.to_string(),
        }
    }
}

/// 解析一份词库快照的 P 模式词频（TSV：`P\tkey\tword\tcount\t[pinyin]`）。
fn parse_dict_counts(path: &Path) -> Option<BTreeMap<String, u64>> {
    let text = std::fs::read_to_string(path).ok()?;
    if !text.contains('\t') {
        return None; // 不是 TSV 词库（旧格式/别的文件），不猜
    }
    let mut out: BTreeMap<String, u64> = BTreeMap::new();
    for line in text.lines() {
        let mut it = line.split('\t');
        if it.next() != Some("P") {
            continue;
        }
        let _key = it.next();
        let word = match it.next() {
            Some(w) if !w.is_empty() => w,
            _ => continue,
        };
        let cnt = it
            .next()
            .and_then(|c| c.trim().parse::<u64>().ok())
            .unwrap_or(0);
        if cnt == 0 {
            continue;
        }
        let e = out.entry(word.to_string()).or_insert(0);
        if cnt > *e {
            *e = cnt;
        }
    }
    Some(out)
}

/// 快照日期：优先文件名里的 `YYYYMMDD` / 10 位 epoch，取不到就用文件修改时间。
fn snap_day(path: &Path) -> Option<i64> {
    let name = path.file_name()?.to_string_lossy().to_string();
    let mut runs: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in name.chars() {
        if ch.is_ascii_digit() {
            cur.push(ch);
        } else if !cur.is_empty() {
            runs.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        runs.push(cur);
    }
    for r in &runs {
        if r.len() == 10 {
            if let Ok(sec) = r.parse::<i64>() {
                if (1_600_000_000..2_000_000_000).contains(&sec) {
                    return Some(sec / 86_400);
                }
            }
        }
        if r.len() >= 8 {
            let (ys, ms, ds) = (&r[0..4], &r[4..6], &r[6..8]);
            if let (Ok(y), Ok(m), Ok(d)) = (ys.parse::<i32>(), ms.parse::<u32>(), ds.parse::<u32>()) {
                if (2000..=2099).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d) {
                    return Some(ymd_to_days((y, m, d)));
                }
            }
        }
    }
    let ms = std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as i64;
    Some(ms / 86_400_000)
}

/// `2026-11-19` → 自 1970-01-01 起的天数。
fn parse_day_key(s: &str) -> Option<i64> {
    let mut it = s.split('-');
    let y = it.next()?.parse::<i32>().ok()?;
    let m = it.next()?.parse::<u32>().ok()?;
    let d = it.next()?.parse::<u32>().ok()?;
    Some(ymd_to_days((y, m, d)))
}

/// 天数 → `2026-11-19`
fn day_key_of(days: i64) -> String {
    let (y, m, d) = days_to_ymd(days);
    format!("{:04}-{:02}-{:02}", y, m, d)
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF)
}

// ============ 时间与日期 ============

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 本地时间 (年, 月, 日, 时, 分)。
#[cfg(windows)]
fn local_parts(_now: u64) -> (i32, u32, u32, u32, u32) {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    // windows 0.58 起 `GetLocalTime()` 直接返回 SYSTEMTIME（不再写传出参数）。
    let st = unsafe { GetLocalTime() };
    (
        st.wYear as i32,
        st.wMonth as u32,
        st.wDay as u32,
        st.wHour as u32,
        st.wMinute as u32,
    )
}

/// 非 Windows 退化为 UTC（Android/Linux 端不展示统计页，够用）。
#[cfg(not(windows))]
fn local_parts(now: u64) -> (i32, u32, u32, u32, u32) {
    let days = (now / 86_400_000) as i64;
    let rem_min = (now / 60_000) % 1_440;
    let (y, m, d) = days_to_ymd(days);
    (y, m, d, (rem_min / 60) as u32, (rem_min % 60) as u32)
}

fn day_key(now: u64) -> String {
    let (y, m, d, _, _) = local_parts(now);
    format!("{:04}-{:02}-{:02}", y, m, d)
}

fn day_key_ymd(now: u64) -> (i32, u32, u32) {
    let (y, m, d, _, _) = local_parts(now);
    (y, m, d)
}

/// 公历 <-> 自 1970-01-01 起的天数（Howard Hinnant 算法，纯整数，无时区偷换）。
fn ymd_to_days((y, m, d): (i32, u32, u32)) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = ((m as i64) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + (d as i64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn days_to_ymd(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((y + if m <= 2 { 1 } else { 0 }) as i32, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_persists() {
        let dir = std::env::temp_dir().join(format!("dada_stats_test_{}", now_ms()));
        let _ = std::fs::create_dir_all(&dir);
        let mut s = StatsStore::load_from_dir(&dir);
        s.on_key();
        s.on_key();
        s.on_commit("你好");
        s.on_commit("hello world");
        s.on_selection();
        let json = s.snapshot_json();
        assert_eq!(json["total_chars"], 2 + 10, "非空白字符数");
        assert_eq!(json["today"]["commits"], 2);
        // 两次上屏各形成一条词频记录（同次数时按词排序，不假定中文优先）
        let words = json["words"].as_array().expect("words array");
        assert_eq!(words.len(), 2);
        assert!(words.iter().all(|w| w["count"] == 1));
        s.save();
        let again = StatsStore::load_from_dir(&dir);
        assert_eq!(again.data.total_chars, 12);
        assert!(again.data.days.len() >= 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disabled_records_nothing() {
        let dir = std::env::temp_dir().join(format!("dada_stats_off_{}", now_ms()));
        let _ = std::fs::create_dir_all(&dir);
        let mut s = StatsStore::load_from_dir(&dir);
        s.set_enabled(false);
        s.on_key();
        s.on_commit("你好");
        assert_eq!(s.data.total_chars, 0);
        assert_eq!(s.data.total_keys, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn date_roundtrip() {
        for z in [-1000i64, 0, 20_000, 20_800] {
            assert_eq!(ymd_to_days(days_to_ymd(z)), z);
        }
    }
}
