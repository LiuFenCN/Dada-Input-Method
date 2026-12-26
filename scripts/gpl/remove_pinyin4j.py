#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""
物理移出 pinyin4j（GPL-2.0）—— 已由自研 Rust 核 `ime_core::decoder::pinyin_text` 等效替代。

移出两个东西：
  1. `dadaime-sdk/src/main/java/com/dadashurufa/ime/shell/libs/pinyin4j/`（9 个 .java，GPL-2.0）
     留在源码树里会被 javac 编译进 APK ⇒ 必须移出，不只是"不引用"。
  2. `dadaime-sdk/src/main/assets/pinyindb/`（604 KB，pinyin4j 运行时数据）

两个调用点已改为自研 JNI：`EditPhrasesView.kt`（简拼）、`HWEngine.kt`（注音）。

安全策略：只 `os.rename`，不删除。目标 `dadaime/third-party-removed/`，随时可挪回。
"""
import os

BASE = r"F:\work\vswin\dadashurufa\dadaime"
DST_ROOT = os.path.join(BASE, "third-party-removed")

TARGETS = [
    (os.path.join(BASE, "dadaime-sdk", "src", "main", "java", "com", "dadashurufa", "ime", "shell", "libs", "pinyin4j"),
     os.path.join(DST_ROOT, "pinyin4j-src")),
    (os.path.join(BASE, "dadaime-sdk", "src", "main", "assets", "pinyindb"),
     os.path.join(DST_ROOT, "pinyindb-assets")),
]

os.makedirs(DST_ROOT, exist_ok=True)

for src, dst in TARGETS:
    if not os.path.exists(src):
        print(f"[skip] 源不存在（可能已处理）: {src}")
        continue
    if os.path.exists(dst):
        os.rename(dst, dst + ".old")  # 不删除
    os.rename(src, dst)
    total = 0
    n = 0
    for root, _dirs, files in os.walk(dst):
        for f in files:
            total += os.path.getsize(os.path.join(root, f))
            n += 1
    print(f"[moved] {n} 个文件 / {total:,} B")
    print(f"        {src}")
    print(f"     -> {dst}")

print("\n=== 移出后确认 ===")
for src, _dst in TARGETS:
    print(f"  {src} 存在? {os.path.exists(src)}")
