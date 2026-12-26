#!/bin/bash
# Fails when the tests of ws-crypto and ws-protocol run a smaller share of the
# lines of either crate than its floor below. Needs Rust's own LLVM tools:
# `rustup component add llvm-tools`. Sends nothing anywhere.
#
#   scripts/coverage.sh          prints the share of each crate
#   scripts/coverage.sh --show   lists the lines that no test runs too
#
# CARGO wraps cargo if set, such as in a queue for a shared machine.
set -euo pipefail

# Cargo calls this script in place of the compiler for the crates of the
# workspace alone, so dependencies are not built a second time.
if [ -n "${COVERAGE_COMPILES:-}" ]; then exec "$@" -C instrument-coverage; fi

# In percent of the lines, tests that stand beside the code in its file
# included. A point below what was measured, so a new line of `Debug` fails
# nothing. Raise one when its crate has gained; lower one only with the reason
# in the commit.
declare -A least=([ws-crypto]=92 [ws-protocol]=94)

cd "$(dirname "$0")/.."
bin=${LLVM_TOOLS:-$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin}
[ -x "$bin/llvm-cov" ] || { echo "coverage: no llvm-cov in $bin. This brings it: rustup component add llvm-tools" >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
test=(cargo test --locked ${CARGO_JOBS:+-j "$CARGO_JOBS"} -p ws-crypto -p ws-protocol --tests)
export COVERAGE_COMPILES=1 RUSTC_WORKSPACE_WRAPPER=$PWD/scripts/coverage.sh LLVM_PROFILE_FILE=$work/%p-%m.profraw
${CARGO:-} "${test[@]}" --no-run --message-format=json | jq -r '.executable // empty' >"$work/tests"
${CARGO:-} "${test[@]}" --quiet >"$work/log" 2>&1 || { cat "$work/log" >&2; exit 1; }
"$bin/llvm-profdata" merge -sparse "$work"/*.profraw -o "$work/all"
mapfile -t objects < <(sed 's/^/--object=/' "$work/tests")
failed=0
for crate in ws-crypto ws-protocol; do
  # Files that hold nothing but tests would raise the share.
  report=("$bin/llvm-cov" export --instr-profile="$work/all" --ignore-filename-regex='_tests\.rs$' "${objects[@]}" --sources "crates/$crate/src")
  share=$("${report[@]}" --summary-only | jq '.data[0].totals.lines.percent * 100 | floor / 100')
  echo "$crate: $share percent of its lines, at least ${least[$crate]}"
  jq -en "$share >= ${least[$crate]}" >/dev/null || { echo "coverage: the tests of $crate run too little of it. scripts/coverage.sh --show lists the lines" >&2; failed=1; }
  [ "${1:-}" != --show ] || "$bin/llvm-cov" show --instr-profile="$work/all" --ignore-filename-regex='_tests\.rs$' "${objects[@]}" --sources "crates/$crate/src" | grep -E '^crates|^/.*:$|^ *[0-9]+\| +0\|' || true
done
exit "$failed"
