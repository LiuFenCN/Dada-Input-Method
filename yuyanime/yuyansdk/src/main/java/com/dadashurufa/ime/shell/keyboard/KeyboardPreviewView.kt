package com.dadashurufa.ime.shell.keyboard

import android.content.Context
import android.graphics.BitmapFactory
import android.graphics.drawable.Drawable
import android.view.LayoutInflater
import android.widget.ImageView
import android.widget.RelativeLayout
import androidx.core.graphics.drawable.toDrawable
import androidx.core.graphics.scale
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.data.theme.Theme
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.manager.InputModeSwitcher
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton.Companion.instance
import com.dadashurufa.ime.shell.utils.DevicesUtils
import com.dadashurufa.ime.shell.utils.KeyboardLoaderUtil
import java.io.File

class KeyboardPreviewView(context: Context) : RelativeLayout(context) {
    private var qwerTextContainer: TextKeyboard? = null
    private var mPreviewUi: RelativeLayout? = null
    private var cornerImageView: ImageView? = null
    private fun initView() {
        removeAllViews()
        val mSkbRoot = LayoutInflater.from(context).inflate(R.layout.sdk_skb_preview, this, false)
        val previewUi = mSkbRoot.findViewById<RelativeLayout>(R.id.skb_input_keyboard_view)
        mPreviewUi = previewUi
        qwerTextContainer = TextKeyboard(context)
        val softKeyboard = KeyboardLoaderUtil.instance.getSoftKeyboard(AppPrefs.getInstance().internal.inputDefaultMode.getValue()  and InputModeSwitcher.MASK_SKB_LAYOUT)
        qwerTextContainer!!.setSoftKeyboard(softKeyboard)
        previewUi.addView(qwerTextContainer, LayoutParams(instance.skbWidth, instance.skbHeight))
        addView(mSkbRoot)
        previewUi.requestLayout()
    }

    fun setTheme(theme: Theme, background: Drawable) {
        initView()
        qwerTextContainer?.setTheme(theme)
        setBackground(background)
        updateCornerImage(theme)
    }

    fun setTheme(theme: Theme) {
        initView()
        qwerTextContainer?.setTheme(theme)
        background = theme.backgroundDrawable(ThemeManager.prefs.keyBorder.getValue())
        layoutParams?.width = instance.skbWidth
        layoutParams?.height = instance.skbHeight + instance.heightForCandidatesArea
        updateCornerImage(theme)
    }

    // 角落装饰图（与 InputView 语义一致）：0=右上 1=右下 2=左上 3=左下
    private fun updateCornerImage(activeTheme: Theme) {
        val cornerPath = (activeTheme as? Theme.Custom)?.cornerImage
        val cornerBitmap = cornerPath?.let {
            if (File(it).exists()) BitmapFactory.decodeFile(it) else null
        }
        val previewUi = mPreviewUi ?: return
        if (cornerBitmap == null) {
            cornerImageView?.let { previewUi.removeView(it) }
            cornerImageView = null
            return
        }
        val cornerSize = DevicesUtils.dip2px(56f)
        val scaled = cornerBitmap.scale(cornerSize, cornerSize)
        val imageView = cornerImageView ?: ImageView(context).also {
            cornerImageView = it
            previewUi.addView(
                it,
                LayoutParams(cornerSize, cornerSize).apply {
                    val pos = (activeTheme as? Theme.Custom)?.cornerPosition ?: 0
                    when (pos) {
                        0 -> { addRule(ALIGN_PARENT_TOP); addRule(ALIGN_PARENT_END) }
                        1 -> { addRule(ALIGN_PARENT_BOTTOM); addRule(ALIGN_PARENT_END) }
                        2 -> { addRule(ALIGN_PARENT_TOP); addRule(ALIGN_PARENT_START) }
                        else -> { addRule(ALIGN_PARENT_BOTTOM); addRule(ALIGN_PARENT_START) }
                    }
                }
            )
        }
        imageView.setImageDrawable(scaled.toDrawable(context.resources))
    }

    init {
        initView()
    }
}
