package com.dadashurufa.ime.shell.application

import com.dadashurufa.ime.shell.data.flower.FlowerTypefaceMode

/**
 * 用户自定义常量类
 * 哒哒输入法 - 基于语燕输入法 (BSD 3-Clause License)
 */
object CustomConstant {
    var RIME_DICT_PATH = Launcher.instance.context.getExternalFilesDir("rime").toString()
    const val SCHEMA_ZH_T9 = "t9_pinyin" // 拼音九键
    const val SCHEMA_ZH_QWERTY = "pinyin" // 拼音全键
    const val SCHEMA_EN = "english"         // 英语方案
    const val SCHEMA_ZH_HANDWRITING = "handwriting" // 手写输入
    const val SCHEMA_ZH_DOUBLE_FLYPY = "double_pinyin_" // 小鹤双拼
    const val SCHEMA_ZH_DOUBLE_LX17 = "double_pinyin_ls17" // 乱序17双拼
    const val SCHEMA_ZH_DOUBLE_SHOUDAO = "double_pinyin_shoudao" // 首道双拼
    const val SCHEMA_ZH_STROKE = "stroke" // 五笔画
    const val SCHEMA_ZH_WUBI = "wubi" // 【v382】五笔86
    const val YUYAN_IME_REPO = "https://github.com/LiuFenCN/Dada-Input-Method"
    const val LICENSE_URL = "https://github.com/LiuFenCN/Dada-Input-Method/blob/master/LICENSE"
    const val FEEDBACK_TXC_REPO = "https://github.com/LiuFenCN/Dada-Input-Method/issues"
    /** 上游项目：语燕输入法（本项目的 Android 端派生自它，BSD-3-Clause 要求保留署名） */
    const val UPSTREAM_REPO = "https://github.com/gurecn/YuyanIme"
    /** 本项目实际采用的许可（不是 GPL —— 曾在此处误写为 GPL-3.0） */
    const val LICENSE_NAME = "GNU Affero General Public License v3.0"
    const val UPSTREAM_LICENSE_NAME = "语燕输入法 YuyanIME · BSD-3-Clause"

    // 花漾字状态
    var flowerTypeface = FlowerTypefaceMode.Disabled
    // 剪切板/常用语界面锁定
    var lockClipBoardEnable = false
}