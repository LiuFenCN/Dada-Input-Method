package com.dadashurufa.ime.shell.utils

/**
 * 把一段混杂文本（姓名、电话、地址等）拆成可单独点选的片段。
 * 保留字段标签与标点（例如「姓名：张三」「电话：13800138000」「现状：增长。」），
 * 只把真正的分隔符从相邻片段之间剥掉；纯规则、无正则回溯风险。
 */
object ClipboardTextSplitter {
    private val LABEL = "(姓名|名字|联系人|电话|手机号|手机|地址|住址|邮箱|公司|职位|单位)"
    private val PHONE = Regex("(?<!\\d)(1[3-9]\\d{9}|\\d{3,4}[- ]?\\d{7,8})(?!\\d)")
    private val EMAIL = Regex("[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\\.[A-Za-z]{2,}")
    private val FIELD_LABEL = Regex("^([\\p{IsHan}A-Za-z][\\p{IsHan}A-Za-z0-9]{0,5})\\s*[:：]")
    private val SPLIT_CHARS = charArrayOf('\r', '\n', '\t', ',', '，', ';', '；', '、', '|', '。')

    fun split(raw: String): List<String> {
        val text = raw.trim().replace('\u3000', ' ')
        if (text.isEmpty()) return emptyList()

        // 按常见中英文分隔符拆行/拆段。注意：句号/逗号/分号/顿号这些标点跟在前一段末尾，
        // 不直接丢掉；只有换行/制表符/竖线作为纯分隔符消失。
        val chunks = mutableListOf<String>()
        val cur = StringBuilder()
        fun flush() {
            val s = cur.toString().trim()
            if (s.isNotEmpty()) chunks.add(s)
            cur.setLength(0)
        }
        for (ch in text) {
            if (ch in SPLIT_CHARS) {
                val keepPunct = ch == '。' || ch == ',' || ch == '，' || ch == ';' || ch == '；' || ch == '、'
                if (keepPunct) cur.append(ch)
                flush()
            } else {
                cur.append(ch)
            }
        }
        flush()

        return dedupePreserveOrder(
            chunks.flatMap { splitSegment(it) }
                .map { it.trim() }
                .filter { it.isNotEmpty() }
        )
    }

    private fun splitSegment(segment: String): List<String> {
        // 一行里连续写了多个「字段名：值」时，在第二个字段名前拆开；字段标签本身保留。
        val marked = segment.replace(Regex("(?=$LABEL\\s*[:：])"), "\n")
        return marked.split('\n')
            .map { it.trim() }
            .filter { it.isNotEmpty() }
            .flatMap { part ->
                // 带「字段名：」的整段（如「电话：13800138000」）保持完整，
                // 不再把冒号/标签剥掉，也不把号码从标签后面拆走。
                if (FIELD_LABEL.containsMatchIn(part)) listOf(part)
                else splitByTokens(part)
            }
            .map { it.trim() }
            .filter { it.isNotEmpty() }
    }

    private fun splitByTokens(part: String): List<String> {
        val tokens = mutableListOf<Pair<Int, Int>>() // start, end
        PHONE.findAll(part).forEach { tokens.add(it.range.first to it.range.last + 1) }
        EMAIL.findAll(part).forEach { m ->
            if (tokens.none { it.first < m.range.last + 1 && m.range.first < it.second }) {
                tokens.add(m.range.first to m.range.last + 1)
            }
        }
        if (tokens.isEmpty()) {
            // 纯空格分隔的姓名/地址等；超过 4 段时不再乱拆，避免把长地址拆碎
            val spaceParts = part.split(Regex("\\s+")).map { it.trim() }.filter { it.isNotEmpty() }
            return if (spaceParts.size in 2..4) spaceParts else listOf(part.trim())
        }
        tokens.sortBy { it.first }
        val out = mutableListOf<String>()
        var cursor = 0
        for ((start, end) in tokens) {
            if (start > cursor) {
                out.addAll(splitRemainder(part.substring(cursor, start)))
            }
            out.add(part.substring(start, end).trim())
            cursor = end
        }
        if (cursor < part.length) out.addAll(splitRemainder(part.substring(cursor)))
        return out
    }

    private fun splitRemainder(rest: String): List<String> {
        val trimmed = rest.trim()
        if (trimmed.isEmpty()) return emptyList()
        val spaceParts = trimmed.split(Regex("\\s+")).map { it.trim() }.filter { it.isNotEmpty() }
        return if (spaceParts.size in 2..4) spaceParts else listOf(trimmed)
    }

    private fun dedupePreserveOrder(items: List<String>): List<String> {
        val seen = LinkedHashSet<String>()
        for (item in items) seen.add(item)
        return seen.toList()
    }
}