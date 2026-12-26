#!/usr/bin/env bash
# 开发环境切换：内网直连 / 外网域名映射
#
# 用法（必须 source，变量才能留在当前 shell）：
#   source scripts/dev-env.sh intranet   # 读取 deploy/dev/env.intranet
#   source scripts/dev-env.sh wan        # 读取 deploy/dev/env.wan
#   source scripts/dev-env.sh status     # 查看当前生效的 DB / Redis 地址（密码脱敏）
#
# 首次使用：
#   cp deploy/dev/env.intranet.example deploy/dev/env.intranet   # 或 env.wan.example
#   vi deploy/dev/env.intranet
#
# 说明：eim 服务不自动读取 .env；本脚本只是把文件里的 export 注入当前 shell。
#       每个需要启动服务的终端都要 source 一次（或写进 ~/.zshrc 按需调用）。

_dev_script="${BASH_SOURCE[0]:-${(%):-%x}}"
_dev_root="$(cd "$(dirname "$_dev_script")/.." && pwd)"

_dev_mask() {
  # postgres://user:pass@host → postgres://user:***@host；redis 同理
  printf '%s' "$1" | sed -E 's#(://[^:/@]*):[^@]*@#\1:***@#'
}

_dev_usage() {
  echo "用法：source scripts/dev-env.sh <intranet|wan|status>" >&2
}

case "${1:-}" in
  intranet|wan)
    _dev_file="${_dev_root}/deploy/dev/env.${1}"
    if [ ! -f "$_dev_file" ]; then
      echo "缺少 $_dev_file" >&2
      echo "请先执行：cp ${_dev_file}.example ${_dev_file}，并填入地址与密码" >&2
      unset _dev_script _dev_root _dev_file
      return 1 2>/dev/null || exit 1
    fi
    # set -a：文件里所有变量自动 export
    set -a
    # shellcheck disable=SC1090
    . "$_dev_file"
    set +a
    echo "已加载 ${1} 环境："
    echo "  EIM_DATABASE_URL=$(_dev_mask "${EIM_DATABASE_URL:-}")"
    echo "  EIM_REDIS_URL=$(_dev_mask "${EIM_REDIS_URL:-}")"
    ;;
  status)
    echo "当前环境变量："
    echo "  EIM_DATABASE_URL=$(_dev_mask "${EIM_DATABASE_URL:-<未设置>}")"
    echo "  EIM_REDIS_URL=$(_dev_mask "${EIM_REDIS_URL:-<未设置>}")"
    ;;
  *)
    _dev_usage
    unset _dev_script _dev_root
    return 1 2>/dev/null || exit 1
    ;;
esac

unset _dev_script _dev_root _dev_file
