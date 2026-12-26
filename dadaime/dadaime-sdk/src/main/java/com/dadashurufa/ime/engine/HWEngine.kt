package com.dadashurufa.ime.engine

import com.dadashurufa.ime.DecoderNative
import com.dadashurufa.ime.shell.application.Launcher
import com.dadashurufa.ime.shell.callback.IHandWritingCallBack
import com.dadashurufa.ime.engine.core.CandidateListItem
import com.dadashurufa.ime.engine.core.HandWriting

object HWEngine {

    private var inited = false

    /**
     * 惰性初始化。原搜狗实现会因为 license 校验失败而永久死掉（object 的 init 只跑一次），
     * 所以这里保留了"每次识别前按需重试"的写法；自研实现 `HandWriting.init` 恒成功，
     * 只是模板在后台线程构建，未就绪时返回空候选。
     */
    private fun ensureInit(): Boolean {
        if (inited) return true
        val ok = runCatching { HandWriting.init(Launcher.instance.context) }.onFailure {
            android.util.Log.e("HWEngine", "HandWriting.init failed", it)
        }.getOrDefault(false)
        android.util.Log.i("HWEngine", "HandWriting.init(自研) -> $ok")
        if (ok) {
            runCatching { HandWriting.setProperties() }.onFailure { android.util.Log.e("HWEngine", "setProperties failed", it) }
            runCatching { HandWriting.selectInputMode(5) }.onFailure { android.util.Log.e("HWEngine", "selectInputMode failed", it) }
            inited = true
        }
        return ok
    }

    init {
        ensureInit()
    }

    fun recognitionData(strokes: MutableList<Short?>, recogResult: IHandWritingCallBack){
        if (!ensureInit()) {
            android.util.Log.e("HWEngine", "recognitionData skipped: engine not initialized")
            recogResult.onSucess(emptyArray())
            return
        }
        HandWriting.reset()
        val strokesData = strokes.toMutableList()
        val intArray = strokesData.filterNotNull().map { it.toInt() }.toIntArray()
        if (intArray.isEmpty()) { android.util.Log.w("HWEngine", "recognitionData: empty strokes"); return }
        val inOk = runCatching { HandWriting.inputHWPoints(intArray) }.getOrDefault(false)
        android.util.Log.d("HWEngine", "recognitionData points=${intArray.size} inputHWPoints=$inOk")
        val candidatesPyComposition = HandWriting.getCandidatesPyComposition()
        if (candidatesPyComposition.isNullOrEmpty()) {
            android.util.Log.w("HWEngine", "recognitionData: candidates null/empty")
            recogResult.onSucess(emptyArray())
            return
        }
        val candidates = candidatesPyComposition[0]
        if (candidates.isNullOrEmpty()) {
            recogResult.onSucess(emptyArray())
            return
        }
        val recogResultItems = ArrayList<CandidateListItem>()
        for (candidate in candidates) {
            if (candidate == null) continue
            // 【去掉声调注音】手写候选**不需要**拼音注释。
            // 上游在候选下方显示带声调拼音（`PinyinHelper.toHanYuPinyin(..., WITH_TONE_MARK)`），
            // 但注音的意义只在于区分**同音字**——那是拼音键盘的场景；手写候选是"识别出的不同字"，
            // 显示 `biàn`/`pián` 只是噪声。故注释位留空。
            recogResultItems.add(CandidateListItem("", candidate))
        }
        recogResult.onSucess(recogResultItems.toTypedArray())
    }
}