package com.yuyan.imemodule.application

import android.annotation.SuppressLint
import android.content.Context
import android.util.Log
import java.io.File
import androidx.appcompat.app.AppCompatDelegate
import androidx.preference.PreferenceManager
import com.yuyan.imemodule.data.emojicon.YuyanEmojiCompat
import com.yuyan.imemodule.data.theme.ThemeManager
import com.yuyan.imemodule.data.theme.ThemeManager.prefs
import com.yuyan.imemodule.database.DataBaseKT
import com.yuyan.imemodule.prefs.AppPrefs
import com.yuyan.imemodule.service.ClipboardHelper
import com.yuyan.imemodule.utils.AssetUtils.copyFileOrDir
import com.yuyan.imemodule.utils.versionCodeCompat
import com.yuyan.imemodule.utils.thread.ThreadPoolUtils
import com.yuyan.inputmethod.core.Kernel

class Launcher {
    lateinit var context: Context
        private set

    fun initData(context: Context) {
        this.context = context
        currentInit()
        onInitDataChildThread()
    }

    private fun currentInit() {
        AppPrefs.init(PreferenceManager.getDefaultSharedPreferences(context))
        ThemeManager.init(context.resources.configuration)
        DataBaseKT.instance.sideSymbolDao().getAllSideSymbolPinyin()  //操作一次查询，提前创建数据库，避免使用时才创建数据库
        ClipboardHelper.init()
    }

    /**
     * 可以在子线程初始化的操作
     */
    private fun onInitDataChildThread() {
        ThreadPoolUtils.executeSingleton {
            val decoderDir = context.getExternalFilesDir("decoder")?.absolutePath
                ?: (CustomConstant.RIME_DICT_PATH + "/decoder")
            // 自研解码器词库：sentinel 齐全 + assets 版本号双重门控。
            // sentinel 保证「新装设备必拷」（列表缺文件就拷）；
            // assets/decoder/.version 保证「已装旧设备词库有变更时重拷」——
            // 否则旧设备 base.dict.yaml 已存在会被 sentinel 永久跳过（词库更新不生效）。
            // ⚠️ 新增任何词库文件都必须同步加进这份 sentinel 列表。
            val needed = listOf(
                "8105.dict.yaml", "base.dict.yaml", "stroke.dict.yaml",
                "en.dict.yaml", "en_ext.dict.yaml", "wubi86.dict.yaml"
            )
            val decoderReady = needed.all { File(decoderDir, it).exists() }
            // assets 词库版本：词库有变更时递增 assets/decoder/.version。
            // 读不到时回退到 APK versionCode（兼容尚未带 .version 的旧包）。
            val pkgInfo = context.packageManager.getPackageInfo(context.packageName, 0)
            val currentVersion = pkgInfo.versionCodeCompat.toInt()
            val assetsDictVersion = runCatching {
                context.assets.open("decoder/.version").bufferedReader().use { it.readText().trim().toInt() }
            }.getOrDefault(currentVersion)
            val dataDictVersion = AppPrefs.getInstance().internal.dataDictVersion.getValue()
            if (!decoderReady || assetsDictVersion > dataDictVersion) {
                copyFileOrDir(context, "decoder", "", decoderDir, true)
                AppPrefs.getInstance().internal.dataDictVersion.setValue(assetsDictVersion)
            }
            com.yuyan.inputmethod.DecoderEngine.attach(context)
            com.yuyan.inputmethod.PhraseStore.init(context)
            if (!com.yuyan.inputmethod.DecoderEngine.initialized) {
                com.yuyan.inputmethod.DecoderEngine.init(decoderDir)
            }
            // 跨设备同步（AI + mDNS 设备发现 + 剪贴板文本同步）：独立于解码核心的 JNI 会话。
            val androidId = android.provider.Settings.Secure.getString(
                context.contentResolver, android.provider.Settings.Secure.ANDROID_ID) ?: ""
            com.dadashurufa.ime.ImeCore.initSafe(context.filesDir.absolutePath, androidId)
            // 密码保险箱（kdbx）：文件固定放在应用私有目录 filesDir/vault.kdbx
            com.dadashurufa.ime.ImeCore.vaultInitSafe(java.io.File(context.filesDir, "vault.kdbx").absolutePath)
            startRemoteClipboardPoller()
            startRemotePayloadPoller()
            // hw 词库（手写独立库）：与 decoder 同一 assets 版本节奏。
            // 若 decoder 刚重拷（旧 dataDictVersion < assetsDictVersion），这里再整目录
            // 覆盖一次 hw（内容未变时无害），保证版本门控唯一、可预测。
            if (dataDictVersion < assetsDictVersion) {
                copyFileOrDir(context, "hw", "", CustomConstant.HW_DICT_PATH, true)
                AppPrefs.getInstance().internal.dataDictVersion.setValue(assetsDictVersion)
            }
            Kernel.resetIme()  // 解决词库复制慢，导致先调用初始化问题
            YuyanEmojiCompat.init(context)
            //初始化键盘主题
            val isFollowSystemDayNight = prefs.followSystemDayNightTheme.getValue()
            if (isFollowSystemDayNight) {
                AppCompatDelegate.setDefaultNightMode(AppCompatDelegate.MODE_NIGHT_FOLLOW_SYSTEM)
            }
        }
    }

    /**
     * 轮询局域网其他设备推来的剪贴板文本，写入系统剪贴板（防回环：写剪贴板时不向局域网回播）。
     * 开关 `clipboard.clipboardSync` 关闭时不接收（避免用户关闭后仍被覆盖剪贴板）。
     * 广播端已在「复制行为」时立即广播（onPrimaryClipChanged → syncClipboard），
     * 这里仅做接收侧快速取用：间隔压到 500ms，接近即时的跨端同步。
     */
    private fun startRemoteClipboardPoller() {
        Thread {
            while (true) {
                try {
                    Thread.sleep(500)
                    if (!AppPrefs.getInstance().clipboard.clipboardSync.getValue() ||
                        !com.dadashurufa.ime.ImeCore.hasPairedDeviceSafe()
                    ) {
                        continue
                    }
                    val text = com.dadashurufa.ime.ImeCore.pollReceivedClipboardSafe() ?: continue
                    Log.i("Launcher", "poll收到跨端剪贴板: [${text.take(50)}] len=${text.length}")
                    if (text.isNotBlank()) {
                        ClipboardHelper.applyRemoteClipboard(text.take(20000))
                        Log.i("Launcher", "已写入系统剪贴板: [${text.take(50)}]")
                    } else {
                        Log.w("Launcher", "poll到空白内容，跳过写入")
                    }
                } catch (_: InterruptedException) {
                    break
                } catch (e: Exception) {
                    Log.e("Launcher", "跨端剪贴板接收异常", e)
                }
            }
        }.apply { isDaemon = true }.start()
    }

    /**
     * 轮询局域网其他设备推来的剪贴板图片/文件负载：
     * 写入系统剪贴板（内部缓存 + FileProvider URI），供用户在目标应用「粘贴」时使用。
     * 不自动保存到相册/下载、不弹 Toast —— 剪贴板同步的内容只进剪贴板，
     * 用户执行「粘贴」操作时才真正落到设备上。
     */
    private fun startRemotePayloadPoller() {
        Thread {
            while (true) {
                try {
                    Thread.sleep(500)
                    if (!AppPrefs.getInstance().clipboard.clipboardSync.getValue() ||
                        !com.dadashurufa.ime.ImeCore.hasPairedDeviceSafe()
                    ) {
                        continue
                    }
                    val json = com.dadashurufa.ime.ImeCore.pollPayloadSafe() ?: continue
                    val obj = org.json.JSONObject(json)
                    val kind = obj.optString("kind", "image")
                    if (kind != "image" && kind != "file") {
                        Log.w("Launcher", "收到非剪贴板负载 kind=$kind 忽略（剪贴板同步仅文本/图片/文件）")
                        continue
                    }
                    val isImage = kind == "image"
                    val name = obj.optString("name", "clipboard_" + System.currentTimeMillis())
                    val mime = obj.optString(
                        "mime", if (isImage) "image/png" else "application/octet-stream"
                    )
                    val b64 = obj.optString("data_b64", "")
                    if (b64.isEmpty()) continue
                    val bytes = android.util.Base64.decode(b64, android.util.Base64.DEFAULT)
                    if (bytes.isEmpty()) continue
                    val safeName = name.replace(Regex("[/\\\\:*?\"<>|]"), "_")
                    val dir = ClipboardHelper.cacheDir
                    val target = File(
                        dir,
                        if (safeName.isBlank()) {
                            "clipboard_${System.currentTimeMillis()}.${if (isImage) "png" else "bin"}"
                        } else safeName
                    )
                    target.writeBytes(bytes)
                    val uri = androidx.core.content.FileProvider.getUriForFile(
                        context,
                        context.packageName + ".fileprovider",
                        target
                    )
                    ClipboardHelper.applyRemoteClip(
                        uri,
                        if (mime.isNotBlank()) mime else "application/octet-stream",
                        safeName,
                        target.absolutePath,
                        isImage
                    )
                    Log.i(
                        "Launcher",
                        "收到跨端剪贴板${if (isImage) "图片" else "文件"} -> 已写入系统剪贴板 (${bytes.size} bytes)"
                    )
                } catch (_: InterruptedException) {
                    break
                } catch (_: Exception) {
                    // 单次轮询失败不致命，继续下一轮
                }
            }
        }.apply { isDaemon = true }.start()
    }

    companion object {
        @SuppressLint("StaticFieldLeak")
        val instance = Launcher()
    }
}
