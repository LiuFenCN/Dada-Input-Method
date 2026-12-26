package com.dadashurufa.ime.shell.receiver

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.view.KeyEvent
import com.dadashurufa.ime.engine.DecoderEngine
import com.dadashurufa.ime.shell.application.CustomConstant

/**
 * 调试脚手架：直接驱动 DecoderEngine（经同一套 libime_android.so）逐模式验证候选。
 * 仅用于定位"解码器返回空"还是"UI 接线坏"，发版前移除。
 */
class DecoderValidationReceiver : BroadcastReceiver() {
    companion object {
        const val ACTION = "com.dadashurufa.ime.DECODER_VALIDATE"
    }

    override fun onReceive(context: Context, intent: Intent) {
        val dir = context.getExternalFilesDir("decoder")?.absolutePath
        if (dir == null) {
            android.util.Log.e("DecoderVal", "no external decoder dir")
            return
        }
        DecoderEngine.init(dir)
        val sb = StringBuilder()
        sb.appendLine("=== DecoderValidation start dir=$dir initialized=${DecoderEngine.initialized} ===")

        fun key(ch: Char): KeyEvent {
            val code = when {
                ch in 'a'..'z' -> KeyEvent.KEYCODE_A + (ch - 'a')
                ch in '0'..'9' -> KeyEvent.KEYCODE_0 + (ch - '0')
                ch == ';' -> KeyEvent.KEYCODE_SEMICOLON
                else -> KeyEvent.KEYCODE_UNKNOWN
            }
            return KeyEvent(0, 0, KeyEvent.ACTION_UP, code, 0, 0, 0, 0, KeyEvent.FLAG_SOFT_KEYBOARD)
        }

        fun testMode(schema: String, chars: List<Char>, label: String) {
            try {
                DecoderEngine.setMode(schema)
                DecoderEngine.reset()
                for (c in chars) DecoderEngine.onNormalKey(key(c))
                val cands = DecoderEngine.showCandidates.take(8).joinToString { it.text }
                sb.appendLine("[$label] mode=${DecoderEngine.mode} comp='${DecoderEngine.showComposition}' cand=${DecoderEngine.showCandidates.size} [$cands]")
            } catch (e: Throwable) {
                sb.appendLine("[$label] EXCEPTION ${e.javaClass.simpleName}: ${e.message}")
            }
        }

        testMode(CustomConstant.SCHEMA_ZH_QWERTY, listOf('n', 'i', 'h', 'a', 'o'), "全拼")
        testMode(CustomConstant.SCHEMA_ZH_T9, listOf('6', '4', '4', '2', '6'), "T9")
        testMode(CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + "flypy", listOf('n', 'i', 'h', 'c'), "双拼flypy")
        testMode(CustomConstant.SCHEMA_ZH_STROKE, listOf('h', 's', 'p', 'n', 'z'), "笔画")
        testMode(CustomConstant.SCHEMA_EN, listOf('h', 'e', 'l', 'l', 'o'), "英文")
        sb.appendLine("=== DecoderValidation end ===")
        android.util.Log.i("DecoderVal", sb.toString())
    }
}
