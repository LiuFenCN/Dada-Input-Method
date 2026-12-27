package com.dadashurufa.ime.engine.core

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.Typeface
import android.util.Log
import com.dadashurufa.ime.DecoderNative
import java.io.File

/**
 * 手写识别（**自研**，替代搜狗 SDK）。
 *
 * ## 为什么要换掉搜狗
 * 原实现 `System.loadLibrary("handwriting")` 加载搜狗 4 个闭源 `.so`
 * （`libhandwriting` / `libSogouShell` / `libgpen_handwriter` / `libhwInterface`，11.3 MB）
 * + `assets/hw/` 下的模型与授权文件（8.46 MB）；更严重的是它**把授权包名白名单硬编码**为
 * `第三方手写库包名`，本应用不在白名单里，于是原代码用 `ContextWrapper` 覆写
 * `getPackageName()` 去**绕过 license 校验** —— 属"规避技术措施"，闭源商用不能这么带
 * （见 `docs/COMPLIANCE.md`）。
 *
 * ## 现在怎么做的
 * 纯自研**字形模板匹配**，跑在自研 Rust 核里（`ime-core/src/decoder/handwriting.rs`）：
 *
 * ```text
 *   首次（后台线程，结果缓存到 filesDir，之后秒起）
 *     自研词库按字频取前 3500 个单字
 *       -> 用系统字体渲染成 48×48 灰度位图（不打包任何字体文件）
 *       -> DecoderNative.hwLoadTemplates()  -> Rust 计算方向特征常驻
 *   每次手写
 *     笔迹点 [x,y,...,-1,0] -> DecoderNative.hwRecognize() -> topK 候选字
 * ```
 *
 * 对外方法与原搜狗对象**逐一对齐**（init/setProperties/selectInputMode/inputHWPoints/
 * getCandidatesPyComposition/reset/release），因此 `HWEngine`、`HandwritingKeyboard`
 * 不需要任何改动。
 *
 * ⚠️ 精度说明：模板匹配对**工整、笔画分离**的书写可用；潦草连笔明显弱于搜狗那套模型。
 */
object HandWriting {

    /** 归一化栅格边长，必须与 Rust 侧 `handwriting::GRID` 一致。 */
    const val GRID = 64

    /** 模板字数（按字频取前 N）。3500 覆盖日常 99%+ 用字；8.06 MB 位图一次性传给 Rust。 */
    private const val TEMPLATE_CHARS = 3500

    /** 每个模板的特征维数。必须与 Rust `FEAT_DIM`（512 HOG + 64 密度 = 576）一致。 */
    private const val FEAT_DIM = 576

    /** 一次手写返回的候选个数。 */
    private const val TOP_K = 20

    private const val TAG = "HWEngine"

    /** 模板缓存文件版本：**改了渲染方式/GRID/特征 必须递增**，否则会读到旧缓存。 */
    private const val CACHE_VERSION = 4

    /** 数字/字母直识侧通道字符集：移动端手写也要能直接写 0-9、a-z、A-Z。 */
    private const val ASCII_CHARS = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"

    @Volatile
    private var started = false

    @Volatile
    private var ready = false

    /** 上一次构建是否失败。失败允许重试（见 [init]）。 */
    @Volatile
    private var lastFailed = false

    private var lastPoints: IntArray = IntArray(0)

    /**
     * 初始化（幂等）。模板构建放后台线程 —— 3500 字渲染 + 特征提取约 1~3s，
     * 绝不能在主线程做（会卡住输入法首帧）。**本方法恒返回 true**：
     * 自研实现不存在"license 校验失败"这种失败态，模板没好时只是暂时返回空候选。
     *
     * ⚠️ **失败必须允许重试**：`HWEngine` 的 `init{}` 在**类加载**时就调到这里，
     * 那时 `Launcher` 往往还没把词库从 assets 拷完 ⇒ `hwCharSet` 取不到字返回空，
     * 构建线程直接退出。若此时就把 `started` 永久置 true，手写功能就**整局报废**
     * （用户第一次开手写大概率就是这个时序）。故：构建失败不清 `started`（防止并发重复起线程），
     * 但置 `lastFailed`，下次再进来重新起一次。
     */
    fun init(context: Context): Boolean {
        if (!started || lastFailed) {
            synchronized(this) {
                if (!started || lastFailed) {
                    started = true
                    lastFailed = false
                    Thread({ buildTemplates(context.applicationContext) }, "hw-templates").apply {
                        priority = Thread.MIN_PRIORITY
                    }.start()
                }
            }
        }
        return true
    }

    /** 原搜狗"加载配置"接口，自研实现无配置可载，保留空实现以维持调用方兼容。 */
    fun setProperties() {}

    /** 原搜狗"选择识别模式"接口，自研实现只有中文单字一种模式。 */
    fun selectInputMode(mode: Int): Boolean = true

    /** 缓存一笔手写点；真正的识别在 [getCandidatesPyComposition] 里做（与原接口时序一致）。 */
    fun inputHWPoints(iArr: IntArray?): Boolean {
        lastPoints = iArr?.copyOf() ?: IntArray(0)
        return lastPoints.isNotEmpty()
    }

    /**
     * 识别并返回候选。返回结构沿用原搜狗接口：`[0]` 是候选字数组。
     * 模板未就绪或识别失败时返回空数组（`HWEngine` 会显示"无候选"，不会崩）。
     */
    fun getCandidatesPyComposition(): Array<Array<String?>?> {
        val pts = lastPoints
        if (pts.isEmpty()) return arrayOf<Array<String?>?>(emptyArray())
        if (!ready) {
            Log.i(TAG, "自研手写：模板尚未就绪，本次返回空候选")
            return arrayOf<Array<String?>?>(emptyArray())
        }
        val cands: Array<String?> = DecoderNative.hwRecognizeSafe(pts, TOP_K).toTypedArray()
        Log.i(TAG, "自研手写识别 points=${pts.size} -> ${cands.size} 候选 ${cands.take(6).joinToString("")}")
        return arrayOf<Array<String?>?>(cands)
    }

    /** 清空上一笔状态。 */
    fun reset(): Boolean {
        lastPoints = IntArray(0)
        return true
    }

    fun release() {
        reset()
    }

    // ===================== 模板构建 =====================

    private fun buildTemplates(context: Context) {
        val t0 = System.currentTimeMillis()
        try {
            // 【首选】载入手写**神经网络**模型（MobileNetV2 + int8 权重，Apache-2.0，4.1MB）。
            // 它取代字形模板成为主识别路径：同口径评测下潦草档 top1 由 62.9% 提到 93%+。
            // 载入只需读文件 + 解析 JSON（毫秒级），比渲染 3500 字模板（1~3s）快一个量级，
            // 因此成功时**直接返回**，连模板都不必建。
            if (loadModel(context)) {
                // 神经网络只覆盖汉字；额外把 ASCII 字形模板灌进模板槽，作为数字/字母直识侧通道
                val asciiOk = loadAsciiTemplates()
                ready = true
                Log.i(TAG, "自研手写：神经网络模型就绪 用时=${System.currentTimeMillis() - t0}ms asciiTemplates=$asciiOk")
                return
            }
            Log.w(TAG, "自研手写：神经网络模型不可用，回退字形模板匹配")

            waitDecoderReady()
            val baseChars = DecoderNative.hwCharSetSafe(TEMPLATE_CHARS)
            val baseN = baseChars.length
            if (baseN == 0) {
                lastFailed = true
                Log.e(TAG, "自研手写：词库未就绪，取不到模板字集（hwCharSet 为空），等待下次重试")
                return
            }
            // 回退模板路径同样并入 ASCII 模板：数字/字母与汉字一起匹配
            val chars = baseChars + ASCII_CHARS
            val n = chars.length
            val per = GRID * GRID
            val bitmapCache = File(context.filesDir, "hw_tpl_v${CACHE_VERSION}_${n}_$GRID.bin")
            // 增强特征缓存：Rust 侧 `new_augmented` 把 7 张仿射变体取均值后的特征，直接落盘。
            // 命中它可跳过 7× 特征提取（否则每次冷启动 3500 字约 9s），实现毫秒级热启动。
            val featCache = File(context.filesDir, "hw_feat_v${CACHE_VERSION}_${n}_$GRID.bin")
            val freq = IntArray(n) { i ->
                if (i < baseN) 255 - (i * 200 / baseN.coerceAtLeast(1))
                else if (i - baseN < 10) 215 else 140
            }

            // ① 命中**特征缓存**：直接热启动（最快路径，跳过一切渲染与特征提取）
            if (featCache.exists() && featCache.length() == n.toLong() * FEAT_DIM) {
                val fdata = featCache.readBytes()
                if (DecoderNative.hwLoadFeaturesSafe(chars, fdata, GRID, freq)) {
                    ready = true
                    Log.i(TAG, "自研手写模板：特征缓存热启动 chars=$n 用时=${System.currentTimeMillis() - t0}ms")
                    return
                }
                Log.w(TAG, "自研手写模板：特征缓存载入失败，改为现场构建")
            }

            // ② 取位图：优先位图缓存，否则现场用系统字体渲染（不打包字体文件）
            val bitmaps = if (bitmapCache.exists() && bitmapCache.length() == n.toLong() * per) {
                bitmapCache.readBytes()
            } else {
                val bm = renderGlyphs(chars)
                runCatching { bitmapCache.writeBytes(bm) }
                    .onFailure { Log.w(TAG, "自研手写模板：位图缓存写入失败（不影响使用）", it) }
                bm
            }

            // ③ 构建**增强模板**（Rust 内部 7× 特征提取）+ 把特征缓存到磁盘
            val ok = DecoderNative.hwLoadTemplatesSafe(chars, bitmaps, GRID, freq)
            ready = ok
            Log.i(TAG, "自研手写模板：构建完成 chars=$n ok=$ok 用时=${System.currentTimeMillis() - t0}ms")
            if (ok) {
                DecoderNative.hwExportFeaturesSafe()?.let { feats ->
                    runCatching { featCache.writeBytes(feats) }
                        .onFailure { Log.w(TAG, "自研手写模板：特征缓存写入失败（不影响使用）", it) }
                }
            } else {
                lastFailed = true
            }
        } catch (t: Throwable) {
            lastFailed = true
            Log.e(TAG, "自研手写模板构建异常", t)
        }
    }

    /**
     * 把 0-9 / a-z / A-Z 用系统字体渲染成模板后灌入 Rust 模板槽（不落盘，62 个字耗时极短）。
     * 神经网络推理仍为主路径；Rust 侧只在高置信时把数字/字母候选前置合并。
     */
    private fun loadAsciiTemplates(): Boolean = try {
        val n = ASCII_CHARS.length
        val bitmaps = renderGlyphs(ASCII_CHARS)
        val freq = IntArray(n) { i -> if (i < 10) 230 else 150 }
        val ok = DecoderNative.hwLoadTemplatesSafe(ASCII_CHARS, bitmaps, GRID, freq)
        Log.i(TAG, "自研手写：ASCII 数字/字母模板 chars=$n ok=$ok")
        ok
    } catch (t: Throwable) {
        Log.w(TAG, "自研手写：ASCII 模板加载失败（不影响汉字识别）", t)
        false
    }

    /**
     * 从 `assets/decoder/hw/` 载入手写神经网络模型。返回是否成功（失败则回退字形模板）。
     *
     * 权重读入后由 Rust 侧持有并**保持 int8 不展开**（约 4MB 常驻），推理时才逐层反量化，
     * 避免 16MB 的 fp32 副本。
     */
    private fun loadModel(context: Context): Boolean = try {
        val bin = context.assets.open("decoder/hw/model.bin").use { it.readBytes() }
        val json = context.assets.open("decoder/hw/model.json").use { it.readBytes().decodeToString() }
        val cs = context.assets.open("decoder/hw/charset.json").use { it.readBytes().decodeToString() }
        DecoderNative.hwLoadModelSafe(json, bin, cs)
    } catch (t: Throwable) {
        Log.w(TAG, "自研手写：模型文件读取失败", t)
        false
    }

    /**
     * 等解码器就绪（`hwCharSet` 依赖词库，词库由 `Launcher` 从 assets 拷贝到私有目录，
     * 约数百毫秒到数秒）。本线程是后台低优先级线程，睡眠不影响打字；
     * 最多等 20s，超时按失败处理（由 [init] 的下一次调用重试）。
     */
    private fun waitDecoderReady() {
        var waited = 0
        while (!com.dadashurufa.ime.engine.DecoderEngine.initialized && waited < 20_000) {
            Thread.sleep(200)
            waited += 200
        }
        if (waited > 0) Log.i(TAG, "自研手写：等待解码器就绪 ${waited}ms initialized=${com.dadashurufa.ime.engine.DecoderEngine.initialized}")
    }

    /** 字频档：`chars` 已按字频降序 ⇒ 越靠前档位越高（0..255）。 */
    private fun freqRanks(n: Int): IntArray =
        IntArray(n) { i -> 255 - (i * 255 / n.coerceAtLeast(1)) }

    /**
     * 把每个字渲染成 `GRID×GRID` 灰度图（行优先，取 alpha 通道即覆盖度）。
     * 复用同一个 Bitmap / IntArray，避免 3500 次分配。
     */
    private fun renderGlyphs(chars: String): ByteArray {
        val per = GRID * GRID
        val out = ByteArray(chars.length * per)
        val bmp = Bitmap.createBitmap(GRID, GRID, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bmp)
        val px = IntArray(per)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.WHITE
            textAlign = Paint.Align.CENTER
            typeface = Typeface.create(Typeface.SANS_SERIF, Typeface.NORMAL)
        }
        val bounds = Rect()
        val target = GRID * 0.92f
        val center = GRID / 2f
        for (i in chars.indices) {
            val s = chars[i].toString()
            bmp.eraseColor(0)
            // 量一次以自适应字号：把字形缩放到格子的 92%
            paint.textSize = 100f
            paint.getTextBounds(s, 0, 1, bounds)
            val tw = bounds.width().coerceAtLeast(1)
            val th = bounds.height().coerceAtLeast(1)
            paint.textSize = 100f * minOf(target / tw, target / th)
            val fm = paint.fontMetrics
            val baseY = center - (fm.ascent + fm.descent) / 2f
            canvas.drawText(s, center, baseY, paint)
            bmp.getPixels(px, 0, GRID, 0, 0, GRID, GRID)
            val off = i * per
            for (k in 0 until per) {
                out[off + k] = ((px[k] ushr 24) and 0xFF).toByte()
            }
        }
        bmp.recycle()
        return out
    }
}
