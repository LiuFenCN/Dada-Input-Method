package com.dadashurufa.ime.shell.prefs

import android.media.AudioManager
import android.media.MediaPlayer
import android.os.Build
import android.os.VibrationEffect
import android.view.HapticFeedbackConstants
import android.view.View
import com.dadashurufa.ime.shell.application.Launcher
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.utils.audioManager
import com.dadashurufa.ime.shell.utils.vibrator
import java.io.File

object InputFeedbacks {

    private val soundOnKeyPress by AppPrefs.getInstance().internal.soundOnKeyPress
    private val vibrationAmplitude by AppPrefs.getInstance().internal.vibrationAmplitude

    private val vibrator = Launcher.instance.context.vibrator
    private val hasAmplitudeControl = Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && vibrator.hasAmplitudeControl()
    private val audioManager = Launcher.instance.context.audioManager

    // 自定义打字音效：缓存 MediaPlayer，路径变化时重建，避免每次按键重复创建
    @Volatile
    private var customPlayer: MediaPlayer? = null
    @Volatile
    private var customPlayerPath: String? = null

    private fun playCustomSound(path: String) {
        val ctx = Launcher.instance.context
        if (customPlayerPath != path || customPlayer == null) {
            runCatching {
                customPlayer?.release()
                customPlayer = if (File(path).exists()) {
                    MediaPlayer().apply {
                        setDataSource(path)
                        prepare()
                    }
                } else null
                customPlayerPath = path
            }
        }
        runCatching {
            val player = customPlayer ?: return
            player.seekTo(0)
            player.start()
        }
    }

    fun hapticFeedback(view: View) {
        val duration = when (vibrationAmplitude) {
            0 -> {
                @Suppress("DEPRECATION")
                val flags = HapticFeedbackConstants.FLAG_IGNORE_VIEW_SETTING or HapticFeedbackConstants.FLAG_IGNORE_GLOBAL_SETTING
                view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP, flags)
                0L
            }
            1 -> 0L
            2 -> 5L
            3 -> 30L
            else -> 50L
        }
        if (duration != 0L) {
            if (hasAmplitudeControl) {
                vibrator.vibrate(VibrationEffect.createOneShot(duration, -1))
            } else {
                @Suppress("DEPRECATION")
                vibrator.vibrate(duration)
            }
        }
    }

    enum class SoundEffect {
        Standard, SpaceBar, Delete, Return
    }

    fun soundEffect(effect: SoundEffect) {
        // 外观自定义：当前主题配置了自定义打字音效时，优先播放自定义 WAV
        val customWav = (ThemeManager.activeTheme as? com.dadashurufa.ime.shell.data.theme.Theme.Custom)?.customSoundWav
        if (!customWav.isNullOrEmpty() && File(customWav).exists()) {
            playCustomSound(customWav)
            return
        }
        val fx = when (effect) {
            SoundEffect.Standard -> AudioManager.FX_KEYPRESS_STANDARD
            SoundEffect.SpaceBar -> AudioManager.FX_KEYPRESS_SPACEBAR
            SoundEffect.Delete -> AudioManager.FX_KEYPRESS_DELETE
            SoundEffect.Return -> AudioManager.FX_KEYPRESS_RETURN
        }
        if (soundOnKeyPress < 5) {
            audioManager.playSoundEffect(fx, -1f)
        } else if (soundOnKeyPress < 10) {
            return
        } else {
            audioManager.playSoundEffect(fx, (soundOnKeyPress - 10) / 30f)
        }
    }

}