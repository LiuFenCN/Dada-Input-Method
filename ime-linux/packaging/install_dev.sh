#!/usr/bin/env bash
# 哒哒输入法（Linux / IBus）开发安装脚本
#
# 只做开发环境安装 —— 把引擎、词库、desktop 入口装到用户目录。
# ⚠️ 唯一需要 root 的地方是 IBus 组件描述：这台 ibus 只扫
#    /usr/share/ibus/component/，不扫 ~/.local/share（详见第 5 步的实测记录），
#    所以脚本会用 `sudo -n` 装那一个文件；装不上只是首选项看不到我们，不报错退出。
#    生产分发应该另做 RPM/deb。
#
# 用法：./install_dev.sh [安装前缀]
#   前缀默认 ~/dadashurufa-install
#
# ⚠️ 必须先在源码树里 `cargo build --release --bin dada-ibus --bin dada-panel`。
set -euo pipefail

PREFIX="${1:-$HOME/dadashurufa-install}"
SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

BIN_SRC="$SRC/target/release/dada-ibus"
PANEL_SRC="$SRC/target/release/dada-panel"
KEYVIZ_SRC="$SRC/target-linux/release/dada-keyviz"
[ -x "$KEYVIZ_SRC" ] || KEYVIZ_SRC="$SRC/target/release/dada-keyviz"
DICT_SRC="$SRC/yuyanime/yuyansdk/src/main/assets/decoder"

if [ ! -x "$BIN_SRC" ]; then
  echo "错误：找不到 $BIN_SRC" >&2
  echo "请先执行：cargo build --release --bin dada-ibus" >&2
  exit 1
fi
if [ ! -x "$PANEL_SRC" ]; then
  echo "错误：找不到 $PANEL_SRC" >&2
  echo "请先执行：cargo build --release --bin dada-panel" >&2
  exit 1
fi
if [ ! -d "$DICT_SRC" ]; then
  echo "错误：找不到词库目录 $DICT_SRC" >&2
  exit 1
fi

echo "== 安装到 $PREFIX =="
mkdir -p "$PREFIX/bin" "$PREFIX/decoder" "$PREFIX/applications"

# 1) 引擎
install -m 755 "$BIN_SRC" "$PREFIX/bin/dada-ibus"

# 1b) 自研候选面板 —— stock 面板 ibus-ui-gtk3 渲染我们的 UpdateLookupTable 必崩
#     （2026-10-13 实测 SIGSEGV，同 Fedora bugzilla 2437635），面板也换成自己的：
#     dada-panel 只管把候选画出来，选词/翻页全在引擎里。
install -m 755 "$PANEL_SRC" "$PREFIX/bin/dada-panel"

# 1c) 按键显示（Keyviz 风格）—— Windows 端一直有 dada_keyviz.exe，Linux 端此前没有，
#     这一份是新建的：evdev 抓全局键 + X11 override-redirect 自绘键帽。
#     需要读 /dev/input 的权限；没有权限时只写日志、不影响输入法本身。
if [ -x "$KEYVIZ_SRC" ]; then
  install -m 755 "$KEYVIZ_SRC" "$PREFIX/bin/dada-keyviz"
  install -d -m 755 "$PREFIX/share/dada"
  if [ ! -f "$HOME/.config/dada/keyviz.conf" ]; then
    mkdir -p "$HOME/.config/dada"
    cat > "$HOME/.config/dada/keyviz.conf" <<'EOF'
# 哒哒输入法 · 按键显示（Linux）
# 改完重跑 dada-keyviz 生效；enabled=0 时不显示。
enabled=1
font_px=28
duration_ms=900
opacity=234
# 0 底部居中 1 顶部居中 2 左下 3 右下 4 左上 5 右上
position=0
# 深色=1 / 浅色=0
dark=1
# 键帽皮肤 0=minimal 1=laptop 2=lowprofile 3=pbt
keycap=0
# 鼠标指示器：1 = 显示左右中键与滚轮（对应 Windows 的 KeyvizMouseTrack）
mouse_track=0
# 1 = 鼠标移动也弹指示器（Windows KeyvizMouseFollow 默认关，这里同默认）
mouse_follow=0
# 鼠标图标尺寸，50 = 原始 44x52（对应 KeyvizIndicatorSize）
indicator_size=50
EOF
  fi
  echo "-- 按键显示已安装（首次使用需把用户加入 input 组：sudo usermod -aG input \$USER，重新登录生效）"
else
  echo "-- 跳过按键显示：未找到 dada-keyviz（cargo build --release --bin dada-keyviz）"
fi

# 2) 词库（只拷运行必需的；开发目录里的 wubi86.dict.yaml 是 GPL-3.0，
#    **绝不能**进分发包 —— 这里显式排除，只在开发安装时也一并排除以免误用）
echo "-- 词库（排除 GPL 黑名单文件）"
for f in "$DICT_SRC"/*.dict; do
  [ -e "$f" ] || continue
  base="$(basename "$f")"
  case "$base" in
    wubi86.dict|base.dict|en_ext.dict)
      echo "   跳过（GPL 黑名单）: $base"
      continue
      ;;
  esac
  install -m 644 "$f" "$PREFIX/decoder/$base"
done
# 自研格式的 core.dict / core_rare.dict 及其它分类库
for f in "$DICT_SRC"/*.dict.yaml; do
  [ -e "$f" ] || continue
  base="$(basename "$f")"
  case "$base" in
    wubi86.dict.yaml|base.dict.yaml|en_ext.dict.yaml)
      echo "   跳过（GPL 黑名单）: $base"
      continue
      ;;
    stroke.dict.yaml)
      # PC 端不做笔画输入（2026-10-12 定），与 Windows 安装器一致
      # （DadaIME_setup.nsi 里就 Delete 了 stroke.dict.yaml 与 t9/stroke 两个 schema）。
      # 顺带把这份来源不明的 3.5 MB 数据挡在桌面发行包之外。
      echo "   跳过（PC 不用笔画）: $base"
      continue
      ;;
  esac
  install -m 644 "$f" "$PREFIX/decoder/$base"
done

# 清掉**旧版本装进去的**排除项（否则升级后残留，等于排除没生效）
for stale in wubi86.dict wubi86.dict.yaml base.dict base.dict.yaml \
             en_ext.dict en_ext.dict.yaml stroke.dict.yaml; do
  if [ -e "$PREFIX/decoder/$stale" ]; then
    rm -f "$PREFIX/decoder/$stale"
    echo "   清理旧安装残留: $stale"
  fi
done

# 3) desktop 入口（路径按实际前缀改写）
sed -e "s|^Exec=.*|Exec=$PREFIX/bin/dada-ibus|" \
    "$SRC/ime-linux/packaging/dadashurufa-ibus.desktop" \
    > "$PREFIX/applications/dadashurufa-ibus.desktop"
chmod 644 "$PREFIX/applications/dadashurufa-ibus.desktop"

# 3b) 按键显示随登录自启（对标 Windows 端 KeyvizEnabled=1 时由引擎拉起 exe）。
#     放在 XDG autostart 而不是 systemd user unit：它要的是「图形会话起来后再建
#     X11 窗口」，autostart 天生就在会话里，不需要额外写 WantedBy/After。
if [ -x "$PREFIX/bin/dada-keyviz" ]; then
  mkdir -p "$HOME/.config/autostart"
  cat > "$HOME/.config/autostart/dada-keyviz.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=哒哒按键显示
Comment=显示最近按下的按键（Keyviz 风格）
Exec=$PREFIX/bin/dada-keyviz
Terminal=false
NoDisplay=true
X-GNOME-Autostart-enabled=true
EOF
  chmod 644 "$HOME/.config/autostart/dada-keyviz.desktop"
  echo "-- 按键显示自启动已写入 ~/.config/autostart/dada-keyviz.desktop"
fi

# 4) 许可文本（🔴 发行包必需，缺了就是一次合规回归）
#    MIT/BSD 这类许可的"二进制分发条款"要求**随包复现**版权与许可全文，
#    只给 GitHub 链接不算（离线或链接失效即取不到）。所以这两个文件必须
#    跟词库一起装进去，verify.py 的 SC 项会卡住"漏装"。
#    Windows 侧的 git 工作副本是 CRLF，`tr -d '\r'` 保证随包文本是 LF。
echo "-- 许可文本"
for pair in "LICENSE:$PREFIX/LICENSE.txt" "licenses/THIRD_PARTY.txt:$PREFIX/THIRD_PARTY.txt"; do
  rel="${pair%%:*}"
  dst="${pair#*:}"
  if [ ! -f "$SRC/$rel" ]; then
    echo "错误：缺发行必需的许可文本 $SRC/$rel" >&2
    echo "     没有它，发行包就是在分发 MIT 数据而不带 MIT 声明。" >&2
    exit 1
  fi
  tr -d '\r' < "$SRC/$rel" > "$dst"
  chmod 644 "$dst"
  echo "   $rel -> $dst"
done

# 5) IBus 组件描述 + 启动包装（🔴 决定「首选项 → 添加输入法」里能不能看到哒哒）
#    IBus 的引擎有两张表：组件文件里的（首选项读它）和运行时 RegisterComponent
#    进来的（ActiveEngines）。只靠运行时注册 = 能打但设置界面找不到我们。
#
#    🔴 组件文件**只能装进 /usr/share/ibus/component/**（需要 sudo）。
#    2026-10-13 在 fedora66（ibus-1.5.34）实测：把 dada.xml 放进
#    `~/.local/share/ibus/component/` 并重启 ibus.service，`Engines` 属性里
#    **仍然没有** dada；同一份文件放进 `/usr/share/ibus/component/` 重启后立刻
#    出现 —— 这台 IBus 不扫 XDG 用户数据目录。别再拿"用户级安装更干净"说服
#    自己走那条路，那样首选项永远看不到我们。
echo "-- IBus 组件"
cat > "$PREFIX/bin/dada-ibus-launch.sh" <<EOF
#!/usr/bin/env bash
# 由 install_dev.sh 生成：IBus 通过 component xml 的 <exec> 拉起引擎，
# 它不会带我们的环境变量，所以词库路径必须在这里固化（默认值指向 /usr/share）。
export DADA_DICT_DIR="\${DADA_DICT_DIR:-$PREFIX/decoder}"
export DADA_USER_DICT="\${DADA_USER_DICT:-\$HOME/user_dict.txt}"
exec "$PREFIX/bin/dada-ibus" "\$@"
EOF
chmod 755 "$PREFIX/bin/dada-ibus-launch.sh"

IBUS_VER="$(sed -n 's/^version = "\([^"]*\)".*/\1/p' "$SRC/ime-linux/Cargo.toml" | head -1)"
mkdir -p "$PREFIX/ibus/component"
sed -e "s|@PREFIX@|$PREFIX|g" -e "s|@VERSION@|${IBUS_VER:-0.1.0}|g" \
    "$SRC/ime-linux/packaging/dada.xml" > "$PREFIX/ibus/component/dada.xml"
chmod 644 "$PREFIX/ibus/component/dada.xml"

SYS_COMP_DIR=/usr/share/ibus/component
if sudo -n install -m 644 -D "$PREFIX/ibus/component/dada.xml" \
        "$SYS_COMP_DIR/dada.xml" 2>/dev/null; then
  echo "   $SYS_COMP_DIR/dada.xml"
else
  echo "⚠️  写不进 $SYS_COMP_DIR/dada.xml —— 首选项里将**看不到**哒哒。" >&2
  echo "   手动补一次： sudo install -m 644 -D \\" >&2
  echo "                 $PREFIX/ibus/component/dada.xml $SYS_COMP_DIR/dada.xml" >&2
fi

# 早先版本把组件装在用户目录（那里根本不扫），留着只会让人以为装成功了。
if [ -e "$HOME/.local/share/ibus/component/dada.xml" ]; then
  mv "$HOME/.local/share/ibus/component/dada.xml" \
     "$HOME/.local/share/ibus/component/dada.xml.stale"
  echo "   已挪走不被扫描的旧文件 ~/.local/share/ibus/component/dada.xml.stale"
fi

# 🔴 引擎**不再**装成 systemd 服务：组件里有 <exec>，应用第一次要用 dada 时
#    IBus 会自己拉起引擎。IBus daemon 本身也**只归 KWin**（kwinrc 的
#    InputMethod 指向 dadashurufa-wayland.desktop，见 install_kde_wayland.sh）：
#    任何再拉一份 daemon 的路径 = 两套组件表/全局引擎并存，谁拿到按键看时序，
#    这是「一会儿能用一会儿不能」的根源（2026-10-13 实测 verify.py S5 闪红）。
if systemctl --user disable --now dada-ibus.service 2>/dev/null; then
  echo "   已停用旧的 dada-ibus.service（改由 IBus 按 <exec> 拉起）"
fi
if systemctl --user disable --now ibus.service 2>/dev/null; then
  echo "   已停用旧的 ibus.service（daemon 归 KWin 拉，不再双份）"
fi

# 6) 面板接管。🔴 面板的真正来源是 desktop Exec 里的 `--panel`（2026-10-13
#    实测：ibus-daemon 直接 spawn 它，gtkpanel.xml 组件表在这条路径下不参与；
#    旧的 ibus-panel-x11 包装 exec 的就是 stock ibus-ui-gtk3）。主路径见
#    dadashurufa-wayland.desktop（--panel 指向 dada-panel，由
#    install_kde_wayland.sh 装）。这里把组件表里的 gtkpanel.xml 也改指
#    dada-panel，兜住"daemon 没带 --panel"的路径；stock 面板渲染我们的
#    UpdateLookupTable 必崩（SIGSEGV，同 Fedora bugzilla 2437635）。
#    ⚠️ ibus 包升级会还原此文件，还原只是兜底失效（verify.py S1 会 WARN）。
PANEL_COMP_SRC="$PREFIX/ibus/component/gtkpanel.xml"
mkdir -p "$PREFIX/ibus/component"
cat > "$PANEL_COMP_SRC" <<EOF
<?xml version="1.0" encoding="utf-8"?>
<!-- 由 install_dev.sh 生成：stock 面板渲染哒哒的候选表必崩（SIGSEGV，
     Fedora bugzilla 2437635），故面板组件改指自研 dada-panel。 -->
<component>
	<name>org.freedesktop.IBus.Panel</name>
	<description>Dadashurufa Panel Component</description>
	<exec>$PREFIX/bin/dada-panel</exec>
	<version>1.0.0</version>
	<author>dadashurufa</author>
	<license>AGPL-3.0</license>
	<homepage>https://github.com/dadashurufa</homepage>
	<textdomain>dadashurufa</textdomain>
</component>
EOF
# 原始文件留底：第一次改写前备份一次，还原 cp 回去即可
if sudo -n test -e /usr/share/ibus/component/gtkpanel.xml 2>/dev/null \
   && ! sudo -n test -e /usr/share/ibus/component/gtkpanel.xml.stock 2>/dev/null; then
  sudo -n cp /usr/share/ibus/component/gtkpanel.xml \
             /usr/share/ibus/component/gtkpanel.xml.stock 2>/dev/null || true
fi
if sudo -n install -m 644 "$PANEL_COMP_SRC" \
        /usr/share/ibus/component/gtkpanel.xml 2>/dev/null; then
  echo "   /usr/share/ibus/component/gtkpanel.xml → dada-panel（原版备份在 gtkpanel.xml.stock）"
else
  echo "⚠️  写不进 /usr/share/ibus/component/gtkpanel.xml —— 面板仍是 stock 的，" >&2
  echo "    组词时它渲染候选表会崩、整条链路跟着死。手动补： sudo install -m 644 \\" >&2
  echo "        $PANEL_COMP_SRC /usr/share/ibus/component/gtkpanel.xml" >&2
fi
# 兼容过渡：KWin 把 desktop 解析结果缓存在进程里（kbuildsycoca6 + reconfigure
# 都不刷新，2026-10-13 实测），重登前它仍按旧 Exec 的 --panel .../ibus-panel-x11
# 拉面板。把这个我们自己生成的包装改成 exec dada-panel，旧参数也能拉起新面板。
if [ -e "$PREFIX/bin/ibus-panel-x11" ]; then
  cat > "$PREFIX/bin/ibus-panel-x11" <<EOF
#!/bin/sh
# 2026-10-13 起 stock 面板退役（渲染哒哒候选表必崩，SIGSEGV）：旧入口直接转新面板。
# KWin 缓存的旧 desktop Exec 重登前仍按 --panel .../ibus-panel-x11 拉起这里。
exec $PREFIX/bin/dada-panel "\$@"
EOF
  chmod 755 "$PREFIX/bin/ibus-panel-x11"
  echo "   $PREFIX/bin/ibus-panel-x11 → dada-panel（兼容 KWin 缓存的旧 Exec）"
fi

echo "   $PREFIX/bin/dada-ibus-launch.sh"
echo '   ⚠️ 组件表变了，需要重启 IBus 才会重新扫描：'
echo '      pkill ibus-daemon; pkill ibus-ui-gtk3   # KWin 自动重拉，或注销重登'

cat <<EOF

== 完成 ==
  引擎   : $PREFIX/bin/dada-ibus
  面板   : $PREFIX/bin/dada-panel（自研候选 UI，daemon 按 gtkpanel.xml 拉起）
  词库   : $PREFIX/decoder
  入口   : $PREFIX/applications/dadashurufa-ibus.desktop
  组件   : $SYS_COMP_DIR/dada.xml（首选项列表的来源，暂存副本在 $PREFIX/ibus/component/）
  许可   : $PREFIX/LICENSE.txt, $PREFIX/THIRD_PARTY.txt

== 让改动生效 ==
  # 组件表只在 daemon 启动时扫描，改完必须重启 IBus（或注销重登）
  pkill ibus-daemon; pkill ibus-ui-gtk3   # KWin 按 kwinrc 自动重拉

  # 然后到 系统设置 → 输入法 / ibus 首选项 →「添加输入法」→ 中文 →
  # **哒哒输入法**，选一次即可。之后 IBus 会在应用第一次用它时自动拉起引擎，
  # 不需要任何手工启动。

== 环境变量 ==
  DADA_DICT_DIR   词库目录（默认 /usr/share/dadashurufa/decoder）
  DADA_USER_DICT  个人词库（默认 \$HOME/user_dict.txt）
  DADA_MODE       启动模式 pinyin|double|english（默认 pinyin）
  DADA_DP_SCHEME  双拼方案 flypy|natural|abc|mspy|sogou|ziguang|ls17 或 0..6
  DADA_FUZZY      模糊拼音，逗号分隔：zh,ch,sh,ng,h

== 快捷键 ==
  Shift（无组词时）  切换模式：全拼 → 双拼 → 英文
  空格/回车         上屏当前候选
  1..9              组词中直接选词
  -=                翻页
  Esc               取消组词
EOF