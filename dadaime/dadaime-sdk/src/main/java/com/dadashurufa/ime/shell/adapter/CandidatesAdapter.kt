package com.dadashurufa.ime.shell.adapter

import android.annotation.SuppressLint
import android.content.Context
import android.util.TypedValue
import android.view.LayoutInflater
import android.view.MotionEvent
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
    /** 左侧是否显示拼音/符号栏：候选网格按候选词实际宽度自适应排布，短词一行五个 */
    var railVisible: Boolean = false
    private var mOnItemClickListener: OnRecyclerItemClickListener? = null
    fun setOnItemClickLitener(mOnItemClickLitener: OnRecyclerItemClickListener?) {
        mOnItemClickListener = mOnItemClickLitener
    }

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): SymbolHolder {
        val view = inflater.inflate(R.layout.sdk_item_recyclerview_candidates, parent, false)
        // 【哒哒输入法】行高固定 = 键盘高度/5；宽度在绑定时按候选词实际宽度自适应（短词一行五个，长词自动减少每行个数）。
        applyRowHeight(view)
        return SymbolHolder(view)
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onBindViewHolder(holder: SymbolHolder, position: Int) {
        // 【哒哒输入法】候选栏顶部已经显示首位候选，展开网格从第 2 个候选开始，
        // 避免展开后同一个首位候选重复出现。
        val candidateIndex = position + 1
        val item = DecodingInfo.candidates[candidateIndex]
        // 引擎只把整句放在首位，其余是同读音前缀词/单字；候选文本完整显示，不做省略截断。
        // 长文本仍按实际宽度分配格子并自动换行，字号保持不变。
        val displayText = item.text
        holder.textView.text = displayText
        // 字体大小保持不变，不再为了塞进固定列宽而缩小字号；改为按实际文本宽度分配格子宽度，
        // FlexboxLayoutManager 自动换行：1~2 字一行五个，3 字及以上自动 4/3/2 个一行。
        val totalWidth = instance.skbWidth
        val contentWidth = (totalWidth * (if (railVisible) 0.82f else 1f)).toInt()
        val basePx = TypedValue.applyDimension(
            TypedValue.COMPLEX_UNIT_DIP,
            instance.candidateTextSize.toFloat(),
            inflater.context.resources.displayMetrics
        )
        holder.textView.setTextSize(TypedValue.COMPLEX_UNIT_PX, basePx)
        // 拼音注释：有注释显示候选词下方小字，无注释隐藏
        val pinyin = item.pinyin
        if (pinyin.isNotEmpty()) {
            holder.pinyinView.visibility = View.VISIBLE
            holder.pinyinView.text = pinyin
        } else {
            holder.pinyinView.visibility = View.GONE
        }
        val textWidth = if (displayText.isEmpty()) 0f else holder.textView.paint.measureText(displayText)
        val pinyinWidth = if (pinyin.isNotEmpty()) holder.pinyinView.paint.measureText(pinyin) else 0f
        val needed = maxOf(textWidth, pinyinWidth) + 16f * density
        val baseCell = if (contentWidth > 0) contentWidth / 5f else 0f
        val cellWidth = if (contentWidth > 0) {
            maxOf(baseCell, needed).toInt().coerceIn(1, contentWidth)
        } else 0
        if (cellWidth > 0) applyCellWidth(holder.itemView, cellWidth, instance.skbHeight / 5)
        // 候选网格同样在按下瞬间快照「手指看到的词」，抬起时在当前列表按文本重定位。
        // 旧实现把 bind 时的 position 写死在点击闭包里：整句输入时候选列表可能在
        // 手指按下与抬起之间重排/刷新，闭包会点到旧下标（无反应或误选），表现为"不跟手"。
        // 【整格可点】触摸监听挂在 itemView（整格宽度×行高）而不是只包住文字的 TextView：
        // 之前点中格子边缘/行内上下留白时事件落到不可点击的容器，第一次没反应、要再点一次。
        holder.itemView.isClickable = true
        val touchListener = View.OnTouchListener { _, event ->
            if (event.actionMasked == MotionEvent.ACTION_DOWN) {
                val cur = holder.bindingAdapterPosition
                val down = DecodingInfo.candidates.getOrNull(cur + 1)
                holder.downText = down?.text
                holder.downComment = down?.comment
                holder.textView.isPressed = down != null
            } else if (event.actionMasked == MotionEvent.ACTION_UP ||
                event.actionMasked == MotionEvent.ACTION_CANCEL) {
                holder.textView.isPressed = false
            }
            false
        }
        val clickListener = View.OnClickListener { view: View? ->
            val wanted = holder.downText
            val wantedComment = holder.downComment
            holder.downText = null
            holder.downComment = null
            if (wanted != null) {
                val idx = DecodingInfo.candidates.indexOfFirst {
                    it.text == wanted && it.comment == wantedComment
                }
                if (idx >= 0) mOnItemClickListener?.onItemClick(this@CandidatesAdapter, view, idx)
            }
        }
        holder.itemView.setOnTouchListener(touchListener)
        holder.itemView.setOnClickListener(clickListener)
        holder.textView.setOnTouchListener(touchListener)
        holder.textView.setOnClickListener(clickListener)
        // 兜底：复用/重新绑定后再次校正行高（内容变化或布局重建时生效）。
        applyRowHeight(holder.itemView)
    }

    /** 【哒哒输入法】固定候选行高 = 键盘高度/5（宽度由 onBind 按文本宽度设置）。 */
    private fun applyRowHeight(itemView: View) {
        val totalWidth = instance.skbWidth
        val contentWidth = if (railVisible) (totalWidth * 0.82f).toInt() else totalWidth
        val defaultWidth = (contentWidth / 5).coerceAtLeast(1)
        val rowHeight = instance.skbHeight / 5
        if (totalWidth <= 0 || rowHeight <= 0) return
        val lp = itemView.layoutParams
        if (lp == null) {
            itemView.layoutParams = ViewGroup.LayoutParams(defaultWidth, rowHeight)
        } else if (lp.height != rowHeight) {
            lp.height = rowHeight
            itemView.layoutParams = lp
        }
    }

    private fun applyCellWidth(itemView: View, width: Int, height: Int) {
        if (height <= 0) return
        val lp = itemView.layoutParams
        if (lp == null) {
            itemView.layoutParams = ViewGroup.LayoutParams(width, height)
        } else if (lp.width != width || lp.height != height) {
            lp.width = width
            lp.height = height
            itemView.layoutParams = lp
        }
    }

    override fun getItemCount(): Int {
        // 首位候选常驻顶部候选栏，网格不重复展示。
        return (DecodingInfo.candidates.size - 1).coerceAtLeast(0)
    }

    inner class SymbolHolder(view: View) : RecyclerView.ViewHolder(view) {
        var textView: EmojiTextView = view.findViewById(R.id.gv_candidates_item)
        var pinyinView: TextView = view.findViewById(R.id.gv_candidates_pinyin)
        var downText: String? = null
        var downComment: String? = null

        init {
            textView.setTextColor(textColor)
            textView.setTextSize(TypedValue.COMPLEX_UNIT_DIP, instance.candidateTextSize)
        }
    }
}
