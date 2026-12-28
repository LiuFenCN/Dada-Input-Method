
package com.dadashurufa.ime.shell.prefs

import android.content.SharedPreferences
import android.os.Build
import androidx.annotation.RequiresApi
import androidx.core.content.edit
import androidx.preference.PreferenceManager
import com.dadashurufa.ime.ImeCore
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.application.Launcher
import com.dadashurufa.ime.shell.application.CustomConstant
import com.dadashurufa.ime.shell.manager.InputModeSwitcher
import com.dadashurufa.ime.shell.prefs.behavior.ClipboardLayoutMode
import com.dadashurufa.ime.shell.prefs.behavior.DoublePinyinSchemaMode
import com.dadashurufa.ime.shell.prefs.behavior.FullDisplayCenterMode
import com.dadashurufa.ime.shell.prefs.behavior.FullDisplayKeyMode
import com.dadashurufa.ime.shell.prefs.behavior.HalfWidthSymbolsMode
import com.dadashurufa.ime.shell.prefs.behavior.KeyboardOneHandedMod
import com.dadashurufa.ime.shell.prefs.behavior.PageKeyMode
import com.dadashurufa.ime.shell.prefs.behavior.VoiceLanguage
import com.dadashurufa.ime.shell.utils.DevicesUtils
import com.dadashurufa.ime.shell.view.preference.ManagedPreference


class AppPrefs(private val sharedPreferences: SharedPreferences) {

    inner class Internal : ManagedPreferenceInternal(sharedPreferences) {
        val pinyinModeRime = string("input_method_pinyin_mode_rime", CustomConstant.SCHEMA_ZH_T9) //拼音输入模式记录，记录引擎
        val inputDefaultMode = int("input_default_method_mode", InputModeSwitcher.MODE_T9_CHINESE)   //默认输入法类型
        val inputMethodPinyinMode = int("input_method_pinyin_mode", InputModeSwitcher.MODE_T9_CHINESE)  // 保存中文输入法类型
        val dataDictVersion = int("rime_dict_data_version", 0)  //缓存rime词库版本号,用于校验是否覆盖词库文件
        val keyboardHeightRatio = float("keyboard_height_ratio", 0.3f)     //键盘高度比例
        val keyboardHeightRatioLandscape = float("keyboard_height_ratio_landscape", 0.5f)     //键盘高度比例:横屏
        val candidatesHeightRatio = float("candidates_height_ratio", 0.035f)     //候选词栏高度比例
        val candidatesHeightRatioLandscape = float("candidates_height_ratio_landscape", 0.06f)     //候选词栏高度比例:横屏
        val keyboardModeFloat = bool("keyboard_mode_float", false)     // 悬浮模式
        val keyboardModeFloatLandscape = bool("keyboard_mode_float_landscape", false)// 悬浮模式:横屏
        val keyboardBottomPaddingFloat = int("keyboard_padding_bottom", DevicesUtils.dip2px(100))     //竖屏悬浮模式底边距
        val keyboardRightPaddingFloat = int("keyboard_padding_right", DevicesUtils.dip2px(20))     //竖屏悬浮模式右边距
        val keyboardBottomPaddingLandscapeFloat = int("keyboard_padding_bottom_landscape", DevicesUtils.dip2px(50))     //横屏悬浮模式底边距
        val keyboardRightPaddingLandscapeFloat = int("keyboard_padding_right_landscape", DevicesUtils.dip2px(20))     //横屏悬浮模式右边距
        val keyboardBottomPadding = int("keyboard_padding_bottom_normal", DevicesUtils.dip2px(0))     //竖屏非悬浮底边距
        val keyboardRightPadding = int("keyboard_padding_right_normal", DevicesUtils.dip2px(0))     //竖屏非悬浮右边距
        val clipboardUpdateTime = long("clipboard_update_time", 0)     //剪切板更新时间
        val clipboardUpdateContent = string("clipboard_update_content","")     //剪切板更新内容
        val fullDisplayKeyboardEnable = bool("full_display_keyboard_enable", false)     //全面屏键盘优化（默认关闭）
        val fullDisplayKeyModeLeft = string("full_display_key_mode_left", FullDisplayKeyMode.SwitchIme.name)     //全面屏键盘优化:左键盘
        val fullDisplayKeyModeRight = string("full_display_key_mode_right", FullDisplayKeyMode.Clipboard.name)     //全面屏键盘优化：右键盘
        val fullDisplayCenterMode = string("full_display_center_mode", FullDisplayCenterMode.MoveCursor.name)     //全面屏键盘优化：中间区域

        val soundOnKeyPress = int("key_press_vibration_amplitude",0)     //按键音量
        val vibrationAmplitude = int("key_press_sound_volume", 0)     //触感强度
        val soundRandom = bool("key_press_sound_random", true)        //按键音量随机音色开关（默认开）

        val privacyPolicySure = bool("privacy_policy_sure", false) //是否同意隐私政策
    }

    inner class Input : ManagedPreferenceCategory(R.string.setting_ime_input, sharedPreferences) {

        val titleChinese = category(R.string.chinese_input_setting)

        val chineseFanTi = switch(
            R.string.setting_jian_fan, "chinese_jian_fan_enable", false
        )

        // 双拼键位方案：由「输入设置 → 输入方案」的自定义卡片渲染（全拼 / 双拼 + 键位方案 / 其他方案），
        // 这里只注册偏好本体，不再自动生成一个平铺的 ListPreference，避免与 Win 输入方案分类不一致。
        val doublePYSchemaMode = ManagedPreference.PStringLike(
            sharedPreferences,
            "double_pinyin_schema_mode",
            DoublePinyinSchemaMode.flypy,
            DoublePinyinSchemaMode
        ).also { it.register() }

        val chinesePrediction = switch(
            R.string.chinese_association, "chinese_association_enable", true
        )

        val chinesePredictionDate = switch(
            R.string.chinese_association_date, "chinese_association_date_enable", true
        )

        // 快捷翻译：候选第 2 位直翻，同时允许连续三次空格翻译整段文本。
        val quickTranslate = switch(
            R.string.quick_translate, "quick_translate_enable", true
        )

        // 拼音组字串显示位置：默认直接写入应用输入框（iOS / 主流输入法习惯）；
        // 关闭后改为显示在候选栏。英文输入始终直接写入输入框，不受此开关影响。
        val pinyinInInput = switch(
            R.string.pinyin_in_input, "pinyin_in_input_enable", true
        )

        // E6 翻页键自定义（实体键盘）：逗号/句号 或 方括号 翻页候选。
        // 【v287 设置归类】它管的是"候选翻页"，跟符号输入没关系 —— 原先挂在
        // 「符号」分类下面，用户要在符号页里找一个候选相关的开关，找不到。
        val pageKeyMode = list(
            R.string.setting_page_key_mode,
            "page_key_mode",
            PageKeyMode.NONE,
            PageKeyMode,
            listOf(
                PageKeyMode.NONE,
                PageKeyMode.COMMA_PERIOD,
                PageKeyMode.BRACKET
            ),
            listOf(
                R.string.page_key_none,
                R.string.page_key_comma_period,
                R.string.page_key_bracket
            )
        )

        val titleEnglish = category(R.string.EnglishInput)

        //输出英文单词:英文补全
        val abcSearchEnglishCell = switch(
            R.string.search_english_cell, "search_english_cell_enable", true
        )

        // 英文首字母自动大写（默认关）：开启后英文候选/组字串的首字母自动大写。
        // 用户 2026-11-16 定案：这个行为必须能关，且默认就是关的 ——
        // 之前由于引擎侧 charCase 粘住，表现为"关不掉的自动大写"，现已修根因，
        // 这里把它降级成一个可选功能。
        val abcAutoCapitalize = switch(
            R.string.abc_auto_capitalize, "abc_auto_capitalize_enable", false
        )

        val abcSpaceAuto = switch(
            R.string.space_auto, "abc_space_auto_enable", false
        ){
            abcSearchEnglishCell.getValue()
        }

        val titleEmoji = category(R.string.emoji_setting)
        val emojiInput = switch(
            R.string.emoji_input, "emoji_input_enable", true
        )

        val titleSymbol = category(R.string.symbol_setting)
        val symbolPairInput = switch(
            R.string.symbol_pair_input, "symbol_pair_input_enable", true
        )
    }

    inner class KeyboardSetting : ManagedPreferenceCategory(R.string.setting_ime_keyboard, sharedPreferences) {

        // 【v287 设置归类】原来 14 个开关平铺在一起，外观（字号/气泡）、手感（长按/
        // 双击/空格移动光标）、实体键盘（数字行/外接键盘）混在一屏，找一个开关要
        // 从头扫到尾。按"外观 / 行为 / 实体键盘"三组分开，组内再按使用频率排序。

        val titleKeyboardAppearance = category(R.string.keyboard_appearance_setting)

        val candidateTextSize = int(
            R.string.candidate_size_input_setting,
            "candidate_size",
            55,
            25,
            100,
            "%",
            defaultLabel = R.string.system_default
        )

        val keyboardBalloonShow = switch(R.string.keypopup_input_settings, "keyboard_balloon_show_enable", false)

        val titleKeyboardBehavior = category(R.string.keyboard_behavior_setting)

        val longPressTimeout = int(
            R.string.long_press_timeout,
            "long_press_timeout",
            400,
            100,
            700,
            "毫秒",
            50,
            defaultLabel = R.string.number_400_ms
        )

        val keyboardDoubleInputKey = switch(R.string.keyboard_double_input_key, "keyboard_double_input_pinyin_enable", true)

        val keyboardMnemonic = switch(R.string.keyboard_mnemonic_show, "keyboard_mnemonic_show_enable", false)

        val spaceSwipeMoveCursor = switch(R.string.space_swipe_move_cursor, "space_swipe_move_cursor", true)

        val spaceSwipeMoveCursorSpeed = int(
            R.string.swipe_move_cursor_speed,
            "swipe_move_cursor_speed",
            10,
            1,
            50,
            "px"
        )

        val oneHandedModSwitch = switch(R.string.keyboard_one_handed_mod, "keyboard_one_handed_mod_enable", false)

        val oneHandedMod = list(
            R.string.keyboard_one_handed_mod,
            "keyboard_one_handed_mod",
            KeyboardOneHandedMod.LEFT,
            KeyboardOneHandedMod,
            listOf(
                KeyboardOneHandedMod.LEFT,
                KeyboardOneHandedMod.RIGHT
            ),
            listOf(
                R.string.keyboard_one_handed_mod_left,
                R.string.keyboard_one_handed_mod_right
            )
        ) {
            oneHandedModSwitch.getValue()
        }

        val halfWidthSymbolsMode = list(
            R.string.half_width_symbols_tips,
            "half_width_symbols_tips",
            HalfWidthSymbolsMode.All,
            HalfWidthSymbolsMode,
            listOf(
                HalfWidthSymbolsMode.All,
                HalfWidthSymbolsMode.OnlyUsed,
                HalfWidthSymbolsMode.None
            ),
            listOf(
                R.string.half_width_symbols_tips_all,
                R.string.half_width_symbols_tips_only_used,
                R.string.half_width_symbols_tips_none
            )
        )

        // 锁定英语键盘:锁定后，切换到英语键盘，下次弹出键盘使用英语模式
        val keyboardLockEnglish = switch(R.string.keyboard_menu_lock_english, "keyboard_menu_lock_english_enable", false)

        val titleKeyboardPhysical = category(R.string.keyboard_physical_setting)

        val abcNumberLine = switch(R.string.engish_full_keyboard, "keyboard_abc_number_line_enable", false)

        val showVirtualKeyboardOnPhysicalKeyboard = switch(R.string.show_virtual_keyboard_with_external, "show_virtual_keyboard_with_external", false)
    }
    inner class Voice : ManagedPreferenceCategory(R.string.setting_ime_input, sharedPreferences) {
        val voiceInputEnabled = switch(
            R.string.voice_input_enable,
            "voice_input_enable",
            true,
            R.string.voice_input_enable_summary
        )
        val voicePartialResults = switch(
            R.string.voice_partial_results,
            "voice_partial_results",
            true,
            R.string.voice_partial_results_summary
        ) { voiceInputEnabled.getValue() }
        val voiceLanguage = list(
            R.string.voice_input_language,
            "voice_input_language",
            VoiceLanguage.SYSTEM,
            VoiceLanguage,
            listOf(VoiceLanguage.SYSTEM, VoiceLanguage.ZH_CN, VoiceLanguage.EN_US),
            listOf(
                R.string.voice_language_system,
                R.string.voice_language_zh_cn,
                R.string.voice_language_en_us
            )
        ) { voiceInputEnabled.getValue() }
    }

    inner class Other : ManagedPreferenceCategory(R.string.setting_ime_other, sharedPreferences) {
        val imeHideIcon = switch(R.string.ime_hide_icon, "ime_hide_icon_enable", false, R.string.ime_hide_icon_tips)
    }

    inner class Handwriting : ManagedPreferenceCategory(R.string.setting_ime_input, sharedPreferences) {


        val handWritingWidth = int(
            R.string.paint_thickness,
            "hand_writing_width",
            35,
            0,
            100,
            "%",
            defaultLabel = R.string.system_default
        )

        val handWritingSpeed = int(
            R.string.discern_sensitive,
            "hand_writing_speed",
            500,
            300,
            1300,
            "毫秒",
            100,
            defaultLabel = R.string.number_500_ms
        )
    }

    inner class Clipboard : ManagedPreferenceCategory(R.string.clipboard, sharedPreferences) {
        val clipboardListening = switch(R.string.clipboard_listening, "clipboard_enable", true)
        val clipboardHistoryLimit = int(
            R.string.clipboard_limit,
            "clipboard_limit",
            50,
            10,
            110,
            "条",
            10,
            defaultLabel = R.string.num_50
        ) { clipboardListening.getValue() }
        val clipboardSuggestion = switch(
            R.string.clipboard_suggestion, "clipboard_suggestion", true
        ) { clipboardListening.getValue() }
        // 跨设备剪贴板同步：复制文本→广播到局域网其他设备；收到其他设备剪贴板→写本地剪贴板。
        // 仅在已配对至少一台设备时可开启（无配对设备时禁用并提示先配对）。
        val clipboardSync = switch(
            R.string.clipboard_sync, "clipboard_sync", true,
            R.string.clipboard_sync_need_pairing
        ) {
            clipboardListening.getValue() && ImeCore.hasPairedDeviceSafe()
        }
        val clipboardItemTimeout = int(
            R.string.clipboard_suggestion_timeout,
            "clipboard_item_timeout",
            30,
            10,
            200,
            "秒"
        ) { clipboardListening.getValue() && clipboardSuggestion.getValue() }

        val clipboardLayoutCompact = list(
            R.string.clipboard_layout_compact_mode,
            "clipboard_layout_mode",
            ClipboardLayoutMode.ListView,
            ClipboardLayoutMode,
            listOf(
                ClipboardLayoutMode.ListView,
                ClipboardLayoutMode.GridView,
                ClipboardLayoutMode.FlexboxView
            ),
            listOf(
                R.string.clipboard_layout_mode_list,
                R.string.clipboard_layout_mode_grid,
                R.string.clipboard_layout_mode_flexbox
            )
        ) {
            clipboardListening.getValue()
        }
    }

    private val providers = mutableListOf<ManagedPreferenceProvider>()

    fun <T : ManagedPreferenceProvider> registerProvider(
        providerF: (SharedPreferences) -> T
    ): T {
        val provider = providerF(sharedPreferences)
        providers.add(provider)
        return provider
    }

    private fun <T : ManagedPreferenceProvider> T.register() = this.apply {
        registerProvider { this }
    }


    val internal = Internal().register()
    val voice = Voice().register()
    val handwriting = Handwriting().register()
    val input = Input().register()
    val clipboard = Clipboard().register()
    val keyboardSetting = KeyboardSetting().register()
    val other = Other().register()

    private val onSharedPreferenceChangeListener =
        SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
            providers.forEach {
                it.managedPreferences[key]?.fireChange()
            }
        }

    @RequiresApi(Build.VERSION_CODES.N)
    fun syncToDeviceEncryptedStorage() {
        val ctx = Launcher.instance.context.createDeviceProtectedStorageContext()
        val sp = PreferenceManager.getDefaultSharedPreferences(ctx)
        sp.edit {
            internal.managedPreferences.forEach {
                it.value.putValueTo(this@edit)
            }

            input.managedPreferences.forEach {
                it.value.putValueTo(this@edit)
            }
            voice.managedPreferences.forEach {
                it.value.putValueTo(this@edit)
            }
            handwriting.managedPreferences.forEach {
                it.value.putValueTo(this@edit)
            }
            clipboard.managedPreferences.forEach {
                it.value.putValueTo(this@edit)
            }
            keyboardSetting.managedPreferences.forEach {
                it.value.putValueTo(this@edit)
            }
            other.managedPreferences.forEach {
                it.value.putValueTo(this@edit)
            }
        }
    }
    companion object {
        private var instance: AppPrefs? = null

        /**
         * MUST call before use
         */
        fun init(sharedPreferences: SharedPreferences) {
            if (instance != null)
                return
            instance = AppPrefs(sharedPreferences)
            sharedPreferences.registerOnSharedPreferenceChangeListener(getInstance().onSharedPreferenceChangeListener)
        }

        fun getInstance() = instance!!
    }
}