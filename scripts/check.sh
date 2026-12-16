#!/bin/sh
# The checks that need no database, in one command: the rules of
# scripts/rules.mjs and their own tests, Biome, rustfmt and clippy.
# `pnpm check` runs it. CI runs `pnpm check --no-cargo` in the `checks` job,
# because the `rust` job runs rustfmt and clippy with the same flags.
set -eu
cd "$(dirname "$0")/.."

node --test scripts/*.test.mjs
node scripts/check.mjs
pnpm exec biome check .

if [ "${1:-}" != "--no-cargo" ]; then
  cargo fmt --all --check
  cargo clippy --workspace --all-targets --locked -- -D warnings
fi
