#!/usr/bin/env bash
# The AV1 encoder of the apps: libaom from pinned sources, without its decoder,
# its programs and what no photo needs.
#
#   build.sh build <target>   builds it for a target of Rust, unless that is
#                             done, and prints the folder for WS_LIBAOM_DIR
#   build.sh outdated         fails if a newer version is out
#
#   WS_LIBAOM_DIR=$(crates/ws-native/libaom/build.sh build x86_64-unknown-linux-gnu) \
#     cargo test --locked -p ws-native --test photo
#
# Needs cmake, make, perl, curl and a C and C++ compiler: on Android the NDK in
# ANDROID_NDK_HOME, on iOS Xcode, and for the web (wasm32-wasip1) the WASI SDK in
# WASI_SDK_PATH, as packages/crypto/scripts/build-photo-wasm.sh sets it. The builds
# lie in the cache folder of the person, 3 to 5 MB each, so all checkouts on a
# machine share them.
set -euo pipefail

# To update: take the new release, check its signature (the same address with
# .asc, by the key that the CHANGELOG's authors sign with), write its SHA-256
# here, run the test above, and copy the texts it names into
# packages/ui/licenses/libraries/libaom if they changed.
VERSION=3.15.3
SHA256=12c01dc731ed7b5a999e28120b45bf58a002ba3435a4ba2cfbc1e084a27c9c04
# The deployment target of apps/mobile/scripts/build-native.sh.
IOS=${IPHONEOS_DEPLOYMENT_TARGET:-16.4}

script=$(cd "$(dirname "$0")" && pwd)/$(basename "$0")

fail() {
  echo "libaom: $*" >&2
  exit 1
}

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi
}

# Sets `settings`, for cmake, and `compiler`, which says what compiles.
# x86_64 is only the emulator and a developer's computer. In plain C it takes
# several times as long there, and nobody has to install an assembler.
choose() {
  # No `case` inside `$(...)`: the Bash of macOS is 3.2 and cannot read one.
  local cpu=arm64 abi=arm64-v8a sdk=iphoneos end=
  case $1 in x86_64-*) cpu=generic abi=x86_64 ;; esac
  settings=(-DCMAKE_C_FLAGS=-g0 -DAOM_TARGET_CPU="$cpu")
  case $1 in
    aarch64-linux-android | x86_64-linux-android)
      : "${ANDROID_NDK_HOME:?names the NDK}"
      settings+=(-DCMAKE_TOOLCHAIN_FILE="$ANDROID_NDK_HOME/build/cmake/android.toolchain.cmake" -DANDROID_PLATFORM=android-24
        -DANDROID_ABI="$abi")
      compiler=$(cat "$ANDROID_NDK_HOME/source.properties")
      ;;
    aarch64-apple-ios | aarch64-apple-ios-sim)
      case $1 in *-sim) sdk=iphonesimulator end=-simulator ;; esac
      # As libaom's own cmake/toolchains/arm64-ios.cmake, which knows no
      # simulator on Apple silicon. The flag names the system, so cmake must not.
      settings+=(-DCMAKE_SYSTEM_NAME=Darwin -DCMAKE_SYSTEM_PROCESSOR=arm64 -DCMAKE_OSX_ARCHITECTURES=arm64
        -DCMAKE_OSX_SYSROOT="$sdk" -DCMAKE_OSX_DEPLOYMENT_TARGET=
        -DCMAKE_C_FLAGS="-g0 -target arm64-apple-ios$IOS$end"
        -DCMAKE_CXX_FLAGS="-target arm64-apple-ios$IOS$end")
      compiler=$(clang --version)
      ;;
    wasm32-wasip1)
      : "${WASI_SDK_PATH:?names the WASI SDK}"
      # For size: as fast as Release here, and 135 KB less for a visitor. One
      # thread, since the page is not isolated from other origins.
      settings=(-DCMAKE_TOOLCHAIN_FILE="$WASI_SDK_PATH/share/cmake/wasi-sdk-p1.cmake" -DCMAKE_BUILD_TYPE=MinSizeRel
        -DCMAKE_C_FLAGS="-g0 -msimd128 -I$(dirname "$script")/wasm" -DAOM_TARGET_CPU=generic -DCONFIG_MULTITHREAD=0)
      compiler=$(cat "$WASI_SDK_PATH/VERSION" "$(dirname "$script")/wasm/setjmp.h")
      ;;
    "$(rustc -vV | sed -n 's/^host: //p')") compiler=$(cc --version) ;;
    *) fail "no build for $1" ;;
  esac
}

# It says what is missing before it starts, and the end of the log if it fails.
build() {
  local tool out work name key
  for tool in cmake make perl curl; do
    command -v "$tool" >/dev/null || fail "needs $tool. Without WS_LIBAOM_DIR, ws-native builds without the encoder."
  done
  choose "$1"
  key=$(printf '%s\n' "$1" "$compiler" "$IOS" | cat "$script" - | sha256 | cut -c1-16)
  name=$VERSION-$1-$key
  out=${XDG_CACHE_HOME:-$HOME/.cache}/whitespace/libaom/$name
  if [ ! -d "$out" ]; then
    echo "libaom: building $VERSION for $1, for one to three minutes" >&2
    mkdir -p "$(dirname "$out")"
    work=$(mktemp -d "$(dirname "$out")/build.XXXXXX")
    # shellcheck disable=SC2064
    trap "rm -rf '$work'" EXIT
    trap 'exit 130' INT TERM HUP
    curl --proto '=https' --tlsv1.2 --retry 4 -sSfL -o "$work/source.tar.gz" \
      "https://storage.googleapis.com/aom-releases/libaom-$VERSION.tar.gz"
    [ "$(sha256 "$work/source.tar.gz" | cut -d' ' -f1)" = "$SHA256" ] || fail "the sources are not the pinned ones"
    tar -xzf "$work/source.tar.gz" -C "$work"
    {
      cmake -S "$work/libaom-$VERSION" -B "$work/make" -DCMAKE_BUILD_TYPE=Release \
        -DCONFIG_AV1_DECODER=0 -DCONFIG_AV1_HIGHBITDEPTH=0 -DCONFIG_DENOISE=0 -DCONFIG_LIBYUV=0 -DCONFIG_WEBM_IO=0 \
        -DENABLE_APPS=0 -DENABLE_DOCS=0 -DENABLE_EXAMPLES=0 -DENABLE_TESTS=0 -DENABLE_TOOLS=0 \
        "${settings[@]}" &&
        cmake --build "$work/make" --target aom --parallel "${CARGO_BUILD_JOBS:-$(getconf _NPROCESSORS_ONLN)}"
    } >"$work/log" 2>&1 || {
      tail -n 60 "$work/log" >&2
      fail "the build for $1 failed, see the lines above"
    }
    mkdir -p "$work/$name/include"
    cp "$work/make/libaom.a" "$work/$name/"
    cp -R "$work/libaom-$VERSION/aom" "$work/$name/include/"
    # Under its final name, so that mv fails where another checkout was faster
    # and does not put one folder into the other.
    mv "$work/$name" "$(dirname "$out")/" 2>/dev/null || [ -f "$out/libaom.a" ] || fail "cannot write $out"
  fi
  echo "$out"
}

outdated() {
  local newest
  newest=$(git ls-remote --tags https://aomedia.googlesource.com/aom |
    sed -n 's|.*refs/tags/v\([0-9.]*\)$|\1|p' | sort -V | tail -n 1)
  [ -n "$newest" ] || fail "its repository names no release"
  [ "$newest" = "$VERSION" ] || fail "$newest is out, we ship $VERSION: https://aomedia.googlesource.com/aom/+/refs/heads/main/CHANGELOG"
}

case ${1:-} in
  build) build "${2:?a target of Rust}" ;;
  outdated) outdated ;;
  *)
    sed -n '2,17s/^# \{0,1\}//p' "$script" >&2
    exit 2
    ;;
esac
