package com.dadashurufa.ime.shell.keyboard.container

import android.annotation.SuppressLint
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.view.Gravity
import android.view.KeyEvent
import android.view.View
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.SeekBar
import android.widget.Switch
import android.widget.TextView
import androidx.preference.PreferenceManager
import androidx.recyclerview.widget.ItemTouchHelper
import androidx.recyclerview.widget.GridLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.adapter.MenuAdapter
import com.dadashurufa.ime.shell.application.CustomConstant
import com.dadashurufa.ime.shell.data.menuSkbFunsPreset
import com.dadashurufa.ime.shell.data.theme.Theme
import com.dadashurufa.ime.shell.data.theme.ThemeManager.activeTheme
import com.dadashurufa.ime.shell.database.DataBaseKT
import com.dadashurufa.ime.shell.database.entry.SkbFun
import com.dadashurufa.ime.shell.entity.SkbFunItem
import com.dadashurufa.ime.shell.keyboard.DadaKeyboardSkin
import com.dadashurufa.ime.shell.manager.InputModeSwitcher
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.prefs.behavior.DoublePinyinSchemaMode
import com.dadashurufa.ime.shell.prefs.behavior.SkbMenuMode
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton
import com.dadashurufa.ime.shell.keyboard.InputView
import com.dadashurufa.ime.shell.keyboard.KeyboardManager
import com.dadashurufa.ime.shell.manager.layout.CustomGridLayoutManager
import com.dadashurufa.ime.shell.utils.DevicesUtils
import splitties.dimensions.dp
import java.util.Collections
import java.util.LinkedList

/**
 * 设置键盘容器
 *
 * 设置键盘、切换键盘界面容器。使用RecyclerView + GridLayoutManager。
 */
@SuppressLint("ViewConstructor")
class SettingsContainer(context: Context, inputView: InputView) : BaseContainer(context, inputView) {
    private var mRVMenuLayout: RecyclerView? = null
    private var mTheme: Theme? = null
    private var adapter:MenuAdapter? = null
    private var mSwitchTabs: LinearLayout? = null
    private var mSwitchGrid: RecyclerView? = null
    private var mSwitchCategoryAdapter: MenuAdapter? = null
    private var mSettingsTab = 0
    private var mCustomizeMode = false
    private var mMenuDisplayItems: MutableList<SkbFunItem> = mutableListOf()
    private var mMenuShown = false
    val funItems: MutableList<SkbFunItem> = LinkedList()   //键盘菜单对象
    init {
        initView(context)
    }

    private fun initView(context: Context) {
        mTheme = activeTheme
        mRVMenuLayout = RecyclerView(context)
        mRVMenuLayout!!.setHasFixedSize(true)
        mRVMenuLayout!!.setItemAnimator(null)
        mRVMenuLayout!!.setPadding(dp(4), dp(4), dp(4), dp(4))
        mRVMenuLayout!!.clipToPadding = false
        mRVMenuLayout!!.setLayoutManager(GridLayoutManager(context, MENU_COLUMNS))
        val layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT)
        mRVMenuLayout!!.layoutParams = layoutParams
        this.addView(mRVMenuLayout)
    }

    /**
     * 弹出键盘菜单：卡片样式与切换键盘/方案面板统一。
     * 默认 4 列 × 3 行（一行四个、三行，其余上下滑动查看）；
     * 第 3 行第 4 格固定「设置」，其左侧第 3 格固定「定制工具栏」。
     */
    fun showSettingsView() {
        funItems.clear()
        for(item in DataBaseKT.instance.skbFunDao().getAllMenu()){
            val skbMenuMode = menuSkbFunsPreset[SkbMenuMode.decode(item.name)]
            if(skbMenuMode != null)funItems.add(skbMenuMode)
        }
        // 设置页里的纯快捷开关同步补进 Logo 菜单（老安装的数据库没有这三项，这里按需补齐）
        for (extra in listOf(SkbMenuMode.QuickTranslate, SkbMenuMode.SymbolPair, SkbMenuMode.Association)) {
            if (funItems.none { it.skbMenuMode == extra }) {
                menuSkbFunsPreset[extra]?.let { funItems.add(it) }
            }
        }
        var others = funItems.filter {
            it.skbMenuMode != SkbMenuMode.Custom && it.skbMenuMode != SkbMenuMode.Settings
        }
        if (!mCustomizeMode) {
            // 已添加到顶部工具栏的按钮不在 Logo 菜单里重复出现；定制态才显示完整列表
            val barNames = DataBaseKT.instance.skbFunDao().getALlBarMenu().map { it.name }.toSet()
            others = others.filter { it.skbMenuMode.name !in barNames }
        }
        val customItem = funItems.firstOrNull { it.skbMenuMode == SkbMenuMode.Custom }
            ?: menuSkbFunsPreset[SkbMenuMode.Custom]
        val settingsItem = funItems.firstOrNull { it.skbMenuMode == SkbMenuMode.Settings }
            ?: menuSkbFunsPreset[SkbMenuMode.Settings]
        val displayItems = ArrayList<SkbFunItem>(funItems.size + 2)
        displayItems.addAll(others.take(PINNED_START))
        if (customItem != null) displayItems.add(customItem)
        if (settingsItem != null) displayItems.add(settingsItem)
        displayItems.addAll(others.drop(PINNED_START))
        mMenuDisplayItems = displayItems
        val theme = activeTheme

        removeAllViews()
        val root = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT)
            setPadding(dp(8), dp(6), dp(8), dp(6))
        }
        val card = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            background = menuCardBackground(theme)
            setPadding(dp(4), dp(4), dp(4), dp(4))
            layoutParams = LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT)
        }
        val grid = RecyclerView(context).apply {
            setHasFixedSize(true)
            setItemAnimator(null)
            clipToPadding = false
            overScrollMode = View.OVER_SCROLL_NEVER
            isVerticalScrollBarEnabled = false
            setPadding(dp(2), dp(2), dp(2), dp(2))
            layoutManager = GridLayoutManager(context, MENU_COLUMNS)
            layoutParams = LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT)
        }
        mRVMenuLayout = grid
        adapter = MenuAdapter(context, mMenuDisplayItems, flatTiles = true)
        adapter?.entranceCount = MENU_COLUMNS * VISIBLE_ROWS
        if (!mMenuShown) {
            adapter?.playEntrance()
            mMenuShown = true
        }
        adapter?.setOnItemClickLitener { _: RecyclerView.Adapter<*>?, _: View?, position: Int ->
            val item = mMenuDisplayItems.getOrNull(position) ?: return@setOnItemClickLitener
            if (mCustomizeMode) {
                // 定制态点已添加按钮：从工具栏移除并回到菜单；未添加则加入工具栏
                toggleToolbarItem(item.skbMenuMode)
                adapter?.notifyDataSetChanged()
                inputView.updateCandidateBar()
                return@setOnItemClickLitener
            }
            val mode = item.skbMenuMode
            inputView.onSettingsMenuClick(mode)
            // 开/关型按钮：切换后保持菜单打开。
            // 大部分开关只需局部刷新（保留滚动位置）；但深色模式/数字行/候选符号/助记/单手/悬浮
            // 等会 clearKeyboard() 重建键盘并切走容器（旧 SettingsContainer 被销毁/替换），
            // 此前分支只切回 SETTINGS 却没调用 showSettingsView()，新容器是空的 → 菜单空白。
            if (isToggleMode(mode)) {
                val cur = KeyboardManager.instance.currentContainer
                if (cur !== this) {
                    if (cur !is SettingsContainer) {
                        KeyboardManager.instance.switchKeyboard(KeyboardManager.KeyboardType.SETTINGS)
                    }
                    (KeyboardManager.instance.currentContainer as? SettingsContainer)?.let { fresh ->
                        if (fresh !== this) {
                            fresh.setNormalMode()
                            fresh.showSettingsView()
                        }
                    }
                } else {
                    adapter?.notifyDataSetChanged()
                }
                inputView.updateCandidateBar()
                return@setOnItemClickLitener
            }
        }
        grid.setAdapter(adapter)

        // 卡片只露出 3 行高度：每格高度 = 卡片可用高度 / 3，其余按钮往下滑动查看
        val fitCells = Runnable {
            val avail = grid.height - grid.paddingTop - grid.paddingBottom
            if (avail > 0) {
                val cell = (avail / VISIBLE_ROWS).coerceAtLeast(1)
                if (adapter?.cellHeightPx != cell) {
                    adapter?.cellHeightPx = cell
                    adapter?.notifyDataSetChanged()
                }
            }
        }
        grid.addOnLayoutChangeListener { _view, l, t, r, b, ol, ot, or, ob ->
            if ((r - l) != (or - ol) || (b - t) != (ob - ot)) grid.post(fitCells)
        }
        grid.post(fitCells)
        card.addView(grid, LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        root.addView(card)
        addView(root)
        requestLayout()
        // 卡片入场：轻微淡入上浮
        root.alpha = 0f
        root.translationY = dp(8).toFloat()
        root.animate().alpha(1f).translationY(0f).setDuration(190L)
            .setInterpolator(android.view.animation.DecelerateInterpolator(1.8f)).start()
    }

    /** 菜单 / 二级面板统一使用的圆角卡片底：主题磁贴色 + 极淡描边。 */
    private fun menuCardBackground(theme: Theme): GradientDrawable = GradientDrawable().apply {
        cornerRadius = dp(18).toFloat()
        setColor(DadaKeyboardSkin.tileFill(theme, false))
        setStroke(dp(1), DadaKeyboardSkin.withAlpha(theme.keyTextColor, 0x14))
    }

    private fun isToggleMode(mode: SkbMenuMode): Boolean = when (mode) {
        SkbMenuMode.DarkTheme, SkbMenuMode.NumberRow, SkbMenuMode.JianFan,
        SkbMenuMode.LockEnglish, SkbMenuMode.SymbolShow, SkbMenuMode.Mnemonic,
        SkbMenuMode.EmojiInput, SkbMenuMode.OneHanded, SkbMenuMode.FlowerTypeface,
        SkbMenuMode.FloatKeyboard, SkbMenuMode.QuickTranslate,
        SkbMenuMode.SymbolPair, SkbMenuMode.Association -> true
        else -> false
    }

    /** 工具条收藏加入/移除：定制态点按钮、或点 +/− 角标都走同一逻辑。 */
    private fun toggleToolbarItem(mode: SkbMenuMode) {
        val barMenu = DataBaseKT.instance.skbFunDao().getBarMenu(mode.name)
        if (barMenu == null) {
            DataBaseKT.instance.skbFunDao().insert(SkbFun(name = mode.name, isKeep = 1))
        } else {
            DataBaseKT.instance.skbFunDao().delete(SkbFun(name = mode.name, isKeep = 1))
        }
    }

    // ===================== 快捷功能内联面板（不跳设置页） =====================

    private fun showQuickPanel(title: String, buildContent: (LinearLayout) -> Unit) {
        removeAllViews()
        val theme = activeTheme
        val root = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT)
            setPadding(dp(8), dp(6), dp(8), dp(6))
        }
        val card = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            background = menuCardBackground(theme)
            setPadding(dp(14), dp(8), dp(14), dp(10))
            layoutParams = LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT)
        }
        val header = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, 0, 0, dp(2))
        }
        val back = ImageView(context).apply {
            setImageResource(R.drawable.ic_chevron_left)
            setImageTintList(ColorStateList.valueOf(theme.keyTextColor))
            scaleType = ImageView.ScaleType.FIT_CENTER
            setPadding(dp(6), dp(6), dp(6), dp(6))
            contentDescription = "返回"
            setOnClickListener { showSettingsView() }
        }
        val titleView = TextView(context).apply {
            text = title
            textSize = 15f
            setTypeface(Typeface.DEFAULT, Typeface.BOLD)
            setTextColor(theme.keyTextColor)
            gravity = Gravity.CENTER_VERTICAL
            includeFontPadding = false
            maxLines = 1
        }
        header.addView(back, LinearLayout.LayoutParams(dp(32), dp(32)))
        header.addView(titleView, LinearLayout.LayoutParams(0, dp(32), 1f))
        card.addView(header)
        buildContent(card)
        root.addView(card)
        addView(root)
        requestLayout()
        root.alpha = 0f
        root.translationY = dp(6).toFloat()
        root.animate().alpha(1f).translationY(0f).setDuration(170L)
            .setInterpolator(android.view.animation.DecelerateInterpolator(1.6f)).start()
    }

    private fun addSwitchRow(
        parent: LinearLayout,
        title: String,
        sub: String,
        checked: Boolean,
        onChange: (Boolean) -> Unit
    ): Switch {
        val sp = PreferenceManager.getDefaultSharedPreferences(context)
        val row = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = dp(52)
        }
        val texts = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }
        val tvTitle = TextView(context).apply {
            text = title
            textSize = 14.5f
            setTextColor(activeTheme.keyTextColor)
        }
        val tvSub = TextView(context).apply {
            text = sub
            textSize = 11.5f
            setTextColor(DadaKeyboardSkin.mutedText(activeTheme))
            setPadding(0, dp(2), 0, 0)
        }
        texts.addView(tvTitle)
        texts.addView(tvSub)
        val sw = Switch(context).apply {
            this.isChecked = checked
            setOnCheckedChangeListener { _, value -> onChange(value) }
        }
        row.addView(texts, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        row.addView(sw, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        parent.addView(row, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        return sw
    }

    private fun addSliderRow(
        parent: LinearLayout,
        title: String,
        label: String,
        max: Int,
        progress: Int,
        labelOf: ((Int) -> String)? = null,
        onStop: ((Int) -> Unit)? = null,
        onChange: (Int) -> Unit
    ): SeekBar {
        val wrap = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(0, dp(4), 0, dp(4))
        }
        val head = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val tvTitle = TextView(context).apply {
            text = title
            textSize = 13.5f
            setTextColor(activeTheme.keyTextColor)
        }
        val tvVal = TextView(context).apply {
            text = label
            textSize = 12f
            setTextColor(activeTheme.accentKeyBackgroundColor)
            gravity = Gravity.END
        }
        head.addView(tvTitle, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        head.addView(tvVal, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        val bar = SeekBar(context).apply {
            this.max = max
            this.progress = progress
            setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(seekBar: SeekBar?, p: Int, fromUser: Boolean) {
                    if (fromUser) {
                        labelOf?.let { tvVal.text = it(p) }
                        onChange(p)
                    }
                }
                override fun onStartTrackingTouch(seekBar: SeekBar?) {}
                override fun onStopTrackingTouch(seekBar: SeekBar?) {
                    seekBar?.let { onStop?.invoke(it.progress) }
                }
            })
        }
        wrap.addView(head)
        wrap.addView(bar, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(34)))
        parent.addView(wrap)
        return bar
    }

    /** 按键效果：按键音效/振动直接在本面板里调，读写与设置页同一份 SharedPreferences。 */
    fun showFeedbackPanel() {
        val sp = PreferenceManager.getDefaultSharedPreferences(context)
        // 与设置页（Web 设置 › 按键效果）保持同一套语义：只有 0..100 两根滑杆，
        // 默认 0 = 关闭，不再出现「开关 + 档位」两套互相打架的控件。
        val soundLabel = { v: Int ->
            when {
                v <= 0 -> "关闭"
                v <= 25 -> "较小"
                v <= 55 -> "适中"
                v <= 80 -> "较大"
                else -> "最大"
            }
        }
        val vibrateLabel = { v: Int ->
            when {
                v <= 0 -> "关闭"
                v <= 25 -> "较弱"
                v <= 55 -> "适中"
                v <= 80 -> "较强"
                else -> "强劲"
            }
        }
        showQuickPanel("按键效果") { card ->
            val soundNow = sp.getInt("key_press_vibration_amplitude", 0).coerceIn(0, 100)
            addSliderRow(
                card, "按键音量",
                soundLabel(soundNow),
                100, soundNow,
                labelOf = soundLabel,
                onStop = { if (it > 0) DevicesUtils.tryPlayKeyDown(KeyEvent.KEYCODE_A) }
            ) { v ->
                sp.edit().putInt("key_press_vibration_amplitude", v.coerceIn(0, 100)).apply()
            }
            val randomNow = sp.getBoolean("key_press_sound_random", true)
            addSwitchRow(
                card,
                "随机音色",
                "每次按键音高略有变化，更有节奏；只在按键音量开启时生效",
                randomNow
            ) { checked -> sp.edit().putBoolean("key_press_sound_random", checked).apply() }
            val vibNow = sp.getInt("key_press_sound_volume", 0).coerceIn(0, 100)
            addSliderRow(
                card, "振动强度",
                vibrateLabel(vibNow),
                100, vibNow,
                labelOf = vibrateLabel,
                onStop = { if (it > 0) DevicesUtils.tryVibrate(this) }
            ) { v ->
                sp.edit().putInt("key_press_sound_volume", v.coerceIn(0, 100)).apply()
            }
            val tip = TextView(context).apply {
                text = "滑到 0 即关闭，松手试听/试振；与设置 › 按键效果同步"
                textSize = 11f
                setTextColor(DadaKeyboardSkin.mutedText(activeTheme))
                setPadding(0, dp(4), 0, 0)
            }
            card.addView(tip)
        }
    }

    /** 手写设置：笔画粗细 / 识别灵敏度内联调整，不再跳转设置页。 */
    fun showHandwritingPanel() {
        val sp = PreferenceManager.getDefaultSharedPreferences(context)
        showQuickPanel("手写设置") { card ->
            val drawLabels = arrayOf("很细", "细", "适中", "粗", "很粗")
            var width = sp.getInt("hand_writing_width", 35).coerceIn(0, 100)
            var speed = sp.getInt("hand_writing_speed", 500).coerceIn(300, 1300)
            addSliderRow(
                card, "笔画粗细",
                drawLabels[(width / 25).coerceIn(0, 4)], 20, width / 5
            ) { p ->
                width = (p * 5).coerceIn(0, 100)
                sp.edit().putInt("hand_writing_width", width).apply()
            }
            addSliderRow(
                card, "识别灵敏度",
                "${speed} ms", 10, ((speed - 300) / 100).coerceIn(0, 10)
            ) { p ->
                speed = 300 + p * 100
                sp.edit().putInt("hand_writing_speed", speed).apply()
            }
            val tip = TextView(context).apply {
                text = "与设置 › 手写设置同步；数值越大停顿越久再识别"
                textSize = 11f
                setTextColor(DadaKeyboardSkin.mutedText(activeTheme))
                setPadding(0, dp(4), 0, 0)
            }
            card.addView(tip)
        }
    }

    private companion object {
        const val MENU_COLUMNS = 4
        const val VISIBLE_ROWS = 3
        const val PINNED_START = 10
    }

    fun setNormalMode() {
        mCustomizeMode = false
        mSettingsTab = 0
        mMenuShown = false
    }

    fun enableDragItem(enable: Boolean) {
        if (enable) {
            // 定制工具栏需要完整的全部功能列表，回到「常用功能」页可拖动排序
            mCustomizeMode = true
            mSettingsTab = 0
            showSettingsView()
            val itemTouchHelper = ItemTouchHelper(object : ItemTouchHelper.Callback() {
                override fun getMovementFlags(recyclerView: RecyclerView, viewHolder: RecyclerView.ViewHolder): Int {
                    return makeMovementFlags(ItemTouchHelper.UP or ItemTouchHelper.DOWN or ItemTouchHelper.START or ItemTouchHelper.END, 0)
                }
                override fun onMove(recyclerView: RecyclerView, oldHolder: RecyclerView.ViewHolder, targetHolder: RecyclerView.ViewHolder): Boolean {
                    //使用集合工具类Collections，分别把中间所有的item的位置重新交换
                    val fromPosition: Int = oldHolder.bindingAdapterPosition //得到拖动ViewHolder的position
                    val toPosition: Int = targetHolder.bindingAdapterPosition //得到目标ViewHolder的position
                    // 第 3 行第 3/4 格（定制工具栏、设置）位置固定，不参与拖拽交换
                    if (fromPosition < 0 || toPosition < 0) return false
                    if (fromPosition >= PINNED_START || toPosition >= PINNED_START) return false
                    if (fromPosition < toPosition) {
                        for (i in fromPosition until toPosition) {
                            Collections.swap(mMenuDisplayItems, i, i + 1)
                        }
                    } else {
                        for (i in fromPosition downTo toPosition + 1) {
                            Collections.swap(mMenuDisplayItems, i, i - 1)
                        }
                    }
                    adapter?.notifyItemMoved(fromPosition, toPosition)
                    mMenuDisplayItems.forEachIndexed {index, item ->
                        DataBaseKT.instance.skbFunDao().update(SkbFun(name = item.skbMenuMode.name, isKeep = 0, position = index))
                    }
                    return true
                }

                override fun onSwiped(viewHolder: RecyclerView.ViewHolder, direction: Int) {}

                override fun canDropOver(recyclerView: RecyclerView, current: RecyclerView.ViewHolder, target: RecyclerView.ViewHolder) = true

                override fun isLongPressDragEnabled() = false
            })

            adapter?.dragOverListener = object : MenuAdapter.DragOverListener {
                override fun startDragItem(holder: RecyclerView.ViewHolder) {
                    itemTouchHelper.startDrag(holder)
                }
                override fun onOptionClick(parent: RecyclerView.Adapter<*>?, v: SkbFunItem, position: Int) {
                    toggleToolbarItem(v.skbMenuMode)
                    inputView.updateCandidateBar()
                    adapter?.notifyDataSetChanged()
                }
            }
            itemTouchHelper.attachToRecyclerView(mRVMenuLayout)
        } else {
            adapter?.dragOverListener = null
        }
        adapter?.notifyDataSetChanged()
    }

    private val doubleModes = listOf(
        DoublePinyinSchemaMode.flypy,
        DoublePinyinSchemaMode.natural,
        DoublePinyinSchemaMode.abc,
        DoublePinyinSchemaMode.mspy,
        DoublePinyinSchemaMode.sogou,
        DoublePinyinSchemaMode.ziguang,
        DoublePinyinSchemaMode.shoudao
    )
    private val doubleNames = listOf("小鹤双拼", "自然码", "智能ABC", "微软双拼", "搜狗双拼", "紫光双拼", "首道双拼")
    private var mSwitchCategory = 0

    /**
     * 切换键盘：顶部按「全拼 / 双拼 / 五笔 / 笔画 / 手写」分类，下方只展示当前分类的方案，
     * 避免平铺 13 项导致分类混乱、按钮被压缩。
     */
    fun showSkbSelelctModeView(keepCategory: Boolean = false) {
        val rimeValue = AppPrefs.getInstance().internal.pinyinModeRime.getValue()
        val doubleLayout = doubleLayoutOf(rimeValue)
        val currentDouble = AppPrefs.getInstance().input.doublePYSchemaMode.getValue()
        if (!keepCategory) {
            mSwitchCategory = when {
                (CustomConstant.isT9DoubleSchema(rimeValue) || CustomConstant.isT14DoubleSchema(rimeValue)) -> 1
                rimeValue.startsWith(CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY) -> 1
                rimeValue == CustomConstant.SCHEMA_ZH_WUBI -> 2
                rimeValue == CustomConstant.SCHEMA_ZH_STROKE -> 3
                rimeValue == CustomConstant.SCHEMA_ZH_HANDWRITING -> 4
                else -> 0
            }
        }
        removeAllViews()
        val wrapper = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT)
            setPadding(dp(8), dp(6), dp(8), dp(6))
        }
        val card = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT)
            background = menuCardBackground(activeTheme)
            setPadding(dp(6), dp(6), dp(6), dp(6))
        }
        mSwitchTabs = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(36))
            setPadding(dp(4), dp(2), dp(4), dp(2))
        }
        mSwitchGrid = RecyclerView(context).apply {
            setHasFixedSize(true)
            setItemAnimator(null)
            overScrollMode = View.OVER_SCROLL_NEVER
            isVerticalScrollBarEnabled = false
            setPadding(dp(2), dp(4), dp(2), dp(2))
            clipToPadding = false
            layoutManager = GridLayoutManager(context, 3)
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f)
        }
        card.addView(mSwitchTabs)
        if (mSwitchCategory == 1) {
            // 全键双拼 / 九键双拼 / 14键双拼 是双拼页内的二级布局分类，用分段控件与下方 7 套方案按钮区分层级。
            
            val seg = LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(32)).apply {
                    setMargins(dp(6), dp(0), dp(6), dp(2))
                }
                setPadding(dp(2), dp(2), dp(2), dp(2))
                background = GradientDrawable().apply {
                    cornerRadius = dp(10).toFloat()
                    setColor(DadaKeyboardSkin.withAlpha(activeTheme.keyTextColor, 0x10))
                }
            }
            listOf("全键双拼" to 0, "九键双拼" to 1, "14键双拼" to 2).forEach { (title, layout) ->
                val selected = doubleLayout == layout
                val tv = TextView(context).apply {
                    text = title
                    gravity = Gravity.CENTER
                    textSize = 12f
                    setTypeface(typeface, if (selected) Typeface.BOLD else Typeface.NORMAL)
                    layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f)
                    background = if (selected) GradientDrawable().apply {
                        cornerRadius = dp(8).toFloat()
                        setColor(activeTheme.keyBackgroundColor)
                    } else null
                    setTextColor(
                        if (selected) activeTheme.accentKeyBackgroundColor
                        else DadaKeyboardSkin.withAlpha(activeTheme.keyTextColor, 0xB0)
                    )
                    setOnClickListener {
                        if (doubleLayout != layout) onDoubleLayoutClick(layout)
                    }
                }
                seg.addView(tv)
            }
            card.addView(seg)
        }
        card.addView(mSwitchGrid)
        wrapper.addView(card)
        addView(wrapper)

        val titles = listOf("全拼", "双拼", "五笔", "笔画", "手写")
        mSwitchTabs!!.removeAllViews()
        titles.forEachIndexed { index, title ->
            val tv = TextView(context).apply {
                text = title
                gravity = Gravity.CENTER
                textSize = 12f
                setTypeface(typeface, if (index == mSwitchCategory) Typeface.BOLD else Typeface.NORMAL)
                layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f).apply {
                    setMargins(dp(3), dp(1), dp(3), dp(1))
                }
                background = GradientDrawable().apply {
                    cornerRadius = dp(9).toFloat()
                    setColor(if (index == mSwitchCategory) DadaKeyboardSkin.candidateActiveBg(activeTheme) else 0x00000000)
                }
                setTextColor(if (index == mSwitchCategory) activeTheme.accentKeyBackgroundColor else DadaKeyboardSkin.withAlpha(activeTheme.keyTextColor, 0xB0))
                setOnClickListener {
                    mSwitchCategory = index
                    showSkbSelelctModeView(keepCategory = true)
                }
            }
            mSwitchTabs!!.addView(tv)
        }
        refreshSwitchGrid(rimeValue, currentDouble)
        requestLayout()
        // 与主菜单一致：面板轻淡入上浮
        wrapper.alpha = 0f
        wrapper.translationY = dp(8).toFloat()
        wrapper.animate().alpha(1f).translationY(0f).setDuration(180L)
            .setInterpolator(android.view.animation.DecelerateInterpolator(1.8f)).start()
    }

    private fun refreshSwitchGrid(rimeValue: String, currentDouble: DoublePinyinSchemaMode) {
        val doubleLayout = doubleLayoutOf(rimeValue)
        val items: MutableList<SkbFunItem> = mutableListOf()
        val selectProvider: (Int, SkbFunItem) -> Boolean
        when (mSwitchCategory) {
            0 -> {
                items.add(SkbFunItem("中文全键", R.drawable.selece_input_mode_py26, SkbMenuMode.Pinyin26Jian))
                items.add(SkbFunItem("中文九键", R.drawable.selece_input_mode_py9, SkbMenuMode.PinyinT9))
                selectProvider = { _, item -> isMainModeSelected(rimeValue, item.skbMenuMode) }
            }
            1 -> {
                // 布局（全键/九键）已在上方分段控件选择；这里只展示 7 套双拼方案。
                doubleModes.forEachIndexed { index, _ ->
                    items.add(SkbFunItem(doubleNames[index], R.drawable.selece_input_mode_dpy26, SkbMenuMode.Pinyin26Double))
                }
                selectProvider = { index, _ -> doubleModes[index] == currentDouble }
            }
            2 -> {
                items.add(SkbFunItem(mContext.getString(R.string.keyboard_name_wubi), R.drawable.selece_input_mode_py26, SkbMenuMode.PinyinWubi))
                selectProvider = { _, item -> isMainModeSelected(rimeValue, item.skbMenuMode) }
            }
            3 -> {
                items.add(SkbFunItem(mContext.getString(R.string.keyboard_name_stroke), R.drawable.selece_input_mode_stroke, SkbMenuMode.PinyinStroke))
                selectProvider = { _, item -> isMainModeSelected(rimeValue, item.skbMenuMode) }
            }
            else -> {
                items.add(SkbFunItem(mContext.getString(R.string.keyboard_name_hand), R.drawable.selece_input_mode_handwriting, SkbMenuMode.PinyinHandWriting))
                selectProvider = { _, item -> isMainModeSelected(rimeValue, item.skbMenuMode) }
            }
        }
        // 二级面板与 Logo 菜单同一套卡片扁平样式：无整块磁贴底，选中项强调色 + 淡染圆角底
        val gridAdapter = MenuAdapter(context, items, selectProvider, flatTiles = true)
        gridAdapter.cellHeightPx = dp(66)
        gridAdapter.entranceCount = 9
        gridAdapter.playEntrance()
        gridAdapter.setOnItemClickLitener { _: RecyclerView.Adapter<*>?, _: View?, position: Int ->
            if (mSwitchCategory == 1) {
                onDoubleSchemaClick(
                    doubleModes[position],
                    doubleLayout
                )
            } else {
                onKeyboardMenuClick(items[position])
            }
        }
        mSwitchGrid!!.adapter = gridAdapter
        mSwitchCategoryAdapter = gridAdapter
    }

    private fun isMainModeSelected(rimeValue: String, mode: SkbMenuMode): Boolean = when (mode) {
        SkbMenuMode.Pinyin26Jian -> rimeValue == CustomConstant.SCHEMA_ZH_QWERTY
        SkbMenuMode.Pinyin26Double -> rimeValue.startsWith(CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY)
        SkbMenuMode.PinyinT9 -> rimeValue == CustomConstant.SCHEMA_ZH_T9
        SkbMenuMode.PinyinWubi -> rimeValue == CustomConstant.SCHEMA_ZH_WUBI
        SkbMenuMode.PinyinStroke -> rimeValue == CustomConstant.SCHEMA_ZH_STROKE
        SkbMenuMode.PinyinHandWriting -> rimeValue == CustomConstant.SCHEMA_ZH_HANDWRITING
        else -> false
    }

    private fun doubleLayoutOf(rime: String): Int = when {
        CustomConstant.isT9DoubleSchema(rime) -> 1
        CustomConstant.isT14DoubleSchema(rime) -> 2
        else -> 0
    }

    private fun onDoubleLayoutClick(layout: Int) {
        val mode = AppPrefs.getInstance().input.doublePYSchemaMode.getValue()
        InputModeSwitcher.switchModeForSetting(
            Pair(
                when (layout) {
                    1 -> InputModeSwitcher.MASK_SKB_LAYOUT_T9_PINYIN
                    2 -> InputModeSwitcher.MASK_SKB_LAYOUT_14_PINYIN
                    else -> InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_PINYIN
                },
                when (layout) {
                    1 -> CustomConstant.SCHEMA_ZH_T9_DOUBLE_FLYPY + mode.name
                    2 -> CustomConstant.SCHEMA_ZH_T14_DOUBLE_FLYPY + mode.name
                    else -> CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + mode.name
                }
            )
        )
        inputView.resetToIdleState()
        // 布局是双拼页内二级分类：切换后保持切换面板打开，方便继续选择/确认 7 套双拼方案。
        KeyboardManager.instance.switchKeyboard(KeyboardManager.KeyboardType.SETTINGS)
        (KeyboardManager.instance.currentContainer as? SettingsContainer)?.showDoubleLayoutPanel()
        inputView.updateCandidateBar()
    }

    /** 重新构建面板后仍回到「双拼」分类（切换布局会清空容器缓存，新实例默认在全拼页）。 */
    private fun showDoubleLayoutPanel() {
        mSwitchCategory = 1
        showSkbSelelctModeView(keepCategory = true)
    }

    private fun onDoubleSchemaClick(mode: DoublePinyinSchemaMode, layout: Int = 0) {
        val prefs = AppPrefs.getInstance()
        prefs.input.doublePYSchemaMode.setValue(mode)
        prefs.input.doublePYSchemaMode.fireChange()
        InputModeSwitcher.switchModeForSetting(
            Pair(
                when (layout) {
                    1 -> InputModeSwitcher.MASK_SKB_LAYOUT_T9_PINYIN
                    2 -> InputModeSwitcher.MASK_SKB_LAYOUT_14_PINYIN
                    else -> InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_PINYIN
                },
                when (layout) {
                    1 -> CustomConstant.SCHEMA_ZH_T9_DOUBLE_FLYPY + mode.name
                    2 -> CustomConstant.SCHEMA_ZH_T14_DOUBLE_FLYPY + mode.name
                    else -> CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + mode.name
                }
            )
        )
        inputView.resetToIdleState()
    }

    private fun onKeyboardMenuClick(data: SkbFunItem) {
        val currentDouble = AppPrefs.getInstance().input.doublePYSchemaMode.getValue()
        val value = when (data.skbMenuMode) {
            SkbMenuMode.Pinyin26Jian -> Pair(InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_PINYIN, CustomConstant.SCHEMA_ZH_QWERTY)
            SkbMenuMode.Pinyin26Double -> Pair(InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_PINYIN, CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + currentDouble.name)
            SkbMenuMode.PinyinT9 -> Pair(InputModeSwitcher.MASK_SKB_LAYOUT_T9_PINYIN, CustomConstant.SCHEMA_ZH_T9)
            SkbMenuMode.PinyinWubi -> Pair(InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_PINYIN, CustomConstant.SCHEMA_ZH_WUBI)
            SkbMenuMode.PinyinStroke -> Pair(InputModeSwitcher.MASK_SKB_LAYOUT_STROKE, CustomConstant.SCHEMA_ZH_STROKE)
            SkbMenuMode.PinyinHandWriting -> Pair(InputModeSwitcher.MASK_SKB_LAYOUT_HANDWRITING, CustomConstant.SCHEMA_ZH_HANDWRITING)
            else -> return
        }
        InputModeSwitcher.switchModeForSetting(value)
        inputView.resetToIdleState()
    }
}