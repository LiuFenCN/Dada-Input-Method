package com.dadashurufa.ime.engine.core

import android.view.KeyEvent
import com.dadashurufa.ime.engine.DecoderEngine

object Kernel {

    // 当前激活的 schema（自研解码器覆盖全部键盘：T9 / 全拼 / 笔画 / 英文 / 全部双拼变体）
    private var activeSchema: String = ""

    /**
     * 自研解码器（Rust）现已覆盖全部键盘输入，Rime 已彻底移除。
     * 手写(handwriting)由独立的 libhandwriting 原生库处理，不经过 Kernel 路由。
     */
    private fun usingDecoder(): Boolean = true

    val isInSyllableEdit: Boolean
        get() = DecoderEngine.isInSyllableEdit

    fun commitEditPhrase(): String? = DecoderEngine.commitEditPhrase()

    fun initImeSchema(schema: String) {
        android.util.Log.i("Decoder", "Kernel.initImeSchema: schema=$schema")
        activeSchema = schema
        DecoderEngine.setMode(schema)
    }

    fun getCurrentRimeSchema(): String = activeSchema

    /** 重新读取并应用辅助码方案（设置页切换后调用）。 */
    fun refreshAuxScheme() {
        DecoderEngine.refreshAuxScheme()
    }

    fun inputKeyCode(event: KeyEvent) {
        DecoderEngine.onNormalKey(event)
    }

    val isFinish: Boolean
        get() = DecoderEngine.isFinish()

    /** 是否处于"上屏后常用语联想"状态（`displayCandidates` 返回的是联想候选而非解码候选）。 */
    val isAssociating: Boolean
        get() = DecoderEngine.isAssociating

    val candidates: List<CandidateListItem>
        get() = DecoderEngine.displayCandidates

    val nextPageCandidates: Array<CandidateListItem>
        get() = DecoderEngine.getNextPageCandidates()

    val prefixs: Array<String>
        get() = DecoderEngine.getPrefixs()

    fun selectPrefix(index: Int): String? = DecoderEngine.selectPinyin(index)

    fun getWordSelectedWord(index: Int) {
        DecoderEngine.selectCandidate(index)
    }

    val wordsShowPinyin: String
        get() = DecoderEngine.showComposition

    /** 九键分段拼音（左侧栏显示，每段 active 拼音） */
    val t9Syllables: Array<String>
        get() = DecoderEngine.t9ActiveSegmentAlts().toTypedArray()

    /** 九键所有分段拼音：按段分组的全部备选（含进行中尾音节段），供左栏并排展示 */
    val t9SyllableGroups: List<List<String>>
        get() = DecoderEngine.t9SyllableGroups()

    /** 九键【逐段额外可选读音】(短音+单字母，含覆盖键数)，供左栏按段渲染与点击重切分 */
    val t9SegExtra: List<List<Pair<String, Int>>>
        get() = DecoderEngine.t9SegExtra()

    /** 九键当前正在选择的段索引（左栏一次只显示这一段的匹配，选完自动推进下一段） */
    val t9ActiveSegmentIndex: Int
        get() = DecoderEngine.t9ActiveSegmentIndex()

    /** 九键当前段的备选拼音（active 排首） */
    val t9ActiveSegmentAlts: List<String>
        get() = DecoderEngine.t9ActiveSegmentAlts()

    /** 九键当前段的额外读音（短音+单字母） */
    val t9ActiveSegExtra: List<Pair<String, Int>>
        get() = DecoderEngine.t9ActiveSegExtra()

    val commitText: String
        get() = DecoderEngine.preCommitText

    fun deleteAction() {
        DecoderEngine.onDeleteKey()
    }

    fun reset() {
        DecoderEngine.reset()
    }

    fun resetIme() {
        DecoderEngine.reset()
    }

    fun getAssociateWord(words: String) {
        DecoderEngine.predictAssociationWords(words)
    }

    /** 繁体(traditionalization) / emoji 等选项原由 Rime 提供，自研解码器暂不支持，留空。 */
    fun nativeUpdateImeOption() {
    }

    fun setCharCase(charCase: Int) {
        DecoderEngine.setCharCase(charCase)
    }
}
