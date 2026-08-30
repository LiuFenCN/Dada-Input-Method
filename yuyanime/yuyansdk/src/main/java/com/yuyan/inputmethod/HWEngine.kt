package com.yuyan.inputmethod

import com.yuyan.imemodule.application.Launcher
import com.yuyan.imemodule.callback.IHandWritingCallBack
import com.yuyan.imemodule.libs.pinyin4j.PinyinHelper
import com.yuyan.imemodule.libs.pinyin4j.format.HanyuPinyinCaseType
import com.yuyan.imemodule.libs.pinyin4j.format.HanyuPinyinOutputFormat
import com.yuyan.imemodule.libs.pinyin4j.format.HanyuPinyinToneType
import com.yuyan.imemodule.libs.pinyin4j.format.HanyuPinyinVCharType
import com.yuyan.inputmethod.core.CandidateListItem
import com.yuyan.inputmethod.core.HandWriting

object HWEngine {
    private var mHanyuPinyinOutputFormat: HanyuPinyinOutputFormat

    private var inited = false

    /**
     * 惰性初始化：object 的 init 块只跑一次，之前一旦失败（如 license 校验没过、
     * 资源还没解压完）就永远是死的，手写全程零输出。改为每次识别前按需重试。
     */
    private fun ensureInit(): Boolean {
        if (inited) return true
        val ok = runCatching { HandWriting.init(Launcher.instance.context) }.onFailure {
            android.util.Log.e("HWEngine", "HandWriting.init failed", it)
        }.getOrDefault(false)
        android.util.Log.i("HWEngine", "HandWriting.init -> $ok dir=${Launcher.instance.context.getExternalFilesDir("hw")}")
        if (ok) {
            runCatching { HandWriting.setProperties() }.onFailure { android.util.Log.e("HWEngine", "setProperties failed", it) }
            runCatching { HandWriting.selectInputMode(5) }.onFailure { android.util.Log.e("HWEngine", "selectInputMode failed", it) }
            inited = true
        }
        return ok
    }

    init {
        ensureInit()
        mHanyuPinyinOutputFormat = HanyuPinyinOutputFormat()
        mHanyuPinyinOutputFormat.caseType = HanyuPinyinCaseType.LOWERCASE
        mHanyuPinyinOutputFormat.toneType = HanyuPinyinToneType.WITH_TONE_MARK
        mHanyuPinyinOutputFormat.vCharType = HanyuPinyinVCharType.WITH_U_UNICODE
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
            recogResultItems.add(
                CandidateListItem(
                    PinyinHelper.toHanYuPinyin(candidate, mHanyuPinyinOutputFormat, "'").ifEmpty { candidate }, candidate
                )
            )
        }
        recogResult.onSucess(recogResultItems.toTypedArray())
    }
}