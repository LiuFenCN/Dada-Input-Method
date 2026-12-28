
package com.dadashurufa.ime.shell.data.theme

import com.dadashurufa.ime.shell.R

object ThemePreset {

    val MaterialLight = Theme.Builtin(
        name = "MaterialLight",
        isDark = false,
        keyboardResources = 0x0,
        keyboardColor = 0xffeceff1,
        barColor = 0xffe4e7e9,
        keyBackgroundColor = 0xfffbfbfc,
        keyTextColor = 0xff37474f,
        accentKeyBackgroundColor = 0xff5cb5ab,
        accentKeyTextColor = 0xffffffff,
        keyPressHighlightColor = 0x1f000000,
        popupBackgroundColor = 0xffd9dbdd,
        functionKeyBackgroundColor = 0xffc9ced1,
        functionKeyPressHighlightColor = 0x1f000000,
    )

    val MaterialDark = Theme.Builtin(
        name = "MaterialDark",
        isDark = true,
        keyboardResources = 0x0,
        barColor = 0xff21272b,
        keyboardColor = 0xff263238,
        keyBackgroundColor = 0xff404a50,
        keyTextColor = 0xffd9dbdc,
        accentKeyBackgroundColor = 0xff6eaca8,
        accentKeyTextColor = 0xffffffff,
        keyPressHighlightColor = 0x33ffffff,
        popupBackgroundColor = 0xff3c474c,
        functionKeyBackgroundColor = 0xff3b464c,
        functionKeyPressHighlightColor = 0x1fffffff,
    )

    val PixelLight = Theme.Builtin(
        name = "PixelLight",
        isDark = false,
        keyboardResources = 0x0,
        barColor = 0xffeeeeee,
        keyboardColor = 0xffE3E4EA,
        keyBackgroundColor = 0xffFCFCFC,
        keyTextColor = 0xff212121,
        accentKeyBackgroundColor = 0xff4285f4,
        accentKeyTextColor = 0xffffffff,
        keyPressHighlightColor = 0x1f000000,
        popupBackgroundColor = 0xffeeeeee,
        functionKeyBackgroundColor = 0xffB7BDC4,
        functionKeyPressHighlightColor = 0x1f000000,
    )

    val PixelDark = Theme.Builtin(
        name = "PixelDark",
        isDark = true,
        keyboardResources = 0x0,
        barColor = 0xff373737,
        keyboardColor = 0xff2d2d2d,
        keyBackgroundColor = 0xff464646,
        keyTextColor = 0xfffafafa,
        accentKeyBackgroundColor = 0xff5e97f6,
        accentKeyTextColor = 0xffffffff,
        keyPressHighlightColor = 0x33ffffff,
        popupBackgroundColor = 0xff373737,
        functionKeyBackgroundColor = 0xff4a4a4a,
        functionKeyPressHighlightColor = 0x1fffffff,
    )

    val AMOLEDBlack = Theme.Builtin(
        name = "AMOLEDBlack",
        isDark = true,
        keyboardResources = 0x0,
        barColor = 0xff373737,
        keyboardColor = 0xff000000,
        keyBackgroundColor = 0xff2e2e2e,
        keyTextColor = 0xffffffff,
        accentKeyBackgroundColor = 0xff80cbc4,
        accentKeyTextColor = 0xffffffff,
        keyPressHighlightColor = 0x33ffffff,
        popupBackgroundColor = 0xff373737,
        functionKeyBackgroundColor = 0xff727272,
        functionKeyPressHighlightColor = 0x1fffffff,
    )

    val NordLight = Theme.Builtin(
        name = "NordLight",
        isDark = false,
        keyboardResources = 0x0,
        barColor = 0xffE5E9F0,
        keyboardColor = 0xffECEFF4,
        keyBackgroundColor = 0xfffbfbfc,
        keyTextColor = 0xff2E3440,
        accentKeyBackgroundColor = 0xff5E81AC,
        accentKeyTextColor = 0xffECEFF4,
        keyPressHighlightColor = 0x1f000000,
        popupBackgroundColor = 0xffE5E9F0,
        functionKeyBackgroundColor = 0xffD8DEE9,
        functionKeyPressHighlightColor = 0x1f000000,
    )

    val NordDark = Theme.Builtin(
        name = "NordDark",
        isDark = true,
        keyboardResources = 0x0,
        barColor = 0xff434C5E,
        keyboardColor = 0xff2E3440,
        keyBackgroundColor = 0xff4C566A,
        keyTextColor = 0xffECEFF4,
        accentKeyBackgroundColor = 0xff88C0D0,
        accentKeyTextColor = 0xff2E3440,
        keyPressHighlightColor = 0x33ffffff,
        popupBackgroundColor = 0xff434C5E,
        functionKeyBackgroundColor = 0xff4C566A,
        functionKeyPressHighlightColor = 0x1fffffff,
    )

    val Monokai = Theme.Builtin(
        name = "Monokai",
        isDark = true,
        keyboardResources = 0x0,
        barColor = 0xff1f201b,
        keyboardColor = 0xff272822,
        keyBackgroundColor = 0xff33342c,
        keyTextColor = 0xffd6d6d6,
        accentKeyBackgroundColor = 0xffb05279,
        accentKeyTextColor = 0xffd6d6d6,
        keyPressHighlightColor = 0x33ffffff,
        popupBackgroundColor = 0xff1f201b,
        functionKeyBackgroundColor = 0xff373830,
        functionKeyPressHighlightColor = 0x1fffffff,
    )

    /**
     * transparent background with semi-transparent white keys
     */
    val TransparentDark = Theme.Builtin(
        name = "TransparentDark",
        isDark = true,
        keyboardResources = 0x0,
        barColor = 0x4c000000,
        keyboardColor = 0x00000000,
        keyBackgroundColor = 0x4bffffff,
        keyTextColor = 0xffffffff,
        accentKeyBackgroundColor = 0xff5e97f6,
        accentKeyTextColor = 0xffffffff,
        keyPressHighlightColor = 0x1f000000,
        popupBackgroundColor = 0xff373737,
        functionKeyBackgroundColor = 0x4bffffff,
        functionKeyPressHighlightColor = 0x1fffffff,
    )

    /**
     * transparent background with semi-transparent black keys
     */
    val TransparentLight = Theme.Builtin(
        name = "TransparentLight",
        isDark = false,
        keyboardResources = 0x0,
        barColor = 0x26000000,
        keyboardColor = 0x00000000,
        keyBackgroundColor = 0x4bffffff,
        keyTextColor = 0xff000000,
        accentKeyBackgroundColor = 0xff5e97f6,
        accentKeyTextColor = 0xffffffff,
        keyPressHighlightColor = 0x1f000000,
        popupBackgroundColor = 0xffeeeeee,
        functionKeyBackgroundColor = 0x5affffff,
        functionKeyPressHighlightColor = 0x1f000000,
    )

    val CustomRed = Theme.Builtin(
        name = "CustomRed",
        isDark = false,
        keyboardResources = R.drawable.skb_background_red,
        barColor = 0xfffbae44,
        keyboardColor = 0xffeceff1,
        keyBackgroundColor = 0x33fbfbfc,
        keyTextColor = 0xffffffff,
        accentKeyBackgroundColor = 0xffffaaa5,
        accentKeyTextColor = 0xffffffff,
        keyPressHighlightColor = 0x1f000000,
        popupBackgroundColor = 0xfffd3422,
        functionKeyBackgroundColor = 0x5affffff,
        functionKeyPressHighlightColor = 0x1f000000,
    )
    val CustomPink = Theme.Builtin(
        name = "CustomPink",
        isDark = false,
        keyboardResources = R.drawable.skb_background_pink,
        barColor = 0xffd5a3a4,
        keyboardColor = 0xffeceff1,
        keyBackgroundColor = 0x33fbfbfc,
        keyTextColor = 0xff2E3440,
        accentKeyBackgroundColor = 0xff6eaca8,
        accentKeyTextColor = 0xffffffff,
        keyPressHighlightColor = 0x1f000000,
        popupBackgroundColor = 0xffd7c4d0,
        functionKeyBackgroundColor = 0x5affffff,
        functionKeyPressHighlightColor = 0x1f000000,
    )
    val CustomYellow = Theme.Builtin(
        name = "CustomYellow",
        isDark = false,
        keyboardResources = R.drawable.skb_background_yellow,
        barColor = 0xffffecba,
        keyboardColor = 0xffeceff1,
        keyBackgroundColor = 0x33fbfbfc,
        keyTextColor = 0xff2E3440,
        accentKeyBackgroundColor = 0xff6eaca8,
        accentKeyTextColor = 0xffffffff,
        keyPressHighlightColor = 0x1f000000,
        popupBackgroundColor = 0xfff16877,
        functionKeyBackgroundColor = 0x5affffff,
        functionKeyPressHighlightColor = 0x1f000000,
    )
    val CustomCrimson = Theme.Builtin(
        name = "CustomCrimson",
        isDark = true,
        keyboardResources = R.drawable.skb_background_crimso,
        barColor = 0XFF860001,
        keyboardColor = 0xffeceff1,
        keyBackgroundColor = 0x33fbfbfc,
        keyTextColor = 0xffffffff,
        accentKeyBackgroundColor = 0xff6eaca8,
        accentKeyTextColor = 0xffffffff,
        keyPressHighlightColor = 0x1f000000,
        popupBackgroundColor = 0XFF480603,
        functionKeyBackgroundColor = 0x5affffff,
        functionKeyPressHighlightColor = 0x1f000000,
    )
    val CustomPurple = Theme.Builtin(
        name = "CustomPurple",
        isDark = false,
        keyboardResources = R.drawable.skb_background_purple,
        barColor = 0xffe100ff,
        keyboardColor = 0xffeceff1,
        keyBackgroundColor = 0x33fbfbfc,
        keyTextColor = 0xffffffff,
        accentKeyBackgroundColor = 0xff7F00FF,
        accentKeyTextColor = 0xffffffff,
        keyPressHighlightColor = 0x1f000000,
        popupBackgroundColor = 0xff9f00ff,
        functionKeyBackgroundColor = 0x5affffff,
        functionKeyPressHighlightColor = 0x1f000000,
    )

    val CustomBlue = Theme.Builtin(
        name = "CustomBlue",
        isDark = false,
        keyboardResources = R.drawable.skb_background_blue,
        barColor = 0xff1488cc,
        keyboardColor = 0xffeceff1,
        keyBackgroundColor = 0x33fbfbfc,
        keyTextColor = 0xffffffff,
        accentKeyBackgroundColor = 0xff2196f3,
        accentKeyTextColor = 0xffffffff,
        keyPressHighlightColor = 0x1f000000,
        popupBackgroundColor = 0xff0d47a1,
        functionKeyBackgroundColor = 0x5affffff,
        functionKeyPressHighlightColor = 0x1f000000,
    )

    // ---- 治愈系·喵岛（cathi-ui 设计令牌：薄荷绿 + 奶油纸感 + 可可棕）----
    val Cathi = Theme.Builtin(
        name = "Cathi",
        isDark = false,
        keyboardResources = 0x0,
        barColor = 0xffd7f5f1,
        keyboardColor = 0xfff6f1e1,
        keyBackgroundColor = 0xffffffff,
        keyTextColor = 0xff574430,
        accentKeyBackgroundColor = 0xff18c2b3,
        accentKeyTextColor = 0xffffffff,
        keyPressHighlightColor = 0x1f0e9d91,
        popupBackgroundColor = 0xffefe7d3,
        functionKeyBackgroundColor = 0xffe7dfc8,
        functionKeyPressHighlightColor = 0x1f0e9d91,
    )

    // ---- 动森·森友（治愈田园：奶油底 + 草地绿 + 原木棕）----
    val Dongsen = Theme.Builtin(
        name = "Dongsen",
        isDark = false,
        keyboardResources = 0x0,
        barColor = 0xffeaf4e0,
        keyboardColor = 0xfffbf7ec,
        keyBackgroundColor = 0xffffffff,
        keyTextColor = 0xff5a4a3a,
        accentKeyBackgroundColor = 0xff6dbe45,
        accentKeyTextColor = 0xffffffff,
        keyPressHighlightColor = 0x1f3e7a4f,
        popupBackgroundColor = 0xfff0e9d8,
        functionKeyBackgroundColor = 0xffe4d9c0,
        functionKeyPressHighlightColor = 0x1f3e7a4f,
    )

    // ---- 终末地·工业（末世工业风：深灰蓝底 + 橙黄高亮）----
    val Endfield = Theme.Builtin(
        name = "Endfield",
        isDark = true,
        keyboardResources = 0x0,
        barColor = 0xff23262f,
        keyboardColor = 0xff1a1d24,
        keyBackgroundColor = 0xff2c313b,
        keyTextColor = 0xffc8ccd4,
        accentKeyBackgroundColor = 0xfff28c28,
        accentKeyTextColor = 0xff12151b,
        keyPressHighlightColor = 0x33f28c28,
        popupBackgroundColor = 0xff2c313b,
        functionKeyBackgroundColor = 0xff23262f,
        functionKeyPressHighlightColor = 0x33f28c28,
    )

    // ---- 液态玻璃·果冻（半透明磨砂：微透白底 + 冰蓝高亮）----
    val LiquidGlass = Theme.Builtin(
        name = "LiquidGlass",
        isDark = false,
        keyboardResources = 0x0,
        barColor = 0xb3f2f4f6,
        keyboardColor = 0xd9f2f4f6,
        keyBackgroundColor = 0x59ffffff,
        keyTextColor = 0xff1d1d1f,
        accentKeyBackgroundColor = 0xff0a84ff,
        accentKeyTextColor = 0xffffffff,
        keyPressHighlightColor = 0x1f0a84ff,
        popupBackgroundColor = 0xfff2f4f6,
        functionKeyBackgroundColor = 0x59ffffff,
        functionKeyPressHighlightColor = 0x1f0a84ff,
    )

    // ---- 莱茵生命·白昼（暖白档案纸 + 墨黑 + 信号橙 + 酸橙绿功能键）----
    val RhineLight = Theme.Builtin(
        name = "RhineLight",
        isDark = false,
        keyboardResources = 0x0,
        barColor = 0xffe9e6da,
        keyboardColor = 0xffefede3,
        keyBackgroundColor = 0xfffbfaf3,
        keyTextColor = 0xff131712,
        accentKeyBackgroundColor = 0xffff6a1a,
        accentKeyTextColor = 0xff131712,
        keyPressHighlightColor = 0x33ff6a1a,
        popupBackgroundColor = 0xfff3f0e5,
        functionKeyBackgroundColor = 0xffdde4c9,
        functionKeyPressHighlightColor = 0x33b8430d,
    )

    // ---- 莱茵生命·深夜（墨绿黑 + 酸橙绿强调 + 纸白字）----
    val RhineDark = Theme.Builtin(
        name = "RhineDark",
        isDark = true,
        keyboardResources = 0x0,
        barColor = 0xff161c14,
        keyboardColor = 0xff11160f,
        keyBackgroundColor = 0xff232b20,
        keyTextColor = 0xfff1efe3,
        accentKeyBackgroundColor = 0xffc7f266,
        accentKeyTextColor = 0xff131712,
        keyPressHighlightColor = 0x55c7f266,
        popupBackgroundColor = 0xff1c241a,
        functionKeyBackgroundColor = 0xff2e3b24,
        functionKeyPressHighlightColor = 0x55c7f266,
    )

    // ---- 液态玻璃·夜色（同一套玻璃语言，深色版）----
    //
    // 【为什么必须成对】只有浅色玻璃的话，系统切到深色模式时用户要么被迫用浅色
    // 键盘（费眼），要么退回旧的实色主题（风格断掉）。深色版沿用同一组令牌，
    // 只把"透白"换成"透黑"，高亮色仍是冰蓝，保证两种模式下是同一套设计语言。
    val LiquidGlassDark = Theme.Builtin(
        name = "LiquidGlassDark",
        isDark = true,
        keyboardResources = 0x0,
        barColor = 0xcc181a1f,
        keyboardColor = 0xcc181a1f,
        keyBackgroundColor = 0x33ffffff,
        keyTextColor = 0xfff2f3f5,
        accentKeyBackgroundColor = 0xff0a84ff,
        accentKeyTextColor = 0xffffffff,
        keyPressHighlightColor = 0x330a84ff,
        popupBackgroundColor = 0xff1d1f24,
        functionKeyBackgroundColor = 0x26ffffff,
        functionKeyPressHighlightColor = 0x330a84ff,
    )
}