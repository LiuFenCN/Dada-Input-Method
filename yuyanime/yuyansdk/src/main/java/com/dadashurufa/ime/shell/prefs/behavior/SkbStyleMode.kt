package com.dadashurufa.ime.shell.prefs.behavior

import com.dadashurufa.ime.shell.view.preference.ManagedPreference

/**
 * 键盘外壳风格。
 *
 * [Dada] 是哒哒自有设计；Google / Samsung / Yuyan 仅为兼容旧配置与历史布局数据保留，
 * 设置页不再暴露，旧值加载时统一迁移到 [Dada]。
 */
enum class SkbStyleMode {
    Dada,
    Google,
    Samsung,
    Yuyan;
    companion object : ManagedPreference.StringLikeCodec<SkbStyleMode> {
        override fun decode(raw: String): SkbStyleMode = when (raw) {
            "Dada" -> Dada
            "Google", "Samsung", "Yuyan" -> Dada
            else -> runCatching { valueOf(raw) }.getOrDefault(Dada)
        }
    }
}