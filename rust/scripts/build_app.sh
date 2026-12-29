#!/bin/bash
# Build with the current Mac's architecture. No installation or launches.
set -euo pipefail
umask 022
fail() { printf '构建失败，%s\n' "$*" >&2; exit 1; }
usage() {
    printf '%s\n' '用法  rust/scripts/build_app.sh [--qa] [--with-widget | --without-widget] [--offline] [--locked]'
}
RUST="$(cd "$(dirname "$0")/.." && pwd -P)"
ROOT="$(cd "$RUST/.." && pwd -P)"
qa=0
widget=default
for option in "$@"; do
    case "$option" in
        --qa) qa=1 ;;
        --with-widget) widget=yes ;;
        --without-widget) widget=no ;;
        --offline|--locked) ;; # Always enabled.
        --help|-h) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done
if [ "$qa" = 1 ]; then
    [ "$widget" != yes ] || fail 'QA 包禁止包含访问正式数据的 Widget'
    widget=no
    identifier=com.tommin.agentquotabar.rustqa
    output="${AQB_OUTPUT_DIR:-$ROOT/dist/rust/qa}"
else
    identifier=com.tommin.agentquotabar
    output="${AQB_OUTPUT_DIR:-$ROOT/dist/rust}"
fi
export MACOSX_DEPLOYMENT_TARGET=14.0
check_dir() {
    case "$1" in
        /|/Applications|/Applications/*|*/Applications|*.app|*.app/*) fail '输出路径不能是安装目录' ;;
    esac
    if [[ "$1" -ef /Applications || "$1" -ef "$HOME/Applications" ]]; then
        fail '输出路径不能是安装目录'
    fi
}
build_dir() {
    local dir
    check_dir "$1"
    mkdir -p "$1"
    dir="$(cd "$1" && pwd -P)"
    check_dir "$dir"
    printf '%s\n' "$dir"
}
output="$(build_dir "$output")"
target="$(build_dir "${CARGO_TARGET_DIR:-$ROOT/dist/rust/target}")"
app="$output/AgentQuotaBar.app"
get_plist() { /usr/bin/plutil -extract "$2" raw -o - "$1"; }
previous=''
if [ -e "$app" ] || [ -L "$app" ]; then
    [ ! -L "$app" ] && [ -d "$app" ] && [ "$(get_plist "$app/Contents/Info.plist" CFBundleIdentifier)" = "$identifier" ] &&
    [ "$(get_plist "$app/Contents/Info.plist" AQBRuntime)" = rust ] || fail '输出目录中存在其他应用，请选择独立的 AQB_OUTPUT_DIR'
    previous="$(/usr/bin/stat -f '%d:%i' "$app")"
fi
if [ -z "${AQB_OUTPUT_DIR:-}" ]; then touch "$output/.metadata_never_index"; fi
# Cargo may select a target triple via .cargo/config.toml. Never infer the
# executable from a stale release/ directory left by an earlier build.
artifact="$(cargo build --manifest-path "$RUST/Cargo.toml" --target-dir "$target" \
    --release --bin AgentQuotaBar --offline --locked --message-format=json-render-diagnostics |
    /usr/bin/awk '/"reason":"compiler-artifact"/ && /"executable":"/ { print; n++ } END { if (n != 1) exit 1 }')" ||
    fail '未取得本次构建的唯一可执行文件'
[ "$(get_plist - manifest_path <<< "$artifact")" = "$RUST/Cargo.toml" ] &&
    [ "$(get_plist - target.name <<< "$artifact")" = AgentQuotaBar ] || fail '构建产物与本项目不符'
binary="$(get_plist - executable <<< "$artifact")"
[[ "$binary" = "$target"/*/AgentQuotaBar && -f "$binary" && -x "$binary" && ! -L "$binary" ]] ||
    fail '没有生成有效的 Rust 主程序'
arch="$(/usr/bin/lipo -archs "$binary")"
case "$arch" in arm64|x86_64) ;; *) fail '需要单一的 macOS 本机架构' ;; esac
[ "$arch" = "$(uname -m)" ] || fail '请使用本机架构构建'

temp="$(mktemp -d "$output/.build.XXXXXX")"
stage="$temp/AgentQuotaBar.app"
done_build=0
publishing=0
cleanup() {
    if [ "$publishing" = 1 ] && [ "$done_build" = 0 ] && [ ! -d "$stage" ] && [ -d "$app" ]; then
        mv "$app" "$stage" || { printf '请保留构建目录 %s\n' "$temp" >&2; return; }
    fi
    if [ "$done_build" = 0 ] && [ -d "$temp/previous" ]; then
        if [ -e "$app" ] || [ -L "$app" ]; then printf '原包保存在 %s/previous\n' "$temp" >&2; return; fi
        mv "$temp/previous" "$app" || { printf '原包保存在 %s/previous\n' "$temp" >&2; return; }
    fi
    rm -rf -- "$temp"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
mkdir -p "$stage/Contents/MacOS" "$stage/Contents/Resources"
install -m 755 "$binary" "$stage/Contents/MacOS/AgentQuotaBar"
# All seven SVGs are embedded via include_str!. Include the original copyright notice once.
install -m 644 "$ROOT/Resources/AppIcon.icns" "$stage/Contents/Resources/AppIcon.icns"
install -m 644 "$ROOT/Resources/TheSVG/NOTICE.txt" "$stage/Contents/Resources/TheSVG-NOTICE.txt"
plist="$stage/Contents/Info.plist"
install -m 644 "$RUST/Resources/Info.plist" "$plist"
if [ "$qa" = 1 ]; then
    /usr/bin/plutil -replace CFBundleIdentifier -string "$identifier" "$plist"
    /usr/bin/plutil -replace CFBundleDisplayName -string 'Agent 额度 QA' "$plist"
    /usr/bin/plutil -replace AQBBuildFlavor -string qa "$plist"
else
    # Existing Swift LaunchAgents still point to this name until their first
    # successful migration. It execs the same Rust worker, with no scheduler.
    install -m 755 "$RUST/Resources/checkin-background.sh" "$stage/Contents/Resources/checkin-background.sh"
    # Keep the installed client adapters isolated, never bundle system credentials or
    # arbitrary extra files from the collector directory.
    client="$stage/Contents/Resources/ClientCompatibility"
    mkdir -p "$client/workbuddy-key"
    for file in collector.js trae-crypto.js workbuddy-key/main.js workbuddy-key/package.json; do
        src="$ROOT/collector/$file"
        [ -s "$src" ] && [ -f "$src" ] && [ ! -L "$src" ] || fail '缺少原版客户端适配文件'
        install -m 644 "$src" "$client/$file"
        cmp -s "$src" "$client/$file" || fail '客户端适配文件复制不完整'
    done
fi
/usr/bin/plutil -lint "$plist" >/dev/null
version="$(get_plist "$plist" CFBundleShortVersionString)"
build="$(get_plist "$plist" CFBundleVersion)"
if [ "$widget" != no ]; then
    ext="$stage/Contents/PlugIns/AgentQuotaWidget.appex"
    mkdir -p "$ext/Contents/MacOS" "$ext/Contents/Resources"
    install -m 644 "$ROOT/Resources/AppIcon.png" "$ext/Contents/Resources/AppIcon.png"
    info="$ext/Contents/Info.plist"
    install -m 644 "$RUST/Resources/Widget-Info.plist" "$info"
    /usr/bin/plutil -insert CFBundleShortVersionString -string "$version" "$info"
    /usr/bin/plutil -insert CFBundleVersion -string "$build" "$info"
    /usr/bin/plutil -insert DTSDKName -string "macosx$(xcrun --sdk macosx --show-sdk-version)" "$info"
    /usr/bin/plutil -lint "$info" >/dev/null
    xcrun --sdk macosx swiftc -parse-as-library -O -application-extension \
        "$ROOT/Sources/AgentQuotaWidget/AgentQuotaWidget.swift" \
        -target "$arch-apple-macos14.0" -sdk "$(xcrun --sdk macosx --show-sdk-path)" \
        -module-cache-path "$target/widget-modules" \
        -framework WidgetKit -framework SwiftUI -framework Foundation \
        -o "$ext/Contents/MacOS/AgentQuotaWidget"
    /usr/bin/codesign --force --sign - --timestamp=none --entitlements "$ROOT/Resources/AgentQuotaWidget.entitlements" "$ext"
fi
/usr/bin/codesign --force --sign - --timestamp=none "$stage"
/usr/bin/codesign --verify --deep --strict "$stage"
if [ "$qa" = 1 ]; then
    [ ! -e "$stage/Contents/Resources/ClientCompatibility" ] || fail 'QA 包不能包含客户端适配器'
else
    AQB_OUTPUT_DIR="$temp" "$RUST/scripts/install.sh" --verify-only
fi
if [ -n "$previous" ]; then
    [ "$(/usr/bin/stat -f '%d:%i' "$app")" = "$previous" ] && [ ! -L "$app" ] || fail '构建期间输出包已改变，未覆盖'
    mv "$app" "$temp/previous"
fi
[ ! -e "$app" ] && [ ! -L "$app" ] || fail '输出目录在构建期间发生变化，未覆盖'
publishing=1
mv "$stage" "$app"
/usr/bin/codesign --verify --deep --strict "$app"
done_build=1
printf '已构建 %s（%s build %s，%s）\n' "$app" "$version" "$build" "$arch"
