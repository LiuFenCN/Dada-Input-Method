package com.dadashurufa.ime.shell.keyboard

/**
 * 语音输入状态，直接驱动空格键上的声纹/进度/结果动效，不再弹出遮挡键盘的浮层。
 * 仅由 IME 主线程读写；TextKeyboard 的帧动画读取 rms/mode 重绘空格键。
 */
object VoiceKeyState {
    enum class Mode { HIDDEN, PREPARING, LISTENING, PROCESSING, ERROR, SUCCESS }

    @Volatile
    var mode: Mode = Mode.HIDDEN
        private set

    @Volatile
    var rmsLevel: Float = 0f
        private set

    var transcript: String = ""
        private set

    var errorMessage: String = ""
        private set

    val isActive: Boolean get() = mode != Mode.HIDDEN

    fun preparing() {
        mode = Mode.PREPARING
        rmsLevel = 0f
        transcript = ""
        errorMessage = ""
    }

    fun listening() {
        if (mode != Mode.LISTENING) transcript = ""
        mode = Mode.LISTENING
        errorMessage = ""
    }

    fun updateRms(rmsdB: Float) {
        if (mode != Mode.LISTENING) return
        // SpeechRecognizer 的 rmsdB 大致在 -2..10，映射成 0..1 的平滑响度
        val target = ((rmsdB + 2f) / 12f).coerceIn(0f, 1f)
        rmsLevel = if (target > rmsLevel) rmsLevel + (target - rmsLevel) * 0.45f
        else rmsLevel + (target - rmsLevel) * 0.12f
    }

    fun updateTranscript(text: String) {
        transcript = text.trim()
    }

    fun processing() {
        mode = Mode.PROCESSING
        errorMessage = ""
    }

    fun error(message: String) {
        mode = Mode.ERROR
        rmsLevel = 0f
        errorMessage = message
    }

    fun success() {
        mode = Mode.SUCCESS
        rmsLevel = 0f
        errorMessage = ""
    }

    fun reset() {
        mode = Mode.HIDDEN
        rmsLevel = 0f
        transcript = ""
        errorMessage = ""
    }
}