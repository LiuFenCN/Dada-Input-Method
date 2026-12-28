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
import com.dadashurufa.ime.shell.keyboard.container.T9_LEFT_RAIL_MAX_ITEMS
import com.dadashurufa.ime.shell.utils.StringUtils.sbc2dbcCase
import com.dadashurufa.ime.shell.view.popup.AutoScaleTextView
import kotlin.math.max
import kotlin.math.min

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
    private var railHeightPx: Int = 0

    fun updateItems(items: Array<String>, highlightActive: Boolean) {
        mDatas = items
        this.highlightActive = highlightActive
        notifyDataSetChanged()
    }

    /** 左栏容器高度变化时重算每项高度，保证一屏恰好均匀分布 5 项（不足 5 项则均分整栏）。 */
    fun setRailHeight(heightPx: Int) {
        if (heightPx > 0 && heightPx != railHeightPx) {
            railHeightPx = heightPx
            notifyDataSetChanged()
        }
    }

    private fun resolveItemHeight(holder: SymbolTypeHolder): Int {
        val railHeight = if (railHeightPx > 0) {
            railHeightPx
        } else {
            ((holder.itemView.parent as? RecyclerView)?.height ?: 0)
        }
        val visibleCount = min(T9_LEFT_RAIL_MAX_ITEMS, max(1, itemCount))
        val minItem = (34f * density).toInt()
        return if (railHeight > 0) (railHeight / visibleCount).coerceAtLeast(minItem)
        else (64f * density).toInt()
    }

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): SymbolTypeHolder {
        val view = inflater.inflate(R.layout.sdk_item_list_alpha_symbol_noraml, parent, false)
        return SymbolTypeHolder(view)
    }

    override fun onBindViewHolder(holder: SymbolTypeHolder, position: Int) {
        val active = highlightActive && position == 0
        val raw = mDatas[position]
        val itemHeight = resolveItemHeight(holder)
        val lp = holder.itemView.layoutParams ?: RecyclerView.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, itemHeight
        )
        lp.width = ViewGroup.LayoutParams.MATCH_PARENT
        lp.height = itemHeight
        holder.itemView.layoutParams = lp
        holder.tvSymbolType.text = sbc2dbcCase(raw) ?: raw
        holder.tvSymbolType.gravity = Gravity.CENTER
        holder.tvSymbolType.minHeight = 0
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