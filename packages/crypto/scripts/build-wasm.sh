#!/usr/bin/env bash
# Builds the two WebAssembly modules of crates/ws-ffi and writes them to
# src/generated: the module itself (ws_ffi.wasm) with its wasm-bindgen glue
# (ws_ffi.js, ws_ffi.d.ts), and the same of the messenger (messenger.wasm,
# messenger.js, messenger.d.ts). The output is committed, so neither the app
# nor the tests need Rust. CI runs this script and fails
# if the output differs from what is committed.
#
# Needs rustup with the toolchain that rust-toolchain.toml names and its
# wasm32-unknown-unknown target, and wasm-bindgen-cli at the version below,
# the same version as the wasm-bindgen crate in Cargo.lock. The script
# selects the Rust toolchain from `rust-toolchain.toml` and checks that
# toolchain's `rustc` version and the version reported by `wasm-bindgen` on
# `PATH`. Local Cargo configuration can still override the compiler,
# wrappers and other build settings. It fetches nothing beyond what `cargo
# build --locked` fetches into the cargo registry. It uses POSIX tools and bash.
#
# CI compares the generated files byte for byte using the pinned Rust
# toolchain and wasm-bindgen CLI. What the script controls:
# - cargo builds with --locked, so the dependency versions are fixed;
# - the release settings come from this script, not from a profile a
#   caller could change;
# - --remap-path-prefix replaces the paths of the repository, the cargo
#   home and the target directory, which panic messages would carry;
# - wasm-bindgen removes the name and producers sections, which hold
#   symbol names and tool versions.

set -euo pipefail

WASM_BINDGEN_VERSION=0.2.130

package_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
repo="$(cd "$package_dir/../.." && pwd)"
out="$package_dir/src/generated"

# The toolchain of rust-toolchain.toml, run by name.
toolchain="$(sed -n 's/^channel *= *"\(.*\)"$/\1/p' "$repo/rust-toolchain.toml")"
if [ -z "$toolchain" ]; then
  echo "build-wasm: no channel in rust-toolchain.toml." >&2
  exit 1
fi
if ! command -v rustup >/dev/null 2>&1; then
  echo "build-wasm: needs rustup to run the pinned toolchain $toolchain." >&2
  exit 1
fi
cargo=(rustup run "$toolchain" cargo)
rustc_found="$(rustup run "$toolchain" rustc --version 2>/dev/null || true)"
case "$rustc_found" in
  "rustc $toolchain "*) ;;
  *)
    echo "build-wasm: need rustc $toolchain, found '${rustc_found:-none}'." >&2
    echo "Install it with: rustup toolchain install $toolchain --target wasm32-unknown-unknown" >&2
    exit 1
    ;;
esac

found="$(wasm-bindgen --version 2>/dev/null || true)"
if [ "$found" != "wasm-bindgen $WASM_BINDGEN_VERSION" ]; then
  echo "build-wasm: need wasm-bindgen $WASM_BINDGEN_VERSION, found '${found:-none}'." >&2
  echo "Install it with: cargo install wasm-bindgen-cli --version $WASM_BINDGEN_VERSION --locked" >&2
  exit 1
fi

cargo_home="${CARGO_HOME:-$HOME/.cargo}"
target_dir="${CARGO_TARGET_DIR:-$repo/target}"

export CARGO_PROFILE_RELEASE_OPT_LEVEL=3
export CARGO_PROFILE_RELEASE_LTO=true
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
export CARGO_PROFILE_RELEASE_PANIC=abort
export CARGO_PROFILE_RELEASE_DEBUG=0
export CARGO_PROFILE_RELEASE_STRIP=none
export CARGO_PROFILE_RELEASE_INCREMENTAL=false
export CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="--remap-path-prefix=$repo=/whitespace --remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$target_dir=/target"
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER

cd "$repo"
mkdir -p "$out"

# Builds ws-ffi with the features "$2" into $1.wasm, $1.js and $1.d.ts.
build() {
  local name="$1" features="$2"
  "${cargo[@]}" build -p ws-ffi --lib --release --locked --target wasm32-unknown-unknown \
    --features "$features"

  local work="$target_dir/wasm-bindgen/$name"
  rm -rf "$work"
  mkdir -p "$work"
  wasm-bindgen \
    --target web \
    --omit-default-module-path \
    --remove-name-section \
    --remove-producers-section \
    --out-name "$name" \
    --out-dir "$work" \
    "$target_dir/wasm32-unknown-unknown/release/ws_ffi.wasm"

  cp "$work/$name.js" "$work/$name.d.ts" "$out"
  cp "$work/${name}_bg.wasm" "$out/$name.wasm"
  echo "build-wasm: wrote $out/$name.wasm ($(wc -c < "$out/$name.wasm" | tr -d ' ') bytes)"
}

build ws_ffi ""
build messenger messenger
