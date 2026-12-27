package com.dadashurufa.ime.shell.view

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Shader
import androidx.recyclerview.widget.RecyclerView

/**
 * 右侧带渐隐遮罩的 RecyclerView：
 * 候选横向滚动时可以延伸到右侧按钮区域，但会在到达按钮前渐隐到候选栏底色，
 * 避免候选文字从「展开候选 / 收起键盘」按钮背后穿过去。
 */
class FadeEdgeRecyclerView(context: Context) : RecyclerView(context) {

    private val density = resources.displayMetrics.density
    private var fadeWidth = (64f * density).toInt()
    private var fadeColor = Color.WHITE
    private val fadePaint = Paint(Paint.ANTI_ALIAS_FLAG)

    fun setFadeAppearance(widthDp: Float, color: Int) {
        fadeWidth = (widthDp * density).toInt()
        fadeColor = color
        fadePaint.shader = null
        invalidate()
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        rebuildShader(w)
    }

    private fun rebuildShader(w: Int) {
        if (w <= 0 || fadeWidth <= 0) {
            fadePaint.shader = null
            return
        }
        val start = (w - fadeWidth).coerceAtLeast(0).toFloat()
        fadePaint.shader = LinearGradient(
            start, 0f, w.toFloat(), 0f,
            intArrayOf(Color.TRANSPARENT, fadeColor),
            floatArrayOf(0f, 1f),
            Shader.TileMode.CLAMP
        )
    }

    override fun dispatchDraw(canvas: Canvas) {
        super.dispatchDraw(canvas)
        // 必须在子项绘制之后再盖一层渐隐遮罩，否则会被候选文字画在上面
        val w = width
        val h = height
        if (w <= 0 || h <= 0 || fadeWidth <= 0) return
        if (fadePaint.shader == null) rebuildShader(w)
        canvas.drawRect((w - fadeWidth).toFloat(), 0f, w.toFloat(), h.toFloat(), fadePaint)
    }
}