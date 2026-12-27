package com.dadashurufa.ime.engine

import android.content.Context
import com.dadashurufa.ime.DecoderNative
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.ConcurrentHashMap

/**
 * 常用语数据层（E1）。
 * - 持久化在 app 私有目录 `phrases.json`（JSON 数组：[{"text","keyword"}]，keyword 仅为旧数据兼容保留）。
 * - 匹配（20261227 起按用户要求改为「按内容前几个字」）：
 *   · 中文内容 → 内容开头的完整拼音 / 拼音首字母前缀（如「北京市朝阳区」打 bei / bj 都能出）；
 *   · 纯数字/字母内容 → 内容本身的前缀（如 1314520 打 1 / 13 / 131 才出，打 5 绝不出）；
 *   · 已上屏的中文/文字内容 → 直接按内容字面前缀匹配。
 *   · **不再使用 keyword（快捷码）做任何匹配**，旧的自动截取数字当快捷码逻辑已彻底删除。
 * - 支持运行时增删改、导出/导入（便于换机迁移与分享）。
 */
data class Phrase(val text: String, val keyword: String = "")

object PhraseStore {
    private lateinit var file: File
    private val list = mutableListOf<Phrase>()
    private var loaded = false

    fun init(context: Context) {
        file = File(context.filesDir, "phrases.json")
        load()
    }

    fun load() {
        list.clear()
        if (file.exists()) {
            try {
                val arr = JSONArray(file.readText())
                for (i in 0 until arr.length()) {
                    val o = arr.optJSONObject(i) ?: continue
                    val text = o.optString("text").trim()
                    val keyword = o.optString("keyword")
                    // 常用语只要求有内容；旧数据里即使没有快捷码也不再被丢弃
                    if (text.isNotEmpty()) {
                        list.add(Phrase(text, keyword))
                    }
                }
            } catch (_: Exception) {
                // 损坏文件：忽略，保持空列表
            }
        }
        loaded = true
    }

    fun save() {
        try {
            val arr = JSONArray()
            for (p in list) {
                val o = JSONObject()
                o.put("text", p.text)
                o.put("keyword", p.keyword)
                arr.put(o)
            }
            val tmp = File(file.parentFile, file.name + ".tmp")
            tmp.writeText(arr.toString(2))
            if (!tmp.renameTo(file)) {
                file.writeText(arr.toString(2))
                tmp.delete()
            }
        } catch (_: Exception) {
            // 写入失败：内存中仍保留，下次成功时落盘
        }
    }

    fun all(): List<Phrase> = list.toList()

    /** 新增常用语：触发只按内容前几个字，不再接收/生成快捷码（参数保留仅为接口兼容）。 */
    fun add(text: String, keyword: String = "") {
        val t = text.trim()
        if (t.isEmpty()) return
        if (list.none { it.text == t }) {
            list.add(Phrase(t, ""))
            codesCache.clear()
            save()
        }
    }

    fun update(index: Int, text: String, keyword: String = "") {
        val t = text.trim()
        if (index !in list.indices || t.isEmpty()) return
        list[index] = Phrase(t, "")
        codesCache.clear()
        save()
    }

    fun removeAt(index: Int) {
        if (index !in list.indices) return
        list.removeAt(index)
        codesCache.clear()
        save()
    }

    /** 按内容删除（供设置页稳定删除：不依赖列表下标，避免刷新/点击串行时删错或删不掉）。 */
    fun removeByText(text: String): Boolean {
        val t = text.trim()
        if (t.isEmpty()) return false
        val removed = list.removeAll { it.text == t }
        if (removed) {
            codesCache.clear()
            save()
        }
        return removed
    }

    /** 按旧内容定位并更新（编辑时即使设置页列表下标过期也不会改错条目）。 */
    fun updateByText(oldText: String, text: String, keyword: String = ""): Boolean {
        val oldT = oldText.trim()
        val t = text.trim()
        if (oldT.isEmpty() || t.isEmpty()) return false
        val idx = list.indexOfFirst { it.text == oldT }
        if (idx < 0) return false
        // 改成已存在的另一条内容时直接合并去重，避免列表出现重复项
        if (t != oldT && list.any { it.text == t }) {
            list.removeAt(idx)
        } else {
            list[idx] = Phrase(t, "")
        }
        codesCache.clear()
        save()
        return true
    }

    private val toneMap: Map<Char, Char> = buildMap {
        "āáǎà".forEach { put(it, 'a') }
        "ēéěè".forEach { put(it, 'e') }
        "īíǐì".forEach { put(it, 'i') }
        "ōóǒò".forEach { put(it, 'o') }
        "ūúǔù".forEach { put(it, 'u') }
        "ǖǘǚǜü".forEach { put(it, 'v') }
        "ńňǹ".forEach { put(it, 'n') }
        "ḿ".forEach { put(it, 'm') }
    }

    private class Codes(
        /** 内容本身的字母/数字原文（小写），如 "1314520" / "email" */
        val textRaw: String,
        /** 内容开头的完整拼音（去声调），如「北京市」→ "beijingshi" */
        val textFull: String,
        /** 内容开头的拼音首字母，如「北京市」→ "bjs" */
        val textHead: String,
        /** 内容前 3 个有效字的完整拼音（不足 3 字按整条），作为全拼通道的触发门槛 */
        val fullMin: String,
        /** 内容前 3 个有效字的拼音首字母，作为首字母通道的触发门槛 */
        val headMin: String,
        /** 内容前 3 个有效字符原文（数字/字母），作为原文通道的触发门槛 */
        val rawMin: String,
        /** 字面匹配所需的最少有效字符数（3，短于 3 字的常用语按整条长度） */
        val literalMin: Int,
    )

    private val codesCache = ConcurrentHashMap<String, Codes>()

    private fun plainPinyin(text: String): String {
        val toned = runCatching { DecoderNative.pinyinTonedSafe(text) }.getOrDefault("")
        if (toned.isNotEmpty()) {
            val sb = StringBuilder(toned.length)
            for (c in toned.lowercase()) {
                val mapped = toneMap[c] ?: c
                if (mapped in 'a'..'z') sb.append(mapped)
            }
            if (sb.isNotEmpty()) return sb.toString()
        }
        return text.lowercase().filter { it in 'a'..'z' }
    }

    private fun meaningfulCount(s: String): Int = s.count { it.isLetterOrDigit() }

    /** 触发串只由【内容本身】推导，与 keyword 无关。 */
    private fun codesOf(p: Phrase): Codes = codesCache.getOrPut(p.text) {
        val raw = p.text.trim().lowercase().filter { it in 'a'..'z' || it in '0'..'9' }
        val hasCjk = p.text.any { it.code >= 0x2E80 }
        val full = if (hasCjk) plainPinyin(p.text) else raw
        val head = if (hasCjk) {
            runCatching { DecoderNative.pinyinHeadSafe(p.text, 32).lowercase().filter { it in 'a'..'z' } }.getOrDefault("")
        } else raw
        // 「起码前三个字对上再触发」：按内容前 3 个有效字（标点不算）分别算
        // 全拼 / 首字母 / 原文三个通道的最低匹配长度；不足 3 字的常用语要求整条对上。
        val meaningful = p.text.filter { it.isLetterOrDigit() }
        val first3 = meaningful.take(3)
        val literalMin = minOf(3, meaningful.length).coerceAtLeast(1)
        val rawMin = raw.take(minOf(3, raw.length))
        val fullMin = if (hasCjk) {
            plainPinyin(first3).ifEmpty { rawMin }
        } else rawMin
        val headMin = if (hasCjk) {
            // 中文首字母取全条前 literalMin 个有效字对应的首字母
            head.take(minOf(3, meaningful.length)).ifEmpty { rawMin }
        } else rawMin
        Codes(raw, full, head, fullMin, headMin, rawMin, literalMin)
    }

    /**
     * 通用前缀匹配（全拼/双拼/英文/上屏后联想）：
     * 输入缓冲必须对上常用语【内容开头至少 3 个字】（短于 3 字的按整条）才命中；
     * 只打 1~2 个字/字母/数字不再触发。
     * 例：常用语「我的电话是…」→ wodedian / wdd 命中，wo / wo'de / wd 不命中；
     *     常用语「1314520」→ 131 / 1314 命中，1 / 13 / 5 / 52 不命中。
     * keyword 不参与任何匹配。
     */
    fun match(query: String): List<String> {
        val q = query.trim().lowercase()
        if (q.isEmpty()) return emptyList()
        val qPlain = q.replace("'", "")
        val qCount = meaningfulCount(qPlain)
        val out = LinkedHashSet<String>()
        for (p in list) {
            val c = codesOf(p)
            val literalOk = p.text.lowercase().startsWith(q) && qCount >= c.literalMin
            val rawOk = c.textRaw.isNotEmpty() && c.rawMin.isNotEmpty() &&
                c.textRaw.startsWith(qPlain) && qPlain.length >= c.rawMin.length
            val fullOk = c.textFull.isNotEmpty() && c.fullMin.isNotEmpty() &&
                c.textFull.startsWith(qPlain) && qPlain.length >= c.fullMin.length
            val headOk = c.textHead.isNotEmpty() && c.headMin.isNotEmpty() &&
                c.textHead.startsWith(qPlain) && qPlain.length >= c.headMin.length
            if (literalOk || rawOk || fullOk || headOk) out.add(p.text)
            if (out.size >= 4) break
        }
        return out.toList()
    }

    /**
     * 【九键修复】字母 → 九键数字。分组与 `T9PinYinUtils.t9KeyMap` 完全一致
     * （A=2 D=3 G=4 J=5 M=6 P=7 T=8 W=9），只是把"组字母"再落成数字。
     */
    private val t9Digits = mapOf(
        'a' to '2', 'b' to '2', 'c' to '2',
        'd' to '3', 'e' to '3', 'f' to '3',
        'g' to '4', 'h' to '4', 'i' to '4',
        'j' to '5', 'k' to '5', 'l' to '5',
        'm' to '6', 'n' to '6', 'o' to '6',
        'p' to '7', 'q' to '7', 'r' to '7', 's' to '7',
        't' to '8', 'u' to '8', 'v' to '8',
        'w' to '9', 'x' to '9', 'y' to '9', 'z' to '9',
    )

    /**
     * 把 keyword（字母/数字混排）数字化成九键键串：`wddh` → `9334`；
     * 纯数字快捷码（如 `10086` / `520`）原样保留 —— 之前只映射字母、把数字过滤掉了，
     * 导致「内容/快捷码都是数字」的常用语在九键下永远匹配不上（previously returns ""）。
     */
    fun lettersToT9(s: String): String = s.lowercase().mapNotNull { ch ->
        when {
            ch in '0'..'9' -> ch
            else -> t9Digits[ch]
        }
    }.joinToString("")

    /**
     * **【上屏后联想】** 已上屏文本是某条常用语内容的**开头**时，把完整内容递给用户。
     *
     * 覆盖的场景正是最常用的那种：keyword 设成一个中文触发词，例如
     * 常用语 = (keyword `地址`, text `北京市朝阳区建国路 88 号`)，用户输入「地址」并上屏后，
     * 候选栏接着出现完整地址，点一下就补全 —— 不需要背诵任何简拼。
     * 只做前缀匹配、不要求相等，就是为了能"打一半也能接上"。
     */
    fun matchByTextPrefix(query: String): List<String> {
        val q = query.trim().lowercase()
        if (q.isEmpty()) return emptyList()
        val qCount = meaningfulCount(q)
        return list.filter { p ->
            // 至少对上内容前 3 个字（短于 3 字按整条），避免「1」「13」就刷出整条常用语
            val need = minOf(3, meaningfulCount(p.text)).coerceAtLeast(1)
            qCount >= need && p.text.lowercase().startsWith(q)
        }.map { it.text }
    }

    /**
     * 【九键】常用语匹配：只看【内容开头】，且必须对上内容前至少 3 个字（短于 3 字按整条）。
     * ① 数字通道：已输入数字串达到原文/拼音首字母/全拼前 3 字的键长门槛后，再按数字化前缀匹配。
     *    如内容「1314520」数字化为 1314520：按 131/1314 命中，按 1/13/5/52 不命中；
     *    内容「我的电话…」首字母 wdd→933、全拼 wodedian→96333426，按满门槛才命中。
     * ② 字母通道：兼容九键下带撇号拼音字母（showComposition 字母）前缀匹配。
     * keyword / 快捷码完全不参与匹配。
     */
    fun matchT9(digits: String, letters: String): List<String> {
        val d = digits.filter { it in '0'..'9' }
        val lq = letters.lowercase().replace("'", "")
        if (d.isEmpty() && lq.isEmpty()) return emptyList()
        val lqCount = meaningfulCount(lq)
        val out = LinkedHashSet<String>()
        for (p in list) {
            val c = codesOf(p)
            val rawT9 = lettersToT9(c.textRaw)
            val rawMinT9 = lettersToT9(c.rawMin)
            val fullT9 = lettersToT9(c.textFull)
            val fullMinT9 = lettersToT9(c.fullMin)
            val headT9 = lettersToT9(c.textHead)
            val headMinT9 = lettersToT9(c.headMin)
            val digitMatch = d.isNotEmpty() && (
                (rawT9.isNotEmpty() && rawMinT9.isNotEmpty() &&
                    rawT9.startsWith(d) && d.length >= rawMinT9.length) ||
                (fullT9.isNotEmpty() && fullMinT9.isNotEmpty() &&
                    fullT9.startsWith(d) && d.length >= fullMinT9.length) ||
                (headT9.isNotEmpty() && headMinT9.isNotEmpty() &&
                    headT9.startsWith(d) && d.length >= headMinT9.length)
                )
            val letterMatch = lq.isNotEmpty() && (
                (p.text.lowercase().startsWith(lq) && lqCount >= c.literalMin) ||
                    (c.textRaw.isNotEmpty() && c.rawMin.isNotEmpty() &&
                        c.textRaw.startsWith(lq) && lq.length >= c.rawMin.length) ||
                    (c.textFull.isNotEmpty() && c.fullMin.isNotEmpty() &&
                        c.textFull.startsWith(lq) && lq.length >= c.fullMin.length) ||
                    (c.textHead.isNotEmpty() && c.headMin.isNotEmpty() &&
                        c.textHead.startsWith(lq) && lq.length >= c.headMin.length)
                )
            if (digitMatch || letterMatch) out.add(p.text)
            if (out.size >= 4) break
        }
        return out.toList()
    }

    /**
     * 批量合并去重，返回新增条数。一次 `save()`，供 Room → JSON 迁移使用
     * （逐条 `add` 会 N 次重写文件，常用语上百条时明显卡顿）。
     */
    fun mergeAll(items: List<Phrase>): Int {
        var added = 0
        for (p in items) {
            val t = p.text.trim()
            if (t.isEmpty()) continue
            if (list.none { it.text == t }) {
                list.add(Phrase(t, ""))
                codesCache.remove(t)
                added++
            }
        }
        if (added > 0) save()
        return added
    }

    fun exportTo(target: File): Boolean = try {
        file.copyTo(target, overwrite = true)
        true
    } catch (_: Exception) {
        false
    }

    /** 导入：合并去重（同 text+keyword 不重复），返回新增条数（-1=失败）。 */
    fun importFrom(source: File): Int {
        if (!source.exists()) return -1
        return try {
            val arr = JSONArray(source.readText())
            var added = 0
            for (i in 0 until arr.length()) {
                val o = arr.optJSONObject(i) ?: continue
                val text = o.optString("text").trim()
                if (text.isEmpty()) continue
                if (list.none { it.text == text }) {
                    list.add(Phrase(text, ""))
                    added++
                }
            }
            if (added > 0) save()
            added
        } catch (_: Exception) {
            -1
        }
    }
}
