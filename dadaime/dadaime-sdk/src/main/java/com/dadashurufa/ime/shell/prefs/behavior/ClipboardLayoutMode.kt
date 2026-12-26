package com.dadashurufa.ime.shell.prefs.behavior

import com.dadashurufa.ime.shell.view.preference.ManagedPreference

enum class ClipboardLayoutMode {
    ListView,
    GridView,
    FlexboxView;

    companion object : ManagedPreference.StringLikeCodec<ClipboardLayoutMode> {
        override fun decode(raw: String): ClipboardLayoutMode =
            ClipboardLayoutMode.valueOf(raw)
    }
}