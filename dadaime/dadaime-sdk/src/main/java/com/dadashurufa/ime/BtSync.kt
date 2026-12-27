package com.dadashurufa.ime

import android.Manifest
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothSocket
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import java.io.InputStream
import java.io.OutputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap

/**
 * 蓝牙 RFCOMM 同步隧道（Android 侧）。
 *
 * 用系统蓝牙把“本机 TCP <-> 对端 RFCOMM <-> 对端本机 15987 同步 HTTP”打通，
 * 现有配对/剪贴板/词库同步 HTTP 协议无需改动即可在无局域网（热点、邻近）时工作。
 * 前提：两端先在系统蓝牙设置里完成系统级配对（Android 与 Windows / Android 互配）。
 */
object BtSync {
    private const val UUID_STR = "d1a4e5f0-6b2c-4e3d-9a1f-0dada1e50001"
    private val SERVICE_UUID: UUID = UUID.fromString(UUID_STR)
    private const val LOCAL_SYNC_PORT = 15987

    private val proxyPorts = ConcurrentHashMap<String, Int>()
    private val proxyServers = ConcurrentHashMap<String, ServerSocket>()

    @Volatile
    private var serverStarted = false

    @Volatile
    private var startedContext: Context? = null

    data class BondedDevice(val name: String, val mac: String)

    private fun adapter(ctx: Context): BluetoothAdapter? =
        runCatching {
            (ctx.applicationContext.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager)?.adapter
        }.getOrNull()

    fun hasPermission(ctx: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return true
        return ctx.checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT) == PackageManager.PERMISSION_GRANTED
    }

    /** 由设置页/启动器调用：申请权限后启动 RFCOMM 服务 + 为已系统配对设备准备本地隧道端口。 */
    @Synchronized
    fun start(ctx: Context) {
        if (!hasPermission(ctx)) return
        val app = ctx.applicationContext
        startedContext = app
        val ad = adapter(app) ?: return
        if (!ad.isEnabled) return
        runCatching { ad.address?.let { ImeCore.setBtLocalAddr(it.uppercase()) } }
        if (!serverStarted) {
            serverStarted = true
            Thread({ acceptLoop(app) }, "DadaBtAccept").apply { isDaemon = true }.start()
        }
        // 预先把已配对设备的本地隧道端口登记进 Rust（重启后 Persistent 配对里的 bt:MAC 才能直接连通）
        runCatching {
            ad.bondedDevices.forEach { d ->
                runCatching { ensureTunnel(app, d.address) }
            }
        }
    }

    fun bondedDevices(ctx: Context): List<BondedDevice> {
        if (!hasPermission(ctx)) return emptyList()
        val ad = adapter(ctx) ?: return emptyList()
        if (!ad.isEnabled) return emptyList()
        return runCatching {
            ad.bondedDevices.mapNotNull { d ->
                val mac = d.address ?: return@mapNotNull null
                val name = runCatching { d.name }.getOrNull()?.takeIf { it.isNotBlank() } ?: mac
                BondedDevice(name, mac)
            }
        }.getOrDefault(emptyList())
    }

    fun isBtAddr(addr: String): Boolean = addr.startsWith("bt:")

    fun macFromAddr(addr: String): String =
        addr.removePrefix("bt:").uppercase().trim()

    /** 为指定 MAC 建立（或复用）本地 TCP 监听端口；返回端口，失败返回 null。 */
    @Synchronized
    fun ensureTunnel(ctx: Context, mac: String): Int? {
        val norm = mac.uppercase().trim()
        proxyPorts[norm]?.let { return it }
        if (!hasPermission(ctx)) return null
        val app = ctx.applicationContext
        val ad = adapter(app) ?: return null
        if (!ad.isEnabled) return null
        val server = runCatching {
            ServerSocket(0, 16, InetAddress.getByName("127.0.0.1"))
        }.getOrNull() ?: return null
        val port = server.localPort
        proxyPorts[norm] = port
        proxyServers[norm] = server
        ImeCore.registerBtTunnel(norm, port)
        Thread({ proxyAcceptLoop(app, ad, norm, server) }, "DadaBtProxy-$norm").apply { isDaemon = true }.start()
        return port
    }

    private fun proxyAcceptLoop(ctx: Context, ad: BluetoothAdapter, mac: String, server: ServerSocket) {
        while (!server.isClosed) {
            val local = try {
                server.accept()
            } catch (_: Throwable) {
                break
            }
            Thread({
                val bt = try {
                    val dev = ad.getRemoteDevice(mac)
                    val s = dev.createRfcommSocketToServiceRecord(SERVICE_UUID)
                    runCatching { ad.cancelDiscovery() }
                    s.connect()
                    s
                } catch (_: Throwable) {
                    null
                }
                if (bt == null) {
                    runCatching { local.close() }
                    return@Thread
                }
                pipe(local, bt)
            }, "DadaBtProxyConn").apply { isDaemon = true }.start()
        }
    }

    private fun acceptLoop(ctx: Context) {
        val ad = adapter(ctx) ?: return
        var server: android.bluetooth.BluetoothServerSocket? = null
        while (true) {
            if (!ad.isEnabled) {
                runCatching { server?.close() }
                server = null
                Thread.sleep(1500)
                continue
            }
            if (server == null) {
                server = runCatching {
                    ad.listenUsingRfcommWithServiceRecord("DadaIME Sync", SERVICE_UUID)
                }.getOrNull()
                if (server == null) {
                    Thread.sleep(1000)
                    continue
                }
            }
            val bt = try {
                server.accept()
            } catch (_: Throwable) {
                runCatching { server.close() }
                server = null
                Thread.sleep(500)
                continue
            }
            val remoteMac = runCatching { bt.remoteDevice.address }.getOrNull()
            if (!remoteMac.isNullOrBlank()) {
                // Rust HTTP /sync/pair、/sync/pair_response 取走来源 MAC 作为对端蓝牙地址
                runCatching { ImeCore.pushBtIncomingPeer(remoteMac) }
            }
            Thread({
                val http = try {
                    Socket("127.0.0.1", LOCAL_SYNC_PORT)
                } catch (_: Throwable) {
                    null
                }
                if (http == null) {
                    runCatching { bt.close() }
                    return@Thread
                }
                pipe(bt, http)
            }, "DadaBtInbound").apply { isDaemon = true }.start()
        }
    }

    private fun pipe(a: java.io.Closeable, b: java.io.Closeable) {
        val inA: InputStream? = when (a) {
            is BluetoothSocket -> runCatching { a.inputStream }.getOrNull()
            is Socket -> runCatching { a.getInputStream() }.getOrNull()
            else -> null
        }
        val outA: OutputStream? = when (a) {
            is BluetoothSocket -> runCatching { a.outputStream }.getOrNull()
            is Socket -> runCatching { a.getOutputStream() }.getOrNull()
            else -> null
        }
        val inB: InputStream? = when (b) {
            is BluetoothSocket -> runCatching { b.inputStream }.getOrNull()
            is Socket -> runCatching { b.getInputStream() }.getOrNull()
            else -> null
        }
        val outB: OutputStream? = when (b) {
            is BluetoothSocket -> runCatching { b.outputStream }.getOrNull()
            is Socket -> runCatching { b.getOutputStream() }.getOrNull()
            else -> null
        }
        if (inA == null || outA == null || inB == null || outB == null) {
            runCatching { a.close() }
            runCatching { b.close() }
            return
        }
        val t = Thread({
            runCatching { pump(inA, outB) }
            runCatching { b.close() }
        }, "DadaBtPipeIn").apply { isDaemon = true }
        t.start()
        runCatching { pump(inB, outA) }
        runCatching { a.close() }
        runCatching { b.close() }
    }

    private fun pump(input: InputStream, output: OutputStream) {
        val buf = ByteArray(8192)
        while (true) {
            val n = try {
                input.read(buf)
            } catch (_: Throwable) {
                -1
            }
            if (n <= 0) break
            try {
                output.write(buf, 0, n)
                output.flush()
            } catch (_: Throwable) {
                break
            }
        }
    }
}