package com.dadashurufa.ime.shell.database.entry

import androidx.room.ColumnInfo
import androidx.room.Entity
import androidx.room.PrimaryKey

@Entity(tableName = "clipboard")
data class Clipboard(
    @PrimaryKey
    @ColumnInfo(name = "content")
    var content: String,
    @ColumnInfo(name = "type")
    var type: Int = 0,               // 0=文本, 1=图片, 2=文件
    @ColumnInfo(name = "uri")
    var uri: String? = null,         // 图片/文件：本地缓存文件绝对路径
    @ColumnInfo(name = "isKeep")
    var isKeep: Int = 0,
    @ColumnInfo(name = "time")
    val time: Long = System.currentTimeMillis(),
)