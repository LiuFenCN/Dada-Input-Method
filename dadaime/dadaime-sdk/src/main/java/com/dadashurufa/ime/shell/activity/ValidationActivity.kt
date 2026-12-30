package com.dadashurufa.ime.shell.activity

import android.app.Activity
import android.os.Bundle
import android.view.KeyEvent
import com.dadashurufa.ime.DecoderNative
import com.dadashurufa.ime.engine.DecoderEngine
import com.dadashurufa.ime.engine.core.Kernel
import com.dadashurufa.ime.shell.application.CustomConstant
import com.dadashurufa.ime.shell.service.DecodingInfo
import java.lang.reflect.Field
import java.lang.reflect.Method

/**
 * 调试脚手架：前台 Activity，分别验证 (A) 解码器直驱 (B) 真实键盘路径
 * (processKeyUp -> processInput -> InputView 候选栏)。用
 * `am start -n com.dadashurufa.ime/com.dadashurufa.ime.shell.activity.ValidationActivity` 触发。
 * 前台 Activity 不受 Android 后台广播限制，确定性输出各模式候选数。
 * 仅用于定位"解码器返回空"还是"UI 接线坏"，发版前移除。
 */
class ValidationActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val benchModel = intent?.getStringExtra("model_bench")
        if (!benchModel.isNullOrEmpty()) {
            // 真机语义模型 benchmark：不跑键盘回归，只加载模型/分词器并跑相似度与延迟。
            Thread {
                try {
                    val res = com.dadashurufa.ime.engine.OnnxRuntimeBridge.runBenchmark(applicationContext, benchModel)
                    android.util.Log.i("ModelBench", "RESULT $benchModel $res")
                } catch (e: Throwable) {
                    android.util.Log.e("ModelBench", "CRASH ${e.javaClass.simpleName}: ${e.message}")
                }
            }.start()
            // Theme.NoDisplay 的 Activity 必须在 onResume 前 finish，否则系统会主动抛异常并杀进程；
            // 后台线程在进程内继续跑 benchmark，结果落盘到 Android/data/.../files/bench。
            finish()
            return
        }
        try {
            runValidation()
        } catch (e: Throwable) {
            android.util.Log.e("DecoderVal", "ValidationActivity CRASH: ${e.javaClass.simpleName}: ${e.message}")
        } finally {
            finish()
        }
    }

    private fun runValidation() {
        val dir = getExternalFilesDir("decoder")?.absolutePath
        if (dir == null) {
            android.util.Log.e("DecoderVal", "no external decoder dir")
            return
        }
        // 【必】先 attach：否则 DecoderEngine.init 里 appContext=null，initUserDict 跳过，
        // user_dict（自学习）不加载 → "无人深空"等自学习词验证不到。
        DecoderEngine.attach(applicationContext)
        DecoderEngine.init(dir)
        val sb = StringBuilder()
        sb.appendLine("=== Validation start dir=$dir initialized=${DecoderEngine.initialized} ===")

        // ---------- (A) 解码器直驱 ----------
        fun key(ch: Char): KeyEvent {
            val code = when {
                ch in 'a'..'z' -> KeyEvent.KEYCODE_A + (ch - 'a')
                ch in '0'..'9' -> KeyEvent.KEYCODE_0 + (ch - '0')
                ch == ';' -> KeyEvent.KEYCODE_SEMICOLON
                else -> KeyEvent.KEYCODE_UNKNOWN
            }
            return KeyEvent(0, 0, KeyEvent.ACTION_UP, code, 0, 0, 0, 0, KeyEvent.FLAG_SOFT_KEYBOARD)
        }
        fun testDecoder(schema: String, chars: List<Char>, label: String) {
            try {
                DecoderEngine.setMode(schema)
                DecoderEngine.reset()
                for (c in chars) DecoderEngine.onNormalKey(key(c))
                val cands = DecoderEngine.showCandidates.take(8).joinToString { it.text }
                sb.appendLine("[A:$label] mode=${DecoderEngine.mode} comp='${DecoderEngine.showComposition}' cand=${DecoderEngine.showCandidates.size} [$cands]")
            } catch (e: Throwable) {
                sb.appendLine("[A:$label] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
            }
        }
        testDecoder(CustomConstant.SCHEMA_ZH_QWERTY, listOf('n', 'i', 'h', 'a', 'o'), "全拼")
        // 【2026-11-11 PC 修复同步回归】pc 侧近期修复的 5 个典型输入，安卓必须同结果：
        //   nengbun  单个辅音不成音节（4d3a763）——首位不该是「嗯」
        //   shide    精准匹配 + 自学习不改读音（v280）——首位应为「是的」
        //   zhenbucuo 组合词只用常用词（253124f）——不该出现「振怖挫」
        //   yekaishi 整句首位让给词库组合（71a5782）——不该是「叶凯士」
        //   dyifa    整句通道不跳字（b674eab）——不该丢 d
        testDecoder(CustomConstant.SCHEMA_ZH_QWERTY, "nengbun".toList(), "全拼-nengbun")
        testDecoder(CustomConstant.SCHEMA_ZH_QWERTY, "shide".toList(), "全拼-shide")
        testDecoder(CustomConstant.SCHEMA_ZH_QWERTY, "zhenbucuo".toList(), "全拼-zhenbucuo")
        testDecoder(CustomConstant.SCHEMA_ZH_QWERTY, "yekaishi".toList(), "全拼-yekaishi")
        testDecoder(CustomConstant.SCHEMA_ZH_QWERTY, "dyifa".toList(), "全拼-dyifa")
        testDecoder(CustomConstant.SCHEMA_ZH_T9, listOf('6', '4', '4', '2', '6'), "T9")
        testDecoder(CustomConstant.SCHEMA_ZH_T9, listOf('9', '4', '2', '6', '4'), "T9-zhang")
        // 真实键盘派发：九键发送"组字母"键码(m=6,g=4,a=2 ...)，验证 digitOf 组字母->数字映射
        testDecoder(CustomConstant.SCHEMA_ZH_T9, listOf('m', 'g', 'g', 'a', 'm'), "T9-keys")
        // 【无人深空 9873674365664】自学习决定性验证：加载 user_dict 后输入同串，候选必须含"无人深空"
        testDecoder(CustomConstant.SCHEMA_ZH_T9, listOf('9', '8', '7', '3', '6', '7', '4', '3', '6', '5', '6', '6', '4'), "T9-wuren")
        // 【5487 九键 jiu+shi 整词】输入 5487，候选必须含 就是/九十/就使（jiu 段+尾前缀 s 展开），
        // 且 jiu 段单字（就/酒/久/九）不丢失（修复前 words 空、候选只剩尾音节单字）。
        testDecoder(CustomConstant.SCHEMA_ZH_T9, listOf('5', '4', '8', '7'), "T9-5487")
        // 【946463 xing ne】尾段 63 是完整音节，禁止前缀展开成 neng(6364) 拼出没按的键
        // （修复前候选首位是 性能 xing neng）；候选应只含键数一致的词（行么 等）。
        testDecoder(CustomConstant.SCHEMA_ZH_T9, listOf('9', '4', '6', '4', '6', '3'), "T9-xingne")
        // 【分词一致性·2026-11-11】9694432653 = wo zhi dao le。comp 显示的切分与候选首位
        // 必须自洽（首位「我知道了」）。修复前首位是跨切分的「我一个博客」(wo yi ge bo ke)，
        // 音节栏显示一种读音、候选却是另一种拼法的怪句。
        testDecoder(CustomConstant.SCHEMA_ZH_T9, "9694432653".toList(), "T9-wozhidaole")
        // 同一批：946463 = xing me/ne，首位应为与切分一致的「行么」而非「移民鄂」。
        testDecoder(CustomConstant.SCHEMA_ZH_T9, "946463".toList(), "T9-xingme2")
        // 【整句组词·2026-11-11 v282】wo xiang chi fan le 必须解成「我想吃饭了」。
        // 修复前首位是「我相持蛋壳」：旧 Viterbi 给「每个多字词 +1e9」的常数奖励，
        // 等价于"切出最多词"，而 相持(2142)+蛋壳(3522) 是 2 个词，稳稳压过
        // 我想+吃饭+了 的 1 个词。改成统一 token 惩罚后比较的才是真实概率。
        testDecoder(CustomConstant.SCHEMA_ZH_T9, "969426424432653".toList(), "T9-woxiangchifanle")
        // 424242 = ha ha ha：整串精确命中词库「哈哈哈」，切分必须按该词读音拆成
        // 42|42|42。按"最少段数"切成 424|242(hai|cha) 时，候选「哈哈哈」会因读音
        // 与分词不符被 rank_words_by_active 整条滤掉，只剩一个「还」。
        testDecoder(CustomConstant.SCHEMA_ZH_T9, "424242".toList(), "T9-hahaha")
        // 【9694 yo+xi 选哟】复现"选了一个哟后，候选拼音变成 xi h"：模拟点候选「哟」
        // （consume 路径）与选拼音 yo（select 路径）后，再按 4 观察 comp 是否 xi h。
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            for (c in listOf('9', '6', '9', '4')) DecoderEngine.onNormalKey(key(c))
            val compB = DecoderEngine.showComposition
            val candsB = DecoderEngine.showCandidates.take(10).joinToString { it.text }
            val yoIdx = DecoderEngine.showCandidates.indexOfFirst { it.text == "哟" }
            val consumed = if (yoIdx >= 0) DecoderEngine.selectCandidate(yoIdx) != null else false
            val compC = DecoderEngine.showComposition
            val forcedC = DecoderNative.t9GetForced()
            DecoderEngine.onNormalKey(key('4'))
            val compD = DecoderEngine.showComposition
            sb.appendLine("[A:T9-yoxi-consume] compB='$compB' cands=[$candsB] yoIdx=$yoIdx consumed=$consumed compAfter='$compC' forced='$forcedC' press4='$compD'")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-yoxi-consume] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            for (c in listOf('9', '6', '9', '4')) DecoderEngine.onNormalKey(key(c))
            val okSel = DecoderEngine.selectT9SegOption(0, "yo")
            val compS = DecoderEngine.showComposition
            DecoderEngine.onNormalKey(key('4'))
            val compS2 = DecoderEngine.showComposition
            sb.appendLine("[A:T9-yoxi-select] okSel=$okSel compAfter='$compS' press4='$compS2'")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-yoxi-select] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 用户"打 you xi 选哟后变 xi h"：穷举全部输入变体，定位 h 来源。
        for (seq in listOf("9694", "96894", "96944", "968944")) {
            try {
                DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
                DecoderEngine.reset()
                for (c in seq) DecoderEngine.onNormalKey(key(c))
                val compB = DecoderEngine.showComposition
                val candsB = DecoderEngine.showCandidates.take(8).joinToString { it.text }
                val yoIdx = DecoderEngine.showCandidates.indexOfFirst { it.text == "哟" }
                val consumed = if (yoIdx >= 0) DecoderEngine.selectCandidate(yoIdx) != null else false
                val compC = DecoderEngine.showComposition
                val forcedC = DecoderNative.t9GetForced()
                val syllC = DecoderNative.t9SegmentSyllables()
                DecoderEngine.onNormalKey(key('4'))
                val compD = DecoderEngine.showComposition
                sb.appendLine("[A:T9-yoxi-seq$seq] compB='$compB' cands=[$candsB] yoIdx=$yoIdx consumed=$consumed compAfter='$compC' sylls='$syllC' forced='$forcedC' press4='$compD'")
            } catch (e: Throwable) {
                sb.appendLine("[A:T9-yoxi-seq$seq] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
            }
        }
        // 锁 xi 后按 4：唯一可能产生 "xi h" 的路径（decode_t9_forced 锁定重建 944 -> [94]+[4]）。
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            for (c in "9694") DecoderEngine.onNormalKey(key(c))
            DecoderEngine.selectCandidate(DecoderEngine.showCandidates.indexOfFirst { it.text == "哟" })
            DecoderEngine.selectT9SegOption(0, "xi")
            val compLock = DecoderEngine.showComposition
            DecoderEngine.onNormalKey(key('4'))
            val compLock4 = DecoderEngine.showComposition
            sb.appendLine("[A:T9-yoxi-lockxi4] lockXiComp='$compLock' press4='$compLock4'")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-yoxi-lockxi4] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证九键【按段选音 + 候选词跟随拼音重排】：64426 默认 ni hao，
        // 左栏选 mi(段0) -> 组合 mi hao，推进段1；再选 gao(段1) -> 组合 mi gao，
        // 候选词应跟随变到米糕靠前。
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            for (c in listOf('6', '4', '4', '2', '6')) DecoderEngine.onNormalKey(key(c))
            val seg0 = DecoderEngine.t9ActiveSegmentAlts()
            val candBefore = DecoderEngine.showCandidates.take(6).joinToString { it.text }
            val okMi = DecoderEngine.selectT9Syllable(1) // 段0 备选 mi
            val compMi = DecoderEngine.showComposition
            val seg1 = DecoderEngine.t9ActiveSegmentAlts()
            val gaoIdx = seg1.indexOfFirst { it == "gao" }
            val okGao = if (gaoIdx >= 0) DecoderEngine.selectT9Syllable(gaoIdx) else false // 段1 备选 gao
            val compGao = DecoderEngine.showComposition
            val candAfter = DecoderEngine.showCandidates.take(10).joinToString { it.text }
            sb.appendLine("[A:T9-seg] seg0=$seg0 candBefore=[$candBefore] selectMi=$okMi compMi='$compMi' seg1=$seg1 selectGao=$okGao compGao='$compGao' candAfter=[$candAfter]")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-seg] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证九键【逐字组词】：强制 mi|gao 后选单字"米"（首音节），
        // 应只上屏"米"并保留 gao：顶部变 "gao"、候选含 高/稿；再选"高"应清空。
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            for (c in listOf('6', '4', '4', '2', '6')) DecoderEngine.onNormalKey(key(c))
            DecoderEngine.selectT9Syllable(1) // 段0 备选 mi
            val seg1b = DecoderEngine.t9ActiveSegmentAlts()
            val gaoIdx = seg1b.indexOfFirst { it == "gao" }
            if (gaoIdx >= 0) DecoderEngine.selectT9Syllable(gaoIdx)
            val compMG = DecoderEngine.showComposition
            val miIdx = DecoderEngine.showCandidates.indexOfFirst { it.text == "米" }
            val consumed = if (miIdx >= 0) DecoderEngine.selectCandidate(miIdx) != null else false
            val compAfterMi = DecoderEngine.showComposition
            val candsAfterMi = DecoderEngine.showCandidates.take(8).joinToString { it.text }
            val gaoCIdx = DecoderEngine.showCandidates.indexOfFirst { it.text == "高" }
            val committedGao = if (gaoCIdx >= 0) DecoderEngine.selectCandidate(gaoCIdx) != null else false
            val compAfterGao = DecoderEngine.showComposition
            sb.appendLine("[A:T9-compose] compMG='$compMG' miIdx=$miIdx consumed=$consumed compAfterMi='$compAfterMi' candsAfterMi=[$candsAfterMi] gaoCIdx=$gaoCIdx committedGao=$committedGao compAfterGao='$compAfterGao'")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-compose] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证全拼【前缀匹配】：不完整拼音也要出候选（如 n -> 你/您/能/呢；x/zh 等）
        testDecoder(CustomConstant.SCHEMA_ZH_QWERTY, listOf('n'), "全拼-n")
        testDecoder(CustomConstant.SCHEMA_ZH_QWERTY, listOf('x'), "全拼-x")
        testDecoder(CustomConstant.SCHEMA_ZH_QWERTY, listOf('z', 'h'), "全拼-zh")
        testDecoder(CustomConstant.SCHEMA_ZH_QWERTY, listOf('n', 'i', 'h'), "全拼-nih")
        // 验证全拼【u/i/v 英文兜底】：u/i/v 无法作拼音首字母，候选顶部应回显输入字母(英文输入)
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_QWERTY)
            for (ch in listOf('u', 'i', 'v')) {
                DecoderEngine.reset()
                DecoderEngine.onNormalKey(key(ch))
                val top = DecoderEngine.showCandidates.firstOrNull()?.text
                sb.appendLine("[A:全拼-$ch] comp='${DecoderEngine.showComposition}' top='$top' cand=${DecoderEngine.showCandidates.size}")
            }
        } catch (e: Throwable) {
            sb.appendLine("[A:全拼-uiv] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证九键【单键候选跟随默认/选中字母】：按 9(wxyz) 默认候选应为 x 开头；左栏选 y 后应为 y 开头
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            DecoderEngine.onNormalKey(key('9'))
            val seg9 = DecoderEngine.t9ActiveSegmentAlts()
            val comp9 = DecoderEngine.showComposition
            val candBefore = DecoderEngine.showCandidates.take(6).joinToString { it.text }
            val yIdx = seg9.indexOfFirst { it == "y" }
            val okY = if (yIdx >= 0) DecoderEngine.selectT9Syllable(yIdx) else false
            val candAfterY = DecoderEngine.showCandidates.take(6).joinToString { it.text }
            sb.appendLine("[A:T9-key9] seg9=$seg9 comp9='$comp9' candBefore=[$candBefore] yIdx=$yIdx okY=$okY candAfterY=[$candAfterY]")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-key9] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证九键【删除到 ni 后按 4 键继续打】：64426 删到 64(ni)，按 '4'(组字母键码 G) 应保留候选(gao 系列)
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            for (c in listOf('6', '4', '4', '2', '6')) DecoderEngine.onNormalKey(key(c))
            DecoderEngine.onDeleteKey() // 6442
            DecoderEngine.onDeleteKey() // 644
            DecoderEngine.onDeleteKey() // 64 (ni)
            val compBefore = DecoderEngine.showComposition
            val candBefore = DecoderEngine.showCandidates.size
            DecoderEngine.onNormalKey(key('g')) // 九键 key4 -> 组字母 G -> 数字 4
            val compAfter = DecoderEngine.showComposition
            val candAfter = DecoderEngine.showCandidates.size
            sb.appendLine("[A:T9-del4] compBefore='$compBefore' candBefore=$candBefore pressG compAfter='$compAfter' candAfter=$candAfter")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-del4] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证九键【进行中尾音节可见 + 删除不丢失】：
        // 644 后左栏(激活段=进行中段)应显示下一段候选首字母 h/g/i；
        // 6442 后删除 'a' 回到 644，顶部拼音应仍为 'ni'h'(进行中首字母)，左栏仍含 h/g/i(不凭空消失)。
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            for (c in listOf('6', '4', '4')) DecoderEngine.onNormalKey(key(c)) // 644 -> ni + 进行中(4)
            val pendingAlts644 = DecoderEngine.t9ActiveSegmentAlts()
            val comp644 = DecoderEngine.showComposition
            for (c in listOf('2')) DecoderEngine.onNormalKey(key(c))            // 6442 -> ni + ha
            val comp6442 = DecoderEngine.showComposition
            DecoderEngine.onDeleteKey()                                         // 删 a -> 644
            val compAfterDel = DecoderEngine.showComposition
            val pendingAltsAfterDel = DecoderEngine.t9ActiveSegmentAlts()
            sb.appendLine("[A:T9-pending] pending644=$pendingAlts644 comp644='$comp644' comp6442='$comp6442' compAfterDel='$compAfterDel' pendingAfterDel=$pendingAltsAfterDel")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-pending] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证全拼【最大匹配组词】：wozhidaoha 整串非词典词，但仍应最大匹配出 我知道哈
        // （前边 wozhidao 已能匹配 我知道，单独加 ha 即可），不应退化成单字(我只大哦哈)。
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_QWERTY)
            DecoderEngine.reset()
            for (c in listOf('w', 'o', 'z', 'h', 'i', 'd', 'a', 'o', 'h', 'a')) DecoderEngine.onNormalKey(key(c))
            val comp = DecoderEngine.showComposition
            val cands = DecoderEngine.showCandidates.take(8).joinToString { it.text }
            val hasWozhidaoHa = DecoderEngine.showCandidates.any { it.text == "我知道哈" }
            sb.appendLine("[A:全拼-wozhidaoha] comp='$comp' cands=[$cands] hasWozhidaoHa=$hasWozhidaoHa")
        } catch (e: Throwable) {
            sb.appendLine("[A:全拼-wozhidaoha] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证 win 端打字优化已同步到安卓端（共享 ime-core 引擎，全拼路径自动生效）：
        // ① 尾部重复字母 -> 重复字候选（hahahhhhhhhh -> 哈哈哈哈哈哈哈，尾部 h 拼入组字串不丢）
        // ② 纯单声母重复（hhhhhhhhh -> 或或或... 首位字重复）
        // ③ 首字母简拼（wh -> 芜湖/呜呼/文化/维护）
        // ④ 整句关联组词 + 分段选择（wuhuqifei -> 呜呼起飞）
        try {
            fun dumpPinyin(chars: List<Char>, label: String) {
                DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_QWERTY)
                DecoderEngine.reset()
                for (c in chars) DecoderEngine.onNormalKey(key(c))
                val comp = DecoderEngine.showComposition
                val cands = DecoderEngine.showCandidates.take(8).joinToString { it.text }
                sb.appendLine("[A:winopt-$label] comp='$comp' cands=[$cands]")
            }
            dumpPinyin(listOf('h','a','h','a','h','h','h','h','h','h','h','h','h'), "尾重复")
            dumpPinyin(List(8) { 'h' }, "单声母h")
            dumpPinyin(List(5) { 'w' }, "单声母w")
            dumpPinyin(listOf('w','h'), "简拼wh")
            dumpPinyin(listOf('w','u','h','u','q','i','f','e','i'), "整句wuhuqifei")
        } catch (e: Throwable) {
            sb.appendLine("[A:winopt] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证九键【最大匹配组词】：wozhidaoha 的九键数字串 9694432642，候选词应含 我知道哈
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            for (c in listOf('9', '6', '9', '4', '4', '3', '2', '6', '4', '2')) DecoderEngine.onNormalKey(key(c))
            val comp = DecoderEngine.showComposition
            val words = DecoderEngine.showCandidates.take(8).joinToString { it.text }
            val hasWozhidaoHa = DecoderEngine.showCandidates.any { it.text == "我知道哈" }
            sb.appendLine("[A:T9-wozhidaoha] comp='$comp' words=[$words] hasWozhidaoHa=$hasWozhidaoHa")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-wozhidaoha] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证九键【整串词典短语置顶】：9694432653(我知道了) 顶部候选必须是 我知道了，
        // 而非 Viterbi 合成的 我只到了（修"我知道了"显示为"我只到了"的 bug）。
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            for (c in listOf('9', '6', '9', '4', '4', '3', '2', '6', '5', '3')) DecoderEngine.onNormalKey(key(c))
            val top = DecoderEngine.showCandidates.firstOrNull()?.text
            val hasWozhidaoLe = DecoderEngine.showCandidates.any { it.text == "我知道了" }
            sb.appendLine("[A:T9-wozhidao] top='$top' has我知道了=$hasWozhidaoLe")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-wozhidao] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证九键【整句 Viterbi 最优 + 多长度前缀词】：woxiangchifanle 应给出 我想吃饭了
        // （而非 我想吃犯了），且 我想吃/我想/我 作为前缀词可选（供选词后保留剩余续打）。
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            for (c in listOf('9','6','9','4','2','6','4','2','4','4','3','2','6','5','3')) DecoderEngine.onNormalKey(key(c))
            val comp = DecoderEngine.showComposition
            val top = DecoderEngine.showCandidates.firstOrNull()?.text
            val hasWoXiangChiFanLe = DecoderEngine.showCandidates.any { it.text == "我想吃饭了" }
            val hasWoXiangChi = DecoderEngine.showCandidates.any { it.text == "我想吃" }
            val hasWoXiang = DecoderEngine.showCandidates.any { it.text == "我想" }
            sb.appendLine("[A:T9-sentence] comp='$comp' top='$top' has我想吃饭了=$hasWoXiangChiFanLe has我想吃=$hasWoXiangChi has我想=$hasWoXiang")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-sentence] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证九键【选多字词保留剩余，不清空（修最大 bug）】：woxiangchifanle 选"我想吃"
        // 后，应只上屏"我想吃"并保留 饭了 续打（候选含 饭/了，顶部拼音变 fan le）。
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            for (c in listOf('9','6','9','4','2','6','4','2','4','4','3','2','6','5','3')) DecoderEngine.onNormalKey(key(c))
            val wxcIdx = DecoderEngine.showCandidates.indexOfFirst { it.text == "我想吃" }
            val committed = if (wxcIdx >= 0) DecoderEngine.selectCandidate(wxcIdx) else null
            val compAfter = DecoderEngine.showComposition
            val candsAfter = DecoderEngine.showCandidates.take(10).joinToString { it.text }
            val hasFan = DecoderEngine.showCandidates.any { it.text == "饭" }
            val hasLe = DecoderEngine.showCandidates.any { it.text == "了" }
            sb.appendLine("[A:T9-consume] wxcIdx=$wxcIdx committed='$committed' compAfter='$compAfter' candsAfter=[$candsAfter] has饭=$hasFan has了=$hasLe")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-consume] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证九键【u/v/i 英文回显】：单键 8(tuv) 选 v 无拼音 -> 候选顶部应回显 "v"
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            DecoderEngine.onNormalKey(key('8'))
            val seg8 = DecoderEngine.t9ActiveSegmentAlts()
            val vIdx = seg8.indexOfFirst { it == "v" }
            val okV = if (vIdx >= 0) DecoderEngine.selectT9Syllable(vIdx) else false
            val topV = DecoderEngine.showCandidates.firstOrNull()?.text
            sb.appendLine("[A:T9-uvi] seg8=$seg8 vIdx=$vIdx okV=$okV topV='$topV' cand=${DecoderEngine.showCandidates.take(6).joinToString { it.text }}")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-uvi] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证九键【4242 左栏并排展示所有段 + 按段精确选音】：
        // 打 4242(=2 段 42) 后 t9SyllableGroups 应含 2 段(每段备选含 ga/ha)；
        // 逐段选 "ha" -> 顶部拼音变 "ha ha"（证实左栏并排展示 + 按段精确选音可用，能拼 haha/gaga）。
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            for (c in listOf('4', '2', '4', '2')) DecoderEngine.onNormalKey(key(c))
            val groups = DecoderEngine.t9SyllableGroups()
            val segCount = groups.size
            val seg0Alts = groups.getOrNull(0)?.joinToString { it } ?: ""
            val okHa0 = run { val i = groups.getOrNull(0)?.indexOfFirst { it == "ha" } ?: -1; if (i >= 0) DecoderEngine.selectT9SyllableAt(0, i) else false }
            val okHa1 = run { val i = DecoderEngine.t9SyllableGroups().getOrNull(1)?.indexOfFirst { it == "ha" } ?: -1; if (i >= 0) DecoderEngine.selectT9SyllableAt(1, i) else false }
            val compHa = DecoderEngine.showComposition
            sb.appendLine("[A:T9-4242] segCount=$segCount seg0Alts=[$seg0Alts] okHa0=$okHa0 okHa1=$okHa1 compHa='$compHa'")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-4242] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证九键【点"当前音"=确认并推进下一段】：
        // haha(4242) 第一段自动就是 ha，点当前音(altIndex 0)应锁定并推进到第二段。
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            for (c in listOf('4', '2', '4', '2')) DecoderEngine.onNormalKey(key(c))
            val active0Before = DecoderEngine.t9ActiveSegmentIndex()
            val seg0Alts = DecoderEngine.t9ActiveSegmentAlts()
            val okActive0 = seg0Alts.isNotEmpty() && DecoderEngine.selectT9SyllableAt(0, 0)
            val activeAfter = DecoderEngine.t9ActiveSegmentIndex()
            val seg1Alts = DecoderEngine.t9ActiveSegmentAlts()
            val comp = DecoderEngine.showComposition
            sb.appendLine("[A:T9-active0] active0=$active0Before seg0Alts=[$seg0Alts] ok=$okActive0 activeAfter=$activeAfter seg1Alts=[$seg1Alts] comp='$comp'")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-active0] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证九键【细粒度切分回归】：改 split_t9 为"最多段数"后，
        // 单长音节(94264=xiang)只有唯一完整覆盖，应保持单音节(香)；ni hao(64426)仍应给出 你好。
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            for (c in listOf('9', '4', '2', '6', '4')) DecoderEngine.onNormalKey(key(c)) // xiang
            val xiangSeg = DecoderEngine.t9SyllableGroups()
            val xiangTop = DecoderEngine.showCandidates.firstOrNull()?.text
            val xiangComp = DecoderEngine.showComposition
            DecoderEngine.reset()
            for (c in listOf('6', '4', '4', '2', '6')) DecoderEngine.onNormalKey(key(c)) // ni hao
            val nihaoSeg = DecoderEngine.t9SyllableGroups()
            val nihaoTop = DecoderEngine.showCandidates.firstOrNull()?.text
            val nihaoComp = DecoderEngine.showComposition
            sb.appendLine("[A:T9-segmode] xiangSeg=$xiangSeg xiangTop='$xiangTop' xiangComp='$xiangComp' | nihaoSeg=$nihaoSeg nihaoTop='$nihaoTop' nihaoComp='$nihaoComp'")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-segmode] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证九键【逐段额外读音：短音/单字母 + 整串重切分】：
        // 打 424242(=hai cha) 后 seg0("424") 的 seg_extra 应含短音 (ha,2) 与单字母；
        // 点短音 "ha" -> 整串重切成 42|42|42 -> 顶部候选变"哈哈哈"、拼音串 "ha ha ha"。
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            for (c in listOf('4', '2', '4', '2', '4', '2')) DecoderEngine.onNormalKey(key(c))
            val groups = DecoderEngine.t9SyllableGroups()
            val extras = DecoderEngine.t9SegExtra()
            val seg0Extra = extras.getOrNull(0)?.joinToString { (s, l) -> "$s:$l" } ?: ""
            val hasHaShort = extras.getOrNull(0)?.any { it.first == "ha" && it.second == 2 } == true
            val hasLetter = extras.getOrNull(0)?.any { it.second == 1 } == true
            val okReseg = if (hasHaShort) DecoderEngine.selectT9SegOption(0, "ha") else false
            val segAfter = DecoderEngine.t9SyllableGroups().map { it.firstOrNull() ?: "" }.joinToString { it }
            val topAfter = DecoderEngine.showCandidates.firstOrNull()?.text
            val compAfter = DecoderEngine.showComposition
            sb.appendLine("[A:T9-segextra] segCount=${groups.size} seg0Extra=[$seg0Extra] hasHaShort=$hasHaShort hasLetter=$hasLetter okReseg=$okReseg segAfter=[$segAfter] topAfter='$topAfter' compAfter='$compAfter'")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-segextra] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证九键【左栏拼音候选排序】：94264 默认 xiang，段备选长度混杂。
        // 排序规则（与 T9TextContainer 一致）：字母数从多到少；同长度保持 native
        // 词频序（stable）——即 sorted 中同长度的相对顺序 = alts 中的相对顺序。
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            for (c in listOf('9', '4', '2', '6', '4')) DecoderEngine.onNormalKey(key(c))
            val alts = DecoderEngine.t9ActiveSegmentAlts()
            val sorted = alts.sortedWith(compareByDescending<String> { it.length })
            var okOrder = true
            for (i in 1 until sorted.size) {
                if (sorted[i - 1].length < sorted[i].length) { okOrder = false; break }
            }
            var okStable = true
            for (i in 0 until sorted.size) {
                for (j in i + 1 until sorted.size) {
                    if (sorted[i].length == sorted[j].length) {
                        if (alts.indexOf(sorted[i]) > alts.indexOf(sorted[j])) okStable = false
                    }
                }
            }
            val hasXiang = alts.contains("xiang")
            val hasZhang = alts.contains("zhang")
            sb.appendLine("[A:T9-sort] alts=[${alts.joinToString()}] sorted=[${sorted.joinToString()}] okOrder=$okOrder okStable=$okStable hasXiang=$hasXiang hasZhang=$hasZhang")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-sort] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        // 验证九键【退格删空后不残留、空位置退格不越界删字】：
        // 64426 全删后 comp/cand 必须为空；空位置再按多次退格应保持空（不崩溃、不删已上屏文字）；
        // 重新输入相同数字串候选须与首次一致（native 会话已同步清空，无错位）。
        try {
            DecoderEngine.setMode(CustomConstant.SCHEMA_ZH_T9)
            DecoderEngine.reset()
            for (c in listOf('6', '4', '4', '2', '6')) DecoderEngine.onNormalKey(key(c))
            val compFirst = DecoderEngine.showComposition
            val candFirst = DecoderEngine.showCandidates.take(6).joinToString { it.text }
            for (i in 0 until 5) DecoderEngine.onDeleteKey() // 全删
            val compEmpty = DecoderEngine.showComposition
            val candEmpty = DecoderEngine.showCandidates.size
            DecoderEngine.onDeleteKey(); DecoderEngine.onDeleteKey() // 空位置再按退格
            val compAfterExtra = DecoderEngine.showComposition
            val candAfterExtra = DecoderEngine.showCandidates.size
            for (c in listOf('6', '4', '4', '2', '6')) DecoderEngine.onNormalKey(key(c)) // 重输相同串
            val compRe = DecoderEngine.showComposition
            val candRe = DecoderEngine.showCandidates.take(6).joinToString { it.text }
            sb.appendLine("[A:T9-backspace] compFirst='$compFirst' candFirst=[$candFirst] compEmpty='$compEmpty' candEmpty=$candEmpty extraDel compAfterExtra='$compAfterExtra' candAfterExtra=$candAfterExtra compRe='$compRe' candRe=[$candRe]")
        } catch (e: Throwable) {
            sb.appendLine("[A:T9-backspace] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
        }
        testDecoder(CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + "flypy", listOf('n', 'i', 'h', 'c'), "双拼flypy")
        testDecoder(CustomConstant.SCHEMA_ZH_STROKE, listOf('h', 's', 'p', 'n', 'z'), "笔画")
        testDecoder(CustomConstant.SCHEMA_EN, listOf('h', 'e', 'l', 'l', 'o'), "英文")

        // ---------- (B) 真实键盘路径（processKeyUp -> processInput -> 候选栏）----------
        val kmClass: Class<*>? = tryOrNull { Class.forName("com.dadashurufa.ime.shell.keyboard.KeyboardManager") } as? Class<*>
        val kmInstance: Any? = tryOrNull { kmClass?.getField("instance")?.get(null) }
        val inputView: Any? = try {
            val f = kmInstance?.javaClass?.getDeclaredField("mInputView")
            f?.isAccessible = true
            f?.get(kmInstance)
        } catch (_: Throwable) { null }
        val processKeyUp: Method? = try {
            inputView?.javaClass?.getDeclaredMethod("processKeyUp", KeyEvent::class.java)
        } catch (_: Throwable) { null }
        val imsClass: Class<*>? = tryOrNull { Class.forName("com.dadashurufa.ime.shell.manager.InputModeSwitcher") } as? Class<*>
        val imsInstance: Any? = tryOrNull { imsClass?.getField("INSTANCE")?.get(null) }
        val imsModeField: Field? = tryOrNull { imsClass?.getDeclaredField("mInputMode") } as? Field

        if (inputView != null && processKeyUp != null && imsModeField != null && imsInstance != null) {
            processKeyUp.isAccessible = true
            imsModeField.isAccessible = true
            val metaCaps = KeyEvent.META_CAPS_LOCK_ON
            fun keyEv(ch: Char, caps: Boolean): KeyEvent {
                val code = when {
                    ch in 'a'..'z' -> KeyEvent.KEYCODE_A + (ch - 'a')
                    ch in '0'..'9' -> KeyEvent.KEYCODE_0 + (ch - '0')
                    else -> KeyEvent.KEYCODE_UNKNOWN
                }
                return KeyEvent(0, 0, KeyEvent.ACTION_UP, code, 0, if (caps) metaCaps else 0, 0, 0, KeyEvent.FLAG_SOFT_KEYBOARD)
            }
            fun testReal(schema: String, modeBits: Int, caps: Boolean, chars: List<Char>, label: String) {
                try {
                    imsModeField.set(imsInstance, modeBits)
                    Kernel.initImeSchema(schema)
                    DecodingInfo.reset()
                    val perKey = mutableListOf<String>()
                    for (c in chars) {
                        processKeyUp.invoke(inputView, keyEv(c, caps))
                        val live = DecodingInfo.candidatesLiveData.value
                        perKey.add("${c}->${live?.size ?: 0}")
                    }
                    val live = DecodingInfo.candidatesLiveData.value
                    val cands = live?.take(8)?.joinToString { it.text } ?: ""
                    sb.appendLine("[B:$label] liveCand=${live?.size ?: 0} perKey=[${perKey.joinToString()}] first='${live?.firstOrNull()?.text}'")
                } catch (e: Throwable) {
                    sb.appendLine("[B:$label] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
                }
            }
            val CN = 0x0010
            val EN = 0x0020
            val QWERTY_PINYIN = 0x1000
            val T9 = 0x2000
            val STROKE = 0x7000
            val ABC = 0x4000
            testReal(CustomConstant.SCHEMA_ZH_QWERTY, QWERTY_PINYIN or CN, false, listOf('n', 'i', 'h', 'a', 'o'), "全拼")
            testReal(CustomConstant.SCHEMA_ZH_T9, T9 or CN, true, listOf('6', '4', '4', '2', '6'), "T9")
            testReal(CustomConstant.SCHEMA_ZH_T9, T9 or CN, true, listOf('m', 'g', 'g', 'a', 'm'), "T9-keys")
            testReal(CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + "flypy", QWERTY_PINYIN or CN, false, listOf('n', 'i', 'h', 'c'), "双拼flypy")
            testReal(CustomConstant.SCHEMA_ZH_STROKE, STROKE or CN, true, listOf('h', 's', 'p', 'n', 'z'), "笔画")
            testReal(CustomConstant.SCHEMA_EN, ABC or EN, false, listOf('h', 'e', 'l', 'l', 'o'), "英文")
        } else {
            sb.appendLine("[B] InputView 不可用，降级为 DecodingInfo 管线直驱")
            fun testPipe(schema: String, chars: List<Char>, label: String) {
                try {
                    Kernel.initImeSchema(schema)
                    DecodingInfo.reset()
                    for (c in chars) DecodingInfo.inputAction(key(c))
                    DecodingInfo.updateDecodingCandidate()
                    val live = DecodingInfo.candidatesLiveData.value
                    val cands = live?.take(8)?.joinToString { it.text } ?: ""
                    sb.appendLine("[Bpipe:$label] liveCand=${live?.size ?: 0} first='${live?.firstOrNull()?.text}' [$cands]")
                } catch (e: Throwable) {
                    sb.appendLine("[Bpipe:$label] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
                }
            }
            testPipe(CustomConstant.SCHEMA_ZH_QWERTY, listOf('n', 'i', 'h', 'a', 'o'), "全拼")
            testPipe(CustomConstant.SCHEMA_ZH_T9, listOf('6', '4'), "T9")
            testPipe(CustomConstant.SCHEMA_ZH_T9, listOf('9', '4', '2', '6', '4'), "T9-zhang")
            testPipe(CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + "flypy", listOf('n', 'i', 'h', 'c'), "双拼flypy")
            testPipe(CustomConstant.SCHEMA_ZH_STROKE, listOf('h', 's', 'p', 'n', 'z'), "笔画")
            testPipe(CustomConstant.SCHEMA_EN, listOf('h', 'e', 'l', 'l', 'o'), "英文")
        }

        sb.appendLine("=== Validation end ===")
        android.util.Log.i("DecoderVal", sb.toString())
    }

    private fun tryOrNull(block: () -> Any?): Any? = try { block() } catch (_: Throwable) { null }
}
