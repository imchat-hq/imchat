#!/usr/bin/env bash
# 多开桌面客户端：每个 profile 使用独立的设置文件与 WebView 数据（独立登录态）
#
# 用法：
#   ./scripts/open-multi.sh                # 默认启动 alice / bob
#   ./scripts/open-multi.sh alice carol    # 指定 profile
#
# 前置：先构建客户端
#   cd clients/desktop && npm install && npx tauri build --bundles app

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP="${EIM_APP:-$ROOT/target/release/bundle/macos/企业通讯助手.app}"
SERVER="${EIM_SERVER_URL:-http://127.0.0.1:8180}"

if [[ ! -d "$APP" ]]; then
  echo "未找到应用：$APP"
  echo "请先构建：cd clients/desktop && npm install && npx tauri build --bundles app"
  exit 1
fi

BIN="$(find "$APP/Contents/MacOS" -maxdepth 1 -type f -perm -111 | head -n 1 || true)"
if [[ -z "${BIN:-}" ]]; then
  echo "应用内未找到可执行文件：$APP/Contents/MacOS"
  exit 1
fi

profiles=("$@")
if [[ ${#profiles[@]} -eq 0 ]]; then
  profiles=(alice bob)
fi

for profile in "${profiles[@]}"; do
  # EIM_SERVER_URL 仅用于首次启动预置网关；已有设置不会被覆盖
  EIM_SERVER_URL="$SERVER" "$BIN" --profile "$profile" >"/tmp/eim-$profile.log" 2>&1 &
  echo "已启动 profile=$profile pid=$! 日志=/tmp/eim-$profile.log"
  sleep 1
done

echo "网关：$SERVER"
echo "提示：不同 profile 的登录态、设置互相隔离；关闭窗口会隐藏到各自托盘。"
