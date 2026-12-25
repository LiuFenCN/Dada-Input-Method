package com.dadashurufa.ime.shell.utils

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Build
import android.provider.Settings
import com.dadashurufa.ime.shell.application.Launcher
import com.dadashurufa.ime.shell.service.ImeService

object InputMethodUtil {

    @JvmField
    val serviceName: String = ImeService::class.java.name

    @JvmField
    val componentName: String =
        ComponentName(Launcher.instance.context, ImeService::class.java).flattenToShortString()

    fun isEnabled(): Boolean {
        return Launcher.instance.context.inputMethodManager.enabledInputMethodList.any {
            it.packageName == Launcher.instance.context.packageName && it.serviceName == serviceName
        }
    }

    fun isSelected(): Boolean {
        val ctx = Launcher.instance.context
        val pkg = ctx.packageName
        val info = ctx.inputMethodManager.currentInputMethodInfo
        if (info != null && info.packageName == pkg && info.serviceName.endsWith("ImeService")) {
            return true
        }
        val raw = getSecureSettings(Settings.Secure.DEFAULT_INPUT_METHOD) ?: return false
        if (raw == componentName || raw == "$pkg/$serviceName") return true
        val cn = ComponentName.unflattenFromString(raw) ?: return false
        return cn.packageName == pkg &&
            (cn.className == serviceName || cn.className.endsWith("ImeService"))
    }

    fun startSettingsActivity(context: Context) =
        context.startActivity(Intent(Settings.ACTION_INPUT_METHOD_SETTINGS).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        })

    fun showPicker() = Launcher.instance.context.inputMethodManager.showInputMethodPicker()
}