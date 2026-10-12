#!/usr/bin/env bash
# ⚠️⚠️ **本脚本的前提已被推翻，日常不要用**（2026-10-12 标注）⚠️⚠️
#
# 它是 2026-10-09 那轮误判期的产物：当时以为"KDE Wayland 下 IBus 不可用"，
# 于是写了一个**手动裸跑 ibus-daemon** 的脚本。真因后来查明是两件别的事：
#   1. daemon 在 Wayland 下走**私有 unix socket**，不在 session bus 上
#      （地址在 ~/.config/ibus/bus/<host>-unix-wayland-0）；
#   2. 我们缺 `org.freedesktop.IBus.Factory` 导出 + CreateEngine 返回签名不对。
# 正确做法是 KWin 通过 desktop 条目拉起 `ibus-ui-gtk3 --enable-wayland-im`，
# 引擎由 **systemd --user 单元**常驻 —— 见 `install_kde_wayland.sh`。
#
# 留着只为保留"试过什么、为什么不行"的证据。**要验证或排查请用**：
#   ime-linux/tools/linux-verify/verify.py   （S1~S10 一键闭环）
#   ime-linux/packaging/ibus_doctor.sh       （手动诊断，已改走私有地址）
#
# 🔴 下面的 GetVersion 检查在这台 ibus-1.5.34 上**恒失败**（该方法不存在），
#    所以本脚本第 3 步的"IBus 不可用"结论不可信；别再照它的建议去装 fcitx5。
#
# ── 以下为原文 ─────────────────────────────────────────────
# 在**图形会话**里启动 IBus + 哒哒引擎。
#
# 为什么要单独脚本：SSH 退出会回收子进程（`nohup ... & disown` 也不够，
# 实测 daemon 会被杀、log 为空）。必须让脚本自己脱离会话（`setsid` 整体
# 后台化）才活得下来。
#
# 用法（在图形会话终端里跑，不要用 SSH）：
#   ./start_ibus_session.sh            # 前台：启动并保持
#   ./start_ibus_session.sh --daemon   # 后台：脱离会话运行

set -u

# ---- 图形会话环境（SSH 进来时这几个变量是空的）----
if [ -z "${DISPLAY:-}" ]; then
  # Xwayland 的 display 通常是 :0，xauthority 从 running process 拿
  export DISPLAY=:0
  XAUTH=$(ls -t /run/user/"$(id -u)"/xauth_* 2>/dev/null | head -1)
  [ -n "$XAUTH" ] && export XAUTHORITY="$XAUTH"
fi
export DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$(id -u)/bus"

# Wayland 环境变量（KDE Wayland 下必需，缺了KWin 找不到 IM）
export WAYLAND_DISPLAY="${WAYLAND_DISPLAY:-wayland-0}"
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"

# 🔴🔴 Wayland 下**必须 unset** 这三个（2026-10-09 更正，之前我设错了）
# KDE Discuss 官方结论（IBus 1.5.32 / Plasma 6）：
#   "you should make sure that QT_IM_MODULE and GTK_IM_MODULE environment variables
#    are unset in the desktop session"
# 原因：Wayland 下输入法由**合成器**（KWin）经 Wayland 协议管道给应用，
#       应用不该再走 GTK/Qt 的 IM 模块（那条老路会绕开 Wayland 协议）。
# 本机实测桌面会话正是 `XMODIFIERS=@im=none` 且另两个未设 —— 那是**正确状态**。
#
# ⚠️ 技巧：脚本开头是 `set -u`，而 `unset` 一个**未定义**变量在 `set -u` 下会报
#    `XMODIFIERS: 未绑定的变量`；用 `${!v+set}` 间接测试同样触发。
#    最稳的做法：临时关掉 -u，再 unset。
set +u
unset GTK_IM_MODULE QT_IM_MODULE SDL_IM_MODULE CLUTTER_IM_MODULE XMODIFIERS
set -u
true

PREFIX="${DADA_PREFIX:-$HOME/dadashurufa-install}"
ENGINE="$PREFIX/bin/dada-ibus"
DICT="$PREFIX/decoder"

if [ ! -x "$ENGINE" ]; then
  echo "找不到引擎：$ENGINE（先跑 install_dev.sh）" >&2
  exit 1
fi

echo "DISPLAY=$DISPLAY"
echo "DBUS=$DBUS_SESSION_BUS_ADDRESS"
# ⚠️ 不能直接写 `$XMODIFIERS`：上面已 unset 它，而本脚本是 `set -u`，
#    引用未定义变量会报 `XMODIFIERS: 未绑定的变量`。用 `:-` 兜底。
echo "XMODIFIERS=${XMODIFIERS:-<未设置，Wayland 下正确>}"

if [ "${XDG_SESSION_TYPE:-}" = "wayland" ] || [ -n "${WAYLAND_DISPLAY:-}" ]; then
  echo "会话：Wayland（输入法由 KWin/合成器经协议管道接入）"
else
  echo "会话：X11"
fi

# ---- 步骤 1：清干净 ----
echo "--- 清理旧实例 ---"
pkill -f "dada-ibus" 2>/dev/null
pkill -f "ibus-daemon|ibus-portal|ibus-dconf|ibus-extension|ibus-x11|ibus-ui-gtk3" 2>/dev/null
sleep 2

# ---- 步骤 2：起 IBus ----
#
# 🔴 用**官方 Wayland 入口**，不是裸跑 ibus-daemon（2026-10-09 研究修正）：
#   KDE 的输入法是 KWin 管的「虚拟键盘」，配在 `~/.config/kwinrc` 的 `[Wayland]` 段
#   `InputMethod[$e]=<desktop文件>`，指向
#   `/usr/share/applications/org.freedesktop.IBus.Panel.Wayland.Gtk3.desktop`，
#   它的 Exec 是：
#     ibus-ui-gtk3 --enable-wayland-im --exec-daemon --daemon-args "--xim --panel disable"
#   `--enable-wayland-im` 让它实现 `zwp_input_method_v2`——这才是 Wayland 下
#   IM 接入的根基，裸跑 ibus-daemon 没有它。
#
# 实测：用这个入口起，**daemon 不再报 `portal is not running`、也不再退出**；
# 但 `/org/freedesktop/IBus` 对象仍未导出（`busctl tree` 显示
# `Only root object discovered.`）⇒ Fedora 44 上 IBus Wayland 模式有自身缺陷。
#
# 已试过且**无效**（别重复试）：装 ibus-portal（包本来就存在）/ 手动 busctl 预激活 /
# 去掉 --replace / `--desktop=kde`（静默退出、日志全空）/ 自设 GTK_QT_IM_MODULE（**反效果**）。
echo "--- 启动 IBus（官方 Wayland 入口）---"
# ⚠️ `ibus-ui-gtk3` 在 **`/usr/libexec/`**，不在 PATH 里（实测踩过）。
IBUS_UI=/usr/libexec/ibus-ui-gtk3
[ -x "$IBUS_UI" ] || { echo "找不到 $IBUS_UI" >&2; exit 1; }
"$IBUS_UI" --enable-wayland-im --exec-daemon \
          --daemon-args "--xim --panel disable" &
IBUS_PID=$!
sleep 6

# ---- 步骤 3：验证 daemon 真的可用（金标准：查对象，不是查名字）----
echo "--- 验证 IBus 对象 ---"
VER=$(timeout 10 gdbus call --session --dest org.freedesktop.IBus \
        --object-path /org/freedesktop/IBus \
        --method org.freedesktop.IBus.GetVersion 2>&1)
echo "  $VER"
case "$VER" in
  *"'"*) echo "  ✓ IBus 可用" ;;
  *)
    echo "  ✗ 该结论**不可信**：ibus-1.5.34 没有 GetVersion 方法，本分支恒失败。"
    echo
    echo "  附加诊断："
    echo "    journalctl --user -n 30 | grep -iE 'ibus|portal' | tail -8"
    echo "    pgrep -a ibus-daemon ibus-portal"
    echo
    echo "  ⇒ 真判据是私有 socket 上的 ActiveEngines，改用："
    echo "    ime-linux/packaging/ibus_doctor.sh            （手动诊断）"
    echo "    ime-linux/tools/linux-verify/verify.py --build （S1~S10 闭环）"
    echo "    ⚠️ 不要为了绕开这个假失败去装 fcitx5——见 docs/COMPLIANCE.md"
    echo "       「Linux 端许可边界」：换后端会把依赖从 LGPL 换成 GPL 系，是许可倒退。"
    kill "$IBUS_PID" 2>/dev/null
    exit 1
    ;;
esac

# ---- 步骤 4：起引擎并注册 ----
echo "--- 启动哒哒引擎 ---"
export DADA_DICT_DIR="$DICT"
"$ENGINE" &
ENGINE_PID=$!
sleep 4

# ---- 步骤 5：验证注册 ----
echo "--- 验证引擎注册 ---"
ENG=$(timeout 20 gdbus call --session --dest org.freedesktop.IBus \
        --object-path /org/freedesktop/IBus \
        --method org.freedesktop.IBus.ListEngines 2>&1)
echo "$ENG" | tr ',' '\n' | grep -i dada && echo "  ✓ dada 已注册" || {
  echo "  ✗ 未在 ListEngines 中"
  echo "$ENG" | head -5
  kill "$ENGINE_PID" 2>/dev/null
  exit 1
}

echo "--- 切换到 dada 引擎 ---"
timeout 15 ibus engine dada 2>&1 | head -2
timeout 15 ibus list-engine 2>&1 | grep -A2 -i dada | head -5

cat <<EOF

== 就绪 ==
  IBus daemon : $IBUS_PID
  哒哒引擎   : $ENGINE_PID
  词库       : $DICT
  当前引擎   : $(timeout 10 ibus engine 2>&1 | head -1)

现在切到任意输入框（比如 gedit / Kate）打字试试。
Shift（无组词时）切换：全拼 → 双拼 → 五笔 → 英文

停止：Ctrl+C 或 kill $ENGINE_PID $IBUS_PID
EOF

if [ "${1:-}" = "--daemon" ]; then
  echo "（--daemon 模式：保持脚本运行以维持进程）"
  wait
else
  echo "按 Ctrl+C 停止…"
  wait
fi
