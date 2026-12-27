package com.dadashurufa.ime.shell.database.dao

import androidx.room.Dao
import androidx.room.Query
import com.dadashurufa.ime.shell.database.BaseDao
import com.dadashurufa.ime.shell.database.entry.Clipboard

@Dao
interface ClipboardDao : BaseDao<Clipboard> {

    // 纯时间倒序：固定不再置顶、不显示 top 标记
    @Query("select * from clipboard ORDER BY time DESC")
    fun getAll(): List<Clipboard>

    @Query("delete from clipboard where content = :content")
    fun deleteByContent(content: String)

    @Query("delete from clipboard")
    fun deleteAll()

    @Query("SELECT COUNT(*) FROM clipboard")
    fun getCount(): Int

    @Query("DELETE FROM clipboard WHERE content IN ( SELECT content FROM clipboard ORDER BY time ASC LIMIT :overflow)")
    fun deleteOldest(overflow: Int)

    // 不再有置顶保留语义，清空即清空全部
    @Query("DELETE FROM clipboard")
    fun deleteAllExceptKeep()

    // 清理旧的固定/拆分条目（isKeep = 1），有新剪贴板内容时视为已用完自动移除
    @Query("DELETE FROM clipboard WHERE isKeep = 1")
    fun deleteKeepItems()

    @Query("SELECT * FROM clipboard WHERE isKeep = 1")
    fun getAllKeep(): List<Clipboard>

    @Query("SELECT * FROM clipboard WHERE isKeep = 0")
    fun getAllNotKeep(): List<Clipboard>

    @Query("SELECT * FROM clipboard ORDER BY time ASC LIMIT :limit")
    fun getOldest(limit: Int): List<Clipboard>
}
