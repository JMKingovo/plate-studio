#!/usr/bin/env bash
# 生成两个发行包（输出到仓库根目录）：
#   plate-studio-windows.zip  Windows 可执行包
#   plate-studio-skills.zip   Agent Skill 包
#
# 用法：bash scripts/package-windows.sh
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "${SKIP_TESTS:-0}" != "1" ]; then
  echo ">> cargo test"
  cargo test
fi

echo ">> cargo build --release"
cargo build --release

EXE="target/release/plate-studio.exe"
[ -f "$EXE" ] || { echo "找不到 $EXE"; exit 1; }

rm -rf dist
DIST="dist/plate-studio-windows"
mkdir -p "$DIST"
cp "$EXE" "$DIST/"
cp -r assets "$DIST/assets"
mkdir -p "$DIST/output"
touch "$DIST/output/.gitkeep"
cp README.md "$DIST/README.md"

# Windows 7/8 的 PathCch* API 兼容 shim（可选）
SHIM="packaging/api-ms-win-core-path-l1-1-0.dll"
if [ -f "$SHIM" ]; then
  cp "$SHIM" "$DIST/"
else
  echo "!! 缺少 $SHIM，跳过旧版 Windows 兼容 shim"
fi

cat > "$DIST/使用说明.txt" <<'TXT'
Plate Studio — 车牌生成

多开：再次双击运行即可打开第 2、3 个窗口，端口自动 18765、18766... 顺延
复制地址：点击顶栏蓝色网址，或「复制地址」
收藏：生成后点「最近」行尾的 +；顶部按颜色查看，右栏点击即预览
      收藏保存在 data/saved_plates.json，重启不丢、多开共享
复制车牌号：左侧按钮 / 点大号车牌 / 历史双击 / 全屏「复制」
批量指定：左侧切到「指定」，每行输入一个车牌，点「批量生成 N 张」
全屏：F11；退出：双击「双击退出」或 Esc

命令行参数：
  plate-studio.exe --port 18888   # 指定端口
  plate-studio.exe --api-only     # 纯后台服务（无窗口）

注意：assets 目录必须与本 exe 同级，否则启动时会弹窗提示，
      错误详情记录在 exe 同级的 plate-studio-error.log。
TXT

rm -f plate-studio-windows.zip
(cd dist && zip -qr ../plate-studio-windows.zip plate-studio-windows)

# Skill 包
SKILL_DIR="dist/plate-studio-skills/plate-studio"
mkdir -p "$SKILL_DIR"
cp skills/plate-studio/SKILL.md "$SKILL_DIR/SKILL.md"
rm -f plate-studio-skills.zip
(cd dist/plate-studio-skills && zip -qr ../../plate-studio-skills.zip plate-studio)

echo
ls -lh plate-studio-windows.zip plate-studio-skills.zip
echo "内容预览："
unzip -l plate-studio-windows.zip | tail -3
unzip -l plate-studio-skills.zip | tail -3
