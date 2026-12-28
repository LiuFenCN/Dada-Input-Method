package com.dadashurufa.ime.shell.prefs.behavior

import com.dadashurufa.ime.shell.view.preference.ManagedPreference

/**
 * 语音输入识别语言。
 * SYSTEM 跟随系统语言；ZH_CN 强制普通话；EN_US 强制英语。
 */
enum class VoiceLanguage {
    SYSTEM,
    ZH_CN,
    EN_US;

    companion object : ManagedPreference.StringLikeCodec<VoiceLanguage> {
        override fun decode(raw: String): VoiceLanguage =
            entries.firstOrNull { it.name == raw } ?: SYSTEM
    }
}