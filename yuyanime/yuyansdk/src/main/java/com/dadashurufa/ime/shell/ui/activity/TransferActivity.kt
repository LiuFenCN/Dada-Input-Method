package com.dadashurufa.ime.shell.ui.activity

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.provider.MediaStore
import android.text.format.Formatter
import android.view.View
import android.widget.Button
import android.widget.EditText
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import com.dadashurufa.ime.shell.R
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketTimeoutException
import java.nio.charset.StandardCharsets
import java.util.Locale
import java.util.Random
import java.util.concurrent.atomic.AtomicBoolean

/**
 * E7 跨设备传送：同一 Wi-Fi 下用 6 位匹配码互传文本 / 图片 / 文件。
 *
 * 协议（与 Windows 设置程序「跨设备传送」页互通）：
 * - 发送端：起 TCP ServerSocket(13457) 监听，定时 UDP 广播信标 DADA_TRANSFER|<code>|<port>；
 *   对端连入并回传匹配码校验通过后，发送帧：一行帧头 `DADA1|<type>|<name>|<length>` + 原始字节。
 * - 接收端：输入匹配码，监听 UDP 信标自动发现发送端（或手动填 IP），连入后回传匹配码，
 *   读帧头并按 length 读字节：type=text → 写入剪贴板；type=image → 保存进相册；type=file → 保存到下载目录。
 * - 兼容：若首行不是 `DADA1|`，按旧版纯文本协议处理（剩余全部当文本）。
 */
class TransferActivity : AppCompatActivity() {

    private val TCP_PORT = 13457
    private val BEACON_PORT = 13458
    private val BEACON_MAGIC = "DADA_TRANSFER|"
    private val FRAME_MAGIC = "DADA1|"
    private val DISCOVER_TIMEOUT_MS = 15000L

    private lateinit var panelSend: View
    private lateinit var panelRecv: View
    private lateinit var etSendText: EditText
    private lateinit var btnPickFile: Button
    private lateinit var tvPickedFile: TextView
    private lateinit var tvSendCode: TextView
    private lateinit var tvSendIp: TextView
    private lateinit var tvSendStatus: TextView
    private lateinit var etCode: EditText
    private lateinit var etIp: EditText
    private lateinit var tvRecvStatus: TextView
    private lateinit var tvRecvResult: TextView

    private var serverSocket: ServerSocket? = null
    private var beaconSocket: DatagramSocket? = null
    private var beaconThread: Thread? = null
    private var recvThread: Thread? = null
    private val running = AtomicBoolean(false)

    // 待发送内容：文本 或 文件（文件优先）
    private var sendText: String = ""
    private var sendFileName: String = ""
    private var sendFileMime: String = "application/octet-stream"
    private var sendFileBytes: ByteArray? = null
    private var sendCode: String = ""

    private val pickFileLauncher =
        registerForActivityResult(ActivityResultContracts.GetContent()) { uri: Uri? ->
            if (uri == null) return@registerForActivityResult
            val (name, mime, bytes) = readUri(uri)
            if (bytes != null && bytes.isNotEmpty()) {
                sendFileName = name
                sendFileMime = mime
                sendFileBytes = bytes
                tvPickedFile.text = getString(R.string.transfer_picked_file, name)
            } else {
                Toast.makeText(this, R.string.transfer_file_no_uri, Toast.LENGTH_SHORT).show()
            }
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_transfer)
        panelSend = findViewById(R.id.panel_send)
        panelRecv = findViewById(R.id.panel_recv)
        etSendText = findViewById(R.id.et_send_text)
        btnPickFile = findViewById(R.id.btn_pick_file)
        tvPickedFile = findViewById(R.id.tv_picked_file)
        tvSendCode = findViewById(R.id.tv_send_code)
        tvSendIp = findViewById(R.id.tv_send_ip)
        tvSendStatus = findViewById(R.id.tv_send_status)
        etCode = findViewById(R.id.et_code)
        etIp = findViewById(R.id.et_ip)
        tvRecvStatus = findViewById(R.id.tv_recv_status)
        tvRecvResult = findViewById(R.id.tv_recv_result)

        findViewById<Button>(R.id.btn_mode_send).setOnClickListener { showSend() }
        findViewById<Button>(R.id.btn_mode_recv).setOnClickListener { showRecv() }
        btnPickFile.setOnClickListener { pickFileLauncher.launch("*/*") }
        findViewById<Button>(R.id.btn_start_send).setOnClickListener { startSend() }
        findViewById<Button>(R.id.btn_stop_send).setOnClickListener { stopAll() }
        findViewById<Button>(R.id.btn_start_recv).setOnClickListener { startRecv() }

        showSend()
    }

    override fun onDestroy() {
        super.onDestroy()
        stopAll()
    }

    private fun showSend() {
        panelSend.visibility = View.VISIBLE
        panelRecv.visibility = View.GONE
    }

    private fun showRecv() {
        panelSend.visibility = View.GONE
        panelRecv.visibility = View.VISIBLE
    }

    private fun postStatus(tv: TextView, msg: String) = runOnUiThread { tv.text = msg }

    // ---------------- 发送端 ----------------
    private fun startSend() {
        sendText = etSendText.text.toString()
        val payload: ByteArray = if (sendFileBytes != null) {
            sendFileBytes!!
        } else {
            if (sendText.isBlank()) {
                Toast.makeText(this, R.string.transfer_no_text, Toast.LENGTH_SHORT).show()
                return
            }
            sendText.toByteArray(StandardCharsets.UTF_8)
        }
        if (running.get()) stopAll()
        sendCode = String.format("%06d", Random().nextInt(1000000))
        running.set(true)

        postStatus(tvSendCode, sendCode)
        postStatus(tvSendIp, getString(R.string.transfer_ip, getWifiIp()))
        postStatus(tvSendStatus, getString(R.string.transfer_waiting))

        // 帧信息（发送线程用）：type/name/length
        val isFile = sendFileBytes != null
        val type = when {
            isFile && sendFileMime.startsWith("image/") -> "image"
            isFile -> "file"
            else -> "text"
        }
        val name = if (isFile) sendFileName else ""
        val length = payload.size

        // TCP 服务
        Thread {
            try {
                serverSocket = ServerSocket(TCP_PORT)
                while (running.get()) {
                    serverSocket?.soTimeout = 1000
                    val client: Socket? = try { serverSocket?.accept() } catch (e: SocketTimeoutException) { null }
                    client ?: continue
                    handleClient(client, type, name, length, payload)
                }
            } catch (e: Exception) {
                if (running.get()) postStatus(tvSendStatus, "发送端启动失败：${e.message}")
            }
        }.start()

        // UDP 信标
        startBeacon()
    }

    private fun handleClient(client: Socket, type: String, name: String, length: Int, payload: ByteArray) {
        try {
            client.soTimeout = 5000
            val reader = BufferedReaderWrapper(client.getInputStream())
            val code = reader.readLineStr()
            if (code == sendCode) {
                val out = client.getOutputStream()
                val header = "$FRAME_MAGIC$type|$name|$length\n"
                out.write(header.toByteArray(StandardCharsets.UTF_8))
                out.write(payload)
                out.flush()
                postStatus(tvSendStatus, getString(R.string.transfer_sent))
            } else {
                postStatus(tvSendStatus, getString(R.string.transfer_code_mismatch))
            }
        } catch (_: Exception) {
        } finally {
            try { client.close() } catch (_: Exception) {}
        }
    }

    private fun startBeacon() {
        beaconThread = Thread {
            try {
                beaconSocket = DatagramSocket()
                beaconSocket?.broadcast = true
                val payload = "$BEACON_MAGIC$sendCode|$TCP_PORT".toByteArray(StandardCharsets.UTF_8)
                val addr = InetAddress.getByName("255.255.255.255")
                val packet = DatagramPacket(payload, payload.size, addr, BEACON_PORT)
                while (running.get()) {
                    try { beaconSocket?.send(packet) } catch (_: Exception) {}
                    Thread.sleep(1000)
                }
            } catch (e: Exception) {
                if (running.get()) postStatus(tvSendStatus, "信标启动失败：${e.message}")
            }
        }
        beaconThread?.start()
    }

    // ---------------- 接收端 ----------------
    private fun startRecv() {
        val code = etCode.text.toString().trim()
        if (code.length != 6) {
            Toast.makeText(this, R.string.transfer_no_code, Toast.LENGTH_SHORT).show()
            return
        }
        if (running.get()) stopAll()
        running.set(true)
        postStatus(tvRecvResult, "")
        postStatus(tvRecvStatus, getString(R.string.transfer_discovering))

        recvThread = Thread {
            try {
                val ip = discoverOrManual(code)
                if (ip == null) {
                    postStatus(tvRecvStatus, getString(R.string.transfer_not_found))
                    running.set(false)
                    return@Thread
                }
                postStatus(tvRecvStatus, getString(R.string.transfer_connecting))
                val result = receivePayload(ip, code)
                if (result != null) {
                    val (kind, content, display) = result
                    when (kind) {
                        "text" -> {
                            copyToClipboard(String(content, StandardCharsets.UTF_8))
                            postStatus(tvRecvStatus, getString(R.string.transfer_received))
                            postStatus(tvRecvResult, display)
                        }
                        else -> {
                            postStatus(tvRecvStatus, getString(R.string.transfer_received_file, display))
                            postStatus(tvRecvResult, display)
                        }
                    }
                } else {
                    postStatus(tvRecvStatus, getString(R.string.transfer_fail, "空内容"))
                }
            } catch (e: Exception) {
                postStatus(tvRecvStatus, getString(R.string.transfer_fail, e.message ?: "未知错误"))
            } finally {
                running.set(false)
            }
        }
        recvThread?.start()
    }

    /** 先尝试 UDP 信标自动发现；若手动填了 IP 或发现超时则用手动 IP。返回发送端 IP 或 null。 */
    private fun discoverOrManual(code: String): String? {
        val manual = etIp.text.toString().trim()
        if (manual.isNotEmpty()) return manual

        val socket = DatagramSocket(BEACON_PORT)
        socket.soTimeout = 1000
        val buf = ByteArray(256)
        val deadline = System.currentTimeMillis() + DISCOVER_TIMEOUT_MS
        try {
            while (System.currentTimeMillis() < deadline && running.get()) {
                try {
                    val p = DatagramPacket(buf, buf.size)
                    socket.receive(p)
                    val msg = String(p.data, 0, p.length, StandardCharsets.UTF_8)
                    if (msg.startsWith(BEACON_MAGIC)) {
                        val parts = msg.removePrefix(BEACON_MAGIC).split("|")
                        if (parts.size >= 1 && parts[0] == code) {
                            return p.address.hostAddress
                        }
                    }
                } catch (_: SocketTimeoutException) {
                }
            }
        } finally {
            socket.close()
        }
        return null
    }

    /** 接收一帧：解析帧头 DADA1|type|name|length，按 length 读原始字节。 */
    private fun receivePayload(ip: String, code: String): Triple<String, ByteArray, String>? {
        val socket = Socket()
        socket.connect(InetSocketAddress(InetAddress.getByName(ip), TCP_PORT), 5000)
        socket.soTimeout = 30000
        try {
            socket.getOutputStream().write((code + "\n").toByteArray(StandardCharsets.UTF_8))
            socket.getOutputStream().flush()
            val input = socket.getInputStream()
            val reader = BufferedReaderWrapper(input)
            val first = reader.readLineStr() ?: return null
            if (!first.startsWith(FRAME_MAGIC)) {
                // 旧版纯文本协议：整段都是文本
                val body = first.toByteArray(StandardCharsets.UTF_8) + reader.readRemaining()
                return Triple("text", body, String(body, StandardCharsets.UTF_8))
            }
            val parts = first.removePrefix(FRAME_MAGIC).split("|", limit = 3)
            if (parts.size < 3) return null
            val type = parts[0]
            val name = parts[1]
            val length = parts[2].toIntOrNull() ?: return null
            val payload = reader.readExact(length) ?: return null

            val display = when (type) {
                "text" -> String(payload, StandardCharsets.UTF_8)
                else -> saveReceivedFile(type, name, payload)
            }
            return Triple(type, payload, display)
        } finally {
            try { socket.close() } catch (_: Exception) {}
        }
    }

    /** 保存接收到的图片/文件到公共目录（MediaStore），返回可展示的保存路径字符串。 */
    private fun saveReceivedFile(type: String, name: String, payload: ByteArray): String {
        val safeName = if (name.isBlank()) {
            "dada_" + System.currentTimeMillis() + if (type == "image") ".png" else ".bin"
        } else {
            name
        }
        val mime = if (type == "image") "image/*" else "application/octet-stream"
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                val collection = if (type == "image") {
                    MediaStore.Images.Media.EXTERNAL_CONTENT_URI
                } else {
                    MediaStore.Downloads.EXTERNAL_CONTENT_URI
                }
                val values = android.content.ContentValues().apply {
                    put(MediaStore.MediaColumns.DISPLAY_NAME, safeName)
                    put(MediaStore.MediaColumns.MIME_TYPE, mime)
                }
                val uri = contentResolver.insert(collection, values) ?: return safeName
                contentResolver.openOutputStream(uri)?.use { it.write(payload) } ?: return safeName
                val dir = if (type == "image") "相册" else "下载"
                return "$dir/$safeName"
            }
            // API < 29：写应用外部下载目录
            val dir = getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS)
                ?: getExternalFilesDir(null) ?: filesDir
            val f = java.io.File(dir, safeName)
            f.writeBytes(payload)
            return f.absolutePath
        } catch (_: Exception) {
            return safeName
        }
    }

    /** 读取 SAF 选中的文件：返回 (文件名, MIME, 字节)。 */
    private fun readUri(uri: Uri): Triple<String, String, ByteArray?> {
        val name = queryDisplayName(uri) ?: "file_${System.currentTimeMillis()}"
        val mime = contentResolver.getType(uri) ?: "application/octet-stream"
        val bytes = try {
            contentResolver.openInputStream(uri)?.use { readAll(it) }
        } catch (_: Exception) {
            null
        }
        return Triple(name, mime, bytes)
    }

    private fun queryDisplayName(uri: Uri): String? {
        return try {
            contentResolver.query(
                uri, arrayOf(MediaStore.MediaColumns.DISPLAY_NAME), null, null, null
            )?.use { c ->
                if (c.moveToFirst()) c.getString(0) else null
            }
        } catch (_: Exception) {
            null
        }
    }

    private fun readAll(input: InputStream): ByteArray {
        val out = ByteArrayOutputStream()
        val buf = ByteArray(64 * 1024)
        while (true) {
            val n = input.read(buf)
            if (n < 0) break
            out.write(buf, 0, n)
        }
        return out.toByteArray()
    }

    private fun copyToClipboard(text: String) {
        val cm = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        cm.setPrimaryClip(ClipData.newPlainText("dada_transfer", text))
    }

    private fun stopAll() {
        running.set(false)
        try { serverSocket?.close() } catch (_: Exception) {}
        try { beaconSocket?.close() } catch (_: Exception) {}
        serverSocket = null
        beaconSocket = null
        postStatus(tvSendStatus, "")
    }

    private fun getWifiIp(): String {
        return try {
            val wifi = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
            Formatter.formatIpAddress(wifi.connectionInfo.ipAddress)
        } catch (_: Exception) {
            "未知"
        }
    }
}

/**
 * 简易缓冲读包装：从 InputStream 按字节读一行（到 \n 为止，不含 \n），
 * 并能精确读 N 字节 / 读剩余全部。避免 BufferedReader 预读导致的二进制数据丢失。
 */
private class BufferedReaderWrapper(private val input: InputStream) {
    private val lineBuf = ByteArrayOutputStream()

    /** 读一行（UTF-8），文件尾返回 null（首行为空流时）。 */
    fun readLineStr(): String? {
        val line = readLineBytes() ?: return null
        return String(line, StandardCharsets.UTF_8)
    }

    private fun readLineBytes(): ByteArray? {
        lineBuf.reset()
        while (true) {
            val b = input.read()
            if (b < 0) {
                return if (lineBuf.size() == 0) null else lineBuf.toByteArray()
            }
            if (b == '\n'.code) {
                return lineBuf.toByteArray()
            }
            lineBuf.write(b)
        }
    }

    /** 精确读 length 字节；流提前结束返回 null。 */
    fun readExact(length: Int): ByteArray? {
        val buf = ByteArray(length)
        var off = 0
        while (off < length) {
            val n = input.read(buf, off, length - off)
            if (n < 0) return null
            off += n
        }
        return buf
    }

    /** 读剩余全部字节（用于旧版纯文本协议）。 */
    fun readRemaining(): ByteArray {
        val out = ByteArrayOutputStream()
        val buf = ByteArray(64 * 1024)
        while (true) {
            val n = input.read(buf)
            if (n < 0) break
            out.write(buf, 0, n)
        }
        return out.toByteArray()
    }
}
