package com.dadashurufa.ime.shell.keyboard

import android.graphics.Color
import com.dadashurufa.ime.shell.data.theme.Theme

/**
 * 哒哒键盘自有视觉规范。
 *
 * 设计目标：中性、干净、有层次的系统级键盘观感。
 * - 键盘画布从当前主题派生，但向中性灰靠拢，避免奶油/高饱和底色让按键发脏；
 * - 字母键为纯白卡片 + 极轻投影，功能键为可辨识的浅灰，回车/搜索使用主题强调色；
 * - 候选栏、工具栏、左侧拼音栏都从同一套色板取色，保证整体一致。
 * 颜色仍从当前主题推导，保证各套主题都能正常换肤。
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

    /** 键盘与候选栏共用画布：浅色向中性冷灰靠 78%，深色向中性墨黑靠 62%。 */
    fun canvas(theme: Theme): Int = if (theme.isDark) {
        mix(theme.barColor, 0xFF111214.toInt(), 0.62f)
    } else {
        mix(theme.barColor, 0xFFE9EBEF.toInt(), 0.78f)
    }

    fun keySurface(theme: Theme): Int = if (theme.isDark) {
        mix(theme.keyBackgroundColor, Color.WHITE, 0.07f)
    } else {
        Color.WHITE
    }

    /** 功能键：比画布明显深一档，和白色字母键拉开层级。 */
    fun functionSurface(theme: Theme): Int = if (theme.isDark) {
        mix(canvas(theme), Color.WHITE, 0.14f)
    } else {
        mix(canvas(theme), theme.keyTextColor, 0.11f)
    }

    fun keyStroke(theme: Theme): Int = if (theme.isDark) 0x26FFFFFF else 0x14000000

    fun keyShadow(theme: Theme): Int = if (theme.isDark) 0x40000000 else 0x12000000

    fun iconButtonBg(theme: Theme): Int =
        withAlpha(theme.keyTextColor, if (theme.isDark) 0x14 else 0x0D)

    fun divider(theme: Theme): Int = if (theme.isDark) 0x1FFFFFFF else 0x12000000

    fun keyFill(theme: Theme, function: Boolean, accent: Boolean, pressed: Boolean): Int {
        val base = when {
            accent -> theme.accentKeyBackgroundColor
            function -> functionSurface(theme)
            else -> keySurface(theme)
        }
        if (!pressed) return base
        return mix(base, if (theme.isDark) Color.WHITE else Color.BLACK, if (accent) 0.10f else 0.12f)
    }

    fun mutedText(theme: Theme): Int = withAlpha(theme.keyTextColor, 0x8A)

    fun softSurface(theme: Theme): Int = functionSurface(theme)

    fun candidateActiveBg(theme: Theme): Int =
        withAlpha(theme.accentKeyBackgroundColor, if (theme.isDark) 0x3D else 0x26)

    fun leftRailActiveBg(theme: Theme): Int =
        withAlpha(theme.accentKeyBackgroundColor, if (theme.isDark) 0x3A else 0x24)

    fun barSurface(theme: Theme): Int = canvas(theme)
}