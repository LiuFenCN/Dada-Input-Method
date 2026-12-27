#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""生成哒哒输入法辅助码表 aux_code.dict（8 套）。

来源：
- 墨奇 / 鹤形（万象称“野鹤”）/ 自然码 / 虎码首末 / 五笔前2 / 汉心码：
  amzxyz/rime_wanxiang  custom/aux_code.csv（CC BY 4.0，见 NOTICE）。
- 简单鹤：ai-zhangjie/rime-JDhe cn_dicts/JDhe/JDhe.dict.yaml（GPL-3.0，拆分取音形部分）。
- 仓颉首末：gaboolic/rime-shuangpin-fuzhuma cangjie5.dict.yaml（GPL，单字码取首末）。

输出格式（UTF-8，制表符分隔）：
  DADAAUX\t1
  schemes\t墨奇,鹤形,自然码,简单鹤,仓颉首末,虎码首末,五笔前2,汉心码
  字\t码0\t码1...（缺失写 -，码只保留 a-z，最长 2）
"""
import argparse
import collections
import csv
import re
import sys
from pathlib import Path

SCHEMES = ["墨奇", "鹤形", "自然码", "简单鹤", "仓颉首末", "虎码首末", "五笔前2", "汉心码"]
CJK_RE = re.compile(r"[\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff]")
LETTER_RUN = re.compile(r"[a-z]+")


def first_code(cell: str) -> str:
    """从‘口可 kk’/‘口可kk’/‘爫夊vw｜心夊xw’里取第一个纯字母码，只保留前两位。"""
    cell = cell.strip()
    if not cell or cell == "-":
        return ""
    # 去掉拆分部首里的「拼音夹注」，形如 (xxx)
    cell = re.sub(r"[（(][^）)]*[）)]", "", cell)
    runs = LETTER_RUN.findall(cell.lower())
    if not runs:
        return ""
    code = runs[0]
    return code[:2]


def load_wanxiang_csv(path: Path):
    """返回 {char: [8 个语义槽位里的 6 个]}，槽位按 SCHEMES 序号。"""
    out = {}
    with path.open("r", encoding="utf-8-sig", newline="") as f:
        reader = csv.reader(f)
        header = next(reader, None)
        if not header:
            return out
        idx = {name.strip(): i for i, name in enumerate(header)}
        # CSV 实际列名：万象,墨奇,野鹤,自然码,虎码首末,五笔前2,汉心码,首右,首右Plus
        col_map = {
            "墨奇": idx.get("墨奇"),
            "鹤形": idx.get("野鹤", idx.get("鹤形")),
            "自然码": idx.get("自然码"),
            "虎码首末": idx.get("虎码首末"),
            "五笔前2": idx.get("五笔前2"),
            "汉心码": idx.get("汉心码"),
        }
        slot = {name: SCHEMES.index(name) for name in col_map}
        for row in reader:
            if not row:
                continue
            ch = row[0].strip()
            if len(ch) != 1 or not CJK_RE.match(ch):
                continue
            codes = [""] * len(SCHEMES)
            for name, ci in col_map.items():
                if ci is not None and ci < len(row):
                    codes[slot[name]] = first_code(row[ci])
            # 同一行重复出现时保留信息更全的一条
            if ch not in out or sum(1 for c in out[ch] if c) < sum(1 for c in codes if c):
                out[ch] = codes
    return out


def load_jdhe(path: Path):
    """简单鹤：取单字音形码去掉前 2 位双拼后的辅助部分；4 码优先，3 码兜底。"""
    votes = collections.defaultdict(collections.Counter)
    for line in path.open("r", encoding="utf-8"):
        line = line.rstrip("\n")
        if not line or line.startswith("#"):
            continue
        parts = line.split("\t")
        if len(parts) != 2:
            continue
        ch, code = parts[0].strip(), parts[1].strip().lower()
        if len(ch) != 1 or not CJK_RE.match(ch):
            continue
        if not re.fullmatch(r"[a-z]{3,4}", code):
            continue
        aux = code[2:]
        # 权重偏好：完整两码 > 单码；多数读音一致的优先
        votes[ch][aux] += 100 if len(aux) == 2 else 1
    out = {}
    for ch, cnt in votes.items():
        best = max(cnt.items(), key=lambda kv: (kv[1], len(kv[0]), kv[0]))[0]
        out[ch] = best[:2]
    return out


def load_cangjie(path: Path):
    """仓颉首末：单字仓颉码取首字母 + 末字母。"""
    votes = collections.defaultdict(collections.Counter)
    started = False
    for line in path.open("r", encoding="utf-8"):
        line = line.rstrip("\n")
        if not started:
            if line.strip() == "...":
                started = True
            continue
        if not line or line.startswith("#"):
            continue
        parts = line.split("\t")
        if len(parts) < 2:
            continue
        ch, code = parts[0].strip(), parts[1].strip().lower()
        if len(ch) != 1 or not CJK_RE.match(ch):
            continue
        letters = "".join(c for c in code.split("'")[0] if "a" <= c <= "z")
        if not letters:
            continue
        aux = letters[0] if len(letters) == 1 else letters[0] + letters[-1]
        votes[ch][aux] += 1
    out = {}
    for ch, cnt in votes.items():
        out[ch] = cnt.most_common(1)[0][0][:2]
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--wanxiang", required=True)
    ap.add_argument("--jdhe", required=True)
    ap.add_argument("--cangjie", required=True)
    ap.add_argument("--out", required=True)
    args = ap.parse_args()

    table = load_wanxiang_csv(Path(args.wanxiang))
    jdhe = load_jdhe(Path(args.jdhe))
    cj = load_cangjie(Path(args.cangjie))

    slots_jd, slots_cj = SCHEMES.index("简单鹤"), SCHEMES.index("仓颉首末")
    for ch, code in jdhe.items():
        table.setdefault(ch, [""] * len(SCHEMES))[slots_jd] = code
    for ch, code in cj.items():
        table.setdefault(ch, [""] * len(SCHEMES))[slots_cj] = code

    lines = ["DADAAUX\t1", "schemes\t" + ",".join(SCHEMES)]
    # 按常用区优先排序（不影响查询，便于阅读和二分排查）
    for ch in sorted(table.keys(), key=lambda c: (ord(c) > 0xFFFF, ord(c))):
        codes = table[ch]
        if not any(codes):
            continue
        lines.append(ch + "\t" + "\t".join(c or "-" for c in codes))

    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text("\n".join(lines) + "\n", encoding="utf-8")

    filled = [sum(1 for codes in table.values() if codes[i]) for i in range(len(SCHEMES))]
    print(f"wrote {out} chars={len(table)}")
    for name, n in zip(SCHEMES, filled):
        print(f"  {name}: {n}")
    for ch in "镇行爱想好呵":
        print(ch, table.get(ch))


if __name__ == "__main__":
    main()