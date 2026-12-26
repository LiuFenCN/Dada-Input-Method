package com.dadashurufa.ime.shell.keyboard

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.BitmapFactory
import android.graphics.Color
import android.graphics.drawable.BitmapDrawable
import android.os.Build
import android.view.KeyEvent
import android.view.LayoutInflater
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.inputmethod.EditorInfo
import android.widget.ImageButton
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.RelativeLayout
import androidx.core.graphics.drawable.toDrawable
import androidx.core.graphics.scale
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.get
import androidx.core.view.postDelayed
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.application.CustomConstant
import com.dadashurufa.ime.shell.callback.CandidateViewListener
import com.dadashurufa.ime.shell.callback.IResponseKeyEvent
import com.dadashurufa.ime.shell.data.emojicon.EmojiconData.SymbolPreset
import com.dadashurufa.ime.shell.data.theme.Theme
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.database.DataBaseKT
import com.dadashurufa.ime.shell.database.entry.Phrase
import com.dadashurufa.ime.shell.entity.StringQueue
import com.dadashurufa.ime.shell.entity.keyboard.SoftKey
import com.dadashurufa.ime.shell.keyboard.container.CandidatesContainer
import com.dadashurufa.ime.shell.keyboard.container.ClipBoardContainer
import com.dadashurufa.ime.shell.keyboard.container.SymbolContainer
import com.dadashurufa.ime.shell.keyboard.container.T9TextContainer
import com.dadashurufa.ime.shell.manager.InputModeSwitcher
import com.dadashurufa.ime.shell.prefs.AppPrefs.Companion.getInstance
import com.dadashurufa.ime.shell.prefs.behavior.KeyboardOneHandedMod
import com.dadashurufa.ime.shell.prefs.behavior.PopupMenuMode
import com.dadashurufa.ime.shell.prefs.behavior.SkbMenuMode
import com.dadashurufa.ime.shell.service.DecodingInfo
import com.dadashurufa.ime.shell.service.ClipboardHelper
import com.dadashurufa.ime.shell.service.ImeService
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton
import com.dadashurufa.ime.shell.utils.DevicesUtils
import com.dadashurufa.ime.shell.utils.InputMethodUtil
import com.dadashurufa.ime.shell.utils.KeyboardLoaderUtil
import com.dadashurufa.ime.shell.utils.LogUtil
import com.dadashurufa.ime.shell.utils.StringUtils
import com.dadashurufa.ime.shell.view.CandidatesBar
import com.dadashurufa.ime.shell.view.EditPhrasesView
import com.dadashurufa.ime.shell.view.FullDisplayKeyboardBar
import com.dadashurufa.ime.shell.view.popup.PopupComponent
import com.dadashurufa.ime.shell.view.preference.ManagedPreference
import com.dadashurufa.ime.shell.view.widget.LifecycleRelativeLayout
import com.dadashurufa.ime.engine.CustomEngine
import com.dadashurufa.ime.engine.DecoderEngine
import com.dadashurufa.ime.engine.TranslateApi
import com.dadashurufa.ime.engine.core.CandidateListItem
import com.dadashurufa.ime.engine.core.Kernel
import splitties.views.bottomPadding
import splitties.views.rightPadding
import java.io.File
import kotlin.concurrent.thread
import kotlin.math.absoluteValue

/**
 * 输入法主界面。
 * 包含拼音显示、候选词栏、键盘界面等。
 */
@SuppressLint("ViewConstructor")
class InputView(context: Context, private val service: ImeService) : LifecycleRelativeLayout(context), IResponseKeyEvent {
    /** 缓冲删空后的"空删除"标志：组字/候选被删除到空后，下一次删除先空吞一次，
     *  避免误删已上屏文本（用户长按删除键清空输入时，最后一下不吞掉正文）。 */
    private var pendingEmptyDelete = false
    private val appPrefs = getInstance()
    private val clipboardItemTimeout = appPrefs.clipboard.clipboardItemTimeout.getValue()
    // ---- 三空格翻译（与 Windows 端语义一致：未组词时 300ms 内连按三次空格触发，第三次空格被吞掉）----
    // 快速打字误触防护：非空格键按下立即重置计数（要求三空格严格连续）；第 3 次空格后不立即
    // 翻译，进入 500ms 延迟确认窗口（pendingTranslate + postDelayed），窗口内继续输入/切换
    // 焦点则取消，用户停下等结果才真正执行翻译。
    private var lastSpacePressTime = 0L
    private var spacePressCount = 0
    private var pendingTranslate = false
    private val translateConfirmRunnable = Runnable {
        if (pendingTranslate) {
            pendingTranslate = false
            triggerTranslateFullText()
        }
    }
    private var chinesePrediction = true
    var isAddPhrases = false
    private var isClipboardEditing = false
    private var clipboardEditSave: ((String) -> Unit)? = null
    private val mChoiceNotifier = ChoiceNotifier()
    var mSkbRoot: RelativeLayout
    var mSkbCandidatesBarView: CandidatesBar
    private var mHoderLayoutLeft: LinearLayout
    private var keyCount: Int = 0
    // 【哒哒输入法-卡死诊断 v2】不再用心跳（空闲等待会误报 MAIN_BLOCKED），改为
    // 直接测量 onKeyEvent 字母/删除分支的执行耗时：>120ms 打印 KEY_SLOW + 主线程堆栈；
    // 并打 KEY_IN/KEY_OUT 跟踪，确认按键是否真的进入 onKeyEvent（定位"按键失灵"层）。
    fun checkMainThreadBlocked() {
        // 占位保留：耗时测量在 onKeyEvent 内做（见 processInput 入口/出口）
    }
    private var mHoderLayoutRight: LinearLayout
    private lateinit var mOnehandHoderLayout: LinearLayout
    var mAddPhrasesLayout: EditPhrasesView
    private var mLlKeyboardBottomHolder: LinearLayout
    private var mInputKeyboardContainer: RelativeLayout
    private lateinit var mRightPaddingKey: ManagedPreference.PInt
    private lateinit var mBottomPaddingKey: ManagedPreference.PInt
    private var mFullDisplayKeyboardBar: FullDisplayKeyboardBar? = null
    var hasSelection = false
    var hasSelectionAll = false
    // 记录删除内容
    private val textBeforeCursors = StringQueue(50)
    // 自己记住最近上屏的内容，代替在选区变化/数字计算时同步查询宿主 InputConnection
    private val recentCommittedText = StringBuilder()
    private fun rememberCommitted(text: CharSequence) {
        if (text.isEmpty()) return
        recentCommittedText.append(text)
        while (recentCommittedText.length > 200) recentCommittedText.deleteCharAt(0)
    }

    init {
        android.util.Log.i("IME_DEBUG", "InputView init: step1 - initNavbarBackground")
        initNavbarBackground(service)
        android.util.Log.i("IME_DEBUG", "InputView init: step2 - InputModeSwitcher.reset()")
        InputModeSwitcher.reset()
        android.util.Log.i("IME_DEBUG", "InputView init: step3 - inflate sdk_skb_container")
        mSkbRoot = LayoutInflater.from(context).inflate(R.layout.sdk_skb_container, this, false) as RelativeLayout
        android.util.Log.i("IME_DEBUG", "InputView init: step4 - addView(mSkbRoot)")
        addView(mSkbRoot)
        android.util.Log.i("IME_DEBUG", "InputView init: step5 - findViewById candidates_bar")
        mSkbCandidatesBarView = mSkbRoot.findViewById(R.id.candidates_bar)
        mHoderLayoutLeft = mSkbRoot.findViewById(R.id.ll_skb_holder_layout_left)
        mHoderLayoutRight = mSkbRoot.findViewById(R.id.ll_skb_holder_layout_right)
        mInputKeyboardContainer = mSkbRoot.findViewById(R.id.ll_input_keyboard_container)
        android.util.Log.i("IME_DEBUG", "InputView init: step6 - EditPhrasesView")
        mAddPhrasesLayout = EditPhrasesView(context)
        mLlKeyboardBottomHolder = mSkbRoot.findViewById(R.id.iv_keyboard_holder)
        android.util.Log.i("IME_DEBUG", "InputView init: step7 - KeyboardManager.setData")
        KeyboardManager.instance.setData(mSkbRoot.findViewById(R.id.skb_input_keyboard_view), this)
        android.util.Log.i("IME_DEBUG", "InputView init: step8 - PopupComponent")
        PopupComponent.get().root.let { root ->
            root.parent?.let { (it as ViewGroup).removeView(root) }
            addView(root, LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT).apply {
                addRule(ALIGN_BOTTOM, mSkbRoot.id)
                addRule(ALIGN_LEFT, mSkbRoot.id)
            })
        }
        android.util.Log.i("IME_DEBUG", "InputView init: step9 - DecodingInfo observer")
        DecodingInfo.candidatesLiveData.observe(this) {
            updateCandidateBar()
            (KeyboardManager.instance.currentContainer as? CandidatesContainer)?.showCandidatesView()
        }
        android.util.Log.i("IME_DEBUG", "InputView init: step10 - initView")
        initView(context)
        android.util.Log.i("IME_DEBUG", "InputView init: COMPLETE")
    }

    @SuppressLint("ClickableViewAccessibility")
    fun initView(context: Context) {
        LogUtil.d("1111111111111", "InputView initView")
        if (isAddPhrases) {
            if (mAddPhrasesLayout.parent == null) {
                addView(mAddPhrasesLayout, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT).apply {
                    addRule(ABOVE, mSkbRoot.id)
                    addRule(ALIGN_LEFT, mSkbRoot.id)
                })
                mAddPhrasesLayout.handleAddPhrasesView()
            }
        } else {
            removeView(mAddPhrasesLayout)
        }
        mSkbCandidatesBarView.initialize(mChoiceNotifier)
        val env = EnvironmentSingleton.instance
        val keyboardSetting = appPrefs.keyboardSetting
        val oneHandedModSwitch = keyboardSetting.oneHandedModSwitch.getValue()
        val oneHandedMod = keyboardSetting.oneHandedMod.getValue()
        if (::mOnehandHoderLayout.isInitialized) mOnehandHoderLayout.visibility = GONE
        if (oneHandedModSwitch) {
            mOnehandHoderLayout = if (oneHandedMod == KeyboardOneHandedMod.LEFT) mHoderLayoutRight else mHoderLayoutLeft
            mOnehandHoderLayout.apply {
                visibility = VISIBLE
                get(0).setOnClickListener { onClick(it) }
                get(1).setOnClickListener { onClick(it) }
                (get(1) as ImageButton).setImageResource(
                    if (oneHandedMod == KeyboardOneHandedMod.LEFT) R.drawable.ic_menu_one_hand_right else R.drawable.ic_menu_one_hand
                )
                layoutParams = layoutParams.apply {
                    width = env.holderWidth
                    height = env.skbHeight
                }
            }
        }
        mLlKeyboardBottomHolder.removeAllViews()
        mLlKeyboardBottomHolder.layoutParams.width = env.skbWidth
        mInputKeyboardContainer.layoutParams.width = env.inputAreaWidth
        if (env.keyboardModeFloat) {
            val isLand = env.isLandscape
            val internal = appPrefs.internal
            mBottomPaddingKey = if (isLand) internal.keyboardBottomPaddingLandscapeFloat else internal.keyboardBottomPaddingFloat
            mRightPaddingKey = if (isLand) internal.keyboardRightPaddingLandscapeFloat else internal.keyboardRightPaddingFloat

            bottomPadding = mBottomPaddingKey.getValue()
            rightPadding = mRightPaddingKey.getValue()
            mSkbRoot.bottomPadding = 0
            mSkbRoot.rightPadding = 0

            mLlKeyboardBottomHolder.minimumHeight = env.heightForKeyboardMove
            val mIvKeyboardMove = ImageView(context).apply {
                setImageResource(R.drawable.ic_horizontal_line)
                isClickable = true
                isEnabled = true
            }
            mLlKeyboardBottomHolder.addView(mIvKeyboardMove)
            mIvKeyboardMove.setOnTouchListener { _, event -> onMoveKeyboardEvent(event) }
        } else {
            val fullDisplayEnable = appPrefs.internal.fullDisplayKeyboardEnable.getValue()
            if (fullDisplayEnable && !env.isLandscape) {
                mFullDisplayKeyboardBar = FullDisplayKeyboardBar(context, this)
                mLlKeyboardBottomHolder.addView(mFullDisplayKeyboardBar)
                mLlKeyboardBottomHolder.minimumHeight = env.heightForFullDisplayBar + env.systemNavbarWindowsBottom
            } else {
                mLlKeyboardBottomHolder.minimumHeight = env.systemNavbarWindowsBottom
            }
            bottomPadding = 0
            rightPadding = 0
            mBottomPaddingKey = appPrefs.internal.keyboardBottomPadding
            mRightPaddingKey = appPrefs.internal.keyboardRightPadding
            mSkbRoot.bottomPadding = mBottomPaddingKey.getValue()
            mSkbRoot.rightPadding = mRightPaddingKey.getValue()
        }
        updateTheme()
    }

    private var initialTouchX = 0f
    private var initialTouchY = 0f
    private var rightPaddingValue = 0
    private var bottomPaddingValue = 0
    private var mSkbRootHeight = 0
    private var mSkbRootWidth = 0

    private fun onMoveKeyboardEvent(event: MotionEvent?): Boolean {
        when (event?.action) {
            MotionEvent.ACTION_DOWN -> {
                bottomPaddingValue = mBottomPaddingKey.getValue()
                rightPaddingValue = mRightPaddingKey.getValue()
                initialTouchX = event.rawX
                initialTouchY = event.rawY
                mSkbRootHeight = mSkbRoot.height
                mSkbRootWidth = mSkbRoot.width
                return true
            }
            MotionEvent.ACTION_MOVE -> {
                val dx = event.rawX - initialTouchX
                val dy = event.rawY - initialTouchY
                val env = EnvironmentSingleton.instance

                if (dx.absoluteValue > 10) {
                    rightPaddingValue = (rightPaddingValue - dx.toInt()).coerceIn(0, this.width - mSkbRootWidth)
                    initialTouchX = event.rawX
                    if (env.keyboardModeFloat) rightPadding = rightPaddingValue else mSkbRoot.rightPadding = rightPaddingValue
                }
                if (dy.absoluteValue > 10) {
                    bottomPaddingValue = (bottomPaddingValue - dy.toInt()).coerceIn(0, this.height - mSkbRootHeight)
                    initialTouchY = event.rawY
                    if (env.keyboardModeFloat) bottomPadding = bottomPaddingValue else mSkbRoot.bottomPadding = bottomPaddingValue
                }
                return true
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                mRightPaddingKey.setValue(rightPaddingValue)
                mBottomPaddingKey.setValue(bottomPaddingValue)
            }
        }
        return false
    }

    fun updateTheme() {
        LogUtil.d("1111111111111", "InputView updateTheme")
        setBackgroundResource(android.R.color.transparent)
        val activeTheme = ThemeManager.activeTheme
        val keyTextColor = activeTheme.keyTextColor
        val env = EnvironmentSingleton.instance

        val background = activeTheme.backgroundDrawable(ThemeManager.prefs.keyBorder.getValue())
        if (background is BitmapDrawable) {
            val scaledBitmap = background.bitmap.scale(env.skbWidth, env.inputAreaHeight)
            mSkbRoot.background = scaledBitmap.toDrawable(context.resources).apply {
                colorFilter = background.colorFilter
            }
        } else {
            // 纯色/可换肤主题的根背景与自绘键盘画布使用同一底色，避免工具栏和键盘分层
            mSkbRoot.background = android.graphics.drawable.ColorDrawable(DadaKeyboardSkin.canvas(activeTheme))
        }
        updateCornerImage(activeTheme)
        mSkbCandidatesBarView.updateTheme(keyTextColor)
        if (::mOnehandHoderLayout.isInitialized) {
            (mOnehandHoderLayout[0] as ImageButton).drawable?.setTint(keyTextColor)
            (mOnehandHoderLayout[1] as ImageButton).drawable?.setTint(keyTextColor)
        }
        mFullDisplayKeyboardBar?.updateTheme(keyTextColor)
        mAddPhrasesLayout.updateTheme(activeTheme)
    }

    // 角落装饰图（小狗小猫等自定义图），与 Windows 端语义一致：0=右上 1=右下 2=左上 3=左下
    private var cornerImageView: ImageView? = null

    private fun updateCornerImage(activeTheme: Theme) {
        val cornerPath = (activeTheme as? Theme.Custom)?.cornerImage
        val cornerBitmap = cornerPath?.let {
            if (File(it).exists()) BitmapFactory.decodeFile(it) else null
        }
        if (cornerBitmap == null) {
            cornerImageView?.let { mSkbRoot.removeView(it) }
            cornerImageView = null
            return
        }
        val cornerSize = DevicesUtils.dip2px(56f)
        val scaled = cornerBitmap.scale(cornerSize, cornerSize)
        val imageView = cornerImageView ?: ImageView(context).also {
            cornerImageView = it
            mSkbRoot.addView(
                it,
                LayoutParams(cornerSize, cornerSize).apply {
                    val pos = (activeTheme as? Theme.Custom)?.cornerPosition ?: 0
                    when (pos) {
                        0 -> { addRule(ALIGN_PARENT_TOP); addRule(ALIGN_PARENT_END) }
                        1 -> { addRule(ALIGN_PARENT_BOTTOM); addRule(ALIGN_PARENT_END) }
                        2 -> { addRule(ALIGN_PARENT_TOP); addRule(ALIGN_PARENT_START) }
                        else -> { addRule(ALIGN_PARENT_BOTTOM); addRule(ALIGN_PARENT_START) }
                    }
                }
            )
        }
        imageView.setImageDrawable(scaled.toDrawable(context.resources))
        imageView.isClickable = false
        imageView.isEnabled = false
        imageView.elevation = 0f
    }

    private fun onClick(view: View) {
        val keyboardSetting = appPrefs.keyboardSetting
        if (view.id == R.id.ib_holder_one_hand_none) {
            keyboardSetting.oneHandedModSwitch.setValue(!keyboardSetting.oneHandedModSwitch.getValue())
        } else {
            val currentMod = keyboardSetting.oneHandedMod.getValue()
            keyboardSetting.oneHandedMod.setValue(if (currentMod == KeyboardOneHandedMod.LEFT) KeyboardOneHandedMod.RIGHT else KeyboardOneHandedMod.LEFT)
        }
        EnvironmentSingleton.instance.initData()
        KeyboardLoaderUtil.instance.clearKeyboardMap()
        KeyboardManager.instance.apply {
            clearKeyboard()
            switchKeyboard()
        }
    }

    override fun responseLongKeyEvent(result: Pair<PopupMenuMode, String>) {
        val (mode, value) = result
        if (mode != PopupMenuMode.None && !DecodingInfo.isAssociate && !DecodingInfo.isCandidatesEmpty) {
            if (InputModeSwitcher.isChinese || InputModeSwitcher.isEnglish) chooseAndUpdate()
        }

        when (mode) {
            PopupMenuMode.Text -> if (SymbolPreset.containsKey(value)) commitPairSymbol(value) else commitText(value)
            PopupMenuMode.SwitchIME -> InputMethodUtil.showPicker()
            PopupMenuMode.EMOJI -> onSettingsMenuClick(SkbMenuMode.Emojicon)
            PopupMenuMode.EnglishCell -> {
                val pref = appPrefs.input.abcSearchEnglishCell
                pref.setValue(!pref.getValue())
                KeyboardManager.instance.switchKeyboard()
            }
            PopupMenuMode.Clear -> {
                if (isAddPhrases) mAddPhrasesLayout.clearPhrasesContent()
                else service.clearTextBeforeCursor(1000).takeIf { it.isNotEmpty() }?.let {
                    textBeforeCursors.push(it)
                }
            }
            PopupMenuMode.Revertl -> textBeforeCursors.popInReverseOrder()?.takeIf { it.isNotEmpty() }?.let { commitText(it) }
            PopupMenuMode.Enter -> commitText("\n")
            else -> {}
        }
        if (mode == PopupMenuMode.Clear) resetToIdleState()
    }

    override fun responseHandwritingResultEvent(words: Array<CandidateListItem>) {
        DecodingInfo.cacheCandidates(words)
    }

    override fun responseKeyEvent(sKey: SoftKey) {
        val keyCode = sKey.code
        // 【哒哒输入法-卡死诊断 v3】键盘点击入口：确认按键是否到达软键盘层
        //（若此处有日志但 processKeyUp/processInput 无 → 键被 responseKeyEvent 内分支吞；
        //  若此处也无 → 触摸/UI 层没分发，主线程卡死或视图失效）。
        android.util.Log.d("DecoderVal", "RESP_KEY code=$keyCode label=${sKey.keyLabel}")
        if(sKey.isUserDefKey)processUserDefKey(keyCode, sKey.keyLabel)
        else if(sKey.isUniStrKey){
            if (!DecodingInfo.isAssociate && !DecodingInfo.isCandidatesEmpty) chooseAndUpdate()
            sKey.label.takeIf(String::isNotEmpty)?.let {
                if (SymbolPreset.containsKey(it)) commitPairSymbol(it) else commitText(it)
            }
        } else {
            // T9 必须发【大写】组字母(CAPS_LOCK_ON)：t9_pinyin 的 prism 以大写组字母(WM/AD/DA/GTAM…)为键，
            // schema 的 xlit 不会把小写 a-z 投影成组字母（实测小写输入 preedit 仍是小写、无候选），
            // 故直接发大写命中 prism。笔画(stroke)/双拼(LX17)同理发大写组字母。
            val metaState = when(Kernel.getCurrentRimeSchema()) {
                CustomConstant.SCHEMA_ZH_T9, CustomConstant.SCHEMA_ZH_STROKE, CustomConstant.SCHEMA_ZH_DOUBLE_LX17 -> KeyEvent.META_CAPS_LOCK_ON
                else -> InputModeSwitcher.mToggleStates.modifiers
            }
            processKeyUp(KeyEvent(0, 0, KeyEvent.ACTION_UP, keyCode, 0, metaState, 0, 0, KeyEvent.FLAG_SOFT_KEYBOARD))
        }
    }


    fun processKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        if (keyCode >= KeyEvent.KEYCODE_A && keyCode <= KeyEvent.KEYCODE_Z) return true
        when (keyCode) {
            KeyEvent.KEYCODE_DPAD_UP, KeyEvent.KEYCODE_DPAD_DOWN, KeyEvent.KEYCODE_DPAD_LEFT, KeyEvent.KEYCODE_DPAD_RIGHT,
            KeyEvent.KEYCODE_APOSTROPHE, KeyEvent.KEYCODE_SPACE,
            KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_DEL, KeyEvent.KEYCODE_BACK -> return true
        }
        return false
    }

    fun processKeyUp(event: KeyEvent): Boolean {
        android.util.Log.d("DecoderVal", "KEY_UP code=${event.keyCode}")
        // 三空格误触防护（与 Windows 端一致）：1) 非空格键按下 → 重置空格计数，要求三空格
        // 严格连续（中间不能有其它键）才计数；2) 延迟确认窗口（第 3 次空格后 500ms）内收到
        // 任意按键 → 取消未决翻译，说明刚才是误触。
        if (pendingTranslate) cancelPendingTranslate()
        if (event.keyCode != KeyEvent.KEYCODE_SPACE) {
            spacePressCount = 0
            lastSpacePressTime = 0
        }
        if(event.isSystem) return processSystemKeys(event)
        if(isFunctionKey(event.keyCode)){
            // 空格/回车等非 Shift 功能键同样消费一次性 Shift（候选文本已在按 Shift 时
            // 被 applyCase 改成首字母大写，清掉修饰状态不会撤销大小写）；Shift 键本身
            // 不能预清，否则无法通过再次点击关闭已锁定的大写状态。
            if (event.keyCode != KeyEvent.KEYCODE_SHIFT_LEFT && event.keyCode != KeyEvent.KEYCODE_SHIFT_RIGHT) {
                InputModeSwitcher.resetCharCase()
            }
            processFunctionKey(event)
            return true
        }
        InputModeSwitcher.resetCharCase()
        val englishCellDisable = InputModeSwitcher.isEnglish && !appPrefs.input.abcSearchEnglishCell.getValue()
        return when {
            englishCellDisable -> processEnglishKey(event)
            InputModeSwitcher.isEnglish || InputModeSwitcher.isChinese -> processInput(event)
            else -> processEnglishKey(event)
        }
//        return if(appPrefs.input.abcSearchEnglishCell.getValue() || InputModeSwitcherManager.isChinese)processInput(event) else processEnglishKey(event)
    }

    private fun processEnglishKey(event: KeyEvent): Boolean {
        val keyCode = event.keyCode
        // 软键盘 KeyEvent 是 9 参构造（unicodeChar 恒为 0），必须和 processInput 一样
        // 从 keyCode 派生字符，否则直输模式会把 '\u0000' 当字符提交（整键无输出）。
        // 大小写取自事件 metaState：Shift 单击（一次性大写）/ CapsLock 锁定大写。
        val upper = event.isShiftPressed || event.isCapsLockOn
        val label = when {
            event.unicodeChar != 0 -> event.unicodeChar.toChar().toString()
            keyCode in KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z -> {
                val base = 'a'.code + (keyCode - KeyEvent.KEYCODE_A)
                (if (upper) base - ('a' - 'A') else base).toChar().toString()
            }
            else -> ""
        }
        var result = true
        when {
            keyCode == KeyEvent.KEYCODE_DEL -> {
                // 同步 getTextBeforeCursor 会卡 WebView 输入框，退格历史不再在热路径查询
                if (selStart > 0 || selStart != selEnd) sendKeyEvent(keyCode)
            }
            keyCode in (KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z) -> {
                textBeforeCursors.clear()
                commitText(label)
            }
            keyCode != 0 -> sendKeyEvent(keyCode)
            label.isNotEmpty() -> if (SymbolPreset.containsKey(label)) commitPairSymbol(label) else commitText(label)
            else -> result = false
        }
        return result
    }

    // 系统按键只处理返回键，当点击返回键且软键盘显示时，隐藏键盘并消费事件
    private fun processSystemKeys(event: KeyEvent): Boolean {
        return when (event.keyCode) {
            KeyEvent.KEYCODE_BACK -> if (service.isInputViewShown) { requestHideSelf(); true } else false
            else -> false
        }
    }

    fun isFunctionKey(keyCode: Int): Boolean {
        when (keyCode) {
            KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_SPACE, KeyEvent.KEYCODE_CLEAR, KeyEvent.KEYCODE_ENTER,
            KeyEvent.KEYCODE_SHIFT_LEFT, KeyEvent.KEYCODE_SHIFT_RIGHT, KeyEvent.KEYCODE_LANGUAGE_SWITCH, KeyEvent.KEYCODE_SYM,
            KeyEvent.KEYCODE_PICTSYMBOLS, KeyEvent.KEYCODE_NUM -> return true
        }
        return false
    }

    private fun processFunctionKey(event: KeyEvent) {
        when (val keyCode = event.keyCode) {
            KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_SPACE -> {
                if (Kernel.isInSyllableEdit) {
                    Kernel.commitEditPhrase()?.let { if (it.isNotEmpty()) commitDecInfoText(it) }
                    resetToIdleState()
                } else if (DecodingInfo.isCandidatesEmpty || DecodingInfo.isAssociate) {
                    // 三空格翻译：仅空格键触发，命中则吞掉本次空格（不残留多余空格）
                    if (keyCode == KeyEvent.KEYCODE_SPACE && maybeTriggerTripleSpaceTranslate()) return
                    sendKeyEvent(keyCode)
                    resetToIdleState()
                }
                else if (keyCode == KeyEvent.KEYCODE_SPACE && InputModeSwitcher.isEnglish) {
                    // 英文补全：空格只提交用户敲的原样字母并追加空格，不选候选；
                    // 要英文补全词时点候选或按数字键。
                    commitEnglishLiteralWithSpace()
                }
                else chooseAndUpdate()
            }
            KeyEvent.KEYCODE_CLEAR -> resetToIdleState()
            KeyEvent.KEYCODE_ENTER -> {
                if (Kernel.isInSyllableEdit) {
                    Kernel.commitEditPhrase()?.let { if (it.isNotEmpty()) commitDecInfoText(it) }
                    resetToIdleState()
                } else if (DecodingInfo.isCandidatesEmpty || DecodingInfo.isAssociate) sendKeyEvent(keyCode)
                else commitDecInfoText(DecodingInfo.composingStrForCommit)
                resetToIdleState()
            }
            KeyEvent.KEYCODE_SHIFT_LEFT, KeyEvent.KEYCODE_SHIFT_RIGHT -> {
                if(InputModeSwitcher.isChinese && !DecodingInfo.isEngineFinish) processInput(KeyEvent(0, 0, KeyEvent.ACTION_UP, KeyEvent.KEYCODE_APOSTROPHE, 0, 0, 0, 0, KeyEvent.FLAG_SOFT_KEYBOARD))
                else InputModeSwitcher.processShiftKey(keyCode)
            }
        }
    }

    // ---- 三空格翻译：未组词时 300ms 内连按三次空格触发翻译当前输入框全文 ----
    private fun maybeTriggerTripleSpaceTranslate(): Boolean {
        if (!appPrefs.input.quickTranslate.getValue()) return false
        val now = System.currentTimeMillis()
        spacePressCount = if (now - lastSpacePressTime <= 300) spacePressCount + 1 else 1
        lastSpacePressTime = now
        if (spacePressCount < 3) return false
        spacePressCount = 0
        // 延迟确认：第 3 次空格不立即翻译，进入 500ms 确认窗口。窗口内继续输入/切换焦点
        // 时由 processKeyUp/onStartInputView/onWindowHidden 调用 cancelPendingTranslate 取消；
        // 窗口到期无输入（用户停下等结果，是有意翻译）才真正执行翻译。
        pendingTranslate = true
        removeCallbacks(translateConfirmRunnable)
        postDelayed(translateConfirmRunnable, 500)
        return true  // 吞掉第三次空格
    }

    // 取消未决的三空格翻译（延迟确认窗口内收到任意按键/切换输入框/键盘隐藏时调用）
    private fun cancelPendingTranslate() {
        if (pendingTranslate) {
            pendingTranslate = false
            removeCallbacks(translateConfirmRunnable)
        }
    }

    private fun triggerTranslateFullText() {
        val text = service.getFullText()
        if (text.isBlank()) return
        // 后台线程异步请求，不卡输入；成功后主线程替换全文
        thread {
            val result = TranslateApi.translate(text)
            if (result.isNotEmpty() && result != text) {
                post { service.replaceAllText(result) }
            }
        }
    }


    private fun processUserDefKey(keyCode: Int, label: String) {
        when {
            keyCode == InputModeSwitcher.USER_KEYCODE_CURSOR_DIRECTION -> {
                resetToIdleState()
                return
            }
            !DecodingInfo.isAssociate && !DecodingInfo.isCandidatesEmpty -> {
                if (InputModeSwitcher.isChinese || InputModeSwitcher.isEnglish) chooseAndUpdate()
            }
        }

        when (keyCode) {
            InputModeSwitcher.USER_KEYCODE_SYMBOL -> {
                KeyboardManager.instance.switchKeyboard(KeyboardManager.KeyboardType.SYMBOL)
                (KeyboardManager.instance.currentContainer as? SymbolContainer)?.setSymbolsView()
            }
            InputModeSwitcher.USER_KEYCODE_EMOJI -> onSettingsMenuClick(SkbMenuMode.Emojicon)
            in InputModeSwitcher.USER_KEYCODE_RETURN..InputModeSwitcher.USER_KEYCODE_LANG -> InputModeSwitcher.switchModeForUserKey(keyCode)
            in InputModeSwitcher.USER_KEYCODE_PASTE..InputModeSwitcher.USER_KEYCODE_CUT -> commitTextEditMenu(KeyPreset.textEditMenuPreset[keyCode])
            InputModeSwitcher.USER_KEYCODE_MOVE_START -> service.setSelection(0, if (hasSelection) selEnd else 0)
            InputModeSwitcher.USER_KEYCODE_MOVE_END -> {
                if (hasSelection) {
                    val start = selStart
                    commitTextEditMenu(KeyPreset.textEditMenuPreset[InputModeSwitcher.USER_KEYCODE_SELECT_ALL])
                    postDelayed(100) { service.setSelection(start, selEnd) }
                } else {
                    commitTextEditMenu(KeyPreset.textEditMenuPreset[InputModeSwitcher.USER_KEYCODE_SELECT_ALL])
                    postDelayed(100) { service.sendCombinationKeyEvents(KeyEvent.KEYCODE_DPAD_RIGHT)}
                }
            }
            InputModeSwitcher.USER_KEYCODE_SELECT_MODE -> {
                hasSelection = !hasSelection
                if (!hasSelection) service.sendCombinationKeyEvents(KeyEvent.KEYCODE_DPAD_RIGHT)
            }
            InputModeSwitcher.USER_KEYCODE_SELECT_ALL -> {
                hasSelectionAll = !hasSelectionAll
                if (!hasSelectionAll) service.sendCombinationKeyEvents(KeyEvent.KEYCODE_DPAD_RIGHT)
                else commitTextEditMenu(KeyPreset.textEditMenuPreset[keyCode])
            }
            else -> {
                if(label.isNotEmpty()){
                    if (SymbolPreset.containsKey(label)) commitPairSymbol(label) else commitText(label)
                }
            }
        }
    }

    private fun processInput(event: KeyEvent): Boolean {
        val keyStart = android.os.SystemClock.uptimeMillis()
        val keyCode = event.keyCode
        // 【哒哒输入法-卡死诊断 v2】KEY_IN 跟踪：确认按键是否进入 onKeyEvent
        //（定位"按键失灵"到底在输入法外层还是内层）。
        android.util.Log.d("DecoderVal", "KEY_IN keyCode=$keyCode keyCount=${++keyCount}")
        // 【修复】软键盘事件使用9-arg构造函数，unicodeChar始终为0。
        // 当unicodeChar为0时，从keyCode派生实际字符。
        val unicodeChar = event.unicodeChar
        val keyChar = if (unicodeChar == 0 && keyCode in KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z) {
            'a'.code + (keyCode - KeyEvent.KEYCODE_A)
        } else {
            unicodeChar
        }
        val label = keyChar.toChar().toString()
        android.util.Log.d("DecoderVal", "processInput keyCode=$keyCode keyChar='$keyChar' isChinese=${InputModeSwitcher.isChinese} isEnglish=${InputModeSwitcher.isEnglish}")

        val result = when {
            keyCode in KeyEvent.KEYCODE_1..KeyEvent.KEYCODE_9 &&
                    InputModeSwitcher.isEnglish && !DecodingInfo.isCandidatesEmpty && !DecodingInfo.isAssociate -> {
                // 英文补全候选：数字键选词（空格键不选词，只提交原样字母+空格）
                chooseAndUpdate(keyCode - KeyEvent.KEYCODE_1)
                true
            }
            keyCode == KeyEvent.KEYCODE_DEL -> {
                checkMainThreadBlocked()
                if (isAddPhrases) {
                    // 常用语/剪贴板编辑态：输入框在输入法自己的布局里，退格必须直达 EditPhrasesView，
                    // 不能依赖宿主输入框的 selStart（宿主常为空，会吞掉删除）。
                    mAddPhrasesLayout.sendKeyEvent(keyCode)
                    return true
                }
                if (Kernel.isInSyllableEdit) {
                    // 编辑态按删除：先把已编辑的整段上屏，再正常删除（下一轮输入从干净状态开始）
                    Kernel.commitEditPhrase()?.let { if (it.isNotEmpty()) commitDecInfoText(it) }
                    updateCandidate()
                } else {
                    // 只要还有「进行中的拼音/组成」（即使候选暂时为空，如九键删到不完整尾音节
                    // 只剩 "ni h"），就走解码器侧删除回退最后输入；否则才删除光标前已上屏字符。
                    // 修复 Bug1：之前候选空了但拼音还在时去 sendKeyEvent，导致拼音卡住无法选择/删除，
                    // 只能退出输入框重进。
                    // 修复 Bug2（删符号需按两次退格）：输入符号/文字后 onUpdateSelection 会触发
                    // 联想候选（isFinish=true 但候选非空），此时旧逻辑先走 deleteAction() 空转清联想，
                    // 第二次退格才真正删上屏字符。改为：无进行中拼音/组成时（isFinish=true），退格
                    // 直接删光标前字符，并顺带清掉残留的联想/符号候选。
                    // 只以「引擎未完成(有进行中拼音/数字)」判定需要解码器侧删除；isFinish=true 时
                    // 一律删已上屏字符，绝不再被残留的组字串/联想候选带偏（保证删符号一次退格生效）。
                    val hasActiveInput = !Kernel.isFinish
                    if (hasActiveInput) {
                        // 有进行中拼音/数字（即使候选为空，如九键删到只剩不完整尾音节）：
                        // 一律走解码器侧删除回退最后输入（修复 Bug1：候选空了但拼音还在时
                        // 若去 sendKeyEvent 会导致拼音卡住无法选择/删除）。
                        DecodingInfo.deleteAction()
                        // 删除后缓冲已空 → 标记下次删除先空吞一次（防误删已上屏文本）
                        pendingEmptyDelete = Kernel.isFinish
                        updateCandidate()
                    } else {
                        // 无候选或仅剩联想候选：清掉残留候选后删除光标前已上屏字符
                        if (!DecodingInfo.isCandidatesEmpty) DecodingInfo.reset()
                        if (pendingEmptyDelete) {
                            // 空删除：缓冲刚从"有"删到"空"，本次不真正删除已上屏文本
                            pendingEmptyDelete = false
                        } else {
                            // 只在缓存选区确有内容时发 DEL。
                            // 不在退格热路径同步调用 getTextBeforeCursor：WebView 的
                            // InputConnection 查询在部分机型会阻塞约 2s，直接卡死退格。
                            if (selStart > 0 || selStart != selEnd) sendKeyEvent(keyCode)
                        }
                    }
                }
                true
            }
            (Character.isLetterOrDigit(keyChar) && keyCode != KeyEvent.KEYCODE_0) || keyCode == KeyEvent.KEYCODE_APOSTROPHE || keyCode == KeyEvent.KEYCODE_SEMICOLON -> {
                if (Kernel.isInSyllableEdit) {
                    // 编辑态继续打字：先把已编辑的整段上屏，再开始新的输入
                    Kernel.commitEditPhrase()?.let { if (it.isNotEmpty()) commitDecInfoText(it) }
                }
                checkMainThreadBlocked()
                textBeforeCursors.clear()
                val t0 = System.nanoTime()
                DecodingInfo.inputAction(event)
                // 【v382】五笔「四码全码唯一」自动上屏：native 已在 preCommitText 里给出词，
                // 本键直接上屏并回到空闲态（与 PC 端同一规则），不再等用户按空格。
                val autoCommit = Kernel.commitText
                if (autoCommit.isNotEmpty()) {
                    android.util.Log.d("DecoderVal", "auto commit: $autoCommit")
                    commitDecInfoText(autoCommit)
                    resetToIdleState()
                    return true
                }
                val inputMs = (System.nanoTime() - t0) / 1_000_000
                val t1 = System.nanoTime()
                updateCandidate()
                val uiMs = (System.nanoTime() - t1) / 1_000_000
                android.util.Log.d("DecoderVal", "processInput inputAction done candidates=${DecodingInfo.candidates.size} inputMs=${inputMs}ms uiMs=${uiMs}ms")
                if (inputMs > 200 || uiMs > 200) {
                    android.util.Log.e("DecoderVal", "SLOW_KEY inputMs=" + inputMs + " uiMs=" + uiMs + " cand=" + DecodingInfo.candidates.size)
                    val st = Thread.currentThread().stackTrace
                    android.util.Log.e("DecoderVal", st.joinToString("\n") { it.toString() })
                }
                if (keyCount++ % 10 == 0) {
                    val mi = android.os.Debug.MemoryInfo()
                    android.os.Debug.getMemoryInfo(mi)
                    android.util.Log.e("DecoderVal", "MEM nativePss=" + mi.nativePss + " dalvikPss=" + mi.dalvikPss + " totalPss=" + mi.totalPss)
                }
                true
            }
            keyCode != 0 -> {
                if (!DecodingInfo.isCandidatesEmpty && !DecodingInfo.isAssociate) chooseAndUpdate()
                sendKeyEvent(keyCode)
                resetToIdleState()
                true
            }
            label.isNotEmpty() -> {
                if (!DecodingInfo.isCandidatesEmpty && !DecodingInfo.isAssociate) chooseAndUpdate()
                if (SymbolPreset.containsKey(label)) commitPairSymbol(label) else commitText(label)
                true
            }
            else -> false
        }
        // 【哒哒输入法-卡死诊断 v2】KEY_OUT + 耗时：>120ms 打印主线程堆栈（真卡点）
        val keyElapsed = android.os.SystemClock.uptimeMillis() - keyStart
        if (keyElapsed > 120) {
            android.util.Log.e("DecoderVal", "KEY_SLOW keyCode=$keyCode elapsed=${keyElapsed}ms keyCount=$keyCount")
            android.util.Log.e("DecoderVal", Thread.currentThread().stackTrace.joinToString("\n") { it.toString() })
        }
        android.util.Log.d("DecoderVal", "KEY_OUT keyCode=$keyCode elapsed=${keyElapsed}ms")
        return result
    }

    fun resetToIdleState() {
        resetCandidateWindow()
        if (hasSelectionAll) hasSelectionAll = false
    }

    fun chooseAndUpdate(candId: Int = mSkbCandidatesBarView.getActiveCandNo()) {
        val candidate = DecodingInfo.getCandidate(candId)
        if (candidate?.comment == "📋") {
            commitDecInfoText(candidate.text)
        } else {
            val choice = DecodingInfo.chooseDecodingCandidate(candId)
            // 只要有选词结果就上屏（含音节编辑态：提交前缀音节后仍需把该段汉字上屏，再继续拼后缀）
            if (!choice.isNullOrEmpty()) {
                commitDecInfoText(choice)
            }
            if (DecodingInfo.isCandidatesEmpty || DecodingInfo.isAssociate) {
                KeyboardManager.instance.switchKeyboard()
                (KeyboardManager.instance.currentContainer as? T9TextContainer)?.updateSymbolListView()
                // 保险：联想态下显式拉起候选视图，避免只切了布局但候选窗没显示（"上屏后候选没了"）
                (KeyboardManager.instance.currentContainer as? CandidatesContainer)?.showCandidatesView()
            } else {
                if (!DecodingInfo.isCandidatesEmpty) {
                    (KeyboardManager.instance.currentContainer as? T9TextContainer)?.updateSymbolListView()
                    syncComposingTextToInput()
                } else {
                    resetToIdleState()
                }
            }
        }
    }

    fun updateCandidate() {
        DecodingInfo.updateDecodingCandidate()
        syncComposingTextToInput()
        // 左栏显示的是【分词拼音】，与"本键有没有候选"无关。原先只在候选非空时刷新，
        // 空候选那一键就会把旧快照留在屏上：下一次点击按旧序列打到新状态（点 A 选 B），
        // 而且刚选定的读音要等再按一键才显示出来。
        (KeyboardManager.instance.currentContainer as? T9TextContainer)?.updateSymbolListView()
        if (!DecodingInfo.isCandidatesEmpty) {
            updateCandidateBar()
        } else {
            // 解码器仍有未完成输入（双拼/全拼/笔画的不完整音节缓冲非空）时保留缓冲，
            // 不能因为本键暂无候选就 reset 清空缓冲，否则双拼永远打不出完整词。
            if (Kernel.isFinish) resetToIdleState()
        }
    }

    fun updateCandidateBar() = mSkbCandidatesBarView.scheduleShowCandidates()

    /** 九键左侧栏点击拼音：选中当前段的某个备选拼音并推进到下一段，刷新顶部与左侧栏 */
    fun selectT9Syllable(position: Int) {
        DevicesUtils.tryPlayKeyDown()
        DevicesUtils.tryVibrate(this)
        val changed = DecoderEngine.selectT9Syllable(position)
        if (changed) {
            DecodingInfo.updateDecodingCandidate()
            updateCandidateBar()
            (KeyboardManager.instance.currentContainer as? T9TextContainer)?.updateSymbolListView()
        }
    }

    /** 九键左侧栏点击：精确选中【指定段】的某个备选拼音（左栏按段并排展示时用），刷新顶部与左侧栏 */
    fun selectT9SyllableAt(segment: Int, altIndex: Int) {
        DevicesUtils.tryPlayKeyDown()
        DevicesUtils.tryVibrate(this)
        val changed = DecoderEngine.selectT9SyllableAt(segment, altIndex)
        if (changed) {
            DecodingInfo.updateDecodingCandidate()
            updateCandidateBar()
            (KeyboardManager.instance.currentContainer as? T9TextContainer)?.updateSymbolListView()
        }
    }

    /** 九键左侧栏点击：按【拼音文本】锁定指定段（T9ClickTarget.Segment 走这条）。
     *  返回 false 多因左栏快照已落后于引擎（段重排/备选序列变了）——这时必须立刻重画左栏，
     *  否则用户对着旧内容反复点同一格都没反应。 */
    fun selectT9SyllableBySeg(segment: Int, pinyin: String) {
        DevicesUtils.tryPlayKeyDown()
        DevicesUtils.tryVibrate(this)
        if (!DecoderEngine.selectT9SyllableBySeg(segment, pinyin)) {
            (KeyboardManager.instance.currentContainer as? T9TextContainer)?.updateSymbolListView()
            return
        }
        DecodingInfo.updateDecodingCandidate()
        updateCandidateBar()
        (KeyboardManager.instance.currentContainer as? T9TextContainer)?.updateSymbolListView()
    }

    /** 九键左侧栏点击某段的额外读音（短音/单字母）：整串重切分并刷新候选与左栏。
     *  例：424242 点 "424" 段的 "ha" -> ha|ha|ha -> 候选顶部"哈哈哈"。 */
    fun selectT9SegOption(segment: Int, pinyin: String) {
        DevicesUtils.tryPlayKeyDown()
        DevicesUtils.tryVibrate(this)
        val changed = DecoderEngine.selectT9SegOption(segment, pinyin)
        if (changed) {
            DecodingInfo.updateDecodingCandidate()
            updateCandidateBar()
            (KeyboardManager.instance.currentContainer as? T9TextContainer)?.updateSymbolListView()
        }
    }

    private fun resetCandidateWindow() {
        DecodingInfo.reset()
        (KeyboardManager.instance.currentContainer as? T9TextContainer)?.updateSymbolListView()
    }

    inner class ChoiceNotifier internal constructor() : CandidateViewListener {
        override fun onClickChoice(choiceId: Int) {
            DevicesUtils.tryPlayKeyDown()
            DevicesUtils.tryVibrate(KeyboardManager.instance.currentContainer)
            chooseAndUpdate(choiceId)
        }

        override fun onClickMore(level: Int) {
            // 密码保险箱模式：候选栏右箭头 = 保险箱翻页
            if (com.dadashurufa.ime.engine.DecoderEngine.isVaultActive()) {
                com.dadashurufa.ime.engine.DecoderEngine.vaultPageTurn(1)
                DecodingInfo.updateDecodingCandidate()
                return
            }
            if (level == 0) {
                onSettingsMenuClick(SkbMenuMode.CandidatesMore)
            } else {
                KeyboardManager.instance.switchKeyboard()
                (KeyboardManager.instance.currentContainer as? T9TextContainer)?.updateSymbolListView()
            }
        }

        override fun onClickMenu(skbMenuMode: SkbMenuMode) = onSettingsMenuClick(skbMenuMode)

        override fun onClickClearCandidate() {
            resetToIdleState()
            KeyboardManager.instance.switchKeyboard()
        }

        override fun onClickClearClipBoard() {
            ClipboardHelper.clearHistoryExceptKeep()
            (KeyboardManager.instance.currentContainer as? ClipBoardContainer)?.showClipBoardView(SkbMenuMode.ClipBoard)
        }
    }

    fun onSettingsMenuClick(skbMenuMode: SkbMenuMode, extra: Phrase? = null) {
        if (skbMenuMode == SkbMenuMode.AddPhrases) {
            isClipboardEditing = false
            clipboardEditSave = null
            isAddPhrases = true
            KeyboardManager.instance.switchKeyboard(InputModeSwitcher.skbImeLayout)
            initView(context)
            if (extra != null) {
                DataBaseKT.instance.phraseDao().deleteByContent(extra.content)
                mAddPhrasesLayout.setExtraData(extra)
            } else {
                mAddPhrasesLayout.clearPhrasesContent()
            }
        } else {
            onSettingsMenuClick(this, skbMenuMode)
        }
        mSkbCandidatesBarView.initMenuView()
    }

    fun selectPrefix(position: Int) {
        DevicesUtils.tryPlayKeyDown()
        DevicesUtils.tryVibrate(this)
        // 点击左侧拼音：把前缀音节（如“我”）上屏，剩余拼音继续作为新的 composition。
        // 绝不清空（resetToIdleState 会让正在输入的拼音凭空消失），也不切换键盘布局。
        val committed = DecodingInfo.selectPrefix(position)
        if (!committed.isNullOrEmpty()) {
            commitDecInfoText(committed)
        }
        // 无论是否上屏前缀，都刷新候选/拼音栏，保留剩余 composition。
        DecodingInfo.updateDecodingCandidate()
        (KeyboardManager.instance.currentContainer as? T9TextContainer)?.updateSymbolListView()
        (KeyboardManager.instance.currentContainer as? CandidatesContainer)?.showCandidatesView()
    }

    fun showSymbols(symbols: Array<String>) {
        val list = symbols.map { CandidateListItem("📋", it) }.toTypedArray()
        DecodingInfo.cacheCandidates(list, true)
    }

    fun requestHideSelf() = service.requestHideSelf(0)

    /** 编辑剪贴板文本条目：复用常用语输入布局和当前输入法键盘，回车保存。 */
    fun openClipboardEditor(initial: String, onSave: (String) -> Unit) {
        isAddPhrases = true
        isClipboardEditing = true
        clipboardEditSave = onSave
        KeyboardManager.instance.switchKeyboard(InputModeSwitcher.skbImeLayout)
        initView(context)
        mAddPhrasesLayout.onClipboardSave = { text ->
            if (isClipboardEditing) {
                isClipboardEditing = false
                isAddPhrases = false
                clipboardEditSave = null
                initView(context)
                onSave(text)
            }
        }
        mAddPhrasesLayout.startClipboardEdit(initial)
    }

    /** 从输入法服务上下文启动 Web 设置页（用服务上下文避免后台启动 Activity 被系统拦截）。 */
    fun openWebSettings(route: String? = null) {
        com.dadashurufa.ime.shell.ui.activity.WebSettingsActivity.start(service, route)
    }

    private fun sendKeyEvent(keyCode: Int) {
        if (isAddPhrases) {
            val wasClipboardEditing = isClipboardEditing
            mAddPhrasesLayout.sendKeyEvent(keyCode)
            // 剪贴板编辑的回调里已经自行切回剪贴板面板，这里不能再按常用语回车流程覆盖成常用语面板
            if (keyCode == KeyEvent.KEYCODE_ENTER && !wasClipboardEditing) {
                isAddPhrases = false
                initView(context)
                onSettingsMenuClick(SkbMenuMode.Phrases)
            }
        } else {
            when (keyCode) {
                KeyEvent.KEYCODE_ENTER -> service.sendEnterKeyEvent()
                in KeyEvent.KEYCODE_DPAD_UP..KeyEvent.KEYCODE_DPAD_RIGHT -> {
                    service.sendCombinationKeyEvents(keyCode, shift = hasSelection)
                    if (hasSelectionAll) hasSelectionAll = false
                }
                else -> service.sendCombinationKeyEvents(keyCode)
            }
        }
    }

    private fun setComposingText(text: CharSequence) {
        if (!isAddPhrases) service.setComposingText(text)
    }

    /** 长按空格：调起语音输入 */
    fun startVoiceInput() = service.startVoiceInput()

    private fun commitText(text: String) {
        pendingEmptyDelete = false
        if (isAddPhrases) mAddPhrasesLayout.commitText(text)
        else {
            val out = StringUtils.converted2FlowerTypeface(text)
            rememberCommitted(out)
            service.commitText(out)
        }
    }

    private fun commitPairSymbol(text: String) {
        if (isAddPhrases) {
            mAddPhrasesLayout.commitText(text)
        } else {
            if (appPrefs.input.symbolPairInput.getValue()) {
                val out = text + SymbolPreset[text]!!
                rememberCommitted(out)
                service.commitText(out)
                postDelayed(300) { service.sendCombinationKeyEvents(KeyEvent.KEYCODE_DPAD_LEFT) }
            } else {
                rememberCommitted(text)
                service.commitText(text)
            }
        }
    }

    private fun commitTextEditMenu(id: Int?) {
        id?.let { service.commitTextEditMenu(it) }
    }

    fun performEditorAction(editorAction: Int) = service.performEditorAction(editorAction)

    private fun commitEnglishLiteralWithSpace() {
        val raw = DecodingInfo.composingStrForCommit
        DecodingInfo.reset()
        val out = StringUtils.converted2FlowerTypeface(raw + " ")
        rememberCommitted(out)
        service.commitText(out)
        service.finishComposingText()
        resetToIdleState()
        updateCandidateBar()
    }

    /** 把组字串同步到输入框（英文始终；中文仅在「拼音显示在输入框」开启时）。 */
    private fun syncComposingTextToInput() {
        if (isAddPhrases) return
        val comp = DecodingInfo.composingStrForDisplay
        val showInInput = InputModeSwitcher.isEnglish ||
                (InputModeSwitcher.isChinese && appPrefs.input.pinyinInInput.getValue())
        if (!showInInput) return
        if (comp.isNotEmpty()) setComposingText(comp) else service.finishComposingText()
    }

    private fun commitDecInfoText(resultText: String?) {
        resultText ?: return
        pendingEmptyDelete = false
        if (isAddPhrases) {
            mAddPhrasesLayout.commitText(resultText)
        } else {
            val out = StringUtils.converted2FlowerTypeface(resultText)
            rememberCommitted(out)
            service.commitText(out)
            if (InputModeSwitcher.isEnglish){
                service.finishComposingText()
                resetToIdleState()
            }
        }
    }

    private fun initNavbarBackground(service: ImeService) {
        service.window.window?.also { win ->
            WindowCompat.setDecorFitsSystemWindows(win, false)
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
                @Suppress("DEPRECATION")
                win.navigationBarColor = Color.TRANSPARENT
            } else {
                win.insetsController?.apply {
                    hide(WindowInsets.Type.navigationBars())
                    systemBarsBehavior = WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                }
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) win.isNavigationBarContrastEnforced = false
        }

        ViewCompat.setOnApplyWindowInsetsListener(this) { _, insets ->
            val env = EnvironmentSingleton.instance
            env.systemNavbarWindowsBottom = insets.getInsets(WindowInsetsCompat.Type.navigationBars()).bottom
            val fullDisplayEnable = appPrefs.internal.fullDisplayKeyboardEnable.getValue()
            mLlKeyboardBottomHolder.minimumHeight = when {
                env.keyboardModeFloat -> 0
                fullDisplayEnable -> env.heightForFullDisplayBar + env.systemNavbarWindowsBottom
                else -> env.systemNavbarWindowsBottom
            }
            insets
        }
    }

    fun onStartInputView(editorInfo: EditorInfo, restarting: Boolean) {
        // 先记下宿主给的初始选区，退格时无需再同步查询 WebView 的 InputConnection
        selStart = editorInfo.initialSelStart.coerceAtLeast(0)
        selEnd = editorInfo.initialSelEnd.coerceAtLeast(0)
        recentCommittedText.clear()
        // 切换输入框（焦点切换）→ 取消未决的三空格翻译，避免触发时翻错输入框内容
        cancelPendingTranslate()
        InputModeSwitcher.requestInputWithSkb(editorInfo)
        if (!restarting) {
            resetToIdleState()
            val clipboard = appPrefs.clipboard
            // 【A2】密码/PIN 等敏感输入框：不弹剪贴板建议，避免把系统剪贴板内容暴露在密码框旁。
            if (!InputModeSwitcher.isSensitiveInput && clipboard.clipboardSuggestion.getValue()) {
                val internal = appPrefs.internal
                val lastTime = internal.clipboardUpdateTime.getValue()
                if (System.currentTimeMillis() - lastTime <= clipboardItemTimeout * 1000) {
                    val content = internal.clipboardUpdateContent.getValue()
                    if (content.isNotBlank()) {
                        showSymbols(arrayOf(content))
                        internal.clipboardUpdateTime.setValue(0L)
                    }
                }
            }
        }
    }

    fun onWindowShown() {
        chinesePrediction = appPrefs.input.chinesePrediction.getValue()
    }

    fun onWindowHidden() {
        // 键盘隐藏 → 取消未决的三空格翻译
        cancelPendingTranslate()
        if (isClipboardEditing) {
            isClipboardEditing = false
            isAddPhrases = false
            clipboardEditSave = null
            initView(context)
        } else if (isAddPhrases) {
            isAddPhrases = false
            mAddPhrasesLayout.addPhrasesHandle()
            initView(context)
        }
        KeyboardManager.instance.switchKeyboard()
        resetToIdleState()
    }

    private var selStart = 0
    private var selEnd = 0
    private var oldCandidatesEnd = 0

    fun onUpdateSelection(oldSelStart: Int, oldSelEnd: Int, newSelStart: Int, newSelEnd: Int, candidatesEnd: Int) {
        selStart = newSelStart
        selEnd = newSelEnd
        if (InputModeSwitcher.isEnglish ) {
            if (oldCandidatesEnd == candidatesEnd) {
                service.finishComposingText()
                resetToIdleState()
            }
            oldCandidatesEnd = candidatesEnd
            return
        }
        if (oldSelStart == newSelStart) return
        // 【修复】解码器仍有未完成的组词输入（如九键逐字组词剩余音节、全拼进行中拼音）时，
        // 保留之：仅刷新候选/拼音栏，绝不触发联想词覆盖或 reset（否则逐字组词后半段会瞬间消失）。
        if (!Kernel.isFinish) {
            updateCandidate()
            return
        }
        // 光标后退（删除/左移）不需要查询宿主取联想；同时清掉已过期的联想候选
        if (newSelStart < oldSelStart) {
            resetCandidateWindow()
            return
        }
        // 【上屏后候选消失·真凶】`commitText()` 会把光标推前，从而回调到这里。
        // 此时引擎已完成（isFinish=true），下面 when 的中文预测分支要 `chinesePrediction`
        // 开关打开才走，否则一律 `resetCandidateWindow()` → `DecodingInfo.reset()`
        // → `Kernel.reset()` → `DecoderEngine.reset()` → `clearAssociation()`，
        // 把 selectCandidate 刚算好的联想候选**当场清空** —— 表现正是用户报的
        // "上屏后候选没了，跟没打字一样"（候选栏退回功能菜单容器）。
        // 联想态下必须保住联想：只刷新候选栏，绝不 reset。
        if (DecodingInfo.isAssociate) {
            updateCandidate()
            return
        }
        when {
            InputModeSwitcher.isNumberSkb -> {
                // 用本地记录的上屏文本代替同步查询宿主（WebView 同步查询会阻塞约 2s）
                val expr = recentCommittedText.toString().takeLast(200)
                if (expr.isBlank()) resetCandidateWindow()
                else CustomEngine.parseExpressionAtEnd(expr).let { CustomEngine.expressionCalculator(expr, it).let(::showSymbols) }
            }
            chinesePrediction && InputModeSwitcher.isChinese-> {
                val textBeforeCursor = recentCommittedText.toString().takeLast(10)
                if (textBeforeCursor.isBlank()) resetCandidateWindow()
                else {
                    DecodingInfo.getAssociateWord(textBeforeCursor)
                    updateCandidate()
                }
            }
            else -> resetCandidateWindow()
        }
    }
}