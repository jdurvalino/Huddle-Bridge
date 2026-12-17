#!/usr/bin/env bash
# packaging/macos/package.sh — Build, sign, notarize, staple, and DMG SideHuddle.app
#
# Usage:
#   bash packaging/macos/package.sh [ARCH] [VERSION]
#
# Defaults:
#   ARCH    = arm64
#   VERSION = latest git tag (or "0.0.0")
#
# Signing modes:
#   Developer ID (signed + notarized): set all of
#     APPLE_CERTIFICATE_P12       base64-encoded .p12 Developer ID Application cert
#     APPLE_CERTIFICATE_PASSWORD  password that unlocks the .p12
#     APPLE_APP_PASSWORD          app-specific password from appleid.apple.com
#     APPLE_DEVELOPER_ID          e.g. "Developer ID Application: Name (TEAMID)"
#     APPLE_TEAM_ID, APPLE_ID
#   Ad-hoc (default when APPLE_CERTIFICATE_P12 is empty): the app is signed
#   with "-" and not notarized. Gatekeeper blocks the first launch until the
#   user allows it in System Settings › Privacy & Security.
#
# Optional: APP_NAME (default HuddleBridge), BUNDLE_ID.

set -euo pipefail

# ── Identity ──────────────────────────────────────────────────────────────────
APP_NAME="${APP_NAME:-HuddleBridge}"
BUNDLE_ID="${BUNDLE_ID:-com.jdurvalino.huddle-bridge}"
APPLE_DEVELOPER_ID="${APPLE_DEVELOPER_ID:-}"
APPLE_TEAM_ID="${APPLE_TEAM_ID:-}"
APPLE_ID="${APPLE_ID:-}"
if [[ -n "${APPLE_CERTIFICATE_P12:-}" ]]; then
    SIGN_MODE="developer-id"
    : "${APPLE_DEVELOPER_ID:?set APPLE_DEVELOPER_ID for Developer ID signing}"
    SIGN_ID="$APPLE_DEVELOPER_ID"
else
    SIGN_MODE="ad-hoc"
    SIGN_ID="-"
fi

# ── Args / defaults ───────────────────────────────────────────────────────────
ARCH="${1:-arm64}"
VERSION="${2:-$(git describe --tags --abbrev=0 2>/dev/null | sed 's/^v//' || echo "0.0.0")}"

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
APP_DIR="$REPO_ROOT/dist/${APP_NAME}.app"
DMG_OUT="$REPO_ROOT/dist/${APP_NAME}-${VERSION}.dmg"
ENTITLEMENTS="$REPO_ROOT/tools/bundle/side-huddle.entitlements"
INFO_PLIST_TPL="$REPO_ROOT/tools/bundle/Info.plist"
ICNS="$REPO_ROOT/tools/bundle/SideHuddle.icns"
GO_LIB_DIR="$REPO_ROOT/bindings/go/lib/darwin_${ARCH}"

echo "==> ${APP_NAME} packaging — version $VERSION / $ARCH"
echo "    Bundle ID : $BUNDLE_ID"
echo "    Signing   : $SIGN_MODE"

# ── Certificate import ────────────────────────────────────────────────────────
if [[ "$SIGN_MODE" == "developer-id" ]]; then
echo ""
echo "==> Importing Developer ID certificate..."
echo "$APPLE_CERTIFICATE_P12" | base64 --decode > /tmp/sidehuddle-cert.p12

security create-keychain -p "" sidehuddle-build.keychain
security default-keychain -s sidehuddle-build.keychain
security unlock-keychain   -p "" sidehuddle-build.keychain
security import /tmp/sidehuddle-cert.p12              \
    -k sidehuddle-build.keychain                       \
    -P "$APPLE_CERTIFICATE_PASSWORD"                   \
    -T /usr/bin/codesign                               \
    -T /usr/bin/security
security set-key-partition-list                        \
    -S apple-tool:,apple:                              \
    -s -k "" sidehuddle-build.keychain
rm /tmp/sidehuddle-cert.p12

echo "    Certificate imported."
fi

# ── Build ─────────────────────────────────────────────────────────────────────
echo ""
echo "==> Building SideHuddle $VERSION..."
cd "$REPO_ROOT"

# Build for $ARCH explicitly, so an Intel Mac (or an Intel CI runner) can
# also produce the Apple Silicon app.
case "$ARCH" in
    arm64) RUST_TARGET="aarch64-apple-darwin" ;;
    *)     echo "unsupported ARCH: $ARCH (only arm64)" >&2; exit 1 ;;
esac
cargo build --release -p side-huddle --target "$RUST_TARGET"
cp "target/$RUST_TARGET/release/libside_huddle.a" "$GO_LIB_DIR/libside_huddle.a"

rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"
CGO_ENABLED=1 GOOS=darwin GOARCH="$ARCH" CC="clang -arch $ARCH" \
    go build -a -o "$APP_DIR/Contents/MacOS/$APP_NAME" ./cmd/side-huddle

cp "$INFO_PLIST_TPL"  "$APP_DIR/Contents/Info.plist"
cp "$ICNS"            "$APP_DIR/Contents/Resources/SideHuddle.icns"
plutil -replace CFBundleExecutable          -string "$APP_NAME"  "$APP_DIR/Contents/Info.plist"
plutil -replace CFBundleName                -string "$APP_NAME"  "$APP_DIR/Contents/Info.plist"
plutil -replace CFBundleIconFile            -string "SideHuddle" "$APP_DIR/Contents/Info.plist"
plutil -replace CFBundleIdentifier          -string "$BUNDLE_ID" "$APP_DIR/Contents/Info.plist"
plutil -replace CFBundleShortVersionString  -string "$VERSION"   "$APP_DIR/Contents/Info.plist"
plutil -replace CFBundleVersion             -string "$VERSION"   "$APP_DIR/Contents/Info.plist"

echo "    Binary built."

# ── Code sign ─────────────────────────────────────────────────────────────────
echo ""
echo "==> Signing ($SIGN_MODE, Hardened Runtime)..."
TIMESTAMP_FLAG="--timestamp"
[[ "$SIGN_MODE" == "ad-hoc" ]] && TIMESTAMP_FLAG="--timestamp=none"
codesign --deep --force --options runtime \
    --entitlements "$ENTITLEMENTS"        \
    --sign         "$SIGN_ID"             \
    $TIMESTAMP_FLAG                       \
    "$APP_DIR"
codesign --verify --deep --strict "$APP_DIR"
echo "    Signature OK."

if [[ "$SIGN_MODE" == "developer-id" ]]; then
# ── Notarize ──────────────────────────────────────────────────────────────────
echo ""
echo "==> Submitting to Apple notary service (may take a few minutes)..."
NOTARIZE_ZIP="/tmp/SideHuddle-notarize.zip"
ditto -c -k --keepParent "$APP_DIR" "$NOTARIZE_ZIP"
xcrun notarytool submit "$NOTARIZE_ZIP" \
    --apple-id "$APPLE_ID"             \
    --password "$APPLE_APP_PASSWORD"   \
    --team-id  "$APPLE_TEAM_ID"        \
    --wait                             \
    --timeout  10m
rm "$NOTARIZE_ZIP"

# ── Staple ────────────────────────────────────────────────────────────────────
echo ""
echo "==> Stapling notarization ticket..."
xcrun stapler staple   "$APP_DIR"
xcrun stapler validate "$APP_DIR"
echo "    Staple OK."
fi

# ── DMG ───────────────────────────────────────────────────────────────────────
echo ""
echo "==> Creating DMG..."
which create-dmg >/dev/null 2>&1 || brew install create-dmg

rm -f "$DMG_OUT"
create-dmg                                      \
    --volname      "$APP_NAME $VERSION"          \
    --volicon      "$ICNS"                       \
    --window-pos   200 120                       \
    --window-size  560 400                       \
    --icon-size    100                           \
    --icon         "$APP_NAME.app" 140 200       \
    --hide-extension "$APP_NAME.app"             \
    --app-drop-link 420 200                      \
    "$DMG_OUT"                                   \
    "$(dirname "$APP_DIR")"

if [[ "$SIGN_MODE" == "developer-id" ]]; then
    codesign --sign "$APPLE_DEVELOPER_ID" --timestamp "$DMG_OUT"
    echo "    DMG signed."
    security delete-keychain sidehuddle-build.keychain
fi

echo ""
echo "✓ Done: $DMG_OUT"
