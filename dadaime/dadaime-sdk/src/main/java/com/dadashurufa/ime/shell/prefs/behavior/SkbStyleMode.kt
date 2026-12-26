package com.dadashurufa.ime.shell.prefs.behavior

import com.dadashurufa.ime.shell.view.preference.ManagedPreference

/**
 * 键盘外壳风格。
 *
 * 仅保留哒哒自有设计 [Dada]；Google / Samsung / Classic 仅作为历史按键坐标数据键存在，
 * 设置页不暴露，旧配置值加载时统一迁移到 [Dada]。
 */
enum class SkbStyleMode {
    Dada,
    Google,
    Samsung,
    Classic;
    companion object : ManagedPreference.StringLikeCodec<SkbStyleMode> {
        override fun decode(raw: String): SkbStyleMode = when (raw) {
            "Dada" -> Dada
            "Google", "Samsung", "Classic" -> Dada
            else -> runCatching { valueOf(raw) }.getOrDefault(Dada)
        }
    }
}