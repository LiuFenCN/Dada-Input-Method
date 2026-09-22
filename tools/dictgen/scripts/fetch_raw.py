# -*- coding: utf-8 -*-
"""哒哒输入法 · 词库管线原始数据采集（全部宽松许可）

数据来源与许可：
  - jieba 词典 dict.txt        : MIT      （词 + 词频 + 词性，约 35 万条）
  - pypinyin pinyin_dict.py    : MIT      （源自 pinyin-data，单字注音 4.2 万字）
  - pypinyin phrases_dict.py   : MIT      （源自 phrase-pinyin-data，词组注音 4.7 万条）
  - THUOCL 开放中文词库         : MIT      （清华 THUNLP，9 个领域词表，用于可选分类词库）
  - mapull 汉语拼音辞典         : MIT      （词语表 31.8 万条，补现代词汇广度）

产出（统一 UTF-8、无 BOM、\n 换行）：
  data/raw/jieba_dict.txt    词\t词频\t词性
  data/raw/pinyin_char.txt   字\t读音1,读音2,...        （无调、ü 记作 v）
  data/raw/pinyin_phrase.txt 词\t读音1 读音2 ...        （无调、ü 记作 v）
  data/raw/thuocl/*.txt      词\t词频                   （领域词表，逐文件独立量级）
  data/raw/thuocl/LICENSE    THUOCL 的 MIT 许可原文
  data/raw/mapull_word.txt   词\t读音1 读音2 ...        （拼音由 pypinyin 重新生成）

用法：python tools/dictgen/scripts/fetch_raw.py
"""

import os
import sys
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
RAW = os.path.join(HERE, os.pardir, "data", "raw")

# THUOCL（清华大学开放中文词库，MIT License, Copyright (c) 2018 THUNLP）
# 国内可达镜像按序回退：jsDelivr CDN → ghproxy 代理。
THUOCL_MIRRORS = [
    "https://cdn.jsdelivr.net/gh/thunlp/THUOCL@master",
    "https://ghproxy.net/https://raw.githubusercontent.com/thunlp/THUOCL/master",
]
THUOCL_FILES = [
    "caijing", "car", "chengyu", "diming",
    "IT", "law", "lishimingren", "medical", "poem",
]

# mapull/chinese-dictionary（汉语拼音辞典，MIT License, Copyright (c) 2021 码谱）
# 取其中的词语表（31.8 万条）补充现代词汇广度；拼音一律用 pypinyin 重新生成，
# 不使用该库自带的带调拼音，避免格式差异。
MAPULL_MIRRORS = [
    "https://cdn.jsdelivr.net/gh/mapull/chinese-dictionary@master",
    "https://ghproxy.net/https://raw.githubusercontent.com/mapull/chinese-dictionary/master",
]
MAPULL_WORD_JSON = "word/word.json"


def ensure_raw():
    os.makedirs(RAW, exist_ok=True)


def _download(rel_path, out_path, mirrors):
    """按镜像顺序下载 rel_path；已存在且非空则跳过。"""
    if os.path.exists(out_path) and os.path.getsize(out_path) > 0:
        print("[skip] %s 已存在" % out_path)
        return
    last = None
    for base in mirrors:
        url = "%s/%s" % (base, rel_path)
        try:
            urllib.request.urlretrieve(url, out_path)
            print("[ok] %s <- %s" % (out_path, url))
            return
        except Exception as e:  # noqa: BLE001 - 逐个镜像回退
            last = e
    print("[err] 下载失败 %s: %s" % (rel_path, last), file=sys.stderr)
    sys.exit(1)


def export_thuocl():
    dst = os.path.join(RAW, "thuocl")
    os.makedirs(dst, exist_ok=True)
    for name in THUOCL_FILES:
        _download("data/THUOCL_%s.txt" % name, os.path.join(dst, name + ".txt"), THUOCL_MIRRORS)
    _download("LICENSE", os.path.join(dst, "LICENSE"), THUOCL_MIRRORS)


def export_mapull():
    """下载 mapull 词语表，抽纯汉字词（2~8 字）并用 pypinyin 重新注音。"""
    import json
    import re
    from pypinyin import pinyin, Style

    src = os.path.join(RAW, "mapull_word.json")
    _download(MAPULL_WORD_JSON, src, MAPULL_MIRRORS)
    with open(src, "r", encoding="utf-8") as f:
        data = json.load(f)

    pure = re.compile(r"^[\u4e00-\u9fff]{2,8}$")
    seen = set()
    out = []
    for e in data:
        w = (e.get("word") or "").strip()
        if not w or not pure.match(w) or w in seen:
            continue
        seen.add(w)
        readings = pinyin(w, style=Style.NORMAL)
        sylls = [r[0].strip().lower() for r in readings if r and r[0]]
        if len(sylls) != len(w) or not all(sylls):
            continue
        if not all(s.isascii() and s.isalpha() for s in sylls):
            continue
        out.append("%s\t%s" % (w, " ".join(sylls)))
    write_lines("mapull_word.txt", out)


def write_lines(name, lines):
    path = os.path.join(RAW, name)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        for ln in lines:
            f.write(ln)
            f.write("\n")
    print("[ok] %s  (%d 行)" % (path, len(lines)))


def export_jieba():
    import jieba
    src = os.path.join(os.path.dirname(jieba.__file__), "dict.txt")
    if not os.path.exists(src):
        print("[err] 未找到 jieba dict.txt: %s" % src, file=sys.stderr)
        sys.exit(1)
    out = []
    with open(src, "r", encoding="utf-8") as f:
        for line in f:
            line = line.rstrip("\n").strip()
            if not line:
                continue
            out.append(line)
    write_lines("jieba_dict.txt", out)


def export_pinyin_char():
    from pypinyin import pinyin, Style
    from pypinyin.pinyin_dict import pinyin_dict
    from pypinyin.phrases_dict import phrases_dict
    from collections import defaultdict

    # heteronym=True 是超宽集合（含方言/古音，如 有/wei、方/wang），
    # 直接写入词库会让打字候选混入拼音无关字。
    # 过滤：用词组注音共现统计区分「真多音」（行 hang/xing、重 chong/zhong）
    # 与「错音」——保留默认读音 + 词组中出现>=3次且占比>=1% 的读音。
    co = defaultdict(lambda: defaultdict(int))
    for word in sorted(phrases_dict.keys()):
        ph = pinyin(word, style=Style.NORMAL)
        if len(word) != len(ph):
            continue
        for ch, p in zip(word, ph):
            if ch.isascii() or not p:
                continue
            co[ch][p[0].strip().lower()] += 1
    default_first = {}
    for cp in sorted(pinyin_dict.keys()):
        ch = chr(cp)
        r = pinyin(ch, style=Style.NORMAL)
        if r and r[0]:
            default_first[ch] = r[0][0].strip().lower()

    def keep_readings(ch, readings):
        base = default_first.get(ch)
        cnt = co.get(ch)
        if not cnt:
            return [base] if base else []
        total = sum(cnt.values())
        kept = []
        for r in readings:
            c = cnt.get(r, 0)
            if r == base or (c >= 3 and c * 100 >= total):
                kept.append(r)
        return kept or ([base] if base else [])

    out = []
    for cp in sorted(pinyin_dict.keys()):
        ch = chr(cp)
        # heteronym=True 取该字全部读音，再经词组共现过滤（多音字保留多读音）
        readings = pinyin(ch, style=Style.NORMAL, heteronym=True)
        if not readings or not readings[0]:
            continue
        # 去重保序
        seen = []
        for r in readings[0]:
            r = r.strip().lower()
            if r and r not in seen:
                seen.append(r)
        seen = keep_readings(ch, seen)
        if not seen:
            continue
        out.append("%s\t%s" % (ch, ",".join(seen)))
    write_lines("pinyin_char.txt", out)


def export_pinyin_phrase():
    from pypinyin import pinyin, Style
    from pypinyin.phrases_dict import phrases_dict

    out = []
    for word in sorted(phrases_dict.keys()):
        readings = pinyin(word, style=Style.NORMAL)
        if not readings:
            continue
        sylls = [r[0].strip().lower() for r in readings if r and r[0]]
        # 注音音节数必须与字数一致，否则丢弃（避免错位污染）
        if len(sylls) != len(word):
            continue
        if not all(sylls):
            continue
        out.append("%s\t%s" % (word, " ".join(sylls)))
    write_lines("pinyin_phrase.txt", out)


def main():
    ensure_raw()
    export_jieba()
    export_pinyin_char()
    export_pinyin_phrase()
    export_thuocl()
    export_mapull()
    print("[done] 原始数据已就绪 -> %s" % os.path.abspath(RAW))


if __name__ == "__main__":
    main()
