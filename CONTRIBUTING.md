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
pnpm typecheck
pnpm test
pnpm --filter @whitespace/mobile export:web
```

The hub tests and the browser suite need Rust and `DATABASE_URL` as well. The browser suite also needs Chromium, which `pnpm exec playwright install chromium-headless-shell` in `apps/mobile` installs:

```sh
pnpm --filter @whitespace/crypto test:hub
pnpm --filter @whitespace/mobile test:hub
pnpm --filter @whitespace/mobile test:e2e
```

A change to the app's screens should come with a spec in `apps/mobile/e2e/specs` that proves it in the browser, and a look at the screenshots it saves. [apps/mobile/e2e/README.md](apps/mobile/e2e/README.md) says how.

Run `pnpm format` to fix formatting in JSON and JavaScript files, and `cargo fmt --all` for Rust. CI runs the same checks, plus `cargo deny check` and a secret scan. A pull request must pass all of them.

User-facing text goes through the translation layer, in English and German, with no exceptions. The README explains how to add a string. A test fails when a component contains text written straight into it.

Add Expo packages with `npx expo install` in `apps/mobile`, so their versions match the Expo SDK. Do not add analytics, tracking or crash reporting SDKs.

Tests must be deterministic. Do not sleep for a fixed time and then assert. Wait for the state you expect with a timeout instead, as the tests in `crates/ws-core/tests` do.

Never commit secrets, keys or `.env` files.

## API description

The OpenAPI document in `api/openapi.json` is generated from the code, and a test fails when it is out of date. Describe every route with `#[utoipa::path]` and add it with `utoipa_axum::routes!`, so the route and its description stay together. Return errors as `ws_core::Problem`. After you change a route, regenerate the document from the repository root and commit it:

```sh
cargo run -p ws-api -- --print-openapi > api/openapi.json
```

## Licence of contributions

Whitespace is licensed under AGPL-3.0-only. By sending a contribution you agree that it is published under the same licence.

We plan a contributor agreement that allows us to distribute the app through the app stores. Its text is not written yet.

## Reporting security problems

See [SECURITY.md](SECURITY.md).
