package com.dadashurufa.ime.shell.utils

import android.content.Context
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.text.SimpleDateFormat
import java.util.Locale
import java.util.TimeZone

/**
 * 基于 GitHub Releases 的在线更新。
 *
 * 只请求公开仓库的最新 Release：
 * - 解析 Android APK 资产文件名中的版本码（MMddHHmm）与本地 versionCode 比较；
 * - 下载到应用私有目录后交给系统 PackageInstaller 安装。
 */
object GithubUpdateManager {
    const val API_LATEST = "https://api.github.com/repos/LiuFenCN/Dada-Input-Method/releases/latest"
    const val RELEASE_PAGE = "https://github.com/LiuFenCN/Dada-Input-Method/releases"

    data class UpdateInfo(
        val tag: String,
        val versionName: String,
        val versionCode: Int,
        val hasUpdate: Boolean,
        val apkName: String,
        val apkUrl: String,
        val apkSize: Long,
        val releaseUrl: String,
        val releaseNotes: String,
        val publishedAt: String
    )

    fun fetchLatest(localVersionCode: Int): Result<UpdateInfo> = runCatching {
        val conn = (URL(API_LATEST).openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 12000
            readTimeout = 12000
            instanceFollowRedirects = true
            setRequestProperty("Accept", "application/vnd.github+json")
            setRequestProperty("User-Agent", "DadaIME-Android/${android.os.Build.MODEL}")
            setRequestProperty("X-GitHub-Api-Version", "2022-11-28")
        }
        try {
            val code = conn.responseCode
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val body = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
            if (code !in 200..299) {
                val msg = when (code) {
                    403, 429 -> "GitHub API 请求过于频繁，请稍后再试"
                    404 -> "未找到 GitHub Release"
                    else -> "GitHub 请求失败（HTTP $code）"
                }
                throw IllegalStateException(msg)
            }
            val root = JSONObject(body)
            val tag = root.optString("tag_name", "")
            val htmlUrl = root.optString("html_url", RELEASE_PAGE)
            val publishedAt = root.optString("published_at", "")
            val notes = root.optString("body", "").trim()
            val assets = root.optJSONArray("assets")
            var bestVersion = 0
            var bestName = ""
            var bestUrl = ""
            var bestSize = 0L
            if (assets != null) {
                for (i in 0 until assets.length()) {
                    val a = assets.optJSONObject(i) ?: continue
                    val name = a.optString("name", "")
                    if (!name.endsWith(".apk", ignoreCase = true)) continue
                    val vc = parseVersionCodeFromName(name) ?: continue
                    if (vc > bestVersion) {
                        bestVersion = vc
                        bestName = name
                        bestUrl = a.optString("browser_download_url", "")
                        bestSize = a.optLong("size", 0L)
                    }
                }
            }
            if (bestVersion <= 0 || bestUrl.isEmpty()) {
                throw IllegalStateException("最新 Release 中没有可用的 Android 安装包")
            }
            val year = yearFromPublishedAt(publishedAt)
            val versionName = formatVersionName(year, bestVersion)
            UpdateInfo(
                tag = tag,
                versionName = versionName,
                versionCode = bestVersion,
                hasUpdate = bestVersion > localVersionCode,
                apkName = bestName,
                apkUrl = bestUrl,
                apkSize = bestSize,
                releaseUrl = htmlUrl,
                releaseNotes = notes.take(1200),
                publishedAt = publishedAt
            )
        } finally {
            conn.disconnect()
        }
    }

    fun downloadApk(url: String, dest: File, onProgress: (Int) -> Unit): Result<File> = runCatching {
        dest.parentFile?.mkdirs()
        val tmp = File(dest.parentFile, dest.name + ".part")
        if (tmp.exists()) tmp.delete()
        val conn = (URL(url).openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 15000
            readTimeout = 30000
            instanceFollowRedirects = true
            setRequestProperty("Accept", "application/octet-stream")
            setRequestProperty("User-Agent", "DadaIME-Android/${android.os.Build.MODEL}")
        }
        try {
            val code = conn.responseCode
            if (code !in 200..299) throw IllegalStateException("下载失败（HTTP $code）")
            val total = conn.getHeaderField("Content-Length")?.toLongOrNull() ?: -1L
            var readTotal = 0L
            var lastPct = -1
            conn.inputStream.use { input ->
                FileOutputStream(tmp).use { out ->
                    val buf = ByteArray(64 * 1024)
                    while (true) {
                        val n = input.read(buf)
                        if (n <= 0) break
                        out.write(buf, 0, n)
                        readTotal += n
                        if (total > 0) {
                            val pct = ((readTotal * 100) / total).toInt().coerceIn(0, 100)
                            if (pct != lastPct) {
                                lastPct = pct
                                onProgress(pct)
                            }
                        }
                    }
                    out.flush()
                }
            }
            if (tmp.length() < 1024 * 1024) throw IllegalStateException("下载的安装包不完整")
            if (dest.exists()) dest.delete()
            if (!tmp.renameTo(dest)) {
                tmp.copyTo(dest, overwrite = true)
                tmp.delete()
            }
            onProgress(100)
            dest
        } finally {
            try { conn.disconnect() } catch (_: Exception) {}
        }
    }

    private fun parseVersionCodeFromName(name: String): Int? {
        // dadashurufa-ime_12281955_release.apk / dadashurufa-ime-12281955-release.apk
        val m = Regex("(?:[_-])(\\d{6,10})(?:[_-])").find(name) ?: return null
        return m.groupValues[1].toIntOrNull()
    }

    private fun yearFromPublishedAt(publishedAt: String): String {
        if (publishedAt.length >= 4 && publishedAt.take(4).all { it.isDigit() }) {
            return publishedAt.take(4)
        }
        return SimpleDateFormat("yyyy", Locale.US).apply {
            timeZone = TimeZone.getTimeZone("Asia/Shanghai")
        }.format(java.util.Date())
    }

    private fun formatVersionName(year: String, versionCode: Int): String {
        val s = versionCode.toString().padStart(8, '0')
        // MMddHHmm -> yyyyMMdd.HHmm
        return year + s.substring(0, 4) + "." + s.substring(4)
    }

    fun downloadedApk(context: Context): File {
        val dir = File(context.filesDir, "updates")
        if (!dir.exists()) dir.mkdirs()
        return File(dir, "dadashurufa-update.apk")
    }
}