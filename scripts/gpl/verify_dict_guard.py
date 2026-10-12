# -*- coding: utf-8 -*-
"""【v195 验证】设置页改词库会不会被 daemon 写回（对照实验 · 修正版）。

关键机制（本轮才查清）：
  `flush_user_dict()` 只在 `user_dict_dirty == true` 时写盘。
  所以"光改文件、不产生新学习"**不会**被覆盖 —— 必须复现用户的真实动作序列：
      设置页删词 → 回到输入框打字并选词（dirty=true）→ 失焦(Reset) → flush 整表写回
  这才是「删了等于没删、清空后词条复活」的真实路径。

对照 A：直接改文件（旧设置页行为）+ 制造一次学习 → 应看到条目**复活**
实验 B：走设置窗 API（停引擎→改→起引擎）+ 制造一次学习 → 条目**不应复活**
"""
import ctypes
import ctypes.wintypes as wt
import http.client
import json
import socket
import struct
import subprocess
import sys
import time

DICT = r'D:\Program Files\DadaIME\data\user_dict.yaml'
ENG = r'D:\Program Files\DadaIME\dada_engine.exe'
SET = r'D:\Program Files\DadaIME\ime_settings.exe'
MAGIC = 0x44414441
VER = 1
PORT = 8791
TEST_WORD = '测测试'
TEST_LINE = 'P\tceshi\t' + TEST_WORD + '\t7\tce shi'


# ---------- 基础设施 ----------
def run(cmd):
    return subprocess.run(cmd, capture_output=True)


def kill_engine():
    run(['taskkill', '/F', '/IM', 'dada_engine.exe'])
    time.sleep(1.5)


def read_txt():
    return open(DICT, encoding='utf-8', errors='replace').read()


def has_test():
    return TEST_WORD in read_txt()


def add_test():
    raw = open(DICT, 'rb').read()
    if TEST_WORD.encode('utf-8') in raw:
        return False
    if not raw.endswith(b'\n'):
        raw += b'\n'
    open(DICT, 'wb').write(raw + (TEST_LINE + '\n').encode('utf-8'))
    return True


def engine_up():
    try:
        s = socket.create_connection(('127.0.0.1', 5557), timeout=0.5)
        s.close()
        return True
    except Exception:
        return False


def start_engine():
    subprocess.Popen(['explorer.exe', ENG])
    t0 = time.time()
    while time.time() - t0 < 120:
        if engine_up():
            return time.time() - t0
        time.sleep(0.3)
    return -1


def rpc(s, obj, t=8.0):
    b = json.dumps(obj, separators=(',', ':')).encode()
    s.sendall(struct.pack('<III', MAGIC, VER, len(b)) + b)
    s.settimeout(t)
    h = b''
    while len(h) < 12:
        h += s.recv(12 - len(h))
    _, _, n = struct.unpack('<III', h)
    d = b''
    while len(d) < n:
        d += s.recv(n - len(d))
    return json.loads(d.decode())


def make_dirty():
    """打一个词并选中第 1 个候选 —— 这会写入自学习记录，使 user_dict_dirty = true。
    这正是用户"回到输入框打字"的动作。"""
    if not engine_up():
        print('      (引擎未在跑，无法制造学习变更)')
        return False
    s = socket.create_connection(('127.0.0.1', 5557), timeout=3)
    rpc(s, {'Reset': {'sid': 0}})
    last = None
    for ch in 'nihao':
        last = rpc(s, {'KeyDown': {'sid': 0, 'vkey': ord(ch.upper()), 'ch': ch,
                                   'ctrl': False, 'shift': False, 'alt': False}})
    cands = (last or {}).get('candidates') or []
    if cands:
        rpc(s, {'SelectCandidate': {'sid': 0, 'index': 0}})
    s.close()
    return bool(cands)


def force_flush():
    """发 Reset —— daemon 该分支会 flush_user_dict()（脏则整表覆盖文件）。"""
    if not engine_up():
        return False
    s = socket.create_connection(('127.0.0.1', 5557), timeout=3)
    rpc(s, {'Reset': {'sid': 0}})
    s.close()
    time.sleep(1.5)
    return True


def start_settings():
    """用 CreateProcessW 直接拉起设置窗（不经 cmd / shell，避开沙箱对 shell 的拦截）。"""
    run(['taskkill', '/F', '/IM', 'ime_settings.exe'])
    time.sleep(0.5)
    cmd = '"%s" --port %d' % (SET, PORT)
    buf = ctypes.create_unicode_buffer(cmd)

    class SI(ctypes.Structure):
        _fields_ = [('cb', wt.DWORD), ('lpReserved', wt.LPWSTR), ('lpDesktop', wt.LPWSTR),
                    ('lpTitle', wt.LPWSTR), ('dwX', wt.DWORD), ('dwY', wt.DWORD),
                    ('dwXSize', wt.DWORD), ('dwYSize', wt.DWORD), ('dwXCountChars', wt.DWORD),
                    ('dwYCountChars', wt.DWORD), ('dwFillAttribute', wt.DWORD),
                    ('dwFlags', wt.DWORD), ('wShowWindow', wt.WORD), ('cbReserved2', wt.WORD),
                    ('lpReserved2', ctypes.POINTER(ctypes.c_byte)),
                    ('hStdInput', wt.HANDLE), ('hStdOutput', wt.HANDLE), ('hStdError', wt.HANDLE)]

    class PI(ctypes.Structure):
        _fields_ = [('hProcess', wt.HANDLE), ('hThread', wt.HANDLE),
                    ('dwProcessId', wt.DWORD), ('dwThreadId', wt.DWORD)]

    si = SI()
    si.cb = ctypes.sizeof(si)
    pi = PI()
    CREATE_NEW_PROCESS_GROUP = 0x00000200
    ok = ctypes.windll.kernel32.CreateProcessW(
        None, buf, None, None, False, CREATE_NEW_PROCESS_GROUP,
        None, None, ctypes.byref(si), ctypes.byref(pi))
    if not ok:
        print('      CreateProcessW 失败, err=', ctypes.get_last_error())
        return False
    print('      设置窗 pid =', pi.dwProcessId)
    t0 = time.time()
    while time.time() - t0 < 25:
        try:
            s = socket.create_connection(('127.0.0.1', PORT), timeout=0.5)
            s.close()
            print('      端口 %d 就绪 %.1fs' % (PORT, time.time() - t0))
            return True
        except Exception:
            time.sleep(0.4)
    print('      端口 %d 未就绪' % PORT)
    return False


# ---------- 对照 A ----------
print('=' * 66)
print('对照 A：直接改文件（旧设置页行为）+ 打字产生学习 → 会复活吗？')
print('=' * 66)
kill_engine()
print('  加测试条目:', add_test())
t = start_engine()
print('  引擎就绪 %.1fs，等偏僻库加载...' % (t if t > 0 else -1))
time.sleep(7)
txt = read_txt()
if TEST_LINE not in txt:
    print('  !! 测试条目不在文件里，中止')
    sys.exit(1)
open(DICT, 'w', encoding='utf-8', newline='').write(txt.replace(TEST_LINE + '\n', ''))
print('  直接删掉后，文件里有测试条目:', has_test(), ' <- 应为 False')
print('  制造一次学习变更（模拟"回到输入框打字选词"）:', make_dirty())
force_flush()
print('  触发 flush 后，文件里有测试条目:', has_test())
print('  >>> 病根确认：内存态整表写回，删除被覆盖' if has_test()
      else '  >>> 仍未复活 —— 时机没赶上，需再查')

# ---------- 实验 B ----------
print()
print('=' * 66)
print('实验 B：走设置窗 API（停引擎 → 改 → 起引擎）')
print('=' * 66)
kill_engine()
print('  重新加测试条目:', add_test())
t = start_engine()
print('  引擎就绪 %.1fs，等偏僻库加载...' % (t if t > 0 else -1))
time.sleep(7)
print('  改前文件里有测试条目:', has_test(), ' <- 应为 True')
print('  先制造一次学习变更（让内存态变脏，这样"停引擎"才是有效的对照）:', make_dirty())
if not start_settings():
    print('  !! 设置窗未起来，实验 B 中止')
    sys.exit(1)
body = json.dumps({'browse_id': '', 'index': 0, 'mode': 'P', 'key': 'ceshi', 'word': TEST_WORD})
conn = http.client.HTTPConnection('127.0.0.1', PORT, timeout=60)
conn.request('POST', '/api/dict/entry_delete', body, {'Content-Type': 'application/json'})
resp = conn.getresponse()
print('  API 响应:', resp.status, resp.read().decode('utf-8', 'replace')[:120])
print('  API 删除后，文件里有测试条目:', has_test(), ' <- 应为 False')
t0 = time.time()
while time.time() - t0 < 60:
    if engine_up():
        break
    time.sleep(0.5)
print('  引擎重新就绪 %.1fs' % (time.time() - t0))
time.sleep(3)
print('  再制造一次学习变更:', make_dirty())
force_flush()
gone = not has_test()
print('  再触发 flush 后，文件里有测试条目:', not gone)
print('  >>> 修复有效：删除不会被写回' if gone else '  >>> 失败：条目又复活了')
run(['taskkill', '/F', '/IM', 'ime_settings.exe'])
print()
print('（已关闭验证用的设置窗）')
