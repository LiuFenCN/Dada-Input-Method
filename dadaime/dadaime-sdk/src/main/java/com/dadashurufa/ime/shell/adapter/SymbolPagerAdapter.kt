package com.dadashurufa.ime.shell.adapter

import android.content.Context
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import androidx.recyclerview.widget.GridLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.data.emojicon.DadaEmojiCompat
import com.dadashurufa.ime.shell.database.DataBaseKT
import com.dadashurufa.ime.shell.prefs.behavior.SymbolMode

/**
 * 表情或符号界面适配器：统一 5 列整齐网格。
 * 默认显示 4 行（约 176dp），更长的分类上下滑动查看；不再用参差不齐的 Flexbox 自动换行。
 */
class SymbolPagerAdapter(context: Context, private val mDatas: Map<Int, List<String>>, val viewType: SymbolMode, private val onClickSymbol: (String, Int) -> Unit) :
    RecyclerView.Adapter<SymbolPagerAdapter.ViewHolder>() {
    private val mContext: Context
    private val marginPx = (2 * context.resources.displayMetrics.density).toInt()

    init {
        mContext = context
    }

    inner class ViewHolder(view: View) : RecyclerView.ViewHolder(view) {
        val emojiGroupRv: RecyclerView = view.findViewById(R.id.emojiGroupRv)
    }

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): ViewHolder {
        return ViewHolder(LayoutInflater.from(mContext).inflate(R.layout.sdk_item_pager_symbols_emoji, parent, false))
    }

    override fun getItemCount(): Int {
        return mDatas.size
    }

    override fun onBindViewHolder(holder: ViewHolder, position: Int) {
        val keys = mDatas.keys.toList()
        val item = when (val key = keys[position]) {
            R.drawable.icon_emojibar_recents -> {
                if (viewType != SymbolMode.Symbol) {
                    DataBaseKT.instance.usedSymbolDao().getAllSymbolEmoji().map { it.symbol }.takeIf { it.isNotEmpty() }
                        ?: mDatas[keys.getOrElse(if (DadaEmojiCompat.isWeChatInput) 2 else 1) { key }] ?: emptyList()
                } else {
                    DataBaseKT.instance.usedSymbolDao().getAllUsedSymbol().map { it.symbol }.takeIf { it.isNotEmpty() }
                        ?: mDatas[keys.getOrElse(1) { key }] ?: emptyList()
                }
            }
            else -> mDatas[key] ?: emptyList()
        }
        val columns = if (viewType == SymbolMode.Emoticon) 4 else 5
        val grid = GridLayoutManager(mContext, columns)
        grid.orientation = GridLayoutManager.VERTICAL
        // 表情/符号 5 列，颜文字 4 列；固定行高，超出上下滑动，保证排列整齐
        grid.spanSizeLookup = object : GridLayoutManager.SpanSizeLookup() {
            override fun getSpanSize(position: Int): Int = 1
        }
        holder.emojiGroupRv.layoutManager = grid
        holder.emojiGroupRv.itemAnimator = null
        holder.emojiGroupRv.setPadding(marginPx, 0, marginPx, marginPx)
        holder.emojiGroupRv.clipToPadding = false
        holder.emojiGroupRv.overScrollMode = View.OVER_SCROLL_NEVER
        holder.emojiGroupRv.isVerticalScrollBarEnabled = false
        val mSymbolAdapter = SymbolAdapter(mContext, viewType, position, onClickSymbol)
        mSymbolAdapter.mDatas = item
        holder.emojiGroupRv.adapter = mSymbolAdapter
    }
}