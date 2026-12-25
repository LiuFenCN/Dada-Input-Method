package com.dadashurufa.ime.shell.prefs.behavior

import com.dadashurufa.ime.shell.view.preference.ManagedPreference

enum class SkbStyleMode {
    Google,
    Samsung,
    Yuyan;
    companion object : ManagedPreference.StringLikeCodec<SkbStyleMode> {
        override fun decode(raw: String) = SkbStyleMode.valueOf(raw)
    }
}