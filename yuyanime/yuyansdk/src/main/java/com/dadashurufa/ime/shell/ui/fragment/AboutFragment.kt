package com.dadashurufa.ime.shell.ui.fragment

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.lifecycle.lifecycleScope
import androidx.navigation.fragment.findNavController
import androidx.preference.PreferenceFragmentCompat
import com.dadashurufa.ime.shell.BuildConfig
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.application.CustomConstant
import com.dadashurufa.ime.shell.application.Launcher
import com.dadashurufa.ime.shell.utils.TimeUtils
import com.dadashurufa.ime.shell.utils.addCategory
import com.dadashurufa.ime.shell.utils.addPreference
import com.dadashurufa.ime.shell.view.widget.withLoadingDialog
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.ExperimentalSerializationApi
import java.io.File
import java.io.OutputStream
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

class AboutFragment : PreferenceFragmentCompat() {
    private var exportTimestamp = System.currentTimeMillis()
    private lateinit var exportLauncher: ActivityResultLauncher<String>

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        exportLauncher =
            registerForActivityResult(ActivityResultContracts.CreateDocument("application/zip")) { uri ->
                if (uri == null) return@registerForActivityResult
                val ctx = requireContext()
                lifecycleScope.withLoadingDialog(requireContext()) {
                    withContext(NonCancellable + Dispatchers.IO) {
                        val outputStream = ctx.contentResolver.openOutputStream(uri)!!
                        export(outputStream).getOrThrow()
                    }
                }
            }
    }

    /**
     * 展示**随包分发**的许可全文（res/raw 目录下的 txt 资源），离线可读、长文本可滚动。
     * （注意：注释里不能出现 "斜杠+星号" 连写 —— Kotlin 块注释可嵌套，会被当成嵌套注释开头。）
     *
     * 【为什么必须随包】BSD-3-Clause 第 2 条要求二进制分发时
     * "reproduce the above copyright notice, this list of conditions and the
     *  following disclaimer in the documentation and/or other materials provided
     *  with the distribution" —— 仅提供一个网址不构成 reproduce（离线或链接
     *  失效时用户根本拿不到声明），因此把全文打进 APK，并在应用内可直接阅读。
     *
     * @param titleRes 弹窗标题
     * @param rawRes   许可文本资源（res/raw）
     * @param repoUrl  非空时额外给一个"打开仓库"按钮（原文出处）
     */
    private fun showLicenseDialog(titleRes: Int, rawRes: Int, repoUrl: String? = null) {
        val text = runCatching {
            resources.openRawResource(rawRes).bufferedReader().use { it.readText() }
        }.getOrElse { getString(R.string.license_read_failed) }
        val builder = androidx.appcompat.app.AlertDialog.Builder(requireContext())
            .setTitle(titleRes)
            .setMessage(text)
            .setPositiveButton(R.string.license_close, null)
        if (repoUrl != null) {
            builder.setNeutralButton(R.string.license_open_repo) { _, _ ->
                runCatching {
                    startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(repoUrl)))
                }
            }
        }
        builder.show()
    }

    @OptIn(ExperimentalSerializationApi::class)
    fun export(dest: OutputStream) = runCatching {
        val outputDir = File(Launcher.instance.context.filesDir, "crash_logs")
        ZipOutputStream(dest.buffered()).use { zipStream ->
            writeFileTree(outputDir, zipStream)
            zipStream.closeEntry()
        }
    }

    private fun writeFileTree(srcDir: File, dest: ZipOutputStream) {
        srcDir.walkTopDown().forEach { f ->
            val related = f.relativeTo(srcDir)
            if (related.path != "") {
                if (f.isDirectory) {
                    dest.putNextEntry(ZipEntry("${related.path}/"))
                } else if (f.isFile) {
                    dest.putNextEntry(ZipEntry("${related.path}"))
                    f.inputStream().use { it.copyTo(dest) }
                }
            }
        }
    }

    override fun onCreatePreferences(savedInstanceState: Bundle?, rootKey: String?) {
        preferenceScreen = preferenceManager.createPreferenceScreen(requireContext()).apply {
            addPreference(R.string.privacy_policy) {
                findNavController().navigate(R.id.action_aboutFragment_to_privacyPolicyFragment)
            }
            // 【关于页修正】原先源码项只显示泛称「GitHub 仓库」、许可项写死
            // "GPL-3.0 license " —— 后者与本项目实际许可不符。2026-10-13 换约
            // AGPL-3.0 后，展示名以 CustomConstant.LICENSE_NAME 为准（恰好更名正言顺）。
            addPreference(R.string.source_code, "LiuFenCN/Dada-Input-Method") {
                startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(CustomConstant.YUYAN_IME_REPO)))
            }
            // 【许可合规】BSD-3-Clause 第 2 条：**二进制形式**分发时必须
            // "reproduce the above copyright notice, this list of conditions and
            //  the following disclaimer in the documentation and/or other materials
            //  provided with the distribution"。
            // 只给一个 GitHub 网址【不构成 reproduce】（离线 / 链接失效即取不到），
            // 故改为展示**随包分发**的全文（res/raw），并保留"打开仓库"入口。
            // AGPL-3.0 同样要求随二进制分发许可全文；展示 res/raw 里的完整文本。
            addPreference(R.string.license, CustomConstant.LICENSE_NAME) {
                showLicenseDialog(R.string.license, R.raw.dada_license)
            }
            // 上游署名：语燕输入法为 BSD-3-Clause，须保留版权与许可声明。
            addPreference(R.string.upstream_project, CustomConstant.UPSTREAM_LICENSE_NAME) {
                showLicenseDialog(
                    R.string.upstream_project,
                    R.raw.upstream_license,
                    CustomConstant.UPSTREAM_REPO
                )
            }
            addPreference(
                R.string.third_party_notice,
                getString(R.string.third_party_notice_summary)
            ) {
                showLicenseDialog(R.string.third_party_notice, R.raw.third_party_license)
            }
            addCategory(R.string.app_version) {
                isIconSpaceReserved = false
                addPreference(R.string.version, BuildConfig.versionName){
                    val uri = Uri.parse("${CustomConstant.YUYAN_IME_REPO}/releases/latest")
                    startActivity(Intent(Intent.ACTION_VIEW, uri))
                }
                addPreference(R.string.build_git_hash, BuildConfig.AppCommitHead) {
                    val commit = BuildConfig.AppCommitHead.substringBefore('-')
                    val uri = Uri.parse("${CustomConstant.YUYAN_IME_REPO}/commit/${commit}")
                    startActivity(Intent(Intent.ACTION_VIEW, uri))
                }
                addPreference(R.string.build_time, BuildConfig.AppBuildTime)

            }

            addCategory(R.string.app_log) {
                isIconSpaceReserved = false
                addPreference(R.string.export_crash_log) {
                    lifecycleScope.launch {
                        exportTimestamp = System.currentTimeMillis()
                        exportLauncher.launch("yuyanIme_crash_log${TimeUtils.iso8601UTCDateTime(exportTimestamp)}.zip")
                    }
                }
            }
        }


    }
}


