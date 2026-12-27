package com.dadashurufa.ime.shell.view

import android.content.Context
import android.graphics.drawable.GradientDrawable
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.animation.DecelerateInterpolator
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.view.setPadding
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.keyboard.DadaKeyboardSkin
import splitties.dimensions.dp

/**
 * 常用语浮层（20261227）：挂在键盘上方（与快捷输入 EditPhrasesView 同位置），
 * 当前输入前缀命中常用语时横向弹出卡片条，点选即整条上屏。
 * 常用语不再注入候选栏，避免顶掉真正的解码候选。
 */
class PhraseSuggestBar(context: Context) : LinearLayout(context) {

    private val scrollView: HorizontalScrollView
    private val chipRow: LinearLayout
    private val chips = mutableListOf<TextView>()
    private var shownItems: List<String> = emptyList()
    private var onPick: ((String) -> Unit)? = null
    /** 隐藏动画结束后回调（InputView 用来通知窗口重新计算触摸热区）。 */
    var onHidden: (() -> Unit)? = null

    init {
        orientation = VERTICAL
        clipToPadding = false
        setPadding(dp(8), dp(6), dp(8), dp(6))
        scrollView = HorizontalScrollView(context).apply {
            isHorizontalScrollBarEnabled = false
            overScrollMode = View.OVER_SCROLL_NEVER
            layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT)
        }
        chipRow = LinearLayout(context).apply {
            orientation = HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        scrollView.addView(
            chipRow,
            ViewGroup.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT)
        )
        addView(scrollView)
        visibility = GONE
    }

    /** 主题切换 / 首次显示时刷新卡片与筹码配色。 */
    fun updateTheme() {
        val theme = ThemeManager.activeTheme
        background = GradientDrawable().apply {
            cornerRadius = dp(14).toFloat()
            setColor(DadaKeyboardSkin.keySurface(theme))
            setStroke(dp(1), DadaKeyboardSkin.divider(theme))
        }
        elevation = dp(3).toFloat()
        val chipBg = GradientDrawable().apply {
            cornerRadius = dp(10).toFloat()
            setColor(DadaKeyboardSkin.softSurface(theme))
        }
        for (tv in chips) {
            tv.background = chipBg.constantState?.newDrawable()?.mutate()
            tv.setTextColor(theme.keyTextColor)
        }
    }

    /**
     * 显示命中常用语。items 为空则收起；同一组内容不重复重建，避免每键闪动。
     */
    fun showSuggestions(items: List<String>, pick: (String) -> Unit) {
        onPick = pick
        if (items.isEmpty()) {
            hide()
            return
        }
        if (items == shownItems && visibility == VISIBLE) return
        shownItems = items
        rebuildChips(items)
        updateTheme()
        if (visibility != VISIBLE) {
            animate().cancel()
            visibility = VISIBLE
            alpha = 0f
            translationY = dp(8).toFloat()
            animate()
                .alpha(1f)
                .translationY(0f)
                .setDuration(170)
                .setInterpolator(DecelerateInterpolator())
                .start()
        }
    }

    fun hide() {
        shownItems = emptyList()
        if (visibility == GONE) return
        animate().cancel()
        animate()
            .alpha(0f)
            .translationY(dp(6).toFloat())
            .setDuration(120)
            .withEndAction {
                visibility = GONE
                alpha = 1f
                translationY = 0f
                onHidden?.invoke()
            }
            .start()
    }

    private fun rebuildChips(items: List<String>) {
        chipRow.removeAllViews()
        chips.clear()
        scrollView.scrollTo(0, 0)

        // 小标题：让用户一眼看出这是「常用语」而不是候选
        val label = TextView(context).apply {
            text = "常用语"
            textSize = 12f
            setPadding(dp(4), 0, dp(8), 0)
            gravity = Gravity.CENTER_VERTICAL
            setTextColor(DadaKeyboardSkin.mutedText(ThemeManager.activeTheme))
        }
        chipRow.addView(label, LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT))

        for (text in items) {
            val preview = if (text.length > 12) text.substring(0, 12) + "…" else text
            val tv = TextView(context).apply {
                this.text = preview
                textSize = 14f
                maxLines = 1
                gravity = Gravity.CENTER_VERTICAL
                setPadding(dp(12), dp(8), dp(12), dp(8))
                isClickable = true
                isFocusable = true
                setOnClickListener { onPick?.invoke(text) }
            }
            chips.add(tv)
            val lp = LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT).apply {
                marginEnd = dp(8)
            }
            chipRow.addView(tv, lp)
        }
    }
}