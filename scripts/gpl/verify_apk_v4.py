#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""
APK 许可与部署断言（v4，2026-10-07）。

断言项（任一不满足即「违规」，退出码 1）：
  A. `lib/**/libdadaime.so`（librime 死代码）**不得存在**
  B. `assets/pinyindb/*`（pinyin4j GPL-2 数据）**不得存在**
  C. dex 内**不得**出现 `com/dadashurufa/ime/shell/libs/pinyin4j`（GPL-2 类）
  D. `lib/arm64-v8a/libime_android.so` 必须含当前 `CORE_VERSION` 串（证明跑的是新版）
  E. GPL 词库（rime-ice / 8105 / base / en / en_ext）不得存在
  H. 五笔码表 `assets/decoder/wubi86.dict.yaml` **必须存在**（v382 起三端支持五笔；
     该文件由极点五笔 86 表转换，授权 "Freely redistributable without restriction"，
     不是 rime/rime-wubi 的 LGPL 版本）

用法：
  python _verify_apk_v4.py                 # 自动取最新 debug APK
  python _verify_apk_v4.py <apk路径>
"""
import glob
import os
import re
import sys
import zipfile

# 期望串从源码里读，避免脚本与源码各写一份、改一处就假失败
# （2026-10-12 实测：脚本写 nn-udmanage、源码写 nn-udcounts，D 项恒失败）。
_JNI_RS = os.path.join(os.path.dirname(os.path.abspath(__file__)),
                       "..", "..", "ime-android", "src", "decoder_jni.rs")
CORE_VERSION = b"core-2026-10-09-nn-udcounts"   # 读不到源码时的兜底
try:
    with open(_JNI_RS, "r", encoding="utf-8") as f:
        m = re.search(r'CORE_VERSION:\s*&str\s*=\s*"([^"]+)"', f.read())
    if m:
        CORE_VERSION = m.group(1).encode()
except OSError:
    pass

GPL_DICT_NAMES = ("8105.dict.yaml", "base.dict.yaml", "en.dict.yaml",
                  "en_ext.dict.yaml")
WUBI_DICT = "assets/decoder/wubi86.dict.yaml"

# 搜狗手写 SDK（2026-10-08 起由自研字形模板匹配替代，必须移出）
SOGOU_SO = ("libhandwriting.so", "libSogouShell.so",
            "libgpen_handwriter.so", "libhwInterface.so")


def latest_apk() -> str:
    fs = glob.glob(r"F:\work\vswin\dadashurufa\dadaime\app\build\outputs\apk\**\*.apk",
                   recursive=True)
    if not fs:
        raise SystemExit("找不到任何 APK")
    return max(fs, key=os.path.getmtime)


def main() -> int:
    # Windows 控制台默认 GBK，✅/❌ 会 UnicodeEncodeError
    try:
        sys.stdout.reconfigure(encoding="utf-8")
    except (AttributeError, OSError):
        pass
    apk = sys.argv[1] if len(sys.argv) > 1 else latest_apk()
    print(f"APK: {apk}")
    print(f"大小: {os.path.getsize(apk):,} B\n")

    z = zipfile.ZipFile(apk)
    names = z.namelist()
    fails = []

    # A
    bad = [n for n in names if "libdadaime" in n]
    print(f"[A] librime 死代码 (libdadaime.so): {'❌ 仍在包内 ' + str(bad) if bad else '✅ 已移除'}")
    if bad:
        fails.append("A")

    # B
    bad = [n for n in names if n.startswith("assets/pinyindb")]
    print(f"[B] pinyin4j 数据 (assets/pinyindb): {'❌ 仍在包内 ' + str(bad) if bad else '✅ 已移除'}")
    if bad:
        fails.append("B")

    # C
    p4j = []
    for n in names:
        if n.endswith(".dex"):
            d = z.read(n)
            if b"com/dadashurufa/ime/shell/libs/pinyin4j" in d:
                p4j.append(n)
    print(f"[C] pinyin4j 类: {'❌ 命中 ' + str(p4j) if p4j else '✅ 无'}")
    if p4j:
        fails.append("C")

    # D
    so_name = "lib/arm64-v8a/libime_android.so"
    if so_name not in names:
        print(f"[D] {so_name}: ❌ 缺失")
        fails.append("D")
    else:
        d = z.read(so_name)
        ok = CORE_VERSION in d
        print(f"[D] {so_name} 含 {CORE_VERSION.decode()}: {'✅' if ok else '❌'}"
              f"  (包内 {z.getinfo(so_name).file_size:,} B)")
        if not ok:
            fails.append("D")

    # E
    bad = [n for n in names if n.startswith("assets/") and os.path.basename(n) in GPL_DICT_NAMES]
    print(f"[E] GPL 词库: {'❌ 仍在包内 ' + str(bad) if bad else '✅ 无'}")
    if bad:
        fails.append("E")

    # H 五笔码表必须随包（v382 三端五笔；来源非 rime）
    has_wubi = WUBI_DICT in names
    print(f"[H] 五笔码表 {WUBI_DICT}: {'✅ 在包内' if has_wubi else '❌ 缺失'}")
    if not has_wubi:
        fails.append("H")

    # F 搜狗手写 SDK（含 assets/hw 模型与授权文件）
    bad = [n for n in names if os.path.basename(n) in SOGOU_SO]
    bad += [n for n in names if n.startswith("assets/hw/")]
    print(f"[F] 搜狗手写 SDK: {'❌ 仍在包内 ' + str(bad[:4]) if bad else '✅ 已移除'}")
    if bad:
        fails.append("F")

    # G 手写自研 JNI 符号（证明手写确实换成了自研实现）
    so_name2 = "lib/arm64-v8a/libime_android.so"
    if so_name2 in names:
        d = z.read(so_name2)
        syms = [b"Java_com_dadashurufa_ime_DecoderNative_hwLoadTemplates",
                b"Java_com_dadashurufa_ime_DecoderNative_hwRecognize",
                b"Java_com_dadashurufa_ime_DecoderNative_hwCharSet"]
        miss = [s.decode().split("_")[-1] for s in syms if s not in d]
        print(f"[G] 自研手写 JNI 符号: {'❌ 缺 ' + str(miss) if miss else '✅ 齐全'}")
        if miss:
            fails.append("G")

    print("\n--- lib/ 清单 ---")
    tot = 0
    for i in z.infolist():
        if i.filename.startswith("lib/"):
            print(f"  {i.file_size:>12,}  {i.filename}")
            tot += i.file_size
    print(f"  {tot:>12,}  合计")

    print("\n--- assets/ 顶层目录 ---")
    agg = {}
    for i in z.infolist():
        if i.filename.startswith("assets/") and i.filename.count("/") >= 2:
            k = i.filename.split("/")[1]
            agg[k] = agg.get(k, 0) + i.file_size
    for k, v in sorted(agg.items(), key=lambda x: -x[1]):
        print(f"  {v:>12,}  assets/{k}/")

    print()
    if fails:
        print(f"❌ 违规/未达标：{', '.join(fails)}")
        return 1
    print("✅ 全部断言通过")
    return 0


if __name__ == "__main__":
    sys.exit(main())
