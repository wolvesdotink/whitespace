<img src="assets/icon.svg" width="64" height="64" alt="">

# Whitespace

Whitespace is a social platform for photos, videos and text. Posting is free and there are no ads. Brands pay creators for collaborations through the platform, and the commission on those payments covers its running costs.

The full product and architecture plan is in [docs/PLAN.md](docs/PLAN.md).

## Repository layout

```
crates/       Rust library crates (ws-core so far)
docs/         Product and architecture plan
assets/       Logo and other static files
Cargo.toml    Cargo workspace root
package.json  pnpm workspace root
compose.yaml  Postgres for local development
```

The plan adds `bins/` for Rust binaries, `apps/` for the Expo app and `packages/` for shared JavaScript packages. None of them exist yet.

## Build and test

You need:

- Rust through rustup. The toolchain version is pinned in `rust-toolchain.toml`, and rustup installs it on first use.
- Node.js 24 or later.
- pnpm 11.17.0, the version set in `package.json`.
- Docker with Compose, for the Postgres database the Rust tests use.

Start Postgres and point the tests at it:

```sh
docker compose up -d --wait
export DATABASE_URL=postgres://whitespace:whitespace@localhost:54320/whitespace
```

The database listens on localhost port 54320, so it does not clash with a Postgres you may already run on 5432. The credentials are for local development only. Stop it with `docker compose down`, and add `--volumes` to delete its data.

Rust:

```sh
cargo build --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The integration tests need `DATABASE_URL`. Each test creates its own database on that server and drops it when it passes, so tests do not interfere with each other or with data you keep there.

JavaScript:

```sh
pnpm install --frozen-lockfile
pnpm lint
```

CI runs these checks on every pull request. It also runs `cargo deny check` for advisories, licences and sources, and a secret scan.

## Licence

Whitespace is licensed under the GNU Affero General Public License, version 3 only. See [LICENSE](LICENSE).
