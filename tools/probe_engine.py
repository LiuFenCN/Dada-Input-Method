r"""直接和 dada_engine 说协议，验证候选顺序 —— 不需要 GUI，也不需要真机。

为什么要有这个：
  2026-11-17 用户连报三次「修了没生效」，三次都不是代码问题：
  ① HKCU 指着新版、HKLM 还指着 v286，宿主各走一边；
  ② 只换了 dada_tsf.dll，忘了 `dada_engine.exe` 才是算候选的那个进程。
  第 ② 条最隐蔽：DLL 日志里版本号是新的，用户以为已经在测新版本。

用法：
  python tools\probe_engine.py                # 默认 jix / obsi / duoge / duogejian
  python tools\probe_engine.py nzbc wsm       # 自定义

协议（见 src/tsf_proto.rs）：magic 'DADA' + version 1 + body_len + json body。
serde 外部标签：单元变体是 JSON 字符串（"Ping"），带字段的是 {"KeyDown": {...}}。
"""
import json
import socket
import struct
import sys

MAGIC = 0x44414441
VERSION = 1
ADDR = ("127.0.0.1", 5557)


def frame(obj):
    body = json.dumps(obj, ensure_ascii=False).encode("utf-8")
    return struct.pack("<III", MAGIC, VERSION, len(body)) + body


def read_frame(sock):
    head = b""
    while len(head) < 12:
        chunk = sock.recv(12 - len(head))
        if not chunk:
            return None
        head += chunk
    magic, _ver, n = struct.unpack("<III", head)
    if magic != MAGIC:
        raise RuntimeError(f"bad magic {magic:#x}")
    body = b""
    while len(body) < n:
        chunk = sock.recv(n - len(body))
        if not chunk:
            break
        body += chunk
    return json.loads(body.decode("utf-8"))


def send(sock, obj):
    sock.sendall(frame(obj))
    return read_frame(sock)


def key(sock, sid, ch):
    return send(sock, {
        "KeyDown": {
            "sid": sid, "vkey": ord(ch.upper()), "ch": ch,
            "ctrl": False, "shift": False, "alt": False,
        }
    })


def main():
    words = sys.argv[1:] or ["jix", "obsi", "duoge", "duogejian"]
    sid = 1
    with socket.create_connection(ADDR, timeout=10) as sock:
        send(sock, "Ping")
        r = send(sock, "CreateSession")
        if isinstance(r, dict) and r.get("sid"):
            sid = r["sid"]
        for w in words:
            send(sock, {"Reset": {"sid": sid}})
            resp = None
            for ch in w:
                resp = key(sock, sid, ch)
            if not resp:
                print(f"{w}: <no response>")
                continue
            pre = resp.get("preedit", "")
            cands = resp.get("candidates", [])
            print(f"=== {w} ===  preedit={pre!r}  (共 {len(cands)} 个候选)")
            for i, c in enumerate(cands[:9]):
                print(f"  {i + 1}. {c}")


if __name__ == "__main__":
    main()
