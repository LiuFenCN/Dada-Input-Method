package com.dadashurufa.ime.shell.ui.fragment

import androidx.preference.Preference
import androidx.preference.PreferenceCategory
import androidx.preference.PreferenceScreen
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.application.CustomConstant
import com.dadashurufa.ime.shell.manager.InputModeSwitcher
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.prefs.behavior.DoublePinyinSchemaMode
import com.dadashurufa.ime.shell.ui.fragment.base.ManagedPreferenceFragment
import com.dadashurufa.ime.shell.utils.addCategory
import com.dadashurufa.ime.shell.view.preference.ManagedPreference
import com.dadashurufa.ime.engine.core.Kernel

class InputSettingsFragment: ManagedPreferenceFragment(AppPrefs.getInstance().input){

    private val chineseFanTi = AppPrefs.getInstance().input.chineseFanTi
    private val emojiInput = AppPrefs.getInstance().input.emojiInput
    private val doublePYSchemaMode = AppPrefs.getInstance().input.doublePYSchemaMode

    private val switchKeyListener = ManagedPreference.OnChangeListener<Boolean> { _, _ ->
        Kernel.nativeUpdateImeOption()
    }
    private val schemaModeListener = ManagedPreference.OnChangeListener<DoublePinyinSchemaMode> { _, mode ->
        val t9 = CustomConstant.isT9DoubleSchema(
            AppPrefs.getInstance().internal.pinyinModeRime.getValue()
        )
        InputModeSwitcher.switchModeForSetting(
            Pair(
                if (t9) InputModeSwitcher.MASK_SKB_LAYOUT_T9_PINYIN
                else InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_PINYIN,
                if (t9) CustomConstant.SCHEMA_ZH_T9_DOUBLE_FLYPY + mode.name
                else CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + mode.name
            )
        )
    }

    private val dpSchemes = listOf(
        DoublePinyinSchemaMode.flypy to R.string.double_pinyin_flypy_plus,
        DoublePinyinSchemaMode.natural to R.string.double_pinyin_natural,
        DoublePinyinSchemaMode.abc to R.string.double_pinyin_abc,
        DoublePinyinSchemaMode.mspy to R.string.double_pinyin_mspy,
        DoublePinyinSchemaMode.sogou to R.string.double_pinyin_sougou,
        DoublePinyinSchemaMode.ziguang to R.string.double_pinyin_ziguang,
        DoublePinyinSchemaMode.shoudao to R.string.double_pinyin_shoudao,
    )

    private fun schemeKey(scheme: DoublePinyinSchemaMode) = "ui_dp_scheme_${scheme.name}"
    private fun otherKey(name: String) = "ui_other_scheme_$name"

    private fun switchTo(layout: Int, rime: String) {
        InputModeSwitcher.switchModeForSetting(Pair(layout, rime))
        refreshSchemeSummaries()
    }

    private fun switchToDouble(scheme: DoublePinyinSchemaMode) {
        AppPrefs.getInstance().input.doublePYSchemaMode.setValue(scheme)
        val t9 = CustomConstant.isT9DoubleSchema(
            AppPrefs.getInstance().internal.pinyinModeRime.getValue()
        )
        switchTo(
            if (t9) InputModeSwitcher.MASK_SKB_LAYOUT_T9_PINYIN
            else InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_PINYIN,
            if (t9) CustomConstant.SCHEMA_ZH_T9_DOUBLE_FLYPY + scheme.name
            else CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + scheme.name
        )
    }

    private fun PreferenceCategory.schemeItem(titleRes: Int, key: String, summaryText: String, onClick: () -> Unit) {
        val pref = Preference(requireContext()).apply {
            this.key = key
            setTitle(titleRes)
            summary = summaryText
            isIconSpaceReserved = false
            isSingleLineTitle = false
            setOnPreferenceClickListener {
                onClick()
                true
            }
        }
        addPreference(pref)
    }

    override fun onPreferenceScreenCreating(screen: PreferenceScreen) {
        // 把「输入方案」三分组（全拼 / 双拼 + 键位方案 / 其他方案）放到输入设置最上方，
        // 对齐 Windows「外观定制 → 输入方案」，原有的中文/英文/表情/符号分组保持在后。
        screen.addCategory(R.string.input_scheme) {
            schemeItem(R.string.input_scheme_full, "ui_scheme_full", getString(R.string.input_scheme_full_desc)) {
                switchTo(InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_PINYIN, CustomConstant.SCHEMA_ZH_QWERTY)
            }
            schemeItem(R.string.input_scheme_double, "ui_scheme_double", getString(R.string.input_scheme_double_desc)) {
                switchToDouble(AppPrefs.getInstance().input.doublePYSchemaMode.getValue())
            }
        }
        screen.addCategory(R.string.double_pinyin_scheme_group) {
            dpSchemes.forEach { (scheme, titleRes) ->
                schemeItem(titleRes, schemeKey(scheme), "") { switchToDouble(scheme) }
            }
        }
        screen.addCategory(R.string.other_input_scheme) {
            schemeItem(R.string.keyboard_name_t9, otherKey("t9"), "") {
                switchTo(InputModeSwitcher.MASK_SKB_LAYOUT_T9_PINYIN, CustomConstant.SCHEMA_ZH_T9)
            }
            schemeItem(R.string.keyboard_name_wubi, otherKey("wubi"), "") {
                switchTo(InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_PINYIN, CustomConstant.SCHEMA_ZH_WUBI)
            }
            schemeItem(R.string.keyboard_name_stroke, otherKey("stroke"), "") {
                switchTo(InputModeSwitcher.MASK_SKB_LAYOUT_STROKE, CustomConstant.SCHEMA_ZH_STROKE)
            }
            schemeItem(R.string.keyboard_name_hand, otherKey("hand"), "") {
                switchTo(InputModeSwitcher.MASK_SKB_LAYOUT_HANDWRITING, CustomConstant.SCHEMA_ZH_HANDWRITING)
            }
        }
    }

    private fun refreshSchemeSummaries() {
        val screen = preferenceScreen ?: return
        val rime = AppPrefs.getInstance().internal.pinyinModeRime.getValue()
        val current = AppPrefs.getInstance().input.doublePYSchemaMode.getValue()
        val currentText = getString(R.string.scheme_current)

        screen.findPreference<Preference>("ui_scheme_full")?.summary =
            if (rime == CustomConstant.SCHEMA_ZH_QWERTY) currentText else getString(R.string.input_scheme_full_desc)

        val isDouble = rime.startsWith(CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY) && rime != CustomConstant.SCHEMA_ZH_DOUBLE_LX17
        val currentName = dpSchemes.firstOrNull { it.first == current }?.let { getString(it.second) } ?: ""
        screen.findPreference<Preference>("ui_scheme_double")?.summary =
            if (isDouble) getString(R.string.scheme_current_with_name, currentName)
            else getString(R.string.input_scheme_double_desc)

        dpSchemes.forEach { (scheme, _) ->
            screen.findPreference<Preference>(schemeKey(scheme))?.summary =
                if (isDouble && rime == CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + scheme) currentText else ""
        }
        screen.findPreference<Preference>(otherKey("t9"))?.summary =
            if (rime == CustomConstant.SCHEMA_ZH_T9) currentText else ""
        screen.findPreference<Preference>(otherKey("wubi"))?.summary =
            if (rime == CustomConstant.SCHEMA_ZH_WUBI) currentText else ""
        screen.findPreference<Preference>(otherKey("stroke"))?.summary =
            if (rime == CustomConstant.SCHEMA_ZH_STROKE) currentText else ""
        screen.findPreference<Preference>(otherKey("hand"))?.summary =
            if (rime == CustomConstant.SCHEMA_ZH_HANDWRITING) currentText else ""
    }

    override fun onResume() {
        super.onResume()
        refreshSchemeSummaries()
    }

    override fun onStart() {
        super.onStart()
        chineseFanTi.registerOnChangeListener(switchKeyListener)
        emojiInput.registerOnChangeListener(switchKeyListener)
        doublePYSchemaMode.registerOnChangeListener(schemaModeListener)
    }

    override fun onStop() {
        super.onStop()
        chineseFanTi.unregisterOnChangeListener(switchKeyListener)
        emojiInput.unregisterOnChangeListener(switchKeyListener)
        doublePYSchemaMode.unregisterOnChangeListener(schemaModeListener)
    }
}