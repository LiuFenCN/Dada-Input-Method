#!/usr/bin/env python3
"""哒哒输入法 · Linux（KDE Plasma Wayland + IBus）一键端到端验证。

目的只有一个：**一条命令回答「链路通不通、断在哪一环」**。

之前每改一次要在 Fedora 上手动跑构建、装、重启 IBus、开 KWrite、手打、
看候选框、翻引擎日志 —— 十几步、每步都可能记错，一轮十几分钟，而且
"这次比上次好还是坏"没有可比对的输出。本脚本把这条回路固化成带编号的
检查项，每项 PASS/FAIL/WARN/SKIP，外加一份可存档的证据目录。

被验证的链路（KDE Wayland，2026-10-10 从二进制里挖实的）：

    KWin ──zwp_input_method_v2──▶ ibus-ui-gtk3(IM) ──D-Bus──▶ dada-ibus ──▶ ime-core
    候选 UI 由自研 dada-panel 渲染（抢占 org.freedesktop.IBus.Panel）——
    stock 面板 ibus-ui-gtk3 渲染我们的候选表必崩（SIGSEGV，2026-10-13 实测，
    同 Fedora bugzilla 2437635），所以面板环节也是自己的代码。

任何一环断了，症状都是"打不出中文"，但根因完全不同，所以检查项严格按
链路顺序排 —— **第一个 FAIL 处就是断点**，它之前都是好的：

    S1 环境自检          依赖齐不齐、能不能拿到图形会话环境、组件描述装上了没
    S2 IBus daemon       私有 socket 能否读到 Address 属性（这台没有 GetVersion）
    S2b 候选面板         daemon 的 --panel 进程（自研 dada-panel）在跑
    S2c 状态图标         桌面 StatusNotifierWatcher 的已注册列表里有面板 ——
                         KDE 注册失败**不报错**，只能反查（详见 step_tray 注释）
    S2d 设置窗           对面板的 SNI 发 Activate，X 窗口树里要出现 dada-settings，
                         再发一次要收掉（自绘 override-redirect，KWin 不参与）
    S3 引擎进程          引擎由 IBus 按 <exec> **按需拉起**，所以这里没进程是正常的；
                         要抓的是"别出现第二个"（重复实例会抢按键）
    S4 首选项可见        组件表 Engines 含 dada 且 language=zh_CN ——
                         「输入偏好设置 → 添加输入法」只读这张表
    S5 引擎激活          GlobalEngine 切到 dada（这一步本身会触发 IBus spawn 引擎），
                         并且此刻**恰好一个**引擎进程
    S5a 运行时注册       ActiveEngines 含 dada（必须排在 S5 之后：没 spawn 之前它是空的）
    S5b 当前模式         读引擎写的 ~/.cache/dada/state，读不到才退日志启动行
    S6 全拼端到端        候选窗出现 + 上屏「你好」
    S7 双拼端到端        上屏「你好」
    S8 模式环无五笔      连按切换键的轨迹应是 全拼→双拼→英文（旧 4 档环会停在英文）
    S8b 配置热应用       改 ~/.config/dada/ui.conf 后不重启引擎就该换模式
    S11 自学习           选第 3 候选 → 落盘 ~/user_dict.txt → 下次同串它顶到首位
    S9 按键到达引擎      证据分级：端到端上屏 > 「切换模式 ->」> CreateEngine
    S10 截图存档

链路之外还有一组 **SC 发行包内容**（随包许可文本 / GPL 词库残留 / 依赖口径）：
它和"通不通"无关，但决定"能不能对外发"，所以每次跑都查，缺文本直接 FAIL。

用法：

    ./verify.py                 # 只验证（假定已跑过 install_dev.sh）
    ./verify.py --build         # 先 cargo build --release + install_dev.sh 再验证
    ./verify.py --no-restart    # 不清场（不 stop 旧服务、不 kill 引擎进程，保留现场排查时用）
    ./verify.py --case pinyin   # 只跑一个用例

**SSH 里也能跑**：`bootstrap_env()` 从 kwin_wayland 的命令行反推
WAYLAND_DISPLAY / DISPLAY / XAUTHORITY，不靠"必须在桌面终端里跑"。

依赖：python3-evdev、python3-xlib、gdbus(gio)、spectacle 或 import(ImageMagick)。
uinput 注入要 root（`/dev/uinput` 是 `crw------- root root`），脚本走 `sudo -n`。
"""

import argparse
import os
import re
import shlex
import shutil
import socket
import subprocess
import sys
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent.parent            # .../dadashurufa
INSTALL_PREFIX = Path(os.environ.get("DADA_PREFIX",
                                     str(Path.home() / "dadashurufa-install")))
ENGINE_BIN = INSTALL_PREFIX / "bin" / "dada-ibus"
PANEL_BIN = INSTALL_PREFIX / "bin" / "dada-panel"
UNIT = "dada-ibus.service"      # 旧部署的引擎单元；现在只用来判断"还在不在"
WAYLAND_DESKTOP = (Path.home() / ".local/share/applications"
                   / "dadashurufa-wayland.desktop")

# 引擎自己追加写的日志文件（和 dada-ibus.rs 的 log_file() 保持同一套回退顺序）。
ENGINE_LOG = Path(os.environ.get(
    "DADA_LOG",
    str(Path(os.environ.get("XDG_CACHE_HOME",
                            str(Path.home() / ".cache"))) / "dada-ibus.log")))

# 引擎的模式循环顺序，必须与 dada-ibus.rs 的 Mode::next() 一致。
MODE_ORDER = ["全拼", "双拼", "五笔", "英文"]

# 引擎写的运行态文件（候选面板画托盘图标读它）。路径规则见 shared/ui_config.rs。
STATE_PATH = Path(os.environ.get("XDG_CACHE_HOME", str(Path.home() / ".cache"))) / "dada" / "state"

# 设置窗/引擎共用的配置。`DADA_UI_CONF` 可覆盖（与 ui_config::conf_path 一致）。
CONF_PATH = Path(os.environ.get("DADA_UI_CONF",
                                str(Path(os.environ.get("XDG_CONFIG_HOME",
                                                        str(Path.home() / ".config")))
                                     / "dada" / "ui.conf")))

# 个人词库（自学习落盘处）。路径由启动包装固化：`DADA_USER_DICT`，默认 `~/user_dict.txt`
# —— 与 dadashurufa.spec / install_dev.sh 里那行 export 保持一致。
USER_DICT_PATH = Path(os.environ.get("DADA_USER_DICT", str(Path.home() / "user_dict.txt")))

# S11 自学习的靶子串：全拼输入。选第几候选**运行时从面板候选表里挑**
# （见 step_user_dict），因为学一次之后该词就会往上挪，写死序号会点到别的词。
# 条件：第 k 项（k≥2）必须是多字、且读音正好等于该串 —— `canonical_pinyin_key`
# 会把单字重键到它自身的读音下。词库换了先跑 diag_cand_dump 确认。
LEARN_INPUT = "laoshi"

# 面板日志（`dada-panel.rs::log_file()`，`DADA_PANEL_LOG` 可覆盖）。里面每帧候选都有一条
# `Show: cursor=… cands=["老师", "老世", …]` —— 这是唯一能拿到"引擎这一下到底给了哪些候选"
# 的入口（X 窗口只给几何，不给文字）。
PANEL_LOG = Path(os.environ.get("DADA_PANEL_LOG",
                                str(Path(os.environ.get("XDG_CACHE_HOME",
                                                        str(Path.home() / ".cache")))
                                     / "dada-panel.log")))

# 切模式用的键：**Ctrl+Space**（`handle_key` 无条件认，任何模式都切到 `Mode::next()`）。
# 旧版用 Shift+字母（`N`）切，但英文模式里 Shift+字母要留给大写输入 —— 否则英文打不出
# 大写、空闲时按 Shift+H 还会切走模式，所以现在只有在**非英文模式且未组词**时
# Shift+字母才切模式；自动化统一用 Ctrl+Space（uinject 记法 `"^ "`）。
MODE_KEY = "^ "

PASS, FAIL, WARN, SKIP = "PASS", "FAIL", "WARN", "SKIP"
RESULTS = []


# ---------------------------------------------------------------- 小工具

def head(s):
    print(f"\n\033[1m{s}\033[0m", flush=True)


def record(status, name, msg="", detail=""):
    # 外部命令的输出可能极大（IBus 的 Engines 属性一次就 540KB），
    # 一律截断，只留尾部 —— 报错信息在末尾。
    detail = (detail or "").replace("\r", "")
    RESULTS.append((status, name, msg[:400], detail))
    color = {PASS: "32", FAIL: "31", WARN: "33", SKIP: "36"}[status]
    print(f"  \033[{color}m{status:<4}\033[0m {name:<24} {msg[:400]}", flush=True)
    if detail and status in (FAIL, WARN):
        for ln in detail.strip().splitlines()[-6:]:
            print(f"        │ {ln[:300]}", flush=True)


def run(cmd, timeout=90):
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
        return p.returncode, (p.stdout or "") + (p.stderr or "")
    except FileNotFoundError:
        return 127, f"命令不存在: {cmd[0]}"
    except subprocess.TimeoutExpired:
        return 124, f"超时 {timeout}s: {' '.join(map(str, cmd))}"


def sh(cmd, timeout=120):
    """跑 shell 命令串。只用于本脚本内部拼好的常量命令（外部输入一律 shlex.quote）。"""
    try:
        p = subprocess.run(cmd, shell=True, capture_output=True, text=True,
                           timeout=timeout)
        return p.returncode, (p.stdout or "") + (p.stderr or "")
    except subprocess.TimeoutExpired:
        return 124, f"超时 {timeout}s: {cmd}"


def _addr_alive(addr):
    """试连 unix socket，验这个地址后面真的有 daemon 在听。"""
    m = re.match(r"unix:path=([^,]+)", addr)
    if not m:
        return False
    s = socket.socket(socket.AF_UNIX)
    try:
        s.connect(m.group(1))
        return True
    except OSError:
        return False
    finally:
        s.close()


def ibus_address():
    """取 IBus daemon 的私有地址（与引擎里 `ibus_address()` 同一套取法）。

    Wayland 下 session bus 上那个 `org.freedesktop.IBus` 只是 ibus-ui-gtk3 的
    占位对象，拿它检查会把"daemon 正常"误判成"daemon 死了"。

    🔴 候选地址必须**逐个验活**：环境变量 / kwin 的 environ 里可能留着
    已被杀掉的旧 daemon 的地址（socket 文件还在但无人监听 ⇒ "连接被拒绝"，
    2026-10-13 实测）。
    """
    cands = []
    a = os.environ.get("IBUS_ADDRESS", "").strip()
    if a:
        cands.append(("env IBUS_ADDRESS", a))
    busdir = Path.home() / ".config" / "ibus" / "bus"
    # `-unix-wayland-0` 才是当前会话；`-unix-0` 常是 X11 时代留下的过期文件
    if busdir.is_dir():
        for suffix in ("-unix-wayland-0", "-unix-0"):
            for p in sorted(busdir.iterdir()):
                if not p.name.endswith(suffix):
                    continue
                try:
                    for line in p.read_text(errors="ignore").splitlines():
                        if line.startswith("IBUS_ADDRESS="):
                            cands.append((p.name, line.split("=", 1)[1].strip()))
                            break
                except OSError:
                    pass
    for src, addr in cands:
        if _addr_alive(addr):
            return addr
    return cands[0][1] if cands else None


def bootstrap_env():
    """从桌面会话补全环境变量，让**纯 SSH 会话也能跑完整验证**。

    SSH 进来 `XDG_SESSION_TYPE=tty`、没有 WAYLAND_DISPLAY/DISPLAY/XAUTHORITY，
    直接跑会导致 kwrite/spectacle/uinput 全挂。这些值不用猜：kwin_wayland 的
    命令行里就写着 `--socket wayland-0 --xwayland-display :0
    --xwayland-xauthority /run/user/1000/xauth_XXXX`。
    """
    got = []
    if not os.environ.get("XDG_RUNTIME_DIR"):
        os.environ["XDG_RUNTIME_DIR"] = f"/run/user/{os.getuid()}"
        got.append("XDG_RUNTIME_DIR")
    if not os.environ.get("DBUS_SESSION_BUS_ADDRESS"):
        os.environ["DBUS_SESSION_BUS_ADDRESS"] = \
            f"unix:path={os.environ['XDG_RUNTIME_DIR']}/bus"
        got.append("DBUS_SESSION_BUS_ADDRESS")

    _rc, cmd = run(["sh", "-c", "tr '\\0' ' ' < /proc/$(pgrep -x kwin_wayland | head -1)/cmdline"])
    if cmd:
        if not os.environ.get("WAYLAND_DISPLAY"):
            m = re.search(r"--socket (\S+)", cmd)
            if m:
                os.environ["WAYLAND_DISPLAY"] = m.group(1)
                got.append("WAYLAND_DISPLAY")
        if not os.environ.get("DISPLAY"):
            m = re.search(r"--xwayland-display (\S+)", cmd)
            if m:
                os.environ["DISPLAY"] = m.group(1)
                got.append("DISPLAY")
        if not os.environ.get("XAUTHORITY"):
            m = re.search(r"--xwayland-xauthority (\S+)", cmd)
            if m:
                os.environ["XAUTHORITY"] = m.group(1)
                got.append("XAUTHORITY")
    os.environ.setdefault("XDG_SESSION_TYPE", "wayland")
    # kwin 的 environ 里有权威的 XDG_SESSION_TYPE，能读就读（需要 sudo，读不到就算了）。
    _rc, out = run(["sh", "-c",
                    "sudo -n tr '\\0' '\\n' < /proc/$(pgrep -x kwin_wayland | head -1)/environ "
                    "2>/dev/null | grep -E '^XDG_CURRENT_DESKTOP=' | head -1"])
    # ⚠️ 只搬 XDG_CURRENT_DESKTOP。GTK_IM_MODULE / QT_IM_MODULE 在 Wayland 下
    # **必须不设**（KDE Discuss 官方结论：设了会让应用绕开 Wayland IM 协议），
    # 从 kwin 的 environ 里把它们抄过来是帮倒忙。
    for ln in out.splitlines():
        if "=" not in ln:
            continue  # 这行是 stderr 混进来的杂音，不是环境变量
        k, v = ln.split("=", 1)
        if k not in os.environ:
            got.append(k)
        os.environ[k] = v
    return got


def ibus_get(prop):
    """读 IBus 顶层对象的**属性**。

    🔴 2026-10-12 在 fedora66 实测：这台 ibus-1.5.34 的 `org.freedesktop.IBus`
    接口上**没有 `GetVersion` 方法**（报 UnknownMethod），只有属性
    `Address / CurrentInputContext / Engines / GlobalEngine / EmbedPreeditText / ActiveEngines`。
    所以 `ibus_doctor.sh` 里用 GetVersion 判"daemon 死没死"是**错的**，会把健康的
    daemon 判成死的。
    ⚠️ 也**绝不能**用 GetAll —— `Engines` 属性里塞了全部 xkb 引擎描述，一次输出 540KB。
    """
    return _ibus_retry(lambda: sh(
        f"gdbus call {_dest()} --dest org.freedesktop.IBus "
        f"--object-path /org/freedesktop/IBus "
        f"--method org.freedesktop.DBus.Properties.Get "
        f"org.freedesktop.IBus {prop}", timeout=25))


def ibus_call(method, args=""):
    return _ibus_retry(lambda: sh(
        f"gdbus call {_dest()} --dest org.freedesktop.IBus "
        f"--object-path /org/freedesktop/IBus "
        f"--method org.freedesktop.IBus.{method} {args}", timeout=25))


def _dest():
    addr = ibus_address()
    return f"--address {shlex.quote(addr)}" if addr else "--session"


def _ibus_retry(fn):
    """gdbus 连不上就歇 2s 用**新读的地址**再试一次。

    daemon 被重拉的瞬间旧 socket 会消失（"无法连接：没有那个文件或目录"），
    新地址文件要等它写完 —— 一次重试能吸收掉这个窗口期，别把瞬时抖动判成断链。
    """
    rc, out = fn()
    if rc != 0 and ("无法连接" in out or "Failed to connect" in out
                    or "Connection refused" in out or "没有那个文件" in out):
        time.sleep(2)
        rc, out = fn()
    return rc, out


class Journal:
    """从某个时间点起读**引擎自己的日志文件**，用来找按键/模式切换的证据。

    🔴 2026-10-13 换了来源：引擎现在由 IBus 按组件 xml 的 `<exec>` 拉起，而
    **IBus 会收掉子进程的 stderr** —— 实测 `journalctl --user -u ibus.service`
    里我们一行都没有，S5b/S8/S9 全靠这些行，全绿链路会被读成空。
    ⇒ 改读引擎自己追加写的 `~/.cache/dada-ibus.log`（见 dada-ibus.rs 的
    `log_file()`，`DADA_LOG` 可覆盖）。

    切片用**字节偏移**而不是时间：同一秒里的多个动作、时钟精度、时区都会让
    时间筛误判，而偏移是精确的。
    """

    def __init__(self):
        self.since = 0

    def mark(self):
        self.since = ENGINE_LOG.stat().st_size if ENGINE_LOG.is_file() else 0

    def text(self):
        if not ENGINE_LOG.is_file():
            return ""
        try:
            with open(ENGINE_LOG, "r", encoding="utf-8", errors="replace") as f:
                f.seek(self.since)
                return f.read()
        except OSError:
            return ""


# ---------------------------------------------------------------- 注入 / 探针

def inject(seq, delay=0.09):
    """注入按键。🔴 **必须 sudo**：fedora66 实测 `/dev/uinput` 是 `crw------- root root`，
    普通用户即使在 input 组也拿不到（该机没配 udev 规则）。用 `sudo -n`，
    免密失败就直接报错让人去配 —— 别静默跳过，那样 S6 会假成"打不出字"。
    """
    rc, out = run(["sudo", "-n", "python3", str(HERE / "uinject.py"), seq, str(delay)],
                  timeout=180)
    if rc != 0 and "password" in out.lower():
        record(FAIL, "uinput sudo", "sudo -n 需要密码：给 liuliu 配 NOPASSWD 或加 udev 规则", out)
    return rc == 0, out


class CandWatcher(threading.Thread):
    """后台扫 X 窗口，记录候选条是否出现过、出现在哪儿。

    dada-panel 画的是 override-redirect 的 X11 窗口（经 XWayland，KWin 不管，
    Xlib 扫得到）。**必须与注入同时进行** —— 候选条只在组词期间存在，事后
    再扫必然扫不到。
    """

    CLASS_KEY = "dada-panel"

    def __init__(self):
        super().__init__(daemon=True)
        self.seen = None
        self.dead = False

    def run(self):
        try:
            from Xlib import display
            d = display.Display()
            root = d.screen().root
        except Exception:
            return
        while not self.dead:
            try:
                for c in root.query_tree().children:
                    self._probe(c)
            except Exception:
                return
            time.sleep(0.05)

    def _probe(self, win):
        try:
            cls = win.get_wm_class()
            if not cls or self.CLASS_KEY not in (cls[0] or "").lower():
                return
            if not win.get_attributes().override_redirect:
                return
            g = win.get_geometry()
            # 候选条：竖排候选可到 9 行（~350px）；mono 字体下整条可能只有几十宽
            if g.width < 40 or g.height > 500:
                return
        except Exception:
            return
        if self.seen is None or g.width > self.seen[2]:
            self.seen = (g.x, g.y, g.width, g.height)

    def stop(self):
        self.dead = True


class Target:
    """一个 KWrite 窗口 + 它打开的**空**文件。

    为什么用空文件，而不是"写点内容再用 Ctrl+A 全选替换"：空文件没有选区、
    没有历史内容，Ctrl+S 之后磁盘上就是本次上屏的文本，断言零歧义；也不用
    赌"IM 上屏会不会替换选区"这种 Qt 行为。
    """

    def __init__(self, art_dir, tag):
        self.path = art_dir / f"{tag}.txt"
        self.path.write_text("")
        self.proc = None

    def open(self):
        self.proc = subprocess.Popen(["kwrite", str(self.path)],
                                     stdout=subprocess.DEVNULL,
                                     stderr=subprocess.DEVNULL)
        # KWin 给新窗口的焦点有延迟，注入太早会丢前几个键（实测踩过）。
        time.sleep(2.5)

    def close(self):
        if not self.proc:
            return
        try:
            self.proc.terminate()
            self.proc.wait(timeout=5)
        except Exception:
            self.proc.kill()

    def read(self):
        try:
            return self.path.read_text(errors="ignore")
        except OSError as e:
            return f"<读取失败 {e}>"


def type_and_commit(art_dir, tag, keys):
    """开一个干净的 KWrite，打 `keys`，Ctrl+S 落盘。返回 (文件内容, 候选窗几何)。"""
    t = Target(art_dir, tag)
    t.open()
    w = CandWatcher()
    w.start()
    inject(keys + " ^s")
    time.sleep(0.5)
    w.stop()
    got = t.read()
    cand = w.seen
    t.close()
    return got, cand


def panel_mark():
    """面板日志的当前字节偏移（同 `Journal.mark`：用偏移筛，不用时间筛）。"""
    return PANEL_LOG.stat().st_size if PANEL_LOG.is_file() else 0


def panel_candidates(since):
    """取 `since` 之后**最后一条** `Show: … cands=[…]` 的候选列表。

    面板每收到一次 `UpdateLookupTable` 就打一条，所以"最后一条"就是当前组词态的
    候选表。列表是 Rust 的 `{:?}` 调试格式（`"老师", "老世"`），只取引号里的项。
    """
    if not PANEL_LOG.is_file():
        return []
    try:
        with open(PANEL_LOG, "r", encoding="utf-8", errors="replace") as f:
            f.seek(since)
            txt = f.read()
    except OSError:
        return []
    frames = re.findall(r"cands=\[(.*?)\]", txt, re.S)
    if not frames:
        return []
    return re.findall(r'"([^"]*)"', frames[-1])


def compose_once(learn_input=LEARN_INPUT, settle=0.6):
    """在**已打开**的窗口里组一次词，返回面板这一帧的候选表。

    每次都要现读：选中一个词之后它会往上挪（进 USER_TIER 档），下一轮按老序号点
    到的就是别的词。
    """
    mark = panel_mark()
    inject(learn_input)
    time.sleep(settle)
    return panel_candidates(mark)


def press_pick(index):
    """按数字键选第 `index` 项（0 基）。🔴 串里不能有空格 —— uinject 把空格解析成
    一次空格按键，`3 ` 会先把首位选走。"""
    inject(f"{index + 1}")
    time.sleep(0.3)


def press_drop():
    """Esc 丢组词：只看排序、不产生学习记录，也不把拼音留在文档里。"""
    inject("<esc>")
    time.sleep(0.3)


def user_dict_rows(key=None, mode="P"):
    """读个人词库的 TSV 行（`mode<TAB>key<TAB>word<TAB>count<TAB>[拼音]`）。"""
    if not USER_DICT_PATH.is_file():
        return []
    rows = [l.split("\t") for l in
            USER_DICT_PATH.read_text(errors="ignore").splitlines() if l.strip()]
    rows = [f for f in rows if len(f) >= 3 and f[0] == mode]
    return [f for f in rows if key is None or f[1] == key]


def switch_mode(want, cur):
    """按 Ctrl+Space 把引擎切到 `want` 模式（任何模式下都有效，见 MODE_KEY 注释）。

    切没切成不靠猜：看 journal 里有没有对应的「切换模式 ->」。
    """
    n = (MODE_ORDER.index(want) - MODE_ORDER.index(cur)) % len(MODE_ORDER)
    if n == 0:
        return True
    before = len(re.findall(r"切换模式 -> ", J.text()))
    for _ in range(n):
        ok, out = inject(MODE_KEY)
        if not ok:
            record(FAIL, "切模式", f"注入 {MODE_KEY} 失败", out)
            return False
        time.sleep(0.25)
    time.sleep(0.4)
    hits = re.findall(r"切换模式 -> (\S+)", J.text())
    if len(hits) >= before + n and hits[-1] == want:
        return True
    record(WARN, "切模式", f"要切到 {want}（按 {n} 次），journal 只看到 {hits}")
    return False


def switch_mode_focused(want, cur):
    """同 `switch_mode`，但按键前先开一个**有输入焦点的窗口**。

    🔴 这不是保险措施，是必需品。Wayland 下没有聚焦的文本窗口时，注入的按键
    **根本到不了引擎**——2026-10-13 实测：用例的 KWrite 一关，随后注入的
    `<esc>` / `N` 在 journal 里连 PKE 行都没有（引擎压根没收到），于是
    "切模式"永远看不到 `切换模式 ->`，S7/S8 假红。

    `switch_mode` 只管按顺序注入并判 journal；焦点由这里提供。
    `EngineState::reset()` 不动 `mode`，所以窗口用完即关、模式不会丢。
    """
    t = Target(ART, "focuswin")
    t.open()
    try:
        return switch_mode(want, cur)
    finally:
        t.close()


# ---------------------------------------------------------------- 各检查项

def step_build():
    head("S0 构建与部署")
    if not (REPO / "Cargo.toml").is_file():
        record(SKIP, "S0 build", f"找不到仓库根 {REPO}，跳过构建")
        return
    rc, out = run(["cargo", "build", "--release", "-p", "ime-linux",
                   "--bin", "dada-ibus", "--bin", "dada-panel", "--bin", "dada-keyviz"], timeout=1200)
    if rc != 0:
        record(FAIL, "S0 cargo build", "编译失败", out)
        return
    record(PASS, "S0 cargo build", "")
    # 🔴 先停掉在跑的引擎再拷二进制：Linux 覆盖**正在运行的可执行文件**会 ETXTBSY
    # （"文本文件忙"），install_dev.sh 直接失败。2026-10-13 起引擎由 IBus 按
    # <exec> 按需拉起、不再有 systemd 服务，所以只能按进程名清（旧部署的单元
    # 也顺手 disable，免得它和 IBus 各拉一份、两个引擎抢按键）。
    sh(f"systemctl --user disable --now {UNIT} 2>/dev/null", timeout=40)
    run(["pkill", "-f", "dada-ibus"])
    time.sleep(0.5)
    rc, out = sh(f"bash {REPO / 'ime-linux/packaging/install_dev.sh'} "
                 f"{shlex.quote(str(INSTALL_PREFIX))}", timeout=600)
    record(PASS if rc == 0 else FAIL, "S0 install_dev",
           "" if rc == 0 else "部署失败", out)
    # 🔴 daemon **不能杀**（2026-10-13 下午实测）：杀掉后 KWin 会在不可预知的
    #    时刻（本机实测 51s 后）重拉一整套全新栈，GlobalEngine/组件表全部清零，
    #    S5 刚设置好的激活状态作废，S6 注入的按键全进真空 —— 上屏恒为空。
    #    构建后只需要换引擎二进制：杀引擎进程，daemon 会按 <exec> 重新拉起。
    #    daemon 真不在（冷启动/首次安装）才由 ensure_daemon() 兜底拉起。
    sh("systemctl --user disable --now ibus.service 2>/dev/null", timeout=30)
    # 🔴 面板换血：--panel 改指 dada-panel 后，旧栈必须**整体**重启才生效 ——
    #    只杀裸面板/daemon 没用：IM 服务端（KWin 的子进程）还攥着旧的
    #    --daemon-args，会自己把带旧参数的 daemon 再拉起来（2026-10-13 实测）。
    #    所以连 IM 服务端一起送走，然后等 KWin 按新 desktop Exec 重拉
    #    （本机实测 ~50s），等不到才自己拉。此刻状态清零无所谓：S5 重新激活。
    rc_stock, _ = run(["pgrep", "-f", r"^/usr/libexec/ibus-ui-gtk3$"])
    rc_ours, _ = run(["pgrep", "-f", "install/bin/dada-panel"])
    if rc_stock == 0 and rc_ours != 0:
        run(["pkill", "-f", r"^/usr/libexec/ibus-ui-gtk3$"])
        run(["pkill", "-f", r"ibus-ui-gtk3 --enable-wayland-im"])
        run(["pkill", "-x", "ibus-daemon"])
        time.sleep(1)
        record(WARN, "S0 面板换血",
               "旧栈在跑（--panel 还指向已退役的 ibus-panel-x11），整体重启等 KWin 重拉")
        ok, info = ensure_daemon(wait_kwin=75)
    else:
        ok, info = ensure_daemon()
    record(PASS if ok else WARN, "S0 IBus 可用", info)


def step_env():
    head("S1 环境自检")
    wl, xs = os.environ.get("WAYLAND_DISPLAY", ""), os.environ.get("DISPLAY", "")
    if not wl and not xs:
        record(FAIL, "S1 图形会话",
               "补不到 WAYLAND_DISPLAY/DISPLAY：kwin_wayland 没在跑，还是没配 sudo 免密？")
    else:
        record(PASS, "S1 图形会话", f"WAYLAND={wl or '-'} DISPLAY={xs or '-'} "
                                    f"SESSION={os.environ.get('XDG_SESSION_TYPE', '?')}")

    missing = [t for t in ("kwrite", "gdbus", "pgrep") if shutil.which(t) is None]
    for t in missing:
        record(FAIL, f"S1 缺 {t}", "PATH 里找不到")

    rc, out = run(["python3", "-c", "import evdev"])
    record(PASS if rc == 0 else FAIL, "S1 evdev", "" if rc == 0 else "装 python3-evdev", out)
    rc, out = run(["python3", "-c", "import Xlib"])
    record(PASS if rc == 0 else WARN, "S1 xlib",
           "" if rc == 0 else "装 python3-xlib，否则候选窗检查会静默跳过", out)

    rc, out = run(["sudo", "-n", "true"])
    record(PASS if rc == 0 else FAIL, "S1 sudo 免密",
           "" if rc == 0 else "uinput 要 root：给 sudo 配 NOPASSWD（见 inject 注释）", out)

    if not ENGINE_BIN.is_file():
        record(FAIL, "S1 引擎二进制", f"{ENGINE_BIN} 不存在：先 --build 或跑 install_dev.sh")
    else:
        record(PASS, "S1 引擎二进制", str(ENGINE_BIN))
    # 🔴 组件描述文件在不在 —— 它就是用户「首选项里找不到哒哒」的那一条。
    #    只有 /usr/share 这份会被扫（用户目录不扫，2026-10-13 实测）。
    comp = Path("/usr/share/ibus/component/dada.xml")
    record(PASS if comp.is_file() else FAIL, "S1 IBus 组件描述",
           str(comp) if comp.is_file() else
           "缺失 ⇒ 「添加输入法」列表里没有哒哒：跑 install_dev.sh（它会 sudo 装）")
    panel_comp = Path("/usr/share/ibus/component/gtkpanel.xml")
    if panel_comp.is_file() and "dada-panel" in panel_comp.read_text(errors="ignore"):
        record(PASS, "S1 面板组件", "gtkpanel.xml → dada-panel（无 --panel 时的兜底）")
    else:
        record(WARN, "S1 面板组件",
               "gtkpanel.xml 还指向 stock —— 正常路径走 desktop 的 --panel，"
               "此项只是兜底；重跑 install_dev.sh 可改写")


def step_release_contents():
    """发行包内容合规（许可文本 / GPL 残留 / 依赖口径）。

    与输入链路无关，所以放在最前面单独跑：链路全绿但发行包没带许可全文，
    照样是不能对外发的东西。三条判据都是"以前只写在文档里、没人卡"的：

      1. MIT/BSD 的二进制分发条款要求**随包复现**许可全文，给 GitHub 链接不算。
      2. GPL 词库只要有一次被装进 $PREFIX，"发行包不含 GPL"就成了假话
         （install_dev.sh 跳过 + 清理旧残留，这里验证清理真的生效）。
      3. `ibus-libpinyin` 这类 GPL **引擎**不得成为依赖或前置安装步骤
         （LGPL 的 ibus 框架包不在禁止之列）。
    """
    head("SC 发行包内容（许可文本 / GPL 残留 / 依赖口径）—— 独立于输入链路")

    for name, marker, why in (
            ("LICENSE.txt", "GNU AFFERO GENERAL PUBLIC LICENSE", "本产品自己的许可"),
            ("THIRD_PARTY.txt", "MIT License", "词库数据源的 MIT 许可全文")):
        # 两种布局都认：开发前缀（install_dev.sh 把文本放在 $PREFIX 下）与 RPM 的
        # FHS 位置（/usr/share/licenses/dadashurufa/）。🔴 用 `DADA_PREFIX=/usr`
        # 让 verify 走装包路径时，只看 $PREFIX 会误报"发行包没带许可"。
        cand = [prefix / name for prefix in (
            INSTALL_PREFIX, Path("/usr/share/licenses/dadashurufa"),
            Path("/usr/share/doc/dadashurufa"))]
        p = next((c for c in cand if c.is_file()), cand[0])
        if not p.is_file():
            record(FAIL, f"SC {name}", f"{p} 不存在（找过 {[str(c) for c in cand]}）"
                                       f" —— install_dev.sh/RPM 没随包发{why}")
            continue
        txt = p.read_text(encoding="utf-8", errors="replace")
        if marker in txt:
            record(PASS, f"SC {name}", f"{len(txt)} 字符，含「{marker}」")
        else:
            record(FAIL, f"SC {name}", f"{p} 里没有「{marker}」，不像{why}那份文本")

    dic = next((d for d in (INSTALL_PREFIX / "decoder",
                            Path("/usr/share/dadashurufa/decoder")) if d.is_dir()),
               INSTALL_PREFIX / "decoder")
    if not dic.is_dir():
        record(WARN, "SC GPL 残留", f"{dic} 不存在，没法查")
    else:
        # v382：wubi86 已换成极点五笔 86 表（授权 Freely redistributable），
        # Linux 也要五笔 ⇒ 不再算残留，改为断言它**必须存在**。
        hit = sorted(f.name for f in dic.iterdir()
                     if re.match(r"^(base|en|en_ext)\.dict(\.yaml)?$", f.name)
                     or f.name.startswith("stroke."))
        has_wubi = any(f.name.startswith("wubi86.dict") for f in dic.iterdir())
        problems = list(hit)
        if not has_wubi:
            problems.append("<缺 wubi86.dict.yaml>")
        record(FAIL if problems else PASS, "SC GPL 残留",
               f"发行目录问题：{problems}" if problems else
               f"无 base/en/en_ext/stroke，且 wubi86 在包内（{len(list(dic.iterdir()))} 个词库文件）")

    # 依赖口径：只盯"包管理器命令 + GPL 引擎名"同一行，机制说明里提
    # libpinyin 是合法的（dada-ibus.rs 的注释就在解释私有地址）。
    pkgs = REPO / "ime-linux"
    if not pkgs.is_dir():
        record(SKIP, "SC 依赖口径", f"找不到 {pkgs}（仓库快照不完整？）")
        return
    rc, out = sh(f"grep -rnE '(dnf|apt-get|yum|pacman|zypper)[^|&;]*"
                 f"(libpinyin|typing-booster|sunpinyin|rime|weasel)' "
                 f"{shlex.quote(str(pkgs))} 2>/dev/null")
    record(FAIL if rc == 0 else PASS, "SC 依赖口径",
           "安装脚本/文档把 GPL 引擎写成了依赖" if rc == 0 else
           "没有脚本或文档要求安装第三方中文引擎")
    if rc == 0:
        print("        │ " + out.strip()[:300], flush=True)


def ensure_panel():
    """确认自研候选面板 dada-panel 在跑（不主动拉起）。

    正常路径：KWin 拉起 IM 桥（desktop Exec），`--exec-daemon` 带出的
    ibus-daemon 按 `--panel <面板路径>` 把面板作为 lifeline 子进程直接 spawn
    （2026-10-13 实测：--panel 才是面板的来源；旧包装 ibus-panel-x11 exec 的
    stock ibus-ui-gtk3 已退役）。这里只做确认。
    🔴 **绝不能杀占着 Panel 名的进程**（stock 裸面板也在内）：名字一消失
    daemon 就自杀退出（2026-10-13 实测：pkill 裸面板 → daemon 秒退 → KWin
    重拉整套栈 → 地址文件换新 → 半条 verify 连死 socket）。D-Bus 的
    REPLACE_EXISTING 也顶替不了没设 AllowReplacement 的 owner —— 「抢名换
    面板」这条路走不通，面板换血只能靠重启 IBus。

    🔴 面板路径**不能写死**：RPM 装在 `/usr/bin/dada-panel`，开发装在
    `$PREFIX/bin/dada-panel`，两条都是合法部署（2026-10-14 起 RPM 是主路径，
    早先这里只认 `install/bin/` 会在装好 RPM 的机器上误判 S2b FAIL）。
    以在跑的 daemon 命令行里的 `--panel` 为准来核对。
    """
    rc, out = run(["pgrep", "-a", "-x", "dada-panel"])
    pids = out.strip().splitlines() if rc == 0 and out.strip() else []
    _rc, dline = run(["pgrep", "-a", "-f", "ibus-daemon"])
    want = ""
    for ln in dline.splitlines():
        m = re.search(r"--panel[= ](\S+)", ln)
        if m:
            want = m.group(1)
            break
    paths = [p.split(None, 1)[1].strip() if len(p.split(None, 1)) > 1 else p
             for p in pids]
    if len(pids) == 1:
        where = paths[0]
        if want and want != where:
            return False, f"面板是 {where}，但 daemon 的 --panel 指向 {want}（旧栈没重启）"
        return True, f"dada-panel {pids[0].split()[0]} {where}"
    rc2, _ = run(["pgrep", "-f", r"^/usr/libexec/ibus-ui-gtk3$"])
    stock = rc2 == 0
    if len(pids) > 1:
        return False, (f"{len(pids)} 个面板实例：{' | '.join(paths)}"
                       "（多半是开发装的那份 autostart 没关）")
    if stock:
        return False, ("面板还是 stock 的（--panel 还指向已退役的 ibus-panel-x11）"
                       "—— 跑 install_kde_wayland.sh 更新 desktop，verify 会自动换血")
    return False, "没有面板进程 —— daemon 没起来？看 S2"


def ensure_daemon(wait_kwin=0):
    """确保 IBus daemon 在跑；不在就按 desktop 的 Exec 拉起。

    🔴 daemon 归 KWin（kwinrc InputMethod）。2026-10-13 下午实测：KWin **会**
    在 IM 死后自动重拉（kwin_wayland 直接 spawn ibus-ui-gtk3，本机延迟可达
    ~50s 且时刻不可预知）。wait_kwin>0 时先等这么久（换血后用：让 KWin 自己
    重拉，避免我们手拉的栈和 KWin 的重拉撞成双栈），等不到才自己按 desktop
    的 Exec 拉。环境用 bootstrap_env() 补好。
    """
    deadline = time.time() + wait_kwin
    while True:
        rc, out = run(["pgrep", "-a", "ibus-daemon"])
        if rc == 0 and out.strip():
            return True, out.strip().splitlines()[0][:70]
        if time.time() >= deadline:
            break
        time.sleep(2)
    try:
        exec_line = next(ln[len("Exec="):].strip() for ln in
                         WAYLAND_DESKTOP.read_text(encoding="utf-8").splitlines()
                         if ln.startswith("Exec="))
        subprocess.Popen(shlex.split(exec_line), start_new_session=True,
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    except (OSError, StopIteration) as e:
        return False, f"拉不起 IM 桥：{e}"
    for _ in range(15):
        time.sleep(1)
        rc, out = run(["pgrep", "-a", "ibus-daemon"])
        if rc == 0 and out.strip():
            return True, out.strip().splitlines()[0][:70]
    return False, "daemon 没起来 —— 注销重登一次再看"


def step_daemon():
    head("S2 IBus daemon")
    # 🔴 双 daemon 卡口（2026-10-13 实测的「一会儿能用一会儿不能」根源）：
    #    systemd 单元与 KWin 各拉一套 daemon，各有各的组件表/全局引擎，
    #    谁抢到 Wayland role 看启动顺序。全机 ibus-daemon 必须恰好一个。
    ok, info = ensure_daemon()
    rc, out = run(["pgrep", "-a", "-f", "ibus-daemon"])
    daemons = out.strip().splitlines() if rc == 0 else []
    if len(daemons) == 1:
        record(PASS, "S2 单一 daemon", daemons[0][:80])
    elif not daemons:
        record(FAIL, "S2 单一 daemon", f"一个都没有 —— {info}")
    else:
        record(FAIL, "S2 双 daemon 并存",
               f"{len(daemons)} 个：{' / '.join(d[:60] for d in daemons)} —— "
               "谁抢到 Wayland role 看时序，必闪红。"
               "跑 install_kde_wayland.sh（它会把 ibus.service 挪走）")
    addr = ibus_address()
    if not addr:
        record(FAIL, "S2 IBus 地址",
               "IBUS_ADDRESS 和 ~/.config/ibus/bus/ 都拿不到 —— daemon 没在跑？")
        return False
    rc, out = ibus_get("Address")
    ok = rc == 0 and "unix:" in out
    record(PASS if ok else FAIL, "S2 daemon 可达",
           f"{addr[:34]}…" if ok else "", out)
    if ok:
        _rc, cur = ibus_get("CurrentInputContext")
        record(PASS, "S2 InputContext", cur.strip()[:60])
    return ok


def step_panel():
    head("S2b 候选面板（daemon 按 --panel 直接拉起，即 daemon 的 lifeline）")
    ok, info = False, ""
    for _ in range(5):
        ok, info = ensure_panel()
        if ok:
            break
        time.sleep(1)
    record(PASS if ok else WARN, "S2b 候选面板", info)


def step_tray():
    """S2c 状态图标：托盘 StatusNotifierItem 有没有真的挂上桌面（#26 的回归位）。

    🔴 必须**反查**，不能看面板日志说"已注册"就信。KDE 的 watcher 在注册参数或
    接口声明对不上时**不报错、不发信号、条目不进列表**（2026-10-14 定位了两小时），
    客户端拿到的却是方法调用成功 —— 日志只能证明"我们调过"。
    所以判据是：拿 watcher 的 `RegisteredStatusNotifierItems`，逐个查条目主人的
    pid，看是不是面板自己。

    返回条目对应的总线名（给 S2d 设置窗当"点托盘"的入口），拿不到就返回 None。
    """
    head("S2c 状态图标（托盘 StatusNotifierItem）")
    rc, out = run(["pgrep", "-x", "dada-panel"])
    if rc != 0 or not out.split():
        record(WARN, "S2c 托盘图标", "面板没在跑，谈不上托盘")
        return None
    panel_pids = {int(p) for p in out.split()}
    watcher = "org.kde.StatusNotifierWatcher"
    rc, out = sh(f"gdbus call --session --dest {watcher} --object-path "
                 f"/StatusNotifierWatcher --method org.freedesktop.DBus.Properties.Get "
                 f"{watcher} RegisteredStatusNotifierItems")
    if rc != 0:
        record(WARN, "S2c 托盘图标", "这个桌面没有 StatusNotifierWatcher（非 KDE），跳过")
        return None
    for _ in range(4):                     # 面板是启动后异步注册的，给几秒
        items = re.findall(r":\d+\.\d+/[A-Za-z0-9_/]*", out)
        for it in items:
            bus = it.split('/')[0]
            rc2, out2 = sh("gdbus call --session --dest org.freedesktop.DBus "
                           "--object-path /org/freedesktop/DBus --method "
                           f"org.freedesktop.DBus.GetConnectionUnixProcessID '{bus}'")
            m = re.search(r"\b(\d+)\b", out2)
            if m and int(m.group(1)) in panel_pids:
                record(PASS, "S2c 托盘图标", f"{it}（面板 pid {m.group(1)}）已注册")
                return bus
        time.sleep(2)
        rc, out = sh(f"gdbus call --session --dest {watcher} --object-path "
                     f"/StatusNotifierWatcher --method org.freedesktop.DBus.Properties.Get "
                     f"{watcher} RegisteredStatusNotifierItems")
    record(FAIL, "S2c 托盘图标",
           f"watcher 里 {len(items)} 个条目没有一个是面板（pid {sorted(panel_pids)}）："
           f"{items} —— 图标不会显示。查 register_item 的参数（只能传唯一名）"
           f"和接口声明是否合 SNI 规格")
    return None


def settings_windows():
    """当前**已映射**的自绘设置窗（WM_CLASS `dada-settings`）几何列表。

    设置窗和候选窗一样是 override-redirect，KWin 不参与，只能自己扫 X 窗口树。
    没装 python3-xlib 时返回 None（调用方按 WARN 处理，不能算 FAIL）。
    """
    try:
        from Xlib import display
        d = display.Display()
        root = d.screen().root
    except Exception:
        return None
    out = []
    for c in root.query_tree().children:
        try:
            cls = c.get_wm_class()
            if not cls or "dada-settings" not in (cls[0] or "").lower():
                continue
            a = c.get_attributes()
            if a.map_state != 2:           # IsViewable
                continue
            g = c.get_geometry()
            out.append((g.x, g.y, g.width, g.height))
        except Exception:
            continue
    return out


def step_settings(bus):
    """S2d 设置窗（#25）：点托盘图标，设置窗要真的出现、再点一次要真的收掉。

    判据取"窗口在不在"而不是日志：面板日志只能证明消息到了 X 线程，画没画出来、
    有没有盖满整屏、坐标对不对，只有窗口树知道。点击用 SNI 的 `Activate`
    （和用户在托盘上左键完全同一条路径），不用 xdotool 挪真鼠标 —— 那会干扰桌面。
    """
    head("S2d 设置窗（托盘点击 → 自绘设置窗）")
    if not bus:
        record(WARN, "S2d 设置窗", "S2c 没拿到面板的总线名，跳过")
        return
    if settings_windows() is None:
        record(WARN, "S2d 设置窗", "没装 python3-xlib，扫不到窗口，跳过")
        return
    call = (f"gdbus call --session --dest '{bus}' --object-path /StatusNotifierItem "
            f"--method org.kde.StatusNotifierItem.Activate 0 0")
    sh(call)
    geo = None
    for _ in range(10):                    # 面板 150ms 一帧，最多等 2s
        time.sleep(0.2)
        wins = settings_windows() or []
        if wins:
            geo = wins[0]
            break
    if not geo:
        record(FAIL, "S2d 设置窗", f"{bus} 的 Activate 之后没有 dada-settings 窗口"
                                   f"（查 toggle_settings 是否建窗、日志 ~/.cache/dada-panel.log）")
        return
    x, y, w, h = geo
    # 尺寸合理性：设置窗是固定宽 + 按行算高，画崩时通常表现为 0 宽或撑满整屏
    ok_size = 300 <= w <= 900 and 150 <= h <= 900
    record(PASS if ok_size else FAIL, "S2d 设置窗",
           f"{w}x{h} @ ({x},{y})" + ("" if ok_size else " —— 尺寸不像设置窗"))
    sh(call)                               # 再点一次收掉，别把窗留在用户桌面上
    for _ in range(10):
        time.sleep(0.2)
        if not settings_windows():
            break
    else:
        record(WARN, "S2d 关闭", "第二次 Activate 后窗口还在")


def engine_pids():
    """当前在跑的引擎进程 pid 列表。"""
    rc, out = run(["pgrep", "-f", "dada-ibus"])
    return out.split() if rc == 0 else []


def engine_unit():
    """引擎进程**实际归属**的 systemd 用户单元 —— 决定它的 stderr 落在 journal 哪一格。

    🔴 2026-10-13 起引擎由 IBus 按组件 xml 的 `<exec>` 拉起、daemon 归 KWin，
    进程多半落在 `session.slice` 的某个 scope（不再有 ibus.service 单元）。
    日志证据一律读引擎自己的 `~/.cache/dada-ibus.log`（ENGINE_LOG，按字节偏移），
    不看 journal —— 这里只作 S3 的展示信息。
    """
    for pid in engine_pids():
        _rc, line = sh(f"sed -n 's#.*/\\([^/]*\\.service\\)$#\\1#p' "
                       f"/proc/{pid}/cgroup 2>/dev/null | tail -1")
        u = line.strip()
        if u:
            return u
    return UNIT


def step_engine(restart):
    head("S3 引擎进程")
    # 🔴 生命周期变了：引擎**不再**由 systemd 直启，组件 xml 的 <exec> 让 IBus 在
    #    应用真要用 dada 时才拉起它。所以这一步「没有进程」是正常的，不能判失败；
    #    必须在 S5 激活之后出现，而且**只能有一个**。
    if restart:
        sh(f"systemctl --user disable --now {UNIT} 2>/dev/null", timeout=30)
        run(["pkill", "-f", "dada-ibus"])
        time.sleep(1)
    pids = engine_pids()
    if not pids:
        record(PASS, "S3 引擎按需启动", "还没被拉起（正常，S5 激活后 IBus 会 spawn）")
    elif len(pids) == 1:
        record(PASS, "S3 引擎在跑", f"{pids[0]}（unit={engine_unit()}）")
    else:
        record(FAIL, "S3 引擎重复实例",
               f"{len(pids)} 个：{' '.join(pids)} —— 自己拉的 + IBus 按 <exec> 拉的"
               "同时存在 = 同名引擎注册两次，谁拿到按键看时序"
               "（就是「一会儿能用一会儿不能」的来源之一）")
    return True


def step_registered():
    head("S5a 运行时注册（ActiveEngines）")
    # 🔴 判"注册上了没有"只能读 **ActiveEngines 属性**。
    # `ListEngines` / `GetEnginesByNames` 读的是系统 XML 注册表，
    # **永远查不到运行时注册的引擎** —— 用它们会把成功的注册判成失败，白调好几天
    #（这条是 2026-10-10 在真机上踩出来的，别再改回去）。
    #
    # 但反过来也成立，而且代价更大（2026-10-13 用户报「首选项里加不到哒哒」）：
    # 两张表各有各的用途，**「输入偏好设置 → 添加输入法」只读组件表(Engines)**。
    # 只有 ActiveEngines 的话 = 能打字、命令行 `ibus engine dada` 能用，
    # 但用户在图形界面里根本找不到我们 ⇒ 所以 S4 专门盯组件表。
    #
    # 🔴 这一项**必须在 S5 激活之后**跑：引擎现在由 IBus 按需 spawn，没选中之前
    #    ActiveEngines 本来就是空的 —— 放在前面会把正常的部署判成"没注册"。
    rc, out = ibus_get("ActiveEngines")
    if rc != 0:
        record(FAIL, "S5a ActiveEngines", "读属性失败（daemon 不可达？）", out)
        return False
    hit = re.search(r"'(dada[\w\-]*)'", out)
    if hit:
        record(PASS, "S5a ActiveEngines", f"已注册：{hit.group(1)}")
    else:
        # 只列名字，别把整坨 IBusEngineDesc 打进日志（Engines 属性能到 540KB）。
        names = sorted(set(re.findall(r"^\s*'<[^>]+>'\s*=>\s*<<'([^']+)'>", out)))
        record(FAIL, "S5a ActiveEngines",
               "没有 dada —— 连错 bus / 缺 Factory / daemon 未就绪；当前 "
               f"{names or out[:120]}")

    return bool(hit)


def step_preferences_visible():
    """S4：「输入偏好设置 / ibus-setup 的添加面板」能不能列出哒哒。

    判据取自组件表 `Engines` 属性（= `bus.list_engines()`，fedora66 实测 1364 项，
    libpinyin / chewing 都在里面）。以前这里查不到我们，因为运行时
    RegisterComponent 只进 ActiveEngines —— 用户看到的"找不到哒哒"就是这个。
    language 必须是 `zh_CN`（下划线），否则不进「中文」分组。
    """
    head("S4 首选项可见（组件表 Engines）")
    rc, out = ibus_get("Engines")
    if rc != 0:
        record(WARN, "S4 首选项可见", f"读 Engines 失败：{out[:120]}")
        return
    i = out.find("'dada',")
    if i < 0:
        record(FAIL, "S4 首选项可见",
               "组件表里没有 dada ⇒ 能打字但「添加输入法」列表找不到我们。"
               "修法：把 dada.xml 装进 **/usr/share/ibus/component/**"
               "（install_dev.sh 第 5 步用 sudo 装），再 "
               "`pkill ibus-daemon`（KWin 自动重拉）让组件表重扫。"
               "⚠️ 放 ~/.local/share/ibus/component/ 没用 —— 这台 ibus-1.5.34 "
               "不扫用户目录，2026-10-13 实测过两次")
        return
    seg = out[i:i + 260]
    dup = out.count("'dada',")
    if dup > 1:
        record(FAIL, "S4 组件表查重",
               f"组件表里有 {dup} 条 dada ⇒ 首选项会出现两个（或点不动的那个）。"
               "检查 /usr/share/ibus/component/ 下是不是有多个我们的 xml"
               "（比如旧文件没删干净）")
        return
    if "zh_CN" not in seg:
        record(FAIL, "S4 首选项可见",
               f"组件表里有 dada，但 language 不是 zh_CN ⇒ 不会归进「中文」：{seg[:200]}")
        return
    record(PASS, "S4 首选项可见", "组件表含 dada，language=zh_CN（设置里能加）")


def _global_engine_name():
    rc, out = ibus_get("GlobalEngine")
    if rc != 0:
        return None, out
    m = re.search(r"'([A-Za-z][\w\-]*)', '[^']*'", out)
    return (m.group(1) if m else "?"), out


def step_global_engine(activate=True):
    head("S5 引擎激活（全局引擎）")
    # GlobalEngine 是 `v` 包一个 IBusEngineDesc；IBusEngineDesc 的第 3 个字段是引擎名。
    cur, out = _global_engine_name()
    if cur is None:
        # 🔴 "No global engine." 是属性读取的**正常错误**（还没设置过全局引擎），
        #    不是读失败 —— 新起的 daemon 就是这个状态，应该往下走激活，不该直接红。
        if "No global engine" not in out:
            record(FAIL, "S5 GlobalEngine", "读属性失败", out[:300])
            return False
        cur = "(未设置)"
    if "dada" in cur:
        record(PASS, "S5 GlobalEngine", cur)
        return _engine_spawned_ok()

    # 🔴 2026-10-13：这里改成**由 verify 自己切**，不再等引擎"自愈抢回来"。
    #   那个自愈补丁（引擎启动后 8×1.5s 反复 SetGlobalEngine）已经删掉：引擎现在
    #   由 IBus 按需拉起，只有用户选中我们才会启动，global engine 天然就是 dada；
    #   而补丁留着会把用户/本脚本刚切走的引擎抢回来，制造假红和「时好时坏」。
    if not activate:
        record(FAIL, "S5 GlobalEngine",
               f"当前是 {cur} —— 按键会原样进应用，我们的引擎永远不出候选", out[:300])
        return False

    print(f"        │ 当前是 {cur}，切到 dada（IBus 会顺便 spawn 引擎）…", flush=True)
    # 🔴 冷启动竞态（2026-10-13 实测，daemon 日志抓的现行）：
    #    引擎加载词库要 ~0.7s，daemon 的 SetGlobalEngine 等不了这么久 →
    #    "Set global engine failed: 操作被取消"，且取消后 daemon 不再重发
    #    CreateEngine，25 次重试全是冷引擎、全被取消（引擎唯一名 :1.7→:1.17 一路涨）。
    #    真实桌面会话里 preload-engines 会先把引擎拉热，但它时灵时不灵 ——
    #    所以这里自己预热：跑 launch 包装、等日志出现「已注册」再切。
    if not engine_pids():
        try:
            subprocess.Popen([str(INSTALL_PREFIX / "bin" / "dada-ibus-launch.sh")],
                             start_new_session=True,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        except OSError as e:
            record(WARN, "S5 预热", f"拉不起引擎包装：{e}")
        mark = ENGINE_LOG.stat().st_size if ENGINE_LOG.is_file() else 0
        warm = False
        for _ in range(20):
            time.sleep(1)
            if ENGINE_LOG.is_file() and ENGINE_LOG.stat().st_size > mark:
                with ENGINE_LOG.open("r", encoding="utf-8", errors="ignore") as f:
                    f.seek(mark)
                    if "已注册到 IBus" in f.read():
                        warm = True
                        break
        record(PASS if warm else WARN, "S5 预热",
               "引擎已注册（热）" if warm else "20s 没等到注册行，硬切试试")
    deadline = time.time() + 25
    last_err = ""
    while time.time() < deadline:
        _rc, last_err = ibus_call("SetGlobalEngine", "dada")
        time.sleep(2)
        cur2, _o2 = _global_engine_name()
        if cur2 and "dada" in cur2:
            record(PASS, "S5 GlobalEngine", f"{cur} → {cur2}")
            return _engine_spawned_ok()
    record(FAIL, "S5 GlobalEngine",
           f"切了 25s 仍是 {cur2}：{last_err[:160]} —— "
           "组件表里没有 dada / 引擎起不来（S4c、S3）都会导致这个")
    return False


def _engine_spawned_ok():
    """激活之后必须**恰好一个**引擎进程 —— 多了会抢按键，少了说明没 spawn 起来。

    多实例的典型来源是 S5 预热：预热引擎注册到当时的 daemon，之后 daemon 若
    被换掉（KWin 重拉 / 首次激活），新 daemon 会按 <exec> 再拉一个自己的，
    预热那个就成了孤儿（ppid=1 或 ppid=verify）。凡是**不是 daemon 亲生**的
    引擎都清掉，只留 daemon 的那一个。
    """
    def strays(pids):
        rc, out = run(["pgrep", "-o", "ibus-daemon"])
        dpid = out.strip() if rc == 0 else ""
        out2 = []
        for p in pids:
            try:
                ppid = next(ln.split()[1] for ln in
                            Path(f"/proc/{p}/status").read_text().splitlines()
                            if ln.startswith("PPid:"))
            except (OSError, StopIteration):
                continue
            if dpid and ppid == dpid:
                continue
            out2.append((p, ppid))
        return out2

    pids = engine_pids()
    if len(pids) > 1:
        for p, ppid in strays(pids):
            run(["kill", p])
            record(WARN, "S5 清场", f"杀掉孤儿引擎 {p}（ppid={ppid}，非 daemon 亲生）")
        time.sleep(1)
        pids = engine_pids()
    if len(pids) == 1:
        record(PASS, "S5 引擎实例", f"{pids[0]}（unit={engine_unit()}）")
        return True
    if not pids:
        record(FAIL, "S5 引擎实例",
               "全局引擎是 dada 但没有引擎进程 —— IBus 没按 <exec> 拉起我们，"
               "检查 /usr/share/ibus/component/dada.xml 的 <exec> 路径可不可执行")
        return False
    record(FAIL, "S5 引擎实例", f"{len(pids)} 个：{' '.join(pids)} —— 重复实例会抢按键")
    return False


def read_kv_file(path):
    """读 `key=value` 纯文本（与 ui_config::read_kv 同语义：# 起注释、后写覆盖先写）。"""
    out = {}
    try:
        text = Path(path).read_text(encoding="utf-8", errors="replace")
    except OSError:
        return out
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith("#") or line.startswith("[") or "=" not in line:
            continue
        k, v = line.split("=", 1)
        out[k.strip()] = v.strip()
    return out


def detect_default_mode():
    """引擎当前模式：先读它自己写的运行态文件，读不到再退日志启动行。

    🔴 之前只 grep 日志里的 `默认模式=X双拼方案`，那行格式一改就静默退回"全拼"，
    S5b 直接假绿。运行态文件本来就是给面板用的稳定接口，优先信它。
    """
    mode = read_kv_file(STATE_PATH).get("mode")
    if mode in MODE_ORDER:
        return mode
    if not STATE_PATH.is_file():
        record(WARN, "运行态文件", f"{STATE_PATH} 不存在（引擎没写运行态，"
                                   "托盘图标会没依据）")
    elif not mode:
        record(WARN, "运行态文件", f"{STATE_PATH} 里没有 mode=")
    else:
        record(WARN, "运行态文件", f"mode={mode!r} 不在模式环 {MODE_ORDER} 里")
    m = re.search(r"模式=(\S+?)(?:双拼方案|\s)", J.text())
    if m and m.group(1) in MODE_ORDER:
        return m.group(1)
    return "全拼"


def check_case(title, slug, keys, expect, level_on_fail=FAIL, note=""):
    head(f"{title}  注入 {keys!r}")
    got, cand = type_and_commit(ART, slug, keys)
    if cand is None:
        record(WARN, f"{title.split()[0]} 候选窗", "组词期间没扫到候选条（xlib 不可用也会这样）")
    else:
        x, y, w, h = cand
        at00 = (x == 0 and y == 0)
        record(WARN if at00 else PASS, f"{title.split()[0]} 候选窗",
               f"{w}x{h} @ ({x},{y})" + ("  ← 画在 (0,0)：面板没拿到屏幕尺寸，"
                                         "看 ~/.cache/dada-panel.log" if at00 else ""))
    if got.strip() == expect:
        record(PASS, f"{title.split()[0]} 上屏", repr(got))
    elif got.strip() == keys.strip():
        # 键原样进了应用 = 这一路 IM 没吃键。正常情况下这是铁证级的 FAIL；
        # 级别由调用方用 `level_on_fail` 决定，避免"已知缺口"被说成链路断了。
        record(level_on_fail, f"{title.split()[0]} 上屏",
               f"打出的是原始键码 {got!r} → 这一路 IM 没吃键{note}")
    else:
        record(level_on_fail, f"{title.split()[0]} 上屏",
               f"期望 {expect!r}，实际 {got!r} {note}")
    return got.strip() == expect


# conf 里写的模式值（与 dada-ibus.rs::parse_mode 认的串一致）和各模式的验证键码。
MODE_SLUG = {"全拼": "pinyin", "双拼": "double", "英文": "english"}
MODE_KEYS = {"全拼": "nihao", "双拼": "nihc"}


def check_conf_hot_apply(cur):
    """S8b：改 conf 后**不重启引擎**就生效 —— 设置功能（#25）的通路。

    判据有三层，缺一不可：
      1. 日志出现「配置热应用：模式 -> X」→ 引擎确实重读了；
      2. 运行态文件里的 mode 变成 X → 面板/托盘看到的也是它；
      3. 该模式的键码上屏出正确的词 → 配置真的进了**解码器**，不只是改了个数。

    🔴 专治一个真出过的 bug（2026-10-14）：运行态是双拼、conf 里 `mode` 还是默认
    的 pinyin，此时点「全拼」写进去的值和引擎快照**相同** —— 按快照去重的实现
    会"点了没反应"。所以 `cur == 双拼` 时刻意往 pinyin 方向写。
    测完必须还原 conf，并在**有焦点的窗口里**注一键让引擎热回去；引擎只在
    `handle_key` 里查 mtime，没按键就永远不会读回还原后的值。
    """
    head(f"S8b 配置热应用  写 {CONF_PATH}")
    want = "双拼" if cur != "双拼" else "全拼"
    backup = CONF_PATH.read_bytes() if CONF_PATH.is_file() else None
    ok = False
    during = None
    try:
        CONF_PATH.parent.mkdir(parents=True, exist_ok=True)
        CONF_PATH.write_text(f"mode={MODE_SLUG[want]}\n", encoding="utf-8")
        ok = check_case(f"S8b {want}(conf)", "confhot", MODE_KEYS[want], "你好",
                        note=f"（conf 写 mode={MODE_SLUG[want]}，"
                             f"键码 {MODE_KEYS[want]}）")
        during = read_kv_file(STATE_PATH).get("mode")
    finally:
        if backup is None:
            CONF_PATH.unlink(missing_ok=True)
        else:
            CONF_PATH.write_bytes(backup)
        t = Target(ART, "confhot-restore")
        t.open()
        inject("<esc>")
        time.sleep(0.3)
        t.close()

    applied = re.findall(r"配置热应用：模式 -> (\S+)", J.text())
    after = read_kv_file(STATE_PATH).get("mode")
    if want in applied and during == want and ok:
        record(PASS, "S8b 热应用", f"conf mode={MODE_SLUG[want]} → 引擎切到 {want}"
                                   f"（运行态文件同步），还原后={after}")
    else:
        record(FAIL, "S8b 热应用", f"期望日志含 {want}、写入期间运行态={want}、上屏成功；"
                                   f"实际日志={applied}，运行态={during}，"
                                   f"上屏{'成功' if ok else '失败'}")
    return (after if after in MODE_ORDER else cur), ok


def step_user_dict(cur):
    """S11 自学习：把同一个非首位候选连续选到"次数超过该键历史最高"，它就该落盘并顶到首位。

    三层判据缺一层就是"看起来学了其实没生效"：
      1. **数字键选词选中的确实是候选表第 k 项**（文档里就是它，且不是首位那个词）；
      2. `~/user_dict.txt` 出现 `P<TAB>laoshi<TAB><词><TAB>次数` 行（record + 后台合并写盘）；
      3. 再打一遍 `laoshi`，候选表**首位就是那个词**（叠加进工作词典生效）。

    🔴 序号每轮现读、不写死：选中一个词它就往上挪。写死 `laoshi3` 连选两次时，第二次
    实际点到了「老世」，连带触发误选降权把第一条撤掉 —— 落盘只剩「老世」，看着像引擎
    漏学，其实是用例自己踩了自己造成的排序变化（2026-10-14 实测）。

    🔴 **次数要超过该键历史最高 count** 才检查置顶：权重是 `USER_TIER + count×USER_BUMP`，
    而这台开发机的个人词库会被历次 S11 反复写脏（实测 `老世=3` `老师=3` 打平，打平时
    按词库原序旧词仍在前 —— `diag_cand_dump --learn` 能离线复现）。所以开头先等一轮
    合并写盘、读现状算出 `reps`；`finally` 还原词库文件（内存里这一条撤不掉，下次引擎
    重启才回到还原后的状态 —— 与 S8b 还原 conf 同理）。

    🔴 靶子必须是**多字、且读音正好等于输入串**的词，否则第 2/3 层会假红：
    `canonical_pinyin_key` 把**单字**重键到它自身读音下，所以拿 `nihao` 选第 3 候选
    「呢」（实测排序：你好/你/呢/…）会记成 `P<TAB>ne`，而「你好」本来就在首位、
    学完仍在上位 —— 两层都"失败"却全是引擎的正确行为。现用 `laoshi`
    （老师/老世/老是/…）：老是 = lao+shi，重键后仍是 `laoshi`。
    词库换了就重跑 `diag_cand_dump <词库目录> laoshi` 确认排序。
    """
    head(f"S11 自学习  选非首位候选（词库 {USER_DICT_PATH}）")
    if cur != "全拼":
        if not switch_mode_focused("全拼", cur):
            record(SKIP, "S11 自学习", "切不回全拼模式")
            return
    if not PANEL_LOG.is_file():
        record(FAIL, "S11 候选表", f"面板日志不存在：{PANEL_LOG}"
                                  "（S11 靠它的 Show: cands=[…] 拿候选表）")
        return
    time.sleep(3.5)  # 先让上一轮可能挂着的合并写线程落完，次数才算得准
    before = user_dict_rows(LEARN_INPUT)
    counts = [int(f[3]) for f in before if len(f) > 3 and f[3].isdigit()]
    reps = max(counts or [0]) + 2
    backup = USER_DICT_PATH.read_bytes() if USER_DICT_PATH.is_file() else None
    t = Target(ART, "learn")
    t.open()
    try:
        cands0 = compose_once()
        # 靶子：非首位（i>=1）里第一个多字词
        idx = next((i for i, w in enumerate(cands0) if i >= 1 and len(w) >= 2), None)
        target = cands0[idx] if idx is not None else ""
        positions = []
        for r in range(reps if target else 0):
            cands = cands0 if r == 0 else compose_once()
            pos = cands.index(target) if target in cands else idx
            positions.append(pos)
            press_pick(pos)
        inject("^s")                       # 文档落盘，好核对上屏内容
        cands_top = compose_once()         # 收尾只看排序，不再学（Esc）
        press_drop()
        inject("^s")
        doc = t.read().replace("\n", "").strip()
        time.sleep(3.5)                    # 合并写盘的窗口（dada-ibus.rs::schedule_user_dict_save）
        after = user_dict_rows(LEARN_INPUT)
    finally:
        t.close()
        if backup is None:
            USER_DICT_PATH.unlink(missing_ok=True)
        else:
            USER_DICT_PATH.write_bytes(backup)

    top0 = cands0[0] if cands0 else ""
    detail = (f"该键历史={before} → 要选 {reps} 次；扫描表={cands0[:5]}，"
              f"靶子=第 {idx} 项 {target!r}，每轮实际序号={positions}，收尾表={cands_top[:4]}")
    if not target:
        record(FAIL, "S11 候选表", f"打 {LEARN_INPUT} 没拿到非首位多字候选：{detail}"
                                  "（面板没出 Show 行？还是解码只给单字？）")
        return
    if doc != target * reps:
        record(FAIL, "S11 选词", f"连选 {reps} 次上屏={doc!r}，期望 {target!r}×{reps}"
                                f"（首位是 {top0!r}）{detail}")
        return
    record(PASS, "S11 选词", f"首位={top0!r}，第 {idx} 项={target!r} 连选 {reps} 次全部上屏")
    hit = [f for f in after if f[2] == target]
    got_cnt = int(hit[0][3]) if hit and hit[0][3].isdigit() else 0
    if hit and got_cnt >= reps:
        record(PASS, "S11 落盘", f"{USER_DICT_PATH.name} 有 P/{LEARN_INPUT}/{target}"
                                 f" count={got_cnt}（≥{reps}）；该键现状={after}")
    else:
        record(FAIL, "S11 落盘", f"期望 {target!r} 次数≥{reps}，词库里 {LEARN_INPUT} 是 {after}")
    if cands_top[:1] == [target]:
        record(PASS, "S11 置顶", f"再打 {LEARN_INPUT} 首候选={target!r}（学过就上位）")
    else:
        record(FAIL, "S11 置顶", f"期望首候选 {target!r}，实际 {cands_top[:1]}（{detail}）")


def step_key_evidence(committed):
    """S9「按键到达引擎」的证据分级。

    🔴 别只认「切换模式」这一条：只跑全拼用例时压根不会按切换键，于是链路
    明明全通（S6 已经上屏「你好」了）却被判成"断在 KWin→IM"。真正的强弱顺序是：

      1. 任一用例上屏了**非原始键码**的中文 → 按键必然经过了引擎，最强证据
      2. journal 里有「切换模式 ->」→ 次强（引擎无条件 INFO 打的那条）
      3. 有 CreateEngine → 至少证明 daemon 把输入上下文交给了我们
    """
    head("S9 按键到达引擎")
    txt = J.text()
    switches = re.findall(r"切换模式 -> (\S+)", txt)
    if committed:
        record(PASS, "S9 按键到达",
               f"端到端用例已上屏中文（最强证据）；模式切换记录 {switches}")
        return
    if switches:
        record(PASS, "S9 按键到达", f"引擎侧看到切换：{switches}")
        return
    if re.search(r"CreateEngine\(", txt):
        record(WARN, "S9 按键到达",
               "daemon 已把输入上下文交给引擎（有 CreateEngine），但没有任何用例上屏成功"
               " —— 查解码核或词库")
        return
    if not txt.strip():
        record(WARN, "S9 按键到达", "journal 在这段区间里没有任何输出（引擎没收到东西，或单元名不对）")
    else:
        record(FAIL, "S9 按键到达",
               "没看到「切换模式」，且没有用例上屏 —— 键可能根本没进引擎。"
               "要逐键确认：在启动包装 dada-ibus-launch.sh 里 export "
               "DADA_DEBUG_KEYS=1 再 pkill -f dada-ibus（IBus 会重新拉起）", txt)


def screenshot():
    p = ART / "shot.png"
    for cmd in (f"spectacle -b -n -o {shlex.quote(str(p))}",
                f"gnome-screenshot -f {shlex.quote(str(p))}",
                f"import -window root {shlex.quote(str(p))}"):
        rc, _out = sh(cmd, timeout=30)
        if rc == 0 and p.is_file():
            record(PASS, "S10 截图", str(p))
            return
    record(WARN, "S10 截图", "spectacle / gnome-screenshot / import 都不可用")


# ---------------------------------------------------------------- 主流程

J = Journal()
ART = Path("/tmp")


def main():
    global ART
    ap = argparse.ArgumentParser(description="哒哒输入法 Linux 端一键验证")
    ap.add_argument("--build", action="store_true",
                    help="先 cargo build --release + install_dev.sh 再验证")
    ap.add_argument("--no-restart", action="store_true",
                    help="不重启引擎服务（保留现场排查时用）")
    ap.add_argument("--case", choices=["pinyin", "dp", "wubi", "ring", "conf", "learn"],
                    help="只跑指定用例")
    args = ap.parse_args()

    ART = Path(f"/tmp/dadashurufa-verify-{time.strftime('%Y%m%d-%H%M%S')}")
    ART.mkdir(parents=True, exist_ok=True)
    head(f"哒哒输入法 · Linux 验证     证据目录 {ART}")

    got = bootstrap_env()
    if got:
        print(f"  \033[36mBOOTSTRAP\033[0m 从桌面会话补到：{', '.join(got)}", flush=True)

    if args.build:
        step_build()
    step_release_contents()
    step_env()
    if any(s == FAIL and n.startswith("S1") for s, n, _m, _d in RESULTS):
        return summary()

    # mark 要在重启**之前**打，这样引擎启动行才落在时间窗口里（S5b 要读它）。
    J.mark()
    if not step_daemon():
        return summary()
    step_panel()
    tray_bus = step_tray()       # 状态图标（#26）—— 注册失败在 D-Bus 上不报错，只能反查
    step_settings(tray_bus)      # 设置窗（#25）—— 点图标要真开得出窗
    step_engine(not args.no_restart)
    step_preferences_visible()      # 组件表 —— 决定首选项列不列得出我们
    step_global_engine()            # 激活 = 同时触发 IBus 按需 spawn 引擎
    step_registered()               # ActiveEngines 只有在引擎跑起来之后才有内容

    mode = detect_default_mode()
    head(f"S5b 引擎当前模式 = {mode}（读 {STATE_PATH}，退日志启动行）")
    # Shift 在引擎里是**单向循环**，所以每次切换都要基于"现在到底在哪个模式"，
    # 不能都从启动模式算 —— 那样第二个用例起就会切过头。
    cur = mode
    committed = False

    if args.case in (None, "pinyin"):
        if cur != "全拼":
            cur = "全拼" if switch_mode_focused("全拼", cur) else cur
        if cur != "全拼":
            record(SKIP, "S6 全拼", "切不回全拼模式")
        else:
            committed |= check_case("S6 全拼端到端", "pinyin", "nihao", "你好")
            inject("<esc>")

    if args.case in (None, "dp"):
        if switch_mode_focused("双拼", cur):
            cur = "双拼"
            committed |= check_case("S7 双拼端到端", "dp", "nihc", "你好",
                                    note="（小鹤；键码依据 smoke.rs::test_double_pinyin_expand）")
        else:
            record(SKIP, "S7 双拼", "没切进双拼")
        inject("<esc>")

    if args.case in (None, "wubi"):
        # v382 起 Linux 也有五笔（三端都做）。词表是非 rime 源极点五笔 86。
        if switch_mode_focused("五笔", cur):
            cur = "五笔"
            committed |= check_case("S7b 五笔端到端", "wubi", "khlg", "中国",
                                    note="（四码整词，码表来自极点五笔 86）")
            # 四码唯一 → 第 4 码按下即上屏（不需要空格/Ctrl+S 认领）。
            # 换一个**只有一条**候选的码位：dhfd = 在。
            committed |= check_case("S7c 五笔四码自动上屏", "wubi-auto", "dhfd", "在",
                                    note="（该码位唯一候选，应直接上屏）")
            # 有重码的四码不能被抢：aaaa 首候选是「工」，但仍有其它候选
            inject("<esc>")
            switch_mode_focused("全拼", cur)
            cur = "全拼"
        else:
            record(SKIP, "S7b 五笔", "没切进五笔")
        inject("<esc>")

    if args.case in (None, "ring"):
        # v382：环里重新有「五笔」档（三端都做五笔，2026-12-09）。
        # 判据：从当前模式顺着按 n 次切换键（Ctrl+Space）必须回到原点，且 journal 轨迹
        # 与 MODE_ORDER 完全对得上。少一档（旧 3 档环）或顺序错都会掉在这条上。
        start = cur
        i0 = MODE_ORDER.index(start)
        order = MODE_ORDER[i0:] + MODE_ORDER[:i0]      # 从当前模式起的环形顺序
        ok = True
        for want in order[1:] + [start]:
            if not switch_mode_focused(want, cur):
                ok = False
                break
            cur = want
        hits = re.findall(r"切换模式 -> (\S+)", J.text())
        if ok and hits[-len(MODE_ORDER):] == order:
            record(PASS, "S8 模式环",
                   f"环长 {len(MODE_ORDER)}：{' → '.join(order)}")
        else:
            record(FAIL, "S8 模式环",
                   f"期望轨迹 {order}，实际 journal 尾段 {hits[-len(MODE_ORDER):]}")
        inject("<esc>")

    if args.case in (None, "conf"):
        # 引擎热应用后的模式以运行态文件为准（它才是"现在到底在哪个模式"的读数）。
        cur, applied_ok = check_conf_hot_apply(cur)
        committed |= applied_ok

    if args.case in (None, "learn"):
        step_user_dict(cur)

    step_key_evidence(committed)
    screenshot()
    return summary()


def summary():
    head("结论")
    fails = [n for s, n, _m, _d in RESULTS if s == FAIL]
    warns = [n for s, n, _m, _d in RESULTS if s == WARN]
    print()
    if not fails:
        print("  ✅ 链路全通" + (f"（{len(warns)} 项警告见上）" if warns else ""), flush=True)
    else:
        print(f"  ⛔ 断点：{fails[0]}", flush=True)
        print("     它之前的检查项都是好的 —— 只修第一个失败项，别往下猜。", flush=True)
        if len(fails) > 1:
            print(f"     后面还连带失败了：{fails[1:]}", flush=True)
    print(f"  证据目录：{ART}", flush=True)
    print(f"  引擎日志：{ENGINE_LOG}（stderr 被 IBus 收掉，journal 里没有我们的行）", flush=True)
    return 0 if not fails else 1


if __name__ == "__main__":
    sys.exit(main())
