# @whitespace/api-client

The typed client the app uses to talk to the hub. Its types come from the OpenAPI spec in `api/openapi.json`, which the Rust side generates from its code.

The client uses only web platform APIs (`fetch`, `URL`, `URLSearchParams`, `TextEncoder`, `Headers`), so it runs in React Native, in a browser and in Node 24. It has no runtime dependencies.

The package is TypeScript source with no build step. Its imports name the `.ts` file, and `tsconfig.json` sets `erasableSyntaxOnly`, so Node 24 or newer runs it as it is by stripping the types, and Metro, Jest and `tsc` resolve the same imports. A test imports the package entry in a plain Node process. It logs nothing, stores nothing and sends nothing but the requests it is asked for. Between calls it holds only its configuration.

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
} else if (result.error.kind === "problem" && result.error.code === "expired") {
  // The device clock is off. result.error.headers has the hub's Date.
}
```

There is one method per HTTP method: `get`, `put`, `post`, `delete` and `patch`. Each takes a path as the spec writes it, with its `{parameters}`, and an options object with `path`, `query`, `body` and `signal` as the operation needs them. TypeScript refuses a path, a parameter or a body the spec does not have.

A call never throws and never retries. It returns `{ ok: true, status, data, headers }` for a success the spec lists, or `{ ok: false, error }`. The client does not check `data` against the schema: it trusts the hub to send what the spec says.

The client reads each piece of caller input once: the options, each path parameter, the query and each of its values, the body and the signal. So a getter that returns a new value on each read cannot make it sign one value and send another. If reading the input throws, for example in a getter or a `toString`, the call fails with `kind: "request"`, `reason: "invalid_options"`, and nothing is signed or sent.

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
- The path and the raw query are what the URL parser made of the request target, and the request is sent with exactly that URL. If the parser would change the path the client built, for example a `..` segment, the request is refused before signing.
- It calls the signer once per call, right before sending. It never resends a signed request: a retry needs a new nonce and is the caller's decision.
- A signed operation without a signer fails with `kind: "signature"`, `reason: "missing_signer"`, and nothing is sent. An unsigned operation never calls the signer and never sends the header.
- A signed request asks `fetch` not to follow redirects, with `redirect: "manual"`. `fetch` keeps custom headers when it follows a redirect, also to another origin, so the signature could reach a server it was not meant for. A redirect comes back as `kind: "redirect"` with `followed: false`. This only works with a transport that honours `redirect: "manual"`: see the platform notes.
- If the response shows that the transport followed a redirect anyway, because `response.redirected` is true or `response.url` is not the URL requested, the call fails with `kind: "redirect"` and `followed: true`. This detects the leak after the fact. It does not prevent it: the signed request has already reached the other place.

## Errors

`error.kind` says what failed:

| Kind | Class | Meaning |
|---|---|---|
| `problem` | `ApiProblem` | The hub answered with `application/problem+json`. It has `status`, `type`, `title`, `detail`, `instance`, `pointer` and `code`, `extensions` for members the spec does not declare, and the response `headers`. `status` is the HTTP status. |
| `response` | `ApiResponseError` | The hub answered with something the spec does not allow: an error without a problem body, a body that is not JSON, a success status the spec does not list. `reason` says which. |
| `network` | `ApiNetworkError` | `fetch` rejected. `aborted` is true if the caller's signal ended the call. |
| `redirect` | `ApiRedirectError` | A signed request was redirected. `followed` says whether the transport followed the redirect although the client asked it not to. |
| `signature` | `ApiSignatureError` | The request was not signed, so it was not sent. |
| `request` | `ApiRequestError` | The request could not be built, so it was not sent. |

A problem body is read member by member, as RFC 9457 section 3.1 says. A member of the wrong type is ignored: `type` becomes `about:blank`, and `title`, `detail`, `instance`, `pointer` and `code` become null. So a problem without a title, or with a `status` member that is a string, still has its `code`. The `status` member is never read, because the HTTP status is the status. Only a body that is not a JSON object is an `invalid_problem`.

An error may end up in a log, a crash report or an error tracker, so it shows only safe fields of itself: its class, `kind`, a fixed message, the HTTP status, `reason`, `code`, `aborted` and `followed`. That holds for `String(error)`, `JSON.stringify(error)` (through `toJSON`), `console.error` and Node's `util.inspect` (through the `Symbol.for("nodejs.util.inspect.custom")` method, which needs no Node import). A problem's `type`, `title`, `detail`, `instance`, `pointer` and `extensions`, and the `headers` of a problem or a response error, are accessors over data the error keeps out of sight: code reads them by name, ordinary inspection does not show them. No error has a `cause`. The platform's error from `fetch`, the signer or `JSON.parse` can quote a request body, a signature or a response body, so the client drops it and keeps only a fixed reason or `aborted`.

## Regenerate after the spec changes

```sh
pnpm --filter @whitespace/api-client generate
```

This writes `src/generated/openapi.ts` with `openapi-typescript` and `src/generated/operations.ts` with the table of signed operations and success bodies, which `scripts/operations.ts` reads from the spec. Commit both. A test renders them again in memory and fails if the committed files differ.

The generator stops with an error on anything in the spec that the client does not handle yet, such as a header parameter, a request body that is not JSON, a security scheme other than `whitespace_signature`, or a response key other than an exact 2xx, 4xx or 5xx status or the ranges `4XX` and `5XX`. A success range such as `2XX`, a `default` response and 1xx or 3xx statuses are refused, because the client and its result types know only the exact success statuses the spec lists. Teach `scripts/operations.ts` and `src/client.ts` about it first. `test/operations.test.ts` has a small spec for each refusal.

Biome ignores the generated files: they match the `**/generated` pattern in `biome.json`.

## Platform notes

- Signed calls need a transport that honours `redirect: "manual"`. The app must not rely on the hub never redirecting. In the installed Expo 58 and React Native 0.88 there are two transports (the paths are under `apps/mobile`):
  - Expo's fetch honours it. Expo installs it as the global `fetch` unless `EXPO_PUBLIC_USE_RN_FETCH` is `1` or `true` (`node_modules/expo/src/winter/runtime.native.ts`). It passes `redirect` to the native side (`node_modules/expo/src/winter/fetch/fetch.ts`). On Android it turns off OkHttp's `followRedirects` and `followSslRedirects` for any mode other than `follow` (`node_modules/expo/android/src/main/java/expo/modules/fetch/NativeRequest.kt`). On iOS it hands `nil` to the redirect completion handler unless the mode is `follow`, so the 3xx response comes back (`node_modules/expo/ios/Expo/Fetch/NativeResponse.swift`).
  - React Native's legacy fetch does not. It is `whatwg-fetch` over `XMLHttpRequest` (`node_modules/react-native/Libraries/Network/fetch.js`), and `whatwg-fetch` does not read the `redirect` option at all. On iOS the networking layer passes the next request of a redirect on to the session (`node_modules/react-native/Libraries/Network/RCTHTTPRequestHandler.mm`). On Android the OkHttp client is built without `followRedirects(false)`, so it follows them (`node_modules/react-native/ReactAndroid/src/main/java/com/facebook/react/modules/network/OkHttpClientProvider.kt`). It does report the final URL as `response.url`, so the client detects a followed redirect after the fact, as described above.

  So the app must keep Expo's fetch as the global `fetch`, and must not set `EXPO_PUBLIC_USE_RN_FETCH`, or pass a `fetch` that honours `redirect: "manual"` in the configuration.
- The client sets no `cache` option. React Native's `fetch` adds a `_=<time>` query parameter for `no-store` and `no-cache`, which would change a signed query after signing.
