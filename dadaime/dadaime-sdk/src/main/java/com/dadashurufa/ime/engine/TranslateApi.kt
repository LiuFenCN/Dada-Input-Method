package com.dadashurufa.ime.engine

import com.dadashurufa.ime.DecoderNative
import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder

/**
 * 【哒哒输入法】在线翻译核心（Android 端）。
 * 与 Windows 端 Translate.cpp 语义一致：
 * - 短文本优先 MyMemory（国内可达、稳定），失败退回 Google gtx；
 * - 长文本自动按 <=450 字符分块（MyMemory 单次上限 500 字符）；
 * - 语言方向自动判定：含 CJK → 中译英，否则英译中；
 * - 单次上限 4000 字符，超限/失败返回空串（由调用方保留原文）。
 */
object TranslateApi {

    private const val MAX_LEN = 4000
    private const val CHUNK = 450

    /** 翻译文本；失败/超限返回空串，调用方应保留原文。 */
    fun translate(text: String): String {
        if (text.isBlank()) return ""
        if (text.length > MAX_LEN) return ""
        val isZh = containsCjk(text)
        val sb = StringBuilder()
        for (part in splitChunks(text, CHUNK)) {
            if (part.isEmpty()) continue
            // 【20261227 验收反馈】先查内置本地词典（与候选栏快捷翻译同一份数据）：
            // MyMemory 对「我们」会把记忆库里的劣质译文 "Us" 放在 responseData 首位，
            // 而本地词典是 "we"，导致候选栏显示 we、三空格翻译却变成 Us。
            // 本地词典能精确命中的词直接采用，不联网，既一致又稳定。
            val local = localExact(part, isZh)
            if (local != null) {
                sb.append(local)
                continue
            }
            var r = translateMyMemory(part, isZh)
            if (r.isEmpty()) {
                r = translateGoogle(part, isZh)  // 兜底
                if (r.isEmpty()) return ""       // 任一块失败则整体放弃
            }
            sb.append(r)
        }
        return sb.toString()
    }

    /** 内置本地词典精确命中（中文→英文）；保留块首尾空白，未命中返回 null。 */
    private fun localExact(part: String, isZh: Boolean): String? {
        if (!isZh) return null
        val key = part.trim()
        if (key.isEmpty()) return null
        val tr = runCatching { DecoderNative.translateLocal(key, "en") }.getOrNull()?.trim()
        if (tr.isNullOrEmpty()) return null
        val lead = part.takeWhile { it.isWhitespace() }
        val trail = part.takeLastWhile { it.isWhitespace() }
        return lead + tr + trail
    }

    /** 含 CJK（汉字）则判为中文，译成英文；否则译成中文。 */
    private fun containsCjk(s: String): Boolean {
        for (c in s) {
            val cp = c.code
            if (cp in 0x4E00..0x9FFF) return true
            if (cp in 0x3400..0x4DBF) return true  // 扩展 A
        }
        return false
    }

    /** 按 <=chunk 字符切块，尽量在空白/中英标点处断，避免拆词。 */
    private fun splitChunks(text: String, chunk: Int): List<String> {
        val chunks = mutableListOf<String>()
        val breaks = " \t\n\r.,;:!?\"'()[]\u3002\uff0c\uff1b\uff1a\uff01\uff1f\u201c\u201d"
        val n = text.length
        var pos = 0
        while (pos < n) {
            var end = if (pos + chunk < n) pos + chunk else n
            if (end < n) {
                var brk = -1
                var i = end
                while (i > pos) {
                    if (breaks.indexOf(text[i]) >= 0) { brk = i; break }
                    i--
                }
                if (brk > pos && end - brk <= 80) end = brk + 1
            }
            chunks.add(text.substring(pos, end))
            pos = end
        }
        return chunks
    }

    /** 与 Windows 端一致：空格编码为 %20（而非 +）。 */
    private fun encode(s: String): String =
        URLEncoder.encode(s, "UTF-8").replace("+", "%20")

    private fun translateMyMemory(text: String, isZh: Boolean): String {
        val langpair = if (isZh) "zh-CN|en" else "en|zh-CN"
        val url = "https://api.mymemory.translated.net/get?q=${encode(text)}&langpair=${URLEncoder.encode(langpair, "UTF-8")}"
        return try {
            val body = httpGet(url, 10000)
            if (body.isEmpty()) return ""
            val json = JSONObject(body)
            if (json.optInt("responseStatus", -1) != 200) return ""
            var tr = json.getJSONObject("responseData").optString("translatedText", "")
            // 【哒哒输入法】MyMemory 的 translatedText 可能是低质机器翻译，含
            // '<' '>' 占位符残留（如 "(OS) <Haha>"）；此时从 matches 记忆库择优。
            if (tr.contains('<') || tr.contains('>')) {
                tr = bestFromMatches(json.optJSONArray("matches"), text)
            }
            tr
        } catch (_: Exception) {
            ""
        }
    }

    /** 从 MyMemory matches 记忆库中挑最佳条目：过滤占位符残留与未翻译项，
     *  其余按 match 降序、quality 降序取最优；无合适项返回空串（走 Google 兜底）。 */
    private fun bestFromMatches(matches: JSONArray?, segment: String): String {
        if (matches == null) return ""
        var best = ""
        var bestMatch = -1.0
        var bestQuality = -1
        for (i in 0 until matches.length()) {
            val m = matches.optJSONObject(i) ?: continue
            val t = m.optString("translation", "")
            if (t.isEmpty() || t.contains('<') || t.contains('>')) continue
            if (t == segment) continue  // 未翻译（返回原文）
            val match = m.optDouble("match", -1.0)
            val quality = m.optInt("quality", -1)
            if (match > bestMatch || (match == bestMatch && quality > bestQuality)) {
                bestMatch = match
                bestQuality = quality
                best = t
            }
        }
        return best
    }

    private fun translateGoogle(text: String, isZh: Boolean): String {
        val sl = if (isZh) "zh-CN" else "en"
        val tl = if (isZh) "en" else "zh-CN"
        val url = "https://translate.googleapis.com/translate_a/single?client=gtx&dt=t&sl=$sl&tl=$tl&q=${encode(text)}"
        return try {
            val body = httpGet(url, 15000)
            if (body.isEmpty()) return ""
            val arr = JSONArray(body)
            val sb = StringBuilder()
            for (i in 0 until arr.length()) {
                val seg = arr.optJSONArray(i) ?: continue
                if (seg.length() == 0) continue
                sb.append(seg.optString(0, ""))
            }
            sb.toString()
        } catch (_: Exception) {
            ""
        }
    }

    private fun httpGet(urlStr: String, timeoutMs: Int): String {
        val conn = URL(urlStr).openConnection() as HttpURLConnection
        try {
            conn.connectTimeout = timeoutMs
            conn.readTimeout = timeoutMs
            conn.requestMethod = "GET"
            conn.setRequestProperty("User-Agent", "Mozilla/5.0")
            conn.setRequestProperty("Accept", "*/*")
            if (conn.responseCode != 200) return ""
            return conn.inputStream.bufferedReader().use { it.readText() }
        } catch (_: Exception) {
            return ""
        } finally {
            conn.disconnect()
        }
    }
}
