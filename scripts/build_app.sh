#!/bin/bash
set -euo pipefail

# ── 版本号唯一来源 ───────────────────────────────────────────────
# Info.plist 的 CFBundleShortVersionString / CFBundleVersion 由这两个变量生成。
VERSION="1.0.0"
BUILD="70"

BUNDLE_ID="com.tommin.agentquotabar"

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DIST="$ROOT/dist"
APP="$DIST/AgentQuotaBar.app"
# Keep build output out of Spotlight/Launchpad so the installed app does not
# appear as a second copy in Finder search results.
mkdir -p "$DIST"
touch "$DIST/.metadata_never_index"
RES_SRC="$ROOT/Resources"

fail() {
  echo "error: $*" >&2
  exit 1
}

echo "==> swift build -c release"
swift build -c release --package-path "$ROOT"

BIN="$ROOT/.build/release/AgentQuotaBar"
HELPER="$ROOT/.build/release/ChromeSafeStorage"
WIDGET_BIN="$DIST/.widget/AgentQuotaWidget"
[ -x "$BIN" ] || fail "release binary not found: $BIN"
[ -x "$HELPER" ] || fail "keychain helper not found: $HELPER"

# 先装到同卷临时目录，全部校验通过后再替换 dist，避免留下半成品。
STAGE_ROOT="$DIST/.staging.$$"
STAGE="$STAGE_ROOT/AgentQuotaBar.app"
cleanup() { rm -rf "$STAGE_ROOT"; }
trap cleanup EXIT

echo "==> build WidgetKit extension"
SDK="$(xcrun --show-sdk-path)"
mkdir -p "$(dirname "$WIDGET_BIN")"
swiftc -parse-as-library "$ROOT/Sources/AgentQuotaWidget/AgentQuotaWidget.swift" \
  -o "$WIDGET_BIN" -target arm64-apple-macos14.0 -sdk "$SDK" \
  -framework WidgetKit -framework SwiftUI -framework Foundation

echo "==> assemble ${APP#"$ROOT"/} (version $VERSION, build $BUILD)"
rm -rf "$STAGE_ROOT"
mkdir -p "$STAGE/Contents/MacOS" "$STAGE/Contents/Resources"

cp "$BIN" "$STAGE/Contents/MacOS/AgentQuotaBar"
chmod +x "$STAGE/Contents/MacOS/AgentQuotaBar"
cp "$HELPER" "$STAGE/Contents/Resources/ChromeSafeStorage"
chmod +x "$STAGE/Contents/Resources/ChromeSafeStorage"

# WidgetKit extension：手写 .appex，和主 App 同版本/同签名。
WIDGET="$STAGE/Contents/PlugIns/AgentQuotaWidget.appex"
mkdir -p "$WIDGET/Contents/MacOS"
cp "$WIDGET_BIN" "$WIDGET/Contents/MacOS/AgentQuotaWidget"
chmod +x "$WIDGET/Contents/MacOS/AgentQuotaWidget"
cat > "$WIDGET/Contents/Info.plist" <<WPLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key>
    <string>AgentQuotaWidget</string>
    <key>CFBundleIdentifier</key>
    <string>com.tommin.agentquotabar.widget</string>
    <key>CFBundleName</key>
    <string>AgentQuotaWidget</string>
    <key>CFBundleDisplayName</key>
    <string>Agent 额度</string>
    <key>CFBundlePackageType</key>
    <string>XPC!</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleSupportedPlatforms</key>
    <array>
        <string>MacOSX</string>
    </array>
    <key>DTPlatformName</key>
    <string>macosx</string>
    <key>DTPlatformVersion</key>
    <string>14.0</string>
    <key>DTSDKName</key>
    <string>macosx14.0</string>
    <key>DTXcode</key>
    <string>1500</string>
    <key>DTXcodeBuild</key>
    <string>15A240d</string>
    <key>CFBundleShortVersionString</key>
    <string>$VERSION</string>
    <key>CFBundleVersion</key>
    <string>$BUILD</string>
    <key>LSMinimumSystemVersion</key>
    <string>14.0</string>
    <key>NSExtension</key>
    <dict>
        <key>NSExtensionPointIdentifier</key>
        <string>com.apple.widgetkit-extension</string>
        <key>NSExtensionAttributes</key>
        <dict>
            <key>NSExtensionPointVersion</key>
            <string>3.0</string>
        </dict>
    </dict>
</dict>
</plist>
WPLIST

# collector 运行时用 __dirname 找 workbuddy-key，必须整个目录进 Resources
cp "$ROOT/collector/collector.js" "$ROOT/collector/trae-crypto.js" "$ROOT/collector/local-agents.js" "$STAGE/Contents/Resources/"
[ -d "$ROOT/collector/workbuddy-key" ] || fail "missing collector/workbuddy-key (WorkBuddy key helper)"
cp -R "$ROOT/collector/workbuddy-key" "$STAGE/Contents/Resources/workbuddy-key"
for file in main.js package.json; do
  [ -f "$STAGE/Contents/Resources/workbuddy-key/$file" ] \
    || fail "workbuddy-key/$file missing from bundled Resources"
done

cp "$RES_SRC/checkin-background.sh" "$STAGE/Contents/Resources/"
chmod +x "$STAGE/Contents/Resources/checkin-background.sh"
cp "$RES_SRC/AppIcon.icns" "$STAGE/Contents/Resources/"

for id in codex opencode deepseek trae workbuddy doubao; do
  [ -s "$RES_SRC/TheSVG/$id.svg" ] || fail "missing theSVG mark for $id"
done
cp -R "$RES_SRC/TheSVG" "$STAGE/Contents/Resources/TheSVG"

cat > "$STAGE/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key>
    <string>AgentQuotaBar</string>
    <key>CFBundleIdentifier</key>
    <string>$BUNDLE_ID</string>
    <key>CFBundleName</key>
    <string>AgentQuotaBar</string>
    <key>CFBundleDisplayName</key>
    <string>Agent 额度</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundleShortVersionString</key>
    <string>$VERSION</string>
    <key>CFBundleVersion</key>
    <string>$BUILD</string>
    <key>LSMinimumSystemVersion</key>
    <string>14.0</string>
    <!-- Prefer returning idle pages in the long-lived menu bar process. -->
    <key>LSEnvironment</key>
    <dict>
        <key>MallocSpaceEfficient</key>
        <string>1</string>
    </dict>
    <key>LSUIElement</key>
    <true/>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
PLIST

echo "==> plutil -lint"
plutil -lint "$STAGE/Contents/Info.plist" >/dev/null \
  || fail "Info.plist failed plutil lint"

# 只有 App 主可执行文件是 Mach-O，Resources 里是 JS/脚本/图片，不需要 --deep。
# 签名失败必须让构建失败，不能 `|| true` 吞掉。
echo "==> codesign (ad-hoc)"
codesign --force --sign - "$STAGE/Contents/Resources/ChromeSafeStorage"
codesign --force --sign - --entitlements "$RES_SRC/AgentQuotaWidget.entitlements" "$STAGE/Contents/PlugIns/AgentQuotaWidget.appex"
codesign --force --sign - "$STAGE"
codesign --verify --strict --verbose=2 "$STAGE" \
  || fail "codesign verification failed after signing"

rm -rf "$APP"
mv "$STAGE" "$APP"

# 移动后再校验一次，确认最终产物和签名的完全一致
codesign --verify --strict "$APP" >/dev/null 2>&1 \
  || fail "installed bundle failed signature verification: $APP"
[ -f "$APP/Contents/Resources/workbuddy-key/main.js" ] \
  || fail "workbuddy-key missing from final bundle: $APP"

echo "==> done: $APP"
