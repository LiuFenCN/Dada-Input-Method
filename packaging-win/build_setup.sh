#!/usr/bin/env bash
# 哒哒输入法 Windows 安装包一键构建：cargo 构建 → 暂存区 → makensis。
# 用法： ./packaging-win/build_setup.sh
# 产物： publish/DadaSetup-<版本号>-<构建时间戳>.exe（版本号取自 dada-tsf/src/tsf.rs 的 DLL_VERSION）
set -euo pipefail
cd "$(dirname "$0")/.."

echo "[1/6] cargo 构建 dada_tsf / dada_ui / dada_engine / dada_sync / dada_keyviz ..."
cargo build --release -p dada-tsf
cargo build --release -p ime-core --bin dada_ui
cargo build --release --bin dada_engine --features daa
cargo build --release --bin dada_sync --features daa
( cd keyviz-rust && cargo build --release )
echo "[2/6] cargo 构建 ime_settings ..."
( cd ime-settings && cargo build --release )

echo "[3/6] dictgen 生成词库 ..."
STAGING="$PWD/packaging-win/staging"
rm -rf "$STAGING"
mkdir -p "$STAGING/data/decoder"
cargo run --release -p dictgen -- --out "$STAGING/data/decoder"

echo "[4/6] 组装暂存区 ..."
cp target/release/dada_tsf.dll target/release/dada_engine.exe target/release/dada_sync.exe \
   target/release/dada_ui.exe "$STAGING/"
cp keyviz-rust/target/release/dada_keyviz.exe "$STAGING/"
cp ime-settings/target/release/ime-settings.exe "$STAGING/ime_settings.exe"
cp assets/dada_zh.ico assets/dada_zh_dark.ico assets/dada_zh_light.ico \
   assets/dada_en.ico assets/dada_en_dark.ico assets/dada_en_light.ico \
   assets/dada_ime.ico "$STAGING/"
cp key_tick.wav "$STAGING/data/"
cp LICENSE "$STAGING/LICENSE.txt"
cp licenses/THIRD_PARTY.txt "$STAGING/"
cp /cygdrive/c/Windows/System32/vcruntime140.dll \
   /cygdrive/c/Windows/System32/vcruntime140_1.dll "$STAGING/"

# 五笔 / 英文自建 / 网络流行语 / 扩展自定义（真源在安卓 assets decoder 目录；
# stroke.dict.yaml 笔画仅安卓键盘，PC 不随包）。
DECODER_SRC="dadaime/dadaime-sdk/src/main/assets/decoder"
cp "$DECODER_SRC/wubi86.dict.yaml" "$DECODER_SRC/en_builtin.dict.yaml" \
   "$DECODER_SRC/net.dict.yaml" "$DECODER_SRC/slang.dict.yaml" "$DECODER_SRC/custom_core_extra.dict.yaml" \
   "$STAGING/data/decoder/"
[ -f "$DECODER_SRC/dict_version.txt" ] && cp "$DECODER_SRC/dict_version.txt" "$STAGING/data/decoder/"
# 8 套辅助码表（14 键双拼 / 形码过滤用）
[ -f "$DECODER_SRC/aux_code.dict" ] && cp "$DECODER_SRC/aux_code.dict" "$STAGING/data/decoder/"

# 手写 int8 模型（同安卓一套 MBV2-int8 + charset）；fp32 权重 / 训练转换件不随包。
mkdir -p "$STAGING/models/handwritten-ncnn"
cp models/hw_mbv2_int8.json models/hw_mbv2_int8.bin "$STAGING/models/"
cp models/handwritten-ncnn/charset.json "$STAGING/models/handwritten-ncnn/"
# 整句语言模型（P1 重排用；NSIS 安装脚本已列出这两个文件）
mkdir -p "$STAGING/models/lm"
cp models/lm/sentence-model.safetensors models/lm/NOTICE.chinese-ime-lm.txt "$STAGING/models/lm/"

# 自定义短语出厂模板（升级时安装器不会覆盖用户已有的）
cat > "$STAGING/data/decoder/custom_phrases.dict.yaml" <<'EOF'
# 自定义短语：编码 -> 短语（每行一条，Tab 分隔；升级安装不会覆盖本文件）
EOF

# 【v385】安装资源清单 + 安装版本标记：引擎启动时按 data/manifest.txt 做 md5 校验，
# 把 data/install_version.txt 写进日志。custom_phrases.dict.yaml 属于用户可编辑文件
# （升级不覆盖），不进清单，否则用户一改就报 mismatch。
echo "[5/6] 生成资源清单 manifest + 版本标记 ..."
STAMP=$(date +%Y%m%d%H%M)
(
  cd "$STAGING"
  find data/decoder models -type f ! -name 'custom_phrases.dict.yaml' | LC_ALL=C sort | while read -r f; do
    printf '%s  %s\n' "$(md5sum "$f" | awk '{print $1}')" "$f"
  done > data/manifest.txt
  printf '%s\n' "$STAMP" > data/install_version.txt
)

echo "[6/6] makensis ..."
mkdir -p publish
# 包体名带版本号 + 构建时间戳：一眼能看出是不是新构建（如 DadaSetup-v408-202612280415.exe）
APP_VER=$(grep 'pub const DLL_VERSION' dada-tsf/src/tsf.rs | grep -oE '"v[0-9]+' | head -n 1 | tr -d '"')
[ -n "$APP_VER" ] || APP_VER="v0"
OUT_NAME="DadaSetup-${APP_VER}-${STAMP}.exe"
# Git Bash 会把 /D... 参数误当 POSIX 路径转换，禁掉
MSYS2_ARG_CONV_EXCL='*' MSYS_NO_PATHCONV=1 \
"/cygdrive/c/Program Files (x86)/NSIS/makensis.exe" \
  /DSRCDIR='F:\work\vswin\dadashurufa\packaging-win\staging' \
  /DBUILD_STAMP=$STAMP \
  /DOUTFILE="F:\work\vswin\dadashurufa\publish\\${OUT_NAME}" \
  packaging-win/dadashurufa.nsi

ls -la "publish/${OUT_NAME}"
