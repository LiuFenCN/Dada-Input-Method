package com.dadashurufa.ime.shell.service

import android.content.ClipData
import android.content.ClipboardManager.OnPrimaryClipChangedListener
import android.content.ContentValues
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import com.dadashurufa.ime.shell.application.Launcher
import com.dadashurufa.ime.shell.database.DataBaseKT
import com.dadashurufa.ime.shell.database.entry.Clipboard
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.utils.clipboardManager
import java.io.File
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
    /** 最近一次「回退/远程写入剪贴板」的 URI：用于图片/文件分支的时间窗口兜底，防止 MIUI 多次回调把同一张图重复记入历史。 */
    @Volatile
    private var lastRemoteWriteUri: String? = null
    /** 内容级去重：最近一次已处理/已写入的图片内容哈希与时间。
     *  同一张图（即使 URI/文件名不同，如 MIUI 多次回调、发送失败回退写剪贴板）在短时间内
     *  重复到达时只记入历史一次，从根上杜绝「剪贴板里同一张图反复堆积」。 */
    @Volatile
    private var lastProcessedHash: String? = null
    @Volatile
    private var lastProcessedAt: Long = 0

    /** 剪贴板图片/文件缓存目录：跨端同步的内容先落到这里，
     *  再以 FileProvider URI 进入系统剪贴板，用户「粘贴」时才真正落到目标应用。 */
    val cacheDir: File
        get() = File(Launcher.instance.context.cacheDir, "clipboard_cache").apply { mkdirs() }

    /** 文本/图片/文件条目类型（与数据库 Clipboard.type 一致）。 */
    const val TYPE_TEXT = 0
    const val TYPE_IMAGE = 1
    const val TYPE_FILE = 2

    fun init() {
        Launcher.instance.context.clipboardManager.addPrimaryClipChangedListener(this)
        startPeriodicCleanup()
    }

    override fun onPrimaryClipChanged() {
        val isClipboardListening = AppPrefs.getInstance().clipboard.clipboardListening.getValue()
        val item = Launcher.instance.context.clipboardManager.primaryClip?.getItemAt(0)
        val text = item?.takeIf { it.text?.isNotBlank() == true }?.text?.toString()
        if (isClipboardListening && text != null) {
            clearConsumedKeepItems()
            val data = text.take(20000)
            DataBaseKT.instance.clipboardDao().insert(Clipboard(content = data))
            trimHistory()
            if (AppPrefs.getInstance().clipboard.clipboardSuggestion.getValue()) {
                AppPrefs.getInstance().internal.clipboardUpdateTime.setValue(System.currentTimeMillis())
                AppPrefs.getInstance().internal.clipboardUpdateContent.setValue(data)
            }
        }
        // 跨设备剪贴板同步：复制文本/图片/文件 → 广播到局域网其他设备。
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
        if (text != null) {
            if (syncOn) com.dadashurufa.ime.ImeCore.syncClipboardSafe(text.take(20000))
            return
        }
        // 图片/文件剪贴板：复制到缓存 → 记录历史 → 广播（图片与文件都参与剪贴板同步）
        val uri = item?.uri
        if (uri != null) {
            // 兜底 1：URI 指向我们自己的缓存目录文件（回退/远程写入剪贴板用的就是 FileProvider URI），
            // 该文件在写入剪贴板时已记入历史，这里任何回调都直接忽略，杜绝重复记入。
            val seg = uri.lastPathSegment
            if (seg != null && File(cacheDir, seg).exists()) return
            // 兜底 2：时间窗口（1500ms）内 URI 与上次写入一致则忽略。
            // 注意：不要在此清空 lastRemoteWriteUri，否则窗口内第 3 次回调会漏进来重新记入历史；
            // 时间窗过期后自然失效，新内容写入时会用新 URI 覆盖。
            val now = System.currentTimeMillis()
            val lastUri = lastRemoteWriteUri
            if (now - lastRemoteWriteAt < 1500 && lastUri != null && lastUri == uri.toString()) {
                return
            }
            // 记录本次处理的 URI：MIUI 等系统对同一次剪贴板变化会触发多次回调，
            // 只有第一次真正处理，后续重复回调在此被时间窗口拦截，杜绝同图重复记入历史。
            lastRemoteWriteAt = now
            lastRemoteWriteUri = uri.toString()
            lastRemoteWriteText = null
            handleUriClip(uri, syncOn)
        }
    }

    /** 本地剪贴板为 content:// URI（图片或文件）：复制到缓存、写入历史、按类型广播。 */
    private fun handleUriClip(uri: Uri, syncOn: Boolean) {
        try {
            val context = Launcher.instance.context
            val mime = context.contentResolver.getType(uri) ?: "application/octet-stream"
            val isImage = mime.startsWith("image/")
            val input = context.contentResolver.openInputStream(uri) ?: return
            val bytes = input.use { it.readBytes() }
            if (bytes.isEmpty()) return
            // 内容级去重：同一张图（即使 URI/命名不同）在 3 秒内重复到达只记入历史一次。
            // 拦截「MIUI 多次回调」与「发送失败→回退写剪贴板又触发回调」导致的同图重复堆积。
            val now = System.currentTimeMillis()
            val hash = hashBytes(bytes)
            if (now - lastProcessedAt < 3000 && lastProcessedHash == hash) return
            lastProcessedAt = now
            lastProcessedHash = hash
            val safeName = uri.lastPathSegment?.substringAfterLast('/')
                ?.replace(Regex("[/\\\\:*?\"<>|]"), "_") ?: ""
            val name = if (safeName.isBlank()) {
                val ext = if (isImage) ".png" else ".bin"
                "clip_${System.currentTimeMillis()}$ext"
            } else safeName
            val target = File(cacheDir, name)
            target.writeBytes(bytes)
            insertHistory(target.absolutePath, name, if (isImage) TYPE_IMAGE else TYPE_FILE)
            // 确保公共副本落到文件管理器可见目录（图片→Pictures/DadaClipboard，文件→Download/DadaClipboard），
            // 用户可从文件管理器直接选择发送；幂等复用，不重复写入副本。
            try {
                publicReadableUri(target, mime, isImage)
            } catch (_: Exception) {}
            if (syncOn) {
                com.dadashurufa.ime.ImeCore.broadcastPayloadSafe(
                    if (isImage) "image" else "file", name, mime, bytes
                )
            }
        } catch (_: Exception) {
            // 读取失败不致命
        }
    }

    /** 写入剪贴板历史（含图片/文件条目），并裁剪超限旧条目（连带删除被裁剪条目的文件）。 */
    private fun insertHistory(uri: String?, content: String, type: Int) {
        clearConsumedKeepItems()
        DataBaseKT.instance.clipboardDao().insert(
            Clipboard(content = content, type = type, uri = uri)
        )
        trimHistory()
    }

    /** 新复制到达时移除旧的固定（多为拆分片段）条目：用完即弃，避免历史越堆越多。 */
    fun clearConsumedKeepItems() {
        runCatching {
            val dao = DataBaseKT.instance.clipboardDao()
            val keep = dao.getAllKeep()
            if (keep.isNotEmpty()) {
                keep.forEach { item ->
                    item.uri?.let { p -> runCatching { java.io.File(p).delete() } }
                }
                dao.deleteKeepItems()
            }
        }
    }

    /** 剪贴板历史超过上限时裁剪最旧条目；被裁剪的图片/文件条目同步删除本地缓存与公共副本，避免文件堆积。 */
    private fun trimHistory() {
        val dao = DataBaseKT.instance.clipboardDao()
        val limit = AppPrefs.getInstance().clipboard.clipboardHistoryLimit.getValue()
        val num = max(dao.getCount() - limit, 0)
        if (num > 0) {
            dao.getOldest(num).forEach { deleteEntryFiles(it) }
            dao.deleteOldest(num)
        }
    }

    /** 删除剪贴板历史中的一条图片/文件条目：本地缓存文件 + 公共媒体库副本 + 数据库记录。 */
    fun deleteEntry(item: Clipboard) {
        try {
            deleteEntryFiles(item)
            DataBaseKT.instance.clipboardDao().delete(item)
        } catch (_: Exception) {}
    }

    /** 清空剪贴板历史：不再有置顶保留概念，全部清空并清理文件。 */
    fun clearHistoryExceptKeep() {
        try {
            val dao = DataBaseKT.instance.clipboardDao()
            dao.getAllNotKeep().forEach { deleteEntryFiles(it) }
            dao.getAllKeep().forEach { deleteEntryFiles(it) }
            dao.deleteAllExceptKeep()
        } catch (_: Exception) {}
    }

    /** 删除一条历史条目的文件：本地缓存文件 + 公共媒体库副本（仅图片/文件条目有）。 */
    private fun deleteEntryFiles(item: Clipboard) {
        item.uri?.let { path -> runCatching { File(path).delete() } }
        if (item.type == TYPE_IMAGE || item.type == TYPE_FILE) {
            deletePublicCopy(item.content, item.type == TYPE_IMAGE)
        }
    }

    /** 删除公共媒体库中的 DadaClipboard 副本（Android 10+，按文件名 + 相对路径匹配）。 */
    private fun deletePublicCopy(name: String, isImage: Boolean) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return
        try {
            val context = Launcher.instance.context
            val collection = if (isImage)
                MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
            else
                MediaStore.Files.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
            val relPath = if (isImage)
                Environment.DIRECTORY_PICTURES + "/DadaClipboard"
            else
                Environment.DIRECTORY_DOWNLOADS + "/DadaClipboard"
            val ids = context.contentResolver.query(
                collection,
                arrayOf(MediaStore.MediaColumns._ID),
                "${MediaStore.MediaColumns.DISPLAY_NAME}=? AND ${MediaStore.MediaColumns.RELATIVE_PATH}=?",
                arrayOf(name, "$relPath/"),
                null
            )?.use { c ->
                buildList {
                    while (c.moveToNext()) add(c.getLong(0))
                }
            } ?: emptyList()
            for (id in ids) {
                runCatching {
                    context.contentResolver.delete(Uri.withAppendedPath(collection, id.toString()), null, null)
                }
            }
        } catch (_: Exception) {}
    }

    /** 定时清理：每 30 分钟清扫一次孤儿文件（不再被历史引用的缓存文件与公共副本），防止目录无限堆积。 */
    private fun startPeriodicCleanup() {
        Thread {
            while (true) {
                try {
                    Thread.sleep(30 * 60 * 1000L)
                    sweepOrphanFiles()
                } catch (_: InterruptedException) {
                    break
                } catch (_: Exception) {}
            }
        }.apply { isDaemon = true }.start()
    }

    /** 清扫孤儿文件：删除不再被任何剪贴板历史引用的缓存文件与公共媒体库副本。 */
    fun sweepOrphanFiles() {
        try {
            val dao = DataBaseKT.instance.clipboardDao()
            val entries = dao.getAll()
            val referencedPaths = entries.mapNotNull { it.uri }.toSet()
            val referencedNames = entries
                .filter { it.type == TYPE_IMAGE || it.type == TYPE_FILE }
                .map { it.content }
                .toSet()
            cacheDir.listFiles()?.forEach { f ->
                if (f.absolutePath !in referencedPaths) f.delete()
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                val context = Launcher.instance.context
                val dirs = mapOf(
                    (Environment.DIRECTORY_PICTURES + "/DadaClipboard") to
                        MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY),
                    (Environment.DIRECTORY_DOWNLOADS + "/DadaClipboard") to
                        MediaStore.Files.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
                )
                for ((relPath, collection) in dirs) {
                    context.contentResolver.query(
                        collection,
                        arrayOf(MediaStore.MediaColumns._ID, MediaStore.MediaColumns.DISPLAY_NAME),
                        "${MediaStore.MediaColumns.RELATIVE_PATH}=?",
                        arrayOf("$relPath/"),
                        null
                    )?.use { c ->
                        while (c.moveToNext()) {
                            val id = c.getLong(0)
                            val name = c.getString(1)
                            if (name == null || name !in referencedNames) {
                                runCatching {
                                    context.contentResolver.delete(
                                        Uri.withAppendedPath(collection, id.toString()), null, null
                                    )
                                }
                            }
                        }
                    }
                }
            }
        } catch (_: Exception) {}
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

    /** 把从局域网其他设备收到的图片/文件写入系统剪贴板 + 记录剪贴板历史（不向局域网回播）。 */
    fun applyRemoteClip(uri: Uri, mime: String, name: String, filePath: String, isImage: Boolean) {
        val file = File(filePath)
        val publicUri = if (file.exists()) publicReadableUri(file, mime, isImage) else uri
        lastRemoteWriteAt = System.currentTimeMillis()
        lastRemoteWriteText = null
        lastRemoteWriteUri = publicUri.toString()
        // 预记录内容哈希，拦截随后 onPrimaryClipChanged 的回调重复记入历史
        try {
            lastProcessedHash = hashBytes(file.readBytes())
            lastProcessedAt = System.currentTimeMillis()
        } catch (_: Exception) {}
        suppressNextBroadcast = true
        Launcher.instance.context.clipboardManager.setPrimaryClip(
            ClipData.newUri(Launcher.instance.context.contentResolver, "dada_sync", publicUri)
        )
        insertHistory(filePath, name, if (isImage) TYPE_IMAGE else TYPE_FILE)
    }

    /** 点击剪贴板历史中的图片/文件条目：重新写入系统剪贴板，供用户在目标应用粘贴。
     *  关键：必须用「任何应用可读」的公共 URI（MediaStore / 系统媒体库），
     *  否则 QQ 等应用粘贴时读不了 FileProvider 私有缓存，出现「提示是否发送却发不出去」。
     *  返回 true 表示剪贴板已就绪（本次已写入或原本就是这张图），false 表示失败（文件缺失）。
     *  同一张图重复点击不再反复写入系统剪贴板，避免在剪贴板/历史里反复堆积同一张图。 */
    fun applyHistoryClip(item: Clipboard): Boolean {
        val path = item.uri
        if (path == null || !File(path).exists()) return false
        val context = Launcher.instance.context
        val file = File(path)
        val mime = if (item.type == TYPE_IMAGE) "image/*" else "application/octet-stream"
        val uri = publicReadableUri(file, mime, item.type == TYPE_IMAGE)
        // 系统剪贴板当前已是这张图：无需重复写入，直接可粘贴。
        if (context.clipboardManager.primaryClip?.getItemAt(0)?.uri?.toString() == uri.toString()) return true
        lastRemoteWriteAt = System.currentTimeMillis()
        lastRemoteWriteText = null
        lastRemoteWriteUri = uri.toString()
        // 预记录该图内容哈希：随后的 onPrimaryClipChanged 即使拿到不同 URI 的同图，
        // 也会被内容级去重拦截，不再重复记入历史。
        try {
            lastProcessedHash = hashBytes(file.readBytes())
            lastProcessedAt = System.currentTimeMillis()
        } catch (_: Exception) {}
        suppressNextBroadcast = true
        context.clipboardManager.setPrimaryClip(
            ClipData.newUri(context.contentResolver, "dada_sync", uri)
        )
        return true
    }

    /** 计算字节内容的 SHA-256 十六进制串（内容级去重用）。 */
    private fun hashBytes(bytes: ByteArray): String {
        val d = java.security.MessageDigest.getInstance("SHA-256").digest(bytes)
        val sb = StringBuilder(d.size * 2)
        for (b in d) sb.append("%02x".format(b))
        return sb.toString()
    }

    /** 把缓存文件转成「任何应用可读」的公共 URI：
     *  Android 10+ 复制进系统媒体库（Pictures/DadaClipboard 独立相册，不污染主相册；文件进 Download/DadaClipboard），
     *  返回 MediaStore content URI；旧系统或写入失败回退 FileProvider 私有 URI。
     *  幂等：同路径同名同大小的文件复用已存在的媒体库条目，不重复写入副本，
     *  保证同一张图返回稳定一致的 URI，供「系统剪贴板是否已是这张图」的判断使用。 */
    private fun publicReadableUri(file: File, mime: String, isImage: Boolean): Uri {
        val context = Launcher.instance.context
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            try {
                val collection = if (isImage)
                    MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
                else
                    MediaStore.Files.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
                val resolver = context.contentResolver
                val relPath = if (isImage)
                    Environment.DIRECTORY_PICTURES + "/DadaClipboard"
                else
                    Environment.DIRECTORY_DOWNLOADS + "/DadaClipboard"
                // 复用已存在的同名同路径同大小条目，避免每次调用都往媒体库多写一份副本
                val existing = resolver.query(
                    collection,
                    arrayOf(MediaStore.MediaColumns._ID),
                    "${MediaStore.MediaColumns.DISPLAY_NAME}=? AND " +
                        "${MediaStore.MediaColumns.RELATIVE_PATH}=? AND " +
                        "${MediaStore.MediaColumns.SIZE}=?",
                    arrayOf(file.name, "$relPath/", file.length().toString()),
                    null
                )?.use { c ->
                    if (c.moveToFirst()) Uri.withAppendedPath(collection, c.getLong(0).toString()) else null
                }
                if (existing != null) return existing
                val values = ContentValues().apply {
                    put(MediaStore.MediaColumns.DISPLAY_NAME, file.name)
                    put(MediaStore.MediaColumns.MIME_TYPE, mime)
                    put(MediaStore.MediaColumns.RELATIVE_PATH, relPath)
                    put(MediaStore.MediaColumns.IS_PENDING, 1)
                }
                val uri = resolver.insert(collection, values)
                if (uri != null) {
                    resolver.openOutputStream(uri)?.use { it.write(file.readBytes()) }
                    values.clear()
                    values.put(MediaStore.MediaColumns.IS_PENDING, 0)
                    resolver.update(uri, values, null, null)
                    return uri
                }
            } catch (_: Exception) {
                // MediaStore 写入失败 → 回退 FileProvider
            }
        }
        return androidx.core.content.FileProvider.getUriForFile(
            context, context.packageName + ".fileprovider", file
        )
    }
}
