
package com.dadashurufa.ime.shell.ui.activity

import androidx.lifecycle.MutableLiveData
import androidx.lifecycle.ViewModel
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.application.Launcher

class SettingsViewModel : ViewModel() {

    val toolbarTitle = MutableLiveData(Launcher.instance.context.getString(R.string.input_methods))

    val toolbarShadow = MutableLiveData(true)

    fun enableToolbarShadow() {
        toolbarShadow.value = true
    }

    fun disableToolbarShadow() {
        toolbarShadow.value = false
    }

    override fun onCleared() {
    }
}