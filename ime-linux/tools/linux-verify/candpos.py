#!/usr/bin/env python3
"""把 IBus 候选条摆到屏幕底部居中（哒哒输入法 · Plasma Wayland 专用）。

为什么必须有它（2026-10-10 实测挖出来的）：

  Plasma 6 Wayland 下 KWin 用 `zwp_input_method_v2` 把按键交给 IM，但
  **不会把客户端的文本光标矩形交给 IM** —— 在 v2 协议里"候选框画哪儿"由
  compositor 提供的 popup surface 决定，IM 自己拿不到坐标。

  IBus 的候选面板（`ibus-ui-gtk3`）是**独立进程**，既没有 popup surface、
  也没有坐标，于是 GTK 默认把候选条画在 **(0,0) 屏幕左上角**（实测窗口
  `453x30+0+0`）。

  好消息：候选条是 **override-redirect** 窗口，KWin 完全不管它，所以可以
  从外部直接 `XMoveWindow` 摆位（普通窗口做不到，会被 WM 覆盖）。

策略：监听 root 的子窗口事件，看到 ibus-ui-gtk3 的候选条就水平居中、
贴屏幕底部（dock 之上）。面板每次刷新都会把自己挪回 (0,0)，所以每次
ConfigureNotify 都重新摆一次。

可调环境变量：
  DADA_CAND_POS=bottom|top      候选条在哪一侧（默认 bottom）
  DADA_CAND_BOTTOM_MARGIN=72    距屏幕底部像素（默认 72，避开 KDE dock）
  DADA_CAND_TOP_MARGIN=8        距屏幕顶部像素
"""
import os
import sys
import time

from Xlib import X, display

POS = os.environ.get("DADA_CAND_POS", "bottom").lower()
BOTTOM_MARGIN = int(os.environ.get("DADA_CAND_BOTTOM_MARGIN", "72"))
TOP_MARGIN = int(os.environ.get("DADA_CAND_TOP_MARGIN", "8"))

# 候选条特征：WM_CLASS 含 ibus-ui-gtk3、override_redirect、宽度>120、高度<80。
# （同进程的通知气泡是 545x126，靠高度排除；面板主窗口是 10x10，靠宽度排除。）
CLASS_KEY = "ibus-ui-gtk3"
MIN_W = 120
MAX_H = 80


def log(*a):
    print("[candpos]", *a, flush=True)


def main():
    d = display.Display()
    scr = d.screen()
    root = scr.root
    sw, sh = scr.width_in_pixels, scr.height_in_pixels
    log("显示 %dx%d，模式=%s" % (sw, sh, POS))

    def place(win, why=""):
        try:
            cls = win.get_wm_class()
            g = win.get_geometry()
            attrs = win.get_attributes()
        except Exception:
            return
        if not cls or CLASS_KEY not in (cls[0] or "").lower():
            return
        if not attrs.override_redirect:
            return
        if g.width < MIN_W or g.height > MAX_H:
            return
        x = max(0, (sw - g.width) // 2)
        y = TOP_MARGIN if POS == "top" else max(0, sh - BOTTOM_MARGIN - g.height)
        if (g.x, g.y) != (x, y):
            try:
                win.configure(x=x, y=y)
                d.sync()
                log("挪窗 %s -> (%d,%d) size=%dx%d %s"
                    % (hex(win.id), x, y, g.width, g.height, why))
            except Exception as e:
                log("挪窗失败 %s: %s" % (hex(win.id), e))

    def walk(w, depth=0):
        try:
            for c in w.query_tree().children:
                place(c, "startup")
                if depth < 3:
                    walk(c, depth + 1)
        except Exception:
            pass

    root.change_attributes(event_mask=X.SubstructureNotifyMask)
    walk(root)
    log("就绪，开始监听")
    while True:
        try:
            ev = d.next_event()
        except Exception as e:
            log("X 连接异常，重连：%s" % e)
            time.sleep(2)
            return main()
        name = ev.__class__.__name__
        if name in ("MapNotify", "ConfigureNotify", "CreateNotify", "ReparentNotify"):
            try:
                place(ev.window, name)
            except Exception:
                pass


if __name__ == "__main__":
    try:
        main()
    except Exception as exc:
        log("启动失败：%s" % exc)
        sys.exit(1)
