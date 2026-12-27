package com.dadashurufa.ime.shell.adapter

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.drawable.GradientDrawable
import android.view.LayoutInflater
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.TextView
import android.view.animation.DecelerateInterpolator
import android.view.animation.OvershootInterpolator
import androidx.recyclerview.widget.RecyclerView
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.callback.OnRecyclerItemClickListener
import com.dadashurufa.ime.shell.application.CustomConstant
import com.dadashurufa.ime.shell.data.flower.FlowerTypefaceMode
import com.dadashurufa.ime.shell.data.theme.Theme
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.database.DataBaseKT
import com.dadashurufa.ime.shell.entity.SkbFunItem
import com.dadashurufa.ime.shell.manager.InputModeSwitcher
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.prefs.behavior.SkbMenuMode
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton

class MenuAdapter (
    context: Context?,
    val data: MutableList<SkbFunItem>,
    private val selectProvider: ((Int, SkbFunItem) -> Boolean)? = null,
    /** 扁平网格样式：无整块磁贴底，图标+文字平铺；选中/开启项用强调色与淡染底区分。 */
    private val flatTiles: Boolean = false
) : RecyclerView.Adapter<MenuAdapter.SymbolHolder>() {
    private val inflater: LayoutInflater
    private var mOnItemClickListener: OnRecyclerItemClickListener? = null
    private val textColor: Int
    private var mTheme: Theme
    private var background: GradientDrawable
    fun setOnItemClickLitener(mOnItemClickLitener: OnRecyclerItemClickListener?) {
        mOnItemClickListener = mOnItemClickLitener
    }

    var dragOverListener: DragOverListener? = null
    /** 卡片网格的行高（px），由容器按可用高度平分设置，0 表示沿用布局默认高度。 */
    var cellHeightPx: Int = 0
    /** 下一次绑定是否播放「错峰淡入上浮」入场动画（Apple 风格：短、轻、逐格错开）。 */
    private var entrancePending = false
    private var entranceGen = 0
    /** 仅前 N 个可见格子参与入场，滚动出来的后续项不再闪。 */
    var entranceCount: Int = 12

    fun playEntrance() {
        entrancePending = true
        val g = ++entranceGen
        android.os.Handler(android.os.Looper.getMainLooper()).postDelayed({
            if (g == entranceGen) entrancePending = false
        }, 700L)
    }
    init {
        val theme = ThemeManager.activeTheme
        textColor = theme.keyTextColor
        mTheme = ThemeManager.activeTheme
        inflater = LayoutInflater.from(context)
        background = GradientDrawable().apply {
            shape = GradientDrawable.OVAL
            setColor(ThemeManager.activeTheme.keyBackgroundColor)
        }
    }

    inner class SymbolHolder(view: View) : RecyclerView.ViewHolder(view) {
        var entranceNameTextView: TextView? = null
        var entranceIconImageView: ImageView? = null
        var entranceOption: ImageView? = null
        val tileBg: GradientDrawable = GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = 14f * view.resources.displayMetrics.density
        }
        init {
            itemView.background = tileBg
            entranceIconImageView = itemView.findViewById(R.id.entrance_image)
            entranceNameTextView = itemView.findViewById(R.id.entrance_name)
            entranceOption = itemView.findViewById(R.id.entrance_option)
            entranceOption?.background = background
        }
    }

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): SymbolHolder {
        val view = inflater.inflate(R.layout.sdk_item_skb_menu_entrance, parent, false)
        return SymbolHolder(view)
    }

    override fun getItemCount(): Int {
        return data.size
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onBindViewHolder(holder: SymbolHolder, position: Int) {
        val item = data[position]
        if (cellHeightPx > 0) {
            val lp = holder.itemView.layoutParams
            if (lp != null && lp.height != cellHeightPx) {
                lp.height = cellHeightPx
                holder.itemView.layoutParams = lp
            }
        }
        // 入场动画：先复位，再对可见格错峰淡入 + 轻微上浮；不影响普通状态刷新
        holder.itemView.animate().cancel()
        holder.itemView.alpha = 1f
        holder.itemView.translationY = 0f
        holder.itemView.scaleX = 1f
        holder.itemView.scaleY = 1f
        if (entrancePending && position < entranceCount) {
            val d = holder.itemView.resources.displayMetrics.density
            holder.itemView.alpha = 0f
            holder.itemView.translationY = 10f * d
            holder.itemView.scaleX = 0.96f
            holder.itemView.scaleY = 0.96f
            holder.itemView.animate()
                .alpha(1f).translationY(0f).scaleX(1f).scaleY(1f)
                .setStartDelay((position % 4) * 16L + (position / 4) * 22L)
                .setDuration(210L)
                .setInterpolator(DecelerateInterpolator(1.6f))
                .start()
        }
                val selected = selectProvider?.invoke(position, item) ?: isSettingsMenuSelect(item)
        val toggle = isToggleMode(item.skbMenuMode)
        holder.entranceNameTextView?.text = when {
            item.skbMenuMode == SkbMenuMode.Emojicon -> item.funName
            toggle && !flatTiles && dragOverListener == null -> item.funName + if (selected) " · 开" else " · 关"
            else -> item.funName
        }
        holder.entranceIconImageView?.setImageResource(item.funImgResource)
        if (flatTiles) {
            // 参考图风格：图标和文字统一用主题前景色，仅开启/选中态换成强调色并加一层淡染圆角底
            val color = if (selected) mTheme.accentKeyBackgroundColor else mTheme.keyTextColor
            holder.entranceNameTextView?.setTextColor(color)
            holder.entranceIconImageView?.getDrawable()?.setTint(if (selected) color else textColor)
            holder.tileBg.setColor(
                if (selected) com.dadashurufa.ime.shell.keyboard.DadaKeyboardSkin.candidateActiveBg(mTheme)
                else 0x00000000
            )
        } else {
            // 选中/开启态：整体填充强调色 + 白色图标文字，明确区分开与关
            val color = if (selected) mTheme.accentKeyTextColor else mTheme.keyTextColor
            holder.entranceNameTextView?.setTextColor(color)
            holder.entranceIconImageView?.getDrawable()?.setTint(color)
            holder.tileBg.setColor(if (selected) mTheme.accentKeyBackgroundColor else com.dadashurufa.ime.shell.keyboard.DadaKeyboardSkin.tileFill(mTheme, false))
        }
        if (dragOverListener != null) {
            holder.entranceOption?.visibility = View.VISIBLE
            if(DataBaseKT.instance.skbFunDao().getBarMenu(item.skbMenuMode.name) != null){
                holder.entranceOption?.setImageResource(R.drawable.ic_menu_minus)
            } else {
                holder.entranceOption?.setImageResource(R.drawable.ic_menu_plus)
            }
            holder.entranceIconImageView?.setOnTouchListener { _, event ->
                if (event.action == MotionEvent.ACTION_DOWN) {
                    // 只有拖图标才进入拖拽排序；点整格（包括 +/−）是加入/移出工具栏
                    dragOverListener?.startDragItem(holder)
                }
                return@setOnTouchListener false
            }
            holder.entranceOption?.getDrawable()?.setTint(holder.entranceNameTextView?.currentTextColor ?: mTheme.keyTextColor)
            holder.entranceOption?.setOnTouchListener(null)
            holder.entranceOption?.isClickable = false
            // 定制态点击已添加到工具栏的按钮直接移出（回到菜单），未添加则加入
            holder.itemView.setOnClickListener {
                dragOverListener?.onOptionClick(this@MenuAdapter, item, position)
            }
            holder.itemView.setOnTouchListener { v, event ->
                when (event.action) {
                    MotionEvent.ACTION_DOWN -> {
                        v.animate().cancel()
                        v.animate().scaleX(0.94f).scaleY(0.94f)
                            .setDuration(90L).setInterpolator(DecelerateInterpolator()).start()
                    }
                    MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                        v.animate().cancel()
                        v.animate().scaleX(1f).scaleY(1f)
                            .setDuration(220L).setInterpolator(OvershootInterpolator(1.5f)).start()
                    }
                }
                false
            }
        } else {
            holder.entranceOption?.visibility = View.GONE
            if (mOnItemClickListener != null) {
                holder.itemView.setOnClickListener { v: View? ->
                    mOnItemClickListener!!.onItemClick(this, v, position)
                }
                // 按下轻微缩小、松手回弹（Apple 风格按压反馈）
                holder.itemView.setOnTouchListener { v, event ->
                    when (event.action) {
                        MotionEvent.ACTION_DOWN -> {
                            v.animate().cancel()
                            v.animate().scaleX(0.94f).scaleY(0.94f)
                                .setDuration(90L).setInterpolator(DecelerateInterpolator()).start()
                        }
                        MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                            v.animate().cancel()
                            v.animate().scaleX(1f).scaleY(1f)
                                .setDuration(220L).setInterpolator(OvershootInterpolator(1.5f)).start()
                        }
                    }
                    false
                }
            } else {
                holder.itemView.setOnTouchListener(null)
            }
        }
    }

    private fun isToggleMode(mode: SkbMenuMode): Boolean = when (mode) {
        SkbMenuMode.DarkTheme, SkbMenuMode.NumberRow, SkbMenuMode.JianFan,
        SkbMenuMode.LockEnglish, SkbMenuMode.SymbolShow, SkbMenuMode.Mnemonic,
        SkbMenuMode.EmojiInput, SkbMenuMode.OneHanded, SkbMenuMode.FlowerTypeface,
        SkbMenuMode.FloatKeyboard, SkbMenuMode.QuickTranslate,
        SkbMenuMode.SymbolPair, SkbMenuMode.Association -> true
        else -> false
    }

    private fun isSettingsMenuSelect(data: SkbFunItem): Boolean {
        val rimeValue = AppPrefs.getInstance().internal.pinyinModeRime.getValue()
        val result: Boolean = when (data.skbMenuMode) {
            // Setting Menu
            SkbMenuMode.DarkTheme -> ThemeManager.activeTheme.isDark
            SkbMenuMode.NumberRow -> AppPrefs.getInstance().keyboardSetting.abcNumberLine.getValue()
            SkbMenuMode.JianFan -> AppPrefs.getInstance().input.chineseFanTi.getValue()
            SkbMenuMode.LockEnglish -> AppPrefs.getInstance().keyboardSetting.keyboardLockEnglish.getValue()
            SkbMenuMode.SymbolShow -> ThemeManager.prefs.keyboardSymbol.getValue()
            SkbMenuMode.Mnemonic -> AppPrefs.getInstance().keyboardSetting.keyboardMnemonic.getValue()
            SkbMenuMode.EmojiInput -> AppPrefs.getInstance().input.emojiInput.getValue()
            SkbMenuMode.OneHanded -> AppPrefs.getInstance().keyboardSetting.oneHandedModSwitch.getValue()
            SkbMenuMode.FlowerTypeface -> CustomConstant.flowerTypeface != FlowerTypefaceMode.Disabled
            SkbMenuMode.FloatKeyboard -> EnvironmentSingleton.instance.keyboardModeFloat
            SkbMenuMode.QuickTranslate -> AppPrefs.getInstance().input.quickTranslate.getValue()
            SkbMenuMode.SymbolPair -> AppPrefs.getInstance().input.symbolPairInput.getValue()
            SkbMenuMode.Association -> AppPrefs.getInstance().input.chinesePrediction.getValue()
            // Keyboard Menu
            SkbMenuMode.PinyinT9 -> rimeValue == CustomConstant.SCHEMA_ZH_T9 || CustomConstant.isT9DoubleSchema(rimeValue)
            SkbMenuMode.Pinyin26Jian -> rimeValue == CustomConstant.SCHEMA_ZH_QWERTY
            SkbMenuMode.PinyinHandWriting -> rimeValue == CustomConstant.SCHEMA_ZH_HANDWRITING
            SkbMenuMode.Pinyin26Double -> rimeValue.startsWith(CustomConstant.SCHEMA_ZH_DOUBLE_FLYPY) && rimeValue != CustomConstant.SCHEMA_ZH_DOUBLE_LX17
            SkbMenuMode.PinyinStroke -> rimeValue == CustomConstant.SCHEMA_ZH_STROKE
            SkbMenuMode.PinyinWubi -> rimeValue == CustomConstant.SCHEMA_ZH_WUBI
            SkbMenuMode.TextEdit -> InputModeSwitcher.isTextEditSkb
            else -> false
        }
        return result
    }

    interface DragOverListener {
        fun startDragItem(holder: RecyclerView.ViewHolder)
        fun onOptionClick(parent: RecyclerView.Adapter<*>?, v: SkbFunItem, position: Int)
    }
}