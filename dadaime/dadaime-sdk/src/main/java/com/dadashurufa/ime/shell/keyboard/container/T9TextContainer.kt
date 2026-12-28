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
    private var mLastRail: T9LeftRailSnapshot? = null
    private var mRailSnapshot: T9LeftRailSnapshot = T9LeftRailSnapshot(emptyArray(), emptyArray(), false)
    // 键盘、候选词界面上符号(T9左侧、手写右侧)、候选拼音ListView
    private val mRVLeftPrefix : SwipeRecyclerView = inflate(getContext(), R.layout.sdk_view_rv_prefix, null) as SwipeRecyclerView
    init {
        mSkbValue = skbValue
        // 已移除侧边栏旧设置齿轮 footer，侧边只保留符号/音节本身，避免误入旧原生设置。
        mSideSymbolsPinyin =  if(skbValue == InputModeSwitcher.MASK_SKB_LAYOUT_NUMBER) DataBaseKT.instance.sideSymbolDao().getAllSideSymbolNumber()
                else DataBaseKT.instance.sideSymbolDao().getAllSideSymbolPinyin()
        mRVLeftPrefix.addOnLayoutChangeListener { _, _, _, _, _, _, _, _, _ ->
            val h = mRVLeftPrefix.height
            if (h > 0) mRVLeftPrefix.post { mPrefixAdapter?.setRailHeight(h) }
        }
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
        val keyXMargin = softKeyboard.keyXMargin
        val keyYMargin = softKeyboard.keyYMargin
        // ConstraintLayout 下无约束子 View 会忽略 margin 直接贴 (0,0) 并按占位键完整宽度测量，
        // 而左侧栏真实键帽两侧/上下各有 keyMargin 内缩，导致 RecyclerView 比键帽宽一圈、
        // 选中项的高亮块向左/右溢出 UI 区域。这里直接把 RecyclerView 对齐到键帽可见矩形。
        val rvWidth = (softKeySymbolHolder.width() - keyXMargin * 2).coerceAtLeast(0)
        val rvHeight = (softKeySymbolHolder.height() - keyYMargin * 2).coerceAtLeast(0)
        val prefixLayoutParams = LayoutParams(rvWidth, rvHeight).apply {
            startToStart = LayoutParams.PARENT_ID
            topToTop = LayoutParams.PARENT_ID
            leftMargin = softKeySymbolHolder.mLeft + keyXMargin
            topMargin = softKeySymbolHolder.mTop + keyYMargin
        }
        val prefixLayoutManager = LinearLayoutManager(context, LinearLayoutManager.VERTICAL, false)
        mRVLeftPrefix.setLayoutManager(prefixLayoutManager)
        mRVLeftPrefix.clipToPadding = true
        if (mRVLeftPrefix.parent != null) {
            val parent = mRVLeftPrefix.parent as ViewGroup
            parent.removeView(mRVLeftPrefix)
        }
        addView(mRVLeftPrefix, prefixLayoutParams)
        updateSymbolListView()
    }

    //更新符号显示,九宫格左侧符号栏
    fun updateSymbolListView() {
        // 与候选展开面板共用同一套构建逻辑：当前读音置顶、同段备选在前、延展音/额外音在后、最多 5 项。
        val snap = buildT9LeftRail(
            DecodingInfo.t9ActiveSegmentAlts,
            DecodingInfo.t9ActiveSegmentIndex,
            DecodingInfo.t9ActiveSegExtra,
            mSideSymbolsPinyin
        )
        mRailSnapshot = snap
        val changed = mLastRail != snap
        mLastRail = snap
        val labels = snap.labels
        val adapter = mPrefixAdapter ?: PrefixAdapter(context, labels, snap.isPinyin).also { created ->
            mPrefixAdapter = created
            mRVLeftPrefix.setOnItemClickListener { _: View?, position: Int ->
                val cur = mRailSnapshot
                if (cur.isPinyin) {
                    val t = cur.targets.getOrNull(position) ?: return@setOnItemClickListener
                    when (t) {
                        is T9ClickTarget.Segment -> inputView.selectT9SyllableBySeg(t.segment, t.pinyin)
                        is T9ClickTarget.SegOpt -> inputView.selectT9SegOption(t.segment, t.pinyin)
                    }
                } else {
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
            adapter.updateItems(labels, snap.isPinyin)
            if (mRVLeftPrefix.scrollState == RecyclerView.SCROLL_STATE_IDLE) {
                mRVLeftPrefix.scrollToPosition(0)
            }
        }
    }
}
