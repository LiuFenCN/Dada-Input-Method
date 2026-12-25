package com.dadashurufa.ime.shell.ui.fragment

import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.ui.fragment.base.ManagedPreferenceFragment

class HandwritingSettingsFragment: ManagedPreferenceFragment(AppPrefs.getInstance().handwriting)