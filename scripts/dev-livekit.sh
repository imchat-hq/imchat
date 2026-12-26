#!/usr/bin/env bash
# 启动 LiveKit 开发 SFU（单节点，devkey/devsecret）
#
# 端口：
#   7880 信令（HTTP/WS）
#   7881 WebRTC over TCP 兜底
#   7882 媒体 UDP（单端口模式）
#
# meet-service 默认配置（config/meet.example.toml）使用：
#   [livekit] url = "ws://127.0.0.1:7880"  api_key = "devkey"  api_secret = "devsecret"
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CONFIG_FILE="${ROOT_DIR}/deploy/livekit/livekit.yaml"

if ! command -v docker >/dev/null 2>&1; then
  echo "未找到 docker，请先安装 Docker Desktop 或改用 livekit-server 二进制" >&2
  exit 1
fi

docker rm -f livekit-dev >/dev/null 2>&1 || true

echo "启动 livekit-dev（信令 7880 / TCP 7881 / UDP 7882）..."
exec docker run --rm --name livekit-dev \
  -p 7880:7880 \
  -p 7881:7881 \
  -p 7882:7882/udp \
  -v "${CONFIG_FILE}:/livekit.yaml:ro" \
  livekit/livekit-server:v1.8 \
  --config /livekit.yaml
