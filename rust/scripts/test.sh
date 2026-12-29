#!/bin/bash
set -euo pipefail
RUST="$(cd "$(dirname "$0")/.." && pwd -P)"
export MACOSX_DEPLOYMENT_TARGET=14.0
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$RUST/../dist/rust/target}"
for option in "$@"; do
    case "$option" in
        --offline|--locked) ;;
        --help|-h) printf '%s\n' '用法  rust/scripts/test.sh [--offline] [--locked]'; exit 0 ;;
        *) printf '不支持测试参数 %s\n' "$option" >&2; exit 2 ;;
    esac
done
# All tests supply isolated data and fake providers. Do not pass override settings to tests.
unset AGENT_QUOTA_CONFIG AGENT_QUOTA_COLLECTOR AGENT_QUOTA_OPENCODE_DB AQB_TEST_PRIVATE_FIXTURE
(
    # Emulate the old /bin/zsh invocation with an inert worker, never the real executable.
    fixture="$(mktemp -d "${TMPDIR:-/tmp}/aqb-shim.XXXXXX")"
    trap 'rm -rf -- "$fixture"' EXIT
    mkdir -p "$fixture/Resources" "$fixture/MacOS"
    cp "$RUST/Resources/checkin-background.sh" "$fixture/Resources/"
    cat > "$fixture/MacOS/AgentQuotaBar" <<'SH'
#!/bin/sh
set -eu
[ "$#" = 1 ] && [ "$1" = --checkin-background ] && [ "$$" = "$expected_pid" ] || exit 1
printf '%s\n' ok
SH
    chmod 700 "$fixture/MacOS/AgentQuotaBar"
    result="$(/bin/zsh -f -c 'export expected_pid=$$; exec /bin/zsh -f "$1" ignored' shim "$fixture/Resources/checkin-background.sh")"
    [ "$result" = ok ] || exit 1
)
if grep -Eq '^\[workspace\]' "$RUST/Cargo.toml"; then
    cargo test --manifest-path "$RUST/Cargo.toml" --workspace --offline --locked
else
    for manifest in "$RUST"/*/Cargo.toml "$RUST/Cargo.toml"; do
        cargo test --manifest-path "$manifest" --offline --locked
    done
fi
