package com.yuyan.inputmethod

import android.content.Context
import android.view.KeyEvent
import com.dadashurufa.ime.DecoderNative
import com.yuyan.imemodule.application.CustomConstant
import com.yuyan.imemodule.utils.thread.ThreadPoolUtils
import com.yuyan.inputmethod.core.CandidateListItem
import java.util.Locale

/**
 * 自研解码引擎（Rust 解码核心，替换 Rime），覆盖全部键盘：
 * 九键 T9 / 全拼 / 全部双拼变体（小鹤/自然码/ABC/微软/搜狗/紫光/乱序17）/ 笔画 / 英文。
 * 手写(handwriting)由独立的 libhandwriting 原生库处理，不经过此处。Rime 已彻底移除。
 *
 * 设计要点：
 * - 全拼：字母缓冲 -> DecoderNative.inputPinyin + pinyinCandidates。
 * - 九键 T9：Kotlin 侧维护 pendingDigits（数字串），调用 DecoderNative.setT9Pending 自动切分，
 *   候选区直接显示整词(word_by_t9) + 单字(char_by_t9)，无需逐音节手动确认。
 *   天然满足 64426 -> 自动切分 ni+hao -> 你好。
 * - 音节编辑状态无需维护，isInSyllableEdit=false。
 */
object DecoderEngine {

    var showCandidates: List<CandidateListItem> = emptyList()
    var showComposition: String = ""
    var preCommitText: String = ""

    /**
     * 常用语（E1）：当前输入缓冲是常用语 keyword 的【前缀】时，把该常用语前置插入候选。
     * 与 showCandidates 分离（不污染解码候选，避免 applyCase 改写常用语大小写，如邮箱）。
     */
    private val inputQuery: String
        get() = when (mode) {
            Mode.QUANPIN -> pinyinBuffer.toString()
            Mode.DOUBLE_PINYIN -> dpBuffer.toString()
            Mode.ENGLISH -> enBuffer.toString()
            Mode.T9 -> showComposition
            Mode.STROKE -> strokeBuffer.toString()
        }.lowercase()

    private val phraseCandidates: List<CandidateListItem>
        get() = PhraseStore.match(inputQuery).map { CandidateListItem("phrase", it) }

    /** Emoji / 颜文字（E4）：当前输入缓冲精确匹配关键字时，把对应 emoji 插入候选尾部。 */
    private val emojiCandidates: List<CandidateListItem>
        get() = EmojiStore.match(inputQuery).map { CandidateListItem("emoji", it) }

    /** 最终展示给 UI 的候选 = 常用语 + emoji（前置，保证可见）+ 解码候选。
     *  注：emoji 曾放尾部，但解码候选有 100+ 条（JNI MAX_CAND），emoji 被推到
     *  不可见位置，用户从未看到。现提到中文之前（与 Windows 端"整词后单字前"思路
     *  一致，这里直接置顶更直观），中文候选仍在其后可选，点击即上屏不记词库。 */
    val displayCandidates: List<CandidateListItem>
        get() {
            // emoji 从第 5 位（index 4）开始：常用语不足 4 个时，从解码候选中补足前 4 位，
            // 避免 emoji 挤占高频候选首位。
            val prefix = showCandidates.take(maxOf(0, 4 - phraseCandidates.size))
            return phraseCandidates + prefix + emojiCandidates + showCandidates.drop(prefix.size)
        }

    // 解码器原生支持逐音节，不需要音节编辑 hack
    val isInSyllableEdit: Boolean get() = false
    fun commitEditPhrase(): String? = null

    var initialized = false
        private set

    /** 防止 ensureInit 与 Launcher 重复触发后台加载（只发起一次） */
    private var initLaunched = false

    /** 应用 Context，用于输入时兜底自动 init（词库已拷到本机后） */
    private var appContext: Context? = null

    fun attach(context: Context) {
        appContext = context
    }

    /** 若尚未初始化且本机词库已就位，则自动 init（防御异步拷贝未完成导致的零候选）。 */
    private fun ensureInit(): Boolean {
        if (initialized) return true
        val ctx = appContext ?: return false
        val dir = ctx.getExternalFilesDir("decoder")?.absolutePath ?: return false
        if (!java.io.File(dir, "8105.dict.yaml").exists()) return false
        // 词典加载耗时 ~10s，绝不在主线程同步加载（会冻结 UI）。
        // 交给后台线程加载，本键先跳过解码；加载完成后 initialized=true，后续按键正常。
        if (!initLaunched) {
            initLaunched = true
            ThreadPoolUtils.executeSingleton { init(dir) }
        }
        return false
    }

    private var charCase = 0
    private var prefixsArr: Array<String> = emptyArray()
    /** 当前双拼方案 id（0..6），供 `setDoublePinyinScheme` 去重判断 */
    private var currentDpScheme: Int = 0

    // 九键状态（Kotlin 侧镜像 native 数字串，便于退格/显示）
    private var pendingDigits: String = ""
    // 九键分段拼音：每段 active 拼音（左侧栏显示）+ 备选（点击循环切音）
    var showSyllables: Array<String> = emptyArray()
    private var t9SyllableAlts: List<List<String>> = emptyList()
    private var t9Forced: Array<String> = emptyArray()
    /** 当前正在选择拼音的段索引：左侧栏显示该段所有备选拼音；每输入新数字归零 */
    private var t9ActiveSegment: Int = 0
    /** 左侧栏【逐段额外可选读音】：每段 (拼音, 覆盖键数) 列表（短音 + 单字母），
     *  与 t9SyllableAlts 前 n 段一一对应（进行中尾音节段为空的占位）。点选后整串重切分。 */
    private var t9SegExtraList: List<List<Pair<String, Int>>> = emptyList()
    /** 九键【整词自学习】会话：整串数字键 + 本次逐字组词已上屏文本累计。
     *  逐字选完一整串（如 243698334 依次选 陈→宇→飞）后，把整词「陈宇飞」记到整串数字键上，
     *  使再次输入该串时出现完整词句候选——否则每字只按当时数字串记单字
     *  （243698334→陈、98334→宇、334→飞），永远组不出整词。 */
    private var t9WordSessionDigits: String = ""
    private val t9WordSessionText = StringBuilder()

    /** 左侧栏内容：当前正在选择的那一段的所有备选拼音（如第一段 64 -> [ni, mi]） */
    fun t9ActiveSegmentAlts(): List<String> {
        if (t9SyllableAlts.isEmpty()) return emptyList()
        val idx = t9ActiveSegment.coerceIn(0, t9SyllableAlts.size - 1)
        return t9SyllableAlts[idx]
    }

    /** 当前正在选择的段索引（左侧栏一次只显示这一段的匹配，选完自动推进下一段）。 */
    fun t9ActiveSegmentIndex(): Int = t9ActiveSegment

    /** 当前正在选择段的【额外读音】(短音+单字母)；进行中尾音节段为空。 */
    fun t9ActiveSegExtra(): List<Pair<String, Int>> {
        if (t9SegExtraList.isEmpty()) return emptyList()
        val idx = t9ActiveSegment.coerceIn(0, t9SegExtraList.size - 1)
        return t9SegExtraList[idx]
    }

    /** 左侧栏内容：所有分段的拼音备选（每段一个 List，含进行中尾音节段）。
     *  用于左栏按段并排展示全部拼音组合（如 4242 -> 段头"ga"+[ha] 接着 段头"ga"+[ha]），
     *  段头为本段当前生效拼音（非"段N"数字标签），让用户看到全部候选拼音，自行组合成 ha ha ha / ga ga ga。 */
    fun t9SyllableGroups(): List<List<String>> = t9SyllableAlts

    /** 左侧栏【逐段额外可选读音】：每段 (拼音, 覆盖键数) 列表（短音 + 单字母）。 */
    fun t9SegExtra(): List<List<Pair<String, Int>>> = t9SegExtraList

    /** 从 native 读取逐段额外读音（每次输入/重切分后刷新）。 */
    private fun syncT9SegExtra() {
        t9SegExtraList = DecoderNative.t9SegExtra()
    }

    // 全拼状态
    private val pinyinBuffer = StringBuilder()

    // 双拼 / 笔画 / 英文 缓冲
    private val dpBuffer = StringBuilder()      // 小鹤双拼（字母）
    private val strokeBuffer = StringBuilder()   // 笔画（H/S/P/N/Z 或 1~5）
    private val enBuffer = StringBuilder()       // 英文（字母）

    enum class Mode { T9, QUANPIN, DOUBLE_PINYIN, STROKE, ENGLISH }
    var mode: Mode = Mode.QUANPIN
        private set

    /** 双拼方案 -> JNI scheme id（0..6，必须与 Rust `DoublePinyinScheme::from_i32` 一致）。
     *  非双拼返回 -1。 */
    private fun doublePinyinSchemeId(schema: String): Int = when (schema) {
        CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + "flypy" -> 0
        CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + "natural" -> 1
        CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + "abc" -> 2
        CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + "mspy" -> 3
        CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + "sogou" -> 4
        CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + "ziguang" -> 5
        CustomConstant.SCHEMA_ZH_DOUBLE_LX17 -> 6
        else -> -1
    }

    fun setMode(schema: String) {
        // 自研解码器覆盖：T9 / 全拼 / 笔画 / 英文 / 全部双拼变体（小鹤/自然码/ABC/微软/搜狗/紫光/乱序17）。
        // 手写(handwriting)由独立 libhandwriting 处理，不经过此处。
        val dpId = doublePinyinSchemeId(schema)
        val m = when {
            dpId >= 0 -> Mode.DOUBLE_PINYIN
            schema == CustomConstant.SCHEMA_ZH_T9 -> Mode.T9
            schema == CustomConstant.SCHEMA_ZH_STROKE -> Mode.STROKE
            schema == CustomConstant.SCHEMA_EN -> Mode.ENGLISH
            else -> Mode.QUANPIN
        }
        // 双拼变体之间切换（仍停留在 DOUBLE_PINYIN）也需重设方案并清空缓冲
        val schemeChanged = dpId >= 0 && dpId != currentDpScheme
        if (m != mode || schemeChanged) {
            mode = m
            currentDpScheme = dpId
            if (dpId >= 0) DecoderNative.setDoublePinyinSchemeSafe(dpId)
            reset()
        }
    }

    fun init(dictDir: String): Boolean {
        if (initialized) return true
        val ok = DecoderNative.initSafe(dictDir)
        initialized = ok
        if (ok) {
            // 个人词库（自学习）：从 app 私有目录加载 user_dict.txt 并叠加进工作词典
            val ctx = appContext
            if (ctx != null) {
                val ud = java.io.File(ctx.filesDir, "user_dict.txt").absolutePath
                DecoderNative.initUserDictSafe(ud)
                android.util.Log.i("Decoder", "DecoderEngine initUserDict -> $ud")
            }
        }
        android.util.Log.i("Decoder", "DecoderEngine.init(dictDir=$dictDir) -> $ok")
        return ok
    }

    fun selectSchema(schema: String): Boolean = true
    fun getCurrentRimeSchema(): String = ""
    fun setImeOption(option: String, value: Boolean) {}
    fun setCharCase(case: Int) {
        charCase = case
        applyCase()
    }

    fun isFinish(): Boolean =
        pendingDigits.isEmpty() && pinyinBuffer.isEmpty()
        && dpBuffer.isEmpty() && strokeBuffer.isEmpty() && enBuffer.isEmpty()

    fun onNormalKey(event: KeyEvent) {
        if (!ensureInit()) { android.util.Log.w("DecoderVal", "onNormalKey ensureInit=false keyCode=${event.keyCode}"); return }
        when (mode) {
            Mode.T9 -> onDigit(event)
            Mode.QUANPIN -> onLetter(event)
            Mode.DOUBLE_PINYIN -> onDoublePinyin(event)
            Mode.STROKE -> onStroke(event)
            Mode.ENGLISH -> onEnglish(event)
        }
        android.util.Log.d("DecoderVal", "onNormalKey mode=$mode keyCode=${event.keyCode} comp='$showComposition' cand=${showCandidates.size} first=${showCandidates.firstOrNull()?.text}")
    }

    fun onDeleteKey() {
        if (!ensureInit()) return
        when (mode) {
            Mode.T9 -> deleteT9()
            Mode.QUANPIN -> deletePinyin()
            Mode.DOUBLE_PINYIN -> deleteDoublePinyin()
            Mode.STROKE -> deleteStroke()
            Mode.ENGLISH -> deleteEnglish()
        }
        android.util.Log.d("DecoderVal", "onDeleteKey mode=$mode comp='$showComposition' cand=${showCandidates.size}")
    }

    // ---------- 九键 T9 ----------
    private fun digitOf(keyCode: Int): Char? = when (keyCode) {
        KeyEvent.KEYCODE_2 -> '2'; KeyEvent.KEYCODE_3 -> '3'; KeyEvent.KEYCODE_4 -> '4'
        KeyEvent.KEYCODE_5 -> '5'; KeyEvent.KEYCODE_6 -> '6'; KeyEvent.KEYCODE_7 -> '7'
        KeyEvent.KEYCODE_8 -> '8'; KeyEvent.KEYCODE_9 -> '9'
        // 九键键盘实际发送"组字母"（九键各键首字母），需映射到对应数字：
        // 2=ABC→A, 3=DEF→D, 4=GHI→G, 5=JKL→J, 6=MNO→M, 7=PQRS→P, 8=TUV→T, 9=WXYZ→W
        KeyEvent.KEYCODE_A -> '2'; KeyEvent.KEYCODE_D -> '3'; KeyEvent.KEYCODE_G -> '4'
        KeyEvent.KEYCODE_J -> '5'; KeyEvent.KEYCODE_M -> '6'; KeyEvent.KEYCODE_P -> '7'
        KeyEvent.KEYCODE_T -> '8'; KeyEvent.KEYCODE_W -> '9'
        else -> null
    }

    private fun onDigit(event: KeyEvent) {
        val d = digitOf(event.keyCode) ?: return
        pendingDigits += d
        // 追加数字：保留已选拼音(forced)，仅延伸进行中音节（不重置选音，避免逐字组词/选音丢失）
        val seg = DecoderNative.t9AppendDigit(d.toString())
        t9SyllableAlts = seg.map { it.split('|') }
        syncT9Forced()  // 与 native 对齐（native 已保留/延伸 forced）
        // 存在进行中尾音节时，把左侧栏激活段指到该段（显示其候选首字母 h/g/i 等）
        val pendingAlts = DecoderNative.t9GetPendingAlts()
        t9ActiveSegment = if (pendingAlts.isNotEmpty()) t9SyllableAlts.size - 1 else 0
        showSyllables = t9SyllableAlts.map { it.firstOrNull() ?: "" }.toTypedArray()
        showCandidates = DecoderNative.t9Chars().filter { it.isNotEmpty() }.map { CandidateListItem("", it) }
        showComposition = DecoderNative.t9Composition()
        preCommitText = ""
        syncT9SegExtra()
        applyCase()
    }

    private fun deleteT9() {
        // 退格优先撤销分词选择：存在已选拼音(forced)时，先逐次清空最近一次选择
        // （如 94264 选 xian 后，退格先回到未选的 xiang，再按才删数字）；
        // 全部选择清空后才开始删除输入。长按退格上滑删除全部走独立手势通道，不经过这里。
        val lastForced = t9Forced.indexOfLast { it.isNotEmpty() }
        if (lastForced >= 0) {
            val forced = t9Forced.toMutableList()
            forced[lastForced] = ""
            t9Forced = forced.toTypedArray()
            DecoderNative.t9SetForced(t9Forced.joinToString("|"))
            // 撤销后 native 可能重切分（段数/读音变化），重新对齐并重读 UI 状态
            val seg = DecoderNative.t9SegmentSyllables()
            t9SyllableAlts = seg.map { it.split('|') }
            syncT9Forced()
            t9ActiveSegment = lastForced.coerceAtMost(t9SyllableAlts.size - 1)
            showSyllables = t9SyllableAlts.map { it.firstOrNull() ?: "" }.toTypedArray()
            showCandidates = DecoderNative.t9Chars().filter { it.isNotEmpty() }.map { CandidateListItem("", it) }
            showComposition = DecoderNative.t9Composition()
            syncT9SegExtra()
            applyCase()
            return
        }
        if (pendingDigits.isNotEmpty()) {
            pendingDigits = pendingDigits.dropLast(1)
            if (pendingDigits.isEmpty()) {
                // 关键：数字串删空时必须同步清空 native 会话（t9_digits 仍残留最后一位数字），
                // 否则下次输入数字时 Kotlin 与 native 数字串错位（显示/候选对不上），
                // 且清空后再按退格会直接删已上屏文字（"空的位置一直退格"）。
                DecoderNative.resetSafe()
                t9SyllableAlts = emptyList(); t9Forced = emptyArray(); t9ActiveSegment = 0; showSyllables = emptyArray(); t9SegExtraList = emptyList()
                prefixsArr = emptyArray()
                showCandidates = emptyList(); showComposition = ""
                t9WordSessionText.clear(); t9WordSessionDigits = ""
            } else {
                DecoderNative.t9SetPending(pendingDigits)
                val seg = DecoderNative.t9SegmentSyllables()
                t9SyllableAlts = seg.map { it.split('|') }
                t9Forced = Array(t9SyllableAlts.size) { "" }
                // 删除后若存在进行中尾音节，左侧栏激活段指到该段（如删 a 回到 644 仍显示 h/g/i）
                val pendingAlts = DecoderNative.t9GetPendingAlts()
                t9ActiveSegment = if (pendingAlts.isNotEmpty()) t9SyllableAlts.size - 1 else 0
                showSyllables = t9SyllableAlts.map { it.firstOrNull() ?: "" }.toTypedArray()
                showCandidates = DecoderNative.t9Chars().filter { it.isNotEmpty() }.map { CandidateListItem("", it) }
                showComposition = DecoderNative.t9Composition()
                syncT9SegExtra()
            }
        }
        applyCase()
    }

    /**
     * 九键左侧栏点击：选中【当前段】的某个备选拼音，锁定该段并推进到下一个分段。
     * 例如 64426 默认 "ni'hao"：左侧栏先显示第一段(64)备选 [ni, mi]，点 "mi" 锁定第一段=mi，
     * 重解码（其余段沿用 top 词"你好"的拼音 -> hao），组合变 "mi hao"，左侧栏推进显示第二段(426)备选。
     */
    fun selectT9Syllable(altIndex: Int): Boolean {
        return selectT9SyllableAt(t9ActiveSegment, altIndex)
    }

    /**
     * 九键左侧栏点击：选中【指定段 seg】的某个备选拼音，锁定该段并【自动推进到下一段】。
     * 左栏一次只显示当前激活段(逐个选)，选完一个自动切下一个；全部选完停留在末段。
     * 例如 4242 默认 [ha|ha]：点段1的 "ga" 锁定为 [ga|ha]，左栏随即切到段2继续选。
     */
    fun selectT9SyllableAt(seg: Int, altIndex: Int): Boolean {
        if (t9SyllableAlts.isEmpty()) return false
        val s = seg.coerceIn(0, t9SyllableAlts.size - 1)
        val alts = t9SyllableAlts[s]
        if (altIndex !in alts.indices) return false
        val chosen = alts[altIndex]
        // 锁定指定段为所选拼音；其余段保持空（沿用 top 词拼音自动选音）
        val forced = Array(t9SyllableAlts.size) { i ->
            if (i == s) chosen else (t9Forced.getOrNull(i) ?: "")
        }
        t9Forced = forced
        DecoderNative.t9SetForced(t9Forced.joinToString("|"))
        // 重新对齐 native 的强制拼音：选中跨段长读音（如 37468 段0 选 er）会触发整串重切分，
        // 段数/读音随之变化，必须让 Kotlin 侧 t9Forced 与 native 保持一致，否则后续选择错位。
        syncT9Forced()
        // 重新读取（active 已排到首位，其余段按 top 词拼音）
        val seg2 = DecoderNative.t9SegmentSyllables()
        t9SyllableAlts = seg2.map { it.split('|') }
        showSyllables = t9SyllableAlts.map { it.firstOrNull() ?: "" }.toTypedArray()
        showComposition = DecoderNative.t9Composition()
        showCandidates = DecoderNative.t9Chars().filter { it.isNotEmpty() }.map { CandidateListItem("", it) }
        syncT9SegExtra()
        // 逐个选：锁定后推进到下一段（最后一段则停留，便于继续改/选尾音节首字母）
        t9ActiveSegment = (s + 1).coerceAtMost(t9SyllableAlts.size - 1)
        applyCase()
        return true
    }

    /**
     * 九键左侧栏点击某段的【额外读音】（短音/单字母，如 424242 的 "424" 段点 "ha"）：
     * 整串按该读音重切分解码（真正改变切分）。例：424242 点 "ha" -> 42|42|42 -> 候选顶部"哈哈哈"；
     * 6464 点 "m" -> m|646，逐键点单字母可拼出 m i n g。重切分后从第一段重新开始选。
     */
    fun selectT9SegOption(segment: Int, pinyin: String): Boolean {
        if (pinyin.isEmpty() || pendingDigits.isEmpty()) return false
        DecoderNative.t9SelectSegOptionSafe(segment, pinyin)
        val seg = DecoderNative.t9SegmentSyllables()
        t9SyllableAlts = seg.map { it.split('|') }
        syncT9Forced()
        val pendingAlts = DecoderNative.t9GetPendingAlts()
        t9ActiveSegment = if (pendingAlts.isNotEmpty()) t9SyllableAlts.size - 1 else 0
        showSyllables = t9SyllableAlts.map { it.firstOrNull() ?: "" }.toTypedArray()
        showComposition = DecoderNative.t9Composition()
        showCandidates = DecoderNative.t9Chars().filter { it.isNotEmpty() }.map { CandidateListItem("", it) }
        syncT9SegExtra()
        applyCase()
        return true
    }

    /** 把 Kotlin 侧 t9Forced 与 native 会话强制拼音对齐（逐字组词消费首音节后调用） */
    private fun syncT9Forced() {
        val nativeForced = DecoderNative.t9GetForced().split('|').toTypedArray()
        val n = t9SyllableAlts.size
        t9Forced = Array(n) { i -> nativeForced.getOrNull(i) ?: "" }
    }

    // 歧义修正：当前九键自动切分 + 整词候选已覆盖 ni/mi 等组合，
    // 用户直接点不同整词候选即可，或点左侧栏拼音循环切音。保留接口以便后续扩展。
    fun selectPinyin(index: Int): String? = null

    fun selectCandidate(index: Int): String? {
        val item = displayCandidates.getOrNull(index) ?: return null
        // 常用语（E1）/ Emoji（E4）：直接提交整条文本并清空输入，不记入个人词库
        if (item.comment == "phrase" || item.comment == "emoji") {
            preCommitText = item.text
            DecoderNative.resetSafe()
            pendingDigits = ""
            t9SyllableAlts = emptyList(); t9Forced = emptyArray(); showSyllables = emptyArray()
            prefixsArr = emptyArray(); showCandidates = emptyList(); showComposition = ""
            pinyinBuffer.clear(); dpBuffer.clear(); strokeBuffer.clear(); enBuffer.clear()
            t9WordSessionText.clear(); t9WordSessionDigits = ""
            applyCase()
            return item.text
        }
        val text = item.text
        // 自学习：记录用户本次选择的词，使其后续在同输入下浮到候选首位
        recordUserChoice(text)
        // 九键【灵活组词】：选中候选词后，按该词跨度消费对应音节、保留剩余音节续打，
        // 绝不清空（修复"选多字词后所有候选分词消失"的 bug）。
        // - 多字组合(长度>=2)：调 consumeT9Word 消费前 N 音节（N=该词音节数），保留剩余；
        // - 单字(长度==1)：调 consumeT9FirstSyllable 消费首音节，保留剩余；
        // 例：woxiangchifanle 选"我想吃"(3 音节) -> 数字串剩 "饭了"，候选变 饭/了，可继续选"饭"+ "了"。
        // 若消费失败（如整句全选、或该词不在词典），则走默认分支整段上屏并清空。
        if (mode == Mode.T9 && pendingDigits.isNotEmpty()) {
            // 整词自学习：首次选择时记住整串数字键，累计本次逐字组词文本；
            // 直接选中整词也已由上面 recordUserChoice 按整串键记录，此处累计会在
            // 同键上再记一次（权重多叠一层，无害）。
            if (t9WordSessionText.isEmpty()) t9WordSessionDigits = pendingDigits
            t9WordSessionText.append(text)
            val consumed = if (text.length >= 2) DecoderNative.t9ConsumeWord(text)
                           else DecoderNative.t9ConsumeFirstSyllable()
            if (consumed) {
                preCommitText = text
                // 关键：把 Kotlin 侧 pendingDigits 重新对齐到 native 的真实剩余数字串。
                // 否则 Kotlin 仍持有完整旧串（含已上屏音节），随后删除会
                // t9SetPending(完整旧串) 把已上屏字的拼音/候选又带回（"删除带出已上屏字"bug）。
                pendingDigits = DecoderNative.t9GetDigits()
                val seg = DecoderNative.t9SegmentSyllables()
                t9SyllableAlts = seg.map { it.split('|') }
                syncT9Forced()
                t9ActiveSegment = 0
                showSyllables = t9SyllableAlts.map { it.firstOrNull() ?: "" }.toTypedArray()
                showComposition = DecoderNative.t9Composition()
                showCandidates = DecoderNative.t9Chars().filter { it.isNotEmpty() }.map { CandidateListItem("", it) }
                syncT9SegExtra()
                // 整串全部音节已消费完（本次组词结束）：把累计的多字词记到整串数字键上
                if (pendingDigits.isEmpty()) {
                    commitT9WordSession()
                }
                applyCase()
                return text
            }
            // 消费失败：整段上屏兜底，先清掉本次累计（防残留到下一段输入）
            t9WordSessionText.clear()
            t9WordSessionDigits = ""
        }
        // 默认：提交候选并清空（整句全选 / 非九键模式 / 消费失败兜底一次性上屏）
        preCommitText = text
        DecoderNative.resetSafe()
        pendingDigits = ""
        t9SyllableAlts = emptyList(); t9Forced = emptyArray(); showSyllables = emptyArray()
        prefixsArr = emptyArray(); showCandidates = emptyList(); showComposition = ""
        // 关键：Kotlin 侧各模式输入缓冲也必须清空，否则 commit 后残留字符会拼到下一次输入，
        // 表现为笔画 3434、双拼 nn 等"重复输入"（onUpdateSelection 联想分支不会触发 reset）。
        pinyinBuffer.clear(); dpBuffer.clear(); strokeBuffer.clear(); enBuffer.clear()
        t9WordSessionText.clear(); t9WordSessionDigits = ""
        applyCase()
        return text
    }

    /**
     * 个人词库自学习：把用户选择的 `word` 记进工作词典 overlay。
     * - 九键(T9)：lookup key = 当前完整数字串 `pendingDigits`，pinyin 留空。
     * - 全拼/双拼：lookup key = 去撇号连续拼音；pinyin = 带空格拼音（双拼先展开成全拼）。
     * 英文/笔画模式无拼音 key，跳过。记录后立即落盘（文件小，v1 直接写）。
     */
    private fun recordUserChoice(word: String) {
        if (word.isEmpty()) return
        val (m, key, pinyin) = if (mode == Mode.T9) {
            Triple(1, pendingDigits, "")
        } else {
            val expanded = if (mode == Mode.DOUBLE_PINYIN)
                DecoderNative.doublePinyinExpandSafe(dpBuffer.toString())
            else pinyinBuffer.toString()
            Triple(0, expanded.replace("'", ""), expanded.replace("'", " "))
        }
        if (key.isEmpty()) return
        DecoderNative.recordUserChoiceSafe(m, key, word, pinyin)
        DecoderNative.saveUserDictSafe()
    }

    /** 整词自学习收尾：本次逐字组词累计成多字词时，把整词记到【整串数字键】上
     *  （如 243698334→陈宇飞），使其下次输入同串时以词句候选置顶；单字/空串不记。 */
    private fun commitT9WordSession() {
        if (t9WordSessionText.length >= 2 && t9WordSessionDigits.isNotEmpty()) {
            DecoderNative.recordUserChoiceSafe(1, t9WordSessionDigits, t9WordSessionText.toString(), "")
            DecoderNative.saveUserDictSafe()
        }
        t9WordSessionText.clear()
        t9WordSessionDigits = ""
    }

    // ---------- 全拼 ----------
    private fun onLetter(event: KeyEvent) {
        val ch = if (event.unicodeChar != 0) event.unicodeChar.toChar()
        else if (event.keyCode in KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z)
            ('a'.code + (event.keyCode - KeyEvent.KEYCODE_A)).toChar()
        else 0.toChar()
        if (ch == 0.toChar()) return
        if (ch == '\'') {
            if (pinyinBuffer.isNotEmpty()) pinyinBuffer.append('\'')
        } else if (ch.isLetter()) {
            pinyinBuffer.append(ch.lowercaseChar())
        } else return
        DecoderNative.inputPinyinSafe(pinyinBuffer.toString()) // 仅用于产出候选词
        showComposition = pinyinBuffer.toString()             // 候选栏显示正在输入的拼音（而非组词汉字）
        showCandidates = DecoderNative.pinyinCandidates().filter { it.isNotEmpty() }.map { CandidateListItem("", it) }
        prefixsArr = emptyArray()
        preCommitText = ""
        applyCase()
    }

    private fun deletePinyin() {
        if (pinyinBuffer.isNotEmpty()) {
            pinyinBuffer.deleteCharAt(pinyinBuffer.length - 1)
            if (pinyinBuffer.isEmpty()) {
                showCandidates = emptyList(); showComposition = ""
            } else {
                // 注意：showComposition 必须是【原始输入缓冲】，不能取解码器组词结果
                // （如 "nih" 解析不出完整音节会返回空串，导致删除后拼音行凭空消失）。
                DecoderNative.inputPinyinSafe(pinyinBuffer.toString()) // 仅触发候选词计算（副作用）
                showComposition = pinyinBuffer.toString()
                showCandidates = DecoderNative.pinyinCandidates().filter { it.isNotEmpty() }.map { CandidateListItem("", it) }
            }
        }
        applyCase()
    }

    // ---------- 小鹤双拼 ----------
    private fun letterOf(event: KeyEvent): Char? {
        val ch = if (event.unicodeChar != 0) event.unicodeChar.toChar()
        else if (event.keyCode in KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z)
            ('a'.code + (event.keyCode - KeyEvent.KEYCODE_A)).toChar()
        else 0.toChar()
        if (ch == 0.toChar()) return null
        return ch.lowercaseChar()
    }

    private fun onDoublePinyin(event: KeyEvent) {
        val ch = letterOf(event) ?: return
        // 字母（双拼码）+ 分号（部分方案 ing 键，如 ABC/紫光/微软）
        if (ch !in 'a'..'z' && ch !in 'A'..'Z' && ch != ';') return
        dpBuffer.append(ch.lowercaseChar())
        DecoderNative.inputDoublePinyinSafe(dpBuffer.toString())
        // 顶部显示【展开后的全拼】(nihc -> ni'hao)：原始双拼码用户看不懂，
        // 也就发现不了自己还剩半截音节没打完。
        showComposition = DecoderNative.doublePinyinExpandSafe(dpBuffer.toString())
        showCandidates = DecoderNative.pinyinCandidates().filter { it.isNotEmpty() }.map { CandidateListItem("", it) }
        prefixsArr = emptyArray()
        preCommitText = ""
        applyCase()
    }

    private fun deleteDoublePinyin() {
        if (dpBuffer.isNotEmpty()) {
            dpBuffer.deleteCharAt(dpBuffer.length - 1)
            if (dpBuffer.isEmpty()) {
                showCandidates = emptyList(); showComposition = ""
            } else {
                DecoderNative.inputDoublePinyinSafe(dpBuffer.toString())
                showComposition = DecoderNative.doublePinyinExpandSafe(dpBuffer.toString())
                showCandidates = DecoderNative.pinyinCandidates().filter { it.isNotEmpty() }.map { CandidateListItem("", it) }
            }
        }
        applyCase()
    }

    // ---------- 笔画（五笔画 H/S/P/N/Z，兼容 1~5）----------
    private fun strokeCharOf(event: KeyEvent): Char? {
        val ch = if (event.unicodeChar != 0) event.unicodeChar.toChar()
        else if (event.keyCode in KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z)
            ('a'.code + (event.keyCode - KeyEvent.KEYCODE_A)).toChar()
        else if (event.keyCode in KeyEvent.KEYCODE_1..KeyEvent.KEYCODE_5)
            ('0'.code + (event.keyCode - KeyEvent.KEYCODE_0)).toChar()
        else 0.toChar()
        if (ch == 0.toChar()) return null
        val low = ch.lowercaseChar()
        return if (low in "hspnz") low else null
    }

    private fun onStroke(event: KeyEvent) {
        val ch = strokeCharOf(event) ?: return
        strokeBuffer.append(ch)
        showCandidates = DecoderNative.strokeCandidates(strokeBuffer.toString())
            .map { CandidateListItem("", it) }
        showComposition = strokeBuffer.toString()
        prefixsArr = emptyArray()
        preCommitText = ""
        applyCase()
    }

    private fun deleteStroke() {
        if (strokeBuffer.isNotEmpty()) {
            strokeBuffer.deleteCharAt(strokeBuffer.length - 1)
            if (strokeBuffer.isEmpty()) {
                showCandidates = emptyList(); showComposition = ""
            } else {
                showCandidates = DecoderNative.strokeCandidates(strokeBuffer.toString())
                    .map { CandidateListItem("", it) }
                showComposition = strokeBuffer.toString()
            }
        }
        applyCase()
    }

    // ---------- 英文（直通 + 词表前缀）----------
    private fun onEnglish(event: KeyEvent) {
        val ch = letterOf(event) ?: return
        if (ch !in 'a'..'z' && ch !in 'A'..'Z') return
        enBuffer.append(ch.lowercaseChar())
        showCandidates = DecoderNative.englishCandidates(enBuffer.toString())
            .map { CandidateListItem("", it) }
        showComposition = enBuffer.toString()
        prefixsArr = emptyArray()
        preCommitText = ""
        applyCase()
    }

    private fun deleteEnglish() {
        if (enBuffer.isNotEmpty()) {
            enBuffer.deleteCharAt(enBuffer.length - 1)
            if (enBuffer.isEmpty()) {
                showCandidates = emptyList(); showComposition = ""
            } else {
                showCandidates = DecoderNative.englishCandidates(enBuffer.toString())
                    .map { CandidateListItem("", it) }
                showComposition = enBuffer.toString()
            }
        }
        applyCase()
    }

    // ---------- 通用 ----------
    fun reset() {
        DecoderNative.resetSafe()
        pendingDigits = ""
        t9SyllableAlts = emptyList(); t9Forced = emptyArray(); showSyllables = emptyArray(); t9SegExtraList = emptyList()
        pinyinBuffer.clear()
        dpBuffer.clear(); strokeBuffer.clear(); enBuffer.clear()
        prefixsArr = emptyArray(); showCandidates = emptyList(); showComposition = ""; preCommitText = ""
        t9WordSessionText.clear(); t9WordSessionDigits = ""
    }

    fun predictAssociationWords(text: String) {
        ensureInit()
        showCandidates = emptyList(); prefixsArr = emptyArray(); showComposition = ""
        if (text.isNotEmpty()) {
            showCandidates = CustomEngine.predictAssociationWordsChinese(text)
                .map { CandidateListItem("", it) }
        }
    }

    fun getPrefixs(): Array<String> = prefixsArr
    fun getNextPageCandidates(): Array<CandidateListItem> = displayCandidates.toTypedArray()

    fun destroy() {
        initialized = false
    }

    private fun applyCase() {
        // 【哒哒输入法】默认无大小写（charCase==0）时直接跳过：applyCase 在每个按键热路径
        // 末尾都会被调用，而 showCandidates 动辄数百项，逐项 lowercase 是主线程纯 CPU 开销
        // （中文输入卡顿源之一）。JNI 返回的候选/组字串本为小写，无需转换；仅当用户切换
        // shift/caps 时才真正改写候选与组字串。
        if (charCase == 0) return
        when (charCase) {
            KeyEvent.META_SHIFT_ON -> {
                for (it in showCandidates) it.text = it.text.lowercase()
                    .replaceFirstChar { c -> if (c.isLowerCase()) c.titlecase(Locale.getDefault()) else c.toString() }
                if (mode != Mode.T9) showComposition = showComposition.lowercase()
                    .replaceFirstChar { c -> if (c.isLowerCase()) c.titlecase(Locale.getDefault()) else c.toString() }
                preCommitText = preCommitText.lowercase()
                    .replaceFirstChar { c -> if (c.isLowerCase()) c.titlecase(Locale.getDefault()) else c.toString() }
            }
            KeyEvent.META_CAPS_LOCK_ON -> {
                for (it in showCandidates) it.text = it.text.uppercase()
                if (mode != Mode.T9) showComposition = showComposition.uppercase()
                preCommitText = preCommitText.uppercase()
            }
            else -> {
                for (it in showCandidates) it.text = it.text.lowercase()
                if (mode != Mode.T9) showComposition = showComposition.lowercase()
                preCommitText = preCommitText.lowercase()
            }
        }
    }
}
