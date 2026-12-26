package com.dadashurufa.ime.engine

// T9 key sequence → pinyin mapping (auto-generated)
// Format: "keyseq:pinyin1|pinyin2|..." per line
object T9PinyinData {
    private const val D0 = """
2:a
3:e
6:o
22:ba|ca
23:ce
24:ai|bi|ci
26:an|ao|bo
28:bu|cu
32:da|fa
33:de
34:di|ei
36:en|fo
37:er
38:du|fu
42:ga|ha
43:ge|he
48:gu|hu
52:ka|la
53:ke|le
54:ji|li
56:lo
58:ju|ku|lu|lv
62:ma|na
63:me|ne
64:mi|ni
66:mo
68:mu|nu|nv|ou
72:pa|sa
73:re|se
74:pi|qi|ri|si
76:po
78:pu|qu|ru|su
82:ta
83:te
84:ti
88:tu
92:wa|ya|za
93:ye|ze
94:xi|yi|zi
96:wo|yo
98:wu|xu|yu|zu
224:bai|cai
226:ban|bao|can|cao
234:bei|cei
236:ben|cen
242:cha
243:bie|che
244:chi
246:bin
248:chu
264:ang
268:cou
284:cui
286:cun|cuo
324:dai
326:dan|dao|fan
334:dei|fei
336:den|fen
342:dia
343:die
348:diu
364:eng
368:dou|fou
384:dui
386:dun|duo
424:gai|hai
426:gan|gao|han|hao
434:gei|hei
436:gen|hen
468:gou|hou
482:gua|hua
484:gui|hui
486:gun|guo|hun|huo
524:kai|lai
526:kan|kao|lan|lao
534:kei|lei
536:ken
542:jia|lia
543:jie|lie
546:jin|lin
548:jiu|liu
568:kou|lou
582:kua
583:jue|lve
584:kui
586:jun|kun|kuo|lun|luo
624:mai|nai
626:man|mao|nan|nao
634:mei|nei
636:men|nen
642:nia
643:mie|nie
646:min|nin
648:miu|niu
668:mou|nou
683:nve
686:nun|nuo
724:pai|sai
726:pan|pao|ran|rao|san|sao
734:pei
736:pen|ren|sen
742:qia|sha
743:pie|qie|she
744:shi
746:pin|qin
748:qiu|shu
768:pou|rou|sou
782:rua
783:que
784:rui|sui
786:qun|run|ruo|sun|suo
824:tai
826:tan|tao
834:tei
843:tie
868:tou
884:tui
886:tun|tuo
924:wai|zai
926:wan|yan|yao|zan|zao
934:wei|zei
936:wen|zen
942:xia|zha
943:xie|zhe
944:zhi
946:xin|yin
948:xiu|zhu
968:you|zou
983:xue|yue
984:zui
986:xun|yun|zun|zuo
2264:bang|cang
2364:beng|ceng
2424:chai
2426:bian|biao|chan|chao
2436:chen
2464:bing
2468:chou
2482:chua
2484:chui
2486:chun|chuo
2664:cong
2826:cuan
3264:dang|fang
3364:deng|feng
3426:dian|diao|fiao
3464:ding
3664:dong
3826:duan
4264:gang|hang
4364:geng|heng
4664:gong|hong
4824:guai|huai
4826:guan|huan
5264:kang|lang
5364:keng|leng
5426:jian|jiao|lian|liao
5464:jing|ling
5664:kong|long
5824:kuai
5826:juan|kuan|luan
6264:mang|nang
6364:meng|neng
6426:mian|miao|nian|niao
6464:ming|ning
6664:nong
6826:nuan
7264:pang|rang|sang
7364:peng|reng|seng
7424:shai
7426:pian|piao|qian|qiao|shan|shao
7434:shei
7436:shen
7464:ping|qing
7468:shou
7482:shua
7484:shui
7486:shun|shuo
7664:rong|song
7826:quan|ruan|suan
8264:tang
8364:teng
8426:tian|tiao
8464:ting
8664:tong
8826:tuan
9264:wang|yang|zang
9364:weng|zeng
9424:zhai
9426:xian|xiao|zhan|zhao
9434:zhei
9436:zhen
9464:xing|ying
9468:zhou
9482:zhua
9484:zhui
9486:zhun|zhuo
9664:yong|zong
9826:xuan|yuan|zuan
24264:biang|chang
24364:cheng
24664:chong
24824:chuai
24826:chuan
48264:guang|huang
54264:jiang|liang
54664:jiong
58264:kuang
64264:niang
74264:qiang|shang
74364:sheng
74664:qiong
74824:shuai
74826:shuan
94264:xiang|zhang
94364:zheng
94664:xiong|zhong
94824:zhuai
94826:zhuan
248264:chuang
748264:shuang
948264:zhuang
"""

    private val map: Map<String, List<String>> by lazy {
        val m = mutableMapOf<String, List<String>>()
        for (data in listOf(D0)) {
            for (line in data.trimIndent().lines()) {
                if (line.isEmpty()) continue
                val colon = line.indexOf(":")
                val seq = line.substring(0, colon)
                val pys = line.substring(colon + 1).split("|").toList()
                m[seq] = pys
            }
        }
        m
    }

    fun getPinyins(t9keys: String): List<String> {
        return map[t9keys] ?: emptyList()
    }

    // Per-key letters for the first press (key → chars)
    val firstKeyLetters: Map<Char, String> = mapOf(
        '2' to "abc",
        '3' to "def",
        '4' to "gh",
        '5' to "jkl",
        '6' to "mno",
        '7' to "pqrs",
        '8' to "t",
        '9' to "wxyz",
    )
    // pinyin -> key sequence reverse lookup
    private val pyToKey: Map<String, String> = mapOf(
        "a" to "2",
        "ai" to "24",
        "an" to "26",
        "ang" to "264",
        "ao" to "26",
        "ba" to "22",
        "bai" to "224",
        "ban" to "226",
        "bang" to "2264",
        "bao" to "226",
        "bei" to "234",
        "ben" to "236",
        "beng" to "2364",
        "bi" to "24",
        "bian" to "2426",
        "biang" to "24264",
        "biao" to "2426",
        "bie" to "243",
        "bin" to "246",
        "bing" to "2464",
        "bo" to "26",
        "bu" to "28",
        "ca" to "22",
        "cai" to "224",
        "can" to "226",
        "cang" to "2264",
        "cao" to "226",
        "ce" to "23",
        "cei" to "234",
        "cen" to "236",
        "ceng" to "2364",
        "cha" to "242",
        "chai" to "2424",
        "chan" to "2426",
        "chang" to "24264",
        "chao" to "2426",
        "che" to "243",
        "chen" to "2436",
        "cheng" to "24364",
        "chi" to "244",
        "chong" to "24664",
        "chou" to "2468",
        "chu" to "248",
        "chua" to "2482",
        "chuai" to "24824",
        "chuan" to "24826",
        "chuang" to "248264",
        "chui" to "2484",
        "chun" to "2486",
        "chuo" to "2486",
        "ci" to "24",
        "cong" to "2664",
        "cou" to "268",
        "cu" to "28",
        "cuan" to "2826",
        "cui" to "284",
        "cun" to "286",
        "cuo" to "286",
        "da" to "32",
        "dai" to "324",
        "dan" to "326",
        "dang" to "3264",
        "dao" to "326",
        "de" to "33",
        "dei" to "334",
        "den" to "336",
        "deng" to "3364",
        "di" to "34",
        "dia" to "342",
        "dian" to "3426",
        "diao" to "3426",
        "die" to "343",
        "ding" to "3464",
        "diu" to "348",
        "dong" to "3664",
        "dou" to "368",
        "du" to "38",
        "duan" to "3826",
        "dui" to "384",
        "dun" to "386",
        "duo" to "386",
        "e" to "3",
        "ei" to "34",
        "en" to "36",
        "eng" to "364",
        "er" to "37",
        "fa" to "32",
        "fan" to "326",
        "fang" to "3264",
        "fei" to "334",
        "fen" to "336",
        "feng" to "3364",
        "fiao" to "3426",
        "fo" to "36",
        "fou" to "368",
        "fu" to "38",
        "ga" to "42",
        "gai" to "424",
        "gan" to "426",
        "gang" to "4264",
        "gao" to "426",
        "ge" to "43",
        "gei" to "434",
        "gen" to "436",
        "geng" to "4364",
        "gong" to "4664",
        "gou" to "468",
        "gu" to "48",
        "gua" to "482",
        "guai" to "4824",
        "guan" to "4826",
        "guang" to "48264",
        "gui" to "484",
        "gun" to "486",
        "guo" to "486",
        "ha" to "42",
        "hai" to "424",
        "han" to "426",
        "hang" to "4264",
        "hao" to "426",
        "he" to "43",
        "hei" to "434",
        "hen" to "436",
        "heng" to "4364",
        "hong" to "4664",
        "hou" to "468",
        "hu" to "48",
        "hua" to "482",
        "huai" to "4824",
        "huan" to "4826",
        "huang" to "48264",
        "hui" to "484",
        "hun" to "486",
        "huo" to "486",
        "ji" to "54",
        "jia" to "542",
        "jian" to "5426",
        "jiang" to "54264",
        "jiao" to "5426",
        "jie" to "543",
        "jin" to "546",
        "jing" to "5464",
        "jiong" to "54664",
        "jiu" to "548",
        "ju" to "58",
        "juan" to "5826",
        "jue" to "583",
        "jun" to "586",
        "ka" to "52",
        "kai" to "524",
        "kan" to "526",
        "kang" to "5264",
        "kao" to "526",
        "ke" to "53",
        "kei" to "534",
        "ken" to "536",
        "keng" to "5364",
        "kong" to "5664",
        "kou" to "568",
        "ku" to "58",
        "kua" to "582",
        "kuai" to "5824",
        "kuan" to "5826",
        "kuang" to "58264",
        "kui" to "584",
        "kun" to "586",
        "kuo" to "586",
        "la" to "52",
        "lai" to "524",
        "lan" to "526",
        "lang" to "5264",
        "lao" to "526",
        "le" to "53",
        "lei" to "534",
        "leng" to "5364",
        "li" to "54",
        "lia" to "542",
        "lian" to "5426",
        "liang" to "54264",
        "liao" to "5426",
        "lie" to "543",
        "lin" to "546",
        "ling" to "5464",
        "liu" to "548",
        "lo" to "56",
        "long" to "5664",
        "lou" to "568",
        "lu" to "58",
        "luan" to "5826",
        "lun" to "586",
        "luo" to "586",
        "lv" to "58",
        "lve" to "583",
        "ma" to "62",
        "mai" to "624",
        "man" to "626",
        "mang" to "6264",
        "mao" to "626",
        "me" to "63",
        "mei" to "634",
        "men" to "636",
        "meng" to "6364",
        "mi" to "64",
        "mian" to "6426",
        "miao" to "6426",
        "mie" to "643",
        "min" to "646",
        "ming" to "6464",
        "miu" to "648",
        "mo" to "66",
        "mou" to "668",
        "mu" to "68",
        "na" to "62",
        "nai" to "624",
        "nan" to "626",
        "nang" to "6264",
        "nao" to "626",
        "ne" to "63",
        "nei" to "634",
        "nen" to "636",
        "neng" to "6364",
        "ni" to "64",
        "nia" to "642",
        "nian" to "6426",
        "niang" to "64264",
        "niao" to "6426",
        "nie" to "643",
        "nin" to "646",
        "ning" to "6464",
        "niu" to "648",
        "nong" to "6664",
        "nou" to "668",
        "nu" to "68",
        "nuan" to "6826",
        "nun" to "686",
        "nuo" to "686",
        "nv" to "68",
        "nve" to "683",
        "o" to "6",
        "ou" to "68",
        "pa" to "72",
        "pai" to "724",
        "pan" to "726",
        "pang" to "7264",
        "pao" to "726",
        "pei" to "734",
        "pen" to "736",
        "peng" to "7364",
        "pi" to "74",
        "pian" to "7426",
        "piao" to "7426",
        "pie" to "743",
        "pin" to "746",
        "ping" to "7464",
        "po" to "76",
        "pou" to "768",
        "pu" to "78",
        "qi" to "74",
        "qia" to "742",
        "qian" to "7426",
        "qiang" to "74264",
        "qiao" to "7426",
        "qie" to "743",
        "qin" to "746",
        "qing" to "7464",
        "qiong" to "74664",
        "qiu" to "748",
        "qu" to "78",
        "quan" to "7826",
        "que" to "783",
        "qun" to "786",
        "ran" to "726",
        "rang" to "7264",
        "rao" to "726",
        "re" to "73",
        "ren" to "736",
        "reng" to "7364",
        "ri" to "74",
        "rong" to "7664",
        "rou" to "768",
        "ru" to "78",
        "rua" to "782",
        "ruan" to "7826",
        "rui" to "784",
        "run" to "786",
        "ruo" to "786",
        "sa" to "72",
        "sai" to "724",
        "san" to "726",
        "sang" to "7264",
        "sao" to "726",
        "se" to "73",
        "sen" to "736",
        "seng" to "7364",
        "sha" to "742",
        "shai" to "7424",
        "shan" to "7426",
        "shang" to "74264",
        "shao" to "7426",
        "she" to "743",
        "shei" to "7434",
        "shen" to "7436",
        "sheng" to "74364",
        "shi" to "744",
        "shou" to "7468",
        "shu" to "748",
        "shua" to "7482",
        "shuai" to "74824",
        "shuan" to "74826",
        "shuang" to "748264",
        "shui" to "7484",
        "shun" to "7486",
        "shuo" to "7486",
        "si" to "74",
        "song" to "7664",
        "sou" to "768",
        "su" to "78",
        "suan" to "7826",
        "sui" to "784",
        "sun" to "786",
        "suo" to "786",
        "ta" to "82",
        "tai" to "824",
        "tan" to "826",
        "tang" to "8264",
        "tao" to "826",
        "te" to "83",
        "tei" to "834",
        "teng" to "8364",
        "ti" to "84",
        "tian" to "8426",
        "tiao" to "8426",
        "tie" to "843",
        "ting" to "8464",
        "tong" to "8664",
        "tou" to "868",
        "tu" to "88",
        "tuan" to "8826",
        "tui" to "884",
        "tun" to "886",
        "tuo" to "886",
        "wa" to "92",
        "wai" to "924",
        "wan" to "926",
        "wang" to "9264",
        "wei" to "934",
        "wen" to "936",
        "weng" to "9364",
        "wo" to "96",
        "wu" to "98",
        "xi" to "94",
        "xia" to "942",
        "xian" to "9426",
        "xiang" to "94264",
        "xiao" to "9426",
        "xie" to "943",
        "xin" to "946",
        "xing" to "9464",
        "xiong" to "94664",
        "xiu" to "948",
        "xu" to "98",
        "xuan" to "9826",
        "xue" to "983",
        "xun" to "986",
        "ya" to "92",
        "yan" to "926",
        "yang" to "9264",
        "yao" to "926",
        "ye" to "93",
        "yi" to "94",
        "yin" to "946",
        "ying" to "9464",
        "yo" to "96",
        "yong" to "9664",
        "you" to "968",
        "yu" to "98",
        "yuan" to "9826",
        "yue" to "983",
        "yun" to "986",
        "za" to "92",
        "zai" to "924",
        "zan" to "926",
        "zang" to "9264",
        "zao" to "926",
        "ze" to "93",
        "zei" to "934",
        "zen" to "936",
        "zeng" to "9364",
        "zha" to "942",
        "zhai" to "9424",
        "zhan" to "9426",
        "zhang" to "94264",
        "zhao" to "9426",
        "zhe" to "943",
        "zhei" to "9434",
        "zhen" to "9436",
        "zheng" to "94364",
        "zhi" to "944",
        "zhong" to "94664",
        "zhou" to "9468",
        "zhu" to "948",
        "zhua" to "9482",
        "zhuai" to "94824",
        "zhuan" to "94826",
        "zhuang" to "948264",
        "zhui" to "9484",
        "zhun" to "9486",
        "zhuo" to "9486",
        "zi" to "94",
        "zong" to "9664",
        "zou" to "968",
        "zu" to "98",
        "zuan" to "9826",
        "zui" to "984",
        "zun" to "986",
        "zuo" to "986",
    )

    fun pinyinToKey(pinyin: String): String = pyToKey[pinyin] ?: ""

}
