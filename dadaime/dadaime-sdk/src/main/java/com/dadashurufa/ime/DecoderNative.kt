package com.dadashurufa.ime

/**
 * 自研解码核心 Kotlin 封装（替换 Rime 解码层）。
 *
 * 对应 ime-android 的 JNI 实现，类名/方法名必须与
 * `Java_com_dadashurufa_ime_DecoderNative_*` 符号严格一致。
 *
 * 设计：
 * - 全拼：inputPinyin(input) 返回最优组词文本；getPinyinCandidates() 取候选词。
 * - 九键：inputT9Digit(d) 返回当前音节候选拼音（左侧拼音栏）；
 *         getT9Chars() 取当前音节候选汉字；
 *         selectT9Syllable(syll) 确认该音节、准备下一节；
 *         getT9Words() 取已确认整串的整词候选（如 ni+hao -> 你好）。
 * - reset() 清空输入状态。
 */
object DecoderNative {
    init {
        System.loadLibrary("ime_android")
    }

    external fun init(cnDictsDir: String): Boolean
    external fun inputPinyin(input: String): String?
    external fun getPinyinCandidates(): Array<String>?
    /** 与 getPinyinCandidates 一一对应的拼音注释（无注释为空串）。 */
    external fun getPinyinComments(): Array<String>?
    external fun inputDoublePinyin(input: String): String?
    external fun setDoublePinyinScheme(scheme: Int)
    /** 九键是否走双拼折叠码（true=九键双拼，false=九键全拼 T9） */
    external fun setT9DoublePinyinMode(enabled: Boolean)
    /** 14 键双拼折叠输入（QW/ER/TY/... 14 个代表键） */
    external fun setDoublePinyinFolded(folded: Boolean)
    /** 辅助码方案：0=关闭，1..8=墨奇/鹤形/自然码/简单鹤/仓颉首末/虎码首末/五笔前2/汉心码 */
    external fun setAuxScheme(scheme: Int)
    /** 只展开、不解码：把双拼码转成可读全拼（nihc -> ni'hao），供候选栏顶部显示 */
    external fun doublePinyinExpand(input: String): String?
    external fun inputStroke(input: String): Array<String>?
    external fun inputEnglish(input: String): Array<String>?
    external fun inputT9Digit(digit: String): Array<String>?
    external fun appendT9Digit(digit: String): Array<String>?
    external fun setT9Pending(pending: String): Array<String>?
    external fun getT9Chars(): Array<String>?
    external fun selectT9Syllable(syll: String)
    external fun getT9Words(): Array<String>?
    external fun getT9Composition(): String?
    external fun getT9Syllables(): Array<String>?
    external fun getT9PendingAlts(): Array<String>?
    external fun getT9SegExtra(): Array<String>?
    external fun setT9Forced(forced: String)
    external fun t9SelectSegOption(segment: Int, pinyin: String)
    external fun consumeT9FirstSyllable(): Boolean
    external fun consumeT9Char(word: String): Boolean
    external fun consumeT9Word(word: String): Boolean
    /** 全拼/双拼"选分词保留剩余续打"：返回选 `word` 后未消费的尾部拼音（空=已全部消费） */
    external fun pinyinInputRemaining(word: String): String?
    external fun getT9Forced(): String?
    /** 读回当前九键数字串（消费音节后的剩余），供 Kotlin `pendingDigits` 在逐字组词后重新对齐 */
    external fun getT9Digits(): String?
    /** 锁定段（forced 前缀）对应的 top 词：如锁定 shi|ji 且数字前缀 74454 → 实际，供选剩余候选时拼完整词 */
    external fun getT9LockedWord(): String?
    /** 九键一次同步全部状态（合并多次 JNI 往返，提升打字性能）：6 行聚合串 */
    external fun t9SyncState(): String?
    /**
     * 【v382】五笔一次同步全部状态（3 行聚合串）：
     * 行1 组字码（大写，如 "KHLG"）／行2 候选（\u0001 分隔）／行3 四码唯一时的自动上屏词（空=不自动）。
     */
    external fun wubiSyncState(input: String): String?
    external fun reset()
    // ---- 个人词库 / 自学习（C 功能）----
    /** 设置个人词库文件路径（app 私有目录下的 user_dict.txt）并加载 */
    external fun initUserDict(path: String)
    /** 记录一次用户选择（自学习）。mode: 0=全拼/双拼, 1=九键；key=lookup key；pinyin=带空格拼音(全拼用) */
    external fun recordUserChoice(mode: Int, key: String, word: String, pinyin: String)
    external fun recordUserChoiceWithSignal(mode: Int, key: String, word: String, pinyin: String, signal: Int)
    /** 保存个人词库到已设路径 */
    external fun saveUserDict()
    /** 重置个人词库（清空记录并从基础词库重建） */
    external fun resetUserDict()

    /**
     * 个人词库全量快照，JSON 数组（每项 `mode/key/word/count/spaced`）。
     * `mode`：0=全拼 1=九键 2=字间关联 3=英文。词库管理页的列表/统计/搜索都基于它。
     */
    external fun userDictSnapshot(): String

    /**
     * 删除一条个人词条（词库管理页逐条纠错）。返回是否真的删掉了。
     *
     * ⚠️ 内部会重建工作词典（约 0.7s），属低频人工操作，**不要在打字路径调用**。
     */
    external fun removeUserDictEntry(mode: Int, key: String, word: String): Boolean

    /**
     * 统计词库目录下各词库文件的条目数，返回 JSON 数组 `[{id,name,count,rare,present}]`。
     * 供词库管理页的词库列表展示（对应 PC 端 `dict_counts`）。不依赖引擎是否就绪。
     */
    external fun dictFileCounts(dir: String): String
    /** 运行时导入 rime 词库，返回新增词条数（失败 -1） */
    external fun importRimeDict(path: String): Int
    /** 设置模糊拼音规则位掩码：bit0=z_zh, bit1=c_ch, ... bit18=huang_wang；0 全关，(1<<19)-1 全开 */
    external fun setFuzzyConfig(mask: Int)

    // ---- 【许可替换】pinyin4j(GPL-2.0) 的自研等效替代 ----
    //
    // 原 `com.dadashurufa.ime.shell.libs.pinyin4j` 是 GPL-2.0，随 APK 分发且被
    // `EditPhrasesView`（常用语简拼）与 `HWEngine`（手写候选注音）调用 —— GPL-2 与
    // "闭源商用"冲突。这两个 JNI 用 `ime_core::decoder::pinyin_text` 等效复刻其行为，
    // 数据来自 MIT 的 pypinyin 表，无第三方运行库、无 assets 数据文件。
    //
    // ⚠️ 不依赖解码会话初始化（纯静态表）—— 常用语编辑页在设置进程里跑。
    /** 汉字→拼音首字母简拼（替代 pinyin4j `getPinYinHeadChar`）。无读音但是字母的字符原样保留，其余丢弃。 */
    external fun pinyinHead(text: String, max: Int): String?
    /** 汉字→带声调拼音，`'` 分隔（替代 pinyin4j `toHanYuPinyin(..., "'")`）。无法注音返回空串。 */
    external fun pinyinToned(text: String): String?

    /** 本地快捷翻译：中文词 → 目标语言（无本地译词时返回 null）。 */
    external fun translateLocal(text: String, lang: String): String?

    // ---- P1 句子模型重排（Android 自 20261227 启用，与 Windows 同一份 4.5MB 模型） ----
    /** 载入 safetensors 模型文件路径，返回是否就绪。 */
    external fun lmSetModelPath(path: String): Boolean
    /**
     * 给前 N 个整词候选打分重排：返回 0 = 保持原位/不达标；返回 i>0 = 把 candidates[i] 提到首位。
     * context 为最近上屏的前缀文本（可为空），answersKey 标记「字/词长度 == 音节数」，trusted 标记自学习首选。
     */
    external fun lmRerank(
        context: String,
        candidates: Array<String>,
        answersKey: BooleanArray,
        trusted: BooleanArray
    ): Int

    // ---- 【自研手写识别】替代搜狗手写 SDK（4 个闭源 .so + assets/hw ≈19.8MB） ----
    //
    // 思路：**字形模板匹配**。模板不走网络、不带字体文件 —— 由 Kotlin 侧用系统字体把常用字
    // 渲染成 `grid×grid` 灰度位图（设备端一次性生成，缓存在 filesDir），Rust 侧算方向特征；
    // 识别时把笔迹轨迹归一化栅格化后取同样的特征，余弦相似度排序 + 字频重排。
    /** 载入字形模板：`chars` 与 `bitmaps` 一一对应（每字 grid*grid 字节灰度）。返回是否成功。 */
    external fun hwLoadTemplates(chars: String, bitmaps: ByteArray, grid: Int, freqRank: IntArray): Boolean

    /**
     * 载入手写**神经网络**模型（MobileNetV2 + weight-only int8，Apache-2.0）。
     *
     * 文件来自 `assets/decoder/hw/`：`model.json`（结构）、`model.bin`（4.1MB 权重）、
     * `charset.json`（3755 类字符表）。载入成功后 `hwRecognize` 优先走网络，
     * 未载入则回退字形模板匹配。返回是否成功。
     */
    external fun hwLoadModel(modelJson: String, bin: ByteArray, charsetJson: String): Boolean
    /** 由已算好的增强特征热启动（跳过特征提取，见 hwExportFeatures）。`feats` 长度须为 chars*FEAT_DIM。 */
    external fun hwLoadFeatures(chars: String, feats: ByteArray, grid: Int, freqRank: IntArray): Boolean
    /** 导出当前模板的扁平特征字节（chars*FEAT_DIM），供缓存到磁盘。模板未就绪时返回空数组。 */
    external fun hwExportFeatures(): ByteArray?
    /** 识别一笔手写：`points` 为扁平 [x0,y0,x1,y1,...,-1,0]（`-1` 为笔画分隔符）。 */
    external fun hwRecognize(points: IntArray, topK: Int): Array<String>?
    /** 模板是否已载入 */
    external fun hwReady(): Boolean
    /** 按字频降序取前 `topN` 个单字，用于渲染字形模板 */
    external fun hwCharSet(topN: Int): String?

    /** 上屏后联想：给定已上屏文本，返回"接下来可能要打的内容"（短词匹配长句 + 字间关联度）。 */
    external fun associate(text: String, limit: Int): Array<String>?

    // ---- 空安全的 Kotlin 封装（JNI 在会话未初始化时返回 null）----

    fun initSafe(cnDictsDir: String): Boolean = runCatching { init(cnDictsDir) }.getOrDefault(false)

    fun inputPinyinSafe(input: String): String = runCatching { inputPinyin(input) }.getOrNull() ?: ""

    fun inputDoublePinyinSafe(input: String): String = runCatching { inputDoublePinyin(input) }.getOrNull() ?: ""

    fun setDoublePinyinSchemeSafe(scheme: Int) = runCatching { setDoublePinyinScheme(scheme) }.getOrDefault(Unit)

    /** 展开失败时回退成原始码，保证顶部至少能看见输入痕迹（绝不能返回空串，否则缓冲又"隐形"） */
    fun doublePinyinExpandSafe(input: String): String =
        runCatching { doublePinyinExpand(input) }.getOrNull()?.takeIf { it.isNotEmpty() } ?: input

    fun strokeCandidates(input: String): List<String> =
        runCatching { inputStroke(input) }.getOrNull()?.toList() ?: emptyList()

    fun englishCandidates(input: String): List<String> =
        runCatching { inputEnglish(input) }.getOrNull()?.toList() ?: emptyList()

    fun pinyinCandidates(): List<String> =
        runCatching { getPinyinCandidates() }.getOrNull()?.toList() ?: emptyList()

    /** 拼音注释（与 pinyinCandidates 对齐；无注释为空串）。 */
    fun pinyinComments(): List<String> =
        runCatching { getPinyinComments() }.getOrNull()?.toList() ?: emptyList()

    fun t9Syllables(digit: String): List<String> =
        runCatching { inputT9Digit(digit) }.getOrNull()?.toList() ?: emptyList()

    fun setT9DoublePinyinModeSafe(enabled: Boolean) =
        runCatching { setT9DoublePinyinMode(enabled) }.getOrDefault(Unit)

    fun setDoublePinyinFoldedSafe(folded: Boolean) =
        runCatching { setDoublePinyinFolded(folded) }.getOrDefault(Unit)

    fun setAuxSchemeSafe(scheme: Int) =
        runCatching { setAuxScheme(scheme) }.getOrDefault(Unit)

    /** 【v382】五笔同步状态：(组字码, 候选, 自动上屏词)。会话未就绪时返回空三段。 */
    fun wubiSyncSafe(input: String): Triple<String, List<String>, String> =
        runCatching {
            val raw = wubiSyncState(input) ?: return@runCatching Triple("", emptyList(), "")
            val lines = raw.split('\n', limit = 3)
            val comp = lines.getOrNull(0) ?: ""
            val cands = (lines.getOrNull(1) ?: "").split('\u0001').filter { it.isNotEmpty() }
            val auto = lines.getOrNull(2) ?: ""
            Triple(comp, cands, auto)
        }.getOrDefault(Triple("", emptyList(), ""))

    /** 当前九键分段拼音：每段 "alt1|alt2|..."（active 排首），供左侧栏显示与点击循环切音。 */
    fun t9SegmentSyllables(): List<String> =
        runCatching { getT9Syllables() }.getOrNull()?.toList() ?: emptyList()

    /** 当前九键顶部拼音串（如 "ni'hao"）。 */
    fun t9Composition(): String = runCatching { getT9Composition() }.getOrNull() ?: ""

    /** 以 '|' 分隔的强制拼音串（每段一个，空串=自动）重新解码（歧义修正）。 */
    fun t9SetForced(forced: String) = runCatching { setT9Forced(forced) }.getOrDefault(Unit)

    /**
     * 左侧栏【逐段额外可选读音】：每段 "拼音:覆盖键数" 以 '|' 分隔（如 "ha:2|ga:2|g:1|h:1|i:1|a:1|b:1|c:1"）。
     * 与 t9SegmentSyllables 前 n 段一一对应（进行中尾音节段为空的占位）。短音(键数>1)与单字母(键数=1)都在内。
     */
    fun t9SegExtra(): List<List<Pair<String, Int>>> =
        runCatching { getT9SegExtra() }.getOrNull()?.map { line ->
            line.split('|').mapNotNull { item ->
                val idx = item.lastIndexOf(':')
                if (idx <= 0) return@mapNotNull null
                item.substring(0, idx) to (item.substring(idx + 1).toIntOrNull() ?: 1)
            }
        } ?: emptyList()

    /**
     * 左栏点选某段的【额外读音】（短音/单字母，键数 != 段长）：整串按该读音重切分
     * （如 424242 点 "424" 段的 "ha" -> ha|ha|ha -> 哈哈哈）。
     */
    fun t9SelectSegOptionSafe(segment: Int, pinyin: String) =
        runCatching { t9SelectSegOption(segment, pinyin) }.getOrDefault(Unit)

    /** 九键逐字组词：消费首音节并保留剩余音节，返回是否成功消费（仍有剩余）。 */
    fun t9ConsumeFirstSyllable(): Boolean =
        runCatching { consumeT9FirstSyllable() }.getOrDefault(false)

    /** 九键逐字组词-按字音消费：按所选汉字真实读音消费对应数字键（修复自动切分与字音不一致时
     *  剩余串错位成 niang 且无候选）。失败时调用方回退到 `t9ConsumeFirstSyllable`。 */
    fun t9ConsumeChar(word: String): Boolean =
        runCatching { consumeT9Char(word) }.getOrDefault(false)

    /** 九键灵活组词：提交多音节候选词(如"我想吃")，只消费对应前 N 音节、保留剩余续打。 */
    fun t9ConsumeWord(word: String): Boolean =
        runCatching { consumeT9Word(word) }.getOrDefault(false)

    /** 全拼/双拼选词后未消费的尾部拼音（空=已全部消费，调用方整段上屏）。 */
    fun pinyinInputRemainingSafe(word: String): String =
        runCatching { pinyinInputRemaining(word) }.getOrNull() ?: ""

    /** 读取当前强制拼音串（'|' 分隔），供 Kotlin 同步 t9Forced 状态。 */
    fun t9GetForced(): String = runCatching { getT9Forced() }.getOrNull() ?: ""

    /** 当前九键数字串（消费音节后的剩余）。提交候选后用于把 `pendingDigits` 重新对齐，避免缓冲错位 */
    fun t9GetDigits(): String = runCatching { getT9Digits() }.getOrNull() ?: ""

    /** 锁定段（forced 前缀）对应的 top 词（如 锁定 shi|ji 前缀 74454 → 实际），无锁定返回空串 */
    fun t9LockedWord(): String = runCatching { getT9LockedWord() }.getOrNull() ?: ""

    fun t9SetPending(pending: String): List<String> =
        runCatching { setT9Pending(pending) }.getOrNull()?.toList() ?: emptyList()

    /** 九键追加一个数字键（保留已选拼音，仅延伸进行中音节）。返回各段候选拼音("alt1|alt2|...")。 */
    fun t9AppendDigit(d: String): List<String> =
        runCatching { appendT9Digit(d) }.getOrNull()?.toList() ?: emptyList()

    /** 当前进行中尾音节的候选首字母（无进行中则为空）。 */
    fun t9GetPendingAlts(): List<String> =
        runCatching { getT9PendingAlts() }.getOrNull()?.toList() ?: emptyList()

    fun t9Chars(): List<String> =
        runCatching { getT9Chars() }.getOrNull()?.toList() ?: emptyList()

    fun t9Words(): List<String> =
        runCatching { getT9Words() }.getOrNull()?.toList() ?: emptyList()

    fun selectSyllableSafe(syll: String) = runCatching { selectT9Syllable(syll) }.getOrDefault(Unit)

    fun resetSafe() = runCatching { reset() }.getOrDefault(Unit)

    // ---- 个人词库 / 自学习 安全封装 ----
    fun initUserDictSafe(path: String) = runCatching { initUserDict(path) }.getOrDefault(Unit)
    fun recordUserChoiceSafe(mode: Int, key: String, word: String, pinyin: String) =
        runCatching { recordUserChoice(mode, key, word, pinyin) }.getOrDefault(Unit)
    fun recordUserChoiceWithSignalSafe(mode: Int, key: String, word: String, pinyin: String, signal: Int) =
        runCatching { recordUserChoiceWithSignal(mode, key, word, pinyin, signal) }.getOrDefault(Unit)
    fun saveUserDictSafe() = runCatching { saveUserDict() }.getOrDefault(Unit)

    fun userDictSnapshotSafe(): String = runCatching { userDictSnapshot() }.getOrDefault("[]")

    fun removeUserDictEntrySafe(mode: Int, key: String, word: String): Boolean =
        runCatching { removeUserDictEntry(mode, key, word) }.getOrDefault(false)

    fun dictFileCountsSafe(dir: String): String =
        runCatching { dictFileCounts(dir) }.getOrDefault("[]")
    fun resetUserDictSafe() = runCatching { resetUserDict() }.getOrDefault(Unit)
    fun importRimeDictSafe(path: String): Int = runCatching { importRimeDict(path) }.getOrNull() ?: -1

    // ---- 模糊拼音 安全封装 ----
    fun setFuzzyConfigSafe(mask: Int) = runCatching { setFuzzyConfig(mask) }.getOrDefault(Unit)

    /** 开启全部模糊拼音（与 init 默认行为一致） */
    fun enableAllFuzzy() = setFuzzyConfigSafe((1 shl 19) - 1)

    /** 关闭全部模糊拼音 */
    fun disableAllFuzzy() = setFuzzyConfigSafe(0)

    // ---- 【许可替换】pinyin4j 安全封装（绝不会抛异常） ----

    /** 拼音首字母简拼（最多 `max` 个）。失败返回空串。 */
    fun pinyinHeadSafe(text: String, max: Int = 4): String =
        runCatching { pinyinHead(text, max) }.getOrNull() ?: ""

    /** 带声调拼音，`'` 分隔。失败返回空串，调用方自行回退显示原文。 */
    fun pinyinTonedSafe(text: String): String =
        runCatching { pinyinToned(text) }.getOrNull() ?: ""

    // ---- 【自研手写】安全封装（绝不会抛异常，失败返回空结果 = 无候选） ----

    fun hwLoadTemplatesSafe(chars: String, bitmaps: ByteArray, grid: Int, freqRank: IntArray): Boolean =
        runCatching { hwLoadTemplates(chars, bitmaps, grid, freqRank) }.getOrDefault(false)

    /** [hwLoadModel] 的安全封装：native 未注册/载荷异常一律返回 false（调用方回退模板）。 */
    fun hwLoadModelSafe(modelJson: String, bin: ByteArray, charsetJson: String): Boolean =
        runCatching { hwLoadModel(modelJson, bin, charsetJson) }.getOrDefault(false)

    fun hwLoadFeaturesSafe(chars: String, feats: ByteArray, grid: Int, freqRank: IntArray): Boolean =
        runCatching { hwLoadFeatures(chars, feats, grid, freqRank) }.getOrDefault(false)

    fun hwExportFeaturesSafe(): ByteArray? = runCatching { hwExportFeatures() }.getOrNull()

    fun hwRecognizeSafe(points: IntArray, topK: Int = 20): List<String> =
        runCatching { hwRecognize(points, topK) }.getOrNull()?.filterNotNull() ?: emptyList()

    fun hwReadySafe(): Boolean = runCatching { hwReady() }.getOrDefault(false)

    fun hwCharSetSafe(topN: Int = 3500): String =
        runCatching { hwCharSet(topN) }.getOrNull() ?: ""

    /** 上屏后联想（空安全）：返回接下来可能要打的内容列表，失败返回空。 */
    fun associateSafe(text: String, limit: Int = 20): List<String> =
        runCatching { associate(text, limit) }.getOrNull()?.toList() ?: emptyList()
}
