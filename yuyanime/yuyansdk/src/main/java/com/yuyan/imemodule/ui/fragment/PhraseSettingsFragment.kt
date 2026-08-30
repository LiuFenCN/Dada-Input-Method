package com.yuyan.imemodule.ui.fragment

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
import com.yuyan.imemodule.R
import com.yuyan.imemodule.ui.activity.SettingsViewModel
import com.yuyan.inputmethod.PhraseStore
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
        val etKeyword = EditText(ctx).apply {
            setText(keyword)
            hint = getString(R.string.phrase_keyword_hint)
        }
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
        var items: List<com.yuyan.inputmethod.Phrase> = emptyList()

        override fun getItemCount(): Int = items.size

        override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): VH {
            val v = LayoutInflater.from(parent.context)
                .inflate(R.layout.item_phrase, parent, false)
            return VH(v)
        }

        override fun onBindViewHolder(holder: VH, position: Int) {
            val p = items[position]
            holder.text.text = p.text
            holder.keyword.text = "缩写：${p.keyword}"
            holder.itemView.setOnClickListener { showEditDialog(position, p.text, p.keyword) }
        }

        inner class VH(v: View) : RecyclerView.ViewHolder(v) {
            val text: TextView = v.findViewById(R.id.item_text)
            val keyword: TextView = v.findViewById(R.id.item_keyword)
        }
    }
}
