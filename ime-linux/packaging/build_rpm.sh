#!/usr/bin/env bash
# 打源码 tar 并构建 dadashurufa RPM。在 Fedora 构建机的**仓库根目录**执行：
#   ./ime-linux/packaging/build_rpm.sh
# 产物：$HOME/rpmbuild/RPMS/x86_64/dadashurufa-*.rpm
#
# 🔴 为什么打全仓 tar：workspace 根在仓库根（ime-core 是根包，members 还包括
#    ime-win / dada-tsf 等 Windows 端成员），cargo 解析 workspace 需要全部成员的
#    manifest。装包的用户是"想用哒哒的人"，spec 里的 %build 只编 dada-ibus /
#    dada-panel 两个 bin。
#
# 🔴 首次构建需要 rpmbuild（dnf install rpm-build）与 cargo 缓存（开发机已就绪）。
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SPEC="$REPO/ime-linux/packaging/dadashurufa.spec"
VERSION="$(sed -n 's/^version = "\(.*\)".*/\1/p' "$REPO/ime-linux/Cargo.toml" | head -1)"
TOPDIR="${RPM_TOPDIR:-$HOME/rpmbuild}"

command -v rpmbuild >/dev/null || { echo "缺 rpmbuild： sudo dnf install rpm-build" >&2; exit 1; }

mkdir -p "$TOPDIR"/{SOURCES,SPECS,BUILD,RPMS,SRPMS}

echo "-- 打源码 tar（排除构建产物/杂物）"
TAR="$TOPDIR/SOURCES/dadashurufa-$VERSION.tar.gz"
tar czf "$TAR" \
  --transform "s,^,dadashurufa-$VERSION/," \
  --exclude=.git \
  --exclude=target \
  --exclude='__*' \
  --exclude='*.exe' \
  --exclude='*.rpm' \
  --exclude=index.html \
  --exclude=are \
  --exclude='*.disabled' \
  --exclude='*.log' \
  -C "$REPO" .
echo "  $TAR ($(du -h "$TAR" | cut -f1))"

echo "-- rpmbuild"
cp "$SPEC" "$TOPDIR/SPECS/"
rpmbuild -bb --define "_topdir $TOPDIR" "$TOPDIR/SPECS/dadashurufa.spec"

echo "-- 产物"
ls -lh "$TOPDIR"/RPMS/*/*.rpm
