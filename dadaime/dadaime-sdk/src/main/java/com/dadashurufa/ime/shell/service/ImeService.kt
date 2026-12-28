package com.dadashurufa.ime.shell.service

import android.Manifest
import android.content.ClipDescription
import android.content.ComponentName
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.inputmethodservice.InputMethodService
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.text.InputType
import android.view.ContextThemeWrapper
import android.view.KeyCharacterMap
import android.view.KeyEvent
import android.os.Build
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.inputmethod.CursorAnchorInfo
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputContentInfo
import android.widget.Toast
import androidx.core.content.ContextCompat
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.candidate.CandidateView
import com.dadashurufa.ime.shell.data.emojicon.DadaEmojiCompat
import com.dadashurufa.ime.shell.data.theme.Theme
import com.dadashurufa.ime.shell.data.theme.ThemeManager.OnThemeChangeListener
import com.dadashurufa.ime.shell.data.theme.ThemeManager.addOnChangedListener
import com.dadashurufa.ime.shell.data.theme.ThemeManager.onSystemDarkModeChange
import com.dadashurufa.ime.shell.data.theme.ThemeManager.removeOnChangedListener
import com.dadashurufa.ime.shell.keyboard.InputView
import com.dadashurufa.ime.shell.keyboard.KeyboardManager
import com.dadashurufa.ime.shell.keyboard.container.ClipBoardContainer
import com.dadashurufa.ime.shell.prefs.AppPrefs.Companion.getInstance
import com.dadashurufa.ime.shell.prefs.behavior.SkbMenuMode
import com.dadashurufa.ime.shell.prefs.behavior.VoiceLanguage
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton
import com.dadashurufa.ime.shell.manager.InputModeSwitcher
import com.dadashurufa.ime.shell.ui.activity.VoicePermissionActivity
import com.dadashurufa.ime.shell.utils.KeyboardLoaderUtil
import com.dadashurufa.ime.shell.utils.LogUtil
import com.dadashurufa.ime.shell.utils.StringUtils
import com.dadashurufa.ime.shell.utils.isDarkMode
import com.dadashurufa.ime.shell.view.preference.ManagedPreference
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import splitties.bitflags.hasFlag

/**
 * Main class of the Pinyin input method. 输入法服务
 */
class ImeService : InputMethodService() {
    companion object {
        private const val TAG = "DadaIME"
        @Volatile var instance: ImeService? = null
            private set
    }

    /** 键盘窗口是否真实显示（不能依赖 isInputViewShown：键盘收起后它可能仍为 true）。 */
    var isKeyboardWindowVisible = false
        private set
    private var consumeBackKeyUp = false
    /** 语音识别器（长按空格直呼；键盘内语音面板提供状态与实时字幕） */
    private var voiceRecognizer: SpeechRecognizer? = null
    private var voiceActive = false
    private var voiceAwaitingPermission = false
    private var voiceSessionToken = 0
    private val mainHandler = Handler(Looper.getMainLooper())
    private var isHardwareKeyboard = false
    private var isSoftKeyboard = false
    private var mInputView: InputView? = null
    private var mCandidateView: CandidateView? = null
    private val onThemeChangeListener = OnThemeChangeListener { _: Theme? ->
        if (isHardwareKeyboard) mCandidateView?.updateTheme() else mInputView?.updateTheme()
        applyGlassWindow()
    }

    /**
     * 【v287 液态玻璃】把键盘窗口做成"真毛玻璃"。
     *
     * 半透明主题（LiquidGlass / LiquidGlassDark）本身只是"半透明色块"，
     * 背景里没有模糊，看起来仍是一块灰 —— 必须让系统对**窗口背后**做模糊
     * （API 31 `FLAG_BLUR_BEHIND` + `blurBehindRadius`）。
     *
     * 非玻璃主题一律清零：否则实色主题会被抹成一片雾，颜色全糊。
     * 部分 ROM 关掉了跨窗模糊，系统会静默忽略 —— 这里按 best-effort 处理，不抛错。
     */
    /**
     * 【v291 彻底解决】键盘窗口的玻璃处理。
     *
     * v289/v290 用的是 API 31 的 `FLAG_BLUR_BEHIND + blurBehindRadius`，用户两次实测
     * 都是"输入法上方整块区域被模糊" —— 因为这是**窗口级**模糊：IME 的软键盘窗口
     * 由系统按整屏尺寸创建（`SoftInputWindow`），模糊半径作用在整个窗口矩形，
     * 无论怎么改 `setLayout`、怎么把上方背景设成透明，模糊都会盖满整屏。
     * 这不是参数没调对，而是这条路本身不支持"只模糊键盘那一条"。
     *
     * 所以彻底方案：**不再申请窗口模糊**，玻璃观感全部由主题 token 提供
     * —— 键盘底/键帽/候选条都是半透明色，透出身后的应用内容（无模糊但在正确范围内）。
     * 窗口底设 transparent，保证主题色不会被系统窗口底色盖住。
     *
     * 是否玻璃改由 [Theme.glass]（底色 alpha 推导）决定，不再看主题名。
     */
    private fun applyGlassWindow() {
        try {
            val w = this.window?.window ?: return
            val theme = com.dadashurufa.ime.shell.data.theme.ThemeManager.activeTheme
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                // 确保不残留旧版本的窗口模糊（从 v289/v290 升级上来的进程必须清掉）
                val lp = w.attributes
                lp.flags = lp.flags and android.view.WindowManager.LayoutParams.FLAG_BLUR_BEHIND.inv()
                lp.blurBehindRadius = 0
                w.attributes = lp
            }
            // 玻璃主题：窗口底透明，让键盘自身的半透明底色生效；实色主题保持系统底色
            if (theme.glass) {
                w.setBackgroundDrawableResource(android.R.color.transparent)
            }
        } catch (_: Throwable) { }
    }
    private val clipboardUpdateContent = getInstance().internal.clipboardUpdateContent
    private val clipboardUpdateContentListener = ManagedPreference.OnChangeListener<String> { _, value ->
        if(isSoftKeyboard && getInstance().clipboard.clipboardSuggestion.getValue()){
            if(value.isNotBlank()) {
                if(KeyboardManager.instance.currentContainer is ClipBoardContainer
                    && (KeyboardManager.instance.currentContainer as ClipBoardContainer).getMenuMode() == SkbMenuMode.ClipBoard ){
                    (KeyboardManager.instance.currentContainer as ClipBoardContainer).showClipBoardView(SkbMenuMode.ClipBoard)
                } else {
                    mInputView?.showSymbols(arrayOf(value))
                }
            }
        }
    }
    override fun onCreate() {
        super.onCreate()
        instance = this
        android.util.Log.i("IME_DEBUG", "ImeService.onCreate() called")
        // 【哒哒输入法】FLAG_NOT_TOUCH_MODAL 允许 IME 窗口边缘的触摸事件穿透到系统，
        // 解决输入法启用时手机侧面滑动返回手势失效的问题。
        try {
            // 【v287】`InputMethodService.window` 是 SoftInputWindow（Dialog 子类），
            // 真正的 Window 要再取一层 `.window`。原先写的是 `this.window as Window`
            // —— 强转必然抛 ClassCastException，被 catch 吞掉，等于这个 FLAG 从来没生效过。
            val w = this.window?.window ?: return
            w.addFlags(android.view.WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL)
        } catch (_: Exception) { }
        addOnChangedListener(onThemeChangeListener)
        clipboardUpdateContent.registerOnChangeListener(clipboardUpdateContentListener)
        applyGlassWindow()
        android.util.Log.i("IME_DEBUG", "ImeService.onCreate() done")
    }

    override fun onCreateInputView(): View {
        android.util.Log.i("IME_DEBUG", "onCreateInputView() called")
        try {
            // InputMethodService 默认使用系统主题，不是 AppCompat 主题。
            // 当键盘布局中存在 AppCompatEditText 等控件时，会因为主题不兼容而无法正常膨胀，
            // 导致键盘窗口高度为 0 而不可见。用 AppTheme 包装 baseContext 解决此问题。
            val appCompatContext = ContextThemeWrapper(baseContext, R.style.Theme_AppTheme as Int)
            android.util.Log.i("IME_DEBUG", "onCreateInputView: creating InputView...")
            val view = InputView(appCompatContext, this)
            android.util.Log.i("IME_DEBUG", "onCreateInputView: InputView created, w=${view.width} h=${view.height} layoutParams=${view.layoutParams}")
            mInputView = view
            return view
        } catch (e: Throwable) {
            android.util.Log.e("IME_DEBUG", "onCreateInputView FAILED", e)
            throw e
        }
    }

    override fun onCreateCandidatesView(): View {
        android.util.Log.i("IME_DEBUG", "onCreateCandidatesView() called")
        try {
            val appCompatContext = ContextThemeWrapper(baseContext, R.style.Theme_AppTheme as Int)
            val view = CandidateView(appCompatContext, this)
            android.util.Log.i("IME_DEBUG", "onCreateCandidatesView: CandidateView created")
            mCandidateView = view
            return view
        } catch (e: Throwable) {
            android.util.Log.e("IME_DEBUG", "onCreateCandidatesView FAILED", e)
            throw e
        }
    }

    override fun onEvaluateInputViewShown(): Boolean {
        return if(getInstance().keyboardSetting.showVirtualKeyboardOnPhysicalKeyboard.getValue()) true else super.onEvaluateInputViewShown()
    }

    override fun onStartInput(editorInfo: EditorInfo?, restarting: Boolean) {
        android.util.Log.i("IME_DEBUG", "onStartInput() restarting=$restarting inputType=${editorInfo?.inputType}")
        // 诊断：目标应用包名与声明可接收的内容类型（图片/文件直接插入用）
        if (editorInfo != null) {
            android.util.Log.i("IME_DEBUG", "editorInfo: pkg=${editorInfo.packageName} mimeTypes=${editorInfo.contentMimeTypes?.joinToString(",")}")
        }
        DadaEmojiCompat.setEditorInfo(editorInfo)
        handleHardwareKeyboard()
        if (isHardwareKeyboard)mCandidateView?.onStartInput(editorInfo, restarting)
        super.onStartInput(editorInfo, restarting)
    }

    override fun onStartInputView(editorInfo: EditorInfo, restarting: Boolean) {
        android.util.Log.i("IME_DEBUG", "onStartInputView() restarting=$restarting isSoftKeyboard=$isSoftKeyboard mInputView=${mInputView != null}")
        if (isSoftKeyboard)mInputView?.onStartInputView(editorInfo, restarting)
        super.onStartInputView(editorInfo, restarting)
        // 【v290】同上：输入视图每次启动后重新收缩窗口，保证模糊只落在键盘背后。
        applyGlassWindow()
        android.util.Log.i("IME_DEBUG", "onStartInputView() done, inputView width=${mInputView?.width} height=${mInputView?.height}")
    }

    override fun onDestroy() {
        if (instance == this) instance = null
        cancelVoiceInput()
        runCatching { com.dadashurufa.ime.engine.DecoderEngine.flushUserDictSave() }
        super.onDestroy()
        removeOnChangedListener(onThemeChangeListener)
        clipboardUpdateContent.unregisterOnChangeListener(clipboardUpdateContentListener)
    }

    /**
     * 长按空格：调起键盘内语音面板并开始语音识别。
     * 直接在 IME 服务内使用 SpeechRecognizer（不启动系统语音 UI），
     * 识别状态、实时字幕和错误重试都绘制在键盘自己的语音面板中。
     */
    fun startVoiceInput() {
        if (voiceActive || voiceAwaitingPermission) return
        if (!getInstance().voice.voiceInputEnabled.getValue()) return
        voiceActive = true
        voiceSessionToken++
        mInputView?.showVoicePreparing()
        if (ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO)
            != PackageManager.PERMISSION_GRANTED
        ) {
            voiceAwaitingPermission = true
            // IME 服务(InputMethodService)无法接收 onRequestPermissionsResult，
            // 改由透明 Activity 请求录音权限；授权后经 onVoicePermissionResult 回传并启动识别。
            try {
                startActivity(
                    Intent(this, VoicePermissionActivity::class.java)
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                )
            } catch (_: Exception) {
                voiceAwaitingPermission = false
                voiceActive = false
                showVoiceError("无法弹出录音授权")
            }
            return
        }
        startVoiceRecognizer()
    }

    /** 由 VoicePermissionActivity 回传录音授权结果；授权后直接开始识别（无"说话"弹窗）。 */
    fun onVoicePermissionResult(granted: Boolean) {
        voiceAwaitingPermission = false
        if (granted) {
            // 权限对话框期间输入法窗口可能被系统隐藏，先恢复窗口，保证键盘语音面板可见、结果能上屏。
            try {
                if (!isInputViewShown) showWindow(true)
            } catch (_: Exception) {
            }
            voiceActive = true
            mInputView?.showVoicePreparing()
            startVoiceRecognizer()
        } else {
            voiceActive = false
            try {
                if (!isInputViewShown) showWindow(true)
            } catch (_: Exception) {
            }
            showVoiceError("需要录音权限才能使用语音输入")
        }
    }

    fun finishVoiceInput() {
        if (!voiceActive) return
        val sr = voiceRecognizer
        if (sr == null) {
            cancelVoiceInput()
            return
        }
        mInputView?.showVoiceProcessing()
        try {
            sr.stopListening()
        } catch (_: Exception) {
            cancelVoiceInput()
        }
    }

    fun cancelVoiceInput() {
        voiceAwaitingPermission = false
        voiceActive = false
        voiceSessionToken++
        runCatching { voiceRecognizer?.cancel() }
        destroyVoiceRecognizer()
        mInputView?.hideVoiceOverlay()
    }

    fun retryVoiceInput() {
        runCatching { voiceRecognizer?.cancel() }
        destroyVoiceRecognizer()
        voiceActive = false
        voiceAwaitingPermission = false
        mInputView?.hideVoiceOverlay()
        startVoiceInput()
    }

    private fun showVoiceError(message: String) {
        val view = mInputView
        if (view != null) view.showVoiceError(message)
        else Toast.makeText(this, message, Toast.LENGTH_SHORT).show()
    }

    /** 优先小米语音引擎（MIUI 的 RecognitionService），找不到再回退系统默认引擎。 */
    private fun findVoiceEngine(): ComponentName? {
        return try {
            val services = packageManager.queryIntentServices(
                Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH), 0
            ).mapNotNull { it.serviceInfo }
            val lower = { s: String -> s.lowercase() }
            // 优先级：小米/MIUI 语音、ASR、speech；再兜底任意一个
            fun score(pkg: String): Int = when {
                lower(pkg).contains("voiceassist") -> 100
                lower(pkg).contains("xiaomi") -> 90
                lower(pkg).contains("miui") -> 80
                lower(pkg).contains("asr") -> 70
                lower(pkg).contains("speech") || lower(pkg).contains("voice") -> 60
                else -> 0
            }
            services.maxByOrNull { score(it.packageName) }
                ?.let { ComponentName(it.packageName, it.name) }
        } catch (e: Exception) {
            null
        }
    }

    private fun startVoiceRecognizer() {
        voiceSessionToken++
        val engine = findVoiceEngine()
        val sr = try {
            engine?.let { SpeechRecognizer.createSpeechRecognizer(this, it) }
                ?: SpeechRecognizer.createSpeechRecognizer(this)
        } catch (e: Exception) {
            null
        }
        if (sr == null) {
            voiceActive = false
            showVoiceError("无法创建语音识别器")
            return
        }
        voiceRecognizer = sr
        sr.setRecognitionListener(voiceListener)
        val voicePrefs = getInstance().voice
        val languageTag = when (voicePrefs.voiceLanguage.getValue()) {
            VoiceLanguage.SYSTEM -> java.util.Locale.getDefault().toLanguageTag()
            VoiceLanguage.ZH_CN -> "zh-CN"
            VoiceLanguage.EN_US -> "en-US"
        }
        val intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
            putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
            putExtra(RecognizerIntent.EXTRA_LANGUAGE, languageTag)
            putExtra(RecognizerIntent.EXTRA_LANGUAGE_PREFERENCE, languageTag)
            putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, voicePrefs.voicePartialResults.getValue())
            putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)
        }
        try {
            sr.startListening(intent)
        } catch (e: Exception) {
            voiceActive = false
            destroyVoiceRecognizer()
            showVoiceError("无法启动语音识别：${e.message ?: "未知错误"}")
        }
    }

    private val voiceListener = object : RecognitionListener {
        override fun onReadyForSpeech(params: Bundle?) {
            if (voiceActive) mInputView?.showVoiceListening()
        }

        override fun onBeginningOfSpeech() {
            if (voiceActive) mInputView?.showVoiceListening()
        }

        override fun onRmsChanged(rmsdB: Float) {
            if (voiceActive) mInputView?.updateVoiceRms(rmsdB)
        }

        override fun onBufferReceived(buffer: ByteArray?) {}
        override fun onEndOfSpeech() {
            if (voiceActive) mInputView?.showVoiceProcessing()
        }

        override fun onPartialResults(partialResults: Bundle?) {
            if (!voiceActive) return
            if (!getInstance().voice.voicePartialResults.getValue()) return
            val text = partialResults
                ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                ?.firstOrNull()
                .orEmpty()
            if (text.isNotEmpty()) mInputView?.updateVoicePartial(text)
        }

        override fun onEvent(eventType: Int, params: Bundle?) {}

        override fun onResults(results: Bundle?) {
            if (!voiceActive) return
            voiceActive = false
            val text = results?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull()
            destroyVoiceRecognizer()
            if (!text.isNullOrEmpty()) {
                mInputView?.commitVoiceResult(text)
                mInputView?.showVoiceSuccess(text)
                val token = voiceSessionToken
                mainHandler.postDelayed({
                    if (voiceSessionToken == token) mInputView?.hideVoiceOverlay()
                }, 650L)
            } else {
                showVoiceError("未能识别到语音内容")
            }
        }

        override fun onError(error: Int) {
            if (!voiceActive) return
            voiceActive = false
            val msg = when (error) {
                SpeechRecognizer.ERROR_NO_MATCH -> "未识别到语音，请再试一次"
                SpeechRecognizer.ERROR_SPEECH_TIMEOUT -> "没有听到声音，请再试一次"
                SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> "缺少录音权限"
                SpeechRecognizer.ERROR_NETWORK, SpeechRecognizer.ERROR_NETWORK_TIMEOUT -> "网络异常，识别失败"
                SpeechRecognizer.ERROR_RECOGNIZER_BUSY -> "语音引擎繁忙，请稍后再试"
                SpeechRecognizer.ERROR_AUDIO -> "录音失败，请检查麦克风"
                else -> "语音识别失败（$error）"
            }
            destroyVoiceRecognizer()
            showVoiceError(msg)
        }
    }

    private fun destroyVoiceRecognizer() {
        try {
            voiceRecognizer?.destroy()
        } catch (_: Exception) {
        }
        voiceRecognizer = null
    }

    /**
     * 横竖屏切换
     */
    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        handleHardwareKeyboard(newConfig)
        CoroutineScope(Dispatchers.Main).launch {
            delay(200) //延时，解决获取屏幕尺寸不准确。
            EnvironmentSingleton.instance.initData(baseContext)
            if (isSoftKeyboard) {
                KeyboardLoaderUtil.instance.clearKeyboardMap()
                KeyboardManager.instance.clearKeyboard()
                KeyboardManager.instance.switchKeyboard()
            } else if(isHardwareKeyboard){
                mCandidateView?.initView()
            }
        }
        onSystemDarkModeChange(newConfig.isDarkMode())
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        // 返回键：只有键盘窗口真实显示时才由输入法消费（收起键盘并同时吃掉 up）。
        // 键盘收起后必须放行给系统/当前应用；否则系统手势注入的返回键会被输入法吞掉，
        // 表现为安装输入法后左右滑动返回在全局都失效。
        if (keyCode == KeyEvent.KEYCODE_BACK) {
            if (!isKeyboardWindowVisible) return false
            if (event.repeatCount == 0) {
                consumeBackKeyUp = true
                requestHideSelf(0)
            }
            return true
        }
        // 0 != event.getRepeatCount()  长按物理按键或 Shift/Meta/Ctrl的组合按键时，交由系统处理;有个特殊组合键：Ctrl+SPACE切换语言
        return if (0 != event.repeatCount || event.isShiftPressed || event.isMetaPressed) super.onKeyDown(keyCode, event)
        else if(event.isCtrlPressed && keyCode != KeyEvent.KEYCODE_SPACE)super.onKeyDown(keyCode, event)
        else if (isSoftKeyboard) (mInputView?.processKeyDown(keyCode, event) ?: false) || super.onKeyUp(keyCode, event)
        else if (isHardwareKeyboard) (mCandidateView?.processKeyDown(keyCode, event) ?: false) || super.onKeyUp(keyCode, event)
        else super.onKeyDown(keyCode, event)
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean {
        if (keyCode == KeyEvent.KEYCODE_BACK) {
            if (consumeBackKeyUp) {
                consumeBackKeyUp = false
                return true
            }
            return false
        }
        return if (0 != event.repeatCount || event.isShiftPressed || event.isMetaPressed) super.onKeyDown(keyCode, event)
        else if(event.isCtrlPressed && keyCode != KeyEvent.KEYCODE_SPACE)super.onKeyDown(keyCode, event)
        else if (isSoftKeyboard) (mInputView?.processKeyUp(event) ?: false) || super.onKeyUp(keyCode, event)
        else if (isHardwareKeyboard) (mCandidateView?.processKeyUp(event) ?: false) || super.onKeyUp(keyCode, event)
        else super.onKeyDown(keyCode, event)
    }

    override fun setInputView(view: View) {
        super.setInputView(view)
        val layoutParams = view.layoutParams
        if (layoutParams != null && layoutParams.height != ViewGroup.LayoutParams.MATCH_PARENT) {
            layoutParams.height = ViewGroup.LayoutParams.MATCH_PARENT
            view.setLayoutParams(layoutParams)
        }
    }

    override fun onEvaluateFullscreenMode(): Boolean = false //修复横屏之后输入框遮挡问题


    override fun onComputeInsets(outInsets: Insets) {
        val (x, y) = if (isSoftKeyboard && mInputView != null) {
            val iv = mInputView!!
            intArrayOf(0, 0).also { if(iv.isAddPhrases) iv.mAddPhrasesLayout.getLocationInWindow(it) else iv.mSkbRoot.getLocationInWindow(it) }
        } else if (isHardwareKeyboard && mCandidateView != null) {
            val cv = mCandidateView!!
            intArrayOf(0, 0).also { cv.mSkbRoot.getLocationInWindow(it) }
        } else intArrayOf(0, 0)
        outInsets.apply {
            if(isSoftKeyboard || !isHardwareKeyboard){
                if(EnvironmentSingleton.instance.keyboardModeFloat) {
                    contentTopInsets = EnvironmentSingleton.instance.mScreenHeight
                    visibleTopInsets = EnvironmentSingleton.instance.mScreenHeight
                    touchableInsets = Insets.TOUCHABLE_INSETS_REGION
                    val iv = mInputView
                    if (iv != null) {
                        touchableRegion.set(x, y, x + iv.mSkbRoot.width, y + iv.mSkbRoot.height)
                    }
                } else {
                    contentTopInsets = y
                    visibleTopInsets = y
                    // 让屏幕左右边缘的系统手势（返回侧滑）从输入法窗口的触摸区域中排除，
                    // 否则全宽键盘会吞掉边缘滑动，导致手机返回手势失效。
                    val gestureLeft: Int
                    val gestureRight: Int
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                        val g = mInputView?.rootWindowInsets
                            ?.getInsets(WindowInsets.Type.systemGestures())
                        gestureLeft = g?.left ?: 0
                        gestureRight = g?.right ?: 0
                    } else {
                        gestureLeft = 0
                        gestureRight = 0
                    }
                    val kbW = mInputView?.mSkbRoot?.width ?: 0
                    val kbH = mInputView?.mSkbRoot?.height ?: 0
                    if (gestureLeft > 0 || gestureRight > 0) {
                        touchableInsets = Insets.TOUCHABLE_INSETS_REGION
                        touchableRegion.set(x + gestureLeft, y, x + kbW - gestureRight, y + kbH)
                    } else {
                        touchableInsets = Insets.TOUCHABLE_INSETS_CONTENT
                        touchableRegion.setEmpty()
                    }
                    // 【常用语浮层】它画在键盘上方，默认热区（键盘本体）收不到点击，
                    // 会把点击穿透给下层应用/设置页按钮；可见时把热区向上扩到浮层顶部。
                    // 不动 contentTopInsets：应用内容不因浮层出现而重新排版跳动。
                    val iv = mInputView
                    if (iv != null) {
                        val barRect = IntArray(4)
                        if (iv.phraseSuggestBarWindowRect(barRect)) {
                            val rootLoc = IntArray(2)
                            iv.mSkbRoot.getLocationInWindow(rootLoc)
                            touchableInsets = Insets.TOUCHABLE_INSETS_REGION
                            touchableRegion.set(
                                barRect[0] + gestureLeft,
                                barRect[1],
                                barRect[2] - gestureRight,
                                rootLoc[1] + iv.mSkbRoot.height
                            )
                        }
                    }
                }
            } else {
                contentTopInsets = EnvironmentSingleton.instance.mScreenHeight
                visibleTopInsets = EnvironmentSingleton.instance.mScreenHeight
                touchableInsets = Insets.TOUCHABLE_INSETS_REGION
                val cv = mCandidateView
                if (cv != null) {
                    touchableRegion.set(x, y, x + cv.mSkbRoot.width, y + cv.mSkbRoot.height)
                }
            }
        }
    }

    override fun onUpdateSelection(oldSelStart: Int, oldSelEnd: Int, newSelStart: Int, newSelEnd: Int, candidatesStart: Int, candidatesEnd: Int) {
        super.onUpdateSelection(oldSelStart, oldSelEnd, newSelStart, newSelEnd, candidatesStart, candidatesEnd)
        if (isSoftKeyboard) mInputView?.onUpdateSelection(oldSelStart, oldSelEnd, newSelStart, newSelEnd, candidatesEnd)
    }

    private val cursorAnchorPosition = FloatArray(2)
    override fun onUpdateCursorAnchorInfo(cursorAnchorInfo: CursorAnchorInfo?) {
        super.onUpdateCursorAnchorInfo(cursorAnchorInfo)
        if (!isHardwareKeyboard || cursorAnchorInfo == null) return
        cursorAnchorPosition[0] = cursorAnchorInfo.insertionMarkerHorizontal
        cursorAnchorPosition[1] = cursorAnchorInfo.insertionMarkerBottom
        val matrix = cursorAnchorInfo.getMatrix()
        if (matrix != null) {
            matrix.mapPoints(cursorAnchorPosition)
        }
        mCandidateView?.updatePosition(cursorAnchorPosition)
    }

    override fun onWindowShown() {
        android.util.Log.i("IME_DEBUG", "onWindowShown() isSoftKeyboard=$isSoftKeyboard")
        isKeyboardWindowVisible = true
        consumeBackKeyUp = false
        if (isSoftKeyboard) mInputView?.onWindowShown()
        // 【v290】模糊范围修正必须在这里再打一次：InputMethodService 每次展示输入
        // 窗口都会按系统策略重设一次 Window 的 layout（MATCH_PARENT），onCreate 里
        // 设的 WRAP_CONTENT 会被覆盖回去 —— 于是用户看到的仍是"整屏毛玻璃"。
        applyGlassWindow()
        super.onWindowShown()
    }

    override fun onWindowHidden() {
        android.util.Log.i("IME_DEBUG", "onWindowHidden()")
        isKeyboardWindowVisible = false
        if (!voiceAwaitingPermission) cancelVoiceInput()
        if(isSoftKeyboard) mInputView?.onWindowHidden()
        super.onWindowHidden()
    }

    /**
     * 模拟Enter按键点击
     */
    fun sendEnterKeyEvent() {
        val inputConnection = getCurrentInputConnection()
        DadaEmojiCompat.mEditorInfo?.run {
            if (inputType and InputType.TYPE_MASK_CLASS == InputType.TYPE_NULL || imeOptions.hasFlag(EditorInfo.IME_FLAG_NO_ENTER_ACTION)) {
                sendDownUpKeyEvents(KeyEvent.KEYCODE_ENTER)
            } else if (!actionLabel.isNullOrEmpty() && actionId != EditorInfo.IME_ACTION_UNSPECIFIED) {
                inputConnection.performEditorAction(actionId)
            } else when (val action = imeOptions and EditorInfo.IME_MASK_ACTION) {
                EditorInfo.IME_ACTION_UNSPECIFIED, EditorInfo.IME_ACTION_NONE -> sendDownUpKeyEvents(KeyEvent.KEYCODE_ENTER)
                else -> inputConnection.performEditorAction(action)
            }
        }
    }

    fun sendCombinationKeyEvents(keyEventCode: Int, alt: Boolean = false, ctrl: Boolean = false, shift: Boolean = false) {
        var metaState = 0
        if (alt) metaState = KeyEvent.META_ALT_ON or KeyEvent.META_ALT_LEFT_ON
        if (ctrl) metaState = metaState or KeyEvent.META_CTRL_ON or KeyEvent.META_CTRL_LEFT_ON
        if (shift) metaState = metaState or KeyEvent.META_SHIFT_ON or KeyEvent.META_SHIFT_LEFT_ON
        val eventTime = SystemClock.uptimeMillis()
        if (alt) sendDownKeyEvent(eventTime, KeyEvent.KEYCODE_ALT_LEFT)
        if (ctrl) sendDownKeyEvent(eventTime, KeyEvent.KEYCODE_CTRL_LEFT)
        if (shift) sendDownKeyEvent(eventTime, KeyEvent.KEYCODE_SHIFT_LEFT)
        sendDownKeyEvent(eventTime, keyEventCode, metaState)
        sendUpKeyEvent(eventTime, keyEventCode, metaState)
        if (shift) sendUpKeyEvent(eventTime, KeyEvent.KEYCODE_SHIFT_LEFT)
        if (ctrl) sendUpKeyEvent(eventTime, KeyEvent.KEYCODE_CTRL_LEFT)
        if (alt) sendUpKeyEvent(eventTime, KeyEvent.KEYCODE_ALT_LEFT)
    }

    fun sendDownKeyEvent(eventTime: Long, keyEventCode: Int, metaState: Int = 0) {
        currentInputConnection?.sendKeyEvent(
            KeyEvent(eventTime, eventTime, KeyEvent.ACTION_DOWN, keyEventCode, 0, metaState,
                KeyCharacterMap.VIRTUAL_KEYBOARD, keyEventCode, KeyEvent.FLAG_SOFT_KEYBOARD or KeyEvent.FLAG_KEEP_TOUCH_MODE)
        )
    }

    fun sendUpKeyEvent(eventTime: Long, keyEventCode: Int, metaState: Int = 0) {
        currentInputConnection.sendKeyEvent(
            KeyEvent(eventTime, SystemClock.uptimeMillis(), KeyEvent.ACTION_UP, keyEventCode, 0, metaState,
                KeyCharacterMap.VIRTUAL_KEYBOARD, keyEventCode, KeyEvent.FLAG_SOFT_KEYBOARD or KeyEvent.FLAG_KEEP_TOUCH_MODE)
        )
    }

    /**
     * 向输入框提交预选词
     */
    fun setComposingText(text: CharSequence) {
        currentInputConnection.setComposingText(text, 1)
    }


    /**
     * 结束提交预选词
     */
    fun finishComposingText() {
        currentInputConnection.finishComposingText()
    }

    /**
     * 发送字符串给编辑框
     */
    /** 智能标点（E5）：中文模式下单字符英文标点自动转中文标点 */
    fun commitText(text: String) {
        val out = if (InputModeSwitcher.isChinese && text.length == 1) when (text) {
            "," -> "，"
            "." -> "。"
            "!" -> "！"
            "?" -> "？"
            ";" -> "；"
            ":" -> "："
            "(" -> "（"
            ")" -> "）"
            "[" -> "【"
            "]" -> "】"
            "<" -> "《"
            ">" -> "》"
            else -> text
        } else text
        currentInputConnection.commitText(StringUtils.converted2FlowerTypeface(out), 1)
    }

    /**
     * 发送字符串给编辑框
     */
    fun commitText(text: String, newCursorPosition: Int) {
        currentInputConnection.commitText(StringUtils.converted2FlowerTypeface(text), newCursorPosition)
    }

    /**
     * 向输入框直接提交非文本内容（图片/文件）。
     * 使用 InputConnection.commitContent() 将 FileProvider URI 直接插入目标应用。
     * 返回 true 表示目标应用已接收；false 表示不支持，调用方应回退到写入系统剪贴板。
     *
     * 关键点：目标应用（QQ/微信等）的 InputConnection 判断是否愿意接收时，
     * 会拿 EditorInfo.contentMimeTypes 里声明的类型逐个调 ClipDescription.hasMimeType(声明类型)，
     * 若声明的是通配符 image 类型而描述里只有具体类型，会匹配失败。
     * 因此 ClipDescription 必须同时携带具体类型、通配符、应用声明类型与全匹配类型。
     *
     * commitContent 签名随 API 变化（Android 15+ 增加 Bundle 参数），用反射调用以兼容各版本；
     * 先以 ONLY_IF_HANDLED(2) 精确尝试，失败再以 0 强制尝试一次。
     */
    fun commitContent(uri: Uri, mimeType: String, label: String? = null): Boolean {
        val ic = currentInputConnection ?: return false
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.N_MR1) return false
        // 目标应用声明的可接收内容类型
        val declared = currentInputEditorInfo?.contentMimeTypes?.toList() ?: emptyList()
        // 候选 mime：具体类型 + 通配符 + 应用声明类型 + 全匹配
        val mimes = LinkedHashSet<String>()
        if (mimeType.isNotBlank()) mimes.add(mimeType)
        mimes.addAll(declared)
        when {
            mimeType.startsWith("image/") -> {
                mimes.add("image/*")
                mimes.add("application/octet-stream")
            }
            mimeType.startsWith("audio/") -> mimes.add("audio/*")
            mimeType.startsWith("video/") -> mimes.add("video/*")
            else -> mimes.add("application/octet-stream")
        }
        mimes.add("*/*")
        // label 清理
        val safeLabel = (label ?: "")
            .replace('\n', ' ')
            .replace('\r', ' ')
            .take(200)
            .ifBlank { "dada_content" }
        return try {
            val description = ClipDescription(safeLabel, mimes.toTypedArray())
            val info = InputContentInfo(uri, description)
            // 反射取两种签名的 commitContent（3 参数支持 Android 15+，2 参数兼容旧版）
            val m3 = try {
                InputConnection::class.java.getMethod(
                    "commitContent", InputContentInfo::class.java,
                    Int::class.javaPrimitiveType, Bundle::class.java
                )
            } catch (_: NoSuchMethodException) {
                null
            }
            val m2 = if (m3 != null) null else try {
                InputConnection::class.java.getMethod(
                    "commitContent", InputContentInfo::class.java,
                    Int::class.javaPrimitiveType
                )
            } catch (_: NoSuchMethodException) {
                null
            }
            val method = m3 ?: m2 ?: return false
            for (flag in intArrayOf(2, 0)) {
                val ok = try {
                    info.requestPermission()
                    val r = if (m3 != null) {
                        method.invoke(ic, info, flag, null)
                    } else {
                        method.invoke(ic, info, flag)
                    }
                    r as? Boolean ?: false
                } catch (_: Throwable) {
                    false
                }
                if (ok) {
                    android.util.Log.d("IME_DEBUG", "commitContent OK flag=$flag declared=$declared mimes=$mimes label=$safeLabel uri=$uri")
                    return true
                }
            }
            info.releasePermission()
            android.util.Log.d("IME_DEBUG", "commitContent REJECTED declared=$declared mimes=$mimes label=$safeLabel uri=$uri")
            false
        } catch (_: Throwable) {
            android.util.Log.d("IME_DEBUG", "commitContent EXCEPTION declared=$declared mimes=$mimes uri=$uri")
            false
        }
    }

    fun getTextBeforeCursor(length:Int) : String {
        return currentInputConnection.getTextBeforeCursor(length, 0).toString()
    }

    /** 读取输入框全文（三空格翻译用）。InputConnection 无 getEditableText，
     *  用光标前后文本拼接；若内容过长后端有 4000 字符上限，超限则保留原文。 */
    fun getFullText(): String {
        val ic = currentInputConnection ?: return ""
        val before = ic.getTextBeforeCursor(Int.MAX_VALUE, 0)?.toString() ?: ""
        val after = ic.getTextAfterCursor(Int.MAX_VALUE, 0)?.toString() ?: ""
        return before + after
    }

    /** 用新文本替换输入框全文（翻译结果上屏）。 */
    fun replaceAllText(text: String) {
        val ic = currentInputConnection ?: return
        val beforeLen = ic.getTextBeforeCursor(Int.MAX_VALUE, 0)?.length ?: 0
        val afterLen = ic.getTextAfterCursor(Int.MAX_VALUE, 0)?.length ?: 0
        ic.beginBatchEdit()
        try {
            ic.setSelection(0, beforeLen + afterLen)
            ic.commitText(StringUtils.converted2FlowerTypeface(text), text.length)
        } finally {
            ic.endBatchEdit()
        }
    }

    /**
     * 三空格翻译上屏（主线程调用）：长度已在后台线程量好，不再回查 getTextBeforeCursor
     * （WebView/Chromium 的同步回查会阻塞主线程 ~2s）。直接批量删全文再插入译文。
     */
    fun replaceAllTextRange(text: String, beforeLen: Int, afterLen: Int, expected: Any? = null) {
        val ic = currentInputConnection ?: return
        if (expected != null && ic !== expected) return
        try {
            ic.beginBatchEdit()
            if (beforeLen > 0) ic.deleteSurroundingText(beforeLen, 0)
            if (afterLen > 0) ic.deleteSurroundingText(0, afterLen)
            ic.commitText(StringUtils.converted2FlowerTypeface(text), 1)
        } catch (_: Throwable) {
        } finally {
            runCatching { ic.endBatchEdit() }
        }
    }

    fun commitTextEditMenu(id:Int) {
        currentInputConnection.performContextMenuAction(id)
    }

    fun performEditorAction(editorAction:Int) {
        currentInputConnection.performEditorAction(editorAction)
    }

    fun deleteSurroundingText(length:Int) {
        currentInputConnection?.deleteSurroundingText(length, 0)
    }

    /**
     * 一次性清空光标前文本：直接批量 deleteSurroundingText，绝不先同步 getTextBeforeCursor
     * （WebView/Chromium 的 InputConnection 同步回查会阻塞主线程约 2 秒，正是“上滑清空卡顿”的根因）。
     */
    fun clearTextBeforeCursor(maxLength: Int = 1000): String {
        val ic = currentInputConnection ?: return ""
        try {
            ic.beginBatchEdit()
            ic.deleteSurroundingText(maxLength, 0)
        } catch (_: Throwable) {
        } finally {
            try { ic.endBatchEdit() } catch (_: Throwable) {}
        }
        return ""
    }

    fun setSelection(start: Int, end: Int) {
        currentInputConnection.setSelection(start, end)
    }

    fun handleHardwareKeyboard(newConfig: Configuration? = null) {
        val hardwareKeyboard = if (getInstance().keyboardSetting.showVirtualKeyboardOnPhysicalKeyboard.getValue()) false
            else if (newConfig != null) (newConfig.keyboard != Configuration.KEYBOARD_NOKEYS)
            else resources.configuration.keyboard != Configuration.KEYBOARD_NOKEYS
        isSoftKeyboard = !hardwareKeyboard
        isHardwareKeyboard = hardwareKeyboard
        setCandidatesViewShown(isHardwareKeyboard)
        currentInputConnection.requestCursorUpdates(if(isHardwareKeyboard)InputConnection.CURSOR_UPDATE_MONITOR else 0)
    }

}
