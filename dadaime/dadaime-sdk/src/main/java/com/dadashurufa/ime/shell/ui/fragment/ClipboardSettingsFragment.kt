package com.dadashurufa.ime.shell.ui.fragment

import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.ui.fragment.base.ManagedPreferenceFragment

class ClipboardSettingsFragment: ManagedPreferenceFragment(AppPrefs.getInstance().clipboard)