package com.dadashurufa.ime.shell.utils

import android.content.Context
import java.io.File
import java.io.FileOutputStream
import java.io.InputStream
import java.io.OutputStream

object AssetUtils {
    @JvmStatic
    fun copyFileOrDir(context: Context, parent: String, path: String, destParent: String, overwrite: Boolean) {
        val assetManager = context.assets
        try {
            val assetPath = File(parent, path).path
            val assets = assetManager.list(assetPath)
            if (assets.isNullOrEmpty()) {
                // Files
                copyFile(context, parent, path, destParent, overwrite)
            } else {
                // Dirs
                val dir = File(destParent, path)
                if (!dir.exists()) {
                    dir.mkdirs()
                }
                for (asset in assets) {
                    val subPath = File(path, asset).path
                    copyFileOrDir(context, parent, subPath, destParent, overwrite)
                }
            }
        } catch (e: Exception) {
            e.printStackTrace()
        }
    }

    /**
     * 原子化拷贝：先写 目标.tmp，完成后 renameTo 目标。
     * 这样 DecoderEngine.init 等并发读者永远读到「旧完整文件」或「新完整文件」，
     * 不会读到写一半的中间态（此前 Launcher 拷贝与 init 并发导致词库部分加载、
     * "无人深空"等文件后部词条缺失、自学习候选不出的根因）。
     */
    private fun copyFile(context: Context, parentAssetPath: String, filename: String, destParent: String, overwrite: Boolean) {
        val assetManager = context.assets
        try {
            val assetPath = File(parentAssetPath, filename).path
            val inputStream = assetManager.open(assetPath)
            val newFile = File(destParent, filename)
            if (newFile.exists() && !overwrite) {
                inputStream.close()
                return
            }
            val tmpFile = File(destParent, "$filename.tmp")
            val out: OutputStream = FileOutputStream(tmpFile)
            val buffer = ByteArray(1024)
            var read: Int
            while (inputStream.read(buffer).also { read = it } != -1) {
                out.write(buffer, 0, read)
            }
            inputStream.close()
            out.flush()
            out.close()
            if (!tmpFile.renameTo(newFile)) {
                newFile.delete()
                tmpFile.renameTo(newFile)
            }
            tmpFile.delete()
        } catch (e: Exception) {
            e.printStackTrace()
        }
    }
}
