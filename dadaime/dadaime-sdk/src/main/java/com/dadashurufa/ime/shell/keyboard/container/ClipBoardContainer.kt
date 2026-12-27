package com.dadashurufa.ime.shell.keyboard.container

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Color
import android.graphics.Paint
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.InsetDrawable
import android.text.TextUtils
import android.view.ContextThemeWrapper
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.PopupMenu
import android.widget.TextView
import android.widget.Toast
import androidx.core.content.ContextCompat
import androidx.recyclerview.widget.GridLayoutManager
import androidx.recyclerview.widget.LinearLayoutManager
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.adapter.ClipBoardAdapter
import com.dadashurufa.ime.shell.application.CustomConstant
import com.dadashurufa.ime.shell.data.theme.ThemeManager.activeTheme
import com.dadashurufa.ime.shell.database.DataBaseKT
import com.dadashurufa.ime.shell.database.entry.Clipboard
import com.dadashurufa.ime.shell.database.entry.Phrase
import com.dadashurufa.ime.shell.libs.recyclerview.SwipeMenu
import com.dadashurufa.ime.shell.libs.recyclerview.SwipeMenuBridge
import com.dadashurufa.ime.shell.libs.recyclerview.SwipeMenuItem
import com.dadashurufa.ime.shell.libs.recyclerview.SwipeRecyclerView
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.prefs.behavior.ClipboardLayoutMode
import com.dadashurufa.ime.shell.prefs.behavior.SkbMenuMode
import com.dadashurufa.ime.shell.service.ClipboardHelper
import com.dadashurufa.ime.shell.keyboard.DadaKeyboardSkin
import com.dadashurufa.ime.shell.keyboard.InputView
import com.dadashurufa.ime.shell.keyboard.KeyboardManager
import com.dadashurufa.ime.shell.manager.layout.CustomGridLayoutManager
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton.Companion.instance
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import splitties.dimensions.dp
import splitties.views.textResource
import kotlin.math.ceil

/**
 * 粘贴板列表键盘容器：纯时间倒序、无置顶角标与置顶滑动项、无智能拆分。
 * 右上角「锁定」按钮统一负责点选后是否留在剪贴板面板（由 lockClipBoardEnable 控制）。
 */
@SuppressLint("ViewConstructor")
class ClipBoardContainer(context: Context, inputView: InputView) : BaseContainer(context, inputView) {
    private val mPaint : Paint = Paint() // 测量字符串长度
    private val mRVSymbolsView: SwipeRecyclerView = SwipeRecyclerView(context)
    private var mTVLable: TextView? = null
    private var itemMode:SkbMenuMode? = null

    init {
        mPaint.textSize = dp(22f)
        initView(context)
        // 清理上一版本遗留的拆分固定片段（isKeep = 1），让旧拆分项不再长期堆在剪贴板里
        CoroutineScope(Dispatchers.IO).launch {
            ClipboardHelper.clearConsumedKeepItems()
        }
    }

    private fun initView(context: Context) {
        mTVLable = TextView(context).apply {
            textResource = R.string.clipboard_empty_ltip
            gravity = Gravity.CENTER
            setTextColor(activeTheme.keyTextColor)
            textSize = instance.candidateTextSize
        }
        mRVSymbolsView.setItemAnimator(null)
        val layoutParams2 = LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT)
        mRVSymbolsView.layoutParams = layoutParams2
        this.addView(mRVSymbolsView)
    }

    /**
     * 显示候选词界面 , 点击候选词时执行
     */
    fun showClipBoardView(item: SkbMenuMode) {
        itemMode = item
        mRVSymbolsView.setHasFixedSize(true)
        val copyContents : MutableList<Clipboard> =
            if(itemMode == SkbMenuMode.ClipBoard) {
                DataBaseKT.instance.clipboardDao().getAll().toMutableList()
            } else {
                // 常用语唯一数据源是 PhraseStore（与设置页同一份 phrases.json）；
                // 旧实现读 Room 表，导致「键盘面板看到的常用语」和「设置页」经常不一致。
                com.dadashurufa.ime.engine.PhraseStore.all().map { line -> Clipboard(line.text) }.toMutableList()
            }
        val manager =  when (AppPrefs.getInstance().clipboard.clipboardLayoutCompact.getValue()){
            ClipboardLayoutMode.ListView ->  LinearLayoutManager(context, LinearLayoutManager.VERTICAL, false)
            ClipboardLayoutMode.GridView -> CustomGridLayoutManager(context, 2)
            ClipboardLayoutMode.FlexboxView -> {
                calculateColumn(copyContents)
                CustomGridLayoutManager(context, 6).apply {
                    spanSizeLookup = object : GridLayoutManager.SpanSizeLookup() {
                        override fun getSpanSize(i: Int) = mHashMapSymbols[i] ?: 1
                    }
                }
            }
        }
        mRVSymbolsView.setLayoutManager(manager)
        val viewParent = mTVLable?.parent
        if (viewParent != null) {
            (viewParent as ViewGroup).removeView(mTVLable)
        }
        if(copyContents.isEmpty()){
            this.addView(mTVLable, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        }
        val adapter = ClipBoardAdapter(context, copyContents)
        mRVSymbolsView.setAdapter(null)
        mRVSymbolsView.setOnItemLongClickListener{ view: View?, position: Int ->
            val item = copyContents.getOrNull(position) ?: return@setOnItemLongClickListener
            if (itemMode != SkbMenuMode.ClipBoard || item.type != ClipboardHelper.TYPE_TEXT) {
                return@setOnItemLongClickListener
            }
            val wrapper = ContextThemeWrapper(context, R.style.Theme_AppTheme)
            PopupMenu(wrapper, view).apply {
                menu.add(0, 1, 0, "编辑")
                setOnMenuItemClickListener { menuItem ->
                    if (menuItem.itemId == 1) startEditClipboardItem(item)
                    true
                }
            }.show()
        }
        mRVSymbolsView.setOnItemClickListener{ _: View?, position: Int ->
            val item = copyContents.getOrNull(position) ?: return@setOnItemClickListener
            if (item.type == ClipboardHelper.TYPE_IMAGE || item.type == ClipboardHelper.TYPE_FILE) {
                val ready = ClipboardHelper.applyHistoryClip(item)
                Toast.makeText(
                    context,
                    if (ready) "已同步到剪贴板，可长按粘贴或到文件管理器选择发送"
                    else "同步失败，文件不存在",
                    Toast.LENGTH_SHORT
                ).show()
                if (!CustomConstant.lockClipBoardEnable) {
                    KeyboardManager.instance.switchKeyboard()
                }
            } else {
                // 锁定=true：只上屏并留在剪贴板；锁定=false：上屏后切回主键盘
                if (itemMode == SkbMenuMode.ClipBoard) {
                    inputView.commitClipboardText(item.content)
                } else {
                    inputView.responseLongKeyEvent(Pair(com.dadashurufa.ime.shell.prefs.behavior.PopupMenuMode.Text, item.content))
                }
                if (CustomConstant.lockClipBoardEnable) {
                    inputView.updateCandidateBar()
                } else {
                    KeyboardManager.instance.switchKeyboard()
                }
            }
        }
        mRVSymbolsView.setSwipeMenuCreator{ _: SwipeMenu, rightMenu: SwipeMenu, _: Int ->
            if (itemMode == SkbMenuMode.ClipBoard) {
                // 只保留删除：去掉重复的「置顶/top」按钮（锁定由右上角锁定按钮统一负责）
                rightMenu.addMenuItem(styledSwipeAction(R.drawable.ic_menu_delete, delete = true))
            } else {
                rightMenu.addMenuItem(styledSwipeAction(R.drawable.ic_menu_edit, delete = false))
                rightMenu.addMenuItem(styledSwipeAction(R.drawable.ic_menu_delete, delete = true))
            }
        }
        mRVSymbolsView.setOnItemMenuClickListener { menuBridge: SwipeMenuBridge, position: Int ->
            menuBridge.closeMenu()
            val target = copyContents.getOrNull(position) ?: return@setOnItemMenuClickListener
            if (itemMode == SkbMenuMode.ClipBoard) {
                if (menuBridge.position == 0) {
                    copyContents.removeAt(position)
                    ClipboardHelper.deleteEntry(target)
                    mRVSymbolsView.adapter?.notifyItemRemoved(position)
                }
            } else {
                val content = target.content
                if (menuBridge.position == 0) {
                    val entity = DataBaseKT.instance.phraseDao().queryByContent(content)
                        ?: Phrase(content = content, t9 = "", qwerty = "", lx17 = "")
                    inputView.onSettingsMenuClick(SkbMenuMode.AddPhrases, entity)
                } else if (menuBridge.position == 1) {
                    com.dadashurufa.ime.engine.PhraseStore.removeByText(content)
                    DataBaseKT.instance.phraseDao().deleteByContent(content)
                    showClipBoardView(SkbMenuMode.Phrases)
                }
            }
        }
        mRVSymbolsView.setAdapter(adapter)
    }

    private fun startEditClipboardItem(item: Clipboard) {
        inputView.openClipboardEditor(item.content) { newContent ->
            val text = newContent.trim()
            if (text.isEmpty()) {
                Toast.makeText(context, "内容不能为空", Toast.LENGTH_SHORT).show()
            } else if (text != item.content) {
                DataBaseKT.instance.clipboardDao().deleteByContent(item.content)
                DataBaseKT.instance.clipboardDao().insert(
                    Clipboard(content = text, type = ClipboardHelper.TYPE_TEXT, isKeep = 0, time = item.time)
                )
            }
            KeyboardManager.instance.switchKeyboard(KeyboardManager.KeyboardType.ClipBoard)
            (KeyboardManager.instance.currentContainer as? ClipBoardContainer)?.showClipBoardView(SkbMenuMode.ClipBoard)
            inputView.updateCandidateBar()
        }
    }

    /**
     * 滑动操作按钮：和键盘键帽同一套主题材质（圆角磁贴 + 主题色描边感），
     * 不再直接铺一条纯色/系统图标。编辑=主题强调色淡底+强调色图标；删除=主题表面混入柔和危险红。
     */
    private fun styledSwipeAction(iconRes: Int, delete: Boolean): SwipeMenuItem {
        val theme = activeTheme
        val surface = DadaKeyboardSkin.keySurface(theme)
        val danger = 0xFFE5484D.toInt()
        val bgColor = if (delete) {
            DadaKeyboardSkin.mix(surface, danger, if (theme.isDark) 0.40f else 0.17f)
        } else {
            DadaKeyboardSkin.withAlpha(theme.accentKeyBackgroundColor, if (theme.isDark) 0x52 else 0x2E)
        }
        val tint = if (delete) {
            DadaKeyboardSkin.mix(danger, Color.WHITE, if (theme.isDark) 0.32f else 0f)
        } else {
            theme.accentKeyBackgroundColor
        }
        val bg = GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = dp(16).toFloat()
            setColor(bgColor)
        }
        val inset = InsetDrawable(bg, dp(5), dp(6), dp(5), dp(6))
        val icon = ContextCompat.getDrawable(mContext, iconRes)?.mutate()?.apply { setTint(tint) }
        return SwipeMenuItem(mContext)
            .setWidth(dp(62))
            .setHeight(ViewGroup.LayoutParams.MATCH_PARENT)
            .setBackground(inset)
            .setImage(icon)
    }

    private val mHashMapSymbols = HashMap<Int, Int>() //候选词索引列数对应表
    private fun calculateColumn(data : MutableList<Clipboard>) {
        mHashMapSymbols.clear()
        val itemWidth = instance.skbWidth/6 - dp(10)
        var mCurrentColumn = 0
        val contents = data.map { it.content }
        contents.forEachIndexed { position, candidate ->
            var count = getSymbolsCount(candidate, itemWidth)
            var nextCount = 0
            if (contents.size > position + 1) {
                val nextCandidate = contents[position + 1]
                nextCount = getSymbolsCount(nextCandidate, itemWidth)
            }
            mCurrentColumn = if (mCurrentColumn + count + nextCount > 6) {
                count = 6 - mCurrentColumn
                0
            } else  (mCurrentColumn + count) % 6
            mHashMapSymbols[position] = count
        }
    }

    private fun getSymbolsCount(data: String, itemWidth:Int): Int {
        return if (!TextUtils.isEmpty(data)) ceil(mPaint.measureText(data).div(itemWidth)).toInt() else 0
    }
    fun getMenuMode():SkbMenuMode? {
       return itemMode
    }
}
