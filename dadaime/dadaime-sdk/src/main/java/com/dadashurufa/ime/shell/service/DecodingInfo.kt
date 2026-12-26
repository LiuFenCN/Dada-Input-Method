package com.dadashurufa.ime.shell.service

import android.view.KeyEvent
import androidx.lifecycle.MutableLiveData
import com.dadashurufa.ime.engine.core.CandidateListItem
import com.dadashurufa.ime.engine.core.Kernel
import com.dadashurufa.ime.shell.manager.InputModeSwitcher

/**
 * 词库解码操作对象
 */
object DecodingInfo {

    var activeCandidate = 0  //当前显示候选词位置
    var activeCandidateBar = 0  //当前显示候选词位置
    // 候选词列表
    val candidatesLiveData = MutableLiveData<List<CandidateListItem>>()
    // 是否是联想词
    var isAssociate = false

    /**
     * 重置
     */
    fun reset() {
        isAssociate = false
        activeCandidate = 0
        activeCandidateBar = 0
        candidatesLiveData.value = emptyList()
        Kernel.reset()
    }

    val isCandidatesEmpty: Boolean
        // 候选词列表是否为空
        get() = candidatesLiveData.value.isNullOrEmpty()

    val candidateSize: Int
        // 候选词列表是否为空
        get() = if(isCandidatesEmpty) 0 else candidatesLiveData.value!!.size


    val candidates: List<CandidateListItem>
        // 候选词列表是否为空
        get() = candidatesLiveData.value?:emptyList()

    // 增加拼写字符
    fun inputAction(event: KeyEvent) {
        activeCandidate = 0
        activeCandidateBar = 0
        Kernel.inputKeyCode(event)
        isAssociate = false
    }

    /**
     * 选择拼音
     * @param position 选择的position
     * @return RIME 在选拼音过程中提交的文本（无则为 null）
     */
    fun selectPrefix(position: Int): String? {
        activeCandidate = 0
        activeCandidateBar = 0
        return Kernel.selectPrefix(position)
    }

    val prefixs: Array<String>  //获取拼音组合
        get() = Kernel.prefixs

    /**
     * 删除
     */
    fun deleteAction() {
        activeCandidate = 0
        activeCandidateBar = 0
        if(!isEngineFinish)Kernel.deleteAction()
        else reset()
    }


    val isEngineFinish: Boolean
        get() = Kernel.isFinish

    val composingStrForDisplay: String   //获取显示的拼音字符串/
        get() = Kernel.wordsShowPinyin

    val composingStrForCommit: String   // 获取输入的拼音字符串
        get() = if (InputModeSwitcher.isChineseT9 && !isCandidatesEmpty) candidates[0].text
                else Kernel.wordsShowPinyin.replace("'", "").ifEmpty { getCandidate(0)?.text?:""}

    /** 九键分段拼音（左侧栏显示） */
    val t9Syllables: Array<String>
        get() = Kernel.t9Syllables

    /** 九键所有分段拼音（按段分组），左栏并排展示全部拼音组合 */
    val t9SyllableGroups: List<List<String>>
        get() = Kernel.t9SyllableGroups

    /** 九键【逐段额外可选读音】(短音+单字母，含覆盖键数)，左栏按段渲染与点击重切分 */
    val t9SegExtra: List<List<Pair<String, Int>>>
        get() = Kernel.t9SegExtra

    /** 九键当前正在选择的段索引（左栏一次只显示这一段的匹配，选完自动推进下一段） */
    val t9ActiveSegmentIndex: Int
        get() = Kernel.t9ActiveSegmentIndex

    /** 九键当前段的备选拼音（active 排首） */
    val t9ActiveSegmentAlts: List<String>
        get() = Kernel.t9ActiveSegmentAlts

    /** 九键当前段的额外读音（短音+单字母） */
    val t9ActiveSegExtra: List<Pair<String, Int>>
        get() = Kernel.t9ActiveSegExtra

    val nextPageCandidates: Int   // 获取下一页的候选词
        get() {
            // 密码保险箱模式：滚动/翻页 = 保险箱翻页（重新渲染当前页）
            if (com.dadashurufa.ime.engine.DecoderEngine.isVaultActive()) {
                com.dadashurufa.ime.engine.DecoderEngine.vaultPageTurn(1)
                candidatesLiveData.value = Kernel.candidates
                return 0
            }
            val cands = Kernel.nextPageCandidates
            if (cands.isNotEmpty()) {
                candidatesLiveData.postValue(candidatesLiveData.value?.plus(cands))
                return cands.size
            }
            return 0
        }

    /**
     * 选择一个候选词，且重新获取候选词列表
     */
    fun chooseDecodingCandidate(candId: Int): String {
        activeCandidate = 0
        activeCandidateBar = 0
        var candidate: String
        // 【上屏后候选消失】修复：必须**先选中、再读联想状态**。
        // `selectCandidate` 整词上屏时内部会调用 refreshAssociation() 生成联想候选；
        // 若在选择【之前】读 isAssociate，首次上屏时它恒为 false（此时还没有联想），
        // 于是 chooseAndUpdate 里 `if (isCandidatesEmpty || isAssociate)` 判不到联想态，
        // 就不会调用 switchKeyboard() / showCandidatesView() —— 联想数据算出来了，
        // 但候选窗不切到候选视图，用户看到的就是"上屏后候选没了"。
        if (candId >= 0) Kernel.getWordSelectedWord(candId)
        isAssociate = Kernel.isAssociating
        if(!isEngineFinish || isAssociate) { // Rime和联想
            val newCandidates = Kernel.candidates
            candidate = if (newCandidates.isNotEmpty()) Kernel.commitText
            else if (candId in 0..<candidateSize) Kernel.commitText.ifEmpty { candidatesLiveData.value!![candId].text }
            else ""
            candidatesLiveData.value = newCandidates
        } else {  // 手写
            candidate = if (candId in 0..<candidateSize) candidatesLiveData.value!![candId].text  else ""
            reset()
        }
        return candidate
    }

    /**
     * 对输入的拼音进行查询。
     */
    fun updateDecodingCandidate() {
        activeCandidate = 0
        activeCandidateBar = 0
        // 【常用语=联想】标签同步：联想态下空格键不再用于"选中候选"，而是直接上屏空格
        // （见 `CandidateView` 对 `isAssociate` 的多处判断）。
        isAssociate = Kernel.isAssociating
        candidatesLiveData.value = Kernel.candidates
    }

    /**
     * 获得指定的候选词
     */
    fun getCandidate(candId: Int): CandidateListItem? {
        return candidatesLiveData.value?.getOrNull(candId)
    }

    // 更新候选词
    fun cacheCandidates(words: Array<CandidateListItem>, associate: Boolean = false) {
        isAssociate = associate
        activeCandidate = 0
        activeCandidateBar = 0
        candidatesLiveData.value = words.asList()
    }

    /**
     * 根据输入的字符查询候选词
     */
    fun getAssociateWord(words: String) {
        isAssociate = true
        Kernel.getAssociateWord(words)
    }
}