package com.dadashurufa.ime.engine

import android.content.Context
import android.view.KeyEvent
import com.dadashurufa.ime.DecoderNative
import com.dadashurufa.ime.ImeCore
import com.dadashurufa.ime.shell.application.CustomConstant
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.utils.thread.ThreadPoolUtils
import com.dadashurufa.ime.engine.core.CandidateListItem
import org.json.JSONArray
import org.json.JSONObject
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

    /** 候选分页大小：UI 一次渲染的候选数。滚动到底自动追加下一批，全量候选可见。 */
    private const val CANDIDATE_PAGE_SIZE = 60

    var showCandidates: List<CandidateListItem> = emptyList()
    var showComposition: String = ""
    var preCommitText: String = ""

    /**
     * 常用语（E1）：当前输入缓冲是常用语【内容开头】的拼音/首字母/原文前缀时命中
     * （20261227 起不再按快捷码 keyword 匹配）。
     * 与 showCandidates 分离（不污染解码候选，避免 applyCase 改写常用语大小写，如邮箱）。
     */
    private val inputQuery: String
        get() = when (mode) {
            Mode.QUANPIN -> pinyinBuffer.toString()
            Mode.DOUBLE_PINYIN -> dpBuffer.toString()
            Mode.ENGLISH -> enBuffer.toString()
            Mode.T9 -> showComposition
            Mode.STROKE -> strokeBuffer.toString()
            // 【v382】五笔不做常用语前缀匹配（字根码不是拼音/英文关键词）
            Mode.WUBI -> ""
        }.lowercase()

    /** 联想候选最多显示个数：过多会挤掉用户真正想看的下一屏。 */
    private const val ASSOCIATION_MAX = 12

    /**
     * 组词过程中的常用语前缀候选：全拼/双拼按字母前缀、九键按数字/字母双通道匹配。
     * 自 20261227 验收反馈起，常用语**不再占候选栏**（会顶掉真正的解码候选），
     * 改由 InputView 的键盘上方浮层（PhraseSuggestBar）展示，点选即整条上屏。
     */
    private fun composingPhraseHits(): List<String> {
        if (isVaultActive() || association.isNotEmpty()) return emptyList()
        if (mode != Mode.QUANPIN && mode != Mode.DOUBLE_PINYIN && mode != Mode.T9) return emptyList()
        val q = inputQuery
        val hits = when (mode) {
            Mode.T9 -> {
                val digits = pendingDigits.ifEmpty { showComposition.filter { it.isDigit() } }.replace("'", "")
                val letters = showComposition.replace("'", "").filter { it.isLetter() }
                PhraseStore.matchT9(digits, letters)
            }
            else -> PhraseStore.match(q.replace("'", ""))
        }
        return hits.distinct().take(4)
    }

    /** 键盘上方常用语浮层的数据源：当前输入缓冲命中的常用语（最多 4 条）。 */
    fun phraseSuggestionsForUi(): List<String> = composingPhraseHits()

    /** 九键显示序列（快捷翻译 + 首屏 raw）按显示下标取项，滚动超过首屏再落回 raw。 */
    private fun t9DisplayAt(index: Int): CandidateListItem? {
        val rawPage = candidatePage(0, CANDIDATE_PAGE_SIZE)
        val base = rawPage
        val tr = quickTranslateItem()
        if (tr != null && base.isNotEmpty()) {
            // injectQuickTranslate 把译文插在 index 1：0 -> base[0], 1 -> tr, >=2 -> base[index-1]
            if (index == 0) return base[0]
            if (index == 1) return tr
            val bi = index - 1
            if (bi < base.size) return base[bi]
            return candidateAt(index - 1)
        }
        if (index < base.size) return base[index]
        return candidateAt(index)
    }

    /** Emoji / 颜文字（E4）：当前输入缓冲精确匹配关键字时，把对应 emoji 插入候选尾部。 */
    /**
     * **【常用语=联想】** 上屏后的后续候选（只在[]( orthonormal)内容已经上屏之后出现）。
     *
     * 设计要点（用户明确要求）：常用语**不在组词过程中混进候选**。原因很实在——
     * 正在打字时候选栏必须优先服务于"这个拼音该出什么字"，常用语插进来会顶掉真正的解码候选，
     * 也让功德(candidate index)变得不可预测。正确做法是：内容上屏后，候选栏改显示
     * "接下来你可能要打的东西"，用户想用就点，不想用继续打字即自动清掉。
     */
    private var association: List<CandidateListItem> = emptyList()

    /** 本次联想所基于的「已上屏文本」。点选联想词时用它裁掉重复前缀（见 `selectCandidate`）。 */
    private var assocBase: String = ""

    /** 是否处于"上屏后联想"状态：UI 用它判断空格键行为（联想态空格应直接上屏空格，而非选候选）。 */
    val isAssociating: Boolean
        get() = association.isNotEmpty()

    /** 设置项「中文联想」是否开启。读不到 pref（未 init）时按开启处理，绝不因设置模块异常而丢掉功能。 */
    private fun associationEnabled(): Boolean = runCatching {
        com.dadashurufa.ime.shell.prefs.AppPrefs.getInstance().input.chinesePrediction.getValue()
    }.getOrDefault(true)

    /** 打字即清：联想候选绝不能与新输入混在一起显示。 */
    private fun clearAssociation() {
        if (association.isNotEmpty()) association = emptyList()
        assocBase = ""
    }

    /**
     * 内容上屏后重新计算联想列表。
     *
     * 两条命中规则（都能覆盖真实的常用语使用方式）：
     * ① `keyword` 以已上屏文本开头 —— 用户用的是"触发词"，上屏的是触发词的一部分
     *    （keyword=`wddh`、上屏 `wd`），继续是对的；
     * ② `text` 以已上屏文本开头 —— 上屏的正好是一条常用语的开头几个字，
     *    把完整内容递给用户（最常见：keyword 设成中文词，如「地址」→「北京市朝阳区…」）。
     * 命中的整条内容本身不再重复推荐（已经打出来了的部分没必要再上屏一次）。
     */
    private fun refreshAssociation(committedText: String) {
        association = emptyList()
        assocBase = ""
        // 【让设置项真正生效】「中文联想」开关此前**全项目没有任何代码读它** ——
        // 用户在设置里关掉，上屏后照样弹联想。这里接上（读不到 pref 时按开启处理）。
        if (!associationEnabled()) return
        val t = committedText.trim()
        if (t.isEmpty()) return
        assocBase = t
        val seen = HashSet<String>()
        val result = ArrayList<CandidateListItem>()
        // ① 常用语（用户自建，优先级最高）：触发词匹配 + 内容前缀匹配
        val phraseHits = PhraseStore.match(t) + PhraseStore.matchByTextPrefix(t)
        for (h in phraseHits) {
            if (h != t && seen.add(h)) result.add(CandidateListItem("phrase", h))
            if (result.size >= ASSOCIATION_MAX) break
        }
        // ② 词库联想（短词匹配长句 + 字间关联度）：常用语没覆盖时补上"接下来可能要打的词"。
        //    这是用户要的"上屏后联想"主力 —— 普通词上屏后也能给出后续候选，不再"候选消失"。
        // 诊断：native 联想到底返回了什么（-1=没调用 / -2=返回 null / -3=抛异常 / >=0=条数）
        var nativeCount = -1
        var nativeErr: String? = null
        if (result.size < ASSOCIATION_MAX) {
            try {
                val arr = DecoderNative.associate(t, ASSOCIATION_MAX)
                nativeCount = arr?.size ?: -2
                if (arr != null) {
                    for (w in arr) {
                        if (w != t && seen.add(w)) result.add(CandidateListItem("phrase", w))
                        if (result.size >= ASSOCIATION_MAX) break
                    }
                }
            } catch (e: Throwable) {
                nativeErr = e.javaClass.simpleName + ":" + e.message
                nativeCount = -3
            }
        }
        association = result
        android.util.Log.i(
            "DadaPhrase",
            "联想 after='$t' result=${result.size} native=$nativeCount err=$nativeErr -> ${association.map { it.text }}"
        )
    }

    private val emojiCandidates: List<CandidateListItem>
        get() = EmojiStore.match(inputQuery).map { CandidateListItem("emoji", it) }

    /** 最终展示给 UI 的候选 = 常用语 + emoji（前置，保证可见）+ 解码候选。
     *  注：emoji 曾放尾部，但解码候选有 100+ 条（JNI MAX_CAND），emoji 被推到
     *  不可见位置，用户从未看到。现提到中文之前（与 Windows 端"整词后单字前"思路
     *  一致，这里直接置顶更直观），中文候选仍在其后可选，点击即上屏不记词库。 */
    /** 全拼/双拼候选：候选列表（已放弃拼音注释显示）；P1 句子模型就绪时对整句候选重排 */
    private fun pinyinCandidatesWithComments(): List<CandidateListItem> {
        val words = DecoderNative.pinyinCandidates()
        val filtered = words.filter { it.isNotEmpty() }
        val reranked = if (mode == Mode.QUANPIN || mode == Mode.DOUBLE_PINYIN) {
            val (_, key) = currentLearnKey()
            val segCount = showComposition.split('\'').count { it.isNotEmpty() }.coerceAtLeast(1)
            runCatching { rerankWords(filtered, key, segCount, 0) }.getOrDefault(filtered)
        } else filtered
        // 已放弃注音：注释统一为空串
        return reranked.map { w -> CandidateListItem("", w, "") }
    }

    // ---------- P1 句子模型重排（20261227 Android 启用；与 Windows 端同一套 lm_rerank） ----------
    @Volatile private var lmReady = false
    private var lmAttempted = false
    /** 最近上屏文本尾部（给重排模型作前缀上下文，24 字以内） */
    private var lastCommitTail: String = ""
    private var lastCommitAt: Long = 0L
    private var rerankPendingKey: String? = null
    private var rerankPendingWord: String? = null

    fun isLmReady(): Boolean = lmReady

    /** 上屏后调用：记录最近输出，供下一次整词重排做上下文（60 秒内有效） */
    fun noteCommitted(text: String) {
        if (text.isEmpty()) return
        lastCommitTail = (lastCommitTail + text).takeLast(24)
        lastCommitAt = android.os.SystemClock.uptimeMillis()
    }

    /** 后台把 APK 内置模型拷到 filesDir 并载入（4.6MB，纯拷贝+解析，毫秒~几十毫秒级） */
    private fun ensureLm(context: Context) {
        synchronized(this) {
            if (lmAttempted) return
            lmAttempted = true
        }
        try {
            val dir = java.io.File(context.filesDir, "lm").apply { mkdirs() }
            val dst = java.io.File(dir, "sentence-model.safetensors")
            if (!dst.exists() || dst.length() < 1_000_000L) {
                val tmp = java.io.File(dir, "sentence-model.safetensors.tmp")
                context.assets.open("lm/sentence-model.safetensors").use { input ->
                    tmp.outputStream().use { out -> input.copyTo(out, 64 * 1024) }
                }
                if (dst.exists()) dst.delete()
                if (!tmp.renameTo(dst)) {
                    tmp.copyTo(dst, overwrite = true)
                    tmp.delete()
                }
            }
            val ok = runCatching { DecoderNative.lmSetModelPath(dst.absolutePath) }.getOrDefault(false)
            lmReady = ok
            InputStats.rerankSupported = ok
            android.util.Log.i("DadaLM", "P1 rerank ready=$ok path=${dst.absolutePath} size=${dst.length()}")
        } catch (t: Throwable) {
            android.util.Log.w("DadaLM", "P1 rerank init failed: $t")
        }
    }

    /**
     * 对候选做 P1 重排（只处理前 16 个，避免大候选集拖慢按键；仅把「整词且覆盖全部音节」的候选交给模型打分）。
     * 若模型把非首位候选提到首位：原地重排并记录 pending（用户随后选中它 = 重排命中）。
     * @param learnMode currentLearnKey 的 mode（0=全拼/双拼，1=T9，4=九键双拼）
     */
    private fun rerankWords(
        words: List<String>,
        key: String,
        segCount: Int,
        learnMode: Int
    ): List<String> {
        rerankPendingKey = null
        rerankPendingWord = null
        if (!lmReady || words.size < 2 || segCount < 2 || key.isEmpty()) return words
        if (association.isNotEmpty() || vaultActive) return words
        val limit = minOf(words.size, 16)
        val slice = ArrayList<String>(limit)
        val answers = BooleanArray(limit)
        var answerCount = 0
        for (i in 0 until limit) {
            val w = words[i].trim()
            slice.add(w)
            val isWord = w.length == segCount && w.all { it.code in 0x3400..0x9FFF }
            answers[i] = isWord
            if (isWord) answerCount++
        }
        if (answerCount < 2) return words
        val trusted = BooleanArray(limit)
        trusted[0] = isLearnedBefore(learnMode, key, slice[0])
        val now = android.os.SystemClock.uptimeMillis()
        val ctx = if (lastCommitAt > 0 && now - lastCommitAt <= 60_000L) lastCommitTail else ""
        val pos = try {
            DecoderNative.lmRerank(ctx, slice.toTypedArray(), answers, trusted)
        } catch (_: Throwable) {
            0
        }
        if (pos in 1 until limit) {
            val out = words.toMutableList()
            val promoted = out.removeAt(pos)
            out.add(0, promoted)
            rerankPendingKey = key
            rerankPendingWord = promoted
            runCatching { InputStats.onRerankTrigger() }
            android.util.Log.d("DadaLM", "rerank promote idx=$pos word=$promoted ctx='$ctx' key=$key")
            return out
        }
        return words
    }

    /**
     * 展示给 UI 的候选：
     * - T9：首屏分页（虚拟化渲染）。native 全量返回（用户要求候选完整、不设数量上限），
     *   UI 一次只布局 PAGE_SIZE 个，滚动到底由 getNextPageCandidates 追加下一批——
     *   极端输入（30+ 数字随意按键）候选可达 400+，一次 Flexbox 全量布局 + 全量对象
     *   构造会主线程卡死（日志：cand=1004、RSS 1GB+、ResponseDelay 397→1365ms）。
     *   分页后用户滚动可看到全部候选，不受"数量上限"影响。
     * - 非 T9（全拼/双拼/笔画/英文）：候选规模天然有限，保持旧全量逻辑。
     * - 密码保险箱：vault 页直接返回（页内翻页走 vaultPageTurn）。
     */
    val displayCandidates: List<CandidateListItem>
        get() {
            if (isVaultActive()) return showCandidates
            // 【常用语=联想】内容上屏后的联想候选（此时输入缓冲已清空），整体取代解码候选
            if (association.isNotEmpty()) return association
            // 【v382】五笔：候选只来自码表，不掺 emoji / 常用语 / 拼音单字
            if (mode == Mode.WUBI) return showCandidates
            if (mode == Mode.T9) {
                // T9 无输入（数字串清空/重置后 raw 已置空）时返回空，防 stale raw 泄漏旧候选
                if (pendingDigits.isEmpty() && t9Forced.none { it.isNotEmpty() }) return emptyList()
                val page = candidatePage(0, CANDIDATE_PAGE_SIZE)
                // 常用语不占候选栏（改由键盘上方浮层展示）
                return injectQuickTranslate(page)
            }
            // 候选栏只放解码候选 + emoji（常用语改由键盘上方浮层展示）
            val front = showCandidates.take(EMOJI_INSERT_POS)
            val merged = front + emojiCandidates + showCandidates.drop(front.size)
            return injectQuickTranslate(merged)
        }

    /** 快捷翻译候选（固定第 2 位，与 Windows 端一致）。未开启/非中文/无本地译词则不插入。 */
    private fun quickTranslateItem(): CandidateListItem? {
        if (!AppPrefs.getInstance().input.quickTranslate.getValue()) return null
        if (mode != Mode.QUANPIN && mode != Mode.DOUBLE_PINYIN && mode != Mode.T9) return null
        if (association.isNotEmpty() || isVaultActive()) return null
        val first = if (mode == Mode.T9) allRawCandidates().firstOrNull()
                    else showCandidates.firstOrNull()?.text
        if (first.isNullOrBlank()) return null
        val tr = try {
            DecoderNative.translateLocal(first, "en")?.trim().orEmpty()
        } catch (_: Throwable) {
            // 旧版/未打包 JNI 符号缺失时不能让输入法进程闪退，静默不显示翻译候选
            ""
        }
        if (tr.isEmpty() || tr == first) return null
        return CandidateListItem("译", tr, "")
    }

    private fun injectQuickTranslate(list: List<CandidateListItem>): List<CandidateListItem> {
        if (list.isEmpty()) return list
        val tr = quickTranslateItem() ?: return list
        if (list.getOrNull(1)?.comment == "译") return list
        return listOf(list[0], tr) + list.drop(1)
    }

    /** emoji 插入位置（第 5 个候选之前）：参考 Windows 端"整词在前单字在后"的思路。 */
    private const val EMOJI_INSERT_POS = 4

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
        runCatching { InputStats.init(context) }
        // P1 重排模型（4.6MB）内置在 APK：后台线程拷贝载入，不占主线程
        if (!lmAttempted) {
            Thread({ ensureLm(context) }, "DadaLmInit").apply { isDaemon = true }.start()
        }
    }

    // ---------- 准确率统计用：自学习词命中查询缓存（20261227） ----------
    // 自学习词库由 native 持有；Android 端不做 P1 重排，也不新增 JNI，
    // 直接复用已有的 userDictSnapshot（JSON 数组）构建一次内存索引；本端每次选词后增量更新。
    @Volatile private var learnedPairCache: HashSet<String>? = null
    @Volatile private var learnedWordCache: HashSet<String>? = null

    private fun learnedPairKey(mode: Int, key: String, word: String) = "$mode\u0001$key\u0001$word"

    private fun loadLearnedCaches(): Pair<HashSet<String>, HashSet<String>> {
        learnedPairCache?.let { p -> learnedWordCache?.let { w -> return Pair(p, w) } }
        val pairs = HashSet<String>()
        val ws = HashSet<String>()
        try {
            val arr = org.json.JSONArray(DecoderNative.userDictSnapshotSafe())
            for (i in 0 until arr.length()) {
                val o = arr.optJSONObject(i) ?: continue
                val m = o.optInt("mode", 0)
                val k = o.optString("key")
                val w = o.optString("word")
                if (w.isNotEmpty()) {
                    pairs.add(learnedPairKey(m, k, w))
                    ws.add(w)
                }
            }
        } catch (_: Throwable) {
        }
        learnedPairCache = pairs
        learnedWordCache = ws
        return Pair(pairs, ws)
    }

    fun invalidateLearnedCache() {
        learnedPairCache = null
        learnedWordCache = null
    }

    private fun markLearned(mode: Int, key: String, word: String) {
        if (word.isEmpty()) return
        learnedPairCache?.add(learnedPairKey(mode, key, word))
        learnedWordCache?.add(word)
    }

    private fun isLearnedBefore(mode: Int, key: String, word: String): Boolean {
        if (key.isEmpty() || word.isEmpty()) return false
        val (pairs, ws) = loadLearnedCaches()
        return pairs.contains(learnedPairKey(mode, key, word)) || ws.contains(word)
    }

    /** 当前选词对应的自学习 lookup key（与 recordUserChoice 同口径）。 */
    private fun currentLearnKey(): Pair<Int, String> = when {
        mode == Mode.T9 -> Pair(if (t9DoublePinyin) 4 else 1, pendingDigits)
        mode == Mode.ENGLISH -> Pair(3, enBuffer.toString().lowercase())
        mode == Mode.QUANPIN || mode == Mode.DOUBLE_PINYIN -> {
            val expanded = if (mode == Mode.DOUBLE_PINYIN)
                DecoderNative.doublePinyinExpandSafe(dpBuffer.toString())
            else pinyinBuffer.toString()
            Pair(0, expanded.replace("'", ""))
        }
        else -> Pair(0, "")
    }

    // 误选检测：30 秒内同一自学习码改选了别的词
    private var lastPickCode: String = ""
    private var lastPickWord: String = ""
    private var lastPickMs: Long = 0L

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
    /** 【v382】五笔：字根码缓冲（a–y，最多 4 码，z 为万能键不收） */
    private val wubiBuffer = StringBuilder()

    enum class Mode { T9, QUANPIN, DOUBLE_PINYIN, STROKE, ENGLISH, WUBI }
    var mode: Mode = Mode.QUANPIN
        private set

    /** 双拼方案 -> JNI scheme id（0..6，必须与 Rust `DoublePinyinScheme::from_i32` 一致）。
     *  非双拼返回 -1。 */
    private fun doublePinyinSchemeId(schema: String): Int {
        // 九键双拼 schema（t9_double_pinyin_flypy）与 26 键双拼共用同一套方案表。
        val normalized = when {
            schema.startsWith(CustomConstant.SCHEMA_ZH_T9_DOUBLE_FLYPY) ->
                CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + schema.removePrefix(CustomConstant.SCHEMA_ZH_T9_DOUBLE_FLYPY)
            schema.startsWith(CustomConstant.SCHEMA_ZH_T14_DOUBLE_FLYPY) ->
                CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + schema.removePrefix(CustomConstant.SCHEMA_ZH_T14_DOUBLE_FLYPY)
            else -> schema
        }
        return when (normalized) {
            CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + "flypy" -> 0
            CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + "natural" -> 1
            CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + "abc" -> 2
            CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + "mspy" -> 3
            CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + "sogou" -> 4
            CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + "ziguang" -> 5
            CustomConstant.SCHEMA_ZH_DOUBLE_LX17 -> 6
            CustomConstant.SCHEMA_ZH_DOUBLE_SHOUDAO -> 7
            else -> -1
        }
    }

    /** 当前九键是否使用双拼折叠码（true=九键双拼，false=九键全拼） */
    var t9DoublePinyin: Boolean = false
        private set

    /** 当前双拼输入是否来自 14 键折叠键盘（QW/ER/TY/... 14 个代表键） */
    var t14DoubleFolded: Boolean = false
        private set

    /** 从默认 SharedPreferences 读取辅助码方案（0=关闭，1..8，与 Rust AUX_NAMES 对应）。 */
    private fun storedAuxScheme(): Int {
        val ctx = appContext ?: return 0
        val sp = androidx.preference.PreferenceManager.getDefaultSharedPreferences(ctx)
        return sp.getInt("input_aux_code_scheme", 0).coerceIn(0, 8)
    }

    /** 读取并应用当前辅助码方案到原生会话（设置变更后也调用这里）。 */
    @Synchronized
    fun refreshAuxScheme() {
        runCatching { DecoderNative.setAuxSchemeSafe(storedAuxScheme()) }
    }

    fun setMode(schema: String) {
        // 自研解码器覆盖：T9 / 全拼 / 笔画 / 英文 / 全部双拼变体（小鹤/自然码/ABC/微软/搜狗/紫光/首道）。
        // 手写(handwriting)由独立 libhandwriting 处理，不经过此处。
        val isT9Double = schema.startsWith(CustomConstant.SCHEMA_ZH_T9_DOUBLE_FLYPY)
        val isT14Double = schema.startsWith(CustomConstant.SCHEMA_ZH_T14_DOUBLE_FLYPY)
        val dpId = doublePinyinSchemeId(schema)
        val m = when {
            isT9Double -> Mode.T9
            dpId >= 0 -> Mode.DOUBLE_PINYIN
            schema == CustomConstant.SCHEMA_ZH_T9 -> Mode.T9
            schema == CustomConstant.SCHEMA_ZH_STROKE -> Mode.STROKE
            schema == CustomConstant.SCHEMA_ZH_WUBI -> Mode.WUBI
            schema == CustomConstant.SCHEMA_EN -> Mode.ENGLISH
            else -> Mode.QUANPIN
        }
        // 双拼变体之间切换（仍停留在 DOUBLE_PINYIN）或九键/14键折叠切换也需重设方案并清空缓冲
        val schemeChanged = (dpId >= 0 && dpId != currentDpScheme) ||
            isT9Double != t9DoublePinyin || isT14Double != t14DoubleFolded
        if (m != mode || schemeChanged) {
            mode = m
            currentDpScheme = dpId
            t9DoublePinyin = isT9Double
            t14DoubleFolded = isT14Double
            if (dpId >= 0) DecoderNative.setDoublePinyinSchemeSafe(dpId)
            DecoderNative.setT9DoublePinyinModeSafe(isT9Double)
            DecoderNative.setDoublePinyinFoldedSafe(isT14Double)
            reset()
        }
        refreshAuxScheme()
    }

    @Synchronized
    fun init(dictDir: String): Boolean {
        android.util.Log.i("DadaT9", "init called initialized=$initialized appCtx=${appContext != null}")
        if (initialized) {
            // 已初始化也确保个人词库已加载：早期 init 可能因 appContext 未 attach 跳过
            // initUserDict，若不补则自学习只写盘不生效（"无人深空"记录了多次但候选不出）。
            ensureUserDictLoaded()
            return true
        }
        val ok = DecoderNative.initSafe(dictDir)
        initialized = ok
        if (ok) {
            ensureUserDictLoaded()
        }
        android.util.Log.i("Decoder", "DecoderEngine.init(dictDir=$dictDir) -> $ok")
        return ok
    }

    /** 加载个人词库并叠加进工作词典（幂等；重复调用只是重读文件+apply，无害）。 */
    private fun ensureUserDictLoaded() {
        val ctx = appContext ?: return
        val ud = java.io.File(ctx.filesDir, "user_dict.txt").absolutePath
        DecoderNative.initUserDictSafe(ud)
        android.util.Log.i("DadaT9", "initUserDict -> $ud")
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
        && wubiBuffer.isEmpty()
        && !vaultActive

    // =====================================================================
    // 密码保险箱（u 键入口）：输入 u 后按数字键 / 点击入口 → 进入保险箱，
    // 数字 1-9 选择条目（填充密码），方向键/翻页键翻页，字母/退格退出。
    // =====================================================================
    var vaultActive = false
        private set
    private var vaultAllEntries: List<VaultEntry> = emptyList()
    private var vaultPage = 0
    private val VAULT_PAGE_SIZE = 9

    data class VaultEntry(
        val groupPath: List<String>,
        val title: String,
        val username: String,
        val url: String,
    )

    /** 是否正处于保险箱选择模式 */
    fun isVaultActive(): Boolean = vaultActive

    private fun parseVaultEntries(json: String): List<VaultEntry> {
        return try {
            val arr = JSONArray(json)
            (0 until arr.length()).map { i ->
                val o = arr.getJSONObject(i)
                val gp = o.optJSONArray("group_path") ?: JSONArray()
                VaultEntry(
                    (0 until gp.length()).map { gp.getString(it) },
                    o.optString("title", ""),
                    o.optString("username", ""),
                    o.optString("url", ""),
                )
            }
        } catch (_: Exception) { emptyList() }
    }

    private fun vaultStatusUnlocked(): Boolean {
        return try {
            val o = JSONObject(ImeCore.vaultStatusSafe())
            o.optBoolean("exists", false) && o.optBoolean("unlocked", false)
        } catch (_: Exception) { false }
    }

    /** 进入保险箱模式：u 作为入口，候选区显示密钥条目列表。 */
    fun enterVault() {
        vaultActive = true
        vaultPage = 0
        pinyinBuffer.clear()
        val status = try { JSONObject(ImeCore.vaultStatusSafe()) } catch (_: Exception) { JSONObject() }
        val exists = status.optBoolean("exists", false)
        val unlocked = status.optBoolean("unlocked", false)
        if (!exists) {
            showComposition = "u"
            showCandidates = listOf(CandidateListItem("vault_msg", "🔒 尚未创建保险箱，请到设置→密码保险箱创建"))
            prefixsArr = emptyArray(); preCommitText = ""
            applyCase()
            return
        }
        if (!unlocked) {
            showComposition = "u"
            showCandidates = listOf(CandidateListItem("vault_msg", "🔒 保险箱已锁定，请到设置→密码保险箱解锁"))
            prefixsArr = emptyArray(); preCommitText = ""
            applyCase()
            return
        }
        loadVaultPage()
    }

    /** 退出保险箱模式（回到拼音空状态）。 */
    fun exitVault() {
        vaultActive = false
        vaultAllEntries = emptyList()
        vaultPage = 0
    }

    private fun loadVaultPage() {
        if (!vaultActive) return
        vaultAllEntries = parseVaultEntries(ImeCore.vaultListEntriesSafe())
        val total = vaultAllEntries.size
        val pageCount = ((total + VAULT_PAGE_SIZE - 1) / VAULT_PAGE_SIZE).coerceAtLeast(1)
        vaultPage = vaultPage.coerceIn(0, pageCount - 1)
        val start = vaultPage * VAULT_PAGE_SIZE
        val page = vaultAllEntries.drop(start).take(VAULT_PAGE_SIZE)
        showCandidates = page.map { e ->
            // text=标题，pinyin=用户名（候选下方小字）
            CandidateListItem("vault", e.title, e.username)
        }
        showComposition = when {
            total == 0 -> "u·保险箱（暂无条目）"
            pageCount == 1 -> "u·保险箱（${total} 条）"
            else -> "u·保险箱 ${vaultPage + 1}/$pageCount（${total} 条）"
        }
        prefixsArr = emptyArray()
        preCommitText = ""
        applyCase()
    }

    /** 保险箱翻页：delta=±1 */
    fun vaultPageTurn(delta: Int) {
        if (!vaultActive) return
        val total = vaultAllEntries.size
        val pageCount = ((total + VAULT_PAGE_SIZE - 1) / VAULT_PAGE_SIZE).coerceAtLeast(1)
        vaultPage = (vaultPage + delta + pageCount) % pageCount
        loadVaultPage()
    }

    /** 选择当前页第 index 个条目：填充其密码（无密码则用户名）并上屏。 */
    private fun commitVaultEntry(index: Int): String? {
        if (!vaultActive) return null
        val e = vaultAllEntries.drop(vaultPage * VAULT_PAGE_SIZE).getOrNull(index) ?: return null
        val full = try {
            JSONObject(ImeCore.vaultGetEntrySafe(JSONArray(e.groupPath).toString(), e.title))
        } catch (_: Exception) { JSONObject() }
        val password = full.optString("password", "")
        val username = full.optString("username", "")
        val text = if (password.isNotEmpty()) password else username
        if (text.isEmpty()) return null
        preCommitText = text
        exitVault()
        applyCase()
        return text
    }

    /** 保险箱模式下处理按键（数字选择/翻页/退格退出/字母退出）。 */
    private fun handleVaultKey(event: KeyEvent) {
        val kc = event.keyCode
        when {
            kc in KeyEvent.KEYCODE_1..KeyEvent.KEYCODE_9 -> {
                val idx = kc - KeyEvent.KEYCODE_1
                commitVaultEntry(idx)
            }
            kc == KeyEvent.KEYCODE_DPAD_LEFT || kc == KeyEvent.KEYCODE_DPAD_RIGHT -> {
                vaultPageTurn(if (kc == KeyEvent.KEYCODE_DPAD_LEFT) -1 else 1)
            }
            kc == KeyEvent.KEYCODE_DEL || kc == KeyEvent.KEYCODE_BACK -> exitVault()
            else -> {
                // 字母/符号：退出保险箱并正常输入
                exitVault()
                when (mode) {
                    Mode.QUANPIN -> onLetter(event)
                    Mode.DOUBLE_PINYIN -> onDoublePinyin(event)
                    Mode.STROKE -> onStroke(event)
                    Mode.ENGLISH -> onEnglish(event)
                    Mode.WUBI -> onWubi(event)
                    else -> {}
                }
            }
        }
    }

    fun onNormalKey(event: KeyEvent) {
        if (!ensureInit()) { android.util.Log.w("DecoderVal", "onNormalKey ensureInit=false keyCode=${event.keyCode}"); return }
        // 【常用语=联想】用户一开始打新内容，联想候选立即作废，绝不与新输入混排
        clearAssociation()
        // 密码保险箱模式：数字选择 / 方向键翻页 / 退格退出 / 字母退出并正常输入
        if (vaultActive) {
            handleVaultKey(event)
            return
        }
        // u 入口触发：全拼模式刚输入 u（尚未跟拼音字母），下一键为数字键 → 进入保险箱
        if (mode == Mode.QUANPIN && pinyinBuffer.length == 1 && pinyinBuffer[0] == 'u'
            && event.keyCode in KeyEvent.KEYCODE_1..KeyEvent.KEYCODE_9) {
            enterVault()
            return
        }
        when (mode) {
            Mode.T9 -> onDigit(event)
            Mode.QUANPIN -> onLetter(event)
            Mode.DOUBLE_PINYIN -> onDoublePinyin(event)
            Mode.STROKE -> onStroke(event)
            Mode.ENGLISH -> onEnglish(event)
            Mode.WUBI -> onWubi(event)
        }
        android.util.Log.d("DecoderVal", "onNormalKey mode=$mode keyCode=${event.keyCode} comp='$showComposition' cand=${showCandidates.size} first=${showCandidates.firstOrNull()?.text}")
    }

    fun onDeleteKey() {
        if (!ensureInit()) return
        // 联想态下按退格：先把联想候选收掉（此时输入缓冲本就是空的，没有可删的内容）
        if (association.isNotEmpty()) {
            association = emptyList()
            android.util.Log.d("DadaT9", "del 收联想 pend=$pendingDigits")
            return
        }
        when (mode) {
            Mode.T9 -> deleteT9()
            Mode.QUANPIN -> deletePinyin()
            Mode.DOUBLE_PINYIN -> deleteDoublePinyin()
            Mode.STROKE -> deleteStroke()
            Mode.ENGLISH -> deleteEnglish()
            Mode.WUBI -> deleteWubi()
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
        // 九键双拼含分号韵母（微软/搜狗/紫光的 ing=;）时，九键「分词」键充当 ';'，
        // 与搜狗手机版一致用数字 1 表示；全拼九键仍保持分词/符号原义。
        val d = if (event.keyCode == KeyEvent.KEYCODE_APOSTROPHE && t9DoublePinyin) {
            '1'
        } else {
            digitOf(event.keyCode) ?: return
        }
        pendingDigits += d
        // 追加数字：保留已选拼音(forced)，仅延伸进行中音节（不重置选音，避免逐字组词/选音丢失）
        DecoderNative.t9AppendDigit(d.toString())
        android.util.Log.d("DadaT9", "digit=$d pend=$pendingDigits")
        // 【哒哒输入法】一次 JNI 拉取全部九键状态（原 6 次往返 → 1 次，提升打字性能）
        syncT9State()
        applyCase()
    }

    /** 一次性拉取九键全部状态（段拼音/forced/pendingAlts/候选/组字串/segExtra）。 */
    private fun syncT9State() {
        val s = DecoderNative.t9SyncState() ?: return
        val lines = s.split('\n', limit = 6)
        if (lines.size < 6) return
        // 行1 段拼音：段间 \x01，段内 "syl|syl"
        t9SyllableAlts = lines[0].split('\u0001').map { it.split('|') }
        // 行2 forced
        val nativeForced = lines[1].split('|')
        t9Forced = Array(t9SyllableAlts.size) { i -> nativeForced.getOrNull(i) ?: "" }
        // 行3 pendingAlts
        val pendingAlts = lines[2].split('\u0001').filter { it.isNotEmpty() }
        // 存在进行中尾音节时，把左侧栏激活段指到该段（显示其候选首字母 h/g/i 等）
        t9ActiveSegment = if (pendingAlts.isNotEmpty()) t9SyllableAlts.size - 1 else 0
        showSyllables = t9SyllableAlts.map { it.firstOrNull() ?: "" }.toTypedArray()
        // 行4 composition
        showComposition = lines[3]
        // 【九键修复】emoji 缓存必须在每一次按键的必经路径上刷新（`candidateAt()`
        // 是按显示顺序惰性取候选的，它读缓存而非实时计算）。
        // ⚠️ 常用语**不在这里缓存** —— 它只在"上屏后联想"里出现（见 `association`）。
        cachedEmoji = emojiCandidates
        // 行5 候选：只存 raw（不 map 全量对象，避免每键构造数百对象卡死主线程），
        // 首屏分页由 candidatePage 惰性构造，滚动追加见 getNextPageCandidates
        t9RawAll = lines[4].split('\u0001').filter { it.isNotEmpty() }
        // P1 重排：九键整词候选（长度 == 段数）交给句子模型打分，可能把更高分候选提到首位
        if (t9SyllableAlts.size >= 2 && t9RawAll.size >= 2) {
            try {
                t9RawAll = rerankWords(
                    t9RawAll,
                    pendingDigits,
                    t9SyllableAlts.size,
                    if (t9DoublePinyin) 4 else 1
                )
            } catch (_: Throwable) {
            }
        }
        showCandidates = candidatePage(0, CANDIDATE_PAGE_SIZE)
        // 行6 segExtra
        t9SegExtraList = parseT9SegExtra(lines[5])
        preCommitText = ""
        val t9SyllStr = showSyllables.joinToString("|")
        val t9ForcedStr = t9Forced.joinToString("|")
        android.util.Log.d("DadaT9", "sync syll=$t9SyllStr forced=$t9ForcedStr comp=$showComposition cand=${showCandidates.size} pend=$pendingDigits")
    }

    private fun parseT9SegExtra(raw: String): List<List<Pair<String, Int>>> =
        raw.split('\u0001').filter { it.isNotEmpty() }.map { line ->
            line.split('|').mapNotNull { item ->
                val idx = item.lastIndexOf(':')
                if (idx <= 0) return@mapNotNull null
                val len = item.substring(idx + 1).toIntOrNull() ?: return@mapNotNull null
                item.substring(0, idx) to len
            }
        }

    /** 九键 raw 候选（native 返回全量，仅存引用不做对象化；分页时按需 map）。
     *  这是性能关键：一次按键极端输入候选可达数百（如 30+ 数字串 436 项），
     *  若每键全量 map 成 CandidateListItem 再交给 UI，主线程构造+GC 会卡死
     *  （日志：cand=1004、RSS 1GB+）。只 map 当前显示的部分，滚动再取。 */
    private var t9RawWords: List<String> = emptyList()
    private var t9RawChars: List<String> = emptyList()

    /** sync 行5 的整体候选 raw（words+chars 拼接），有值时优先使用（省一次 JNI 拆分） */
    private var t9RawAll: List<String> = emptyList()

    /** emoji 候选缓存：candidateAt 按显示顺序索引时需要，避免每次访问重算。
     *  ⚠️ **这里没有常用语缓存**（早期版本有过，症状就是"按一个键就冒出常用语"）——
     *  常用语只走"上屏后联想"（见 `association`），组词过程中一律不掺。 */
    private var cachedEmoji: List<CandidateListItem> = emptyList()

    /** 九键 raw 候选拼接。
     *
     *  【v329】顺序必须和 native `t9_display_candidates` 一致，否则 selectT9Syllable /
     *  选字上屏 / 退格重排这条路径（会清空 t9RawAll 改走本函数）又退回"单字铺满第一页"：
     *  - 剩余 ≥2 段：整词（组合词）在前 —— 这是用户要的"选完字后还能看到组合词"；
     *  - 剩余 1 段：单字在前（选读音后只需挑一个汉字，别让同码无关词占首位）；
     *  - 未锁定：整词优先（原行为）。 */
    private fun allRawCandidates(): List<String> =
        if (t9RawAll.isNotEmpty()) t9RawAll
        else if (t9RawWords.isNotEmpty()) t9RawWords + t9RawChars
        else t9RawChars

    /** 剩余（未锁定）音节段数：段数 - 已选读音段数，至少 0。 */
    private fun t9FreeSegCount(): Int {
        val locked = t9Forced.count { it.isNotEmpty() }
        return (t9SyllableAlts.size - locked).coerceAtLeast(0)
    }

    /** 显示列表总长度 = 解码候选 + emoji。
     *  【联想】上屏后的联想候选独立成列表，不再与解码候选混排。 */
    private fun candidateTotal(): Int {
        if (association.isNotEmpty()) return association.size
        return allRawCandidates().size + cachedEmoji.size
    }

    /** 按显示顺序惰性取第 idx 个候选（不构建全量列表，杜绝每键 1000+ 对象构造） */
    private fun candidateAt(idx: Int): CandidateListItem? {
        if (idx < 0) return null
        if (association.isNotEmpty()) return association.getOrNull(idx)
        val raw = allRawCandidates()
        // emoji 插在第 EMOJI_INSERT_POS 个解码候选之后；解码候选不足 4 个时紧跟其后
        val frontN = minOf(EMOJI_INSERT_POS, raw.size)
        var i = idx
        if (i < frontN) return CandidateListItem("", raw[i])
        i -= frontN
        if (i < cachedEmoji.size) return cachedEmoji[i]
        i -= cachedEmoji.size
        val ri = i + frontN
        return if (ri < raw.size) CandidateListItem("", raw[ri]) else null
    }

    /** 按显示顺序取 [offset, offset+count) 段候选（惰性 map，仅构造本页对象） */
    private fun candidatePage(offset: Int, count: Int): List<CandidateListItem> =
        (offset until minOf(offset + count, candidateTotal())).mapNotNull { candidateAt(it) }

    /** 九键候选 = 整词(words) + 单字(chars)，整词优先——「实际凹凸」等整词直接可见。
     *  旧实现只显示 chars（单字），跨切分枚举出的整词（实际凹凸/凹凸）永远选不到。
     *  【哒哒输入法-九键修复】已锁定拼音（t9Forced 非空）时单字优先：chars 已把
     *  锁定段单字（皮/疲/脾…）放最前，避免无关整词（气压你可）占候选首位；
     *  未锁定仍整词优先。返回【首屏分页】（候选完整可滚动追加，见 getNextPageCandidates）。 */
    private fun t9Candidates(): List<CandidateListItem> {
        t9RawWords = DecoderNative.t9Words().filter { it.isNotEmpty() }
        t9RawChars = DecoderNative.t9Chars().filter { it.isNotEmpty() }
        t9RawAll = emptyList()
        // 常用语不在这里：组词过程中的候选栏只放解码结果（见 `association`）
        cachedEmoji = emojiCandidates
        return candidatePage(0, CANDIDATE_PAGE_SIZE)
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
            showCandidates = t9Candidates()
            showComposition = DecoderNative.t9Composition()
            syncT9SegExtra()
            android.util.Log.d("DadaT9", "del 撤销选音 seg=$lastForced pend=$pendingDigits comp=$showComposition cand=${showCandidates.size}")
            // 一次退格只做一件事：只撤销刚才那次选音，**不顺手再删一位数字**。
            // 旧写法在这里"一步到位"连删一位数字，症状即用户报的"后边的拼音被吞一个
            // 字母"——按一下删除，选音和数字同时没了。下一次退格自然走删数字分支。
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
                showCandidates = t9Candidates()
                showComposition = DecoderNative.t9Composition()
                syncT9SegExtra()
            }
            android.util.Log.d("DadaT9", "del 删数字 pend=$pendingDigits comp=$showComposition cand=${showCandidates.size}")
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
     * 九键左侧栏点击：按【拼音文本】锁定某一段。
     *
     * 为什么不用下标：左栏的 items/targets 是某一次刷新的快照，而 native 会在选音、
     * 退格、空候选那一键之后重排段与备选（`t9SegmentSyllables` 序列可变）。旧快照里的
     * `alts[2]` 在新序列里可能已是另一个读音 ⇒ "我点的和显示选的不一致"。
     * 文本在当前序列里找不到就明确不响应（并留一行取证），绝不按位置猜。
     */
    fun selectT9SyllableBySeg(seg: Int, pinyin: String): Boolean {
        if (t9SyllableAlts.isEmpty()) return false
        val s = seg.coerceIn(0, t9SyllableAlts.size - 1)
        val altIndex = t9SyllableAlts[s].indexOf(pinyin)
        if (altIndex < 0) {
            android.util.Log.i("DadaT9", "tap stale seg=$s want=$pinyin now=${t9SyllableAlts[s]}")
            return false
        }
        return selectT9SyllableAt(s, altIndex)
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
        // 九键字母偏好学习：在进行中尾音节段（末段）点选拼音/字母时，累计
        // 键位→首字母偏好（按 5 选 l → 记录 5→l），native 下次按 5 时 l 排前、
        // 默认选音跟随 l（L{数字} 特殊键，不污染词库）。
        if (s == t9SyllableAlts.size - 1
            && DecoderNative.t9GetPendingAlts().isNotEmpty()
            && pendingDigits.isNotEmpty()
            && chosen.isNotEmpty()
        ) {
            val d = pendingDigits.last()
            if (d.isDigit() && d != '1') {
                DecoderNative.recordUserChoiceSafe(
                    1, "L$d", chosen.first().lowercaseChar().toString(), ""
                )
                DecoderNative.saveUserDictSafe()
            }
        }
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
        showCandidates = t9Candidates()
        syncT9SegExtra()
        // 逐个选：锁定后推进到下一段；**已在末段则回绕到第 0 段**。
        //
        // 【修正·上一版改动有误】上一版用 `t9GetPendingAlts().isNotEmpty()` 判断
        // "是否还有下一段"，但那个 API 的语义是【进行中尾音节】，**不等于【还有未锁定的段】**。
        // 实测 742694：锁完段0 的 "pian" 后 pending 已空 → 被误判成"分段已全部确定"
        // → active 被强制回 0 → 左栏按在 pian 不动，用户无法选 yi
        // （日志：`sel seg=0 alt=2 chosen=pian forced=pian| active=0 comp=pian'xi`）。
        //
        // 现改为**只看是不是末段**：还有下一段就推进（保证能逐段选完），
        // 到末段则回绕到第 0 段 —— 这样"选完分词后从左到右依次选候选"也成立。
        // size==1 时 (0+1)%1==0，行为与原来一致。
        val t9SegCount = t9SyllableAlts.size
        t9ActiveSegment = if (t9SegCount > 0) (s + 1) % t9SegCount else 0
        val t9ForcedStr2 = t9Forced.joinToString("|")
        android.util.Log.d("DadaT9", "sel seg=$s alt=$altIndex chosen=$chosen forced=$t9ForcedStr2 active=$t9ActiveSegment comp=$showComposition cand=${showCandidates.size}")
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
        // 九键字母偏好学习：点单字母（如按 5 后点 l）时累计键位→字母偏好，
        // native 下次按该键时该字母排前/默认（L{数字} 特殊键，不污染词库）。
        if (pinyin.length == 1 && pinyin[0].isLetter()) {
            val d = pendingDigits.last()
            if (d.isDigit() && d != '1') {
                DecoderNative.recordUserChoiceSafe(1, "L$d", pinyin.lowercase(), "")
                DecoderNative.saveUserDictSafe()
            }
        }
        DecoderNative.t9SelectSegOptionSafe(segment, pinyin)
        val seg = DecoderNative.t9SegmentSyllables()
        t9SyllableAlts = seg.map { it.split('|') }
        syncT9Forced()
        val pendingAlts = DecoderNative.t9GetPendingAlts()
        // 重切分后左栏推进：优先指向【最后一个已锁定段 + 1】（用户继续选下一段，
        // 如锁定 shi|ji 后点 seg_extra ji -> 左栏应显示 26 段 ao 的候选，而不是回到 shi）；
        // 无锁定但有进行中尾音节时指到末段；否则从第一段开始。
        val lastLocked = t9Forced.indexOfLast { it.isNotEmpty() }
        t9ActiveSegment = when {
            lastLocked >= 0 -> (lastLocked + 1).coerceAtMost(t9SyllableAlts.size - 1)
            pendingAlts.isNotEmpty() -> t9SyllableAlts.size - 1
            else -> 0
        }
        showSyllables = t9SyllableAlts.map { it.firstOrNull() ?: "" }.toTypedArray()
        showComposition = DecoderNative.t9Composition()
        showCandidates = t9Candidates()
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
        // T9：惰性取（显示列表分页累积，滚动加载后 index 可超过首屏 PAGE_SIZE）；
        // 快捷翻译插在第 2 位（index=1），选择时需把显示下标换算回 raw 下标。
        val item = if (mode == Mode.T9 && !isVaultActive() && association.isEmpty()) {
            t9DisplayAt(index)
        } else {
            displayCandidates.getOrNull(index)
        } ?: return null
        // 快捷翻译候选：直接上屏译文并结束本次组词，不进入自学习词库。
        if (item.comment == "译") {
            preCommitText = item.text
            DecoderNative.resetSafe()
            pendingDigits = ""
            t9SyllableAlts = emptyList(); t9Forced = emptyArray(); showSyllables = emptyArray()
            prefixsArr = emptyArray(); showCandidates = emptyList(); showComposition = ""
            pinyinBuffer.clear(); dpBuffer.clear(); strokeBuffer.clear(); enBuffer.clear(); wubiBuffer.clear()
            t9WordSessionText.clear(); t9WordSessionDigits = ""
            t9RawWords = emptyList(); t9RawChars = emptyList(); t9RawAll = emptyList(); cachedEmoji = emptyList()
            clearAssociation()
            return item.text
        }
        // 密码保险箱：vault 条目直接填充（空格/点选与数字键一致）；vault_hint 进入保险箱
        if (item.comment == "vault") return commitVaultEntry(index)
        if (item.comment == "vault_hint") {
            enterVault()
            return null
        }
        // 当前处于联想态（内容是上屏后的常用语）：选中即上屏，并按新内容继续联想
        if (item.comment == "phrase" || item.comment == "emoji") {
            val full = item.text
            // 【联想补全，不重复上屏】候选里显示的是**完整词**（如「人民代表大会」），
            // 但「人民」已经上屏了，点选只能补**剩余部分**（「代表大会」）；
            // 否则正文会变成「人民人民代表大会」。
            // 显示完整词是输入法惯例（搜狗/百度同），差异只在上屏这一刻。
            val toCommit =
                if (item.comment == "phrase" && assocBase.isNotEmpty() && full.startsWith(assocBase))
                    full.substring(assocBase.length)
                else full
            if (toCommit.isEmpty()) return null // 整词已在上屏内容里，无补充必要
            preCommitText = toCommit
            DecoderNative.resetSafe()
            pendingDigits = ""
            t9SyllableAlts = emptyList(); t9Forced = emptyArray(); showSyllables = emptyArray()
            prefixsArr = emptyArray(); showCandidates = emptyList(); showComposition = ""
            pinyinBuffer.clear(); dpBuffer.clear(); strokeBuffer.clear(); enBuffer.clear(); wubiBuffer.clear()
            t9WordSessionText.clear(); t9WordSessionDigits = ""
            // 继续联想要基于**完整词**（人民 + 代表大会 = 人民代表大会），不是刚补的后缀。
            refreshAssociation(full)
            applyCase()
            return toCommit
        }
        val text = item.text
        // 【准确率 P0】记录「输入码 → 候选 topN → 用户最终选择」选择轨迹，供离线评测与后续负反馈/重排训练；
        // 仅写本地应用私有目录，不上传。字段：ts/mode/code/idx/pick/top。
        recordSelectionTrace(text, index, item.comment)
        // 【准确率统计 20261227】选词前采样：是否首选 / 自学习词是否已学会 / 是否 30 秒内同码误选
        runCatching {
            val (lm, lk) = currentLearnKey()
            val learnedBefore = isLearnedBefore(lm, lk, text)
            InputStats.onPick(index == 0, learnedBefore)
            InputStats.onSelection()
            if (index == 0 && lk.isNotEmpty() && rerankPendingKey == lk && rerankPendingWord == text) {
                InputStats.onRerankHit()
            }
            rerankPendingKey = null
            rerankPendingWord = null
            if (lk.isNotEmpty()) {
                val code = "$lm\u0001$lk"
                val now = System.currentTimeMillis()
                if (lastPickCode == code && lastPickWord != text && now - lastPickMs < 30_000) {
                    InputStats.onMisselect()
                }
                lastPickCode = code
                lastPickWord = text
                lastPickMs = now
            }
        }
        // 自学习：记录用户本次选择的词，使其后续在同输入下浮到候选首位
        recordUserChoice(text, index > 0)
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
            // 已锁定拼音段（如左侧选过 shi|ji）的 top 词，必须在 consume 前取
            // （consume 会把 forced 截断）：上屏 = 锁定词 + 本次词（实际 + 凹凸）。
            val locked = DecoderNative.t9LockedWord()
            val consumed = if (text.length >= 2) DecoderNative.t9ConsumeWord(text)
                           // 单字：优先按所选字【真实读音】消费（修复自动切分与字音不一致时
                           // 剩余串错位成 niang 且无候选，如 7864264 选「缩」suo=786），
                           // 失败再回退按自动切分首音节消费。
                           else DecoderNative.t9ConsumeChar(text) || DecoderNative.t9ConsumeFirstSyllable()
            if (consumed) {
                // 只在【多字词】消费剩余段时拼锁定段 top 词（实际 + 凹凸 = 实际凹凸）。
                // 单字消费的是锁定段本身（锁定 dai 选"戴"、锁定 ling 选"领"），
                // 拼 locked 会把同一个字/同键词重复上屏（戴戴/森森/净领/书球）。
                // 九键双拼候选始终是含锁定段的整词，消费也从整串开头，不能再拼 locked。
                preCommitText = if (!t9DoublePinyin && locked.isNotEmpty() && text.length >= 2) locked + text else text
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
                showCandidates = t9Candidates()
                syncT9SegExtra()
                // 整串全部音节已消费完（本次组词结束）：把累计的多字词记到整串数字键上
                if (pendingDigits.isEmpty()) {
                    commitT9WordSession()
                    // 【上屏后联想】九键整词上屏**同样**要算联想。
                    // 此前这条分支直接 `return`，`refreshAssociation` 从不被调用 ——
                    // 这是"打完『人民』上屏后候选跟没打字一样"的真因（全拼走默认分支没事，
                    // 所以只按全拼排查永远查不到；logcat 里 `DadaPhrase` 一条都没有即为实证）。
                    refreshAssociation(preCommitText)
                }
                applyCase()
                return preCommitText
            }
            // 消费失败：整段上屏兜底，先清掉本次累计（防残留到下一段输入）
            t9WordSessionText.clear()
            t9WordSessionDigits = ""
        }
        // 全拼【选分词保留剩余续打】：输入 meihao 选"美"→ 剩余 hao 保留，候选继续显示 好/号/豪…
        // 再选"好"时剩余为空 → 走默认分支整段上屏。选整词"美好"剩余为空 → 直接整段上屏。
        // （双拼因需把剩余全拼反编回双拼码，暂不启用，保持整段上屏原逻辑）
        if (mode == Mode.QUANPIN && pinyinBuffer.isNotEmpty()) {
            val remaining = DecoderNative.pinyinInputRemainingSafe(text)
            if (remaining.isNotEmpty()) {
                preCommitText = text
                pinyinBuffer.setLength(0); pinyinBuffer.append(remaining)
                DecoderNative.inputPinyinSafe(remaining)
                showComposition = remaining
                showCandidates = pinyinCandidatesWithComments()
                prefixsArr = emptyArray()
                applyCase()
                return text
            }
        }
        // 默认：提交候选并清空（整句全选 / 非九键模式 / 消费失败兜底一次性上屏）
        preCommitText = text
        DecoderNative.resetSafe()
        pendingDigits = ""
        t9SyllableAlts = emptyList(); t9Forced = emptyArray(); showSyllables = emptyArray()
        prefixsArr = emptyArray(); showCandidates = emptyList(); showComposition = ""
        // 关键：Kotlin 侧各模式输入缓冲也必须清空，否则 commit 后残留字符会拼到下一次输入，
        // 表现为笔画 3434、双拼 nn 等"重复输入"（onUpdateSelection 联想分支不会触发 reset）。
        pinyinBuffer.clear(); dpBuffer.clear(); strokeBuffer.clear(); enBuffer.clear(); wubiBuffer.clear()
        t9WordSessionText.clear(); t9WordSessionDigits = ""
        // 【常用语=联想】整段上屏 ⇒ 计算"接下来可能要打的东西"。
        // 只在**输入缓冲被清空**的这条分支触发：前面那些分支（T9 保留剩余续打、
        // 全拼保留尾部拼音）都还在组词中间，塞联想进去会顶掉剩余音节的候选。
        refreshAssociation(text)
        applyCase()
        return text
    }

    /**
     * 个人词库自学习：把用户选择的 `word` 记进工作词典 overlay。
     * - 九键(T9)：lookup key = 当前完整数字串 `pendingDigits`，pinyin 留空。
     * - 全拼/双拼：lookup key = 去撇号连续拼音；pinyin = 带空格拼音（双拼先展开成全拼）。
     * 英文/笔画模式无拼音 key，跳过。记录后立即落盘（文件小，v1 直接写）。
     */
    private fun recordUserChoice(word: String, explicit: Boolean = true) {
        if (word.isEmpty()) return
        val (m, key, pinyin) = when {
            mode == Mode.T9 -> Triple(if (t9DoublePinyin) 4 else 1, pendingDigits, "")
            // 英文自学习：key=小写输入、word=原词（含大小写/空格/撇号如 No Man's Sky），
            // native 记入英文自学习表，下次精确/前缀命中置顶。
            mode == Mode.ENGLISH -> Triple(3, enBuffer.toString().lowercase(), "")
            else -> {
                val expanded = if (mode == Mode.DOUBLE_PINYIN)
                    DecoderNative.doublePinyinExpandSafe(dpBuffer.toString())
                else pinyinBuffer.toString()
                Triple(0, expanded.replace("'", ""), expanded.replace("'", " "))
            }
        }
        if (key.isEmpty()) return
        android.util.Log.i("DadaT9", "record mode=$m key=$key word=$word pinyin=$pinyin")
        DecoderNative.recordUserChoiceSafe(m, key, word, pinyin)
        markLearned(m, key, word)
        scheduleUserDictSave()
    }

    // 【哒哒输入法-卡顿修复】个人词库写盘防抖：选词后不再同步全量写盘（300KB+
    // 主线程写盘会让"到一个阶段后按键不输出"），改为 3 秒合并一次、放后台线程执行。
    // 每次 record 刷新延迟；3 秒内多次选词只写一次盘；切输入法/隐藏键盘时强制立即保存。
    private val saveHandler = android.os.Handler(android.os.Looper.getMainLooper())
    private val saveBg = java.util.concurrent.Executors.newSingleThreadExecutor()
    private val saveRunnable = Runnable {
        saveBg.execute { DecoderNative.saveUserDictSafe() }
    }
    private fun scheduleUserDictSave() {
        saveHandler.removeCallbacks(saveRunnable)
        saveHandler.postDelayed(saveRunnable, 3000)
    }
    fun flushUserDictSave() {
        saveHandler.removeCallbacks(saveRunnable)
        saveBg.execute { DecoderNative.saveUserDictSafe() }
    }

    /** 整词自学习收尾：本次逐字组词累计成多字词时，把整词记到【整串数字键】上
     *  （如 243698334→陈宇飞），使其下次输入同串时以词句候选置顶；单字/空串不记。 */
    private fun commitT9WordSession() {
        if (t9WordSessionText.length >= 2 && t9WordSessionDigits.isNotEmpty()) {
            android.util.Log.i("DadaT9", "commitT9 digits=${t9WordSessionDigits} text=${t9WordSessionText}")
            DecoderNative.recordUserChoiceWithSignalSafe(if (t9DoublePinyin) 4 else 1, t9WordSessionDigits, t9WordSessionText.toString(), "", 2)
            markLearned(if (t9DoublePinyin) 4 else 1, t9WordSessionDigits, t9WordSessionText.toString())
            scheduleUserDictSave()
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
        showCandidates = pinyinCandidatesWithComments()
        // 密码保险箱入口：输入 u（还未跟其它拼音字母）时，候选顶部显示保险箱入口提示
        if (pinyinBuffer.length == 1 && pinyinBuffer[0] == 'u') {
            showCandidates = listOf(
                CandidateListItem("vault_hint", "🔒 密码保险箱：按数字键选择密钥", "")
            ) + showCandidates
        }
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
                showCandidates = pinyinCandidatesWithComments()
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

    /** 双拼组字串显示：【设置→键盘→双拼显示完整拼音】开=展开全拼（nihc→ni'hao），关=原始双拼码。 */
    private fun dpCompositionForDisplay(): String {
        val showFull = try {
            AppPrefs.getInstance().keyboardSetting.keyboardDoubleInputKey.getValue()
        } catch (_: Throwable) {
            true
        }
        return if (showFull) DecoderNative.doublePinyinExpandSafe(dpBuffer.toString())
        else dpBuffer.toString()
    }

    private val FOLD14_FROM = "qwertyuiopasdfghjklzxcvbnm"
    private val FOLD14_TO = "qqeettuuooaaddggjjlzzccbbm"
    /** 14 键折叠：把物理字母键折到所属代表键（q/e/t/u/o/a/d/g/j/l/z/c/b/m），分号/其他原样。 */
    private fun fold14(ch: Char): Char {
        if (ch == ';') return ch
        val idx = FOLD14_FROM.indexOf(ch)
        return if (idx >= 0) FOLD14_TO[idx] else ch
    }

    private fun onDoublePinyin(event: KeyEvent) {
        val ch = letterOf(event) ?: return
        // 字母（双拼码）+ 分号（部分方案 ing 键，如 ABC/紫光/微软）
        if (ch !in 'a'..'z' && ch !in 'A'..'Z' && ch != ';') return
        val low = ch.lowercaseChar()
        dpBuffer.append(if (t14DoubleFolded) fold14(low) else low)
        DecoderNative.inputDoublePinyinSafe(dpBuffer.toString())
        showComposition = dpCompositionForDisplay()
        showCandidates = pinyinCandidatesWithComments()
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
                showComposition = dpCompositionForDisplay()
                showCandidates = pinyinCandidatesWithComments()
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
        val raw = letterOf(event) ?: return
        if (raw !in 'a'..'z' && raw !in 'A'..'Z') return
        // 大小写进入缓冲：Shift（一次性）或 CapsLock 时本字母记为大写，后续字母仍小写
        // （如 H + ello = "Hello"）。Rust decode_english 的 display_case 依赖输入串的大小写
        // 模式来给词表候选变换大小写；此前一律 lowercase 写入 + 仅靠 applyCase 整段大写，
        // 会导致单击 Shift 打不出首字母大写（下一键 resetCharCase 先把 charCase 清掉了）。
        val upper = event.isShiftPressed || event.isCapsLockOn
        val ch = if (upper) raw.uppercaseChar() else raw.lowercaseChar()
        enBuffer.append(ch)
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

    // ---------- 五笔86（字根码，最多 4 码，与 PC 端同规则）----------
    //
    // 与拼音管线彻底隔离：只有字母键进缓冲，最多 4 码；候选全部来自 wubi86 码表。
    // 四码全码且该码位只有一条候选时由 native 判定「自动上屏词」，本键直接交给
    // InputView 上屏（86 版惯例，省一次空格）；有重码则照常列候选等用户选。
    private fun onWubi(event: KeyEvent) {
        val ch = letterOf(event) ?: return
        if (ch !in 'a'..'z') return
        // z 是五笔的万能键（码表已排除），这里不接；打满 4 码不再追加
        if (ch == 'z' || wubiBuffer.length >= 4) return
        wubiBuffer.append(ch)
        val (comp, cands, auto) = DecoderNative.wubiSyncSafe(wubiBuffer.toString())
        showComposition = comp
        prefixsArr = emptyArray()
        if (auto.isNotEmpty()) {
            preCommitText = auto
            wubiBuffer.clear()
            showComposition = ""
            showCandidates = emptyList()
            DecoderNative.resetSafe()
            clearAssociation()
            applyCase()
            return
        }
        showCandidates = cands.map { CandidateListItem("", it) }
        preCommitText = ""
        applyCase()
    }

    private fun deleteWubi() {
        if (wubiBuffer.isNotEmpty()) {
            wubiBuffer.deleteCharAt(wubiBuffer.length - 1)
            if (wubiBuffer.isEmpty()) {
                showCandidates = emptyList(); showComposition = ""
                DecoderNative.resetSafe()
            } else {
                val (comp, cands, _) = DecoderNative.wubiSyncSafe(wubiBuffer.toString())
                showComposition = comp
                showCandidates = cands.map { CandidateListItem("", it) }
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
        dpBuffer.clear(); strokeBuffer.clear(); enBuffer.clear(); wubiBuffer.clear()
        prefixsArr = emptyArray(); showCandidates = emptyList(); showComposition = ""; preCommitText = ""
        t9WordSessionText.clear(); t9WordSessionDigits = ""
        t9RawWords = emptyList(); t9RawChars = emptyList(); t9RawAll = emptyList()
        cachedEmoji = emptyList()
        // 重置即视为用户放弃这次联想（联想只在 selectCandidate 的整段上屏分支产生）
        clearAssociation()
        exitVault()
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

    /**
     * 【哒哒输入法】翻页取候选：
     * - T9：从【全量 raw 候选】按显示顺序取尚未显示的下批（每批 PAGE_SIZE 个，惰性构造）。
     * - 非 T9：旧逻辑从 displayCandidates 取未显示部分。
     * 旧实现返回整个候选列表，每次翻页 append 完整列表 → 候选一直重复
     * （用户报"候选只有四行，再往下拉就是重复的四行"）。
     */
    fun getNextPageCandidates(): Array<CandidateListItem> {
        val shown = com.dadashurufa.ime.shell.service.DecodingInfo.candidates.size
        if (mode == Mode.T9 && !isVaultActive()) {
            if (pendingDigits.isEmpty() && t9Forced.none { it.isNotEmpty() }) return emptyArray()
            val tr = quickTranslateItem()
            val rawOffset = shown - (if (tr != null && shown > 0) 1 else 0)
            return candidatePage(rawOffset.coerceAtLeast(0), CANDIDATE_PAGE_SIZE).toTypedArray()
        }
        val all = displayCandidates
        return if (shown < all.size) all.drop(shown).toTypedArray() else emptyArray()
    }

    /** 返回上一个候选字符串（当前无则空串）。离线重排评测会用到。 */
    fun getCandidateAt(index: Int): CandidateListItem? = displayCandidates.getOrNull(index)

    /**
     * 选择轨迹日志（P0 准确率基础）：本地 JSONL，记录当前输入码、候选前 10 与最终选中项。
     * 用于计算 top1/top3 命中率、误选负反馈、以及后续重排模型训练；不改变现有排序行为。
     */
    private fun recordSelectionTrace(selected: String, index: Int, comment: String) {
        val ctx = appContext ?: return
        try {
            val tops = when (mode) {
                Mode.T9 -> allRawCandidates().take(10)
                else -> showCandidates.take(10).map { it.text }
            }
            val sb = StringBuilder(256)
            sb.append("{\"ts\":").append(System.currentTimeMillis())
            sb.append(",\"mode\":\"").append(mode.name).append('"')
            sb.append(",\"code\":\"").append(jsonEscape(inputQuery)).append('"')
            sb.append(",\"idx\":").append(index)
            val kb = when {
                mode == Mode.DOUBLE_PINYIN -> "double_pinyin"
                mode == Mode.T9 && t9DoublePinyin -> "double_pinyin"
                mode == Mode.T9 -> "t9_pinyin"
                else -> "full_pinyin"
            }
            sb.append(",\"keyboard\":\"").append(kb).append('"')
            val layout = when {
                mode == Mode.DOUBLE_PINYIN && t14DoubleFolded -> "t14"
                mode == Mode.T9 && t9DoublePinyin -> "t9"
                mode == Mode.T9 -> "t9"
                else -> "full"
            }
            sb.append(",\"layout\":\"").append(layout).append('"')
            sb.append(",\"schema\":").append(if (kb == "double_pinyin") 1 else 0)
            sb.append(",\"dp_scheme\":").append(currentDpScheme)
            sb.append(",\"aux_scheme\":").append(storedAuxScheme())
            sb.append(",\"kind\":\"").append(jsonEscape(comment)).append('"')
            sb.append(",\"pick\":\"").append(jsonEscape(selected)).append('"')
            sb.append(",\"top\":[")
            tops.forEachIndexed { i, w ->
                if (i > 0) sb.append(',')
                sb.append('"').append(jsonEscape(w)).append('"')
            }
            sb.append("]}\n")
            val file = java.io.File(ctx.filesDir, "selection_trace.jsonl")
            // 单文件上限 2MB，超出后轮转到 .old，避免长期占用空间
            if (file.exists() && file.length() > 2L * 1024 * 1024) {
                val old = java.io.File(ctx.filesDir, "selection_trace.old.jsonl")
                if (old.exists()) old.delete()
                file.renameTo(old)
            }
            file.appendText(sb.toString())
        } catch (_: Throwable) {
            // 日志失败不能影响输入主流程
        }
    }

    private fun jsonEscape(s: String): String {
        val sb = StringBuilder(s.length + 8)
        for (ch in s) {
            when (ch) {
                '\\' -> sb.append("\\\\")
                '"' -> sb.append("\\\"")
                '\n' -> sb.append("\\n")
                '\r' -> sb.append("\\r")
                '\t' -> sb.append("\\t")
                else -> if (ch < ' ') sb.append(' ') else sb.append(ch)
            }
        }
        return sb.toString()
    }

    fun destroy() {
        initialized = false
    }

    private fun applyCase() {
        // 【哒哒输入法】默认无大小写（charCase==0）时直接跳过：applyCase 在每个按键热路径
        // 末尾都会被调用，而 showCandidates 动辄数百项，逐项 lowercase 是主线程纯 CPU 开销
        // （中文输入卡顿源之一）。JNI 返回的候选/组字串本为小写，无需转换；仅当用户切换
        // shift/caps 时才真正改写候选与组字串。
        //
        // 【功能开关】英文首字母自动大写（AppPrefs.input.abcAutoCapitalize，默认关）：
        // 开启时英文模式走"首字母大写"分支；关闭时保持输入原样（全小写），
        // 这样"自动大写"是一个可选项，而不是关不掉的行为。
        val autoCap = mode == Mode.ENGLISH && enBuffer.isNotEmpty() && isAutoCapEnabled()
        val effective = if (charCase == 0 && autoCap) KeyEvent.META_SHIFT_ON else charCase
        if (effective == 0) return
        when (effective) {
            KeyEvent.META_SHIFT_ON -> {
                for (it in showCandidates) it.text = it.text.lowercase()
                    .replaceFirstChar { c -> if (c.isLowerCase()) c.titlecase(Locale.getDefault()) else c.toString() }
                if (mode != Mode.T9 && mode != Mode.WUBI) showComposition = showComposition.lowercase()
                    .replaceFirstChar { c -> if (c.isLowerCase()) c.titlecase(Locale.getDefault()) else c.toString() }
                preCommitText = preCommitText.lowercase()
                    .replaceFirstChar { c -> if (c.isLowerCase()) c.titlecase(Locale.getDefault()) else c.toString() }
            }
            KeyEvent.META_CAPS_LOCK_ON -> {
                for (it in showCandidates) it.text = it.text.uppercase()
                if (mode != Mode.T9 && mode != Mode.WUBI) showComposition = showComposition.uppercase()
                preCommitText = preCommitText.uppercase()
            }
            else -> {
                for (it in showCandidates) it.text = it.text.lowercase()
                if (mode != Mode.T9 && mode != Mode.WUBI) showComposition = showComposition.lowercase()
                preCommitText = preCommitText.lowercase()
            }
        }
    }

    /** 读"英文首字母自动大写"开关；读不到（未初始化/异常）一律按关闭处理。 */
    private fun isAutoCapEnabled(): Boolean = runCatching {
        com.dadashurufa.ime.shell.prefs.AppPrefs.getInstance().input.abcAutoCapitalize.getValue()
    }.getOrDefault(false)
}
