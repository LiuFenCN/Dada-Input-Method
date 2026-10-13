#!/usr/bin/env bash
# 哒哒输入法 —— IBus 环境诊断 / 修复
#
# 🔴 **2026-10-10 修正前提**：KDE Wayland 下 IBus daemon **不在 session bus 上导出对象**，
# 而是监听一个私有 unix socket，地址写在 `~/.config/ibus/bus/<host>-unix-0`
# （环境变量 `IBUS_ADDRESS` 也可能直接给）。session bus 上那个 `org.freedesktop.IBus`
# 只是 `ibus-ui-gtk3`（面板/IM 服务端）的占位 —— 打它上面不存在的方法**必然失败**。
#
# 🔴 **2026-10-12 二次修正**：这台 ibus-1.5.34 的 `org.freedesktop.IBus` 接口上
# **根本没有 `GetVersion` 方法**（只有属性），所以老脚本第 4 节用 GetVersion 判活，
# 加上 `timeout` 包不住 shell 函数，**双重原因**把健康的 daemon 报成死的。
# 现在一律走 `Properties.Get`，且 timeout 放进函数内部。
# 但 libpinyin 能打字，因为它走的是私有地址。
#
# ⇒ 本脚本所有 IBus 检查都走**私有地址**，不再用 `--session` 误判。
#
# 用法：
#   ./ibus_doctor.sh          仅诊断（只读，不改任何东西）
#   ./ibus_doctor.sh --fix    诊断 + 重启 dada-ibus 引擎服务
set -uo pipefail

FIX=0
[ "${1:-}" = "--fix" ] && FIX=1

: "${DBUS_SESSION_BUS_ADDRESS:=unix:path=/run/user/1000/bus}"
# 从 kwin_wayland 的命令行反推图形会话参数 —— 别写死。
# 原先这里是 `XAUTHORITY:=/run/user/1000/xauth_QLrzdy`，那次启动的临时文件名，
# 重启就失效，纯 SSH 里跑诊断会连不上 X。
KWIN_CMD=$(tr '\0' ' ' < "/proc/$(pgrep -x kwin_wayland | head -1)/cmdline" 2>/dev/null)
[ -z "${WAYLAND_DISPLAY:-}" ] && WAYLAND_DISPLAY=$(echo "$KWIN_CMD" | grep -oP '(?<=--socket )\S+')
[ -z "${DISPLAY:-}" ] && DISPLAY=$(echo "$KWIN_CMD" | grep -oP '(?<=--xwayland-display )\S+')
[ -z "${XAUTHORITY:-}" ] && XAUTHORITY=$(echo "$KWIN_CMD" | grep -oP '(?<=--xwayland-xauthority )\S+')
: "${DISPLAY:=:0}"
export DISPLAY XAUTHORITY DBUS_SESSION_BUS_ADDRESS
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/1000}"
[ -n "${WAYLAND_DISPLAY:-}" ] && export WAYLAND_DISPLAY

ok()   { printf '  \033[32m✓\033[0m %s\n' "$*"; }
bad()  { printf '  \033[31m✗\033[0m %s\n' "$*"; }
warn() { printf '  \033[33m!\033[0m %s\n' "$*"; }
sec()  { printf '\n\033[1m%s\033[0m\n' "$*"; }

# ── 解析 IBus daemon 的真实地址（与 libpinyin 的 C 库同一套取法）─────────────
IBUS_ADDR=""
# `-unix-wayland-0` 才是当前 Wayland 会话；`-unix-0` 常是 X11 时代留下的过期文件，
# 里面的 socket 已无人监听（verify.py 踩过，取法保持一致）。
IBUS_ADDR_FILE=$(ls -1 ~/.config/ibus/bus/*-unix-wayland-0 ~/.config/ibus/bus/*-unix-0 2>/dev/null | head -1)
if [ -n "${IBUS_ADDRESS:-}" ]; then
  IBUS_ADDR="$IBUS_ADDRESS"
elif [ -n "$IBUS_ADDR_FILE" ]; then
  IBUS_ADDR=$(grep -m1 '^IBUS_ADDRESS=' "$IBUS_ADDR_FILE" | cut -d= -f2-)
fi

# gdbus 调用封装：有私有地址走 --address，否则回退 --session（GNOME/X11 下够用）。
# 🔴 timeout 必须放在**函数内部**：`timeout 10 ibus_call …` 是跑不起来的
# —— timeout 只会 exec 外部程序，把 shell 函数当命令找不到，于是第 4/5 节
# 永远报"daemon 未响应"。这就是老版本假诊断的第二条成因。
ibus_call() {
  local dest
  if [ -n "$IBUS_ADDR" ]; then
    dest=(--address "$IBUS_ADDR")
  else
    dest=(--session)
  fi
  timeout 20 gdbus call "${dest[@]}" --dest org.freedesktop.IBus \
    --object-path /org/freedesktop/IBus --method "$@" 2>&1
}

# 🔴 读 IBus 顶层对象的**属性**。这台 ibus-1.5.34 的 org.freedesktop.IBus 上
# **没有 GetVersion 方法**（报 UnknownMethod），只有属性
# Address / CurrentInputContext / Engines / GlobalEngine / EmbedPreeditText / ActiveEngines。
# 老版本用 GetVersion 判"daemon 死没死"会把**健康的 daemon 判成死的**。
# ⚠️ 只能 Get 单个属性，绝不能用 GetAll —— Engines 里塞了全部 xkb 引擎描述，一次 540KB。
ibus_get() {
  ibus_call org.freedesktop.DBus.Properties.Get org.freedesktop.IBus "$1"
}

sec "1. 图形会话"
echo "  DISPLAY=$DISPLAY  SESSION=${XDG_SESSION_TYPE:-?}"
if [ ! -e "/tmp/.X11-unix/X${DISPLAY#:}" ] && [ "${WAYLAND_DISPLAY:-}" = "" ]; then
  bad "既无 X11 socket 也无 WAYLAND_DISPLAY —— 纯 SSH 会话？IBus 需要图形会话"
fi
[ -n "${WAYLAND_DISPLAY:-}" ] && ok "Wayland 会话：$WAYLAND_DISPLAY"

sec "2. IBus daemon 进程"
if pgrep -x ibus-daemon >/dev/null 2>&1; then
  ok "ibus-daemon 在跑：$(pgrep -x ibus-daemon | tr '\n' ' ')"
else
  bad "ibus-daemon 未运行"
fi

sec "3. IBus 地址（私有 socket）"
if [ -n "$IBUS_ADDR_FILE" ]; then
  ok "地址文件：$IBUS_ADDR_FILE"
else
  bad "~/.config/ibus/bus/*-unix-0 不存在 —— daemon 没写地址文件"
fi
if [ -n "$IBUS_ADDR" ]; then
  ok "IBus 真实地址：$IBUS_ADDR"
else
  bad "拿不到 IBus 地址（IBUS_ADDRESS 未设且地址文件无 IBUS_ADDRESS=）"
  warn "⇒ 引擎会回退 session bus，Wayland 下通常注册失败"
fi

sec "4. 关键：私有地址上的 daemon 是否响应"
VER=$(ibus_get Address)
if echo "$VER" | grep -q "unix:"; then
  ok "IBus（私有地址）响应正常：$(echo "$VER" | head -c 120)"
else
  bad "私有地址上 daemon 仍未响应 ⇒ 引擎注册一定失败"
  echo "     $VER" | head -3
fi

# 🔴 判"注册上了没有"只能读 **ActiveEngines**。
# ListEngines / GetEnginesByNames 读的是系统 XML 注册表，**永远查不到运行时
# 注册的引擎**（2026-10-10 在真机上白调了好几天）。
sec "5. 引擎注册情况（ActiveEngines）"
ENG=$(ibus_get ActiveEngines)
if echo "$ENG" | grep -q "'dada'"; then
  ok "dada 引擎已注册到 IBus（在私有地址上）"
else
  warn "dada 未在 ActiveEngines 里 —— 引擎还没注册成功"
  echo "     可能原因：连错 bus / 缺 Factory / daemon 未就绪"
fi

# 🔴 注册成功 ≠ 能用。GlobalEngine 不是 dada 时，按键直接进应用，
# 而其它检查项**全都绿** —— 这是最难查的一种"看起来坏了却查不出哪坏"。
sec "5b. 全局引擎（真正决定按键给谁）"
GE=$(ibus_get GlobalEngine | head -c 200)
GN=$(echo "$GE" | grep -o "'[A-Za-z][A-Za-z0-9_-]*', '[^']*'" | head -1 | cut -d"'" -f2)
if echo "$GE" | grep -q dada; then
  ok "GlobalEngine = dada"
else
  bad "GlobalEngine = ${GN:-?} —— 按键不会进我们的引擎"
  echo "     修：./ibus_doctor.sh --fix，或在 KDE 输入法设置里选「哒哒输入法」"
fi

# 🔴 反方向的坑（2026-10-13 用户实测报的）：ActiveEngines 有我们 ⇒ 命令行能切、
# 能打，但「输入偏好设置 → 添加输入法」**读的是组件表(Engines)**，那里没有就
# 列不出来。两张表各有各的用途，必须分开查。
sec "5c. 首选项能不能列出哒哒（组件表 Engines）"
N=$(ibus_get Engines | grep -c "'dada',")
if [ "${N:-0}" -ge 1 ]; then
  ok "组件表里有 dada（$N 条）—— 首选项的「中文」分组里能选到"
  [ "$N" -gt 1 ] && bad "  多于 1 条 ⇒ 首选项会出现重复项，检查 /usr/share/ibus/component/*.xml"
else
  bad "组件表里没有 dada ⇒ 用户在图形界面**找不到哒哒**（只能靠命令行/虚拟键盘）"
  echo "     修：sudo install -m 644 -D ~/.dadashurufa-install/ibus/component/dada.xml \\"
  echo "           /usr/share/ibus/component/dada.xml && systemctl --user restart ibus.service"
fi

sec "6. 引擎进程与组件描述"
# 🔴 2026-10-13 起引擎由 IBus 按组件 xml 的 <exec> **按需拉起**，不再有
#    dada-ibus.service。所以「没有进程」不等于坏了 —— 只要没人选中 dada 就该没有。
#    真正要看的是：有没有**多于一个**（重复实例会抢按键）+ 组件描述在不在。
PIDS=$(pgrep -f 'bin/dada-ibus' | tr '\n' ' ')
case "$(echo $PIDS | wc -w)" in
  0) ok  "引擎没在跑（正常：还没应用选中 dada，IBus 不会提前拉起）" ;;
  1) ok  "引擎在跑：$PIDS" ;;
  *) bad "有**多个**引擎实例：$PIDS —— 同名引擎注册两次，谁拿到按键看时序；"
     bad "  十有八九是旧部署残留的 systemd 单元还在拉一份："
     bad "  systemctl --user disable --now dada-ibus.service" ;;
esac
if [ -f /usr/share/ibus/component/dada.xml ]; then
  ok "/usr/share/ibus/component/dada.xml（首选项列表的来源）"
else
  bad "缺 /usr/share/ibus/component/dada.xml —— 「添加输入法」里**找不到哒哒**。"
  bad "  修法：跑 install_dev.sh（它 sudo 装这份），再 systemctl --user restart ibus.service"
  bad "  ⚠️ 放 ~/.local/share/ibus/component/ 无效：这台 ibus 不扫用户目录（实测）"
fi

sec "7. 运行时组件"
for pkg in ibus ibus-libs ibus-gtk3; do
  if rpm -q "$pkg" >/dev/null 2>&1; then
    ok "$pkg 已安装"
  else
    bad "$pkg **未安装**（安装：sudo dnf install $pkg）"
  fi
done
# 🔴 真正决定链路的是**可执行文件**，不是包名：Fedora 上既没有 `ibus-portal`
# 也没有 `ibus-ui-gtk3` 这两个包名（它们是 ibus 主包里的 /usr/libexec 文件），
# 用包名去查会把正常的机器报成缺包。而 `ibus-ui-gtk3` **不在 PATH 里**，
# KDE 的 desktop 条目必须写全路径。
for f in /usr/bin/ibus-daemon /usr/libexec/ibus-ui-gtk3; do
  if [ -x "$f" ]; then
    ok "$f"
  else
    bad "$f 不存在/不可执行 —— Wayland 下没人实现 zwp_input_method_v2，按键进不了 IBus"
  fi
done
# portal 只是 GNOME/沙箱应用那条路需要的；我们走 IBus 私有地址，缺它不影响。
if [ -x /usr/libexec/ibus-portal ]; then
  ok "/usr/libexec/ibus-portal（沙箱应用才需要，非必需）"
else
  warn "无 ibus-portal —— 仅影响 flatpak/沙箱应用，不影响本机打字"
fi

if [ "$FIX" = "1" ]; then
  sec "8. 修复：重扫组件 + 让 IBus 按需拉起引擎"
  # 🔴 没有"重启引擎服务"这回事了：引擎由 IBus 按组件 xml 的 <exec> 拉起，
  #    所以能做的是 ① 清掉重复实例 ② 重启 daemon 让它重扫组件表
  #    ③ 把全局引擎切到 dada —— 这一步本身就会触发 spawn。
  pkill -f 'bin/dada-ibus' 2>/dev/null
  systemctl --user disable --now dada-ibus.service 2>/dev/null
  systemctl --user restart ibus.service 2>/dev/null || warn "重启 ibus.service 失败（可能不叫这个名）"
  sleep 5
  # 首次 SetGlobalEngine 常常回「操作被取消」—— 那时 daemon 正在异步 spawn 我们，
  # 等 2 秒再试就行（2026-10-13 实测）。
  for i in 1 2 3 4 5; do
    ibus_call org.freedesktop.IBus.SetGlobalEngine dada >/dev/null 2>&1
    sleep 2
    if ibus_get GlobalEngine | grep -q dada; then
      ok "全局引擎已是 dada（第 $i 次）"
      break
    fi
  done
  if pgrep -f 'bin/dada-ibus' >/dev/null 2>&1; then
    ok "引擎已由 IBus 拉起：$(pgrep -f 'bin/dada-ibus' | tr '\n' ' ')"
  else
    bad "引擎仍不在 —— 组件表里没 dada？看 "
    bad "  /usr/share/ibus/component/dada.xml 的 <exec> 指向的脚本能不能执行"
  fi
else
  sec "8. 修复"
  echo "  加 --fix 参数：重扫组件表并让 IBus 重新拉起引擎：./ibus_doctor.sh --fix"
fi

echo
