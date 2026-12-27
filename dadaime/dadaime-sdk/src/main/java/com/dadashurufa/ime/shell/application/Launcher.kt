package com.dadashurufa.ime.shell.application

import android.annotation.SuppressLint
import android.content.Context
import android.util.Log
import java.io.File
import androidx.appcompat.app.AppCompatDelegate
import androidx.preference.PreferenceManager
import com.dadashurufa.ime.shell.data.emojicon.DadaEmojiCompat
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.data.theme.ThemeManager.prefs
import com.dadashurufa.ime.shell.database.DataBaseKT
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.prefs.InputFeedbacks
import com.dadashurufa.ime.shell.service.ClipboardHelper
import com.dadashurufa.ime.shell.utils.AssetUtils.copyFileOrDir
import com.dadashurufa.ime.shell.utils.versionCodeCompat
import com.dadashurufa.ime.shell.utils.thread.ThreadPoolUtils
import com.dadashurufa.ime.engine.core.Kernel

class Launcher {
    lateinit var context: Context
        private set

    fun initData(context: Context) {
        this.context = context
        currentInit()
        onInitDataChildThread()
    }

    private fun currentInit() {
        val sp = PreferenceManager.getDefaultSharedPreferences(context)
        AppPrefs.init(sp)
        // 按键音效/振动：旧版档位一次性迁移到 0..100 单滑杆，并提前载入内置音效
        InputFeedbacks.migratePrefsIfNeeded(sp)
        InputFeedbacks.warmUp()
        ThemeManager.init(context.resources.configuration)
        DataBaseKT.instance.sideSymbolDao().getAllSideSymbolPinyin()  //操作一次查询，提前创建数据库，避免使用时才创建数据库
        ClipboardHelper.init()
    }

    /**
     * 可以在子线程初始化的操作
     */
    private fun onInitDataChildThread() {
        ThreadPoolUtils.executeSingleton {
            val decoderDir = context.getExternalFilesDir("decoder")?.absolutePath
                ?: (CustomConstant.RIME_DICT_PATH + "/decoder")
            // 自研解码器词库：sentinel 齐全 + assets 版本号双重门控。
            // sentinel 保证「新装设备必拷」（列表缺文件就拷）；
            // assets/decoder/.version 保证「已装旧设备词库有变更时重拷」——
            // 否则旧设备 base.dict.yaml 已存在会被 sentinel 永久跳过（词库更新不生效）。
            // ⚠️ 新增任何词库文件都必须同步加进这份 sentinel 列表。
            // 【词库分层 · v2】自研词库改为 PC 同款的两层结构：
            //   core.dict      常用（含全部单字 + 常用词）—— 启动即加载
            //   core_rare.dict 生僻字词（后台加载，可关）
            // core.dict 一旦存在，引擎的 `from_rime_dict_dir` 就**不再读**
            // 8105/base 这两个 yaml，所以旧的 GPL 来源词库（rime-ice）不进加载路径。
            // ⚠️ 新增任何词库文件都必须同步加进这份 sentinel 列表。
            // 只列「必须存在」的关键文件。GPL 来源语料词库（base/8105/en/en_ext）
            // 已物理移出 assets，**不能再出现在这里** ——
            // 否则 decoderReady 永远为 false，每次启动都会重拷整个词库目录。
            // 【v382】wubi86.dict.yaml 是我们自己要的五笔码表（编码表数据，不是语料），
            // 已随包发布，故列进 sentinel：缺它就不能算「词库就绪」。
            val needed = listOf(
                "core.dict", "core_rare.dict", "stroke.dict.yaml", "wubi86.dict.yaml"
            )
            val decoderReady = needed.all { File(decoderDir, it).exists() }
            // assets 词库版本：词库有变更时递增 assets/decoder/dict_version.txt。
            //
            // ⚠️ 文件名不能以「.」开头：aapt 的 ignoreAssetsPattern 默认含 `.*`，
            // 会把 `.version` 这类文件**静默丢弃**，导致版本门控形同失效
            // （旧设备词库更新不生效，只能靠 versionCode 回退，粒度太粗）。
            // 旧名 `.version` 仍读一次作兼容；两者都读不到才回退 APK versionCode。
            val pkgInfo = context.packageManager.getPackageInfo(context.packageName, 0)
            val currentVersion = pkgInfo.versionCodeCompat.toInt()
            val assetsDictVersion = runCatching {
                context.assets.open("decoder/dict_version.txt").bufferedReader().use { it.readText().trim().toInt() }
            }.recoverCatching {
                context.assets.open("decoder/.version").bufferedReader().use { it.readText().trim().toInt() }
            }.getOrDefault(currentVersion)
            val dataDictVersion = AppPrefs.getInstance().internal.dataDictVersion.getValue()
            if (!decoderReady || assetsDictVersion > dataDictVersion) {
                copyFileOrDir(context, "decoder", "", decoderDir, true)
                AppPrefs.getInstance().internal.dataDictVersion.setValue(assetsDictVersion)
            }
            val phraseFile = File(context.filesDir, "phrases.json")
            val phraseFileExisted = phraseFile.exists()
            com.dadashurufa.ime.engine.DecoderEngine.attach(context)
            com.dadashurufa.ime.engine.PhraseStore.init(context)
            // 【常用语迁移】只在 JSON 文件尚不存在时做一次 Room -> JSON 迁移。
            // 不能在每次启动都合并：用户删除常用语后若 Room 双写有延迟/失败，旧条目会从 Room 复活。
            if (!phraseFileExisted) {
                runCatching {
                    val dao = com.dadashurufa.ime.shell.database.DataBaseKT.instance.phraseDao()
                    val legacy = dao.getAll().map {
                        com.dadashurufa.ime.engine.Phrase(it.content, it.qwerty.ifBlank { it.t9 })
                    }
                    val added = com.dadashurufa.ime.engine.PhraseStore.mergeAll(legacy)
                    if (added > 0) android.util.Log.i("Launcher", "常用语迁移 Room->JSON：$added 条")
                }.onFailure { android.util.Log.w("Launcher", "常用语迁移失败（不影响使用）", it) }
            }
            if (!com.dadashurufa.ime.engine.DecoderEngine.initialized) {
                com.dadashurufa.ime.engine.DecoderEngine.init(decoderDir)
            }
            // 跨设备同步（AI + mDNS 设备发现 + 剪贴板文本同步）：独立于解码核心的 JNI 会话。
            val androidId = android.provider.Settings.Secure.getString(
                context.contentResolver, android.provider.Settings.Secure.ANDROID_ID) ?: ""
            com.dadashurufa.ime.ImeCore.initSafe(context.filesDir.absolutePath, androidId)
            // 蓝牙同步隧道：已授权时启动 RFCOMM 服务并为已系统配对设备注册本地隧道端口
            runCatching { com.dadashurufa.ime.BtSync.start(context) }
            // 设备名称迁移：旧版固定叫「Dadashurufa-Android」，配对列表里同型号手机分不清。
            // 仅在仍是旧占位名时改成手机厂商+型号；用户自定义过的名称不动。
            runCatching {
                val status = org.json.JSONObject(com.dadashurufa.ime.ImeCore.getSyncStatusFullSafe())
                val current = status.optString("device_name").trim()
                if (current.isEmpty() || current == "Dadashurufa-Android" || current == "DadaIME-Android") {
                    val brand = android.os.Build.MANUFACTURER?.trim().orEmpty()
                    val model = android.os.Build.MODEL?.trim().orEmpty()
                    val label = when {
                        brand.isEmpty() -> model
                        model.isEmpty() -> brand
                        model.startsWith(brand, ignoreCase = true) -> model
                        else -> "$brand $model"
                    }
                    if (label.isNotBlank()) {
                        com.dadashurufa.ime.ImeCore.setDeviceNameSafe(label)
                    }
                }
            }.onFailure { android.util.Log.w("Launcher", "迁移设备名称失败（不影响使用）", it) }
            // 密码保险箱（kdbx）：文件固定放在应用私有目录 filesDir/vault.kdbx
            com.dadashurufa.ime.ImeCore.vaultInitSafe(java.io.File(context.filesDir, "vault.kdbx").absolutePath)
            startRemoteClipboardPoller()
            startRemotePayloadPoller()
            // 【已移除】原来这里把 `assets/hw`（搜狗手写模型 + 授权文件，8.46 MB）
            // 拷到 `getExternalFilesDir("hw")` 供 `libhandwriting.so` 读取。
            // 手写已改为**自研字形模板匹配**（`ime-core/src/decoder/handwriting.rs`），
            // 模板由系统字体现场渲染 + 缓存到 `filesDir`，不再需要任何 assets。
            // 版本门控本身仍由上面第 76~79 行（decoder 拷贝）负责，此处无需再 bump。
            Kernel.resetIme()  // 解决词库复制慢，导致先调用初始化问题
            DadaEmojiCompat.init(context)
            //初始化键盘主题
            val isFollowSystemDayNight = prefs.followSystemDayNightTheme.getValue()
            if (isFollowSystemDayNight) {
                AppCompatDelegate.setDefaultNightMode(AppCompatDelegate.MODE_NIGHT_FOLLOW_SYSTEM)
            }
        }
    }

    /**
     * 轮询局域网其他设备推来的剪贴板文本，写入系统剪贴板（防回环：写剪贴板时不向局域网回播）。
     * 开关 `clipboard.clipboardSync` 关闭时不接收（避免用户关闭后仍被覆盖剪贴板）。
     * 广播端已在「复制行为」时立即广播（onPrimaryClipChanged → syncClipboard），
     * 这里仅做接收侧快速取用：间隔压到 500ms，接近即时的跨端同步。
     */
    private fun startRemoteClipboardPoller() {
        Thread {
            while (true) {
                try {
                    Thread.sleep(500)
                    if (!AppPrefs.getInstance().clipboard.clipboardSync.getValue() ||
                        !com.dadashurufa.ime.ImeCore.hasPairedDeviceSafe()
                    ) {
                        continue
                    }
                    val text = com.dadashurufa.ime.ImeCore.pollReceivedClipboardSafe() ?: continue
                    Log.i("Launcher", "poll收到跨端剪贴板: [${text.take(50)}] len=${text.length}")
                    if (text.isNotBlank()) {
                        ClipboardHelper.applyRemoteClipboard(text.take(20000))
                        Log.i("Launcher", "已写入系统剪贴板: [${text.take(50)}]")
                    } else {
                        Log.w("Launcher", "poll到空白内容，跳过写入")
                    }
                } catch (_: InterruptedException) {
                    break
                } catch (e: Exception) {
                    Log.e("Launcher", "跨端剪贴板接收异常", e)
                }
            }
        }.apply { isDaemon = true }.start()
    }

    /**
     * 轮询局域网其他设备推来的剪贴板图片/文件负载：
     * 写入系统剪贴板（内部缓存 + FileProvider URI），供用户在目标应用「粘贴」时使用。
     * 不自动保存到相册/下载、不弹 Toast —— 剪贴板同步的内容只进剪贴板，
     * 用户执行「粘贴」操作时才真正落到设备上。
     */
    private fun startRemotePayloadPoller() {
        Thread {
            while (true) {
                try {
                    Thread.sleep(500)
                    if (!AppPrefs.getInstance().clipboard.clipboardSync.getValue() ||
                        !com.dadashurufa.ime.ImeCore.hasPairedDeviceSafe()
                    ) {
                        continue
                    }
                    val json = com.dadashurufa.ime.ImeCore.pollPayloadSafe() ?: continue
                    val obj = org.json.JSONObject(json)
                    val kind = obj.optString("kind", "image")
                    if (kind != "image" && kind != "file") {
                        Log.w("Launcher", "收到非剪贴板负载 kind=$kind 忽略（剪贴板同步仅文本/图片/文件）")
                        continue
                    }
                    val isImage = kind == "image"
                    val name = obj.optString("name", "clipboard_" + System.currentTimeMillis())
                    val mime = obj.optString(
                        "mime", if (isImage) "image/png" else "application/octet-stream"
                    )
                    val b64 = obj.optString("data_b64", "")
                    if (b64.isEmpty()) continue
                    val bytes = android.util.Base64.decode(b64, android.util.Base64.DEFAULT)
                    if (bytes.isEmpty()) continue
                    val safeName = name.replace(Regex("[/\\\\:*?\"<>|]"), "_")
                    val dir = ClipboardHelper.cacheDir
                    val target = File(
                        dir,
                        if (safeName.isBlank()) {
                            "clipboard_${System.currentTimeMillis()}.${if (isImage) "png" else "bin"}"
                        } else safeName
                    )
                    target.writeBytes(bytes)
                    val uri = androidx.core.content.FileProvider.getUriForFile(
                        context,
                        context.packageName + ".fileprovider",
                        target
                    )
                    ClipboardHelper.applyRemoteClip(
                        uri,
                        if (mime.isNotBlank()) mime else "application/octet-stream",
                        safeName,
                        target.absolutePath,
                        isImage
                    )
                    Log.i(
                        "Launcher",
                        "收到跨端剪贴板${if (isImage) "图片" else "文件"} -> 已写入系统剪贴板 (${bytes.size} bytes)"
                    )
                } catch (_: InterruptedException) {
                    break
                } catch (_: Exception) {
                    // 单次轮询失败不致命，继续下一轮
                }
            }
        }.apply { isDaemon = true }.start()
    }

    companion object {
        @SuppressLint("StaticFieldLeak")
        val instance = Launcher()
    }
}
