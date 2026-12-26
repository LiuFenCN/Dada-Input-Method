package com.dadashurufa.ime.shell.ui.fragment

import android.graphics.Color
import android.net.Uri
import android.os.Bundle
import android.text.Editable
import android.text.TextWatcher
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AlertDialog
import androidx.fragment.app.Fragment
import androidx.fragment.app.activityViewModels
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.dadashurufa.ime.DecoderNative
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.ui.activity.SettingsViewModel
import org.json.JSONArray
import java.io.File

/**
 * E0 词库管理，**结构对齐 PC 端**（`ime-settings/frontend/src/pages/UserDictPage.tsx`）。
 *
 * PC 端是两层视图，这里照搬：
 *
 * ```text
 *   视图一「词库列表」  自学习(个人) / 常用(自研) / 生僻字(自研) / 可选分类(成语·地名·人名·网络·诗词·专业)
 *                      每项显示「标签 名称 / 说明 · N 条词条」
 *      └─ 点「管理我的词条」 ──▶
 *   视图二「词条浏览」  自学习词条：类型筛选 / 搜索 / 逐条删除 / 清空
 * ```
 *
 * 为什么要有视图一：以前这个页面只有导出/导入/重置三个按钮，用户**既不知道输入法
 * 到底装了几个词库、各多少条**，也看不到自己学到了什么。PC 端把"词库"和"词条"分成
 * 两层正是为了避免把几十万条内置词库和几万条个人词一起糊在一屏里。
 *
 * 内置词库（常用/生僻/可选）标「只读」—— 与 PC 端一致：静态库不提供词条管理，
 * 否则一次加载数十万行会把设置页卡死。
 */
class UserDictSettingsFragment : Fragment(R.layout.fragment_user_dict_settings) {

    /** 个人词库的一条记录。`mode` 与 Rust `UserDictEntry::mode` 一致。 */
    private data class Entry(val mode: Int, val key: String, val word: String, val count: Long)

    /** 词库列表的一项（对应 PC 端 `DictItem`）。 */
    private data class DictSource(
        val id: String,
        val name: String,
        val tag: String,
        val desc: String,
        val count: Int,
        val present: Boolean,
        /** 自学习词库：可以进「词条浏览」 */
        val manageable: Boolean,
    )

    private companion object {
        const val ALL = -1
        const val PINYIN = 0
        const val T9 = 1
        const val ASSOC = 2
        const val ENGLISH = 3
    }

    private val viewModel: SettingsViewModel by activityViewModels()

    private var all: List<Entry> = emptyList()
    private var shown: List<Entry> = emptyList()
    private var sources: List<DictSource> = emptyList()
    private var filterMode: Int = ALL
    private var query: String = ""
    private var loading = false

    private lateinit var entryAdapter: RowAdapter
    private lateinit var dictAdapter: DictSourceAdapter
    private lateinit var viewList: View
    private lateinit var viewEntries: View

    private val userDictFile: File
        get() = File(requireContext().filesDir, "user_dict.txt")

    /** 解码器词库目录（`Launcher` 从 assets 拷到这里）。 */
    private val dictDir: String
        get() = requireContext().getExternalFilesDir("decoder")?.absolutePath
            ?: (requireContext().filesDir.absolutePath + "/decoder")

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
        val added = runCatching { DecoderNative.importRimeDictSafe(tmp.absolutePath) }.getOrElse { -1 }
        DecoderNative.saveUserDictSafe()
        if (added >= 0) {
            val msg = getString(R.string.user_dict_imported, added)
            status(msg)
            Toast.makeText(requireContext(), msg, Toast.LENGTH_LONG).show()
            reloadEntries()
        } else {
            Toast.makeText(requireContext(), R.string.user_dict_import_fail, Toast.LENGTH_SHORT).show()
        }
    }

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        super.onViewCreated(view, savedInstanceState)
        viewModel.toolbarTitle.value = getString(R.string.user_dict_manager)

        viewList = view.findViewById(R.id.view_list)
        viewEntries = view.findViewById(R.id.view_entries)

        // ---- 视图一：词库列表 ----
        dictAdapter = DictSourceAdapter()
        view.findViewById<RecyclerView>(R.id.recycler_dicts).apply {
            layoutManager = LinearLayoutManager(requireContext())
            adapter = dictAdapter
        }
        view.findViewById<Button>(R.id.btn_refresh_counts).setOnClickListener { reloadSources() }
        view.findViewById<Button>(R.id.btn_open_learned).setOnClickListener { switchView(true) }

        // ---- 视图二：词条浏览 ----
        entryAdapter = RowAdapter()
        view.findViewById<RecyclerView>(R.id.recycler).apply {
            layoutManager = LinearLayoutManager(requireContext())
            adapter = entryAdapter
        }
        buildFilterBar(view.findViewById(R.id.filter_bar))
        view.findViewById<EditText>(R.id.et_search).addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) = Unit
            override fun onTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) = Unit
            override fun afterTextChanged(s: Editable?) {
                query = s?.toString()?.trim().orEmpty()
                applyFilter()
            }
        })
        view.findViewById<Button>(R.id.btn_back).setOnClickListener { switchView(false) }
        view.findViewById<Button>(R.id.btn_clear_learned).setOnClickListener { confirmReset() }

        // ---- 两个视图共用的导出/导入/重置 ----
        view.findViewById<Button>(R.id.btn_export).setOnClickListener {
            exportLauncher.launch("user_dict.txt")
        }
        view.findViewById<Button>(R.id.btn_import).setOnClickListener {
            importLauncher.launch(arrayOf("text/plain", "*/*"))
        }
        view.findViewById<Button>(R.id.btn_reset).setOnClickListener { confirmReset() }

        switchView(false)
        reloadSources()
    }

    /** 切换「词库列表」/「词条浏览」。进词条视图时按需拉一次个人词库。 */
    private fun switchView(toEntries: Boolean) {
        viewList.visibility = if (toEntries) View.GONE else View.VISIBLE
        viewEntries.visibility = if (toEntries) View.VISIBLE else View.GONE
        if (toEntries) {
            view?.findViewById<TextView>(R.id.tv_entries_title)?.text =
                getString(R.string.user_dict_entries_title, all.size)
            reloadEntries()
        }
    }

    /**
     * 刷新词库列表：条目数来自 `dictFileCounts`（数文件行数，不加载词库），
     * 个人词库条数来自 `userDictSnapshot`。
     */
    private fun reloadSources() {
        view?.findViewById<TextView>(R.id.tv_dicts_summary)?.setText(R.string.user_dict_loading)
        Thread({
            val countsJson = DecoderNative.dictFileCountsSafe(dictDir)
            val learned = runCatching {
                JSONArray(DecoderNative.userDictSnapshotSafe()).length()
            }.getOrDefault(0)
            val list = buildSources(countsJson, learned)
            activity?.runOnUiThread {
                if (!isAdded) return@runOnUiThread
                sources = list
                dictAdapter.notifyDataSetChanged()
                val totalDicts = list.size
                val totalEntries = list.sumOf { it.count }
                view?.findViewById<TextView>(R.id.tv_dicts_summary)?.text =
                    getString(R.string.user_dict_dicts_summary, totalDicts, totalEntries)
            }
        }, "user-dict-counts").start()
    }

    private fun buildSources(countsJson: String, learnedCount: Int): List<DictSource> {
        val out = ArrayList<DictSource>()
        // 个人词库排最前（对应 PC 端 buildItems 里 key="" 的「自学习词库」）
        out.add(
            DictSource(
                id = "",
                name = getString(R.string.user_dict_source_learned),
                tag = getString(R.string.user_dict_tag_learned),
                desc = getString(R.string.user_dict_source_learned_desc),
                count = learnedCount,
                present = true,
                manageable = true,
            )
        )
        runCatching {
            val arr = JSONArray(countsJson)
            for (i in 0 until arr.length()) {
                val o = arr.optJSONObject(i) ?: continue
                val present = o.optBoolean("present", true)
                val rare = o.optBoolean("rare", false)
                val desc = if (!present) getString(R.string.user_dict_no_file)
                else if (rare) getString(R.string.user_dict_readonly_tag) + " · 生僻字（扩展静态词库）"
                else getString(R.string.user_dict_readonly_tag) + " · 静态词库"
                out.add(
                    DictSource(
                        id = o.optString("id"),
                        name = o.optString("name"),
                        tag = getString(R.string.user_dict_tag_builtin),
                        desc = desc,
                        count = o.optInt("count", 0),
                        present = present,
                        manageable = false,
                    )
                )
            }
        }
        return out
    }

    /** 筛选条：全部 / 全拼 / 九键 / 联想 / 英文。选中项高亮。 */
    private fun buildFilterBar(bar: LinearLayout) {
        val items = listOf(
            ALL to R.string.user_dict_filter_all,
            PINYIN to R.string.user_dict_filter_pinyin,
            T9 to R.string.user_dict_filter_t9,
            ASSOC to R.string.user_dict_filter_assoc,
            ENGLISH to R.string.user_dict_filter_english,
        )
        bar.removeAllViews()
        val btns = mutableListOf<Button>()
        for ((mode, label) in items) {
            val b = Button(requireContext())
            b.text = getString(label)
            b.minWidth = 0
            b.setPadding(28, 0, 28, 0)
            b.setOnClickListener {
                filterMode = mode
                for (x in btns) x.setTextColor(if (x === b) Color.parseColor("#276BB0") else Color.DKGRAY)
                applyFilter()
            }
            bar.addView(b)
            btns.add(b)
        }
        btns.getOrNull(0)?.setTextColor(Color.parseColor("#276BB0"))
    }

    /** 从 native 拉个人词库全量快照并在后台解析（两万条，主线程解析会卡）。 */
    private fun reloadEntries() {
        if (loading) return
        loading = true
        Thread({
            val json = DecoderNative.userDictSnapshotSafe()
            val list = parseSnapshot(json)
            activity?.runOnUiThread {
                loading = false
                if (!isAdded) return@runOnUiThread
                all = list
                view?.findViewById<TextView>(R.id.tv_entries_title)?.text =
                    getString(R.string.user_dict_entries_title, all.size)
                applyFilter()
            }
        }, "user-dict-load").start()
    }

    private fun parseSnapshot(json: String): List<Entry> = runCatching {
        val arr = JSONArray(json)
        val out = ArrayList<Entry>(arr.length())
        for (i in 0 until arr.length()) {
            val o = arr.optJSONObject(i) ?: continue
            val word = o.optString("word")
            if (word.isEmpty()) continue
            out.add(
                Entry(
                    mode = o.optInt("mode", 0),
                    key = o.optString("key"),
                    word = word,
                    count = o.optLong("count", 1L),
                )
            )
        }
        // 次数高的在前（用户最可能想核对/纠错的往往是自己常选错的那些）
        out.sortByDescending { it.count }
        out
    }.getOrDefault(emptyList())

    private fun applyFilter() {
        val q = query
        shown = all.filter { e ->
            (filterMode == ALL || e.mode == filterMode) &&
                (q.isEmpty() || e.word.contains(q, true) || e.key.contains(q, true))
        }
        entryAdapter.notifyDataSetChanged()
        updateStats()
    }

    private fun updateStats() {
        val v = view ?: return
        val p = all.count { it.mode == PINYIN }
        val t = all.count { it.mode == T9 }
        val a = all.count { it.mode == ASSOC }
        val e = all.count { it.mode == ENGLISH }
        v.findViewById<TextView>(R.id.tv_list_info).text =
            if (all.isEmpty()) getString(R.string.user_dict_stats_empty)
            else getString(R.string.user_dict_stats, all.size, p, t, a, e) +
                if (shown.size != all.size) "  ·  " + getString(R.string.user_dict_shown, shown.size) else ""
    }

    private fun confirmReset() {
        AlertDialog.Builder(requireContext())
            .setTitle(R.string.user_dict_reset)
            .setMessage(R.string.user_dict_reset_confirm)
            .setPositiveButton(android.R.string.ok) { _, _ ->
                DecoderNative.resetUserDictSafe()
                DecoderNative.saveUserDictSafe()
                val msg = getString(R.string.user_dict_reset_done)
                status(msg)
                Toast.makeText(requireContext(), msg, Toast.LENGTH_SHORT).show()
                all = emptyList()
                applyFilter()
                reloadSources()
            }
            .setNegativeButton(android.R.string.cancel, null)
            .show()
    }

    private fun confirmDelete(entry: Entry) {
        AlertDialog.Builder(requireContext())
            .setTitle(R.string.user_dict_delete)
            .setMessage(getString(R.string.user_dict_delete_confirm, entry.word))
            .setPositiveButton(android.R.string.ok) { _, _ -> doDelete(entry) }
            .setNegativeButton(android.R.string.cancel, null)
            .show()
    }

    /** 删除单条：Rust 侧要重建工作词典（约 0.7s），所以放后台并给出提示。 */
    private fun doDelete(entry: Entry) {
        status(getString(R.string.user_dict_loading))
        Thread({
            val ok = DecoderNative.removeUserDictEntrySafe(entry.mode, entry.key, entry.word)
            activity?.runOnUiThread {
                if (!isAdded) return@runOnUiThread
                val msg = if (ok) getString(R.string.user_dict_deleted, entry.word)
                else getString(R.string.user_dict_delete_fail)
                status(msg)
                Toast.makeText(requireContext(), msg, Toast.LENGTH_SHORT).show()
                if (ok) {
                    all = all.filterNot {
                        it.mode == entry.mode && it.key == entry.key && it.word == entry.word
                    }
                    view?.findViewById<TextView>(R.id.tv_entries_title)?.text =
                        getString(R.string.user_dict_entries_title, all.size)
                    applyFilter()
                }
            }
        }, "user-dict-delete").start()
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

    private fun modeLabel(mode: Int): String = getString(
        when (mode) {
            T9 -> R.string.user_dict_filter_t9
            ASSOC -> R.string.user_dict_filter_assoc
            ENGLISH -> R.string.user_dict_filter_english
            else -> R.string.user_dict_filter_pinyin
        }
    )

    // ============ 视图一：词库列表 ============

    private inner class DictSourceAdapter : RecyclerView.Adapter<DictSourceAdapter.VH>() {

        inner class VH(v: View) : RecyclerView.ViewHolder(v) {
            val tag: TextView = v.findViewById(R.id.tv_tag)
            val name: TextView = v.findViewById(R.id.tv_name)
            val meta: TextView = v.findViewById(R.id.tv_meta)
            val action: Button = v.findViewById(R.id.btn_action)
        }

        override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): VH =
            VH(LayoutInflater.from(parent.context).inflate(R.layout.item_dict_source, parent, false))

        override fun getItemCount(): Int = sources.size

        override fun onBindViewHolder(holder: VH, position: Int) {
            val s = sources[position]
            holder.tag.text = s.tag
            holder.name.text = s.name
            holder.meta.text =
                if (s.present) getString(R.string.user_dict_entries_count, s.desc, s.count)
                else s.desc
            if (s.manageable) {
                holder.action.visibility = View.VISIBLE
                holder.action.text = getString(R.string.user_dict_manage_entries)
                holder.action.setOnClickListener { switchView(true) }
            } else {
                // 内置词库只读（与 PC 端一致：静态库不提供词条管理，避免加载数十万行卡顿）
                holder.action.visibility = View.GONE
            }
        }
    }

    // ============ 视图二：词条浏览 ============

    private inner class RowAdapter : RecyclerView.Adapter<RowAdapter.VH>() {

        inner class VH(v: View) : RecyclerView.ViewHolder(v) {
            val word: TextView = v.findViewById(R.id.tv_word)
            val meta: TextView = v.findViewById(R.id.tv_meta)
            val del: Button = v.findViewById(R.id.btn_delete)
        }

        override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): VH =
            VH(LayoutInflater.from(parent.context).inflate(R.layout.item_user_dict, parent, false))

        override fun getItemCount(): Int = shown.size

        override fun onBindViewHolder(holder: VH, position: Int) {
            val e = shown[position]
            holder.word.text = e.word
            // 关联度模式的 key/word 是「前字→后字」，编码列画成箭头更好读
            holder.meta.text = if (e.mode == ASSOC) {
                "${e.key} → ${e.word} · ${modeLabel(e.mode)} · ${e.count} 次"
            } else {
                "${e.key} · ${modeLabel(e.mode)} · ${e.count} 次"
            }
            holder.del.setOnClickListener { confirmDelete(e) }
        }
    }
}
