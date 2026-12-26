package com.dadashurufa.ime.shell.adapter

import android.content.Context
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import androidx.recyclerview.widget.GridLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.google.android.flexbox.FlexDirection
import com.google.android.flexbox.FlexWrap
import com.google.android.flexbox.JustifyContent
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.data.emojicon.DadaEmojiCompat
import com.dadashurufa.ime.shell.database.DataBaseKT
import com.dadashurufa.ime.shell.prefs.behavior.SymbolMode
import com.dadashurufa.ime.shell.manager.layout.CustomFlexboxLayoutManager

/**
 * 表情或符号界面适配器
 */
class SymbolPagerAdapter(context: Context, private val mDatas: Map<Int, List<String>>, val viewType: SymbolMode, private val onClickSymbol: (String, Int) -> Unit) :
    RecyclerView.Adapter<SymbolPagerAdapter.ViewHolder>() {
    private val mContext: Context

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
        if (viewType == SymbolMode.Emojicon) {
            // 标准 emoji：固定 8 列整齐网格，字号与间距统一
            holder.emojiGroupRv.layoutManager = GridLayoutManager(mContext, 8)
        } else {
            val manager = CustomFlexboxLayoutManager(mContext)
            manager.flexDirection = FlexDirection.ROW
            manager.flexWrap = FlexWrap.WRAP
            manager.justifyContent = JustifyContent.SPACE_AROUND
            holder.emojiGroupRv.layoutManager = manager
        }
        holder.emojiGroupRv.setPadding(0, 0, 0, 0)
        holder.emojiGroupRv.clipToPadding = false
        val mSymbolAdapter = SymbolAdapter(mContext, viewType, position, onClickSymbol)
        mSymbolAdapter.mDatas = item
        holder.emojiGroupRv.adapter = mSymbolAdapter
    }
}