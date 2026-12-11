# @whitespace/api-client

The typed client the app uses to talk to the hub. Its types come from the OpenAPI spec in `api/openapi.json`, which the Rust side generates from its code.

The client uses only web platform APIs (`fetch`, `URL`, `URLSearchParams`, `TextEncoder`, `Headers`), so it runs in React Native, in a browser and in Node 24. It has no runtime dependencies. It logs nothing, stores nothing and sends nothing but the requests it is asked for. Between calls it holds only its configuration.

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
- A signed request does not follow redirects. `fetch` keeps custom headers when it follows a redirect, also to another origin, so the signature could reach a server it was not meant for. A redirect comes back as `kind: "redirect"`.

## Errors

`error.kind` says what failed:

| Kind | Class | Meaning |
|---|---|---|
| `problem` | `ApiProblem` | The hub answered with `application/problem+json`. It has `status`, `type`, `title`, `detail`, `instance` and `code`, and `extensions` for members the spec does not declare. `status` is the HTTP status. |
| `response` | `ApiResponseError` | The hub answered with something the spec does not allow: an error without a problem body, a body that is not JSON, a success status the spec does not list. `reason` says which. |
| `network` | `ApiNetworkError` | `fetch` rejected. `aborted` is true if the caller's signal ended the call. |
| `redirect` | `ApiRedirectError` | A signed request was redirected. |
| `signature` | `ApiSignatureError` | The request was not signed, so it was not sent. |
| `request` | `ApiRequestError` | The request could not be built, so it was not sent. |

Messages are fixed text. They never hold a request body, a signature or a header value. The underlying error, if any, is the `cause`.

## Regenerate after the spec changes

```sh
pnpm --filter @whitespace/api-client generate
```

This writes `src/generated/openapi.ts` with `openapi-typescript` and `src/generated/operations.ts` with the table of signed operations and success bodies. Commit both. A test renders them again in memory and fails if the committed files differ.

The generator stops with an error on anything in the spec that the client does not handle yet, such as a header parameter, a request body that is not JSON or a security scheme other than `whitespace_signature`. Teach `scripts/render.ts` and `src/client.ts` about it first.

Biome ignores the generated files: they match the `**/generated` pattern in `biome.json`.

## Platform notes

- React Native's `fetch` ignores the `redirect` option, and the native networking layer follows redirects. So in the app, the hub must not redirect signed requests, or the app must use a `fetch` that honours `redirect: "manual"`. Pass one as `fetch` in the configuration.
- The client sets no `cache` option. React Native's `fetch` adds a `_=<time>` query parameter for `no-store` and `no-cache`, which would change a signed query after signing.
