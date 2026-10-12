# -*- coding: utf-8 -*-
"""解包校验新 APK：新图标 / 关于页文案 / 九键修复痕迹 / GPL 无回归"""
import zipfile, glob, os

apks = glob.glob(r'F:\work\vswin\dadashurufa\yuyanime\app\build\outputs\apk\debug\*.apk')
APK = max(apks, key=os.path.getmtime)
print('APK:', os.path.basename(APK), os.path.getsize(APK), 'B')
z = zipfile.ZipFile(APK)
names = z.namelist()

print()
print('=== 1) GPL 词库无回归 ===')
GPL = ['base.dict.yaml', '8105.dict.yaml', 'en.dict.yaml', 'en_ext.dict.yaml', 'wubi86.dict.yaml']
leak = []
for g in GPL:
    hit = [n for n in names if n.endswith(g)]
    print('  %-22s %s' % (g, '❌ 泄露' if hit else '✅ 不在包内'))
    leak += hit
print('  ==> ', '合规 ✓' if not leak else '违规!')

print()
print('=== 2) 新图标（哒）是否进包 ===')
ico = [n for n in names if 'ic_sdk_launcher' in n]
if ico:
    for n in sorted(ico):
        print('  %-56s %7d B' % (n, z.getinfo(n).file_size))
else:
    print('  ❌ 未找到任何 ic_sdk_launcher 资源')
# 旧的羽毛矢量应已不在
feather = [n for n in names if n.endswith('ic_sdk_launcher.xml') or
           n.endswith('ic_sdk_launcher_debug.xml') or n.endswith('ic_sdk_launcher_transparent.xml')]
print('  羽毛矢量 XML 残留:', feather if feather else '无 ✓')

print()
print('=== 3) 关于页文案 ===')
arsc = None
for n in names:
    if n in ('resources.arsc',):
        arsc = z.read(n)
if arsc:
    for label, needle in [('upstream_project', 'upstream_project'.encode()),
                          ('上游项目(值)', '上游项目'.encode('utf-8')),
                          ('语燕输入法(上游值)', '语燕输入法 YuyanIME'.encode('utf-8')),
                          ('自定义许可(许可值)', '自定义许可'.encode('utf-8')),
                          ('源码仓库名', 'LiuFenCN/Dada-Input-Method'.encode('utf-8'))]:
        print('  %-22s %s' % (label, '✅ 在 resources.arsc' if needle in arsc else '❌ 未找到'))
    print('  旧 GPL-3.0 文案残留:', '✅ 已清除' if b'GPL-3.0 license' not in arsc else '❌ 仍在包内')

print()
print('=== 4) 九键修复痕迹（dex 里的新日志片段）===')
dex_hit = False
for n in names:
    if n.endswith('.dex'):
        d = z.read(n)
        if b' active=' in d and b' forced=' in d:
            dex_hit = True
            print('  ✅ %s 含 \" active=\" 日志片段（sel 日志已更新）' % n)
            break
if not dex_hit:
    print('  ⚠️ 未在 dex 中定位到该片段（Kotlin 字符串拼接方式可能不同，不构成失败）')

print()
print('=== 5) 词库与 .so ===')
for k in ['core.dict', 'core_rare.dict', 'dict_version.txt']:
    hit = [n for n in names if n.endswith(k)]
    print('  %-18s %s' % (k, ('%d B' % z.getinfo(hit[0]).file_size) if hit else '❌ 缺失'))
so = [n for n in names if n.endswith('libime_android.so')]
for n in so:
    data = z.read(n)
    print('  .so 含新代码:', all(k in data for k in [b'core_rare.dict', b'DictLoad']))
