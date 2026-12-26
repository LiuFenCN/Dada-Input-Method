package com.dadashurufa.ime.shell.keyboard

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Paint.FontMetricsInt
import android.graphics.PorterDuff
import android.graphics.Rect
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.text.TextUtils
import android.view.KeyEvent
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
 * 软件盘视图
 */
open class TextKeyboard(context: Context?) : BaseKeyboardView(context){
    private var mKeyboardChanged = false
    private var mBuffer: Bitmap? = null
    private var mCanvas: Canvas? = null
    private var mNormalKeyTextSize = 0   //正常按键的文本大小
    private var mNormalKeyTextSizeSmall = 0  //正常按键的文本大小(小值)
    private val mPaint: Paint = Paint()   //绘制按键的画笔
    private val mFmi: FontMetricsInt
    private var isKeyBorder = false // 启用按键边框
    protected lateinit var mActiveTheme: Theme
    private var keyRadius = 0
    private var keyboardFontBold = false
    private var keyboardSymbol = false
    private var keyboardMnemonic = false
    protected var mDirtyRect = Rect()
    private val mKeyBg: GradientDrawable = GradientDrawable()
    private var mDensity = 1f

    /**
     * 构造方法
     */
    init {
        mPaint.isAntiAlias = true
        mFmi = mPaint.fontMetricsInt
        keyboardFontBold = prefs.keyboardFontBold.getValue()
        keyboardSymbol = prefs.keyboardSymbol.getValue()
        keyboardMnemonic = AppPrefs.getInstance().keyboardSetting.keyboardMnemonic.getValue()
        mDensity = context?.resources?.displayMetrics?.density ?: 1f
        mKeyBg.shape = GradientDrawable.RECTANGLE
    }

    private fun dp(v: Float): Float = v * mDensity
    private fun dp(v: Int): Int = (v * mDensity).toInt()

    /**
     * 设置键盘实体
     *
     * @param softSkb 键盘
     */
    override fun setSoftKeyboard(softSkb: SoftKeyboard) {
        super.setSoftKeyboard(softSkb)
        isKeyBorder = prefs.keyBorder.getValue()
        keyRadius = prefs.keyRadius.getValue()
        mActiveTheme = activeTheme
        mPaint.color = mActiveTheme.keyTextColor
        mKeyboardChanged = true
        invalidateView()
    }

    /**
     * 刷新按键状态
     */
    fun updateStates() {
        var softKey = mSoftKeyboard?.getKeyByCode(KeyEvent.KEYCODE_ENTER) as? SoftKeyToggle
        softKey?.enableToggleState( if(mService!!.isAddPhrases)4 else InputModeSwitcher.mToggleStates.imeAction)
        softKey = mSoftKeyboard?.getKeyByCode(KeyEvent.KEYCODE_SHIFT_LEFT) as? SoftKeyToggle
        val isEnglishCell = AppPrefs.getInstance().input.abcSearchEnglishCell.getValue()
        softKey?.enableToggleState(InputModeSwitcher.mToggleStates.modifiers + if(isEnglishCell) 3 else 0)
        invalidateView()
    }

    /**
     * 重置主题
     */
    open fun setTheme(theme: Theme) {
        isKeyBorder = prefs.keyBorder.getValue()
        keyRadius = prefs.keyRadius.getValue()
        mActiveTheme = theme
        mPaint.color = mActiveTheme.keyTextColor
        invalidateView()
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        var measuredWidth = 0
        var measuredHeight = 0
        if (null != mSoftKeyboard) {
            measuredWidth = instance.skbWidth +  paddingLeft + paddingRight
            measuredHeight = instance.skbHeight + paddingTop + paddingBottom
        }
        setMeasuredDimension(measuredWidth, measuredHeight)
    }

    private fun invalidateView() {
        requestLayout()
        invalidateKey()
    }

    public override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        mBuffer = null
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        mDirtyRect.union(0, 0, width, height)
        if (mDrawPending || mBuffer == null || mKeyboardChanged) {
            onBufferDraw()
        }
        canvas.drawBitmap(mBuffer!!, 0f, 0f, null)
    }

    override fun onBufferDraw() {
        if (mBuffer == null || mKeyboardChanged) {
            if (mBuffer == null || mBuffer!!.width != width || mBuffer!!.height != height) {
                val width = max(1.0, width.toDouble()).toInt()
                val height = max(1.0, height.toDouble()).toInt()
                mBuffer = createBitmap(width, height)
                mCanvas = Canvas(mBuffer!!)
            }
            invalidateKey()
            mKeyboardChanged = false
        }
        if (mSoftKeyboard == null) return
        mCanvas!!.withSave {
            val canvas = mCanvas
            canvas?.clipRect(mDirtyRect)
            canvas?.drawColor(0x00000000, PorterDuff.Mode.CLEAR)
            canvas?.drawColor(DadaKeyboardSkin.canvas(mActiveTheme))
            val env = instance
            mNormalKeyTextSize = env.keyTextSize
            mNormalKeyTextSizeSmall = env.keyTextSmallSize
            val keyXMargin = mSoftKeyboard!!.keyXMargin
            val keyYMargin = mSoftKeyboard!!.keyYMargin
            // 跳过最底下系统导航手势条所在的死区，让键盘卡片更贴着屏幕底部
            for (softKeys in mSoftKeyboard!!.mKeyRows) {
                for (softKey in softKeys) {
                    canvas?.let { drawSoftKey(it, softKey, keyXMargin, keyYMargin.toInt()) }
                }
            }
            mCanvas!!
        }
        mDrawPending = false
        mDirtyRect.setEmpty()
    }

    /**
     * 在画布上画一个按键
     *
     * @param canvas     画布
     * @param softKey    需绘制的按键
     * @param keyXMargin 按键左右边间距
     * @param keyYMargin 按键上下边间距
     */
    private fun isAccentKey(code: Int): Boolean =
        code == KeyEvent.KEYCODE_ENTER || code == KeyEvent.KEYCODE_SEARCH ||
                code == InputModeSwitcher.USER_KEYCODE_RETURN

    private fun isFunctionKey(code: Int): Boolean =
        code == KeyEvent.KEYCODE_SPACE || code == KeyEvent.KEYCODE_DEL ||
                code == KeyEvent.KEYCODE_SHIFT_LEFT || code == KeyEvent.KEYCODE_SHIFT_RIGHT ||
                code == InputModeSwitcher.USER_KEYCODE_CURSOR_DIRECTION ||
                (code < 0 && !isAccentKey(code)) ||
                code in KeyEvent.KEYCODE_DPAD_UP..KeyEvent.KEYCODE_DPAD_RIGHT

    private fun drawSoftKey(canvas: Canvas, softKey: SoftKey, keyXMargin: Int, keyYMargin: Int) {
        val left = softKey.mLeft + keyXMargin
        val top = softKey.mTop + keyYMargin
        val right = softKey.mRight - keyXMargin
        val bottom = softKey.mBottom - keyYMargin
        if (right - left < dp(6) || bottom - top < dp(6)) return

        val accent = isAccentKey(softKey.code)
        val function = isFunctionKey(softKey.code)
        val selectionPressed = mService?.hasSelection == true &&
                softKey.code == InputModeSwitcher.USER_KEYCODE_SELECT_MODE
        val pressed = softKey.pressed || selectionPressed
        // 系统键盘式圆角：把 0..60 的旧键半径设置映射到 0..16dp，默认 20 → 8dp
        val radius = if (keyRadius > 0) {
            dp(4f + keyRadius * 0.2f).coerceAtMost((bottom - top) / 2f)
        } else {
            0f
        }

        // 哒哒自有按键样式：白色字母键 + 可辨识功能键 + 轻投影与细描边
        mKeyBg.setStroke(0, 0)
        if (!pressed && !accent) {
            val drop = dp(1.6f).toInt()
            mKeyBg.cornerRadius = radius
            mKeyBg.setColor(DadaKeyboardSkin.keyShadow(mActiveTheme))
            mKeyBg.setBounds(left, top + drop, right, bottom + drop)
            mKeyBg.draw(canvas)
        }
        mKeyBg.cornerRadius = radius
        mKeyBg.setColor(DadaKeyboardSkin.keyFill(mActiveTheme, function, accent, pressed))
        mKeyBg.setStroke(dp(1), if (accent) 0x00000000 else DadaKeyboardSkin.keyStroke(mActiveTheme))
        mKeyBg.setBounds(left, top, right, bottom)
        mKeyBg.draw(canvas)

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

        val textColor = when {
            accent -> mActiveTheme.accentKeyTextColor
            function -> DadaKeyboardSkin.withAlpha(mActiveTheme.keyTextColor, 0xDD)
            else -> mActiveTheme.keyTextColor
        }
        val mutedColor = if (accent) DadaKeyboardSkin.withAlpha(mActiveTheme.accentKeyTextColor, 0x99) else DadaKeyboardSkin.mutedText(mActiveTheme)

        // 小标签统一贴右上角（数字/双拼提示），和主标签形成稳定层级
        if (keyboardSymbol && !TextUtils.isEmpty(keyLabelSmall)) {
            mPaint.color = mutedColor
            mPaint.typeface = Typeface.DEFAULT
            mPaint.textSize = mNormalKeyTextSizeSmall.toFloat() * 0.92f
            val fm = mPaint.fontMetrics
            val x = right - dp(8f) - mPaint.measureText(keyLabelSmall)
            val y = top + dp(7f) - fm.ascent
            canvas.drawText(keyLabelSmall, x, y, mPaint)
        }

        if (keyIcon != null) {
            val iconMax = min((right - left) * 0.40f, (bottom - top) * 0.40f).coerceAtLeast(dp(14f))
            val iw = keyIcon.intrinsicWidth.coerceAtLeast(1)
            val ih = keyIcon.intrinsicHeight.coerceAtLeast(1)
            val scale = min(iconMax / iw, iconMax / ih).coerceAtMost(1.6f)
            val w = (iw * scale).toInt().coerceAtLeast(1)
            val h = (ih * scale).toInt().coerceAtLeast(1)
            val cx = (left + right) / 2
            val cy = (top + bottom) / 2
            keyIcon.setTint(textColor)
            keyIcon.setBounds(cx - w / 2, cy - h / 2, cx + w / 2, cy + h / 2)
            keyIcon.draw(canvas)
        } else if (!TextUtils.isEmpty(keyLabel)) {
            mPaint.color = textColor
            mPaint.typeface = if (keyboardFontBold) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
            val scale = if (function && keyLabel.length > 1) 0.82f else 1f
            mPaint.textSize = mNormalKeyTextSize.toFloat() * scale
            val fm = mPaint.fontMetrics
            val hasSmallTop = keyboardSymbol && !TextUtils.isEmpty(keyLabelSmall)
            val cx = (left + right) / 2f
            val cy = (top + bottom) / 2f + if (hasSmallTop) mNormalKeyTextSize * 0.08f else 0f
            val x = cx - mPaint.measureText(keyLabel) / 2f
            val y = cy - (fm.ascent + fm.descent) / 2f
            canvas.drawText(keyLabel, x, y, mPaint)
        }

        if (keyboardMnemonic && !TextUtils.isEmpty(keyMnemonic)) {
            mPaint.color = mutedColor
            mPaint.typeface = Typeface.DEFAULT
            mPaint.textSize = mNormalKeyTextSizeSmall.toFloat() * 0.72f
            val fm = mPaint.fontMetrics
            val cx = (left + right) / 2f
            val x = cx - mPaint.measureText(keyMnemonic) / 2f
            val y = bottom - dp(6f) - fm.descent
            canvas.drawText(keyMnemonic, x, y, mPaint)
        }
    }

    override fun onDetachedFromWindow() {
        super.onDetachedFromWindow()
        closing()
    }

    override fun closing() {
        super.closing()
        mBuffer = null
        mCanvas = null
    }
}
