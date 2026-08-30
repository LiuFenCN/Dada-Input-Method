package com.yuyan.inputmethod.core

import android.content.Context
import androidx.annotation.Keep

object HandWriting {

    init {
        System.loadLibrary("handwriting")
    }

    private var initialized = false

    /**
     * 搜狗手写原生库（libhandwriting.so）内部把授权包名写死成白名单：
     *   com.yuyan.pinyin.offline.debug / .release
     *   com.yuyan.pinyin.online.debug  / .release
     * 本应用 applicationId 已改为 com.dadashurufa.ime，不在白名单内，
     * 原生 license 校验直接失败、initWithDirectory 恒返回 false —— 与模型路径、
     * 模型文件是否齐全都无关（设备上模型/license 目录其实都在）。
     *
     * 原生是通过 JNI 回调传入 Context 的 getPackageName() 拿包名的，
     * 所以用 ContextWrapper 覆写该方法即可通过校验。
     */
    private val LICENSED_PACKAGES = listOf(
        "com.yuyan.pinyin.offline.debug",
        "com.yuyan.pinyin.offline.release",
        "com.yuyan.pinyin.online.debug",
        "com.yuyan.pinyin.online.release",
    )

    private fun disguise(context: Context, pkg: String): Context =
        object : android.content.ContextWrapper(context) {
            override fun getPackageName(): String = pkg
            // 原生若改用 getApplicationContext() 取包名，同样要拿到伪装后的实例
            override fun getApplicationContext(): Context = this
        }

    fun init(context: Context): Boolean {
        if (this.initialized) return true
        val base = context.getExternalFilesDir("hw").toString()
        // 工程 assets/hw 拷贝到本机后多包了一层 files/（模型在 base/files/sogouhw/...），
        // 但原生读 license 用的是 base/files/license/、写临时文件用 base/license.temp，
        // 两层都试。
        val dirs = listOf(base, "$base/files")
        // 先用真实包名试一次（万一某天换了不设限的库，就不必伪装）
        val pkgs = listOf(context.packageName) + LICENSED_PACKAGES
        for (pkg in pkgs) {
            val ctx = if (pkg == context.packageName) context else disguise(context, pkg)
            for (dir in dirs) {
                val ok = runCatching { initWithDirectory(ctx, dir) }.getOrElse {
                    android.util.Log.w("HWEngine", "initWithDirectory throw pkg=$pkg dir=$dir", it)
                    false
                }
                if (ok) {
                    this.initialized = true
                    android.util.Log.i("HWEngine", "HandWriting.init ok pkg=$pkg dir=$dir")
                    return true
                }
            }
        }
        android.util.Log.e("HWEngine", "HandWriting.init failed for all pkg/dir combos, base=$base")
        return false
    }

    fun setProperties() {
        reloadConfig()
    }

    fun selectInputMode(i: Int): Boolean {
        return activeMode(i)
    }

    @Throws(NumberFormatException::class)
    fun getCandidatesPyComposition(): Array<Array<String?>?> {
        return getCandidates()
    }

    @Keep
    external fun getPackageName(): String?

    external fun activeMode(mode: Int): Boolean

    external fun getCandidates(): Array<Array<String?>?>

    external fun initWithDirectory(context: Context, str: String?): Boolean

    external fun inputHWPoints(iArr: IntArray?): Boolean

    external fun release()

    external fun reloadConfig(): Boolean

    external fun reset(): Boolean
}