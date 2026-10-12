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
#   ⚠️ 引擎必须随**桌面会话**启动：从 SSH 手动跑会被塞进 SSH 的 `session-*.scope`，
#     连不上桌面会话的 bus（实测踩过，表现为注册成功但界面毫无反应）。
#     ⇒ 这里用 **systemd --user 服务**，它属于 `user@1000.service`，会话正确。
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
UNIT="$UNIT_DIR/dada-ibus.service"

if [ "${1:-}" = "--uninstall" ]; then
  echo "== 卸载 =="
  systemctl --user disable --now dada-ibus.service 2>/dev/null
  [ -f "$UNIT" ] && mv "$UNIT" "$UNIT.disabled" && echo "  systemd 服务已停用"
  if [ -f "$KWINRC" ]; then
    sed -i '\#dadashurufa-wayland.desktop#d' "$KWINRC"
    grep -q 'InputMethod\[\$e\]' "$KWINRC" || \
      sed -i 's#^\[Wayland\]#[Wayland]\nInputMethod[$e]=/usr/share/applications/org.freedesktop.IBus.Panel.Wayland.Gtk3.desktop#' "$KWINRC"
    echo "  kwinrc 已还原"
  fi
  [ -f "$DESKTOP_DST" ] && mv "$DESKTOP_DST" "$DESKTOP_DST.disabled" && echo "  desktop 已停用"
  echo "  ⚠️ 需注销重登才完全生效"
  exit 0
fi

echo "== 安装 KDE Wayland 输入法 =="
[ -x "$ENGINE" ] || { echo "找不到引擎 $ENGINE（先跑 install_dev.sh）" >&2; exit 1; }
[ -d "$DICT" ] || { echo "找不到词库 $DICT（先跑 install_dev.sh）" >&2; exit 1; }

# ---- 1. desktop 文件（KCM 靠它列出输入法）----
mkdir -p "$APP_DIR"
install -m 644 "$HERE/dadashurufa-wayland.desktop" "$DESKTOP_DST"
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

# ---- 3. 引擎注册成 systemd 用户服务（属于桌面会话的 scope）----
mkdir -p "$UNIT_DIR"
cat > "$UNIT" <<EOF
[Unit]
Description=哒哒输入法 IBus 引擎
# 🔴 等 IBus daemon 的 D-Bus **对象**就绪（不是名字！名字可能先到）。
#    重登时 KWin 拉起 IBus 有延迟，引擎若先跑就会注册失败并一直卡着
#    （实测踩过：重登后引擎是上一会话的残留，错过 daemon 就绪时机）。
#    靠 systemd 的 Restart=on-failure 反复重试即可覆盖这个竞态。
After=dbus.service
Wants=dbus.service

[Service]
Type=simple
Environment=DADA_DICT_DIR=$DICT
Environment=DADA_USER_DICT=%h/user_dict.txt
Environment=DADA_MODE=pinyin
Environment=DADA_DP_SCHEME=flypy
# 🔴 Wayland 下这三个必须不设（IBus 官方要求），设了反而绕开 Wayland 协议
UnsetEnvironment=GTK_IM_MODULE QT_IM_MODULE XMODIFIERS SDL_IM_MODULE
ExecStart=$ENGINE
# 注册失败时引擎会打印 ERROR 但进程仍存活 ⇒ 用日志判定失败并重启重试
Restart=on-failure
RestartSec=3
# 给足重试次数（覆盖 IBus 慢启动）
StartLimitIntervalSec=0

[Install]
WantedBy=default.target
EOF
systemctl --user daemon-reload
systemctl --user enable dada-ibus.service 2>&1 | tail -2
echo "  ✓ systemd 用户服务已启用"

# ---- 4. 校验 ----
echo
echo "== 当前配置 =="
grep -A2 '^\[Wayland\]' "$KWINRC" | head -4
echo "  服务状态: $(systemctl --user is-enabled dada-ibus.service 2>/dev/null || echo '?')"

cat <<'EOF'

== 下一步（必须注销重登）==
  KWin 只在**会话启动时**按 kwinrc 拉起输入法，改配置不会即时生效。
  当前会话里 KWin 已经启动了旧的输入法，所以必须：

    1) 注销图形会话，重新登录
    2) 重新登录后检查：
         grep -A2 '^\[Wayland\]' ~/.config/kwinrc
         systemctl --user status dada-ibus.service
         pgrep -a dada-ibus
    3) 引擎注册情况（金标准：查对象，不是查名字）：
         gdbus call --session --dest org.freedesktop.IBus \
           --object-path /org/freedesktop/IBus \
           --method org.freedesktop.IBus.GetVersion
       引擎是否注册：
         gdbus call --session --dest org.freedesktop.IBus \
           --object-path /org/freedesktop/IBus \
           --method org.freedesktop.IBus.ListEngines | grep -o dada
    4) 切引擎并测试：
         ibus engine dada
         Shift（无组词时）切换：全拼 → 双拼 → 五笔 → 英文

  若系统设置 → 键盘 → 虚拟键盘 里看不到「哒哒输入法」，
  说明 desktop 文件没被扫到，检查 ~/.local/share/applications/ 权限。
EOF
