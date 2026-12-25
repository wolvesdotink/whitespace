# Contributing

Read [docs/PLAN.md](docs/PLAN.md) first. It describes what we build and why. [docs/engineering.md](docs/engineering.md) describes how we change the code, and [AGENTS.md](AGENTS.md) lists each rule with the check that enforces it.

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
cargo nextest run --workspace --locked
cargo test --workspace --doc --locked
```

CI runs the tests with [cargo-nextest](https://nexte.st), which runs the test binaries side by side. Install it with `cargo install cargo-nextest --locked`, or take the release that `.github/workflows/ci.yml` names. Without it, `cargo test --workspace --locked` runs the same tests, doc tests included, one binary after another. It takes longer, and its result is the same.

`scripts/coverage.sh` fails when the tests of `ws-crypto` or `ws-protocol` run a smaller share of the crate's lines than the floor in the script; `--show` lists the lines that no test runs. It needs `rustup component add llvm-tools` once and no database. Rejected: `cargo llvm-cov`, one more download to pin that calls the same tools, and a coverage service, which would get the sources.

JavaScript:

```sh
pnpm install --frozen-lockfile
pnpm check
pnpm lint
pnpm typecheck
pnpm test
pnpm --filter @whitespace/mobile export:web
```

The hub tests and the browser suite need Rust and `DATABASE_URL` as well. The browser suite also needs Chromium, which `pnpm exec playwright install chromium-headless-shell` in `apps/mobile` installs:

```sh
pnpm --filter @whitespace/crypto test:hub
pnpm --filter @whitespace/crypto test:node   # the hub with a real storage node; Docker in place of DATABASE_URL
pnpm --filter @whitespace/mobile test:hub
pnpm --filter @whitespace/mobile test:e2e
```

A change to the app's screens should come with a spec in `apps/mobile/e2e/specs` that proves it in the browser, and a look at the screenshots it saves. [apps/mobile/e2e/README.md](apps/mobile/e2e/README.md) says how.

Run `pnpm format` to fix formatting in JSON and JavaScript files, and `cargo fmt --all` for Rust. CI runs the same checks, plus `cargo deny check` and a secret scan. A pull request must pass all of them.

User-facing text goes through the translation layer, in English and German, with no exceptions. The README explains how to add a string. A test fails when a component contains text written straight into it.

After a change to what the apps contain, `node scripts/notices.mjs` writes the licence notices they show again. It needs `cargo fetch --locked` and `rustup target add wasm32-unknown-unknown` once. CI fails when they are out of date, or when a package that ships has no licence text; `WITHOUT_TEXT` in the script lists the packages for which the standard text of their licence stands in.

The libraries that Gradle and CocoaPods bring into the phone builds have lists of their own, `ios.json` and `android.json` in `packages/ui/licenses/generated`. Only a build knows them, so the Android and the iOS workflow compare them. When such a library came, went or changed, the workflow fails, prints the libraries and keeps the new file as the artefact `licence-notices-ios` or `licence-notices-android`: commit it in place of the old one. A library without a licence text fails the workflow by name. Put upstream's text into `packages/ui/licenses/libraries`, in a folder named after the pod, or after the Maven group and artifact, as the file `LICENSE`; the text of something compiled into it goes into a folder inside.

Add Expo packages with `npx expo install` in `apps/mobile`, so their versions match the Expo SDK. Do not add analytics, tracking or crash reporting SDKs.

Tests must be deterministic. Do not sleep for a fixed time and then assert. Wait for the state you expect with a timeout instead, as the tests in `crates/ws-core/tests` do.

Tests must not depend on the order in which they run or on having the database server to themselves. Nextest runs tests of different test binaries at the same time. `sqlx::test` names each test's database after the test's path, which for an integration test is the file name and the function name, such as `outbox::events_reach_a_subscriber`. Two packages can both have a `tests/outbox.rs`, so give a test a name that no test in a file of the same name in another package uses. CI fails when two tests share such a name.

Never commit secrets, keys or `.env` files.

## Several checkouts on one machine

`scripts/slot.sh <command>` runs a heavy command in one of a few slots that all checkouts share, at low priority, once 5 GB of memory and 6 GB of disk are free. Its head names the settings. Between 11 and 24 December 2026 the kernel killed 171 processes for lack of memory on a 30 GB machine where agents work in many checkouts, 133 of them while a build or a test of this repository ran. Other projects shared the machine, and at least 13 of the killed processes were theirs. The agents had written such a script for themselves and copied it from one temporary folder to the next, and 38 percent of their builds and tests went through it. Where `/tmp` lies in memory, the script also moves the caches of Jest and Metro to the disk. Rejected: nothing but fewer jobs for each command (`CARGO_BUILD_JOBS`, `--maxWorkers`), which still adds up when ten run at once; a limit by systemd (`MemoryMax`), which kills the command that it should have kept waiting.

## Test speed in CI

The `rust` job of `.github/workflows/ci.yml` runs on a hosted runner with 4 cores. Its tests took 17 minutes there, and the job was cancelled at its limit of 20. These choices brought the whole job to 9.4 minutes on its first run there, without a cache: 102 s for clippy and 407 s to build and run the tests. A run with a warm cache builds less: the next run took 5.0 minutes, 18 s for clippy and 233 s to build and run the tests. The test name check now does the build, so these two steps share that time. The other numbers below come from runs on a 4-core imitation of the runner. With more code and tests, a run without a cache took 12 to 17 minutes on 22 December 2026, and two runs that evening were cancelled at the limit of 20. The job's limit is now 30 minutes, so that a cold run on a slow day still finishes. That matters when a change to the toolchain or to the job's environment leaves no older cache to restore: a run cancelled on `main` saves no cache, so every run would then build cold until one finishes. Each choice lists what we tried instead.

- **Dependencies are optimised in the dev profile.** `Cargo.toml` sets `opt-level = 1` for every package outside the workspace. Our crates stay unoptimised, so they build fast and debug well. The tests spend most of their time in dependency code: the protocol tests in ML-DSA and ML-KEM from libcrux, the database tests in other dependencies. Optimised, the `ws-protocol` tests went from 253 s to 10 s on 4 cores, and a whole `cargo test` run from 933 s to 571 s. The cost is a slower first build, also for you: a cold `cargo clippy` plus test build took 253 s on 4 cores instead of 133 s. Later builds rebuild only our crates and take about as long as before. Cargo applies the setting to proc macros and build scripts too. Only a named override for each of them would exempt it, and the build-time gain did not seem worth a list to maintain. Rejected: `opt-level = 2`, which halved the `ws-protocol` time again but added another 70 s to a cold build; optimising only the libcrux crates, which left the other dependencies slow: with CI's other settings the tests then took 432 s instead of 167 s.
- **Builds carry line tables instead of full debug information.** `[profile.dev]` in `Cargo.toml` says so, and the jobs of CI set `CARGO_PROFILE_DEV_DEBUG=line-tables-only` as well, because their caches are kept under a key that contains it. Backtraces of a failing test still show function names, files and lines. On 4 cores the test build took 71 s instead of 98 s, and the target directory shrank from 15 GB to 7 GB. For a debugger, which also shows variables, build with `--profile debugging`. Rejected: full debug information in local builds, as before, which filled the disk of a machine with many checkouts, where agents turned it off by hand in more than 5,000 commands; `debug = 0`, which drops file and line from backtraces.
- **Nextest runs the tests.** `cargo test` runs one test binary after another, and a few binaries with long tests left most cores idle. Nextest runs every test in a process of its own across all binaries, and `.config/nextest.toml` starts the longest tests first. On 4 cores the tests took 167 s instead of 259 s. It does not run doc tests, so CI runs them with `cargo test --workspace --doc --locked`. Rejected: splitting the job into several jobs by package. Each would build the workspace again and keep its own cache, which costs more runner minutes than it saves. Also rejected for now: more test threads than cores. Eight threads took 145 s instead of 167 s on 4 cores, but the runner shares those cores with Postgres, and six tests then took over a minute each. On a machine with many cores nextest runs one test per core, and each database test opens a few connections: at 16 threads the run held more than 50 at once, so with 32 threads or more pass `--test-threads 16`, or the server's limit of 100 connections can refuse some.
- **The test database does not write durably.** CI turns off `fsync`, `full_page_writes` and `synchronous_commit` on its throwaway Postgres. Every `sqlx::test` creates and drops a database, and dropping one forces a checkpoint that writes to disk. A create and drop took 35 ms instead of 270 ms, and the whole `cargo test` run on 4 cores 259 s instead of 571 s. Code that sets `synchronous_commit` for its transactions still gets the setting, and no test depends on data reaching the disk. The local database from `compose.yaml` has the same settings: with them a create and drop took 66 ms instead of 235 ms, and all migrations of the hub 1.5 s instead of 3.1 s. A crash of your machine can damage it; `docker compose down --volumes` and `docker compose up -d --wait` make a new one. Rejected: the defaults, as before, which wrote 522 GB to one disk in two weeks.
- **Only `main` saves the caches of compiled Rust**, in every workflow. `Swatinem/rust-cache` saves the compiled dependencies, not our crates, under a key that includes `Cargo.lock`, `Cargo.toml`, the toolchain and the `CARGO_` environment variables of the job. It saves only when the job succeeds and only when no entry with the exact key exists. GitHub keeps 10 GB for a repository and then drops the entries read longest ago. On the evening of 22 December 2026 five pull requests each held the same 500 MB, and most runs of the `rust` job found no entry any more, on `main` too. Then only the three largest caches were left to `main`. On 25 December 2026 the repository was over the limit again, at 10.9 GB, and the smaller Rust caches of pull requests held 2.4 GB of it. A pull request that changes dependencies now restores the last entry of `main` and builds what changed, on every push. Rejected: every branch saves, as before, which spares that pull request the work and fails when many are open; a shared key across jobs, which would mix builds for different targets and settings. A cancelled or failed job on `main` saves nothing either, so a push to `main` does not cancel the run before it: that run finishes, and of those that wait GitHub keeps the newest.
- **The browser suite runs on three machines.** The `client-e2e` job was the longest of a run, 13.8 minutes in the median of 22 December 2026, and eight of them were the browser suite. Each machine now runs a third of the suite with Playwright's `--shard`, which shares out tests by their number and not by their time: the tests on the wide window come last and take the longest. So the first machine also runs the admin app's test, the longest of the other steps, and the app's hub tests, the second the tests of the native client core and of the storage node, and the third only the hub tests of the client core. Each builds the test hub, about two minutes. Rejected: more workers on one machine, whose four cores the browsers already use up; two machines, as before, where the slower half had come to take twice as long as the other; shares by measured time, a list that somebody would have to keep.
- **A pull request without Rust skips the Rust jobs.** The job `changes` runs `scripts/ci-changes.mjs` over the changed paths. When all of them are screens, documents or TypeScript packages that no Rust source reads, `rust`, `crypto-targets`, `crypto-aarch64`, `crypto-wasm`, `crypto-wasm-build` and `deny` are skipped: about 25 minutes of runners, 19 of them the `rust` job. 59 of 300 commits on `main` before 25 December 2026 were of that kind. `client-e2e`, `release`, `js`, `checks` and `secrets` run for every pull request, and a push to `main` runs everything. A path the list does not know starts all jobs, and a test fails when a Rust source reads a file that the list leaves out. Rejected: `paths` at the head of the workflow, which skips the whole workflow or none of it; an action from the marketplace, one more dependency for a `git diff`.

## Native builds in CI

Two workflows build the development app, `.github/workflows/android.yml` for Android and `.github/workflows/ios.yml` for iOS. Each generates the native project with `expo prebuild` and compiles it for one CPU type, which proves that the native code of the app and its packages builds. Neither signs or starts the app. Both also run the known answers of `ws-crypto` for their phone, Android's in QEMU, those of iOS in the simulator and on `main` only (`crates/ws-crypto/tests/vectors/README.md`). Both run on pull requests and on pushes to `main` that change the app, its packages, the root `package.json`, `pnpm-lock.yaml`, `pnpm-workspace.yaml` or the workflow, and a new push to a pull request cancels the run it replaces. Both leave out a change that touches only TypeScript sources, tests, messages, a package's scripts or documents (`apps/mobile/src`, `apps/mobile/e2e`, each package's `src`, `test` and `scripts`, `packages/i18n/messages`, `*.md`): their Debug builds skip the JavaScript bundle and run no script of a package, so such a change cannot alter what they compile. The messages in `packages/i18n/messages/phone` do start both builds, because `apps/mobile/app.config.js` and `apps/mobile/modules/push/android/build.gradle` write them into the native projects. Rejected: leaving these out too, which would let a text that breaks a build merge unseen. Of 204 Android builds for pull requests in one week, 196 had no other change. macOS runners are also short: in December 2026 the repository's iOS jobs ran one at a time, and a job that waited 15 minutes for a runner was dropped. Rejected: running them for every change of the app, which queued more iOS jobs than ran, so that pull requests waited for reruns; running them only on `main`, which finds a broken native build after it merged. Warnings do not fail either build.

Both first build the native client core with `apps/mobile/scripts/build-native.sh` from the pinned Rust toolchain, on Android with an NDK pinned by checksum, as Gradle is. So they also run for a change of `crates/ws-native`, of the crates it is built from, or of `Cargo.toml`, `Cargo.lock` and `rust-toolchain.toml`. When `ws-native` gains a crate of this repository, add it to the lists of both workflows. Rejected: every crate, which started both builds for each change of the hub.

The iOS build makes these choices. Each lists what we rejected.

- **The runner and Xcode.** The job runs on `macos-26`, the arm64 image, and sets `DEVELOPER_DIR` to Xcode 26.6. Expo SDK 58 needs Xcode 26.4 or later, React Native 0.88 alone 16.1. A named Xcode means an image update that changes the default Xcode does not change the compiler, and the image keeps the path `Xcode_26.6.app` when a patch release replaces 26.6. Rejected: `macos-latest`, which moves to a new macOS without a change here; the `xcode-27` image, a major Xcode newer than the one Expo SDK 58 was released with; Expo's build service, which needs an Expo account and a token in CI, where a hosted runner needs no secret. When Expo is upgraded, read the new SDK's Xcode range in Expo's documentation, and change the Xcode path in `ios.yml`, and the runner label if that Xcode is on another image, in the same change.
- **The build.** `xcodebuild` builds the workspace `Whitespace.xcworkspace` and the scheme `Whitespace`, which prebuild names after the app's name in `app.json`, in the Debug configuration for the arm64 simulator, with `CODE_SIGNING_ALLOWED=NO`. Debug skips the JavaScript bundle. The job needs no Apple account, no certificate and no secret. Rejected: a device build, which needs signing or more settings to turn it off and proves nothing more about the code.
- **Tools and their versions.** The actions are pinned by commit, with the same pins as the other workflows. Ruby and CocoaPods come with the image (Ruby 3.4 and CocoaPods 1.17 on the image of December 2026); the job installs neither and prints both, with Xcode, Node and macOS, at its start. Pod versions: the pods of React Native, Expo and the other native packages come from `node_modules`, so `pnpm-lock.yaml` pins them. Some of Expo's modules come precompiled in their npm packages (the Podfile sets `EXPO_USE_PRECOMPILED_MODULES=1`), with the Swift packages they bundle, such as SDWebImage for `expo-image`, at exact versions, so `pnpm-lock.yaml` pins them too; the other pods compile from source. A dependency that a podspec names and that no package in `node_modules` provides comes from the CocoaPods trunk, and `pod install` picks the newest release in its range on each run; the `Podfile.lock` the job prints shows which. On the first run five Expo modules came precompiled (`ExpoFileSystem`, `ExpoFont`, `ExpoImage`, `ExpoModulesCore`, `ExpoModulesWorklets`); all other pods, the rest of Expo's modules among them, compiled from source, five of them (`react-native-reanimated`, `react-native-safe-area-context`, `react-native-screens`, `react-native-svg`, `react-native-worklets`) after Expo found no prebuilt tarball for them. No pod came from the trunk: the printed `Podfile.lock` has no `SPEC REPOS` section. The prebuilt React Native core, its dependencies and Hermes come from React Native's mirror `repo.reactnative.dev`, with Maven Central as the fallback, by the React Native version that `pnpm-lock.yaml` pins. React Native's scripts compare each file with the SHA-1 that the same server serves beside it, and skip the check when there is none. That checks the transfer, not the file: nothing here pins its checksum. Rejected: Maven Central alone (`RCT_REACT_NATIVE_MAVEN_MIRROR_ENABLED=0`), which names one server but pins no checksum either, and leaves the path every other React Native build takes. No `Podfile.lock` is committed, as prebuild makes the project anew; the job prints the one it made. The Android build has the same gap: Gradle resolves what the native packages declare. The SDK platform and build tools have it too: where the image lacks them, the Android plugin fetches them by itself and compares them only with the SHA-1 in Google's index.
- **Cache and time.** The job caches downloads only: CocoaPods' download cache and React Native's cache of prebuilt artifacts, under a key of `pnpm-lock.yaml`, with no fallback to an older entry, so the cache does not grow with every version that was ever built. Both are keyed by version inside, so an entry cannot stand in for another version. Rejected: caching the `Pods` folder or Xcode's derived data. Prebuild makes a new project on every run, and an incremental build from an old derived data folder could pass where a clean build fails. Two runs took 18 and 20 minutes, the first with an empty cache and after 10 minutes in the queue for a runner: 15 and 18 minutes in `xcodebuild`, 84 and 62 seconds in `pod install`. The cache holds no compiled code: the six downloads it keeps, 249 MB, arrived in about 3 seconds on the first run, and the second run, which took them from the cache, was the slower one. So the cache guards against a slow or missing mirror and saves no time that shows beside the difference between two runners. Rejected: no cache, which makes every run depend on the mirror answering. After the build the step prints the architectures of the app's executable, which must be arm64 alone, and the number of compile commands it ran, so a passing run shows what it built. The limit is 40, twice the slower run. Hosted macOS minutes are free for a public repository; if the job slows pull requests too much, run it on `main` only and on pull requests by label.
- **Network.** `EXPO_NO_TELEMETRY` is set. The job uploads nothing but the `xcodebuild` log of a failed build and licence notices that changed, kept for 7 days.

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
