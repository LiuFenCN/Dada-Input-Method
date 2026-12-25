package com.dadashurufa.ime.engine

/**
 * Emoji / 颜文字候选（E4）。
 * 按当前输入缓冲（小写拼音或英文）精确匹配关键字，返回对应 emoji / 颜文字。
 * 由 DecoderEngine 注入到候选尾部，不打断中文解码候选；点击直接上屏、不污染个人词库。
 */
object EmojiStore {
    // keyword(小写) -> emoji / 颜文字列表
    private val map: Map<String, List<String>> = mapOf(
        // 情绪
        "xiao" to listOf("😊", "🙂"),
        "ku" to listOf("😢", "😭"),
        "shengqi" to listOf("😡"),
        "fen" to listOf("😠"),
        "ai" to listOf("😍"),
        "xi" to listOf("😘"),
        "ha" to listOf("😄"),
        "da" to listOf("😃"),
        "le" to listOf("😁"),
        "cool" to listOf("😎"),
        "shui" to listOf("😴"),
        "think" to listOf("🤔"),
        "surprise" to listOf("😲"),
        "bishi" to listOf("(￣_,￣ )"),
        "hehe" to listOf("ヽ(○´∀`)ﾉ"),
        "doubt" to listOf("(´･_･`)"),
        "shy" to listOf("(✿◡‿◡)"),
        // 与 Windows 端 Rust DEFAULT_EMOJI 对齐的常用拼音键
        "haha" to listOf("😂", "😆", "(≧∇≦)ﾉ", "٩(๑´3｀๑)۶"),
        "xixi" to listOf("😄", "(๑•̀ㅂ•́)و✧"),
        "nanguo" to listOf("😔", "(´･_･`)"),
        "zan" to listOf("👍", "(๑•̀ㅂ•́)و✧"),
        "cuo" to listOf("❌", "(ㆆ_ㆆ)"),
        "jiayou" to listOf("💪", "(๑•̀ㅂ•́)و✧"),
        "wuliao" to listOf("😑", "(￣▽￣)"),
        "kexin" to listOf("😢", "(´;ω;`)"),
        "wunai" to listOf("😅", "(￣▽￣*)ゞ"),
        "jingya" to listOf("😲", "(⊙o⊙)"),
        "lihai" to listOf("😎", "(๑•̀ㅂ•́)و✧"),
        // 英文别名
        "smile" to listOf("😊"),
        "laugh" to listOf("😆"),
        "cry" to listOf("😢"),
        "happy" to listOf("😄"),
        "angry" to listOf("😠"),
        "sad" to listOf("😞"),
        "love" to listOf("❤️"),
        "heart" to listOf("💗"),
        // 心 / 喜欢
        "xin" to listOf("❤️"),
        "xinxin" to listOf("💕"),
        "xihuan" to listOf("💗"),
        "aiqing" to listOf("💞"),
        "rose" to listOf("🌹"),
        // 自然
        "yue" to listOf("🌙"),
        "yueliang" to listOf("🌙"),
        "taiyang" to listOf("☀️"),
        "yang" to listOf("☀️"),
        "sun" to listOf("☀️"),
        "moon" to listOf("🌙"),
        "star" to listOf("⭐"),
        "xingxing" to listOf("⭐"),
        "xing" to listOf("⭐"),
        "caihong" to listOf("🌈"),
        "shu" to listOf("🌳"),
        "dashu" to listOf("🌲"),
        "hua" to listOf("🌸"),
        "huahua" to listOf("🌺"),
        "flower" to listOf("🌸"),
        "tree" to listOf("🌲"),
        "yun" to listOf("☁️"),
        "xiayu" to listOf("🌧️"),
        "rain" to listOf("🌧️"),
        "xue" to listOf("❄️"),
        "bing" to listOf("🧊"),
        "feng" to listOf("🌬️"),
        // 动物
        "gou" to listOf("🐶"),
        "mao" to listOf("🐱"),
        "yu" to listOf("🐟"),
        "niao" to listOf("🐦"),
        "ji" to listOf("🐔"),
        "zhu" to listOf("🐷"),
        "niu" to listOf("🐮"),
        "yang2" to listOf("🐑"),
        "ma" to listOf("🐴"),
        "tu" to listOf("🐰"),
        "shizi" to listOf("🦁"),
        "hu" to listOf("🐯"),
        "xiong" to listOf("🐻"),
        "cat" to listOf("🐱"),
        "dog" to listOf("🐶"),
        // 人
        "ren" to listOf("🧑"),
        "nv" to listOf("👩"),
        "nan" to listOf("👨"),
        "haizi" to listOf("🧒"),
        // 物体 / 科技
        "shijie" to listOf("🌍"),
        "diqiu" to listOf("🌍"),
        "diannao" to listOf("💻"),
        "shouji" to listOf("📱"),
        "dianhua" to listOf("☎️"),
        "phone" to listOf("📱"),
        "youjian" to listOf("📧"),
        "shijian" to listOf("⏰"),
        "naozhong" to listOf("⏰"),
        "qian" to listOf("💰"),
        "jinbi" to listOf("🪙"),
        "money" to listOf("💰"),
        "fan" to listOf("🍚"),
        "chi" to listOf("🍽️"),
        "food" to listOf("🍔"),
        "burger" to listOf("🍔"),
        "coffee" to listOf("☕"),
        "beer" to listOf("🍺"),
        "wine" to listOf("🍷"),
        "tea" to listOf("🍵"),
        "cake" to listOf("🎂"),
        "birthday" to listOf("🎂"),
        "shu2" to listOf("📚"),
        "book" to listOf("📖"),
        "deng" to listOf("💡"),
        "che" to listOf("🚗"),
        "qiche" to listOf("🚗"),
        "feiji" to listOf("✈️"),
        "huoche" to listOf("🚄"),
        "fangzi" to listOf("🏠"),
        "jia" to listOf("🏠"),
        // 活动
        "qiu" to listOf("⚽"),
        "zuqiu" to listOf("⚽"),
        "lanqiu" to listOf("🏀"),
        "ge" to listOf("🎵"),
        "yinyue" to listOf("🎶"),
        "dianying" to listOf("🎬"),
        "zhaopian" to listOf("📷"),
        "pai" to listOf("📸"),
        "gift" to listOf("🎁"),
        "present" to listOf("🎁"),
        "party" to listOf("🎉"),
        "win" to listOf("🏆"),
        "thumb" to listOf("👍"),
        "good" to listOf("👍"),
        "ok" to listOf("👌"),
        "punch" to listOf("👊"),
        "hand" to listOf("✋"),
        "clap" to listOf("👏"),
        "water" to listOf("💧"),
        "fire" to listOf("🔥"),
    )

    /**
     * 匹配当前输入缓冲（小写拼音/英文）对应的 emoji / 颜文字。
     * - 先归一化（去撇号/空格，兼容全拼 "ni'hao" 与九键组字串 "ha ha"）；
     * - 精确命中任意关键词都返回；
     * - 前缀命中仅允许 len>=3 的关键词（如 hahaha 命中 haha），避免 "ai"/"ha" 这类
     *   短键污染 "aixue"/"haha" 等正常拼音输入（与 Windows 端 dict.rs::emoji_match 一致）。
     */
    fun match(query: String): List<String> {
        val q = query.lowercase().replace("'", "").replace(" ", "")
        if (q.isEmpty()) return emptyList()
        map[q]?.let { return it }
        var best: List<String>? = null
        var bestLen = -1
        for ((k, v) in map) {
            if (k.length >= 3 && q.startsWith(k) && k.length > bestLen) {
                best = v
                bestLen = k.length
            }
        }
        return best ?: emptyList()
    }
}
