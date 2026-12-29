#!/bin/bash
set -euo pipefail
root="$(cd "$(dirname "$(/bin/realpath "$0")")/.." && pwd -P)"
exec "$root/rust/scripts/build_app.sh" "$@"
