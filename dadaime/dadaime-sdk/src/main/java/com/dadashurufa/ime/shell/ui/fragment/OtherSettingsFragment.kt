package com.dadashurufa.ime.shell.ui.fragment

import android.content.ComponentName
import android.content.pm.PackageManager
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import android.os.Bundle
import android.widget.Toast
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AlertDialog
import androidx.preference.PreferenceScreen
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.application.Launcher
import com.dadashurufa.ime.shell.manager.UserDataManager
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.ui.activity.LauncherActivity
import com.dadashurufa.ime.shell.ui.fragment.base.ManagedPreferenceFragment
import com.dadashurufa.ime.shell.utils.AppUtil
import com.dadashurufa.ime.shell.utils.addPreference
import com.dadashurufa.ime.shell.utils.importErrorDialog
import com.dadashurufa.ime.shell.utils.queryFileName
import com.dadashurufa.ime.shell.utils.TimeUtils
import com.dadashurufa.ime.shell.view.preference.ManagedPreference
import com.dadashurufa.ime.shell.view.widget.withLoadingDialog
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable

private val imeHideIcon = AppPrefs.getInstance().other.imeHideIcon

private val switchKeyListener = ManagedPreference.OnChangeListener<Boolean> { _, value ->
    val componentName = ComponentName(Launcher.instance.context.packageName, LauncherActivity::class.java.name)
    Launcher.instance.context.packageManager.setComponentEnabledSetting(componentName, if(value) PackageManager.COMPONENT_ENABLED_STATE_DISABLED else PackageManager.COMPONENT_ENABLED_STATE_ENABLED, PackageManager.DONT_KILL_APP)
}

class OtherSettingsFragment: ManagedPreferenceFragment(AppPrefs.getInstance().other){

    private var exportTimestamp = System.currentTimeMillis()
    private lateinit var exportLauncher: ActivityResultLauncher<String>
    private lateinit var importLauncher: ActivityResultLauncher<String>

    override fun onStart() {
        super.onStart()
        imeHideIcon.registerOnChangeListener(switchKeyListener)
    }

    override fun onStop() {
        super.onStop()
        imeHideIcon.unregisterOnChangeListener(switchKeyListener)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        importLauncher =
            registerForActivityResult(ActivityResultContracts.GetContent()) { uri ->
                if (uri == null) return@registerForActivityResult
                val ctx = requireContext()
                val cr = ctx.contentResolver
                lifecycleScope.withLoadingDialog(ctx) {
                    withContext(NonCancellable + Dispatchers.IO) {
                        val name = cr.queryFileName(uri) ?: return@withContext
                        if (!name.endsWith(".zip")) {
                            ctx.importErrorDialog(R.string.exception_user_data_filename, name)
                            return@withContext
                        }
                        try {
                            val inputStream = cr.openInputStream(uri)!!
                            UserDataManager.import(inputStream).getOrThrow()
                            lifecycleScope.launch(NonCancellable + Dispatchers.Main) {
                                delay(400L)
                                AppUtil.exit()
                            }
                            withContext(Dispatchers.Main) {
                                AppUtil.showRestartNotification(ctx)
                                Toast.makeText(ctx, R.string.user_data_imported, Toast.LENGTH_SHORT).show()
                            }
                        } catch (e: Exception) {
                            ctx.importErrorDialog(e)
                        }
                    }
                }
            }
        exportLauncher =
            registerForActivityResult(ActivityResultContracts.CreateDocument("application/zip")) { uri ->
                if (uri == null) return@registerForActivityResult
                val ctx = requireContext()
                lifecycleScope.withLoadingDialog(requireContext()) {
                    withContext(NonCancellable + Dispatchers.IO) {
                        try {
                            val outputStream = ctx.contentResolver.openOutputStream(uri)!!
                            UserDataManager.export(outputStream).getOrThrow()
                        } catch (e: Exception) {
                            ctx.importErrorDialog(e)
                        }
                    }
                }
            }
    }

    /** 密码保险箱：创建/解锁/锁定（u 键入口的数据源）。 */
    private fun showVaultDialog() {
        val ctx = requireContext()
        val status = try {
            org.json.JSONObject(com.dadashurufa.ime.ImeCore.vaultStatusSafe())
        } catch (_: Exception) { null }
        val exists = status?.optBoolean("exists", false) ?: false
        val unlocked = status?.optBoolean("unlocked", false) ?: false
        val entryCount = status?.optInt("entry_count", 0) ?: 0
        val edit = android.widget.EditText(ctx).apply {
            inputType = android.text.InputType.TYPE_CLASS_TEXT or
                android.text.InputType.TYPE_TEXT_VARIATION_PASSWORD
            hint = if (exists) "输入主密码解锁" else "设置主密码（至少 4 位）"
        }
        val builder = AlertDialog.Builder(ctx)
            .setTitle(if (unlocked) "密码保险箱（已解锁 · $entryCount 条）" else "密码保险箱")
            .setMessage(
                when {
                    unlocked -> "已解锁，点击「锁定」可收起；再次使用需输入主密码"
                    exists -> "输入主密码解锁后，即可在输入 u 时用数字键选择密钥填充"
                    else -> "首次使用请设置主密码。多端同步需所有设备主密码一致。"
                }
            )
            .setView(edit)
        if (unlocked) {
            builder.setNeutralButton("锁定") { _, _ ->
                com.dadashurufa.ime.ImeCore.vaultLockSafe()
                Toast.makeText(ctx, "保险箱已锁定", Toast.LENGTH_SHORT).show()
            }
        } else {
            builder.setPositiveButton(if (exists) "解锁" else "创建并解锁") { _, _ ->
                val pw = edit.text.toString()
                if (pw.length < 4) {
                    Toast.makeText(ctx, "主密码至少 4 位", Toast.LENGTH_SHORT).show()
                    return@setPositiveButton
                }
                val ok = if (exists) com.dadashurufa.ime.ImeCore.vaultUnlockSafe(pw)
                         else com.dadashurufa.ime.ImeCore.vaultCreateSafe(pw)
                Toast.makeText(
                    ctx,
                    if (ok) (if (exists) "解锁成功" else "保险箱已创建并解锁")
                    else "操作失败：主密码错误或保险箱已解锁",
                    Toast.LENGTH_SHORT,
                ).show()
            }
        }
        builder.setNegativeButton("取消", null).show()
    }

    override fun onPreferenceUiCreated(screen: PreferenceScreen) {
        val ctx = requireContext()
        screen.addPreference("密码保险箱", summary = "u 键入口 · kdbx 加密存储 · 主密码解锁") {
            showVaultDialog()
        }
        screen.addPreference(R.string.export_user_data) {
            lifecycleScope.launch {
                exportTimestamp = System.currentTimeMillis()
                exportLauncher.launch("dadaIme_${TimeUtils.iso8601UTCDateTime(exportTimestamp)}.zip")
            }
        }
        screen.addPreference(R.string.import_user_data) {
            AlertDialog.Builder(ctx)
                .setIconAttribute(android.R.attr.alertDialogIcon)
                .setTitle(R.string.import_user_data)
                .setMessage(R.string.confirm_import_user_data)
                .setPositiveButton(android.R.string.ok) { _, _ ->
                    importLauncher.launch("application/zip")
                }
                .setNegativeButton(android.R.string.cancel, null)
                .show()
        }
    }
}