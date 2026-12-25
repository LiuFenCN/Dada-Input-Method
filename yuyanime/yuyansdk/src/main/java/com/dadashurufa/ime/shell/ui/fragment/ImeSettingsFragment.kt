package com.dadashurufa.ime.shell.ui.fragment

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.annotation.DrawableRes
import androidx.annotation.IdRes
import androidx.annotation.StringRes
import androidx.navigation.fragment.findNavController
import androidx.preference.PreferenceCategory
import androidx.preference.PreferenceFragmentCompat
import com.dadashurufa.ime.shell.BuildConfig
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.application.CustomConstant
import com.dadashurufa.ime.shell.utils.addCategory
import com.dadashurufa.ime.shell.utils.addPreference
import androidx.core.net.toUri
import com.dadashurufa.ime.shell.ui.setup.SetupActivity

class ImeSettingsFragment : PreferenceFragmentCompat() {

    private fun PreferenceCategory.addDestinationPreference(
        @StringRes title: Int,
        @DrawableRes icon: Int,
        @IdRes destination: Int
    ) {
        addPreference(title, icon = icon) {
            findNavController().navigate(destination)
        }
    }
    override fun onCreatePreferences(savedInstanceState: Bundle?, rootKey: String?) {
        preferenceScreen = preferenceManager.createPreferenceScreen(requireContext()).apply {
            // 分组与 Windows 设置导航对齐：输入 / 工具 / 其他；
            // 只保留安卓端真实可用的能力（主题、按键效果、手写、全面屏键盘优化等）。
            addCategory(R.string.setting_group_input) {
                isIconSpaceReserved = false

                if (SetupActivity.shouldShowUp()) {
                    addDestinationPreference(
                        R.string.enable_ime,
                        R.drawable.ic_menu_language,
                        R.id.action_settingsFragment_to_setupActivity
                    )
                }
                addDestinationPreference(
                    R.string.setting_ime_input,
                    R.drawable.ic_menu_language,
                    R.id.action_settingsFragment_to_inputSettingsFragment
                )
                addDestinationPreference(
                    R.string.phrase,
                    R.drawable.ic_menu_edit,
                    R.id.action_settingsFragment_to_phraseSettingsFragment
                )
                addDestinationPreference(
                    R.string.setting_ime_keyboard,
                    R.drawable.ic_menu_keyboard,
                    R.id.action_settingsFragment_to_keyboardSettingFragment
                )
                addDestinationPreference(
                    R.string.theme,
                    R.drawable.ic_menu_theme,
                    R.id.action_settingsFragment_to_themeSettingsFragment
                )
                addDestinationPreference(
                    R.string.keyboard_feedback,
                    R.drawable.ic_menu_touch,
                    R.id.action_settingsFragment_to_keyboardFeedbackFragment
                )
                addDestinationPreference(
                    R.string.ime_settings_handwriting,
                    R.drawable.ic_menu_handwriting,
                    R.id.action_settingsFragment_to_handwritingSettingsFragment
                )
                addDestinationPreference(
                    R.string.full_display_keyboard,
                    R.drawable.ic_menu_keyboard_full,
                    R.id.action_settingsFragment_to_fullDisplayKeyboardFragment
                )
            }
            addCategory(R.string.setting_group_tools) {
                isIconSpaceReserved = false
                addDestinationPreference(
                    R.string.clipboard_sync_entry,
                    R.drawable.ic_menu_clipboard,
                    R.id.action_settingsFragment_to_clipboardSettingsFragment
                )
                addDestinationPreference(
                    R.string.device_pairing,
                    R.drawable.ic_menu_language,
                    R.id.action_settingsFragment_to_devicePairingFragment
                )
                addDestinationPreference(
                    R.string.user_dict_manager,
                    R.drawable.ic_menu_edit,
                    R.id.action_settingsFragment_to_userDictSettingsFragment
                )
            }
            addCategory(R.string.setting_group_more) {
                isIconSpaceReserved = false
                addDestinationPreference(
                    R.string.other_settings,
                    R.drawable.ic_menu_more_horiz,
                    R.id.action_settingsFragment_to_otherSettingsFragment
                )
                addPreference(R.string.feedback,"",
                    R.drawable.ic_menu_edit,) {
                    startActivity(Intent(Intent.ACTION_VIEW, CustomConstant.FEEDBACK_TXC_REPO.toUri()))
                }
                addDestinationPreference(
                    R.string.about,
                    R.drawable.ic_menu_feedback,
                    R.id.action_settingsFragment_to_aboutFragment
                )
            }
        }
    }
}