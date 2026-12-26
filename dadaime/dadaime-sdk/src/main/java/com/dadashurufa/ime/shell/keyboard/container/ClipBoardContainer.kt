package com.dadashurufa.ime.shell.keyboard.container

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Paint
import android.text.TextUtils
import android.view.ContextThemeWrapper
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.PopupMenu
import android.widget.TextView
import android.widget.Toast
import androidx.recyclerview.widget.GridLayoutManager
import androidx.recyclerview.widget.LinearLayoutManager
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.adapter.ClipBoardAdapter
import com.dadashurufa.ime.shell.application.CustomConstant
import com.dadashurufa.ime.shell.data.theme.ThemeManager.activeTheme
import com.dadashurufa.ime.shell.database.DataBaseKT
import com.dadashurufa.ime.shell.database.entry.Clipboard
import com.dadashurufa.ime.shell.libs.recyclerview.SwipeMenu
import com.dadashurufa.ime.shell.libs.recyclerview.SwipeMenuBridge
import com.dadashurufa.ime.shell.libs.recyclerview.SwipeMenuItem
import com.dadashurufa.ime.shell.libs.recyclerview.SwipeRecyclerView
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.prefs.behavior.ClipboardLayoutMode
import com.dadashurufa.ime.shell.prefs.behavior.PopupMenuMode
import com.dadashurufa.ime.shell.prefs.behavior.SkbMenuMode
import com.dadashurufa.ime.shell.service.ClipboardHelper
import com.dadashurufa.ime.shell.utils.ClipboardTextSplitter
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton
import com.dadashurufa.ime.shell.keyboard.InputView
import com.dadashurufa.ime.shell.keyboard.KeyboardManager
import com.dadashurufa.ime.shell.manager.layout.CustomGridLayoutManager
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton.Companion.instance
import splitties.dimensions.dp
import splitties.views.textResource
import kotlin.math.ceil

/**
 * 粘贴板列表键盘容器
 *
 * 使用RecyclerView实现垂直ListView列表布局。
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
                DataBaseKT.instance.phraseDao().getAll().map { line -> Clipboard(line.content) }.toMutableList()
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
                menu.add(0, 2, 1, "智能拆分并固定")
                setOnMenuItemClickListener { menuItem ->
                    when (menuItem.itemId) {
                        1 -> startEditClipboardItem(item)
                        2 -> splitAndPinClipboardItem(item)
                    }
                    true
                }
            }.show()
        }
        mRVSymbolsView.setOnItemClickListener{ _: View?, position: Int ->
            val item = copyContents[position]
            if (item.type == ClipboardHelper.TYPE_IMAGE || item.type == ClipboardHelper.TYPE_FILE) {
                // 图片/文件：不再尝试 commitContent 直接插入（QQ 等应用不支持，容易失败），
                // 点击即同步到系统剪贴板，并确保文件已落到公共目录（文件管理器可见）。
                // 同一张图重复点击不会反复写入剪贴板，避免剪贴板/历史里反复堆积同一张图。
                val ready = ClipboardHelper.applyHistoryClip(item)
                Toast.makeText(
                    context,
                    if (ready) "已同步到剪贴板，可长按粘贴或到文件管理器选择发送"
                    else "同步失败，文件不存在",
                    Toast.LENGTH_SHORT
                ).show()
            } else {
                inputView.responseLongKeyEvent(Pair(PopupMenuMode.Text, item.content))
            }
            if(!CustomConstant.lockClipBoardEnable)KeyboardManager.instance.switchKeyboard()
        }
        mRVSymbolsView.setSwipeMenuCreator{ _: SwipeMenu, rightMenu: SwipeMenu, position: Int ->
            val topItem = SwipeMenuItem(mContext).apply {
                setImage(if(itemMode == SkbMenuMode.ClipBoard) {
                    if(copyContents[position].isKeep == 1)R.drawable.ic_baseline_untop_circle_32 else R.drawable.ic_baseline_top_circle_32 }
                else R.drawable.ic_menu_edit)
                image.setTint(activeTheme.keyTextColor)
            }
            rightMenu.addMenuItem(topItem)
            val deleteItem = SwipeMenuItem(mContext).apply {
                setImage(R.drawable.ic_menu_delete)
                image.setTint(activeTheme.keyTextColor)
            }
            rightMenu.addMenuItem(deleteItem)
        }
        mRVSymbolsView.setOnItemMenuClickListener { menuBridge: SwipeMenuBridge, position: Int ->
            menuBridge.closeMenu()
            if(itemMode == SkbMenuMode.ClipBoard){
                if(menuBridge.position == 0) {
                    val data: Clipboard = copyContents[position]
                    data.isKeep = 1 - data.isKeep
                    DataBaseKT.instance.clipboardDao().update(data)
                    showClipBoardView(SkbMenuMode.ClipBoard)
                } else if(menuBridge.position == 1){
                    val data: Clipboard = copyContents.removeAt(position)
                    ClipboardHelper.deleteEntry(data)
                    mRVSymbolsView.adapter?.notifyItemRemoved(position)
                }
            } else {
                val content = copyContents[position].content
                if(menuBridge.position == 0) {
                    inputView.onSettingsMenuClick(SkbMenuMode.AddPhrases, DataBaseKT.instance.phraseDao().queryByContent(content))
                } else if(menuBridge.position == 1){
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
                    Clipboard(content = text, type = ClipboardHelper.TYPE_TEXT, isKeep = item.isKeep, time = item.time)
                )
            }
            KeyboardManager.instance.switchKeyboard(KeyboardManager.KeyboardType.ClipBoard)
            (KeyboardManager.instance.currentContainer as? ClipBoardContainer)?.showClipBoardView(SkbMenuMode.ClipBoard)
            inputView.updateCandidateBar()
        }
    }

    /** 自动拆分姓名/电话/地址等片段，写成置顶条目并锁定剪贴板面板，方便逐项点选填充。 */
    private fun splitAndPinClipboardItem(item: Clipboard) {
        val parts = ClipboardTextSplitter.split(item.content)
        if (parts.size < 2) {
            Toast.makeText(context, "没识别到可拆分的多个片段", Toast.LENGTH_SHORT).show()
            return
        }
        val dao = DataBaseKT.instance.clipboardDao()
        dao.deleteByContent(item.content)
        val baseTime = System.currentTimeMillis()
        parts.forEachIndexed { index, part ->
            dao.insert(Clipboard(
                content = part,
                type = ClipboardHelper.TYPE_TEXT,
                isKeep = 1,
                time = baseTime - index * 10L
            ))
        }
        // 拆分出的条目通常是一小段字段值；若当前是单列列表布局，自动切成紧凑多列，
        // 避免一条占一整行。
        val layoutPref = AppPrefs.getInstance().clipboard.clipboardLayoutCompact
        if (layoutPref.getValue() == ClipboardLayoutMode.ListView) {
            layoutPref.setValue(ClipboardLayoutMode.FlexboxView)
        }
        CustomConstant.lockClipBoardEnable = true
        showClipBoardView(SkbMenuMode.ClipBoard)
        inputView.updateCandidateBar()
        Toast.makeText(context, "已拆分为 ${parts.size} 项并固定键盘", Toast.LENGTH_SHORT).show()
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
