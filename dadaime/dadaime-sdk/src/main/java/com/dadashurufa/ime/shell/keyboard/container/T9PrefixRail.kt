package com.dadashurufa.ime.shell.keyboard.container

import com.dadashurufa.ime.shell.database.entry.SideSymbol

/** 九键左侧栏可点击项：当前段的同长备选(含当前音)与额外读音(短音/单字母/延展音) */
internal sealed class T9ClickTarget {
    /** 某段的同长度备选拼音（含当前生效音 alts[0]）：点中锁定该段并推进到下一段。 */
    data class Segment(val segment: Int, val pinyin: String) : T9ClickTarget()
    /** 某段的额外读音（短音/单字母/跨段延展音）：整串按该读音重切分 */
    data class SegOpt(val segment: Int, val pinyin: String) : T9ClickTarget()
}

/** 左侧栏最多同时展示的项数（符号与拼音分词都适用） */
internal const val T9_LEFT_RAIL_MAX_ITEMS = 5

internal data class T9LeftRailSnapshot(
    val labels: Array<String>,
    val targets: Array<T9ClickTarget>,
    val isPinyin: Boolean
) {
    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is T9LeftRailSnapshot) return false
        return isPinyin == other.isPinyin && labels.contentEquals(other.labels)
    }
    override fun hashCode(): Int = 31 * labels.contentHashCode() + if (isPinyin) 1 else 0
}

/**
 * 统一构建九键左侧栏（拼音分词选择 / 空闲侧边符号），让九键键盘与候选展开面板显示同一套内容：
 * - 当前生效拼音永远置顶（高亮项必须就是顶部组字正在用的读音）；
 * - 同段其余拼音保持引擎按词频给出的顺序，再把跨段延展的更长读音放其后；
 * - 最后补短音/单字母；总数硬上限 5 项，避免左栏过满；
 * - 无拼音输入时回退为侧边符号，同样最多 5 项。
 */
internal fun buildT9LeftRail(
    alts: List<String>,
    segmentIndex: Int,
    extra: List<Pair<String, Int>>,
    symbols: List<SideSymbol>
): T9LeftRailSnapshot {
    if (alts.isEmpty()) {
        val shown = symbols.take(T9_LEFT_RAIL_MAX_ITEMS)
        return T9LeftRailSnapshot(
            labels = shown.map { it.symbolKey }.toTypedArray(),
            targets = emptyArray(),
            isPinyin = false
        )
    }
    val active = alts.first()
    val seen = LinkedHashSet<String>()
    val entries = ArrayList<Pair<String, T9ClickTarget>>()
    fun add(label: String, target: T9ClickTarget) {
        if (seen.add(label)) entries.add(label to target)
    }
    add(active, T9ClickTarget.Segment(segmentIndex, active))
    val rest = alts.drop(1)
    // 先放与当前读音等长的同段备选（保持引擎词频顺序），再放跨段延展的更长读音（长 -> 短）。
    rest.filter { it.length == active.length }.forEach {
        add(it, T9ClickTarget.Segment(segmentIndex, it))
    }
    rest.filter { it.length != active.length }
        .sortedByDescending { it.length }
        .forEach { add(it, T9ClickTarget.Segment(segmentIndex, it)) }
    extra.sortedByDescending { it.first.length }.forEach { (syl, _) ->
        add(syl, T9ClickTarget.SegOpt(segmentIndex, syl))
    }
    val limited = entries.take(T9_LEFT_RAIL_MAX_ITEMS)
    return T9LeftRailSnapshot(
        labels = limited.map { it.first }.toTypedArray(),
        targets = limited.map { it.second }.toTypedArray(),
        isPinyin = true
    )
}