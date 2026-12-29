#!/bin/bash
# Preserve the original build-and-install entry point. Installation, backup
# and all candidate checks live in the Rust release installer.
set -euo pipefail
root="$(cd "$(dirname "$(/bin/realpath "$0")")/.." && pwd -P)"
if [ "$#" = 0 ]; then
    "$root/rust/scripts/build_app.sh"
    set -- --install --quit --launch
elif [ "$1" = --from-dist ]; then
    shift
    set -- --install --quit --launch "$@"
elif [ "$1" = --legacy ]; then
    echo '无效参数，请使用 --help 查看支持的选项。' >&2
    exit 2
elif [ "$1" = --help ] || [ "$1" = -h ]; then
    echo '无参数时构建并安装 Rust 正式包。--from-dist 直接安装已有 Rust 包。两者都会先备份、请求退出再启动。'
fi
exec "$root/rust/scripts/install.sh" "$@"
