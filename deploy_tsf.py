#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""版本化免重启部署：复制为 dada_tsf_vN.dll + 注册表指向新版。
新启动的进程自动加载新版；已加载的进程继续用旧版（无感），无需专门重启。"""
import subprocess, sys, os, re

SRC = r"F:\work\vswin\dadashurufa\target\release\dada_tsf.dll"
DIR = r"D:\Program Files\DadaIME"
CLSID = r"{F9A5D8C2-E8B3-4D71-9F2A-1C6B5E4D3F2A}"

# 找当前最大版本号
max_v = 0
for f in os.listdir(DIR):
    m = re.match(r"dada_tsf_v(\d+)\.dll$", f)
    if m:
        max_v = max(max_v, int(m.group(1)))
ver = max_v + 1
target = os.path.join(DIR, f"dada_tsf_v{ver}.dll")

import shutil
shutil.copy2(SRC, target)
print(f"部署: {target} ({os.path.getsize(target)} bytes)")

# 注册表指向新版（HKCU 当前用户，无需 UAC）
reg = rf"HKCU\Software\Classes\CLSID\{CLSID}\InprocServer32"
r = subprocess.run(["reg", "query", reg, "/ve"], capture_output=True, text=True)
if r.returncode == 0:
    subprocess.run(["reg", "add", reg, "/ve", "/d", target, "/f"], check=True)
    print("注册表已指向新版")
else:
    # 不存在则创建
    subprocess.run(["reg", "add", reg, "/ve", "/d", target, "/f"], check=True)
    subprocess.run(["reg", "add", reg, "/v", "ThreadingModel", "/d", "Apartment", "/f"], check=True)
    print("注册表已创建并指向新版")

# 读回验证
r2 = subprocess.run(["reg", "query", reg, "/ve"], capture_output=True, text=True)
print("读回:", r2.stdout.strip().splitlines()[-1] if r2.stdout else "读回失败")
