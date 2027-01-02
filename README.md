<img src="assets/icon.svg" width="64" height="64" alt="">

# Whitespace

Whitespace is a social platform for photos, videos, audio, text and stories. Posting is free, there are no ads, and no algorithm decides what anybody sees. It is made to be left when you are done, runs on renewable energy and belongs to no tech giant. People, organisations and projects can work together and can receive support. People and organisations pay each other for collaborations and partnerships through the platform, and a commission at cost on that money and on support covers its running costs.

The full product and architecture plan is in [docs/PLAN.md](docs/PLAN.md). [Before Whitespace opens](docs/before-opening.md) lists what a person has to do first, in order.

## Repository layout

```
apps/
  mobile      Expo app for iOS, Android and web
  admin       Web app for staff: a device's staff key, and the sections its roles allow
packages/
  api-client  The typed client of the hub's API, generated from api/openapi.json
  crypto      Client core for the web and Node: ws-ffi as WebAssembly with a typed API
  i18n        Translation layer: message files, locale helpers
  ui          Design system: tokens, themes, icons, logo, primitives
bins/         Rust binaries
  ws-api      HTTP API
  ws-rootkey  Offline tool for the hub root key: generates it and signs hub key certificates
  ws-worker   Background work: delivers outbox events and runs the modules' tasks, such as the review of comments
  ws-node     Self-hostable storage provider: serves the storage protocol's HTTP binding for one hub: see bins/ws-node/README.md
  ws-ops      Holds the provider's API token, lists the servers, the volumes and the version of each program for operators and, if a setting allows it, reboots a server: see bins/ws-ops/README.md
  ws-conformance  Conformance suite for the storage protocol HTTP binding: see bins/ws-conformance/README.md
  ws-load     Fills a hub made for it with people and plays them, to measure what a server carries: see docs/load-tests.md
  ws-transcode  Converts one video for the hub, one process for each: see bins/ws-transcode/README.md
crates/       Rust library crates
  ws-core     Module trait, migrations, event outbox and the table of running programs
  ws-app      Module list; passes on the process setup of ws-process under its old names
  ws-process  Process setup the binaries share: settings, logging, the database pool, shutdown signals, version and host
  ws-ffi      Client core behind one interface for bindings: account keys, signed requests, posts, post verification, clean copies of video and sound
  ws-native   The library of the phone app: the interface of ws-ffi through UniFFI, the device's sealed storage, the clean copy of a video on its disk, and the encoder of its photos
  ws-crypto   ML-KEM, ML-DSA, XChaCha20-Poly1305 and BLAKE3, the only code that touches algorithms
  ws-mls      MLS with the pure post-quantum suite through OpenMLS: signer, leaf and commit checks, a group as the hub sees it, the conversations of a device
  ws-protocol Storage, identity, posts, comments and key directory protocol formats: manifests, grants, leases, device certificates, signed requests, posts, comments, directory answers
  ws-avif     The AVIF file around the stream of an AV1 encoder, as the apps and the hub write and read it
  ws-photo-web The encoder of photos for the web app: libaom and ws-avif as a WebAssembly module
  ws-imaging  Inspects untrusted images for the hub: limits, metadata checks, display hints, previews, fingerprints and smaller versions
  ws-video    Reads untrusted MP4 and QuickTime files for the hub and the client core, writes their clean copy and repackages it for streaming: box structure, codec checks and limits
  ws-qr       Draws the QR code between two devices and finds it in a camera's picture, for the client core
  ws-fetch    HTTPS to addresses that strangers name: the guarded fetcher, the process that confines it, the hub's check of a storage node, a node's client for its hub, the push to a browser's push service or a distributor's server, and the clients for Apple's and Google's
  ws-web-push Wakes a browser through its maker's push service, and an Android phone through a distributor
  ws-phone-push Wakes the phone app through the push services of Apple and Google
  ws-mail     Hands the hub's emails to a mail provider over SMTP, encrypted or not at all
  ws-reviewer-http Asks a language model for the review of a comment
  ws-transcode-http What the hub and the service that converts videos say to each other
  ws-shield   Asks a list of known pictures of child abuse about the fingerprint of a picture
  ws-hetzner  Reads the servers and volumes at the hosting provider for ws-ops, and reboots a server
  ws-stripe   Asks Stripe for what the payments module needs
  ws-storage-http The HTTP binding of the storage protocol for a storage provider
  ws-storage  Storage provider side of the storage protocol: uploads under grants, leases, expiry and restart recovery
  ws-s3       The storage backend for a bucket at an S3-compatible service, for ws-node
  modules/    Feature modules, one crate each. No module depends on another
    identity  Accounts, device keys, revocations and the check of signed requests
    profiles  The public face of an account: handle, display name, bio, links, title and legal notice
    social    The follow graph, blocks and likes of posts and stories: who follows whom, who blocks whom, who likes what, and each account's own counts
    media     Upload grants, media manifests and their leases on the hub's hosted storage
    posts     Posts with text, images, video and sound: publishing, reading, deleting, a creator's posts and the following feed
    directory The key directory: hub key certificates and signed key standings, root key statements and provider entries
    costs     Usage metering per account and day, and the cost ledger: what the platform paid per month, for everyone
    comments  Signed comments under posts: their review, the writer's own view and each post's published list
    staff     The people who run the platform: their staff keys, roles and permissions, and the check of staff requests
    stories   Stories, each a text card, an image or a video: publishing, an account's live stories until each ends, the followed accounts with one, deleting
    organisations Organisations and their members
    projects  Projects and their members
    moderation Reports of posts, comments, stories, profiles, organisations, projects and messages, the cases moderators work on and their decisions
    notifications Each account's list of what was done to it or decided about it, and the push that wakes its devices
    messaging MLS key packages, the commits and messages of encrypted groups, the queue of each device
    payments  The record of money: payments, an append-only ledger and the intents to transfer, setting up to receive money, the webhook of the payment provider, and the transfer worker
    collaborations Requests to a person or an organisation to work together, their terms, and the directory of people open to it
api/          OpenAPI documents of the hub and of ws-ops, generated from the code
docs/         Product and architecture plan, and docs/performance.md: what people wait for, and what it costs
  decisions/  Records of technical decisions and the evidence behind them
  protocol/   Protocol specifications for independent implementers: storage.md, storage-http.md, identity.md, posts.md, comments.md, collaborations.md, stories.md, directory.md, messaging.md, staff.md, moderation.md
fuzz/         Fuzz targets for the parsers of bytes from strangers: see fuzz/README.md
infra/        The servers of the hosted platform, declared with OpenTofu for Hetzner Cloud: see infra/README.md
deploy/       Packs a release and sets up, updates, backs up and restores the servers: see docs/deploy.md
assets/       Logo and other static files
Cargo.toml    Cargo workspace root
package.json  pnpm workspace root
compose.yaml  Postgres for local development
```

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

The hub needs Postgres 17 or later: the account export sets `transaction_timeout`, which older versions do not have, so every export fails on them. `compose.yaml` and CI pin Postgres 19.

Rust:

```sh
cargo build --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The integration tests need `DATABASE_URL`. Each test creates its own database on that server and drops it when it passes, so tests do not interfere with each other or with data you keep there.

CI runs the tests with [cargo-nextest](https://nexte.st) and the doc tests with `cargo test --workspace --doc --locked`. `cargo test --workspace --locked` runs the same tests one binary after another. [CONTRIBUTING.md](CONTRIBUTING.md) gives the nextest commands and explains why the dev profile optimises dependencies: the first build takes longer, and the tests run much faster.

JavaScript:

```sh
pnpm install --frozen-lockfile
pnpm lint
pnpm typecheck
pnpm test
EXPO_PUBLIC_WEB_APP_URL=http://localhost pnpm --filter @whitespace/mobile export:web
```

The client tests against a real hub need Rust and `DATABASE_URL`, since each starts its own test hub (`bins/ws-api/examples/test_hub.rs`):

```sh
pnpm --filter @whitespace/crypto test:hub
pnpm --filter @whitespace/mobile test:hub
```

The browser suite runs the exported web build in Chromium against a test hub, and saves a screenshot of every screen it reaches. It needs the same, plus the browser ([apps/mobile/e2e/README.md](apps/mobile/e2e/README.md) says how to install it):

```sh
pnpm --filter @whitespace/mobile test:e2e
```

`pnpm typecheck` and `pnpm test` run in every workspace package that has the script. The app's `typecheck` first generates the types for typed routes, so a link to a route that does not exist is a type error.

CI runs these checks on every pull request. It also runs `cargo deny check` for advisories, licences and sources, a secret scan, and `cargo check` of `ws-crypto`, `ws-protocol` and `ws-mls` for the iOS, Android and WebAssembly targets.

A second workflow builds the Android development app. It generates the Android project with `expo prebuild` and compiles it with Gradle for arm64, which proves that the native code of the app and its packages builds. It takes much longer than the other checks, so it runs on pull requests and on pushes to `main` only when one of these changes: `apps/mobile`, `packages`, the root `package.json`, `pnpm-lock.yaml`, `pnpm-workspace.yaml` or the workflow file itself.

A third workflow builds the iOS development app on a hosted macOS runner, on the same changes. It generates the iOS project with `expo prebuild`, installs the pods and compiles the app with Xcode for the arm64 simulator without signing, which proves that the native code of the app and its packages builds for iOS. It needs no Apple account, and it starts no simulator. [CONTRIBUTING.md](CONTRIBUTING.md) says which Xcode it uses and why.

## Run the app

The app lives in `apps/mobile`. It uses Expo SDK 58, expo-router and the React Native New Architecture.

On the web, no extra tools are needed:

```sh
pnpm --filter @whitespace/mobile web
```

On iOS and Android the app runs as an Expo development build, not in Expo Go, because it will load native Rust bindings. Build and start it from `apps/mobile`:

```sh
scripts/build-native.sh ios      # the client core, after each change of its Rust code
npx expo run:ios                 # needs macOS and Xcode
scripts/build-native.sh android  # needs ANDROID_NDK_HOME
npx expo run:android             # needs the Android SDK
```

`build-native.sh` needs the Rust targets of the platform: `rustup target add aarch64-apple-ios aarch64-apple-ios-sim aarch64-linux-android`. It also needs `cmake`, `make` and `perl`, with which `crates/ws-native/libaom/build.sh` builds the encoder of photos, once for each version and target. No other build needs them: without `WS_LIBAOM_DIR`, `ws-native` has no encoder and says so.

These commands generate `ios/` and `android/` in `apps/mobile`. Both folders are ignored by git, because `expo prebuild` recreates them from `app.json`.

The app depends on `expo-dev-client`, so the build includes the development launcher, and `pnpm start`, `pnpm ios` and `pnpm android` in `apps/mobile` start Metro for the development build, not for Expo Go. Run `expo run:ios` or `expo run:android` again after you add a native module. The web bundle does not include the launcher.

Run `npx expo-doctor` in `apps/mobile` after you change dependencies. Add Expo packages with `npx expo install`, so their versions match the SDK.

The app follows the system's light or dark setting.

To see the exported web build in a real browser against a real hub, run the browser suite: `pnpm --filter @whitespace/mobile test:e2e` starts a test hub, builds and serves the export, drives Chromium through the app's flows and stops everything again. It needs Rust, `DATABASE_URL` and the browser. [apps/mobile/e2e/README.md](apps/mobile/e2e/README.md) says how to run one spec, how to write one and where the screenshots land.

### Run the app against a hub on your machine

The app needs the hub's address and its root key, both read when Metro bundles. Start the hub as in "Run the API and the worker" below. For the web, the dev server forwards the hub's routes to it, so the page calls its own origin. From the repository root:

```sh
export WS_HUB_PROXY=http://127.0.0.1:8080
export EXPO_PUBLIC_HUB_URL=/
export EXPO_PUBLIC_HUB_ROOT_KEY=$(openssl base64 -A -in .hub/root/root.public)
pnpm --filter @whitespace/mobile web
```

`EXPO_PUBLIC_HUB_URL=/` means the page's own origin, and `WS_HUB_PROXY` names the hub the dev server forwards to. The dev server forwards every route of `api/openapi.json`, and only requests from this machine that name `localhost`, `127.0.0.1` or `[::1]` in their `Host` header: a request from the network gets 403, so `expo start` on the network does not open the local hub to it, and neither does a page of another site whose name resolves to this machine. A hub over `http:` is accepted only on `localhost`, `127.0.0.1` or `[::1]`, so a phone on the network cannot use a local hub this way. If `EXPO_PUBLIC_HUB_URL` names a path, such as `https://example.org/hub`, every request is signed with that path, and the hub must see the same path: a reverse proxy in front of it must not strip or add a prefix. Restart Metro with `--clear` after you change an `EXPO_PUBLIC_` variable, since Metro caches the bundle. Without these variables the home, explore, create and profile tabs say that the build is not connected to Whitespace. To try following, open the app in a second browser profile or a private window: each profile holds its own account. The app README, [apps/mobile/README.md](apps/mobile/README.md), says where the web build keeps the keys and what protects them.

A web build can also call a hub on another origin, such as the app at `http://localhost:8081` and a hub at `http://127.0.0.1:8080`: the hub answers every origin with `Access-Control-Allow-Origin: *` and answers preflights, as "Cross-origin requests" below describes. Set `EXPO_PUBLIC_HUB_URL` to the hub's address and leave `WS_HUB_PROXY` unset. Nothing has to be configured on the hub for it. The browser suite runs the exported app this way in `apps/mobile/e2e/specs/cross-origin.e2e.ts`.

On iOS and Android set `EXPO_PUBLIC_HUB_URL=http://localhost:8080` and leave `WS_HUB_PROXY` unset. The iOS simulator shares the network of the Mac. For the Android emulator or a phone on a cable, `adb reverse tcp:8080 tcp:8080` forwards the port, so the hub is on `localhost` there too. The app accepts `http:` on no other host, and Android refuses it in a release build.

## Design system

Screens are built from `packages/ui` (`@whitespace/ui`): colour, spacing, radius and type tokens, light and dark themes, the coolicons icon set and a few primitives. The open ring logo appears only at startup. The home tab is the following feed. The tab bar floats over the content on a dark capsule, with Create on a disc beside it. It is Liquid Glass on iOS 26 and later and solid elsewhere. [packages/ui/README.md](packages/ui/README.md) lists its rules and explains how to add an icon or change the typeface.

## Translations

Every string a user sees comes from the translation layer in `packages/i18n`. German and English ship at launch, and English is the fallback for any other device language.

We use [FormatJS](https://formatjs.github.io/) through `react-intl`:

- It implements the ICU message format in full, so translators write plural rules, numbers and dates per language.
- It runs on React Native and the web on top of the standard `Intl` API. It needs no Node polyfills. On iOS and Android the app adds a plural rules polyfill only when Hermes lacks a complete `Intl.PluralRules`.
- Message ids are typed. `packages/i18n` registers the keys of the English files with react-intl, so a typo in an id fails `pnpm typecheck`.
- It is actively maintained. It adds about 15 KB gzipped to the bundle, and the native plural rules polyfill about 10 KB more.

Messages live in `packages/i18n/messages/<locale>.json`, one file per locale. The few that the phone itself shows, such as the text of a push while the app is closed, live in `packages/i18n/messages/phone/<locale>.json`: the native projects are built from them, so a change there starts the Android and iOS builds, and a change of any other message does not. The few that the app needs when it has no others, after a drawing error or when its words did not arrive, live in `packages/i18n/messages/start/<locale>.json`. `packages/i18n/src/<locale>.ts` puts the three together, and a key stands in one of them. The phone apps hold every language. The web app loads the one it shows (`apps/mobile/src/i18n/words.ts`) and holds those of `start` in each, so its sources take no values from `@whitespace/i18n`, only types: `first-visit.e2e.ts` holds its size. Rejected: one file per locale for all, which started both builds for every new sentence. The design system in `packages/ui` holds no text: screens pass it strings that are already translated.

### Add a string

1. Add the key and English text to `packages/i18n/messages/en.json`. Use dotted keys grouped by screen, such as `home.title`.
2. Add the same key with its translation to every other `packages/i18n/messages/<locale>.json`.
3. Read it in a component with `useIntl().formatMessage({ id: "home.title" })`. Pass values for placeholders as the second argument.

Use ICU syntax for anything that changes with a number: `{count, plural, one {# post} other {# posts}}`. Never build sentences by joining strings in code.

Format prices with `formatCurrency(intl, amount, currency)` from `@whitespace/i18n/money`. It always takes the currency, because a price on Whitespace always carries its own currency.

The tests fail when the message files do not have the same keys, when a message is not valid ICU, when a translation uses other placeholders than the English text or uses one in another way, such as a date as plain text, or when a component in `apps/mobile/src`, `apps/admin/src` or `packages/ui/src` contains text outside the translation layer. The admin app's messages live in `packages/i18n/messages/admin` and load through `@whitespace/i18n/admin`, so the app people post with does not ship them.

### Add a language

1. Add `<code>.json` to `packages/i18n/messages` and to its folders `phone`, `start` and `admin`, with every key translated, and `packages/i18n/src/<code>.ts` with its entry in `packages/i18n/package.json`. Ship a language only when it is fully translated.
2. Add the code to `SUPPORTED_LOCALES` in `packages/i18n/src/locale.ts`. The type check then names each list that lacks it.
3. Import its plural rules in `apps/mobile/src/i18n/intl-polyfills.native.ts`.
4. Add the code to `supportedLocales` for iOS and Android in the `expo-localization` plugin in `apps/mobile/app.json`.

For a right-to-left language such as Arabic or Hebrew, also:

5. Check that its language code is in `RTL_LANGUAGES` in `packages/i18n/src/locale.ts`. The app then lays out right to left whenever it shows that language.
6. Set `supportsRTL` to `true` in the `expo-localization` plugin in `app.json`, so native views such as alerts and navigation gestures also flip. It is `false` while we ship no right-to-left language.
7. Use `start` and `end` instead of `left` and `right` in styles, and check every screen in the new language.

`apps/mobile/src/__tests__/rtl.test.tsx` shows how layout direction follows the device locale, using the test-only pseudo-locale `ar-XB`.

## Run the API and the worker

This section is about your own machine. [docs/deploy.md](docs/deploy.md) puts a hub on servers.

The backend runs as two processes built from the same list of modules. `ws-api` serves HTTP. `ws-worker` delivers events from the outbox to module handlers. With Postgres running and `DATABASE_URL` set as above, start each in its own terminal:

The hub needs its keys first. For local development, make them once with `ws-rootkey` in `.hub/`, which git ignores:

```sh
mkdir -p .hub/certificates
cargo run -q -p ws-rootkey -- generate .hub/root
for role in media directory; do
  openssl rand -hex 32 > .hub/$role.seed
  cargo run -q -p ws-rootkey -- public-key .hub/$role.seed .hub/$role.public
  cargo run -q -p ws-rootkey -- certify .hub/root/root.secret .hub/$role.public \
    .hub/certificates/$role.cert --role $role --valid-until $(( $(date +%s) + 30 * 86400 ))
done
openssl rand -hex 32 > .hub/franking.key
```

Then start each process in its own terminal:

```sh
export WS_HUB_ROOT_KEY_FILE=.hub/root/root.public
export WS_HUB_KEY_CERTIFICATES=.hub/certificates
export WS_HUB_MEDIA_KEY_SEED=$(cat .hub/media.seed)
export WS_HUB_DIRECTORY_KEY_SEED=$(cat .hub/directory.seed)
export WS_HUB_FRANKING_KEY=$(cat .hub/franking.key)
export WS_API_LEGAL_TEXTS_DIR=none
export WS_API_SIGN_UP=everybody
cargo run -p ws-api
cargo run -p ws-worker
```

`ws-api` checks its keys before it serves: every certificate must verify under the hub root key, and the media key, the directory key and, if `WS_HUB_GRANT_KEY_SEED` is set, the grant key each need a certificate for their role that lets the hub sign now. Otherwise it does not start, and the error names the key or the file and the reason. When activation or a key refusal commits, the stored hub clock is at least as late as the reading that decided it. So a system clock that steps back cannot make a later start accept what this one refused. The audience of signed requests is the key id of the hub root key. The certificates above hold for 30 days: sign new ones before then, and the hub warns at start when a key's certificates end within 60 days. In production, the root key stays offline (see "Hub keys" below), and the seeds belong in a secret store, never in a file in the repository.

Both migrate the database at startup, so either can start first. A lock in the database makes sure only one of them applies the migrations. Stop them with Ctrl-C or SIGTERM. A signal during startup, for example while one process waits for the other's migration lock, stops it at once.

When the API gets the signal, it stops accepting connections and gives in-flight requests `WS_API_SHUTDOWN_TIMEOUT_SECS` to finish. Then it writes the views of posts and stories that it holds in memory and closes the database pool, which take at most 5 seconds each, and exits. So it exits at most `WS_API_SHUTDOWN_TIMEOUT_SECS` plus 10 seconds after the signal, 30 seconds with the defaults. With hosted storage on, releasing the provider's claim and closing its pool take up to 5 seconds each on top. Requests still running at the deadline may still finish and answer while the pool closes. The process drops the remaining connections without a response when it exits.

When the worker gets the signal, it gives the batch of events it is handling 40 seconds to finish: the 30-second handler timeout plus 10 seconds for the database queries around the handlers. Then it stops the batch where it is, closes the pool within 5 seconds and exits. So it exits at most 45 seconds after the signal. Events from an unfinished batch are delivered again once their lease runs out. If your orchestrator kills processes sooner, as Kubernetes does after 30 seconds by default, raise its grace period above 45 seconds.

The API listens on `127.0.0.1:8080`:

```sh
curl http://127.0.0.1:8080/healthz       # 200 while the process runs
curl http://127.0.0.1:8080/readyz        # 200 if the database answered its last check, at most a second ago; 503 otherwise
curl http://127.0.0.1:8080/openapi.json  # the API description
curl http://127.0.0.1:8080/robots.txt    # what the hub asks of crawlers
```

Every error response is an RFC 9457 problem details object (`application/problem+json`). An error that a module or the API builds as a problem keeps its `detail`. Any other error response, such as an unknown route or a body that does not parse, becomes a problem with only the status and its standard title. The API never sends the original error body. Every response carries an `x-request-id` header. The API keeps a valid incoming `x-request-id` and generates one otherwise. A response that sets no `Cache-Control` header gets `Cache-Control: no-store`, errors from the API's own limits and timeout included. A route that may be cached sets its own header, as the public profile reads do: `public, no-cache` for a profile found, so a cache asks again before each use, and `public, max-age=60` for not found. What a reading pass opened, and a read refused for want of one, is `no-store`.

Both processes read their settings from environment variables:

| Variable | Default | Used by | Meaning |
|---|---|---|---|
| `DATABASE_URL` | required | both | Postgres URL |
| `WS_DATABASE_POOL_SIZE` | `10` | both | Maximum database connections, 1 to 1000 |
| `WS_LOG_FORMAT` | `text` | both | `text`, or `json` for one JSON object per line |
| `RUST_LOG` | `info` | both | Log filter, for example `info,ws_api=debug` |
| `WS_HUB_ROOT_KEY_FILE` | required | ws-api | The hub root public key: a file of the 2593 bytes of the encoded ML-DSA-87 key, as `ws-rootkey generate` writes it. Its key id is the audience a signed request must name (section 10.2 of [the identity protocol](docs/protocol/identity.md)) |
| `WS_HUB_KEY_CERTIFICATES` | required | ws-api | The hub key certificates, as `ws-rootkey certify` writes them. Use one regular certificate file or a directory of regular certificate files. The loader accepts symbolic links to regular files and skips hidden entries and subdirectories when reading a certificate directory. It verifies the opened descriptor and reads at most the configured size limit plus one byte. The limit is 540,672 bytes, the largest envelope. Checked at start with the certificates the hub accepted before, and served at `GET /directory/hub-keys` |
| `WS_HUB_MEDIA_KEY_SEED` | required | ws-api | Secret seed of the hub media key, the ML-DSA-65 key that signs publication records (section 12.5 of [the post protocol](docs/protocol/posts.md)), 64 lowercase hex digits. Never shown in messages or logs. It needs a certificate for the media role. To rotate the key, start with a new seed and its certificate |
| `WS_HUB_DIRECTORY_KEY_SEED` | required | ws-api | Secret seed of the hub directory key, the ML-DSA-65 key that signs the directory's answers (section 6.1 of [the directory protocol](docs/protocol/directory.md)) and the headers of sealed account exports (section 10.9 of [the identity protocol](docs/protocol/identity.md)), 64 lowercase hex digits. Never shown. It needs a certificate for the directory role |
| `WS_HUB_GRANT_KEY_SEED` | unset; required with hosted storage | ws-api | Secret seed of the hub grant key, the ML-DSA-65 key that signs the upload grants and leases of hosted storage (section 3 of [the storage protocol](docs/protocol/storage.md)), 64 lowercase hex digits. Never shown. When set, it needs a certificate for the grant role, checked at start, and the directory serves that certificate. Must differ from `WS_HUB_MEDIA_KEY_SEED`. See "Hosted storage" below |
| `WS_HUB_FRANKING_KEY` | required | ws-api | Secret franking key, which tags each encrypted message so that a receiver can prove who sent it (section 12.2 of [the messaging protocol](docs/protocol/messaging.md)), 64 lowercase hex digits. Used for nothing else, never shown and never sent. It needs no certificate, because only the hub checks a tag. Keep a copy outside the hub: without it no message of its time can be reported. See "Changing the franking key" below |
| `WS_HUB_RETIRED_FRANKING_KEYS` | unset | ws-api | The franking keys before `WS_HUB_FRANKING_KEY`, and for a time the next one, separated by commas without spaces, 64 lowercase hex digits each. Secret. The hub tags nothing with them and accepts their tags. It does not start with a key that stands there twice or is the current one |
| `WS_DIRECTORY_PROVIDERS_FILE` | unset: no provider | ws-api | A JSON file of the storage providers the directory answers for: `{"providers": [{"identity_key": "<base64url>", "addresses": ["https://..."]}]}`. A provider listed twice is refused |
| `WS_FETCH_SOCKET` | unset: each process fetches itself | both | The Unix socket of the process that fetches from the addresses strangers name: for `ws-api` an organisation's website and people's storage nodes, for `ws-worker` the servers of distributors, which wake Android phones without Google. `deploy/setup.sh` sets it. Without it the hub makes these connections itself, and only its own check of the address keeps them off its private network. See [`ws-fetch`](crates/ws-fetch/README.md) |
| `WS_AVIF_SOCKET` | unset: smaller versions of photos are JPEG | ws-api | The Unix socket of the process that encodes the smaller versions of photos as AVIF, which takes about a third fewer bytes than JPEG. `deploy/setup.sh` sets it. Works only with hosted storage and with `WS_AVIF_DECODER_SOCKET`, which shows the hub what was encoded. A photo whose encoding fails gets JPEG versions. See [`ws-media`](crates/modules/media/README.md) |
| `WS_AVIF_DECODER_SOCKET` | unset: the hub takes no photo as AVIF | ws-api | The Unix socket of the process that decodes the photos that come as AVIF, so that the hub can check what they show, and the smaller versions that the hub has encoded. `deploy/setup.sh` sets it. Works only with hosted storage. Without it the hub refuses an AVIF with `media_type_not_supported`, people post JPEG, and smaller versions are JPEG. See [`ws-media`](crates/modules/media/README.md) |
| `WS_TRANSCODER_URLS` | unset: videos stay as uploaded | ws-api | The servers that make smaller versions of videos, each as `http://host:port` in the private network, separated by commas. [docs/deploy.md](docs/deploy.md) sets one up. Works only with hosted storage. A server that is away or fails holds up no post. The hub writes what a server returns to its temporary folder first, up to half a gigabyte for each job. See [`ws-media`](crates/modules/media/README.md) |
| `WS_API_LEGAL_TEXTS_DIR` | required for `ws-api` | both | The folder with the operator's legal texts, one file per document and language, such as `terms.de.md`. [What the operator must write](docs/legal-texts.md) gives the names, the format and the contents. The hub reads them once at start and does not start on a file it cannot read, or without a file for one of the five documents. `ws-worker` reads the same folder for the terms of people who give money. It starts without the setting, but not with `WS_STRIPE_KEY`: that needs a text for supporters in both processes. The word `none` is for development and tests: the hub then publishes no texts, records no acceptance of terms and logs a warning at start, and the app says that this server publishes none |
| `WS_API_SIGN_UP` | `invited` | ws-api | Who can create an account: `everybody`, `invited` or `nobody`. Signing in to an account that exists works in every case. With `invited`, a new account takes a code of `ws-api --invite USES DAYS`. See ["Who can create an account"](crates/modules/identity/README.md#who-can-create-an-account), and "Open the hub step by step" in [docs/deploy.md](docs/deploy.md) |
| `WS_API_VIDEO_STORIES` | `off` | ws-api | Whether the hub takes a video as a story: `on` or `off`. An app from before video stories refuses one as a whole and says that it cannot show it, so turn this on when the apps people use can show them. `off` refuses new ones; one that is published stays until it ends |
| `WS_API_HOSTING_PROVIDER` | unset: the cost page names none | ws-api | The name of the hosting provider, 1 to 80 characters, which the public cost page shows. With `WS_API_HOSTING_ENERGY_URL`, or neither |
| `WS_API_HOSTING_ENERGY_URL` | required with `WS_API_HOSTING_PROVIDER` | ws-api | The `https://` address where the provider itself says which energy its data centres run on. The cost page links it as the provider's statement. The hub does not check what it says |
| `WS_API_STORED_GB_MONTH_PRICE` | unset: no estimate | ws-api | What keeping 10^9 bytes for 30 days costs you, from your provider's price list, as a decimal in the currency of the cost ledger, such as `0.044`: below 1000, at most 6 digits after the point. Everybody can read it. The app multiplies it with an account's usage for "Your footprint". With `WS_API_SERVED_GB_PRICE`, or neither |
| `WS_API_SERVED_GB_PRICE` | required with `WS_API_STORED_GB_MONTH_PRICE` | ws-api | What serving 10^9 bytes costs you, written the same way. `0` if your provider includes the traffic |
| `WS_API_SERVERS_WATTS` | unset: nothing about electricity | ws-api | What all your servers take at any moment, in watts, with their disks, the backups and the cooling: two whole numbers such as `5-40`, the first for servers with nothing to do and the second for servers at their limit. The public cost page shows it. "Electricity for the public pages" in [docs/deploy.md](docs/deploy.md) says how to work it out. With `WS_API_STORED_TB_MONTH_WATT_HOURS`, or neither |
| `WS_API_STORED_TB_MONTH_WATT_HOURS` | required with `WS_API_SERVERS_WATTS` | ws-api | What keeping 10^12 bytes for 30 days takes, in watt-hours, with every copy, the backup and the cooling, written the same way, such as `1000-10000`. The app multiplies it with an account's storage for "Your footprint" |
| `WS_API_MEDIA_RELAY` | `off` | ws-api | Whether viewers get the photos, videos and sounds on people's own computers through the hub: `on` or `off`. With `on` whoever runs such a computer never sees a viewer's address, and the hub pays for the traffic, which counts for the author. With `off` the app asks before it loads from one. See "The relay" in [decision 0005](docs/decisions/0005-connect-a-node.md) |
| `WS_API_STORAGE_NODES` | `off` | ws-api | Whether people connect computers of their own, and their new photos go there: `on` or `off`. `off` connects nobody new and sends new photos to hosted storage. Photos on computers that are connected stay, their leases are renewed, and their owners can give a new address or disconnect. Works only with hosted storage. "Photos on people's own computers" in [docs/deploy.md](docs/deploy.md) says what must be true before, and which of the hub and the app goes first |
| `WS_API_AUDIENCE` | the root key's key id | ws-api | Optional. If set, it must be the key id of the hub root key, 64 lowercase hex digits, or the server does not start |
| `WS_API_ADDR` | `127.0.0.1:8080` | ws-api | Address to listen on. Use `0.0.0.0:8080` in a container |
| `WS_API_BODY_LIMIT_BYTES` | `2097152` | ws-api | Largest request body. The default leaves room for a commit to an encrypted group with its welcome, up to 1.8 MiB. A larger `Content-Length` gets 413 at once. Without `Content-Length`, reading past the limit fails: handlers that buffer the body answer 413, and a handler that streams the body itself gets the error and chooses the response. A handler that never reads its body is not stopped, because the limit only bounds what the server buffers |
| `WS_API_REQUEST_TIMEOUT_SECS` | `30` | ws-api | Time limit per request. Slower ones get 503. Clients assume at most 30 seconds when they give up a request that got no answer (`HUB_REQUEST_TIMEOUT_SECS` in `packages/crypto/src/publish.ts`). A larger value lets such a request still land afterwards |
| `WS_API_SHUTDOWN_TIMEOUT_SECS` | `20` | ws-api | Time in-flight requests get to finish on shutdown |
| `WS_API_TRUSTED_PROXY_HOPS` | `0` | ws-api | How many proxies in front of the hub append the address they got the connection from to `X-Forwarded-For`, 0 to 16. With 0 the header is ignored and the rate limit counts by the peer address. See "Rate limits" below before you change it |
| `WS_API_RATE_LIMIT_MAX_KEYS` | `100000` | ws-api | Most keys each of the three rate limit tables (clients, accounts, the bytes of accounts) holds, 1000 to 10000000, split over up to 32 shards as "A full table" below says. A key is one class for one client address, IPv6 prefix or account, or one encrypted group an account sends to |
| `WS_API_RATE_LIMIT_MESSAGING_KIB` | `32768/86400` | ws-api | How much one account may send into encrypted groups, in KiB of request bodies: `<KiB>/<seconds>`, KiB 1 to 1000000 and seconds 1 to 86400, or `off`. See "What an account puts into queues" below |
| `WS_API_RATE_LIMIT_<CLASS>` | see "Rate limits" | ws-api | The budgets of one rate limit class, with the class name in upper case, such as `WS_API_RATE_LIMIT_PROFILE_WRITE=client=6000/60,account=10/600`. Each budget is `<requests>/<seconds>`, requests 1 to 1000000 and seconds 1 to 86400, or `off`. A budget the value leaves out keeps its default, and a plain `off` turns both off. An `account=` budget for a class whose routes never spend one stops the start. The class `own_keys` takes `device=` in place of `account=` |
| `WS_STAFF_FIRST_OWNER_KEY` | unset | ws-api | The staff key of the first owner: the encoded ML-DSA-65 verifying key in base64url without padding, as an account's device key is encoded. Public. At start the hub enrols it as an owner while it has no staff member, and changes nothing once any exists. On every start while its key is a staff key, also once revoked, it logs that key's staff id, which the owner signs with. See [the staff module](crates/modules/staff/README.md) |
| `WS_WEB_PUSH_KEY` | unset: no web push | both | Secret private key of the ES256 key pair that browsers' push services and the distributors on Android phones know the hub by: 64 lowercase hex digits, such as `openssl rand -hex 32` prints. The same value in both processes: `ws-api` gives browsers and distributors its public half, `ws-worker` signs with it. Without it, the hub says so once at its start and refuses a browser or a distributor that registers. A new key ends the push of each of them until the app opens again there. Never shown in messages or logs. See [`ws-web-push`](crates/ws-web-push/README.md) |
| `WS_WEB_PUSH_CONTACT` | required with `WS_WEB_PUSH_KEY` | both | Where a push service or a distributor's server reaches the operator about the hub's pushes: a `mailto:` or `https://` address. Each push shows it to the service |
| `WS_APPLE_PUSH_KEY` | unset: no push to iPhones | both | Secret: the `.p8` key file from Apple in base64 on one line, as `base64 -w0` prints it. With it, the next three are required, and the same values in both processes. A part of these settings, or one that does not parse, stops the start with a message that names the setting. Without any, the hub refuses an iPhone that registers; each process logs at its start which devices it can wake. Never shown in messages or logs. [`ws-phone-push`](crates/ws-phone-push/README.md) says step by step where to get each value |
| `WS_APPLE_PUSH_KEY_ID` | required with `WS_APPLE_PUSH_KEY` | both | The id of that key, 10 characters |
| `WS_APPLE_PUSH_TEAM_ID` | required with `WS_APPLE_PUSH_KEY` | both | The id of the Apple developer team, 10 characters |
| `WS_APPLE_PUSH_TOPIC` | required with `WS_APPLE_PUSH_KEY` | both | The bundle id of the app, such as `org.example.app` |
| `WS_APPLE_PUSH_ENVIRONMENT` | `production` | both | `production` for an app from the App Store or TestFlight, `sandbox` for one that Xcode installed |
| `WS_GOOGLE_PUSH_SERVICE_ACCOUNT` | unset: no push to Android phones | both | Secret: the JSON key file of a Google service account in base64 on one line, as `base64 -w0` prints it. The same value in both processes. One that does not parse stops the start with a message that names the setting. Without it, the hub refuses an Android phone that registers. Never shown in messages or logs. [`ws-phone-push`](crates/ws-phone-push/README.md) says step by step where to get it |
| `WS_STRIPE_KEY` | unset: no payments | both | Secret: a secret or restricted key of the Stripe account that takes the payments. The same value in both processes, as for every setting below. [`crates/ws-stripe`](crates/ws-stripe/README.md) says what to set at Stripe |
| `WS_STRIPE_WEBHOOK_SECRETS` | required with `WS_STRIPE_KEY` | both | Secret: the signing secrets of the two webhook endpoints at Stripe, separated by commas without spaces. With one alone the hub starts and warns, and refuses the events of the other endpoint |
| `WS_STRIPE_LIVE` | `off` | both | `on` with a live key, which moves real money. A live key without it, and a test key with it, stop the start. Decision [0006](docs/decisions/0006-money.md) lists what has to be done before |
| `WS_PAYMENTS_APP_URL` | required with `WS_STRIPE_KEY` | both | The web app, to which the payment provider sends a browser back, such as `https://app.example.org` |
| `WS_PAYMENTS_GIVER_CAP_CENTS` | `25000` | both | How many euro cents one account can give in 24 hours |
| `WS_PAYMENTS_RECIPIENT_CAP_CENTS` | `100000` | both | How many euro cents one account can get in 24 hours. Payments that somebody began and did not finish count, so set it well above the cap of a giver |
| `WS_PAYMENTS_RESERVE_CENTS` | `50000` | both | How many euro cents of the platform's own share stay with the provider, for refunds and disputes to come |
| `WS_PAYMENTS_ALSO` | unset: none | both | What is open besides one gift to a person: any of `organisations`, `projects`, `monthly`, `goals`, `platform`, which is support to the platform itself, and `supporters`, which are the public lists of who supports somebody, separated by commas without spaces. Each waits for an answer of its own in [decision 0006](docs/decisions/0006-money.md), `platform` for tax question 6 and lawyer question 14, `supporters` for lawyer question 15. What is not named does not begin: nobody can give it, the worker asks for no further month, nobody sets a goal or sees one of somebody else, and nobody reads such a list. What came in before is still paid out. Taking a name out again ends each running monthly support of that kind before its next charge. The person who gives gets a notice, and the one who receives does not, so tell them first |
| `WS_PAYMENTS_PAYOUT_FROM_CENTS` | `2500` | both | From how many euro cents on a recipient's balance goes to their bank within the month. A smaller one goes 75 days after the payment |
| `WS_OPEN_VOICES` | `off` | both | Whether organisations have a voice: `on` or `off`. With `on` an owner can set one up, and people can follow an organisation. An account of an organisation is for good. With `off` again none gets one, those that have one publish nothing new, and nobody newly follows them. What they published stays, and goes with their page as before. The same value in both processes, as for the next two: `ws-worker` does not run beside a hub that opened something else, and says so. "Open the closed parts" in [docs/deploy.md](docs/deploy.md) has the order |
| `WS_OPEN_PROJECTS` | `off` | both | Whether a project can go public: `on` or `off`. With `off` again no further one does, and no post or story newly names one. One that is public stays so |
| `WS_OPEN_PAID_WORK` | `off` | both | Whether organisations pay for work, by the part or by the month: `on` or `off`. `on` needs the two above and `WS_STRIPE_KEY`, or neither process starts. The questions in section 12 of [decision 0011](docs/decisions/0011-collaborations.md) need their answers first. With `off` again nobody agrees on a price or pays, and each partnership ends before its next charge. What was paid before still goes to whom it belongs |
| `WS_SHIELD_USER` | unset: no list is asked | ws-api | The user name that Shield by Project Arachnid gave the operator. With it, the hub asks Shield about each picture that somebody uploads from then on, and not about those already published. Only fingerprints of the picture go out. A match hides the post or the story until a person decided. Needs hosted storage. See [`ws-shield`](crates/ws-shield/README.md) |
| `WS_SHIELD_PASSWORD` | required with `WS_SHIELD_USER` | ws-api | Secret: the password to it. Never shown in messages or logs |
| `WS_REVIEWER_URL` | unset: comments wait | ws-worker | Base URL of the comment reviewer's model server, such as `http://127.0.0.1:8000`, without `/v1`. The worker asks it at `/v1/chat/completions`, the chat completions API that vLLM, llama.cpp's server and Ollama serve (see `crates/ws-reviewer-http`). Plain `http` only. The worker sends the comment text and the token unencrypted: keep the model server on the same host or a private network, or end TLS in a proxy on the worker's host. Without it, the worker hands no reviewer in and comments wait |
| `WS_REVIEWER_MODEL` | required with `WS_REVIEWER_URL` | ws-worker | The model's name, as the server knows it |
| `WS_REVIEWER_TOKEN` | unset | ws-worker | Optional bearer token the model server asks for. Never shown in messages or logs |
| `WS_REVIEWER_CONCURRENCY` | `10` | ws-worker | How many reviews one worker asks the model server for at once, 1 to 10. A server without a GPU should start at 1: a review that takes longer than 30 seconds, waiting for its turn included, has failed |
| `WS_MAIL_HOST` | none | ws-worker | The server of the mail provider that takes the hub's emails, such as `mail.example.org`. Without any `WS_MAIL_` setting the hub sends none. With one of them, every other without a default has to be there, `WS_HUB_EMAIL_KEY` too, or the worker does not start (see [`ws-mail`](crates/ws-mail/README.md)) |
| `WS_MAIL_PORT` | `587` | ws-worker | Its port, one that starts in the clear and takes `STARTTLS`. The worker refuses 25 and 465: the first is for mail between providers, and on the second TLS comes first |
| `WS_MAIL_USER` | required with `WS_MAIL_HOST` | ws-worker | The name with which the hub signs in to the provider |
| `WS_MAIL_PASSWORD` | required with `WS_MAIL_HOST` | ws-worker | The password for it. A secret |
| `WS_MAIL_FROM` | required with `WS_MAIL_HOST` | ws-worker | The address the hub's emails come from, without a name. Mails that cannot be delivered come back to it |
| `WS_MAIL_APP_URL` | required with `WS_MAIL_HOST` | ws-worker | The web app, such as `https://app.example.org`, for the link in the mail about a way back that runs. `keys.sh` writes it from `APP_HOST` |
| `WS_MAIL_PER_DAY` | `1000` | ws-worker | The most codes the hub sends in a day, 1 to 1,000,000. The mails that say that no account has an address, or that it opens no way back, get a tenth of it for themselves. Notices about an account do not count. `check.sh` says so when it is reached |
| `WS_HUB_EMAIL_KEY` | unset: no email addresses; required with `WS_MAIL_HOST` | both | The key that seals the email addresses of accounts, finds them again and makes the codes, 64 lowercase hex digits. A secret. The same value in both processes. With it `ws-api` takes addresses, so set it only where `ws-worker` can send. Keep a copy outside the hub and apart from the backups of the database: without it every address is lost, and with both everybody can read them |
| `WS_REPORTER_CONTACT_DAYS` | `184` | ws-worker | How many days the name and email address in a report of illegal content stay after the last decision about it, 184 to 3650. They stay longer while a complaint is open. State the number in the privacy statement (see [What the operator must write](docs/legal-texts.md)) |

### Changing the franking key

Put the old key into `WS_HUB_RETIRED_FRANKING_KEYS`, beside those already there, a new one into `WS_HUB_FRANKING_KEY`, and start the hub again. On servers that `deploy/` set up, [the commands in docs/deploy.md](docs/deploy.md#change-the-franking-key) do it.

With several API processes that restart one after the other, do it in two rounds, or a process that has not restarted yet refuses the tags of one that has:

1. Add the new key to `WS_HUB_RETIRED_FRANKING_KEYS` and restart every process. Each accepts its tags now.
2. Swap the two: the new key into `WS_HUB_FRANKING_KEY`, the old one into `WS_HUB_RETIRED_FRANKING_KEYS`. Restart every process.

A key that leaked goes out of both settings: whoever has it can make a tag for any sender and any time, so no message of its time can be proven any more. Stop every process that has it before you start one with the new key. A process that goes on with it accepts forged tags, and tags new messages that nobody can report later.

- **The hub does not start without a franking key.** Rejected: refusing messages alone, which hides the mistake until somebody writes one, and taking them without a tag, which nobody could ever report.
- **A tag does not say which key made it. The hub tries each key it has.** One try is two hashes. Rejected: the id of the key beside each tag, one more field that every device has to keep, and a choice by the time of the message, which needs a second setting that can be wrong.
- **The hub accepts as many retired keys as the setting lists, for as long as it lists them.** A device may keep a message for years. Rejected: a single retired key, as for the grant key, with which the second change ends every report of older messages, and an end date for a key, which does not stop a thief, who can date a tag back.

### Cross-origin requests

A web page on any origin may call the hub's API. Every answer of the API carries `Access-Control-Allow-Origin: *` and `Access-Control-Expose-Headers: Date, Location, Retry-After, WWW-Authenticate, Allow, X-Request-Id`, whatever the request's `Origin`, and none carries `Access-Control-Allow-Credentials`. That covers the routes' answers and every answer the API's own layers build: problems, the rate limiter's 429, the body limit's 413, the timeout's 503, the 404 for an unknown path, the 405 for a method a path does not have, the probes and `/openapi.json`. `bins/ws-api/src/cors.rs` holds the two layers.

A page reads the headers the Fetch standard always lets it read, such as `Content-Type`, and the exposed ones: `Date`, against which a client can correct its clock before it signs (section 13 of [the identity protocol](docs/protocol/identity.md)), `Location` of a created record, `Retry-After` of a 429 or a refusal that says when to try again, `WWW-Authenticate` of a refused signature, `Allow` of a 405, and `X-Request-Id`. The app does not correct its clock against `Date` yet; `abandonPost` of `packages/crypto` reads it to tell whether a text post sent without an answer can still be published.

A CORS preflight, `OPTIONS` with `Access-Control-Request-Method`, is answered by the API:

- For a method the path has: 204 with `Access-Control-Allow-Methods` naming the path's methods (`HEAD` with `GET`), `Access-Control-Allow-Headers: whitespace-signature, content-type, whitespace-reading-pass, x-request-id` and `Access-Control-Max-Age: 7200`. The allowed headers are the ones a signed request carries beyond those a page may always send, as `ws_core::SIGNED_REQUEST_HEADERS` lists them, the [reading pass](crates/modules/identity/README.md#who-may-read-what-an-account-publishes) and the request id. A test fails when a signed request carries a header that list lacks: `a_signed_request_carries_only_headers_a_preflight_allows` in `bins/ws-api/tests/cors.rs` for the hub's test client, and `packages/crypto/test/cors.hub.test.ts` for the requests the JS client makes there. The 204 also carries `Allow` with the same methods, which the router adds to its answer to `OPTIONS`.
- For a method the path does not have: the 405 problem with `Allow` that a request with that method gets. For a path the API does not have: the 404 problem. Either fails the preflight, so the browser reports a CORS error and does not send the request.
- A plain `OPTIONS` without `Access-Control-Request-Method` is no preflight and gets the 405 it got before.

The hosted storage routes under `/hosted-storage` are mounted outside these layers and answer by section 3.4 of [the storage HTTP binding](docs/protocol/storage-http.md), with its own exposed headers and its own preflights; the API adds nothing to them. A connection over the provider's connection limit gets the binding's 503 with `Access-Control-Allow-Origin: *`, before the request is read. HTTP that the server cannot parse gets hyper's 400, 414 or 431 without CORS headers; a browser does not send it.

#### Decisions

- **`Access-Control-Allow-Origin: *`, the same for every origin, without credentials.** The hub authenticates a request by a signature made with a device key that lives in the calling page's own origin storage, never by a cookie or HTTP authentication, so a page of another site cannot make a signed request for a user, with or without CORS. The unsigned routes, the key directory, public profiles and posts, reservations and account creation, answer the same to anyone who can reach the hub, unless the request carries a reading pass, which a page of another site does not have, and any script outside a browser can call them already. The project is open source and the plan wants clients anyone can build, so a hub has no list of the clients it should serve. The storage binding uses `*` for the same reasons.
- **Rejected: a list of allowed origins from a setting, echoed with `Vary: Origin`.** It protects nothing a signature does not already protect, since only browsers enforce it. Every hub operator would have to keep a list of web clients, and a client nobody listed could not reach the hub. The hub would read and compare the `Origin` of each request. `Vary: Origin` on every answer would split each cached public profile into one entry per origin.
- **Rejected: both, with a setting that picks one.** Two policies to test and document for a protection that does not hold. It would stop one kind of abuse: with `*`, a site can make its visitors' browsers create accounts on the hub, spreading sign-ups over the visitors' addresses, which the address budget of account creation counts one by one. A sign-up through a visitor's browser still costs the site an ML-DSA-87 key and signature per account, made in that browser, and the same site can rent addresses directly. If this abuse shows up, a list for the account creation routes alone is the narrow answer.
- **Nothing about the viewer is kept.** The policy does not read `Origin` or `Referer`, and nothing CORS adds is logged or stored, so principle 3 holds as before. A page of another site can now make a visitor's browser read public profiles and posts. It could make the browser send those requests before, with an image or a form, and, for a hub it can reach itself, read the same answers through a server of its own; the hub sees such a request as it sees any other and keeps nothing that links it to the visitor.
- **No protection by network position.** A hub's unsigned answers are public by design, and with `*` any page a visitor opens can read them from wherever the visitor's browser can reach the hub, a private network or localhost included. Chromium asks the visitor before a public page reaches a private or loopback address, Firefox is rolling out the same, and Safari does not ask; the hub relies on none of this. Run a hub on a private network only for data that may be public. Browsers do not ask when the page and the hub share an address space, such as the app's dev server at `localhost` calling a hub at `localhost`.
- **`Access-Control-Max-Age: 7200`**, the most Chromium keeps (Firefox keeps up to a day). The methods of a path and the allowed headers change only with an upgrade of the hub, and a browser keeps a preflight per URL, so a shorter time mostly adds preflights. After an upgrade that adds a method or a header, a browser may take two hours to ask again for a URL it asked about. The storage binding uses 600 seconds; its answers are its own.
- **A preflight for a method or path the API does not have fails** with the 405 or 404 the request would get. We rejected answering every preflight with 204 and letting the real request fail: it would cost a second request for the same answer, and the 405 or 404 in the browser's console already names the cause.
- **An explicit list of exposed headers**, not `Access-Control-Expose-Headers: *`, which also works without credentials. The list says what a client may rely on, and a test checks it against a list of the headers the app reads, kept by hand in `bins/ws-api/tests/cors.rs`.
- **Own layers, not `tower-http`'s CORS layer.** The policy needs the matched route for the methods of a path, a 405 problem for other methods, and the rate limit class of preflights; a short layer of our own does that without a new feature of a dependency.

### What the hub and the app ask of crawlers

Whatever an account chose about who may read it, the hub and the app ask that nothing published here is used to train AI models. This asks and does not enforce: a program that ignores it reads whatever is open. What keeps content from programs without an account is the setting [who may read what an account publishes](crates/modules/identity/README.md#who-may-read-what-an-account-publishes). Search engines stay allowed: no rule names one, and there is no `User-agent: *`.

- `/robots.txt`, one file for both, `apps/mobile/public/robots.txt`, in the form of [RFC 9309](https://www.rfc-editor.org/rfc/rfc9309). A crawler reads it on each host, so the hub answers it too.
- A reservation of text and data mining, as [article 4(3) of Directive (EU) 2019/790](https://eur-lex.europa.eu/eli/dir/2019/790/oj) provides for: the header `tdm-reservation: 1` on every answer of the API and on every photo and other object that the hub's storage or a node run with `ws-node` serves, and the same in a `meta` element of the app's page. The form is the [TDM Reservation Protocol](https://w3c-cg.github.io/tdm-reservation-protocol/spec/) of a W3C community group. A storage node with other software may leave it out: the storage protocol does not ask for it.

The names in `robots.txt`, each from the page that says it is about training, and for `CCBot` from a paper that says so, read in December 2026:

| Name | Source |
|---|---|
| `__usage_ai-training` | One token for all who take part: [the Internet-Draft](https://datatracker.ietf.org/doc/draft-kelley-aipref-training-preference-signal/), which [Anthropic](https://support.claude.com/en/articles/8896518) says it began to honour, and which [Google](https://developers.google.com/search/blog/2026/10/ai-training-control) plans to |
| `AI2Bot` | [Ai2](https://allenai.org/crawler) |
| `Amazonbot` | [Amazon](https://developer.amazon.com/amazonbot) |
| `Applebot-Extended` | [Apple](https://support.apple.com/en-us/119829) |
| `CCBot` | [Common Crawl](https://commoncrawl.org/ccbot) names the token. Its archive trained models: 60% of the training mix of GPT-3 is Common Crawl, [table 2.2 of the paper](https://arxiv.org/abs/2005.14165) |
| `ClaudeBot` | [Anthropic](https://support.claude.com/en/articles/8896518) |
| `Google-Extended` | [Google](https://developers.google.com/crawling/docs/crawlers-fetchers/google-common-crawlers) |
| `GPTBot` | [OpenAI](https://developers.openai.com/api/docs/bots) |
| `meta-externalagent` | [Meta](https://developers.facebook.com/documentation/sharing/webmasters/web-crawlers) |
| `MistralAI-Training` | [Mistral](https://docs.mistral.ai/robots) |

#### Decisions

- **Only crawlers with a primary source that what they collect trains models.** Rejected: lists that others keep, whose entries we cannot check.
- **`CCBot` is in the file, though its operator speaks of an open archive and not of training.** The archive is what models were trained on. The cost: research that uses it will not find Whitespace either. Rejected: leaving the bot out of the file, which gives the content to everybody who trains on the archive.
- **The names beside the common token.** The draft can change, and only some operators have said that they read it. Rejected: the token alone.
- **The header and the `meta` element, not `/.well-known/tdmrep.json`.** They travel with each answer and win over the file. Rejected: a third place that says the same.
- **No `Content-Usage` line or header.** It is [a draft of the IETF](https://datatracker.ietf.org/doc/draft-ietf-aipref-attach/), and we found no crawler whose operator says that it reads it.

### Rate limits

Every route of the hub belongs to a rate limit class, and the module declares the class next to the route by wrapping its `routes!` in `ws_core::limited`. That also writes the class into the OpenAPI document as `x-whitespace-limit-class` and documents the 429 answer. The API refuses to start when a documented route has no class, and a test in `bins/ws-api/tests/rate_limit.rs` checks every route of the production registry, so a new route cannot go unlimited by accident. Another test sends a request to every documented route and reads back the class that counted it, so the router's paths and the documented paths cannot drift apart. A third gives every class with an account budget one request an hour and checks that every route whose 429 names the account refuses the second signed request of an account, so no route can take `UnspentSignedRequest` and forget to spend. The OpenAPI document, paths no route matches, methods a route does not have (405), a plain `OPTIONS` and undocumented routes count as the class `other`. A CORS preflight, `OPTIONS` with `Access-Control-Request-Method`, counts as the class `preflight` when its path matches a route, and as `other` when none does, so it never spends the budget of the route it asks about, and never an account's: a preflight carries no signature. A `HEAD` request counts as the `GET` it runs.

A class has two budgets, each a burst of `requests` refilled at `requests` per `seconds` (GCRA, a token bucket that stores one time per key):

- **Per client**, checked before the body is read and before any signature is verified. ML-DSA verification is costly, so a flood of requests that do not verify is refused for the price of a table lookup. The client is the peer address of the connection, or behind proxies the address they name, see below. An IPv4-mapped IPv6 address counts as the IPv4 address. An IPv6 address counts against its /64, its /56 and its /48: the /64 gets the class budget, the /56 4 times and the /48 16 times the class budget, each in its own bucket. A request is admitted only if all three admit it, and a refusal at one level spends none of them.
- **Per account**, or in the class `own_keys` per device key, for the classes whose routes verify a signature for an account, checked by `SignedRequest` once the signature verified, so nobody can spend another account's budget with requests that do not verify. The replay check of `SignedRequest` comes before the budget, so a replayed signed request cannot spend an account's budget. Device enrolment verifies its signature in its own way and has no replay check before it spends: it spends the budget after its own check, and only for a device key the account does not have yet, so a replayed enrolment spends nothing and is refused as `replayed`. The export checks the budget without spending it before it takes its own pool connection, a slot or a lock, so an account over budget costs only the signature check that every signed request costs, a device key read and a nonce record. It spends the budget only once it holds an export slot, so an export refused for another reason costs nothing. A class whose routes never spend an account budget refuses an `account=` setting at start.

A refusal is 429 with `Retry-After` in whole seconds and a problem with the code `rate_limited`. It does not say which budget refused. A request refused by its client budget costs nothing. A request refused by its account budget has spent one request of the client budget and, except for device enrolment, has used up its nonce, so the app always signs a retry anew. The 429 description of a route that is never signed, or whose class has no account budget, names only the client.

The numbers are chosen for two cases. A carrier address can carry thousands of users at once, so an address budget sized for one person locks all of them out. And one attacker can hold many addresses, so an address budget cannot stop probing, spam or sign-ups spread across many of them; where an account exists, the account budget limits each user, and the modules keep their own limits. So on every signed route the client budget is 6000/60, 100 requests a second per address and class: enough for a shared address, and low enough that one address cannot make the hub check more than that many signatures a second in a class. The public reads allow 50 or 100 a second per address, and account creation 100 per 10 minutes.

| Class | Routes | Per client | Per account | Why |
|---|---|---|---|---|
| `health` | `GET /healthz`, `GET /readyz` | off | | Probes come from the load balancer or orchestrator, often from the proxy's own address or without `X-Forwarded-For`. A client budget for them could be spent by other clients that count under the same key, and a refused probe takes the hub out of rotation. `healthz` does no work. `readyz` answers from a readiness check that ended at most one second ago and runs at most one `SELECT 1` at a time, in a task that a probe going away does not cancel, so a flood of probes costs at most one `SELECT 1` at a time, about one a second. Expose the probe paths only to the orchestrator, or set a budget if they must be public |
| `other` | `/openapi.json`, `/robots.txt`, unmatched paths, 405, `OPTIONS` | 600/60 | | Cheap answers. 10 a second per address leaves room for many users of one address and caps scanners |
| `preflight` | CORS preflights to a route's path | 6000/60 | | A browser sends one before each request with a signature, a JSON body or the method `PUT` or `DELETE`, to each URL it has not asked about in the last two hours, and a page that scrolls through posts and profiles asks about many URLs, so the budget matches the signed routes'. A preflight answer is as cheap as a 404. A flood of preflights from one address can use up this budget for everyone behind that address, which stops their browsers' cross-origin requests that need a new preflight, for at most a minute after the flood ends; the budgets of the routes, the accounts, native apps and pages served from the hub's own origin are untouched |
| `account_creation` | `POST /identity/reservations`, `POST /identity/accounts`, `POST /identity/email-requests`, `/recovery-accounts`, `/recovery-links`, `/recovery-links/stop`, `PUT /identity/accounts/{account}/recovery`, `POST /identity/accounts/{account}/recovery/codes`, `/recovery/finish` | 100/600 | | Each reservation is a row for 600 seconds and an ML-DSA-87 check follows. No account exists yet, so only the address counts. 100 per 10 minutes lets a carrier address sign up 10 users a minute, and is also how often one address can try an invitation code. One IPv6 /48 gets 16 times that, not 65536 times. An attacker with many IPv4 addresses gets 100 per address. Somebody who cannot sign in has no account to count either; the hub counts these requests for each email address too |
| `device_keys` | `POST /identity/accounts/{account}/certificates`, `/sign-outs` | 6000/60 | 10/3600 | Each verifies an ML-DSA signature. An enrolment of a device key the account does not have yet spends the account budget, 10 new devices an hour; a replayed enrolment spends nothing. Sign-outs are signed in the body and spend no account budget, so no budget can delay one |
| `own_keys` | `GET /identity/accounts/{account}/keys`, `GET` and `DELETE /identity/accounts/{account}/recovery`, `POST /identity/accounts/{account}/root-key-changes`, `/revocations`, `/deletion`, `GET` and `PUT /identity/backup-key`, `GET` and `PUT /identity/email`, `POST /identity/email/codes`, `GET` and `PUT /identity/openers`, `PUT /identity/openers/opened`, `PUT /identity/opener-request`, `DELETE /identity/opener-requests/{device}`, `DELETE /identity/earlier-backups/{root_key}`, `PUT /identity/receiving-key`, `PUT /identity/key-shares/{device}`, `DELETE /identity/key-shares`, `POST /organisations/{id}/root-key-changes` | 6000/60 | 60/60 | What the holder of an account needs to win against somebody who signed in with its recovery phrase, the key a device names for itself, and the keys of an organisation it passes on, one for each device that gets one. The second budget counts each device key that signs, not the account, so that the thief cannot use up the owner's. The setting calls it `device=`. 60 a minute reads the longest list, 4 pages, many times over |
| `approval_box` | `PUT /identity/approval-boxes/{name}/messages/{number}`, `DELETE /identity/approval-boxes/{name}` | 600/600 | | Each message is up to 12 KB that the hub keeps for 10 minutes. An approval sends at most four of these requests, so a school or a carrier address can approve 150 devices in ten minutes. An account budget would need a signature, which would tell the hub who approves whom; the enrolment that follows spends the account budget of `device_keys` |
| `approval_read` | `GET /identity/approval-boxes/{name}` | 6000/60 | | Two devices that wait for each other ask every two seconds. A class of its own, so that 200 waiting devices behind one address do not use up the budget for sending, and nobody's sending the budget for waiting. Each read is one index read, and a name is 256 bits to guess |
| `account_deletion` | `GET /identity/accounts/{account}/deletion` | 6000/60 | | The status is not signed. 100 a second per address lets a thousand apps of one shared address poll the status every 10 seconds |
| `account_export` | `POST /identity/accounts/{account}/export` | 6000/60 | 3/3600 | An export reads every record of the account. The four export slots and one export per account bound how many run at once, not how often one account starts one; three an hour leave room for a retry after a broken download. An export over budget is refused after its signature check and before it takes its own pool connection or a slot. Only an export that holds its slot counts, so 409 `export_in_progress`, 429 `export_busy` and 503 cost nothing |
| `handle_lookup` | `GET /profiles/{handle}`, `GET /profiles/by-account/{account}`, `GET /profiles/by-account`, `GET /organisations/{id}/page` | 3000/60 | | 50 a second per address serves the users of a carrier address opening profiles, and slows one address that walks the handle space. It cannot stop probing spread across many addresses. A list counts as one request for each account it names, so it is no cheaper way to collect profiles. A budget below 32 requests always refuses the longest lists |
| `profile_search` | `GET /profiles/search`, `GET /organisations/search`, `GET /projects/search` | 600/60 | | A search runs three statements and a common word sorts every match, so it costs more than a single handle lookup. 10 a second per address is enough for a person searching and stops one address from sorting the table faster |
| `post_search` | `GET /posts/search` | 300/60 | | A page of posts with what verifies them, chosen among up to 1000 matches: the most costly unsigned read. 5 a second per address is enough for people searching. A class of its own so that a search does not use up the budget for reading posts |
| `profile_write` | `PUT` and `DELETE /profiles/me`, `PUT` and `DELETE /media/pictures/{page}` | 6000/60 | 10/600 | A 409 tells whether a handle is taken or held, so writes are probes. 10 tries per account, then one a minute, is enough to pick a handle. Many accounts can still probe together |
| `account_read` | `GET /profiles/me`, the `GET` routes of `/social`, `GET /identity/readers`, `GET /identity/reading-pass`, `GET /identity/receiving-keys`, `GET /identity/key-shares`, `GET /identity/voice-key`, `GET /identity/root-key-changes`, `GET /media/manifests/{manifest_id}`, `GET /media/nodes`, `GET /media/scans/{media_type}/{content_id}`, `GET /media/backups`, `GET /media/backups/{device_key_id}`, `GET /costs/usage`, `GET /comments/{comment_id}`, `GET /comments/withheld/{comment_id}`, `GET /comments/mine`, `GET /comments/by-post/{post_id}/hidden`, `GET /comments/by-post/{post_id}/in-project`, `GET /moderation/statements`, `GET /moderation/held`, `GET /moderation/disclosures`, `GET /moderation/reports`, `GET /posts/withheld/{post_id}`, `GET /posts/own`, `GET /posts/by-project/{project}`, `GET /posts/{post_id}/in-project`, `GET /posts/{post_id}/publisher`, `GET /posts/collections/mine`, `GET /posts/{post_id}/collections`, `GET /stories/{story_id}/publisher`, `GET /stories/by-project/{project}`, `GET /stories/by-device/{device}`, `GET /notifications/mine`, `GET /notifications/push`, `GET /organisations/{id}`, `GET /organisations`, `GET /organisations/{id}/invitations`, `GET /organisations/{id}/drafts`, `GET /organisations/{id}/drafts/{draft}`, `GET /organisations/{id}/members`, `GET /organisations/{id}/shown-members`, `GET /organisations/of/{account}`, `GET /organisations/invitations`, `GET /projects/{id}`, `GET /projects`, `GET /projects/{id}/members`, `GET /projects/{id}/invitations`, `GET /projects/invitations`, `GET /projects/{id}/named`, `GET /projects/named`, `GET /messaging/key-packages`, `GET /payments/onboarding`, `GET /payments/recipients/{account}`, `GET /payments/support/{id}`, `GET /payments/support`, `GET /payments/received`, `GET /collaborations/requests-from`, `GET /collaborations/reach/{account}`, `GET /collaborations/requests/sent`, `GET /collaborations/requests/received`, `GET /collaborations/requests/ended`, `GET /collaborations/requests/{id}/terms`, `GET /collaborations/requests/{id}/thread`, `GET /collaborations/requests/{id}/parts`, `GET /collaborations/requests/{id}/partnership`, `GET /collaborations/partnerships/{account}`, `GET /collaborations/requests/{id}/drafts/{draft}`, `GET /collaborations/directory`, `GET /collaborations/directory/entry`, `GET /media/member-pictures/{page}/{content_id}` | 6000/60 | 120/60 | Cheap reads of one's own records that the app makes as screens open, two a second per account |
| `push_target` | `PUT` and `DELETE /notifications/push`, `PUT /notifications/push/news`, `PUT /notifications/push/messages`, `PUT /notifications/push/quiet-hours` | 6000/60 | 20/3600 | A device registers when its app opens for the first time and when its address changes. 20 an hour covers several devices, retries and a person who changes when they want news or messages and when neither |
| `follow` | `PUT` and `DELETE /social/following/{account}`, `DELETE /social/followers/{account}` | 6000/60 | 60/600 | Follows change the graph and publish events inside the hub. 60, then one every 10 seconds, covers following friends after sign-up and stops follow spam from one account |
| `block` | `PUT` and `DELETE /social/blocks/{account}`, `PUT /identity/readers`, `PUT /collaborations/requests-from` | 6000/60 | 60/600 | A block or a change of who may read an account or ask it to work together costs what a follow costs. A class of its own because a suspended account may do all three and not follow |
| `like` | `PUT` and `DELETE /social/post-likes/{post_id}`, `PUT` and `DELETE /social/story-likes/{story_id}` | 6000/60 | 120/600 | A like writes two rows and sends no event. 120, then one every 5 seconds, covers liking while scrolling a feed, whose pages come at most one a second, and bounds the rows one account adds |
| `view` | `POST /posts/views`, `POST /stories/views` | 6000/60 | 300/600 | A report names up to 50 posts or stories and adds one to a number for each. The app collects them and sends them half a minute after the first, or earlier once 50 are waiting or when it leaves the front, one report for posts and one for stories, so 300 in ten minutes leaves room for several devices of an account |
| `post_write` | `PUT` and `DELETE /posts/{post_id}`, `PUT /posts/{post_id}/pages`, `DELETE /posts/{post_id}/pages/{page}`, `PUT /posts/{post_id}/topic`, `PUT /posts/{post_id}/area`, `PUT /posts/collections/mine`, `PUT /posts/{post_id}/collections`, `PUT` and `DELETE /stories/{story_id}`, `DELETE /stories/{story_id}/pages/{project}`, `DELETE /stories/{story_id}/mention`, `PUT` and `DELETE /organisations/{id}/drafts/{draft}` | 6000/60 | 30/600 | Each publication verifies a signature and is signed by the hub media key. 30, then one every 20 seconds per account. A post or a story of an organisation counts for the member and for the organisation |
| `post_read` | `GET /posts/{post_id}`, `GET /posts/by-account/{account}`, `GET /posts/highlights/{account}`, `GET /posts/explore`, `GET /posts/collections`, `GET /posts/collections/{id}`, `GET /posts/by-topic/{topic}`, `GET /posts/areas`, `GET /posts/by-area/{area}`, `GET /comments/by-post/{post_id}`, `GET /stories/by-account/{account}`, `POST /moderation/open-reports/state` | 6000/60 | | Public reads that a scrolling viewer makes many of, without signing in. 100 a second per address serves many viewers of one carrier address |
| `picture_read` | `GET /media/pictures/{page}/{content_id}` | 12000/60 | | A page of a feed shows up to 50 authors, each with a picture that the app fetches once a screen and a browser keeps for five minutes. A class of its own, with twice the budget of `post_read`, so that the faces of several people behind one address reading a feed do not use up the budget for reading posts |
| `feed` | `GET /posts/feed`, `GET /stories/following` | 6000/60 | 60/60 | One page a second per account, with a burst for fast scrolling. The story row is read with the feed and shares its budget |
| `key_directory` | every `GET /directory/...`, `POST /identity/account-lookups`, `POST /identity/opener-lookups`, `GET /storage/v1/providers/{provider_id}/delistings` | 6000/60 | | A viewer checks the keys of every author it shows, so a shared address needs many. A sign-in makes one lookup and two of these reads; the lookup is one index read, and trying root keys is guessing 256 bits at any rate. The directory also caps the lookups that run at once (503 `busy`) and caches signed answers; this budget caps one address on top. A list of accounts counts as one request for each, and a budget below 32 requests always refuses the longest lists. A storage provider polls its delist list about once a minute |
| `media_grant` | `POST /media/grants`, `POST /media/attachments` | 6000/60 | 120/600 | The media module allows an account at most 64 unexpired grants, each at least 900 seconds long, but counts only the grants it issues. The account budget also bounds the requests it refuses, each a signature check and a database read: 120, then one every 5 seconds |
| `media_manifest` | `PUT` and `DELETE /media/manifests/{manifest_id}`, `DELETE /media/attachments/{content_id}`, `PUT /media/backups`, `PUT` and `DELETE /media/backups/{device_key_id}`, `PUT /media/scans/{media_type}/{content_id}`, `POST` and `DELETE /media/nodes` | 6000/60 | 30/600 | A registration verifies the manifest signature, fetches every object without a kept verdict and scans it with ws-imaging. A connect holds its request open for up to 20 seconds while the hub checks the node; the module allows one at a time and 3 failed ones a day per account |
| `media_relay` | `GET /media/relay/{post_or_story_id}/v1/objects/{object_id}`, `GET /media/relay-for-members/{post_or_story_id}/v1/objects/{object_id}`, `GET /media/previews/{post_or_story_id}/{object_id}`, `GET /media/previews-for-members/{post_or_story_id}/{object_id}` | 1200/60 | 300/60 | Each can fetch a photo or a few seconds of a video from somebody's own computer and sends it on, some MB of traffic. 5 a second for each person and 20 for a shared address cover scrolling a feed, and a player asks about every six seconds. A class of its own so that photos do not use up the budget for reading posts |
| `cost_read` | `GET /costs/months`, `GET /payments/platform`, `GET /moderation/transparency` | 600/60 | | The cost page reads one page of months as it opens and asks whether the platform takes support. The answer with the months may be cached for an hour; the transparency numbers hold one row a year and may be cached for five minutes, so 10 a second per address is plenty for a shared address. Each read sums the entries of at most 120 months in the database and reads one row per month, category, day and kind |
| `legal_read` | `GET /legal/{document}/{language}`, `GET /identity/sign-up` | 600/60 | | The operator's legal texts and who can create an account, from memory. The welcome screen reads the terms and the latter, and each page reads one text, and the legal texts other than the terms may be cached for five minutes, so 10 a second per address is plenty for a shared address |
| `comment_write` | `PUT` and `DELETE /comments/{comment_id}` | 6000/60 | 20/600 | Each comment sent verifies a signature, is signed by the hub media key and costs a call to the reviewer, the hub's main cost per comment. 20, then one every 30 seconds per account, covers a lively conversation and bounds what one account costs in reviews. A retried send of a comment the hub holds costs no review but spends the budget, and so does a refused one |
| `comment_hide` | `PUT` and `DELETE /comments/{comment_id}/hidden`, `PUT` and `DELETE /comments/{comment_id}/pinned`, `PUT` and `DELETE /comments/by-post/{post_id}/closed` | 6000/60 | 120/600 | A post's author hiding a comment, showing it again, pinning one, or toggling the comments switch changes one row and costs no review. 120, then one every 5 seconds, lets an author clear a pile of comments under a post without spending the budget for writing comments |
| `staff` | every `GET`, `POST`, `PUT` and `DELETE /staff/...`, `GET /moderation/cases`, `GET /moderation/cases/{case_id}`, `GET /moderation/cases/{case_id}/post`, `GET /moderation/cases/{case_id}/images/{content_id}`, `GET /moderation/cases/{case_id}/previews/{content_id}`, `GET /moderation/cases/{case_id}/comment`, `POST /moderation/cases/{case_id}/crime-reports`, `GET /moderation/cases/{case_id}/story`, `GET /moderation/cases/{case_id}/profile`, `GET /moderation/cases/{case_id}/organisation`, `GET /moderation/cases/{case_id}/project`, `GET /moderation/cases/{case_id}/request`, `GET /moderation/cases/{case_id}/messages`, `GET /moderation/cases/{case_id}/messages/{message_id}/photo`, `POST /moderation/cases/{case_id}/decision`, `POST /moderation/cases/{case_id}/suspension-end`, `POST /moderation/cases/{case_id}/take-back`, `GET` and `POST /moderation/information-orders`, `POST /moderation/information-orders/{order_id}/answer`, `POST /moderation/information-orders/{order_id}/silence`, `POST /moderation/information-orders/{order_id}/tell`, `GET` and `POST /moderation/orders`, `POST /moderation/orders/{order_id}/answer`, `POST /moderation/orders/{order_id}/end`, `POST /moderation/orders/{order_id}/silence`, `GET /moderation/complaints`, `POST /moderation/complaints/{complaint_id}/decision`, `GET` and `POST /moderation/transparency/{year}`, `GET` and `POST /costs/entries`, `GET /payments/cases`, `GET /payments/cases/{id}`, `POST /payments/cases/{id}/actions`, `GET /posts/staff/collections`, `PUT` and `DELETE /posts/staff/collections/{id}`, `GET /posts/staff/candidates/{post_id}`, `GET /collaborations/objections`, `GET /collaborations/objections/{id}`, `POST /collaborations/objections/{id}/decision` | 600/60 | | Staff requests, signed by staff keys. Staff are not accounts, so the budget is spent against the client address alone. A handful of staff make few requests, so 10 a second per address leaves room for an office behind one address and bounds the signature checks one address can cause |
| `report` | `POST /moderation/reports`, `POST /moderation/appeals`, `POST /moderation/complaints` | 6000/60 | 10/3600 | Each report, appeal or complaint is a row a moderator reads. A person reports a few posts a day at most; 10, then one every 6 minutes per account, leaves room for a bad day and stops one account from flooding the queue. A repeated report of the same post spends the budget too |
| `open_report` | `POST /moderation/open-reports`, `POST /moderation/open-reports/complaint` | 10/3600 | | A report without an account and a complaint with its code have no account to count against, so the client address gets the budget an account has for both. People behind one carrier address share it |
| `organisation_write` | `POST /organisations`, `PUT` and `DELETE /organisations/{id}`, `PUT /organisations/{id}/legal-notice`, `PUT /organisations/{id}/website`, `DELETE /organisations/{id}/website/verification`, `PUT /organisations/{id}/voice-key/approval`, `POST /organisations/{id}/voice-key/revocations` | 6000/60 | 10/600 | Creating an organisation inserts rows and locks the caller's standing, and its name, legal notice, website and voice key change rarely, as does its end. 10, then one a minute, is enough for anyone and bounds the rows one account adds. A class of its own so creating organisations does not stop the person from editing their profile |
| `website_check` | `POST /organisations/{id}/website/check` | 6000/60 | 10/600 | Each check makes the hub fetch a file from a website the caller named and ask its DNS for a record. 10, then one a minute, is enough to correct a file and bounds the requests one account sends to others through the hub. The organisations module also starts at most one check a minute for one organisation |
| `project_write` | `POST /projects`, `PUT /projects/{id}`, `POST /projects/{id}/archive`, `PUT` and `DELETE /projects/{id}/publication`, `PUT /projects/{id}/fund` | 6000/60 | 10/600 | Creating a project inserts rows and locks the caller's standing, the same cost as creating an organisation. Its name and description change rarely, and publishing and archiving one happen once. A class of its own so creating projects does not stop the person from creating organisations |
| `invitation_write` | `POST /organisations/{id}/invitations`, `DELETE /organisations/{id}/invitations/{invitation_id}`, `POST /organisations/{id}/invitations/{invitation_id}/accept`, `PUT /organisations/{id}/members/{account}`, `PUT /organisations/{id}/membership`, `DELETE /organisations/{id}/members/{account}`, `POST /organisations/{id}/leave`, `POST /projects/{id}/invitations`, `DELETE /projects/{id}/invitations/{invitation_id}`, `POST /projects/{id}/invitations/{invitation_id}/accept`, `PUT /projects/{id}/members/{account}`, `DELETE /projects/{id}/members/{account}`, `POST /projects/{id}/leave`, `PUT /projects/{id}/named/{account}`, `DELETE /projects/{id}/named/{account}`, `POST /collaborations/requests`, `POST /collaborations/requests/{id}/accept`, `POST /collaborations/requests/{id}/decline`, `DELETE /collaborations/requests/{id}`, `POST /collaborations/requests/{id}/terms`, `POST /collaborations/requests/{id}/signatures`, `PUT /collaborations/requests/{id}/thread/people/{account}`, `DELETE /collaborations/requests/{id}/thread/people/{account}`, `POST /collaborations/requests/{id}/drafts`, `POST /collaborations/requests/{id}/drafts/{draft}/approval`, `POST /collaborations/requests/{id}/drafts/{draft}/changes`, `POST /collaborations/requests/{id}/drafts/{draft}/figures`, `POST /collaborations/requests/{id}/parts/return`, `POST /collaborations/requests/{id}/objections`, `POST /collaborations/requests/{id}/objections/answer`, `POST /collaborations/requests/{id}/partnership/end`, `POST /collaborations/requests/{id}/partnership/confirm`, `PUT /collaborations/requests/{id}/partnership/page`, `PUT` and `DELETE /collaborations/directory/entry`, `PUT` and `DELETE /projects/{id}/fund/entries/{entry}` | 6000/60 | 60/600 | Inviting, accepting, declining or withdrawing invitations and changing, removing or leaving memberships, the same with requests to work together, writing and signing their terms, adding people to their thread, and joining and leaving the directory, insert or delete rows and lock the caller's standing. 60, then one every 10 seconds per account, is enough for an admin who invites a team at once. A class of its own so the team invite does not compete with the 10 of organisation creation |
| `key_package_publish` | `POST /messaging/key-packages`, `DELETE /messaging/key-packages` | 6000/60 | 100/3600 | Publishing and deleting MLS key packages. Each publish verifies the key package's MLS signature and certificate. 100 requests an hour for all devices of an account together, where the protocol asks for 100 per device (messaging section 13.1) |
| `key_package_fetch` | `GET /messaging/key-packages/{account}` | 6000/60 | 50/3600 | Fetching another account's key packages to start a conversation. Each fetch consumes one regular package per device. 50 per hour per account is the protocol's limit (messaging section 13.1) |
| `payment_setup` | `POST /payments/onboarding`, `POST /payments/onboarding/link` | 6000/60 | 10/600 | Each request makes up to three calls to the payment provider, which limits the hub as a whole. 10, then one a minute, is enough to go to the provider's pages and come back a few times |
| `support_write` | `POST /payments/support` | 6000/60 | 10/600 | Each request makes up to two calls to the payment provider. 10, then one a minute, is enough to give to a few people and to repeat a request whose answer got lost |
| `group_create` | `POST /messaging/groups` | 6000/60 | 10/3600 | Creating an encrypted group. The hub parses the group and verifies each added device. 10 per hour per account is the protocol's limit (messaging section 13.1) |
| `group_commit` | `POST /messaging/groups/{group}/commits`, `POST /messaging/groups/{group}/leave` | 6000/60 | 10/60 | Changing an encrypted group, or leaving it. Each commit makes every member process it, and the hub parses up to 1.5 MB. 10 a minute for all groups of an account together, where the protocol asks for 10 per group (messaging section 13.1) |
| `message_send` | `POST /messaging/groups/{group}/messages` | 6000/60 | 300/60 | Sending a message to an encrypted group, which the hub puts into up to 99 queues. An account spends at most a fifth of its budget on one group: 60 a minute to a group and 300 to all of them are the protocol's limits (messaging section 13.1) |
| `message_queue` | `GET /messaging/queue`, `GET /messaging/queue/{number}/tree`, `DELETE /messaging/queue/{number}`, `POST /messaging/groups/{group}/lost`, `POST /messaging/groups/{group}/followed` | 6000/60 | 240/60 | A device reading its queue, with the tree of a welcome in it, acknowledging what it read, asking to be added to a group again, and saying that it goes on in the group that replaced one. 120 fetches a minute, each with an acknowledgement, for all devices of an account together |
| `payment_webhook` | `POST /payments/webhook` | 6000/60 | | What the payment provider tells the hub. It sends every event from a few addresses, a handful for each payment, and repeats one that was refused. An event with a wrong signature costs one hash |

Existing limits stay where they are: the export slots, the media module's `rate_limited` for concurrent uploads and unexpired grants, the hosted provider's own upload limits and its connection admission.

**The client address and proxies.** With `WS_API_TRUSTED_PROXY_HOPS=0` the client is the peer of the TCP connection and `X-Forwarded-For` is ignored. With N > 0, the hub takes the chain of `X-Forwarded-For` entries followed by the peer, treats the last N places as the proxies, and counts the entry before them as the client. It splits the header lines on the comma byte before it decodes anything, so no byte a client sends can merge entries and change the count from the right, and it reads the entries from the right without collecting them. Entries further left were written by the client and are never read. A chain shorter than that counts its first entry. An entry may carry a port, brackets around an IPv6 address and an IPv6 zone such as `%eth0`, which is dropped. With N > 0, a request whose `X-Forwarded-For` is missing or whose client entry is not an address counts under one shared key of its own, never under the proxy's address. When the hub is reachable only through the proxies, an outside client cannot send a request without the header, so it cannot spend that key: only requests that skip the proxies, or proxy routes that leave the header out, share it. A probe that reaches the hub without passing the proxies counts under that key too, one more reason the `health` class has no budget by default. A proxy that writes an entry that is no address puts every client under that key: nginx behind a Unix socket writes `unix:`, which counts the same as N set too low. A wrong setting costs this:

- Too low, such as 0 behind a load balancer: every client counts as the proxy's address, so all users share one budget, and one busy client gets everyone refused.
- Too high, or N > 0 while clients can reach the hub without passing the proxies: a client writes `X-Forwarded-For` itself and picks any address it likes for each request, so the client budget stops limiting it. The account budget still holds for signed routes.

So set it to the exact number of proxies, and make sure the hub is reachable only through them.

**What stays in memory.** The limiter keeps for each key, a class with a client address, an IPv6 prefix or an account id, the time its bucket is full again, in three tables in the API process. Nothing of it reaches the database, a log line or a metric. A refusal logs `rate limited` at debug level with the class and whether the client or the account budget refused, never the key. A test drives limited requests through the router and checks that the captured logs name no address, no forwarded address and no account. The `Debug` output of the tables and of a client key shows only counts and the kind of key, so a stray debug print cannot log one either. A key whose bucket is full again is the same as no entry, so each request drops up to 64 such keys, oldest first; the cap keeps the work under the lock small after an idle period.

**What an account puts into queues.** The classes `message_send`, `group_commit` and `group_create` share a third budget, in KiB: 32 MiB at once for each account, and as much again over a day. It bounds what one account makes the hub keep for offline devices, up to 30 days, at about 750 MiB, where the number of requests alone would allow more than 100 GB a day. The body of a request counts, so its base64url too, and nothing counts as less than 6 KiB: the signature in a real message takes as much, and each message costs the hub a row for every device in the group. 32 MiB are about 4,600 short messages. Building a group of 100 devices one by one takes about 17 MiB. A request counts in its class first, and one that is refused for its size stays counted there. Rejected: a budget for each class, which lets an account that only commits use what it does not write, and an account that writes a lot not use what it does not commit.

**A full table.** Each table is split into shards, one per 1024 keys of `WS_API_RATE_LIMIT_MAX_KEYS` and at most 32, each behind its own lock. The shard of a key is picked by a hash with a key chosen at random at start, and the three keys of an IPv6 client share the shard of their /48. Each shard holds an even share of the cap and evicts among its own keys. Keys do not spread evenly: every key of one IPv6 /48 in one class lands in the same shard, so a single /48 that sends from many /64s can make its shard evict while the whole table holds as little as a thirty-second of `WS_API_RATE_LIMIT_MAX_KEYS` (one shard's share, with 32 shards). The table never holds more than that number rounded up to a multiple of the shard count. When a shard is full of keys that all still owe time, a new key evicts the one that owes the least, the one closest to a full bucket. That key loses at most the smallest debt in the shard. A request never evicts a key it inserted itself, such as the /64 of a new IPv6 client when its /48 arrives, while the shard holds another key. To get their own key evicted early, an attacker has to keep that many other keys more indebted than their own at the same time, which takes that many addresses or accounts at their limits; with that many they could spread their requests anyway. An IPv6 request takes up to three keys. At about 100 bytes a key, the default holds about 10 MB per table.

#### Decisions

- **Limits are per process.** Each `ws-api` process keeps its own tables. With several API processes behind a load balancer, a client can get up to that many times its budget, and a restart forgets every budget. We accept that for now: it keeps the state in memory, needs no shared store such as Redis, which the plan rules out until load demands it, and writes nothing about clients anywhere. The alternative, a shared counter in Postgres, would write client addresses or their hashes to disk, against principle 3, and add a database round trip before the cheap refusal. Divide the numbers by the number of processes if a hard total matters.
- **The hosted storage routes under `/hosted-storage` are not covered.** They are mounted outside the API's middleware and keep the provider's own limits: its connection admission, the per-account upload limits that answer `rate_limited` by the storage HTTP binding, and uploads only with a grant, which the `media_grant` class limits. The provider is meant to run as `ws-node` without the hub too, so its protection cannot depend on the hub's layer, and a viewer loads many objects in a burst while scrolling, which a per-client request budget would cut short for everyone behind one address. The alternative was a generous client budget on downloads; we can add one if downloads get abused.
- **GCRA with one time per key** instead of a token bucket with a count and a time, or a sliding window log. It stores the least state and gives an exact `Retry-After`.
- **`X-Forwarded-For` only.** The standard `Forwarded` header (RFC 7239) is not read; the common proxies write `X-Forwarded-For`. Supporting both would let a client pick the header the proxy does not overwrite.
- **One budget per class**, not one budget for all routes of a client. A busy feed does not stop a user from publishing, and each class gets numbers that fit what its routes cost.
- **IPv6 counted at /64, /56 and /48**, with 1, 4 and 16 times the class budget, three keys per request. A /48 is free from tunnel brokers and common at hosting providers, and it holds 65536 /64s, so a /64 budget alone gave one /48 65536 times every budget. With the levels a /48 gets 16 times. We rejected grouping by /56 by default with the prefix as a setting: it still gives a /48 256 times every budget, and providers that hand each customer a /64 out of a shared /56 would put up to 256 customers in one budget. A /48 can hold many subscribers of one mobile carrier, who then share 16 times the class budget, and sixteen /64s of it that send at their limits can spend that for all of them. A phone that reconnects often gets a new /64, so one attacker can be those sixteen.
- **Client budgets are per address, also behind carrier NAT.** The hub cannot tell the users of one address apart before it verifies a signature, and anything a client sends to tell them apart, it can change on every request. So the numbers are high enough for a shared address, and the account budget limits each user. We rejected dropping the client budget on signed routes, which would let a flood of requests that do not verify cost a signature check each.
- **The replay check comes before the account budget**, for every route that takes `SignedRequest`. The rejected order, spending the budget first, would let anyone who captured one signed request drain the account's budget by replaying it.
- **A replayed enrolment spends nothing.** Device enrolment has no nonce check before it spends, so the route first reads whether the account has the device key and spends only when it does not. A replay of a recorded device then costs that read and the transaction of `add_device`, which refuses it as `replayed`; the client budget bounds that work. An enrolment of a recorded device with a fresh nonce is answered 200 and spends nothing either; only the holder of that device key can send one, and the client budget bounds the work. We rejected spending after the device is recorded, which would record a device the budget then refuses, and moving the nonce check of `add_device` before the spend, which needs the key's lock and the hub clock inside the transaction that records the device.
- **The export checks its budget before it prepares and spends once it holds a slot.** An account over budget is refused for the price of its signature check, a device key read and a nonce record, and a table lookup, and a refusal for a busy hub, an export in progress or an unusable key costs nothing. Two requests of one account can both pass the check; the account lock lets only one of them run, and one that reaches the lock after the other spent the last of the budget is refused with 429 `rate_limited` after it took a slot and the locks. We rejected spending before preparation, which charged the account for every busy refusal, and spending only after the slot without the check, which let an account over budget take a pool connection, a slot and three locks with every refused request.
- **A full table evicts the least indebted key and fails open.** That key loses at most the smallest debt in its shard. We rejected refusing new keys when the table is full, which would lock out every new client, and evicting at random, which would let an attacker who fills the table reset the budget of any key, their own included, by chance.
- **Accounts and client addresses stay raw in memory, not hashed.** They never leave the process's memory, and a hash keyed with a secret in the same memory would not hide them from anyone who can read it, while costing a hash per request. We rejected hashing for that reason. Their `Debug` output prints only counts, so they cannot reach a log by a debug print.
- **The 429 does not say which budget refused.** The app does the same either way: it waits `Retry-After` seconds and signs the retry anew. We rejected naming the budget, which would tell a prober whether an address or an account ran out.
- **The probes have no budget by default.** See the `health` row. We rejected a budget per address, which anyone who counts under the proxy's key or the shared key of requests without `X-Forwarded-For` could spend, and which takes the hub out of rotation when it refuses a probe.
- **Readiness answers from a result at most one second old, one check at a time.** The check runs in a task of its own. Probes that arrive while it runs wait for it and share its result, and a probe that goes away does not cancel it, so a flood of probes costs at most one `SELECT 1` at a time, about one a second, and, during an outage, writes one log line per check. A failure is kept exactly as long as a success, so the hub returns to rotation within about a second of the database answering again. The cost is that a probe can report a state up to one second old, plus the time of the check. We rejected one `SELECT 1` per probe, which let one client flood the pool every route shares, and a longer age, which would keep a hub in rotation longer after its database fails.
- **Eviction spares the keys of the request that evicts.** A new IPv6 client brings up to three new keys, and the one it inserted first owes the least, so plain eviction could drop its own /64 or /56 a moment after inserting it. Eviction now passes over them while the shard holds another key, and drops the least indebted of them only when the shard holds nothing else, so a shard never grows past its share. The rejected alternative was to accept the drop: it fails open and the /48 bound held, but it gave a fresh client a reset budget.
- **Requests without an address behind proxies share one key**, not the proxy's. We rejected counting them as the proxy, which let any client spend the proxy's budget, and refusing them, which would break every client of a proxy that leaves the header out.
- **Revocations, sign-outs and deletions spend no account budget.** Nothing may delay revoking a lost device or deleting an account, and their ML-DSA checks are capped by the client budget, and those of a revocation and a deletion by one of the device that asks too. The rejected alternative, an account budget on them, would let anyone who can send them, a thief with a device key included, use it up.
- **Requests without a known peer** share one client budget. The server always knows the peer; only code that calls the router directly, such as tests, has none.

### Hosted storage

`ws-api` can run the hub's own storage provider, which keeps the images of accounts on this hub and serves uploads and downloads under `/hosted-storage` by [the storage HTTP binding](docs/protocol/storage-http.md). The media module in `crates/modules/media` issues the upload grants and keeps the manifests and their leases. With none of the variables below set, hosted storage is off and the API starts. With hosted storage off, all four media routes, and the delist list of a storage provider, return 503 `hosted_storage_off` for otherwise valid requests. With some set but one of the first three or `WS_HUB_GRANT_KEY_SEED` missing, the API refuses to start, names the first missing one and lists the four that hosted storage needs, so a typo cannot turn storage off without anyone noticing. `WS_HUB_GRANT_KEY_SEED` alone does not turn hosted storage on.

The hub grant key of `WS_HUB_GRANT_KEY_SEED` signs every grant and lease, and it is the key the directory certifies and serves under the grant role: one setting, one key. The API first claims the provider state, then checks the hub keys, as "Hub keys" below describes, and in the same activation the grant keys of hosted storage against the certificates, then starts the provider. It refuses to start when the grant key has no certificate for the grant role, when a certificate retires or revokes it, also at a time in the future, or when the retired grant key of the settings is not retired by a certificate at `WS_HUB_GRANT_KEY_ROTATED_AT`. That refusal commits as any other working-key refusal does: it activates nothing, so the last working keys and the superseded keys stay as they were, and no key is superseded. If the refused start stored a new certificate, it marks the previously activated configuration unusable, as "Hub keys" below describes, and a stored certificate that revokes a key of the earlier settings, retires their directory key, or retires their grant key while they run hosted storage, also stops a start with those settings; one that retires their media key, or their grant key without hosted storage, stops it from its since. Correct the setting the refusal names and start with the new settings. The grant key is checked at start only: renew its certificate before it runs out, because the hub keeps signing grants with it, and its provider keeps accepting it, while it runs.

The key directory answers for the hosted provider only if `WS_DIRECTORY_PROVIDERS_FILE` lists it; the hub does not add it by itself. Apps get the provider's base URL with each grant and each manifest from the media routes either way. To list it, give the provider an identity key, set `WS_STORAGE_PROVIDER_ID` to that key's key id, and list the key with `WS_STORAGE_BASE_URL` as its address.

The provider runs in the API process, with a first usage metering step (five tries; the API starts without it if all fail) and then its restart recovery before the API listens, its sweep every `WS_STORAGE_SWEEP_INTERVAL_SECS` and its usage metering every `WS_STORAGE_METER_INTERVAL_SECS`. The provider keeps its state in the Postgres schema `storage` on a pool of its own. Run one hosted provider process per storage database and its bound filesystem directory. Startup rejects another process or a mismatched directory for that state. It takes that claim before it activates the hub key configuration. So a start with hosted storage on while another `ws-api` with hosted storage runs on the same database fails at the claim, or at the directory's lock on the same machine, and changes nothing of the key directory: the running process keeps serving. A start without hosted storage takes no claim and activates its configuration at once, so stop the running `ws-api` before you start such a replacement. The claim binds an empty storage database to an empty directory also for a start that the key check then refuses, and a later start uses that binding. So a later start with another directory fails with a mismatch, as after any first start; check `WS_STORAGE_DIR` before the first start.

| Variable | Default | Meaning |
|---|---|---|
| `WS_STORAGE_DIR` | none | Directory of the provider's files. The first start binds it to the storage database by an instance id in the directory |
| `WS_STORAGE_PROVIDER_ID` | none | Provider id, 64 lowercase hex digits. Grants and leases name it, so keep it stable |
| `WS_STORAGE_BASE_URL` | none | Public base URL of the provider. Must be an HTTP or HTTPS base URL ending in `/hosted-storage`, without credentials, a query, a fragment or a trailing slash. The hub hands it to apps with each grant. It must name the hub's host, or the app asks before it shows each person's photos |
| `WS_HUB_RETIRED_GRANT_KEY` | none | After a rotation of the hub grant key: the ML-DSA-65 verification key of the key before it, as `ws-api --print-grant-key` printed it from the old seed (base64url without padding). Public, not a secret. Must differ from the current key. Set it with `WS_HUB_GRANT_KEY_ROTATED_AT`, or neither. A hub key certificate must retire the key at that time, or the API does not start. The provider accepts what the old key signed until the cut-offs of section 12 of the storage protocol, which are the cut-offs every provider takes from that certificate. Like every provider, it stops accepting the old key once its certificates end: no cut-off is later than the latest valid until of the old key's certificates that the hub loaded at start, plus 300 seconds. So give the retirement certificate a valid until at least 3600 seconds after the rotation, or the old key's grants and leases stop counting early. Remove both once they passed. It replaces `WS_HUB_RETIRED_GRANT_KEY_SEED`, which stops the start if set |
| `WS_HUB_GRANT_KEY_ROTATED_AT` | none | When the retired grant key stopped signing, in seconds since the Unix epoch, not in the future |
| `WS_STORAGE_MAX_ACCOUNT_BYTES` | `10737418240` (10 GiB) | Most bytes one account may store, uploads in progress included |
| `WS_STORAGE_MAX_UPLOADS` | `8` | Most uploads one account may run at once, 1 to 1024 |
| `WS_STORAGE_SWEEP_INTERVAL_SECS` | `300` | How often the provider deletes the bytes of objects that ended, 1 to 600 |
| `WS_STORAGE_METER_INTERVAL_SECS` | `300` | How often the provider hands its usage to the costs module, 1 to 3600. A crash loses the served bytes counted since the last step that committed: one interval while steps succeed, more while they fail. Stored bytes lose no time to a crash; `crates/modules/costs/README.md` says what is exact |
| `WS_STORAGE_METER_LOCK_TIMEOUT_MS` | `3000` | How long a metering step may hold the standings of the accounts it charges, 100 to 4000: it stays one second below the five seconds an account deletion waits for a lock. The bound assumes a deletion waits the full five seconds: a `lock_timeout` below five seconds set for the database role or the database shortens that wait, so keep this setting at least one second below it. A step that runs out of time, or that someone cancels, logs the error "metering step was cancelled or exceeded its statement timeout" with the setting to raise, once for each failed step. A first step that fails all five tries at start logs it too, and the API starts anyway, without metering until a step succeeds. Those tries come before the API listens. Each can take up to 5 seconds to get a database connection, then up to the read limit and this limit, and the pauses between them add 15 seconds: a start takes about 30 seconds longer when every try runs out of this limit at its default, up to about 3.5 minutes when every try also runs out of the read limit at its default, and up to about 51 minutes with the read limit at its maximum. Set the start-up timeout of the platform that runs the API with that in mind. Raise it for a hub with many more than 10,000 accounts that keep bytes |
| `WS_STORAGE_METER_READ_TIMEOUT_MS` | `30000` | How long a metering step may read the provider's holds, 100 to 600000, reported the same way. A clean shutdown waits only 5 seconds for a step in flight and the last step, so a read that takes longer may lose the served bytes since the step before |
| `WS_MEDIA_LEASE_DAYS` | `7` | Lease term of a manifest without an expiry time, 2 to 365. Deletion stops renewal for this manifest. A healthy, running provider stops serving the bytes when every applied lease and upload hold that keeps them has ended, plus clock skew, and must remove them within one hour of that point. For an account the hub deleted, the hub's own provider stops at once, unless another account's lease or upload hold keeps them. See the media module's README |

An invalid value stops the process at startup with a message that names the variable. Messages and logs never show the database URL.

Startup automatically binds an empty database to an empty backend, and existing unbound storage requires validated adoption before recovery. Storage from before the binding (a storage database without an owner row, or a directory without an instance id, that holds anything) does not start on its own. Run `ws-api --adopt-storage` once with the same settings. Each attached generation must have a published regular file of its recorded length, checked without following links. Each published generation name must be attached, listed for deletion, or named by a reserved or pending upload record. Recovery handles staged files when the provider next starts. A mismatch binds nothing and says how many files are missing or unnamed. Then start `ws-api` as usual. Adopting storage already bound to this provider and directory advances the claim epoch and releases the claim.

These are the invariants of the binding between the storage database and the directory:

- A bound directory holds a file `instance` with a random instance id, and the database's owner row names the same id. The provider starts only if both match, so a directory is never used with another database, and a database never with another directory.
- A new binding first writes and syncs a file `instance.binding` with a fresh id in the directory, then commits that id as the database's binding intent, then makes the `instance` file visible by linking the synced intent file, syncs the directory, and only then marks the owner row bound. Owner row changes commit synchronously, whatever the database's `synchronous_commit` default is.
- An interrupted binding resumes only in a directory whose `instance.binding` or `instance` file names the recorded id. Any other directory fails the start. So an interrupted first start can never give two directories the same instance id.
- One process holds the claim on the owner row at a time, and a process that loses it stops new provider state steps.

What the binding cannot guarantee: it relies on the database's and the filesystem's own durability, so `fsync` must stay on. A copy of both the database and the directory is a second provider with the same id, which the binding cannot tell apart from the first. Binding checks the stored instance ID. A copy or backup made after binding retains that ID, so startup can accept a directory and database from different points in time. Restore the database and directory from a consistent backup.

A lost claim stops new provider state steps, and the API shuts down so a replacement can acquire the backend root. The process stops accepting connections, lets the ones in progress finish within `WS_API_SHUTDOWN_TIMEOUT_SECS`, and exits with a failure, so a supervisor restarts it.

Rotating the hub grant key. Before the rotation, run `ws-api --print-grant-key` with the old seed in `WS_HUB_GRANT_KEY_SEED`: it prints the old key's ML-DSA-65 verification key and exits without starting the server. Certify the new key for the grant role, and certify the old key again with `--retired` and the time T it stops signing (see "Hub keys" below). Then start the hub with the new signing seed, the retired key's ML-DSA-65 verification key and T. That is `WS_HUB_GRANT_KEY_SEED`, `WS_HUB_RETIRED_GRANT_KEY` and `WS_HUB_GRANT_KEY_ROTATED_AT`, and T must be the time the retirement certificate states. The old seed is no longer needed, and the hub refuses to start if `WS_HUB_RETIRED_GRANT_KEY_SEED` from earlier versions is still set.

The background task runs every ten minutes in both configurations. It renews media leases when hosted storage is on, and deletes manifests that nobody published with in seven days. The background task periodically removes grants that have expired by the hub clock plus the allowed skew, including while hosted storage is disabled.

When staff reverse a removal, the photos, videos and sounds are back within seconds: the hub looks every two seconds for the leases that a reversal gives back, and renews those alone.

The hub can be away for longer than its leases last, and can start from a backup that is some days old. The provider deletes no object whose lease the hub still renews, however late the renewal comes. Until then it answers 404 for the object. The first renewal pass starts as soon as the API listens. What the hub no longer renews goes before the API listens: photos of deleted manifests and accounts, stories past their end, uploads nobody registered.

- While objects wait, each sweep logs `hosted storage keeps objects whose leases ended until the hub renews them` once, with their number, and each renewal that fails logs a warning and is tried again within the hour. If the warning stays, look at those renewals.
- An object waits until the hub renews its lease, or until its manifest or its account is deleted. There is no time limit, because a limit would delete photos for a fault of the hub.
- We rejected a start that gives back the time the hub was away, which would also serve expired stories and photos of deleted posts again, and a start that waits for a renewal pass, which one failing lease would hold up, and which does nothing for a clock that jumps while the hub runs.
- If the system clock jumps ahead and is set back, the same rule keeps the photos. Stories that ended by the jumped clock are gone. The hub and the provider each keep the latest time they read. If the provider read a time more than an hour ahead of the hub's, it refuses the hub's leases until real time catches up, so photos whose leases ended answer 404 until then. Keep the clock in sync with NTP.

## Identity

The identity module in `crates/modules/identity` is the hub's half of [docs/protocol/identity.md](docs/protocol/identity.md). It keeps accounts, their root keys, device certificates and revocations in the Postgres schema `identity`, and serves these routes:

| Route | Signed by | Does |
|---|---|---|
| `GET /identity/sign-up` | nobody | Says who can create an account: everybody, people with an invitation or nobody |
| `POST /identity/reservations` | nobody | Hands out a new account id for a root key, open for 10 minutes |
| `POST /identity/account-lookups` | nobody | Says which account a root key belongs to, for signing in with the recovery phrase |
| `POST /identity/opener-lookups` | nobody | Gives a device that signs in with a passkey or a key file the account of this opener, its sealed copy of the root key and the list of openers |
| `POST /identity/accounts` | the new device key, and the body holds a certificate for it signed by the root key | Creates the account with its first device key, and records the terms the person accepted |
| `POST /identity/accounts/{account}/certificates` | the new device key, and the body holds a certificate for it signed by the root key | Adds a device key, or an [organisation's voice key](crates/modules/identity/README.md#accounts-of-organisations) that an owner approved |
| `POST /identity/accounts/{account}/revocations` | another device key of the account, and the body holds a revocation signed by the root key | Revokes a device key. If the one that asks is new, pauses it until that one no longer is |
| `POST /identity/accounts/{account}/sign-outs` | nobody, the body holds a sign-out signed by the device key | Revokes the signing device key |
| `GET /identity/accounts/{account}/keys` | a device key of this account | Lists its device keys that no root key change ended, in pages: when each was recorded, until when it is new, when it was revoked, and when a revocation that waits is due |
| `POST /identity/accounts/{account}/root-key-changes` | a device key of the account that is not new, and the body holds a change signed by the old and the new root key | Replaces the root key and ends every device key that the change does not keep. Takes the account's openers and its backup keys along |
| `POST /identity/accounts/{account}/deletion` | a device key of the account that is not new, and the body holds a deletion signed by the root key | Deletes the account at once |
| `GET /identity/accounts/{account}/deletion` | nobody | Says whether the account is deleted and its cleanup complete |
| `POST /identity/accounts/{account}/export` | a device key of the account | Returns the account's records, sealed for that device, under a header signed by the hub directory key |
| `PUT /identity/approval-boxes/{name}/messages/{number}` | nobody | Puts a sealed message where a new device and the one that lets it in find it, for 10 minutes |
| `GET /identity/approval-boxes/{name}` | nobody | Returns the messages so far |
| `DELETE /identity/approval-boxes/{name}` | nobody | Empties the box. Its name stays taken for the rest of the 10 minutes |
| `GET /identity/readers` | a device key of the account | Who may read what the account publishes |
| `PUT /identity/readers` | a device key of the account | Sets it: `everybody`, or `signed_in` for only people who are signed in |
| `GET /identity/backup-key` | a device key of the account | The key that the account's devices seal backups to, as its root key signed it |
| `PUT /identity/backup-key` | a device key of the account, and the body holds a statement signed by the root key | Sets it, unless the hub has a newer one |
| `GET /identity/openers` | a device key of the account | The account's list of openers, as its root key signed it, when the hub took each, and what devices without one ask |
| `PUT /identity/openers` | a device key of the account, and the body holds the next list signed by the root key | Takes the list, with the root key sealed to each opener that is new in it. A new device can only add |
| `PUT /identity/openers/opened` | a device key of the account | Notes the day on which an opener first opened its copy |
| `PUT /identity/opener-request` | a device key of the account, which also signed the request in the body | Asks the account's other devices to take the opener of this one into the list. The last request counts, for 7 days |
| `DELETE /identity/opener-requests/{device}` | a device key of the account | Deletes what this device asked. A new device deletes its own only |
| `DELETE /identity/earlier-backups/{root_key}` | a device key of the account that is not new | Deletes the sealed backup keys of earlier root keys, once no backup needs them |
| `GET /identity/email` | a device key of the account | [The email address](crates/modules/identity/README.md#the-email-address) of the account, and what its root key said of it last. The routes for addresses answer 503 on a hub without `WS_HUB_EMAIL_KEY` |
| `POST /identity/email/codes` | a device key of the account that is not new | Sends a code to the address the account shall have |
| `PUT /identity/email` | a device key of the account that is not new | Sets, changes or removes the address, or what it is for, as the root key signed it. A new address needs the code |
| `POST /identity/email-requests` | nobody | Sends a code to an address of somebody who cannot sign in, or says there that it opens no way back. The answer never says which |
| `POST /identity/recovery-accounts` | nobody, with the code from the mail | The accounts of an address, each with its handle, whether it allows the way back by mail and whether one runs |
| `PUT /identity/accounts/{account}/recovery` | the new device key in the body, with the code from the mail | Begins the [way back by mail](crates/modules/identity/README.md#the-way-back-by-mail) |
| `GET /identity/accounts/{account}/recovery` | a device key of the account, or the one that began it | When it began, from when it can finish and when it ends. Once it can finish, the one that began it also reads what the last step has to sign |
| `DELETE /identity/accounts/{account}/recovery` | a device key of the account | Stops it |
| `POST /identity/accounts/{account}/recovery/codes` | the device key that began it | Sends the code for the last step to the address of the account |
| `POST /identity/accounts/{account}/recovery/finish` | the device key that began it, with that code | Gives the account a new root key and this device, and ends every other device |
| `POST /identity/recovery-links` | nobody, with the token of the link in the mail | What the link can stop. Stops nothing |
| `POST /identity/recovery-links/stop` | nobody, with the token of the link in the mail | Stops it |
| `GET /identity/reading-pass` | a device key of any account | The pass that public reads take to return also what is for people who are signed in |
| `PUT /identity/receiving-key` | a device key | Names the key to which others encrypt an organisation's keys for this device |
| `GET /identity/receiving-keys` | a device key of an owner or admin of the organisation in the query | The devices that can receive its voice key |
| `PUT /identity/key-shares/{device}` | a device key of an owner or admin of the organisation in the share | Gives the device a key of the organisation, sealed to its receiving key |
| `GET /identity/key-shares` | a device key of whoever may publish in the voice of the organisation in the query | The keys of the organisation that were sealed to this device |
| `DELETE /identity/key-shares` | the same | Says that the one of the key in the query did not open, so that somebody shares it again |
| `GET /identity/voice-key` | a device key of an owner of the organisation in the query | The current voice key, since when it should be replaced, and which voice keys a change of the root key has to list |
| `GET /identity/root-key-changes` | a device key of an owner or admin of the organisation in the query | Who changed the organisation's root key, and when |

For a person who lost their keys, `ws-api --export-account` and `ws-api --delete-account` do the same on the server; `ws-api --help` shows the arguments, and [docs/deploy.md](docs/deploy.md#when-somebody-who-cannot-sign-in-asks) what to check first. For [an authority that asks for information about somebody](docs/deploy.md#when-an-authority-asks-for-information-about-somebody) the export names its order and holds what that asks for alone. `--export-kept` and `--extend-kept` are for [an authority or a court that asks for removed terrorist content](docs/deploy.md#when-an-authority-asks-for-removed-terrorist-content).

[docs/data-export-and-deletion.md](docs/data-export-and-deletion.md) says what an export holds, what a deletion removes and what stays. A deletion removes the account's media records too, and the hub's own storage provider stops serving the account's objects at once and removes their bytes at its next sweep, unless another account holds the same bytes.

The hub assigns account ids, so an account is created in two steps: reserve an id, then send a certificate signed over that id. A new device key signs the request that brings its own certificate, so no one can claim a device key they saw in flight for another account. The answers to the unsigned routes name only what the request carried, and the lookup the account of a root key, which anyone who knows the account can read from the key directory. The whole list of an account's keys, with when each was recorded, comes only from the signed `GET`. The owners and admins of an organisation read part of it, for the devices that can receive its voice key, and the key directory answers for the keys of an account with their certificates, whose time the device itself set. The hub asks for no email address. The module docs (`cargo doc -p ws-identity --open`) give the reasons for each choice of signer, and `api/openapi.json` describes every request and response.

Errors are problem details with a `code` member, the error code of section 16 of the protocol or one of the API codes `key_in_use`, `root_key_in_use`, `revoked`, `unknown_account`, `account_exists`, `not_approved`, `terms_not_current`, `sign_up_closed`, `invitation_unknown`, `invitation_over`, `organisation_not_found` and `not_a_recipient`. Format errors get 400. A refused request signature gets 401 with `WWW-Authenticate: Whitespace-Signature`. A wrong signer, account or signature in the body gets 403, and so does a new account the hub is not open to, a certificate that is not valid yet 422, an unknown account 404, and a conflict with recorded keys 409.

A route of any module requires a signed request by taking a `ws_core::SignedRequest` as its body. The identity module checks the `Whitespace-Signature` header against the exact body bytes, records the nonce in the same transaction that checks the key is still valid, and hands the handler the caller, those same bytes and the canonical query pairs the signature covers. A signed handler reads the body and the query only from there. Unsigned or badly signed requests never reach the handler. No module depends on the identity module for this: `ws-api` connects the two.

To try the routes, start the API as above. A reservation takes the root key: its encoded ML-DSA-87 verifying key with the tag byte `0x41` in front, in base64url without padding:

```sh
curl -X POST http://127.0.0.1:8080/identity/reservations \
  -H 'content-type: application/json' \
  -d "{\"root_key\": \"$ROOT_KEY\"}"
```

The other routes need certificates and signatures in the formats of the protocol, which no command line tool makes. The tests in `crates/modules/identity/tests` walk through every route, with helpers that build each structure, and are the quickest way to see a full flow.

## Profiles

The profiles module in `crates/modules/profiles` keeps the public face of an account in the Postgres schema `profiles`: a unique handle, a display name, an optional bio, optional links, an optional title and an optional legal notice. An account has at most one profile. The module knows an account only by the id a signed request hands it.

| Route | Signed | Does |
|---|---|---|
| `PUT /profiles/me` | yes | Creates the caller's profile or changes the members the body names |
| `GET /profiles/me` | yes | Returns the caller's profile, with its held handles, when the handle can change again and each value a moderation decision removed, with its case |
| `DELETE /profiles/me` | yes | Deletes the caller's profile and holds its handle |
| `GET /profiles/{handle}` | no | Returns a profile by handle, in any case |
| `GET /profiles/by-account/{account}` | no | Returns a profile by account id |
| `GET /profiles/by-account` | no | Returns the profiles of up to 32 accounts, for the authors of a page |
| `GET /profiles/search` | no | Searches profiles by handle prefix or display name word prefix |

A handle is ASCII: `a` to `z`, digits, `_` and `.`, 3 to 30 characters. When an account changes its handle or deletes its profile, the old handle stays held for that account for 30 days, and a handle changes at most once per 14 days. A public lookup of a held handle answers 404, exactly like a handle never used. A profile has no counts of any kind. Errors are problem details with a `code` member and, for a field, a `pointer` member such as `/handle`. The module docs (`cargo doc -p ws-profiles --open`) and `crates/modules/profiles/README.md` give the rules and the reasons for each choice.

## Social

The social module in `crates/modules/social` keeps the follow graph, blocks and the likes of posts in the Postgres schema `social`. Every route is signed, and the account that acts or reads is always the signer.

| Route | Does |
|---|---|
| `PUT /social/following/{account}` | The caller follows a person, or an organisation or project whose page is public. Idempotent |
| `DELETE /social/following/{account}` | The caller stops following. Idempotent |
| `GET /social/following/{account}` | Whether the caller follows the account |
| `GET /social/following` | The accounts the caller follows, newest follow first, in pages |
| `GET /social/followers` | The accounts that follow the caller, newest follow first, in pages |
| `DELETE /social/followers/{account}` | The caller removes one of its followers. Idempotent |
| `GET /social/me` | The caller's following and follower counts |
| `GET /social/pages/{page}` | For the members of an organisation or project: how many follow it |
| `PUT /social/blocks/{account}` | The caller blocks the account. Ends both follows. Idempotent |
| `DELETE /social/blocks/{account}` | The caller lifts the block. Idempotent |
| `GET /social/blocks/{account}` | Whether the caller blocks the account |
| `GET /social/blocks` | The accounts the caller blocks, newest block first, in pages |
| `PUT /social/post-likes/{post_id}` | The caller likes the post. Idempotent |
| `DELETE /social/post-likes/{post_id}` | The caller takes back its like. Idempotent |
| `GET /social/post-likes` | Whether the caller likes each of up to 50 posts |
| `GET /social/post-likes/{post_id}/likers` | For the post's author: the total and the accounts that like it, newest like first, in pages. For the members of an organisation, with the query `organisation`: the total of its post alone |
| `PUT /social/story-likes/{story_id}` | The caller likes the live story. Idempotent |
| `DELETE /social/story-likes/{story_id}` | The caller takes back its like. Idempotent |
| `GET /social/story-likes` | The live stories the caller likes, in pages |
| `GET /social/story-likes/{story_id}/likers` | As for a post, for a live story |

Counts and lists are visible to their own account and to nobody else, the number of an organisation's or a project's followers to its members, and the number of likes of an organisation's post or story to its members, without names. An account follows at most 5,000 accounts and cannot follow itself. A block ends both follows between the two accounts and prevents either from following the other; a follow that a block forbids is refused with `follow_not_allowed` (409) in both directions, which names no reason and not who blocked whom. It also removes the likes between the two, unless an organisation blocks, refuses new ones with `like_not_allowed` and comments with `comment_not_allowed`, and hides the blocked account's comments under the blocker's posts. Only the blocker reads their blocks. Pages take an opaque `cursor` and a `limit` of 1 to 100, 50 by default. One follows a person, or an organisation or a project while its page is public. A deleted or closed account and a closed organisation get 410, `account_deleted`, and every other id gets one 404, `page_not_found`. A block takes any id. A like is a statement to the author of the post or story: the liker sees its own like, the author sees the total and who liked, the members of an organisation the total alone, and nobody else sees either. A like publishes no event, and the likes of a post or a story go when it or its author goes. `crates/modules/social/README.md` lists each decision and why.

## Posts

The posts module in `crates/modules/posts` publishes, serves and deletes posts with text, images, video and sound by [the post protocol](docs/protocol/posts.md), in the Postgres schema `posts`.

| Route | Signed | Does |
|---|---|---|
| `PUT /posts/{post_id}` | yes | Publishes a post of the caller, or of an organisation they are at least an editor of, and answers with the publication record. A retry gets the first record |
| `GET /posts/{post_id}` | no | The post and its publication record |
| `DELETE /posts/{post_id}` | yes | Deletes a post of the caller, or with the query `organisation` of an organisation. Idempotent. The post id is never published again |
| `PUT /posts/{post_id}/pages` | yes | Says where a post of the caller, or with the query `organisation` of an organisation, shows: on the page of an organisation, in a project, on their timeline |
| `DELETE /posts/{post_id}/pages/{page}` | yes | For the owners and admins of an organisation or a project: takes a post off it. Idempotent |
| `PUT /posts/{post_id}/topic` | yes | Says what a post of the caller, or with the query `organisation` of an organisation, is about: one topic of a fixed list, or none |
| `PUT /posts/{post_id}/area` | yes | Says which place a post of the caller, or with the query `organisation` of an organisation, is about: a country, a region or a town of a fixed list, or none |
| `GET /posts/own` | yes | The caller's own posts, also those nobody else reads, or with the query `organisation` those of an organisation for its members, or with `device` those that one device signed, newest first, in pages |
| `GET /posts/{post_id}/publisher` | yes | For the owners and admins of an organisation: which member published its post |
| `GET /posts/by-account/{account}` | no | The posts on the page of a person, an organisation or a project, newest first, in pages |
| `GET /posts/by-project/{project}` | yes | The posts in a project for its members, also while it is not public, newest first, in pages |
| `GET /posts/{post_id}/in-project` | yes | A post in a project for its members, also while it is not public |
| `GET /posts/highlights/{account}` | no | The highlights of a person, newest first, all in one answer |
| `GET /posts/explore` | no | A random sample of recent posts, the same for everyone at one time, in pages |
| `GET /posts/by-topic/{topic}` | no | The posts of one topic, newest first, in pages |
| `GET /posts/areas` | no | The countries, regions and towns that a post can be about, and which of them have posts, all in one answer |
| `GET /posts/by-area/{area}` | no | The posts about one place and those inside it, newest first, in pages |
| `GET /posts/search` | no | The posts whose text has the words a person looks for, newest or oldest first as they choose, in pages |
| `GET /posts/feed` | yes | What shows on the pages of the people, organisations and projects the caller follows, each post once, newest first, in pages, with a mark that tells, on a later walk, which posts are new |
| `GET /posts/withheld/{post_id}` | yes | For its author only, for an organisation its owners, its admins and who published it: a post of the caller that a moderator removed, with the case id, which every other route answers as deleted |
| `POST /posts/views` | yes | Counts a view of each post the caller's device showed, 1 to 50 at once. The hub keeps the numbers, not who viewed |
| `GET /posts/views` | yes | How often posts of the caller were viewed, for an organisation its editors, admins and owners |
| `GET /posts/collections` | no | The collections in Explore: posts that staff chose, until an end |
| `GET /posts/collections/{id}` | no | A collection with its posts, in the order staff gave them |
| `GET /posts/collections/mine` | yes | The collections that show a post of the caller, or with the query `organisation` of an organisation, and whether they keep all their posts out |
| `PUT /posts/collections/mine` | yes | Keeps all posts of the caller out of the collections, or with the query `organisation` those of an organisation, for its admins and owners, or allows them again |
| `GET /posts/{post_id}/collections` | yes | Whether the author keeps a post out of the collections |
| `PUT /posts/{post_id}/collections` | yes | Keeps a post of the caller, or with the query `organisation` of an organisation, out of the collections, or allows it again |
| `GET /posts/staff/collections` | staff | The collections of posts that staff chose for Explore, also ended ones |
| `PUT /posts/staff/collections/{id}` | staff | Opens a collection or changes it |
| `DELETE /posts/staff/collections/{id}` | staff | Ends a collection now |
| `GET /posts/staff/candidates/{post_id}` | staff | A post as everyone reads it, and why no collection takes it |

The hub checks a post in the order of section 12.1, with its own receipt time and its own record of the signing key, and signs the publication record with the hub media key in the same transaction. A creator's posts and the feed are newest first in the hub's publication order, in which the publication time never decreases, and nothing is inserted. A feed page costs one bounded index read per followed person or project and two per organisation. No answer holds a count but `GET /posts/views`, which tells an author how often their posts were viewed. Every answer that serves posts carries, in `directory`, the signed key standings of the posts' device keys and the certificates of the media keys that signed the records and of the directory key, so a viewer that holds the hub root key and has pinned the account's root key verifies the posts from the answer alone. A post with images names a manifest the media module accepted after it scanned every image; the hub checks the post with it, checks each image's pixel size against its block's aspect ratio, and serves the manifest and the images' display hints with the post. `crates/modules/posts/README.md` lists each decision and why.

## Comments

The comments module in `crates/modules/comments` keeps signed comments under posts by [the comment protocol](docs/protocol/comments.md), in the Postgres schema `comments`.

| Route | Signed | Does |
|---|---|---|
| `PUT /comments/{comment_id}` | yes | Sends a comment of the caller, or a new one in place of one sent back or unreviewable. A retry gets the comment as the hub holds it |
| `GET /comments/{comment_id}` | yes | One of the caller's comments, in any state but withheld, with the reviewer's reason |
| `GET /comments/withheld/{comment_id}` | yes | One of the caller's comments that a moderator removed, with the case id |
| `DELETE /comments/{comment_id}` | yes | Deletes one of the caller's comments, in any state. Idempotent. The comment id is never accepted again |
| `GET /comments/mine` | yes | The caller's comments that are not published, or with the query `device` all that one device signed, newest first, in pages |
| `GET /comments/by-post/{post_id}` | no | A post's published comments, oldest first, in pages, the same for every caller |
| `GET /comments/by-post/{post_id}/in-project` | yes | The same for the members of the project the post is in, also while it is not public |
| `PUT /comments/{comment_id}/hidden` | yes | The post's author hides a published comment under the post, for everyone. Idempotent |
| `DELETE /comments/{comment_id}/hidden` | yes | The post's author shows a hidden comment again, in its place. Idempotent |
| `PUT /comments/{comment_id}/pinned` | yes | The post's author pins a published comment under the post, in place of the one pinned before. Idempotent |
| `DELETE /comments/{comment_id}/pinned` | yes | The post's author takes the pin of that comment away. Idempotent |
| `GET /comments/by-post/{post_id}/hidden` | yes | The comments the caller hid under one of its posts, oldest first, in pages |
| `PUT /comments/by-post/{post_id}/closed` | yes | The post's author turns comments off for the post. Idempotent |
| `DELETE /comments/by-post/{post_id}/closed` | yes | The post's author turns comments on again. Idempotent |

The hub checks a comment as it checks a post, signs a comment record with the hub media key at receipt, and keeps the comment waiting. The review runs in `ws-worker`: it asks a reviewer about the manner of the text, never its opinion, and publishes the comment, sends it back with a reason from a closed list, or holds it. Without a reviewer, comments wait, and an outage of the reviewer uses up none; a comment it fails on five times while it is healthy for others, and no sooner than an hour after receipt, becomes unreviewable, and its writer may send it again. A writer has at most 20 comments waiting at once. A comment with an extension is refused, as its reviewer would not read it. The post's author can hide a published comment under the post and show it again; its writer still sees it, as hidden. The post's author can turn comments off for a post, so no new comment is accepted and waiting comments are not published until comments reopen. Only the writer sees a comment that is not published, except a hidden one, which the post's author also sees in the list of what they hid, and no answer holds a count. A comment goes with its writer's account and with its post. `crates/modules/comments/README.md` lists each decision and why.

## Stories

The stories module in `crates/modules/stories` publishes, serves and deletes stories, each a text card, an image or a video, by [the stories protocol](docs/protocol/stories.md), in the Postgres schema `stories`.

| Route | Signed | Does |
|---|---|---|
| `PUT /stories/{story_id}` | yes | Publishes a story of the caller, or of an organisation they are at least an editor of, or an admin of for one in a project, and answers with the publication record. A retry of a live story gets the first record |
| `DELETE /stories/{story_id}` | yes | Deletes a story of the caller, or with the query `organisation` of an organisation. Idempotent. The story id is never published again |
| `GET /stories/{story_id}/publisher` | yes | For the owners and admins of an organisation: which member published its story |
| `DELETE /stories/{story_id}/pages/{project}` | yes | For the owner and admins of a project: takes a story off it. Idempotent |
| `DELETE /stories/{story_id}/mention` | yes | For the person a story mentions: takes their name out of it, for good. The same answer for every story id |
| `GET /stories/by-account/{account}` | no | The account's live stories, newest first, at most 50 |
| `GET /stories/by-project/{project}` | yes | The live stories of a project, for its members also those of a private one |
| `GET /stories/by-device/{device}` | yes | The caller's live stories that one of their devices signed, newest first, at most 50 |
| `GET /stories/following` | yes | The accounts and projects the caller follows that have a live story, each with its newest story id, newest story first, at most 500. The app's hint for the story row |
| `POST /stories/views` | yes | Counts a view of each story the caller's device showed, 1 to 50 at once. The hub keeps the numbers, not who viewed |
| `GET /stories/views` | yes | How often live stories of the caller were viewed, for an organisation its editors, admins and owners |

The hub checks a story by section 10 with its own clock as the publication time, and signs the publication record of posts with the hub media key in the same transaction. A story ends 24 hours after that time: from then on no route but the owner's own export serves it or its record, and a task of `ws-worker` removes its row at its next round, every five minutes. The answer carries the signed directory answers a viewer needs, as for posts, and no count. A video story is taken only where the operator turned it on (`WS_API_VIDEO_STORIES`). `crates/modules/stories/README.md` lists each decision and why.

## Costs

The costs module in `crates/modules/costs` meters what each account uses of the hub, per UTC day, in the Postgres schema `costs`. Today the hub's storage provider reports bytes stored, in byte-seconds, charged to each account that keeps an object, and bytes served, charged to the account that uploaded the object while it is the only account that holds it. Neither is ever charged to the reader, and no table, event or log line links a reader to what it read. Usage comes through the outbox, so the module depends on no other module.

The module also keeps the cost ledger: what the platform paid, as entries with a month, a category, an amount in whole minor units of one currency, and a source. An entry never changes; a later entry corrects it. The public read shows every entry summed per category, kind and the UTC day of its take-in by the database's clock, never before an earlier take-in, so a cost or a correction entered after the fact leaves a trace. The operator takes costs in from a file of JSON lines, all or none, and taking the same file in again changes nothing:

```sh
cargo run -p ws-api -- --enter-costs costs-2026-11.jsonl
```

The command needs only `DATABASE_URL` and the other shared settings, and a database at its own version: it migrates nothing, so run it from the version of the running hub. While the hub runs, it closes each month within a minute of its end: it stores the number of accounts it holds then, once, for the cost per account. On a hub that takes payments it also stores the payments of each month and, once a quarter, the commission rate that follows from them.

| Route | Signed | Does |
|---|---|---|
| `GET /costs/usage` | yes | The caller's own usage per finished UTC day, newest first, in pages |
| `GET /costs/months` | no | The platform's costs per finished month, the same for everyone, newest first, in pages |
| `POST /costs/entries` | staff (`enter_costs`) | Takes in cost entries, all or none, and records who entered in the staff log |
| `GET /costs/entries` | staff (`enter_costs`) | The entries of a month with their ids and private notes, newest day first, in pages |

An account deletion removes the account's rows. The platform's daily totals, the ledger and the closed months name no account and stay. `crates/modules/costs/README.md` lists each decision and why, the file format and the fields of the public read.

## Staff

The staff module in `crates/modules/staff` holds the people who run the platform, in the Postgres schema `staff`. Staff are not accounts. A staff member signs every request with a staff key by [staff requests](docs/protocol/staff.md): the canonical form of an account's request under a signing context of its own, so neither signature passes for the other. A role is a named set of permissions, and a route of any module requires one through `ws_core::StaffRequest`. The first owner comes from `WS_STAFF_FIRST_OWNER_KEY`; owners enrol everyone else. Every change of staff writes an entry to the staff log, a hash chain that no route changes.

| Route | Signed | Does |
|---|---|---|
| `GET /staff/me` | by staff | The signer's staff id, roles and permissions |
| `GET /staff/reading-pass` | by a moderator | The [reading pass](crates/modules/identity/README.md#who-may-read-what-an-account-publishes), for the post of a case |
| `GET /staff/members` | by an owner | Every staff member with their roles and keys |
| `POST /staff/members` | by an owner | Enrol a staff member with one staff key and roles |
| `PUT /staff/members/{staff}/roles` | by an owner | Set every role of a member |
| `POST /staff/members/{staff}/keys` | by an owner | Add a staff key to a member |
| `DELETE /staff/members/{staff}` | by an owner | Revoke a member with all their keys |
| `DELETE /staff/keys/{key_id}` | by an owner | Revoke a staff key |
| `GET /staff/log` | by an auditor or owner | The staff log, newest first, with its head hash |

A request not signed by a current staff key gets one refusal, `not_staff`, whatever the reason. No change leaves the platform without a current owner. `crates/modules/staff/README.md` lists the roles, each decision and why. Staff work in the admin app, `apps/admin`: its README says how to run it and where it keeps the key.

The service `ws-ops` (`bins/ws-ops`) checks staff requests with the same verifier against the same database, for the hub's audience. A staff request does not sign which service it is for, so the hub has no route under `/ops/`: that prefix is reserved for `ws-ops`, and a test of `ws-ops` fails if `api/openapi.json` has a path there.

## Moderation

The moderation module in `crates/modules/moderation` holds reports and the cases they open, in the Postgres schema `moderation`. A person, with an account or without one, reports a published post, a comment anyone can see under one, a live story, a profile, or the public page of an organisation or a project, as illegal or against the guideline, by [moderation requests](docs/protocol/moderation.md); a report of illegal content is a notice of article 16 of the Digital Services Act. Each post, comment and story has at most one open case, which every report of it joins, and a profile, an organisation or a project one for each set of words it was reported with. A moderator's removal withholds it, and its author or writer reads the statement of reasons.

| Route | Signed | Does |
|---|---|---|
| `POST /moderation/reports` | yes | Report a post, a comment, a live story, a profile, an organisation, a project, as one of its two sides or for an organisation that is one, a request to work together or, as a member of the conversation, messages. The answer is the reporter's confirmation; the same report again answers the first |
| `POST /moderation/open-reports` | no | The same report without an account, but for a request to work together and messages. The answer gives the code that reads what became of it |
| `POST /moderation/open-reports/state` | no | The report a code stands for, with the decision of its case |
| `POST /moderation/open-reports/complaint` | no | Complain about that decision with the code |
| `POST /moderation/appeals` | yes | Appeal what the review decided of a comment it did not publish. The appeal opens a case a moderator decides |
| `GET /moderation/cases` | by a moderator | The open cases, those an authority ordered first, then those with an `illegal` report, then oldest first, in pages |
| `GET /moderation/cases/{case_id}` | by a moderator | One case with its reports, and an entry in the staff log |
| `GET /moderation/cases/{case_id}/post` | by a moderator | The post a case is about, also while a removal withholds it or after its author deleted it, or that it is gone, and an entry in the staff log |
| `GET /moderation/cases/{case_id}/images/{content_id}` | by a moderator | An image of the post or the story a case is about, also when storage serves it to nobody else, and an entry in the staff log |
| `GET /moderation/cases/{case_id}/previews/{content_id}` | by a moderator | The hub's small preview of a photo of the post or the story a case is about, whose bytes are on a computer its author chose, and an entry in the staff log |
| `GET /moderation/cases/{case_id}/comment` | by a moderator | The comment a case names, in any state, or that it is gone, and an entry in the staff log |
| `GET /moderation/cases/{case_id}/story` | by a moderator | The story a case names, also after its end or its deletion, or that it is gone, and an entry in the staff log |
| `GET /moderation/cases/{case_id}/profile` | by a moderator | The reported words of a profile beside what it says now, and an entry in the staff log |
| `GET /moderation/cases/{case_id}/organisation` | by a moderator | The reported words of an organisation's page beside what it says now, and an entry in the staff log |
| `GET /moderation/cases/{case_id}/project` | by a moderator | The same for a project's page |
| `GET /moderation/cases/{case_id}/request` | by a moderator | The reported words of one side of a request to work together, and whether the request still stands, with an entry in the staff log |
| `GET /moderation/cases/{case_id}/messages` | by a moderator | The messages a case is about, as a member of their conversation handed them over and the hub checked them, and an entry in the staff log |
| `GET /moderation/cases/{case_id}/messages/{message_id}/photo` | by a moderator | The photo of one of these messages, which the hub opens for this answer, and the same entry in the staff log |
| `POST /moderation/cases/{case_id}/decision` | by a moderator | Decide a case: no action, or the content is no longer shown. The decision closes the case and writes an entry in the staff log |
| `POST /moderation/cases/{case_id}/notice` | by an owner | Let the author read the removal of a picture that a list of known pictures of child abuse knows, before 28 days are over, with an entry in the staff log |
| `GET /moderation/statements` | yes | The statements of reasons of the removals of the caller's own posts, comments, stories, profile and requests to work together and of the organisations and projects they own, newest first, in pages |
| `GET /moderation/disclosures` | yes | What the hub gave authorities about the caller, or about an organisation they are an owner or admin of, as far as an owner of the hub told them |
| `GET /moderation/held` | yes | The caller's own posts and stories, and those of an organisation they belong to, that nobody sees until a person looked at them, and since when |
| `GET /moderation/reports` | yes | The caller's own reports, or with `organisation` those of an organisation, each with the decision of its case, newest first, in pages |
| `POST /moderation/complaints` | yes | Complain about a decision: its author by the case id of a statement, a reporter by their report id, at any time |
| `GET /moderation/complaints` | by a moderator | The open complaints, oldest first, in pages |
| `POST /moderation/cases/{case_id}/suspension-end` | by a moderator | End the suspension the case's decision made before its time, with reasons for the person, and an entry in the staff log |
| `POST /moderation/cases/{case_id}/take-back` | by a moderator | Take the case's decision back without a complaint, with reasons for the person: its author by themselves, an owner every one |
| `POST /moderation/complaints/{complaint_id}/decision` | by a moderator | Decide a complaint: the decision stands or is reversed, with reasons for the complainant, and an entry in the staff log. Reversing the author's or the writer's complaint serves the post or the comment again, reversing a reporter's complaint against no action removes it; a reporter's complaint against a removal can only be upheld so far |
| `POST /moderation/information-orders` | by an owner | Enter an order of an authority for information about a person, without saying about whom, with an entry in the staff log |
| `GET /moderation/information-orders` | by an owner | These orders and what was given out for each, the one entered last first, in pages |
| `POST /moderation/information-orders/{order_id}/answer` | by an owner | Say that the authority has the answer, or that no authority ordered it, with an entry in the staff log |
| `POST /moderation/information-orders/{order_id}/silence` | by an owner | Change until when an authority forbids to tell the person, as its letter says, with an entry in the staff log |
| `POST /moderation/information-orders/{order_id}/tell` | by an owner | Tell each person whose data was given out for the order, with an entry in the staff log |
| `POST /moderation/orders` | by a moderator | Enter an order of an authority against content, copied from its mail: a case for each piece of content that people are shown, and an entry in the staff log |
| `POST /moderation/cases/{case_id}/crime-reports` | by a moderator | Note that the case was reported to the police, for staff alone, with an entry in the staff log |
| `GET /moderation/orders` | by a moderator | The orders with who entered them, the one entered last first, in pages |
| `POST /moderation/orders/{order_id}/answer` | by a moderator | Say that the authority has the answer to an order, or that no authority ordered it, with an entry in the staff log |
| `POST /moderation/orders/{order_id}/end` | by a moderator | Say that an order no longer holds, which shows again what was removed for it alone, with an entry in the staff log |
| `POST /moderation/orders/{order_id}/silence` | by a moderator | Change until when an authority forbids to tell the person of its order, as its letter says, with an entry in the staff log |
| `GET /moderation/transparency` | no | The transparency numbers of the years the operator published: reports, decisions, complaints, appeals and the reviewer's verdicts, without small counts |
| `GET /moderation/transparency/{year}` | by staff who read the staff log | Every number of any counted year, and what everybody reads of it |
| `POST /moderation/transparency/{year}` | by an owner | Publish a finished year, for good, with an entry in the staff log |

No route tells anyone but a moderator that a post or a comment was reported, by whom or how often, and no answer names a reporter's account. The author of a post a moderator removed reads the decision's statement of reasons, and each reporter reads the decision on their own report, without its reasons; a decision of no action tells nobody but the reporters. Each of them can complain about the decision; only a moderator learns of a complaint, and a moderator decides it. The complainant reads the outcome and the reasons, and both the author and the reporters read that a removal was reversed. A post a moderator removed looks deleted on every route that serves posts; the hub keeps it, and serves it again if the removal is reversed. `crates/modules/moderation/README.md` lists what a case and a decision hold, each decision and why.

## Notifications

The notifications module in `crates/modules/notifications` keeps, for each account, a list of things that happened which the account should know of, in the Postgres schema `notifications`. They are decisions of moderators about the account, its content, its reports and its complaints, what other accounts did, such as a comment, a follow, an invitation or a request to work together, and what became of the account's own comments and payments. What other accounts did leaves the list once it no longer stands.

| Route | Signed | Does |
|---|---|---|
| `GET /notifications/mine` | yes | The caller's notifications, newest first, in pages, or only those newer than the newest the device has shown |
| `GET /notifications/push` | yes | What the hub can wake, whether it wakes the device that signed, and when for something new |
| `PUT /notifications/push` | yes | Register where the hub wakes the device that signed |
| `DELETE /notifications/push` | yes | Turn that off |
| `PUT /notifications/push/news` | yes | Choose when the account's devices are woken for something new: never, at most once an hour, or once a day |
| `PUT /notifications/push/messages` | yes | Choose whether the account's devices are woken when somebody writes to it |
| `PUT /notifications/push/quiet-hours` | yes | Choose the hours in which neither wakes the account's devices |

A notification holds no content of its own, only what it points to. The hub keeps the newest 500 decisions about an account and the newest 12 of each kind that other accounts cause, the newest 12 about the account's own comments, and keeps no record of what a person has read, except up to which entry it told an account that chose pushes for news. When a device is added to an account or paused, the hub wakes the account's other devices by a push that carries nothing, so its owner can notice a sign-in that was not theirs, and it wakes a revoked device a last time. An account can also have its devices woken for something new in the list. `crates/modules/notifications/README.md` lists each decision and why.

## Organisations

The organisations module in `crates/modules/organisations` keeps organisations and their members, in the Postgres schema `organisations`. An organisation is any company, studio, label, association or other group. Its page is private until it is verified by its website; before that only its members see it.

| Route | Signed | Does |
|---|---|---|
| `POST /organisations` | yes | The caller creates an organisation with a name and description, and becomes its owner. A retry with the same creation key returns the existing one |
| `GET /organisations/{id}` | yes | One organisation the caller is a member of, or the public page of a verified one |
| `PUT /organisations/{id}` | yes | An owner changes the name, the description and the links |
| `DELETE /organisations/{id}` | yes | An owner closes the organisation, and every record of the module about it goes. A device that signed in less than 14 days ago cannot |
| `GET /organisations/search` | with a reading pass | The public pages of organisations whose name matches |
| `GET /organisations/{id}/page` | with a reading pass | The name and the website of a public page |
| `GET /organisations` | yes | The organisations the caller is a member of, newest membership first, in pages |
| `POST /organisations/{id}/invitations` | yes | An admin or owner invites an account with a role |
| `GET /organisations/{id}/invitations` | yes | The open invitations (admin or owner) |
| `DELETE /organisations/{id}/invitations/{invitation_id}` | yes | The invited person declines, or an admin or owner withdraws |
| `GET /organisations/{id}/members` | yes | The members (any member). Those who hide it only for owners and admins |
| `GET /organisations/{id}/shown-members` | yes | The members that a public page shows (everyone who is signed in) |
| `GET /organisations/of/{account}` | yes | The organisations with a public page that a person shows on their profile |
| `GET /organisations/{id}/drafts` | yes | The drafts of posts that the members of an organisation share, for its members |
| `GET /organisations/{id}/drafts/{draft}` | yes | One of them, with where its files are and what plays its video or its sound |
| `PUT /organisations/{id}/drafts/{draft}` | yes | An editor, admin or owner saves a draft in the version they read, or a new one |
| `DELETE /organisations/{id}/drafts/{draft}` | yes | An editor, admin or owner deletes a draft in the version they read |
| `PUT /organisations/{id}/membership` | yes | A member hides their membership, or shows it again |
| `GET /organisations/invitations` | yes | The caller's own open invitations |
| `POST /organisations/{id}/invitations/{invitation_id}/accept` | yes | The caller accepts an invitation and becomes a member |
| `PUT /organisations/{id}/members/{account}` | yes | An admin or owner sets a member's role, or a member lowers their own |
| `DELETE /organisations/{id}/members/{account}` | yes | An admin or owner removes a member |
| `POST /organisations/{id}/leave` | yes | The caller leaves the organisation |
| `PUT /organisations/{id}/legal-notice` | yes | An owner sets the legal notice: legal entity, address and contact |
| `PUT /organisations/{id}/website` | yes | An owner names the website and gets the code that proves it |
| `POST /organisations/{id}/website/check` | yes | The hub looks for the code in a file and a DNS record of the website, and verifies the organisation if one holds it (owner) |
| `DELETE /organisations/{id}/website/verification` | yes | An owner takes the page off the public. A check of the website brings it back |
| `PUT /organisations/{id}/voice-key/approval` | yes | An owner says which key speaks for the organisation next. Refused for everybody until organisations have a voice |
| `POST /organisations/{id}/voice-key/revocations` | yes | An owner revokes a voice key that another one replaced. Refused as above |
| `POST /organisations/{id}/root-key-changes` | yes | An owner changes the root key, or replaces a lost one that the organisation's website vouches for. Refused as above |

A member sees the organisations it belongs to, and every signed-in person the page of a verified one: its name, description, links, website and legal notice. For anyone else before that, and for an id that does not exist, the same 404, so the route tells nobody whether an unverified organisation exists. No count of members anywhere. An account creates no organisation while it owns 10 or more; a promotion can take it above. Roles are stored as integers. When an account is deleted, its memberships and received invitations go, and `invited_by` is set to null on the invitations it sent; if the last owner leaves and no admin exists, the organisation closes. The caller's invitation list leaves out invitations whose inviter blocks the caller or vice versa. `crates/modules/organisations/README.md` lists each decision and why.

## Projects

The projects module in `crates/modules/projects` keeps projects and their members, in the Postgres schema `projects`. A project is work that people and organisations do together. A new project is private: only its members see its page, its members and its posts. Its owner can publish it once the operator opens that with `WS_OPEN_PROJECTS`, which is off by default.

| Route | Signed | Does |
|---|---|---|
| `POST /projects` | yes | The caller creates a project with a name and description, and becomes its owner. A retry with the same creation key returns the existing one |
| `GET /projects/{id}` | yes | One project the caller is a member of, or one that is public |
| `PUT /projects/{id}` | yes | The owner or an admin changes the name, the description and the links |
| `GET /projects` | yes | The projects the caller is a member of, newest membership first, in pages |
| `GET /projects/search` | no | The public projects whose name matches, in the order the caller chooses, in pages. It needs a reading pass |
| `GET /projects/{id}/members` | yes | The members (any member, and everyone once the project is public) |
| `POST /projects/{id}/invitations` | yes | The owner or an admin invites a person or an organisation as contributor or admin |
| `GET /projects/{id}/invitations` | yes | The open invitations (admin or owner) |
| `DELETE /projects/{id}/invitations/{invitation_id}` | yes | The invited person declines, or the owner or an admin withdraws |
| `POST /projects/{id}/invitations/{invitation_id}/accept` | yes | The caller accepts an invitation and becomes a member |
| `GET /projects/invitations` | yes | The caller's own open invitations |
| `GET /projects/{id}/named` | yes | Whom an organisation named to act for it in the project (its owners and admins) |
| `PUT /projects/{id}/named/{account}` | yes | An owner or admin of an organisation names a member of it for the project |
| `DELETE /projects/{id}/named/{account}` | yes | Takes that back: an owner or admin, or the person |
| `GET /projects/named` | yes | The projects in which an organisation named the caller |
| `PUT /projects/{id}/members/{account}` | yes | The owner or an admin sets a member's role, a member lowers their own, or the owner hands the project over |
| `DELETE /projects/{id}/members/{account}` | yes | The owner or an admin removes a member |
| `POST /projects/{id}/leave` | yes | The caller leaves the project |
| `POST /projects/{id}/archive` | yes | The owner archives the project for good |
| `PUT /projects/{id}/fund` | yes | The owner says what the project's fund is for |
| `PUT /projects/{id}/fund/entries/{entry}` | yes | The owner adds something the fund was spent on |
| `DELETE /projects/{id}/fund/entries/{entry}` | yes | The owner takes such an entry back, which leaves its day and its amount |
| `PUT /projects/{id}/publication` | yes | The owner announces that the project goes public in 7 days, and the members are told |
| `DELETE /projects/{id}/publication` | yes | The owner calls that off before the project is public |

An organisation owns and joins projects through its owners and admins, who name it in the parameter `organisation` of every signed route. A member sees the projects it belongs to, and everyone with an account one that is public. For anyone else, and for an id that does not exist, the same 404, so the route tells nobody whether a project exists. No count of members anywhere. An account creates no project while it owns 25 or more. Roles are stored as integers: 0 = contributor, 1 = admin, 2 = owner. One owner per project, enforced by a partial unique index. When an account is deleted, its memberships and received invitations go, and `invited_by` is set to null on the invitations it sent. The owner hands the project to another member before they leave. When the owner's account goes, the longest-serving admin becomes the owner, one whose account a moderator closed only if there is no other admin; with no admin the project is archived. An archived project keeps its members and who can read it, and takes no new ones. A project with no member left goes. The caller's invitation list leaves out invitations whose inviter blocks the caller or vice versa. `crates/modules/projects/README.md` lists each decision and why.

## Collaborations

The collaborations module in `crates/modules/collaborations` keeps requests to a person or an organisation to work together, in the Postgres schema `collaborations`. Both sides of an accepted one write terms and sign them, in the format of the [collaborations protocol](docs/protocol/collaborations.md). It also keeps the directory of people who are open to work together, which a person joins by choice. It follows [decision 0011](docs/decisions/0011-collaborations.md), of which paid work and partnerships stay closed until the operator opens them with `WS_OPEN_PAID_WORK`. See its [README](crates/modules/collaborations/README.md).

| Route | Signed | Does |
| --- | --- | --- |
| `GET /collaborations/requests-from` | yes | Who may send the caller requests |
| `PUT /collaborations/requests-from` | yes | Sets that: everyone, verified organisations, accounts the caller follows, or nobody |
| `GET /collaborations/reach/{account}` | yes | Whether the caller may send the account a request |
| `POST /collaborations/requests` | yes | The caller asks an account to work together. A retry with the same creation key returns the request that is there |
| `GET /collaborations/requests/sent` | yes | The requests the caller sent, newest first, in pages |
| `GET /collaborations/requests/received` | yes | The requests the caller received, newest first, in pages |
| `GET /collaborations/requests/ended` | yes | The requests the caller received and can answer no more, to read and to report, newest first, in pages |
| `POST /collaborations/requests/{id}/accept` | yes | The caller accepts a request they received |
| `POST /collaborations/requests/{id}/decline` | yes | The caller declines a request they received |
| `DELETE /collaborations/requests/{id}` | yes | The caller takes back a request they sent |
| `GET /collaborations/requests/{id}/terms` | yes | The terms of an accepted request: the newest version, the one before it and the one that holds |
| `POST /collaborations/requests/{id}/terms` | yes | One of the two sides writes a new version |
| `POST /collaborations/requests/{id}/signatures` | yes | One of the two sides signs the newest version. The second signature under the first terms that hold creates their project |
| `GET /collaborations/directory` | yes | The people who are open to work together, by topic, language, kind of work and band, in an order that changes each day, in pages |
| `GET /collaborations/requests/{id}/parts` | yes | The parts of the terms that hold, with their drafts and where the money of each is, for its two sides |
| `POST /collaborations/requests/{id}/parts/return` | yes | The side that pays takes back the money for a part that did not come |
| `POST /collaborations/requests/{id}/objections` | yes | The side that paid for a part objects to it, and its money waits for staff |
| `POST /collaborations/requests/{id}/objections/answer` | yes | The other side answers the objection, once |
| `GET /collaborations/objections` | by staff with `enter_costs` | The objections that wait for a decision, oldest first, at most 100 |
| `GET /collaborations/objections/{id}` | by staff with `enter_costs` | One of them with the terms, the drafts and both texts, and an entry in the staff log |
| `POST /collaborations/objections/{id}/decision` | by staff with `enter_costs` | Decides whether the money goes out or back, with an entry in the staff log |
| `GET /collaborations/requests/{id}/partnership` | yes | Where a partnership stands and its paid months, for its two sides |
| `POST /collaborations/requests/{id}/partnership/end` | yes | One of the two sides ends the partnership: the hub asks for no further month |
| `POST /collaborations/requests/{id}/partnership/confirm` | yes | The side that paid confirms a month that is over, and its money goes out |
| `PUT /collaborations/requests/{id}/partnership/page` | yes | One of the two sides says whether its page shows the partnership |
| `GET /collaborations/partnerships/{account}` | yes | The partnerships that the page of an account shows |
| `GET /collaborations/requests/{id}/drafts/{draft}` | yes | One draft with what verifies it, for its two sides |
| `POST /collaborations/requests/{id}/drafts` | yes | The side that delivers a part submits a signed post or story as a draft |
| `POST /collaborations/requests/{id}/drafts/{draft}/approval` | yes | The other side approves this draft |
| `POST /collaborations/requests/{id}/drafts/{draft}/changes` | yes | The other side asks for changes to it |
| `POST /collaborations/requests/{id}/drafts/{draft}/figures` | yes | The side that delivered it, once it is live, shows the other side its likes and views of now |
| `GET /collaborations/directory/entry` | yes | What the caller says in the directory of people who are open to work together, and the band of their followers that others read there |
| `PUT /collaborations/directory/entry` | yes | The caller joins the directory, or changes what they say there |
| `DELETE /collaborations/directory/entry` | yes | The caller leaves the directory |
| `GET /collaborations/requests/{id}/thread` | yes | Who belongs to the message thread of an accepted request, whether it is open and which group carries it |
| `PUT /collaborations/requests/{id}/thread/people/{account}` | yes | An owner or admin adds a member of the organisation to the thread, or a member who hides the membership takes part |
| `DELETE /collaborations/requests/{id}/thread/people/{account}` | yes | Takes that back |

## Messaging

The messaging module in `crates/modules/messaging` keeps MLS key packages, the encrypted groups and a queue for each device, in the Postgres schema `messaging`. A device fetches a key package to add another account's device to a group. The hub takes one commit per epoch of a group and puts it into the queue of each member device. When a device is revoked or an account deleted, the other members of its groups get a notice, so that one of them removes it. A member device sends an encrypted message, and the hub puts it into the queue of every other device in the group.

| Route | Signed | Does |
|---|---|---|
| `POST /messaging/key-packages` | yes | The calling device publishes a batch of key packages, which the hub checks |
| `GET /messaging/key-packages/{account}` | yes | One key package per device of an account; a regular one is handed out once |
| `GET /messaging/key-packages` | yes | How many key packages each of the caller's devices has left |
| `DELETE /messaging/key-packages` | yes | The calling device deletes its key packages, all or by id |
| `POST /messaging/groups` | yes | Creates a group from its epoch 0, its first commit and the welcome |
| `POST /messaging/groups/{group}/commits` | yes | A member device changes the group, with a welcome for each device it adds |
| `POST /messaging/groups/{group}/messages` | yes | A member device sends an encrypted message to the other devices of the group |
| `POST /messaging/groups/{group}/leave` | yes | The caller's account leaves the group with all its devices; another member's next commit removes them |
| `POST /messaging/groups/{group}/lost` | yes | The calling device cannot go on in the group and asks the members to add it again |
| `POST /messaging/groups/{group}/followed` | yes | The calling device goes on in a group that replaces this one, and gets nothing of this one any more |
| `GET /messaging/queue` | yes | The oldest entries of the calling device's queue, the groups in which it fell behind, and the devices that wait to be added to its groups again |
| `GET /messaging/queue/{number}/tree` | yes | The ratchet tree with which the calling device joins the group of a welcome in its queue |
| `DELETE /messaging/queue/{number}` | yes | The calling device acknowledges its entries up to this number, and the hub deletes them |

A fetch answers the same when either side blocks the other and when the account is deleted, does not exist or has no key packages. For the limit of two packages a day the hub keeps a count under a hash of the fetching account, the device and the day, until the day is over. Whoever reads the database can work out both. `crates/modules/messaging/README.md` lists the limits, the codes and the decisions.

## Key directory

The directory module in `crates/modules/directory` serves the signed answers of [the key directory protocol](docs/protocol/directory.md), in the Postgres schema `directory`. None needs a signature. Every answer is signed, by the offline hub root key or by the hub directory key, except the hub root key itself, which a reader checks against the key id it knows. So no answer depends on TLS. The same directory key, with its certificates, signs the headers of account exports, under the same configuration fence, and a deletion removes the answers the directory stored about the account.

| Route | Does |
|---|---|
| `GET /directory/hub-keys` | The hub key certificates the root key signed: retained ones in first-acceptance order, then newly configured ones in file order, each envelope once. Cached for an hour |
| `GET /directory/hub-root-key` | The hub root key that signed them, for a storage node that knows only its key id. Cached for an hour |
| `GET /directory/key-standings/{key_id}` | The key standing of a device key: its certificate and, if the hub recorded one, its revocation with R |
| `GET /directory/accounts/{account}/key-standings` | The key standings of every device key of an account |
| `GET /directory/accounts/{account}/root-key` | The root key statement of an account, which a verifier pins on first use |
| `GET /directory/root-keys` | The same for up to 32 accounts, for the authors of a page |
| `GET /directory/providers/{provider_id}` | The provider entry of a storage provider in the hub's settings or of a connected storage node |

On demand, the hub refreshes answers whose stated facts changed or whose age reached 21,600 seconds. A lookup can commit usable answers in chunks and return 503 `busy` if it reaches its work limit. Committed answers remain available to subsequent requests while they are fresh. The oldest answer and the remaining signing window determine `max-age` at the final clock reading. The signing window can reduce the lifetime below 21,600 seconds. A lookup signs at most 256 answers, a process runs at most 4 directory route requests at once, and post reads have signing permits of their own. A `busy` answer carries `Retry-After: 1`. `crates/modules/directory/README.md` gives the locking, the decisions and why.

A successful activation at the start of a `ws-api` process records the fingerprint of its hub key configuration: the hub root key, every working key and its role, the directory key, the provider settings and the certificate set it loaded. Each fenced operation checks the active configuration. Grant issuance, manifest registration and lease renewal of hosted storage are not fenced: they use the grant key the process checked at its start. A process with a matching fingerprint can serve, and a mismatch at the check returns 503 `hub_key_unusable`. A response whose database transaction finished before cutover can arrive after cutover. Processes with the same working keys, provider settings and loaded certificate set can serve together. A newly committed renewal changes the retained certificate set. A process using the previous active fingerprint returns 503 `hub_key_unusable` at its next configuration check. To serve again, the process must restart with a configuration that loads the retained renewal and passes activation.

A start that activates a different working key for a role records the key it replaced as superseded for that role. A later start that configures a superseded key for that role refuses. When the refusal commits, the stored hub clock is at least as late as the reading that decided it. The retained certificates can still make the active configuration unusable. So a restarted older deployment never signs with a key its successor replaced. Omitting a role deactivates it and preserves the identity of its last working key. Activating a different key for that role supersedes the previous key. Version 1 has no override: to go back after a mistaken cutover, certify and configure a new working key. Provider settings and other settings that are not keys follow the last successful start. A restart that is allowed to activate different settings can fence processes that were already serving. Disable automatic restarts of the old configuration before cutting over those settings.

At startup, `ws-api` verifies the combined retained and configured certificate set with `VerifiedCertificates::verify` before checking the configured working keys with `HubKeys::with_working`. Startup verifies the entire combined certificate set before storing any new certificate. When a verification or working-key refusal commits, the stored hub clock is at least as late as the reading that decided the refusal. A working-key refusal that commits new certificates also marks a previously activated configuration unusable in the same transaction. Before the first successful activation, a committed refusal leaves the configuration row at its never-activated value, creating the row if needed. A refusal that commits no new certificate preserves the existing fingerprint and last working keys. No process matches a configuration marked unusable, so every running process answers 503 `hub_key_unusable` at its next check until a start activates. After successful activation, the configuration row holds the process's fingerprint, which covers the certificate set. So whenever a process passes the configuration check, the certificate set it loaded at start equals the set the database retains, and every fenced operation can rely on the process's loaded keyring as the retained set. A successful activation that commits a renewal records a fingerprint that covers it. A working-key refusal that commits a renewal marks a previously activated configuration unusable. In either case, a process still using the previous active fingerprint returns 503 `hub_key_unusable` at its next configuration check. A certificate that does not verify refuses the start, and the start stores no certificate.

Version 1 does not support replacing the hub root in an existing deployment. Startup verifies retained certificates against the configured root and refuses a root under which they do not verify.

### Hub keys

The hub root key never goes on a server. The operator keeps it on an offline machine and uses `ws-rootkey` there:

- `ws-rootkey generate <root-key-dir-out>` makes the root key in a new directory readable by its owner only, with the files `root.secret` and `root.public`. The secret file holds 64 hex digits of seed and is readable by its owner only. The command publishes the directory with one rename that never replaces a path, so both files appear together or not at all. `ws-rootkey generate` requires a filesystem that supports a no-replace rename and is implemented on Linux, Android and macOS. The public file goes to every hub server, as `WS_HUB_ROOT_KEY_FILE`, and to every verifier.
- `ws-rootkey public-key <seed-file> <public-out>` gives the public key of a working key from its seed file, so only the public key travels to the offline machine.
- `ws-rootkey certify <root-secret> <working-public> <certificate-out> --role grant|media|directory --valid-until <unix-seconds> [--issued-at <unix-seconds>] [--retired <since> | --revoked <since>]` signs a hub key certificate exactly as section 6 of the directory protocol defines it. Issued at defaults to the machine's clock. Valid until may be at most 90 days after it.
- `ws-rootkey show <certificate> <root-public>` verifies a certificate and prints it.

The tool never uses a network or a database, never replaces an existing path, and never removes a path it did not create. It refuses a working key made from the root seed, and `ws-api` refuses to start with a working seed whose ML-DSA-87 key is the hub root key. Copy the certificates to the hub's certificate directory and restart the hub: it reads them at start. Startup verifies the whole combined certificate set before storing any new certificate. A working-key refusal that commits new certificates also marks a previously activated configuration unusable. Every process then returns 503 `hub_key_unusable` at its next configuration check until a start activates. Startup loads the certificates already committed to the database when it reads them, then adds the configured files. Omitting a file from a sequential restart preserves its stored certificate. A successful activation with a new certificate changes the active fingerprint. A process using the previous fingerprint returns 503 `hub_key_unusable` at its next configuration check. A response based on a transaction that completed before cutover can arrive after cutover. Add a pre-issued certificate to the startup certificate set only when its issued-at time is no more than 300 seconds ahead of the hub clock. Renew each working key in use at least every 30 days. Before the last certificate of a retired media key expires, renew its retired certificate or replace every record the hub still serves under that key. This version does not sign stored records again, so renewing is the only option today. For routine directory rotation, stop every process that can sign with the old key and wait at least 87,000 seconds after the last such process stops signing before issuing its retirement certificate. The hub refuses to start with a retired directory key, whatever its since. To retire a media or grant key, certify it again with `--retired` and the time it stops signing. With hosted storage on, the hub refuses to start with a grant key that a certificate retires, so retire the grant key only together with the switch to its successor, as "Hosted storage" above describes. To revoke a key, use `--revoked`: verifiers stop trusting it at once. A running `ws-api` with hosted storage is the exception for its own grant key: it keeps signing grants and leases with it, and its hosted provider keeps accepting it, until the process stops, because the grant key is checked only at start. After revoking the grant key, stop the hub and start it with a new grant key.

## Storage provider

The crate `crates/ws-storage` is the provider side of the storage protocol in `docs/protocol/storage.md`. It takes uploads under grants the hub signed, keeps each object as long as its leases and the upload hold say, serves the bytes by content id, and deletes them afterwards. It keeps its state in the Postgres schema `storage` and the bytes in a directory or, in `ws-node` only, in an S3-compatible bucket. `ws-storage-http` serves it, in `ws-api` for the hosted provider and in the self-hostable `ws-node`.

Per-account holds and admission keep these invariants:

- An account pays for an object while its own upload hold or one of its leases keeps it, once per object, however many holds of the account keep it. A pending upload counts its expected size unless a live hold of the account with a size already covers the same object.
- An account's usage is the sum of its live holds with a size plus its pending uploads not covered that way. A hold whose retain until has passed counts as no hold. Every step that adds to it (reserving a grant, admitting a lease, attaching bytes) runs under the account's lock, reads the provider clock once for the quota and every other check of the step, and computes the net increment from the same snapshot it checks against the byte limit. No step takes the account above its limit, except a renewal in the hub's own provider, which the limit never refuses: the provider admitted those bytes at the registration, and a refusal would leave them stored and served to nobody. The hub signs renewals only for manifests it accepted, so an account gets above its limit only if its leases ended, such as while the hub was away (see "Hosted storage"), and it stores more before the renewals. Until it is below the limit again, every upload and registration that adds bytes is refused.
- A lease on an absent object can record retention before the provider knows the object's size. When an upload would attach those bytes, the provider admits the resulting live charges together with the attachment. If a resulting charge exceeds an account's limit, the upload is refused and the object remains absent. So every attached object that is live has a live hold with a size, with one exception. A retain-until recorded before per-account holds can keep an attached generation live without a charge, including a generation attached later under that deadline. A newer per-account hold charges the object while that hold is live. A pending upload stored before accounts were noted counts for no account.
- A hold is sized only on a file the provider holds. A lease checks the file of each attached object under the object's lock before it admits any charge, and treats an object whose file is gone or of another length as absent: the account's live hold with a size keeps it, and a new hold gets none. An accepted ordinary lease detaches the generation in the same step. A lease refused for a charge on another object rolls back and leaves the generation attached. Step 2 of an upload checks an attached generation's file the same way before it discards the upload as a copy, and, if admission succeeds, attaches the upload in place of a generation whose file is gone.
- An upload over the byte limit is refused with `rate_limited` at the grant's reservation, after the grant's signer and deadline checks at the same clock reading, or, if attaching it would put an account over its limit, with `rate_limited` when it attaches. A quota refusal at reservation leaves the grant usable. A quota refusal after the upload verifies completes the grant record without attaching the object. Both return `429 rate_limited` with `Retry-After`. A lease over it is refused per lease with `storage_full` inside a 200 batch answer. The provider never uses an absent acknowledgement to enforce a limit.

One directory or bucket belongs to one provider process, and opening one that another process holds fails. A provider runs restart recovery once at start and refuses uploads, leases and downloads until it succeeded. The crate docs (`cargo doc -p ws-storage --open`) list the operations, the locks and the invariants the code keeps when a request is dropped half way.

## Licence

Whitespace is licensed under the GNU Affero General Public License, version 3 only. See [LICENSE](LICENSE).

This software is based in part on the work of the Independent JPEG Group. The JPEG decoder in `crates/ws-imaging` follows libjpeg-turbo's routines under the IJG licence; [crates/ws-imaging/licenses/libjpeg-turbo](crates/ws-imaging/licenses/libjpeg-turbo) holds its README and notices. The hub encodes the smaller versions of photos with `jpeg-encoder`, which ports a part of the same work. The fingerprints of pictures follow PDQ's C++ by Meta Platforms under the BSD licence in [crates/ws-imaging/licenses/pdq](crates/ws-imaging/licenses/pdq).

The names of countries and regions in [crates/ws-core/areas.tsv](crates/ws-core/areas.tsv) come from Unicode CLDR under the licence in [crates/ws-core/licenses/cldr](crates/ws-core/licenses/cldr).

The word list of the recovery phrase is the English list of BIP-39, unaltered, under the MIT licence in [crates/ws-ffi/third_party/bip39](crates/ws-ffi/third_party/bip39).
