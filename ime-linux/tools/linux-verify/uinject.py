#!/usr/bin/env python3
"""用真实 uinput 设备注入按键（走 KWin 输入栈，Wayland 应用也能收到）。"""
import sys
import time
from evdev import UInput, ecodes as e

NAME_MAP = {
    ' ': 'KEY_SPACE', '.': 'KEY_DOT', '-': 'KEY_MINUS', '=': 'KEY_EQUAL',
    ',': 'KEY_COMMA',
}

# `<名字>` 形式的特殊键（seq 里塞不进这些字符）。
TOKEN_MAP = {
    'esc': 'KEY_ESC', 'enter': 'KEY_ENTER', 'return': 'KEY_ENTER',
    'del': 'KEY_DELETE', 'bs': 'KEY_BACKSPACE', 'tab': 'KEY_TAB',
    'space': 'KEY_SPACE',
}


def key_name(ch):
    if ch in NAME_MAP:
        return NAME_MAP[ch]
    if ch.isalpha():
        return 'KEY_' + ch.upper()
    if ch.isdigit():
        return 'KEY_' + ch
    raise ValueError('unknown char %r' % ch)


def parse(seq):
    """把序列串解析成事件列表 [(键名, ctrl, shift), ...]。

    三种记法：
      `^s`      Ctrl+S（原有）
      `<esc>`   特殊键（seq 里塞不进 esc 这种字符）
      `N`       大写字母 = Shift+N

    大写这条不是锦上添花：**引擎的模式切换要求 Shift 与字母同时按下**
    （`dada-ibus.rs` 的 `handle_key` 判的是 `shift && is_ascii_letter(keyval)`），
    单按 Shift 不切模式。没有大写记法就没法自动化测双拼/五笔。
    """
    events = []
    i = 0
    while i < len(seq):
        ch = seq[i]
        if ch == '^' and i + 1 < len(seq):
            events.append((key_name(seq[i + 1]), True, False))
            i += 2
            continue
        if ch == '<':
            end = seq.find('>', i)
            if end < 0:
                raise ValueError('未闭合的 < 于 %r' % seq[i:])
            name = TOKEN_MAP.get(seq[i + 1:end].lower())
            if not name:
                raise ValueError('未知键标记 <%s>' % seq[i + 1:end])
            events.append((name, False, False))
            i = end + 1
            continue
        if ch == ' ':
            events.append(('KEY_SPACE', False, False))
        else:
            events.append((key_name(ch), False, ch.isupper()))
        i += 1
    return events


def main():
    seq = sys.argv[1]
    delay = float(sys.argv[2]) if len(sys.argv) > 2 else 0.10
    events = parse(seq)

    wanted = [e.KEY_ENTER, e.KEY_BACKSPACE, e.KEY_ESC, e.KEY_LEFTSHIFT,
              e.KEY_LEFTCTRL, e.KEY_DELETE, e.KEY_TAB]
    for name, _c, _s in events:
        wanted.append(getattr(e, name))
    caps = {e.EV_KEY: sorted(set(wanted))}
    ui = UInput(caps, name='dada-test-kbd', bustype=e.BUS_USB, version=1)
    time.sleep(0.6)

    def tap(name):
        code = getattr(e, name)
        ui.write(e.EV_KEY, code, 1)
        ui.syn()
        time.sleep(delay)
        ui.write(e.EV_KEY, code, 0)
        ui.syn()
        time.sleep(delay)

    for name, ctrl, shift in events:
        mods = ([e.KEY_LEFTCTRL] if ctrl else []) + ([e.KEY_LEFTSHIFT] if shift else [])
        for m in mods:
            ui.write(e.EV_KEY, m, 1)
            ui.syn()
            time.sleep(delay)
        tap(name)
        for m in reversed(mods):
            ui.write(e.EV_KEY, m, 0)
            ui.syn()
            time.sleep(delay)
    time.sleep(0.5)
    ui.close()
    print('INJECTED:', repr(seq))


if __name__ == '__main__':
    main()
