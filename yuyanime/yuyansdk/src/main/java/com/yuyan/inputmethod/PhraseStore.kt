package com.yuyan.inputmethod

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
