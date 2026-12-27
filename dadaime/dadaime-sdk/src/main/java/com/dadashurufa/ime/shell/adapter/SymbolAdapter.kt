package com.dadashurufa.ime.shell.adapter

import android.content.Context
import android.util.TypedValue
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.TextView
import androidx.emoji2.widget.EmojiTextView
import androidx.recyclerview.widget.RecyclerView
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.data.theme.ThemeManager.activeTheme
import com.dadashurufa.ime.shell.prefs.behavior.SymbolMode
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton.Companion.instance

/**
 * 表情 / 符号固定 5 列网格的单元格适配器：
 * 符号去掉逐项的「半」角标（全/半角统一由面板底部切换按钮控制），整格可点，排列整齐。
 */
class SymbolAdapter(context: Context?, val viewType: SymbolMode, private val pagerIndex: Int, private val onClickSymbol: (String, Int) -> Unit) :
    RecyclerView.Adapter<SymbolAdapter.SymbolHolder>() {
    private val inflater: LayoutInflater
    var mDatas: List<String>? = null

    init {
        inflater = LayoutInflater.from(context)
    }

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): SymbolHolder {
        val v = inflater.inflate(R.layout.sdk_item_recyclerview_symbols_emoji, parent, false)
        val density = parent.resources.displayMetrics.density
        v.layoutParams = RecyclerView.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            (44 * density).toInt()
        )
        return SymbolHolder(v)
    }

    override fun onBindViewHolder(holder: SymbolHolder, position: Int) {
        val data = mDatas!![position]
        holder.textView.text = data
        holder.tVSdb.visibility = View.GONE
        holder.itemView.setOnClickListener {
            onClickSymbol(mDatas!![position], position)
        }
    }

    override fun getItemCount(): Int {
        return mDatas?.size ?: 0
    }

    inner class SymbolHolder(view: View) : RecyclerView.ViewHolder(view) {
        var textView: EmojiTextView = view.findViewById(R.id.gv_symbols_item)
        var tVSdb: TextView = view.findViewById(R.id.tv_sdb_symbols_item)
        init {
            textView.setTextColor(activeTheme.keyTextColor)
            if (viewType == SymbolMode.Emojicon) {
                textView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 22f)
            } else if (viewType == SymbolMode.Emoticon) {
                // 颜文字一行 4 个，字串较长，字号缩小避免被截断
                textView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
                textView.isSingleLine = true
                textView.ellipsize = android.text.TextUtils.TruncateAt.END
            } else {
                textView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 20f)
            }
            textView.setPadding(0, 0, 0, 0)
            textView.includeFontPadding = false
            tVSdb.setTextColor(activeTheme.keyTextColor)
            tVSdb.visibility = View.GONE
        }
    }
}