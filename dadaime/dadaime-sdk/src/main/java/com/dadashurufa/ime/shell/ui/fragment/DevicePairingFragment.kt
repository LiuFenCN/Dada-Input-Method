package com.dadashurufa.ime.shell.ui.fragment

import android.os.Bundle
import android.text.InputType
import android.view.View
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.Switch
import android.widget.TextView
import android.widget.Toast
import androidx.appcompat.app.AlertDialog
import androidx.fragment.app.Fragment
import androidx.fragment.app.activityViewModels
import com.dadashurufa.ime.ImeCore
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.ui.activity.SettingsViewModel
import org.json.JSONArray
import org.json.JSONObject

/**
 * 设备配对设置页：设备名 / 主设备 / 口令配对 / 已发现设备 / 已配对设备管理。
 * 蓝牙式配对流程：
 *   1. 双方点击「开始配对」进入配对模式（本机码显示在屏幕）；
 *   2. 已发现设备列表实时刷新；
 *   3. 点击某台设备 → 输入对方屏幕上显示的配对码 → 发起配对；
 *   4. 对端收到配对请求弹确认框，同意后双方都加入「已配对设备」。
 * 通过 ImeCore JNI 与共享 ime-core 的 SyncService 交互，配置持久化于各端 dadasync.json。
 */
class DevicePairingFragment : Fragment(R.layout.fragment_device_pairing) {

    private val viewModel: SettingsViewModel by activityViewModels()

    private lateinit var etDeviceName: EditText
    private lateinit var btnSaveName: Button
    private lateinit var swMaster: Switch
    private lateinit var tvMyPairCode: TextView
    private lateinit var btnRegenerate: Button
    private lateinit var btnPairToggle: Button
    private lateinit var llDiscovered: LinearLayout
    private lateinit var llPaired: LinearLayout
    private lateinit var tvStatus: TextView

    private var pollThread: Thread? = null
    private var lastPairedCount = 0
    private var lastPairingMode = false

    /// 已弹过确认框的配对请求 id（避免每 2 秒轮询重复弹窗）
    private val seenRequests = mutableSetOf<String>()
    /// 已提示过的配对结果时间戳（last_pair_result 取走一次后不再重复）
    private var lastResultAt = 0L

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        super.onViewCreated(view, savedInstanceState)
        viewModel.toolbarTitle.value = getString(R.string.device_pairing)

        etDeviceName = view.findViewById(R.id.et_device_name)
        btnSaveName = view.findViewById(R.id.btn_save_name)
        swMaster = view.findViewById(R.id.sw_master)
        tvMyPairCode = view.findViewById(R.id.tv_my_pair_code)
        btnRegenerate = view.findViewById(R.id.btn_regenerate)
        btnPairToggle = view.findViewById(R.id.btn_pair_toggle)
        llDiscovered = view.findViewById(R.id.ll_discovered)
        llPaired = view.findViewById(R.id.ll_paired)
        tvStatus = view.findViewById(R.id.tv_status)

        // 保存设备名
        btnSaveName.setOnClickListener {
            val name = etDeviceName.text.toString().trim()
            if (name.isEmpty()) {
                Toast.makeText(requireContext(), R.string.cross_device_name_empty, Toast.LENGTH_SHORT).show()
                return@setOnClickListener
            }
            if (ImeCore.setDeviceNameSafe(name)) {
                status(getString(R.string.cross_device_name_saved, name))
                Toast.makeText(requireContext(), R.string.cross_device_name_saved, Toast.LENGTH_SHORT).show()
            } else {
                Toast.makeText(requireContext(), R.string.cross_device_name_fail, Toast.LENGTH_SHORT).show()
            }
        }

        // 主设备开关
        swMaster.setOnCheckedChangeListener { _, checked ->
            ImeCore.setMasterSafe(checked)
            status(getString(R.string.cross_device_master_set, if (checked) "主设备" else "从设备"))
        }

        // 重新生成：本机配对码（同步刷新，无需等待轮询）
        btnRegenerate.setOnClickListener {
            val code = ImeCore.resetMyPairingCodeSafe()
            if (code.isNotEmpty()) {
                tvMyPairCode.text = code
                status(getString(R.string.pair_code_regenerated))
                Toast.makeText(requireContext(), R.string.pair_code_regenerated, Toast.LENGTH_SHORT).show()
            }
        }

        // 开始配对 / 退出配对：进入配对模式后，另一方点击本机并发起配对
        btnPairToggle.setOnClickListener {
            val pairing = ImeCore.getSyncStatusFullSafe()
            val inMode = runCatching {
                org.json.JSONObject(pairing).optBoolean("in_pairing_mode", false)
            }.getOrDefault(false)
            if (inMode) {
                ImeCore.exitPairingSafe()
                btnPairToggle.text = getString(R.string.pair_start)
                status(getString(R.string.pair_exited))
            } else {
                // 用当前展示的本机配对码进入配对模式
                val code = tvMyPairCode.text.toString().trim()
                if (code.length >= 4 && ImeCore.enterPairingSafe(code)) {
                    btnPairToggle.text = getString(R.string.pair_exit)
                    status(getString(R.string.pair_entered))
                }
            }
        }

        startPoller()
    }

    override fun onDestroyView() {
        super.onDestroyView()
        pollThread?.interrupt()
        pollThread = null
    }

    /** 每 2 秒轮询同步状态，刷新设备名/主设备/本机码/配对模式/已发现/已配对/待确认请求/配对结果。 */
    private fun startPoller() {
        pollThread = Thread {
            while (!Thread.currentThread().isInterrupted) {
                try {
                    Thread.sleep(2000)
                    val json = ImeCore.getSyncStatusFullSafe()
                    if (json.isBlank() || json == "{}") continue
                    requireActivity().runOnUiThread { render(json) }
                } catch (_: InterruptedException) {
                    break
                } catch (_: Exception) {
                    // 单次轮询失败不致命
                }
            }
        }.apply { isDaemon = true }
        pollThread?.start()
    }

    private fun render(json: String) {
        if (!isAdded) return
        val obj = JSONObject(json)
        etDeviceName.setText(obj.optString("device_name", ""))
        swMaster.isChecked = obj.optBoolean("is_master", false)
        val pairing = obj.optBoolean("in_pairing_mode", false)
        val port = obj.optInt("http_port", 15987)

        // 本机配对码 + 开始/退出配对按钮
        val code = obj.optString("my_pairing_code", "")
        if (code.isNotEmpty()) tvMyPairCode.text = code
        btnPairToggle.text = getString(if (pairing) R.string.pair_exit else R.string.pair_start)

        // 配对成功提示：配对模式由 true→false 且已配对数量增加时通知
        val pairedArr = obj.optJSONArray("paired")
        val pairedCount = pairedArr?.length() ?: 0
        if (lastPairingMode && !pairing && pairedCount > lastPairedCount) {
            Toast.makeText(requireContext(), R.string.pairing_success, Toast.LENGTH_SHORT).show()
            status(getString(R.string.pairing_success))
        }
        if (lastPairingMode && !pairing && pairedCount == lastPairedCount && pairedCount == 0) {
            status(getString(R.string.pairing_none_discovered))
        }
        lastPairingMode = pairing
        lastPairedCount = pairedCount

        // 主动发起配对的即时结果（pending/paired/rejected）
        ImeCore.takePairOutcomeSafe()?.let { outcome ->
            when (outcome) {
                "pending" -> Toast.makeText(requireContext(), R.string.pair_sent_pending, Toast.LENGTH_SHORT).show()
                "paired" -> Toast.makeText(requireContext(), R.string.pair_immediate_paired, Toast.LENGTH_SHORT).show()
                else -> Toast.makeText(requireContext(), R.string.pair_failed_rejected, Toast.LENGTH_SHORT).show()
            }
        }

        // 对方接受/拒绝的配对结果（发起方侧提示）
        obj.optJSONObject("last_pair_result")?.let { r ->
            val at = r.optLong("at", 0L)
            if (at > lastResultAt) {
                lastResultAt = at
                val name = r.optString("device_name", "")
                val accepted = r.optBoolean("accepted", false)
                val msg = if (accepted) getString(R.string.pair_peer_accepted, name)
                else getString(R.string.pair_peer_rejected, name)
                Toast.makeText(requireContext(), msg, Toast.LENGTH_LONG).show()
                status(msg)
            }
        }

        // 收到对端配对请求 → 弹确认框（蓝牙式）
        obj.optJSONArray("pending_requests")?.let { arr ->
            val currentIds = mutableSetOf<String>()
            for (i in 0 until arr.length()) {
                val pr = arr.getJSONObject(i)
                val rid = pr.optString("device_id", "")
                if (rid.isEmpty()) continue
                currentIds.add(rid)
                if (rid in seenRequests) continue
                seenRequests.add(rid)
                showPairRequestDialog(pr)
            }
            // 已消失的请求（超时/已处理/对端重发）从已弹记录清理，允许同一设备之后重新发起时再次弹窗
            seenRequests.retainAll(currentIds)
        }

        renderDevices(
            llDiscovered,
            obj.optJSONArray("devices"),
            pairedArr
        )
        renderPaired(pairedArr)

        val info = buildString {
            append(getString(R.string.cross_device_self_id)).append(obj.optString("device_id", "-"))
            append("  ").append(getString(R.string.cross_device_port)).append(port)
            if (pairing) append("  [").append(getString(R.string.cross_device_pairing_mode)).append("]")
        }
        status(info)
    }

    /** 弹出配对请求确认框：同意 → 加入已配对并回传 accepted=true；拒绝 → 仅回传 accepted=false。 */
    private fun showPairRequestDialog(pr: JSONObject) {
        val name = pr.optString("device_name", "Unknown")
        val deviceId = pr.optString("device_id", "")
        val reqCode = pr.optString("code", "")
        if (!isAdded) return
        var handled = false
        AlertDialog.Builder(requireContext())
            .setTitle(R.string.pair_request_title)
            .setMessage(getString(R.string.pair_request_message, name, reqCode))
            .setPositiveButton(R.string.pair_request_accept) { _, _ ->
                handled = true
                if (ImeCore.acceptPairRequestSafe(deviceId)) {
                    val msg = getString(R.string.pair_request_accepted, name)
                    Toast.makeText(requireContext(), msg, Toast.LENGTH_LONG).show()
                    status(msg)
                }
            }
            .setNegativeButton(R.string.pair_request_reject) { _, _ ->
                handled = true
                if (ImeCore.rejectPairRequestSafe(deviceId)) {
                    val msg = getString(R.string.pair_request_rejected, name)
                    Toast.makeText(requireContext(), msg, Toast.LENGTH_SHORT).show()
                    status(msg)
                }
            }
            .setOnDismissListener {
                // 用户直接点外部关闭视为拒绝（已点过接受/拒绝时不再重复回传）
                if (!handled && ImeCore.rejectPairRequestSafe(deviceId)) {
                    status(getString(R.string.pair_request_rejected, name))
                }
            }
            .show()
    }

    private fun renderDevices(
        container: LinearLayout,
        devices: JSONArray?,
        paired: JSONArray?
    ) {
        container.removeAllViews()
        val pairedIds = mutableSetOf<String>()
        paired?.let { arr ->
            for (i in 0 until arr.length()) {
                pairedIds.add(arr.getJSONObject(i).optString("device_id", ""))
            }
        }
        if (devices == null || devices.length() == 0) {
            container.addView(emptyText(getString(R.string.cross_device_none)))
            return
        }
        val seenIds = mutableSetOf<String>()  // 按 device_id 去重（mDNS 与信标可能重复报告）
        for (i in 0 until devices.length()) {
            val d = devices.getJSONObject(i)
            val id = d.optString("device_id", "")
            if (id in pairedIds) continue // 已配对的不再显示在「已发现」里
            if (id.isNotEmpty() && !seenIds.add(id)) continue
            val name = d.optString("device_name", "Unknown")
            val type = d.optString("device_type", "Other")
            val addr = d.optString("addr", "")
            val port = d.optInt("port", 15987)
            val row = rowView("$name（$type） $addr")
            // 点击设备 → 输入对方配对码 → 发起配对（蓝牙式）
            row.setOnClickListener {
                showPairWithDialog(name, addr, port)
            }
            container.addView(row)
        }
        if (container.childCount == 0) {
            container.addView(emptyText(getString(R.string.cross_device_none)))
        }
    }

    /** 弹出输入对方配对码的对话框，确认后发起配对。 */
    private fun showPairWithDialog(name: String, addr: String, port: Int) {
        if (!isAdded) return
        val input = EditText(requireContext()).apply {
            hint = getString(R.string.pair_enter_peer_code_hint)
            inputType = InputType.TYPE_CLASS_NUMBER
            setSingleLine(true)
        }
        AlertDialog.Builder(requireContext())
            .setTitle(getString(R.string.pair_enter_peer_code, name))
            .setView(input)
            .setPositiveButton(R.string.pair_send) { _, _ ->
                val code = input.text.toString().trim()
                if (code.length < 4) {
                    Toast.makeText(requireContext(), R.string.cross_device_code_short, Toast.LENGTH_SHORT).show()
                    return@setPositiveButton
                }
                if (ImeCore.pairWithSafe(addr, port, code)) {
                    status(getString(R.string.pair_sent_pending))
                } else {
                    Toast.makeText(requireContext(), R.string.cross_device_pair_fail, Toast.LENGTH_SHORT).show()
                }
            }
            .setNegativeButton(android.R.string.cancel, null)
            .show()
    }

    private fun renderPaired(paired: JSONArray?) {
        llPaired.removeAllViews()
        if (paired == null || paired.length() == 0) {
            llPaired.addView(emptyText(getString(R.string.cross_device_paired_none)))
            return
        }
        for (i in 0 until paired.length()) {
            val p = paired.getJSONObject(i)
            val id = p.optString("device_id", "")
            val name = p.optString("device_name", "Unknown")
            val type = p.optString("device_type", "Other")
            val isMaster = p.optBoolean("is_master", false)
            val row = rowView("$name（$type）${if (isMaster) " [主]" else ""}")
            // 移除按钮
            val remove = Button(requireContext())
            remove.text = getString(R.string.cross_device_remove)
            remove.setOnClickListener {
                AlertDialog.Builder(requireContext())
                    .setTitle(R.string.cross_device_remove)
                    .setMessage(getString(R.string.cross_device_remove_confirm, name))
                    .setPositiveButton(android.R.string.ok) { _, _ ->
                        if (ImeCore.removePairedSafe(id)) {
                            status(getString(R.string.cross_device_removed, name))
                            Toast.makeText(requireContext(), R.string.cross_device_removed, Toast.LENGTH_SHORT).show()
                        }
                    }
                    .setNegativeButton(android.R.string.cancel, null)
                    .show()
            }
            val wrap = LinearLayout(requireContext()).apply {
                orientation = LinearLayout.HORIZONTAL
                addView(row, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
                addView(remove, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT))
            }
            llPaired.addView(wrap)
        }
    }

    private fun rowView(text: String): TextView = TextView(requireContext()).apply {
        this.text = text
        textSize = 14f
        setPadding(0, 6.dp, 0, 6.dp)
    }

    private fun emptyText(text: String): TextView = TextView(requireContext()).apply {
        this.text = text
        textSize = 13f
        setTextColor(0xFF888888.toInt())
        setPadding(0, 6.dp, 0, 6.dp)
    }

    private val Int.dp: Int
        get() = (this * resources.displayMetrics.density).toInt()

    private fun status(msg: String) {
        if (isAdded) tvStatus.text = msg
    }
}
