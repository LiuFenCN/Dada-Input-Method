package com.dadashurufa.ime.shell.ui.fragment

import android.net.Uri
import android.os.Bundle
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import android.widget.EditText
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AlertDialog
import androidx.fragment.app.Fragment
import androidx.fragment.app.activityViewModels
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.ui.activity.SettingsViewModel
import com.dadashurufa.ime.engine.PhraseStore
import java.io.File

class PhraseSettingsFragment : Fragment(R.layout.fragment_phrase_settings) {

    private val viewModel: SettingsViewModel by activityViewModels()

    private lateinit var recycler: RecyclerView
    private val adapter = PhraseAdapter()

    private val exportLauncher = registerForActivityResult(
        ActivityResultContracts.CreateDocument("application/json")
    ) { uri: Uri? ->
        if (uri == null) return@registerForActivityResult
        val ctx = requireContext()
        val tmp = File(ctx.cacheDir, "phrases_export.json")
        if (PhraseStore.exportTo(tmp) && writeUri(uri, tmp)) {
            Toast.makeText(ctx, getString(R.string.phrase_exported, uri.toString()), Toast.LENGTH_LONG).show()
        } else {
            Toast.makeText(ctx, "导出失败", Toast.LENGTH_SHORT).show()
        }
    }

    private val importLauncher = registerForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri: Uri? ->
        if (uri == null) return@registerForActivityResult
        val ctx = requireContext()
        val tmp = File(ctx.cacheDir, "phrases_import.json")
        if (readUri(uri, tmp)) {
            val added = PhraseStore.importFrom(tmp)
            if (added >= 0) {
                Toast.makeText(ctx, getString(R.string.phrase_imported, added), Toast.LENGTH_SHORT).show()
                refresh()
            } else {
                Toast.makeText(ctx, "导入失败", Toast.LENGTH_SHORT).show()
            }
        } else {
            Toast.makeText(ctx, "导入失败", Toast.LENGTH_SHORT).show()
        }
    }

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        super.onViewCreated(view, savedInstanceState)
        viewModel.toolbarTitle.value = getString(R.string.phrase)

        recycler = view.findViewById(R.id.phrase_recycler)
        recycler.layoutManager = LinearLayoutManager(requireContext())
        recycler.adapter = adapter

        view.findViewById<Button>(R.id.btn_add).setOnClickListener {
            showEditDialog(-1, "", "")
        }
        view.findViewById<Button>(R.id.btn_export).setOnClickListener {
            exportLauncher.launch("phrases.json")
        }
        view.findViewById<Button>(R.id.btn_import).setOnClickListener {
            importLauncher.launch(arrayOf("application/json", "*/*"))
        }
        refresh()
    }

    private fun refresh() {
        adapter.items = PhraseStore.all()
        adapter.notifyDataSetChanged()
    }

    private fun showEditDialog(index: Int, text: String, keyword: String) {
        val ctx = requireContext()
        val etText = EditText(ctx).apply {
            setText(text)
            hint = getString(R.string.phrase_content_hint)
        }
        // 【常用语=联想】匹配语义：内容上屏后，若它是某条常用语**触发词的一部分**、
        // 或正好是某条常用语内容的开头，完整内容就会出现在候选栏里供你点选补完。
        // 所以触发词既可以填拼音首字母（自动生成的），也可以直接填一个好记的中文词
        // （如「地址」「地址:北京市朝阳区…」—— 打完「地址」上屏即可接整段）。
        val etKeyword = EditText(ctx).apply {
            setText(keyword)
            hint = getString(R.string.phrase_keyword_hint)
        }
        // 【常用语·自动填快捷码】输入/修改内容时自动生成首字母简拼，免去手敲快捷键。
        // 用自研 Rust 拼音核（`DecoderNative.pinyinHead`，替代原 pinyin4j/GPL-2）：
        // "我的电话" -> "wddh"。用户一旦手动改过快捷码就不再覆盖（`autoCode` 记录
        // 最近一次自动填的值，当前值与它不同即视为用户改过）。
        var autoCode = keyword
        etText.addTextChangedListener(object : android.text.TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
            override fun onTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
            override fun afterTextChanged(s: android.text.Editable) {
                if (etKeyword.text.toString() != autoCode) return  // 用户已自定义，不覆盖
                val code = com.dadashurufa.ime.DecoderNative.pinyinHeadSafe(s.toString(), 4)
                if (code.isEmpty()) return
                autoCode = code
                etKeyword.setText(code)
                etKeyword.setSelection(code.length)
            }
        })
        val container = android.widget.LinearLayout(ctx).apply {
            orientation = android.widget.LinearLayout.VERTICAL
            setPadding(40, 24, 40, 8)
            addView(etText)
            addView(etKeyword)
        }
        val builder = AlertDialog.Builder(ctx)
            .setTitle(if (index >= 0) R.string.phrase_title_edit else R.string.phrase_title_add)
            .setView(container)
            .setPositiveButton(android.R.string.ok) { _, _ ->
                val t = etText.text.toString().trim()
                val k = etKeyword.text.toString().trim()
                if (t.isEmpty() || k.isEmpty()) {
                    Toast.makeText(ctx, R.string.phrase_need_both, Toast.LENGTH_SHORT).show()
                    return@setPositiveButton
                }
                if (index >= 0) PhraseStore.update(index, t, k) else PhraseStore.add(t, k)
                refresh()
            }
            .setNegativeButton(android.R.string.cancel, null)
        if (index >= 0) {
            builder.setNeutralButton(R.string.phrase_delete) { _, _ ->
                PhraseStore.removeAt(index)
                refresh()
            }
        }
        builder.show()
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

    private inner class PhraseAdapter : RecyclerView.Adapter<PhraseAdapter.VH>() {
        var items: List<com.dadashurufa.ime.engine.Phrase> = emptyList()

        override fun getItemCount(): Int = items.size

        override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): VH {
            val v = LayoutInflater.from(parent.context)
                .inflate(R.layout.item_phrase, parent, false)
            return VH(v)
        }

        override fun onBindViewHolder(holder: VH, position: Int) {
            val p = items[position]
            holder.text.text = p.text
            holder.keyword.text = "触发：${p.keyword}"
            holder.itemView.setOnClickListener { showEditDialog(position, p.text, p.keyword) }
        }

        inner class VH(v: View) : RecyclerView.ViewHolder(v) {
            val text: TextView = v.findViewById(R.id.item_text)
            val keyword: TextView = v.findViewById(R.id.item_keyword)
        }
    }
}
