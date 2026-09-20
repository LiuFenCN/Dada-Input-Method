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
    external fun reset()
    // ---- 个人词库 / 自学习（C 功能）----
    /** 设置个人词库文件路径（app 私有目录下的 user_dict.txt）并加载 */
    external fun initUserDict(path: String)
    /** 记录一次用户选择（自学习）。mode: 0=全拼/双拼, 1=九键；key=lookup key；pinyin=带空格拼音(全拼用) */
    external fun recordUserChoice(mode: Int, key: String, word: String, pinyin: String)
    /** 保存个人词库到已设路径 */
    external fun saveUserDict()
    /** 重置个人词库（清空记录并从基础词库重建） */
    external fun resetUserDict()
    /** 运行时导入 rime 词库，返回新增词条数（失败 -1） */
    external fun importRimeDict(path: String): Int
    /** 设置模糊拼音规则位掩码：bit0=z_zh, bit1=c_ch, ... bit18=huang_wang；0 全关，(1<<19)-1 全开 */
    external fun setFuzzyConfig(mask: Int)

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
    fun saveUserDictSafe() = runCatching { saveUserDict() }.getOrDefault(Unit)
    fun resetUserDictSafe() = runCatching { resetUserDict() }.getOrDefault(Unit)
    fun importRimeDictSafe(path: String): Int = runCatching { importRimeDict(path) }.getOrNull() ?: -1

    // ---- 模糊拼音 安全封装 ----
    fun setFuzzyConfigSafe(mask: Int) = runCatching { setFuzzyConfig(mask) }.getOrDefault(Unit)

    /** 开启全部模糊拼音（与 init 默认行为一致） */
    fun enableAllFuzzy() = setFuzzyConfigSafe((1 shl 19) - 1)

    /** 关闭全部模糊拼音 */
    fun disableAllFuzzy() = setFuzzyConfigSafe(0)
}
