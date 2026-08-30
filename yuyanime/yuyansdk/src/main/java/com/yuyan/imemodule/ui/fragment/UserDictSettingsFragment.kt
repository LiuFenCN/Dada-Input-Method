package com.yuyan.imemodule.ui.fragment

import android.net.Uri
import android.os.Bundle
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AlertDialog
import androidx.fragment.app.Fragment
import androidx.fragment.app.activityViewModels
import com.dadashurufa.ime.DecoderNative
import com.yuyan.imemodule.R
import com.yuyan.imemodule.ui.activity.SettingsViewModel
import java.io.File

/**
 * E0 词库管理入口：导出 / 导入 / 重置个人词库（自学习词库 user_dict.txt）。
 * 复用 A9 已落地的 DecoderNative 桥（initUserDict / importRimeDict / resetUserDict / saveUserDict）。
 */
class UserDictSettingsFragment : Fragment(R.layout.fragment_user_dict_settings) {

    private val viewModel: SettingsViewModel by activityViewModels()

    private val userDictFile: File
        get() = File(requireContext().filesDir, "user_dict.txt")

    private val exportLauncher = registerForActivityResult(
        ActivityResultContracts.CreateDocument("text/plain")
    ) { uri: Uri? ->
        if (uri == null) return@registerForActivityResult
        val src = userDictFile
        if (!src.exists()) {
            Toast.makeText(requireContext(), R.string.user_dict_empty, Toast.LENGTH_SHORT).show()
            return@registerForActivityResult
        }
        if (writeUri(uri, src)) {
            val msg = getString(R.string.user_dict_exported, uri.toString())
            status(msg)
            Toast.makeText(requireContext(), msg, Toast.LENGTH_LONG).show()
        } else {
            Toast.makeText(requireContext(), R.string.user_dict_export_fail, Toast.LENGTH_SHORT).show()
        }
    }

    private val importLauncher = registerForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri: Uri? ->
        if (uri == null) return@registerForActivityResult
        val tmp = File(requireContext().cacheDir, "user_dict_import.txt")
        if (!readUri(uri, tmp)) {
            Toast.makeText(requireContext(), R.string.user_dict_import_fail, Toast.LENGTH_SHORT).show()
            return@registerForActivityResult
        }
        // 合并进运行中的个人词库并持久化
        val added = runCatching { DecoderNative.importRimeDictSafe(tmp.absolutePath) }.getOrElse { -1 }
        DecoderNative.saveUserDictSafe()
        if (added >= 0) {
            val msg = getString(R.string.user_dict_imported, added)
            status(msg)
            Toast.makeText(requireContext(), msg, Toast.LENGTH_LONG).show()
        } else {
            Toast.makeText(requireContext(), R.string.user_dict_import_fail, Toast.LENGTH_SHORT).show()
        }
    }

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        super.onViewCreated(view, savedInstanceState)
        viewModel.toolbarTitle.value = getString(R.string.user_dict_manager)

        view.findViewById<Button>(R.id.btn_export).setOnClickListener {
            exportLauncher.launch("user_dict.txt")
        }
        view.findViewById<Button>(R.id.btn_import).setOnClickListener {
            importLauncher.launch(arrayOf("text/plain", "*/*"))
        }
        view.findViewById<Button>(R.id.btn_reset).setOnClickListener {
            AlertDialog.Builder(requireContext())
                .setTitle(R.string.user_dict_reset)
                .setMessage(R.string.user_dict_reset_confirm)
                .setPositiveButton(android.R.string.ok) { _, _ ->
                    DecoderNative.resetUserDictSafe()
                    DecoderNative.saveUserDictSafe()
                    val msg = getString(R.string.user_dict_reset_done)
                    status(msg)
                    Toast.makeText(requireContext(), msg, Toast.LENGTH_SHORT).show()
                }
                .setNegativeButton(android.R.string.cancel, null)
                .show()
        }
    }

    private fun status(msg: String) {
        view?.findViewById<TextView>(R.id.tv_status)?.text = msg
    }

    private fun writeUri(uri: Uri, src: File): Boolean = try {
        requireContext().contentResolver.openOutputStream(uri)?.use { os ->
            src.inputStream().use { it.copyTo(os) }
        }
        true
    } catch (_: Exception) {
        false
    }

    private fun readUri(uri: Uri, dst: File): Boolean = try {
        requireContext().contentResolver.openInputStream(uri)?.use { input ->
            dst.outputStream().use { input.copyTo(it) }
        }
        true
    } catch (_: Exception) {
        false
    }
}
