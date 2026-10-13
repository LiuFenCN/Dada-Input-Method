"""APK 校验 v3 —— 九键候选顺序修复 + 许可全文随包。

校验项：
 A. 新 .so 真的在 APK 里（用 CORE_VERSION 串证明，不能用文件大小/md5 ——
    AGP 打包会 strip 调试段，大小必然不同，曾据此误判"还是旧文件"）
 B. GPL 词库无回归（5 个文件不在包内）
 C. 词库齐全（core.dict / core_rare.dict / 5 个完整版可选词库）
 D. 许可全文随包（res/raw 下三份 txt）
 E. 关于页文案在 dex 里（第三方组件与数据源）
 F. 顺带报告 libyuyanime.so 是否仍在（BSD-3 不适用的闭源库）
"""
import glob
import os
import re
import zipfile

ROOT = r'F:\work\vswin\dadashurufa'
APKS = glob.glob(os.path.join(ROOT, 'yuyanime', 'app', 'build', 'outputs', 'apk', 'debug', '*.apk'))
APK = max(APKS, key=os.path.getmtime)
VER = b'core-2026-10-07-t9-left-to-right'

z = zipfile.ZipFile(APK)
names = z.namelist()
print('APK:', os.path.basename(APK), os.path.getsize(APK), 'B')
print()

# ---------- A. 新 .so ----------
print('=== A. .so 是否为新代码（CORE_VERSION 串）===')
for n in [x for x in names if x.endswith('libime_android.so')]:
    d = z.read(n)
    ok = VER in d
    info = z.getinfo(n)
    print('  %-42s 解压%9d B  压缩%9d B  CORE_VERSION=%s'
          % (n, info.file_size, info.compress_size, 'YES ✓' if ok else 'NO ✗'))
else:
    if not [x for x in names if x.endswith('libime_android.so')]:
        print('  ✗ 包内没有 libime_android.so')

# ---------- B. GPL ----------
print()
print('=== B. GPL 词库（必须全部不在包内）===')
GPL = ['base.dict.yaml', '8105.dict.yaml', 'en.dict.yaml', 'en_ext.dict.yaml', 'wubi86.dict.yaml']
bad = [g for g in GPL if any(x.endswith(g) for x in names)]
for g in GPL:
    print('  %-20s %s' % (g, '✗ 在包内！' if g in bad else '不在包内 ✓'))
print('  ==> %s' % ('合规 ✓' if not bad else '🔴 合规失败'))

# ---------- C. 词库 ----------
print()
print('=== C. 词库齐全 ===')
WANT = ['core.dict', 'core_rare.dict', 'dict_version.txt', 'stroke.dict.yaml',
        'idiom.dict', 'place.dict', 'name.dict', 'poem.dict', 'tech.dict']
for w in WANT:
    hits = [x for x in names if x.endswith('/' + w)]
    sz = z.getinfo(hits[0]).file_size if hits else 0
    print('  %-20s %s %s' % (w, '✓' if hits else '✗ 缺失', ('%9d B' % sz) if hits else ''))

# ---------- D. 许可全文 ----------
print()
print('=== D. 许可全文随包（BSD-3 第 2 条要求二进制分发须 reproduce 声明）===')
for f in ['dada_license.txt', 'upstream_license.txt', 'third_party_license.txt']:
    hits = [x for x in names if x.endswith(f)]
    if hits:
        txt = z.read(hits[0]).decode('utf-8', 'replace')
        tag = ''
        if 'BSD' in txt or 'Redistribution' in txt:
            tag = ' (含 BSD-3 全文)'
        print('  %-26s ✓ %6d B%s' % (f, len(txt.encode('utf-8')), tag))
    else:
        print('  %-26s ✗ 缺失' % f)

# ---------- E. dex 文案 ----------
print()
print('=== E. dex 内文案 ===')
dex = b''.join(z.read(n) for n in names if n.endswith('.dex'))
for lab, nd in [
    ('第三方组件与数据源', '第三方组件与数据源'.encode('utf-8')),
    ('上游项目', '上游项目'.encode('utf-8')),
    ('许可名（AGPL-3.0，2026-10-13 换约）', 'GNU Affero General Public License v3.0'.encode('utf-8')),
    ('许可条目标题', '开放许可'.encode('utf-8')),
    ('九键 active= 日志（本次 Kotlin 修复）', b'active='),
    ('旧的 GPL-3.0 文案（应无）', b'GPL-3.0 license'),
]:
    print('  %-38s %s' % (lab, '找到' if nd in dex else '未找到'))

# ---------- F. libyuyanime ----------
print()
print('=== F. 闭源库（BSD-3 不适用的许可风险）===')
libs = sorted(x for x in names if x.startswith('lib/') and x.endswith('.so'))
for x in libs:
    print('  %-48s %9d B' % (x, z.getinfo(x).file_size))
risky = [x for x in libs if 'yuyanime' in x]
print('  ==> libyuyanime.so: %s' % ('🔴 仍在包内' if risky else '不在包内 ✓'))
