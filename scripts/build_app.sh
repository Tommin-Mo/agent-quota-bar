#!/bin/bash
set -euo pipefail
root="$(cd "$(dirname "$(/bin/realpath "$0")")/.." && pwd -P)"
case "${1:-}" in
    --legacy) shift; exec "$root/scripts/build_legacy.sh" "$@" ;;
    --help|-h) echo '默认构建 Rust 正式包。仅对照旧版时使用 --legacy。' ;;
esac
exec "$root/rust/scripts/build_app.sh" "$@"
