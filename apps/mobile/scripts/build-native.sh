#!/usr/bin/env bash
# Builds crates/ws-native for the phone app, before `pod install` or Gradle:
#   build-native.sh ios       the simulator on Apple silicon and iPhones
#   build-native.sh android   arm64-v8a, with the NDK in ANDROID_NDK_HOME
# IOS_TARGETS names fewer iOS targets, for a build that runs in one place, and
# ANDROID_TARGETS others for Android, such as x86_64-linux-android for the
# emulator.
set -euo pipefail
cd "$(dirname "$0")/../../.."

module=apps/mobile/modules/vault
target=${CARGO_TARGET_DIR:-target}

build() {
  # The encoder of photos, which cargo links from there.
  WS_LIBAOM_DIR=$(crates/ws-native/libaom/build.sh build "$1")
  export WS_LIBAOM_DIR
  # As packages/crypto/scripts/build-wasm.sh: no path of this machine in the
  # library.
  RUSTFLAGS="--remap-path-prefix=$PWD=. --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo ${2:-}" \
    CARGO_PROFILE_RELEASE_LTO=true CARGO_PROFILE_RELEASE_STRIP=debuginfo \
    cargo build --locked --release -p ws-native --lib --target "$1"
}

case "${1:-}" in
  ios)
    # The deployment target of Expo SDK 58.
    export IPHONEOS_DEPLOYMENT_TARGET=16.4
    out=$module/ios/ws_native.xcframework
    parts=()
    for triple in ${IOS_TARGETS:-aarch64-apple-ios aarch64-apple-ios-sim}; do
      build "$triple"
      framework=$target/$triple/ws_native.framework
      rm -rf "$framework"
      mkdir -p "$framework"
      cp "$target/$triple/release/libws_native.dylib" "$framework/ws_native"
      install_name_tool -id @rpath/ws_native.framework/ws_native "$framework/ws_native"
      plutil -create xml1 "$framework/Info.plist"
      for pair in CFBundleIdentifier=ink.wolves.whitespace.native CFBundleName=ws_native \
        CFBundleExecutable=ws_native CFBundlePackageType=FMWK CFBundleVersion=1 \
        CFBundleShortVersionString=1.0 MinimumOSVersion=$IPHONEOS_DEPLOYMENT_TARGET; do
        plutil -insert "${pair%%=*}" -string "${pair#*=}" "$framework/Info.plist"
      done
      # Apple asks each library why it reads the size of a file: these are
      # the app's own.
      plutil -create xml1 "$framework/PrivacyInfo.xcprivacy"
      plutil -insert NSPrivacyTracking -bool NO "$framework/PrivacyInfo.xcprivacy"
      plutil -insert NSPrivacyAccessedAPITypes -json '[{
        "NSPrivacyAccessedAPIType": "NSPrivacyAccessedAPICategoryFileTimestamp",
        "NSPrivacyAccessedAPITypeReasons": ["C617.1"] }]' "$framework/PrivacyInfo.xcprivacy"
      parts+=(-framework "$framework")
    done
    rm -rf "$out"
    xcodebuild -create-xcframework "${parts[@]}" -output "$out"
    ;;
  android)
    for triple in ${ANDROID_TARGETS:-aarch64-linux-android}; do
      # 24 is React Native's lowest Android version.
      linker=$(echo "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/*/bin/"$triple"24-clang)
      # For the C file of ws-native.
      export "CC_${triple//-/_}=$linker" "AR_${triple//-/_}=$(dirname "$linker")/llvm-ar"
      export "CARGO_TARGET_$(echo "$triple" | tr a-z- A-Z_)_LINKER=$linker"
      # Phones with memory pages of 16 KB load nothing aligned to less, and
      # Google Play refuses it.
      build "$triple" "-C link-arg=-Wl,-z,max-page-size=16384"
      case $triple in
        aarch64-*) abi=arm64-v8a ;;
        x86_64-*) abi=x86_64 ;;
      esac
      mkdir -p "$module/android/src/main/jniLibs/$abi"
      cp "$target/$triple/release/libws_native.so" "$module/android/src/main/jniLibs/$abi/"
    done
    ;;
  *)
    echo "usage: build-native.sh ios|android" >&2
    exit 2
    ;;
esac
