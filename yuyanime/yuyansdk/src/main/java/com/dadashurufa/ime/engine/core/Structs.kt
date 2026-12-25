package com.dadashurufa.ime.engine.core

import androidx.annotation.Keep

@Keep
data class SchemaItem(
    val id: String,
    val name: String = "",
)

@Keep
data class CandidateListItem(
    var comment: String,
    var text: String,
    /** 拼音注释（候选词下方小字，如 ni hao）；无注释时为空串。 */
    var pinyin: String = "",
)
