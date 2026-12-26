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
            if (active) activeTheme.accentKeyBackgroundColor else activeTheme.keyTextColor
        )
        holder.textView.setTypeface(
            Typeface.DEFAULT,
            if (active || position == 0) Typeface.BOLD else Typeface.NORMAL
        )
        // 候选词做成轻胶囊：当前高亮项带强调底色，首候选加粗，其余保持留白
        holder.bg.setColor(
            when {
                active -> DadaKeyboardSkin.candidateActiveBg(activeTheme)
                position == 0 -> DadaKeyboardSkin.softSurface(activeTheme)
                else -> 0x00000000
            }
        )
        holder.textView.setPadding(
            (12 * density).toInt(), 0, (12 * density).toInt(), 0
        )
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