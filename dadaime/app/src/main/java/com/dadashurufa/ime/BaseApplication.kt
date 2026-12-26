package com.dadashurufa.ime

import android.app.Application
import com.dadashurufa.ime.shell.application.Launcher
import com.dadashurufa.ime.shell.utils.CrashHandler

/**
 * Applicaiton入口
 * @since 2019/6/18
 */
class BaseApplication : Application(){
    override fun onCreate() {
        super.onCreate()
        CrashHandler.instance.init(this)
        Launcher.instance.initData(baseContext)
    }
}
