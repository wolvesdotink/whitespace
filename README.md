<img src="assets/icon.svg" width="64" height="64" alt="">

# Whitespace

Whitespace is a social platform for photos, videos and text. Posting is free and there are no ads. Brands pay creators for collaborations through the platform, and the commission on those payments covers its running costs.

The full product and architecture plan is in [docs/PLAN.md](docs/PLAN.md).

## Repository layout

```
apps/
  mobile      Expo app for iOS, Android and web
packages/
  i18n        Translation layer: message files, locale helpers
  ui          Design system: tokens, themes, icons, logo, primitives
crates/       Rust library crates
  ws-core     Module trait, migrations and event outbox
  ws-crypto   ML-KEM, ML-DSA, XChaCha20-Poly1305 and BLAKE3, the only code that touches algorithms
docs/         Product and architecture plan
  decisions/  Records of technical decisions and the evidence behind them
assets/       Logo and other static files
Cargo.toml    Cargo workspace root
package.json  pnpm workspace root
compose.yaml  Postgres for local development
```

The plan adds `bins/` for Rust binaries and more shared packages under `packages/`.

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
pnpm typecheck
pnpm test
pnpm --filter @whitespace/mobile export:web
```

`pnpm typecheck` and `pnpm test` run in every workspace package that has the script. The app's `typecheck` first generates the types for typed routes, so a link to a route that does not exist is a type error.

CI runs these checks on every pull request. It also runs `cargo deny check` for advisories, licences and sources, a secret scan, and `cargo check -p ws-crypto` for the iOS, Android and WebAssembly targets.

## Run the app

The app lives in `apps/mobile`. It uses Expo SDK 58, expo-router and the React Native New Architecture.

On the web, no extra tools are needed:

```sh
pnpm --filter @whitespace/mobile web
```

On iOS and Android the app runs as an Expo development build, not in Expo Go, because it will load native Rust bindings. Build and start it from `apps/mobile`:

```sh
npx expo run:ios      # needs macOS and Xcode
npx expo run:android  # needs the Android SDK
```

These commands generate `ios/` and `android/` in `apps/mobile`. Both folders are ignored by git, because `expo prebuild` recreates them from `app.json`.

The app depends on `expo-dev-client`, so the build includes the development launcher, and `pnpm start`, `pnpm ios` and `pnpm android` in `apps/mobile` start Metro for the development build, not for Expo Go. Run `expo run:ios` or `expo run:android` again after you add a native module. The web bundle does not include the launcher.

Run `npx expo-doctor` in `apps/mobile` after you change dependencies. Add Expo packages with `npx expo install`, so their versions match the SDK.

The app follows the system's light or dark setting.

## Design system

Screens are built from `packages/ui` (`@whitespace/ui`): colour, spacing, radius and type tokens, light and dark themes, the coolicons icon set, the planet logo and a few primitives. [packages/ui/README.md](packages/ui/README.md) lists its rules and explains how to add an icon or change the typeface.

## Translations

Every string a user sees comes from the translation layer in `packages/i18n`. German and English ship at launch, and English is the fallback for any other device language.

We use [FormatJS](https://formatjs.github.io/) through `react-intl`:

- It implements the ICU message format in full, so translators write plural rules, numbers and dates per language.
- It runs on React Native and the web on top of the standard `Intl` API. It needs no Node polyfills. On iOS and Android the app adds a plural rules polyfill only when Hermes lacks a complete `Intl.PluralRules`.
- Message ids are typed. `packages/i18n` registers the keys of `messages/en.json` with react-intl, so a typo in an id fails `pnpm typecheck`.
- It is actively maintained. It adds about 15 KB gzipped to the bundle, and the native plural rules polyfill about 10 KB more.

Messages live in `packages/i18n/messages/<locale>.json`, one file per locale. The design system in `packages/ui` holds no text: screens pass it strings that are already translated.

### Add a string

1. Add the key and English text to `packages/i18n/messages/en.json`. Use dotted keys grouped by screen, such as `home.title`.
2. Add the same key with its translation to every other file in `packages/i18n/messages/`.
3. Read it in a component with `useIntl().formatMessage({ id: "home.title" })`. Pass values for placeholders as the second argument.

Use ICU syntax for anything that changes with a number: `{count, plural, one {# post} other {# posts}}`. Never build sentences by joining strings in code.

Format prices with `formatCurrency(intl, amount, currency)` from `@whitespace/i18n`. It always takes the currency, because a price on Whitespace always carries its own currency.

The tests fail when the message files do not have the same keys, when a message is not valid ICU, when a translation uses other placeholders than the English text or uses one in another way, such as a date as plain text, or when a component in `apps/mobile/src` or `packages/ui/src` contains text outside the translation layer.

### Add a language

1. Add `packages/i18n/messages/<code>.json` with every key translated. Ship a language only when it is fully translated.
2. Add the code to `SUPPORTED_LOCALES` and `MESSAGES` in `packages/i18n/src/index.ts`.
3. Import its plural rules in `apps/mobile/src/i18n/intl-polyfills.native.ts`.
4. Add the code to `supportedLocales` for iOS and Android in the `expo-localization` plugin in `apps/mobile/app.json`.

For a right-to-left language such as Arabic or Hebrew, also:

5. Check that its language code is in `RTL_LANGUAGES` in `packages/i18n/src/index.ts`. The app then lays out right to left whenever it shows that language.
6. Set `supportsRTL` to `true` in the `expo-localization` plugin in `app.json`, so native views such as the navigation header also flip. It is `false` while we ship no right-to-left language.
7. Use `start` and `end` instead of `left` and `right` in styles, and check every screen in the new language.

`apps/mobile/src/__tests__/rtl.test.tsx` shows how layout direction follows the device locale, using the test-only pseudo-locale `ar-XB`.

## Licence

Whitespace is licensed under the GNU Affero General Public License, version 3 only. See [LICENSE](LICENSE).
