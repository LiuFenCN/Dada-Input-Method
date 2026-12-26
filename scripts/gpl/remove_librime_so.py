#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""
移出死代码 `libdadaime.so`（= librime 的 Android 预编译库，BSD-3）。

依据（2026-10-07 逐文件实测）：
  1. APK `classes*.dex` 内**没有** `System.loadLibrary("dadaime")`
     （搜到的 4 处 "dadaime" 字样只是 GitHub 链接 / SharedPreferences 名 /
      BuildConfig `dadaime-sdk_offlineDebug` / About 文案）。
  2. APK 内其余 5 个 `.so` 的字节里**没有一个**含 `libdadaime`
     ⇒ 也不存在 DT_NEEDED 依赖加载。
  3. 它进包的唯一路径是 `dadaime-sdk/build.gradle` 的
     `sourceSets { offline { jniLibs.srcDirs = ['libs'] } }`。

=> 纯死重，移出零功能影响，APK 减约 4.1MB（strip 后）。

安全策略：**不删除**（沙箱删除 100% 拦截），只 `os.rename` 到同级的
`libs-removed/<abi>/`，随时可挪回。
"""
import os
import shutil
import sys

ROOT = r"F:\work\vswin\dadashurufa\dadaime\dadaime-sdk"
SRC = os.path.join(ROOT, "libs")
DST = os.path.join(ROOT, "libs-removed")
NAME = "libdadaime.so"

moved = []
for abi in sorted(os.listdir(SRC)):
    d = os.path.join(SRC, abi)
    if not os.path.isdir(d):
        continue
    f = os.path.join(d, NAME)
    if not os.path.exists(f):
        continue
    out_dir = os.path.join(DST, abi)
    os.makedirs(out_dir, exist_ok=True)
    out = os.path.join(out_dir, NAME)
    if os.path.exists(out):
        os.rename(out, out + ".old")  # 不删除，改名
    size = os.path.getsize(f)
    os.rename(f, out)
    moved.append((abi, size, out))

print("=== moved ===")
total = 0
for abi, size, out in moved:
    print(f"  {size:>12,}  {abi:<12} -> {out}")
    total += size
print(f"  合计 {total:,} B ({total/1048576:.1f} MiB, 未 strip)")

print("\n=== libs/ 剩余 ===")
for abi in sorted(os.listdir(SRC)):
    d = os.path.join(SRC, abi)
    if os.path.isdir(d):
        for n in sorted(os.listdir(d)):
            print(f"  {os.path.getsize(os.path.join(d, n)):>12,}  {abi}/{n}")

if not moved:
    print("\n[warn] 没有移动任何文件 —— 可能已经处理过")
