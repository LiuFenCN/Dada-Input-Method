#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""
移出搜狗手写 SDK（闭源 + 规避技术措施）—— 手写已由自研字形模板匹配替代。

移出三处：
  1. `dadaime-sdk/src/main/jniLibs/arm64-v8a/` 的 4 个 .so（AGP 实际打包来源，优先级最高）
  2. `dadaime-sdk/libs/arm64-v8a/` 的同一批（offline buildType 的 jniLibs.srcDirs）
  3. `dadaime-sdk/src/main/assets/hw/`（模型 8.46 MB + `pubkey.pem` + `package-pathes*.xml` 授权文件）

依据：`HandWriting.kt` 已改写为自研实现（用系统字体渲染模板 + `ime-core` 的
`handwriting.rs` 做识别），不再 `System.loadLibrary("handwriting")`，
`Launcher.kt` 里的 `assets/hw` 拷贝也已删除 ⇒ 三者全是死重。

安全策略：只 `os.rename`，不删除。目标 `dadaime/third-party-removed/sogou-handwriting/`。
"""
import os

BASE = r"F:\work\vswin\dadashurufa\dadaime"
DST_ROOT = os.path.join(BASE, "third-party-removed", "sogou-handwriting")

SO_NAMES = ["libhandwriting.so", "libSogouShell.so", "libgpen_handwriter.so", "libhwInterface.so"]

# (源路径, 目标子路径)
JOBS = [
    (os.path.join(BASE, "dadaime-sdk", "src", "main", "jniLibs", "arm64-v8a"),
     os.path.join(DST_ROOT, "jniLibs-src-arm64-v8a"), "so"),
    (os.path.join(BASE, "dadaime-sdk", "libs", "arm64-v8a"),
     os.path.join(DST_ROOT, "libs-arm64-v8a"), "so"),
    (os.path.join(BASE, "dadaime-sdk", "src", "main", "assets", "hw"),
     os.path.join(DST_ROOT, "assets-hw"), "dir"),
]

os.makedirs(DST_ROOT, exist_ok=True)
total = 0
count = 0

for src_dir, dst_dir, kind in JOBS:
    if kind == "so":
        if not os.path.isdir(src_dir):
            print(f"[skip] 目录不存在: {src_dir}")
            continue
        os.makedirs(dst_dir, exist_ok=True)
        for name in SO_NAMES:
            f = os.path.join(src_dir, name)
            if not os.path.exists(f):
                continue
            out = os.path.join(dst_dir, name)
            if os.path.exists(out):
                os.rename(out, out + ".old")
            size = os.path.getsize(f)
            os.rename(f, out)
            total += size
            count += 1
            print(f"[moved] {size:>12,}  {name}  ({os.path.basename(src_dir)})")
    else:
        if not os.path.isdir(src_dir):
            print(f"[skip] 目录不存在: {src_dir}")
            continue
        if os.path.exists(dst_dir):
            os.rename(dst_dir, dst_dir + ".old")
        size = 0
        n = 0
        for root, _d, files in os.walk(src_dir):
            for f in files:
                size += os.path.getsize(os.path.join(root, f))
                n += 1
        os.rename(src_dir, dst_dir)
        total += size
        count += n
        print(f"[moved] {size:>12,}  assets/hw（{n} 个文件）")

print(f"\n合计 {count} 个文件 / {total:,} B ({total/1048576:.2f} MiB)")
print("\n=== 移出后确认 ===")
for src_dir, _d, kind in JOBS:
    print(f"  {src_dir} 存在? {os.path.exists(src_dir)}")
