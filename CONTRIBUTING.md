# Contributing

Read [docs/PLAN.md](docs/PLAN.md) first. It describes what we build and why.

## Build and check

Rust:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

JavaScript:

```sh
pnpm install --frozen-lockfile
pnpm lint
```

Run `pnpm format` to fix formatting in JSON and JavaScript files, and `cargo fmt --all` for Rust. CI runs the same checks, plus `cargo deny check` and a secret scan. A pull request must pass all of them.

Never commit secrets, keys or `.env` files.

## Licence of contributions

Whitespace is licensed under AGPL-3.0-only. By sending a contribution you agree that it is published under the same licence.

We plan a contributor agreement that allows us to distribute the app through the app stores. Its text is not written yet.

## Reporting security problems

See [SECURITY.md](SECURITY.md).
