package com.dadashurufa.ime.engine

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * 常用语数据层（E1）。
 * - 持久化在 app 私有目录 `phrases.json`（JSON 数组：[{"text","keyword"}]）。
 * - 匹配：当前输入缓冲是 keyword 的【前缀】时命中（输入缩写时实时联想，如 "em" 命中 "email"）。
 * - 支持运行时增删改、导出/导入（便于换机迁移与分享）。
 */
data class Phrase(val text: String, val keyword: String)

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
                    val text = o.optString("text")
                    val keyword = o.optString("keyword")
                    if (text.isNotEmpty() && keyword.isNotEmpty()) {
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
            file.writeText(arr.toString(2))
        } catch (_: Exception) {
            // 写入失败：内存中仍保留，下次成功时落盘
        }
    }

    fun all(): List<Phrase> = list.toList()

    fun add(text: String, keyword: String) {
        val t = text.trim()
        val k = keyword.trim()
        if (t.isEmpty() || k.isEmpty()) return
        list.add(Phrase(t, k))
        save()
    }

    fun update(index: Int, text: String, keyword: String) {
        val t = text.trim()
        val k = keyword.trim()
        if (index !in list.indices || t.isEmpty() || k.isEmpty()) return
        list[index] = Phrase(t, k)
        save()
    }

    fun removeAt(index: Int) {
        if (index !in list.indices) return
        list.removeAt(index)
        save()
    }

    /** 前缀匹配：输入缓冲 query 是 keyword 的前缀时命中。空 query 不命中。 */
    fun match(query: String): List<String> {
        if (query.isEmpty()) return emptyList()
        val q = query.lowercase()
        return list.filter { it.keyword.lowercase().startsWith(q) }.map { it.text }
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

    /** 把 keyword（字母）数字化成九键数字串：`wddh` → `9334`。 */
    fun lettersToT9(s: String): String =
        s.lowercase().mapNotNull { t9Digits[it] }.joinToString("")

    /**
     * **【上屏后联想】** 已上屏文本是某条常用语内容的**开头**时，把完整内容递给用户。
     *
     * 覆盖的场景正是最常用的那种：keyword 设成一个中文触发词，例如
     * 常用语 = (keyword `地址`, text `北京市朝阳区建国路 88 号`)，用户输入「地址」并上屏后，
     * 候选栏接着出现完整地址，点一下就补全 —— 不需要背诵任何简拼。
     * 只做前缀匹配、不要求相等，就是为了能"打一半也能接上"。
     */
    fun matchByTextPrefix(query: String): List<String> {
        if (query.isEmpty()) return emptyList()
        return list.filter { it.text.startsWith(query) }.map { it.text }
    }

    /**
     * 【九键】常用语匹配。
     *
     * 踩过的坑：九键下 `DecoderEngine.inputQuery` 取的是 `showComposition`（如 `wo'de`），
     * 而常用语的 keyword 是字母简拼（如 `wddh`）⇒ **在九键模式下永远匹配不上**
     * （用户报"常用语没有自动关联到输入"；日志显示用户主要在九键打字）。
     *
     * 双通道匹配：
     * ① 已输入数字串是 keyword 数字化的前缀（`933` ⊂ `9334`）—— 九键主路径；
     * ② 已输入拼音字母（去撇号）是 keyword 的前缀（`wd` ⊂ `wddh`）—— 兼容全拼式输入。
     */
    fun matchT9(digits: String, letters: String): List<String> {
        if (digits.isEmpty() && letters.isEmpty()) return emptyList()
        val lq = letters.lowercase()
        return list.filter { p ->
            val k = p.keyword.lowercase()
            (digits.isNotEmpty() && lettersToT9(k).startsWith(digits)) ||
                (lq.isNotEmpty() && k.startsWith(lq))
        }.map { it.text }
    }

    /**
     * 批量合并去重，返回新增条数。一次 `save()`，供 Room → JSON 迁移使用
     * （逐条 `add` 会 N 次重写文件，常用语上百条时明显卡顿）。
     */
    fun mergeAll(items: List<Phrase>): Int {
        var added = 0
        for (p in items) {
            val t = p.text.trim()
            val k = p.keyword.trim()
            if (t.isEmpty() || k.isEmpty()) continue
            if (list.none { it.text == t && it.keyword == k }) {
                list.add(Phrase(t, k))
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
                val keyword = o.optString("keyword").trim()
                if (text.isEmpty() || keyword.isEmpty()) continue
                if (list.none { it.text == text && it.keyword == keyword }) {
                    list.add(Phrase(text, keyword))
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
