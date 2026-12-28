package com.dadashurufa.ime.shell.view

import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.PorterDuff
import android.graphics.PorterDuffColorFilter
import android.graphics.RectF
import android.graphics.Typeface
import android.util.AttributeSet
import android.view.View
import android.view.animation.LinearInterpolator
import com.dadashurufa.ime.shell.R
import kotlin.math.PI
import kotlin.math.min
import kotlin.math.sin

/**
 * 键盘左上角动态 Logo：
 * 1. 开场：显示「DA」→ 下方打开小洞 → 字母掉落进洞；
 * 2. 小黑猫从洞口探出并常驻：猫的造型直接取自用户参考图抠图并拆成 尾巴 / 身体 / 头 三层位图
 *    （不再手绘近似），与参考图逐像素一致；
 * 3. 待机动画：尾巴绕尾根左右摆、头部绕脖子左右轻摆（带轻微水平位移）、身体完全静止、随机眨眼；
 *    浅色键盘用黑猫，深色键盘自动切换为白猫（保留绿眼、蓝色项圈和耳内细节，白猫无需描边）。
 */
class DadaLogoView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null
) : View(context, attrs) {

    private var logoColor: Int = Color.BLACK
    private var darkTheme = false
    private val density = resources.displayMetrics.density

    private val letterPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        typeface = Typeface.create("sans-serif-black", Typeface.BOLD)
        textAlign = Paint.Align.LEFT
    }
    private val holePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.parseColor("#15161C")
    }
    private val holeRingPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 1f * density
    }
    private val bmpPaint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
    private val rimPaint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG).apply {
        colorFilter = PorterDuffColorFilter(Color.parseColor("#5E6074"), PorterDuff.Mode.SRC_IN)
    }

    // 参考图抠图分层（每张均为 280×346 RGBA，裁剪自原图 x0=20,y0=0 的同一坐标系）
    private val bmpTail: Bitmap? = decode(R.drawable.cat_tail)
    private val bmpBody: Bitmap? = decode(R.drawable.cat_body)
    private val bmpHead: Bitmap? = decode(R.drawable.cat_head)
    private val bmpHeadBlink: Bitmap? = decode(R.drawable.cat_head_blink)
    private val bmpTailRim: Bitmap? = decode(R.drawable.cat_tail_rim)
    private val bmpBodyRim: Bitmap? = decode(R.drawable.cat_body_rim)
    private val bmpHeadRim: Bitmap? = decode(R.drawable.cat_head_rim)
    // 深色模式白猫变体（同一套源坐标系 280×346，仅把黑色毛发转成暖白，保留眼睛/项圈/耳内/胡须）
    private val bmpTailWhite: Bitmap? = decode(R.drawable.cat_tail_white)
    private val bmpBodyWhite: Bitmap? = decode(R.drawable.cat_body_white)
    private val bmpHeadWhite: Bitmap? = decode(R.drawable.cat_head_white)
    private val bmpHeadBlinkWhite: Bitmap? = decode(R.drawable.cat_head_blink_white)

    private fun decode(res: Int): Bitmap? = runCatching {
        BitmapFactory.decodeResource(resources, res)
    }.getOrNull()

    /** 0..1 开场进度（1 = 小猫已探头） */
    private var intro = 0f
    /** 0..1 待机循环进度 */
    private var idle = 0f
    private var introAnimator: ValueAnimator? = null
    private var idleAnimator: ValueAnimator? = null

    fun setLogoColor(color: Int) {
        logoColor = color
        holeRingPaint.color = (color and 0x00FFFFFF) or 0x44000000
        val r = (color shr 16) and 0xFF
        val g = (color shr 8) and 0xFF
        val b = color and 0xFF
        darkTheme = (r * 0.299f + g * 0.587f + b * 0.114f) > 150f
        invalidate()
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        startAnimations()
    }

    override fun onDetachedFromWindow() {
        introAnimator?.cancel()
        idleAnimator?.cancel()
        introAnimator = null
        idleAnimator = null
        super.onDetachedFromWindow()
    }

    private fun startAnimations() {
        introAnimator?.cancel()
        idleAnimator?.cancel()
        intro = 0f
        idle = 0f
        introAnimator = ValueAnimator.ofFloat(0f, 1f).apply {
            duration = 1500L
            interpolator = LinearInterpolator()
            addUpdateListener {
                intro = it.animatedValue as Float
                invalidate()
            }
            start()
        }
        idleAnimator = ValueAnimator.ofFloat(0f, 1f).apply {
            duration = 5600L
            repeatCount = ValueAnimator.INFINITE
            interpolator = LinearInterpolator()
            addUpdateListener {
                idle = it.animatedValue as Float
                invalidate()
            }
            start()
        }
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val viewW = width.toFloat()
        val viewH = height.toFloat()
        if (viewW <= 0f || viewH <= 0f) return
        // 猫猫视觉高度向右侧工具栏 22dp 图标看齐：整枚 Logo 在 40dp 视图内等比缩到约 62%（猫身约 23dp）
        val w = viewW * LOGO_CONTENT_SCALE
        val h = viewH * LOGO_CONTENT_SCALE
        val cx = w / 2f
        canvas.save()
        canvas.translate((viewW - w) / 2f, (viewH - h) / 2f)

        val holeOpen = smooth(0.16f, 0.34f, intro)
        val fallD = smooth(0.30f, 0.52f, intro)
        val fallA = smooth(0.34f, 0.56f, intro)
        val catPeek = smooth(0.46f, 0.78f, intro)

        val holeCy = h * 0.885f
        val holeRx = h * 0.32f * holeOpen
        val holeRy = h * 0.062f * holeOpen
        if (holeOpen > 0.02f) {
            canvas.drawOval(RectF(cx - holeRx, holeCy - holeRy, cx + holeRx, holeCy + holeRy), holePaint)
            canvas.drawOval(RectF(cx - holeRx, holeCy - holeRy, cx + holeRx, holeCy + holeRy), holeRingPaint)
        }

        // 1. 开场字母 DA
        if (intro < 0.62f) {
            val letterSize = h * 0.38f
            letterPaint.textSize = letterSize
            letterPaint.color = logoColor
            val wD = letterPaint.measureText("D")
            val wA = letterPaint.measureText("A")
            val gap = h * 0.025f
            val total = wD + gap + wA
            val startX = cx - total / 2f
            val baseline = h * 0.50f + letterSize * 0.36f
            drawFallingLetter(canvas, "D", startX, baseline, wD, fallD, -1f, h)
            drawFallingLetter(canvas, "A", startX + wD + gap, baseline, wA, fallA, 1f, h)
        }

        // 2. 小猫从洞口探出，之后常驻；clip 下缘=洞口，像坐在地洞里
        if (catPeek > 0.02f) {
            canvas.save()
            canvas.clipRect(0f, 0f, w, holeCy + h * 0.03f)
            drawCat(canvas, cx, w, h, catPeek, idle)
            canvas.restore()
        }
        canvas.restore()
    }

    private fun drawFallingLetter(
        canvas: Canvas,
        letter: String,
        x: Float,
        baseline: Float,
        textWidth: Float,
        fall: Float,
        dir: Float,
        h: Float
    ) {
        if (fall >= 0.99f) return
        val alpha = (255f * (1f - fall * 0.95f)).toInt().coerceIn(0, 255)
        letterPaint.alpha = alpha
        canvas.save()
        val px = x + textWidth / 2f
        val py = baseline - letterPaint.textSize * 0.30f
        canvas.translate(px, py + fall * h * 0.30f)
        canvas.rotate(dir * fall * 24f)
        canvas.scale(1f, 1f - fall * 0.30f)
        canvas.drawText(letter, -textWidth / 2f, letterPaint.textSize * 0.30f, letterPaint)
        canvas.restore()
        letterPaint.alpha = 255
    }

    /** 源位图尺寸（裁剪后画布）：280 × 346 */
    private val srcW = 280f
    private val srcH = 346f

    /**
     * 用抠图分层位图拼装小猫：
     * 坐标全部沿用源图坐标系（280×346），由 canvas 统一缩放/平移进视图。
     * 尾巴绕尾根 (110,307) 左右摆 → 身体完全静止 → 头绕脖子 (174,170) 左右摆 + 轻眨眼。
     * 注意：身体不能随呼吸上下平移，否则眨眼时整只猫像在抖（20261227 验收反馈）；
     * 头部/尾巴的旋转锚点必须落在被身体遮住的连接处，避免摆动时露出断口。
     */
    private fun drawCat(canvas: Canvas, cx: Float, w: Float, h: Float, peek: Float, idle: Float) {
        val t = idle * 2f * PI.toFloat()
        // 眨眼：一个循环内两次，第一次单眨、第二次连眨两下（更灵动）
        val blink = when {
            idle in 0.16f..0.195f -> true
            idle in 0.62f..0.650f -> true
            idle in 0.675f..0.705f -> true
            else -> false
        }
        val tailAngle = sin(t + 0.4f) * 7.0f
        val headSwing = sin(t + 1.2f) * 4.5f   // 头左右歪摆（度）
        val headShift = sin(t + 1.2f) * 2.0f   // 头随摆动左右轻移（源像素）
        val pop = (1f - peek) * h * 0.85f

        // 深色主题白猫：白毛在暗背景上本身就清晰，不再叠灰蓝描边
        val useWhite = darkTheme
        val tail = if (useWhite) bmpTailWhite else bmpTail
        val body = if (useWhite) bmpBodyWhite else bmpBody
        val head = if (useWhite) {
            if (blink) bmpHeadBlinkWhite else bmpHeadWhite
        } else {
            if (blink) bmpHeadBlink else bmpHead
        }
        val tailRim = if (useWhite) null else bmpTailRim
        val bodyRim = if (useWhite) null else bmpBodyRim
        val headRim = if (useWhite) null else bmpHeadRim

        // 让 280×346 的源画布完整放进视图：宽度与高度双重约束，底部对齐
        val scale = min(w * 0.98f / srcW, h * 0.98f / srcH)
        val drawW = srcW * scale
        val drawH = srcH * scale
        val ox = cx - drawW / 2f
        val oy = h - drawH + pop

        canvas.save()
        canvas.translate(ox, oy)
        canvas.scale(scale, scale)

        // 身体层完全静止（不位移、不旋转）；尾巴绕尾根摆动；头部绕脖子左右摆。
        drawLayer(canvas, tail, tailRim, 110f, 307f, tailAngle, 0f, 0f)
        drawLayer(canvas, body, bodyRim, 186f, 346f, 0f, 0f, 0f)
        drawLayer(canvas, head, headRim, 174f, 170f, headSwing, headShift, 0f)

        canvas.restore()
    }

    /**
     * 绘制一层（可选深色主题描边层先画）：先平移 (tx, ty)，再绕源坐标 pivot 旋转。
     */
    private fun drawLayer(
        canvas: Canvas,
        bmp: Bitmap?,
        rim: Bitmap?,
        pivotX: Float,
        pivotY: Float,
        angle: Float,
        tx: Float,
        ty: Float
    ) {
        if (darkTheme && rim != null) {
            canvas.save()
            canvas.translate(tx, ty)
            canvas.rotate(angle, pivotX, pivotY)
            canvas.drawBitmap(rim, 0f, 0f, rimPaint)
            canvas.restore()
        }
        if (bmp != null) {
            canvas.save()
            canvas.translate(tx, ty)
            canvas.rotate(angle, pivotX, pivotY)
            canvas.drawBitmap(bmp, 0f, 0f, bmpPaint)
            canvas.restore()
        }
    }

    private fun smooth(edge0: Float, edge1: Float, x: Float): Float {
        if (edge1 <= edge0) return if (x >= edge1) 1f else 0f
        val v = ((x - edge0) / (edge1 - edge0)).coerceIn(0f, 1f)
        return v * v * (3f - 2f * v)
    }

    companion object {
        private const val LOGO_CONTENT_SCALE = 0.62f
    }
}