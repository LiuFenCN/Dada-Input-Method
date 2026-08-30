package com.yuyan.imemodule.service

import android.content.ClipData
import android.content.ClipboardManager.OnPrimaryClipChangedListener
import android.net.Uri
import com.yuyan.imemodule.application.Launcher
import com.yuyan.imemodule.database.DataBaseKT
import com.yuyan.imemodule.database.entry.Clipboard
import com.yuyan.imemodule.prefs.AppPrefs
import com.yuyan.imemodule.utils.clipboardManager
import kotlin.math.max

/**
 * 剪切板监听
 * 移除使用广播监听方式，解决部分手机后台无法启动监听服务异常(API level 31)。
 */
object ClipboardHelper : OnPrimaryClipChangedListener {

    /** 置位后下一次剪贴板变化由「局域网接收写剪贴板」触发，不向局域网回播（防回环）。 */
    @Volatile
    var suppressNextBroadcast: Boolean = false

    /** 上次「局域网接收写剪贴板」的时间戳与内容（时间窗口防回环兜底）。 */
    @Volatile
    private var lastRemoteWriteAt: Long = 0
    @Volatile
    private var lastRemoteWriteText: String? = null

    fun init() {
        Launcher.instance.context.clipboardManager.addPrimaryClipChangedListener(this)
    }

    override fun onPrimaryClipChanged() {
        val isClipboardListening = AppPrefs.getInstance().clipboard.clipboardListening.getValue()
        val item = Launcher.instance.context.clipboardManager.primaryClip?.getItemAt(0)
        val text = item?.takeIf { it.text?.isNotBlank() == true }?.text?.toString()
        if (isClipboardListening && text != null) {
            val data = text.take(20000)
            DataBaseKT.instance.clipboardDao().insert(Clipboard(content = data))
            val num = max(DataBaseKT.instance.clipboardDao().getCount() - AppPrefs.getInstance().clipboard.clipboardHistoryLimit.getValue(), 0)
            DataBaseKT.instance.clipboardDao().deleteOldest(num)
            if (AppPrefs.getInstance().clipboard.clipboardSuggestion.getValue()) {
                AppPrefs.getInstance().internal.clipboardUpdateTime.setValue(System.currentTimeMillis())
                AppPrefs.getInstance().internal.clipboardUpdateContent.setValue(data)
            }
        }
        // 跨设备剪贴板同步：复制文本 → 广播到局域网其他设备。
        // 防回环：
        // 1. suppressNextBroadcast 一次性标志（首个回调立即消费）；
        // 2. 时间窗口兜底：MIUI 的 setPrimaryClip 常触发多次 onPrimaryClipChanged，
        //    一次性标志只能挡住第一次，后续回调用「上次远程写入时间+内容」判断忽略。
        if (suppressNextBroadcast) {
            suppressNextBroadcast = false
            return
        }
        val now = System.currentTimeMillis()
        val lastRemoteText = lastRemoteWriteText
        if (now - lastRemoteWriteAt < 1500 && lastRemoteText != null && lastRemoteText == text) {
            return
        }
        val syncOn = AppPrefs.getInstance().clipboard.clipboardSync.getValue()
        if (!syncOn) return
        if (text != null) {
            com.dadashurufa.ime.ImeCore.syncClipboardSafe(text.take(20000))
            return
        }
        // 图片/文件剪贴板：读 URI 内容并按图片负载广播
        val uri = item?.uri
        if (uri != null) {
            broadcastUriPayload(uri)
        }
    }

    /** 把剪贴板中的 content:// URI 内容作为图片/文件负载广播到已配对设备。 */
    private fun broadcastUriPayload(uri: Uri) {
        try {
            val context = Launcher.instance.context
            val mime = context.contentResolver.getType(uri) ?: "application/octet-stream"
            val name = uri.lastPathSegment?.substringAfterLast('/')
                ?: "clipboard_${System.currentTimeMillis()}"
            val bytes = context.contentResolver.openInputStream(uri)?.use { it.readBytes() }
                ?: return
            if (bytes.isEmpty()) return
            val kind = if (mime.startsWith("image/")) "image" else "file"
            com.dadashurufa.ime.ImeCore.broadcastPayloadSafe(kind, name, mime, bytes)
        } catch (_: Exception) {
            // 读取失败不致命
        }
    }

    /** 把从局域网其他设备收到的文本写入系统剪贴板（不向局域网回播）。 */
    fun applyRemoteClipboard(text: String) {
        lastRemoteWriteAt = System.currentTimeMillis()
        lastRemoteWriteText = text
        suppressNextBroadcast = true
        Launcher.instance.context.clipboardManager.setPrimaryClip(
            ClipData.newPlainText("dada_sync", text)
        )
    }

    /** 把从局域网其他设备收到的图片写入系统剪贴板（不向局域网回播）。 */
    fun applyRemoteImage(uri: Uri, mime: String) {
        lastRemoteWriteAt = System.currentTimeMillis()
        lastRemoteWriteText = null
        suppressNextBroadcast = true
        Launcher.instance.context.clipboardManager.setPrimaryClip(
            ClipData.newUri(Launcher.instance.context.contentResolver, "dada_sync_image", uri)
        )
    }
}
