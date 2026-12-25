package com.dadashurufa.ime.shell.prefs.behavior

import com.dadashurufa.ime.shell.view.preference.ManagedPreference

enum class DoublePinyinSchemaMode {
    natural,
    flypy,
    abc,
    mspy,
    sogou,
    ziguang,
    shoudao;

    companion object : ManagedPreference.StringLikeCodec<DoublePinyinSchemaMode> {
        override fun decode(raw: String) = DoublePinyinSchemaMode.valueOf(raw)
    }
}