#!/bin/zsh -f
set -euo pipefail
cd "$(dirname "$(/bin/realpath "$0")")/.."
legacy=0
for arg in "$@"; do
  case "$arg" in
    --legacy) legacy=1 ;;
    --offline|--locked) ;;
    --help|-h) echo '用法  scripts/test.sh [--legacy] [--offline] [--locked]'; exit 0 ;;
    *) echo '测试参数无效' >&2; exit 2 ;;
  esac
done
scratch="$(mktemp -d "${TMPDIR:-/tmp}/aqb-tests.XXXXXX")"
trap 'rm -rf "$scratch"' EXIT
unset AGENT_QUOTA_COLLECTOR AGENT_QUOTA_OPENCODE_DB AQB_TEST_PRIVATE_FIXTURE
export AGENT_QUOTA_CONFIG="$scratch/regression-config.json"
if ((legacy)); then
  swift build -c release --scratch-path "${AQB_SWIFT_SCRATCH:-$scratch/swift-build}"
else
  ./rust/scripts/test.sh --offline --locked
fi
# Companion tests always exercise a fresh signed launcher with synthetic data.
# Keep the test bundle separate from installed and published artifacts.
export AQB_OUTPUT_DIR="$scratch/cli"
./rust/scripts/build_app.sh --offline --locked --without-widget
node --check collector/collector.js
/bin/bash -n scripts/quota
node --check scripts/quota-entry.js
node --check scripts/quota-server.js
node --check scripts/agent-quota.swiftbar.js
node --test tests/*.test.js
if ((!legacy)); then echo 'all checks passed'; exit 0; fi
sources=(Sources/AgentQuotaBar/*.swift)
bundle="$scratch/Regression.app/Contents"
mkdir -p "$bundle/MacOS"
cat >"$bundle/Info.plist" <<'PLIST'
<?xml version="1.0"?><plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>local.agentquota.regression</string>
<key>CFBundleExecutable</key><string>regression</string>
<key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>
PLIST
swiftc -o "$bundle/MacOS/regression" ${sources:#*/main.swift} tests/regression/main.swift
codesign --force --sign - "$scratch/Regression.app"
cat >"$scratch/offline.sb" <<PROFILE
(version 1)
(allow default)
(deny network-outbound)
(deny file-write* (subpath "$HOME"))
(deny file-read* (subpath "$HOME/.config/agent-quota") (subpath "$HOME/.codex") (subpath "$HOME/Library/Keychains") (subpath "$HOME/Library/Application Support/WorkBuddy") (subpath "$HOME/Library/Application Support/Google/Chrome"))
(deny process-exec (literal "/bin/launchctl") (literal "/usr/bin/security") (literal "/usr/bin/curl"))
PROFILE
CFFIXED_USER_HOME="$scratch" /usr/bin/sandbox-exec -f "$scratch/offline.sb" "$bundle/MacOS/regression"
echo "all checks passed"
