#!/usr/bin/env bash
# 把哒哒输入法接入 KDE Plasma Wayland（Linux 端）。
#
# 🔴 机制（2026-10-09 从kwin / kcm_virtualkeyboard 二进制里挖出来的，别凭印象猜）：
#
#   Wayland 下输入法的工作链条：
#     1. KCM（系统设置 → 键盘 → **虚拟键盘**）扫描
#        `/usr/share/applications/*.desktop` + `~/.local/share/applications/`
#        里带 **`X-KDE-Wayland-VirtualKeyboard=true`** 的项，列成可选输入法；
#     2. 选中的 desktop **文件路径**写进 `~/.config/kwinrc`：
#        `[Wayland]` → `InputMethod[$e]=<路径>`；
#     3. KWin（合成器）在会话启动时按该路径 **拉起输入法进程**；
#     4. 该进程必须实现 Wayland 的 **`zwp_input_method_v2`** 协议。
#
#   ⚠️ 关键：`ibus-ui-gtk3` 才是 IM 服务端（实现 zwp_input_method_v2），
#     我们的 `dada-ibus` 只是它背后的 D-Bus 引擎。所以要**两段**：
#       KWin ──▶ ibus-ui-gtk3（Wayland 协议）──D-Bus──▶ dada-ibus（解码核）
#     引擎写进 desktop 的 Exec 是**错的**（ibus-ui-gtk3 不认识我们的可执行文件）。
#
#   ⚠️ 引擎进程**由 IBus 自己拉起**（组件 xml 的 `<exec>`，见 install_dev.sh）：
#     这样它天生属于桌面会话的 cgroup。从 SSH 手动跑会被塞进 SSH 的
#     `session-*.scope`，连不上桌面会话的 bus（实测踩过，注册成功但界面毫无反应）。
#     2026-10-13 起不再用 systemd --user 服务，两份启动 = 同名引擎重复注册。
#
# 用法：
#   ./install_kde_wayland.sh              # 安装 + 启用
#   ./install_kde_wayland.sh --uninstall  # 移除
set -u

PREFIX="${DADA_PREFIX:-$HOME/dadashurufa-install}"
ENGINE="$PREFIX/bin/dada-ibus"
DICT="$PREFIX/decoder"
APP_DIR="$HOME/.local/share/applications"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DESKTOP_DST="$APP_DIR/dadashurufa-wayland.desktop"
KWINRC="$HOME/.config/kwinrc"
UNIT_DIR="$HOME/.config/systemd/user"

if [ "${1:-}" = "--uninstall" ]; then
  echo "== 卸载 =="
  systemctl --user disable --now dada-ibus.service 2>/dev/null
  systemctl --user disable --now ibus.service 2>/dev/null
  for u in "$UNIT_DIR/dada-ibus.service" "$UNIT_DIR/ibus.service"; do
    [ -f "$u" ] && mv "$u" "$u.disabled" && echo "  systemd 服务已停用：$u"
  done
  if [ -f "$KWINRC" ]; then
    sed -i '\#dadashurufa-wayland.desktop#d' "$KWINRC"
    grep -q 'InputMethod\[\$e\]' "$KWINRC" || \
      sed -i 's#^\[Wayland\]#[Wayland]\nInputMethod[$e]=/usr/share/applications/org.freedesktop.IBus.Panel.Wayland.Gtk3.desktop#' "$KWINRC"
    echo "  kwinrc 已还原"
  fi
  [ -f "$DESKTOP_DST" ] && mv "$DESKTOP_DST" "$DESKTOP_DST.disabled" && echo "  desktop 已停用"
  # 组件表里的条目也要摘掉，否则首选项里留一个点不动的「哒哒输入法」
  if [ -f /usr/share/ibus/component/dada.xml ]; then
    sudo -n mv /usr/share/ibus/component/dada.xml \
        /usr/share/ibus/component/dada.xml.disabled 2>/dev/null \
      && echo "  IBus 组件描述已停用（重启 ibus.service 后从首选项列表消失）" \
      || echo "⚠️  请手动： sudo mv /usr/share/ibus/component/dada.xml{,.disabled}" >&2
  fi
  if [ -f "$HOME/.local/share/ibus/component/dada.xml" ]; then
    mv "$HOME/.local/share/ibus/component/dada.xml" \
       "$HOME/.local/share/ibus/component/dada.xml.disabled"
    echo "  用户目录里的旧组件描述已停用"
  fi
  echo "  ⚠️ 需注销重登才完全生效"
  exit 0
fi

echo "== 安装 KDE Wayland 输入法 =="
[ -x "$ENGINE" ] || { echo "找不到引擎 $ENGINE（先跑 install_dev.sh）" >&2; exit 1; }
[ -d "$DICT" ] || { echo "找不到词库 $DICT（先跑 install_dev.sh）" >&2; exit 1; }

# ---- 1. desktop 文件（KCM 靠它列出输入法；@PREFIX@ 在这里按实际前缀改写）----
mkdir -p "$APP_DIR"
sed -e "s|@PREFIX@|$PREFIX|g" "$HERE/dadashurufa-wayland.desktop" > "$DESKTOP_DST"
chmod 644 "$DESKTOP_DST"
echo "  ✓ $DESKTOP_DST"

# ---- 2. kwinrc：让 KWin 选中它 ----
[ -f "$KWINRC" ] || printf '[Wayland]\n' > "$KWINRC"
if grep -q 'InputMethod\[\$e\]' "$KWINRC"; then
  sed -i "s|^InputMethod\[\$e\]=.*|InputMethod[\$e]=$DESKTOP_DST|" "$KWINRC"
elif grep -q '^\[Wayland\]' "$KWINRC"; then
  sed -i "0,/^\[Wayland\]/s//[Wayland]\nInputMethod[\$e]=$DESKTOP_DST/" "$KWINRC"
else
  printf '\n[Wayland]\nInputMethod[$e]=%s\nVirtualKeyboardMode=0\n' "$DESKTOP_DST" >> "$KWINRC"
fi
echo "  ✓ kwinrc 已配置"

# ---- 3. 引擎与 daemon 生命周期 ----
# 🔴 2026-10-13 实测定案：**IM 服务端归 KWin 拉起（本脚本装的 desktop）**。
#    组件 xml 的 <exec> 让 IBus 在应用第一次用 dada 时自己拉起引擎；
#    任何另外的 daemon 启动路径（systemd 用户单元）都会造成**两套 daemon**
#    各有各的组件表和 global engine，谁抢到 Wayland role 看启动顺序 ——
#    就是「一会儿能用一会儿不能」（verify.py S5 因此闪红）。
for unit in dada-ibus.service ibus.service; do
  if systemctl --user disable --now "$unit" 2>/dev/null; then
    echo "  ✓ 已停用 $unit"
  fi
done
for unit in "$UNIT_DIR/dada-ibus.service" "$UNIT_DIR/ibus.service"; do
  [ -f "$unit" ] && mv "$unit" "$unit.disabled" && echo "  单元文件已挪走：$unit.disabled"
done

# 组件描述：决定「首选项 → 添加输入法」里有没有哒哒。只有 /usr/share 那份会被
# 扫描（同 install_dev.sh 第 5 步的实测记录）。
SYS_COMP_DIR=/usr/share/ibus/component
if [ -f "$PREFIX/ibus/component/dada.xml" ]; then
  if sudo -n install -m 644 -D "$PREFIX/ibus/component/dada.xml" \
          "$SYS_COMP_DIR/dada.xml" 2>/dev/null; then
    echo "  ✓ $SYS_COMP_DIR/dada.xml"
  else
    echo "⚠️  写不进 $SYS_COMP_DIR/dada.xml —— 首选项里看不到哒哒： " >&2
    echo "   sudo install -m 644 -D $PREFIX/ibus/component/dada.xml $SYS_COMP_DIR/dada.xml" >&2
  fi
else
  echo "⚠️  缺 $PREFIX/ibus/component/dada.xml（先跑 install_dev.sh）" >&2
fi

# ---- 4. 校验 ----
echo
echo "== 当前配置 =="
grep -A2 '^\[Wayland\]' "$KWINRC" | head -4
echo "  组件描述: $(ls -l /usr/share/ibus/component/dada.xml 2>/dev/null || echo '缺失 ⇒ 首选项看不到哒哒')"

cat <<'EOF'

== 下一步（必须让 IBus 重新扫组件表）==
  组件表只在 daemon 启动时扫描，装完必须重启一次：
      pkill ibus-daemon; pkill ibus-ui-gtk3
  （KWin 会按 kwinrc 的 InputMethod 自动重新拉起；不放心就注销重登。）
  金标准：pgrep -a ibus-daemon 必须恰好一行；候选面板由 daemon 按 --panel
  直接拉起，pgrep -f dada-panel 应有一个（裸 ibus-ui-gtk3 不应再出现）。

  然后在**正常入口**里选我们一次：
      系统设置 → 输入法 /「ibus 首选项」→ 添加输入法 → 中文 → 哒哒输入法
  金标准是查 daemon 的两张表（不是查进程）：
      # 首选项能不能看到（组件表）
      gdbus call --address "$(sed -n 's/^IBUS_ADDRESS=//p' \
        ~/.config/ibus/bus/*-unix-wayland-0)" --dest org.freedesktop.IBus \
        --object-path /org/freedesktop/IBus --method \
        org.freedesktop.DBus.Properties.Get org.freedesktop.IBus Engines \
        | grep -c "'dada'"
      # 运行时注册上了没有
      ... Get org.freedesktop.IBus ActiveEngines | grep -o dada
  选中之后 IBus 会按需拉起引擎，不用手动跑任何命令：
      pgrep -a dada-ibus          # 应当只有一个
  Shift（无组词时）切换：全拼 → 双拼 → 英文

  若系统设置 → 键盘 → 虚拟键盘 里看不到「哒哒输入法」，
  说明 desktop 文件没被扫到，检查 ~/.local/share/applications/ 权限。
EOF
