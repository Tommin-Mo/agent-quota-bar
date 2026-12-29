#!/bin/zsh -f
set -euo pipefail
cd "$(dirname "$(/bin/realpath "$0")")/.."
for arg in "$@"; do
  case "$arg" in
    --offline|--locked) ;;
    --help|-h) echo '用法  scripts/test.sh [--offline] [--locked]'; exit 0 ;;
    *) echo '测试参数无效' >&2; exit 2 ;;
  esac
done
scratch="$(mktemp -d "${TMPDIR:-/tmp}/aqb-tests.XXXXXX")"
trap 'rm -rf "$scratch"' EXIT
unset AGENT_QUOTA_COLLECTOR AGENT_QUOTA_OPENCODE_DB AQB_TEST_PRIVATE_FIXTURE
export AGENT_QUOTA_CONFIG="$scratch/regression-config.json"
./rust/scripts/test.sh --offline --locked
# Companion tests always exercise a fresh signed launcher with synthetic data.
# Keep the test bundle separate from installed and published artifacts.
export AQB_OUTPUT_DIR="$scratch/cli"
./rust/scripts/build_app.sh --offline --locked --without-widget
xcrun swiftc -parse-as-library -application-extension -D AQB_WIDGET_TEST \
  -target "$(uname -m)-apple-macos14.0" -module-cache-path "${CARGO_TARGET_DIR:-$scratch}/widget-modules" \
  Sources/AgentQuotaWidget/AgentQuotaWidget.swift tests/widget.swift -o "$scratch/test-widget"
"$scratch/test-widget"
node --check collector/collector.js
/bin/bash -n scripts/quota
node --check scripts/quota-entry.js
node --check scripts/quota-server.js
node --check scripts/agent-quota.swiftbar.js
node --test tests/*.test.js
echo "all checks passed"
