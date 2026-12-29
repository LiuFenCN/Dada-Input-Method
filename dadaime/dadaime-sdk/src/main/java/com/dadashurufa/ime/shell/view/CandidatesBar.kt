package com.dadashurufa.ime.shell.view

import android.content.Context
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.text.TextUtils
import android.util.AttributeSet
import android.util.TypedValue
import android.view.ContextThemeWrapper
import android.view.Gravity
import android.view.KeyEvent
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.PopupMenu
import android.widget.RelativeLayout
import android.widget.TextView
import android.view.animation.OvershootInterpolator
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import androidx.recyclerview.widget.RecyclerView.OnScrollListener
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.adapter.CandidatesBarAdapter
import com.dadashurufa.ime.shell.adapter.CandidatesMenuAdapter
import com.dadashurufa.ime.shell.callback.CandidateViewListener
import com.dadashurufa.ime.shell.application.CustomConstant
import com.dadashurufa.ime.shell.data.flower.FlowerTypefaceMode
import com.dadashurufa.ime.shell.data.menuSkbFunsPreset
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.database.DataBaseKT
import com.dadashurufa.ime.shell.entity.SkbFunItem
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.prefs.behavior.KeyboardOneHandedMod
import com.dadashurufa.ime.shell.prefs.behavior.SkbMenuMode
import com.dadashurufa.ime.shell.service.DecodingInfo
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton.Companion.instance
import com.dadashurufa.ime.shell.keyboard.DadaKeyboardSkin
import com.dadashurufa.ime.shell.keyboard.KeyboardManager
import com.dadashurufa.ime.shell.keyboard.container.CandidatesContainer
import com.dadashurufa.ime.shell.keyboard.container.ClipBoardContainer
import com.dadashurufa.ime.shell.keyboard.container.InputBaseContainer
import com.dadashurufa.ime.shell.manager.InputModeSwitcher
import com.dadashurufa.ime.shell.manager.layout.CustomLinearLayoutManager
import com.dadashurufa.ime.shell.utils.KeyboardLoaderUtil
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import splitties.dimensions.dp

/**
 * 候选词集装箱
 */
class CandidatesBar(context: Context?, attrs: AttributeSet?) : RelativeLayout(context, attrs) {

    private lateinit var mCvListener: CandidateViewListener // 候选词视图监听器
    /** 顶部右侧唯一按钮：无输入=收起键盘，有输入=展开候选，展开后=收起候选，联想=清空。 */
    private lateinit var mRightArrowBtn: ImageView
    private var topRightMode: TopRightMode? = null
    private lateinit var mCandidatesDataContainer: LinearLayout //候选词视图
    private lateinit var mCandidatesMenuContainer: LinearLayout //控制菜单视图
    private lateinit var mComposingView: TextView // 组成字符串的View，用于显示输入的拼音。
    private lateinit var mRVCandidates: RecyclerView    //候选词列表
    private lateinit var mIvMenuSetting: DadaLogoView
    private lateinit var mLlContainer: LinearLayout
    /** 语音输入时覆盖候选栏显示实时识别文字/提示，不遮挡键盘。 */
    private var mVoiceBanner: TextView? = null
    private lateinit var mFlowerType: TextView
    private lateinit var mCandidatesAdapter: CandidatesBarAdapter
    private lateinit var mRVContainerMenu:RecyclerView   // 候选词栏菜单
    private lateinit var mCandidatesMenuAdapter: CandidatesMenuAdapter
    private lateinit var candidatesData: LinearLayout //候选词视图
    private var activeCandNo:Int = 0

    /** iOS 键盘顶栏与键盘画布连成一体，不再做单独的圆角卡片。 */
    private fun barBg(): GradientDrawable = GradientDrawable().apply {
        shape = GradientDrawable.RECTANGLE
        setColor(DadaKeyboardSkin.barSurface(ThemeManager.activeTheme))
    }

    fun initialize(cvListener: CandidateViewListener) {
        mCvListener = cvListener
        initMenuView()
        initCandidateView()
    }

    // 初始化候选词界面
    private fun initCandidateView() {
        if(!::mCandidatesDataContainer.isInitialized) {
            mCandidatesDataContainer = LinearLayout(context).apply {
                orientation = LinearLayout.VERTICAL
                gravity = Gravity.CENTER_VERTICAL
                visibility = GONE
            }
            mComposingView = TextView(context).apply {
                includeFontPadding = false
                // 与候选列表首项文字起点对齐：列表 paddingStart 8dp + 首项文字 paddingStart 14dp
                setPadding(dp(22), 0, dp(48), 0)
                gravity = Gravity.CENTER_VERTICAL
                setTextSize(TypedValue.COMPLEX_UNIT_DIP, 12f)
                setTextColor(DadaKeyboardSkin.mutedText(ThemeManager.activeTheme))
                maxLines = 1
            }
            candidatesData = LinearLayout(context).apply {
                gravity = Gravity.CENTER_VERTICAL
            }
            mRVCandidates = FadeEdgeRecyclerView(context).apply {
                setItemAnimator(null)
                layoutParams = LinearLayout.LayoutParams(0, LayoutParams.MATCH_PARENT, 1f)
                layoutManager =
                    CustomLinearLayoutManager(context, LinearLayoutManager.HORIZONTAL, false)
                // 列表本体止步于右侧展开按钮左边，clipToPadding=true 让任何候选文字都不可能画进按钮区域；
                // 再在自身右缘做 36dp 渐隐，视觉上柔和消失而不是硬切。
                setPadding(dp(8), 0, dp(6), 0)
                clipToPadding = true
                setFadeAppearance(36f, DadaKeyboardSkin.barSurface(ThemeManager.activeTheme))
            }
            mCandidatesAdapter = CandidatesBarAdapter(context)
            mCandidatesAdapter.setOnItemClickLitener { _: RecyclerView.Adapter<*>?, _: View?, position: Int ->
                mCvListener.onClickChoice(position)
            }
            mRVCandidates.setAdapter(mCandidatesAdapter)
            mRVCandidates.addOnScrollListener(object : OnScrollListener() {
                override fun onScrollStateChanged(recyclerView: RecyclerView, newState: Int) {
                    if (newState == RecyclerView.SCROLL_STATE_IDLE) {
                        val layoutManager = recyclerView.layoutManager as LinearLayoutManager
                        DecodingInfo.activeCandidateBar =
                            layoutManager.findLastVisibleItemPosition()
                        val itemCount = recyclerView.adapter?.itemCount
                        if (KeyboardManager.instance.currentContainer !is CandidatesContainer && itemCount != null && DecodingInfo.activeCandidateBar >= itemCount - 1) {
                            DecodingInfo.nextPageCandidates
                        }
                    }
                }
            })
            mCandidatesDataContainer.addView(mComposingView)
            mCandidatesDataContainer.addView(candidatesData)
            mCandidatesDataContainer.background = barBg()
            this.addView(mCandidatesDataContainer, LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        } else {
            (mRVCandidates.parent as ViewGroup)?.removeView(mRVCandidates)
        }
        var candidatesHeight = instance.heightForCandidates
        mComposingView.layoutParams = LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, instance.heightForcomposing)
        mComposingView.setTextSize(TypedValue.COMPLEX_UNIT_DIP, 13f)
        candidatesData.layoutParams = LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, candidatesHeight)
        candidatesData.gravity = Gravity.CENTER_VERTICAL
        candidatesData.removeAllViews()
        // 与右上角 40dp 按钮 + 4dp 外边距严格错开：列表右缘=按钮左缘，按钮下面永远不出现候选文字
        candidatesData.addView(mRVCandidates, LinearLayout.LayoutParams(0, candidatesHeight, 1f).apply {
            marginEnd = dp(44)
        })
        mCandidatesDataContainer.gravity = Gravity.CENTER_VERTICAL
        mComposingView.setTypeface(Typeface.DEFAULT, Typeface.NORMAL)
        mCandidatesAdapter.submitItems(DecodingInfo.candidates, activeCandNo, force = true)
        if (::mRightArrowBtn.isInitialized) mRightArrowBtn.bringToFront()
    }

    //初始化标题栏
    fun initMenuView() {
        if(!::mCandidatesMenuContainer.isInitialized) {
            this.removeAllViews()
            mCandidatesMenuContainer = LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
            }
            mIvMenuSetting = DadaLogoView(context).apply {
                contentDescription = "打开菜单"
                setLogoColor(ThemeManager.activeTheme.keyTextColor)
                isClickable = true
                isEnabled = true
                setOnClickListener { mCvListener.onClickMenu(SkbMenuMode.SettingsMenu) }
            }
            mLlContainer = LinearLayout(context).apply {
                gravity = Gravity.CENTER_VERTICAL
            }
            mFlowerType = TextView(context).apply {
                setTextColor(ThemeManager.activeTheme.keyTextColor)
                setPadding(dp(10), 0, 0, 0)
            }
            val flowerTypefaces = arrayOf(FlowerTypefaceMode.Mars, FlowerTypefaceMode.FlowerVine, FlowerTypefaceMode.Messy, FlowerTypefaceMode.Germinate,
                FlowerTypefaceMode.Fog,FlowerTypefaceMode.ProhibitAccess, FlowerTypefaceMode.Grass, FlowerTypefaceMode.Wind, FlowerTypefaceMode.Disabled)
            val flowerTypefacesName = resources.getStringArray(R.array.FlowerTypeface)
            if (CustomConstant.flowerTypeface == FlowerTypefaceMode.Disabled) {
                mLlContainer.visibility = GONE
            } else {
                mFlowerType.text =
                    flowerTypefacesName[flowerTypefaces.indexOf(CustomConstant.flowerTypeface)]
            }
            mFlowerType.setOnClickListener { _: View ->
                val popupMenu = PopupMenu(context, mLlContainer).apply {
                    menuInflater.inflate(R.menu.flower_typeface_menu, menu)
                    setOnMenuItemClickListener { menuItem ->
                        val ids = listOf(R.id.flower_type_mars, R.id.flower_type_flowervine, R.id.flower_type_messy, R.id.flower_type_grminate,
                            R.id.flower_type_fog, R.id.flower_type_prohibitaccess, R.id.flower_type_grass, R.id.flower_type_wind, R.id.flower_type_disabled
                        )
                        val position = ids.indexOf(menuItem.itemId)
                        val select = flowerTypefaces[position]
                        mFlowerType.text = flowerTypefacesName[position]
                        CustomConstant.flowerTypeface = select
                        if (select == FlowerTypefaceMode.Disabled) {
                            mLlContainer.visibility = GONE
                        }
                        mCandidatesMenuAdapter.notifyChanged()// 刷新菜单栏
                        false
                    }
                }
                popupMenu.show()
            }
            mLlContainer.addView(mFlowerType, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT))
            mRVContainerMenu = RecyclerView(context).apply {
                setItemAnimator(null)
                layoutManager = CustomLinearLayoutManager(context, LinearLayoutManager.HORIZONTAL, true)
            }
            mCandidatesMenuAdapter = CandidatesMenuAdapter(context)
            mCandidatesMenuAdapter.setOnItemClickLitener { _: RecyclerView.Adapter<*>?, view: View?, position: Int ->
                val skbMenuMode = mCandidatesMenuAdapter.getMenuMode(position)
                if (skbMenuMode != null) onClickMenu(skbMenuMode, view)
            }
            mRVContainerMenu.setAdapter(mCandidatesMenuAdapter)
            mCandidatesMenuContainer.addView(mIvMenuSetting)
            mCandidatesMenuContainer.addView(mLlContainer)
            mCandidatesMenuContainer.addView(mRVContainerMenu)
            mCandidatesMenuContainer.background = barBg()
            this.addView(
                mCandidatesMenuContainer,
                LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT)
            )
        }
        val menuHeight = instance.heightForCandidatesArea
        val iconBtnSize = dp(40)
        mFlowerType.textSize = instance.candidateTextSize
        // 工具栏所有元素统一 40dp 高度，在整条工具栏里严格垂直居中
        mIvMenuSetting.layoutParams = LinearLayout.LayoutParams(iconBtnSize, iconBtnSize, 0f).apply {
            marginStart = dp(4)
            gravity = Gravity.CENTER_VERTICAL
        }
        updateLogoAlignment()
        mIvMenuSetting.setPadding(dp(4), dp(4), dp(4), dp(4))
        mIvMenuSetting.background = null
        mIvMenuSetting.setLogoColor(ThemeManager.activeTheme.keyTextColor)
        mLlContainer.layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, iconBtnSize, 0f).apply {
            gravity = Gravity.CENTER_VERTICAL
        }
        mRVContainerMenu.layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, iconBtnSize, 1f).apply {
            gravity = Gravity.CENTER_VERTICAL
        }
        mRVContainerMenu.setPadding(0, 0, dp(44), 0)

        // 顶部右侧唯一常驻按钮：浮在候选栏/工具栏最上层，位置固定不随输入状态跳动
        if (!::mRightArrowBtn.isInitialized) {
            mRightArrowBtn = ImageView(context).apply {
                isClickable = true
                isEnabled = true
                scaleType = ImageView.ScaleType.FIT_CENTER
                setImageResource(R.drawable.ic_menu_arrow_down)
                setPadding(dp(10), dp(10), dp(10), dp(10))
                background = null
                setOnClickListener { handleTopRightClick() }
            }
        }
        if (mRightArrowBtn.parent == null) {
            val topMargin = ((menuHeight - iconBtnSize) / 2).coerceAtLeast(0)
            val lp = RelativeLayout.LayoutParams(iconBtnSize, iconBtnSize).apply {
                addRule(RelativeLayout.ALIGN_PARENT_END)
                addRule(RelativeLayout.ALIGN_PARENT_TOP)
                setMargins(0, topMargin, dp(4), 0)
            }
            this.addView(mRightArrowBtn, lp)
        }
        mRightArrowBtn.drawable?.setTint(topRightTint())
        mRightArrowBtn.bringToFront()
        // 每次点击工具栏后重算选中态（文本编辑/表情/剪贴板等开关按钮需要立即高亮或取消高亮）
        mCandidatesMenuAdapter.notifyChanged()
    }

    private fun topRightTint(): Int =
        DadaKeyboardSkin.withAlpha(ThemeManager.activeTheme.keyTextColor, 0xCC)

    private fun handleTopRightClick() {
        when (topRightMode) {
            TopRightMode.EXPAND_CANDIDATES -> mCvListener.onClickMore(0)
            TopRightMode.COLLAPSE_CANDIDATES -> mCvListener.onClickMore(1)
            TopRightMode.CLEAR_ASSOCIATE -> mCvListener.onClickClearCandidate()
            else -> mCvListener.onClickMenu(SkbMenuMode.CloseSKB)
        }
    }

    /**
     * 切换右上角按钮状态。收起键盘/展开候选/收起候选都使用同一枚线性箭头：
     * 候选栏有输入时箭头指向右侧（由向下逆时针转 90°），展开候选面板时顺时针转回向下（0°），
     * 只走 90°，不直接从向下顺时针翻 180° 到向上。
     */
    private fun setTopRightMode(mode: TopRightMode) {
        val old = topRightMode
        topRightMode = mode
        mRightArrowBtn.visibility = View.VISIBLE
        if (mode == TopRightMode.CLEAR_ASSOCIATE) {
            mRightArrowBtn.animate().cancel()
            mRightArrowBtn.setImageResource(R.drawable.ic_menu_close)
            mRightArrowBtn.drawable?.setTint(topRightTint())
            mRightArrowBtn.rotation = 0f
            if (old != mode) {
                mRightArrowBtn.alpha = 0.55f
                mRightArrowBtn.scaleX = 0.86f
                mRightArrowBtn.scaleY = 0.86f
                mRightArrowBtn.animate().alpha(1f).scaleX(1f).scaleY(1f)
                    .setDuration(180).start()
            }
            return
        }
        // 向下箭头逆时针转 90° = 指向右（候选栏待展开）；展开后面板里顺时针转回 0° = 指向下。
        val targetRotation = if (mode == TopRightMode.EXPAND_CANDIDATES) -90f else 0f
        val iconChanged = old == TopRightMode.CLEAR_ASSOCIATE || old == null
        if (iconChanged) {
            mRightArrowBtn.setImageResource(R.drawable.ic_menu_arrow_down)
            mRightArrowBtn.drawable?.setTint(topRightTint())
        }
        if (old == null) {
            mRightArrowBtn.rotation = targetRotation
            return
        }
        if (old == mode) return
        mRightArrowBtn.animate().cancel()
        mRightArrowBtn.animate()
            .rotation(targetRotation)
            .scaleX(1f).scaleY(1f)
            .setDuration(220)
            .setInterpolator(OvershootInterpolator(1.4f))
            .start()
        if (iconChanged) {
            mRightArrowBtn.alpha = 0.5f
            mRightArrowBtn.animate().alpha(1f).setDuration(180).start()
        }
    }

    private fun onClickMenu(skbMenuMode: SkbMenuMode, view: View?) {
        if(skbMenuMode == SkbMenuMode.ClearClipBoard){
            val contextWrapper = ContextThemeWrapper(context, R.style.Theme_AppTheme)
            val popupMenu = PopupMenu(contextWrapper, view).apply {
                menuInflater.inflate(R.menu.clear_clipboard, menu)
                setOnMenuItemClickListener { menuItem ->
                    when (menuItem.itemId) {
                        R.id.clear -> {
                            mCvListener.onClickClearClipBoard()
                        }
                    }
                    false
                }
            }
            popupMenu.show()
        } else {
            mCvListener.onClickMenu(skbMenuMode)
        }
    }

    // 增加窗口防抖机制
    private var pendingMenuJob: Job? = null
    private val serviceScope = MainScope()
    fun scheduleShowCandidates() {
        if (!DecodingInfo.isCandidatesEmpty) {
            pendingMenuJob?.cancel()
            pendingMenuJob = null
            showCandidates()
            return
        }
        if (pendingMenuJob?.isActive == true) return
        // 工具栏菜单正在显示时（点击表情/剪贴板/文本编辑等按钮）立即刷新，不走 100ms 防抖，
        // 避免按钮点了不切换、高亮慢半拍。
        if (mCandidatesMenuContainer.visibility == View.VISIBLE) {
            showCandidates()
            return
        }
        pendingMenuJob = serviceScope.launch {
            delay(100)
            showCandidates()
            pendingMenuJob = null
        }
    }

    private fun updateLogoAlignment() {
        if (!::mIvMenuSetting.isInitialized) return
        val lp = mIvMenuSetting.layoutParams as? LinearLayout.LayoutParams ?: return
        val iconSize = if (lp.width > 0) lp.width else dp(40)
        val layout = InputModeSwitcher.skbLayout
        // 猫猫 Logo 水平居中对齐当前键盘最左列键帽：九键/数字键即左侧符号栏中心，
        // 全键/14 键即首列字母键中心；手写布局首行左侧是手写占位键，不按其对齐。
        val keyCenter = if (layout != InputModeSwitcher.MASK_SKB_LAYOUT_HANDWRITING) runCatching {
            val kb = KeyboardLoaderUtil.instance.getSoftKeyboard(layout)
            val first = kb.mKeyRows.firstOrNull()?.firstOrNull()
            if (first != null && first.mRight > first.mLeft) (first.mLeft + first.mRight) / 2f else null
        }.getOrNull() else null
        val margin = if (keyCenter != null) {
            (keyCenter - iconSize / 2f).toInt().coerceAtLeast(dp(2))
        } else dp(4)
        if (lp.marginStart != margin) {
            lp.marginStart = margin
            mIvMenuSetting.layoutParams = lp
        }
    }

    /**
     * 显示候选词
     */
    fun showCandidates() {
        updateLogoAlignment()
        // 拼音显示位置：中文开启「显示在输入框」时，候选栏不再重复显示组字串；
        // 英文始终显示在输入框，这里同样不显示，避免重复。
        val hideComposing = InputModeSwitcher.isEnglish ||
                (InputModeSwitcher.isChinese && AppPrefs.getInstance().input.pinyinInInput.getValue())
        mComposingView.visibility = if (hideComposing) View.GONE else View.VISIBLE
        mComposingView.text = if (hideComposing) "" else DecodingInfo.composingStrForDisplay
        val container = KeyboardManager.instance.currentContainer
        if (container is ClipBoardContainer) {
            setTopRightMode(TopRightMode.CLOSE_KEYBOARD)
            showViewVisibility(mCandidatesMenuContainer)
            mCandidatesMenuAdapter.items = if(container.getMenuMode() == SkbMenuMode.ClipBoard) {
                // 剪贴板面板只放剪贴板自己的操作；常用语图标不再塞进剪贴板工具栏，
                // 避免与常用语面板的图标顺序互换。退出当前面板点首图标即可。
                listOf(menuSkbFunsPreset[SkbMenuMode.ClipBoard]!!, menuSkbFunsPreset[SkbMenuMode.ClearClipBoard]!!, menuSkbFunsPreset[SkbMenuMode.LockClipBoard]!!)
            } else {
                listOf(menuSkbFunsPreset[SkbMenuMode.Phrases]!!, menuSkbFunsPreset[SkbMenuMode.AddPhrases]!!, menuSkbFunsPreset[SkbMenuMode.LockClipBoard]!!)
            }
            mCandidatesMenuAdapter.notifyChanged()
        } else if (DecodingInfo.isCandidatesEmpty && DecodingInfo.composingStrForDisplay.isNotEmpty()) {
            // 【修复】无候选但仍有未完成输入（双拼半截音节、笔画/英文前缀）时，
            // 必须继续显示拼音串。原来这里直接切到功能菜单，data 容器被置为 GONE，
            // 残留缓冲在屏幕上完全"隐形"——用户以为已经删干净，再按一个键就凭空
            // 多出一个字符（"按 n 出 nn"、"34 选完再打 34 变 3434"的直接原因）。
            setTopRightMode(TopRightMode.CLOSE_KEYBOARD)
            showViewVisibility(mCandidatesDataContainer)
        } else if (DecodingInfo.isCandidatesEmpty) {
            setTopRightMode(TopRightMode.CLOSE_KEYBOARD)
            showViewVisibility(mCandidatesMenuContainer)
            val mFunItems: MutableList<SkbFunItem> = mutableListOf()
            val barMenus = DataBaseKT.instance.skbFunDao().getALlBarMenu()
            for (item in barMenus) {
                val skbMenuMode = SkbMenuMode.decode(item.name)
                val skbFunItem = menuSkbFunsPreset[skbMenuMode]
                if (skbFunItem != null) {
                    mFunItems.add(skbFunItem)
                }
            }
            mCandidatesMenuAdapter.items = mFunItems
            mCandidatesMenuAdapter.notifyChanged()
        } else {
            val target = DecodingInfo.activeCandidateBar
            val lm = mRVCandidates.layoutManager as? LinearLayoutManager
            if (target > 0 && DecodingInfo.candidateSize > target && lm?.findFirstVisibleItemPosition() != target) {
                lm?.scrollToPosition(target)
            }
            showViewVisibility(mCandidatesDataContainer)
            // 候选栏右上角同一颗按钮：输入后箭头平滑旋转向上=展开候选；候选面板中向下=收起；
            // 联想状态=关闭联想；无输入时回到向下=收起键盘。
            val inCandidatesPanel = KeyboardManager.instance.currentContainer is CandidatesContainer
            val mode = when {
                DecodingInfo.isAssociate -> TopRightMode.CLEAR_ASSOCIATE
                inCandidatesPanel -> TopRightMode.COLLAPSE_CANDIDATES
                else -> TopRightMode.EXPAND_CANDIDATES
            }
            setTopRightMode(mode)
        }
        activeCandNo = 0
        // 只有候选内容/激活项真的变化时才 notify；重复刷新不再把正在按下的候选 View 重绑。
        mCandidatesAdapter.submitItems(
            if (DecodingInfo.isCandidatesEmpty) emptyList() else DecodingInfo.candidates,
            activeCandNo
        )
    }

    /**
     * 显示表情
     */
    fun showEmoji() {
        showViewVisibility(mCandidatesMenuContainer)
        mCandidatesMenuAdapter.items = listOf(menuSkbFunsPreset[SkbMenuMode.Emoticon]!!,menuSkbFunsPreset[SkbMenuMode.Emojicon]!!)
        mCandidatesMenuAdapter.notifyChanged()
        activeCandNo = 0
        mCandidatesAdapter.submitItems(DecodingInfo.candidates, activeCandNo)
    }

    /**
     * 更新激活的候选词
     */
    fun updateActiveCandidateNo(keyCode: Int) {
        if (!DecodingInfo.isCandidatesEmpty) {
            when(keyCode){
                KeyEvent.KEYCODE_DPAD_LEFT -> {
                    if(--activeCandNo <= 0) activeCandNo = 0
                }
                KeyEvent.KEYCODE_DPAD_RIGHT -> {
                    if(++activeCandNo > DecodingInfo.candidateSize) activeCandNo = DecodingInfo.candidateSize
                }
            }
            mCandidatesAdapter.submitItems(DecodingInfo.candidates, activeCandNo)
            mRVCandidates.layoutManager?.scrollToPosition(if(activeCandNo - 1 > 0) activeCandNo - 1 else 0 )
        }
    }

    /**
     * 获取激活的候选词
     */
    fun getActiveCandNo():Int {
        return if(activeCandNo > 0) activeCandNo -1 else 0
    }

    /**
     * 是否操作选词
     */
    fun isActiveCand():Boolean {
        return activeCandNo > 0
    }

    /**
     * 选择花漾字
     */
    fun showFlowerTypeface() {
        if(CustomConstant.flowerTypeface == FlowerTypefaceMode.Disabled) {
            mLlContainer.visibility = GONE
        } else {
            CustomConstant.flowerTypeface = FlowerTypefaceMode.Mars
            mFlowerType.text = "焱暒妏"
            mLlContainer.visibility = VISIBLE
        }
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val heightMeasure = MeasureSpec.makeMeasureSpec(instance.heightForCandidatesArea, MeasureSpec.EXACTLY)
        // 横屏平板分体键盘下键盘本体铺满全宽，候选栏/工具栏也必须铺满全宽；
        // 否则候选栏停在屏幕左侧 70%，右边留一块空白，候选和箭头都挤在左半屏。
        val barWidth = if (instance.isSplitKeyboardActive) instance.inputAreaWidth else instance.skbWidth
        val widthMeasure = MeasureSpec.makeMeasureSpec(barWidth, MeasureSpec.EXACTLY)
        super.onMeasure(widthMeasure, heightMeasure)
    }

    private fun showViewVisibility(candidatesContainer: View) {
        if(candidatesContainer === mCandidatesMenuContainer){
            mCandidatesMenuContainer.visibility = VISIBLE
            mCandidatesDataContainer.visibility = GONE
        } else {
            mCandidatesMenuContainer.visibility = GONE
            mCandidatesDataContainer.visibility = VISIBLE
        }
    }

    // 刷新主题
    fun updateTheme(textColor: Int) {
        initMenuView()
        initCandidateView()
        mCandidatesDataContainer.background = barBg()
        mCandidatesMenuContainer.background = barBg()
        (mRVCandidates as? FadeEdgeRecyclerView)?.setFadeAppearance(
            36f, DadaKeyboardSkin.barSurface(ThemeManager.activeTheme)
        )
        mIvMenuSetting.background = null
        mRightArrowBtn.background = null
        mIvMenuSetting.setLogoColor(ThemeManager.activeTheme.keyTextColor)
        mComposingView.setTextColor(DadaKeyboardSkin.mutedText(ThemeManager.activeTheme))
        mRightArrowBtn.drawable?.setTint(topRightTint())
        mCandidatesAdapter.submitItems(DecodingInfo.candidates, activeCandNo, force = true)
        mCandidatesMenuAdapter.notifyChanged()
        mFlowerType.setTextColor(textColor)
        mVoiceBanner?.let {
            it.setTextColor(ThemeManager.activeTheme.keyTextColor)
            it.background = barBg()
            if (it.visibility == VISIBLE) {
                it.bringToFront()
                mRightArrowBtn.bringToFront()
            }
        }
    }

    /** 候选栏内联语音横幅：只占用顶部候选栏区域，键盘和空格键保持可见可操作。 */
    private fun ensureVoiceBanner(): TextView {
        val existing = mVoiceBanner
        if (existing != null && existing.parent === this) return existing
        val tv = TextView(context).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(22), 0, dp(54), 0)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
            isClickable = true
            isFocusable = false
            visibility = GONE
        }
        addView(tv, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        mVoiceBanner = tv
        return tv
    }

    fun showVoiceBanner(text: String) {
        if (text.isEmpty()) {
            hideVoiceBanner()
            return
        }
        val tv = ensureVoiceBanner()
        tv.text = text
        tv.setTextColor(ThemeManager.activeTheme.keyTextColor)
        tv.background = barBg()
        tv.visibility = VISIBLE
        tv.bringToFront()
        if (::mRightArrowBtn.isInitialized) mRightArrowBtn.bringToFront()
    }

    fun hideVoiceBanner() {
        mVoiceBanner?.visibility = GONE
    }

    private enum class TopRightMode {
        CLOSE_KEYBOARD,
        EXPAND_CANDIDATES,
        COLLAPSE_CANDIDATES,
        CLEAR_ASSOCIATE
    }
}
