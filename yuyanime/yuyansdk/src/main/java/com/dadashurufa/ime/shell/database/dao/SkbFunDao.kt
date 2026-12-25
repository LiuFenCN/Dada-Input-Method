package com.dadashurufa.ime.shell.database.dao

import androidx.room.Dao
import androidx.room.Query
import com.dadashurufa.ime.shell.database.BaseDao
import com.dadashurufa.ime.shell.database.entry.SkbFun

@Dao
interface SkbFunDao : BaseDao<SkbFun> {
    @Query("select * from skbfun  where isKeep = 0 ORDER BY position ASC")
    fun getAllMenu(): List<SkbFun>

    @Query("select * from skbfun  where isKeep = 1")
    fun getALlBarMenu(): List<SkbFun>

    @Query("select * from skbfun where name = :name AND isKeep = 1")
    fun getBarMenu(name: String):SkbFun?

    @Query("delete from skbfun")
    fun deleteAll()
}