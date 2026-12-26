# 哒哒输入法 · Fedora RPM 打包（对外发行路径，区别于开发路径 install_dev.sh）
#
# 🔴 设计决定（2026-10-13，均实测过，别凭直觉推翻）：
#   * 词库默认路径已内建在引擎里（dada-ibus.rs dict_dir()）：/usr/share/dadashurufa/decoder
#     —— RPM 就装这里，不需要 DADA_DICT_DIR。
#   * 组件描述必须装 /usr/share/ibus/component/（这台 ibus 不扫用户目录，见 dada.xml 模板头注释）。
#   * **不装 gtkpanel.xml**：它属于 ibus 包（rpm -qf 实测），RPM 覆盖 = 文件冲突。
#     面板走主路径：desktop Exec 的 --panel 直接拉 /usr/bin/dada-panel（daemon 的行为，
#     2026-10-13 实测 gtkpanel.xml 在这条路径下根本不参与）。
#   * 引擎不装 systemd 服务：component xml 的 <exec> 让 IBus 自己拉，两份启动 = 重复注册。
#   * %post 替用户做两件登记（KWin 虚拟键盘 + IBus preload-engines），用户装完重启
#     IBus 就能切换到哒哒，不必去首选项里找——"装包时替他登记，不是教育用户"。
#
# 构建（在目标架构的 Fedora 机器上，仓库根目录执行 packaging/build_rpm.sh）：
#   产物 ~/rpmbuild/RPMS/x86_64/dadashurufa-<ver>-<rel>.fcNN.<arch>.rpm

Name:           dadashurufa
# ⚠️ 必须与 ime-linux/Cargo.toml 的 version 同步：build_rpm.sh 用后者拼源码 tar 名，
# 对不上 rpmbuild 会找不到 Source0。
Version:        0.1.4
Release:        1%{?dist}
Summary:        哒哒输入法 —— KDE Plasma Wayland 下的 IBus 中文输入法（全拼/双拼/英文）

License:        AGPL-3.0-only AND MIT
URL:            https://github.com/LiuFenCN/Dada-Input-Method
Source0:        %{name}-%{version}.tar.gz

# 自分发的 RPM 不出 debuginfo/-source 附属包（27MB 的 debuginfo 对用户没用）
%define debug_package %{nil}

ExclusiveArch:  x86_64
# ibus-panel 提供 /usr/libexec/ibus-ui-gtk3（IM 服务端，实现 zwp_input_method_v2）
# 与 org.freedesktop.IBus.Panel.Wayland.Gtk3.desktop（kwinrc 的默认回退项）
Requires:       ibus
Requires:       ibus-panel
Requires:       kwin
# dada-panel 光栅化候选字（实测这台机器只有这份 CJK 字体可用，dada-panel.rs load_font）
Requires:       google-noto-sans-mono-cjk-vf-fonts
BuildRequires:  binutils
# 编译 dada-ibus-repeat-guard.so（IBus Wayland IM 按键重复风暴守卫）
BuildRequires:  gcc

%description
哒哒输入法（Dadashurufa）：自研解码核的中文输入法，支持全拼、双拼（小鹤方案）
与英文三种模式，Shift 循环切换。候选窗由随包的自研面板 dada-panel 绘制，
不依赖任何第三方中文引擎。

桌面集成：KWin 按虚拟键盘配置拉起 IBus（--panel 指向 dada-panel），
IBus 按组件描述按需拉起引擎。解码逻辑与词库随包分发（词库 MIT，代码 AGPL）。

%prep
%setup -q

%build
# 依赖在构建机上已有 cargo 缓存；--offline 防止 rpmbuild 环境里悄悄联网。
# 根包是 ime-core（workspace 根），必须 -p 指到 ime-linux，否则报 no bin target。
# 路径重映射：不把构建机的 /home/<user>/.cargo/... 绝对路径带进发布二进制
# （ring 的 C 源码注释里会带 CFLAGS 绝对路径，Rust 诊断也带路径）。
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/build"
export CFLAGS="${CFLAGS:-} -ffile-prefix-map=$HOME=/build -ffile-prefix-map=$(pwd)=/build/dadashurufa"
cargo build --release --offline -p ime-linux --bin dada-ibus --bin dada-panel --bin dada-keyviz
# Wayland IM 重复风暴守卫：注入 ibus-ui-gtk3，把 g_timeout_source_new(0) 拉长到 1 小时
gcc -shared -fPIC -O2 -o target/release/dada-ibus-repeat-guard.so \
    ime-linux/packaging/dada-ibus-repeat-guard.c -ldl

%install
rm -rf %{buildroot}
mkdir -p %{buildroot}%{_bindir} \
         %{buildroot}%{_libexecdir} \
         %{buildroot}%{_datadir}/dadashurufa/decoder \
         %{buildroot}%{_datadir}/ibus/component \
         %{buildroot}%{_datadir}/applications \
         %{buildroot}%{_licensedir}/%{name}

install -m 755 target/release/dada-ibus      %{buildroot}%{_bindir}/dada-ibus
install -m 755 target/release/dada-panel     %{buildroot}%{_bindir}/dada-panel
# 按键显示：Windows 端一直有 dada_keyviz.exe，Linux 端 0.1.2 才补上
install -m 755 target/release/dada-keyviz    %{buildroot}%{_bindir}/dada-keyviz
# Wayland IM 包装与重复守卫（desktop 的 Exec 指向 dada-ibus-ui）
install -m 755 ime-linux/packaging/dada-ibus-ui \
               %{buildroot}%{_libexecdir}/dada-ibus-ui
install -m 755 target/release/dada-ibus-repeat-guard.so \
               %{buildroot}%{_libexecdir}/dada-ibus-repeat-guard.so

# 清掉 annobin 构建注释节：fedora 的 annobin 插件会在 ELF 里记下 C 源文件的
# 构建机绝对路径（/home/<user>/.cargo/...），上面的 -ffile-prefix-map 管不到它。
for b in dada-ibus dada-panel dada-keyviz; do
  objcopy --remove-section=.annobin.notes %{buildroot}%{_bindir}/$b
done

# 引擎包装：<exec> 拉起的就是它，负责给用户词库等环境变量固化默认值
cat > %{buildroot}%{_bindir}/dada-ibus-launch.sh <<'EOF'
#!/usr/bin/env bash
# 由 dadashurufa RPM 安装：IBus 通过 component xml 的 <exec> 拉起引擎，
# 它不会带用户环境变量，词库/个人词库路径在这里固化（引擎内建默认值同路径）。
export DADA_DICT_DIR="${DADA_DICT_DIR:-/usr/share/dadashurufa/decoder}"
export DADA_USER_DICT="${DADA_USER_DICT:-$HOME/user_dict.txt}"
exec /usr/bin/dada-ibus "$@"
EOF
chmod 755 %{buildroot}%{_bindir}/dada-ibus-launch.sh

# 词库：GPL 黑名单（base/en/en_ext）与来源不明的 stroke 不进包，
# wubi86 例外（v382 三端五笔：现用极点五笔 86 表，授权 Freely redistributable）。
# 判据与 verify.py 的 SC 组、install_dev.sh、Windows 安装器一致。
# 源码树里词库在安卓资产目录下（三端共用的唯一词库源）。
for f in dadaime/dadaime-sdk/src/main/assets/decoder/*.dict \
         dadaime/dadaime-sdk/src/main/assets/decoder/*.dict.yaml; do
  [ -e "$f" ] || continue
  base="$(basename "$f")"
  case "$base" in
    base.dict|base.dict.yaml|en.dict.yaml|en_ext.dict|en_ext.dict.yaml|stroke.dict.yaml)
      continue ;;
  esac
  install -m 644 "$f" %{buildroot}%{_datadir}/dadashurufa/decoder/"$base"
done

sed -e 's|@PREFIX@|/usr|g' -e 's|@VERSION@|%{version}|g' \
    ime-linux/packaging/dada.xml \
    > %{buildroot}%{_datadir}/ibus/component/dada.xml

sed -e 's|@PREFIX@|/usr|g' \
    ime-linux/packaging/dadashurufa-wayland.desktop \
    > %{buildroot}%{_datadir}/applications/dadashurufa-wayland.desktop

install -m 644 LICENSE %{buildroot}%{_licensedir}/%{name}/LICENSE.txt
install -m 644 licenses/THIRD_PARTY.txt %{buildroot}%{_licensedir}/%{name}/THIRD_PARTY.txt

%post
# 替用户做两处登记（root 装包时替当前用户做；GUI 装包拿不到用户则打印指引）
U="${SUDO_USER:-}"
if [ -z "$U" ]; then
  echo "dadashurufa: 未能确定桌面用户，请手动启用："
  echo "  系统设置 → 键盘 → 虚拟键盘 → 选「哒哒输入法」"
  exit 0
fi
UH="$(getent passwd "$U" | cut -d: -f6)"
UID_N="$(id -u "$U")"
RUNAS="runuser -u $U --"

# 1) KWin 虚拟键盘：kwinrc [Wayland] InputMethod 指向我们的 desktop
$RUNAS env HOME="$UH" bash -c '
  KWINRC="$HOME/.config/kwinrc"; DST=/usr/share/applications/dadashurufa-wayland.desktop
  mkdir -p "$HOME/.config"
  [ -f "$KWINRC" ] || printf "[Wayland]\n" > "$KWINRC"
  if grep -q "^InputMethod\[\$e\]" "$KWINRC"; then
    sed -i "s|^InputMethod\[\$e\]=.*|InputMethod[\$e]=$DST|" "$KWINRC"
  elif grep -q "^\[Wayland\]" "$KWINRC"; then
    sed -i "0,/^\[Wayland\]/s//[Wayland]\nInputMethod[\$e]=$DST/" "$KWINRC"
  else
    printf "[Wayland]\nInputMethod[\$e]=%s\n" "$DST" >> "$KWINRC"
  fi'
echo "dadashurufa: kwinrc 已选哒哒为输入法（用户 $U）"

# 2) IBus 预登记：preload-engines / engines-order 追加 dada（已登记则不动）。
#    schema 不可重定位，直接用 id（gsettings get org.freedesktop.ibus.general 实测）。
#    经用户会话总线写入；总线不通时 get 为空 → 分支全不命中 → 安全跳过。
GS="runuser -u $U -- env DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$UID_N/bus gsettings"
CUR="$($GS get desktop.ibus.general preload-engines 2>/dev/null)"
case "$CUR" in
  *dada*) ;;
  *"@as []"*|"[]") $GS set desktop.ibus.general preload-engines "['dada']" ;;
  *"["*) $GS set desktop.ibus.general preload-engines "${CUR%]*}, 'dada']" ;;
esac
CUR="$($GS get desktop.ibus.general engines-order 2>/dev/null)"
case "$CUR" in
  *dada*) ;;
  *"@as []"*|"[]") $GS set desktop.ibus.general engines-order "['dada']" ;;
  *"["*) $GS set desktop.ibus.general engines-order "${CUR%]*}, 'dada']" ;;
esac
echo "dadashurufa: 已登记进 IBus 切换列表（重启 IBus / 注销重登生效）"

# 3) 隐藏 stock IBus 自带托盘指示器：ibus-ui-gtk3 作为 Wayland IM 启动时仍会注册
#    一个 Ayatana/SNI 指示器（显示 EN/中），与 dada-panel 的「中」形成两个图标且状态
#    不一致。show-icon-on-systray=false 让它保持 Passive，不进顶栏。
$GS set org.freedesktop.ibus.panel show-icon-on-systray false 2>/dev/null || true
echo "dadashurufa: 已关闭 IBus 自带托盘图标（只保留哒哒面板托盘）"

%files
%license LICENSE.txt THIRD_PARTY.txt
%{_bindir}/dada-ibus
%{_bindir}/dada-panel
%{_bindir}/dada-keyviz
%{_bindir}/dada-ibus-launch.sh
%{_libexecdir}/dada-ibus-ui
%{_libexecdir}/dada-ibus-repeat-guard.so
%{_datadir}/dadashurufa/decoder/
%{_datadir}/ibus/component/dada.xml
%{_datadir}/applications/dadashurufa-wayland.desktop

%changelog
* Thu Dec 24 2026 LiuFenCN <792818521@qq.com> - 0.1.4-1
- 修复 KDE Wayland + IBus 下的按键重复风暴：注入 ibus-ui-gtk3 的按键重复守卫，
  w 不再一次多打、长按退格可连续删除（覆盖 X11 与 Wayland 两条输入路径）
- 修复托盘出现两个输入法图标：隐藏 IBus 自带托盘指示器，dada-panel 占名失败时
  不再残留两个图标，并按 WAYLAND_DISPLAY 解析 IBus 地址
- 中英切换与输入行为对齐 Windows：英文为独立直通态（直接键入、不进候选联想），
  Ctrl+Space 仅切换中英、Ctrl+` 切方案、Ctrl+. 切标点、Shift+Space 全角、
  Shift+字母临时英文、CapsLock 直通大写、中文标点智能配对/包裹
- 设置窗拆分「输入语言」与「输入方案」，托盘徽章与实际输入态一致
* Thu Dec 24 2026 LiuFenCN <792818521@qq.com> - 0.1.3-1
- 同步 v382-v389 共享引擎：五笔 86（Shift 循环 全拼→双拼→五笔→英文）、
  网络热词词库、标点智能（配对/包裹/半角）、候选固定首位、误选降权
- 新增 dada-keyviz 按键显示到 RPM（此前只编进 dev 路径）
- Shift+字母/Shift+数字只在「中文且无组词」时切模式，英文模式大写输入不再被吞
- 英文直输补 CapsLock 强制大写；Ctrl+Space 任意模式循环切换
- 词库随包新增 wubi86.dict.yaml、net.dict.yaml（GPL 黑名单照旧排除）
* Wed Oct 14 2026 LiuFenCN <792818521@qq.com> - 0.1.2-1
- 引擎接入自学习：选词即记进个人词库（DADA_USER_DICT），3 秒合并后台写盘，
  键统一用展开后的全拼 —— 与 Windows / 安卓共用同一份词库文件
- 移植 Windows 的「误选降权」：同一串 30 秒内改选别的词，撤掉前一条
- 载入个人词库改成无条件（原先"文件存在才 load"会让首次选词落不了盘）
* Wed Oct 14 2026 LiuFenCN <792818521@qq.com> - 0.1.1-1
- 候选面板样式对齐 Windows（一行 9 项 + 圆角胶囊 + 主题令牌 conf）
- 托盘自绘设置窗：写共享 conf，引擎与面板改配置不重启即生效
- 状态图标按 SNI 规格全量声明，重启后不再隐形
- 解码器：单字读音必须与字数对齐，修「整句分词被当成一个候选」

* Tue Oct 13 2026 LiuFenCN <792818521@qq.com> - 0.1.0-1
- 首个 RPM：dada-ibus + dada-panel + 词库 + 组件描述 + KWin 桌面集成
- %post 预登记 kwinrc 与 IBus preload-engines，装完即出现在切换列表
