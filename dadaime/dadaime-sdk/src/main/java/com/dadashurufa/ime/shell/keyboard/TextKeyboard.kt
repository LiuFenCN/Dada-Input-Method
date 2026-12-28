package com.dadashurufa.ime.shell.keyboard

import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Paint.FontMetricsInt
import android.graphics.Path
import android.graphics.PorterDuff
import android.graphics.Rect
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.text.TextUtils
import android.view.KeyEvent
import android.view.animation.LinearInterpolator
import kotlin.math.abs
import kotlin.math.sin
import com.dadashurufa.ime.shell.data.theme.Theme
import com.dadashurufa.ime.shell.data.theme.ThemeManager.activeTheme
import com.dadashurufa.ime.shell.data.theme.ThemeManager.prefs
import com.dadashurufa.ime.shell.entity.keyboard.SoftKey
import com.dadashurufa.ime.shell.entity.keyboard.SoftKeyToggle
import com.dadashurufa.ime.shell.entity.keyboard.SoftKeyboard
import com.dadashurufa.ime.shell.manager.InputModeSwitcher
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.service.DecodingInfo
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton.Companion.instance
import kotlin.math.max
import kotlin.math.min
import androidx.core.graphics.createBitmap
import androidx.core.graphics.withSave

/**
 * 软件键盘视图（Apple iOS 风格键帽 + 脏区域局部重绘）
 */
open class TextKeyboard(context: Context?) : BaseKeyboardView(context){
    private var mKeyboardChanged = false
    private var mBuffer: Bitmap? = null
    private var mCanvas: Canvas? = null
    private var mNormalKeyTextSize = 0
    private var mNormalKeyTextSizeSmall = 0
    private val mPaint: Paint = Paint()
    private val mFmi: FontMetricsInt
    private var isKeyBorder = false
    protected lateinit var mActiveTheme: Theme
    private var keyRadius = 0
    private var keyboardFontBold = false
    private var keyboardSymbol = false
    private var keyboardMnemonic = false
    private val mKeyBg: GradientDrawable = GradientDrawable()
    private val mKeyTypeface: Typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
    private var mDensity = 1f
    private var mVoiceAnimator: ValueAnimator? = null
    private var mVoicePhase = 0f
    private val mVoicePaint: Paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        isDither = false
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }

    init {
        mPaint.isAntiAlias = true
        mPaint.isDither = false
        mFmi = mPaint.fontMetricsInt
        mActiveTheme = activeTheme
        keyboardFontBold = prefs.keyboardFontBold.getValue()
        keyboardSymbol = prefs.keyboardSymbol.getValue()
        keyboardMnemonic = AppPrefs.getInstance().keyboardSetting.keyboardMnemonic.getValue()
        mDensity = context?.resources?.displayMetrics?.density ?: 1f
        mKeyBg.shape = GradientDrawable.RECTANGLE
    }

    private fun dp(v: Float): Float = v * mDensity
    private fun dp(v: Int): Int = (v * mDensity).toInt()

    override fun setSoftKeyboard(softSkb: SoftKeyboard) {
        super.setSoftKeyboard(softSkb)
        isKeyBorder = prefs.keyBorder.getValue()
        keyRadius = prefs.keyRadius.getValue()
        mActiveTheme = activeTheme
        mPaint.color = mActiveTheme.keyTextColor
        keyboardFontBold = prefs.keyboardFontBold.getValue()
        keyboardSymbol = prefs.keyboardSymbol.getValue()
        keyboardMnemonic = AppPrefs.getInstance().keyboardSetting.keyboardMnemonic.getValue()
        requestLayout()
        invalidateFull()
    }

    fun updateStates() {
        var softKey = mSoftKeyboard?.getKeyByCode(KeyEvent.KEYCODE_ENTER) as? SoftKeyToggle
        softKey?.enableToggleState( if(mService!!.isAddPhrases)4 else InputModeSwitcher.mToggleStates.imeAction)
        softKey = mSoftKeyboard?.getKeyByCode(KeyEvent.KEYCODE_SHIFT_LEFT) as? SoftKeyToggle
        val isEnglishCell = AppPrefs.getInstance().input.abcSearchEnglishCell.getValue()
        softKey?.enableToggleState(InputModeSwitcher.mToggleStates.modifiers + if(isEnglishCell) 3 else 0)
        mKeyboardChanged = true
        invalidateFull()
    }

    open fun setTheme(theme: Theme) {
        isKeyBorder = prefs.keyBorder.getValue()
        keyRadius = prefs.keyRadius.getValue()
        mActiveTheme = theme
        mPaint.color = mActiveTheme.keyTextColor
        keyboardFontBold = prefs.keyboardFontBold.getValue()
        keyboardSymbol = prefs.keyboardSymbol.getValue()
        keyboardMnemonic = AppPrefs.getInstance().keyboardSetting.keyboardMnemonic.getValue()
        invalidateFull()
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        if (VoiceKeyState.isActive) onVoiceStateChanged()
    }

    /** 由 InputView 在语音状态变化时调用：启动/停止空格键声纹动画并重绘该键。 */
    fun onVoiceStateChanged() {
        when (VoiceKeyState.mode) {
            VoiceKeyState.Mode.PREPARING,
            VoiceKeyState.Mode.LISTENING,
            VoiceKeyState.Mode.PROCESSING -> startVoiceAnimator()
            else -> stopVoiceAnimator()
        }
        invalidateVoiceKey()
    }

    private fun startVoiceAnimator() {
        if (mVoiceAnimator?.isStarted == true) return
        mVoiceAnimator = ValueAnimator.ofFloat(0f, 1f).apply {
            duration = 900L
            repeatCount = ValueAnimator.INFINITE
            interpolator = LinearInterpolator()
            addUpdateListener {
                mVoicePhase = it.animatedValue as Float
                invalidateVoiceKey()
            }
            start()
        }
    }

    private fun stopVoiceAnimator() {
        mVoiceAnimator?.cancel()
        mVoiceAnimator = null
    }

    private fun invalidateVoiceKey() {
        val key = mSoftKeyboard?.getKeyByCode(KeyEvent.KEYCODE_SPACE) ?: return
        invalidateKeyRegion(key)
    }

    private fun invalidateFull() {
        mDrawPending = true
        mFullRedraw = true
        mDirtyRect.setEmpty()
        invalidate()
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        var measuredWidth = 0
        var measuredHeight = 0
        if (null != mSoftKeyboard) {
            measuredWidth = if (instance.isSplitKeyboardActive) instance.inputAreaWidth else instance.skbWidth
            measuredWidth += paddingLeft + paddingRight
            measuredHeight = instance.skbHeight + paddingTop + paddingBottom
        }
        setMeasuredDimension(measuredWidth, measuredHeight)
    }

    public override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        mBuffer = null
        mFullRedraw = true
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        if (mSoftKeyboard == null) return
        if (mBuffer == null || mKeyboardChanged || mFullRedraw) {
            onBufferDraw()
        } else if (mDrawPending) {
            onBufferDraw()
        }
        mBuffer?.let { canvas.drawBitmap(it, 0f, 0f, null) }
    }

    override fun onBufferDraw() {
        if (mSoftKeyboard == null) return
        if (mBuffer == null || mBuffer!!.width != width || mBuffer!!.height != height) {
            val w = max(1, width)
            val h = max(1, height)
            mBuffer = createBitmap(w, h)
            mCanvas = Canvas(mBuffer!!)
            mFullRedraw = true
        }
        val canvas = mCanvas ?: return
        val full = mKeyboardChanged || mFullRedraw || mDirtyRect.isEmpty()
        val clip = if (full) Rect(0, 0, width, height) else Rect(mDirtyRect)
        val env = instance
        mNormalKeyTextSize = env.keyTextSize
        mNormalKeyTextSizeSmall = env.keyTextSmallSize
        val keyXMargin = mSoftKeyboard!!.keyXMargin
        val keyYMargin = mSoftKeyboard!!.keyYMargin
        val canvasColor = DadaKeyboardSkin.canvas(mActiveTheme)
        canvas.withSave {
            clipRect(clip)
            drawColor(0x00000000, PorterDuff.Mode.CLEAR)
            drawColor(canvasColor)
            val rows = mSoftKeyboard!!.mKeyRows
            rows.forEachIndexed { rowIndex, softKeys ->
                val isBottomRow = rowIndex == rows.lastIndex
                for (softKey in softKeys) {
                    if (!full) {
                        val kb = Rect(
                            softKey.mLeft - dp(4), softKey.mTop - dp(4),
                            softKey.mRight + dp(4), softKey.mBottom + dp(6)
                        )
                        if (!Rect.intersects(clip, kb)) continue
                    }
                    drawSoftKey(this, softKey, keyXMargin, keyYMargin.toInt(), isBottomRow)
                }
            }
        }
        mKeyboardChanged = false
        mFullRedraw = false
        mDrawPending = false
        mDirtyRect.setEmpty()
    }

    /**
     * 空格键上的语音输入状态动效：聆听时随实时音量跳动的声纹，准备/识别时三点脉冲，
     * 失败显示“语音失败 · 点按重试”，完成短暂显示对勾。全部使用主题强调色，深浅色自适应。
     */
    private fun drawVoiceInlineKey(
        canvas: Canvas,
        left: Float, top: Float, right: Float, bottom: Float,
        mode: VoiceKeyState.Mode
    ) {
        val w = right - left
        val h = bottom - top
        val cx = (left + right) / 2f
        val cy = (top + bottom) / 2f
        val p = mVoicePaint
        p.style = Paint.Style.FILL
        val accentText = mActiveTheme.accentKeyTextColor
        val twoPi = (Math.PI * 2.0).toFloat()
        when (mode) {
            VoiceKeyState.Mode.LISTENING -> {
                p.color = accentText
                val count = when {
                    w >= dp(280f) -> 13
                    w >= dp(200f) -> 11
                    w >= dp(110f) -> 9
                    else -> 7
                }
                val barW = (w * 0.016f).coerceIn(dp(2.2f), dp(3.4f))
                val gap = barW * 1.05f
                val total = count * barW + (count - 1) * gap
                val maxH = (h * 0.54f).coerceIn(dp(14f), dp(26f))
                val minH = barW
                val amplitude = 0.30f + VoiceKeyState.rmsLevel * 0.70f
                val centerIndex = (count - 1) / 2f
                for (i in 0 until count) {
                    val dist = abs(i - centerIndex) / centerIndex.coerceAtLeast(1f)
                    val envelope = 1f - 0.48f * dist * dist
                    val waveA = sin(mVoicePhase * twoPi + i * 0.86f)
                    val waveB = sin(mVoicePhase * twoPi * 0.5f - i * 0.54f + 1.1f)
                    val breathe = 0.62f + 0.38f * waveA * waveB
                    val level = ((0.26f + 0.74f * amplitude) * envelope * breathe).coerceIn(0f, 1f)
                    val bh = minH + (maxH - minH) * level
                    val x = cx - total / 2f + i * (barW + gap)
                    canvas.drawRoundRect(x, cy - bh / 2f, x + barW, cy + bh / 2f, barW / 2f, barW / 2f, p)
                }
            }
            VoiceKeyState.Mode.PREPARING, VoiceKeyState.Mode.PROCESSING -> {
                val spacing = dp(17f)
                val baseR = dp(4.0f)
                for (i in 0..2) {
                    val phase = (mVoicePhase + i * 0.20f) % 1f
                    val pulse = ((sin(phase * twoPi - Math.PI.toFloat() / 2f) + 1f) / 2f).coerceIn(0f, 1f)
                    val r = baseR * (0.62f + 0.55f * pulse)
                    p.color = DadaKeyboardSkin.withAlpha(accentText, (255 * (0.38f + 0.62f * pulse)).toInt())
                    canvas.drawCircle(cx + (i - 1) * spacing, cy, r, p)
                }
            }
            VoiceKeyState.Mode.ERROR -> {
                p.color = mActiveTheme.keyTextColor
                p.textAlign = Paint.Align.CENTER
                p.typeface = Typeface.DEFAULT
                p.textSize = mNormalKeyTextSize.toFloat() * 0.84f
                val label = "语音失败 · 点按重试"
                val maxW = (w - dp(18f)).coerceAtLeast(dp(20f))
                val tw = p.measureText(label)
                if (tw > maxW && tw > 0f) {
                    p.textSize = (p.textSize * maxW / tw).coerceAtLeast(dp(9f))
                }
                val fm = p.fontMetrics
                canvas.drawText(label, cx, cy - (fm.ascent + fm.descent) / 2f, p)
            }
            VoiceKeyState.Mode.SUCCESS -> {
                p.color = accentText
                p.style = Paint.Style.STROKE
                p.strokeWidth = dp(3.2f)
                val s = min(w, h) * 0.16f
                val path = Path().apply {
                    moveTo(cx - s * 0.95f, cy + s * 0.02f)
                    lineTo(cx - s * 0.25f, cy + s * 0.68f)
                    lineTo(cx + s * 1.05f, cy - s * 0.62f)
                }
                canvas.drawPath(path, p)
                p.style = Paint.Style.FILL
            }
            VoiceKeyState.Mode.HIDDEN -> Unit
        }
    }

    private fun isAccentKey(code: Int): Boolean =
        code == KeyEvent.KEYCODE_ENTER || code == KeyEvent.KEYCODE_SEARCH ||
                code == InputModeSwitcher.USER_KEYCODE_RETURN

    /** iOS：空格与字母键同为白键；Shift/删除/符号/中英等才使用灰色功能键。 */
    private fun isFunctionKey(code: Int): Boolean =
        code == KeyEvent.KEYCODE_DEL ||
                code == KeyEvent.KEYCODE_SHIFT_LEFT || code == KeyEvent.KEYCODE_SHIFT_RIGHT ||
                code == KeyEvent.KEYCODE_APOSTROPHE || // 分词
                code == KeyEvent.KEYCODE_CLEAR || // 重输
                code == KeyEvent.KEYCODE_AT || // @ 与左侧功能列同色
                code == InputModeSwitcher.USER_KEYCODE_CURSOR_DIRECTION ||
                (code < 0 && !isAccentKey(code)) ||
                code in KeyEvent.KEYCODE_DPAD_UP..KeyEvent.KEYCODE_DPAD_RIGHT

    private fun drawSoftKey(canvas: Canvas, softKey: SoftKey, keyXMargin: Int, keyYMargin: Int, isBottomRow: Boolean) {
        val left = softKey.mLeft + keyXMargin
        val top = softKey.mTop + keyYMargin
        val right = softKey.mRight - keyXMargin
        val bottom = softKey.mBottom - keyYMargin
        if (right - left < dp(6) || bottom - top < dp(6)) return

        val accent = isAccentKey(softKey.code)
        val function = isFunctionKey(softKey.code)
        val voiceMode = if (softKey.code == KeyEvent.KEYCODE_SPACE) VoiceKeyState.mode else VoiceKeyState.Mode.HIDDEN
        val voiceActive = voiceMode != VoiceKeyState.Mode.HIDDEN
        val selectionPressed = mService?.hasSelection == true &&
                softKey.code == InputModeSwitcher.USER_KEYCODE_SELECT_MODE
        val pressed = softKey.pressed || selectionPressed
        // 旧键半径 0..60 映射到 0..10dp，默认 20 → 约 6dp（iOS 小圆角键帽）
        val radius = if (keyRadius > 0) {
            dp(2.6f + keyRadius * 0.17f).coerceAtMost(min(dp(10f), (bottom - top) / 2f))
        } else {
            0f
        }

        // 单层轻投影 + 无描边纯色键帽
        if (!pressed && !accent) {
            val drop = dp(1.2f)
            mKeyBg.setStroke(0, 0)
            mKeyBg.cornerRadius = radius
            mKeyBg.setColor(DadaKeyboardSkin.keyShadow(mActiveTheme))
            mKeyBg.setBounds(left, top + drop.toInt(), right, bottom + drop.toInt())
            mKeyBg.draw(canvas)
        }
        mKeyBg.setStroke(0, 0)
        mKeyBg.cornerRadius = radius
        mKeyBg.setColor(
            when {
                voiceActive && voiceMode == VoiceKeyState.Mode.ERROR -> DadaKeyboardSkin.functionSurface(mActiveTheme)
                voiceActive -> mActiveTheme.accentKeyBackgroundColor
                else -> DadaKeyboardSkin.keyFill(mActiveTheme, function, accent, pressed)
            }
        )
        mKeyBg.setBounds(left, top, right, bottom)
        mKeyBg.draw(canvas)
        if (voiceActive) {
            drawVoiceInlineKey(canvas, left.toFloat(), top.toFloat(), right.toFloat(), bottom.toFloat(), voiceMode)
            return
        }

        var keyLabel = if (InputModeSwitcher.isLower && InputModeSwitcher.isEnglish) {
            softKey.keyLabel.lowercase()
        } else {
            softKey.keyLabel
        }
        val keyLabelSmall = softKey.getmKeyLabelSmall()
        val keyMnemonic = softKey.keyMnemonic
        var keyIcon = softKey.keyIcon
        if (softKey.code == KeyEvent.KEYCODE_SHIFT_LEFT && InputModeSwitcher.isChinese && !DecodingInfo.isEngineFinish) {
            keyLabel = "分词"
            keyIcon = null
        }
        val isLangKey = softKey.code == InputModeSwitcher.USER_KEYCODE_LANG
        if (isLangKey) {
            // 中英切换键不再使用过小的矢量图标，改由下方按底行统一字号绘制「中/En」，
            // 让「中」与符号/123/空格/搜索保持同一视觉大小，并共享同一垂直居中基线。
            keyIcon = null
            keyLabel = "中"
        }

        val textColor = when {
            accent -> mActiveTheme.accentKeyTextColor
            function -> DadaKeyboardSkin.withAlpha(mActiveTheme.keyTextColor, 0xE6)
            else -> mActiveTheme.keyTextColor
        }
        val mutedColor = if (accent) DadaKeyboardSkin.withAlpha(mActiveTheme.accentKeyTextColor, 0x99) else DadaKeyboardSkin.mutedText(mActiveTheme)

        if (keyboardSymbol && !TextUtils.isEmpty(keyLabelSmall)) {
            mPaint.color = mutedColor
            mPaint.typeface = Typeface.DEFAULT
            mPaint.textSize = mNormalKeyTextSizeSmall.toFloat() * 0.90f
            val fm = mPaint.fontMetrics
            val x = right - dp(7f) - mPaint.measureText(keyLabelSmall)
            val y = top + dp(6f) - fm.ascent
            canvas.drawText(keyLabelSmall, x, y, mPaint)
        }

        // Cache mnemonic lines before drawing (9-key double pinyin hints may be multi-line)
        val mnemonicLines = if (keyboardMnemonic && !TextUtils.isEmpty(keyMnemonic)) {
            keyMnemonic.split('\n').filter { it.isNotEmpty() }
        } else emptyList()

        if (keyIcon != null) {
            val iconMax = min((right - left) * 0.42f, (bottom - top) * 0.44f).coerceAtLeast(dp(18f))
            val iw = keyIcon.intrinsicWidth.coerceAtLeast(1)
            val ih = keyIcon.intrinsicHeight.coerceAtLeast(1)
            val scale = min(iconMax / iw, iconMax / ih).coerceAtMost(1.8f)
            val w = (iw * scale).toInt().coerceAtLeast(1)
            val h = (ih * scale).toInt().coerceAtLeast(1)
            val cx = (left + right) / 2
            val cy = (top + bottom) / 2
            if (softKey.code == InputModeSwitcher.USER_KEYCODE_EMOJI) {
                keyIcon.setTintList(null)
            } else {
                keyIcon.setTint(textColor)
            }
            keyIcon.setBounds(cx - w / 2, cy - h / 2, cx + w / 2, cy + h / 2)
            keyIcon.draw(canvas)
        } else if (!TextUtils.isEmpty(keyLabel)) {
            mPaint.color = textColor
            mPaint.typeface = if (keyboardFontBold) Typeface.DEFAULT_BOLD else mKeyTypeface
            val scale = when {
                // 光学补偿：@ 字形窄圆、数字墨高天然偏矮，纯按同字号渲染会显得比字母小一截。
                keyLabel == "@" -> 1.09f
                keyLabel == "123" -> 1.02f
                // 最下一排（符号/123/空格/中英/回车等）统一字号，避免单字键大、多字键小看起来参差
                isBottomRow -> 0.84f
                // 汉字多字标签（分词/重输等）按底排汉字同比例缩放，避免比符号/空格大 20%
                function && keyLabel.length > 1 -> 0.84f
                else -> 1f
            }
            mPaint.textSize = mNormalKeyTextSize.toFloat() * scale
            val fm = mPaint.fontMetrics
            val cx = (left + right) / 2f
            // 主标签统一按字体度量垂直居中；右下角小字/角标不再把主标签整体往下推，
            // 否则空格等键会比同排其他键低半截（用户反馈“空格靠下”）。
            val cy = (top + bottom) / 2f
            // 多行双拼提示时把主标签略上移，避免与底部两行韵母提示重叠
            val labelShift = if (mnemonicLines.size > 1) mNormalKeyTextSizeSmall * 0.42f else 0f
            if (isLangKey) {
                val primary = if (InputModeSwitcher.isChinese) "中" else "En"
                val suffix = if (InputModeSwitcher.isChinese) "/En" else "/中"
                mPaint.textSize = mNormalKeyTextSize.toFloat() * scale
                val primaryW = mPaint.measureText(primary)
                val fmPrimary = mPaint.fontMetrics
                val suffixSize = mNormalKeyTextSize.toFloat() * scale * 0.72f
                mPaint.textSize = suffixSize
                val suffixW = mPaint.measureText(suffix)
                val total = primaryW + suffixW
                var x = cx - total / 2f
                mPaint.textSize = mNormalKeyTextSize.toFloat() * scale
                val primaryY = cy - labelShift - (fmPrimary.ascent + fmPrimary.descent) / 2f
                canvas.drawText(primary, x, primaryY, mPaint)
                x += primaryW
                mPaint.textSize = suffixSize
                val fmSuffix = mPaint.fontMetrics
                val suffixY = cy - labelShift - (fmSuffix.ascent + fmSuffix.descent) / 2f
                canvas.drawText(suffix, x, suffixY, mPaint)
            } else {
                val x = cx - mPaint.measureText(keyLabel) / 2f
                val y = cy - labelShift - (fm.ascent + fm.descent) / 2f
                canvas.drawText(keyLabel, x, y, mPaint)
            }
        }

        if (mnemonicLines.isNotEmpty()) {
            mPaint.color = mutedColor
            mPaint.typeface = Typeface.DEFAULT
            val baseSize = mNormalKeyTextSizeSmall.toFloat() * if (mnemonicLines.size > 1) 0.66f else 0.70f
            val lineStep = baseSize * 1.10f
            val cx = (left + right) / 2f
            val maxWidth = (right - left) - dp(8f)
            var baseline = bottom - dp(5f)
            for (i in mnemonicLines.indices.reversed()) {
                val line = mnemonicLines[i]
                mPaint.textSize = baseSize
                val lineWidth = mPaint.measureText(line)
                if (lineWidth > maxWidth && lineWidth > 0f) {
                    mPaint.textSize = (baseSize * maxWidth / lineWidth)
                        .coerceAtLeast(mNormalKeyTextSizeSmall * 0.34f)
                }
                val fm = mPaint.fontMetrics
                val x = cx - mPaint.measureText(line) / 2f
                val y = baseline - fm.descent
                canvas.drawText(line, x, y, mPaint)
                baseline -= lineStep
            }
        }
    }

    override fun onDetachedFromWindow() {
        stopVoiceAnimator()
        super.onDetachedFromWindow()
        closing()
    }

    override fun closing() {
        super.closing()
        mBuffer = null
        mCanvas = null
    }
}

