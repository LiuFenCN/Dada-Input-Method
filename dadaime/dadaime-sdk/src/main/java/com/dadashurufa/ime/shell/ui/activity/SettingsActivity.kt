package com.dadashurufa.ime.shell.ui.activity

import android.os.Bundle
import android.view.View
import android.view.ViewGroup
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.updateLayoutParams
import androidx.navigation.NavController
import androidx.navigation.fragment.NavHostFragment
import androidx.navigation.ui.AppBarConfiguration
import androidx.navigation.ui.setupWithNavController
import com.dadashurufa.ime.shell.R
import com.dadashurufa.ime.shell.databinding.ActivitySettingsBinding
import com.dadashurufa.ime.shell.prefs.AppPrefs
import com.dadashurufa.ime.shell.ui.setup.SetupActivity
import com.dadashurufa.ime.shell.utils.startActivity
import splitties.dimensions.dp
import splitties.views.topPadding

open class SettingsActivity : AppCompatActivity() {

    private val viewModel: SettingsViewModel by viewModels()
    private lateinit var navController: NavController
    private var launchedFromWeb = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val binding =ActivitySettingsBinding.inflate(layoutInflater)
        ViewCompat.setOnApplyWindowInsetsListener(binding.root) { _, windowInsets ->
            val statusBars = windowInsets.getInsets(WindowInsetsCompat.Type.statusBars())
            val navBars = windowInsets.getInsets(WindowInsetsCompat.Type.navigationBars())
            binding.root.updateLayoutParams<ViewGroup.MarginLayoutParams> {
                leftMargin = navBars.left
                rightMargin = navBars.right
            }
            binding.toolbar.topPadding = statusBars.top
            windowInsets
        }
        setContentView(binding.root)
        // 【v289】设置界面统一玻璃：键盘/候选窗都换成液态玻璃后，设置页还是纯白板，
    // 用户的原话是"你的 ui 样式统一并没有兼顾到设置界面的其他界面"。
    // 这里给设置窗口铺玻璃底 + API31+ 窗口模糊，让整页和键盘是同一套语言。
    applyGlassChrome(binding.root)
        // 【v292】把设置页里**每一个偏好行**也纳入主题中心。
        // v290/v291 只换了窗口外壳（底色/顶栏），卡片还是 Material 的不透明白块，
        // 于是"设置界面还是没玻璃"。这里挂 Fragment 生命周期回调，等每个
        // PreferenceFragment 的 RecyclerView 出来，给行视图换主题导出的玻璃卡。
        supportFragmentManager.registerFragmentLifecycleCallbacks(
            object : androidx.fragment.app.FragmentManager.FragmentLifecycleCallbacks() {
                override fun onFragmentViewCreated(
                    fm: androidx.fragment.app.FragmentManager,
                    f: androidx.fragment.app.Fragment,
                    v: View,
                    savedInstanceState: android.os.Bundle?
                ) {
                    if (f is androidx.preference.PreferenceFragmentCompat) {
                        // 【v303】Material 给每个偏好行之间画的通栏分割线要关掉：
                        // 分组卡内部已经有 1dp 细线，再叠一条贯穿到屏幕边缘的线，
                        // 视觉上就把整张卡"切断"了（用户说的"卡片分离严重"有一半是它）。
                        try {
                            f.setDivider(null)
                            f.setDividerHeight(0)
                        } catch (_: Throwable) {
                        }
                        v.post { f.listView?.let { hookList(it) } }
                    }
                }
            },
            true
        )
        setSupportActionBar(binding.toolbar)

        val appBarConfiguration = AppBarConfiguration(
            // 设置不显示返回箭头的界面
            topLevelDestinationIds = setOf(R.id.privacyPolicyFragment)
        )
        val navHostFragment = supportFragmentManager.findFragmentById(R.id.nav_host_fragment) as NavHostFragment?
        navController = navHostFragment!!.navController

        binding.toolbar.setupWithNavController(navController, appBarConfiguration)
        binding.toolbar.setNavigationOnClickListener {
            // 从 Web 设置壳跳进原生子页时，返回应直接回到 Web 设置主页，而不是落到旧的「输入法」原生首页
            if (launchedFromWeb && navController.previousBackStackEntry == null) {
                finish()
                return@setNavigationOnClickListener
            }
            // prevent navigate up when child fragment has enabled `OnBackPressedCallback`
            if (onBackPressedDispatcher.hasEnabledCallbacks()) {
                onBackPressedDispatcher.onBackPressed()
                return@setNavigationOnClickListener
            }
            // "minimize" the activity if we can't go back
            navController.navigateUp() || onSupportNavigateUp() || moveTaskToBack(false)
        }
        viewModel.toolbarTitle.observe(this) {
            binding.toolbar.title = it
        }
        viewModel.toolbarShadow.observe(this) {
            binding.toolbar.elevation = dp(if (it) 4f else 0f)
        }
        navController.addOnDestinationChangedListener { _, dest, _ ->
            when (dest.id) {
                R.id.themeFragment -> viewModel.disableToolbarShadow()
                else -> viewModel.enableToolbarShadow()
            }
        }
        if(!AppPrefs.getInstance().internal.privacyPolicySure.getValue()){
            navController.navigate(R.id.action_settingsFragment_to_privacyPolicyFragment)
            return
        }
        if (SetupActivity.shouldShowUp()) {
            startActivity<SetupActivity>()
        }
        val destId = intent.getIntExtra(EXTRA_DEST_ID, 0)
        if (destId != 0 && destId != R.id.settingsFragment) {
            launchedFromWeb = true
            try {
                val opts = androidx.navigation.NavOptions.Builder()
                    .setPopUpTo(R.id.settingsFragment, true)
                    .build()
                navController.navigate(destId, null, opts)
            } catch (_: Throwable) {
            }
        }
    }

    companion object {
        const val EXTRA_DEST_ID = "web_dest_id"
    }

    /**
     * 【v289】设置窗口玻璃化。
     *
     * 做三件事：
     *   1. 窗口底色换成 `bg_glass`（浅色/深色两套，跟着系统日夜走）；
     *   2. API 31+ 打开窗口背后的模糊，让半透明底色**真的**透出身后的画面
     *      （ROM 不支持跨窗模糊时系统静默忽略，退化成半透明色块，不报错）；
     *   3. 工具栏去掉实色与阴影 —— 一条不透明的顶栏压在玻璃上最出戏。
     */
    private fun applyGlassChrome(root: View) {
        try {
            // 【v290】设置界面必须**跟着主题中心走**，不能写死一套玻璃色。
            // 用户的原话："主题管理的部分是要管理整个应用的可编辑 UI 的"。
            // 所以这里直接取当前主题的键盘底色（含 alpha），上下各偏一点做渐变：
            // 换主题 → 设置页底色跟着换；液态玻璃主题下就是同一块玻璃。
            val theme = com.dadashurufa.ime.shell.data.theme.ThemeManager.activeTheme
            val base = theme.keyboardColor
            val glass = android.graphics.drawable.GradientDrawable(
                android.graphics.drawable.GradientDrawable.Orientation.TOP_BOTTOM,
                intArrayOf(
                    withAlpha(shiftRgb(base, 12), 0x9C),
                    withAlpha(base, 0x8A),
                    withAlpha(shiftRgb(base, -14), 0x9C)
                )
            )
            window.setBackgroundDrawable(glass)
            root.background = glass
            if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.S) {
                val lp = window.attributes
                lp.flags = lp.flags or android.view.WindowManager.LayoutParams.FLAG_BLUR_BEHIND
                lp.blurBehindRadius =
                    (24 * resources.displayMetrics.density).toInt()
                window.attributes = lp
            }
            supportActionBar?.elevation = 0f
            // 顶栏也透明：一条实色顶栏压在玻璃上最出戏
            findViewById<androidx.appcompat.widget.Toolbar>(R.id.toolbar)
                ?.setBackgroundColor(android.graphics.Color.TRANSPARENT)
            com.dadashurufa.ime.shell.data.theme.ThemeManager.addOnChangedListener(themeListener)
        } catch (_: Throwable) {
        }
    }

    /// 主题切换后即时刷新设置页（底色 + 行卡）
    private val themeListener =
        com.dadashurufa.ime.shell.data.theme.ThemeManager.OnThemeChangeListener { _ ->
            refreshGlass()
        }

    override fun onDestroy() {
        com.dadashurufa.ime.shell.data.theme.ThemeManager.removeOnChangedListener(themeListener)
        super.onDestroy()
    }

    /// 只挪 RGB，保留原 alpha（半透明底不能因为调深浅变成不透明）
    private fun shiftRgb(color: Int, delta: Int): Int {
        val a = android.graphics.Color.alpha(color)
        val r = (android.graphics.Color.red(color) + delta).coerceIn(0, 255)
        val g = (android.graphics.Color.green(color) + delta).coerceIn(0, 255)
        val b = (android.graphics.Color.blue(color) + delta).coerceIn(0, 255)
        return android.graphics.Color.argb(a, r, g, b)
    }

    // ============ 【v292】偏好行级玻璃（设置界面纳入主题管理） ============

    private val decoratedLists = mutableSetOf<androidx.recyclerview.widget.RecyclerView>()
    /// 已经挂上分组卡装饰的列表（避免重复 addItemDecoration）
    private val decoratedGroups = mutableSetOf<androidx.recyclerview.widget.RecyclerView>()

    private fun dp2px(v: Float): Int = (v * resources.displayMetrics.density + 0.5f).toInt()

    /**
     * 给一个设置列表挂上"分组玻璃"：
     *  - 列表自身底透明，否则会把窗口玻璃盖住；
     *  - 【v303】不再"每行一张小卡"——那是"卡片分离严重"的根源（每行 16dp 圆角 + 10dp 侧缩 + 3dp 上下缩，
     *    行与行之间还各自留缝，屏幕上就散成一地小方块）。改成**一组一张连续卡**：
     *    同一 Preferences 分组内的行共用一张 16dp 圆角玻璃，组内用 1dp 细线分隔，组标题不画卡。
     *  - 行的文字色仍然跟着主题走（Material 默认色在白字主题上会糊成一片）。
     */
    private fun hookList(rv: androidx.recyclerview.widget.RecyclerView) {
        if (!decoratedLists.add(rv)) return
        rv.setBackgroundColor(android.graphics.Color.TRANSPARENT)
        if (!decoratedGroups.contains(rv)) {
            decoratedGroups.add(rv)
            val deco = GroupCardDecoration(rv)
            // 数据变化（增删/切换）时让分组缓存失效；平时滚动不再逐帧重建
            try { rv.adapter?.registerAdapterDataObserver(deco.dataObserver) } catch (_: Throwable) {}
            rv.addItemDecoration(deco)
        }
        rv.addOnChildAttachStateChangeListener(
            object : androidx.recyclerview.widget.RecyclerView.OnChildAttachStateChangeListener {
                override fun onChildViewAttachedToWindow(view: View) = styleRow(view)
                override fun onChildViewDetachedFromWindow(view: View) {}
            }
        )
        for (i in 0 until rv.childCount) styleRow(rv.getChildAt(i))
        rv.invalidate()
    }

    /// 行本身不再自带卡片，只负责文字色；卡由 [GroupCardDecoration] 按组统一画
    private fun styleRow(view: View) {
        try {
            val theme = com.dadashurufa.ime.shell.data.theme.ThemeManager.activeTheme
            // 上一版残留的行级卡必须清掉，否则会和分组卡叠成两层
            view.background = null
            view.findViewById<android.widget.TextView>(android.R.id.title)
                ?.setTextColor(theme.keyTextColor)
            view.findViewById<android.widget.TextView>(android.R.id.summary)
                ?.setTextColor(withAlpha(theme.keyTextColor, 0xB0))
        } catch (_: Throwable) {
        }
    }

    /**
     * 分组玻璃卡：按 `Preference.parent` 分组，一组一张圆角卡 + 组内分隔线。
     *
     * 用 `ItemDecoration` 而不是给每行设背景，是因为"组"这个概念只在 adapter 里有：
     * 只有拿到每个位置对应的 Preference 才能知道它属于哪个 `PreferenceGroup`，
     * 单个 View 自己看不出来。绘制在 onDraw（子视图之前），所以卡在内容下面。
     */
    private inner class GroupCardDecoration(
        private val rv: androidx.recyclerview.widget.RecyclerView
    ) : androidx.recyclerview.widget.RecyclerView.ItemDecoration() {

        private val fillPaint = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG)
        private val strokePaint = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG)
        private val dividerPaint = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG)
        private val rect = android.graphics.RectF()
        // 【v400 卡顿修复】位置→分组号原先在 onDraw 里每帧用反射 getItem 重建 O(N) HashMap，
        // 设置页条目多时滚动掉帧。改为缓存，只在 adapter 数据变化时失效重算。
        private var cachedGroupOfPos: HashMap<Int, Int?>? = null
        private var cachedAdapter: androidx.recyclerview.widget.RecyclerView.Adapter<*>? = null
        private var cachedItemCount = -1
        private var getItemMethod: java.lang.reflect.Method? = null
        val dataObserver = object : androidx.recyclerview.widget.RecyclerView.AdapterDataObserver() {
            override fun onChanged() { cachedGroupOfPos = null }
            override fun onItemRangeChanged(positionStart: Int, itemCount: Int) { cachedGroupOfPos = null }
            override fun onItemRangeInserted(positionStart: Int, itemCount: Int) { cachedGroupOfPos = null }
            override fun onItemRangeRemoved(positionStart: Int, itemCount: Int) { cachedGroupOfPos = null }
            override fun onItemRangeMoved(fromPosition: Int, toPosition: Int, itemCount: Int) { cachedGroupOfPos = null }
        }

        override fun onDraw(
            c: android.graphics.Canvas,
            parent: androidx.recyclerview.widget.RecyclerView,
            state: androidx.recyclerview.widget.RecyclerView.State
        ) {
            try {
                val theme = com.dadashurufa.ime.shell.data.theme.ThemeManager.activeTheme
                if (!theme.glass || parent.childCount == 0) return
                val adapter = parent.adapter ?: return
                val inset = dp2px(8f).toFloat()
                val radius = dp2px(16f).toFloat()

                fillPaint.color = withAlpha(shiftRgb(theme.keyboardColor, 16), 0x42)
                strokePaint.color = withAlpha(theme.keyTextColor, 0x26)
                strokePaint.style = android.graphics.Paint.Style.STROKE
                strokePaint.strokeWidth = dp2px(1f).toFloat()
                dividerPaint.color = withAlpha(theme.keyTextColor, 0x1F)

                // 位置 → 分组号。分组号用「该分组标题的行号」标识；
                // 不能只看 `Preference.parent`：本项目的设置页把标题和条目**平铺**在同一屏里
                // （`ManagedPreferenceCategory.createUi` 逐条 addPreference，标题只是另一个
                // PreferenceCategory），它们的 parent 全是同一个 PreferenceScreen，
                // 按 parent 分组会把整页并成一张卡，看上去像"卡片没了"。
                val groupOfPos =
                    cachedGroupOfPos?.takeIf { cachedAdapter === adapter && cachedItemCount == adapter.itemCount }
                        ?: run {
                            if (cachedAdapter !== adapter) getItemMethod = null
                            groupIndex(adapter).also {
                                cachedGroupOfPos = it
                                cachedAdapter = adapter
                                cachedItemCount = adapter.itemCount
                            }
                        }

                // 把可见行按所属分组归并成纵向区间
                val groups = LinkedHashMap<Int, IntArray>() // groupKey -> [top, bottom]
                val rowsOfGroup = LinkedHashMap<Int, MutableList<View>>()
                for (i in 0 until parent.childCount) {
                    val child = parent.getChildAt(i) ?: continue
                    val pos = parent.getChildAdapterPosition(child)
                    if (pos == androidx.recyclerview.widget.RecyclerView.NO_POSITION) continue
                    val key = groupOfPos[pos] ?: continue // null = 组标题本身，不画卡
                    val span = groups.getOrPut(key) { intArrayOf(child.top, child.bottom) }
                    span[0] = minOf(span[0], child.top)
                    span[1] = maxOf(span[1], child.bottom)
                    rowsOfGroup.getOrPut(key) { mutableListOf() }.add(child)
                }

                for ((key, span) in groups) {
                    rect.set(
                        inset,
                        (span[0] + dp2px(1f)).toFloat(),
                        parent.width - inset,
                        (span[1] - dp2px(1f)).toFloat()
                    )
                    c.drawRoundRect(rect, radius, radius, fillPaint)
                    c.drawRoundRect(rect, radius, radius, strokePaint)
                    // 组内分隔：只画在相邻两行之间，且左侧留出文字起始位
                    val rows = rowsOfGroup[key] ?: continue
                    rows.sortBy { it.top }
                    for (k in 0 until rows.size - 1) {
                        val y = rows[k].bottom.toFloat()
                        c.drawLine(
                            rect.left + dp2px(16f),
                            y,
                            rect.right - dp2px(12f),
                            y,
                            dividerPaint
                        )
                    }
                }
            } catch (_: Throwable) {
            }
        }

        /**
         * 每个 adapter 位置属于哪个分组（值 = 该组标题的位置；`null` = 标题行本身）。
         * 平铺布局（标题与条目同层）和嵌套布局（条目 parent 是标题）都按"顺序"处理，
         * 不依赖 parent 关系——本项目的设置页两种都有。
         */
        private fun groupIndex(
            adapter: androidx.recyclerview.widget.RecyclerView.Adapter<*>
        ): HashMap<Int, Int?> {
            val out = HashMap<Int, Int?>()
            var cur: Int = -1
            val n = adapter.itemCount
            for (pos in 0 until n) {
                val item = itemAt(adapter, pos) ?: continue
                if (item is androidx.preference.PreferenceCategory) {
                    cur = pos
                    out[pos] = null // 标题行不画卡
                    continue
                }
                if (item is androidx.preference.PreferenceGroup) continue
                out[pos] = cur
            }
            return out
        }

        private fun itemAt(
            adapter: androidx.recyclerview.widget.RecyclerView.Adapter<*>,
            pos: Int
        ): Any? = try {
            val m = getItemMethod
                ?: adapter.javaClass.getMethod("getItem", java.lang.Integer.TYPE).also { getItemMethod = it }
            m.invoke(adapter, pos)
        } catch (_: Throwable) {
            null
        }
    }

    /// 替换 alpha、保留 RGB
    private fun withAlpha(color: Int, alpha: Int): Int =
        (color and 0x00FFFFFF) or ((alpha.coerceIn(0, 255)) shl 24)

    /// 主题切换后：窗口底 + 已挂上的列表逐行重刷
    private fun refreshGlass() {
        try {
            val base = com.dadashurufa.ime.shell.data.theme.ThemeManager.activeTheme.keyboardColor
            val g = android.graphics.drawable.GradientDrawable(
                android.graphics.drawable.GradientDrawable.Orientation.TOP_BOTTOM,
                intArrayOf(
                    withAlpha(shiftRgb(base, 12), 0x9C),
                    withAlpha(base, 0x8A),
                    withAlpha(shiftRgb(base, -14), 0x9C)
                )
            )
            window.setBackgroundDrawable(g)
            findViewById<View>(android.R.id.content)?.background = g
            decoratedLists.forEach { rv ->
                for (i in 0 until rv.childCount) styleRow(rv.getChildAt(i))
                // 分组卡是画出来的（不是每行一个背景），换主题必须重绘一次
                rv.invalidate()
            }
        } catch (_: Throwable) {
        }
    }

    fun onclick(view: View) {
        when (view.id){
            R.id.privacy_policy_sure -> {
                navController.navigateUp()
                AppPrefs.getInstance().internal.privacyPolicySure.setValue(true)
                if (SetupActivity.shouldShowUp()) {
                    startActivity<SetupActivity>()
                }
            }
            R.id.privacy_policy_cancel ->{
                navController.navigateUp()
            }
        }
    }
}

class LauncherActivity : WebSettingsActivity()