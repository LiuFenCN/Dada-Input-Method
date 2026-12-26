package com.dadashurufa.ime.shell.keyboard

import android.graphics.Color
import com.dadashurufa.ime.shell.data.theme.Theme

/**
 * 哒哒键盘自有视觉规范。
 *
 * 上游语燕只提供按键布局与输入能力；按键卡片、工具栏、候选栏、左侧拼音栏
 * 的样式全部从这里取色和取形状，不再沿用 Google / Samsung / 语燕的外壳。
 * 颜色仍从当前主题推导，保证 19 套主题都能正常换肤。
 */
object DadaKeyboardSkin {

    fun mix(base: Int, overlay: Int, ratio: Float): Int {
        val t = ratio.coerceIn(0f, 1f)
        fun ch(shift: Int, c: Int) = (c shr shift) and 0xFF
        val r = (ch(16, base) * (1f - t) + ch(16, overlay) * t).toInt().coerceIn(0, 255)
        val g = (ch(8, base) * (1f - t) + ch(8, overlay) * t).toInt().coerceIn(0, 255)
        val b = (ch(0, base) * (1f - t) + ch(0, overlay) * t).toInt().coerceIn(0, 255)
        val a = ch(24, base)
        return (a shl 24) or (r shl 16) or (g shl 8) or b
    }

    fun withAlpha(color: Int, alpha: Int): Int =
        ((alpha.coerceIn(0, 255)) shl 24) or (color and 0x00FFFFFF)

    fun keySurface(theme: Theme): Int = if (theme.isDark) {
        mix(theme.keyBackgroundColor, Color.WHITE, 0.045f)
    } else {
        theme.keyBackgroundColor
    }

    fun functionSurface(theme: Theme): Int = if (theme.isDark) {
        mix(theme.functionKeyBackgroundColor, Color.BLACK, 0.10f)
    } else {
        mix(theme.functionKeyBackgroundColor, Color.WHITE, 0.34f)
    }

    fun keyStroke(theme: Theme): Int = if (theme.isDark) 0x22FFFFFF else 0x16000000

    fun keyFill(theme: Theme, function: Boolean, accent: Boolean, pressed: Boolean): Int {
        val base = when {
            accent -> theme.accentKeyBackgroundColor
            function -> functionSurface(theme)
            else -> keySurface(theme)
        }
        if (!pressed) return base
        return mix(base, if (theme.isDark) Color.WHITE else Color.BLACK, 0.14f)
    }

    fun mutedText(theme: Theme): Int = withAlpha(theme.keyTextColor, 0x8F)

    fun softSurface(theme: Theme): Int = if (theme.isDark) {
        mix(theme.keyBackgroundColor, Color.WHITE, 0.09f)
    } else {
        mix(theme.functionKeyBackgroundColor, Color.WHITE, 0.5f)
    }

    fun candidateActiveBg(theme: Theme): Int =
        withAlpha(theme.accentKeyBackgroundColor, if (theme.isDark) 0x38 else 0x22)

    fun leftRailActiveBg(theme: Theme): Int =
        withAlpha(theme.accentKeyBackgroundColor, if (theme.isDark) 0x33 else 0x1F)

    fun barSurface(theme: Theme): Int = if (theme.isDark) {
        mix(theme.barColor, Color.WHITE, 0.03f)
    } else {
        theme.barColor
    }
}