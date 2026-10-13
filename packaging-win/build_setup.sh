#!/usr/bin/env bash
# 哒哒输入法 Windows 安装包一键构建：cargo 构建 → 暂存区 → makensis。
# 用法： ./packaging-win/build_setup.sh   （产物 publish/DadaSetup.exe）
set -euo pipefail
cd "$(dirname "$0")/.."

echo "[1/5] cargo 构建 dada_tsf / dada_engine ..."
cargo build --release -p dada-tsf
cargo build --release -p ime-core --bin dada_engine
echo "[2/5] cargo 构建 ime_settings ..."
( cd ime-settings && cargo build --release )

echo "[3/5] dictgen 生成词库 ..."
STAGING="$PWD/packaging-win/staging"
rm -rf "$STAGING"
mkdir -p "$STAGING/data/decoder"
cargo run --release -p dictgen -- --out "$STAGING/data/decoder"

echo "[4/5] 组装暂存区 ..."
cp target/release/dada_tsf.dll target/release/dada_engine.exe "$STAGING/"
cp ime-settings/target/release/ime-settings.exe "$STAGING/ime_settings.exe"
cp assets/dada_zh.ico assets/dada_zh_dark.ico assets/dada_zh_light.ico \
   assets/dada_en.ico assets/dada_en_dark.ico assets/dada_en_light.ico \
   assets/dada_ime.ico "$STAGING/"
cp key_tick.wav "$STAGING/data/"
cp LICENSE "$STAGING/LICENSE.txt"
cp licenses/THIRD_PARTY.txt "$STAGING/"
cp /cygdrive/c/Windows/System32/vcruntime140.dll \
   /cygdrive/c/Windows/System32/vcruntime140_1.dll "$STAGING/"

# 自定义短语出厂模板（升级时安装器不会覆盖用户已有的）
cat > "$STAGING/data/decoder/custom_phrases.dict.yaml" <<'EOF'
# 自定义短语：编码 -> 短语（每行一条，Tab 分隔；升级安装不会覆盖本文件）
EOF

echo "[5/5] makensis ..."
STAMP=$(date +%Y%m%d%H%M)
mkdir -p publish
# Git Bash 会把 /D... 参数误当 POSIX 路径转换，禁掉
MSYS2_ARG_CONV_EXCL='*' MSYS_NO_PATHCONV=1 \
"/cygdrive/c/Program Files (x86)/NSIS/makensis.exe" \
  /DSRCDIR='F:\work\vswin\dadashurufa\packaging-win\staging' \
  /DBUILD_STAMP=$STAMP \
  /DOUTFILE='F:\work\vswin\dadashurufa\publish\DadaSetup.exe' \
  packaging-win/dadashurufa.nsi

ls -la publish/DadaSetup.exe
