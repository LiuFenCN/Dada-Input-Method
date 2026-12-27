package com.dadashurufa.ime.shell.view

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.text.Editable
import android.text.InputType
import android.text.TextWatcher
import android.view.Gravity
import android.view.KeyEvent
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import com.dadashurufa.ime.DecoderNative
import com.dadashurufa.ime.engine.util.LX17PinYinUtils
import com.dadashurufa.ime.engine.util.T9PinYinUtils
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.data.theme.Theme
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.database.DataBaseKT
import com.dadashurufa.ime.shell.database.entry.Phrase
import com.dadashurufa.ime.shell.keyboard.DadaKeyboardSkin
import com.dadashurufa.ime.shell.keyboard.KeyboardManager
import com.dadashurufa.ime.shell.manager.InputModeSwitcher
import com.dadashurufa.ime.shell.view.widget.ImeEditText
import splitties.dimensions.dp

/**
 * 常用语 / 剪贴板文字编辑面板。
 * 20261228 重做：键盘同款圆角卡片 + 顶部标题/关闭/保存按钮，内容输入框独立圆角底；
 * 不再显示旧版「快捷输入是拼音首字母前四位」提示与快捷码框（触发改为常用语前几个字匹配，
 * 快捷码仍后台自动生成写入数据库，兼容旧数据）。关闭按钮可取消并返回列表，编辑旧常用语时
 * 直到点保存才替换旧记录，取消不会误删。
 */
class EditPhrasesView(context: Context) : LinearLayout(context) {

    private val mEtPhrases: ImeEditText
    private val mEtPhrasesQuickCode: ImeEditText
    private val mTvClipboardTips: TextView
    private val mTitleView: TextView
    private val mCloseBtn: ImageView
    private val mSaveBtn: TextView
    private val mCard: LinearLayout

    private var watcherReady = false
    private var isClipboardEdit = false
    private var editingContent: String? = null

    var onClipboardSave: ((String) -> Unit)? = null
    var onCancel: (() -> Unit)? = null
    var onSaveClick: (() -> Unit)? = null

    init {
        orientation = VERTICAL
        setPadding(dp(8), dp(6), dp(8), dp(8))

        mCard = LinearLayout(context).apply {
            orientation = VERTICAL
            setPadding(dp(12), dp(8), dp(12), dp(12))
        }

        val header = LinearLayout(context).apply {
            orientation = HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = dp(36)
        }
        mTitleView = TextView(context).apply {
            text = "添加常用语"
            textSize = 15f
            setTypeface(Typeface.DEFAULT, Typeface.BOLD)
            gravity = Gravity.CENTER_VERTICAL
            includeFontPadding = false
            maxLines = 1
        }
        mCloseBtn = ImageView(context).apply {
            setImageResource(R.drawable.ic_menu_close)
            scaleType = ImageView.ScaleType.FIT_CENTER
            setPadding(dp(7), dp(7), dp(7), dp(7))
            contentDescription = "关闭"
            setOnClickListener { onCancel?.invoke() }
        }
        mSaveBtn = TextView(context).apply {
            text = "保存"
            textSize = 13f
            setTypeface(Typeface.DEFAULT, Typeface.BOLD)
            gravity = Gravity.CENTER
            includeFontPadding = false
            setPadding(dp(16), 0, dp(16), 0)
            setOnClickListener { onSaveClick?.invoke() }
        }
        header.addView(mTitleView, LayoutParams(0, dp(34), 1f))
        header.addView(mCloseBtn, LayoutParams(dp(30), dp(30)).apply { rightMargin = dp(8) })
        header.addView(mSaveBtn, LayoutParams(LayoutParams.WRAP_CONTENT, dp(30)))
        mCard.addView(header)

        mTvClipboardTips = TextView(context).apply {
            text = "编辑剪贴板内容，点保存完成"
            textSize = 12f
            visibility = GONE
        }
        // 隐藏的快捷码输入框：只作为后台自动生成/读写兼容字段，不再展示给用户。
        mEtPhrasesQuickCode = ImeEditText(context).apply {
            background = null
            inputType = InputType.TYPE_CLASS_TEXT
            textSize = 12f
            visibility = GONE
            isFocusable = false
            isFocusableInTouchMode = false
        }
        mEtPhrases = ImeEditText(context).apply {
            isCursorVisible = true
            isFocusable = true
            isFocusableInTouchMode = true
            gravity = Gravity.TOP or Gravity.START
            textSize = 16f
            minLines = 2
            maxLines = 4
            setPadding(dp(12), dp(10), dp(12), dp(10))
            setHint("输入常用语内容（输入前 3 个字即可触发）")
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE
            setTextIsSelectable(false)
        }
        mCard.addView(mTvClipboardTips, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
        mCard.addView(mEtPhrases, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT).apply {
            topMargin = dp(8)
        })
        addView(mCard, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
        updateTheme(ThemeManager.activeTheme)
    }

    fun handleAddPhrasesView() {
        mEtPhrases.requestFocus()
        if (watcherReady) return
        watcherReady = true
        mEtPhrases.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
            override fun afterTextChanged(editable: Editable) {
                if (isClipboardEdit) return
                // 后台自动码：仅兼容旧数据，不再作为常用语触发依据（触发按内容前几个字）。
                val src = editable.toString()
                val code = DecoderNative.pinyinHeadSafe(src, 4)
                mEtPhrasesQuickCode.setText(code)
                mEtPhrasesQuickCode.setSelection(code.length)
            }
        })
    }

    fun clearPhrasesContent() {
        isClipboardEdit = false
        editingContent = null
        mTitleView.text = "添加常用语"
        mTvClipboardTips.visibility = GONE
        mEtPhrases.setHint("输入常用语内容（输入前 3 个字即可触发）")
        mEtPhrases.background?.let { /* 由 updateTheme 统一设置 */ }
        mEtPhrases.setText("")
        mEtPhrasesQuickCode.setText("")
    }

    fun setExtraData(extra: Phrase) {
        isClipboardEdit = false
        editingContent = extra.content
        mTitleView.text = "编辑常用语"
        mTvClipboardTips.visibility = GONE
        mEtPhrases.setHint("输入常用语内容（输入前 3 个字即可触发）")
        mEtPhrases.setText(extra.content)
        mEtPhrases.setSelection(extra.content.length)
        mEtPhrasesQuickCode.setText(extra.qwerty)
        mEtPhrasesQuickCode.setSelection(extra.qwerty.length)
    }

    /** 切换到「编辑剪贴板条目」模式：只显示正文输入框，点保存或回车完成。 */
    fun startClipboardEdit(initial: String) {
        isClipboardEdit = true
        editingContent = null
        mTitleView.text = "编辑剪贴板"
        mTvClipboardTips.visibility = GONE
        mEtPhrasesQuickCode.setText("")
        mEtPhrases.setHint("编辑剪贴板内容，点保存或回车完成")
        mEtPhrases.setText(initial)
        mEtPhrases.setSelection(initial.length)
        mEtPhrases.requestFocus()
    }

    /** 保存当前编辑；返回是否实际保存（空白内容不保存，编辑框保持打开）。 */
    fun addPhrasesHandle(): Boolean {
        if (isClipboardEdit) {
            val content = mEtPhrases.text.toString().trim()
            onClipboardSave?.invoke(content)
            return true
        }
        val content = mEtPhrases.text.toString().trim()
        if (content.isBlank()) return false
        val pinYinHeadChar = mEtPhrasesQuickCode.text.toString().ifBlank {
            DecoderNative.pinyinHeadSafe(content, 4)
        }
        val pinYinHeadT9 = pinYinHeadChar.map { T9PinYinUtils.pinyin2T9Key(it) }.joinToString("")
        val pinYinHeadLX17 = pinYinHeadChar.map { LX17PinYinUtils.pinyin2Lx17Key(it) }.joinToString("")
        // 编辑旧常用语：只有真正保存时才替换旧记录；取消/关掉输入框不会误删。
        val old = editingContent
        if (old != null) {
            DataBaseKT.instance.phraseDao().deleteByContent(old)
            com.dadashurufa.ime.engine.PhraseStore.removeByText(old)
        }
        val phrase = Phrase(content = content, t9 = pinYinHeadT9, qwerty = pinYinHeadChar, lx17 = pinYinHeadLX17)
        DataBaseKT.instance.phraseDao().insert(phrase)
        com.dadashurufa.ime.engine.PhraseStore.add(content, pinYinHeadChar)
        editingContent = content
        android.util.Log.i("EditPhrases", "add content='$content' code='$pinYinHeadChar' (Room+PhraseStore)")
        KeyboardManager.instance.switchKeyboard(InputModeSwitcher.skbImeLayout)
        return true
    }

    fun commitText(text: String) {
        mEtPhrases.commitText(text)
    }

    fun sendKeyEvent(keyCode: Int) {
        when (keyCode) {
            KeyEvent.KEYCODE_DEL -> {
                mEtPhrases.onKeyDown(keyCode, KeyEvent(KeyEvent.ACTION_DOWN, keyCode))
                mEtPhrases.onKeyUp(keyCode, KeyEvent(KeyEvent.ACTION_UP, keyCode))
            }
            KeyEvent.KEYCODE_ENTER -> addPhrasesHandle()
            else -> {
                val unicodeChar: Char = KeyEvent(KeyEvent.ACTION_DOWN, keyCode).unicodeChar.toChar()
                if (unicodeChar != Character.MIN_VALUE) mEtPhrases.commitText(unicodeChar.toString())
            }
        }
    }

    fun updateTheme(theme: Theme) {
        val keyText = theme.keyTextColor
        setBackgroundColor(theme.barColor)
        mCard.background = GradientDrawable().apply {
            cornerRadius = dp(18).toFloat()
            setColor(DadaKeyboardSkin.tileFill(theme, false))
            setStroke(dp(1), DadaKeyboardSkin.withAlpha(keyText, 0x14))
        }
        mTitleView.setTextColor(keyText)
        mCloseBtn.setImageTintList(ColorStateList.valueOf(DadaKeyboardSkin.withAlpha(keyText, 0xCC)))
        mCloseBtn.background = GradientDrawable().apply {
            shape = GradientDrawable.OVAL
            setColor(DadaKeyboardSkin.withAlpha(keyText, 0x14))
        }
        mSaveBtn.background = GradientDrawable().apply {
            cornerRadius = dp(15).toFloat()
            setColor(theme.accentKeyBackgroundColor)
        }
        mSaveBtn.setTextColor(theme.accentKeyTextColor)
        mEtPhrases.background = GradientDrawable().apply {
            cornerRadius = dp(14).toFloat()
            setColor(DadaKeyboardSkin.keySurface(theme))
            setStroke(dp(1), DadaKeyboardSkin.withAlpha(keyText, 0x16))
        }
        mEtPhrases.setTextColor(keyText)
        mEtPhrases.setHintTextColor(DadaKeyboardSkin.mutedText(theme))
        mTvClipboardTips.setTextColor(DadaKeyboardSkin.mutedText(theme))
    }
}