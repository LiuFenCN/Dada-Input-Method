package com.dadashurufa.ime.shell.manager

import android.view.KeyEvent
import android.view.inputmethod.EditorInfo
import com.dadashurufa.ime.shell.application.CustomConstant
import com.dadashurufa.ime.shell.prefs.AppPrefs.Companion.getInstance
import com.dadashurufa.ime.shell.keyboard.KeyboardManager
import com.dadashurufa.ime.shell.keyboard.container.InputBaseContainer
import com.dadashurufa.ime.shell.utils.KeyboardLoaderUtil
import com.dadashurufa.ime.engine.core.Kernel

/**
 * 输入法模式转换器。设置输入法的软键盘。
 */
object InputModeSwitcher {
    /**
     * User defined key code, used by soft keyboard. 选择候选词按键。
     */
    const val USER_KEYCODE_SELECTED = -1

    /**
     * User defined key code, used by soft keyboard. 语言键的code,语言切换键。
     */
    const val USER_KEYCODE_LANG = -2

    /**
     * User defined key code, used by soft keyboard. 语言键的code,符号键盘切换键。
     */
    const val USER_KEYCODE_SYMBOL = -3

    /**
     * User defined key code, used by soft keyboard. 语言键的code,表情键盘切换键。
     */
    const val USER_KEYCODE_EMOJI = -4

    /**
     * User defined key code, used by soft keyboard. 语言键的code,数字键盘切换键。
     */
    const val USER_KEYCODE_NUMBER = -5

    /**
     * User defined key code, used by soft keyboard. 语言键的code,数字键盘返回按键。
     */
    const val USER_KEYCODE_RETURN = -6

    /**
     * User defined key code, used by soft keyboard. 语言键的code,编辑键盘。
     */
    const val USER_KEYCODE_TEXTEDIT = -7

    /**
     * User defined key code, used by soft keyboard. 逗号按钮，长按选择表情。
     */
    const val USER_KEYCODE_COMMA_EMOJI = -8

    /**
     * User defined key code, used by soft keyboard. 方向控制。或谷歌键盘的重输按钮
     */
    const val USER_KEYCODE_CURSOR_DIRECTION = -9

    /**
     * User defined key code, used by soft keyboard. 语言键的code,九宫格、手写符号侧栏占位符。
     */
    const val USER_KEYCODE_LEFT_SYMBOL = -12

    /**
     * User defined key code, used by soft keyboard. 语言键的code,逗号（中文：，;英文：,）。
     */
    const val USER_KEYCODE_LEFT_COMMA = -13
    /**
     * User defined key code, used by soft keyboard. 语言键的code,句号（中文：。;英文：.）。
     */
    const val USER_KEYCODE_LEFT_PERIOD = -14
    /**
     * User defined key code, used by soft keyboard. 语言键的code,星号（*）。
     */
    const val USER_KEYCODE_STAR = -17

    /**
     * User defined key code, used by soft keyboard. 编辑键盘方向
     */
    const val USER_KEYCODE_SELECT_MODE = -18
    const val USER_KEYCODE_SELECT_ALL = -19
    const val USER_KEYCODE_CUT = -20
    const val USER_KEYCODE_COPY = -21
    const val USER_KEYCODE_PASTE = -22
    const val USER_KEYCODE_MOVE_START = -23
    const val USER_KEYCODE_MOVE_END = -24


    /**
     * Bits used to indicate soft keyboard layout. If none bit is set, the
     * current input mode does not require a soft keyboard.
     * 第8位指明软键盘的布局。如果最8位为0，那么就表明当前输入法模式不需要软键盘。
     */
    const val MASK_SKB_LAYOUT = 0xff00 //不同位代表意义:布局（2位）/语言/大小写/0/0/0/0

    /**
     * A kind of soft keyboard layout. An input mode should be anded with
     * [.MASK_SKB_LAYOUT] to get its soft keyboard layout. 指明标准的传统键盘,拼音
     */
    const val MASK_SKB_LAYOUT_QWERTY_PINYIN = 0x1000

    /**
     * A kind of soft keyboard layout. An input mode should be anded with
     * [.MASK_SKB_LAYOUT] to get its soft keyboard layout. 指明九宫格软键盘，拼音
     */
    const val MASK_SKB_LAYOUT_T9_PINYIN = 0x2000

    /**
     * A kind of soft keyboard layout. An input mode should be anded with
     * [.MASK_SKB_LAYOUT] to get its soft keyboard layout. 指明手写键
     */
    const val MASK_SKB_LAYOUT_HANDWRITING = 0x3000

    /**
     * A kind of soft keyboard layout. An input mode should be anded with
     * [.MASK_SKB_LAYOUT] to get its soft keyboard layout. 指明标准的传统键盘
     */
    const val MASK_SKB_LAYOUT_QWERTY_ABC = 0x4000

    /**
     * A kind of soft keyboard layout. An input mode should be anded with
     * [.MASK_SKB_LAYOUT] to get its soft keyboard layout. 指明数字键
     */
    const val MASK_SKB_LAYOUT_NUMBER = 0x5000

    /**
     * A kind of soft keyboard layout. An input mode should be anded with
     * [.MASK_SKB_LAYOUT] to get its soft keyboard layout. 指明乱序17
     */
    const val MASK_SKB_LAYOUT_LX17 = 0x6000

    /**
     * A kind of soft keyboard layout. An input mode should be anded with
     * [.MASK_SKB_LAYOUT] to get its soft keyboard layout. 指明笔画键盘
     */
    const val MASK_SKB_LAYOUT_STROKE = 0x7000

    /**
     * A kind of soft keyboard layout. An input mode should be anded with
     * [.MASK_SKB_LAYOUT] to get its soft keyboard layout. 指明文本编辑键盘
     */
    const val MASK_SKB_LAYOUT_TEXTEDIT= 0x8000

    /** 14 键双拼（QW/ER/TY/UI/OP/AS/DF/GH/JK/L/ZX/CV/BN/M） */
    const val MASK_SKB_LAYOUT_14_PINYIN = 0x9000

    /**
     * 第6位指明语言。
     */
    private const val MASK_LANGUAGE = 0x00f0

    /**
     * Used to indicate the current language. An input mode should be anded with
     * [.MASK_LANGUAGE] to get this information. 指明中文语言。
     */
    const val MASK_LANGUAGE_CN = 0x0010

    /**
     * Used to indicate the current language. An input mode should be anded with
     * [.MASK_LANGUAGE] to get this information. 指明英文语言。
     */
    private const val MASK_LANGUAGE_EN = 0x0020

    /**
     * 指明软键盘状态为低（小写）。
     */
    private const val MASK_CASE_LOWER = 0x0000

    /**
     * Mode for inputing Chinese with soft keyboard. 九宫格软键盘、中文模式
     */
    const val MODE_T9_CHINESE = MASK_SKB_LAYOUT_T9_PINYIN or MASK_LANGUAGE_CN

    /**
     * Mode for inputing Chinese with soft keyboard. 手写软键盘、中文模式
     */
    const val MODE_HANDWRITING_CHINESE = MASK_SKB_LAYOUT_HANDWRITING or MASK_LANGUAGE_CN

    /**
     * Mode for inputing English lower characters with soft keyboard. 标准软键盘、英文、小写模式
     */
    private const val MODE_SKB_ENGLISH_LOWER = MASK_SKB_LAYOUT_QWERTY_ABC or MASK_LANGUAGE_EN

    /**
     * Unset mode. 未设置输入法模式。
     */
    private const val MODE_UNSET = 0
    /**
     * The input mode for the current edit box. 当前输入法的模式
     */
    private var mInputMode = MODE_UNSET

    /**
     * Used to remember recent mode to input language. 最近的语言输入法模式
     */
    private var mRecentLauageInputMode = MODE_UNSET

	@JvmField
	val mToggleStates = ToggleStates()

    class ToggleStates {
        @JvmField
        var modifiers = MASK_CASE_LOWER
        @JvmField
		var imeAction = 0
    }

    /** 【A2】当前输入框是否为密码/PIN/禁止个性化学习等敏感输入框。 */
    @JvmField
    var isSensitiveInput = false

    // 语言键盘
    val skbImeLayout: Int
        get() = mRecentLauageInputMode and MASK_SKB_LAYOUT

    // 键盘
    val skbLayout: Int
        get() = mInputMode and MASK_SKB_LAYOUT

    /**
     * 根据编辑框的 EditorInfo 信息获取软键盘的输入法模式。
     */
    fun requestInputWithSkb(editorInfo: EditorInfo) {
        val inputClass = editorInfo.inputType and EditorInfo.TYPE_MASK_CLASS
        val variation = editorInfo.inputType and EditorInfo.TYPE_MASK_VARIATION
        isSensitiveInput = when (inputClass) {
            EditorInfo.TYPE_CLASS_TEXT -> variation == EditorInfo.TYPE_TEXT_VARIATION_PASSWORD ||
                variation == EditorInfo.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD ||
                variation == EditorInfo.TYPE_TEXT_VARIATION_WEB_PASSWORD
            EditorInfo.TYPE_CLASS_NUMBER -> variation == EditorInfo.TYPE_NUMBER_VARIATION_PASSWORD
            else -> false
        } || (editorInfo.imeOptions and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING) != 0
        var newInputMode: Int
        when (inputClass) {
            EditorInfo.TYPE_CLASS_NUMBER, EditorInfo.TYPE_CLASS_PHONE, EditorInfo.TYPE_CLASS_DATETIME -> newInputMode = MASK_SKB_LAYOUT_NUMBER
            else -> {
                val v = variation
                newInputMode = if (isSensitiveInput || v == EditorInfo.TYPE_TEXT_VARIATION_EMAIL_ADDRESS || v == EditorInfo.TYPE_TEXT_VARIATION_PASSWORD
                    || v == EditorInfo.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD || v == EditorInfo.TYPE_TEXT_VARIATION_WEB_PASSWORD) {
                    MODE_SKB_ENGLISH_LOWER
                } else if(getInstance().keyboardSetting.keyboardLockEnglish.getValue()){
                    getInstance().internal.inputDefaultMode.getValue()
                } else{
                    getInstance().internal.inputMethodPinyinMode.getValue()
                }
            }
        }
        val hasNoEnterAction = (editorInfo.imeOptions and EditorInfo.IME_FLAG_NO_ENTER_ACTION) != 0
        mToggleStates.imeAction = if(hasNoEnterAction) 0 else editorInfo.imeOptions and EditorInfo.IME_MASK_ACTION
        if (newInputMode != mInputMode && MODE_UNSET != newInputMode) {
            saveInputMode(newInputMode)
            KeyboardManager.instance.switchKeyboard()
        }
        // 重新弹出键盘/切换输入框：清掉一次性 Shift（并自愈引擎侧残留的大小写），
        // 避免上一输入框遗留的 Shift 让新输入框首字母变大写；有意开启的 CapsLock 保留。
        resetCharCase()
        (KeyboardManager.instance.currentContainer as? InputBaseContainer)?.updateStates()
    }

    /**
     * 通过我们定义的软键盘的按键，切换输入法模式。
     */
    fun switchModeForUserKey(userKey: Int) {
        var newInputMode = MODE_UNSET
        if (USER_KEYCODE_LANG == userKey) {
            newInputMode = if (isChinese) MODE_SKB_ENGLISH_LOWER else getInstance().internal.inputMethodPinyinMode.getValue()
        } else if (USER_KEYCODE_NUMBER == userKey) {
            newInputMode = MASK_SKB_LAYOUT_NUMBER
        } else if (USER_KEYCODE_TEXTEDIT == userKey) {
            newInputMode = MASK_SKB_LAYOUT_TEXTEDIT
        } else if (USER_KEYCODE_RETURN == userKey) {
            newInputMode = if (mRecentLauageInputMode != 0) mRecentLauageInputMode else getInstance().internal.inputMethodPinyinMode.getValue()
        }
        saveInputMode(newInputMode)
        KeyboardManager.instance.switchKeyboard()
    }

    /**
     * 通过应用内设置，切换输入法模式。
     */
    fun switchModeForSetting(value: Pair<Int, String>) {
        val inputMode = value.first or MASK_LANGUAGE_CN
        getInstance().internal.inputMethodPinyinMode.setValue(inputMode)
        getInstance().internal.pinyinModeRime.setValue(value.second)
        KeyboardLoaderUtil.instance.clearKeyboardMap()
        KeyboardManager.instance.clearKeyboard()
        saveInputMode(inputMode)
        KeyboardManager.instance.switchKeyboard(skbImeLayout)
    }

    // 记录SHIFT点击时间，作为双击判断
    private var lsatClickTime = 0L

    fun processShiftKey(userKey: Int) {
        mToggleStates.modifiers = if(System.currentTimeMillis() - lsatClickTime < 300){
            KeyEvent.META_CAPS_LOCK_ON
        } else if (MASK_CASE_LOWER == mToggleStates.modifiers) {
            KeyEvent.META_SHIFT_ON
        } else {
            MASK_CASE_LOWER
        }
        Kernel.setCharCase(mToggleStates.modifiers)
        lsatClickTime = System.currentTimeMillis()
        (KeyboardManager.instance.currentContainer as? InputBaseContainer)?.updateStates()
    }

    val isNumberSkb: Boolean
        /**
         * 是否是数字盘输入法模式
         */
        get() = mInputMode and MASK_SKB_LAYOUT == MASK_SKB_LAYOUT_NUMBER

    val isTextEditSkb: Boolean
        get() = mInputMode and MASK_SKB_LAYOUT == MASK_SKB_LAYOUT_TEXTEDIT

    val isChinese: Boolean
        /**
         * 是否是中文语言。
         */
        get() = mInputMode and MASK_LANGUAGE == MASK_LANGUAGE_CN
    val isChineseT9: Boolean
        /**
         * 是否的9宫格中文语言
         */
        get() = mInputMode and (MASK_SKB_LAYOUT or MASK_LANGUAGE) == MODE_T9_CHINESE

    val isQwert: Boolean
        /**
         * 是否的全键中文语言
         */
        get() = mInputMode and MASK_SKB_LAYOUT == MASK_SKB_LAYOUT_QWERTY_PINYIN || mInputMode and MASK_SKB_LAYOUT == MASK_SKB_LAYOUT_QWERTY_ABC

    val isChineseHandWriting: Boolean
        /**
         * 手写中文语言
         */
        get() = mInputMode and (MASK_SKB_LAYOUT or MASK_LANGUAGE) == MODE_HANDWRITING_CHINESE
    val isEnglish: Boolean
        /**
         * 是否是软件盘英语模式
         */
        get() = mInputMode and MASK_LANGUAGE == MASK_LANGUAGE_EN
    val isLower: Boolean
        get() = mToggleStates.modifiers == MASK_CASE_LOWER

    /**
     * 保存新的输入法模式
     */
    fun saveInputMode(newInputMode: Int) {
        mInputMode = newInputMode // 设置新的输入法模式为当前的输入法模式
        if (isEnglish) {
            Kernel.initImeSchema(CustomConstant.SCHEMA_EN)
        } else {
            // 【哒哒输入法】根据键盘布局动态选择 schema，避免全键盘默认使用九键 schema 导致无法输入中文
            val schema = when (newInputMode and MASK_SKB_LAYOUT) {
                MASK_SKB_LAYOUT_QWERTY_PINYIN -> {
                    // 26键布局同时承载「全拼 / 小鹤等双拼 / 五笔86」。
                    // 双拼菜单(Pinyin26Double)与五笔菜单(PinyinWubi)都复用了该布局，
                    // 若 pinyinModeRime 已是双拼方案或 wubi 则保留之，否则退回全拼，
                    // 否则切过去会被本分支强行压回全拼。
                    val stored = getInstance().internal.pinyinModeRime.getValue()
                    if (stored == CustomConstant.SCHEMA_ZH_WUBI) stored
                    else if (stored.startsWith(CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY)) stored
                    else CustomConstant.SCHEMA_ZH_QWERTY
                }
                MASK_SKB_LAYOUT_T9_PINYIN -> {
                    // 九键布局同时承载「九键全拼」与「九键双拼」：pinyinModeRime
                    // 若是 t9_double_pinyin_* 需保留，否则退回全拼 T9。
                    val stored = getInstance().internal.pinyinModeRime.getValue()
                    if (CustomConstant.isT9DoubleSchema(stored)) stored else CustomConstant.SCHEMA_ZH_T9
                }
                MASK_SKB_LAYOUT_14_PINYIN -> {
                    // 14 键布局只承载 14 键双拼；pinyinModeRime 若是 t14_double_pinyin_* 保留方案，否则默认小鹤。
                    val stored = getInstance().internal.pinyinModeRime.getValue()
                    val normalized = if (CustomConstant.isT14DoubleSchema(stored)) stored
                    else CustomConstant.SCHEMA_ZH_T14_DOUBLE_FLYPY + "flypy"
                    if (normalized != stored) getInstance().internal.pinyinModeRime.setValue(normalized)
                    normalized
                }
                MASK_SKB_LAYOUT_LX17 -> CustomConstant.SCHEMA_ZH_DOUBLE_LX17
                MASK_SKB_LAYOUT_HANDWRITING -> CustomConstant.SCHEMA_ZH_HANDWRITING
                MASK_SKB_LAYOUT_STROKE -> CustomConstant.SCHEMA_ZH_STROKE
                else -> getInstance().internal.pinyinModeRime.getValue()
            }
            Kernel.initImeSchema(schema)
        }
        if (isChinese || isEnglish) {
            mRecentLauageInputMode = mInputMode
            getInstance().internal.inputDefaultMode.setValue(mInputMode)
        }
        val currentSchema = try { Kernel.getCurrentRimeSchema() } catch (_: Throwable) { "" }
        // 九键拼音(T9)必须发小写字母：t9_pinyin 的 speller 用 xlit 把小写 a-z 投影成组字母(wo→WM)，
        // 大写不在 alphabet(ADGJMPTWadgjmptw) → 被 speller 拒 → 打不出中文。故 T9 用 MASK_CASE_LOWER(0)。
        // 笔画(stroke)/双拼(LX17)直接吃大写组字母，保留 CAPS_LOCK。
        mToggleStates.modifiers = when(currentSchema) {
            CustomConstant.SCHEMA_ZH_STROKE, CustomConstant.SCHEMA_ZH_DOUBLE_LX17 -> KeyEvent.META_CAPS_LOCK_ON
            else -> MASK_CASE_LOWER
        }
        // 【修复「九键切英文默认全大写」】上面只是把 UI 侧 modifiers 归零，引擎另有一份
        // DecoderEngine.charCase（只有 processShiftKey / resetCharCase 会写）。若之前在任何
        // 模式双击过 Shift（CAPS_LOCK_ON）或单击过 Shift（SHIFT_ON）后直接切模式，引擎这份
        // 会原样带进新模式：切到英文后 applyCase 把候选/组字串/上屏文本整体大写，而且
        // resetCharCase 只处理 SHIFT_ON、九键又没有 Shift 键可清 ⇒ 只能重启输入法。
        // 模式切换一律以「小写态」启动引擎（笔画/LX17 的 CAPS_LOCK 只是 prism 路由用的
        // modifiers 中间量，不是用户可见的大小写）。
        Kernel.setCharCase(MASK_CASE_LOWER)
        // 切换模式时清掉双击计时，避免切过去第一下 Shift 被误判为双击 CapsLock。
        lsatClickTime = 0L
    }

    /**
     * 大写模式下输入任何按键后，Shift按键状态重置一下
     *
     * 【修复「英文每个词首字母都自动大写」】只重置 mToggleStates 是不够的：
     * 引擎里另有一份 charCase（DecoderEngine.charCase，由 Kernel.setCharCase 写入），
     * 它只增不减 —— 用户哪怕只点过一次 Shift，这一份也会永久停在 META_SHIFT_ON，
     * 之后每次英文候选/组字串都被 applyCase 的 titlecase 分支处理，
     * 表现就是「自动首字母大写」，且关不掉。这里必须同步回引擎。
     */
    fun resetCharCase() {
        when {
            mToggleStates.modifiers == KeyEvent.META_SHIFT_ON -> {
                mToggleStates.modifiers = MASK_CASE_LOWER
                Kernel.setCharCase(MASK_CASE_LOWER)
                (KeyboardManager.instance.currentContainer as? InputBaseContainer)?.updateStates()
            }
            mToggleStates.modifiers == MASK_CASE_LOWER -> {
                // 自愈：UI 已是小写态但引擎 charCase 仍残留旧值（如历史版本遗留的
                // SHIFT/CAPS_LOCK）时，顺手把引擎拉回小写。charCase 原本就是 0 时
                // DecoderEngine.setCharCase → applyCase 会立即返回，热路径开销可忽略。
                Kernel.setCharCase(MASK_CASE_LOWER)
            }
        }
    }

    /**
     * 重置输入法模式
     */
    fun reset( ) {
        mInputMode = MODE_UNSET
        mRecentLauageInputMode = MODE_UNSET
        mToggleStates.modifiers = MASK_CASE_LOWER
        lsatClickTime = 0L
        Kernel.setCharCase(MASK_CASE_LOWER)
    }

}
