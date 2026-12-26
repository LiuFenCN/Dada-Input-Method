package com.dadashurufa.ime.shell.database.dao

import androidx.room.Dao
import androidx.room.Query
import com.dadashurufa.ime.shell.database.BaseDao
import com.dadashurufa.ime.shell.database.entry.Clipboard

@Dao
interface ClipboardDao : BaseDao<Clipboard> {

    @Query("select * from clipboard ORDER BY isKeep DESC, time DESC")
    fun getAll(): List<Clipboard>

    @Query("delete from clipboard where content = :content")
    fun deleteByContent(content: String)

    @Query("delete from clipboard")
    fun deleteAll()

    @Query("SELECT COUNT(*) FROM clipboard")
    fun getCount(): Int

    @Query("DELETE FROM clipboard WHERE content IN ( SELECT content FROM clipboard ORDER BY time ASC LIMIT :overflow)")
    fun deleteOldest(overflow: Int)

    @Query("DELETE FROM clipboard WHERE isKeep = 0")
    fun deleteAllExceptKeep()

    @Query("SELECT * FROM clipboard WHERE isKeep = 0")
    fun getAllNotKeep(): List<Clipboard>

    @Query("SELECT * FROM clipboard ORDER BY time ASC LIMIT :limit")
    fun getOldest(limit: Int): List<Clipboard>
}
