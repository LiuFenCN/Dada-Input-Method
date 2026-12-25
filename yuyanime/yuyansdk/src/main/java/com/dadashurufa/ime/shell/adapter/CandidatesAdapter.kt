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
import com.dadashurufa.ime.shell.callback.OnRecyclerItemClickListener
import com.dadashurufa.ime.shell.data.theme.ThemeManager.activeTheme
import com.dadashurufa.ime.shell.service.DecodingInfo
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton.Companion.instance

/**
 * 候选词界面适配器
 */
class CandidatesAdapter(context: Context?) :
    RecyclerView.Adapter<CandidatesAdapter.SymbolHolder>() {
    private val inflater: LayoutInflater = LayoutInflater.from(context)
    private val textColor: Int = activeTheme.keyTextColor
    private var mOnItemClickListener: OnRecyclerItemClickListener? = null
    fun setOnItemClickLitener(mOnItemClickLitener: OnRecyclerItemClickListener?) {
        mOnItemClickListener = mOnItemClickLitener
    }

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): SymbolHolder {
        val view = inflater.inflate(R.layout.sdk_item_recyclerview_candidates, parent, false)
        // 【哒哒输入法】候选容器固定五行：每行高度 = 键盘高度/5，一屏恰好五行。
        // 在创建时（首次测量前）就钉死行高，避免 onBind 时机过晚导致首屏行数漂移。
        applyRowHeight(view)
        return SymbolHolder(view)
    }

    override fun onBindViewHolder(holder: SymbolHolder, position: Int) {
        val item = DecodingInfo.candidates[position]
        holder.textView.text = item.text
        holder.textView.setOnClickListener { view: View? ->
            mOnItemClickListener?.onItemClick(this@CandidatesAdapter, view, position)
        }
        // 拼音注释：有注释显示候选词下方小字，无注释隐藏
        val pinyin = item.pinyin
        if (pinyin.isNotEmpty()) {
            holder.pinyinView.visibility = View.VISIBLE
            holder.pinyinView.text = pinyin
        } else {
            holder.pinyinView.visibility = View.GONE
        }
        // 兜底：复用/重新绑定后再次校正行高（内容变化或布局重建时生效）。
        applyRowHeight(holder.itemView)
    }

    /** 【哒哒输入法】固定候选行高 = 键盘高度/5，保证每屏恰好五行（翻页不漂移）。 */
    private fun applyRowHeight(itemView: View) {
        val rowHeight = instance.skbHeight / 5
        if (rowHeight <= 0) return
        val lp = itemView.layoutParams
        if (lp == null) {
            itemView.layoutParams = ViewGroup.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, rowHeight)
        } else if (lp.height != rowHeight) {
            lp.height = rowHeight
            itemView.layoutParams = lp
        }
    }

    override fun getItemCount(): Int {
        return DecodingInfo.candidateSize
    }

    inner class SymbolHolder(view: View) : RecyclerView.ViewHolder(view) {
        var textView: EmojiTextView = view.findViewById(R.id.gv_candidates_item)
        var pinyinView: TextView = view.findViewById(R.id.gv_candidates_pinyin)

        init {
            textView.setTextColor(textColor)
            textView.setTextSize(TypedValue.COMPLEX_UNIT_DIP, instance.candidateTextSize)
        }
    }
}
