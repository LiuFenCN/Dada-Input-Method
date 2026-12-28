package com.dadashurufa.ime.shell.keyboard.container

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.drawable.GradientDrawable
import android.os.Bundle
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.widget.ImageView
import android.widget.LinearLayout
import androidx.core.view.setPadding
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.google.android.flexbox.FlexDirection
import com.google.android.flexbox.FlexWrap
import com.google.android.flexbox.FlexboxLayoutManager
import com.google.android.flexbox.JustifyContent
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.adapter.CandidatesAdapter
import com.dadashurufa.ime.shell.adapter.PrefixAdapter
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.data.theme.ThemeManager.activeTheme
import com.dadashurufa.ime.shell.database.DataBaseKT
import com.dadashurufa.ime.shell.database.entry.SideSymbol
import com.dadashurufa.ime.shell.entity.keyboard.SoftKey
import com.dadashurufa.ime.shell.manager.InputModeSwitcher
import com.dadashurufa.ime.shell.service.DecodingInfo
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton.Companion.instance
import com.dadashurufa.ime.shell.utils.AppUtil
import com.dadashurufa.ime.shell.utils.DevicesUtils
import com.dadashurufa.ime.shell.utils.DevicesUtils.dip2px
import com.dadashurufa.ime.shell.utils.thread.ThreadPoolUtils
import com.dadashurufa.ime.shell.keyboard.InputView
import com.dadashurufa.ime.shell.keyboard.KeyboardManager
import com.dadashurufa.ime.shell.manager.layout.CustomFlexboxLayoutManager
import com.dadashurufa.ime.shell.libs.recyclerview.SwipeRecyclerView
import splitties.dimensions.dp
import splitties.views.dsl.constraintlayout.bottomOfParent
import splitties.views.dsl.constraintlayout.endOfParent
import splitties.views.dsl.constraintlayout.lParams
import splitties.views.dsl.constraintlayout.leftOfParent
import splitties.views.dsl.constraintlayout.rightOfParent
import splitties.views.dsl.core.add
import splitties.views.dsl.core.margin
import splitties.views.dsl.core.matchParent
import splitties.views.dsl.core.wrapContent

/**
 * 候选词键盘容器
 *
 * 选择候选词界面分两种效果：九宫格（[InputModeSwitcher.isChineseT9])情况下显示左侧拼音选择栏；全键、手写等情况下不显示拼音选择栏。
 * @see InputModeSwitcher.isChineseT9
 */
@SuppressLint("ViewConstructor")
class CandidatesContainer(context: Context, inputView: InputView) : BaseContainer(context, inputView) {
    private val mSideSymbolsPinyin:List<SideSymbol>
    private lateinit var mRVSymbolsView: SwipeRecyclerView
    /** 【哒哒输入法】候选 adapter 只创建一次并复用：此前每次按键 activeCandidate 都被重置为 0，
     *  导致每键 new CandidatesAdapter + setAdapter（重建整个 RecyclerView 视图树，卡顿主因）。 */
    private var mCandidatesAdapter: CandidatesAdapter? = null
    private var mRVLeftPrefix = inflate(getContext(), R.layout.sdk_view_rv_prefix, null) as SwipeRecyclerView
    private var isLoadingMore = false // 正在加载更多
    private var mPrefixAdapter: PrefixAdapter? = null
    private var mPrefixAttached: Boolean = false
    private var mLastRail: T9LeftRailSnapshot? = null
    private var mRailSnapshot: T9LeftRailSnapshot = T9LeftRailSnapshot(emptyArray(), emptyArray(), false)
    init {
        initView(context)
        // 已移除侧边栏底部的旧版设置齿轮：它跳入原生 SettingsActivity（旧样式）且返回落在旧原生设置首页。
        mSideSymbolsPinyin = DataBaseKT.instance.sideSymbolDao().getAllSideSymbolPinyin()
    }

    private fun initView(context: Context) {
        mRVSymbolsView = SwipeRecyclerView(context)
        mRVSymbolsView.setHasFixedSize(true)
        mRVSymbolsView.setItemAnimator(null)
        mRVLeftPrefix.setLayoutManager(LinearLayoutManager(getContext(), LinearLayoutManager.VERTICAL, false))
        val skbHeightMargins = (instance.skbHeight * 0.01).toInt()
        add(mRVLeftPrefix, lParams(width = (instance.skbWidth * 0.18).toInt(), height = matchParent).apply {
            setMargins(0, skbHeightMargins, 0, skbHeightMargins)
            leftOfParent(0)
        })
        mRVLeftPrefix.visibility = GONE
        mRVLeftPrefix.addOnLayoutChangeListener { _, _, _, _, _, _, _, _, _ ->
            val h = mRVLeftPrefix.height
            if (h > 0) mRVLeftPrefix.post { mPrefixAdapter?.setRailHeight(h) }
        }
        add(mRVSymbolsView, lParams(width = 0, height = matchParent).apply {
            startToEnd = mRVLeftPrefix.id
            endOfParent(0)
        })
        addView(getIvDelete())
        val manager = CustomFlexboxLayoutManager(context)
        manager.flexDirection = FlexDirection.ROW //主轴为水平方向，起点在左端。
        manager.flexWrap = FlexWrap.WRAP //按正常方向换行
        manager.justifyContent = JustifyContent.SPACE_AROUND // 设置主轴对齐方式为居左
        mRVSymbolsView.setLayoutManager(manager)
        mRVSymbolsView.addOnScrollListener(object :RecyclerView.OnScrollListener(){
            override fun onScrollStateChanged(recyclerView: RecyclerView, newState: Int) {
                if (newState == RecyclerView.SCROLL_STATE_IDLE) {
                    ThreadPoolUtils.executeSingleton {
                        if (!isLoadingMore) {
                            isLoadingMore = true
                            val lastItem = (recyclerView.layoutManager as CustomFlexboxLayoutManager).findLastCompletelyVisibleItemPosition()
                            DecodingInfo.activeCandidate = lastItem
                            if (DecodingInfo.candidateSize - lastItem <= 5) { // 未加载中、未加载完、向下滑动、还有30个数据滑动到底
                                DecodingInfo.nextPageCandidates
                            }
                            isLoadingMore = false
                        }
                    }
                }
            }
        })
        mRVSymbolsView.addFooterView(View(context).apply {
            layoutParams = FlexboxLayoutManager.LayoutParams(FlexboxLayoutManager.LayoutParams.MATCH_PARENT, dp(50))
        })
    }

    @SuppressLint("ClickableViewAccessibility")
    private fun getIvDelete(): ImageView {
        val ivDelete = ImageView(context)
        ivDelete.setImageResource(R.drawable.sdk_skb_key_delete_icon)
        val paddingBorder = dip2px(10f)
        ivDelete.setPadding(paddingBorder, paddingBorder, paddingBorder, paddingBorder)
        val isKeyBorder = ThemeManager.prefs.keyBorder.getValue()
        if (isKeyBorder) {
            val mActiveTheme = activeTheme
            val keyRadius = ThemeManager.prefs.keyRadius.getValue()
            val bg = GradientDrawable()
            bg.setColor(mActiveTheme.keyBackgroundColor)
            bg.shape = GradientDrawable.RECTANGLE
            bg.cornerRadius = keyRadius.toFloat() // 设置圆角半径
            ivDelete.background = bg
        }
        ivDelete.isClickable = true
        ivDelete.setEnabled(true)
        ivDelete.setOnTouchListener { _, motionEvent ->
            when (motionEvent.action) {
                MotionEvent.ACTION_DOWN -> {
                    // 播放按键声音和震动
                    DevicesUtils.tryPlayKeyDown(KeyEvent.KEYCODE_DEL)
                    DevicesUtils.tryVibrate(this)
                }
                MotionEvent.ACTION_MOVE -> { }
                MotionEvent.ACTION_UP -> {
                    inputView.responseKeyEvent(SoftKey(KeyEvent.KEYCODE_DEL))
                    if(DecodingInfo.isCandidatesEmpty) {
                        KeyboardManager.instance.switchKeyboard()
                        (KeyboardManager.instance.currentContainer as? T9TextContainer)?.updateSymbolListView()
                    }
                }
            }
            true
        }
        ivDelete.layoutParams = lParams(width =  wrapContent, height = wrapContent).apply {
            bottomOfParent(paddingBorder)
            rightOfParent(paddingBorder)
        }
        return ivDelete
    }

    /**
     * 显示候选词界面 , 点击候选词时执行
     */
    fun showCandidatesView() {
        if (DecodingInfo.isCandidatesEmpty || DecodingInfo.isAssociate){
            mRVLeftPrefix.visibility = GONE
            mRVSymbolsView.removeAllViews()
        } else {
            val showRail = InputModeSwitcher.isChineseT9
            mRVLeftPrefix.visibility = if (showRail) VISIBLE else GONE
            if (showRail) updatePrefixsView()
            // 【哒哒输入法】adapter 只创建一次，按键后复用 + notifyDataSetChanged：
            // 此前 activeCandidate 每键重置为 0，走 if 分支每键 new adapter + setAdapter
            // （重建视图树，卡顿主因）。现在仅首帧创建，后续只刷新数据。
            if (mCandidatesAdapter == null) {
                mCandidatesAdapter = CandidatesAdapter(context).apply {
                    railVisible = showRail
                    setOnItemClickLitener { _: RecyclerView.Adapter<*>?, _: View?, position: Int ->
                        DevicesUtils.tryPlayKeyDown()
                        DevicesUtils.tryVibrate(this@CandidatesContainer)
                        inputView.chooseAndUpdate(position)
                    }
                }
                mRVSymbolsView.setAdapter(mCandidatesAdapter)
            } else {
                mCandidatesAdapter?.railVisible = showRail
                mCandidatesAdapter?.notifyDataSetChanged()
            }
//            if(DecodingInfo.candidateSize > DecodingInfo.activeCandidate) mRVSymbolsView.scrollToPosition(DecodingInfo.activeCandidate)
        }
    }

    //更新左侧拼音显示：与九键键盘左栏完全同源（当前段拼音可点选，空闲回退符号，最多 5 项）
    private fun updatePrefixsView() {
        val snap = buildT9LeftRail(
            DecodingInfo.t9ActiveSegmentAlts,
            DecodingInfo.t9ActiveSegmentIndex,
            DecodingInfo.t9ActiveSegExtra,
            mSideSymbolsPinyin
        )
        if (mPrefixAdapter != null && mLastRail == snap) return
        mLastRail = snap
        mRailSnapshot = snap
        val adapter = mPrefixAdapter ?: PrefixAdapter(context, snap.labels, snap.isPinyin).also { created ->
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
                    DevicesUtils.tryVibrate(this@CandidatesContainer)
                    inputView.responseKeyEvent(softKey)
                }
            }
        }
        if (!mPrefixAttached) {
            mRVLeftPrefix.adapter = adapter
            mPrefixAttached = true
        } else {
            adapter.updateItems(snap.labels, snap.isPinyin)
            if (mRVLeftPrefix.scrollState == RecyclerView.SCROLL_STATE_IDLE) {
                mRVLeftPrefix.scrollToPosition(0)
            }
        }
    }
}