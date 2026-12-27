package com.dadashurufa.ime.engine

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.text.SimpleDateFormat
import java.util.Calendar
import java.util.Date
import java.util.Locale
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.TimeUnit

/**
 * 安卓端输入统计（20261227，与 Windows 端 `src/stats.rs` 同口径）。
 *
 * - 只落本机：`filesDir/input_stats.json`，不出机器、不进同步通道。
 * - 不阻塞按键：计数只在内存里做（synchronized + 自增），落盘由后台线程 2 秒防抖合并写。
 * - 可关可清：`enabled=false` 时一个字节都不记；清空直接丢内存与文件。
 *
 * 口径：
 * - `chars`：上屏文本里非空白字符数；`words`：按一次上屏为一个词条（过滤纯符号/单字母）。
 * - `keys`：按键次数；`selections`：候选点选次数。
 * - 准确率：`picks` 有效中文选词次数；`top_picks` 选的是第 1 候选；
 *   `learned_picks` 选中的词在本次选择前已在自学习词库中；`misselects` 30 秒内同码改选。
 *   安卓端自 20261227 起也内置 P1 句子模型重排（4.5MB），模型就绪后 `rerank_supported=true`。
 */
object InputStats {
    private val lock = Any()
    private lateinit var file: File
    private var initialized = false
    private var enabled = true
    private var firstMs = 0L
    private var updatedMs = 0L
    private var totalChars = 0L
    private var totalCommits = 0L
    private var totalKeys = 0L
    private var totalSelections = 0L
    private var totalPicks = 0L
    private var totalTopPicks = 0L
    private var totalLearnedPicks = 0L
    private var totalMisselects = 0L
    private var totalRerankTriggers = 0L
    private var totalRerankHits = 0L
    /** P1 重排模型是否就绪（由 DecoderEngine 加载模型成功后置 true）。 */
    @Volatile var rerankSupported: Boolean = false
    private val days = LinkedHashMap<String, JSONObject>()
    private val words = HashMap<String, Long>()

    private val saveExec = Executors.newSingleThreadScheduledExecutor { r ->
        Thread(r, "DadaInputStats").apply { isDaemon = true }
    }
    private var pendingSave: ScheduledFuture<*>? = null

    fun init(context: Context) {
        synchronized(lock) {
            if (initialized) return
            file = File(context.filesDir, "input_stats.json")
            loadLocked()
            initialized = true
        }
    }

    private fun loadLocked() {
        try {
            if (!file.exists()) return
            val o = JSONObject(file.readText())
            enabled = o.optBoolean("enabled", true)
            firstMs = o.optLong("first_ms", 0L)
            updatedMs = o.optLong("updated_ms", 0L)
            totalChars = o.optLong("total_chars", 0L)
            totalCommits = o.optLong("total_commits", 0L)
            totalKeys = o.optLong("total_keys", 0L)
            totalSelections = o.optLong("total_selections", 0L)
            totalPicks = o.optLong("total_picks", 0L)
            totalTopPicks = o.optLong("total_top_picks", 0L)
            totalLearnedPicks = o.optLong("total_learned_picks", 0L)
            totalMisselects = o.optLong("total_misselects", 0L)
            totalRerankTriggers = o.optLong("total_rerank_triggers", 0L)
            totalRerankHits = o.optLong("total_rerank_hits", 0L)
            val d = o.optJSONObject("days")
            if (d != null) {
                val it = d.keys()
                while (it.hasNext()) {
                    val k = it.next()
                    val v = d.optJSONObject(k)
                    if (v != null) days[k] = v
                }
            }
            val w = o.optJSONObject("words")
            if (w != null) {
                val it = w.keys()
                while (it.hasNext()) {
                    val k = it.next()
                    words[k] = w.optLong(k, 0L)
                }
            }
        } catch (_: Throwable) {
            // 文件损坏：按空统计继续，不阻塞输入法启动
        }
    }

    fun isEnabled(): Boolean = synchronized(lock) { enabled }

    fun setEnabled(on: Boolean) {
        synchronized(lock) {
            if (enabled == on) return
            enabled = on
            scheduleSaveLocked()
        }
    }

    private fun ensureInitLocked() {
        if (!initialized) return
    }

    private fun dateKey(cal: Calendar): String =
        String.format(Locale.US, "%04d-%02d-%02d", cal.get(Calendar.YEAR), cal.get(Calendar.MONTH) + 1, cal.get(Calendar.DAY_OF_MONTH))

    private fun dayLocked(key: String): JSONObject {
        return days.getOrPut(key) {
            JSONObject().put("chars", 0L).put("commits", 0L).put("keys", 0L).put("selections", 0L)
                .put("picks", 0L).put("top_picks", 0L).put("learned_picks", 0L).put("misselects", 0L)
                .put("rerank_triggers", 0L).put("rerank_hits", 0L)
                .put("hours", JSONArray())
        }
    }

    private fun bump(day: JSONObject, key: String, n: Long) {
        day.put(key, day.optLong(key, 0L) + n)
    }

    fun onKey() {
        if (!initialized) return
        synchronized(lock) {
            if (!enabled) return
            val cal = Calendar.getInstance()
            totalKeys++
            bump(dayLocked(dateKey(cal)), "keys", 1)
            scheduleSaveLocked()
        }
    }

    fun onSelection() {
        if (!initialized) return
        synchronized(lock) {
            if (!enabled) return
            val cal = Calendar.getInstance()
            totalSelections++
            bump(dayLocked(dateKey(cal)), "selections", 1)
            scheduleSaveLocked()
        }
    }

    /** 一次有效选词：`top`=选了第 1 候选；`learned`=本次选前该词已在自学习词库中。 */
    fun onPick(top: Boolean, learned: Boolean) {
        if (!initialized) return
        synchronized(lock) {
            if (!enabled) return
            val cal = Calendar.getInstance()
            val day = dayLocked(dateKey(cal))
            totalPicks++
            bump(day, "picks", 1)
            if (top) {
                totalTopPicks++
                bump(day, "top_picks", 1)
            }
            if (learned) {
                totalLearnedPicks++
                bump(day, "learned_picks", 1)
            }
            scheduleSaveLocked()
        }
    }

    /** 30 秒内同输入码改选了别的词 ⇒ 前一次判定误选。 */
    fun onMisselect() {
        if (!initialized) return
        synchronized(lock) {
            if (!enabled) return
            val cal = Calendar.getInstance()
            totalMisselects++
            bump(dayLocked(dateKey(cal)), "misselects", 1)
            scheduleSaveLocked()
        }
    }

    /** P1 重排把非首位候选提到首位（触发一次）。 */
    fun onRerankTrigger() {
        if (!initialized) return
        synchronized(lock) {
            if (!enabled) return
            val cal = Calendar.getInstance()
            totalRerankTriggers++
            bump(dayLocked(dateKey(cal)), "rerank_triggers", 1)
            scheduleSaveLocked()
        }
    }

    /** 用户选中了被 P1 重排提到首位的候选（命中一次）。 */
    fun onRerankHit() {
        if (!initialized) return
        synchronized(lock) {
            if (!enabled) return
            val cal = Calendar.getInstance()
            totalRerankHits++
            bump(dayLocked(dateKey(cal)), "rerank_hits", 1)
            scheduleSaveLocked()
        }
    }

    fun onCommit(text: String) {
        if (!initialized || text.isEmpty()) return
        val chars = text.count { !it.isWhitespace() }.toLong()
        if (chars <= 0) return
        synchronized(lock) {
            if (!enabled) return
            val cal = Calendar.getInstance()
            val now = System.currentTimeMillis()
            if (firstMs == 0L) firstMs = now
            updatedMs = now
            totalChars += chars
            totalCommits++
            val day = dayLocked(dateKey(cal))
            bump(day, "chars", chars)
            bump(day, "commits", 1)
            // 时段字数（0-23）
            try {
                val hours = day.optJSONArray("hours") ?: JSONArray()
                val arr = LongArray(24)
                for (i in 0 until minOf(24, hours.length())) arr[i] = hours.optLong(i, 0L)
                arr[cal.get(Calendar.HOUR_OF_DAY)] += chars
                val out = JSONArray()
                for (v in arr) out.put(v)
                day.put("hours", out)
            } catch (_: Throwable) {
            }
            // 词频：过滤纯空白/纯符号/单字母
            val key = text.trim().take(32)
            if (key.isNotEmpty() && !key.all { it.isWhitespace() || (it.code < 128 && !it.isLetterOrDigit()) } &&
                (key.length > 1 || key.any { it.code > 0x2E80 })
            ) {
                words[key] = (words[key] ?: 0L) + 1
                if (words.size > 3000) pruneWordsLocked()
            }
            scheduleSaveLocked()
        }
    }

    private fun pruneWordsLocked() {
        val sorted = words.entries.sortedByDescending { it.value }
        val keep = sorted.filter { it.value >= 2L }.take(2000)
        words.clear()
        for ((k, v) in keep) words[k] = v
    }

    private fun scheduleSaveLocked() {
        if (!initialized) return
        pendingSave?.cancel(false)
        pendingSave = try {
            saveExec.schedule({ flush() }, 2000, TimeUnit.MILLISECONDS)
        } catch (_: Throwable) {
            null
        }
    }

    /** 立即落盘（退出/设置页清空前调用；也由防抖定时器触发）。 */
    fun flush() {
        if (!initialized) return
        val json: String
        synchronized(lock) {
            json = serializeLocked()
        }
        try {
            val tmp = File(file.parentFile, file.name + ".tmp")
            tmp.writeText(json)
            if (file.exists()) file.delete()
            if (!tmp.renameTo(file)) {
                file.writeText(json)
                tmp.delete()
            }
        } catch (_: Throwable) {
        }
    }

    private fun serializeLocked(): String {
        val o = JSONObject()
        o.put("version", 1)
        o.put("enabled", enabled)
        o.put("first_ms", firstMs)
        o.put("updated_ms", updatedMs)
        o.put("total_chars", totalChars)
        o.put("total_commits", totalCommits)
        o.put("total_keys", totalKeys)
        o.put("total_selections", totalSelections)
        o.put("total_picks", totalPicks)
        o.put("total_top_picks", totalTopPicks)
        o.put("total_learned_picks", totalLearnedPicks)
        o.put("total_misselects", totalMisselects)
        o.put("total_rerank_triggers", totalRerankTriggers)
        o.put("total_rerank_hits", totalRerankHits)
        val d = JSONObject()
        for ((k, v) in days) d.put(k, v)
        o.put("days", d)
        val w = JSONObject()
        for ((k, v) in words) w.put(k, v)
        o.put("words", w)
        return o.toString()
    }

    /** 设置页快照：结构与 Windows `StatsStore::snapshot_json` 对齐（平台字段区分）。 */
    fun snapshotJson(): String {
        synchronized(lock) {
            val cal = Calendar.getInstance()
            val todayKey = dateKey(cal)
            val today = days[todayKey]
            val out = JSONObject()
            out.put("version", 1)
            out.put("enabled", enabled)
            out.put("platform", "android")
            out.put("rerank_supported", rerankSupported)
            out.put("total_chars", totalChars)
            out.put("total_commits", totalCommits)
            out.put("total_keys", totalKeys)
            out.put("total_selections", totalSelections)
            out.put("total_picks", totalPicks)
            out.put("total_top_picks", totalTopPicks)
            out.put("total_learned_picks", totalLearnedPicks)
            out.put("total_misselects", totalMisselects)
            out.put("total_rerank_triggers", totalRerankTriggers)
            out.put("total_rerank_hits", totalRerankHits)
            out.put("first_ms", firstMs)
            out.put("updated_ms", updatedMs)
            val now = System.currentTimeMillis()
            out.put("span_days", if (firstMs == 0L) 0 else maxOf(1L, (now - firstMs) / 86_400_000L))
            out.put("estimated_days", 0)
            out.put("streak", streakLocked(cal))

            val tj = JSONObject()
            tj.put("date", todayKey)
            for (k in listOf("chars", "commits", "keys", "selections", "picks", "top_picks", "learned_picks", "misselects", "rerank_triggers", "rerank_hits")) {
                tj.put(k, today?.optLong(k, 0L) ?: 0L)
            }
            tj.put("peak_cpm", 0L)
            val hours = today?.optJSONArray("hours") ?: JSONArray()
            val hArr = JSONArray()
            for (i in 0 until 24) hArr.put(if (i < hours.length()) hours.optLong(i, 0L) else 0L)
            tj.put("hours", hArr)
            out.put("today", tj)

            val daysArr = JSONArray()
            for ((k, v) in days.entries.sortedBy { it.key }) {
                daysArr.put(JSONObject().put("date", k)
                    .put("chars", v.optLong("chars", 0L))
                    .put("commits", v.optLong("commits", 0L))
                    .put("keys", v.optLong("keys", 0L))
                    .put("selections", v.optLong("selections", 0L))
                    .put("picks", v.optLong("picks", 0L))
                    .put("top_picks", v.optLong("top_picks", 0L))
                    .put("learned_picks", v.optLong("learned_picks", 0L))
                    .put("misselects", v.optLong("misselects", 0L))
                    .put("rerank_triggers", v.optLong("rerank_triggers", 0L))
                    .put("rerank_hits", v.optLong("rerank_hits", 0L))
                    .put("peak_cpm", 0L)
                    .put("estimated", false))
            }
            out.put("days", daysArr)

            val wordsArr = JSONArray()
            for ((w, c) in words.entries.sortedWith(compareByDescending<Map.Entry<String, Long>> { it.value }.thenBy { it.key }).take(40)) {
                wordsArr.put(JSONObject().put("word", w).put("count", c))
            }
            out.put("words", wordsArr)

            out.put("live", JSONObject().put("enabled", enabled).put("seq", totalCommits).put("cpm", 0L)
                .put("chars_last_60s", 0L).put("session_chars", 0L).put("session_ms", 0L)
                .put("last_commit_ms", 0L).put("today_chars", today?.optLong("chars", 0L) ?: 0L)
                .put("today_peak_cpm", 0L).put("total_chars", totalChars))
            return out.toString()
        }
    }

    private fun streakLocked(now: Calendar): Long {
        fun has(offsetDays: Int): Boolean {
            val c = now.clone() as Calendar
            c.add(Calendar.DAY_OF_YEAR, -offsetDays)
            val d = days[dateKey(c)] ?: return false
            return d.optLong("chars", 0L) > 0
        }
        var start = -1
        if (has(0)) start = 0 else if (has(1)) start = 1 else return 0
        var n = 0
        var i = start
        while (has(i)) {
            n++
            i++
        }
        return n.toLong()
    }

    fun clear() {
        if (!initialized) return
        pendingSave?.cancel(false)
        synchronized(lock) {
            firstMs = 0L
            updatedMs = 0L
            totalChars = 0L
            totalCommits = 0L
            totalKeys = 0L
            totalSelections = 0L
            totalPicks = 0L
            totalTopPicks = 0L
            totalLearnedPicks = 0L
            totalMisselects = 0L
            totalRerankTriggers = 0L
            totalRerankHits = 0L
            days.clear()
            words.clear()
        }
        flush()
    }
}