package com.dadashurufa.ime.shell.adapter

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.drawable.GradientDrawable
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.RelativeLayout
import android.widget.TextView
import androidx.emoji2.widget.EmojiTextView
import androidx.recyclerview.widget.GridLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.data.theme.ThemeManager.activeTheme
import com.dadashurufa.ime.shell.database.entry.Clipboard
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.prefs.behavior.ClipboardLayoutMode
import com.dadashurufa.ime.shell.service.ClipboardHelper
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton.Companion.instance
import com.dadashurufa.ime.shell.utils.DevicesUtils.dip2px
import splitties.dimensions.dp
import splitties.views.dsl.core.margin
import java.io.File

/**
 * 剪切板界面适配器：支持 文本 / 图片缩略图 / 文件 三种条目。
 * 文本直接显示内容，图片显示缩略图，文件显示图标 + 文件名。
 */
class ClipBoardAdapter(context: Context, datas: MutableList<Clipboard>) :
    RecyclerView.Adapter<RecyclerView.ViewHolder>() {
    private var mDatas: MutableList<Clipboard> = datas
    private val mContext: Context
    private var textColor: Int
    private var clipboardLayoutCompact: ClipboardLayoutMode

    init {
        val theme = activeTheme
        textColor = theme.keyTextColor
        mContext = context
        clipboardLayoutCompact = AppPrefs.getInstance().clipboard.clipboardLayoutCompact.getValue()
    }

    override fun getItemViewType(position: Int): Int = mDatas[position].type

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): RecyclerView.ViewHolder {
        return when (viewType) {
            ClipboardHelper.TYPE_IMAGE -> ImageHolder(createImageItem())
            ClipboardHelper.TYPE_FILE -> FileHolder(createFileItem())
            else -> SymbolHolder(createTextItem())
        }
    }

    private fun baseContainer(): RelativeLayout {
        val container = RelativeLayout(mContext)
        container.gravity = Gravity.CENTER_VERTICAL
        val marginValue = dip2px(3)
        when (clipboardLayoutCompact) {
            ClipboardLayoutMode.ListView -> {
                container.layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { setMargins(marginValue * 2, marginValue, marginValue * 2, marginValue) }
            }
            else -> {
                container.layoutParams = GridLayoutManager.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { setMargins(marginValue, marginValue, marginValue, marginValue) }
            }
        }
        container.background = GradientDrawable().apply {
            setColor(activeTheme.keyBackgroundColor)
            setShape(GradientDrawable.RECTANGLE)
            setCornerRadius(ThemeManager.prefs.keyRadius.getValue().toFloat()) // 设置圆角半径
        }
        return container
    }

    /** 置顶角标（isKeep=1 时显示）。 */
    private fun pinTips(): ImageView = ImageView(mContext).apply {
        id = R.id.clipboard_adapter_top_tips
        setImageResource(R.drawable.ic_baseline_top_tips_32)
        layoutParams = RelativeLayout.LayoutParams(
            RelativeLayout.LayoutParams.WRAP_CONTENT, RelativeLayout.LayoutParams.WRAP_CONTENT
        ).apply {
            addRule(RelativeLayout.ALIGN_PARENT_TOP, RelativeLayout.TRUE)
            addRule(RelativeLayout.ALIGN_PARENT_END, RelativeLayout.TRUE)
        }
    }

    private fun createTextItem(): RelativeLayout {
        val container = baseContainer()
        container.addView(EmojiTextView(mContext).apply {
            id = R.id.clipboard_adapter_content
            maxLines = 3
            ellipsize = TextUtils.TruncateAt.END
            gravity = Gravity.CENTER
            layoutParams = RelativeLayout.LayoutParams(
                RelativeLayout.LayoutParams.MATCH_PARENT, RelativeLayout.LayoutParams.WRAP_CONTENT
            ).apply {
                margin = dip2px(3)
                addRule(RelativeLayout.CENTER_IN_PARENT, RelativeLayout.TRUE)
            }
        })
        container.addView(pinTips())
        return container
    }

    private fun createImageItem(): RelativeLayout {
        val container = baseContainer()
        container.addView(ImageView(mContext).apply {
            id = R.id.clipboard_adapter_image
            scaleType = ImageView.ScaleType.CENTER_CROP
            layoutParams = RelativeLayout.LayoutParams(dp(96), dp(96)).apply {
                addRule(RelativeLayout.CENTER_IN_PARENT, RelativeLayout.TRUE)
            }
        })
        container.addView(pinTips())
        return container
    }

    private fun createFileItem(): RelativeLayout {
        val container = baseContainer()
        val inner = LinearLayout(mContext).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            layoutParams = RelativeLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply {
                addRule(RelativeLayout.CENTER_IN_PARENT, RelativeLayout.TRUE)
                setMargins(dip2px(8), dip2px(8), dip2px(8), dip2px(8))
            }
        }
        inner.addView(ImageView(mContext).apply {
            id = R.id.clipboard_adapter_file_icon
            setImageResource(R.drawable.ic_file_document)
            setColorFilter(activeTheme.keyTextColor)
            layoutParams = LinearLayout.LayoutParams(dp(34), dp(34))
        })
        inner.addView(TextView(mContext).apply {
            id = R.id.clipboard_adapter_file_name
            maxLines = 2
            ellipsize = TextUtils.TruncateAt.MIDDLE
            gravity = Gravity.CENTER
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { topMargin = dip2px(4) }
        })
        container.addView(inner)
        container.addView(pinTips())
        return container
    }

    override fun onBindViewHolder(holder: RecyclerView.ViewHolder, position: Int) {
        val data = mDatas[position]
        when (holder) {
            is SymbolHolder -> {
                holder.textView.text = data.content.replace("\n", "\\n")
                holder.ivTopTips.visibility = if (data.isKeep == 1) View.VISIBLE else View.GONE
            }
            is ImageHolder -> {
                holder.imageView.setImageBitmap(loadThumbnail(data.uri))
                holder.ivTopTips.visibility = if (data.isKeep == 1) View.VISIBLE else View.GONE
            }
            is FileHolder -> {
                holder.nameView.text = data.content
                holder.ivTopTips.visibility = if (data.isKeep == 1) View.VISIBLE else View.GONE
            }
        }
    }

    override fun getItemCount(): Int = mDatas.size

    /** 按缩略图目标尺寸采样解码本地缓存图片，避免整图解码内存暴涨。 */
    private fun loadThumbnail(path: String?): Bitmap? {
        if (path.isNullOrEmpty()) return null
        val file = File(path)
        if (!file.exists()) return null
        return try {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeFile(path, bounds)
            var sample = 1
            val target = 256
            while (bounds.outWidth / sample > target * 2 || bounds.outHeight / sample > target * 2) {
                sample *= 2
            }
            BitmapFactory.decodeFile(path, BitmapFactory.Options().apply {
                inSampleSize = sample
                inPreferredConfig = Bitmap.Config.ARGB_8888
            })
        } catch (_: Exception) {
            null
        }
    }

    inner class SymbolHolder(view: RelativeLayout) : RecyclerView.ViewHolder(view) {
        var textView: TextView = view.findViewById(R.id.clipboard_adapter_content)
        var ivTopTips: ImageView
        init {
            textView.setTextColor(textColor)
            textView.setTextSize(TypedValue.COMPLEX_UNIT_DIP, instance.candidateTextSize)
            ivTopTips = view.findViewById(R.id.clipboard_adapter_top_tips)
        }
    }

    inner class ImageHolder(view: RelativeLayout) : RecyclerView.ViewHolder(view) {
        var imageView: ImageView = view.findViewById(R.id.clipboard_adapter_image)
        var ivTopTips: ImageView
        init {
            ivTopTips = view.findViewById(R.id.clipboard_adapter_top_tips)
        }
    }

    inner class FileHolder(view: RelativeLayout) : RecyclerView.ViewHolder(view) {
        var nameView: TextView = view.findViewById(R.id.clipboard_adapter_file_name)
        var ivTopTips: ImageView
        init {
            nameView.setTextColor(textColor)
            nameView.setTextSize(TypedValue.COMPLEX_UNIT_DIP, instance.candidateTextSize)
            ivTopTips = view.findViewById(R.id.clipboard_adapter_top_tips)
        }
    }
}
