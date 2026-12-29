#!/bin/sh
# Only run against an already running isolated RustQA instance.
set -eu
umask 077
if [ "$#" -ne 1 ]; then
    echo 'usage: release-cycle.sh <RustQA PID>' >&2
    exit 2
fi
case "$1" in
    ''|0|1|*[!0-9]*) echo 'explicit RustQA PID required' >&2; exit 2 ;;
esac
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
export MACOSX_DEPLOYMENT_TARGET=14.0
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$here/target}"
cargo test --release --locked --offline --manifest-path "$here/Cargo.toml"
cargo build --release --locked --offline --manifest-path "$here/Cargo.toml"
out=$(mktemp -d "$CARGO_TARGET_DIR/quota-cycle.XXXXXX")
echo "QA output: $out"
"$CARGO_TARGET_DIR/release/aqb-qa" "$1" cycle 12 menu 额度概览 350 2000 >"$out/quota.tsv" 2>"$out/quota.log" || {
    cat "$out/quota.log" >&2
    exit 1
}
cat "$out/quota.log"
awk -F '\t' '
$4=="baseline" {baseline=$5}
$4=="visible" {visible++}
$4=="closed" {closed++}
$4=="idle" {last_idle=$5; idle++}
NR>1 && $5+0>peak {peak=$5+0}
END {
    if (visible!=12 || closed!=12 || idle!=12 || baseline<=0 || peak<=0 || last_idle<=0) exit 1
    printf "cycles=%d footprint_MiB baseline=%.2f peak=%.2f final_idle=%.2f\n", idle, baseline/1048576, peak/1048576, last_idle/1048576
}' "$out/quota.tsv"
