package com.dadashurufa.ime.shell.view

import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.Typeface
import android.view.MotionEvent
import android.view.View
import android.view.animation.LinearInterpolator
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.keyboard.DadaKeyboardSkin
import kotlin.math.min

/**
 * 键盘内语音输入面板。
 *
 * 长按空格后覆盖候选栏与键盘区域，显示聆听脉冲、实时字幕和状态提示；
 * 点中央麦克风完成并上屏，点左下角取消；失败时可在面板内直接重试。
 * 颜色全部取自宿主键盘主题，深浅色自动适配。
 */
class VoiceInputOverlay(context: Context) : View(context) {

    enum class Mode { HIDDEN, LISTENING, PROCESSING, ERROR, SUCCESS }

    var onStop: (() -> Unit)? = null
    var onCancel: (() -> Unit)? = null
    var onRetry: (() -> Unit)? = null

    private var mode = Mode.HIDDEN
    private var statusText = ""
    private var transcript = ""
    private var rmsLevel = 0f
    private var phase = 0f
    private val density = resources.displayMetrics.density
    private val scaledDensity = resources.configuration.fontScale * density

    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    private val textPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textAlign = Paint.Align.CENTER
    }
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }

    private val animator = ValueAnimator.ofFloat(0f, 1f).apply {
        duration = 1100L
        repeatCount = ValueAnimator.INFINITE
        interpolator = LinearInterpolator()
        addUpdateListener {
            phase = it.animatedValue as Float
            invalidate()
        }
    }

    init {
        setWillNotDraw(false)
        visibility = GONE
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_YES
    }

    fun showListening() {
        mode = Mode.LISTENING
        statusText = "正在聆听…"
        transcript = ""
        rmsLevel = 0f
        contentDescription = "语音输入，正在聆听"
        visibility = VISIBLE
        startPulse()
        invalidate()
    }

    fun showPreparing() {
        mode = Mode.PROCESSING
        statusText = "正在准备语音识别…"
        transcript = ""
        contentDescription = "语音输入，正在准备"
        visibility = VISIBLE
        startPulse()
        invalidate()
    }

    fun updatePartial(text: String) {
        if (mode != Mode.LISTENING) return
        transcript = text.trim()
        contentDescription = if (transcript.isEmpty()) "语音输入，正在聆听" else "语音输入：$transcript"
        invalidate()
    }

    fun updateRms(rmsdB: Float) {
        if (mode != Mode.LISTENING) return
        // SpeechRecognizer 的 rmsdB 大致在 -2..10，映射成 0..1 的平滑响度
        val target = ((rmsdB + 2f) / 12f).coerceIn(0f, 1f)
        rmsLevel = if (target > rmsLevel) rmsLevel + (target - rmsLevel) * 0.45f
        else rmsLevel + (target - rmsLevel) * 0.12f
        invalidate()
    }

    fun showProcessing() {
        if (mode == Mode.HIDDEN) return
        mode = Mode.PROCESSING
        statusText = if (transcript.isEmpty()) "正在识别…" else "正在识别，马上上屏…"
        contentDescription = "语音识别处理中"
        startPulse()
        invalidate()
    }

    fun showError(message: String) {
        mode = Mode.ERROR
        statusText = message
        contentDescription = "语音输入失败：$message"
        visibility = VISIBLE
        stopPulse()
        invalidate()
    }

    fun showSuccess(text: String) {
        mode = Mode.SUCCESS
        transcript = text
        statusText = "已输入"
        contentDescription = "语音输入完成"
        visibility = VISIBLE
        stopPulse()
        invalidate()
    }

    fun hidePanel() {
        mode = Mode.HIDDEN
        statusText = ""
        transcript = ""
        rmsLevel = 0f
        stopPulse()
        visibility = GONE
        invalidate()
    }

    val isActive: Boolean get() = mode != Mode.HIDDEN

    private fun startPulse() {
        if (!animator.isStarted) animator.start()
    }

    private fun stopPulse() {
        if (animator.isStarted) animator.cancel()
    }

    override fun onDetachedFromWindow() {
        stopPulse()
        super.onDetachedFromWindow()
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        if (mode == Mode.HIDDEN) return
        val theme = ThemeManager.activeTheme
        val w = width.toFloat()
        val h = height.toFloat()
        val s = min(1f, h / (350f * density)).coerceAtLeast(0.72f)
        val cx = w / 2f
        val micCy = h * 0.38f
        val baseR = 44f * density * s

        // 背景画布与顶部分隔线
        canvas.drawColor(DadaKeyboardSkin.canvas(theme))
        strokePaint.color = DadaKeyboardSkin.divider(theme)
        strokePaint.strokeWidth = density
        canvas.drawLine(0f, 0.5f * density, w, 0.5f * density, strokePaint)

        val textColor = theme.keyTextColor
        val accent = theme.accentKeyBackgroundColor
        val muted = DadaKeyboardSkin.mutedText(theme)

        if (mode == Mode.LISTENING) {
            // 由内到外三层扩散脉冲，跟随实时音量轻微放大
            for (i in 0..2) {
                val p = ((phase + i / 3f) % 1f)
                val radius = baseR + (10f + p * 26f) * density * s
                val alpha = ((1f - p) * 55f * (0.55f + rmsLevel * 0.45f)).toInt().coerceIn(0, 80)
                fillPaint.color = DadaKeyboardSkin.withAlpha(accent, alpha)
                canvas.drawCircle(cx, micCy, radius, fillPaint)
            }
        } else if (mode == Mode.PROCESSING) {
            val alpha = ((0.35f + 0.45f * (1f - phase)) * 255f).toInt()
            fillPaint.color = DadaKeyboardSkin.withAlpha(accent, alpha)
            canvas.drawCircle(cx, micCy, baseR, fillPaint)
        }

        // 中央麦克风按钮
        fillPaint.color = if (mode == Mode.ERROR) {
            DadaKeyboardSkin.functionSurface(theme)
        } else {
            accent
        }
        val bgR = baseR * (if (mode == Mode.LISTENING) 1f + rmsLevel * 0.06f else 1f)
        canvas.drawCircle(cx, micCy, bgR, fillPaint)

        val iconColor = when (mode) {
            Mode.ERROR -> textColor
            else -> theme.accentKeyTextColor
        }
        iconPaint.color = iconColor
        iconPaint.strokeWidth = 3.2f * density * s
        val iconScale = 1f * density * s
        when (mode) {
            Mode.ERROR -> {
                // 感叹号
                canvas.drawLine(cx, micCy - 15f * iconScale, cx, micCy + 4f * iconScale, iconPaint)
                fillPaint.color = iconColor
                canvas.drawCircle(cx, micCy + 14f * iconScale, 2.8f * iconScale, fillPaint)
            }
            Mode.SUCCESS -> {
                val path = Path().apply {
                    moveTo(cx - 13f * iconScale, micCy + 1f * iconScale)
                    lineTo(cx - 4f * iconScale, micCy + 10f * iconScale)
                    lineTo(cx + 14f * iconScale, micCy - 10f * iconScale)
                }
                canvas.drawPath(path, iconPaint)
            }
            Mode.PROCESSING -> {
                val rect = RectF(
                    cx - 12f * iconScale, micCy - 12f * iconScale,
                    cx + 12f * iconScale, micCy + 12f * iconScale
                )
                iconPaint.style = Paint.Style.STROKE
                canvas.drawArc(rect, phase * 360f, 250f, false, iconPaint)
            }
            else -> {
                // 麦克风：胶囊话筒 + 底部弧线 + 竖杆
                val micPaint = Paint(iconPaint)
                micPaint.style = Paint.Style.FILL
                val capsule = RectF(
                    cx - 6.5f * iconScale, micCy - 17f * iconScale,
                    cx + 6.5f * iconScale, micCy + 3f * iconScale
                )
                canvas.drawRoundRect(capsule, 6.5f * iconScale, 6.5f * iconScale, micPaint)
                iconPaint.style = Paint.Style.STROKE
                val arc = RectF(
                    cx - 12.5f * iconScale, micCy - 7f * iconScale,
                    cx + 12.5f * iconScale, micCy + 12f * iconScale
                )
                canvas.drawArc(arc, 0f, 180f, false, iconPaint)
                canvas.drawLine(cx, micCy + 12f * iconScale, cx, micCy + 20f * iconScale, iconPaint)
                canvas.drawLine(
                    cx - 7f * iconScale, micCy + 20f * iconScale,
                    cx + 7f * iconScale, micCy + 20f * iconScale, iconPaint
                )
            }
        }

        // 状态标题
        textPaint.color = if (mode == Mode.ERROR) textColor else muted
        textPaint.textSize = 13f * scaledDensity * s
        textPaint.typeface = Typeface.DEFAULT
        val statusY = micCy + baseR + 34f * density * s
        canvas.drawText(statusText, cx, statusY, textPaint)

        // 实时识别文字 / 结果预览
        if (transcript.isNotEmpty()) {
            textPaint.color = textColor
            textPaint.textSize = 18f * scaledDensity * s
            textPaint.typeface = Typeface.DEFAULT_BOLD
            val maxWidth = w * 0.82f
            val lines = wrapText(transcript, textPaint, maxWidth, 2)
            var y = statusY + 30f * density * s
            lines.forEach { line ->
                canvas.drawText(line, cx, y, textPaint)
                y += 25f * density * s
            }
        } else {
            textPaint.color = muted
            textPaint.textSize = 12.5f * scaledDensity * s
            textPaint.typeface = Typeface.DEFAULT
            val hint = when (mode) {
                Mode.LISTENING -> "请开始说话 · 点麦克风完成并上屏"
                Mode.PROCESSING -> "请稍候"
                Mode.ERROR -> "点麦克风重试"
                else -> ""
            }
            if (hint.isNotEmpty()) {
                canvas.drawText(hint, cx, statusY + 26f * density * s, textPaint)
            }
        }

        // 左下角取消按钮
        val cancelRect = cancelRect(w, h, s)
        fillPaint.color = DadaKeyboardSkin.functionSurface(theme)
        canvas.drawRoundRect(cancelRect, cancelRect.height() / 2f, cancelRect.height() / 2f, fillPaint)
        textPaint.color = textColor
        textPaint.textSize = 13f * scaledDensity * s
        textPaint.typeface = Typeface.DEFAULT
        val ty = cancelRect.centerY() - (textPaint.ascent() + textPaint.descent()) / 2f
        canvas.drawText("取消", cancelRect.centerX(), ty, textPaint)
    }

    private fun cancelRect(w: Float, h: Float, s: Float): RectF {
        val left = 20f * density
        // 抬高到系统手势条区域之上，避免底部手势导航抢走触摸
        val bottom = h - 46f * density * s
        val top = bottom - 38f * density * s
        return RectF(left, top, left + 104f * density * s, bottom)
    }

    private fun wrapText(text: String, paint: Paint, maxWidth: Float, maxLines: Int): List<String> {
        if (text.isEmpty()) return emptyList()
        val out = ArrayList<String>(maxLines)
        var start = 0
        while (start < text.length && out.size < maxLines) {
            var count = paint.breakText(text, start, text.length, true, maxWidth, null)
            if (count <= 0) count = 1
            if (out.size == maxLines - 1 && start + count < text.length) {
                count = (text.length - start).coerceAtMost(count + 1)
                var line = text.substring(start, start + count)
                if (line.length > 1) line = line.dropLast(1) + "…"
                out.add(line)
                break
            }
            out.add(text.substring(start, start + count))
            start += count
        }
        return out
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (mode == Mode.HIDDEN) return false
        if (event.action == MotionEvent.ACTION_DOWN) return true
        if (event.action == MotionEvent.ACTION_UP) {
            val w = width.toFloat()
            val h = height.toFloat()
            val s = min(1f, h / (350f * density)).coerceAtLeast(0.72f)
            val cx = w / 2f
            val micCy = h * 0.38f
            val micR = 62f * density * s
            val dx = event.x - cx
            val dy = event.y - micCy
            if (dx * dx + dy * dy <= micR * micR && mode != Mode.SUCCESS) {
                if (mode == Mode.ERROR) onRetry?.invoke() else onStop?.invoke()
                return true
            }
            if (cancelRect(w, h, s).contains(event.x, event.y)) {
                onCancel?.invoke()
                return true
            }
        }
        return true
    }
}