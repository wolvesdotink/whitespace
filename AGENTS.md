# Working in this repository

Read first: [docs/PLAN.md](docs/PLAN.md) (what we build), [CONTRIBUTING.md](CONTRIBUTING.md) (how to build and check), [docs/engineering.md](docs/engineering.md) (how we change code).

## Commands that must pass

```sh
pnpm check                        # script rules, Biome, rustfmt, clippy; no database (16 threads: 4 s warm, 41 s cold)
cargo test --workspace --locked   # needs DATABASE_URL, see CONTRIBUTING.md
pnpm typecheck
pnpm test
```

Several checkouts share this machine. Put `scripts/slot.sh` before every command that compiles, runs a test suite, exports an app or opens a browser, such as `scripts/slot.sh cargo test --locked -p ws-posts`. It waits for one of a few slots and for free memory, and exit code 75 means that the command did not run. Run the tests of what you changed while you work, and the whole suites once before a push.

Do not wait with a guessed `sleep 100`. Run the command in the foreground with a limit that is long enough. If you have other work meanwhile, run it in the background, do that work, and let its end wake you. For a process that you did not start, use `timeout 600 tail --pid=<pid> -f /dev/null`, and for anything else a loop that asks each second: `timeout 600 bash -c 'until grep -q listening hub.log; do sleep 1; done'`.

After a route changes: `cargo run -p ws-api -- --print-openapi > api/openapi.json` and `pnpm --filter @whitespace/api-client generate`.

## Rules and what enforces them

| Rule | Enforced by |
| --- | --- |
| No module crate depends on another | test `crates/ws-app/tests/module_boundaries.rs` |
| Counts only for their owner | tests `apps/mobile/src/__tests__/no-counts.test.ts`, `crates/modules/profiles/tests/no_counts.rs`, `crates/modules/social/tests/privacy.rs` (follows and likes), `crates/modules/social/tests/pages.rs` (followers of an organisation or project, for its members), `crates/modules/social/tests/graph.rs` and `crates/modules/collaborations/tests/directory.rs` (the one exception: the band of followers of a person who joined the directory, in five steps, taken once a month, with limits nobody knows; in the app only the directory's own screens name it), `bins/ws-api/tests/organisation_accounts.rs` (likes of a post or story of an organisation, for its members, without names, and views of its posts and stories, for its editors and above), `crates/modules/comments/tests/privacy.rs` (comments), `bins/ws-api/tests/collaborations.rs` (the figures that a sender attaches to a request to work together, for its two sides), `bins/ws-api/tests/views.rs` (views of posts and stories, that no table and no log line says who viewed what, and that the views of all readers are written in one transaction) |
| No list of the app loads its next page because somebody scrolled | test `loads the next page on a press of its button, and never because somebody scrolled to the end` in `apps/mobile/src/__tests__/timeline.test.tsx` |
| A change says what it costs in bytes, computing time and battery, and a new service of others has its row in `docs/PLAN.md`, "Services of others" (principles 10 and 11) | review |
| Every user-facing string goes through the translation layer, in English and German, in `apps/mobile` and `apps/admin` | tests `apps/mobile/src/__tests__/no-hardcoded-strings.test.ts`, `apps/mobile/src/__tests__/messages.test.ts` |
| No text of the app calls the platform a hub, and what it says of the files a person published names videos beside photos | test `apps/mobile/src/__tests__/messages.test.ts` |
| Whatever the client core verifies of an account says whether its root key came by mail, and no screen of the app or of the admin app that shows a post, a comment or a story, or that acts on the terms of a collaboration, leaves it out. A new check or screen fails until it says so or is listed with a reason | tests `packages/crypto/test/recovery.test.ts`, `apps/mobile/src/__tests__/came-back.test.tsx`, `apps/admin/src/__tests__/came-back.test.tsx` |
| No source of the apps and packages that ships imports what is for tests, such as the passkeys in memory | test `apps/mobile/src/__tests__/no-test-code.test.ts` |
| Every `formatMessage` with its id in place passes the values that the sentence needs, in `apps/mobile` and `apps/admin` | test `apps/mobile/src/__tests__/message-values.test.ts` |
| `api/openapi.json` matches the code | test `bins/ws-api/tests/openapi.rs` |
| The generated client matches `api/openapi.json` | test `packages/api-client/test/generated.test.ts` |
| Every unsigned read of what an account published asks who may read it: with the setting on, it refuses or leaves out the content without a reading pass. A new unsigned route fails until it is read there or listed as one without content | test `every_unsigned_read_of_content_asks_who_may_read_it` in `bins/ws-api/tests/readers.rs` |
| Nobody but its members finds a post in a private project, by any operation of the API that names a post. A new one fails until it is asked there or listed with a reason | test `only_its_members_find_a_post_in_a_private_project` in `bins/ws-api/tests/organisation_accounts.rs` |
| Nobody but its members finds a story sent into a private project, by any operation of the API that names a story. A new one fails until it is asked there or listed with a reason | test `a_story_in_a_project_is_for_who_reads_the_project` in `bins/ws-api/tests/organisation_accounts.rs` |
| No read tells of a removal that an authority keeps silent: after one, every `GET` of the API answers the author and a reporter as before, or without the content. A new read fails until it does, and one with a new parameter until the test knows what it names | test `no_read_tells_of_a_removal_that_an_authority_keeps_silent` in `bins/ws-api/tests/silence.rs` |
| Whatever keeps the id of a media manifest says who needs it, or the hub would delete the photos of a published post. A new table with such an id fails until it is listed | test `every_module_that_keeps_a_manifest_id_says_who_needs_it` in `bins/ws-api/tests/media.rs` |
| A list of accounts counts in the rate limit as one request for each account. A new route with such a list fails until it is in `LISTS` | test `every_list_of_accounts_counts_each_of_them` in `bins/ws-api/src/rate_limit.rs` |
| Every route has a rate limit class, or the hub does not start | `route_classes` in `bins/ws-api/src/rate_limit.rs`, test `a_route_without_a_class_stops_the_start` in `bins/ws-api/tests/rate_limit.rs` |
| No hand-written `unsafe`, except in `crates/ws-native`: the entry that Swift and Kotlin call, which on Android also takes over the open file that a person picked, the one call into libaom (`src/libaom.rs`), and the example that the tests load | `unsafe_code = "forbid"` in `Cargo.toml`, `"deny"` in `crates/ws-native/Cargo.toml` |
| The phone app's encoder writes photos that the hub's reader takes, with the picture, the size and the profile that went in: in plain C, and for Android in the code for a phone's CPU. A build for a phone without the encoder fails | test `the_hub_reads_the_file_and_its_decoder_shows_the_photo` in `crates/ws-native/tests/photo.rs`, CI job `client-hub` and CI workflow `android.yml`; `crates/ws-native/build.rs` |
| The native client core behaves as the WebAssembly one, and the generated bindings fit the library | CI job `client-e2e`: `pnpm --filter @whitespace/crypto test:native` |
| A pull request skips the Rust jobs only when no Rust source can read what it changes | test `every file outside the crates that a Rust source names starts the Rust jobs` in `scripts/ci-changes.test.mjs` |
| The tests of `ws-crypto` and `ws-protocol` run at least the share of their lines that `scripts/coverage.sh` names | CI job `rust`: `scripts/coverage.sh` |
| Licences, advisories, sources of dependencies | `deny.toml`, CI job `checks` |
| Every npm package and crate that ships has a licence text, and the notices the apps show are the ones of what ships | `node scripts/notices.mjs --check`, CI job `js` |
| Every library that Gradle or CocoaPods brings into a phone build has a licence text, and the phone app shows those of its own platform | `scripts/phone-notices.mjs`, CI workflows `android.yml`, `ios.yml`; which app holds which list: `scripts/notices.mjs --check` |
| No secrets in the history | CI job `checks` (trufflehog) |
| No URL with a user and password, no token literal of the services listed in `SECRET_PATTERNS`; trufflehog in CI is the gate | `scripts/rules.mjs`: `credential-url`, `secret-literal` |
| The committed WebAssembly module is what the sources build | CI job `crypto-targets` |
| The crypto crates build for iOS, Android and the web, and pass there | CI job `crypto-targets` |
| `ws-crypto` gives the known answers on Android's target and in the iOS simulator | CI workflows `android.yml`, `ios.yml` (on `main` only) |
| The native projects that `expo prebuild` makes for the app compile: Android for arm64, iOS for the arm64 simulator without signing, each with the native client core built from `crates/ws-native` and the encoder of photos in it | CI workflows `android.yml`, `ios.yml`, see "Native builds in CI" in `CONTRIBUTING.md` |
| On an Android emulator, against a real hub, somebody signs up and is still signed in after the app ended, the 24 words sign in on a phone that knows nothing, and the flows of `apps/mobile/e2e/phone/README.md` show what else only a phone can | nightly CI workflow `phone-flows.yml`: `pnpm --filter @whitespace/mobile test:phone` |
| The screens the browser suite opens work in Chromium against a real hub: Tab reaches each enabled control, axe finds no serious or critical violation apart from the defects listed in `apps/mobile/e2e/README.md`, and the page sends no request beyond 127.0.0.1 and its name `localhost` | CI job `client-e2e`: `pnpm --filter @whitespace/mobile test:e2e` |
| The scripts of a first visit stay within a budget of bytes | CI job `client-e2e`: `apps/mobile/e2e/specs/first-visit.e2e.ts` |
| A feed fetches only the posts of its page: what it reads of each followed account, organisation and project it reads from an index alone | test `a_feed_page_reads_at_most_a_batch_per_followed_account_and_page` in `crates/modules/posts/src/tests/plan.rs` |
| The feed, a person's page, comments, the composer, stories and the components of `packages/ui` look as in the committed pictures, over the worst-case content of `docs/PLAN.md`: 360 and 195 px, light and dark, both directions, German and English. No build of the app holds that content | CI job `client-e2e`: `pnpm --filter @whitespace/mobile test:pictures`; the build: `holdsFixtures` in `apps/mobile/e2e/harness/export.ts` |
| The profiles of a page's authors take one request of the app and as many statements of the hub as one profile, and so do the root keys of those whom the app does not know | tests `of the authors of a page come in one request, where one that fails fails alone` and `read the root keys of a page's authors in one request, where a bad one fails alone` in `apps/mobile/src/__tests__/session-posts.test.ts` and `the_authors_of_a_page_take_as_many_statements_as_one_author` in `bins/ws-api/tests/authors.rs` |
| The check of a signed request takes two statements when nobody else holds its key | test `a_signature_takes_two_statements` in `bins/ws-api/tests/authors.rs` |
| A photo can be posted to a real `ws-node` over HTTPS, read by somebody else, and its lease renewed after an outage and after a disconnect, until the post or the account is deleted. A video goes there with its smaller versions, plays from there and through the relay, and moderators play the version the hub keeps, until its post is deleted. A sound goes there with its pieces, and a full node is named as full | CI job `client-e2e`: `pnpm --filter @whitespace/crypto test:node` |
| The admin app's export runs under its content security policy with no violation, sends only signed requests to the hub, also for the images, the previews and the pieces of the videos and sounds of a reported post and for the photo of a reported message, except the public reads of the post a reported comment stands under and of the live post of a part after an objection, of the images staff open of these two posts, of the root key of the author of either, of a reported post, comment or story and of a post a curator reads, of a profile whose address a moderator enters with an order of an authority and, after a drawing error, of the operator's contact text, and only signed `GET /ops/servers`, `GET /ops/servers/{id}/load`, `GET /ops/volumes`, `GET /ops/programs`, `POST /ops/servers/{id}/reboot` and `GET /ops/servers/{id}/reboot/{action_id}` to the operations service, and none beyond them, and its path from a new key to the sections its roles allow and back works in Chromium against a real hub: Tab reaches each enabled control, axe finds no serious or critical violation, in light and dark | CI job `client-e2e`: `pnpm --filter @whitespace/admin test:e2e` |
| The declared infrastructure is formatted and valid, and its validations refuse a pool outside its limits and a location outside Germany and Finland | CI job `checks`: `tofu fmt -check`, `tofu validate`, `tofu test` in `infra/` |
| A packed release installs on fresh servers, serves sign-ups, posts with photos and a reviewed comment through its proxy, packed for the way, encodes the smaller versions of a photo as AVIF and decodes an AVIF, each in a process without a network, lets no process that fetches from strangers reach the private network (the server's firewall refuses it), tells the operator once of a waiting case, calls the people on call at the agreed minutes while a mail lies in the mailbox for authorities or an order is not decided, and comes back from its backups after both servers are lost, without an account deleted since. A server added then converts videos, opens no connection to the private network and keeps nothing; while it is away videos play as posted. Where the machine gives a container no namespace of processes, the run says NOT CHECKED, and fails in CI | CI job `release`: `deploy/prove/run.sh` |
| The ffmpeg that ships is built from pinned sources, holds one decoder and one protocol, and makes what the hub accepts | CI job `release`: test `the_hub_accepts_what_the_ffmpeg_that_ships_makes` in `bins/ws-transcode/tests/job.rs` |
| No newer ffmpeg, x264 or libaom is out than the ones we ship | weekly CI workflow `ffmpeg.yml`: `deploy/ffmpeg.sh outdated`, `crates/ws-native/libaom/build.sh outdated` |
| Random inputs find no panic in the parsers of photos, also as AVIF, of what the AV1 encoder answers, of videos, QR codes, posts, manifests, grants, MLS messages, backups, and of what accounts and the key directory sign | weekly CI workflow `fuzz.yml`: `fuzz/run.sh` |
| Formatting | `cargo fmt --all --check`, Biome (`pnpm check`) |
| No clippy warnings | `cargo clippy ... -D warnings` (`pnpm check`, CI job `rust`) |
| No panic or wrap-around on bytes from strangers | clippy lints for indexing, arithmetic, casts and unwraps, and the calls listed in `clippy.toml`, at the top of `lib.rs` in `ws-crypto`, `ws-protocol`, `ws-storage-http`, `ws-core`, `ws-avif`, `ws-imaging`, `ws-video`, `ws-qr`, `ws-reviewer-http`, `ws-transcode-http`, `ws-transcode`, `ws-hetzner`, `ws-mail`, `ws-fetch`, `ws-web-push`, `ws-stripe`, `ws-staff`, `ws-stories`, `ws-mls`, `ws-messaging`, `ws-payments`, `ws-ops`, `ws-conformance`, `ws-node`, `ws-phone-push`, `ws-s3`, `ws-shield`, `ws-native` (not every panic, see docs/engineering.md); `scripts/rules.mjs`: `hostile-lints` |
| An exception to a lint is an `#[expect]` with a reason, so it fails once nothing needs it | clippy `allow_attributes`, `allow_attributes_without_reason` |
| No `dbg!`, `todo!`, `unimplemented!`, prints in libraries | clippy `dbg_macro`, `todo`, `unimplemented`, `print_stdout`, `print_stderr` |
| Every public Rust item is documented | `missing_docs` in `Cargo.toml` |
| A catch-all match arm never stands for a single variant | clippy `match_wildcard_for_single_variants` |
| No `any`, no non-null `!`, no `@ts-ignore`, exhaustive `switch` | `biome.json`: `noExplicitAny`, `noNonNullAssertion`, `noTsIgnore`, `useExhaustiveSwitchCases` |
| `@ts-expect-error` states its reason | `scripts/rules.mjs`: `ts-suppression` |
| Type assertions only go down | `scripts/check.mjs`: `type-assertion`, baseline `scripts/baseline/type-assertions.json` |
| Tests read no wall clock and do not sleep and then assert | `scripts/rules.mjs`: `test-clock` |
| Every migration file is in the list of migrations of its own crate, or it never runs | `scripts/rules.mjs`: `migration-listed` |
| Every test file of a crate whose integration tests share one binary is named in its `tests/all.rs`, or it never runs | `scripts/rules.mjs`: `test-listed` |
| A test that caught a mistake, as [docs/good-tests.md](docs/good-tests.md) lists them, does not disappear unseen | `scripts/rules.mjs`: `good-test` |
| README route tables match the routes | `scripts/rules.mjs`: `route-table` |
| The README settings table matches what `ws-api` reads, with its defaults | tests `the_readme_lists_every_setting_the_api_reads_and_no_other`, `the_defaults_in_the_readme_are_the_defaults`, `the_readme_rate_limit_table_holds_the_default_budgets` in `bins/ws-api/src/config.rs` |
| No em dashes, sentence-case headings | `scripts/rules.mjs`: `em-dash`, `heading-case` |
| No home paths or personal email addresses in files | `scripts/rules.mjs`: `home-path`, `email` |
| Every tool CI downloads is pinned by version and checksum or commit | review |
| Every entry of the comment corpus has a verdict and a reason the code knows, and German and English show every reason | test `the_corpus_reads_and_shows_every_reason_in_german_and_english` in `crates/ws-reviewer-http/examples/benchmark.rs` |
| Only the hub binary holds the hub media key; only ws-posts, ws-comments and ws-stories ask for its signer of publication and comment records, only ws-media for its signer of derivation records, and only ws-collaborations for its signer of figures records; it signs nothing else | test `only_the_modules_that_sign_records_ask_for_the_signer` in `crates/ws-app/tests/module_boundaries.rs`; `HubMediaKey` lives in `bins/ws-api`, which no module can depend on |
| Only the hub binary holds the franking keys, only ws-messaging asks for its tagger of encrypted messages, and only ws-moderation for its check of a reported one | test `only_the_modules_that_sign_records_ask_for_the_signer` in `crates/ws-app/tests/module_boundaries.rs`; `FrankingKeys` lives in `bins/ws-api`, which no module can depend on |
| Only ws-staff answers who signed a staff request, and only the hub and `ws-ops` binaries install that verifier, so no module can make the caller the staff log takes as its actor | test `only_the_staff_module_verifies_staff_requests_and_only_the_hub_and_ws_ops_install_it` in `crates/ws-app/tests/module_boundaries.rs` |
| systemd takes a connection for every fetch that the slots of the hub's modules let through; a new call that makes slots fails until it is counted | test `the_fetch_socket_takes_every_fetch_of_the_hub` in `bins/ws-api/src/lib.rs` |
| No binary can install the payment double: only tests and examples turn on `ws-core/testing`, and no `src` names it | test `no_binary_can_install_the_payment_double` in `crates/ws-app/tests/module_boundaries.rs` |
| No binary can ship the double of a storage bucket: only tests turn on `ws-s3/testing` | test `no_binary_can_ship_the_bucket_double` in `crates/ws-app/tests/module_boundaries.rs` |
| Only ws-mls signs with the empty FIPS 204 context | test `only_ws_mls_signs_with_the_empty_context` in `crates/ws-app/tests/module_boundaries.rs` |
| Errors are `ws_core::Problem`; routes use `#[utoipa::path]` | review |
| Plain words, active voice, no filler | review |
| Expo packages added with `npx expo install`; no analytics or tracking SDKs | review |
| Tests claim behaviour; state changes converge | review, see `docs/engineering.md` |
| A `Problem` code changes only together with the client that reads it (`packages/api-client/src/errors.ts`) | review; for the media, posts and comments codes, test `packages/api-client/test/codes.test.ts` |
| Each piece of state has one owner; no copy kept in a second place that can drift | review |
| Tests assert what a caller sees, not which internal functions were called | review |
| One test per behaviour, at the cheapest level that can show it; a dead or duplicate test goes in the same change; a pull request states its lines of tests and of source | review, see "No more tests than the behaviour needs" in `docs/engineering.md` |
| An owner decision states the alternative it rejected (`docs/engineering.md`, "Decisions") | review |
| A new crate that reads bytes from strangers is in `HOSTILE_CRATES` | review, see "New crates" in `docs/engineering.md` |

A finding of a per-line rule of `scripts/rules.mjs` that is right to keep takes `check-allow(<rule>): <reason>`, with a reason of at least three words, after the code on its line or alone on the line above. `type-assertion`, `hostile-lints`, `migration-listed`, `test-listed` and `good-test` take no marker: see docs/engineering.md. Add a row here when you add a check.
