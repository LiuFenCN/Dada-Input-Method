#!/usr/bin/env bash
# 哒哒输入法（Linux / IBus）开发安装脚本
#
# 只做开发环境安装（不走系统打包）—— 把引擎、词库、desktop 入口装到用户目录，
# 无需 root。生产分发应该另做 RPM/deb（会装到 /usr 并注册系统级组件）。
#
# 用法：./install_dev.sh [安装前缀]
#   前缀默认 ~/dadashurufa-install
#
# ⚠️ 必须先在源码树里 `cargo build --release --bin dada-ibus`。
set -euo pipefail

PREFIX="${1:-$HOME/dadashurufa-install}"
SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

BIN_SRC="$SRC/target/release/dada-ibus"
DICT_SRC="$SRC/yuyanime/yuyansdk/src/main/assets/decoder"

if [ ! -x "$BIN_SRC" ]; then
  echo "错误：找不到 $BIN_SRC" >&2
  echo "请先执行：cargo build --release --bin dada-ibus" >&2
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

cat <<EOF

== 完成 ==
  引擎   : $PREFIX/bin/dada-ibus
  词库   : $PREFIX/decoder
  入口   : $PREFIX/applications/dadashurufa-ibus.desktop
  许可   : $PREFIX/LICENSE.txt, $PREFIX/THIRD_PARTY.txt

== 启动（图形会话里）==
  # 1) 先确保 IBus daemon 在跑
  ibus-daemon --daemonize --xim

  # 2) 装desktop 入口并重启 daemon（否则读不到新引擎）
  cp "$PREFIX/applications/dadashurufa-ibus.desktop" \
     ~/.local/share/applications/
  ibus restart

  # 3) 直接跑引擎（看实时日志）
  DADA_DICT_DIR="$PREFIX/decoder" "$PREFIX/bin/dada-ibus"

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