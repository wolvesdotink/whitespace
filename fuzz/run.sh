#!/bin/bash
# Runs each fuzz target, or the ones named after $1, for $1 seconds, all at the
# same time, and fails if one finds something. The repository and its logs are
# public, so this prints only where a finding lies and how long its input is;
# the input stays in fuzz/artifacts. Needs cargo-fuzz.
set -euo pipefail
cd "$(dirname "$0")/.."
seconds=${1:-300}
# The versions that the hub ships, so no second lock file can drift from them.
cat Cargo.lock fuzz/libfuzzer.lock >fuzz/Cargo.lock
# The sanitizer is not stable yet. Rejected: a nightly toolchain, one more
# version to pin, and not the compiler the hub is built with.
export RUSTC_BOOTSTRAP=1
cargo run -q --manifest-path fuzz/Cargo.toml --bin seeds -- fuzz/corpus
targets=("${@:2}")
((${#targets[@]})) || targets=(avif backup directory identity image mls post qr storage video)
# The released cargo-fuzz builds for musl unless told otherwise, and the
# sanitizer cannot be linked statically.
host=$(rustc -vV | sed -n 's/^host: //p')
for target in "${targets[@]}"; do cargo fuzz build --target "$host" "$target"; done
mkdir -p fuzz/artifacts
declare -A runs
for target in "${targets[@]}"; do
  cargo fuzz run --target "$host" "$target" -- "-max_total_time=$seconds" -timeout=20 -print_final_stats=1 >"fuzz/artifacts/$target.log" 2>&1 &
  runs[$target]=$!
done
failed=0
for target in "${targets[@]}"; do
  log=fuzz/artifacts/$target.log
  if wait "${runs[$target]}"; then
    echo "$target: nothing found, $(grep -oE 'executed_units: *[0-9]+' "$log")"
    continue
  fi
  failed=1
  echo "$target: FOUND"
  grep -oE 'panicked at [^ ]+|^SUMMARY: .*' "$log" || true
  find "fuzz/artifacts/$target" -type f -printf '  an input of %s bytes\n'
  echo "  to look for it again: fuzz/run.sh $seconds $target"
done
exit "$failed"
