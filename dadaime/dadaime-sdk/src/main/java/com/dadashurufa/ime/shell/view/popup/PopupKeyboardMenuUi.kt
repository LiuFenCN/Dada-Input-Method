
package com.dadashurufa.ime.shell.view.popup

import android.content.Context
import android.graphics.Color
import android.graphics.Rect
import android.graphics.drawable.GradientDrawable
import android.util.TypedValue
import android.view.ViewOutlineProvider
import com.dadashurufa.ime.shell.application.Launcher
import com.dadashurufa.ime.shell.data.theme.ThemeManager
import com.dadashurufa.ime.shell.keyboard.DadaKeyboardSkin
import com.dadashurufa.ime.shell.prefs.behavior.PopupMenuMode
import com.dadashurufa.ime.shell.singleton.EnvironmentSingleton
import splitties.dimensions.dp
import splitties.views.dsl.core.Ui
import splitties.views.dsl.core.add
import splitties.views.dsl.core.frameLayout
import splitties.views.dsl.core.horizontalLayout
import splitties.views.dsl.core.lParams
import splitties.views.dsl.core.matchParent
import splitties.views.dsl.core.verticalLayout
import splitties.views.dsl.core.view
import splitties.views.gravityCenter
import splitties.views.gravityEnd
import splitties.views.gravityStart
import kotlin.math.ceil
import kotlin.math.roundToInt

class PopupKeyboardMenuUi(bounds: Rect, onDismissSelf: PopupContainerUi.() -> Unit = {}, private val radius: Float, private val keyWidth: Int, private var isSelect: Boolean, private var popupMenuPair: Pair<PopupMenuMode, String>) : PopupContainerUi(Launcher.instance.context, bounds, onDismissSelf) {

    class PopupKeyUi(override val ctx: Context, val text: String) : Ui {
        val textView = view(::AutoScaleTextView) {
            text = this@PopupKeyUi.text
            scaleMode = AutoScaleTextView.Mode.Proportional
            setTextSize(TypedValue.COMPLEX_UNIT_PX, EnvironmentSingleton.instance.keyTextSize * 1.2f)
            setTextColor(ThemeManager.activeTheme.keyTextColor)
        }

        override val root = frameLayout {
            add(textView, lParams {
                gravity = gravityCenter
            })
        }
    }

    // 长按提示菜单（上滑清空/换行等）跟随键盘主题：表面/强调色/危险色全部由当前主题派生。
    private val inactiveBackground = GradientDrawable().apply {
        cornerRadius = radius
        setColor(DadaKeyboardSkin.keySurface(ThemeManager.activeTheme))
        setStroke(Launcher.instance.context.dp(1), DadaKeyboardSkin.withAlpha(ThemeManager.activeTheme.keyTextColor, 0x1C))
    }

    private val focusBackground = GradientDrawable().apply {
        cornerRadius = radius
        setColor(ThemeManager.activeTheme.accentKeyBackgroundColor)
    }

    private val focusBackgroundClear = GradientDrawable().apply {
        cornerRadius = radius
        val t = ThemeManager.activeTheme
        setColor(DadaKeyboardSkin.mix(DadaKeyboardSkin.keySurface(t), 0xFFD93025.toInt(), if (t.isDark) 0.55f else 0.82f))
    }

    private val rowCount: Int
    private val columnCount: Int

    private var lastX: Float
    private var lastY: Float

    private val focusRow: Int
    private val focusColumn: Int
    private var popupMenuMode: PopupMenuMode = PopupMenuMode.None

    private var keys:Array<String> = arrayOf(popupMenuPair.second)

    init {
        val keyCount: Float = keys.size.toFloat()
        rowCount = ceil(keyCount / 5).toInt()
        columnCount = (keyCount / rowCount).roundToInt()
        focusRow = 0
        focusColumn = calcInitialFocusedColumn(columnCount, keyWidth, bounds)
        lastX = 0f
        lastY = 0f
    }

    override val offsetY = 0 - bounds.height() * (rowCount - 1)

    private val columnOrder = createColumnOrder(columnCount, focusColumn)

    private val keyOrders = Array(rowCount) { row ->
        IntArray(columnCount) { col -> row * columnCount + columnOrder[col] }
    }

    private var focusedIndex = keyOrders[focusRow][focusColumn]

    private var keyUis = keys.map {
        PopupKeyUi(ctx, it)
    }

    init {
       if(isSelect)markFocus(focusedIndex)
    }

    override val root = verticalLayout root@{
        background = inactiveBackground
        outlineProvider = ViewOutlineProvider.BACKGROUND
        elevation = dp(2f)
        for (i in rowCount - 1 downTo 0) {
            val order = keyOrders[i]
            add(horizontalLayout row@{
                for (j in 0 until columnCount) {
                    val keyUi = keyUis.getOrNull(order[j])
                    if (keyUi == null) {
                        gravity = if (j == 0) gravityEnd else gravityStart
                    } else {
                        add(keyUi.root, lParams(keyWidth, bounds.height()))
                    }
                }
            }, lParams(width = matchParent))
        }
    }

    private fun markFocus(index: Int) {
        keyUis.getOrNull(index)?.apply {
            val clear = popupMenuPair.first == PopupMenuMode.Clear
            root.background = if (clear) focusBackgroundClear else focusBackground
            textView.setTextColor(if (clear) Color.WHITE else ThemeManager.activeTheme.accentKeyTextColor)
        }
    }

    private fun markInactive() {
        keyUis.getOrNull(0)?.apply {
            root.background = null
            textView.setTextColor(ThemeManager.activeTheme.keyTextColor)
        }
    }

    override fun onGestureEvent(distance: Float) {
        isSelect = distance > 5
        if(isSelect)markFocus(0) else markInactive()
    }
    override fun onChangeFocus(x: Float, y: Float): Boolean {
        return false
    }

    override fun onTrigger(): Pair<PopupMenuMode, String> {
        return if(isSelect)popupMenuPair else Pair(PopupMenuMode.None, "")
    }
}
