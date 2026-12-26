package com.dadashurufa.ime.shell.prefs.behavior

import com.dadashurufa.ime.shell.view.preference.ManagedPreference

/**
 * 实体键盘翻页键方案（E6 设置项增强）。
 * - NONE：不拦截，逗号/句号/方括号保持原有提交行为。
 * - COMMA_PERIOD：逗号(,)上一页、句号(.)下一页。
 * - BRACKET：左方括号([)上一页、右方括号(])下一页。
 */
enum class PageKeyMode {
    NONE,
    COMMA_PERIOD,
    BRACKET;

    companion object : ManagedPreference.StringLikeCodec<PageKeyMode> {
        override fun decode(raw: String): PageKeyMode =
            PageKeyMode.valueOf(raw)
    }
}
