package com.dadashurufa.ime.engine

import ai.onnxruntime.OnnxTensor
import ai.onnxruntime.OrtEnvironment
import ai.onnxruntime.OrtSession
import android.content.Context
import android.os.SystemClock
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.nio.FloatBuffer
import java.nio.LongBuffer
import java.nio.charset.StandardCharsets
import java.text.Normalizer
import java.util.Locale
import java.util.regex.Pattern

/**
 * 手机端 ONNX Runtime 接入桥（bge-small-zh / Qwen3-Embedding 本地语义模型）。
 *
 * 模型随 APK 放在 assets/models/<name>/，首次使用解包到 app filesDir/models/<name>/；
 * 真机 benchmark 由 ValidationActivity 的 model_bench extra 触发，结果写到
 * Android/data/com.dadashurufa.ime/files/bench/bench_<name>.json 并打 ModelBench 日志。
 * 所有异常均返回可读 JSON，不影响输入法主流程。
 */
object OnnxRuntimeBridge {
    private const val TAG = "ModelBench"

    private data class Spec(
        val key: String,
        val assetName: String,
        val modelAsset: String,
        val tokenizerAsset: String,
        val maxLen: Int,
        val reps: Int,
    )

    private val SPECS = mapOf(
        "bge" to Spec("bge", "bge", "model_int8.onnx", "tokenizer.json", 512, 10),
        "qwen3" to Spec("qwen3", "qwen3", "model_quantized.onnx", "tokenizer.json", 2048, 5),
    )

    fun bundledModelNames(): List<String> = SPECS.keys.toList()

    fun runtimeInfo(): String = try {
        val env = OrtEnvironment.getEnvironment()
        "ok|version=${env.getVersion()}|providers=${OrtEnvironment.getAvailableProviders().joinToString(",")}"
    } catch (t: Throwable) {
        "error|${t.javaClass.simpleName}:${t.message}"
    }

    /** 加载模型并返回输入/输出节点名，用于确认模型能被手机端 ONNX Runtime 正常打开。 */
    fun probeModel(modelPath: String): String {
        var session: OrtSession? = null
        return try {
            val f = File(modelPath)
            if (!f.isFile) return "error|missing:${f.absolutePath}"
            val env = OrtEnvironment.getEnvironment()
            val opts = OrtSession.SessionOptions()
            val threads = Runtime.getRuntime().availableProcessors().coerceIn(1, 4)
            opts.setIntraOpNumThreads(threads)
            opts.setOptimizationLevel(OrtSession.SessionOptions.OptLevel.ALL_OPT)
            val s: OrtSession = env.createSession(f.absolutePath, opts)
            session = s
            val inputs = s.getInputNames().joinToString(",")
            val outputs = s.getOutputNames().joinToString(",")
            "ok|size=${f.length()}|inputs=$inputs|outputs=$outputs"
        } catch (t: Throwable) {
            "error|${t.javaClass.simpleName}:${t.message}"
        } finally {
            try { session?.close() } catch (_: Throwable) {}
        }
    }

    const val QWEN_MODEL_BYTES = 613_527_631L
    const val QWEN_TOKENIZER_BYTES = 11_423_705L
    const val BGE_MODEL_BYTES = 23_903_394L
    const val BGE_TOKENIZER_BYTES = 439_125L

    /** 检查 assets 里是否带了模型；不触发解包。Qwen 改为按需下载，不再随包。 */
    fun hasBundledModel(context: Context, key: String): Boolean {
        val spec = SPECS[key] ?: return false
        if (key == "qwen3") return false
        return try {
            context.assets.open("models/${spec.assetName}/${spec.modelAsset}").use { true }
        } catch (_: Throwable) {
            false
        }
    }

    /** 模型是否可用：bge 看内置 assets，qwen3 看应用私有目录里是否已下载完整文件。 */
    fun isModelAvailable(context: Context, key: String): Boolean {
        val spec = SPECS[key] ?: return false
        if (key == "qwen3") {
            val dir = File(context.filesDir, "models/qwen3")
            return File(dir, spec.modelAsset).length() == QWEN_MODEL_BYTES &&
                File(dir, spec.tokenizerAsset).length() == QWEN_TOKENIZER_BYTES
        }
        return hasBundledModel(context, key)
    }

    fun modelDir(context: Context, key: String): File {
        val spec = SPECS[key] ?: SPECS.getValue("bge")
        return File(context.filesDir, "models/${spec.assetName}")
    }

    /** bge：从 assets 解包到私有目录（长度一致则复用）；qwen3：只读私有目录里的按需下载文件。 */
    private fun ensureModelFiles(context: Context, spec: Spec): Pair<File, File> {
        val dir = File(context.filesDir, "models/${spec.assetName}")
        if (!dir.exists()) dir.mkdirs()
        val model = File(dir, spec.modelAsset)
        val tok = File(dir, spec.tokenizerAsset)
        if (spec.key == "qwen3") {
            if (!isModelAvailable(context, "qwen3")) {
                throw IllegalStateException("qwen3 模型尚未下载（请在 设置 → 本地 AI 中下载）")
            }
            return Pair(model, tok)
        }
        val copiedModel = copyAssetIfNeeded(context, "models/${spec.assetName}/${spec.modelAsset}", model)
        val copiedTok = copyAssetIfNeeded(context, "models/${spec.assetName}/${spec.tokenizerAsset}", tok)
        return Pair(copiedModel, copiedTok)
    }

    private fun copyAssetIfNeeded(context: Context, assetPath: String, dst: File): File {
        val expected = try {
            context.assets.open(assetPath).use { it.available().toLong() }
        } catch (_: Throwable) {
            -1L
        }
        if (dst.isFile && expected > 0 && dst.length() == expected) return dst
        dst.parentFile?.mkdirs()
        context.assets.open(assetPath).use { input ->
            dst.outputStream().use { out -> input.copyTo(out, 1 shl 20) }
        }
        return dst
    }

    // ---------------------------------------------------------------------
    // Tokenizers (pure Kotlin，读取 HuggingFace tokenizer.json)
    // ---------------------------------------------------------------------

    private interface Encoder {
        fun encode(text: String, maxLen: Int): LongArray
        fun count(text: String, maxLen: Int): Int = encode(text, maxLen).size
    }

    /** BERT WordPiece（bge-small-zh-v1.5）：CJK/punct 单字切分、无小写、[CLS]/[SEP]。 */
    private class BertWordPieceEncoder(tokFile: File) : Encoder {
        private val vocab = HashMap<String, Int>()
        private val clsId: Int
        private val sepId: Int
        private val unkId: Int

        init {
            val root = JSONObject(tokFile.readText(StandardCharsets.UTF_8))
            val v = root.getJSONObject("model").getJSONObject("vocab")
            val it = v.keys()
            while (it.hasNext()) {
                val k = it.next()
                vocab[k] = v.getInt(k)
            }
            clsId = vocab["[CLS]"] ?: 101
            sepId = vocab["[SEP]"] ?: 102
            unkId = vocab["[UNK]"] ?: 100
        }

        private fun isCjk(cp: Int): Boolean =
            (cp in 0x4E00..0x9FFF) || (cp in 0x3400..0x4DBF) ||
                (cp in 0x20000..0x2A6DF) || (cp in 0x2A700..0x2B73F) ||
                (cp in 0x2B740..0x2B81F) || (cp in 0x2B820..0x2CEAF) ||
                (cp in 0xF900..0xFAFF) || (cp in 0x2F800..0x2FA1F)

        private fun isPunct(cp: Int): Boolean {
            if ((cp in 33..47) || (cp in 58..64) || (cp in 91..96) || (cp in 123..126)) return true
            return when (Character.getType(cp)) {
                Character.CONNECTOR_PUNCTUATION.toInt(),
                Character.DASH_PUNCTUATION.toInt(),
                Character.START_PUNCTUATION.toInt(),
                Character.END_PUNCTUATION.toInt(),
                Character.INITIAL_QUOTE_PUNCTUATION.toInt(),
                Character.FINAL_QUOTE_PUNCTUATION.toInt(),
                Character.OTHER_PUNCTUATION.toInt() -> true
                else -> false
            }
        }

        private fun normalize(text: String): String {
            val sb = StringBuilder(text.length + 16)
            var i = 0
            while (i < text.length) {
                val cp = text.codePointAt(i)
                i += Character.charCount(cp)
                if (cp == 0 || cp == 0xFFFD) continue
                if (cp == '\t'.code || cp == '\n'.code || cp == '\r'.code || Character.getType(cp) == Character.CONTROL.toInt()) {
                    if (cp == '\t'.code || cp == '\n'.code || cp == '\r'.code || cp == ' '.code) sb.append(' ')
                    continue
                }
                if (Character.isWhitespace(cp)) {
                    sb.append(' ')
                } else if (isCjk(cp)) {
                    sb.append(' ').appendCodePoint(cp).append(' ')
                } else {
                    sb.appendCodePoint(cp)
                }
            }
            return sb.toString()
        }

        private fun preTokenize(text: String): List<String> {
            val out = ArrayList<String>()
            val norm = normalize(text)
            val cur = StringBuilder()
            fun flush() {
                if (cur.isNotEmpty()) {
                    out.add(cur.toString())
                    cur.setLength(0)
                }
            }
            var i = 0
            while (i < norm.length) {
                val cp = norm.codePointAt(i)
                i += Character.charCount(cp)
                if (cp == ' '.code || Character.isWhitespace(cp)) {
                    flush()
                } else if (isCjk(cp) || isPunct(cp)) {
                    flush()
                    out.add(String(Character.toChars(cp)))
                } else {
                    cur.appendCodePoint(cp)
                }
            }
            flush()
            return out
        }

        override fun encode(text: String, maxLen: Int): LongArray {
            val pieces = ArrayList<Int>(minOf(maxLen, 64))
            pieces.add(clsId)
            outer@ for (tok in preTokenize(text)) {
                if (tok.length > 100) {
                    if (pieces.size >= maxLen - 1) break
                    pieces.add(unkId)
                    continue
                }
                var start = 0
                val ids = ArrayList<Int>()
                while (start < tok.length) {
                    var end = tok.length
                    var subId: Int? = null
                    while (start < end) {
                        var sub = tok.substring(start, end)
                        if (start > 0) sub = "##" + sub
                        val id = vocab[sub]
                        if (id != null) {
                            subId = id
                            break
                        }
                        end--
                    }
                    if (subId == null) {
                        ids.clear()
                        ids.add(unkId)
                        break
                    }
                    ids.add(subId)
                    start = end
                }
                for (id in ids) {
                    if (pieces.size >= maxLen - 1) break@outer
                    pieces.add(id)
                }
            }
            pieces.add(sepId)
            return LongArray(pieces.size) { pieces[it].toLong() }
        }
    }

    /** Qwen3 GPT2 风格 byte-level BPE。 */
    private class QwenBpeEncoder(tokFile: File) : Encoder {
        private val vocab = HashMap<String, Int>(160000)
        private val ranks = HashMap<String, Int>(160000)
        private val byteToChar = HashMap<Int, Char>(256)
        private val pat = Pattern.compile(
            "(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\\r\\n\\p{L}\\p{N}]?\\p{L}+|\\p{N}| ?[^\\s\\p{L}\\p{N}]+[\\r\\n]*|\\s*[\\r\\n]+|\\s+(?!\\S)|\\s+"
        )

        init {
            val root = JSONObject(tokFile.readText(StandardCharsets.UTF_8))
            val m = root.getJSONObject("model")
            val v = m.getJSONObject("vocab")
            val it = v.keys()
            while (it.hasNext()) {
                val k = it.next()
                vocab[k] = v.getInt(k)
            }
            val merges = m.getJSONArray("merges")
            for (i in 0 until merges.length()) {
                val pair = merges.get(i)
                val key: String = when (pair) {
                    is JSONArray -> pair.getString(0) + "\u0000" + pair.getString(1)
                    else -> pair.toString().replace(' ', '\u0000')
                }
                ranks[key] = i
            }
            // GPT-2 bytes_to_unicode
            val bs = ArrayList<Int>()
            for (b in 33..126) bs.add(b)
            for (b in 161..172) bs.add(b)
            for (b in 174..255) bs.add(b)
            val cs = bs.toMutableList()
            var n = 0
            for (b in 0..255) {
                if (!bs.contains(b)) {
                    bs.add(b)
                    cs.add(256 + n)
                    n++
                }
            }
            for (i in bs.indices) byteToChar[bs[i]] = cs[i].toChar()
        }

        private fun bpe(piece: String): List<Int> {
            if (piece.isEmpty()) return emptyList()
            var parts = ArrayList<String>(piece.length)
            for (ch in piece) parts.add(ch.toString())
            while (parts.size > 1) {
                var bestRank = Int.MAX_VALUE
                var bestPos = -1
                var bestKey: String? = null
                for (i in 0 until parts.size - 1) {
                    val key = parts[i] + "\u0000" + parts[i + 1]
                    val r = ranks[key]
                    if (r != null && r < bestRank) {
                        bestRank = r
                        bestPos = i
                        bestKey = key
                    }
                }
                if (bestPos < 0 || bestKey == null) break
                val merged = parts[bestPos] + parts[bestPos + 1]
                val next = ArrayList<String>(parts.size - 1)
                var i = 0
                while (i < parts.size) {
                    if (i < parts.size - 1 && parts[i] == parts[bestPos] && parts[i + 1] == parts[bestPos + 1]) {
                        next.add(merged)
                        i += 2
                    } else {
                        next.add(parts[i])
                        i++
                    }
                }
                parts = next
            }
            val out = ArrayList<Int>(parts.size)
            for (p in parts) out.add(vocab[p] ?: 0)
            return out
        }

        private fun byteEncode(s: String): String {
            val bytes = s.toByteArray(StandardCharsets.UTF_8)
            val sb = StringBuilder(bytes.size)
            for (b in bytes) sb.append(byteToChar[b.toInt() and 0xFF]!!)
            return sb.toString()
        }

        override fun encode(text: String, maxLen: Int): LongArray {
            val norm = Normalizer.normalize(text, Normalizer.Form.NFC)
            val out = ArrayList<Int>(64)
            val matcher = pat.matcher(norm)
            outer@ while (matcher.find()) {
                val piece = matcher.group()
                for (id in bpe(byteEncode(piece))) {
                    if (out.size >= maxLen - 1) break@outer
                    out.add(id)
                }
            }
            if (out.size >= maxLen) out.subList(maxLen - 1, out.size).clear()
            out.add(151643) // <|endoftext|>
            return LongArray(out.size) { out[it].toLong() }
        }
    }

    // ---------------------------------------------------------------------
    // Inference / benchmark
    // ---------------------------------------------------------------------

    private fun median(a: List<Double>): Double {
        val s = a.sorted()
        val n = s.size
        return if (n % 2 == 1) s[n / 2] else (s[n / 2 - 1] + s[n / 2]) / 2.0
    }

    private fun cosine(a: FloatArray, b: FloatArray): Double {
        var dot = 0.0
        var na = 0.0
        var nb = 0.0
        for (i in a.indices) {
            dot += a[i].toDouble() * b[i].toDouble()
            na += a[i].toDouble() * a[i].toDouble()
            nb += b[i].toDouble() * b[i].toDouble()
        }
        return dot / (Math.sqrt(na) * Math.sqrt(nb) + 1e-12)
    }

    private class Embedder(private val env: OrtEnvironment, private val session: OrtSession, val dim: Int) {
        val inputNames: Set<String> = session.inputNames
        private val isQwen = inputNames.any { it.startsWith("past_key_values.") }
        private val qwenHeadDim = 128
        private val qwenKvHeads = 8

        fun embed(ids: LongArray): FloatArray {
            val n = ids.size
            val shape = longArrayOf(1, n.toLong())
            val tensors = ArrayList<OnnxTensor>(8)
            try {
                val tokens = OnnxTensor.createTensor(env, LongBuffer.wrap(ids), shape)
                tensors.add(tokens)
                val maskValues = LongArray(n) { 1L }
                val maskShape = if (isQwen) longArrayOf(1, n.toLong()) else shape
                tensors.add(OnnxTensor.createTensor(env, LongBuffer.wrap(maskValues), maskShape))
                if (inputNames.contains("token_type_ids")) {
                    tensors.add(OnnxTensor.createTensor(env, LongBuffer.wrap(LongArray(n)), shape))
                }
                if (inputNames.contains("position_ids")) {
                    val pos = LongArray(n) { it.toLong() }
                    tensors.add(OnnxTensor.createTensor(env, LongBuffer.wrap(pos), shape))
                }
                val feed = HashMap<String, OnnxTensor>()
                feed["input_ids"] = tensors[0]
                feed["attention_mask"] = tensors[1]
                for (t in tensors) {
                    when (t) {
                        tensors[0] -> feed["input_ids"] = t
                        tensors[1] -> feed["attention_mask"] = t
                    }
                }
                if (inputNames.contains("token_type_ids")) {
                    feed["token_type_ids"] = tensors[2]
                }
                if (inputNames.contains("position_ids")) {
                    feed["position_ids"] = tensors[tensors.size - 1]
                }
                if (isQwen) {
                    val emptyShape = longArrayOf(1, qwenKvHeads.toLong(), 0, qwenHeadDim.toLong())
                    for (name in inputNames) {
                        if (name.startsWith("past_key_values.")) {
                            val t = OnnxTensor.createTensor(env, FloatBuffer.allocate(0), emptyShape)
                            tensors.add(t)
                            feed[name] = t
                        }
                    }
                }
                session.run(feed).use { result ->
                    val out = result.get(0).value
                    val batch = (out as Array<*>)[0] as Array<*>
                    if (isQwen) {
                        return (batch[n - 1] as FloatArray).copyOf()
                    }
                    val pooled = FloatArray(dim)
                    var cnt = 0
                    for (i in 0 until n) {
                        val row = batch[i] as FloatArray
                        for (d in 0 until dim) pooled[d] += row[d]
                        cnt++
                    }
                    val inv = 1f / maxOf(cnt, 1)
                    var norm = 0.0
                    for (d in 0 until dim) {
                        pooled[d] *= inv
                        norm += pooled[d].toDouble() * pooled[d].toDouble()
                    }
                    val invNorm = (1.0 / Math.sqrt(norm + 1e-12)).toFloat()
                    for (d in 0 until dim) pooled[d] *= invNorm
                    return pooled
                }
            } finally {
                for (t in tensors) {
                    try { t.close() } catch (_: Throwable) {}
                }
            }
        }
    }

    /**
     * 真机端到端 benchmark：解包 + 加载 + 6 组语义相似度 + 短/长句延迟。
     * 返回 JSON 字符串（同时写入 bench_<key>.json）。
     */
    fun runBenchmark(context: Context, key: String): String {
        val spec = SPECS[key] ?: return JSONObject().put("error", "unknown_model:$key").toString()
        val json = JSONObject()
        json.put("model", key)
        json.put("started_at", System.currentTimeMillis())
        json.put("runtime", runtimeInfo())
        var session: OrtSession? = null
        try {
            val tUnpack = SystemClock.elapsedRealtime()
            val (modelFile, tokFile) = ensureModelFiles(context, spec)
            json.put("install_ms", SystemClock.elapsedRealtime() - tUnpack)
            json.put("model_bytes", modelFile.length())
            json.put("tokenizer_bytes", tokFile.length())
            val tLoad = SystemClock.elapsedRealtime()
            val encoder: Encoder = if (key == "bge") BertWordPieceEncoder(tokFile) else QwenBpeEncoder(tokFile)
            val env = OrtEnvironment.getEnvironment()
            val opts = OrtSession.SessionOptions()
            val threads = Runtime.getRuntime().availableProcessors().coerceIn(1, 4)
            opts.setIntraOpNumThreads(threads)
            opts.setOptimizationLevel(OrtSession.SessionOptions.OptLevel.ALL_OPT)
            session = env.createSession(modelFile.absolutePath, opts)
            val dim = if (key == "bge") 512 else 1024
            val embedder = Embedder(env, session, dim)
            json.put("load_ms", SystemClock.elapsedRealtime() - tLoad)
            json.put("threads", threads)
            json.put("inputs", JSONArray(session.inputNames.toList()))

            fun embedText(text: String): FloatArray {
                val ids = encoder.encode(text, spec.maxLen)
                return embedder.embed(ids)
            }

            val pairs = listOf(
                Triple("zh_sim", "继续清理脏词条", "清理词库里的脏数据"),
                Triple("zh_unrel", "继续清理脏词条", "今天天气不错"),
                Triple("zh_weather", "我们这里天气不错", "今天外边天气很好"),
                Triple("en_sim", "continue cleaning dirty dictionary entries", "keep cleaning junk entries in the lexicon"),
                Triple("en_unrel", "continue cleaning dirty dictionary entries", "the weather is nice today"),
                Triple("cross_zh_en", "继续清理脏词条", "continue cleaning dirty dictionary entries"),
            )
            val scores = JSONObject()
            for ((name, a, b) in pairs) {
                val va = embedText(a)
                val vb = embedText(b)
                scores.put(name, String.format(Locale.US, "%.4f", cosine(va, vb)).toDouble())
            }
            json.put("scores", scores)

            val short = "我们这里天气不错"
            val long = "继续清理脏词条，把不符合语言表达的词条清理掉，并且避免在打错时被记录下来"
            json.put("tokens_short", encoder.count(short, spec.maxLen))
            json.put("tokens_long", encoder.count(long, spec.maxLen))
            fun benchLatency(text: String, reps: Int): JSONObject {
                embedText(text) // warmup
                val times = ArrayList<Double>(reps)
                for (i in 0 until reps) {
                    val t0 = SystemClock.elapsedRealtimeNanos()
                    embedText(text)
                    times.add((SystemClock.elapsedRealtimeNanos() - t0) / 1_000_000.0)
                }
                val o = JSONObject()
                o.put("median", String.format(Locale.US, "%.2f", median(times)).toDouble())
                o.put("min", String.format(Locale.US, "%.2f", times.minOrNull() ?: 0.0).toDouble())
                o.put("max", String.format(Locale.US, "%.2f", times.maxOrNull() ?: 0.0).toDouble())
                return o
            }
            json.put("latency_short_ms", benchLatency(short, spec.reps))
            json.put("latency_long_ms", benchLatency(long, spec.reps))
            json.put("ok", true)
        } catch (t: Throwable) {
            json.put("ok", false)
            json.put("error", "${t.javaClass.simpleName}: ${t.message}")
        } finally {
            try { session?.close() } catch (_: Throwable) {}
        }
        val outDir = File(context.getExternalFilesDir(null), "bench")
        if (!outDir.exists()) outDir.mkdirs()
        val outFile = File(outDir, "bench_$key.json")
        outFile.writeText(json.toString(2), StandardCharsets.UTF_8)
        json.put("result_file", outFile.absolutePath)
        return json.toString()
    }
}
