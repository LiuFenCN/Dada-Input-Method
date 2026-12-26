package com.dadashurufa.ime.shell.keyboard.container

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.view.Gravity
import android.view.View
import android.widget.LinearLayout
import android.widget.TextView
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
     * 弹出键盘设置界面
     */
    fun showSettingsView() {
        funItems.clear()
        for(item in DataBaseKT.instance.skbFunDao().getAllMenu()){
            val skbMenuMode = menuSkbFunsPreset[SkbMenuMode.decode(item.name)]
            if(skbMenuMode != null)funItems.add(skbMenuMode)
        }
        if (mRVMenuLayout?.parent == null) {
            removeAllViews()
            addView(mRVMenuLayout)
        }
        mRVMenuLayout!!.layoutManager = GridLayoutManager(context, MENU_COLUMNS)
        adapter = MenuAdapter(context, funItems)
        adapter?.setOnItemClickLitener { _: RecyclerView.Adapter<*>?, _: View?, position: Int ->
            val mode = funItems[position].skbMenuMode
            inputView.onSettingsMenuClick(mode)
            // 开/关型按钮：切换后保持菜单打开并刷新开/关状态，用户可再次点击关闭
            if (isToggleMode(mode)) {
                KeyboardManager.instance.switchKeyboard(KeyboardManager.KeyboardType.SETTINGS)
                (KeyboardManager.instance.currentContainer as? SettingsContainer)?.showSettingsView()
                inputView.updateCandidateBar()
            }
        }
        mRVMenuLayout!!.setAdapter(adapter)
        requestLayout()
    }

    private fun isToggleMode(mode: SkbMenuMode): Boolean = when (mode) {
        SkbMenuMode.DarkTheme, SkbMenuMode.NumberRow, SkbMenuMode.JianFan,
        SkbMenuMode.LockEnglish, SkbMenuMode.SymbolShow, SkbMenuMode.Mnemonic,
        SkbMenuMode.EmojiInput, SkbMenuMode.OneHanded, SkbMenuMode.FlowerTypeface,
        SkbMenuMode.FloatKeyboard -> true
        else -> false
    }

    private companion object {
        const val MENU_COLUMNS = 4
    }

    fun enableDragItem(enable: Boolean) {
        if (enable) {
            val itemTouchHelper = ItemTouchHelper(object : ItemTouchHelper.Callback() {
                override fun getMovementFlags(recyclerView: RecyclerView, viewHolder: RecyclerView.ViewHolder): Int {
                    return makeMovementFlags(ItemTouchHelper.UP or ItemTouchHelper.DOWN or ItemTouchHelper.START or ItemTouchHelper.END, 0)
                }
                override fun onMove(recyclerView: RecyclerView, oldHolder: RecyclerView.ViewHolder, targetHolder: RecyclerView.ViewHolder): Boolean {
                    //使用集合工具类Collections，分别把中间所有的item的位置重新交换
                    val fromPosition: Int = oldHolder.bindingAdapterPosition //得到拖动ViewHolder的position
                    val toPosition: Int = targetHolder.bindingAdapterPosition //得到目标ViewHolder的position
                    if (fromPosition < toPosition) {
                        for (i in fromPosition until toPosition) {
                            Collections.swap(funItems, i, i + 1)
                        }
                    } else {
                        for (i in fromPosition downTo toPosition + 1) {
                            Collections.swap(funItems, i, i - 1)
                        }
                    }
                    adapter?.notifyItemMoved(fromPosition, toPosition)
                    funItems.forEachIndexed {index, item ->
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
                    val barMenu = DataBaseKT.instance.skbFunDao().getBarMenu(v.skbMenuMode.name)
                    if(barMenu == null){
                        DataBaseKT.instance.skbFunDao().insert(SkbFun(name = v.skbMenuMode.name, isKeep = 1))
                    } else {
                        DataBaseKT.instance.skbFunDao().delete(SkbFun(name = v.skbMenuMode.name, isKeep = 1))
                    }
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
        val currentDouble = AppPrefs.getInstance().input.doublePYSchemaMode.getValue()
        if (!keepCategory) {
            mSwitchCategory = when {
                CustomConstant.isT9DoubleSchema(rimeValue) -> 1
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
            setPadding(dp(4), dp(4), dp(4), dp(4))
            clipToPadding = false
            layoutManager = GridLayoutManager(context, 3)
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f)
        }
        wrapper.addView(mSwitchTabs)
        if (mSwitchCategory == 1) {
            // 全键双拼 / 九键双拼是双拼页内的二级布局分类，用分段控件与下方 7 套方案按钮区分层级。
            val isT9Layout = CustomConstant.isT9DoubleSchema(rimeValue)
            val seg = LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(32)).apply {
                    setMargins(dp(10), dp(0), dp(10), dp(2))
                }
                setPadding(dp(2), dp(2), dp(2), dp(2))
                background = GradientDrawable().apply {
                    cornerRadius = dp(10).toFloat()
                    setColor(DadaKeyboardSkin.tileFill(activeTheme, false))
                }
            }
            listOf("全键双拼" to false, "九键双拼" to true).forEach { (title, t9) ->
                val selected = isT9Layout == t9
                val tv = TextView(context).apply {
                    text = title
                    gravity = Gravity.CENTER
                    textSize = 12f
                    setTypeface(typeface, if (selected) Typeface.BOLD else Typeface.NORMAL)
                    layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, 1f)
                    background = if (selected) GradientDrawable().apply {
                        cornerRadius = dp(8).toFloat()
                        setColor(activeTheme.accentKeyBackgroundColor)
                    } else null
                    setTextColor(
                        if (selected) activeTheme.accentKeyTextColor
                        else DadaKeyboardSkin.withAlpha(activeTheme.keyTextColor, 0xB0)
                    )
                    setOnClickListener {
                        if (isT9Layout != t9) onDoubleLayoutClick(t9)
                    }
                }
                seg.addView(tv)
            }
            wrapper.addView(seg)
        }
        wrapper.addView(mSwitchGrid)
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
    }

    private fun refreshSwitchGrid(rimeValue: String, currentDouble: DoublePinyinSchemaMode) {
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
        val gridAdapter = MenuAdapter(context, items, selectProvider)
        gridAdapter.setOnItemClickLitener { _: RecyclerView.Adapter<*>?, _: View?, position: Int ->
            if (mSwitchCategory == 1) {
                onDoubleSchemaClick(
                    doubleModes[position],
                    CustomConstant.isT9DoubleSchema(rimeValue)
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

    private fun onDoubleLayoutClick(t9: Boolean) {
        val mode = AppPrefs.getInstance().input.doublePYSchemaMode.getValue()
        InputModeSwitcher.switchModeForSetting(
            Pair(
                if (t9) InputModeSwitcher.MASK_SKB_LAYOUT_T9_PINYIN
                else InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_PINYIN,
                if (t9) CustomConstant.SCHEMA_ZH_T9_DOUBLE_FLYPY + mode.name
                else CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + mode.name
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

    private fun onDoubleSchemaClick(mode: DoublePinyinSchemaMode, t9: Boolean = false) {
        val prefs = AppPrefs.getInstance()
        prefs.input.doublePYSchemaMode.setValue(mode)
        prefs.input.doublePYSchemaMode.fireChange()
        InputModeSwitcher.switchModeForSetting(
            Pair(
                if (t9) InputModeSwitcher.MASK_SKB_LAYOUT_T9_PINYIN
                else InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_PINYIN,
                if (t9) CustomConstant.SCHEMA_ZH_T9_DOUBLE_FLYPY + mode.name
                else CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + mode.name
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