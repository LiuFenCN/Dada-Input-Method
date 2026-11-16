#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""生成 `data/collocations.txt`：高频跨词性搭配表（二元组）。

## 为什么需要这张表

词库是**纯词表**：只有「我+们=我们」这类词内组合，没有"我后面常接什么"的
句法信息。于是 `woxiangchifanle` 的九键 Viterbi 里，「我+向+吃饭+了」和
「我+想+吃饭+了」的差别只有「向」(字频 2189761) 与「想」(2176429) —— 相差
0.01 个 log 单位，纯 unigram 根本分不开，首位于是成了「我向吃饭了」。

真实中文里 P(想|我) 远大于 P(想)，这是 bigram 才能表达的信息。本脚本用
**词性 + 词频**把最高频的几类二元搭配物化成词条，让 Viterbi 直接吃到一个
"两字合一的 token"，等价于补上了这些搭配的条件概率。

## 生成规则（全部可审查，不做黑箱）

1. `主语代词 × 助动词/心理动词`（我想 / 你要 / 他会 / 我们可以 …）
2. `助动词 × 高频动作动词`（想吃 / 要看 / 会说 / 可以去 …）
3. 少量固定短语（就是这样 / 怎么办 / 不好意思 …）

每条权重 = `sqrt(freq(A) × freq(B)) × 0.25`，钳制到 [3000, 80000]。
用几何平均是因为搭配频率受两端共同约束（「我」再高频，「我鼾」也不会常用）；
0.25 的系数让搭配落在「吃饭」(18492) 与「知道」(256680) 之间——够强以
主导 Viterbi，又不至于把「我想」顶到比「知道」还高。

## 用法

    python tools/dictgen/scripts/gen_collocations.py
输出覆盖 `tools/dictgen/data/collocations.txt`，随后重跑 dictgen 即可。
"""
import io
import math
import os

HERE = os.path.dirname(os.path.abspath(__file__))
RAW = os.path.join(HERE, "..", "data", "raw")
OUT = os.path.join(HERE, "..", "data", "collocations.txt")

# ── 主语类：代词 + 称谓 ────────────────────────────────────────────────
SUBJECTS = [
    "我", "你", "他", "她", "它", "您", "咱", "俺",
    "我们", "你们", "他们", "她们", "咱们", "大家", "自己", "别人",
]

# ── 助动词 / 心理动词：句子里最常见的"第二位置"────────────────────────
AUX = [
    "想", "要", "能", "会", "可", "该", "得", "敢", "肯", "愿",
    "可以", "应该", "需要", "必须", "打算", "准备", "希望", "觉得",
    "知道", "认为", "喜欢", "讨厌", "害怕", "担心", "发现", "同意",
]

# ── 高频动作动词：被助动词支配 ────────────────────────────────────────
ACTIONS = [
    "吃", "喝", "看", "听", "说", "讲", "问", "答", "去", "来", "走", "坐",
    "站", "跑", "睡", "醒", "买", "卖", "用", "做", "写", "读", "学", "玩",
    "打", "找", "给", "拿", "放", "开", "关", "回家", "上班", "下班", "睡觉",
    "吃饭", "休息", "工作", "学习", "考试", "出差", "旅行", "见你", "告诉你",
]

# ── 固定短语：不参与交叉，直接收录 ────────────────────────────────────
FIXED = {
    "就是这样": 40000, "就是这样的": 20000, "怎么办呢": 25000, "怎么回事": 30000,
    "什么时候": 45000, "为什么": 60000, "是不是": 50000, "有没有": 45000,
    "能不能": 40000, "可不可以": 30000, "要不要": 32000, "好不好": 28000,
    "行不行": 22000, "对不对": 22000, "好不好用": 8000,
    "不好意思": 38000, "没关系": 30000, "没问题": 35000, "谢谢你": 40000,
    "麻烦你": 22000, "辛苦了": 20000, "不客气": 18000, "对不起": 40000,
    "的话": 55000, "的时候": 70000, "以后": 50000, "之前": 45000,
    "之后": 42000, "其实": 48000, "反正": 30000, "确实": 38000,
    "一下": 65000, "一点儿": 20000, "一点点": 18000, "有点": 40000,
    "已经": 65000, "正在": 45000, "马上": 42000, "刚才": 35000,
    "然后": 60000, "但是": 70000, "因为": 75000, "所以": 78000,
    "如果": 65000, "虽然": 45000, "不过": 55000, "而且": 45000,
}

K = 0.25
LO, HI = 3000, 80000


def load_freq(path):
    """`词 词频 词性` → {词: 词频}（同词取最大）。"""
    freq = {}
    with io.open(path, encoding="utf-8") as f:
        for line in f:
            p = line.split()
            if len(p) < 2:
                continue
            try:
                n = int(p[1])
            except ValueError:
                continue
            if n > freq.get(p[0], 0):
                freq[p[0]] = n
    return freq


def main():
    freq = load_freq(os.path.join(RAW, "jieba_dict.txt"))

    def w(a, b):
        fa, fb = freq.get(a), freq.get(b)
        if not fa or not fb:
            return None
        v = math.sqrt(fa * fb) * K
        return int(max(LO, min(HI, v)))

    pairs = {}
    for s in SUBJECTS:
        for a in AUX:
            v = w(s, a)
            if v:
                pairs[s + a] = v
    for a in AUX:
        for b in ACTIONS:
            v = w(a, b)
            if v:
                pairs[a + b] = v
    pairs.update(FIXED)

    # jieba 已收录的词一律**保留其原始词频**，不用本脚本的估算值覆盖。
    # 那些词的真实语料统计比几何平均可靠得多；覆盖只会污染词库
    # （上一版把「反正」从 12996 抬到 180000、「确实」从 34602 抬到 228000）。
    for k in list(pairs):
        if k in freq:
            pairs[k] = freq[k]

    rows = sorted(pairs.items(), key=lambda kv: (-kv[1], kv[0]))
    with io.open(OUT, "w", encoding="utf-8", newline="\n") as f:
        f.write("# 哒哒词库 · 高频搭配表（由 tools/dictgen/scripts/gen_collocations.py 生成，勿手改）\n")
        f.write("# 格式：词<TAB>词频（jieba 量级，dictgen 会按 FREQ_SCALE 放大）\n")
        for k, v in rows:
            f.write("%s\t%d\n" % (k, v))
    print("[collocations] %d 条 → %s" % (len(rows), OUT))
    print("  样例:", ", ".join("%s(%d)" % (k, v) for k, v in rows[:8]))


if __name__ == "__main__":
    main()
