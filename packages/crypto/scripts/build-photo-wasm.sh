#!/usr/bin/env bash
# Builds the encoder of photos for the web, crates/ws-photo-web with libaom, and
# writes it to src/generated/photo.wasm. The output is committed, so neither the
# app nor the tests need this. CI runs the script and fails if the output differs
# from what is committed.
#
# Needs what crates/ws-native/libaom/build.sh names, and rustup with the toolchain
# of rust-toolchain.toml and its wasm32-wasip1 target. It fetches the WASI SDK, with
# clang, once into the cache folder of the person: 195 MB, 320 MB on the disk.
#
# The same sources give the same bytes: every tool is pinned here, in
# rust-toolchain.toml or in libaom's build.sh, the settings of the build come from
# this script, and no path of the machine is in the module.
set -euo pipefail

# The release that Rust's own target is built with (`dist-various-2` in its
# repository), since the module links the C library that comes with Rust. To update:
# take the digest that GitHub names beside the file, and the texts of wasi-libc at
# the commit in its VERSION into packages/ui/licenses/libraries/wasi-libc.
SDK=34
SDK_SHA256=b761e3a0721dbae9c09a0059e5fdb2bf917d1b4a8a7b430fb3b5aafb0984b2c4

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
out="$repo/packages/crypto/src/generated/photo.wasm"

fail() {
  echo "build-photo-wasm: $*" >&2
  exit 1
}

[ "$(uname -sm)" = "Linux x86_64" ] || fail "runs on Linux on x86_64 alone, as in CI."

toolchain="$(sed -n 's/^channel *= *"\(.*\)"$/\1/p' "$repo/rust-toolchain.toml")"
[ -n "$toolchain" ] || fail "no channel in rust-toolchain.toml."
[ -d "$(rustup run "$toolchain" rustc --print sysroot)/lib/rustlib/wasm32-wasip1" ] ||
  fail "install the target: rustup target add wasm32-wasip1 --toolchain $toolchain"

cache="${XDG_CACHE_HOME:-$HOME/.cache}/whitespace"
name="wasi-sdk-$SDK.0-x86_64-linux"
if [ ! -d "$cache/$name" ]; then
  echo "build-photo-wasm: fetching the WASI SDK, 195 MB" >&2
  mkdir -p "$cache"
  work="$(mktemp -d "$cache/wasi-sdk.XXXXXX")"
  trap 'rm -rf "$work"' EXIT
  curl --proto '=https' --tlsv1.2 --retry 4 -sSfL -o "$work/sdk.tar.gz" \
    "https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-$SDK/$name.tar.gz"
  echo "$SDK_SHA256  $work/sdk.tar.gz" | sha256sum --check --quiet --strict
  # Without the sysroots of the other targets.
  tar -xzf "$work/sdk.tar.gz" -C "$work" "$name"/{VERSION,bin,lib,share/cmake} \
    "$name"/share/wasi-sysroot/{include,lib}/wasm32-wasip1
  # Fails where another checkout was faster.
  mv -T "$work/$name" "$cache/$name" 2>/dev/null || [ -d "$cache/$name" ]
fi
export WASI_SDK_PATH="$cache/$name"
unset CFLAGS CXXFLAGS CFLAGS_wasm32_wasip1 RUSTFLAGS CARGO_ENCODED_RUSTFLAGS RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER

WS_LIBAOM_DIR="$("$repo/crates/ws-native/libaom/build.sh" build wasm32-wasip1)"
export WS_LIBAOM_DIR
# For the C file of ws-native.
export CC_wasm32_wasip1="$WASI_SDK_PATH/bin/clang" AR_wasm32_wasip1="$WASI_SDK_PATH/bin/llvm-ar"

cargo_home="${CARGO_HOME:-$HOME/.cargo}"
target_dir="${CARGO_TARGET_DIR:-$repo/target}"
export CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=true CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
export CARGO_PROFILE_RELEASE_PANIC=abort CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=symbols
export CARGO_PROFILE_RELEASE_INCREMENTAL=false
export CARGO_TARGET_WASM32_WASIP1_RUSTFLAGS="-C target-feature=+simd128 --remap-path-prefix=$repo=/whitespace --remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$target_dir=/target"

cd "$repo"
rustup run "$toolchain" cargo rustc -p ws-photo-web --lib --crate-type cdylib --release --locked \
  --target wasm32-wasip1
cp "$target_dir/wasm32-wasip1/release/ws_photo_web.wasm" "$out"
chmod 644 "$out"
echo "build-photo-wasm: wrote $out ($(wc -c <"$out") bytes, sha256 $(sha256sum "$out" | cut -d' ' -f1))"
