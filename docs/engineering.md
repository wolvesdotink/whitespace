# Engineering rules

How we change this code. [docs/PLAN.md](PLAN.md) says what we build, [CONTRIBUTING.md](../CONTRIBUTING.md) how to build and check it, and [AGENTS.md](../AGENTS.md) which check enforces which rule. This page says how to think about a change, with an example from this repository for each rule.

Some of the ideas follow pstack (https://github.com/cursor/plugins/tree/main/pstack, MIT licence).

## Smallest change, and subtract first

Before you add code, look for code the change makes unnecessary and remove it. The smallest change that does the job is the easiest to review and the hardest to get wrong.

Example: `crates/ws-core/src/erasure.rs` and `crates/ws-core/src/usage.rs` each parsed an account id with their own hex loop. When the hex loop had to stop panicking, the erasure event started calling `usage::parse_account`, and one of the two loops went away instead of both being fixed.

## Data shape before logic

Decide what the data looks like before you write the code that uses it. If the shape is right, the code is short. If the code keeps checking the same thing, the shape is wrong.

Example: `Signed<T>` in `crates/ws-protocol/src/envelope.rs` used to keep the raw bytes and index into them for the signer and the structure type each time it was asked. It now parses them once into typed fields (`structure_type`, `signer`, `signed_len`), so no later read can index out of range. The next section names the same type for the rule it follows.

## Types that refuse wrong states

A value that can be wrong will be wrong one day. Make the type refuse it, so the compiler or the parser says no before any logic runs.

In Rust:

- Parse, do not validate: `Signed<T>` in `crates/ws-protocol/src/envelope.rs` reads the header once into typed fields, so code that holds one does not read the bytes again.
- Name each variant in a `match` on our own enums. A catch-all arm takes a new variant silently (clippy `match_wildcard_for_single_variants`).
- In the crates that read bytes from strangers (`ws-crypto`, `ws-protocol`, `ws-storage-http`, `ws-core`, `ws-imaging`, `ws-reviewer-http`, `ws-stories`), no index, slice, arithmetic or cast may panic or wrap. Use `get`, slice patterns, `first_chunk`, `split_at_checked`, `as_chunks`, `checked_*`, `saturating_*` for positions bounded by a length, `try_from` and `char::to_digit`. The block at the top of each crate's `lib.rs` turns these lints on outside tests, and `hostile-lints` in `scripts/rules.mjs` fails on any `allow` or `expect` that turns one of them off again. The same block refuses the calls listed in `clippy.toml` (`disallowed-methods`, `disallowed-macros`): `split_at`, `copy_from_slice`, `chunks` and `windows`, `repeat`, the `pow` of every integer type, `Duration::from_secs_f64` and its kin, `Iterator::sum` and `product`, the index methods of `Vec` and `String`, and the `assert!` family.
- Not every panic is caught. No check refuses `vec![x; n]` or `Vec::with_capacity(n)` with an `n` the input chooses (an allocation the input sizes), the index of a `HashMap` or `BTreeMap` (`map[&key]`), `RefCell::borrow_mut`, deep recursion, a loop that does not end, a call missing from the lists, or a panic inside a dependency. Bound every length and count before you allocate. Each parser needs a fuzz target. [`fuzz/`](../fuzz/README.md) holds five, which CI runs once a week, and names what they read. For the other parsers the property tests in `crates/ws-protocol/tests/properties.rs` are the nearest thing, and a review of a new parser asks for a fuzz target.
- An explicit, reasoned exception beats a silent default. Where an index cannot fail by construction and no type shows it (a value masked to 6 bits into a table of 64), put `#[cfg_attr(not(test), expect(clippy::indexing_slicing, reason = "..."))]` on that one statement, with a reason of at least three words. Do not write `.get(i)` with a fallback value, `unwrap_or_default()` or an `if let Some` without an `else` instead: if a later change breaks the invariant, the exception fails loudly and the fallback gives plausible wrong output. `pnpm check` lists every exception. A parser that meets a state it cannot reach returns `None`, `Malformed` or a 500, never a default.
- No `unsafe`: `unsafe_code = "forbid"` in the workspace lints of `Cargo.toml`. `crates/ws-native` denies it instead, and lifts that in `src/entry.rs`, which Swift and Kotlin call and where Kotlin hands over the open file that a person picked, in `src/libaom.rs`, which holds the one call into the encoder of photos, and in `examples/node_library.rs`, which the tests load. What the macros of UniFFI expand to is unsafe too, and rustc does not apply the lint to it.

In TypeScript:

- A union with a `kind` field instead of flags: `ApiError` in `packages/api-client/src/errors.ts`. A `switch` over it must cover every case (`useExhaustiveSwitchCases`).
- No `any`, no non-null `!`, no `@ts-ignore`. A type assertion (`as T`) is a claim the compiler cannot check. The ones we have are counted per file in `scripts/baseline/type-assertions.json`, and the count may only go down. Test support (`testing/` folders, `test-utils`) is counted; only the tests themselves are not. A `biome-ignore` comment for the rule still counts as a place.
- The count cannot see every unchecked claim, so a review looks for these: `JSON.parse` (or another function that returns `any`) into a typed binding, such as `const p: Profile = JSON.parse(text)`, which needs no `as`; and a generic helper such as `cast<T>(value: unknown): T`, which counts once however many places call it.

## Guards at the boundary, pure logic inside

Check input once, where it enters: the parser, the route handler, the config reader. Inside, functions take types that are already valid and do not check again. Pure functions inside are easy to test without a database or a network.

Example: `bins/ws-api/src/config.rs` reads every `WS_API_*` setting through one `Vars` lookup and refuses to start on a bad value. The rate limiter then works with `ClassLimits`, not strings. The rules in `scripts/rules.mjs` are pure functions from a path and a text to findings; `scripts/check.mjs` does all the file reading.

## Operations that change state converge

Every operation that changes state may run twice: a retry, a redelivery, a crash between two steps. Running it again must lead to the same state, not to a second copy or an error.

Example: the outbox delivers at least once (`crates/ws-core/src/dispatch.rs`), and each delivery carries the event id so handlers can stay idempotent. The erasure handler of every module removes an account's rows with a delete that is a no-op the second time (`crates/modules/costs/src/store.rs`, `erase`).

## Fix the cause and the pattern

When you find a bug, ask why the code let it happen, and fix that. Then search for the same mistake elsewhere and fix it there too, or write down where it is.

Example: the fixture URL with a user and password that only the CI secret scan caught was the third mistake of its kind. The fix was a rule (`credential-url` in `scripts/rules.mjs`) that names the file and line, and the one other URL it found, in `crates/ws-app/src/config.rs`.

## Tests claim behaviour

A test name is a sentence about what the code does, and the test proves that sentence. Test what a caller can see, not how the code does it. A test that cannot fail proves nothing: break the code once and watch the test fail.

Example: `a_route_without_a_class_stops_the_start` in `bins/ws-api/tests/rate_limit.rs`. Tests must be deterministic: no wall clock, no fixed sleep followed by an assertion. Wait for the state you expect with a deadline, as the tests in `crates/ws-core/tests` do.

### No more tests than the behaviour needs

A test costs time on every run and reading on every change, so a test that shows nothing another test shows does not belong.

- One test per behaviour, at the cheapest level that can show it: a unit test before a test with a database, that before a test against the hub, that before a browser test. A browser test is for what only a browser shows. A test over a mock does not show what the real database, hub or browser does.
- Add a case to an existing test before you write a new one. Tests that differ only in their input are one test over a list of cases. Each case carries a label that the failure message prints.
- When a change makes a test dead, or a duplicate of another, delete it in the same change. A test is a duplicate only when another test fails on every break that it fails on. A test that the table in `AGENTS.md` names stays, or moves together with its row.
- A review finding gets a test when the behaviour was wrong, or when no test fails if that behaviour breaks. A finding about the words of a document, a comment or a name gets none.
- A README states decisions and what a reader needs. It does not state numbers or cases that would each need their own test. A table that one test compares with the code, such as the settings table, stays.
- A pull request says how many lines of tests and of source it adds, from `git diff --numstat` against its base. Tests are the files under a `tests`, `__tests__`, `test` or `e2e` folder, files named `*.test.*`, and Rust modules under `#[cfg(test)]`; generated files count as neither. Where the tests are more than twice the source, it says why.

## Prove it on the real thing

Mocks agree with your assumptions. The integration tests run against a real Postgres, the client tests in `packages/crypto` run against a real hub process (`bins/ws-api/examples/test_hub.rs`, CI job `client-e2e`), the browser suite in `apps/mobile/e2e` runs the exported web build in Chromium against the same hub, and the WebAssembly module in `packages/crypto` is rebuilt from source in CI and compared byte for byte (`crypto-targets`).

## Explain a measured number

A limit, a timeout or a size in the code needs a reason a reader can check: a measurement, a protocol section or a calculation. Write the reason next to the number.

Example: `TESTED_HOLDERS` in `bins/ws-api/src/metering.rs` says how many accounts one metering step is tested for, and the test that shows it fits. The timeout of the `rust` job in `.github/workflows/ci.yml` says how long the tests took when the old limit cancelled them.

## Comments

A comment says why, or what a reader cannot see from the code: the protocol section, the invariant, the case that broke. It does not repeat the code. When you change code, change its comment in the same commit. Do not delete a comment you do not understand; find out what it guards.

Every public item has a doc comment (`missing_docs`). An exception to a lint is an `#[expect]` that says why in its `reason`: unlike `#[allow]`, it fails the build once the code no longer needs it. Clippy refuses an outer `#[allow]` (`allow_attributes`). The inner `#![allow(dead_code)]` at the top of the shared test helpers stays an `allow`, because some test targets use every helper and an `expect` would fail there.

## Small, verifiable steps

Make one change at a time and check it before the next. A commit holds one idea, and its message says why and what it changes. A step you cannot check is a guess.

## Reviews

A review looks for what the tests cannot see: a wrong shape, a missing case, a rule from docs/PLAN.md broken in spirit. It does not argue about what a check could enforce; add the check instead. The rules marked "review" in [AGENTS.md](../AGENTS.md) are the ones no check holds yet.

## Encode the lesson

When the same mistake comes back, make a machine catch it. Prefer, in order: a type, a compiler or clippy lint, a Biome rule, a test, a rule in `scripts/rules.mjs`, a CI job. Each check names the file and line and says what to write instead. When a check of `scripts/rules.mjs` finds a place that is right as it is, mark that place with a reason of at least three words: in a comment after the code on its line, which covers that line, or in a comment alone on the line above, which covers the next line only:

```text
// check-allow(test-clock): the hub checks signatures against the system clock.
```

Then add the rule to the table in [AGENTS.md](../AGENTS.md).

## New crates

Before the first commit of a new crate:

- It takes the workspace lints: `[lints] workspace = true` in its `Cargo.toml`.
- If it reads bytes from strangers (requests, uploads, files or images a client sends, answers of a provider), add it to `HOSTILE_CRATES` in `scripts/rules.mjs` and put the block from `crates/ws-protocol/src/lib.rs` at the top of its `lib.rs`. A crate that cannot meet the lints in its first change gets a row in the table under "Scoped out, with counts", and a sentence above the table says why. No check sees a crate that is missing from the list: the review of a new crate asks whether it reads such bytes.
- A module crate depends on no other module crate (`crates/ws-app/tests/module_boundaries.rs`).

## Decisions

Choices made when these checks were added, with the alternative we did not take. Change them here if the reason no longer holds.

- **One command, CI without cargo.** `pnpm check` runs the script rules, Biome, rustfmt and clippy. The CI job `checks` runs `pnpm check --no-cargo`, because the `rust` job already runs rustfmt and clippy, and it is the only job that runs Biome. Measured on a 16-thread machine: 4 s with a built `target` folder, 41 s with an empty one (dependencies are built at `opt-level = 1`), 2.5 s with `--no-cargo`. Rejected: running clippy in both jobs, which costs a second full build; and keeping Biome in the `js` job (`pnpm lint`) while `checks` skips it, which would split the one command in two.
- **Refused calls through `clippy.toml`.** The workspace turns `disallowed_methods` and `disallowed_macros` off, and the hostile block turns them on, so the lists apply where the panic lints do. Rejected: a rule in `scripts/rules.mjs` that greps for the calls, which cannot tell `slice::split_at` from a method of the same name on our own types; and refusing `vec!`, which would flag every literal list.
- **Panic lints per crate, not per workspace.** The hostile-input lints sit in a `#![cfg_attr(not(test), warn(...))]` block in each crate's `lib.rs`, and `scripts/rules.mjs` (`hostile-lints`) fails when a listed crate lacks the block or turns one of its lints off outside a single reasoned `expect`. Rejected: a `[lints]` table per crate, which Cargo does not combine with `workspace = true`; and the lints for the whole workspace, which would fail on 197 places in the other crates (see "Scoped out, with counts").
- **Test clocks as a script rule.** Rejected: clippy `disallowed-methods`. `clippy.toml` holds one list for every crate, the panic list is on only outside tests of the hostile crates, and a clock list would need the opposite: on in the tests of all 19 crates, through an attribute in each. `Instant::now` is not flagged, because deadlines in poll loops need it. A sleep passes when a block around it, counted by braces, is a `loop`, a `while` or a `do`, or names a deadline or a timeout, or when the test runs on tokio's paused clock; a `for` over a fixed count is not a poll. The rule reads imports, so `use tokio::time::sleep` and `SystemTime as Clock` do not hide a call, and it treats `test_support.rs` and `#[cfg(all(test, ..))]` items as tests. `performance.now()` passes in a file that uses jest's fake timers, which start it at 0.
- **`wildcard_enum_match_arm` stays off.** It would fail on 49 places, most of them mappings over large or foreign error enums where a catch-all is the intent. `match_wildcard_for_single_variants` catches the worst case.
- **Type assertions by baseline.** `noUnsafeTypeAssertion` runs with a per-file count that may only shrink. Rejected: `biome-ignore` comments, which say nothing a count does not and would take a place out of the count, so they count as places; and rewriting the casts in this change, which is a mass edit.
- **TypeScript 7 checks the types, TypeScript 6 stays as a library.** The `typecheck` scripts run the `tsc` of the root `package.json`, TypeScript 7, whose compiler is native code. On a busy 16-thread machine `pnpm typecheck` took 9 to 11 s instead of 109 s, and the phone app alone 2.4 to 4 s instead of 28 s. The apps and packages keep TypeScript 6, because `openapi-typescript` and three of our own tests import its JavaScript interface. When those can use version 7, one version goes. Rejected: `tsc --incremental`, which took 6 s for the phone app when nothing had changed and 20 s after a change to one file; one version everywhere, which breaks those imports.
- **Prints allowed at crate level in binaries.** `ws-api`, `ws-rootkey`, `ws-worker` and the test hub talk to a terminal. Rejected: an allow on each of 19 lines.
- **README tables compared, not generated.** The tables carry prose a generator cannot write. The route tables are compared with `api/openapi.json` by `scripts/rules.mjs` (`route-table`), the settings table of the root README by tests in `bins/ws-api/src/config.rs`. What `route-table` checks, in every Markdown file:
  - A route table is any table with a column whose cells hold only routes (`` `GET /path` ``, several to a cell allowed), whatever the column is called. A route with `...` stands for a prefix and is skipped. A file that says "Mounted under `/x`" lists its routes without that prefix.
  - Every route the column holds is an operation of `api/openapi.json`.
  - A column named `Answers`, `Statuses` or `Status` lists exactly the statuses of the operation, except that 429 may be left out.
  - A table of routes, one per row, lists every operation under each first path segment its routes use. A table that lists a part on purpose carries a `check-allow(route-table)` marker above its header, and then each operation it leaves out must be in a route table of another file.
  - It does not check prose, a status that a table names in a column with another name (such as `Answer`), or that two tables agree with each other.
- **Allowlists in the text rules.** `email` allows example domains and no-reply addresses, `credential-url` allows only the local development database `whitespace:whitespace` on localhost, and a password that is a placeholder (`${PASSWORD}`, `$PASSWORD`, `{password}`). `secret-literal` makes no exception for test vectors: none holds a key or a token of a known service. Rejected: no exceptions, which would flag `compose.yaml` and CONTRIBUTING.md.
- **Quoted texts are not ours.** Files under a folder named `licenses` or `third_party` hold upstream licence texts and notices, quoted word for word with their authors' names and addresses. `email`, `heading-case`, `em-dash` and `home-path` skip them; `email` and `heading-case` also skip a file named `LICENSE`. Rejected: a marker on each line, which would change the quoted text.
- **German headings.** German capitalises every noun, so `heading-case` skips a heading with an umlaut, `ß` or a German article, conjunction or preposition, and every heading of a file whose name ends in `.de.md`. Rejected: a list of German nouns, which would never be complete.
- **Mutation testing on demand.** cargo-mutants is a command to run on a parser you change, not a CI job. One file of `ws-protocol` took 45 minutes, and the crate has 1781 mutants. Rejected: a CI job with `--in-diff` on every pull request, which would add an hour to a pull request that touches a large parser and fail on mutants that change nothing. See "Mutation testing" below.

### Scoped out, with counts

The panic and wrap lints, with the calls of `clippy.toml`, cover the crates that read bytes from strangers. The same lints find this many places in the code of the other crates, outside tests. The order is the order to take them on. `ws-storage` and `ws-api` parse ids and client addresses from requests before any signature check: the places that do so (`crates/ws-storage/src/ids.rs`, and `client_key` and `gcra` in `bins/ws-api/src/rate_limit.rs`) are rewritten already, except the shard index of `Shards::lock`, which is a remainder by a length that is never 0. The rest of `ws-storage` reads objects and pages that providers return, the modules read signed requests and uploads, and the rest read little from outside.

| Crate | Places |
| --- | --- |
| `ws-storage` | 57 |
| `ws-api` | 12 |
| `directory` | 19 |
| `media` | 14 |
| `posts` | 17 |
| `profiles` | 27 |
| `social` | 13 |
| `identity` | 9 |
| `ws-ffi` | 18 |
| `ws-rootkey` | 8 |
| `costs` | 2 |

To take on a crate, put the block from `crates/ws-protocol/src/lib.rs` into its `lib.rs`, add the crate to `HOSTILE_CRATES` in `scripts/rules.mjs` and fix what clippy finds.

## Mutation testing

cargo-mutants changes the code one operator at a time and runs the tests: a change no test notices shows a gap. Run it on the parser you changed, after the tests pass:

```sh
cargo install --locked cargo-mutants --version 27.1.0
cargo mutants --in-place -p ws-storage-http -f crates/ws-storage-http/src/range.rs
```

A surviving mutant is either a missing test or a change that does not alter behaviour. Add the test, or say in the review why the mutant is harmless.

What it found when we first ran it:

- `crates/ws-storage-http/src/conditional.rs` and `range.rs`: 49 mutants in 8 minutes, 4 survivors. No test sent a `Range` header with spaces or tabs, so removing any of the four trims passed. One of the four trims did nothing the other three did not do, and went away; a test now covers the other three.
- `crates/ws-protocol/src/base64.rs`: 29 mutants in 45 minutes, 3 survivors. A lone final `A` has no bits set, so only the length check refuses it, and no test tried it; one does now. The other two turn `|` into `^` where the bits do not overlap, which changes nothing.

The time goes to linking: every mutant relinks each test binary of the crate, 22 for `ws-protocol`.
