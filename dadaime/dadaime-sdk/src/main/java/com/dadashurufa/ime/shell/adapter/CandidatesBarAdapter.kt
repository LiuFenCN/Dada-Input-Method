package com.dadashurufa.ime.shell.adapter

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.util.TypedValue
import android.view.LayoutInflater
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import androidx.emoji2.widget.EmojiTextView
import androidx.recyclerview.widget.RecyclerView
import com.dadashurufa.ime.engine.core.CandidateListItem
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.callback.OnRecyclerItemClickListener
import com.dadashurufa.ime.shell.data.theme.ThemeManager.activeTheme
import com.dadashurufa.ime.shell.keyboard.DadaKeyboardSkin
import com.dadashurufa.ime.shell.service.DecodingInfo
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton.Companion.instance
import kotlin.math.abs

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
    private var mItems: List<CandidateListItem> = emptyList()
    private val density: Float = context?.resources?.displayMetrics?.density ?: 1f
    private val touchSlop: Int = if (context != null) ViewConfiguration.get(context).scaledTouchSlop else 24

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

    /**
     * 数据真正变化时才刷新 RecyclerView。
     *
     * 旧实现每次按键/选词/宿主选区回调都 notifyDataSetChanged，会把正在按下的候选 View 重绑，
     * 手指抬起时点击可能落空或落到新位置的候选上（表现为"候选点不动/不跟手"或"点了别的词"）。
     */
    fun submitItems(items: List<CandidateListItem>, activeCandNo: Int, force: Boolean = false) {
        val activeChanged = mActiveCandNo != activeCandNo
        val dataChanged = mItems.size != items.size || mItems.indices.any { i ->
            val a = mItems[i]
            val b = items[i]
            a.text != b.text || a.comment != b.comment
        }
        mActiveCandNo = activeCandNo
        // 必须拷贝快照：DecodingInfo.candidates 可能复用同一个底层 List，
        // 直接持有引用会让新旧内容比较永远相等，候选刷新不出来。
        mItems = items.toList()
        if (force || activeChanged || dataChanged) notifyDataSetChanged()
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onBindViewHolder(holder: SymbolHolder, position: Int) {
        val candidate = mItems.getOrNull(position) ?: return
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
        holder.textView.setOnTouchListener { view, event ->
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    val pos = holder.bindingAdapterPosition
                    val down = mItems.getOrNull(pos)
                    holder.downText = down?.text
                    holder.downComment = down?.comment
                    holder.downX = event.rawX
                    holder.downY = event.rawY
                    holder.canceled = down == null
                    view.isPressed = down != null
                    down != null
                }
                MotionEvent.ACTION_MOVE -> {
                    if (!holder.canceled &&
                        (abs(event.rawX - holder.downX) > touchSlop || abs(event.rawY - holder.downY) > touchSlop)
                    ) {
                        holder.canceled = true
                        view.isPressed = false
                    }
                    true
                }
                MotionEvent.ACTION_UP -> {
                    val text = holder.downText
                    val comment = holder.downComment
                    val shouldClick = !holder.canceled && text != null &&
                            abs(event.rawX - holder.downX) <= touchSlop && abs(event.rawY - holder.downY) <= touchSlop
                    holder.downText = null
                    holder.downComment = null
                    holder.canceled = true
                    view.isPressed = false
                    if (shouldClick && text != null) {
                        // 以"手指按下时看到的那条候选"为准，在当前候选列表里按文本重新定位。
                        // 宿主选区回调若恰好在按下/抬起之间更新了候选，也不会误选到别的词。
                        val idx = DecodingInfo.candidates.indexOfFirst { it.text == text && it.comment == comment }
                        if (idx >= 0) mOnItemClickListener?.onItemClick(this@CandidatesBarAdapter, view, idx)
                    }
                    true
                }
                MotionEvent.ACTION_CANCEL -> {
                    holder.downText = null
                    holder.downComment = null
                    holder.canceled = true
                    view.isPressed = false
                    true
                }
                else -> false
            }
        }
    }

    override fun getItemCount(): Int = mItems.size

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
        var downText: String? = null
        var downComment: String? = null
        var downX: Float = 0f
        var downY: Float = 0f
        var canceled: Boolean = true

        init {
            textView.setTextColor(activeTheme.keyTextColor)
            textView.background = bg
        }
    }
}