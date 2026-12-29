package com.dadashurufa.ime.shell.utils

import android.view.KeyEvent
import com.dadashurufa.ime.shell.application.CustomConstant
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.entity.keyboard.SoftKey
import com.dadashurufa.ime.shell.entity.keyboard.SoftKeyToggle
import com.dadashurufa.ime.shell.entity.keyboard.SoftKeyboard
import com.dadashurufa.ime.shell.entity.keyboard.ToggleState
import com.dadashurufa.ime.shell.keyboard.KeyPreset
import com.dadashurufa.ime.shell.keyboard.KeyboardData
import com.dadashurufa.ime.shell.manager.InputModeSwitcher
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.prefs.behavior.DoublePinyinSchemaMode
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton
import com.dadashurufa.ime.shell.keyboard.doubleAbcMnemonicPreset
import com.dadashurufa.ime.shell.keyboard.doubleFlyMnemonicPreset
import com.dadashurufa.ime.shell.keyboard.doubleMSMnemonicPreset
import com.dadashurufa.ime.shell.keyboard.doubleNaturalMnemonicPreset
import com.dadashurufa.ime.shell.keyboard.doubleSogouMnemonicPreset
import com.dadashurufa.ime.shell.keyboard.doubleShoudaoMnemonicPreset
import com.dadashurufa.ime.shell.keyboard.doubleZiguangMnemonicPreset
import com.dadashurufa.ime.shell.keyboard.lx17MnemonicPreset
import com.dadashurufa.ime.shell.prefs.behavior.SkbStyleMode
import java.util.LinkedList

/**
 * 键盘加载类  包括中文9键  中文26键 英文26键
 */
class KeyboardLoaderUtil private constructor() {
    private var rimeValue: String? = null
    private var mSkbValue: Int = 0
    private var numberLine: Boolean = false
    private var skbStyleMode: SkbStyleMode = SkbStyleMode.Classic
    fun clearKeyboardMap() {
        mSoftKeyboardMap.clear()
    }

    private fun loadBaseSkb(skbValue: Int): SoftKeyboard {
        // 哒哒自有设计沿用同一套按键坐标/功能键数据，具体外观由 TextKeyboard + DadaKeyboardSkin 绘制。
        skbStyleMode = when (ThemeManager.prefs.skbStyleMode.getValue()) {
            SkbStyleMode.Dada -> SkbStyleMode.Classic
            else -> ThemeManager.prefs.skbStyleMode.getValue()
        }
        mSkbValue = skbValue
        // shift键状态
        // 直输状态
        val shiftToggleStates = LinkedList<ToggleState>()
        shiftToggleStates.add(ToggleState(0))
        shiftToggleStates.add(ToggleState(1))
        shiftToggleStates.add(ToggleState(2))
        // 拼写模式
        shiftToggleStates.add(ToggleState(3))
        shiftToggleStates.add(ToggleState(4))
        shiftToggleStates.add(ToggleState(5))

        val softKeyboard: SoftKeyboard?
        numberLine = AppPrefs.getInstance().keyboardSetting.abcNumberLine.getValue()
        val rows: MutableList<List<SoftKey>> = LinkedList()
        if (numberLine) {
            val qwertyKeys = createNumberLineKeys(arrayOf(1, 2, 3, 4, 5, 6, 7, 8, 9, 0))
            rows.add(qwertyKeys.asList())
        }
        when(skbValue){
            InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_PINYIN -> {  // 1000  拼音全键
                rimeValue = AppPrefs.getInstance().internal.pinyinModeRime.getValue()
                var keyBeans = mutableListOf<SoftKey>()
                val keys = when (rimeValue) {
                    CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + DoublePinyinSchemaMode.mspy,
                    CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + DoublePinyinSchemaMode.sogou,
                    CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + DoublePinyinSchemaMode.ziguang -> arrayListOf(
                        arrayOf(45, 51, 33, 46, 48, 53, 49, 37, 43, 44),
                        arrayOf(29, 47, 32, 34, 35, 36, 38, 39, 40),
                        arrayOf(74, 54, 52, 31, 50, 30, 42, 41, KeyEvent.KEYCODE_DEL),)
                    else -> {
                        KeyboardData.layoutQwertyCn[skbStyleMode]!!
                    }
                }
                var qwertyKeys = createQwertyPYKeys(keys[0])
                keyBeans.addAll(qwertyKeys)
                rows.add(keyBeans)
                keyBeans = LinkedList()
                qwertyKeys = createQwertyPYKeys(keys[1])
                qwertyKeys.first().apply {
                    mLeftF = 0.06f
                }
                keyBeans.addAll(qwertyKeys)
                rows.add(keyBeans)
                keyBeans = LinkedList()
                qwertyKeys = createQwertyPYKeys(keys[2])
                qwertyKeys.first().apply {
                    widthF = 0.147f
                }
                qwertyKeys.last().apply {
                    widthF = 0.147f
                }
                if(skbStyleMode == SkbStyleMode.Google) {
                    val softKeyToggle = createKeyToggle(KeyEvent.KEYCODE_SHIFT_LEFT)
                    softKeyToggle.widthF = 0.147f
                    softKeyToggle.setToggleStates(shiftToggleStates)
                    qwertyKeys[0] = softKeyToggle
                }
                keyBeans.addAll(qwertyKeys)
                rows.add(keyBeans)
                keyBeans = lastRows(skbValue)
                rows.add(keyBeans)
            }
            InputModeSwitcher.MASK_SKB_LAYOUT_T9_PINYIN -> {  // 2000  T9键键
                rimeValue = AppPrefs.getInstance().internal.pinyinModeRime.getValue()
                var keyBeans: MutableList<SoftKey> = LinkedList()
                val keys = KeyboardData.layoutT9Cn[skbStyleMode]!!
                var t9Key = createT9Keys(keys[0])
                t9Key.first().apply {
                    widthF = 0.18f
                    heightF = 0.75f
                }
                t9Key.last().widthF = 0.18f
                keyBeans.addAll(t9Key)
                rows.add(keyBeans)
                keyBeans = LinkedList()
                t9Key = createT9Keys(keys[1])
                t9Key.first().mLeftF = 0.185f
                t9Key.last().widthF = 0.18f
                keyBeans.addAll(t9Key)
                rows.add(keyBeans)
                keyBeans = LinkedList()
                t9Key = createT9Keys(keys[2])
                t9Key.first().mLeftF = 0.185f
                t9Key.last().apply {
                    widthF = 0.18f
                    stateId = 7
                }
                keyBeans.addAll(t9Key)
                rows.add(keyBeans)
                keyBeans = lastRows(skbValue)
                rows.add(keyBeans)

            }
            InputModeSwitcher.MASK_SKB_LAYOUT_14_PINYIN -> { // 9000 14键双拼
                rimeValue = AppPrefs.getInstance().internal.pinyinModeRime.getValue()
                val preset = doubleMnemonicPresetFor(rimeValue)
                // 三行字母：QW ER TY UI OP / AS DF GH JK L / ZX CV BN M + 退格
                val rowGroups = listOf(
                    arrayOf(intArrayOf(KeyEvent.KEYCODE_Q, KeyEvent.KEYCODE_W), intArrayOf(KeyEvent.KEYCODE_E, KeyEvent.KEYCODE_R),
                        intArrayOf(KeyEvent.KEYCODE_T, KeyEvent.KEYCODE_Y), intArrayOf(KeyEvent.KEYCODE_U, KeyEvent.KEYCODE_I),
                        intArrayOf(KeyEvent.KEYCODE_O, KeyEvent.KEYCODE_P)),
                    arrayOf(intArrayOf(KeyEvent.KEYCODE_A, KeyEvent.KEYCODE_S), intArrayOf(KeyEvent.KEYCODE_D, KeyEvent.KEYCODE_F),
                        intArrayOf(KeyEvent.KEYCODE_G, KeyEvent.KEYCODE_H), intArrayOf(KeyEvent.KEYCODE_J, KeyEvent.KEYCODE_K),
                        intArrayOf(KeyEvent.KEYCODE_L)),
                    arrayOf(intArrayOf(KeyEvent.KEYCODE_Z, KeyEvent.KEYCODE_X), intArrayOf(KeyEvent.KEYCODE_C, KeyEvent.KEYCODE_V),
                        intArrayOf(KeyEvent.KEYCODE_B, KeyEvent.KEYCODE_N), intArrayOf(KeyEvent.KEYCODE_M)),
                )
                for ((rowIdx, groups) in rowGroups.withIndex()) {
                    val keyBeans = createFourteenKeys(groups, preset, if (rowIdx == 2) 0.173f else 0.198f).toMutableList()
                    if (rowIdx == 0) {
                        keyBeans.forEachIndexed { i, k -> k.labelSmall = (i + 1).toString() }
                    } else if (rowIdx == 1) {
                        val nums = arrayOf("6", "7", "8", "9", "0")
                        keyBeans.forEachIndexed { i, k -> k.labelSmall = nums.getOrElse(i) { "" } }
                    }
                    if (rowIdx == 2) {
                        // 与全键布局一致：第三行最左为固定的「分词」键（APOSTROPHE），不是大小写切换键
                        val split = createQwertyPYKeys(arrayOf(KeyEvent.KEYCODE_APOSTROPHE))[0]
                        split.widthF = 0.147f
                        keyBeans.add(0, split)
                        val del = createQwertyPYKeys(arrayOf(KeyEvent.KEYCODE_DEL))[0]
                        del.widthF = 0.148f
                        keyBeans.add(del)
                    }
                    rows.add(keyBeans)
                }
                rows.add(lastRows(skbValue))
            }
            InputModeSwitcher.MASK_SKB_LAYOUT_HANDWRITING -> {// 3000 手写键盘
                var keyBeans: MutableList<SoftKey> = LinkedList()
                val keys = KeyboardData.layoutHandwritingCn[skbStyleMode]!!
                var handwritingKey = createHandwritingKey(keys[0][0]) // 符号站位
                handwritingKey.mLeftF = 0.815f
                handwritingKey.heightF = 0.50f
                keyBeans.add(handwritingKey)
                rows.add(keyBeans)
                keyBeans = LinkedList()
                handwritingKey = createHandwritingKey(keys[1][0])
                handwritingKey.mLeftF = 0.815f
                keyBeans.add(handwritingKey)
                rows.add(keyBeans)
                keyBeans = lastRows(skbValue)
                rows.add(keyBeans)
            }
            InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_ABC -> {// 4000 英文全键
                var keyBeans: MutableList<SoftKey> = LinkedList()
                val keys = KeyboardData.layoutQwertyEn[skbStyleMode]!!
                var qwertyKeys = createQwertyKeys(keys[0])
                keyBeans.addAll(qwertyKeys)
                rows.add(keyBeans)
                keyBeans = LinkedList()
                qwertyKeys = createQwertyKeys(keys[1])
                qwertyKeys.first().apply {
                    mLeftF = 0.06f
                }
                keyBeans.addAll(qwertyKeys)
                rows.add(keyBeans)
                keyBeans = LinkedList()
                val softKeyToggle = createKeyToggle(KeyEvent.KEYCODE_SHIFT_LEFT)
                softKeyToggle.widthF = 0.147f
                softKeyToggle.setToggleStates(shiftToggleStates)
                keyBeans.add(softKeyToggle)
                keyBeans.addAll(createQwertyKeys(keys[2]))
                keyBeans.last().apply {
                    widthF = 0.147f
                }
                rows.add(keyBeans)
                keyBeans = lastRows(skbValue)
                keyBeans[keyBeans.size -2].stateId = 1
                rows.add(keyBeans)
            }
            InputModeSwitcher.MASK_SKB_LAYOUT_NUMBER -> {  // 5000 数字键盘
                var keyBeans: MutableList<SoftKey> = LinkedList()
                val keys =  KeyboardData.layoutT9Number[skbStyleMode]!!
                var t9Keys = createT9NumberKeys(keys[0])
                t9Keys.first().apply {
                    widthF = 0.18f
                    heightF = 0.75f
                }
                t9Keys.last().widthF = 0.18f
                keyBeans.addAll(t9Keys)
                rows.add(keyBeans)

                keyBeans = LinkedList()
                t9Keys = createT9NumberKeys(keys[1])
                t9Keys.first().mLeftF = 0.185f
                t9Keys.last().widthF = 0.18f
                keyBeans.addAll(t9Keys)
                rows.add(keyBeans)

                keyBeans = LinkedList()
                t9Keys = createT9NumberKeys(keys[2])
                t9Keys.first().mLeftF = 0.185f
                t9Keys.last().widthF = 0.18f
                keyBeans.addAll(t9Keys)
                rows.add(keyBeans)
                keyBeans = lastRows(skbValue)
                rows.add(keyBeans)
            }
            InputModeSwitcher.MASK_SKB_LAYOUT_LX17 -> {     // 6000 乱序17键盘（已无用户入口，保留内部布局）
                var keyBeans: MutableList<SoftKey> = LinkedList()
                val keys = KeyboardData.layoutLX17Cn[skbStyleMode]!!
                var lX17Keys = createLX17Keys(keys[0], 0.165f)
                keyBeans.addAll(lX17Keys)
                rows.add(keyBeans)
                keyBeans = LinkedList()
                lX17Keys = createLX17Keys(keys[1], 0.165f)
                keyBeans.addAll(lX17Keys)
                rows.add(keyBeans)
                keyBeans = LinkedList()
                lX17Keys = createLX17Keys(keys[2], 0.165f)
                keyBeans.addAll(lX17Keys)
                rows.add(keyBeans)
                keyBeans = lastRows(skbValue)
                rows.add(keyBeans)
            }
            InputModeSwitcher.MASK_SKB_LAYOUT_STROKE -> {  // 7000  笔画键盘
                var keyBeans: MutableList<SoftKey> = LinkedList()
                val keys =  KeyboardData.layoutStrokeCn[skbStyleMode]!!
                var t9Key = createT9Keys(keys[0])
                t9Key.first().apply {
                    widthF = 0.18f
                    heightF = 0.75f
                }
                t9Key.last().widthF = 0.18f
                keyBeans.addAll(t9Key)
                rows.add(keyBeans)
                keyBeans = LinkedList()
                t9Key = createT9Keys(keys[1])
                t9Key.first().mLeftF = 0.185f
                t9Key.last().widthF = 0.18f
                keyBeans.addAll(t9Key)
                rows.add(keyBeans)
                keyBeans = LinkedList()
                t9Key = createT9Keys(keys[2])
                t9Key.first().mLeftF = 0.185f
                t9Key.last().widthF = 0.18f
                keyBeans.addAll(t9Key)
                rows.add(keyBeans)
                keyBeans = lastRows(skbValue)
                rows.add(keyBeans)
            }
            InputModeSwitcher.MASK_SKB_LAYOUT_TEXTEDIT -> {     // 8000 文本编辑键盘
                var keyBeans: MutableList<SoftKey> = LinkedList()
                val keys =  KeyboardData.layoutTextEdit[skbStyleMode]!!
                var editKeys = createTextEditKeys(keys[0])
                editKeys[0].heightF = 0.75f
                editKeys[2].heightF = 0.75f
                keyBeans.addAll(editKeys)
                rows.add(keyBeans)
                keyBeans = LinkedList()
                editKeys = createTextEditKeys(keys[1])
                editKeys[0].mLeftF = 0.25f
                editKeys[1].mLeftF = 0.75f
                keyBeans.addAll(editKeys)
                rows.add(keyBeans)
                keyBeans = LinkedList()
                editKeys = createTextEditKeys(keys[2])
                editKeys[0].mLeftF = 0.25f
                editKeys[1].mLeftF = 0.75f
                keyBeans.addAll(editKeys)
                rows.add(keyBeans)
                keyBeans = LinkedList()
                editKeys = createTextEditKeys(keys[3])
                editKeys[0].widthF = 0.33f
                editKeys[1].widthF = 0.33f
                editKeys[2].widthF = 0.33f
                keyBeans.addAll(editKeys)
                rows.add(keyBeans)
            }
        }
        val numberLineSkb = when(skbStyleMode){
            SkbStyleMode.Dada -> numberLine
            SkbStyleMode.Classic -> numberLine
            SkbStyleMode.Samsung -> numberLine
            SkbStyleMode.Google -> numberLine
        }
        softKeyboard = getSoftKeyboard(rows, numberLineSkb)
        mSoftKeyboardMap[skbValue] = softKeyboard
        return softKeyboard
    }

    // 键盘最后一行（各键盘统一，数字键盘稍微不同）
    private fun lastRows(skbValue: Int): MutableList<SoftKey> {
        val enterToggleStates = listOf(ToggleState("去往", 2), ToggleState("搜索", 3), ToggleState("发送", 4),
            ToggleState("下一个", 5), ToggleState("完成", 6), ToggleState("上一个", 7))
        val softKeyToggle = createKeyToggle(KeyEvent.KEYCODE_ENTER)
        softKeyToggle.widthF = 0.18f
        softKeyToggle.stateId = 0
        softKeyToggle.setToggleStates(enterToggleStates)
        val keyBeans = mutableListOf<SoftKey>()
        val t9Keys = when(skbValue){
            InputModeSwitcher.MASK_SKB_LAYOUT_T9_PINYIN, InputModeSwitcher.MASK_SKB_LAYOUT_HANDWRITING, InputModeSwitcher.MASK_SKB_LAYOUT_STROKE ->{
                if(skbStyleMode == SkbStyleMode.Google){
                    createT9Keys(arrayOf(InputModeSwitcher.USER_KEYCODE_NUMBER, InputModeSwitcher.USER_KEYCODE_COMMA_EMOJI, InputModeSwitcher.USER_KEYCODE_LANG,
                        KeyEvent.KEYCODE_SPACE, InputModeSwitcher.USER_KEYCODE_LEFT_PERIOD))
                } else if(skbStyleMode == SkbStyleMode.Samsung){
                    createT9Keys(arrayOf(InputModeSwitcher.USER_KEYCODE_SYMBOL, InputModeSwitcher.USER_KEYCODE_LANG,
                        KeyEvent.KEYCODE_SPACE, InputModeSwitcher.USER_KEYCODE_NUMBER))
                } else {
                    createT9Keys(arrayOf(InputModeSwitcher.USER_KEYCODE_SYMBOL, InputModeSwitcher.USER_KEYCODE_NUMBER,
                            KeyEvent.KEYCODE_SPACE, InputModeSwitcher.USER_KEYCODE_LANG))
                }
            }
            InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_ABC -> {
                if(skbStyleMode == SkbStyleMode.Google){
                    createQwertyKeys(arrayOf(InputModeSwitcher.USER_KEYCODE_NUMBER, InputModeSwitcher.USER_KEYCODE_COMMA_EMOJI, InputModeSwitcher.USER_KEYCODE_LANG,
                        KeyEvent.KEYCODE_SPACE, InputModeSwitcher.USER_KEYCODE_LEFT_PERIOD))
                } else if (skbStyleMode == SkbStyleMode.Samsung) {
                    createQwertyKeys(arrayOf(InputModeSwitcher.USER_KEYCODE_SYMBOL, InputModeSwitcher.USER_KEYCODE_LANG,
                        InputModeSwitcher.USER_KEYCODE_LEFT_COMMA, KeyEvent.KEYCODE_SPACE, InputModeSwitcher.USER_KEYCODE_LEFT_PERIOD, InputModeSwitcher.USER_KEYCODE_NUMBER))
                } else {
                    createQwertyKeys(arrayOf(InputModeSwitcher.USER_KEYCODE_SYMBOL, InputModeSwitcher.USER_KEYCODE_NUMBER,
                            InputModeSwitcher.USER_KEYCODE_LEFT_PERIOD, KeyEvent.KEYCODE_SPACE, InputModeSwitcher.USER_KEYCODE_LANG))
                }
            }
            InputModeSwitcher.MASK_SKB_LAYOUT_NUMBER -> {
                createT9NumberKeys(arrayOf(InputModeSwitcher.USER_KEYCODE_SYMBOL, InputModeSwitcher.USER_KEYCODE_RETURN, 7, KeyEvent.KEYCODE_SPACE))
            }
            InputModeSwitcher.MASK_SKB_LAYOUT_LX17 -> {
                if(skbStyleMode == SkbStyleMode.Google){
                    createT9Keys(arrayOf(InputModeSwitcher.USER_KEYCODE_NUMBER, InputModeSwitcher.USER_KEYCODE_COMMA_EMOJI, InputModeSwitcher.USER_KEYCODE_LANG,
                        KeyEvent.KEYCODE_SPACE, InputModeSwitcher.USER_KEYCODE_LEFT_PERIOD))
                } else if (skbStyleMode == SkbStyleMode.Samsung) {
                    createLX17Keys(arrayOf(InputModeSwitcher.USER_KEYCODE_SYMBOL, InputModeSwitcher.USER_KEYCODE_LANG,
                        InputModeSwitcher.USER_KEYCODE_LEFT_COMMA, KeyEvent.KEYCODE_SPACE, InputModeSwitcher.USER_KEYCODE_NUMBER))
                } else {
                    createLX17Keys(arrayOf(InputModeSwitcher.USER_KEYCODE_SYMBOL, InputModeSwitcher.USER_KEYCODE_NUMBER,
                            InputModeSwitcher.USER_KEYCODE_LEFT_COMMA, KeyEvent.KEYCODE_SPACE, InputModeSwitcher.USER_KEYCODE_LANG))
                }
            }
            else -> { //0x1000 InputModeSwitcherManager.MASK_SKB_LAYOUT_QWERTY_PINYIN
                if(skbStyleMode == SkbStyleMode.Google){
                    createQwertyPYKeys(arrayOf(InputModeSwitcher.USER_KEYCODE_NUMBER, InputModeSwitcher.USER_KEYCODE_COMMA_EMOJI, InputModeSwitcher.USER_KEYCODE_LANG,
                        KeyEvent.KEYCODE_SPACE, InputModeSwitcher.USER_KEYCODE_LEFT_PERIOD))
                } else if (skbStyleMode == SkbStyleMode.Samsung) {
                    createQwertyPYKeys(arrayOf(InputModeSwitcher.USER_KEYCODE_SYMBOL, InputModeSwitcher.USER_KEYCODE_LANG,
                        InputModeSwitcher.USER_KEYCODE_LEFT_COMMA, KeyEvent.KEYCODE_SPACE, InputModeSwitcher.USER_KEYCODE_LEFT_PERIOD, InputModeSwitcher.USER_KEYCODE_NUMBER))
                } else {
                    createQwertyPYKeys(arrayOf(InputModeSwitcher.USER_KEYCODE_SYMBOL, InputModeSwitcher.USER_KEYCODE_NUMBER,
                            InputModeSwitcher.USER_KEYCODE_LEFT_COMMA, KeyEvent.KEYCODE_SPACE, InputModeSwitcher.USER_KEYCODE_LANG))
                }
            }
        }
        if (skbStyleMode == SkbStyleMode.Google) {
            t9Keys[2].stateId = 2
            when (t9Keys.size) {
                6 -> {
                    t9Keys[0].widthF = 0.185f;t9Keys[1].widthF = 0.1f
                    t9Keys[2].widthF = 0.1f;t9Keys[3].widthF = 0.23f
                    t9Keys[4].widthF = 0.1f;t9Keys[5].widthF = 0.1f
                    softKeyToggle.widthF = 0.185f
                }
                5 -> {
                    t9Keys[0].widthF = 0.185f;t9Keys[1].widthF = 0.1f
                    t9Keys[2].widthF = 0.1f;t9Keys[3].widthF = 0.33f
                    t9Keys[4].widthF = 0.1f;softKeyToggle.widthF = 0.185f
                }
                else -> {
                    softKeyToggle.widthF = 0.18f
                    t9Keys[0].widthF = 0.18f;t9Keys[1].widthF = 0.21f
                    t9Keys[2].widthF = 0.21f;t9Keys[3].widthF = 0.21f
                }
            }
        } else if (skbStyleMode == SkbStyleMode.Samsung) {
            if(skbValue == 0x4000)t9Keys[1].stateId = 1
            when (t9Keys.size) {
                6 -> {
                    t9Keys[0].widthF = 0.1457f;t9Keys[1].widthF = 0.1457f
                    t9Keys[2].widthF = 0.099f;t9Keys[3].widthF = 0.2f
                    t9Keys[4].widthF = 0.099f;t9Keys[5].widthF = 0.1457f
                    softKeyToggle.widthF = 0.1457f
                }
                5 -> {
                    t9Keys[0].widthF = 0.16f;t9Keys[1].widthF = 0.099f
                    t9Keys[2].widthF = 0.099f;t9Keys[3].widthF = 0.38f
                    t9Keys[4].widthF = 0.099f;softKeyToggle.widthF = 0.16f
                }
                else -> {
                    softKeyToggle.widthF = 0.18f
                    t9Keys[0].widthF = 0.18f;t9Keys[1].widthF = 0.21f
                    t9Keys[2].widthF = 0.21f;t9Keys[3].widthF = 0.21f
                }
            }
        } else {
            if (t9Keys.size == 5) {
                softKeyToggle.widthF = 0.147f
                t9Keys[0].widthF = 0.147f;t9Keys[1].widthF = 0.099f
                t9Keys[2].widthF = 0.099f;t9Keys[3].widthF = 0.396f
                t9Keys[4].widthF = 0.099f
            } else {
                t9Keys[0].widthF = 0.18f;t9Keys[1].widthF = 0.147f
                t9Keys[2].widthF = 0.336f;t9Keys[3].widthF = 0.147f
            }
        }
        keyBeans.addAll(t9Keys)
        keyBeans.add(softKeyToggle)
        return keyBeans
    }

    fun changeSKBNumberRow() {
        for (skbValue in mSoftKeyboardMap.keys) {
            loadBaseSkb(skbValue)
        }
    }

    fun getSoftKeyboard(skbValue: Int): SoftKeyboard {
        var softKeyboard = mSoftKeyboardMap[skbValue]
        if (softKeyboard == null) {
            softKeyboard = loadBaseSkb(skbValue)
        }
        return softKeyboard
    }

    /** 生成键盘布局，主要用于计算键盘边界 */
    private fun getSoftKeyboard(rows: List<List<SoftKey>>, isNumberRow: Boolean): SoftKeyboard {
        var lastKeyBottom = 0f
        var lastKeyRight: Float
        var lastKeyTop: Float
        for (rowBean in rows) {
            lastKeyTop = lastKeyBottom  // 新行top为上一行bottom
            lastKeyRight = 0.005f // 新行x从0.005开始
            for (keyBean in rowBean) {
                var keyXPos = keyBean.mLeftF
                var keyYPos = keyBean.mTopF
                val keyWidth = keyBean.widthF
                val keyHeight = keyBean.heightF
                if(keyXPos == -1f || keyYPos == -1f || isNumberRow) {
                    if (keyXPos == -1f) keyXPos = lastKeyRight
                    if (keyYPos == -1f) keyYPos = lastKeyTop
                    if (isNumberRow) {
                        keyBean.setKeyDimensions(keyXPos, keyYPos/1.2f, keyHeight/1.2f)
                    } else {
                        keyBean.setKeyDimensions(keyXPos, keyYPos)
                    }
                }
                keyBean.setSkbCoreSize(EnvironmentSingleton.instance.skbWidth, EnvironmentSingleton.instance.skbHeight)
                lastKeyRight = keyXPos + keyWidth
                lastKeyTop = keyYPos
                lastKeyBottom = keyYPos + keyHeight
            }
        }
        val rowsToUse = if (EnvironmentSingleton.instance.isSplitKeyboardActive) buildSplitRows(rows) else rows
        return SoftKeyboard(rowsToUse)
    }

    /**
     * 平板横屏左右分区键盘（参考 iPadOS / Gboard 分体布局）：
     * 每一行以中线为界，左半键盘贴左边缘、右半键盘贴右边缘，中间留出握持拇指区；
     * 跨中线的空格键左右各保留半段空格，两侧拇指都能按到；其余跨线键按中心归边并收敛到本侧。
     * 不改动原始 mLeftF/widthF，仅在像素坐标层重算，旋转回竖屏时重新加载即恢复。
     */
    private fun buildSplitRows(rows: List<List<SoftKey>>): List<List<SoftKey>> {
        val env = EnvironmentSingleton.instance
        val total = env.inputAreaWidth.toFloat()
        // 左右各 44%：中间留 12% 握持/中线安全区。旧 38% 在 14 寸平板横屏会留出近 1/4 屏宽的
        // 巨大空洞，左右键盘像两块分离的拼图；44% 仍保留分体手感，同时版面更完整。
        val half = total * 0.44f
        val gap = total - half * 2f
        return rows.map { row ->
            val out = ArrayList<SoftKey>(row.size + 1)
            for (key in row) {
                val l = key.mLeftF
                val r = l + key.widthF
                if (key.code == KeyEvent.KEYCODE_SPACE && l < 0.5f && r > 0.5f) {
                    val left = cloneSplitKey(key, l * 2f * half / total, (0.5f - l) * 2f * half / total)
                    val right = cloneSplitKey(key, (gap + half) / total, (r - 0.5f) * 2f * half / total)
                    left.setSkbCoreSize(total.toInt(), env.skbHeight)
                    right.setSkbCoreSize(total.toInt(), env.skbHeight)
                    out.add(left); out.add(right)
                    continue
                }
                val center = (l + r) / 2f
                val newL: Float
                val newR: Float
                if (center < 0.5f) {
                    newL = (l * 2f * half).coerceIn(0f, half)
                    newR = (r * 2f * half).coerceIn(0f, half)
                } else {
                    newL = (gap + half + (l - 0.5f) * 2f * half).coerceIn(gap + half, total)
                    newR = (gap + half + (r - 0.5f) * 2f * half).coerceIn(gap + half, total)
                }
                key.mLeft = newL.toInt()
                key.mRight = maxOf(newR.toInt(), key.mLeft + 1)
                key.mTop = (key.mTopF * env.skbHeight).toInt()
                key.mBottom = ((key.mTopF + key.heightF) * env.skbHeight).toInt()
                out.add(key)
            }
            out
        }
    }

    private fun cloneSplitKey(src: SoftKey, leftF: Float, wF: Float): SoftKey =
        SoftKey(
            code = src.code,
            label = src.label,
            labelSmall = src.labelSmall,
            keyMnemonic = src.keyMnemonic
        ).apply {
            mLeftF = leftF
            this.widthF = wF
            mTopF = src.mTopF
            heightF = src.heightF
            keyType = src.keyType
            stateId = src.stateId
        }

    private val t9LetterGroups: Map<Int, IntArray> = mapOf(
        KeyEvent.KEYCODE_A to intArrayOf(KeyEvent.KEYCODE_A, KeyEvent.KEYCODE_B, KeyEvent.KEYCODE_C),
        KeyEvent.KEYCODE_D to intArrayOf(KeyEvent.KEYCODE_D, KeyEvent.KEYCODE_E, KeyEvent.KEYCODE_F),
        KeyEvent.KEYCODE_G to intArrayOf(KeyEvent.KEYCODE_G, KeyEvent.KEYCODE_H, KeyEvent.KEYCODE_I),
        KeyEvent.KEYCODE_J to intArrayOf(KeyEvent.KEYCODE_J, KeyEvent.KEYCODE_K, KeyEvent.KEYCODE_L),
        KeyEvent.KEYCODE_M to intArrayOf(KeyEvent.KEYCODE_M, KeyEvent.KEYCODE_N, KeyEvent.KEYCODE_O),
        KeyEvent.KEYCODE_P to intArrayOf(KeyEvent.KEYCODE_P, KeyEvent.KEYCODE_Q, KeyEvent.KEYCODE_R, KeyEvent.KEYCODE_S),
        KeyEvent.KEYCODE_T to intArrayOf(KeyEvent.KEYCODE_T, KeyEvent.KEYCODE_U, KeyEvent.KEYCODE_V),
        KeyEvent.KEYCODE_W to intArrayOf(KeyEvent.KEYCODE_W, KeyEvent.KEYCODE_X, KeyEvent.KEYCODE_Y, KeyEvent.KEYCODE_Z),
    )

    private fun doubleMnemonicPresetFor(rimeValue: String?): Map<Int, String> {
        // 九键双拼 schema 是 t9_double_pinyin_<方案>，键位提示与全键双拼共用同一套方案表。
        val normalized = when {
            rimeValue != null && CustomConstant.isT9DoubleSchema(rimeValue) ->
                CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + rimeValue.removePrefix(CustomConstant.SCHEMA_ZH_T9_DOUBLE_FLYPY)
            rimeValue != null && CustomConstant.isT14DoubleSchema(rimeValue) ->
                CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + rimeValue.removePrefix(CustomConstant.SCHEMA_ZH_T14_DOUBLE_FLYPY)
            else -> rimeValue
        }
        return when (normalized) {
            CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + DoublePinyinSchemaMode.flypy -> doubleFlyMnemonicPreset
            CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + DoublePinyinSchemaMode.abc -> doubleAbcMnemonicPreset
            CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + DoublePinyinSchemaMode.mspy -> doubleMSMnemonicPreset
            CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + DoublePinyinSchemaMode.natural -> doubleNaturalMnemonicPreset
            CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + DoublePinyinSchemaMode.sogou -> doubleSogouMnemonicPreset
            CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + DoublePinyinSchemaMode.ziguang -> doubleZiguangMnemonicPreset
            CustomConstant.SCHEMA_ZH_DOUBLE_SHOUDAO -> doubleShoudaoMnemonicPreset
            else -> emptyMap()
        }
    }

    /** 九键键帽提示：把同一数字键上每个字母对应的双拼韵母/声母映射写成「字母:提示」，每行两项。 */
    private fun t9MnemonicFor(code: Int, preset: Map<Int, String>): String {
        val letters = t9LetterGroups[code] ?: return ""
        val entries = ArrayList<String>()
        for (letterCode in letters) {
            val hint = preset[letterCode]
            if (!hint.isNullOrEmpty()) {
                val idx = letterCode - KeyEvent.KEYCODE_A
                if (idx in 0..25) {
                    val letter = 'a' + idx
                    entries.add("$letter:${hint.trim().replace(' ', '/')}")
                }
            }
        }
        if (entries.isEmpty()) return ""
        val lines = ArrayList<String>()
        var i = 0
        while (i < entries.size) {
            lines.add(if (i + 1 < entries.size) entries[i] + "  " + entries[i + 1] else entries[i])
            i += 2
        }
        return lines.joinToString("\n")
    }

    private fun createT9Keys(codes: Array<Int>): Array<SoftKey> {
        val softKeys = mutableListOf<SoftKey>()
        val keyPreset =  if(mSkbValue == 0x7000) KeyPreset.strokeKeyPreset else KeyPreset.t9PYKeyPreset
        val isT9Double = mSkbValue == InputModeSwitcher.MASK_SKB_LAYOUT_T9_PINYIN &&
            CustomConstant.isT9DoubleSchema(rimeValue ?: "")
        val mnemonicPreset = if (isT9Double) doubleMnemonicPresetFor(rimeValue) else emptyMap()
        val semicolonIsIng = mnemonicPreset.isNotEmpty() &&
            mnemonicPreset.values.none { it.split(" ").contains("ing") }
        for(code in codes){
            val labels = keyPreset[code]
            val mnemonic = when {
                mnemonicPreset.isEmpty() -> ""
                code == KeyEvent.KEYCODE_APOSTROPHE && semicolonIsIng -> "ing"
                else -> t9MnemonicFor(code, mnemonicPreset)
            }
            softKeys.add(SoftKey(code = code, label = labels?.getOrNull(0) ?: "", labelSmall = labels?.getOrNull(1)?: "", keyMnemonic = mnemonic).apply {
                widthF = 0.21f
            })
        }
        return softKeys.toTypedArray()
    }

    private fun createT9NumberKeys(codes: Array<Int>): Array<SoftKey> {
        val softKeys = mutableListOf<SoftKey>()
        val keyPreset = KeyPreset.t9NumberKeyPreset
        for(code in codes){
            val labels = keyPreset[code]
            softKeys.add(SoftKey(code = code, label = labels?.getOrNull(0) ?: "", labelSmall = labels?.getOrNull(1) ?: "").apply {
                widthF = 0.21f
            })
        }
        return softKeys.toTypedArray()
    }

    /** 14 键双拼的合键：label 显示 QW，code 用组内首字母，keyMnemonic 合并两字母的双拼韵母提示。 */
    private fun createFourteenKeys(
        groups: Array<IntArray>,
        preset: Map<Int, String>,
        width: Float
    ): Array<SoftKey> {
        val out = ArrayList<SoftKey>()
        for (group in groups) {
            val first = group[0]
            val label = group.toList().joinToString(" ") { (it - KeyEvent.KEYCODE_A + 'A'.code).toChar().toString() }
            val hints = ArrayList<String>()
            for (code in group) {
                val h = preset[code]
                if (h != null && h.isNotBlank()) hints.add(h.trim().replace(' ', '/'))
            }
            val mnemonic = hints.joinToString(" ")
            out.add(SoftKey(code = first, label = label, labelSmall = "", keyMnemonic = mnemonic).apply {
                widthF = width
            })
        }
        return out.toTypedArray()
    }

    private fun createQwertyPYKeys(codes: Array<Int>): Array<SoftKey> {
        val keyMnemonicPreset = doubleMnemonicPresetFor(rimeValue)
        val softKeys = mutableListOf<SoftKey>()
        val keyPreset = if(numberLine)KeyPreset.qwertyPYKeyPreset else KeyPreset.qwertyPYKeyNumberPreset
        for(code in codes){
            val labels = keyPreset[code]
            softKeys.add(SoftKey(code = code, label = labels?.getOrNull(0) ?: "", labelSmall = labels?.getOrNull(1) ?: "", keyMnemonic = keyMnemonicPreset[code] ?: "").apply {
                widthF = 0.099f
            })
        }
        return softKeys.toTypedArray()
    }

    private fun createQwertyKeys(codes: Array<Int>): Array<SoftKey> {
        val softKeys = mutableListOf<SoftKey>()
        val keyPreset = if(numberLine)KeyPreset.qwertyKeyPreset else KeyPreset.qwertyKeyNumberPreset
        for(code in codes){
            val labels = keyPreset[code]
            softKeys.add(SoftKey(code = code, label = labels?.getOrNull(0) ?: "", labelSmall = labels?.getOrNull(1) ?: "", keyMnemonic = labels?.getOrNull(2) ?: "").apply {
                widthF = 0.099f
            })
        }
        return softKeys.toTypedArray()
    }

    private fun createHandwritingKey(code: Int): SoftKey {
        val keyPreset = if(numberLine)KeyPreset.qwertyPYKeyPreset else KeyPreset.qwertyPYKeyNumberPreset
        val labels = keyPreset[code]
        return SoftKey(code = code, label = labels?.getOrNull(0) ?: "", labelSmall = labels?.getOrNull(1) ?: "").apply {
            widthF = 0.18f
        }
    }

    private fun createNumberLineKeys(codes: Array<Int>): Array<SoftKey> {
        val softKeys = mutableListOf<SoftKey>()
        for(code in codes) {
            val softKey = SoftKey(label = code.toString()).apply {
                widthF = 0.099f
                heightF = 0.2f
            }
            softKeys.add(softKey)
        }
        return softKeys.toTypedArray()
    }

    private fun createLX17Keys(codes: Array<Int>, width: Float = 0.142f): Array<SoftKey> {
        val softKeys = mutableListOf<SoftKey>()
        val keyPreset = if(numberLine)KeyPreset.lx17PYKeyPreset else KeyPreset.lx17PYKeyNumberPreset
        for(code in codes){
            val labels = keyPreset[code]
            softKeys.add(SoftKey(code = code, label = labels?.getOrNull(0) ?: "", labelSmall = labels?.getOrNull(1) ?: "", keyMnemonic= lx17MnemonicPreset[code] ?: "").apply {
                widthF = width
            })
        }
        return softKeys.toTypedArray()
    }

    private fun createTextEditKeys(codes: Array<Int>): Array<SoftKey> {
        val softKeys = mutableListOf<SoftKey>()
        val keyPreset = KeyPreset.textEditKeyPreset
        for(code in codes){
            val labels = keyPreset[code]
            softKeys.add(SoftKey(code = code, label = labels?.getOrNull(0) ?: "").apply {
                widthF = 0.2475f
            })
        }
        return softKeys.toTypedArray()
    }

    private fun createKeyToggle(code: Int): SoftKeyToggle {
        return SoftKeyToggle(code)
    }

    companion object {
        private var mInstance: KeyboardLoaderUtil? = null
        private val mSoftKeyboardMap = HashMap<Int, SoftKeyboard?>() //缓存所有可用键盘
        @JvmStatic
        val instance: KeyboardLoaderUtil
            get() {
                if (null == mInstance) mInstance = KeyboardLoaderUtil()
                return mInstance!!
            }
    }
}