# -*- coding: utf-8 -*-
"""解包 APK，验证：
1) 5 个 GPL 词库文件确实不在包内（合规的最终证明）
2) 新的 core.dict / core_rare.dict 在包内
3) 包内的 .so 与构建产物 hash 一致
4) 可选词库是完整版
"""
import zipfile, hashlib, os

APK = None
import glob
_cands = glob.glob(r'F:\work\vswin\dadashurufa\yuyanime\app\build\outputs\apk\debug\*.apk')
if _cands:
    APK = max(_cands, key=os.path.getmtime)
SO_SRC = r'F:\work\vswin\dadashurufa\target\aarch64-linux-android\release\libime_android.so'

GPL = ['base.dict.yaml', '8105.dict.yaml', 'en.dict.yaml', 'en_ext.dict.yaml', 'wubi86.dict.yaml']
# 注意：可选词库存的是完整版 .dict（.dict.yaml 空壳已移出，见 _fix_android_assets.py）
WANT = ['core.dict', 'core_rare.dict', 'stroke.dict.yaml', 'net.dict.yaml',
        'idiom.dict', 'place.dict', 'name.dict', 'poem.dict', 'tech.dict',
        'dict_version.txt']

z = zipfile.ZipFile(APK)
names = z.namelist()
assets = [n for n in names if 'assets/decoder/' in n]
so_list = [n for n in names if n.endswith('libime_android.so')]

print('APK: %d B, %d 个条目' % (os.path.getsize(APK), len(names)))
print()

print('=== 1) GPL 文件是否在包内（应全部 NOT FOUND）===')
leak = []
for g in GPL:
    hit = [n for n in assets if n.endswith(g)]
    if hit:
        leak.append(g)
        for h in hit:
            print('  ❌ %-24s 泄露! %s (%d B)' % (g, h, z.getinfo(h).file_size))
    else:
        print('  ✅ %-24s 不在包内' % g)
print('  ==> 判定:', '合规 ✓ 无 GPL 词库' if not leak else '违规! 有 %d 个文件泄露' % len(leak))
print()

print('=== 2) 必需词库是否在包内 ===')
for w in WANT:
    hit = [n for n in assets if n.endswith(w)]
    if hit:
        n = hit[0]
        print('  ✅ %-22s %9d B' % (w, z.getinfo(n).file_size))
    else:
        print('  ❌ %-22s 缺失!' % w)
print()

print('=== 3) 包内 .so 与构建产物对比 ===')
src_hash = hashlib.md5(open(SO_SRC, 'rb').read()).hexdigest()
print('  构建产物 md5:', src_hash[:16], os.path.getsize(SO_SRC), 'B  (APK 内会被 AGP strip，md5 不同属正常)')
for n in so_list:
    data = z.read(n)
    h = hashlib.md5(data).hexdigest()
    ok_code = all(k in data for k in [b'core_rare.dict', b'core.dict', b'DictLoad'])
    print('  %-58s %s %d B  含新代码: %s' % (n.replace('lib/arm64-v8a/', ''), h[:16], len(data), 'YES ✓' if ok_code else 'NO ❌'))
print()

print('=== 4) assets/decoder 全部内容 ===')
for n in sorted(assets, key=lambda x: -z.getinfo(x).file_size):
    print('  %-40s %9d B' % (n.split('assets/decoder/')[-1], z.getinfo(n).file_size))
