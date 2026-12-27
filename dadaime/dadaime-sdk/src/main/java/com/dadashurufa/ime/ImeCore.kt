package com.dadashurufa.ime

/**
 * 跨设备同步 / AI 核心的 Kotlin 封装（对应 ime-android 的 JNI 实现）。
 *
 * 类名/方法名必须与 `Java_com_dadashurufa_ime_ImeCore_*` 符号严格一致。
 * 与 DecoderNative（解码核心）是两套独立 JNI 会话：
 * - DecoderNative：输入法解码（全拼/双拼/九键/笔画/英文/自学习）。
 * - ImeCore：AI 重排 + 跨端互联（mDNS/UDP 信标设备发现 + 口令配对 + 剪贴板/图片/文件同步）。
 *
 * 用途：
 * - init(dataDir)：启动 AI 服务 + 设备发现 + 同步 HTTP 服务器。
 * - syncClipboard(text)：把剪贴板文本广播到所有已配对设备（复制→发送）。
 * - pollReceivedClipboard()：轮询其他设备推来的剪贴板文本（接收→写系统剪贴板）。
 * - setMaster/enterPairing/pairAll/getPaired/...：跨端互联设置页管理接口。
 * - pollPayload()/broadcastPayload()：图片 / 文件负载的接收与广播。
 */
object ImeCore {
    init {
        System.loadLibrary("ime_android")
    }

    /** 初始化 AI + 同步服务。dataDir 为应用私有目录（filesDir），androidId 为稳定设备标识
     * （Settings.Secure.ANDROID_ID，重装不变）——dadasync.json 丢失时 device_id 由它派生，
     * 避免「更新/重装后设备匹配失效」。返回是否成功。 */
    external fun init(dataDir: String, androidId: String): Boolean

    /** 将剪贴板文本广播到局域网其他已配对设备（异步 POST /sync/clipboard）。 */
    external fun syncClipboard(text: String)

    /** 轮询接收到的剪贴板文本；无新内容返回 null（每次仅返回一次）。 */
    external fun pollReceivedClipboard(): String?

    /** 同步状态 JSON（设备列表等）。 */
    external fun getSyncStatus(): String

    /** 健康检查 JSON。 */
    external fun getHealth(): String

    // ---- 跨端互联管理接口 ----

    /** 修改本机设备名（持久化）。 */
    external fun setDeviceName(name: String): Boolean

    /** 设置/取消本机为主设备（主设备词库为权威源）。 */
    external fun setMaster(master: Boolean): Boolean

    /** 蓝牙同步隧道：登记某蓝牙 MAC 在本机的本地 TCP 隧道端口。 */
    external fun registerBtTunnel(mac: String, port: Int): Boolean

    /** 蓝牙同步隧道：登记本机蓝牙地址（配对回传走蓝牙通道时携带）。 */
    external fun setBtLocalAddr(mac: String): Boolean

    /** 蓝牙同步隧道：登记刚接入的 RFCOMM 来源设备 MAC（供配对请求识别对端地址）。 */
    external fun pushBtIncomingPeer(mac: String): Boolean

    /** 设置配对口令并进入配对模式；口令少于 4 位返回 false。 */
    external fun enterPairing(code: String): Boolean

    /** 退出配对模式。 */
    external fun exitPairing(): Boolean

    /** 重新生成本机配对码并返回新码（持久化）。 */
    external fun resetMyPairingCode(): String

    /** 与所有已发现设备异步发起配对（立即返回 0；结果轮询 getSyncStatusFull）。 */
    external fun pairAll(): Int

    /** 已配对设备列表 JSON 数组。 */
    external fun getPaired(): String

    /** 移除已配对设备（取消配对）。 */
    external fun removePaired(deviceId: String): Boolean

    /** 轮询收到的图片/文件负载 JSON（含 data_b64）；无则返回 null。 */
    external fun pollPayload(): String?

    /** 广播图片/文件负载到所有已配对设备。 */
    external fun broadcastPayload(kind: String, name: String, mime: String, data: ByteArray): Boolean

    /** 完整同步状态 JSON（设备名/主设备/配对模式/已发现/已配对）。 */
    external fun getSyncStatusFull(): String

    /** 主动向指定设备发起配对（蓝牙式：目标端挂起请求等对方确认）。立即返回是否成功发起。 */
    external fun pairWith(addr: String, port: Int, code: String): Boolean

    /** 取走最近一次主动配对的发起结果（"pending"/"paired"/"rejected"）；无则返回 null。 */
    external fun takePairOutcome(): String?

    /** 接受对端配对请求（加入已配对 + 回传 accepted=true）。 */
    external fun acceptPairRequest(deviceId: String): Boolean

    /** 拒绝对端配对请求（移除请求 + 回传 accepted=false）。 */
    external fun rejectPairRequest(deviceId: String): Boolean

    // ---- 密码保险箱（kdbx）----

    /** 设置 kdbx 文件路径（filesDir/vault.kdbx），应用启动时调用一次。 */
    external fun vaultInit(path: String): Boolean

    /** 保险箱状态 JSON {exists, unlocked, entry_count, group_count, path}。 */
    external fun vaultStatus(): String

    /** 创建保险箱并解锁（主密码至少 4 位）。 */
    external fun vaultCreate(password: String): Boolean

    /** 用主密码解锁。 */
    external fun vaultUnlock(password: String): Boolean

    /** 锁定（清内存主密码）。 */
    external fun vaultLock(): Boolean

    /** 条目列表 JSON 数组 [{group_path, title, username, url}]（不含密码）。 */
    external fun vaultListEntries(): String

    /** 取完整条目 JSON（含 password）。groupPath 为 JSON 数组字符串，如 "[\"工作\"]"。 */
    external fun vaultGetEntry(groupPath: String, title: String): String

    // ---- 空安全封装 ----
    fun initSafe(dataDir: String, androidId: String): Boolean =
        runCatching { init(dataDir, androidId) }.getOrDefault(false)
    fun syncClipboardSafe(text: String) = runCatching { syncClipboard(text) }.getOrDefault(Unit)
    fun pollReceivedClipboardSafe(): String? = runCatching { pollReceivedClipboard() }.getOrNull()
    fun setDeviceNameSafe(name: String): Boolean = runCatching { setDeviceName(name) }.getOrDefault(false)
    fun setMasterSafe(master: Boolean): Boolean = runCatching { setMaster(master) }.getOrDefault(false)
    fun enterPairingSafe(code: String): Boolean = runCatching { enterPairing(code) }.getOrDefault(false)
    fun exitPairingSafe() = runCatching { exitPairing() }.getOrDefault(false)
    fun resetMyPairingCodeSafe(): String = runCatching { resetMyPairingCode() }.getOrDefault("")
    fun pairAllSafe() = runCatching { pairAll() }.getOrDefault(0)
    fun getPairedSafe(): String = runCatching { getPaired() }.getOrDefault("[]")
    /** 是否存在已配对设备（剪贴板同步等跨端功能的依赖条件）。 */
    fun hasPairedDeviceSafe(): Boolean = runCatching {
        val obj = org.json.JSONObject(getSyncStatusFullSafe())
        obj.optJSONArray("paired")?.length()?.let { it > 0 } ?: false
    }.getOrDefault(false)
    fun removePairedSafe(deviceId: String): Boolean = runCatching { removePaired(deviceId) }.getOrDefault(false)
    fun pollPayloadSafe(): String? = runCatching { pollPayload() }.getOrNull()
    fun broadcastPayloadSafe(kind: String, name: String, mime: String, data: ByteArray): Boolean =
        runCatching { broadcastPayload(kind, name, mime, data) }.getOrDefault(false)
    fun getSyncStatusFullSafe(): String = runCatching { getSyncStatusFull() }.getOrDefault("{}")
    fun pairWithSafe(addr: String, port: Int, code: String): Boolean =
        runCatching { pairWith(addr, port, code) }.getOrDefault(false)
    fun takePairOutcomeSafe(): String? = runCatching { takePairOutcome() }.getOrNull()
    fun acceptPairRequestSafe(deviceId: String): Boolean =
        runCatching { acceptPairRequest(deviceId) }.getOrDefault(false)
    fun rejectPairRequestSafe(deviceId: String): Boolean =
        runCatching { rejectPairRequest(deviceId) }.getOrDefault(false)

    // ---- 密码保险箱空安全封装 ----
    fun vaultInitSafe(path: String): Boolean = runCatching { vaultInit(path) }.getOrDefault(false)
    fun vaultStatusSafe(): String = runCatching { vaultStatus() }.getOrDefault("{}")
    fun vaultCreateSafe(password: String): Boolean = runCatching { vaultCreate(password) }.getOrDefault(false)
    fun vaultUnlockSafe(password: String): Boolean = runCatching { vaultUnlock(password) }.getOrDefault(false)
    fun vaultLockSafe(): Boolean = runCatching { vaultLock() }.getOrDefault(false)
    fun vaultListEntriesSafe(): String = runCatching { vaultListEntries() }.getOrDefault("[]")
    fun vaultGetEntrySafe(groupPath: String, title: String): String =
        runCatching { vaultGetEntry(groupPath, title) }.getOrDefault("{}")
}
