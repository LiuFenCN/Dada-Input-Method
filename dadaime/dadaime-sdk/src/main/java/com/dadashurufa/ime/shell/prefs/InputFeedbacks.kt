package com.dadashurufa.ime.shell.prefs

import android.content.Context
import android.content.SharedPreferences
import android.media.AudioAttributes
import android.media.AudioManager
import android.media.MediaPlayer
import android.media.SoundPool
import android.os.Build
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import android.view.HapticFeedbackConstants
import android.view.View
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.application.Launcher
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.utils.vibrator
import java.io.File
import kotlin.random.Random

/**
 * 按键音效与触感反馈。
 *
 * 20261228 起设置项统一为「单滑杆 0..100，0 = 关闭」：
 * - `key_press_vibration_amplitude`：历史命名保留，实际存**按键音量** 0..100
 * - `key_press_sound_volume`：历史命名保留，实际存**振动强度** 0..100
 *
 * 两个关键根因（旧实现为何开了也没反应）：
 * 1. 内置音之前用 USAGE_ASSISTANCE_SONIFICATION，走 STREAM_SYSTEM；很多机型（包括 MIUI）
 *    的系统触摸音/系统流是静音的，SoundPool 怎么播都没声。改用 USAGE_MEDIA / STREAM_MUSIC，
 *    跟随媒体音量，和系统触摸音开关解耦。
 * 2. 振动之前没带 usage，落到 USAGE_UNKNOWN/TOUCH；系统里「触感强度 TOUCH=OFF」时会被
 *    VibrationScaler 直接缩到 0。API 33+ 显式指定 USAGE_HARDWARE_FEEDBACK（属于系统触感
 *    强度里默认 MEDIUM 的一类），并给足时长/振幅，保证开关打开时真有明显振感。
 *
 * 按键音色：标准键使用 4 个合成“哒/嗒”变体（木质敲击 + 键帽噪声），按键码决定基础变体与
 * 基础音高，并在每次按下时叠加小幅随机音高/选择抖动，连续打字形成“哒哒哒”的节奏感，
 * 而不是所有键同一个电子提示音。空格/删除/回车各有独立音色。
 */
object InputFeedbacks {

    private val soundOnKeyPress by AppPrefs.getInstance().internal.soundOnKeyPress
    private val vibrationAmplitude by AppPrefs.getInstance().internal.vibrationAmplitude
    private val soundRandom by AppPrefs.getInstance().internal.soundRandom

    private val appContext: Context get() = Launcher.instance.context

    private val vibrator: Vibrator by lazy {
        val ctx = appContext
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            ctx.getSystemService(VibratorManager::class.java)?.defaultVibrator ?: ctx.vibrator
        } else {
            ctx.vibrator
        }
    }
    private val hasAmplitudeControl = Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && vibrator.hasAmplitudeControl()

    private val soundPool: SoundPool = runCatching {
        SoundPool.Builder()
            .setMaxStreams(8)
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                    .build()
            )
            .build()
    }.getOrElse {
        @Suppress("DEPRECATION")
        SoundPool(8, AudioManager.STREAM_MUSIC, 0)
    }

    private data class Pending(val effect: SoundEffect, val keyCode: Int, val gain: Float)
    @Volatile private var pending: Pending? = null

    private val builtinSoundIds: Map<SoundEffect, IntArray> = runCatching {
        val ctx = appContext
        mapOf(
            // 标准键：4 个音高/共振略有差异的“哒”声变体
            SoundEffect.Standard to intArrayOf(
                soundPool.load(ctx, R.raw.key_click, 1),
                soundPool.load(ctx, R.raw.key_click2, 1),
                soundPool.load(ctx, R.raw.key_click3, 1),
                soundPool.load(ctx, R.raw.key_click4, 1),
            ),
            SoundEffect.SpaceBar to intArrayOf(soundPool.load(ctx, R.raw.key_space, 1)),
            SoundEffect.Delete to intArrayOf(soundPool.load(ctx, R.raw.key_delete, 1)),
            SoundEffect.Return to intArrayOf(soundPool.load(ctx, R.raw.key_return, 1)),
        )
    }.getOrDefault(emptyMap())

    init {
        runCatching {
            soundPool.setOnLoadCompleteListener { _, _, status ->
                val p = pending
                if (p != null && status == 0) {
                    pending = null
                    playBuiltin(p.effect, p.keyCode, p.gain)
                }
            }
        }
    }

    /**
     * 在 Application 启动时调用：提前触发 SoundPool 载入内置按键音，
     * 避免第一次按键盘/第一次试听时音效还没 load 完被吞掉。
     */
    fun warmUp() {
        runCatching { builtinSoundIds.size }
    }

    /**
     * 一次性迁移旧版「开关 + 档位」数值到 0..100 单滑杆。
     * v2（20261228 凌晨）：旧值 音量 0..4=系统 / 5..10=无 / 20较小 / 30适中 / 40较大；
     *      振动 0=系统 / 1=无 / 2较弱 / 3适中 / 4较强。
     * v3（20261228 上午）：按键音默认改为关闭（用户要求默认不响）；并把在 DA 菜单旧滑杆里
     *      误写进振动 prefs 的 0..4 档位值重新规范到 0..100，避免“滑到 3 只剩 3% 强度、完全振不动”。
     */
    fun migratePrefsIfNeeded(sp: SharedPreferences) {
        if (!sp.getBoolean(KEY_FEEDBACK_SLIDER_V2, false)) {
            val oldSound = sp.getInt(KEY_SOUND, 0)
            val newSound = when {
                oldSound <= 10 -> 0
                oldSound <= 40 -> ((20 + (oldSound - 10) * 80 / 30) / 5 * 5).coerceIn(0, 100)
                else -> oldSound.coerceIn(0, 100)
            }
            val oldVib = sp.getInt(KEY_VIBRATE, 0)
            val newVib = normalizeVibrate(oldVib)
            sp.edit()
                .putInt(KEY_SOUND, newSound)
                .putInt(KEY_VIBRATE, newVib)
                .putBoolean(KEY_FEEDBACK_SLIDER_V2, true)
                .apply()
        }
        if (!sp.getBoolean(KEY_FEEDBACK_SLIDER_V3, false)) {
            val vib = normalizeVibrate(sp.getInt(KEY_VIBRATE, 0))
            sp.edit()
                .putInt(KEY_SOUND, 0) // 默认关闭按键音
                .putInt(KEY_VIBRATE, vib)
                .putBoolean(KEY_FEEDBACK_SLIDER_V3, true)
                .apply()
        }
    }

    private fun normalizeVibrate(v: Int): Int = when (v) {
        0, 1 -> 0
        2 -> 35
        3 -> 65
        4 -> 100
        else -> v.coerceIn(0, 100)
    }

    private fun soundGain(volumePercent: Int): Float {
        val t = volumePercent.coerceIn(0, 100) / 100f
        // 保证最小档也明显可听，同时最高档不破音；剩余的媒体音量由系统音量决定。
        return (0.30f + 0.70f * t).coerceIn(0.30f, 1f)
    }

    /** 每个键稳定的基础音高偏移，叠加每次 ±2.5% 抖动 → 键与键有差别、同键也不会机械重复。 */
    private fun keyBaseRate(keyCode: Int): Float {
        if (keyCode == 0) return 1f
        val table = floatArrayOf(0.972f, 1.028f, 0.955f, 1.042f, 0.988f, 1.018f, 0.962f, 1.036f, 1.006f)
        return table[Math.floorMod(keyCode, table.size)]
    }

    private fun playbackRate(effect: SoundEffect, keyCode: Int): Float {
        // 随机音色开关关闭：所有按键固定原音高，不做键位差异与随机抖动。
        if (!soundRandom) return 1f
        val base = if (effect == SoundEffect.Standard) keyBaseRate(keyCode) else 1f
        val jitter = if (effect == SoundEffect.Standard) {
            Random.nextDouble(-0.024, 0.024).toFloat()
        } else {
            Random.nextDouble(-0.012, 0.012).toFloat()
        }
        return (base + jitter).coerceIn(0.92f, 1.08f)
    }

    private fun playBuiltin(effect: SoundEffect, keyCode: Int, gain: Float) {
        val ids = builtinSoundIds[effect] ?: builtinSoundIds[SoundEffect.Standard] ?: return
        val id = if (effect == SoundEffect.Standard && soundRandom) {
            // 键码决定基础变体；关闭随机后固定使用第一个标准音。
            val pick = if (keyCode == 0) 0 else Math.floorMod(keyCode * 31 + 7, ids.size)
            ids[if (pick in ids.indices) pick else 0]
        } else {
            ids[0]
        }
        val rate = playbackRate(effect, keyCode)
        // SoundPool.play 在样本尚未 load 完成时返回 0；先记下待播，load 完成回调再补播一次。
        val played = runCatching {
            soundPool.play(id, gain, gain, 1, 0, rate) != 0
        }.getOrDefault(false)
        if (!played) {
            pending = Pending(effect, keyCode, gain)
        }
    }

    // 自定义打字音效：缓存 MediaPlayer，路径变化时重建，避免每次按键重复创建
    @Volatile
    private var customPlayer: MediaPlayer? = null
    @Volatile
    private var customPlayerPath: String? = null

    private fun playCustomSound(path: String, gain: Float, keyCode: Int) {
        val ctx = appContext
        if (customPlayerPath != path || customPlayer == null) {
            runCatching {
                customPlayer?.release()
                customPlayer = if (File(path).exists()) {
                    MediaPlayer().apply {
                        setAudioAttributes(
                            AudioAttributes.Builder()
                                .setUsage(AudioAttributes.USAGE_MEDIA)
                                .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                                .build()
                        )
                        setDataSource(path)
                        prepare()
                    }
                } else null
                customPlayerPath = path
            }
        }
        runCatching {
            val player = customPlayer ?: return
            val rate = playbackRate(SoundEffect.Standard, keyCode)
            runCatching {
                player.playbackParams = player.playbackParams.setSpeed(rate).setPitch(1f)
            }
            player.setVolume(gain, gain)
            player.seekTo(0)
            player.start()
        }
    }

    /**
     * 触感反馈：0 = 关闭；1..100 映射为时长 22..54ms、振幅 150..255（固定映射，不随机）。
     * API 33+ 使用 USAGE_UNKNOWN（系统「默认」振动强度档）：不再绑定系统「系统触感/点按振动」
     * 开关，关闭该开关时键盘自己的 0..100 滑杆仍然生效；只有滑杆为 0 才关闭。
     */
    fun hapticFeedback(view: View) {
        val strength = vibrationAmplitude
        if (strength <= 0) return
        val t = strength.coerceIn(0, 100) / 100f
        val duration = (22L + 32L * t).toLong().coerceIn(22L, 54L)
        val amplitude = (150 + 105 * t).toInt().coerceIn(150, 255)
        val ok = runCatching {
            val v = vibrator
            if (!v.hasVibrator()) return@runCatching false
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                val effect = if (hasAmplitudeControl) {
                    VibrationEffect.createOneShot(duration, amplitude)
                } else {
                    VibrationEffect.createOneShot(duration, VibrationEffect.DEFAULT_AMPLITUDE)
                }
                val attrs = android.os.VibrationAttributes.Builder()
                    .setUsage(android.os.VibrationAttributes.USAGE_UNKNOWN)
                    .build()
                v.vibrate(effect, attrs)
            } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                val effect = if (hasAmplitudeControl) {
                    VibrationEffect.createOneShot(duration, amplitude)
                } else {
                    VibrationEffect.createOneShot(duration, VibrationEffect.DEFAULT_AMPLITUDE)
                }
                v.vibrate(effect)
            } else {
                @Suppress("DEPRECATION")
                v.vibrate(duration)
            }
            true
        }.getOrDefault(false)
        if (!ok) {
            runCatching {
                val flags = HapticFeedbackConstants.FLAG_IGNORE_VIEW_SETTING or
                    HapticFeedbackConstants.FLAG_IGNORE_GLOBAL_SETTING
                view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP, flags)
            }
        }
    }

    enum class SoundEffect {
        Standard, SpaceBar, Delete, Return
    }

    fun soundEffect(effect: SoundEffect, keyCode: Int = 0) {
        val v = soundOnKeyPress
        if (v <= 0) return
        val gain = soundGain(v)
        // 外观自定义：当前主题配置了自定义打字音效时，优先播放自定义 WAV
        val customWav = (ThemeManager.activeTheme as? com.dadashurufa.ime.shell.data.theme.Theme.Custom)?.customSoundWav
        if (!customWav.isNullOrEmpty() && File(customWav).exists()) {
            playCustomSound(customWav, gain, keyCode)
            return
        }
        playBuiltin(effect, keyCode, gain)
    }

    private const val KEY_SOUND = "key_press_vibration_amplitude"
    private const val KEY_VIBRATE = "key_press_sound_volume"
    private const val KEY_FEEDBACK_SLIDER_V2 = "key_feedback_slider_v2"
    private const val KEY_FEEDBACK_SLIDER_V3 = "key_feedback_slider_v3"
}