# @whitespace/crypto

The client core for the web and for Node: account keys, signed requests, posts and post verification. It is `crates/ws-ffi` built to WebAssembly, with a typed TypeScript API over it. The protocol code and the signatures are the hub's own Rust code (`ws-protocol`, `ws-crypto`), so the client and the hub cannot disagree about a format.

The package is TypeScript source with no build step, like `@whitespace/api-client`. The WebAssembly module is committed in `src/generated`, so neither the app nor the tests need Rust.

React Native's engine, Hermes, has no WebAssembly. On iOS and Android the same Rust crate is meant to come in as a native module (see "The native binding" below). Until then `loadCrypto()` fails there with "this platform has no WebAssembly".

## Use it

```ts
import { createAccount, loadCrypto, resumeAccount } from "@whitespace/crypto";

const crypto = await loadCrypto();
const options = { baseUrl: "https://hub.example", hubRootKey, store };

// A creation that ended without a known outcome comes first.
const created = (await resumeAccount(crypto, options)) ?? (await createAccount(crypto, options));
if (!created.ok) {
  // "reservation" or outcome "not_created": no account exists, start again.
  // Outcome "unknown": the keys stay in the store, call resumeAccount later.
  throw new Error(created.step);
}

// The store now holds the root key and the session.
// created.client signs with the new device key.
await created.client.put("/profiles/me", {
  body: { handle: "someone", display_name: "Someone" },
});
```

`hubRootKey` is the hub's encoded ML-DSA-87 root key. Its key id is the audience of every signed request, so a session signs for one hub only. The app gets the key from a source it trusts, such as its build configuration, never from the hub's own answer at run time.

### Creating an account safely

The hub can create the account even when its answer never arrives: a timeout, a dropped connection or an unreadable body can all come after the commit. The keys of that account exist only on this device, so `createAccount` never drops them while the outcome is unknown:

1. It reserves an account, then makes the device key, the certificate and the enrolment body.
2. Before it sends the creation request, it stores the root key, the session and the body under `pending-account`. If that fails, nothing was sent and the keys are dropped.
3. On success it stores `root-key` and `session` and deletes the pending record.
4. On a failure that shows no account exists, the outcome is `not_created`: the record is deleted and the keys are dropped. That is a request that was never sent, the hub's `unknown_account` (no open reservation and no account with the id), or on the first attempt a refusal that any copy of the request would also get.
5. On anything else the outcome is `unknown` and the record stays: no answer, an unusable answer, a server error, a redirect, and the codes that can answer one copy while another copy created the account (`expired`, `not_yet_valid`, `replayed`, `account_exists`, `key_in_use`, and statuses 408, 409 and 429).

`resumeAccount` sends the stored body again under a new signature and finishes the same way. The hub accepts the same certificate again once the account exists and answers 200 (identity protocol section 10.8), so a lost answer is recoverable. On a resume only `unknown_account` deletes the record, because an earlier copy may have created the account. A reservation expires after 600 seconds, so a creation that never reached the hub ends in `unknown_account` on a later resume. `discardPendingAccount` gives up the record for good. `createAccount` refuses to start with a `StoreOccupiedError` while the store holds a pending account, a root key or a session.

A session after a restart:

```ts
const session = await loadSession(crypto, store, hubRootKey);
const hub = createApiClient({ baseUrl, signer: session.signer() });
```

## The API

`loadCrypto()` compiles the module the first time and returns the same promise on every later call. If compiling fails, the next call tries again. It returns a `WhitespaceCrypto`:

| Method | What it does |
|---|---|
| `generateRootKey()` | A new root key from the platform's secure random source. |
| `restoreRootKey(stored)` | A root key from `RootKey.exportForDeviceStorage()`. |
| `generateSession(account, hubRootKey)` | A new device key for an account on one hub. |
| `restoreSession(stored, hubRootKey)` | A session from `Session.exportForDeviceStorage()`. `wrong_hub` if it was made for another hub. |
| `createViewerState(hubRootKey, clock?)` | An empty directory state for verifying posts. It reads `clock`, by default `systemClock`, once per call. |
| `restoreViewerState(hubRootKey, stored, clock?)` | A stored viewer state. Only pass bytes from storage this device trusts (directory protocol section 10.4). |
| `contentId(data)`, `contentIdText(data)` | The content id of bytes. |
| `postIdText(envelope)` | The post id of a post envelope. |
| `hubAudience(hubRootKey)` | The audience of a hub. |

`RootKey`:

| Member | What it does |
|---|---|
| `verifyingKey`, `keyId` | The public key and its id. |
| `reservationBody()` | The body of `POST /identity/reservations`. |
| `certifyDevice(account, deviceKey, issuedAt)` | A device certificate for a session's `deviceKey`. |
| `revokeDevice(account, deviceKeyId, signedAt)` | The envelope and the body of `POST /identity/accounts/{account}/revocations`. |
| `exportForDeviceStorage()` | The secret key in its stored form. |
| `dispose()` | Frees the key. |

`Session`:

| Member | What it does |
|---|---|
| `account`, `accountText`, `audience`, `deviceKey`, `deviceKeyId`, `isSignedOut` | What the session is for. |
| `signer(clock?)` | A `Signer` for `createApiClient`. It reads the clock once per request. |
| `signRequest(input, deviceTime)` | The `Whitespace-Signature` header for one request. |
| `createAccountBody(certificate, rootKey, deviceTime)` | The body of `POST /identity/accounts`. It checks the certificate first. |
| `addDeviceBody(certificate, rootKey, deviceTime)` | The body of `POST /identity/accounts/{account}/certificates`. |
| `signTextPost(text, { language?, createdAt })` | A post of one text block, with its id and the body of `PUT /posts/{post_id}`. Text the hub would refuse fails here with the publish code. |

Every string that is signed (the text, the language, the method, path and query of a request) must be well-formed UTF-16. A lone surrogate fails with `invalid_input` before the module sees the string, because encoding it would replace it with U+FFFD and sign another text.
| `signOut(deviceTime)` | The body of `POST /identity/accounts/{account}/sign-outs`. A successful sign-out drops this handle's device key. Later calls cannot sign with that handle. Delete any stored session copy. |
| `exportForDeviceStorage()` | The secret key with its account and hub, in its stored form. |
| `dispose()` | Frees the key. |

`ViewerState` adds hub key certificates, pins root keys, checks key standing answers and verifies posts (posts protocol section 11). `verifyPost` returns a frozen `VerifiedPost` with the author, the times and the blocks.

Bodies come back as the types of the API spec (`components["schemas"]["NewAccount"]` and so on), so TypeScript checks that they fit the route.

### Errors

Every failure is a `CryptoError` with a `code` out of one closed set, the `ErrorCode` type. The codes of the protocol documents keep their names and meanings; the rest are listed in `crates/ws-ffi/src/error.rs`. The message is the code and nothing else, and the error has no `cause`, so a log of it shows no input. A test checks the list in `src/errors.ts` against the Rust source and against the loaded module.

### Times

Every time is a `UnixSeconds`: whole seconds since the Unix epoch, from 0 to `maxUnixSeconds` (9999-12-31T23:59:59Z). It is a branded number, so a plain number does not type-check where one is asked for. Make one with `unixSeconds(value)`, which checks it, or `unixSecondsFromMillis(Date.now())`. A `Clock` returns one, and `systemClock` reads the device clock. The module checks every time again, so a value cast past the type, such as `1.5`, `NaN` or a reading of `Date.now()` in milliseconds, fails with `invalid_input` and is never signed.

- `deviceTime`, `issuedAt`, `signedAt`, `createdAt`: the device clock, which the hub compares with its own within the allowed skew. `signer(clock)` takes the clock as a function, so an app that corrects its clock against the hub's `Date` header (identity protocol section 13) passes the corrected one.
- The viewer state takes no time per call. It reads the clock it was made with, the device's system clock, once per call, and uses the greater of that reading and its stored floor. So the floor never goes back, and a clock set back cannot make an old answer look fresh. A restored state keeps its floor.

### Storage

`SecretStore` is the interface for storing keys and the viewer state on the device: `get`, `set` and `delete` of bytes under the names `root-key`, `session`, `viewer-state` and `pending-account`. `saveSession`, `loadSession` and the others wipe the bytes they handled once the store has them.

`MemorySecretStore` keeps copies of the bytes in JavaScript memory, also of a Node `Buffer`, whose `slice` would share memory. It is for tests and for sessions that should end with the page, and it protects nothing.

## Keys and what each platform protects

The secret keys live in Rust objects behind opaque handles. The TypeScript classes keep the module's object in a private field and show only the key id and the account in `toJSON`, `String` and Node's `inspect`. No key bytes go into a string, an error, JSON or a global. The one way out is `exportForDeviceStorage()`, which the caller calls on purpose to store the key. Signing keys zeroize when dropped. Rust wipes the temporary key buffers it receives or exports. The wrapper checks and copies a stored key before the module sees it, and the glue copies the secret after every other argument, so a failed argument conversion leaves no copy in WebAssembly memory. Not everything is wiped: deriving a key in `ws-crypto` leaves copies of its seed on the WebAssembly stack, and a trap inside a call skips the wipe.

What that protects, per platform:

| Platform | Where the key is | What it protects | What it does not protect |
|---|---|---|---|
| Web (this package) | WebAssembly memory while a handle lives; at rest wherever the app's `SecretStore` puts it. | Keys do not end up in logs, crash reports, JSON or error messages by accident. A request is signed only for one hub, at one time, for one method, path, query and body. | Script on the same origin. It can read WebAssembly memory and every JavaScript value, call the signer, and read any storage the page can read. A cross-site scripting bug is a stolen device key. Web Crypto has no ML-DSA, so there is no non-extractable key to fall back on. Wiping in WebAssembly memory is best effort: the engine may keep old copies when memory grows. |
| iOS (planned) | Process memory while in use; at rest a Keychain item with `WhenUnlockedThisDeviceOnly`. | Other apps, backups and moving the key to another device. Locked-device access. | The Secure Enclave has no ML-DSA, so the key is in process memory when it signs. A compromised app process can use it. |
| Android (planned) | Process memory while in use; at rest encrypted with an AES key in the Android Keystore (StrongBox where the device has one). | Other apps, backups, and reading the stored bytes off the device without the Keystore. | The Keystore cannot sign with ML-DSA, so the key is in process memory when it signs. |

Request signatures authenticate the device and bind the request to the configured hub audience without relying on TLS. This helper reports the HTTP response and provides no cryptographic proof that the hub committed the account. A signature covers the hub's audience, the time, a nonce, the method, the path, the canonical query and the body hash, and only the device key can make it.

## Randomness on WebAssembly

Keys, nonces and hedged signatures draw from `ws-crypto`, which reads `getrandom`. On `wasm32-unknown-unknown` that is `getrandom`'s `wasm_js` backend, which calls `globalThis.crypto.getRandomValues`: Web Crypto in browsers and in Node. If the platform has no such source, generating a key or signing fails with `randomness` or `signing_failed` instead of using weaker bytes.

## The WebAssembly build

`scripts/build-wasm.sh` (also `pnpm --filter @whitespace/crypto build:wasm`) builds `ws-ffi` for `wasm32-unknown-unknown` in release mode and runs `wasm-bindgen` 0.2.130 with `--target web`. It writes:

- `src/generated/ws_ffi.js` and `ws_ffi.d.ts`, the glue `wasm-bindgen` generates;
- `src/generated/wasm.ts`, the module as one base64 string with its SHA-256.

The module is embedded so that loading fetches nothing and works the same in Node, Jest, a browser and Metro's web bundle. `--omit-default-module-path` keeps `import.meta` out of the glue, so CommonJS tools load it too.

CI compares the generated files byte for byte using the pinned Rust toolchain and wasm-bindgen CLI. Local rebuilds require the same build tools and settings. The script fixes the settings:

- `cargo build --locked` fixes every dependency version.
- The script sets the release settings itself (`opt-level=3`, LTO, one codegen unit, `panic=abort`), so no profile elsewhere changes them.
- `--remap-path-prefix` replaces the paths of the repository, the cargo home and the target directory, which panic messages would carry.
- `wasm-bindgen` removes the name and producers sections, which hold symbol names and tool versions.
- The script reads the toolchain from `rust-toolchain.toml` and runs it by name with `rustup run`, so `RUSTUP_TOOLCHAIN` or a directory override cannot swap it. It refuses any other `rustc` or `wasm-bindgen` version.
- It uses bash, POSIX tools and `sha256sum` or `shasum`, so it runs with GNU and BSD tools alike.

The `crypto-wasm-build` job in CI runs the script and fails if `src/generated` differs from what is committed. It builds `wasm-bindgen-cli` from the crate archive on crates.io after checking the archive's SHA-256 against the digest pinned in the workflow, with the lock file the archive ships. To check by hand, build from a copy of the repository at another path and compare the output.

After changing `ws-ffi`, run the script and commit `src/generated`. It needs rustup, the pinned toolchain with the WebAssembly target, and the CLI:

```sh
rustup toolchain install 1.100.1 --target wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
```

`cargo install` from the registry checks the archive against the registry index. CI pins the digest itself, `c37f6904387d19a319525c74af274c73912f3871c35555aa49f3ea64ebb2fc7a` for 0.2.130.

The `wasm-bindgen` crate in `Cargo.toml` is pinned to exactly the same version, because the glue and the module must come from the same one.

## Tests

`pnpm test` runs the unit tests in Node 24 with Jest:

- The viewer tests use `test/fixtures/viewer.json`, a post and the directory answers a viewer needs, signed deterministically from test seeds. `crates/ws-ffi/tests/viewer.rs` builds it and fails if the committed copy differs. Regenerate it with `WS_FFI_WRITE_FIXTURES=1 cargo test -p ws-ffi --test viewer`.
- The signer tests run the signer through `createApiClient` with a fake transport. They check that the method, path, raw query and body it signed are the bytes the transport sent (a percent-encoded query, an empty body and a JSON body), and read the fields of the header.
- The account tests run `createAccount` and `resumeAccount` against a fake transport: a failure before sending, a lost answer and a resume, an unusable answer, a definite refusal, a refusal on a resume, and a fetch that throws.
- The key tests check that no secret shows in JSON, strings, Node's inspection (with and without the classes' own) or errors, in hex, base64, JSON number arrays or Buffer form, with a positive control for each form. They also check that a failed argument conversion copies no secret into WebAssembly memory.
- A test imports the package in a plain Node process without Jest or Babel.

`pnpm --filter @whitespace/crypto test:hub` runs the end-to-end tests. They start the hub of `bins/ws-api/examples/test_hub.rs`, which needs Rust and `DATABASE_URL` naming a Postgres server where it may create and drop a database. They create accounts, update a profile, publish and read a post, restore a session from a store, and sign out, all through the real routes and the hub's own verifier. They recover an account whose creation answer was lost. They sign a percent-encoded query, an empty body and a JSON body, and check that changing the query, the body or the path after signing fails with `bad_signature`. They also check that the hub refuses a clock an hour behind and a session made for another hub. CI runs them in the `client-e2e` job.

The Rust side is tested in `crates/ws-ffi`: against the protocol's test vectors with the reference verifiers of `ws-protocol`, on the host and on `wasm32-wasip1`, and against the real hub routes in `bins/ws-api/tests/client_core.rs`.

## The interface of ws-ffi

`crates/ws-ffi` is written for binding generators. Its interface uses byte slices, strings, integers, `Option` and plain records; errors are one enum without data; there is no async, no I/O and no global state. Its objects (`RootKey`, `Session`, `ViewerState`) keep their mutable parts behind a `Mutex`, so every method takes `&self` and the objects are `Send + Sync`. The callers do all I/O: the hub requests, the clock and the storage.

The crate refuses the unsafe-by-accident cases itself:

- A key has one purpose. A `RootKey` certifies and revokes; a `Session` signs requests and posts. Stored forms carry their kind, so restoring a root key as a session fails with `wrong_key_kind`.
- A session is fixed to one account and one hub. It takes the hub's root key, not an audience, and refuses an encoded key of the wrong kind.
- Every signature has its context: the request signature covers the audience and the time, and the envelopes carry their structure types and context strings.
- Enrolment bodies check the certificate against the root key, the account and the session's own key before they are signed.
- Posts pass the publish rule before they are signed.
- The viewer state keeps a time floor and its pins, and stored state carries a checksum and the hub's key id.

`src/wasm.rs` is the `wasm-bindgen` adapter. It renames to JavaScript conventions, turns times into numbers and errors into an `Error` whose message is the code. It adds nothing else.

## The native binding

Recommendation: generate the iOS and Android bindings with [UniFFI](https://mozilla.github.io/uniffi-rs/) (MPL-2.0), and the React Native module with `uniffi-bindgen-react-native`, which generates a JSI module and its TypeScript from the same UniFFI interface. The `ws-ffi` interface already fits what UniFFI supports: objects, records, a flat error enum, byte vectors, strings, integers and options. Writing the Swift and Kotlin glue by hand would duplicate this interface twice and drift.

The change that adds it must:

1. Add `uniffi` to `ws-ffi` behind a feature, with `#[uniffi::export]` on the objects and functions, `uniffi::Record` on the records and `uniffi::Error` on `ClientError`. Constructors return `Arc<Self>`. Keep the plain Rust interface as it is, so the WebAssembly adapter and the tests do not change.
2. Build the static libraries for `aarch64-apple-ios`, `aarch64-apple-ios-sim` and the Android ABIs the app ships, from `rust-toolchain.toml`, and check those builds in CI.
3. Keep secret keys out of JavaScript. On native, store and load the keys inside the native module (Keychain with `WhenUnlockedThisDeviceOnly`, Keystore-wrapped storage on Android), so the stored form never becomes a JavaScript value. `exportForDeviceStorage` stays for deliberate export only.
4. Give `@whitespace/crypto` one entry for both: the WebAssembly module on the web, the native module on iOS and Android, behind the same TypeScript classes. Run the unit tests of this package against both.
5. Pin and record every new tool and dependency, and add them to `cargo deny`.

## Next steps for the app

- Store keys on the device: the native binding above, and on the web a decision on whether a session may outlive the page at all. Persisting a key in IndexedDB gives it to any script on the origin.
- Correct the clock: read the hub's `Date` header after an `expired` problem and pass the corrected clock to `signer`.
- Fetch the key directory once the hub serves signed answers, so the app can verify posts from others. The viewer state is ready for it; the hub tests play the directory role for now.
- Back up the root key. Without it the account cannot add devices or revoke a lost one.
- Hardware-backed signing, if a platform adds ML-DSA to its secure element, needs a two-step interface: one call that returns the bytes to sign, one that takes the signature. `ws-protocol` would have to expose the bytes an envelope signs.
