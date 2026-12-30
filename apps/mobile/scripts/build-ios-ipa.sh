#!/usr/bin/env bash
set -euo pipefail

# Builds an unsigned iOS 14.0+ (configurable via IOS_MIN_VERSION) .ipa for CR BYOK Mobile
# (compatible with AltStore, SideStore, Sideloadly, TrollStore, or Xcode re-signing without a $99 cert).
#
# Prerequisites on macOS:
#   - Xcode 16+ installed (auto-detected under /Applications/Xcode*.app if xcode-select points to CLT)
#   - Rust toolchain + Node.js

ROOT_DIR="$(cd "$(dirname "$0")/../../.." && pwd)"
MOBILE_DIR="$ROOT_DIR/apps/mobile"
TAURI_DIR="$MOBILE_DIR/src-tauri"
APPLE_DIR="$TAURI_DIR/gen/apple"
IOS_MIN_VERSION="${IOS_MIN_VERSION:-14.0}"

if ! xcodebuild -version >/dev/null 2>&1; then
  XCODE_APP="$(ls -d /Applications/Xcode*.app 2>/dev/null | sort -V | tail -n 1 || true)"
  if [[ -n "$XCODE_APP" && -d "$XCODE_APP/Contents/Developer" ]]; then
    export DEVELOPER_DIR="$XCODE_APP/Contents/Developer"
    echo "Auto-selected DEVELOPER_DIR=$DEVELOPER_DIR"
  fi
fi

if ! xcodebuild -version >/dev/null 2>&1; then
  echo "error: Xcode.app is required to build an iOS .ipa (active developer dir is CommandLineTools or missing)." >&2
  echo "Install Xcode 16+ and run: sudo xcode-select -s /Applications/Xcode.app/Contents/Developer" >&2
  exit 1
fi

IOS_SDK_VERSION="$(xcrun --sdk iphoneos --show-sdk-version 2>/dev/null || true)"
if [[ -z "$IOS_SDK_VERSION" ]]; then
  echo "error: iPhoneOS SDK not found. Open Xcode once to install the iOS 18+ platform component." >&2
  exit 1
fi
echo "Using iPhoneOS SDK $IOS_SDK_VERSION"

if ! rustup target list --installed | grep -q "^aarch64-apple-ios$"; then
  rustup target add aarch64-apple-ios
fi

npm --prefix "$MOBILE_DIR" install
npm --prefix "$MOBILE_DIR" run build

if [[ ! -d "$APPLE_DIR" ]]; then
  (cd "$MOBILE_DIR" && npx tauri ios init --ci --skip-targets-install)
fi

# Ensure Info.plist carries LAN discovery (mDNS/Bonjour) and crbyok:// deep link scheme.
PLIST="$(find "$APPLE_DIR" -maxdepth 3 -name Info.plist | head -n 1)"
if [[ -n "$PLIST" ]]; then
  /usr/libexec/PlistBuddy -c "Delete :NSLocalNetworkUsageDescription" "$PLIST" 2>/dev/null || true
  /usr/libexec/PlistBuddy -c "Add :NSLocalNetworkUsageDescription string Discover and connect directly to CR BYOK on your local Wi-Fi." "$PLIST"

  /usr/libexec/PlistBuddy -c "Delete :NSCameraUsageDescription" "$PLIST" 2>/dev/null || true
  /usr/libexec/PlistBuddy -c "Add :NSCameraUsageDescription string Scan the pairing QR code or take a photo to attach in chat." "$PLIST"

  /usr/libexec/PlistBuddy -c "Delete :NSPhotoLibraryUsageDescription" "$PLIST" 2>/dev/null || true
  /usr/libexec/PlistBuddy -c "Add :NSPhotoLibraryUsageDescription string Choose photos or screenshots to attach to your Cursor chat." "$PLIST"

  /usr/libexec/PlistBuddy -c "Delete :NSBonjourServices" "$PLIST" 2>/dev/null || true
  /usr/libexec/PlistBuddy -c "Add :NSBonjourServices array" "$PLIST"
  /usr/libexec/PlistBuddy -c "Add :NSBonjourServices:0 string _crbyok._tcp" "$PLIST"

  /usr/libexec/PlistBuddy -c "Delete :CFBundleURLTypes" "$PLIST" 2>/dev/null || true
  /usr/libexec/PlistBuddy -c "Add :CFBundleURLTypes array" "$PLIST"
  /usr/libexec/PlistBuddy -c "Add :CFBundleURLTypes:0 dict" "$PLIST"
  /usr/libexec/PlistBuddy -c "Add :CFBundleURLTypes:0:CFBundleURLName string dev.crbyok.mobile" "$PLIST"
  /usr/libexec/PlistBuddy -c "Add :CFBundleURLTypes:0:CFBundleURLSchemes array" "$PLIST"
  /usr/libexec/PlistBuddy -c "Add :CFBundleURLTypes:0:CFBundleURLSchemes:0 string crbyok" "$PLIST"

  /usr/libexec/PlistBuddy -c "Delete :MinimumOSVersion" "$PLIST" 2>/dev/null || true
fi

# Compile Rust static library directly for aarch64-apple-ios and stage it as Externals/arm64/release/libapp.a.
IOS_SDK_PATH="$(xcrun --sdk iphoneos --show-sdk-path)"
IOS_CC="$(xcrun --sdk iphoneos --find clang)"
IOS_CXX="$(xcrun --sdk iphoneos --find clang++)"
IOS_AR="$(xcrun --sdk iphoneos --find ar)"

echo "Building Rust staticlib (aarch64-apple-ios, release, iOS ${IOS_MIN_VERSION}+)..."
IPHONEOS_DEPLOYMENT_TARGET="$IOS_MIN_VERSION" \
SDKROOT="$IOS_SDK_PATH" \
CC_aarch64_apple_ios="$IOS_CC" \
CXX_aarch64_apple_ios="$IOS_CXX" \
AR_aarch64_apple_ios="$IOS_AR" \
CFLAGS_aarch64_apple_ios="-isysroot $IOS_SDK_PATH -miphoneos-version-min=$IOS_MIN_VERSION" \
CXXFLAGS_aarch64_apple_ios="-isysroot $IOS_SDK_PATH -miphoneos-version-min=$IOS_MIN_VERSION" \
  cargo build \
    --manifest-path "$TAURI_DIR/Cargo.toml" \
    --target aarch64-apple-ios \
    --release \
    --features custom-protocol \
    --lib

mkdir -p "$APPLE_DIR/Externals/arm64/release"
cp "$TAURI_DIR/target/aarch64-apple-ios/release/libcrbyok_mobile_lib.a" \
   "$APPLE_DIR/Externals/arm64/release/libapp.a"

# Build unsigned Xcode app targeting iOS $IOS_MIN_VERSION+.
# Uses -target (instead of -scheme) so building against iPhoneOS SDK works even when
# the multi-gigabyte iOS Simulator platform runtime is not installed.
XCODEPROJ="$(find "$APPLE_DIR" -maxdepth 2 -name "*.xcodeproj" | head -n 1)"
TARGET="$(xcodebuild -list -project "$XCODEPROJ" | awk '/Targets:/{f=1;next} f && NF{print $1; exit}')"
DERIVED_DIR="$TAURI_DIR/target/ios-derived"

xcodebuild \
  -project "$XCODEPROJ" \
  -target "$TARGET" \
  -configuration release \
  -sdk iphoneos \
  -arch arm64 \
  SYMROOT="$DERIVED_DIR/Build/Products" \
  OBJROOT="$DERIVED_DIR/Build/Intermediates.noindex" \
  IPHONEOS_DEPLOYMENT_TARGET="$IOS_MIN_VERSION" \
  CRBYOK_PREBUILT_RUST=1 \
  CODE_SIGNING_ALLOWED=NO \
  CODE_SIGNING_REQUIRED=NO \
  CODE_SIGN_IDENTITY="" \
  build

APP_BUNDLE="$(find "$DERIVED_DIR/Build/Products/release-iphoneos" -maxdepth 1 -name "*.app" | head -n 1)"
if [[ -z "$APP_BUNDLE" ]]; then
  echo "error: failed to locate built release-iphoneos .app bundle" >&2
  exit 1
fi

VERSION="$(node -p "require('$TAURI_DIR/tauri.conf.json').version")"
OUT_DIR="$TAURI_DIR/target/release/bundle/ipa"
mkdir -p "$OUT_DIR"
IOS_TAG="ios${IOS_MIN_VERSION%%.*}"
IPA_PATH="$OUT_DIR/CR BYOK_${VERSION}_${IOS_TAG}_unsigned.ipa"

STAGING="$(mktemp -d)"
trap 'rm -rf "$STAGING"' EXIT
mkdir -p "$STAGING/Payload"
cp -R "$APP_BUNDLE" "$STAGING/Payload/"
rm -f "$IPA_PATH"
(cd "$STAGING" && zip -qry "$IPA_PATH" Payload)

echo "Built unsigned iOS ${IOS_MIN_VERSION}+ IPA: $IPA_PATH"
