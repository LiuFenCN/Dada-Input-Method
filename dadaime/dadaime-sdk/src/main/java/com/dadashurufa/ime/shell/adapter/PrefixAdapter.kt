package com.dadashurufa.ime.shell.adapter

import android.content.Context
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.InsetDrawable
import android.view.Gravity
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import androidx.recyclerview.widget.RecyclerView
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.data.theme.ThemeManager.activeTheme
import com.dadashurufa.ime.shell.keyboard.DadaKeyboardSkin
import com.dadashurufa.ime.shell.utils.StringUtils.sbc2dbcCase
import com.dadashurufa.ime.shell.view.popup.AutoScaleTextView

/**
 * 九键左侧拼音选择栏。
 *
 * 组字时首项（当前激活的拼音切分）使用强调胶囊，其余为普通文本；
 * 空闲时的标点侧栏不显示高亮底。
 */
class PrefixAdapter(
    context: Context?,
    private var mDatas: Array<String>,
    private var highlightActive: Boolean = false
) : RecyclerView.Adapter<PrefixAdapter.SymbolTypeHolder>() {
    private val inflater: LayoutInflater = LayoutInflater.from(context)
    private val density: Float = context?.resources?.displayMetrics?.density ?: 1f
    private val textColor: Int = activeTheme.keyTextColor

    fun updateItems(items: Array<String>, highlightActive: Boolean) {
        mDatas = items
        this.highlightActive = highlightActive
        notifyDataSetChanged()
    }

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): SymbolTypeHolder {
        val view = inflater.inflate(R.layout.sdk_item_list_alpha_symbol_noraml, parent, false)
        return SymbolTypeHolder(view)
    }

    override fun onBindViewHolder(holder: SymbolTypeHolder, position: Int) {
        val active = highlightActive && position == 0
        val raw = mDatas[position]
        holder.tvSymbolType.text = sbc2dbcCase(raw) ?: raw
        holder.tvSymbolType.gravity = Gravity.CENTER
        holder.tvSymbolType.setPadding(
            (3 * density).toInt(), (4 * density).toInt(),
            (3 * density).toInt(), (4 * density).toInt()
        )
        holder.tvSymbolType.setTextColor(
            if (active) activeTheme.accentKeyBackgroundColor
            else DadaKeyboardSkin.withAlpha(textColor, 0xD8)
        )
        holder.tvSymbolType.setTypeface(
            Typeface.DEFAULT,
            if (active) Typeface.BOLD else Typeface.NORMAL
        )
        // 左侧候选分词在自适应高度下同时露出的条数过多、显得拥挤；把分词态每项
        // 最小高度从 38dp 提到 58dp，约少同时显示 2 项（符号列表仍保持 38dp 紧凑）。
        holder.tvSymbolType.minHeight = ((if (highlightActive) 58 else 38) * density).toInt()
        holder.tvSymbolType.setPadding(
            (3 * density).toInt(), (6 * density).toInt(),
            (3 * density).toInt(), (6 * density).toInt()
        )
        holder.bg.setColor(
            if (active) DadaKeyboardSkin.leftRailActiveBg(activeTheme) else 0x00000000
        )
        // 高亮胶囊必须内缩：RecyclerView 本身已经贴着左侧键帽边，如果背景直接铺满 item，
        // 高亮块左右/上下都会贴到边（用户反馈“高度和宽度都贴了边框”）。
        // InsetDrawable 只在视觉上收窄胶囊，不改变 item 的点击区域。
        holder.tvSymbolType.background = holder.bgInset
    }

    override fun getItemCount(): Int = mDatas.size

    inner class SymbolTypeHolder(view: View) : RecyclerView.ViewHolder(view) {
        var tvSymbolType: AutoScaleTextView = view.findViewById(android.R.id.text1)
        val bg: GradientDrawable = GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = 9f * density
        }
        val bgInset: InsetDrawable = InsetDrawable(
            bg,
            (7 * density).toInt(), (4 * density).toInt(),
            (7 * density).toInt(), (4 * density).toInt()
        )

        init {
            tvSymbolType.scaleMode = AutoScaleTextView.Mode.Proportional
            tvSymbolType.setTextColor(textColor)
            tvSymbolType.minHeight = (38 * density).toInt()
        }
    }
}