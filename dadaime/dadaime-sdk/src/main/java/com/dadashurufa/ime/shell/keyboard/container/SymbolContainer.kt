package com.dadashurufa.ime.shell.keyboard.container

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.drawable.GradientDrawable
import android.os.Handler
import android.os.Looper
import android.os.Message
import android.view.KeyEvent
import android.view.LayoutInflater
import android.view.Gravity
import android.view.MotionEvent
import android.view.inputmethod.EditorInfo
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.content.ContextCompat
import androidx.core.view.setPadding
import androidx.viewpager2.widget.ViewPager2
import com.google.android.material.tabs.TabLayout
import com.google.android.material.tabs.TabLayoutMediator
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.adapter.SymbolPagerAdapter
import com.dadashurufa.ime.shell.data.emojicon.EmojiconData
import com.dadashurufa.ime.shell.data.emojicon.DadaEmojiCompat
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.data.theme.ThemeManager.activeTheme
import com.dadashurufa.ime.shell.database.DataBaseKT
import com.dadashurufa.ime.shell.database.entry.UsedSymbol
import com.dadashurufa.ime.shell.entity.keyboard.SoftKey
import com.dadashurufa.ime.shell.prefs.behavior.SymbolMode
import com.dadashurufa.ime.shell.utils.DevicesUtils
import com.dadashurufa.ime.shell.keyboard.DadaKeyboardSkin
import com.dadashurufa.ime.shell.keyboard.InputView
import com.dadashurufa.ime.shell.keyboard.KeyboardManager
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import splitties.dimensions.dp
import splitties.views.dsl.constraintlayout.bottomOfParent
import splitties.views.dsl.constraintlayout.lParams
import splitties.views.dsl.core.add
import splitties.views.dsl.core.matchParent
import splitties.views.dsl.core.wrapContent
import kotlin.math.max
import kotlin.random.Random


/**
 * 符号键盘容器
 * 包含符号界面、符号类型行（居底）。
 * 与输入键哦安不同的是，此处两个界面均使用RecyclerView实现。
 * 其中：
 * 符号界面使用RecyclerView + FlexboxLayoutManager实现Grid布局。
 * 符号类型行使用RecyclerView + LinearLayoutManager实现水平ListView效果。
 */
@SuppressLint("ViewConstructor", "ClickableViewAccessibility")
class SymbolContainer(context: Context, inputView: InputView) : BaseContainer(context, inputView) {
    private var mShowType: SymbolMode = SymbolMode.Symbol
    private var mVPSymbolsView: ViewPager2
    private var tabLayout: TabLayout
    private val ivDelete: ImageView
    private val tvWidthToggle: TextView
    private var mFullWidth = true
    var isLockSymbol = false
    private var mDeleting = false
    private var mHandler: Handler? = null

    companion object {
        private const val MSG_REPEAT = 3
        private const val REPEAT_INTERVAL = 50L // ~20 keys per second
        private const val REPEAT_START_DELAY = 400L
    }
    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        if (mHandler == null) {
            mHandler = object : Handler(Looper.getMainLooper()) {
                override fun handleMessage(msg: Message) {
                    if (msg.what == MSG_REPEAT) {
                        mDeleting = true
                        repeatKey()
                        sendEmptyMessageDelayed(MSG_REPEAT, REPEAT_INTERVAL)
                    }
                }
            }
        }
    }

    private fun repeatKey(): Boolean {
        inputView.responseKeyEvent(SoftKey(KeyEvent.KEYCODE_DEL))
        return true
    }

    init {
        val pressKeyBackground = GradientDrawable()
        if (ThemeManager.prefs.keyBorder.getValue()) {
            val keyRadius = ThemeManager.prefs.keyRadius.getValue()
            pressKeyBackground.setColor(activeTheme.keyPressHighlightColor)
            pressKeyBackground.setShape(GradientDrawable.RECTANGLE)
            pressKeyBackground.setCornerRadius(keyRadius.toFloat()) // 设置圆角半径
        }
        val mLLSymbolType = LayoutInflater.from(getContext()).inflate(R.layout.sdk_view_symbols_emoji_type, this, false) as LinearLayout
        tabLayout = mLLSymbolType.findViewById<TabLayout?>(R.id.tab_symbols_emoji_type)
        mVPSymbolsView = ViewPager2(context)
        mLLSymbolType.visibility = VISIBLE
        val ivReturn:ImageView = mLLSymbolType.findViewById(R.id.iv_symbols_emoji_type_return)
        ivReturn.drawable.setTint(activeTheme.keyTextColor)
        ivDelete = mLLSymbolType.findViewById(R.id.iv_symbols_emoji_type_delete)
        ivDelete.drawable.setTint(activeTheme.keyTextColor)
        tvWidthToggle = mLLSymbolType.findViewById(R.id.tv_symbols_emoji_type_width)
        updateWidthToggleUi()
        tvWidthToggle.setOnClickListener {
            mFullWidth = !mFullWidth
            it.animate().scaleX(0.88f).scaleY(0.88f).setDuration(80L)
                .withEndAction {
                    it.animate().scaleX(1f).scaleY(1f).setDuration(160L)
                        .setInterpolator(android.view.animation.OvershootInterpolator(1.6f)).start()
                }.start()
            updateWidthToggleUi()
            refreshSymbolPagesKeepingPage()
        }
        val isKeyBorder = ThemeManager.prefs.keyBorder.getValue()
        if (isKeyBorder) {
            val keyRadius = ThemeManager.prefs.keyRadius.getValue()
            val bg = GradientDrawable()
            bg.setColor(activeTheme.keyBackgroundColor)
            bg.shape = GradientDrawable.RECTANGLE
            bg.cornerRadius = keyRadius.toFloat() // 设置圆角半径
            ivDelete.background = bg
            ivReturn.background = bg
        }
        ivReturn.setOnTouchListener { _, motionEvent ->
            when (motionEvent.action) {
                MotionEvent.ACTION_DOWN -> {
                    // 播放按键声音和震动
                    DevicesUtils.tryPlayKeyDown(KeyEvent.KEYCODE_DEL)
                    DevicesUtils.tryVibrate(this)
                }
                MotionEvent.ACTION_UP -> {
                    KeyboardManager.instance.switchKeyboard()
                }
            }
            true
        }
        ivDelete.setOnTouchListener { _, motionEvent ->
            when (motionEvent.action) {
                MotionEvent.ACTION_DOWN -> {
                    DevicesUtils.tryPlayKeyDown(KeyEvent.KEYCODE_DEL)
                    DevicesUtils.tryVibrate(this)
                    mDeleting = false
                    mHandler?.removeMessages(MSG_REPEAT)
                    mHandler?.sendEmptyMessageDelayed(MSG_REPEAT, REPEAT_START_DELAY)
                }
                MotionEvent.ACTION_UP -> {
                    val longPressed = mDeleting
                    mDeleting = false
                    mHandler?.removeMessages(MSG_REPEAT)
                    // 轻点删一个字符；长按已由重复消息持续删除，松手不再多删
                    if (!longPressed) repeatKey()
                }
                MotionEvent.ACTION_CANCEL -> {
                    mDeleting = false
                    mHandler?.removeMessages(MSG_REPEAT)
                }
            }
            true
        }
        add(mLLSymbolType, lParams(matchParent, wrapContent){
            bottomOfParent(0)
        })
        add(mVPSymbolsView, lParams(matchParent, matchParent){
            bottomToTop = mLLSymbolType.id
        })
    }

    private fun onItemClickOperate(value: String) {
        val result = value.replace("[ \\r]".toRegex(), "")
        val softKey = SoftKey(label = result)
        DevicesUtils.tryPlayKeyDown()
        DevicesUtils.tryVibrate(this)
        if (mShowType == SymbolMode.Symbol) {  // 非表情键盘
            DataBaseKT.instance.usedSymbolDao().insert(UsedSymbol(symbol = result))
            val num = max(DataBaseKT.instance.usedSymbolDao().getCount("symbol") - 50, 0)
            DataBaseKT.instance.usedSymbolDao().deleteOldest("symbol", num)
            // 固定删除键，符号面板保持打开，点选后可连续输入多个符号
            inputView.responseKeyEvent(softKey)
        } else {  //表情、颜文字
            if(!DadaEmojiCompat.isWeChatInput || mVPSymbolsView.currentItem != 1 ) {
                DataBaseKT.instance.usedSymbolDao().insert(UsedSymbol(symbol = result, type = "emoji"))
                val num = max(DataBaseKT.instance.usedSymbolDao().getCount("emoji") - 50, 0)
                DataBaseKT.instance.usedSymbolDao().deleteOldest("emoji", num)
                inputView.responseKeyEvent(softKey)
            } else {
                val emojions = EmojiconData.wechatEmojiconData[value]
                if(emojions?.isNotEmpty() == true) {
                    CoroutineScope(Dispatchers.Main).launch {
                        emojions[Random.nextInt(emojions.size)].forEach {
                            inputView.responseKeyEvent(SoftKey(label = it))
                            inputView.performEditorAction(EditorInfo.IME_ACTION_SEND)
                            delay(100)
                        }
                    }
                }
            }
        }
    }

    // 全 / 半角统一的符号页：不再分成中英两页、也不给单个符号标注「半」
    private val halfToFull = mapOf(
        ',' to '，', '.' to '。', '?' to '？', '!' to '！', ':' to '：', ';' to '；',
        '\'' to '’', '"' to '”', '(' to '（', ')' to '）', '[' to '［', ']' to '］',
        '{' to '｛', '}' to '｝', '<' to '＜', '>' to '＞', '@' to '＠', '#' to '＃',
        '$' to '＄', '%' to '％', '^' to '＾', '&' to '＆', '*' to '＊', '-' to '－',
        '_' to '＿', '=' to '＝', '+' to '＋', '~' to '～', '\\' to '＼', '|' to '｜',
        '/' to '／', '`' to '｀', '·' to '・',
        '0' to '０', '1' to '１', '2' to '２', '3' to '３', '4' to '４',
        '5' to '５', '6' to '６', '7' to '７', '8' to '８', '9' to '９'
    )
    private val fullToHalf: Map<Char, Char> = buildMap {
        halfToFull.forEach { (k, v) -> put(v, k) }
        put('。', '.'); put('“', '"'); put('”', '"'); put('‘', '\''); put('’', '\'')
        put('−', '-'); put('〜', '~'); put('―', '-'); put('・', '·')
    }

    private fun convertSymbol(symbol: String, full: Boolean): String {
        if (symbol == "……" || symbol == "…" ) return if (full) "……" else "…"
        if (symbol == "—") return if (full) "—" else "-"
        if (symbol.length != 1) return symbol
        val c = symbol[0]
        val mapped = if (full) halfToFull[c] else fullToHalf[c]
        return (mapped ?: c).toString()
    }

    private fun buildSymbolPages(): Map<Int, List<String>> {
        val out = LinkedHashMap<Int, List<String>>()
        for ((key, list) in EmojiconData.symbolData) {
            if (key == R.drawable.icon_emojibar_recents) {
                out[key] = emptyList()
                continue
            }
            // 先归一成半角形态去重（去掉同一符号的全半两份），再按当前全/半模式呈现
            val normalized = LinkedHashSet<String>()
            for (s in list) normalized.add(convertSymbol(s, full = false))
            out[key] = normalized.map { convertSymbol(it, full = mFullWidth) }
        }
        return out
    }

    private fun updateWidthToggleUi() {
        tvWidthToggle.text = if (mFullWidth) "全" else "半"
        val accent = activeTheme.accentKeyBackgroundColor
        tvWidthToggle.background = GradientDrawable().apply {
            cornerRadius = dp(9).toFloat()
            setColor(DadaKeyboardSkin.withAlpha(accent, if (mFullWidth) 0x30 else 0x18))
            setStroke(dp(1), DadaKeyboardSkin.withAlpha(accent, if (mFullWidth) 0x99 else 0x4D))
        }
        tvWidthToggle.setTextColor(accent)
    }

    private fun refreshSymbolPagesKeepingPage() {
        if (mShowType != SymbolMode.Symbol) return
        val page = mVPSymbolsView.currentItem.coerceAtLeast(0)
        mVPSymbolsView.adapter = SymbolPagerAdapter(context, buildSymbolPages(), mShowType) { symbol, _ ->
            onItemClickOperate(symbol)
        }
        mVPSymbolsView.setCurrentItem(page, false)
    }

    /**
     * 切换显示界面
     */
    fun setSymbolsView() {
        mShowType = SymbolMode.Symbol
        isLockSymbol = false
        ivDelete.setImageResource(R.drawable.sdk_skb_key_delete_icon)
        ivDelete.drawable.setTint(activeTheme.keyTextColor)
        tvWidthToggle.visibility = VISIBLE
        updateWidthToggleUi()
        val mSymbolsEmoji = buildSymbolPages()
        mVPSymbolsView.adapter = SymbolPagerAdapter(context, mSymbolsEmoji, mShowType){ symbol, _ ->
            onItemClickOperate(symbol)
        }
        bindIconTabs(mSymbolsEmoji.keys.toList())
        mVPSymbolsView.currentItem = 0
    }

    /** 底部图标分类条：选中态 = 强调色图标 + 淡染胶囊底。
     *  自定义 View 用固定 36×36dp FrameLayout 包住 20dp 图标，胶囊背景画在 FrameLayout 上、
     *  绝不改 tab.view 的 padding/背景（TabView 选中态会重置 padding，且旧 tabMaxWidth=30dp 会把 22dp 图标裁成半个）。 */
    private fun makeTabContainer(): android.widget.FrameLayout = android.widget.FrameLayout(context).apply {
        layoutParams = android.widget.FrameLayout.LayoutParams(dp(36), dp(36))
        minimumWidth = 0
        minimumHeight = 0
    }

    private fun styleTabCell(tab: TabLayout.Tab, selected: Boolean) {
        tab.view.minimumWidth = 0
        tab.view.minimumHeight = 0
        tab.view.setPadding(0, 0, 0, 0)
        tab.view.background = null
        val accent = activeTheme.accentKeyBackgroundColor
        (tab.customView as? android.widget.FrameLayout)?.let { cell ->
            cell.background = if (selected) GradientDrawable().apply {
                cornerRadius = dp(12).toFloat()
                setColor(DadaKeyboardSkin.withAlpha(accent, 0x24))
                setStroke(dp(1), DadaKeyboardSkin.withAlpha(accent, 0x88))
            } else null
        }
    }

    private fun bindIconTabs(data: List<Int>) {
        tabLayout.clearOnTabSelectedListeners()
        tabLayout.removeAllTabs()
        tabLayout.addOnTabSelectedListener(object : TabLayout.OnTabSelectedListener {
            override fun onTabSelected(tab: TabLayout.Tab?) = applyIconTabState(tab, true)
            override fun onTabUnselected(tab: TabLayout.Tab?) = applyIconTabState(tab, false)
            override fun onTabReselected(tab: TabLayout.Tab?) {}
        })
        TabLayoutMediator(tabLayout, mVPSymbolsView) { tab, position ->
            val cell = makeTabContainer()
            val iv = ImageView(context).apply {
                scaleType = ImageView.ScaleType.FIT_CENTER
                layoutParams = android.widget.FrameLayout.LayoutParams(dp(20), dp(20), Gravity.CENTER)
                setImageDrawable(ContextCompat.getDrawable(context, data[position]))
            }
            cell.addView(iv)
            tab.setCustomView(cell)
        }.attach()
        for (i in 0 until tabLayout.tabCount) applyIconTabState(tabLayout.getTabAt(i), i == 0)
    }

    private fun applyIconTabState(tab: TabLayout.Tab?, selected: Boolean) {
        tab ?: return
        styleTabCell(tab, selected)
        val accent = activeTheme.accentKeyBackgroundColor
        val cell = tab.customView as? android.widget.FrameLayout
        val iv = cell?.getChildAt(0) as? ImageView
        iv?.setColorFilter(if (selected) accent else DadaKeyboardSkin.withAlpha(activeTheme.keyTextColor, 0x85))
        iv?.animate()?.scaleX(if (selected) 1.1f else 1f)?.scaleY(if (selected) 1.1f else 1f)
            ?.setDuration(150L)?.start()
    }

    /**
     * 切换显示界面
     */
    fun setEmojisView(showType: SymbolMode) {
        mShowType = showType
        isLockSymbol = true
        tvWidthToggle.visibility = GONE
        ivDelete.setImageResource(R.drawable.sdk_skb_key_delete_icon)
        ivDelete.drawable.setTint(activeTheme.keyTextColor)
        val mSymbolsEmoji = when (mShowType) {
            SymbolMode.Emoticon -> EmojiconData.emoticonData
            else -> {
                // 表情面板只保留标准 Unicode emoji 分类：去掉「常用」里的超长组合表情、
                // 微信热词/土味情话等非单字 emoji，避免格子被整串文字撑爆、排版难看。
                val data = LinkedHashMap<Int, List<String>>()
                for ((k, v) in EmojiconData.emojiconData) {
                    if (k == R.drawable.icon_emojibar_recents ||
                        k == R.drawable.icon_emojibar_wechat ||
                        k == R.drawable.icon_emojibar_hot) continue
                    data[k] = v
                }
                data
            }
        }
        mVPSymbolsView.adapter = SymbolPagerAdapter(context, mSymbolsEmoji, mShowType){ symbol, _ ->
            onItemClickOperate(symbol)
        }
        if (mShowType == SymbolMode.Emojicon) {
            val tabLabels = mapOf(
                R.drawable.icon_emojibar_smileys to "😀",
                R.drawable.icon_emojibar_people to "👋",
                R.drawable.icon_emojibar_nature to "🐻",
                R.drawable.icon_emojibar_food to "🍔",
                R.drawable.icon_emojibar_car to "🧭",
                R.drawable.icon_emojibar_activity to "🎮",
                R.drawable.icon_emojibar_objects to "💡",
                R.drawable.icon_emojibar_symbols to "🔣",
                R.drawable.icon_emojibar_flags to "🏁"
            )
            val data = mSymbolsEmoji.keys.toList()
            tabLayout.clearOnTabSelectedListeners()   // 先清旧监听，再挂选中态样式，最后 attach mediator（绝不能 attach 后再 clear，否则分类点击失效）
            tabLayout.removeAllTabs()
            tabLayout.addOnTabSelectedListener(object : TabLayout.OnTabSelectedListener {
                override fun onTabSelected(tab: TabLayout.Tab?) = applyEmojiTabState(tab, true)
                override fun onTabUnselected(tab: TabLayout.Tab?) = applyEmojiTabState(tab, false)
                override fun onTabReselected(tab: TabLayout.Tab?) {}
            })
            TabLayoutMediator(tabLayout, mVPSymbolsView) { tab, position ->
                val cell = makeTabContainer()
                val tv = TextView(context).apply {
                    text = tabLabels[data[position]] ?: "🙂"
                    textSize = 19f
                    gravity = Gravity.CENTER
                    setTextColor(activeTheme.keyTextColor)
                    includeFontPadding = false
                    layoutParams = android.widget.FrameLayout.LayoutParams(
                        android.widget.FrameLayout.LayoutParams.MATCH_PARENT,
                        android.widget.FrameLayout.LayoutParams.MATCH_PARENT
                    )
                }
                cell.addView(tv)
                tab.setCustomView(cell)
            }.attach()
            for (i in 0 until tabLayout.tabCount) applyEmojiTabState(tabLayout.getTabAt(i), i == 0)
        } else {
            bindIconTabs(mSymbolsEmoji.keys.toList())
        }
    }

    private fun applyEmojiTabState(tab: TabLayout.Tab?, selected: Boolean) {
        tab ?: return
        styleTabCell(tab, selected)
        val cell = tab.customView as? android.widget.FrameLayout
        val tv = cell?.getChildAt(0) as? TextView
        tv?.alpha = if (selected) 1f else 0.45f
        tv?.animate()?.scaleX(if (selected) 1.08f else 1f)?.scaleY(if (selected) 1.08f else 1f)
            ?.setDuration(160L)?.start()
    }

    fun getMenuMode(): SymbolMode {
        return mShowType
    }
}
