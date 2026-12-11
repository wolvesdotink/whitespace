# Contributing

Read [docs/PLAN.md](docs/PLAN.md) first. It describes what we build and why.

## Build and check

The Rust integration tests run against a real Postgres. Start the one in `compose.yaml` and set `DATABASE_URL`:

```sh
docker compose up -d --wait
export DATABASE_URL=postgres://whitespace:whitespace@localhost:54320/whitespace
```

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

Tests must be deterministic. Do not sleep for a fixed time and then assert. Wait for the state you expect with a timeout instead, as the tests in `crates/ws-core/tests` do.

Never commit secrets, keys or `.env` files.

## Licence of contributions

Whitespace is licensed under AGPL-3.0-only. By sending a contribution you agree that it is published under the same licence.

We plan a contributor agreement that allows us to distribute the app through the app stores. Its text is not written yet.

## Reporting security problems

See [SECURITY.md](SECURITY.md).
