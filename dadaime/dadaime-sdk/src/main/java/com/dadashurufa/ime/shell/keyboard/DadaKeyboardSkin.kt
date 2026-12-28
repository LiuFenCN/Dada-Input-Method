package com.dadashurufa.ime.shell.keyboard

import android.graphics.Color
import com.dadashurufa.ime.shell.data.theme.Theme

/**
 * 哒哒键盘自有视觉规范（Apple iOS 键盘语言）。
 *
 * - 画布使用系统级中性灰，主题只提供轻微色温与强调色，避免主题底色把键帽染色；
 * - 字母键接近纯白、功能键明显深一档，圆角小而克制，去描边、只保留一层轻投影；
 * - 回车/搜索用主题强调色（默认液态玻璃主题即 iOS 系统蓝 #0A84FF）；
 * - 候选栏、工具栏、底部栏与键盘共用同一画布，边界用极细分隔线而不是重卡片。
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

    /** 浅色 iOS 键盘画布 #D1D3D9 / 深色 #2C2C2E，仅混入少量主题色温；莱茵主题使用专属暖纸/墨绿画布。 */
    fun canvas(theme: Theme): Int = if (theme.isRhine) {
        if (theme.isDark) 0xFF11160F.toInt() else 0xFFEAE7DB.toInt()
    } else if (theme.isDark) {
        mix(0xFF2C2C2E.toInt(), theme.barColor, 0.12f)
    } else {
        mix(0xFFD1D3D9.toInt(), theme.barColor, 0.16f)
    }

    /** 字母键：浅色纯白，深色 iOS 深键盘键帽 #636366 附近；莱茵为纸白 / 墨绿炭。 */
    fun keySurface(theme: Theme): Int = if (theme.isRhine) {
        if (theme.isDark) 0xFF232B20.toInt() else 0xFFFCFBF5.toInt()
    } else if (theme.isDark) {
        mix(0xFF636366.toInt(), theme.keyBackgroundColor, 0.10f)
    } else {
        mix(Color.WHITE, theme.keyBackgroundColor, 0.04f)
    }

    /** 功能键：浅色 #ABB0BA 附近，深色 #48484A 附近；莱茵为酸橙灰 / 苔绿。 */
    fun functionSurface(theme: Theme): Int = if (theme.isRhine) {
        if (theme.isDark) 0xFF2E3B24.toInt() else 0xFFDDE4C9.toInt()
    } else if (theme.isDark) {
        mix(0xFF48484A.toInt(), theme.functionKeyBackgroundColor, 0.12f)
    } else {
        mix(0xFFABB0BA.toInt(), theme.functionKeyBackgroundColor, 0.18f)
    }

    /** iOS 键帽没有描边；保留接口供旧调用方使用。 */
    fun keyStroke(theme: Theme): Int = 0x00000000

    /** 单层轻投影，比描边更接近系统键盘的悬浮感。 */
    fun keyShadow(theme: Theme): Int = if (theme.isRhine) {
        if (theme.isDark) 0x55000000 else 0x22151A12
    } else if (theme.isDark) 0x42000000 else 0x24000000

    /** 候选词激活色：默认与强调色一致；莱茵白昼用深信号橙保证纸底可读性。 */
    fun accentText(theme: Theme): Int = when (theme.name) {
        "RhineLight" -> 0xFFB8430D.toInt()
        else -> theme.accentKeyBackgroundColor
    }

    fun iconButtonBg(theme: Theme): Int = 0x00000000

    fun divider(theme: Theme): Int = if (theme.isDark) 0x24FFFFFF else 0x1C000000

    fun keyFill(theme: Theme, function: Boolean, accent: Boolean, pressed: Boolean): Int {
        val base = when {
            accent -> theme.accentKeyBackgroundColor
            function -> functionSurface(theme)
            else -> keySurface(theme)
        }
        if (!pressed) return base
        return mix(base, if (theme.isDark) Color.WHITE else Color.BLACK, if (accent) 0.12f else 0.16f)
    }

    fun mutedText(theme: Theme): Int = withAlpha(theme.keyTextColor, 0x99)

    fun softSurface(theme: Theme): Int = functionSurface(theme)

    fun candidateActiveBg(theme: Theme): Int =
        withAlpha(theme.accentKeyBackgroundColor, if (theme.isDark) 0x42 else 0x22)

    fun leftRailActiveBg(theme: Theme): Int =
        withAlpha(theme.accentKeyBackgroundColor, if (theme.isDark) 0x3D else 0x24)

    fun barSurface(theme: Theme): Int = canvas(theme)

    /** 设置菜单 / 切换键盘面板的圆角磁贴底色：iOS 次要填充 + 选中强调色淡染。 */
    fun tileFill(theme: Theme, selected: Boolean): Int = if (theme.isDark) {
        if (selected) withAlpha(theme.accentKeyBackgroundColor, 0x45) else 0x1AFFFFFF
    } else {
        if (selected) withAlpha(theme.accentKeyBackgroundColor, 0x2A) else 0xCCFFFFFF.toInt()
    }
}
