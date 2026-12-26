package com.dadashurufa.ime.shell.callback

import com.dadashurufa.ime.engine.core.CandidateListItem

fun interface IHandWritingCallBack {
    fun onSucess(item:Array<CandidateListItem>)
}