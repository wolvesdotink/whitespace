# @whitespace/api-client

The typed client the app uses to talk to the hub. Its types come from the OpenAPI spec in `api/openapi.json`, which the Rust side generates from its code.

The client uses only web platform APIs (`fetch`, `URL`, `TextEncoder`, `Headers`), so it runs in React Native, in a browser and in Node 24. It has no runtime dependencies.

The package is TypeScript source with no build step. Its imports name the `.ts` file, and `tsconfig.json` sets `erasableSyntaxOnly`, so Node 24 or newer runs it as it is by stripping the types, and Metro, Jest and `tsc` resolve the same imports. A test imports the package entry in a plain Node process. It logs nothing, stores nothing and sends nothing but the requests it is asked for. Between calls it holds only its configuration and, in `ReadingPasses`, the current reading pass.

## Use it

```ts
import { createApiClient } from "@whitespace/api-client";

const hub = createApiClient({ baseUrl: "https://hub.example", signer });

const result = await hub.post("/identity/accounts/{account}/certificates", {
  path: { account },
  body: { certificate },
});

if (result.ok) {
  // result.status is 200 or 201, result.data is typed by the spec.
} else if (result.error.kind === "problem" && result.error.is("expired")) {
  // The device clock is off. The hub's Date header tells by how much.
  const hubDate = result.error.read().headers.get("Date");
}
```

There is one method per HTTP method: `get`, `put`, `post`, `delete` and `patch`. Each takes a path as the spec writes it, with its `{parameters}`, and an options object with `path`, `query`, `body` and `signal` as the operation needs them. TypeScript refuses a path, a parameter or a body the spec does not have.

A call never throws, and retries nothing but a read whose reading pass the hub refused (see "Reading passes"). It returns `{ ok: true, status, data, headers }` for a success the spec lists, or `{ ok: false, error }`. The client does not check `data` against the schema: it trusts the hub to send what the spec says. The account export (`POST /identity/accounts/{account}/export`) is the one operation that answers something else: a sealed export, described in [section 10.9 of the identity protocol](../../docs/protocol/identity.md).

### The sealed export

The hub encrypts the bundle for the requesting device and binds it to the signed export request. The request body names a fresh ML-KEM-1024 encapsulation key. The hub has access to the plaintext it exports. The requesting device decrypts the sealed records with its decapsulation key. This client does not decrypt or verify it. It checks only the outer framing as the bytes arrive, and returns `ok: true` only when the stream ended exactly after the chunk marked last. Then `data` is a `SealedExport`: `{ kind: "sealed_export", bytes, length, chunks }`.

- `bytes` is ciphertext, not a readable export. Nothing in it is authenticated yet.
- An export that stops before its last chunk fails with `ApiResponseError` reason `incomplete_export`. The hub ends the stream that way when the export fails or runs past its deadline, and a broken connection looks the same. Discard what arrived and ask for a new export.
- Framing that is wrong fails with `malformed_export`. A body that fails while it is read fails with `ApiNetworkError`.
- To avoid holding a large export in memory, pass `onSealedBytes`. It receives each piece once the framing so far is right, and `bytes` is then `undefined`. If the call does not return `ok: true`, discard everything the callback received. A callback that throws ends the call with `export_callback_failed`.

After `ok: true`, the caller must open the export before using any of it: verify the export header with the hub root key and the certificates the export carries, check that it names this account, this request and this recipient key, then decrypt the chunks in order. `open_sealed_export` in the Rust crate `ws-protocol` does all of that, and `check_bundle` in `ws-core` then checks that the bundle inside ends with its end line and that the record count matches. `SealedExportFramer` is exported for callers that read the stream some other way.

The client reads each piece of caller input once: the options, each path parameter, the query and each of its names and values, the body and the signal. So a getter that returns a new value on each read cannot make it sign one value and send another. When reading the input fails, the call returns a request error and nothing is signed or sent. The `reason` depends on where it fails:

- `invalid_options`: reading the options or the query throws, for example a getter for `path`, `query`, `body` or `signal` on the options object, a getter on a path parameter or a query member, or a `toString` of a query value.
- `invalid_body`: serialising the body fails. The client reads the members of the body only when it calls `JSON.stringify`, so a getter or a `toJSON` that throws inside the body, a cycle or a `BigInt` gives this reason, as does a body that serialises to nothing, such as a function. An operation whose body is bytes, such as setting a picture, takes a `Uint8Array` and gives this reason for anything else.
- `invalid_path_parameter` and `invalid_query_parameter`: a value is missing or cannot be encoded, see the wire-safe form below.

## Signed requests

Operations that the spec marks with the `whitespace_signature` security scheme need a `Whitespace-Signature` header (identity protocol, section 10). The generator reads which ones from the spec into `src/generated/operations.ts`, so the caller never decides it.

The client does no cryptography. It calls a signer:

```ts
type Signer = (input: SignatureInput) => string | Promise<string>;

interface SignatureInput {
  method: string; // "POST"
  path: string; // "/identity/accounts/8f14.../certificates", as sent
  rawQuery: string; // after the "?", as sent, "" if none
  body: Uint8Array; // the body bytes as sent, empty if none
}
```

The signer picks the account and the key id, reads its clock, draws a new nonce, puts the audience of the hub in the canonical form, canonicalises the query, hashes the body with BLAKE3, signs, and returns the header value in base64url without padding. A client talks to one hub, so its signer has one audience.

What the client promises the signer:

- It serialises the body once. The signer gets a copy of exactly the bytes that are sent.
- The path and the raw query are in the wire-safe form described below, they are what the URL parser made of the request target, and the request is sent with exactly that URL.
- It calls the signer once per call, right before sending, and calls `fetch` once. The client itself never retries a signed request: a retry needs a new signature with a new nonce and is the caller's decision. A transport can still resend the request inside that one `fetch` call, see "Transports that resend a request".
- For each call, the client reads the options, fills the path, builds the query and serialises the body before checking whether the operation requires a signer and whether one is configured. A failure there, such as `invalid_body`, comes first, whatever the base URL and with or without a signer. After request preparation succeeds, a signed operation without a signer fails with `kind: "signature"` and `reason: "missing_signer"`, and nothing is sent. An unsigned operation never calls the signer and never sends the header.
- By default, a signed operation needs an `https:` base URL. The protocol requires a request target in origin form (identity protocol section 10.3). A forward proxy that tunnels TLS to the hub cannot read the signature or rewrite the request target, while a TLS-terminating intermediary trusted by the transport can do both. Over cleartext HTTP a transport that uses a forward proxy sends the target in absolute form, with the signature, to the proxy. After request preparation succeeds, a signed operation without a signer fails with `kind: "signature"` and `reason: "missing_signer"` for either URL scheme. With a signer configured, an `http:` base URL gives `kind: "signature"` and `reason: "cleartext_refused"` before the signer is called, unless `allowCleartextSigning` is `true`. `allowCleartextSigning` is for development against a hub that no proxy stands in front of, such as one on the same machine. Unsigned operations work over `http:` either way.
- A signed request asks `fetch` not to follow redirects, with `redirect: "manual"`. `fetch` keeps custom headers when it follows a redirect, also to another origin, so the signature could reach a server it was not meant for. This only works with a transport that honours `redirect: "manual"`: see the platform notes.
- The client first looks for evidence that the transport followed a redirect anyway. The client uses a changed final URL or a transport flag that records redirect history as evidence that a redirect was followed. A changed final URL means `response.url` is not empty and is not the URL requested. The flag is `response.redirected`. It records history in the Fetch standard, but Expo's fetch on Android sets it from the status of the response it returns (`node_modules/expo/android/src/main/java/expo/modules/fetch/NativeResponse.kt`), so it is true for a 307 that was not followed. So the flag counts unless the response is a 3xx from the URL requested, where it says nothing. With that evidence the call fails with `kind: "redirect"`, `followed: true` and the status of the last response, also when that status is a 3xx, for example a 302 without `Location` that the transport got after it followed a 307. This detects the leak after the fact. It does not prevent it: the signed request has already reached the other place.
- Without that evidence, a 3xx status or a browser's opaque redirect (`response.type` is `opaqueredirect`, status 0) fails with `kind: "redirect"` and `followed: false`.
- The check has limits in both directions.
  - It misses a followed redirect in two cases. A transport that reports neither `redirected` nor the final URL looks like one that followed nothing. A redirect that led back to the URL requested and ended there in a 3xx looks like an unfollowed one, because the URL is the same and the flag does not count for a 3xx from that URL.
  - It reports `followed: true` although nothing was followed in two cases. A transport that reports no final URL and sets the flag for an unfollowed 3xx cannot be told from one that followed, and the client assumes the worse. A transport that rewrites the URL itself and reports the rewritten one looks as if it followed a redirect. The client sends only wire-safe URLs, which Node's `URL`, Expo's `URL` and OkHttp's encode sets leave as they are (see the wire-safe form below), so this second case should not happen with the transports checked here.

## Reading passes

Some unsigned reads also return what accounts show [only to people who are signed in](../../crates/modules/identity/README.md#who-may-read-what-an-account-publishes), if the request carries a `Whitespace-Reading-Pass` header. The generator reads which ones from the spec. Give the client a `ReadingPasses` with the signed request that fetches a pass:

```ts
const hub: ApiClient = createApiClient({
  baseUrl,
  signer,
  readingPasses: new ReadingPasses(() => hub.get("/identity/reading-pass")),
});
```

It fetches a pass with the first read that takes one and the next one before that ends, once for all reads that run at the same time. When the hub refuses a pass, the client fetches another and sends the read once more. When none can be fetched, reads go without for 30 seconds before the next try. A request with a pass follows no redirect, as a signed one does not.

## The wire-safe form

The hub verifies the origin-form path byte for byte and canonicalises the query into decoded name and value pairs. The client uses a stricter URL form to keep its output stable across parsers and transports. The JavaScript `URL` class and the transports do not agree on which characters to escape. Node's `URL` and `whatwg-url-minimum` 0.2.0, which Expo installs as the global `URL` (`node_modules/expo/src/winter/url.ts`), keep `|` and `'` in a path as they are. OkHttp, which Expo's fetch uses on Android, escapes `|`, `^`, `` ` ``, `{`, `}` and a space in a path segment (its `PATH_SEGMENT_ENCODE_SET`, read from the bytecode of OkHttp 5.3.2 in the local Gradle cache). A path signed as `/api|v1/profiles/me` would be sent as `/api%7Cv1/profiles/me` and fail with `bad_signature`.

So the client signs and sends only URLs in one form that neither side rewrites:

- The path is segments separated by `/`. Each segment is RFC 3986 unreserved characters (`A-Z a-z 0-9 - . _ ~`) and `%XX` escapes with upper-case hex. No segment is empty, `.` or `..`.
- A path parameter is percent-encoded byte by byte from its UTF-8 form, everything but the unreserved characters, `! * ' ( )` included, which `encodeURIComponent` leaves alone. An empty value, `.`, `..` or a lone surrogate gives `invalid_path_parameter`.
- The query is `name=value` pairs joined with `&`. Names and values are encoded the same way, so a space is `%20`, never `+`. A lone surrogate gives `invalid_query_parameter`. A `null` or `undefined` value is left out, and an array gives one pair per item.
- `createApiClient` throws a `TypeError` if `baseUrl` has user info, a query or a fragment, also an empty one as in a URL that ends in `?` or `#`, or if its path, as the URL parser gives it, is not in this form after one trailing `/` is dropped. So `https://hub.example/api|v1` and `https://hub.example/api%7cv1` (lower-case hex) are refused. A character the parser escapes itself, such as a space or `^`, is accepted in its escaped form.
- A path of the spec with characters outside the form gives `path_not_wire_safe`.
- After it builds the URL and before it signs, the client checks that the path and query of the parsed URL are in the form and equal what it built. Otherwise, for example for a `%2E%2E` segment that the parser reads as `..`, the call fails with `path_changed`. Nothing is signed or sent.

The transports were checked as far as their sources in `node_modules` and the Gradle cache go. The OkHttp in the Gradle cache is 5.3.2. React Native 0.88 names OkHttp 4.9.2 in `gradle/libs.versions.toml`, and the version the app resolves at build time was not checked. This README relies on 4.9.2 escaping the same characters.

## Errors

`error.kind` says what failed:

| Kind | Class | Meaning |
|---|---|---|
| `problem` | `ApiProblem` | The hub answered with `application/problem+json`. `status` is the HTTP status. `is(code)` says whether the problem has that code. `read()` returns `code`, `type`, `title`, `detail`, `instance`, `pointer`, `extensions` for members the spec does not declare, and the response `headers`. |
| `response` | `ApiResponseError` | The hub answered with something the spec does not allow: an error without a problem body, a body that is not JSON, a success status the spec does not list. `reason` says which. `read()` returns the response `headers`. |
| `network` | `ApiNetworkError` | `fetch` rejected. `aborted` is true if the caller's signal ended the call. |
| `redirect` | `ApiRedirectError` | A signed request was redirected. `followed` says whether the transport followed the redirect although the client asked it not to. |
| `signature` | `ApiSignatureError` | The request was not signed, so it was not sent. |
| `request` | `ApiRequestError` | The request could not be built, so it was not sent. |

A problem body is read member by member, as RFC 9457 section 3.1 says. A member of the wrong type is ignored: `type` becomes `about:blank`, and `title`, `detail`, `instance`, `pointer` and `code` become null. So a problem without a title, or with a `status` member that is a string, still has its code. The `status` member is never read, because the HTTP status is the status. Only a body that is not a JSON object is an `invalid_problem`.

Branch on a problem with `error.is("expired")`. It compares the code the hub sent with the string you pass, and is false when the hub sent no code. `read()` returns a new plain object on each call, with new `extensions` and a new `Headers`, so changing it changes nothing in the error.

An error may end up in a log, a crash report or an error tracker. Such a tool may read own properties, walk the prototype chain and call every getter, or call `toJSON`. The hub and the transport decide what a problem, a header or a body says, and any of it may hold a secret. The spec gives the problem code only a pattern, not a list, so the client cannot tell a real code from other text either. So no error has a property, own or inherited, data or getter, that holds text or headers from the hub or from a transport. Its properties are:

- `name`, the class name, on the prototype;
- `kind`;
- `message`, a fixed sentence that holds at most the status number and the `reason`;
- `status`, an integer from 0 to 999 (a transport that gives anything else gets 0);
- `reason`, one of the client's own words;
- `aborted` and `followed`, booleans.

What the hub sent is kept in a module-level `WeakMap` and comes out only through `is` and `read`, methods that no logger calls. `String(error)`, `JSON.stringify(error)` (through `toJSON`), `console.error` and Node's `util.inspect` (through the `Symbol.for("nodejs.util.inspect.custom")` method, which needs no Node import) show the class, the message and the properties above. With `customInspect: false`, Node also shows the stack, which holds the fixed message and the call sites. No error has a `cause`. The platform's error from `fetch`, the signer or `JSON.parse` can quote a request body, a signature or a response body, so the client drops it and keeps only a fixed reason or `aborted`.

The codes a caller branches on are typed for the media and posts routes: `mediaProblemCodes` and `postProblemCodes` list them, and `knownCode(problem, codes)` returns the problem's code if it is one of them, or null. A test reads the codes from the Rust sources of the media and posts modules and fails when either list differs, so a code changes here together with the hub.

The result of a failed call is `{ ok: false, error }` and holds nothing else. A successful result holds `data` and `headers` from the hub on purpose: they are what the caller asked for, so do not log a successful result whole.

## Regenerate after the spec changes

```sh
pnpm --filter @whitespace/api-client generate
```

This writes `src/generated/openapi.ts` with `openapi-typescript` and `src/generated/operations.ts` with the table of signed operations and success bodies, which `scripts/operations.ts` reads from the spec, and `src/generated/ops.ts` with both for the operations service's document, `api/ops.openapi.json`. Commit them. A test renders them again in memory and fails if the committed files differ.

`createOpsClient(config)` is the same client over the operations service's routes (`bins/ws-ops`), typed by `ops.ts`, so the admin app's types follow that document as the hub's follow `api/openapi.json`. `opsProblemCodes` lists the service's own codes, held to `bins/ws-ops/src/problems.rs` by the test of the code lists. Rejected: one client over both documents, which would let a hub request name a route of the service and the other way round; a hand-written type of the answer, which no test would hold to the document.

The generator stops with an error on anything in the spec that the client does not handle yet, such as a header parameter, a request body that is not JSON, a security scheme other than `whitespace_signature` and an optional `whitespace_reading_pass`, or a response key other than an exact 2xx, 4xx or 5xx status or the ranges `4XX` and `5XX`. A success range such as `2XX`, a `default` response and 1xx or 3xx statuses are refused, because the client and its result types know only the exact success statuses the spec lists. Teach `scripts/operations.ts` and `src/client.ts` about it first. `test/operations.test.ts` has a small spec for each refusal.

Biome ignores the generated files: they match the `**/generated` pattern in `biome.json`.

## Platform notes

- Signed calls need a transport that honours `redirect: "manual"`. The app must not rely on the hub never redirecting. In the installed Expo 58 and React Native 0.88 there are two transports (the paths are under `apps/mobile`):
  - Expo's fetch honours it. Expo installs it as the global `fetch` unless `EXPO_PUBLIC_USE_RN_FETCH` is `1` or `true` (`node_modules/expo/src/winter/runtime.native.ts`). It passes `redirect` to the native side (`node_modules/expo/src/winter/fetch/fetch.ts`). On Android it turns off OkHttp's `followRedirects` and `followSslRedirects` for any mode other than `follow` (`node_modules/expo/android/src/main/java/expo/modules/fetch/NativeRequest.kt`). On iOS it hands `nil` to the redirect completion handler unless the mode is `follow`, so the 3xx response comes back (`node_modules/expo/ios/Expo/Fetch/NativeResponse.swift`).
  - React Native's legacy fetch does not. It is `whatwg-fetch` over `XMLHttpRequest` (`node_modules/react-native/Libraries/Network/fetch.js`), and `whatwg-fetch` does not read the `redirect` option at all. On iOS the networking layer passes the next request of a redirect on to the session (`node_modules/react-native/Libraries/Network/RCTHTTPRequestHandler.mm`). On Android the OkHttp client is built without `followRedirects(false)`, so it follows them (`node_modules/react-native/ReactAndroid/src/main/java/com/facebook/react/modules/network/OkHttpClientProvider.kt`). It does report the final URL as `response.url`, so the client detects a followed redirect after the fact, as described above.

  So for redirects, Expo's fetch is the one that works: the app must keep it as the global `fetch` and not set `EXPO_PUBLIC_USE_RN_FETCH`, or pass a `fetch` that honours `redirect: "manual"` in the configuration. That settles redirects only. Expo's fetch on Android also resends some requests on its own (next section), so neither transport checked here is shown to be fit for signed calls yet.
- The client sets no `cache` option, except `reload` for a call that asks for it. React Native's `fetch` adds a `_=<time>` query parameter for `no-store` and `no-cache`, which would change a signed query after signing.

## Transports that resend a request

The client never retries, but a transport may send the same request again inside one `fetch` call. The copy carries the same bytes, so the same signature, time and nonce. A signed call needs a transport that does not do that. What was checked for each transport, with the paths under `apps/mobile` unless they say otherwise:

- Expo's fetch on Android resends. Its OkHttp client comes from React Native's `OkHttpClientProvider.createClient` (`node_modules/expo/android/src/main/java/expo/modules/fetch/ExpoFetchModule.kt`). Neither Expo nor React Native calls `retryOnConnectionFailure` anywhere under `android/src/main/java` or `ReactAndroid/src/main/java`, so OkHttp's default applies. In the bytecode of OkHttp 5.3.2 in the local Gradle cache (`okhttp3.OkHttpClient$Builder` and `okhttp3.internal.http.RetryAndFollowUpInterceptor`), that default is true, and the interceptor sends the same request again after a connection failure it counts as recoverable, after a 408 (OkHttp can resend after a 408 when connection retries are enabled, the response before it was not a 408, the body can be resent, and `Retry-After` is absent or parses as a decimal integer equal to zero), after a 503 with `Retry-After: 0` unless the response before was also a 503, and after a 421 on a coalesced HTTP/2 connection. None of these checks `followRedirects`, which is the only thing Expo turns off for `redirect: "manual"` (`NativeRequest.kt`). Expo builds the body from a byte array, which is not a one-shot body, so a `POST` is resent with its body. React Native 0.88 names OkHttp 4.9.2, not 5.3.2. The 4.9.2 source of `RetryAndFollowUpInterceptor` in the OkHttp repository has the same branches. No local copy of 4.9.2 was read, and the version the app resolves at build time was not checked.
- Expo's fetch on iOS uses a `URLSession` with `URLSessionConfiguration.default` (`node_modules/expo/ios/Expo/Fetch/ExpoFetchModule.swift`). Whether `URLSession` resends a request on its own is decided in Apple's closed source. Not verified.
- React Native's legacy fetch on Android uses the same `OkHttpClientProvider` (`node_modules/react-native/ReactAndroid/src/main/java/com/facebook/react/modules/network/NetworkingModule.kt`), so it resends in the same cases, and it also follows redirects. On iOS it uses a `URLSession` with the default configuration (`node_modules/react-native/Libraries/Network/RCTHTTPRequestHandler.mm`). Not verified, as for Expo on iOS.
- A browser: nothing in `node_modules` says whether it resends. Not verified.
- Node: its `fetch` is the undici built into Node (8.14.1 in Node 26.15.0 here), and its source is not in `node_modules`. Not verified.

What the protocol does with a copy (identity protocol sections 10.7 and 11):

- If the hub accepted the first copy, it recorded the nonce in the atomic step of section 11, or of section 10.8 for an enrolment request. A copy that passes the earlier checks finds the record and is refused with `replayed`. A copy can also be refused before that, for example with `expired` once its time window has passed, or with `wrong_signer` if the key was revoked in between.
- If the first copy failed before that step, for example because it never reached the hub, a proxy answered 503, or it failed with `bad_signature`, the hub has no record. The copy is checked as if it were the first, and the hub may accept it.
- The caller sees only the answer to the last copy. So a call whose first copy the hub accepted can come back as a problem with `is("replayed")` true. That says only that the hub recorded the nonce of an earlier copy. Section 11 says a request that passed the replay step and then failed, for example because the handler refused it, keeps its record, so the caller cannot tell from `replayed` whether the operation ran. When the first copy failed before the replay step, the caller sees the answer to the copy, and the hub may have acted on it. Whether a retried operation runs twice is a question for the API, such as idempotency keys, which section 11 leaves open.
- Section 16 notes that the reference implementation in `crates/ws-protocol` never returns `replayed`. The replay records are the hub's state, so a hub that answers `replayed` keeps them itself.

Choosing or building the transport for signed calls is a decision for the change that wires the client into the app. This package does not make it. It accepts any `fetch` in its configuration.
