package com.dadashurufa.ime.shell.ui.activity

import android.Manifest
import android.content.pm.PackageManager
import android.os.Bundle
import androidx.appcompat.app.AppCompatActivity
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import com.dadashurufa.ime.shell.service.ImeService

/**
 * 语音输入录音权限请求（透明、无 UI）。
 * IME 服务(InputMethodService)无法接收 onRequestPermissionsResult，改用透明 Activity
 * 请求 RECORD_AUDIO；用户授权后把结果回传 ImeService 启动语音识别，不显示任何"说话"界面。
 * 仅首次授权弹系统权限对话框；之后长按空格直接说话，全程无弹窗。
 */
class VoicePermissionActivity : AppCompatActivity() {

    private val REQ_RECORD_AUDIO = 1003

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO)
            == PackageManager.PERMISSION_GRANTED
        ) {
            ImeService.instance?.onVoicePermissionResult(true)
            finish()
            return
        }
        ActivityCompat.requestPermissions(
            this, arrayOf(Manifest.permission.RECORD_AUDIO), REQ_RECORD_AUDIO
        )
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == REQ_RECORD_AUDIO) {
            val granted = grantResults.isNotEmpty() &&
                grantResults[0] == PackageManager.PERMISSION_GRANTED
            ImeService.instance?.onVoicePermissionResult(granted)
        }
        finish()
    }
}
