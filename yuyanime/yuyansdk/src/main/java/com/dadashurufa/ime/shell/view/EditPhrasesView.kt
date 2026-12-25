package com.dadashurufa.ime.shell.view

import android.content.Context
import android.graphics.drawable.GradientDrawable
import android.text.Editable
import android.text.TextWatcher
import android.view.Gravity
import android.view.KeyEvent
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.view.setPadding
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.data.theme.Theme
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.database.DataBaseKT
import com.dadashurufa.ime.shell.database.entry.Phrase
import com.dadashurufa.ime.DecoderNative
import com.dadashurufa.ime.shell.manager.InputModeSwitcher
import com.dadashurufa.ime.shell.keyboard.KeyboardManager
import com.dadashurufa.ime.shell.view.widget.ImeEditText
import com.dadashurufa.ime.engine.util.LX17PinYinUtils
import com.dadashurufa.ime.engine.util.T9PinYinUtils
import splitties.dimensions.dp
import splitties.views.dsl.core.add
import splitties.views.dsl.core.lParams
import splitties.views.dsl.core.matchParent
import splitties.views.dsl.core.wrapContent

class EditPhrasesView(context: Context) : LinearLayout(context){

    private var mEtPhrases: ImeEditText
    private var mEtPhrasesQuickCode:ImeEditText
    private var mEtPhrasesTips:TextView
    init {
        orientation = VERTICAL
        mEtPhrasesTips = TextView(context).apply {
            setText(R.string.add_phrases_input_tips)
            setPadding(dp(5))
            textSize = 12f
        }
        // ⚠️ 快捷码框【只能】用 hint，不能再 setText(tips)：
        // 之前这里 setText 了与左侧提示 TextView 相同的一句话，一旦内容区是纯数字/标点
        // （`pinyinHead` 会丢弃它们返回空）就不覆盖 ⇒ 那句提示文案会被当成快捷码存进去。
        mEtPhrasesQuickCode = ImeEditText(context).apply {
            setHint(R.string.add_phrases_code_hint)
            setPadding(dp(5))
            background = null
            isCursorVisible = true
            isFocusable = true
            isFocusableInTouchMode = true
            inputType
            textSize = 12f
        }
       val llTipContainer = LinearLayout(context)
        llTipContainer.add(mEtPhrasesTips, lParams(weight = 0f))
        llTipContainer.add(mEtPhrasesQuickCode, lParams(weight = 1f))
        mEtPhrases = ImeEditText(context).apply {
            background = null
            isCursorVisible = true
            isFocusable = true
            isFocusableInTouchMode = true
            gravity = Gravity.CENTER_VERTICAL
            textSize = 16f
            minLines = 3
            setPadding(dp(10))
            setHint(R.string.add_phrases_input_hint)
        }
        add(llTipContainer, lParams(width = matchParent,height = wrapContent, weight = 0f))
        add(mEtPhrases, lParams(width = matchParent,height = wrapContent, weight = 1f))
    }

    fun handleAddPhrasesView() {
        mEtPhrases.requestFocus()
        mEtPhrases.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
            override fun afterTextChanged(editable: Editable) {
                // 【许可替换】原 `PinyinHelper.getPinYinHeadChar`（pinyin4j，GPL-2.0）
                // 已由自研 Rust 核 `DecoderNative.pinyinHead` 等效替代（行为对齐：
                // 汉字取读音首字母、字母原样保留、标点数字丢弃、截断 4 个）。
                //
                // 【无条件同步】此前只在结果非空时才写入 ⇒ 内容被删空、或只剩数字标点时
                // 快捷码框会残留上一次的值，下一次提交就把过期/错误的码存进去了。
                val src = editable.toString()
                val code = DecoderNative.pinyinHeadSafe(src, 4)
                android.util.Log.i("EditPhrases", "autoCode src='$src' -> '$code'")
                mEtPhrasesQuickCode.setText(code)
                mEtPhrasesQuickCode.setSelection(code.length)
            }
        })
    }

    fun clearPhrasesContent() {
        mEtPhrases.setText("")
        mEtPhrasesQuickCode.setText("")
    }

    fun addPhrasesHandle() {
        val content = mEtPhrases.text.toString()
        if(content.isNotBlank()) {
            val pinYinHeadChar  = mEtPhrasesQuickCode.text.toString()
            val pinYinHeadT9 = pinYinHeadChar.map { T9PinYinUtils.pinyin2T9Key(it)}.joinToString("")
            val pinYinHeadLX17 = pinYinHeadChar.map { LX17PinYinUtils.pinyin2Lx17Key(it)}.joinToString("")
            val phrase =  Phrase(content = content, t9 = pinYinHeadT9, qwerty = pinYinHeadChar, lx17 = pinYinHeadLX17)
            DataBaseKT.instance.phraseDao().insert(phrase)
            // 【修复】这里此前**只写 Room 表**（供本面板的列表显示），而打字时的常用语联想
            // 走的是 `PhraseStore`（见 `DecoderEngine.phraseCandidatesFor`）⇒ 在键盘上加的常用语
            // **永远不会出现在候选里**（用户报"手机的常用语没有自动关联到输入"）。
            // 双写：Room 保留给本面板列表，PhraseStore 负责输入联想。
            com.dadashurufa.ime.engine.PhraseStore.add(content, pinYinHeadChar)
            android.util.Log.i("EditPhrases", "add content='$content' code='$pinYinHeadChar' (Room+PhraseStore)")
            KeyboardManager.instance.switchKeyboard(InputModeSwitcher.skbImeLayout)
        }
    }

    fun setExtraData(extra:Phrase) {
        val content = extra.content
        val qwerty = extra.qwerty
        mEtPhrases.setText(content)
        mEtPhrases.setSelection(content.length)
        mEtPhrasesQuickCode.setText(qwerty)
        mEtPhrasesQuickCode.setSelection(qwerty.length)
    }

    fun commitText(text:String) {
        val currentView = if(mEtPhrasesQuickCode.isFocused)mEtPhrasesQuickCode else mEtPhrases
        currentView.commitText(text)
    }

    fun sendKeyEvent(keyCode: Int) {
        val currentView = if(mEtPhrasesQuickCode.isFocused)mEtPhrasesQuickCode else mEtPhrases
        when(keyCode){
            KeyEvent.KEYCODE_DEL ->{
                currentView.onKeyDown(keyCode, KeyEvent(KeyEvent.ACTION_DOWN, keyCode))
                currentView.onKeyUp(keyCode, KeyEvent(KeyEvent.ACTION_UP, keyCode))
            }
            KeyEvent.KEYCODE_ENTER ->{
                addPhrasesHandle()
            }
            else -> {
                val unicodeChar: Char = KeyEvent(KeyEvent.ACTION_DOWN, keyCode).unicodeChar.toChar()
                if (unicodeChar != Character.MIN_VALUE)currentView.commitText(unicodeChar.toString())
            }
        }
    }

    fun updateTheme(theme: Theme) {
        val keyTextColor = ThemeManager.activeTheme.keyTextColor
        setBackgroundColor(theme.barColor)
        mEtPhrases.background = GradientDrawable().apply {
            setColor(ThemeManager.activeTheme.keyBackgroundColor)
            shape = GradientDrawable.RECTANGLE
            cornerRadius = ThemeManager.prefs.keyRadius.getValue().toFloat()
        }
        mEtPhrases.setTextColor(keyTextColor)
        mEtPhrases.setHintTextColor(keyTextColor)
        mEtPhrasesTips.setTextColor(keyTextColor)
        mEtPhrasesQuickCode.setTextColor(keyTextColor)
    }
}