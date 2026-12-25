package com.dadashurufa.ime.shell.ui.activity

import android.annotation.SuppressLint
import android.content.ComponentName
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Color
import android.net.Uri
import android.os.Bundle
import android.provider.Settings
import android.view.ViewGroup
import android.webkit.JavascriptInterface
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.updateLayoutParams
import com.dadashurufa.ime.DecoderNative
import com.dadashurufa.ime.engine.PhraseStore
import com.dadashurufa.ime.engine.core.Kernel
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.application.CustomConstant
import com.dadashurufa.ime.shell.keyboard.KeyboardManager
import com.dadashurufa.ime.shell.manager.InputModeSwitcher
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.prefs.behavior.DoublePinyinSchemaMode
import com.dadashurufa.ime.shell.service.ImeService
import com.dadashurufa.ime.shell.ui.setup.SetupActivity
import com.dadashurufa.ime.shell.utils.KeyboardLoaderUtil
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference

/**
 * 安卓设置 WebView 壳（换壳第二阶段）：
 * 主页 / 输入设置 / 键盘设置 / 常用语由同一份自包含 HTML 渲染，视觉与 Win 设置对齐；
 * 主题（带实时键盘预览）、剪贴板、设备配对、词库等仍跳转既有原生页，后续逐页迁移。
 */
@SuppressLint("SetJavaScriptEnabled")
open class WebSettingsActivity : AppCompatActivity() {

    private lateinit var webView: WebView
    private lateinit var root: FrameLayout

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        // 保留原有首次隐私确认 / 启用引导流程
        val prefs = AppPrefs.getInstance()
        if (!prefs.internal.privacyPolicySure.getValue()) {
            startActivity(Intent(this, SettingsActivity::class.java))
            finish()
            return
        }
        if (SetupActivity.shouldShowUp()) {
            startActivity(Intent(this, SetupActivity::class.java))
        }

        val dark = (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
            Configuration.UI_MODE_NIGHT_YES
        val bg = if (dark) Color.BLACK else Color.rgb(242, 242, 247)

        root = FrameLayout(this).apply { setBackgroundColor(bg) }
        webView = WebView(this).apply {
            setBackgroundColor(Color.TRANSPARENT)
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = true
            settings.allowFileAccess = true
            settings.allowContentAccess = false
            settings.allowFileAccessFromFileURLs = false
            settings.allowUniversalAccessFromFileURLs = false
            settings.builtInZoomControls = false
            settings.displayZoomControls = false
            settings.textZoom = 100
            settings.setSupportZoom(false)
            webViewClient = object : WebViewClient() {
                override fun shouldOverrideUrlLoading(view: WebView?, request: WebResourceRequest?): Boolean {
                    return true // 全部交互走 JS Bridge，不跳转外部页面
                }
            }
            addJavascriptInterface(Bridge(this@WebSettingsActivity), "DadaSettings")
        }
        root.addView(
            webView,
            FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        )
        setContentView(root)
        ViewCompat.setOnApplyWindowInsetsListener(root) { _, insets ->
            val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.ime())
            root.updateLayoutParams<FrameLayout.LayoutParams> {
                leftMargin = bars.left
                rightMargin = bars.right
                topMargin = bars.top
                bottomMargin = bars.bottom
            }
            insets
        }

        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                if (webView.canGoBack()) webView.goBack() else {
                    isEnabled = false
                    onBackPressedDispatcher.onBackPressed()
                }
            }
        })

        webView.loadUrl("file:///android_asset/settings/index.html")
    }

    override fun onResume() {
        super.onResume()
        if (::webView.isInitialized) {
            root.setBackgroundColor(
                if ((resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
                    Configuration.UI_MODE_NIGHT_YES
                ) Color.BLACK else Color.rgb(242, 242, 247)
            )
            webView.evaluateJavascript("window.dadaRefresh && window.dadaRefresh()", null)
        }
    }

    override fun onDestroy() {
        if (::webView.isInitialized) {
            webView.removeJavascriptInterface("DadaSettings")
            webView.destroy()
        }
        super.onDestroy()
    }

    private fun <T> onUi(block: () -> T): T {
        if (android.os.Looper.myLooper() == android.os.Looper.getMainLooper()) return block()
        val latch = CountDownLatch(1)
        val ref = AtomicReference<T>()
        runOnUiThread {
            try {
                ref.set(block())
            } catch (t: Throwable) {
                ref.set(null as T)
            } finally {
                latch.countDown()
            }
        }
        latch.await(2, TimeUnit.SECONDS)
        return ref.get()
    }

    inner class Bridge(private val activity: WebSettingsActivity) {
        private val prefs get() = AppPrefs.getInstance()

        private val boolKeys = listOf(
            "chinese_jian_fan_enable" to false,
            "chinese_association_enable" to true,
            "chinese_association_date_enable" to true,
            "search_english_cell_enable" to true,
            "abc_auto_capitalize_enable" to false,
            "abc_space_auto_enable" to false,
            "emoji_input_enable" to true,
            "symbol_pair_input_enable" to true,
            "keyboard_balloon_show_enable" to false,
            "keyboard_double_input_pinyin_enable" to true,
            "keyboard_mnemonic_show_enable" to false,
            "space_swipe_move_cursor" to true,
            "keyboard_one_handed_mod_enable" to false,
            "keyboard_menu_lock_english_enable" to false,
            "keyboard_abc_number_line_enable" to false,
            "show_virtual_keyboard_with_external" to false,
        )
        private val intKeys = listOf(
            "candidate_size" to 55,
            "long_press_timeout" to 400,
            "swipe_move_cursor_speed" to 10,
        )
        private val stringKeys = listOf(
            "page_key_mode" to "NONE",
            "half_width_symbols_tips" to "All",
            "keyboard_one_handed_mod" to "LEFT",
        )
        private val keyboardKeys = setOf(
            "keyboard_balloon_show_enable",
            "keyboard_double_input_pinyin_enable",
            "keyboard_mnemonic_show_enable",
            "space_swipe_move_cursor",
            "swipe_move_cursor_speed",
            "keyboard_one_handed_mod_enable",
            "keyboard_one_handed_mod",
            "half_width_symbols_tips",
            "keyboard_menu_lock_english_enable",
            "keyboard_abc_number_line_enable",
            "show_virtual_keyboard_with_external",
            "candidate_size",
            "long_press_timeout",
        )

        private val sp get() = androidx.preference.PreferenceManager
            .getDefaultSharedPreferences(activity)

        @JavascriptInterface
        fun getState(): String {
            val json = JSONObject()
            val rime = sp.getString("input_method_pinyin_mode_rime", CustomConstant.SCHEMA_ZH_T9) ?: ""
            val dp = sp.getString("double_pinyin_schema_mode", DoublePinyinSchemaMode.flypy.name)
                ?: DoublePinyinSchemaMode.flypy.name
            val scheme = when {
                rime == CustomConstant.SCHEMA_ZH_QWERTY -> "full"
                rime.startsWith(CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY) &&
                    rime != CustomConstant.SCHEMA_ZH_DOUBLE_LX17 -> "double"
                rime == CustomConstant.SCHEMA_ZH_WUBI -> "wubi"
                rime == CustomConstant.SCHEMA_ZH_T9 -> "t9"
                rime == CustomConstant.SCHEMA_ZH_STROKE -> "stroke"
                rime == CustomConstant.SCHEMA_ZH_HANDWRITING -> "hand"
                else -> "t9"
            }
            json.put("scheme", scheme)
            json.put("doubleScheme", dp)
            json.put("rime", rime)
            json.put("dark", (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
                Configuration.UI_MODE_NIGHT_YES)
            val isDefault = com.dadashurufa.ime.shell.utils.InputMethodUtil.isSelected()
            json.put("isDefault", isDefault)
            json.put("imeName", "哒哒输入法")
            try {
                val pkg = packageManager.getPackageInfo(packageName, 0)
                json.put("version", pkg.versionName ?: "")
            } catch (_: Throwable) {
                json.put("version", "")
            }

            val p = JSONObject()
            for ((k, d) in boolKeys) p.put(k, sp.getBoolean(k, d))
            for ((k, d) in intKeys) p.put(k, sp.getInt(k, d))
            for ((k, d) in stringKeys) p.put(k, sp.getString(k, d) ?: d)
            json.put("prefs", p)
            json.put("phraseCount", PhraseStore.all().size)
            return json.toString()
        }

        @JavascriptInterface
        fun setPref(key: String, value: String): Boolean {
            val boolDefault = boolKeys.firstOrNull { it.first == key }?.second
            val intDefault = intKeys.firstOrNull { it.first == key }?.second
            val stringDefault = stringKeys.firstOrNull { it.first == key }?.second
            val editor = sp.edit()
            when {
                boolDefault != null -> {
                    editor.putBoolean(key, value == "true" || value == "1")
                }
                intDefault != null -> {
                    editor.putInt(key, value.toFloatOrNull()?.toInt() ?: intDefault)
                }
                stringDefault != null -> {
                    editor.putString(key, value)
                }
                else -> return false
            }
            editor.apply()
            activity.runOnUiThread {
                try {
                    if (key in setOf(
                            "chinese_jian_fan_enable",
                            "emoji_input_enable",
                            "symbol_pair_input_enable",
                            "abc_auto_capitalize_enable",
                            "abc_space_auto_enable",
                            "search_english_cell_enable",
                        )
                    ) {
                        Kernel.nativeUpdateImeOption()
                    }
                    if (key in keyboardKeys) {
                        KeyboardLoaderUtil.instance.clearKeyboardMap()
                        KeyboardManager.instance.clearKeyboard()
                    }
                } catch (_: Throwable) {
                }
            }
            return true
        }

        @JavascriptInterface
        fun setScheme(scheme: String): Boolean {
            return onUi {
                val pair = when (scheme) {
                    "full" -> Pair(
                        InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_PINYIN,
                        CustomConstant.SCHEMA_ZH_QWERTY
                    )
                    "double" -> Pair(
                        InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_PINYIN,
                        CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + sp.getString(
                            "double_pinyin_schema_mode",
                            DoublePinyinSchemaMode.flypy.name
                        )
                    )
                    "t9" -> Pair(
                        InputModeSwitcher.MASK_SKB_LAYOUT_T9_PINYIN,
                        CustomConstant.SCHEMA_ZH_T9
                    )
                    "wubi" -> Pair(
                        InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_PINYIN,
                        CustomConstant.SCHEMA_ZH_WUBI
                    )
                    "stroke" -> Pair(
                        InputModeSwitcher.MASK_SKB_LAYOUT_STROKE,
                        CustomConstant.SCHEMA_ZH_STROKE
                    )
                    "hand" -> Pair(
                        InputModeSwitcher.MASK_SKB_LAYOUT_HANDWRITING,
                        CustomConstant.SCHEMA_ZH_HANDWRITING
                    )
                    else -> return@onUi false
                }
                InputModeSwitcher.switchModeForSetting(pair)
                try {
                    Kernel.nativeUpdateImeOption()
                } catch (_: Throwable) {
                }
                true
            } ?: false
        }

        @JavascriptInterface
        fun setDoubleScheme(name: String): Boolean {
            val mode = try {
                DoublePinyinSchemaMode.valueOf(name)
            } catch (_: Throwable) {
                return false
            }
            return onUi {
                prefs.input.doublePYSchemaMode.setValue(mode)
                prefs.input.doublePYSchemaMode.fireChange()
                InputModeSwitcher.switchModeForSetting(
                    Pair(
                        InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_PINYIN,
                        CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + mode.name
                    )
                )
                try {
                    Kernel.nativeUpdateImeOption()
                } catch (_: Throwable) {
                }
                true
            } ?: false
        }

        @JavascriptInterface
        fun phrasesList(): String {
            val arr = JSONArray()
            for (p in PhraseStore.all()) {
                val o = JSONObject()
                o.put("text", p.text)
                o.put("keyword", p.keyword)
                arr.put(o)
            }
            return arr.toString()
        }

        @JavascriptInterface
        fun phraseAdd(text: String, keyword: String): Boolean {
            return onUi {
                PhraseStore.add(text, keyword)
                true
            } ?: false
        }

        @JavascriptInterface
        fun phraseUpdate(index: Int, text: String, keyword: String): Boolean {
            return onUi {
                PhraseStore.update(index, text, keyword)
                true
            } ?: false
        }

        @JavascriptInterface
        fun phraseRemove(index: Int): Boolean {
            return onUi {
                PhraseStore.removeAt(index)
                true
            } ?: false
        }

        @JavascriptInterface
        fun pinyinHead(text: String): String =
            runCatching { DecoderNative.pinyinHeadSafe(text, 4) }.getOrDefault("")

        @JavascriptInterface
        fun openNative(page: String): Boolean {
            val dest = when (page) {
                "theme" -> R.id.themeFragment
                "feedback" -> R.id.keyboardFeedbackFragment
                "handwriting" -> R.id.handwritingSettingsFragment
                "fulldisplay" -> R.id.fullDisplayKeyboardFragment
                "clipboard" -> R.id.clipboardSettingsFragment
                "pair" -> R.id.devicePairingFragment
                "userdict" -> R.id.userDictSettingsFragment
                "other" -> R.id.otherSettingsFragment
                "about" -> R.id.aboutFragment
                "input" -> R.id.inputSettingsFragment
                "keyboard" -> R.id.keyboardSettingFragment
                "phrases" -> R.id.phraseSettingsFragment
                else -> return false
            }
            activity.runOnUiThread {
                val intent = Intent(activity, SettingsActivity::class.java).apply {
                    putExtra(SettingsActivity.EXTRA_DEST_ID, dest)
                }
                activity.startActivity(intent)
            }
            return true
        }

        @JavascriptInterface
        fun openSetup(): Boolean {
            activity.runOnUiThread {
                activity.startActivity(Intent(activity, SetupActivity::class.java))
            }
            return true
        }

        @JavascriptInterface
        fun openUrl(url: String): Boolean {
            if (!url.startsWith("https://") && !url.startsWith("http://")) return false
            activity.runOnUiThread {
                runCatching {
                    activity.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
                }
            }
            return true
        }
    }
}