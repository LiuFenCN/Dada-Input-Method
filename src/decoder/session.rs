//! 平台中立的解码会话（M0：统一各端状态机，消除 FFI 漂移）
//!
//! 安卓 JNI（`ime-android/src/decoder_jni.rs`）与 Windows C-ABI
//! （`ime-win/src/lib.rs`）曾经各自复制了一份 `DecoderSession` 结构体和
//! 全拼/双拼/笔画/英文/九键 T9 的状态机逻辑，任何一端新增键盘逻辑都得手动
//! 同步到另一端，极易漂移。本模块把这份**跨端共享的状态机**收口到解码核心，
//! 各端 FFI 壳只做字符串编组（JNI 的 `String[]` / C-ABI 的 `|`、`\n` 分隔）
//! 并委托本模块的方法，行为天然一致，新增键盘只需改这里一处。
//!
//! 方法统一返回 Rust 原生类型（如 `Vec<Vec<String>>`），由 FFI 层负责编组，
//! 因此本模块与具体平台（JNI / C-ABI / 未来 Linux fcitx5）完全无关。

use super::{
    decode_double_pinyin_scheme, decode_english, decode_pinyin, decode_stroke, decode_t9_forced,
    decode_t9_with_segments, decode_wubi, expand_double_pinyin, is_wubi_full_code, split_t9,
    DoublePinyinScheme, Dict, FuzzyConfig, PinyinResult, T9Result, UserDict, UserDictEntry,
};

/// 解码会话：词典 + 九键数字串缓冲(自动切分) + 最近一次结果缓存。
///
/// 跨调用保持存活（输入法单用户，进程内一个会话足够）；各端 FFI 用
/// `OnceLock<Mutex<DecoderSession>>` 持有本实例。
pub struct DecoderSession {
    /// 词典（由 `Dict::from_rime_dict_dir` 加载）
    pub dict: Dict,
    /// 个人词库 overlay（自学习：用户常选词频率叠加进 `dict` 工作副本）
    pub user_dict: UserDict,
    /// 个人词库持久化文件路径（app 私有目录下的 user_dict.txt）
    pub user_dict_path: Option<String>,
    /// 基础词库目录（用于 reset / 重新导入后还原 `dict`）
    pub dict_dir: Option<String>,
    /// 九键当前数字串（自动切分，无需逐音节确认）
    pub t9_digits: String,
    /// 最近一次 decode_t9 结果（缓存，避免每次重新切分）
    pub t9_cache: Option<T9Result>,
    /// 当前九键强制拼音（按段，空串=自动），供逐字组词消费首音节时保持剩余段锁定
    pub t9_forced: Vec<String>,
    /// 当前双拼方案（由 `set_scheme` 设置；默认小鹤）
    pub scheme: DoublePinyinScheme,
    /// 最近一次 decode_pinyin / decode_double_pinyin 结果（候选词用）
    pub last_pinyin: Option<PinyinResult>,
    /// 当前模糊拼音配置（默认全关）
    pub fuzzy_config: FuzzyConfig,
}

impl DecoderSession {
    /// 用加载好的词典创建会话，其余状态置空、默认小鹤双拼。
    pub fn new(dict: Dict) -> Self {
        Self {
            dict,
            user_dict: UserDict::new(),
            user_dict_path: None,
            dict_dir: None,
            t9_digits: String::new(),
            t9_cache: None,
            t9_forced: Vec::new(),
            scheme: DoublePinyinScheme::Flypy,
            last_pinyin: None,
            fuzzy_config: FuzzyConfig::empty(),
        }
    }

    /// 记录基础词库目录（用于 reset / 重新导入后还原 `dict`）。
    pub fn set_dict_dir(&mut self, dir: &str) {
        self.dict_dir = Some(dir.to_string());
    }

    /// 加载个人词库文件并叠加进工作词典。
    pub fn load_user_dict(&mut self, path: &str) {
        self.user_dict_path = Some(path.to_string());
        let p = std::path::Path::new(path);
        self.user_dict = UserDict::from_file(p);
        self.user_dict.apply_to(&mut self.dict);
    }

    /// 保存个人词库到已记录路径（若未设置路径则无操作）。
    pub fn save_user_dict(&self) {
        if let Some(path) = &self.user_dict_path {
            let _ = self.user_dict.save(std::path::Path::new(path));
        }
    }

    /// 记录一次用户选择并立即生效（叠加进工作词典）。调用方负责在合适时机 `save_user_dict`。
    /// `mode`: 0=全拼/双拼, 1=九键；`key` 为对应 lookup key（全拼去空格拼音 / 九键数字串）；
    /// `pinyin_spaced` 仅全拼需要（带空格拼音，补全 word_to_pinyin）。
    pub fn record_user_choice(&mut self, mode: u8, key: &str, word: &str, pinyin_spaced: &str) {
        // 部分输入的选择落到【完整拼音】上（如 "s"→是 记成 shi、"wuh"→芜湖 记成 wuhu）：
        // 旧实现把 s→是、wuh→芜湖 记在部分键上，而前缀/整句解码只查完整音节拼出的 key，
        // 那些权重永远用不上（用户反复选"是"、"芜湖"都顶不上去）。完整键对前缀路径
        // （wuh -> wuhu）、整句路径（wuhu -> 芜湖）都能吃到自学习权重。
        let canon = if mode == 0 {
            self.canonical_pinyin_key(word, key, pinyin_spaced)
        } else {
            key.to_string()
        };
        self.user_dict.record(mode, &canon, word, pinyin_spaced);
        self.user_dict.apply_entry(&mut self.dict, mode, &canon, word, pinyin_spaced);
    }

    /// 从词典反推 `word` 的完整拼音作规范化 key（优先 word_to_pinyin，其次调用方给的
    /// 带空格拼音；都取不到则保留原 key）。只取多音节/单音节的连续拼接（去空格）。
    fn canonical_pinyin_key(&self, word: &str, key: &str, pinyin_spaced: &str) -> String {
        // 单字多音字（如 行=xing/hang、长=chang/zhang）：优先选与【本次输入】一致的读音，
        // 避免 word_to_pinyin 只存"词频最高/最先"的一个读音导致张冠李戴——
        // 打 x 选「行」若被记成 hang，行 就会莫名顶到 h 首位、而 x 首位永远上不去。
        if word.chars().count() == 1 && !key.is_empty() {
            let readings = self.dict.syllable_readings_of(word);
            if let Some(r) = readings.iter().find(|r| r.as_str() == key) {
                return r.clone(); // 完整读音输入（如 xing 选 行）
            }
            if let Some(r) = readings.iter().find(|r| r.starts_with(key)) {
                return r.clone(); // 部分输入（如 x 选 行 → xing）
            }
            if let Some(r) = readings.first() {
                return r.clone(); // 兜底：取词频最高读音
            }
        }
        let full_from_dict: String = self
            .dict
            .word_to_pinyin
            .get(word)
            .map(|(sp, _)| sp.split_whitespace().collect())
            .unwrap_or_default();
        if !full_from_dict.is_empty() {
            return full_from_dict;
        }
        if !pinyin_spaced.is_empty() {
            let full: String = pinyin_spaced.split_whitespace().collect();
            if !full.is_empty() {
                return full;
            }
        }
        key.to_string()
    }

    /// 重置个人词库：清空记录、丢弃叠加、从基础词库目录重建 `dict`。
    pub fn reset_user_dict(&mut self) {
        self.user_dict = UserDict::new();
        if let Some(dir) = &self.dict_dir {
            self.dict = Dict::from_rime_dict_dir(std::path::Path::new(dir));
        }
        if let Some(path) = &self.user_dict_path {
            let _ = self.user_dict.save(std::path::Path::new(path));
        }
    }

    /// 取当前个人词库全量快照（用于跨端同步广播，双向对等合并的最小单元列表）。
    pub fn user_dict_snapshot(&self) -> Vec<UserDictEntry> {
        self.user_dict.to_sync_entries()
    }

    /// 本地个人词库是否有变更（跨端同步轮询据此避免频繁全量快照）。
    pub fn user_dict_dirty(&self) -> bool {
        self.user_dict.is_dirty()
    }

    /// 广播快照后清零变更标记。
    pub fn mark_user_dict_clean(&mut self) {
        self.user_dict.mark_clean();
    }

    /// 双向对等合并对端词库快照（幂等：可反复接收同一快照，权重取最大值、不膨胀），
    /// 并把新权重叠加进工作词典。返回发生变更的条目数（0 = 无变化）。
    pub fn merge_user_dict_entries(&mut self, entries: &[UserDictEntry]) -> usize {
        let changed = self.user_dict.merge_entries(entries);
        if changed > 0 {
            // apply_to 全量重放（内部 max 幂等），把合并进来的更高权重/新词叠加进工作词典
            self.user_dict.apply_to(&mut self.dict);
            self.save_user_dict();
        }
        changed
    }

    /// 从磁盘重新加载个人词库并叠加进工作词典（跨端合并落盘后热重载用）。
    /// 与 `load_user_dict` 等价但复用已记录路径；`apply_to` 内部 max 幂等，
    /// 重复加载同一份数据不会让工作词典权重膨胀。
    pub fn reload_user_dict(&mut self) {
        if let Some(path) = &self.user_dict_path {
            self.user_dict = UserDict::from_file(std::path::Path::new(path));
            self.user_dict.apply_to(&mut self.dict);
            log::info!("[dada] reload_user_dict from {}", path);
        }
    }

    /// 运行时导入 rime 标准词库文件，合并进当前索引（保留个人词库叠加）。
    /// 返回新增词条数。
    pub fn import_rime_dict(&mut self, path: &str) -> usize {
        let p = std::path::Path::new(path);
        let added = UserDict::import_rime_dict_file(p, &mut self.dict).unwrap_or(0);
        // 重新叠加个人词库（import 可能新增了用户词的底层音节）
        self.user_dict.apply_to(&mut self.dict);
        added
    }

    /// 清空当前输入状态（拼音结果 + 九键数字串）。
    pub fn reset(&mut self) {
        self.t9_digits.clear();
        self.t9_forced = Vec::new();
        self.t9_cache = None;
        self.last_pinyin = None;
    }

    /// 设置当前双拼方案。
    pub fn set_scheme(&mut self, scheme: DoublePinyinScheme) {
        self.scheme = scheme;
    }

    /// 设置模糊拼音配置并立即重新应用到工作词典。
    /// 注意：会覆盖 `dict` 现有的 fuzzy 映射；如已叠加个人词库，调用后仍保留。
    pub fn set_fuzzy_config(&mut self, cfg: FuzzyConfig) {
        self.fuzzy_config = cfg.clone();
        self.dict.apply_fuzzy(&cfg);
        // 重新叠加个人词库（apply_fuzzy 清空了 fuzzy 映射，但个人词权重已写入 dict，
        // 这里 apply_to 只会增强/补充，不会丢失之前的记录）。
        self.user_dict.apply_to(&mut self.dict);
    }

    // ---- 全拼 ----

    /// 全拼解码：输入完整/进行中字母串，返回最优组词（composition）。
    /// 候选词用 `pinyin_candidates` 取。
    pub fn input_pinyin(&mut self, s: &str) -> String {
        let result = decode_pinyin(s, &self.dict);
        let composition = result.composition.clone();
        self.last_pinyin = Some(result);
        composition
    }

    /// 组字区拼音显示（音节分词）："wu hu qi fei" / 进行中 "wo zhi d"。
    /// 与九键 T9 的 "ni hao" 显示一致，方便用户看到当前在第几个音节。
    pub fn pinyin_preedit(&self) -> String {
        let Some(r) = &self.last_pinyin else {
            return String::new();
        };
        let mut s = r.syllables_pinyin.join(" ");
        if !r.remainder.is_empty() {
            if !s.is_empty() {
                s.push(' ');
            }
            s.push_str(&r.remainder);
        }
        s
    }

    /// 取上一次 `input_pinyin` / `input_double_pinyin` 的候选词（优先整词）。
    pub fn pinyin_candidates(&self) -> Vec<String> {
        self.last_pinyin
            .as_ref()
            .map(|r| r.candidates.iter().map(|(w, _)| w.clone()).collect())
            .unwrap_or_default()
    }

    /// 【哒哒输入法】"选分词、保留剩余拼音续打"：
    /// 在最近一次全拼解码结果上，判断所选汉字/词 `word` 消费到哪个音节，返回未被消费的
    /// 尾部拼音（如 "fangxing" 里选 "方" → "xing"，"wuhuqifei" 里选 "呜呼" → "qifei"，
    /// 选整句 "呜呼起飞" 或末段 "起飞" → 空）。若无法判定或已全部消费则返回空串
    /// （调用方按"整词结束、整体上屏"处理）。
    ///
    /// 规则：
    /// - 多字词/整句（如 "呜呼"、"起飞"、"呜呼起飞"）：每字一音节。若 `word` 与拼音序列
    ///   的前 n 个音节匹配（整词查 `word_by_pinyin`，或逐字对照 `char_by_syll`），
    ///   则消费这 n 个音节，返回 `syllables[n..].concat()`。这样支持"每个分词单独选择、
    ///   剩余续打"；整句选中时 n 等于全部音节 → 返回空（整体上屏）。
    /// - 单字候选：定位其在音节序列中第一个出现的音节索引 `i`，消费 `syllables[0..=i]`，
    ///   返回 `syllables[i+1..].concat()`。这样既支持选首音节保留尾部（方→xing），也支持
    ///   直接选末音节（行→空，不残留错误拼音）。
    pub fn pinyin_input_remaining(&self, word: &str) -> String {
        let Some(r) = &self.last_pinyin else {
            return String::new();
        };
        let sylls = &r.syllables_pinyin;
        if sylls.is_empty() || word.is_empty() {
            return String::new();
        }
        let n = word.chars().count();
        if n > sylls.len() {
            // 词比音节还长：无法消费（如把整段拼音当词提交），按整词结束处理。
            return String::new();
        }
        // 多字词/整句：整词查词库或逐字对照音节，匹配则消费前 n 个音节。
        if n > 1 {
            let mut matched = false;
            let key: String = sylls[..n].concat();
            if let Some(list) = self.dict.word_by_pinyin.get(&key) {
                if list.iter().any(|(w, _)| w == word) {
                    matched = true;
                }
            }
            if !matched {
                let chars: Vec<char> = word.chars().collect();
                matched = chars.iter().enumerate().all(|(i, ch)| {
                    let target = ch.to_string();
                    self.dict
                        .char_by_syll
                        .get(&sylls[i])
                        .map(|l| l.iter().any(|(c, _)| c.as_str() == target.as_str()))
                        .unwrap_or(false)
                });
            }
            if matched {
                if n >= sylls.len() {
                    return String::new();
                }
                return sylls[n..].concat();
            }
            return String::new();
        }
        // 单字：在音节序列里定位。
        for (i, s) in sylls.iter().enumerate() {
            let contains = self
                .dict
                .char_by_syll
                .get(s)
                .map(|l| l.iter().any(|(c, _)| c == word))
                .unwrap_or(false);
            if contains {
                if i + 1 >= sylls.len() {
                    return String::new();
                }
                return sylls[i + 1..].concat();
            }
        }
        // 定位不到（例如音节本身走模糊等价）：保守返回空串。
        String::new()
    }

    // ---- 双拼 ----

    /// 双拼解码（按当前 `scheme`）：把连续键码串（每 2 字符一音节）转为全拼后组词，
    /// 返回最优组词（composition）。
    pub fn input_double_pinyin(&mut self, s: &str) -> String {
        let result = decode_double_pinyin_scheme(s, self.scheme, &self.dict);
        let composition = result.composition.clone();
        self.last_pinyin = Some(result);
        composition
    }

    /// 双拼键码串展开成可读全拼（音节间 `'` 分隔），只展开不解码、不改会话状态。
    /// 候选栏顶部显示它而非原始码（如 `nihc` 显示成 `ni'hao`）。
    pub fn double_pinyin_expand(&self, s: &str) -> String {
        expand_double_pinyin(s, self.scheme)
    }

    // ---- 笔画 ----

    /// 笔画解码：输入 h/s/p/n/z（横竖撇捺折，也兼容 1~5）序列，返回前缀匹配候选汉字。
    pub fn input_stroke(&self, s: &str) -> Vec<String> {
        decode_stroke(s, &self.dict)
            .into_iter()
            .map(|(c, _)| c)
            .collect()
    }

    // ---- 五笔 86 ----

    /// 五笔解码：输入 1~4 位字根码（a~y，z 为学习键），返回候选（精确码优先，
    /// 其次短码，同长按词频）。码不完整时走前缀匹配。
    pub fn input_wubi(&self, s: &str) -> Vec<String> {
        decode_wubi(s, &self.dict)
    }

    /// 该五笔编码是否已打满 4 码（UI 可据此决定唯一候选自动上屏）。
    pub fn is_wubi_full_code(&self, s: &str) -> bool {
        is_wubi_full_code(s)
    }

    // ---- 英文 ----

    /// 英文解码：直通输入 + 词表前缀匹配，返回候选词（首项为用户输入本身）。
    pub fn input_english(&self, s: &str) -> Vec<String> {
        decode_english(s, &self.dict)
    }

    // ---- 九键 T9 ----

    /// 追加一个数字键（2~9），自动切分 + 整词候选。
    /// 返回各切分位置的候选拼音（每段一个 `Vec<String>` 备选，active 排首）。
    /// 追加数字视为新输入，清空强制选音。
    pub fn input_t9_digit(&mut self, ch: char) -> Vec<Vec<String>> {
        if ch.is_ascii_digit() && ('2'..='9').contains(&ch) {
            self.t9_digits.push(ch);
        }
        self.t9_forced = Vec::new();
        let res = decode_t9_forced(&self.t9_digits, &self.t9_forced, &self.dict);
        let sylls = res.syllables.clone();
        self.t9_cache = Some(res);
        sylls
    }

    /// 九键退格：删掉当前数字串最后一位，重新切分。返回格式同 `input_t9_digit`。
    pub fn t9_backspace(&mut self) -> Vec<Vec<String>> {
        self.t9_digits.pop();
        self.t9_forced = Vec::new();
        let res = decode_t9_forced(&self.t9_digits, &self.t9_forced, &self.dict);
        let sylls = res.syllables.clone();
        self.t9_cache = Some(res);
        sylls
    }

    /// 直接设置九键数字串（支持退格：上层维护数字串，删一位后整体回设）。
    /// 自动切分并返回各切分位置的候选拼音（格式同 `input_t9_digit`）。
    pub fn set_t9_pending(&mut self, pending: &str) -> Vec<Vec<String>> {
        self.t9_digits = pending.to_string();
        self.t9_forced = Vec::new();
        let res = decode_t9_forced(&self.t9_digits, &self.t9_forced, &self.dict);
        let sylls = res.syllables.clone();
        self.t9_cache = Some(res);
        sylls
    }

    /// 九键追加一个数字键（保留已选拼音 forced，仅延伸进行中音节）。
    /// 与 `input_t9_digit`/`set_t9_pending` 不同：本方法不清空 forced，而是按
    /// 「已完成段数 + (有进行中尾音节?1:0)」对齐并延伸，使左侧栏已选拼音在
    /// 继续输入时不丢失；当进行中尾音节因本次输入而完成(如 644 + '2' -> ha)，
    /// 把之前所选的下一段首字母(prefix，如 "h")带入已完成段的完整音节。
    pub fn append_t9_digit(&mut self, ch: char) -> Vec<Vec<String>> {
        if ch.is_ascii_digit() && ('2'..='9').contains(&ch) {
            let old_digits = self.t9_digits.clone();
            let (_old_sylls, old_pending) = split_t9(&old_digits, &self.dict);
            self.t9_digits.push(ch);
            let (sylls, pending) = split_t9(&self.t9_digits, &self.dict);
            let old_pending_nonempty = !old_pending.is_empty();
            let new_n = sylls.len() + if pending.is_empty() { 0 } else { 1 };
            let mut new_forced: Vec<String> = vec![String::new(); new_n];
            if old_pending_nonempty && pending.is_empty() {
                // 尾音节刚完成：把之前选的下一段首字母(prefix)带入已完成段的完整音节
                let completed_idx = sylls.len() - 1;
                let pf = self.t9_forced.last().cloned().unwrap_or_default();
                if !pf.is_empty() {
                    if let Some(s) = sylls.get(completed_idx) {
                        if let Some(alts) = self.dict.syll_by_t9.get(s) {
                            new_forced[completed_idx] = alts
                                .iter()
                                .find(|a| a.starts_with(&pf))
                                .cloned()
                                .unwrap_or_default();
                        }
                    }
                }
                for i in 0..completed_idx.min(self.t9_forced.len()) {
                    new_forced[i] = self.t9_forced[i].clone();
                }
            } else {
                for i in 0..new_n.min(self.t9_forced.len()) {
                    new_forced[i] = self.t9_forced[i].clone();
                }
            }
            self.t9_forced = new_forced;
            let res = decode_t9_forced(&self.t9_digits, &self.t9_forced, &self.dict);
            let sylls = res.syllables.clone();
            self.t9_cache = Some(res);
            sylls
        } else {
            Vec::new()
        }
    }

    /// 当前九键输入的候选汉字：整词候选(word_by_t9，按词频)在前，单字候选(char_by_t9)在后。
    pub fn get_t9_chars(&self) -> Vec<String> {
        let mut items: Vec<String> = Vec::new();
        if let Some(res) = &self.t9_cache {
            for (w, _) in &res.words {
                items.push(w.clone());
            }
            for (c, _) in &res.chars {
                items.push(c.clone());
            }
        }
        items
    }

    /// 当前九键输入的整词候选（`|` 分隔，如 ni+hao -> 你好）。
    pub fn get_t9_words(&self) -> Vec<String> {
        self.t9_cache
            .as_ref()
            .map(|res| res.words.iter().map(|(w, _)| w.clone()).collect())
            .unwrap_or_default()
    }

    /// 当前九键输入的顶部拼音串（如 "ni hao"，空格分隔）。
    /// 安卓侧会在编组时把空格替换为撇号显示；Windows 侧保留原样。
    pub fn get_t9_composition(&self) -> String {
        self.t9_cache
            .as_ref()
            .map(|res| res.composition.clone())
            .unwrap_or_default()
    }

    /// 每段候选拼音（active 排首，其余字母序），每段一个 `Vec<String>`。
    /// 供左侧拼音栏显示与点击循环切音（歧义修正）。
    pub fn get_t9_syllables(&self) -> Vec<Vec<String>> {
        self.t9_cache
            .as_ref()
            .map(|res| res.syllables.clone())
            .unwrap_or_default()
    }

    /// 当前九键进行中尾音节的候选首字母（如 pending="4" -> [h, g, i]），无进行中则为空。
    pub fn get_t9_pending_alts(&self) -> Vec<String> {
        self.t9_cache
            .as_ref()
            .map(|res| res.pending_alts.clone())
            .unwrap_or_default()
    }

    /// 按 forced 读音重建整串的【数字段切分】。当某段强制拼音的键长与原自动切分段
    /// 键长不一致（如 37468 段0="3" 选 er(2键)）时，沿 forced 逐段消费对应键数，
    /// 其余段沿用自动切分，使整串重新正确分段（er|468 -> gou 可达）。
    /// 返回 (新数字段序列 reading, 对齐后的新 forced)，供 `decode_t9_with_segments` 使用。
    fn rebuild_t9_reading(
        digits: &str,
        forced: &[String],
        dict: &Dict,
    ) -> Option<(Vec<String>, Vec<String>)> {
        let seg_key_len = |s: &str| -> usize {
            dict.syll_to_t9
                .get(s)
                .map(|k| k.chars().count())
                .unwrap_or_else(|| s.chars().count())
        };
        let n = digits.chars().count();
        let mut reading: Vec<String> = Vec::new();
        let mut new_forced: Vec<String> = Vec::new();
        let mut p = 0usize;
        let mut fi = 0usize;
        while p < n {
            let f = forced.get(fi).cloned().unwrap_or_default();
            if !f.is_empty() {
                let l = seg_key_len(&f);
                if l > 0 && p + l <= n {
                    let sub = &digits[p..p + l];
                    let is_valid = dict
                        .syll_by_t9
                        .get(sub)
                        .map_or(false, |alts| alts.iter().any(|a| a == &f))
                        || dict.char_by_syll.contains_key(&f);
                    if is_valid {
                        reading.push(f.clone());
                        new_forced.push(f.clone());
                        p += l;
                        fi += 1;
                        continue;
                    }
                }
            }
            // 自动段：对剩余子串切分取首段（尽量取最长合法音节）
            let (sub_sylls, sub_pend) = split_t9(&digits[p..], dict);
            if sub_sylls.is_empty() || !sub_pend.is_empty() {
                // 无法完整切分：把剩余整体作为一段（退化，避免死循环）
                reading.push(digits[p..].to_string());
                new_forced.push(forced.get(fi).cloned().unwrap_or_default());
                p = n;
            } else {
                let seg = sub_sylls[0].clone();
                reading.push(seg.clone());
                new_forced.push(forced.get(fi).cloned().unwrap_or_default());
                p += seg.chars().count();
                fi += 1;
            }
        }
        if reading.is_empty() {
            None
        } else {
            Some((reading, new_forced))
        }
    }

    /// 歧义修正：以强制拼音串（每段一个，空串=自动）重新解码。
    ///
    /// 关键修复：当某段强制拼音的【键长】与其自动切分段的【数字段键长】不一致时
    /// （例如 37468 自动切为 "3"+"7468"，段0 数字串 "3" 只有 1 键，却选了 er(2 键)），
    /// 说明该读音向下一段「借键」形成跨段长音节，必须【整串重切分】才能让其余段按新边界
    /// 重新给出可选读音（er|468 -> gou 可达，否则 seg1 永远卡在 7468=shou，er gou 打不出）。
    /// 仅当键长一致（同段锁定，如 64 选 ni/mi）时走原路径，保持语义不变。
    pub fn set_t9_forced(&mut self, forced: &[String]) {
        let digits = self.t9_digits.clone();
        let (sylls, _pend) = split_t9(&digits, &self.dict);
        let seg_key_len = |s: &str| -> usize {
            self.dict
                .syll_to_t9
                .get(s)
                .map(|k| k.chars().count())
                .unwrap_or_else(|| s.chars().count())
        };
        let needs_resplit = forced.iter().enumerate().any(|(i, f)| {
            !f.is_empty() && i < sylls.len() && seg_key_len(f) != seg_key_len(&sylls[i])
        });
        if needs_resplit {
            if let Some((reading, new_forced)) = Self::rebuild_t9_reading(&digits, forced, &self.dict) {
                let res = decode_t9_with_segments(&reading, &new_forced, &self.dict);
                self.t9_forced = reading;
                self.t9_cache = Some(res);
                return;
            }
        }
        self.t9_forced = forced.to_vec();
        let res = decode_t9_forced(&digits, &self.t9_forced, &self.dict);
        self.t9_cache = Some(res);
    }

    /// 返回当前九键强制拼音串（按段），供上层同步 t9Forced 状态
    /// （如逐字组词消费首音节后，剩余段锁定）。
    pub fn get_t9_forced(&self) -> Vec<String> {
        self.t9_forced.clone()
    }

    /// 返回当前九键数字串（已消费音节被裁掉后的剩余部分）。
    /// 供上层 `pendingDigits` 镜像在"逐字组词消费"后重新对齐——
    /// 否则上层仍持有完整旧串，后续删除会 `set_t9_pending(完整旧串)` 把已上屏字的拼音/候选带回。
    pub fn get_t9_digits(&self) -> String {
        self.t9_digits.clone()
    }

    /// 左侧栏【逐段额外可选读音】：每段为 `Vec<(拼音, 覆盖键数)>`（进行中尾音节段为空占位）。
    /// 点选后调 `t9_select_seg_option` 按该读音重切分。
    pub fn get_t9_seg_extra(&self) -> Vec<Vec<(String, usize)>> {
        self.t9_cache
            .as_ref()
            .map(|res| res.seg_extra.clone())
            .unwrap_or_default()
    }

    /// 左栏点选某段的【额外读音】（短音/单字母，键数 != 段长）：把整串按该读音重切分
    /// （如 424242 点 "424" 段的 "ha" -> 42|42|42 -> 哈哈哈；点 "h" -> h|242|42）。
    /// 键数 == 段长时退化为"锁定该段"（等价 set_t9_forced）。无法重切分（左右子串不完整）
    /// 时保持原缓存不变。
    pub fn t9_select_seg_option(&mut self, seg: usize, pinyin: &str) {
        if pinyin.is_empty() || self.t9_digits.is_empty() {
            return;
        }
        let digits = self.t9_digits.clone();
        // 当前自动切分
        let (sylls, _pending) = split_t9(&digits, &self.dict);
        if seg >= sylls.len() {
            return;
        }
        // 各段键长（拼音音节 -> 数字串）
        let seg_key_len = |s: &str| -> usize {
            self.dict
                .syll_to_t9
                .get(s)
                .map(|k| k.chars().count())
                .unwrap_or_else(|| s.chars().count())
        };
        let seg_start: usize = sylls[..seg].iter().map(|s| seg_key_len(s)).sum();
        let seg_len = seg_key_len(&sylls[seg]);
        let p_len = pinyin.chars().count();
        if p_len == seg_len {
            // 同长度：锁定该段（其余段自动）
            let mut forced: Vec<String> = vec![String::new(); sylls.len()];
            forced[seg] = pinyin.to_string();
            let res = decode_t9_forced(&digits, &forced, &self.dict);
            self.t9_forced = forced;
            self.t9_cache = Some(res);
            return;
        }
        // 短音 / 单字母 / 【跨段长音节（手动分词）】统一走同一重切分路径：
        // split(左) + [p] + split(右)，要求左右都能完整切分。p_len < seg_len 为段内缩短
        // （短音/单字母）；p_len > seg_len 为向【下一段借键】形成更长读音（如 "h"+"ao" -> "hao"）。
        let right_start = seg_start + p_len;
        let (left_sylls, left_pend) = split_t9(&digits[..seg_start], &self.dict);
        let (right_sylls, right_pend) = split_t9(&digits[right_start..], &self.dict);
        if !left_pend.is_empty() || !right_pend.is_empty() {
            return;
        }
        let left_sylls_len = left_sylls.len();
        let mut reading: Vec<String> = left_sylls;
        reading.push(pinyin.to_string());
        reading.extend(right_sylls);
        // 校验新分段键长和 == 整串键长（防错位）
        let total: usize = reading.iter().map(|s| seg_key_len(s)).sum();
        if total != digits.chars().count() {
            return;
        }
        // 仅点选段强制为该读音，左右段自动选音
        let mut forced: Vec<String> = vec![String::new(); reading.len()];
        forced[left_sylls_len] = pinyin.to_string();
        let res = decode_t9_with_segments(&reading, &forced, &self.dict);
        self.t9_forced = reading;
        self.t9_cache = Some(res);
    }

    /// 九键【逐字组词】：消费当前数字串的第一个完整音节（把对应汉字上屏），
    /// 保留剩余音节继续组词。返回 true=成功消费（仍有剩余音节）；
    /// false=无可消费或仍有进行中音节。
    pub fn consume_t9_first_syllable(&mut self) -> bool {
        let digits = self.t9_digits.clone();
        let (sylls, pending) = split_t9(&digits, &self.dict);
        if sylls.is_empty() || !pending.is_empty() {
            return false;
        }
        let first_len = sylls[0].len();
        let rest = digits[first_len..].to_string();
        let rest_forced: Vec<String> = if self.t9_forced.len() > 1 {
            self.t9_forced[1..].to_vec()
        } else {
            Vec::new()
        };
        self.t9_digits = rest.clone();
        self.t9_forced = rest_forced;
        let res = decode_t9_forced(&rest, &self.t9_forced, &self.dict);
        self.t9_cache = Some(res);
        true
    }

    /// 九键【灵活组词】：提交一个多音节候选词（如 "我想吃"，跨 3 个音节），
    /// 只消费该词对应的【前 N 个音节】，保留剩余音节继续组词。
    /// 返回 true=成功消费；false=词典无此词或音节不足。
    pub fn consume_t9_word(&mut self, word: &str) -> bool {
        // 由词反推音节数：word_to_pinyin 的拼音按空格切分即音节数
        let n = self
            .dict
            .word_to_pinyin
            .get(word)
            .map(|(p, _)| p.split_whitespace().count())
            .unwrap_or(0) as i32;
        if n <= 0 {
            return false; // 词典无此词（或单字走 consumeT9FirstSyllable），交由上层 fallback
        }
        let digits = self.t9_digits.clone();
        let (sylls, pending) = split_t9(&digits, &self.dict);
        if !pending.is_empty() || (sylls.len() as i32) < n {
            return false;
        }
        let mut consumed_len = 0usize;
        for i in 0..(n as usize) {
            consumed_len += sylls[i].len();
        }
        let rest = digits[consumed_len..].to_string();
        let rest_forced: Vec<String> = if self.t9_forced.len() > n as usize {
            self.t9_forced[(n as usize)..].to_vec()
        } else {
            Vec::new()
        };
        let res = decode_t9_forced(&rest, &self.t9_forced, &self.dict);
        self.t9_digits = rest;
        self.t9_forced = rest_forced;
        self.t9_cache = Some(res);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn load_dict() -> Dict {
        let dir = Path::new("yuyanime/yuyansdk/src/main/assets/decoder");
        Dict::from_rime_dict_dir(dir)
    }

    /// 临时诊断：加载真实 user_dict.txt，验证 s / wuh / wh 三个场景。
    #[test]
    fn tmp_dump_real_user_dict() {
        let mut ss = DecoderSession::new(load_dict());
        let p = r"D:\Users\<user>\AppData\Roaming\DadaIME\user_dict.txt";
        if Path::new(p).exists() {
            ss.load_user_dict(p);
        }
        for inp in ["s", "wuh", "wh", "wuhu"] {
            ss.input_pinyin(inp);
            let top: Vec<String> = ss.pinyin_candidates().into_iter().take(12).collect();
            eprintln!("INP={} top={:?}", inp, top);
        }
    }

    /// 回归：部分输入的自学习必须落到【完整拼音】键上（s→是 记成 shi、wuh→芜湖 记成
    /// wuhu），使前缀/整句解码都能吃到权重；否则记在部分键上永远用不上。
    #[test]
    fn test_record_user_choice_canonical_key() {
        let mut ss = DecoderSession::new(load_dict());
        // 部分输入 s → 是：应规范化为完整音节 shi
        ss.record_user_choice(0, "s", "是", "");
        assert!(
            ss.user_dict.pinyin.contains_key("shi")
                && ss.user_dict.pinyin["shi"].get("是") == Some(&1),
            "s→是 应记在 shi 键下: {:?}",
            ss.user_dict.pinyin.keys().collect::<Vec<_>>()
        );
        // 部分输入 wuh → 芜湖：应规范化为 wuhu
        ss.record_user_choice(0, "wuh", "芜湖", "");
        assert!(
            ss.user_dict.pinyin.contains_key("wuhu")
                && ss.user_dict.pinyin["wuhu"].get("芜湖") == Some(&1),
            "wuh→芜湖 应记在 wuhu 键下: {:?}",
            ss.user_dict.pinyin.keys().collect::<Vec<_>>()
        );
        // 录入后解码 wuh：芜湖 应靠前（完整键 wuhu 的权重被前缀路径吃到）
        ss.input_pinyin("wuh");
        let cands = ss.pinyin_candidates();
        let pos = cands.iter().position(|w| w == "芜湖");
        assert!(pos.is_some() && pos.unwrap() <= 2, "wuh 候选应含靠前的 芜湖: {:?}",
            &cands.iter().take(6).collect::<Vec<_>>());
    }
}
