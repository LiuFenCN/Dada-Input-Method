

package com.dadashurufa.ime.shell.utils

import android.provider.Settings
import com.dadashurufa.ime.shell.application.Launcher

fun getSecureSettings(name: String): String? {
    return Settings.Secure.getString(Launcher.instance.context.contentResolver, name)
}
