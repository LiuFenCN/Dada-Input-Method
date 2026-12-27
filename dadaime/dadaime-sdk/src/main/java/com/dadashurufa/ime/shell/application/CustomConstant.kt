package com.dadashurufa.ime.shell.application

import com.dadashurufa.ime.shell.data.flower.FlowerTypefaceMode

/**
 * 用户自定义常量类
 * 哒哒输入法
 */
object CustomConstant {
    var RIME_DICT_PATH = Launcher.instance.context.getExternalFilesDir("rime").toString()
    const val SCHEMA_ZH_T9 = "t9_pinyin" // 拼音九键
    /** 九键双拼：t9_double_pinyin_<双拼方案名>，后端按双拼折叠码 + 九宫格解码 */
    const val SCHEMA_ZH_T9_DOUBLE_FLYPY = "t9_double_pinyin_"
    /** 14 键双拼：t14_double_pinyin_<双拼方案名>，QW/ER/TY/UI/OP 等 14 个代表键折叠输入 */
    const val SCHEMA_ZH_T14_DOUBLE_FLYPY = "t14_double_pinyin_"
    const val SCHEMA_ZH_QWERTY = "pinyin" // 拼音全键
    const val SCHEMA_EN = "english"         // 英语方案
    const val SCHEMA_ZH_HANDWRITING = "handwriting" // 手写输入
    const val SCHEMA_ZH_DOUBLE_FLYPY = "double_pinyin_" // 小鹤双拼
    const val SCHEMA_ZH_DOUBLE_LX17 = "double_pinyin_ls17" // 乱序17双拼
    const val SCHEMA_ZH_DOUBLE_SHOUDAO = "double_pinyin_shoudao" // 首道双拼
    const val SCHEMA_ZH_STROKE = "stroke" // 五笔画
    const val SCHEMA_ZH_WUBI = "wubi" // 【v382】五笔86

    /** 当前 schema 是否是九键双拼（t9_double_pinyin_*） */
    fun isT9DoubleSchema(schema: String): Boolean = schema.startsWith(SCHEMA_ZH_T9_DOUBLE_FLYPY)
    /** 当前 schema 是否是 14 键双拼（t14_double_pinyin_*） */
    fun isT14DoubleSchema(schema: String): Boolean = schema.startsWith(SCHEMA_ZH_T14_DOUBLE_FLYPY)
    /** 当前 schema 是否是任意双拼（全键 / 九键 / 14 键 / 乱序 / 首道） */
    fun isAnyDoubleSchema(schema: String): Boolean =
        isT9DoubleSchema(schema) || isT14DoubleSchema(schema) ||
            schema.startsWith(SCHEMA_ZH_DOUBLE_FLYPY) || schema == SCHEMA_ZH_DOUBLE_SHOUDAO
    /** 辅助码方案名（0=关闭，1..8 与 Rust aux_code::AUX_NAMES 一致） */
    val AUX_CODE_NAMES = listOf("关闭", "墨奇", "鹤形", "自然码", "简单鹤", "仓颉首末", "虎码首末", "五笔前2", "汉心码")
    const val DADA_IME_REPO = "https://github.com/LiuFenCN/Dada-Input-Method"
    const val LICENSE_URL = "https://github.com/LiuFenCN/Dada-Input-Method/blob/master/LICENSE"
    const val FEEDBACK_TXC_REPO = "https://github.com/LiuFenCN/Dada-Input-Method/issues"
    const val LICENSE_NAME = "GNU Affero General Public License v3.0"

    // 花漾字状态
    var flowerTypeface = FlowerTypefaceMode.Disabled
    // 剪切板/常用语界面锁定
    var lockClipBoardEnable = false
}