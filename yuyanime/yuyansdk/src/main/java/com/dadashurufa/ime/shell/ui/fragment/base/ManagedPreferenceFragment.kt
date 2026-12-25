
package com.dadashurufa.ime.shell.ui.fragment.base

import android.os.Build
import android.os.Bundle
import androidx.annotation.CallSuper
import androidx.lifecycle.lifecycleScope
import androidx.preference.Preference
import androidx.preference.PreferenceScreen
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.prefs.ManagedPreferenceProvider
import com.dadashurufa.ime.shell.prefs.ManagedPreferenceVisibilityEvaluator
import kotlinx.coroutines.launch

abstract class ManagedPreferenceFragment(private vararg val preferenceProvider: ManagedPreferenceProvider) :
    CsPreferenceFragment() {

    private val evaluator = ManagedPreferenceVisibilityEvaluator(*preferenceProvider) {
        lifecycleScope.launch {
            it.forEach { (key, enable) ->
                findPreference<Preference>(key)?.isEnabled = enable
            }
        }
    }

    open fun onPreferenceUiCreated(screen: PreferenceScreen) {}

    /** 子类可在托管分组之前追加自定义分组（用于与其它端对齐的固定入口）。 */
    open fun onPreferenceScreenCreating(screen: PreferenceScreen) {}

    @CallSuper
    override fun onCreatePreferences(savedInstanceState: Bundle?, rootKey: String?) {
        evaluator.evaluateVisibility()
        preferenceScreen =
            preferenceManager.createPreferenceScreen(preferenceManager.context).also { screen ->
                onPreferenceScreenCreating(screen)
                for (provider in preferenceProvider) {
                    provider.createUi(screen)
                }
                onPreferenceUiCreated(screen)
            }
    }

    override fun onStop() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            AppPrefs.getInstance().syncToDeviceEncryptedStorage()
        }
        super.onStop()
    }

    override fun onDestroy() {
        evaluator.destroy()
        super.onDestroy()
    }
}