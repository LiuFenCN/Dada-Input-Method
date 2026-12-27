package com.dadashurufa.ime.shell.keyboard.container

import android.content.Context
import android.util.AttributeSet
import android.view.View
import android.view.ViewGroup
import android.view.animation.DecelerateInterpolator
import android.widget.RelativeLayout

/**
 * 根布局集装箱，
 *
 * 此为所有键盘布局共享对象。
 *
 * 该类用于键盘切换是刷新操作。如从九宫格（中文）切换到全键盘（英文），键盘使用缓存对象，需要进行九宫格父布局清除及全键盘父布局设置工作。
 */
class InputViewParent @JvmOverloads constructor(context: Context?, attrs: AttributeSet? = null, defStyleAttr: Int = 0, defStyleRes: Int = 0) : RelativeLayout(context, attrs, defStyleAttr, defStyleRes) {
    private var mLastContainer: View? = null
    fun showView(child: View?) {
        if (child == null) return
        (child as? InputBaseContainer)?.updateStates()
        if (child.parent == null) {
            super.addView(child)
        } else if (child.parent !== this) {
            (child.parent as ViewGroup).removeView(child)
            super.addView(child)
        }
        if (child === mLastContainer) {
            child.animate().cancel()
            child.alpha = 1f
            child.translationY = 0f
            child.visibility = VISIBLE
            return
        }
        val density = resources.displayMetrics.density
        val old = mLastContainer
        child.animate().cancel()
        child.visibility = VISIBLE
        child.requestLayout()
        if (old != null) {
            // 键盘/布局切换：不做上下位移（九键↔数字↔全键时最容易产生“抖一下”的观感），
            // 改为同帧交叉淡化 + 极轻微的中心缩放，让新旧键位在视觉上像连续形变而不是整块被替换。
            val w = child.width.takeIf { it > 0 } ?: width
            val hgt = child.height.takeIf { it > 0 } ?: height
            val px = w / 2f
            val py = hgt / 2f
            child.pivotX = px
            child.pivotY = py
            child.alpha = 0f
            child.scaleX = 0.985f
            child.scaleY = 0.985f
            child.translationY = 0f
            child.animate().alpha(1f).scaleX(1f).scaleY(1f).translationY(0f)
                .setDuration(190L)
                .setInterpolator(android.view.animation.PathInterpolator(0.2f, 0f, 0f, 1f))
                .start()
            old.animate().cancel()
            old.pivotX = px
            old.pivotY = py
            old.animate().alpha(0f).scaleX(0.992f).scaleY(0.992f).translationY(0f)
                .setDuration(120L)
                .setInterpolator(DecelerateInterpolator())
                .withEndAction {
                    if (mLastContainer !== old) {
                        old.visibility = GONE
                        old.alpha = 1f
                        old.scaleX = 1f
                        old.scaleY = 1f
                        old.translationY = 0f
                    }
                }
                .start()
        } else {
            child.alpha = 1f
            child.scaleX = 1f
            child.scaleY = 1f
            child.translationY = 0f
        }
        mLastContainer = child
    }

    private fun hideView(child: View) {
        child.animate().cancel()
        child.visibility = GONE
        child.alpha = 1f
        child.translationY = 0f
    }
}
