package com.dadashurufa.ime.shell.utils

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.core.app.NotificationCompat
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.application.Launcher
import com.dadashurufa.ime.shell.ui.activity.WebSettingsActivity
import kotlin.system.exitProcess

object AppUtil {

    // 全部统一走 Web 设置壳，彻底杜绝旧原生 SettingsActivity 与 settings_nav 返回栈残留。
    fun launchSettings(context: Context) = WebSettingsActivity.start(context)

    fun launchSettingsToHandwriting(context: Context) =
        WebSettingsActivity.start(context, "/handwriting")

    fun launchSettingsToKeyboard(context: Context) =
        WebSettingsActivity.start(context, "/feedback")

    fun launchSettingsToPrefix(context: Context, arguments: Bundle? = null) =
        WebSettingsActivity.start(context, "/keyboard")

    fun launchMarketForDada(context: Context){
        val packageName = Launcher.instance.context.packageName
        try {
            val uri = Uri.parse("market://details?id=$packageName")
            val intent = Intent(Intent.ACTION_VIEW, uri)
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            context.startActivity(intent)
        } catch (e: Exception) {
            // 如果设备没有安装应用市场，使用Google Play的网页版链接
            val webMarketUrl = "https://play.google.com/store/apps/details?id=$packageName"
            val webIntent = Intent(Intent.ACTION_VIEW, Uri.parse(webMarketUrl))
            context.startActivity(webIntent)
        }
    }

    fun exit() {
        exitProcess(0)
    }

    fun showRestartNotification(ctx: Context) {
        val channelId = "app-restart"
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val channel = NotificationChannel(channelId, ctx.getText(R.string.restart_channel), NotificationManager.IMPORTANCE_HIGH).apply { description = channelId }
            ctx.notificationManager.createNotificationChannel(channel)
        }
        NotificationCompat.Builder(ctx, channelId)
            .setSmallIcon(R.drawable.ic_sdk_launcher_transparent)
            .setContentTitle(ctx.getText(R.string.app_name))
            .setContentText(ctx.getText(R.string.restart_notify_msg))
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setContentIntent(PendingIntent.getActivity(ctx, 0, Intent(ctx, WebSettingsActivity::class.java), PendingIntent.FLAG_IMMUTABLE))
            .setAutoCancel(true)
            .build()
            .let { ctx.notificationManager.notify(0xdead, it) }
    }
}
