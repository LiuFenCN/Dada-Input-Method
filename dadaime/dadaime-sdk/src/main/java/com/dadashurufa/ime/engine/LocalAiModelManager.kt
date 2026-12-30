package com.dadashurufa.ime.engine

import android.content.Context
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.net.HttpURLConnection
import java.net.URL

/**
 * 本地语义模型下载管理。
 *
 * bge-small-zh-v1.5（int8，约 24MB）随 APK 内置；Qwen3-Embedding-0.6B（量化 ONNX，约 625MB）
 * 作为可选的独立下载项：只在设置页手动点击后才联网下载，支持断点续传、进度查询、取消与删除。
 * 文件只保存在应用私有目录 filesDir/models/qwen3，不经过任何中转服务。
 */
object LocalAiModelManager {
    private const val TAG = "LocalAiModel"
    private const val REPO = "onnx-community/Qwen3-Embedding-0.6B-ONNX"
    private const val MODEL_NAME = "model_quantized.onnx"
    private const val TOKENIZER_NAME = "tokenizer.json"

    val totalBytes: Long = OnnxRuntimeBridge.QWEN_MODEL_BYTES + OnnxRuntimeBridge.QWEN_TOKENIZER_BYTES

    private data class RemoteFile(val name: String, val expected: Long, val paths: List<String>)

    private val remoteFiles = listOf(
        RemoteFile(
            TOKENIZER_NAME, OnnxRuntimeBridge.QWEN_TOKENIZER_BYTES,
            listOf(
                "https://huggingface.co/$REPO/resolve/main/$TOKENIZER_NAME",
                "https://hf-mirror.com/$REPO/resolve/main/$TOKENIZER_NAME"
            )
        ),
        RemoteFile(
            MODEL_NAME, OnnxRuntimeBridge.QWEN_MODEL_BYTES,
            listOf(
                "https://huggingface.co/$REPO/resolve/main/onnx/$MODEL_NAME",
                "https://hf-mirror.com/$REPO/resolve/main/onnx/$MODEL_NAME"
            )
        )
    )

    @Volatile private var downloading = false
    @Volatile private var cancelRequested = false
    @Volatile private var downloadedBytes = 0L
    @Volatile private var currentFile = ""
    @Volatile private var errorMessage = ""

    private fun dir(context: Context): File =
        File(context.applicationContext.filesDir, "models/qwen3").apply { if (!exists()) mkdirs() }

    private fun partFile(context: Context, name: String) = File(dir(context), "$name.part")

    private fun finalFile(context: Context, name: String) = File(dir(context), name)

    private fun existingBytes(context: Context): Long {
        var sum = 0L
        for (rf in remoteFiles) {
            val done = finalFile(context, rf.name)
            val part = partFile(context, rf.name)
            sum += when {
                done.isFile && done.length() == rf.expected -> rf.expected
                part.isFile -> part.length().coerceAtMost(rf.expected)
                else -> 0L
            }
        }
        return sum.coerceAtMost(totalBytes)
    }

    fun isDownloading(): Boolean = downloading

    /** 给设置页轮询用：模型状态、进度、文件大小、错误信息。 */
    fun statusJson(context: Context): String {
        val o = JSONObject()
        val installed = OnnxRuntimeBridge.isModelAvailable(context, "qwen3")
        val doneBytes = if (installed) totalBytes else existingBytes(context)
        o.put("bundledBge", OnnxRuntimeBridge.hasBundledModel(context, "bge"))
        o.put("bgeBytes", OnnxRuntimeBridge.BGE_MODEL_BYTES + OnnxRuntimeBridge.BGE_TOKENIZER_BYTES)
        o.put("qwenInstalled", installed)
        o.put("downloading", downloading)
        o.put("totalBytes", totalBytes)
        o.put("downloadedBytes", doneBytes)
        o.put("progress", if (installed) 100 else ((doneBytes * 100L) / totalBytes).toInt().coerceIn(0, 99))
        o.put("currentFile", currentFile)
        o.put("error", errorMessage)
        o.put("qwenModelBytes", OnnxRuntimeBridge.QWEN_MODEL_BYTES)
        o.put("qwenTokenizerBytes", OnnxRuntimeBridge.QWEN_TOKENIZER_BYTES)
        o.put("source", "huggingface.co/$REPO")
        return o.toString()
    }

    @Synchronized
    fun startDownload(context: Context) {
        if (downloading) return
        val app = context.applicationContext
        if (OnnxRuntimeBridge.isModelAvailable(app, "qwen3")) return
        downloading = true
        cancelRequested = false
        errorMessage = ""
        downloadedBytes = existingBytes(app)
        Thread({ downloadInternal(app) }, "dada-qwen-download").start()
    }

    fun cancel() {
        if (downloading) cancelRequested = true
    }

    /** 取消下载并删除已下载/半下载文件，释放约 625MB 空间。 */
    fun deleteQwen(context: Context) {
        val app = context.applicationContext
        if (downloading) {
            cancelRequested = true
            val deadline = System.currentTimeMillis() + 2500
            while (downloading && System.currentTimeMillis() < deadline) {
                try { Thread.sleep(40) } catch (_: InterruptedException) { break }
            }
        }
        val d = dir(app)
        d.listFiles()?.forEach { runCatching { it.delete() } }
        downloadedBytes = 0L
        errorMessage = ""
        currentFile = ""
    }

    private fun downloadInternal(context: Context) {
        try {
            var lastError = ""
            for (rf in remoteFiles) {
                if (cancelRequested) return
                val dst = finalFile(context, rf.name)
                if (dst.isFile && dst.length() == rf.expected) continue
                if (dst.exists()) dst.delete()
                val part = partFile(context, rf.name)
                if (part.isFile && part.length() > rf.expected) part.delete()
                currentFile = rf.name
                val ok = downloadOne(context, rf, part, lastError)
                if (!ok) {
                    if (cancelRequested) return
                    errorMessage = if (lastError.isNotBlank()) lastError else "下载失败，请检查网络后重试"
                    return
                }
                if (part.length() == rf.expected) {
                    if (dst.exists()) dst.delete()
                    if (!part.renameTo(dst)) {
                        errorMessage = "无法保存模型文件，请检查剩余存储空间"
                        return
                    }
                }
                downloadedBytes = existingBytes(context)
            }
            downloadedBytes = existingBytes(context)
        } catch (t: Throwable) {
            if (!cancelRequested) {
                errorMessage = "下载中断：${t.javaClass.simpleName}: ${t.message ?: "未知错误"}"
            }
        } finally {
            currentFile = ""
            downloading = false
            cancelRequested = false
        }
    }

    private fun downloadOne(
        context: Context,
        rf: RemoteFile,
        part: File,
        lastErrorRef: String
    ): Boolean {
        var lastError = lastErrorRef
        for (url in rf.paths) {
            if (cancelRequested) return false
            var conn: HttpURLConnection? = null
            try {
                var existing = if (part.isFile) part.length() else 0L
                if (existing > rf.expected) { part.delete(); existing = 0L }
                conn = (URL(url).openConnection() as HttpURLConnection).apply {
                    connectTimeout = 15_000
                    readTimeout = 30_000
                    instanceFollowRedirects = true
                    setRequestProperty("User-Agent", "DadaIME/1.0 (Android)")
                    setRequestProperty("Accept", "*/*")
                    if (existing > 0) setRequestProperty("Range", "bytes=$existing-")
                }
                val code = conn.responseCode
                if (code != HttpURLConnection.HTTP_OK && code != 206) {
                    if (code == 416) {
                        // Range 越界：多半是 .part 长度异常，清掉重下
                        part.delete()
                        lastError = "HTTP 416，已重置续传进度"
                    } else {
                        lastError = "HTTP $code"
                    }
                    continue
                }
                val append = code == 206 && existing > 0
                if (!append) existing = 0L
                val baseOther = (existingBytes(context) - existing).coerceAtLeast(0L)
                conn.inputStream.use { input ->
                    FileOutputStream(part, append).use { out ->
                        val buf = ByteArray(128 * 1024)
                        var written = existing
                        while (true) {
                            if (cancelRequested) return false
                            val n = input.read(buf)
                            if (n < 0) break
                            out.write(buf, 0, n)
                            written += n
                            downloadedBytes = (baseOther + written).coerceAtMost(totalBytes)
                            if (written > rf.expected) throw java.io.IOException("文件长度超过预期")
                        }
                        out.flush()
                    }
                }
                if (part.length() == rf.expected) return true
                lastError = "文件不完整（${part.length()}/${rf.expected}）"
                // 保留 .part 继续尝试下一个源续传；若下一个源不支持 Range 会从 0 重新写
            } catch (t: Throwable) {
                if (cancelRequested) return false
                lastError = "${t.javaClass.simpleName}: ${t.message ?: "网络错误"}"
            } finally {
                runCatching { conn?.disconnect() }
            }
        }
        errorMessage = if (lastError.isNotBlank()) lastError else "下载失败，请检查网络后重试"
        return false
    }
}
