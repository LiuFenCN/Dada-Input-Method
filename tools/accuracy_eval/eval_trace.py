#!/usr/bin/env python3
"""离线准确率评估（方向②/④）：按键盘类型/双拼方案分桶统计选择轨迹与固定评测结果。

用法：
  python tools/accuracy_eval/eval_trace.py %APPDATA%/DadaIME/selection_trace.jsonl
  python tools/accuracy_eval/eval_trace.py trace.jsonl --thresholds thresholds.json

指标：
  total        有效选择次数
  top1         首选命中率（index == 0）
  top3         前 3 命中率
  buckets      按 keyboard（full_pinyin / double_pinyin）与 dp_scheme 分桶
门槛（thresholds.json）不满足时退出码 1，可作为发版前回归闸门。
"""
import argparse
import collections
import json
import sys

DEFAULT_THRESHOLDS = {
    "min_total": 0,
    "top1": 0.70,
    "top3": 0.90,
    "by_keyboard": {
        "full_pinyin": {"top1": 0.70, "top3": 0.90},
        "double_pinyin": {"top1": 0.65, "top3": 0.88},
    },
}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("trace", help="selection_trace.jsonl 路径")
    ap.add_argument("--thresholds", default="", help="可选 thresholds.json")
    args = ap.parse_args()
    thr = dict(DEFAULT_THRESHOLDS)
    if args.thresholds:
        with open(args.thresholds, "r", encoding="utf-8") as f:
            thr.update(json.load(f))

    buckets = collections.defaultdict(lambda: {"total": 0, "top1": 0, "top3": 0})
    total = top1 = top3 = 0
    with open(args.trace, "r", encoding="utf-8", errors="ignore") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            try:
                e = json.loads(line)
            except Exception:
                continue
            idx = e.get("index", e.get("idx"))
            if not isinstance(idx, int):
                continue
            kb = e.get("keyboard") or ("double_pinyin" if e.get("schema") == 1 else "full_pinyin")
            scheme = str(e.get("dp_scheme", "-"))
            layout = str(e.get("layout", "-"))
            aux = str(e.get("aux_scheme", 0))
            key = f"{kb}/{layout}/dp{scheme}/aux{aux}"
            total += 1
            top1 += int(idx == 0)
            top3 += int(idx <= 2)
            b = buckets[key]
            b["total"] += 1
            b["top1"] += int(idx == 0)
            b["top3"] += int(idx <= 2)

    def rate(n, d):
        return n / d if d else 0.0

    ok = True
    if total < thr.get("min_total", 0):
        print(f"[FAIL] total={total} < min_total={thr['min_total']}")
        ok = False
    if total:
        r1, r3 = rate(top1, total), rate(top3, total)
        print(f"ALL total={total} top1={r1:.3f} top3={r3:.3f}")
        if r1 < thr.get("top1", 0):
            print(f"[FAIL] top1 {r1:.3f} < {thr['top1']}")
            ok = False
        if r3 < thr.get("top3", 0):
            print(f"[FAIL] top3 {r3:.3f} < {thr['top3']}")
            ok = False
    for key, b in sorted(buckets.items()):
        kb = key.split("/")[0]
        kt = thr.get("by_keyboard", {}).get(kb, {})
        r1, r3 = rate(b["top1"], b["total"]), rate(b["top3"], b["total"])
        print(f"  {key}: total={b['total']} top1={r1:.3f} top3={r3:.3f}")
        if kt and r1 < kt.get("top1", 0):
            print(f"[FAIL] {key} top1 {r1:.3f} < {kt['top1']}")
            ok = False
        if kt and r3 < kt.get("top3", 0):
            print(f"[FAIL] {key} top3 {r3:.3f} < {kt['top3']}")
            ok = False
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()