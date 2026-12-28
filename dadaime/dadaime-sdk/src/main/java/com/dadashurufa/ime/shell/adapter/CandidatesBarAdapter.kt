package com.dadashurufa.ime.shell.adapter

import android.content.Context
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.util.TypedValue
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import androidx.emoji2.widget.EmojiTextView
import androidx.recyclerview.widget.RecyclerView
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.callback.OnRecyclerItemClickListener
import com.dadashurufa.ime.shell.data.theme.ThemeManager.activeTheme
import com.dadashurufa.ime.shell.keyboard.DadaKeyboardSkin
import com.dadashurufa.ime.shell.service.DecodingInfo
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton.Companion.instance

/**
 * 候选词界面适配器（哒哒自有候选胶囊样式）
 */
private val MEDIUM_TYPEFACE: Typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
private val REGULAR_TYPEFACE: Typeface = Typeface.create("sans-serif", Typeface.NORMAL)

class CandidatesBarAdapter(context: Context?) :
    RecyclerView.Adapter<CandidatesBarAdapter.SymbolHolder>() {
    private val inflater: LayoutInflater
    private var mOnItemClickListener: OnRecyclerItemClickListener? = null
    private var mActiveCandNo: Int = 0
    private val density: Float = context?.resources?.displayMetrics?.density ?: 1f

    fun setOnItemClickLitener(mOnItemClickLitener: OnRecyclerItemClickListener?) {
        mOnItemClickListener = mOnItemClickLitener
    }

    init {
        mActiveCandNo = 0
        inflater = LayoutInflater.from(context)
    }

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): SymbolHolder {
        val view = inflater.inflate(R.layout.sdk_item_recyclerview_candidates_bar, parent, false)
        return SymbolHolder(view)
    }

    override fun onBindViewHolder(holder: SymbolHolder, position: Int) {
        val candidate = DecodingInfo.candidates.getOrNull(position) ?: return
        val active = mActiveCandNo - 1 == position
        holder.textView.text = candidate.text
        holder.textView.setTextSize(TypedValue.COMPLEX_UNIT_DIP, instance.candidateTextSize)
        holder.textView.setTextColor(
            if (active) DadaKeyboardSkin.accentText(activeTheme) else activeTheme.keyTextColor
        )
        holder.textView.typeface = if (active || position == 0) MEDIUM_TYPEFACE else REGULAR_TYPEFACE
        // iOS 候选栏：纯文字、无胶囊底，首候选/激活项用强调色和中等字重区分
        holder.bg.setColor(0x00000000)
        holder.textView.gravity = android.view.Gravity.CENTER_VERTICAL or android.view.Gravity.CENTER_HORIZONTAL
        holder.textView.setPadding(
            (14 * density).toInt(), 0, (14 * density).toInt(), 0
        )
        // 候选项撑满候选栏高度并在其中垂直居中
        (holder.itemView.layoutParams as? RecyclerView.LayoutParams)?.let { lp ->
            lp.height = ViewGroup.LayoutParams.MATCH_PARENT
            holder.itemView.layoutParams = lp
        }
        if (mOnItemClickListener != null) {
            holder.textView.setOnClickListener { view: View? ->
                mOnItemClickListener!!.onItemClick(this@CandidatesBarAdapter, view, position)
            }
        }
    }

    override fun getItemCount(): Int = DecodingInfo.candidateSize

    fun activeCandidates(activeCandNo: Int) {
        mActiveCandNo = activeCandNo
    }

    fun notifyChanged() {
        notifyDataSetChanged()
    }

    inner class SymbolHolder(view: View) : RecyclerView.ViewHolder(view) {
        val textView: EmojiTextView = view.findViewById(R.id.gv_candidates_bar_item)
        val bg: GradientDrawable = GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = 11f * density
        }

        init {
            textView.setTextColor(activeTheme.keyTextColor)
            textView.background = bg
        }
    }
}