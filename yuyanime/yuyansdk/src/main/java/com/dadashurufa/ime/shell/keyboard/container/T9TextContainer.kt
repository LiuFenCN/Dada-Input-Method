package com.dadashurufa.ime.shell.keyboard.container

import android.annotation.SuppressLint
import android.content.Context
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.LinearLayout
import androidx.core.view.setPadding
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.adapter.PrefixAdapter
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.database.DataBaseKT
import com.dadashurufa.ime.shell.database.entry.SideSymbol
import com.dadashurufa.ime.shell.entity.keyboard.SoftKey
import com.dadashurufa.ime.shell.manager.InputModeSwitcher
import com.dadashurufa.ime.shell.service.DecodingInfo
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton
import com.dadashurufa.ime.shell.utils.AppUtil
import com.dadashurufa.ime.shell.utils.DevicesUtils
import com.dadashurufa.ime.shell.utils.KeyboardLoaderUtil.Companion.instance
import com.dadashurufa.ime.shell.keyboard.InputView
import com.dadashurufa.ime.shell.keyboard.TextKeyboard
import com.dadashurufa.ime.shell.keyboard.HandwritingKeyboard
import com.dadashurufa.ime.shell.libs.recyclerview.SwipeRecyclerView
import splitties.dimensions.dp
import splitties.views.dsl.core.margin

/** 九键左侧栏可点击项 */
private sealed class T9ClickTarget {
    /**
     * 某段的同长度备选拼音（含当前生效音 alts[0]）：点中锁定该段并推进到下一段。
     *
     * ⚠️ 携带的是【拼音文本】而不是【备选下标】：左栏只在候选非空那一键才刷新，
     * 引擎段数/备选序列一旦先变了（空候选键、native 重切分），旧下标就会打到新序列的
     * 另一个读音上 —— 用户症状"左边分词我点的和显示选的不一致"就是这么来的。
     * 按文本在当前序列里重新定位，找不到就什么都不做，绝不猜。
     */
    data class Segment(val segment: Int, val pinyin: String) : T9ClickTarget()
    /** 某段的额外读音（短音/单字母，如 424242 的 "424" 段点 "ha"）：整串按该读音重切分 */
    data class SegOpt(val segment: Int, val pinyin: String) : T9ClickTarget()
}

/**
 * 九宫格键盘容器
 *
 * 包含输入键盘键盘[TextKeyboard]及拼音选择界面两层。
 *
 * 其中：
 *  输入键盘占据全部空间，左上角由拼音选择栏占位按键[InputModeSwitcher.USER_KEYCODE_LEFT_SYMBOL]站位。
 *
 *  拼音选择栏（无拼音时显示中文符号）位于键盘左上角，拼音选择栏占位按键正上方。
 */
@SuppressLint("ViewConstructor")
open class T9TextContainer(context: Context?, inputView: InputView, skbValue: Int = 0) : InputBaseContainer(context, inputView) {
    private var mSkbValue: Int = 0
    private val mSideSymbolsPinyin:List<SideSymbol>
    // 九键左侧拼音栏：复用同一个 Adapter，避免每次按键/退格 setAdapter(null)+新建导致整栏回收重绘
    private var mPrefixAdapter: PrefixAdapter? = null
    private var mPrefixAttached: Boolean = false
    private var mLastPrefixItems: Array<String>? = null
    private var mLastPrefixPinyin: Boolean? = null
    private var mPrefixClickTargets: Array<T9ClickTarget> = emptyArray()
    private var mPrefixIsPinyin: Boolean = false
    // 键盘、候选词界面上符号(T9左侧、手写右侧)、候选拼音ListView
    private val mRVLeftPrefix : SwipeRecyclerView = inflate(getContext(), R.layout.sdk_view_rv_prefix, null) as SwipeRecyclerView
    private val mLlAddSymbol : LinearLayout = LinearLayout(context).apply{
        layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT).apply { margin = (dp(20)) }
        gravity = Gravity.CENTER
    }

    init {
        mSkbValue = skbValue
        val ivAddSymbol = ImageView(context).apply {
            setPadding(dp(5))
            setImageResource(R.drawable.ic_menu_setting)
            drawable.setTint(ThemeManager.activeTheme.keyTextColor)
        }
        ivAddSymbol.setOnClickListener { _:View ->
            val arguments = Bundle()
            arguments.putInt("type", if(skbValue == InputModeSwitcher.MASK_SKB_LAYOUT_NUMBER) 1 else 0)
            AppUtil.launchSettingsToPrefix(context!!, arguments)
        }
        mLlAddSymbol.addView(ivAddSymbol)
        mSideSymbolsPinyin =  if(skbValue == InputModeSwitcher.MASK_SKB_LAYOUT_NUMBER) DataBaseKT.instance.sideSymbolDao().getAllSideSymbolNumber()
                else DataBaseKT.instance.sideSymbolDao().getAllSideSymbolPinyin()
    }

    /**
     * 更新软键盘布局
     */
    override fun updateSkbLayout() {
        if (null == mMajorView) {
            mMajorView = HandwritingKeyboard(context)
            val params = LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT)
            addView(mMajorView, params)
            mMajorView!!.setResponseKeyEvent(inputView)
        }
        val softKeyboard = instance.getSoftKeyboard(mSkbValue)
        mMajorView!!.setSoftKeyboard(softKeyboard)
        updateKeyboardView()
        mMajorView!!.invalidate()
    }

    // 更新键盘上侧边符号列表
    private fun updateKeyboardView() {
        val softKeyboard = mMajorView!!.getSoftKeyboard()
        val softKeySymbolHolder = softKeyboard.getKeyByCode(InputModeSwitcher.USER_KEYCODE_LEFT_SYMBOL) ?: return
        val prefixLayoutParams = LayoutParams(softKeySymbolHolder.width(), LayoutParams.MATCH_PARENT)
        prefixLayoutParams.setMargins(
            softKeyboard.keyXMargin,
            softKeySymbolHolder.mTop + softKeyboard.keyYMargin,
            softKeyboard.keyXMargin,
            EnvironmentSingleton.instance.skbHeight - softKeySymbolHolder.mBottom + softKeyboard.keyYMargin
        )
        val prefixLayoutManager = LinearLayoutManager(context, LinearLayoutManager.VERTICAL, false)
        mRVLeftPrefix.setLayoutManager(prefixLayoutManager)
        if (mRVLeftPrefix.parent != null) {
            val parent = mRVLeftPrefix.parent as ViewGroup
            parent.removeView(mRVLeftPrefix)
        }
        addView(mRVLeftPrefix, prefixLayoutParams)
        updateSymbolListView()
    }

    //更新符号显示,九宫格左侧符号栏
    fun updateSymbolListView() {
        // 九键左侧栏：按【当前分词】【逐个选】——一次只显示当前正在选择的那一段的匹配，
        // 选完一个自动推进到下一段（用户要求，不要一次性把所有段都列出来）。
        // 段头为本段当前生效拼音，不用"段N"数字标签。
        // 左栏【只显拼音】，绝不再回退显示候选词（修"选部分候选词后左栏变词"的 bug）。
        // 空闲（无输入 / 无拼音可选）时显示侧边中文符号。
        val hasSyll = DecodingInfo.t9ActiveSegmentAlts.isNotEmpty()
        val items: Array<String>
        val clickTargets: Array<T9ClickTarget>
        val isPinyin = hasSyll
        if (hasSyll) {
            // 每段显示 = 当前生效拼音(可点=确认此音并推进下一段) + 同长度备选 + 额外读音(短音+单字母)。
            // 例：4242（切成 [42][42]）左栏先只显示第一段：ha + [ga] + [h g i a b c]；
            // 点 "ha"(当前音) 或 "ga"(改选) 都会锁定第一段并自动推进到第二段，左栏切到第二段继续选。
            // 例：424242 第一段(424) -> hai + [gai] + [ha ga] + [h g i a b c]；点短音 "ha" 整串重切成 ha|ha|ha -> 哈哈哈。
            // 点同长度(含当前音)=锁定该段并推进下一段；点短音/单字母=整串按该读音重切分。
            val segIdx = DecodingInfo.t9ActiveSegmentIndex
            val alts = DecodingInfo.t9ActiveSegmentAlts
            val extra = DecodingInfo.t9ActiveSegExtra
            val disp = mutableListOf<String>()
            val tgt = mutableListOf<T9ClickTarget>()
            if (alts.isNotEmpty()) {
                // 当前生效拼音 alts[0]：可点 = 确认此音并推进下一段（用户：haha 想选第一段的 ha）
                disp.add(alts.first())
                tgt.add(T9ClickTarget.Segment(segIdx, alts.first()))
                // 同长度备选：可点，锁定该段并推进到下一段
                alts.forEachIndexed { ai, syl ->
                    if (ai == 0) return@forEachIndexed // 当前音已展示，跳过避免重复
                    disp.add(syl)
                    tgt.add(T9ClickTarget.Segment(segIdx, syl))
                }
                // 额外读音（短音/单字母）：可点，整串按该读音重切分。
                // 与上面重名的不重复列（同标签两种含义=用户看不出点的是哪个）。
                extra.forEach { (syl, _) ->
                    if (alts.contains(syl)) return@forEach
                    disp.add(syl)
                    tgt.add(T9ClickTarget.SegOpt(segIdx, syl))
                }
            }
            // 用户要求：左栏拼音候选【优先按字母数从多到少】排列，同一字母数内
            // 按使用频率排列（native 侧已把每段备选按词频降序给出）。
            // 例：94264 默认为 xiang，备选为 xiang/xian/zhang/zang/zhan（长度混杂），
            // 排序后 -> xiang(5) zhang(5) xian(4) zang(4) zhan(4)（同长度保持词频序）。
            // zip 保持 显示项<->点击目标 一一对应；sortedWith 稳定，同长度保持原相对顺序。
            val sorted = disp.zip(tgt).sortedWith(
                compareByDescending<Pair<String, T9ClickTarget>> { it.first.length }
            )
            items = sorted.map { it.first }.toTypedArray()
            clickTargets = sorted.map { it.second }.toTypedArray()
            if (mRVLeftPrefix.footerCount > 0) {
                mRVLeftPrefix.removeFooterView(mLlAddSymbol)
            }
        } else {
            // 无拼音可选：左栏只显示侧边符号（绝不显示候选词）；候选词在候选栏中点选
            items = mSideSymbolsPinyin.map { it.symbolKey }.toTypedArray()
            clickTargets = emptyArray()
            if (mRVLeftPrefix.footerCount <= 0) {
                mRVLeftPrefix.addFooterView(mLlAddSymbol)
            }
        }
        // 派发用【本次构建的局部快照】，不读可变字段：字段可能在下一帧才更新，
        // 而旧 ViewHolder 还显示着上一批内容，那一次点击就会把新目标配到旧文字上。
        mPrefixClickTargets = clickTargets
        mPrefixIsPinyin = isPinyin
        val changed = (mLastPrefixItems?.let { !it.contentEquals(items) } ?: true) ||
            mLastPrefixPinyin != isPinyin
        mLastPrefixItems = items
        mLastPrefixPinyin = isPinyin
        val adapter = mPrefixAdapter ?: PrefixAdapter(context, items, hasSyll).also { created ->
            mPrefixAdapter = created
            mRVLeftPrefix.setOnItemClickListener { _: View?, position: Int ->
                if (mPrefixIsPinyin) {
                    // 点击某项的派发：同长度(含当前音)锁定该段并推进；额外读音(短音/单字母)整串重切分
                    val t = mPrefixClickTargets.getOrNull(position) ?: return@setOnItemClickListener
                    when (t) {
                        is T9ClickTarget.Segment -> inputView.selectT9SyllableBySeg(t.segment, t.pinyin)
                        is T9ClickTarget.SegOpt -> inputView.selectT9SegOption(t.segment, t.pinyin)
                    }
                } else {
                    // 空闲/无拼音：左侧栏是侧边符号，点击插入符号
                    val symbol = mSideSymbolsPinyin.map { it.symbolValue }.getOrNull(position) ?: return@setOnItemClickListener
                    val softKey = SoftKey(label = symbol)
                    DevicesUtils.tryPlayKeyDown()
                    DevicesUtils.tryVibrate(this)
                    inputView.responseKeyEvent(softKey)
                }
            }
        }
        // 注意：SwipeRecyclerView.setAdapter 后 getAdapter() 返回的是内部 AdapterWrapper，
        // 不是 PrefixAdapter 本身，不能用 `adapter !== adapter` 判断是否已挂载。
        if (!mPrefixAttached) {
            mRVLeftPrefix.adapter = adapter
            mPrefixAttached = true
        } else if (changed) {
            adapter.updateItems(items, hasSyll)
            if (mRVLeftPrefix.scrollState == RecyclerView.SCROLL_STATE_IDLE) {
                mRVLeftPrefix.scrollToPosition(0)
            }
        }
    }
}
