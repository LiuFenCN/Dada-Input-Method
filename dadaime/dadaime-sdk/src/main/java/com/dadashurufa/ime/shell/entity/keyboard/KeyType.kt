package com.dadashurufa.ime.shell.entity.keyboard

import com.dadashurufa.ime.shell.view.preference.ManagedPreference

enum class KeyType {
    AccentKey,
    Function,
    Normal;

    companion object : ManagedPreference.StringLikeCodec<KeyType> {
        override fun decode(raw: String): KeyType =
            KeyType.valueOf(raw)
    }
}