# -*- coding: utf-8 -*-
"""哒哒输入法 · 词库管线原始数据采集（全部宽松许可）

数据来源与许可：
  - jieba 词典 dict.txt        : MIT      （词 + 词频 + 词性，约 35 万条）
  - pypinyin pinyin_dict.py    : MIT      （源自 pinyin-data，单字注音 4.2 万字）
  - pypinyin phrases_dict.py   : MIT      （源自 phrase-pinyin-data，词组注音 4.7 万条）
  - THUOCL 开放中文词库         : MIT      （清华 THUNLP，11 个领域词表，用于可选分类词库）

产出（统一 UTF-8、无 BOM、\n 换行）：
  data/raw/jieba_dict.txt    词\t词频\t词性
  data/raw/pinyin_char.txt   字\t读音1,读音2,...        （无调、ü 记作 v）
  data/raw/pinyin_phrase.txt 词\t读音1 读音2 ...        （无调、ü 记作 v）
  data/raw/thuocl/*.txt      词\t词频                   （领域词表，逐文件独立量级）
  data/raw/thuocl/LICENSE    THUOCL 的 MIT 许可原文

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


def ensure_raw():
    os.makedirs(RAW, exist_ok=True)


def _download(rel_path, out_path):
    """按镜像顺序下载 rel_path；已存在且非空则跳过。"""
    if os.path.exists(out_path) and os.path.getsize(out_path) > 0:
        print("[skip] %s 已存在" % out_path)
        return
    last = None
    for base in THUOCL_MIRRORS:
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
        _download("data/THUOCL_%s.txt" % name, os.path.join(dst, name + ".txt"))
    _download("LICENSE", os.path.join(dst, "LICENSE"))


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

    out = []
    for cp in sorted(pinyin_dict.keys()):
        ch = chr(cp)
        # heteronym=True 取该字全部读音（多音字保留多行语义，供引擎多候选）
        readings = pinyin(ch, style=Style.NORMAL, heteronym=True)
        if not readings or not readings[0]:
            continue
        # 去重保序
        seen = []
        for r in readings[0]:
            r = r.strip().lower()
            if r and r not in seen:
                seen.append(r)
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
    print("[done] 原始数据已就绪 -> %s" % os.path.abspath(RAW))


if __name__ == "__main__":
    main()
