package com.dadashurufa.ime.shell.utils

import android.content.ContentResolver
import android.content.Context
import android.os.Build
import android.provider.Settings

/**
 * 系统「全面屏键盘优化 / 抬高键盘」冲突检测。
 *
 * ColorOS（OPPO / OnePlus / realme）在「设置 > 键盘与输入法 > 键盘位置」选择「抬高」并开启
 * 「快捷切换输入法」后，系统会在输入法窗口下方额外绘制一条带切换输入法/收起键盘图标的快捷栏。
 * 本输入法也有同类的「全面屏键盘优化」底部栏（FullDisplayKeyboardBar），两者同时开启就会像
 * 用户反馈那样出现两套按钮。这里优先读取系统设置里可能保存的开关；读取不到时，在 ColorOS 上
 * 保守判为冲突并自动隐藏我们自己的底部栏，保证只保留系统那一套。
 */
object FullDisplayConflict {
    private val RAISED_KEYS = listOf(
        "keyboard_position", "keyboard_raise", "keyboard_raised",
        "oppo_keyboard_position", "oppo_keyboard_raise", "oplus_keyboard_position",
        "oplus_keyboard_raise", "coloros_keyboard_position", "coloros_keyboard_raise",
        "keyboard_shortcut_bar", "keyboard_fullscreen_optimize", "fullscreen_keyboard_bar"
    )

    fun isColorOs(): Boolean {
        val brand = (Build.BRAND + " " + Build.MANUFACTURER + " " + Build.DISPLAY + " " +
                Build.VERSION.INCREMENTAL).lowercase()
        return brand.contains("oppo") || brand.contains("oneplus") || brand.contains("realme") ||
                brand.contains("coloros") || brand.contains("oplus")
    }

    /** 系统是否自带底部快捷栏。非 ColorOS 直接 false。 */
    fun isSystemBarEnabled(context: Context): Boolean {
        if (!isColorOs()) return false
        val cr: ContentResolver = context.applicationContext.contentResolver
        var foundDisabled = false
        for (key in RAISED_KEYS) {
            for (ns in intArrayOf(0, 1, 2)) {
                val v = runCatching {
                    when (ns) {
                        0 -> Settings.System.getString(cr, key)
                        1 -> Settings.Secure.getString(cr, key)
                        else -> Settings.Global.getString(cr, key)
                    }
                }.getOrNull() ?: continue
                val s = v.trim().lowercase()
                if (s == "1" || s == "true" || s == "on" || s == "raised" || s == "raise" ||
                    s == "high" || s == "lift" || v.contains("抬高")
                ) {
                    return true
                }
                if (s == "0" || s == "false" || s == "off" || s == "default" ||
                    s == "normal" || s == "default_position"
                ) {
                    // 明确读到关闭态：记下来，继续看其它键是否有明确开启
                    foundDisabled = true
                }
            }
        }
        if (foundDisabled) return false
        // 没有可读的公开开关：ColorOS 用户反馈的重复按钮来自系统自带的「快捷键栏」，
        // 保守让系统那一套生效，避免再出现两套按钮。其它系统不干预。
        return isColorOs()
    }

    fun shouldSuppressOwnBar(context: Context): Boolean = isSystemBarEnabled(context)

    fun conflictTip(): String =
        "检测到 ColorOS 系统自带底部快捷栏（设置 > 键盘与输入法 > 键盘位置 > 抬高 / 快捷切换输入法）。" +
                "为避免出现两套按钮，本输入法的「全面屏键盘优化」已自动让位；如需使用本输入法自己的底部栏，请先把系统键盘位置改回「默认」。"
}