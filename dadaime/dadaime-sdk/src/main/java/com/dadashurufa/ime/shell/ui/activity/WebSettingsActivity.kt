package com.dadashurufa.ime.shell.ui.activity

import android.annotation.SuppressLint
import android.app.Activity
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings
import android.view.ViewGroup
import android.webkit.JavascriptInterface
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import android.widget.Toast
import androidx.activity.OnBackPressedCallback
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.content.FileProvider
import androidx.core.view.updateLayoutParams
import com.dadashurufa.ime.DecoderNative
import com.dadashurufa.ime.BtSync
import com.dadashurufa.ime.ImeCore
import com.dadashurufa.ime.engine.InputStats
import com.dadashurufa.ime.engine.PhraseStore
import com.dadashurufa.ime.engine.core.Kernel
import com.dadashurufa.ime.shell.BuildConfig
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.application.CustomConstant
import com.dadashurufa.ime.shell.data.theme.Theme
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.keyboard.KeyboardManager
import com.dadashurufa.ime.shell.manager.InputModeSwitcher
import com.dadashurufa.ime.shell.manager.UserDataManager
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.prefs.behavior.DoublePinyinSchemaMode
import com.dadashurufa.ime.shell.service.ImeService
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton
import com.dadashurufa.ime.shell.ui.fragment.theme.CustomThemeActivity
import com.dadashurufa.ime.shell.ui.setup.SetupActivity
import com.dadashurufa.ime.shell.utils.AppUtil
import com.dadashurufa.ime.shell.utils.DevicesUtils
import com.dadashurufa.ime.shell.utils.GithubUpdateManager
import com.dadashurufa.ime.shell.utils.KeyboardLoaderUtil
import com.dadashurufa.ime.shell.utils.TimeUtils
import com.dadashurufa.ime.shell.utils.queryFileName
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.OutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.util.Locale
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

/**
 * 安卓设置 WebView 壳：
 * 主页 / 输入设置 / 键盘设置 / 常用语 / 主题 / 按键效果 / 手写 / 全面屏 / 剪贴板 /
 * 设备配对 / 词库管理 / 其他 / 关于 都由同一份自包含 HTML 渲染，视觉与 Win 设置对齐。
 * 全部二级页改为 hash 路由，不再启动原生 SettingsActivity，解决跳转慢的问题。
 */
@SuppressLint("SetJavaScriptEnabled")
open class WebSettingsActivity : AppCompatActivity() {

    companion object {
        private const val EXTRA_ROUTE = "dada_settings_route"

        /** 键盘工具栏 / 外部入口统一走 Web 设置壳，可带二级页路由，例如 "/feedback"。 */
        fun start(context: Context, route: String? = null) {
            val intent = Intent(context, WebSettingsActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
                if (!route.isNullOrBlank()) putExtra(EXTRA_ROUTE, route)
            }
            context.startActivity(intent)
        }
    }

    private lateinit var webView: WebView
    private lateinit var root: FrameLayout
    private var latestUpdate: GithubUpdateManager.UpdateInfo? = null
    private var updateDownloading = false
    private var pendingInstallAfterPermission = false
    private val updateHandler = Handler(Looper.getMainLooper())

    private fun evalUpdateJs(script: String) {
        if (!::webView.isInitialized) return
        updateHandler.post {
            if (::webView.isInitialized) runCatching { webView.evaluateJavascript(script, null) }
        }
    }

    private fun localVersionCode(): Int {
        return try {
            val info = packageManager.getPackageInfo(packageName, 0)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) info.longVersionCode.toInt()
            else @Suppress("DEPRECATION") info.versionCode
        } catch (_: Throwable) {
            0
        }
    }

    private fun checkGithubUpdate() {
        if (updateDownloading) return
        val localCode = localVersionCode()
        Thread {
            val result = GithubUpdateManager.fetchLatest(localCode)
            result.onSuccess { info ->
                latestUpdate = info
                val json = JSONObject().apply {
                    put("hasUpdate", info.hasUpdate)
                    put("tag", info.tag)
                    put("versionName", info.versionName)
                    put("versionCode", info.versionCode)
                    put("apkName", info.apkName)
                    put("apkUrl", info.apkUrl)
                    put("apkSize", info.apkSize)
                    put("releaseUrl", info.releaseUrl)
                    put("releaseNotes", info.releaseNotes)
                    put("publishedAt", info.publishedAt)
                    put("currentVersion", BuildConfig.versionName)
                    put("currentVersionCode", localCode)
                }.toString()
                evalUpdateJs("window.dadaUpdateCheck && window.dadaUpdateCheck(${JSONObject.quote(json)})")
            }.onFailure { e ->
                val msg = e.message?.takeIf { it.isNotBlank() } ?: "检查更新失败，请检查网络连接"
                evalUpdateJs("window.dadaUpdateError && window.dadaUpdateError(${JSONObject.quote(msg)})")
            }
        }.start()
    }

    private fun downloadGithubUpdate() {
        val info = latestUpdate
        if (info == null) {
            evalUpdateJs("window.dadaUpdateError && window.dadaUpdateError('请先检查更新')")
            return
        }
        if (updateDownloading) return
        updateDownloading = true
        Thread {
            val dest = GithubUpdateManager.downloadedApk(this)
            var lastNotify = 0L
            val result = GithubUpdateManager.downloadApk(info.apkUrl, dest) { pct ->
                val now = SystemClock.elapsedRealtime()
                if (pct >= 100 || now - lastNotify >= 180L) {
                    lastNotify = now
                    evalUpdateJs("window.dadaUpdateProgress && window.dadaUpdateProgress($pct)")
                }
            }
            updateHandler.post {
                updateDownloading = false
                result.onSuccess { file ->
                    val archive = packageManager.getPackageArchiveInfo(file.absolutePath, 0)
                    if (archive == null || archive.packageName != packageName) {
                        file.delete()
                        evalUpdateJs("window.dadaUpdateError && window.dadaUpdateError('下载的安装包校验失败')")
                        return@onSuccess
                    }
                    evalUpdateJs("window.dadaUpdateDownloaded && window.dadaUpdateDownloaded()")
                    installDownloadedUpdate()
                }.onFailure { e ->
                    val msg = e.message?.takeIf { it.isNotBlank() } ?: "下载更新失败"
                    evalUpdateJs("window.dadaUpdateError && window.dadaUpdateError(${JSONObject.quote(msg)})")
                }
            }
        }.start()
    }

    private fun installDownloadedUpdate() {
        val apk = GithubUpdateManager.downloadedApk(this)
        if (!apk.exists() || apk.length() < 1024 * 1024) {
            evalUpdateJs("window.dadaUpdateError && window.dadaUpdateError('更新包不存在，请重新下载')")
            return
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O &&
            !packageManager.canRequestPackageInstalls()
        ) {
            pendingInstallAfterPermission = true
            evalUpdateJs("window.dadaUpdatePermission && window.dadaUpdatePermission()")
            runCatching {
                startActivity(
                    Intent(
                        Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                        Uri.parse("package:$packageName")
                    ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                )
            }.onFailure {
                evalUpdateJs("window.dadaUpdateError && window.dadaUpdateError('无法打开安装权限设置')")
            }
            return
        }
        launchApkInstaller(apk)
    }

    private fun launchApkInstaller(apk: File) {
        try {
            val uri = FileProvider.getUriForFile(this, "$packageName.fileprovider", apk)
            val intent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, "application/vnd.android.package-archive")
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            startActivity(intent)
        } catch (e: Throwable) {
            val msg = "无法调起安装器：${e.message ?: "未知错误"}"
            Toast.makeText(this, msg, Toast.LENGTH_SHORT).show()
            evalUpdateJs("window.dadaUpdateError && window.dadaUpdateError(${JSONObject.quote(msg)})")
        }
    }

    private data class UserDictEntry(
        val mode: Int,
        val key: String,
        val word: String,
        val count: Long,
    )

    private val dictLock = Any()
    private var userDictCache: List<UserDictEntry>? = null
    private var dictSourcesJson: String? = null

    // ---------------- SAF / Activity result launchers ----------------

    private val themeLauncher = registerForActivityResult(CustomThemeActivity.Contract()) { result ->
        if (result == null) return@registerForActivityResult
        when (result) {
            is CustomThemeActivity.BackgroundResult.Created -> {
                ThemeManager.saveTheme(result.theme)
                if (!ThemeManager.prefs.followSystemDayNightTheme.getValue()) {
                    ThemeManager.setNormalModeTheme(result.theme)
                }
                refreshThemeRuntime()
                notifyWeb("theme", true, "已创建自定义主题")
            }
            is CustomThemeActivity.BackgroundResult.Updated -> {
                ThemeManager.saveTheme(result.theme)
                refreshThemeRuntime()
                notifyWeb("theme", true, "主题已更新")
            }
            is CustomThemeActivity.BackgroundResult.Deleted -> {
                ThemeManager.deleteTheme(result.name)
                refreshThemeRuntime()
                notifyWeb("theme", true, "主题已删除")
            }
        }
    }

    private val userDictExportLauncher = registerForActivityResult(
        ActivityResultContracts.CreateDocument("text/plain")
    ) { uri ->
        if (uri == null) {
            notifyWeb("userdict_export", false, "")
            return@registerForActivityResult
        }
        Thread {
            val src = File(filesDir, "user_dict.txt")
            if (!src.exists()) {
                notifyWeb("userdict_export", false, "暂无个人词库可导出")
                return@Thread
            }
            val ok = writeUri(uri, src)
            notifyWeb(
                "userdict_export", ok,
                if (ok) "个人词库已导出" else "导出失败"
            )
        }.start()
    }

    private val userDictImportLauncher = registerForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri ->
        if (uri == null) {
            notifyWeb("userdict_import", false, "")
            return@registerForActivityResult
        }
        Thread {
            val tmp = File(cacheDir, "user_dict_import.txt")
            if (!readUri(uri, tmp)) {
                notifyWeb("userdict_import", false, "导入失败")
                return@Thread
            }
            val added = runCatching { DecoderNative.importRimeDictSafe(tmp.absolutePath) }.getOrElse { -1 }
            DecoderNative.saveUserDictSafe()
            synchronized(dictLock) {
                userDictCache = null
                dictSourcesJson = null
            }
            if (added >= 0) {
                notifyWeb("userdict_import", true, "已导入并合并 $added 条")
            } else {
                notifyWeb("userdict_import", false, "导入失败")
            }
        }.start()
    }

    private val auxCodeImportLauncher = registerForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri ->
        if (uri == null) {
            notifyWeb("auxcode_import", false, "")
            return@registerForActivityResult
        }
        Thread {
            val tmp = File(cacheDir, "aux_code_import.dict")
            if (!readUri(uri, tmp)) {
                notifyWeb("auxcode_import", false, "导入失败：无法读取文件")
                return@Thread
            }
            val targetDir = File(
                getExternalFilesDir("decoder")?.absolutePath
                    ?: (filesDir.absolutePath + "/decoder")
            ).apply { mkdirs() }
            val custom = File(targetDir, "aux_code_custom.dict")
            val copied = try {
                tmp.copyTo(custom, overwrite = true)
                true
            } catch (_: Throwable) {
                false
            }
            if (!copied) {
                notifyWeb("auxcode_import", false, "导入失败：无法写入辅助码表")
                return@Thread
            }
            val count = DecoderNative.reloadAuxCodesSafe()
            if (count > 0) {
                com.dadashurufa.ime.engine.DecoderEngine.refreshAuxScheme()
                notifyWeb("auxcode_import", true, "已导入自定义辅助码表（$count 套）")
            } else if (count < 0) {
                // 会话尚未初始化：保留文件，键盘启动加载词典时自动优先读取
                notifyWeb("auxcode_import", true, "已保存自定义辅助码表，将在键盘启动后生效")
            } else {
                // 文件不合法：删除并恢复内置表，避免下次启动一直落到坏表
                custom.delete()
                DecoderNative.reloadAuxCodesSafe()
                com.dadashurufa.ime.engine.DecoderEngine.refreshAuxScheme()
                notifyWeb("auxcode_import", false, "导入失败：文件不是有效的 DADAAUX 辅助码表")
            }
        }.start()
    }

    private val userDataExportLauncher = registerForActivityResult(
        ActivityResultContracts.CreateDocument("application/zip")
    ) { uri ->
        if (uri == null) {
            notifyWeb("userdata_export", false, "")
            return@registerForActivityResult
        }
        Thread {
            try {
                contentResolver.openOutputStream(uri)?.use { os ->
                    UserDataManager.export(os).getOrThrow()
                }
                notifyWeb("userdata_export", true, "用户数据已导出")
            } catch (e: Exception) {
                notifyWeb("userdata_export", false, "导出失败：${e.message ?: e.javaClass.simpleName}")
            }
        }.start()
    }

    private val userDataImportLauncher = registerForActivityResult(
        ActivityResultContracts.GetContent()
    ) { uri ->
        if (uri == null) {
            notifyWeb("userdata_import", false, "")
            return@registerForActivityResult
        }
        Thread {
            try {
                val name = contentResolver.queryFileName(uri) ?: ""
                if (!name.endsWith(".zip")) {
                    notifyWeb("userdata_import", false, "文件的拓展名不是备份数据")
                    return@Thread
                }
                val input = contentResolver.openInputStream(uri)
                    ?: throw IllegalStateException("无法读取文件")
                UserDataManager.import(input).getOrThrow()
                notifyWeb("userdata_import", true, "已导入数据，请重启")
                runOnUiThread {
                    runCatching { AppUtil.showRestartNotification(this) }
                    Handler(Looper.getMainLooper()).postDelayed({
                        runCatching { AppUtil.exit() }
                    }, 400L)
                }
            } catch (e: Exception) {
                notifyWeb("userdata_import", false, "导入失败：${e.message ?: e.javaClass.simpleName}")
            }
        }.start()
    }

    private val crashLogExportLauncher = registerForActivityResult(
        ActivityResultContracts.CreateDocument("application/zip")
    ) { uri ->
        if (uri == null) {
            notifyWeb("crash_export", false, "")
            return@registerForActivityResult
        }
        Thread {
            try {
                contentResolver.openOutputStream(uri)?.use { os -> exportCrashLogs(os) }
                notifyWeb("crash_export", true, "崩溃日志已导出")
            } catch (e: Exception) {
                notifyWeb("crash_export", false, "导出失败：${e.message ?: e.javaClass.simpleName}")
            }
        }.start()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        // 保留首次隐私确认：不再跳旧原生 SettingsActivity，直接在当前 Web 壳弹窗确认
        val prefs = AppPrefs.getInstance()
        if (!prefs.internal.privacyPolicySure.getValue()) {
            val policy = runCatching {
                resources.openRawResource(R.raw.privacypolicy).bufferedReader().use { it.readText() }.take(1500)
            }.getOrDefault("欢迎使用哒哒输入法。哒哒输入法不搜集、上传、分析用户任何信息。")
            android.app.AlertDialog.Builder(this)
                .setTitle("隐私政策与用户协议")
                .setMessage(policy)
                .setCancelable(false)
                .setPositiveButton("同意并继续") { _, _ ->
                    prefs.internal.privacyPolicySure.setValue(true)
                    recreate()
                }
                .setNegativeButton("不同意并退出") { _, _ -> finish() }
                .show()
            return
        }
        if (SetupActivity.shouldShowUp()) {
            startActivity(Intent(this, SetupActivity::class.java))
        }

        if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.S &&
            !BtSync.hasPermission(this)) {
            requestPermissions(arrayOf(android.Manifest.permission.BLUETOOTH_CONNECT), 0x0B7)
        }
        BtSync.start(this)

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

        val route = intent?.getStringExtra(EXTRA_ROUTE)
        val suffix = if (!route.isNullOrBlank()) "#$route" else ""
        webView.loadUrl("file:///android_asset/settings/index.html$suffix")
    }

    override fun onNewIntent(intent: Intent?) {
        super.onNewIntent(intent)
        setIntent(intent)
        val route = intent?.getStringExtra(EXTRA_ROUTE)
        if (!route.isNullOrBlank() && ::webView.isInitialized) {
            val safe = route.replace("'", "").replace("\n", "").replace("\r", "")
            webView.evaluateJavascript("(window.dadaGo ? window.dadaGo('$safe') : (location.hash = '#$safe'));", null)
        }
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
        if (pendingInstallAfterPermission &&
            (Build.VERSION.SDK_INT < Build.VERSION_CODES.O || packageManager.canRequestPackageInstalls())
        ) {
            pendingInstallAfterPermission = false
            installDownloadedUpdate()
        }
    }

    override fun onStop() {
        super.onStop()
        runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
                AppPrefs.getInstance().syncToDeviceEncryptedStorage()
            }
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
        if (Looper.myLooper() == Looper.getMainLooper()) return block()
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

    private fun refreshThemeRuntime() {
        try {
            EnvironmentSingleton.instance.initData()
            KeyboardLoaderUtil.instance.clearKeyboardMap()
            KeyboardManager.instance.clearKeyboard()
        } catch (_: Throwable) {
        }
    }

    private fun notifyWeb(kind: String, ok: Boolean, msg: String) {
        runOnUiThread {
            if (::webView.isInitialized) {
                try {
                    webView.evaluateJavascript(
                        "window.dadaNativeResult && window.dadaNativeResult(" +
                            JSONObject.quote(kind) + "," +
                            (if (ok) "true" else "false") + "," +
                            JSONObject.quote(msg) + ")",
                        null
                    )
                } catch (_: Throwable) {
                }
            }
        }
    }

    private fun writeUri(uri: Uri, src: File): Boolean = try {
        contentResolver.openOutputStream(uri)?.use { os ->
            src.inputStream().use { it.copyTo(os) }
        }
        true
    } catch (_: Throwable) {
        false
    }

    private fun readUri(uri: Uri, dst: File): Boolean = try {
        contentResolver.openInputStream(uri)?.use { input ->
            dst.outputStream().use { input.copyTo(it) }
        }
        true
    } catch (_: Throwable) {
        false
    }

    private fun exportCrashLogs(dest: OutputStream) {
        val outputDir = File(filesDir, "crash_logs")
        ZipOutputStream(dest.buffered()).use { zipStream ->
            if (outputDir.exists()) {
                outputDir.walkTopDown().forEach { f ->
                    val related = f.relativeTo(outputDir)
                    if (related.path.isNotEmpty()) {
                        if (f.isDirectory) {
                            zipStream.putNextEntry(ZipEntry("${related.path}/"))
                        } else if (f.isFile) {
                            zipStream.putNextEntry(ZipEntry(related.path))
                            f.inputStream().use { it.copyTo(zipStream) }
                        }
                        zipStream.closeEntry()
                    }
                }
            } else {
                zipStream.putNextEntry(ZipEntry(".keep"))
                zipStream.closeEntry()
            }
        }
    }

    private fun cssColor(c: Int): String {
        val a = (c ushr 24) and 0xFF
        val r = (c ushr 16) and 0xFF
        val g = (c ushr 8) and 0xFF
        val b = c and 0xFF
        return if (a == 255) {
            String.format(Locale.US, "#%02x%02x%02x", r, g, b)
        } else {
            String.format(Locale.US, "rgba(%d,%d,%d,%.3f)", r, g, b, a / 255f)
        }
    }

    private fun themeJson(theme: Theme): JSONObject {
        val o = JSONObject()
        o.put("name", theme.name)
        o.put("isDark", theme.isDark)
        o.put("custom", theme is Theme.Custom)
        o.put("glass", theme.glass)
        o.put("barColor", cssColor(theme.barColor))
        o.put("keyboardColor", cssColor(theme.keyboardColor))
        o.put("keyBackgroundColor", cssColor(theme.keyBackgroundColor))
        o.put("keyTextColor", cssColor(theme.keyTextColor))
        o.put("keyPressHighlightColor", cssColor(theme.keyPressHighlightColor))
        o.put("functionKeyBackgroundColor", cssColor(theme.functionKeyBackgroundColor))
        o.put("accentKeyBackgroundColor", cssColor(theme.accentKeyBackgroundColor))
        o.put("accentKeyTextColor", cssColor(theme.accentKeyTextColor))
        o.put("popupBackgroundColor", cssColor(theme.popupBackgroundColor))
        return o
    }

    private fun loadUserDict(): List<UserDictEntry> = synchronized(dictLock) {
        userDictCache ?: parseUserDict(DecoderNative.userDictSnapshotSafe()).also { userDictCache = it }
    }

    private fun parseUserDict(json: String): List<UserDictEntry> {
        val out = ArrayList<UserDictEntry>()
        runCatching {
            val arr = JSONArray(json)
            for (i in 0 until arr.length()) {
                val o = arr.optJSONObject(i) ?: continue
                val word = o.optString("word")
                if (word.isEmpty()) continue
                out.add(
                    UserDictEntry(
                        mode = o.optInt("mode", 0),
                        key = o.optString("key"),
                        word = word,
                        count = o.optLong("count", 1L),
                    )
                )
            }
        }
        out.sortByDescending { it.count }
        return out
    }

    private fun invalidateDictData() {
        synchronized(dictLock) {
            userDictCache = null
            dictSourcesJson = null
        }
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == 0x0B7) BtSync.start(this)
    }

    inner class Bridge(private val activity: WebSettingsActivity) {
        private val prefs get() = AppPrefs.getInstance()

        private val boolKeys = listOf(
            "chinese_jian_fan_enable" to false,
            "chinese_association_enable" to true,
            "chinese_association_date_enable" to true,
            "quick_translate_enable" to true,
            "voice_input_enable" to true,
            "voice_partial_results" to true,
            "pinyin_in_input_enable" to false,
            "search_english_cell_enable" to true,
            "abc_auto_capitalize_enable" to false,
            "abc_space_auto_enable" to false,
            "emoji_input_enable" to true,
            "symbol_pair_input_enable" to true,
            "key_press_sound_random" to true,
            "keyboard_balloon_show_enable" to false,
            "keyboard_double_input_pinyin_enable" to true,
            "keyboard_mnemonic_show_enable" to false,
            "keyboard_inline_handwriting_enable" to false,
            "space_swipe_move_cursor" to true,
            "keyboard_one_handed_mod_enable" to false,
            "keyboard_menu_lock_english_enable" to false,
            "keyboard_abc_number_line_enable" to false,
            "show_virtual_keyboard_with_external" to false,
            // 主题 / 外观
            "keyboard_font_bold_enable" to true,
            "keyboard_symbol_show_enable" to true,
            "key_border" to true,
            "follow_system_dark_mode" to true,
            // 全面屏 / 剪贴板 / 其他
            "full_display_keyboard_enable" to false,
            "clipboard_enable" to true,
            "clipboard_suggestion" to true,
            "clipboard_sync" to true,
            "ime_hide_icon_enable" to false,
            // AI 接口
            "ai_enable" to false,
        )
        private val intKeys = listOf(
            "candidate_size" to 55,
            "long_press_timeout" to 400,
            "swipe_move_cursor_speed" to 10,
            // 主题 / 外观
            "keyboard_font_size" to 100,
            "keyboard_key_margin_x" to 10,
            "keyboard_key_margin_y" to 20,
            "key_radius" to 20,
            // 手写
            "hand_writing_width" to 35,
            "hand_writing_speed" to 500,
            // 剪贴板
            "clipboard_limit" to 50,
            "clipboard_item_timeout" to 30,
            // 按键反馈
            "key_press_vibration_amplitude" to 0,
            "key_press_sound_volume" to 0,
            // 辅助码方案：0=关闭，1..12（内置 2 套，自定义表可更多）
            "input_aux_code_scheme" to 0,
        )
        private val stringKeys = listOf(
            "page_key_mode" to "NONE",
            "half_width_symbols_tips" to "All",
            "keyboard_one_handed_mod" to "LEFT",
            // 主题 / 外观
            "keyboard_style_mod" to "Classic",
            "keyboard_symbol_slide_up_mod" to "MEDIUM",
            // 全面屏
            "full_display_key_mode_left" to "SwitchIme",
            "full_display_key_mode_right" to "Clipboard",
            "full_display_center_mode" to "MoveCursor",
            // 剪贴板
            "clipboard_layout_mode" to "ListView",
            "voice_input_language" to "SYSTEM",
            // AI 接口（本地保存，不上传）
            "ai_provider" to "openai",
            "ai_base_url" to "https://api.openai.com/v1",
            "ai_api_key" to "",
            "ai_model" to "gpt-4o-mini",
            "ai_trigger_mode" to "pause",
            "ai_custom_prompt" to "请只输出修正后的完整中文句子，不要解释。",
        )
        private val kernelOptionKeys = setOf(
            "chinese_jian_fan_enable",
            "emoji_input_enable",
            "symbol_pair_input_enable",
            "abc_auto_capitalize_enable",
            "abc_space_auto_enable",
            "search_english_cell_enable",
        )
        private val themeKeys = setOf(
            "keyboard_font_bold_enable",
            "keyboard_font_size",
            "keyboard_symbol_show_enable",
            "keyboard_symbol_slide_up_mod",
            "key_border",
            "keyboard_key_margin_x",
            "keyboard_key_margin_y",
            "key_radius",
        )
        private val keyboardKeys = setOf(
            "keyboard_balloon_show_enable",
            "keyboard_double_input_pinyin_enable",
            "keyboard_mnemonic_show_enable",
            "keyboard_inline_handwriting_enable",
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
            "full_display_keyboard_enable",
            "full_display_key_mode_left",
            "full_display_key_mode_right",
            "full_display_center_mode",
            "clipboard_enable",
            "clipboard_limit",
            "clipboard_suggestion",
            "clipboard_sync",
            "clipboard_item_timeout",
            "clipboard_layout_mode",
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
                CustomConstant.isT14DoubleSchema(rime) -> "double14"
                CustomConstant.isT9DoubleSchema(rime) -> "double9"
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
            json.put("hasPaired", runCatching { ImeCore.hasPairedDeviceSafe() }.getOrDefault(false))

            val p = JSONObject()
            for ((k, d) in boolKeys) p.put(k, sp.getBoolean(k, d))
            for ((k, d) in intKeys) p.put(k, sp.getInt(k, d))
            for ((k, d) in stringKeys) p.put(k, sp.getString(k, d) ?: d)
            json.put("prefs", p)

            try {
                val active = ThemeManager.activeTheme
                json.put("activeTheme", active.name)
                json.put("themeColors", themeJson(active))
                json.put("lightTheme", ThemeManager.prefs.lightModeTheme.getValue().name)
                json.put("darkTheme", ThemeManager.prefs.darkModeTheme.getValue().name)
            } catch (_: Throwable) {
            }
            try {
                json.put("phraseCount", PhraseStore.all().size)
            } catch (_: Throwable) {
                json.put("phraseCount", 0)
            }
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
                    if (key in kernelOptionKeys) {
                        Kernel.nativeUpdateImeOption()
                    }
                    if (key == "input_aux_code_scheme") {
                        try {
                            Kernel.refreshAuxScheme()
                        } catch (_: Throwable) {
                        }
                    }
                    if (key == "ime_hide_icon_enable") {
                        val hide = sp.getBoolean("ime_hide_icon_enable", false)
                        val componentName = ComponentName(packageName, LauncherActivity::class.java.name)
                        packageManager.setComponentEnabledSetting(
                            componentName,
                            if (hide) PackageManager.COMPONENT_ENABLED_STATE_DISABLED
                            else PackageManager.COMPONENT_ENABLED_STATE_ENABLED,
                            PackageManager.DONT_KILL_APP
                        )
                    }
                    if (key == "keyboard_style_mod") {
                        val style = sp.getString("keyboard_style_mod", "Classic")
                        sp.edit().putBoolean("keyboard_abc_number_line_enable", style == "Samsung").apply()
                        refreshThemeRuntime()
                    } else if (key in themeKeys) {
                        refreshThemeRuntime()
                    } else if (key in keyboardKeys) {
                        KeyboardLoaderUtil.instance.clearKeyboardMap()
                        KeyboardManager.instance.clearKeyboard()
                    }
                } catch (_: Throwable) {
                }
            }
            return true
        }

        /** 测试 AI 接口连接：OpenAI 兼容 /chat/completions，异步回调 window.dadaAiTestResult(ok,msg)。 */
        @JavascriptInterface
        fun aiTest(baseUrl: String, apiKey: String, model: String) {
            Thread {
                var conn: HttpURLConnection? = null
                try {
                    val base = baseUrl.trim().trimEnd('/')
                    if (base.isEmpty()) throw IllegalArgumentException("Base URL 不能为空")
                    val urlStr = if (base.endsWith("/chat/completions")) base else "$base/chat/completions"
                    val url = URL(urlStr)
                    if (url.protocol != "http" && url.protocol != "https") throw IllegalArgumentException("仅支持 http/https")
                    val body = JSONObject().apply {
                        put("model", model.trim().ifEmpty { "gpt-4o-mini" })
                        put("messages", JSONArray().put(JSONObject().apply {
                            put("role", "user")
                            put("content", "只回复 OK")
                        }))
                        put("max_tokens", 8)
                        put("temperature", 0)
                        put("stream", false)
                    }.toString()
                    conn = (url.openConnection() as HttpURLConnection).apply {
                        requestMethod = "POST"
                        connectTimeout = 8000
                        readTimeout = 20000
                        doOutput = true
                        setRequestProperty("Content-Type", "application/json; charset=utf-8")
                        if (apiKey.trim().isNotEmpty()) {
                            setRequestProperty("Authorization", "Bearer ${apiKey.trim()}")
                        }
                    }
                    conn.outputStream.use { it.write(body.toByteArray(Charsets.UTF_8)) }
                    val code = conn.responseCode
                    val stream = if (code in 200..299) conn.inputStream else conn.errorStream
                    val text = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() } ?: ""
                    if (code in 200..299) {
                        var reply = ""
                        runCatching {
                            val j = JSONObject(text)
                            val choices = j.optJSONArray("choices")
                            if (choices != null && choices.length() > 0) {
                                reply = choices.getJSONObject(0).optJSONObject("message")
                                    ?.optString("content", "") ?: ""
                            }
                        }
                        val msg = if (reply.trim().isNotEmpty()) reply.trim().take(40) else "模型已响应"
                        evalUpdateJs("window.dadaAiTestResult && window.dadaAiTestResult(true, ${JSONObject.quote(msg)})")
                    } else {
                        var err = text.take(160)
                        runCatching {
                            val j = JSONObject(text)
                            val e = j.optJSONObject("error")
                            if (e != null) err = e.optString("message", err)
                        }
                        evalUpdateJs("window.dadaAiTestResult && window.dadaAiTestResult(false, ${JSONObject.quote("HTTP $code $err")})")
                    }
                } catch (e: Throwable) {
                    val msg = e.message?.takeIf { it.isNotBlank() } ?: e.javaClass.simpleName
                    evalUpdateJs("window.dadaAiTestResult && window.dadaAiTestResult(false, ${JSONObject.quote(msg.take(180))})")
                } finally {
                    runCatching { conn?.disconnect() }
                }
            }.start()
        }

        // ---------------- 本地 AI 模型管理 ----------------

        @JavascriptInterface
        fun localAiStatus(): String {
            return try {
                com.dadashurufa.ime.engine.LocalAiModelManager.statusJson(activity)
            } catch (t: Throwable) {
                JSONObject().put("error", t.javaClass.simpleName + ": " + (t.message ?: "")).toString()
            }
        }

        @JavascriptInterface
        fun localAiDownload(): String {
            return try {
                com.dadashurufa.ime.engine.LocalAiModelManager.startDownload(activity)
                com.dadashurufa.ime.engine.LocalAiModelManager.statusJson(activity)
            } catch (t: Throwable) {
                JSONObject().put("error", t.javaClass.simpleName + ": " + (t.message ?: "")).toString()
            }
        }

        @JavascriptInterface
        fun localAiCancel(): String {
            return try {
                com.dadashurufa.ime.engine.LocalAiModelManager.cancel()
                com.dadashurufa.ime.engine.LocalAiModelManager.statusJson(activity)
            } catch (t: Throwable) {
                JSONObject().put("error", t.javaClass.simpleName + ": " + (t.message ?: "")).toString()
            }
        }

        @JavascriptInterface
        fun localAiDelete(): String {
            return try {
                com.dadashurufa.ime.engine.LocalAiModelManager.deleteQwen(activity)
                com.dadashurufa.ime.engine.LocalAiModelManager.statusJson(activity)
            } catch (t: Throwable) {
                JSONObject().put("error", t.javaClass.simpleName + ": " + (t.message ?: "")).toString()
            }
        }

        // ---------------- 输入方案 / 常用语（已有） ----------------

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
                    "double9" -> Pair(
                        InputModeSwitcher.MASK_SKB_LAYOUT_T9_PINYIN,
                        CustomConstant.SCHEMA_ZH_T9_DOUBLE_FLYPY + sp.getString(
                            "double_pinyin_schema_mode",
                            DoublePinyinSchemaMode.flypy.name
                        )
                    )
                    "double14" -> Pair(
                        InputModeSwitcher.MASK_SKB_LAYOUT_14_PINYIN,
                        CustomConstant.SCHEMA_ZH_T14_DOUBLE_FLYPY + sp.getString(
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
                val curRime = sp.getString(
                    "input_method_pinyin_mode_rime",
                    CustomConstant.SCHEMA_ZH_T9
                ) ?: ""
                val t9Double = CustomConstant.isT9DoubleSchema(curRime)
                val t14Double = CustomConstant.isT14DoubleSchema(curRime)
                InputModeSwitcher.switchModeForSetting(
                    Pair(
                        when {
                            t9Double -> InputModeSwitcher.MASK_SKB_LAYOUT_T9_PINYIN
                            t14Double -> InputModeSwitcher.MASK_SKB_LAYOUT_14_PINYIN
                            else -> InputModeSwitcher.MASK_SKB_LAYOUT_QWERTY_PINYIN
                        },
                        when {
                            t9Double -> CustomConstant.SCHEMA_ZH_T9_DOUBLE_FLYPY + mode.name
                            t14Double -> CustomConstant.SCHEMA_ZH_T14_DOUBLE_FLYPY + mode.name
                            else -> CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY + mode.name
                        }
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
                // 双写 Room，保证「常用语」面板（读 Room）与设置页（读 PhraseStore）一致，重启合并不丢不回流
                val dao = com.dadashurufa.ime.shell.database.DataBaseKT.instance.phraseDao()
                val kw = keyword.trim().ifEmpty { PhraseStore.all().lastOrNull { it.text == text.trim() }?.keyword.orEmpty() }
                if (kw.isNotEmpty()) {
                    val t9 = kw.map { com.dadashurufa.ime.engine.util.T9PinYinUtils.pinyin2T9Key(it.lowercaseChar()) }.joinToString("")
                    dao.deleteByContent(text.trim())
                    dao.insert(com.dadashurufa.ime.shell.database.entry.Phrase(content = text.trim(), t9 = t9, qwerty = kw, lx17 = ""))
                }
                true
            } ?: false
        }

        @JavascriptInterface
        fun phraseUpdate(index: Int, text: String, keyword: String): Boolean {
            return onUi {
                val old = PhraseStore.all().getOrNull(index)
                if (old != null) doPhraseUpdate(old.text, text, keyword) else false
            } ?: false
        }

        @JavascriptInterface
        fun phraseUpdateText(oldText: String, text: String, keyword: String): Boolean {
            return onUi {
                doPhraseUpdate(oldText, text, keyword)
            } ?: false
        }

        private fun doPhraseUpdate(oldText: String, text: String, keyword: String): Boolean {
            val oldT = oldText.trim()
            val newT = text.trim()
            if (oldT.isEmpty() || newT.isEmpty()) return false
            val ok = PhraseStore.updateByText(oldT, newT, keyword)
            val dao = com.dadashurufa.ime.shell.database.DataBaseKT.instance.phraseDao()
            dao.deleteByContent(oldT)
            val kw = keyword.trim().ifEmpty { PhraseStore.all().firstOrNull { it.text == newT }?.keyword.orEmpty() }
            if (kw.isNotEmpty()) {
                val t9 = kw.map { com.dadashurufa.ime.engine.util.T9PinYinUtils.pinyin2T9Key(it.lowercaseChar()) }.joinToString("")
                dao.deleteByContent(newT)
                dao.insert(com.dadashurufa.ime.shell.database.entry.Phrase(content = newT, t9 = t9, qwerty = kw, lx17 = ""))
            }
            return ok
        }

        @JavascriptInterface
        fun phraseRemove(index: Int): Boolean {
            return onUi {
                val old = PhraseStore.all().getOrNull(index) ?: return@onUi false
                doPhraseRemove(old.text)
            } ?: false
        }

        @JavascriptInterface
        fun phraseRemoveText(text: String): Boolean {
            return onUi {
                doPhraseRemove(text)
            } ?: false
        }

        private fun doPhraseRemove(text: String): Boolean {
            val t = text.trim()
            if (t.isEmpty()) return false
            val removed = PhraseStore.removeByText(t)
            runCatching {
                com.dadashurufa.ime.shell.database.DataBaseKT.instance.phraseDao().deleteByContent(t)
            }
            return removed
        }

        @JavascriptInterface
        fun pinyinHead(text: String): String =
            runCatching { DecoderNative.pinyinHeadSafe(text, 4) }.getOrDefault("")

        // ---------------- 侧栏常驻符号（原原生设置项迁入 Web 设置） ----------------

        private val sideSymbolDefaults: Map<String, List<String>> = mapOf(
            "pinyin" to listOf("，", "。", "？", "！", "……", "：", "；", "."),
            "number" to listOf("%", "/", "-", "+", "*", "#", "@"),
        )

        private fun sideSymbolsOf(type: String): List<String> {
            val dao = com.dadashurufa.ime.shell.database.DataBaseKT.instance.sideSymbolDao()
            val rows = if (type == "number") dao.getAllSideSymbolNumber() else dao.getAllSideSymbolPinyin()
            return rows.map { it.symbolValue }
        }

        @JavascriptInterface
        fun sideSymbolsList(): String {
            val o = JSONObject()
            val pinyin = runCatching { onUi { sideSymbolsOf("pinyin") } }.getOrNull() ?: sideSymbolDefaults["pinyin"]!!
            val number = runCatching { onUi { sideSymbolsOf("number") } }.getOrNull() ?: sideSymbolDefaults["number"]!!
            o.put("pinyin", JSONArray(pinyin))
            o.put("number", JSONArray(number))
            return o.toString()
        }

        @JavascriptInterface
        fun sideSymbolsSave(type: String, symbolsJson: String): Boolean {
            if (type != "pinyin" && type != "number") return false
            val cleaned = LinkedHashSet<String>()
            runCatching {
                val arr = JSONArray(symbolsJson)
                for (i in 0 until arr.length()) {
                    val s = arr.optString(i).trim()
                    if (s.isNotEmpty() && s.length <= 6) cleaned.add(s)
                    if (cleaned.size >= 12) break
                }
            }
            return onUi {
                try {
                    val dao = com.dadashurufa.ime.shell.database.DataBaseKT.instance.sideSymbolDao()
                    val other = if (type == "number") sideSymbolsOf("pinyin") else sideSymbolsOf("number")
                    val toInsert = cleaned.filter { it !in other }
                    dao.deleteAll(type)
                    if (toInsert.isNotEmpty()) {
                        dao.insertAll(toInsert.map {
                            com.dadashurufa.ime.shell.database.entry.SideSymbol(it, it, type)
                        })
                    }
                    KeyboardLoaderUtil.instance.clearKeyboardMap()
                    KeyboardManager.instance.clearKeyboard()
                    true
                } catch (_: Throwable) {
                    false
                }
            } ?: false
        }

        @JavascriptInterface
        fun sideSymbolsReset(type: String): Boolean {
            val defs = sideSymbolDefaults[type] ?: return false
            return sideSymbolsSave(type, JSONArray(defs).toString())
        }

        // ---------------- 输入统计（安卓端，与 Windows 同口径） ----------------

        @JavascriptInterface
        fun stats(): String = runCatching { InputStats.snapshotJson() }.getOrDefault("{}")

        @JavascriptInterface
        fun statsSetEnabled(on: Boolean): Boolean = runCatching {
            InputStats.setEnabled(on)
            InputStats.flush()
            true
        }.getOrDefault(false)

        @JavascriptInterface
        fun statsClear(): Boolean = runCatching {
            InputStats.clear()
            true
        }.getOrDefault(false)

        // ---------------- 主题 ----------------

        @JavascriptInterface
        fun themesList(): String {
            val arr = JSONArray()
            for (t in ThemeManager.getAllThemes()) {
                arr.put(themeJson(t))
            }
            return arr.toString()
        }

        @JavascriptInterface
        fun setTheme(name: String, slot: String): Boolean {
            val theme = ThemeManager.getTheme(name) ?: return false
            return onUi {
                try {
                    when (slot) {
                        "light" -> {
                            ThemeManager.prefs.lightModeTheme.setValue(theme)
                            ThemeManager.prefs.lightModeTheme.fireChange()
                        }
                        "dark" -> {
                            ThemeManager.prefs.darkModeTheme.setValue(theme)
                            ThemeManager.prefs.darkModeTheme.fireChange()
                        }
                        else -> ThemeManager.setNormalModeTheme(theme)
                    }
                    refreshThemeRuntime()
                    true
                } catch (_: Throwable) {
                    false
                }
            } ?: false
        }

        @JavascriptInterface
        fun duplicateBuiltin(name: String): String {
            val builtin = ThemeManager.BuiltinThemes.firstOrNull { it.name == name } ?: return ""
            val newTheme = builtin.deriveCustomNoBackground(UUID.randomUUID().toString())
            return onUi {
                try {
                    ThemeManager.saveTheme(newTheme)
                    if (!ThemeManager.prefs.followSystemDayNightTheme.getValue()) {
                        ThemeManager.setNormalModeTheme(newTheme)
                    }
                    refreshThemeRuntime()
                    newTheme.name
                } catch (_: Throwable) {
                    ""
                }
            } ?: ""
        }

        @JavascriptInterface
        fun newCustomTheme(): Boolean {
            return onUi {
                try {
                    themeLauncher.launch(null)
                    true
                } catch (_: Throwable) {
                    false
                }
            } ?: false
        }

        @JavascriptInterface
        fun editCustomTheme(name: String): Boolean {
            val custom = ThemeManager.getAllThemes().firstOrNull { it.name == name } as? Theme.Custom
                ?: return false
            return onUi {
                try {
                    themeLauncher.launch(custom)
                    true
                } catch (_: Throwable) {
                    false
                }
            } ?: false
        }

        // ---------------- 按键反馈 ----------------

        @JavascriptInterface
        fun previewSound(): Boolean = onUi {
            try {
                DevicesUtils.tryPlayKeyDown()
                true
            } catch (_: Throwable) {
                false
            }
        } ?: false

        @JavascriptInterface
        fun previewVibrate(): Boolean = onUi {
            try {
                DevicesUtils.tryVibrate(root)
                true
            } catch (_: Throwable) {
                false
            }
        } ?: false

        // ---------------- 设备配对 ----------------

        @JavascriptInterface
        fun pairStatus(): String = runCatching {
            val obj = JSONObject(ImeCore.getSyncStatusFullSafe())
            val arr = obj.optJSONArray("devices") ?: JSONArray()
            val seen = mutableSetOf<String>()
            for (i in 0 until arr.length()) {
                arr.optJSONObject(i)?.optString("addr")?.let { if (it.isNotEmpty()) seen.add(it.uppercase()) }
            }
            val pairedArr = obj.optJSONArray("paired")
            if (pairedArr != null) {
                for (i in 0 until pairedArr.length()) {
                    pairedArr.optJSONObject(i)?.optString("addr")?.let { if (it.isNotEmpty()) seen.add(it.uppercase()) }
                }
            }
            BtSync.bondedDevices(activity).forEach { d ->
                val addr = "bt:${d.mac.uppercase()}"
                if (seen.add(addr)) {
                    arr.put(JSONObject()
                        .put("device_id", "bt-${d.mac.replace(":", "").lowercase()}")
                        .put("device_name", d.name)
                        .put("device_type", "蓝牙")
                        .put("addr", addr)
                        .put("port", 0))
                }
            }
            obj.put("devices", arr)
            obj.toString()
        }.getOrDefault("{}")

        @JavascriptInterface
        fun pairSetName(name: String): Boolean =
            runCatching { ImeCore.setDeviceNameSafe(name.trim()) }.getOrDefault(false)

        @JavascriptInterface
        fun pairSetMaster(master: Boolean): Boolean =
            runCatching { ImeCore.setMasterSafe(master) }.getOrDefault(false)

        @JavascriptInterface
        fun pairResetCode(): String =
            runCatching { ImeCore.resetMyPairingCodeSafe() }.getOrDefault("")

        @JavascriptInterface
        fun pairEnter(code: String): Boolean =
            runCatching {
                code.trim().length >= 4 && ImeCore.enterPairingSafe(code.trim())
            }.getOrDefault(false)

        @JavascriptInterface
        fun pairExit(): Boolean =
            runCatching { ImeCore.exitPairingSafe() }.getOrDefault(false)

        @JavascriptInterface
        fun pairWith(addr: String, port: Int, code: String): Boolean = runCatching {
            val c = code.trim()
            if (c.length < 4) return@runCatching false
            if (addr.startsWith("bt:")) {
                val app = activity.applicationContext
                BtSync.start(app)
                val mac = BtSync.macFromAddr(addr)
                BtSync.ensureTunnel(app, mac) != null && ImeCore.pairWithSafe(addr, 0, c)
            } else {
                ImeCore.pairWithSafe(addr, port, c)
            }
        }.getOrDefault(false)

        @JavascriptInterface
        fun pairAccept(id: String): Boolean =
            runCatching { ImeCore.acceptPairRequestSafe(id) }.getOrDefault(false)

        @JavascriptInterface
        fun pairReject(id: String): Boolean =
            runCatching { ImeCore.rejectPairRequestSafe(id) }.getOrDefault(false)

        @JavascriptInterface
        fun pairRemove(id: String): Boolean =
            runCatching { ImeCore.removePairedSafe(id) }.getOrDefault(false)

        @JavascriptInterface
        fun pairTakeOutcome(): String =
            runCatching { ImeCore.takePairOutcomeSafe() }.getOrNull() ?: ""

        // ---------------- 词库管理 ----------------

        @JavascriptInterface
        fun dictSources(force: Boolean): String {
            if (!force) {
                synchronized(dictLock) {
                    dictSourcesJson?.let { return it }
                }
            }
            val countsJson = DecoderNative.dictFileCountsSafe(dictDir())
            val learned = loadUserDict().size
            val sources = JSONArray()
            val learnedObj = JSONObject()
            learnedObj.put("id", "")
            learnedObj.put("name", "自学习词库")
            learnedObj.put("tag", "个人")
            learnedObj.put("desc", "你打字时选过的词 · 可逐条管理")
            learnedObj.put("count", learned)
            learnedObj.put("present", true)
            learnedObj.put("manageable", true)
            sources.put(learnedObj)
            var totalEntries = learned
            runCatching {
                val arr = JSONArray(countsJson)
                for (i in 0 until arr.length()) {
                    val o = arr.optJSONObject(i) ?: continue
                    val id = o.optString("id")
                    val present = o.optBoolean("present", true)
                    val rare = o.optBoolean("rare", false)
                    val count = o.optInt("count", 0)
                    val name = when (id) {
                        "core" -> "基础词库"
                        "core_rare" -> "扩展词库"
                        else -> o.optString("name")
                    }
                    val desc = when {
                        !present -> "未随包提供"
                        id == "core" -> "只读 · 单字与常用词"
                        id == "core_rare" -> "只读 · 中低频词组（不含单字）"
                        rare -> "只读 · 静态词库"
                        else -> "只读 · 静态词库"
                    }
                    val item = JSONObject()
                    item.put("id", id)
                    item.put("name", name)
                    item.put("tag", "自研")
                    item.put("desc", desc)
                    item.put("count", count)
                    item.put("present", present)
                    item.put("manageable", false)
                    sources.put(item)
                    totalEntries += count
                }
            }
            val out = JSONObject()
            out.put("sources", sources)
            out.put("totalDicts", sources.length())
            out.put("totalEntries", totalEntries)
            val str = out.toString()
            synchronized(dictLock) { dictSourcesJson = str }
            return str
        }

        private fun dictDir(): String =
            activity.getExternalFilesDir("decoder")?.absolutePath
                ?: (activity.filesDir.absolutePath + "/decoder")

        @JavascriptInterface
        fun userDictPage(filterMode: Int, query: String, limit: Int): String {
            val all = loadUserDict()
            val q = query.trim()
            var pinyin = 0
            var t9 = 0
            var assoc = 0
            var english = 0
            for (e in all) {
                when (e.mode) {
                    0 -> pinyin++
                    1 -> t9++
                    2 -> assoc++
                    3 -> english++
                }
            }
            val filtered = if (filterMode == -1 && q.isEmpty()) {
                all
            } else {
                all.filter { e ->
                    (filterMode == -1 || e.mode == filterMode) &&
                        (q.isEmpty() || e.word.contains(q, true) || e.key.contains(q, true))
                }
            }
            val max = limit.coerceIn(1, 1000)
            val arr = JSONArray()
            val end = minOf(max, filtered.size)
            for (i in 0 until end) {
                val e = filtered[i]
                val o = JSONObject()
                o.put("mode", e.mode)
                o.put("key", e.key)
                o.put("word", e.word)
                o.put("count", e.count)
                arr.put(o)
            }
            val counts = JSONObject()
            counts.put("pinyin", pinyin)
            counts.put("t9", t9)
            counts.put("assoc", assoc)
            counts.put("english", english)
            val out = JSONObject()
            out.put("total", all.size)
            out.put("shown", filtered.size)
            out.put("truncated", filtered.size > end)
            out.put("counts", counts)
            out.put("items", arr)
            return out.toString()
        }

        @JavascriptInterface
        fun userDictDelete(mode: Int, key: String, word: String): Boolean {
            val ok = runCatching {
                DecoderNative.removeUserDictEntrySafe(mode, key, word)
            }.getOrDefault(false)
            if (ok) {
                invalidateDictData()
                com.dadashurufa.ime.engine.DecoderEngine.invalidateLearnedCache()
            }
            return ok
        }

        @JavascriptInterface
        fun userDictReset(): Boolean {
            return try {
                DecoderNative.resetUserDictSafe()
                DecoderNative.saveUserDictSafe()
                invalidateDictData()
                com.dadashurufa.ime.engine.DecoderEngine.invalidateLearnedCache()
                true
            } catch (_: Throwable) {
                false
            }
        }

        @JavascriptInterface
        fun exportUserDict(): Boolean = onUi {
            val src = File(activity.filesDir, "user_dict.txt")
            if (!src.exists()) {
                Toast.makeText(activity, "暂无个人词库可导出", Toast.LENGTH_SHORT).show()
                false
            } else {
                try {
                    userDictExportLauncher.launch("user_dict.txt")
                    true
                } catch (_: Throwable) {
                    false
                }
            }
        } ?: false

        @JavascriptInterface
        fun importUserDict(): Boolean = onUi {
            try {
                userDictImportLauncher.launch(arrayOf("text/plain", "*/*"))
                true
            } catch (_: Throwable) {
                false
            }
        } ?: false

        /** 当前辅助码表：{"custom":false,"count":2,"names":[...]}，供设置页动态渲染方案列表。 */
        @JavascriptInterface
        fun auxSchemes(): String =
            com.dadashurufa.ime.engine.DecoderEngine.auxSchemesJson()
                ?: "{\"custom\":false,\"count\":0,\"names\":[]}"

        /** 打开系统文件选择器导入自定义辅助码表（DADAAUX 格式，旧版 8 套表可直接替换）。 */
        @JavascriptInterface
        fun importAuxCode(): Boolean = onUi {
            try {
                auxCodeImportLauncher.launch(arrayOf("text/plain", "*/*"))
                true
            } catch (_: Throwable) {
                false
            }
        } ?: false

        /** 删除自定义辅助码表并恢复内置 2 套方案（仓颉首末、哒哒鹤形）。 */
        @JavascriptInterface
        fun resetAuxCode(): Boolean = onUi {
            Thread {
                val custom = File(dictDir(), "aux_code_custom.dict")
                if (custom.exists()) custom.delete()
                val count = DecoderNative.reloadAuxCodesSafe()
                if (count > 0) {
                    com.dadashurufa.ime.engine.DecoderEngine.refreshAuxScheme()
                    notifyWeb("auxcode_import", true, "已恢复内置辅助码表")
                } else if (count < 0) {
                    notifyWeb("auxcode_import", true, "已删除自定义辅助码表，将在键盘启动后恢复内置表")
                } else {
                    notifyWeb("auxcode_import", false, "恢复内置辅助码表失败")
                }
            }.start()
            true
        } ?: false

        // ---------------- 密码保险箱 / 其他 ----------------

        @JavascriptInterface
        fun vaultStatus(): String = runCatching { ImeCore.vaultStatusSafe() }.getOrDefault("{}")

        @JavascriptInterface
        fun vaultCreate(password: String): Boolean =
            if (password.length < 4) false else runCatching { ImeCore.vaultCreateSafe(password) }.getOrDefault(false)

        @JavascriptInterface
        fun vaultUnlock(password: String): Boolean =
            if (password.length < 4) false else runCatching { ImeCore.vaultUnlockSafe(password) }.getOrDefault(false)

        @JavascriptInterface
        fun vaultLock(): Boolean = runCatching { ImeCore.vaultLockSafe() }.getOrDefault(false)

        @JavascriptInterface
        fun exportUserData(): Boolean = onUi {
            try {
                val ts = TimeUtils.iso8601UTCDateTime().replace(":", "-")
                userDataExportLauncher.launch("dadaIme_${ts}.zip")
                true
            } catch (_: Throwable) {
                false
            }
        } ?: false

        @JavascriptInterface
        fun importUserData(): Boolean = onUi {
            try {
                userDataImportLauncher.launch("application/zip")
                true
            } catch (_: Throwable) {
                false
            }
        } ?: false

        // ---------------- 关于 ----------------

        @JavascriptInterface
        fun aboutInfo(): String {
            val o = JSONObject()
            o.put("version", BuildConfig.versionName)
            o.put("commit", BuildConfig.AppCommitHead)
            o.put("buildTime", BuildConfig.AppBuildTime)
            o.put("repo", CustomConstant.DADA_IME_REPO)
            o.put("author", CustomConstant.AUTHOR_NAME)
            o.put("contact", CustomConstant.AUTHOR_CONTACT)
            o.put("licenseName", CustomConstant.LICENSE_NAME)
            o.put("feedbackRepo", CustomConstant.FEEDBACK_TXC_REPO)
            return o.toString()
        }

        @JavascriptInterface
        fun checkForUpdates(): Boolean {
            activity.checkGithubUpdate()
            return true
        }

        @JavascriptInterface
        fun downloadUpdate(): Boolean {
            activity.downloadGithubUpdate()
            return true
        }

        @JavascriptInterface
        fun installDownloadedUpdate(): Boolean {
            activity.runOnUiThread { activity.installDownloadedUpdate() }
            return true
        }

        @JavascriptInterface
        fun licenseText(kind: String): String {
            val rawId = when (kind) {
                "dada" -> R.raw.dada_license
                "thirdparty" -> R.raw.third_party_license
                else -> return ""
            }
            return runCatching {
                resources.openRawResource(rawId).bufferedReader().use { it.readText().replace("**", "") }
            }.getOrElse { "许可文本读取失败" }
        }

        @JavascriptInterface
        fun privacyPolicy(): String {
            return runCatching {
                val text = resources.openRawResource(R.raw.privacypolicy)
                    .bufferedReader().use { it.readText() }
                val arr = JSONArray(text)
                val sb = StringBuilder()
                for (i in 0 until arr.length()) {
                    val o = arr.optJSONObject(i) ?: continue
                    val name = o.optString("name", "")
                    val desc = o.optString("description", "")
                    if (name.isNotEmpty()) sb.append("【").append(name).append("】\n")
                    if (desc.isNotEmpty()) sb.append(desc).append("\n\n")
                }
                sb.toString().trim()
            }.getOrElse { "隐私政策读取失败" }
        }

        @JavascriptInterface
        fun exportCrashLogs(): Boolean = onUi {
            try {
                val ts = TimeUtils.iso8601UTCDateTime().replace(":", "-")
                crashLogExportLauncher.launch("dadaIme_crash_log${ts}.zip")
                true
            } catch (_: Throwable) {
                false
            }
        } ?: false

        // ---------------- 通用 ----------------

        @JavascriptInterface
        fun openNative(page: String): Boolean {
            // 兼容旧方法名：不再启动任何原生 Fragment，只在当前 Web 壳内切换 hash 路由
            val route = when (page) {
                "theme" -> "/theme"
                "feedback" -> "/feedback"
                "handwriting" -> "/handwriting"
                "fulldisplay" -> "/fulldisplay"
                "clipboard" -> "/clipboard"
                "pair" -> "/pair"
                "userdict" -> "/userdict"
                "other" -> "/other"
                "about" -> "/about"
                "input" -> "/input"
                "keyboard" -> "/keyboard"
                "phrases" -> "/phrases"
                else -> return false
            }
            activity.runOnUiThread {
                activity.webView.evaluateJavascript(
                    "(window.dadaGo ? window.dadaGo('$route') : (location.hash = '#$route'));", null
                )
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

