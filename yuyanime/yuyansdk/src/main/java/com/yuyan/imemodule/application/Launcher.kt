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
            // 自研解码器词库：以 sentinel 文件是否齐全为准，不依赖版本门控。
            // 否则「更早版本已写过 dataDictVersion」会导致 decoder 拷贝被永久跳过，
            // 表现为中英文完全无法输入（无候选）。
            // ⚠️ 新增任何词库文件都必须同步加进这份 sentinel 列表：
            // copyFileOrDir 是整目录拷贝，但只在「列表里有文件缺失」时才触发。
            // 漏加 ⇒ 已安装的旧设备升级后判定 ready、永不重拷 ⇒ 该键盘零候选。
            val needed = listOf(
                "8105.dict.yaml", "base.dict.yaml", "stroke.dict.yaml",
                "en.dict.yaml", "en_ext.dict.yaml", "wubi86.dict.yaml"
            )
            val decoderReady = needed.all { File(decoderDir, it).exists() }
            if (!decoderReady) {
                copyFileOrDir(context, "decoder", "", decoderDir, true)
            }
            com.yuyan.inputmethod.DecoderEngine.attach(context)
            com.yuyan.inputmethod.PhraseStore.init(context)
            if (!com.yuyan.inputmethod.DecoderEngine.initialized) {
                com.yuyan.inputmethod.DecoderEngine.init(decoderDir)
            }
            // 跨设备同步（AI + mDNS 设备发现 + 剪贴板文本同步）：独立于解码核心的 JNI 会话。
            com.dadashurufa.ime.ImeCore.initSafe(context.filesDir.absolutePath)
            startRemoteClipboardPoller()
            startRemotePayloadPoller()
            // hw 词库仍按版本门控（手写独立库，与 Rime 无关）
            val pkgInfo = context.packageManager.getPackageInfo(context.packageName, 0)
            val currentVersion = pkgInfo.versionCodeCompat.toInt()
            val dataDictVersion = AppPrefs.getInstance().internal.dataDictVersion.getValue()
            if (dataDictVersion < currentVersion) {
                copyFileOrDir(context, "hw", "", CustomConstant.HW_DICT_PATH, true)
                AppPrefs.getInstance().internal.dataDictVersion.setValue(currentVersion)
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
     */
    private fun startRemoteClipboardPoller() {
        Thread {
            while (true) {
                try {
                    Thread.sleep(2000)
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
     * 轮询局域网其他设备推来的图片/文件负载：
     * 文件保存到公共「下载」目录，图片保存到「相册」并写入系统剪贴板（便于粘贴）。
     * 保存成功后 Toast 提示用户（避免文件存进内部目录用户看不到）。
     */
    private fun startRemotePayloadPoller() {
        Thread {
            while (true) {
                try {
                    Thread.sleep(2000)
                    if (!AppPrefs.getInstance().clipboard.clipboardSync.getValue() ||
                        !com.dadashurufa.ime.ImeCore.hasPairedDeviceSafe()
                    ) {
                        continue
                    }
                    val json = com.dadashurufa.ime.ImeCore.pollPayloadSafe() ?: continue
                    val obj = org.json.JSONObject(json)
                    val kind = obj.optString("kind", "file")
                    val name = obj.optString("name", "transfer_" + System.currentTimeMillis())
                    val mime = obj.optString("mime", "")
                    val b64 = obj.optString("data_b64", "")
                    if (b64.isEmpty()) continue
                    val bytes = android.util.Base64.decode(b64, android.util.Base64.DEFAULT)
                    if (bytes.isEmpty()) continue
                    val saved = savePayloadToPublic(kind, name, mime, bytes)
                    // 图片负载：写入系统剪贴板，便于直接粘贴到输入框
                    if (kind == "image") {
                        val target = java.io.File(saved)
                        if (target.exists()) {
                            val uri = androidx.core.content.FileProvider.getUriForFile(
                                context,
                                context.packageName + ".fileprovider",
                                target
                            )
                            ClipboardHelper.applyRemoteImage(uri, mime)
                        }
                    }
                    Log.i("Launcher", "收到跨端负载: $kind/$name ${bytes.size} bytes -> $saved")
                    // 主线程 Toast 提示用户文件已收到
                    val msg = if (kind == "image") "收到跨端图片，已保存到相册" else "收到跨端文件，已保存到下载"
                    android.os.Handler(android.os.Looper.getMainLooper()).post {
                        android.widget.Toast.makeText(context, msg, android.widget.Toast.LENGTH_SHORT).show()
                    }
                } catch (_: InterruptedException) {
                    break
                } catch (_: Exception) {
                    // 单次轮询失败不致命，继续下一轮
                }
            }
        }.apply { isDaemon = true }.start()
    }

    /** 保存接收到的负载到公共目录（Android 10+ 用 MediaStore；低版本写外部下载目录）。返回本地路径。 */
    private fun savePayloadToPublic(kind: String, name: String, mime: String, bytes: ByteArray): String {
        val safeName = if (name.isBlank()) {
            "dada_" + System.currentTimeMillis() + if (kind == "image") ".png" else ".bin"
        } else {
            name.replace(Regex("[/\\\\:*?\"<>|]"), "_")
        }
        val isImage = kind == "image"
        val mimeType = if (mime.isNotBlank()) mime else if (isImage) "image/png" else "application/octet-stream"
        try {
            if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.Q) {
                val collection = if (isImage) {
                    android.provider.MediaStore.Images.Media.EXTERNAL_CONTENT_URI
                } else {
                    android.provider.MediaStore.Downloads.EXTERNAL_CONTENT_URI
                }
                val values = android.content.ContentValues().apply {
                    put(android.provider.MediaStore.MediaColumns.DISPLAY_NAME, safeName)
                    put(android.provider.MediaStore.MediaColumns.MIME_TYPE, mimeType)
                    if (isImage) {
                        put(android.provider.MediaStore.Images.Media.DATE_ADDED, System.currentTimeMillis() / 1000)
                    }
                }
                val uri = context.contentResolver.insert(collection, values)
                if (uri != null) {
                    context.contentResolver.openOutputStream(uri)?.use { it.write(bytes) }
                    return uri.toString()
                }
            }
            // API < 29：写应用外部下载目录
            val dir = context.getExternalFilesDir(android.os.Environment.DIRECTORY_DOWNLOADS)
                ?: context.getExternalFilesDir(null) ?: File(context.filesDir, "transfers")
            dir.mkdirs()
            val f = File(dir, safeName)
            f.writeBytes(bytes)
            return f.absolutePath
        } catch (_: Exception) {
            // 回退到内部 transfers 目录
            val dir = File(context.filesDir, "transfers").apply { mkdirs() }
            val f = File(dir, safeName)
            return try {
                f.writeBytes(bytes)
                f.absolutePath
            } catch (_: Exception) {
                safeName
            }
        }
    }

    companion object {
        @SuppressLint("StaticFieldLeak")
        val instance = Launcher()
    }
}
