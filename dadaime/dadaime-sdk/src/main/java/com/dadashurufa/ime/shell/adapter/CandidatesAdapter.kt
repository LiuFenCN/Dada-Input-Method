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
    private val density: Float = context?.resources?.displayMetrics?.density ?: 1f
    private val textColor: Int = activeTheme.keyTextColor
    /** 左侧是否显示拼音/符号栏：候选网格每行固定 6 列，宽度按实际内容区计算 */
    var railVisible: Boolean = false
    private var mOnItemClickListener: OnRecyclerItemClickListener? = null
    fun setOnItemClickLitener(mOnItemClickLitener: OnRecyclerItemClickListener?) {
        mOnItemClickListener = mOnItemClickLitener
    }

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): SymbolHolder {
        val view = inflater.inflate(R.layout.sdk_item_recyclerview_candidates, parent, false)
        // 【哒哒输入法】候选容器固定五行、每行六列；创建与绑定阶段都校正尺寸，避免首帧漂移。
        applyRowHeight(view)
        return SymbolHolder(view)
    }

    override fun onBindViewHolder(holder: SymbolHolder, position: Int) {
        val item = DecodingInfo.candidates[position]
        holder.textView.text = item.text
        // 每行六列后单格变窄：长候选词按宽度等比收一点字号，避免被裁掉或撑出格子。
        val contentWidth = instance.skbWidth * (if (railVisible) 0.82f else 1f)
        val maxTextWidth = (contentWidth / 6f - 8f * density).coerceAtLeast(10f * density)
        val basePx = TypedValue.applyDimension(
            TypedValue.COMPLEX_UNIT_DIP,
            instance.candidateTextSize.toFloat(),
            inflater.context.resources.displayMetrics
        )
        holder.textView.setTextSize(TypedValue.COMPLEX_UNIT_PX, basePx)
        val measured = holder.textView.paint.measureText(item.text)
        if (measured > maxTextWidth && measured > 0f) {
            val fitted = (basePx * maxTextWidth / measured).coerceAtLeast(11f * density)
            holder.textView.setTextSize(TypedValue.COMPLEX_UNIT_PX, fitted)
        }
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

    /** 【哒哒输入法】固定候选行高 = 键盘高度/5，宽度 = 内容区宽度/6（有左侧拼音栏时扣除 18%）。 */
    private fun applyRowHeight(itemView: View) {
        val totalWidth = instance.skbWidth
        val contentWidth = if (railVisible) (totalWidth * 0.82f).toInt() else totalWidth
        val columnWidth = (contentWidth / 6).coerceAtLeast(1)
        val rowHeight = instance.skbHeight / 5
        if (totalWidth <= 0 || rowHeight <= 0) return
        val lp = itemView.layoutParams
        if (lp == null) {
            itemView.layoutParams = ViewGroup.LayoutParams(columnWidth, rowHeight)
        } else if (lp.width != columnWidth || lp.height != rowHeight) {
            lp.width = columnWidth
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
