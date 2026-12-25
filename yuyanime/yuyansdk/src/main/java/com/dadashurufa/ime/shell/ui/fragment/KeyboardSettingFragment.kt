package com.dadashurufa.ime.shell.ui.fragment

import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton
import com.dadashurufa.ime.shell.ui.fragment.base.ManagedPreferenceFragment
import com.dadashurufa.ime.shell.utils.KeyboardLoaderUtil
import com.dadashurufa.ime.shell.keyboard.KeyboardManager

class KeyboardSettingFragment : ManagedPreferenceFragment(AppPrefs.getInstance().keyboardSetting){

    override fun onStop() {
        super.onStop()
        EnvironmentSingleton.instance.initData()
        KeyboardLoaderUtil.instance.clearKeyboardMap()
        KeyboardManager.instance.clearKeyboard()
    }
}