# Whitespace storage protocol, HTTP binding, version 1

Status: draft, 2026-12-12. The reference implementation of the bodies and headers is the `http` module of `crates/ws-protocol`.

This document defines how the structures of the storage protocol travel over HTTP: the API of a storage provider, and the part of the hub's API that providers call. It is written so that anyone can build a provider, a client of one, or the provider-facing side of a hub from this text and the storage protocol alone, under any licence, without our code.

The storage protocol, `docs/protocol/storage.md`, defines what is signed and what each party does with it, including the delist page that the hub signs for each provider (storage section 16). This document refers to its sections as "storage section N", and to the identity protocol, `docs/protocol/identity.md`, as "identity section N". It adds no signed structure and changes the meaning of none.

What this document does not cover: the hub's API for the app. Asking for a grant, reporting a finished upload, sending a manifest and fetching posts are requests to the hub, signed by the device key under identity section 10, and belong to the hub's own API documents. Section 7.2 states what that API must carry so that viewers learn of delistings.

## Contents

1. Conventions
2. Overview
3. Discovery and versioning
4. Threats
5. Upload
6. Leases
7. Delisting
8. Download
9. Errors
10. Abuse limits
11. What a provider operator sees
12. Test vectors
13. The reference provider
14. Open questions

## 1. Conventions

The key words MUST, MUST NOT, SHOULD, SHOULD NOT and MAY have the meanings of storage section 1, and so do the other conventions there.

Also:

- HTTP means HTTP/1.1 or a later version, with the semantics of RFC 9110. A provider SHOULD support HTTP/2.
- Base64url means the URL-safe alphabet of RFC 4648 section 5, without padding, decoded strictly as identity section 10.5 says: no padding, no whitespace, no length that leaves one character over, and zero bits where the last character carries no data.
- A content id in a path or a body is in the text form of storage section 5.1: 66 lowercase hex digits. A provider id in a path is 64 lowercase hex digits.
- `{base}` is a provider's base URL (section 3.1) and `{hub}` is the hub's API base URL.

Bodies. The answer of the delist endpoint is a delist page envelope of storage section 16.2, exactly as the hub signed it. Every other request and answer body this document defines, except problem details, uses the fixed binary layout of storage section 6.1: big-endian integers in a fixed order, explicit counts and lengths, an extension list of storage section 6.6 at the end, and no trailing bytes. Each body starts with its own version byte, and running out of bytes inside a field is `malformed`. A parser checks the fields in the order of the tables, and the first check that fails decides the error code. Each value has exactly one encoding.

Media types. Each body has a media type, which a sender puts in `Content-Type`:

| Body | Media type |
|---|---|
| object bytes of an upload | `application/octet-stream` |
| lease batch | `application/vnd.whitespace.lease-batch` |
| lease batch answer | `application/vnd.whitespace.lease-batch-answer` |
| provider description | `application/vnd.whitespace.provider-description` |
| delist page envelope | `application/vnd.whitespace.delist-page` |
| problem details | `application/problem+json` |

`Content-Type` is never signed. A receiver reads a body as the one type the endpoint and the status give, and MUST NOT read the same bytes differently because of `Content-Type`. A provider MAY refuse a request whose `Content-Type` names another type, with `unsupported_media_type`.

### 1.1 Decision: binary bodies

The bodies use the layout of the signed structures, not JSON.

- A lease batch carries envelopes of up to 528 KiB. In JSON each would travel as text, a third larger in base64, and pass through a second parser before the envelope parser sees it.
- The parsers, limits and test rules of storage section 6 already exist in every implementation of the storage protocol. A provider needs no JSON parser for its success paths.
- A fixed layout lets a parser check each limit as soon as it reads the count it limits (storage section 14).

Problem details stay JSON, because RFC 9457 defines them so and the hub's API uses them for every error. An error body carries no protocol meaning beyond its status and its `code`.

## 2. Overview

The steps of storage section 2, as requests:

| Step | Request | From, to | Authenticated by |
|---|---|---|---|
| learn a provider's versions and limits | `GET {base}/provider` | anyone, provider | nothing |
| ask for a grant | the hub's API | app, hub | a signed request (identity section 10) |
| upload | `POST {base}/v1/uploads` | app, provider | the grant in the `Whitespace-Grant` header |
| report the upload and send the manifest | the hub's API | app, hub | a signed request |
| fetch, check and scan | `GET {base}/v1/objects/{content id}` | hub, provider | nothing; the content id checks the bytes |
| deliver leases, get acknowledgements | `POST {base}/v1/leases` | hub, provider | each lease's signature |
| fetch an object to display | `GET {base}/v1/objects/{content id}` | viewer, provider | nothing; the content id checks the bytes |
| learn delistings | `GET {hub}/storage/v1/providers/{provider id}/delistings` | provider, hub | the hub grant key's signature on each page (storage section 16) |

No request to a provider uses the signed requests of identity section 10. Section 5.7 says why. Every security property of a provider request comes from a signed structure in it, or from the content id that names the bytes.

## 3. Discovery and versioning

### 3.1 Base URL

A provider is reached at a base URL. The syntax of a base URL is the address syntax of section 9.3 of `docs/protocol/directory.md`, which defines it byte for byte: `https` or `http`, a lower case DNS name, an IPv4 address or a bracketed IPv6 address, an optional port and an optional path, and no user information, query, fragment, backslash or `/` at the end. Examples: `https://media.example.org` and `https://example.org/whitespace`. Every path in this document is appended to it. A client refuses a base URL outside that syntax.

A client learns a provider's base URL from the key directory, which maps a provider id to its current addresses (storage section 12) in a provider entry signed by the hub directory key (section 9 of `docs/protocol/directory.md`). The hub's operator configures the base URLs of each provider the hub works with, and the hub signs them into that entry. A provider SHOULD keep its base URL stable. A client MAY use `http` only for a provider on a loopback address, during development.

Authenticated TLS encrypts request and response contents in transit and can still expose traffic metadata to a passive observer. The storage protocol and this binding require no security property from TLS. A provider SHOULD serve only over HTTPS.

### 3.2 Provider description

`GET {base}/provider` returns the provider description, with status 200 and media type `application/vnd.whitespace.provider-description`. It is the one path outside the version prefix. Its bytes:

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1, the version of this layout |
| provider | `bytes[32]` | the provider id the provider claims |
| version count | `u8` | 1 to 8 |
| versions | `u8` each | the protocol versions the provider speaks, strictly ascending, not 0 |
| max object size | `u64` | the largest object it accepts an upload of, 1 to 4 GiB |
| max lease batch | `u16` | the most leases it takes in one batch, 1 to 16 |
| extensions | extension list | storage section 6.6 |

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. Version count 0: `malformed`.
3. Version count above 8: `over_limit`.
4. For each version: 0, or not above the version before it: `malformed`.
5. Max object size 0: `malformed`. Above 4 GiB: `over_limit`.
6. Max lease batch 0: `malformed`. Above 16: `over_limit`.
7. The extension list, then no trailing bytes.

A protocol version this document does not know is not an error: a client picks the highest version that it and the provider both speak.

The description is not signed. The provider identity key signs connection statements (storage section 6.7), not descriptions. So a client uses the description only to choose a version and to stay within the limits, and never to decide whom it talks to. A client that finds a provider id other than the one it expected MUST NOT use the provider at that base URL, and SHOULD report the mismatch: it is a wrong address or a wrong configuration. It proves nothing in the other direction, since anyone can copy a provider id. What protects a client is that grants and leases name the provider id, and that every object is checked against its content id.

A provider SHOULD send `Cache-Control: max-age=300` with the description. A client SHOULD fetch it again at least once a day, and after any `unknown_protocol_version` or `too_large` from that provider.

### 3.3 Versions

Every other path starts with `/v` and the protocol version in decimal: `/v1/` for version 1 of the storage protocol, whose envelope version is 1 (storage section 15). Body layouts carry their own version bytes, which change on their own.

A provider that receives a request for a version it does not speak answers 404 with `unknown_protocol_version`, whatever the rest of the path. A client that gets it fetches the description, picks the highest version both speak, and tries that one. If they share none, the client treats the provider as unavailable and tries the next location.

Versions do not negotiate inside a request: there is no header that asks for another version. A forged description can make a client use a lower version that both speak. Version 1 is the only version, so this has no effect today. A later version that fixes a security flaw of an older one MUST say whether clients may still fall back to it.

### 3.4 Browsers

The app also runs in a browser, which uploads to providers and downloads from them across origins. So every provider MUST support cross-origin requests as follows.

Preflights. A provider MUST answer a CORS preflight, an `OPTIONS` request with `Access-Control-Request-Method`. An upload preflight is one for `POST /v1/uploads`, or for `HEAD` or `DELETE` of it at a provider that takes uploads in parts. An object preflight is one for `GET` or `HEAD` of `/v1/objects/{content id}`. A browser sends an object preflight for a range that is not a single `bytes=first-` or `bytes=first-last` range, such as a suffix range.

Browser clients MUST use Fetch credentials mode `omit` for provider requests. For an upload preflight, return `Access-Control-Allow-Headers: Whitespace-Grant, Content-Type`, and `Whitespace-Upload-Offset` too if the provider takes uploads in parts (section 5.8). For an object preflight requesting `Range`, return `Access-Control-Allow-Headers: Range` for any syntactically valid content id, regardless of whether it is served. Both preflights return 204 without checking credentials or a grant.

Each preflight answer also carries `Access-Control-Allow-Origin: *` and `Access-Control-Allow-Methods` naming the methods of the path. It MAY carry `Access-Control-Max-Age: 600`. That does not conflict with the `Cache-Control: no-store` of the object endpoint (section 8.5): a browser keeps preflight results in its CORS preflight cache, which is separate from the HTTP cache, and `Cache-Control` governs only the HTTP cache.

Answers. A provider MUST send `Access-Control-Allow-Origin: *` on every answer of the upload, object and description endpoints, error answers included, so that the app can read the status and the problem body. This holds for every request the server dispatches to one of these endpoints. An answer to malformed HTTP that the server rejects before dispatch need not carry these headers (section 9); a browser does not send such requests, and sees a network error if it gets such an answer. On every answer of the object endpoint it also sends `Access-Control-Expose-Headers: Content-Range, Accept-Ranges, ETag, Retry-After`, and on every answer of the upload endpoint `Access-Control-Expose-Headers: Retry-After`, with `Whitespace-Upload-Offset` if it takes uploads in parts. `Content-Length` and `Content-Type` are readable without it.

Uploads from a browser. A browser client sends the object as a body of fixed size, such as a `Blob`, and lets the user agent write the framing headers: the user agent sets `Content-Length` from the body, and a browser cannot send `Expect`. So a provider MUST NOT require `Expect: 100-continue` of any client, and a browser client does not set `Content-Length` itself: the header the user agent writes meets section 5.2.

Decision: `Access-Control-Allow-Origin: *`, the same for every origin. It is safe here:

- No request to a provider carries credentials, and none may (section 8.1). A browser sends no cookies and no HTTP authentication with a request that `*` allows.
- Objects are public, content-addressed bytes. Any page could fetch them from a server of its own.
- The grant is the only authority for an upload, and a page can use it only if it already holds the grant. A hostile page that holds one can upload only the exact bytes the grant names, to the provider it names, which any client with the grant can do.

So no origin gains anything another origin lacks, and naming origins would protect nothing. Echoing the request's `Origin` instead would need `Vary: Origin` on every answer, and add a list of web origins that every self-hosted provider would have to keep up to date.

## 4. Threats

Storage section 4 states what each attacker can do against the formats. This section states what HTTP adds.

### 4.1 Requests and what a network attacker can do

The attacker can read, change, replay, delay and drop every message between any two parties.

| Request | Authenticated by | What a network attacker can do |
|---|---|---|
| provider description | nothing | Forge the limits, so that the hub issues grants that the provider refuses with `too_large`, or a client gives up on the provider. Forge the version list, see section 3.3. It cannot make a client trust the provider for anything, because nothing in the protocol rests on the description. |
| upload | the grant | Read the grant and the object bytes, which belong to a post that is not published yet; media is public once published, and storage section 4 does not protect the confidentiality of media. A reader of the grant, here or from a log, learns the account, the device key id, the content id, the size and the media type, and can probe and fetch the object by its content id during the upload hold, before the post is published. It cannot upload other bytes with the grant. Replay the upload: the provider refuses the copy with `grant_in_use`, or accepts it in place of a failed original, which stores the same bytes. A slow upload can reserve a stolen grant first and cause the app to get `grant_in_use`. If the object remains unavailable, the app requests a new grant under section 5.5. End an upload in parts, or add wrong bytes to it (section 5.8). Change the bytes: the provider refuses them with `hash_mismatch`. Change the answer: a forged failure makes the app retry and find the object present (section 5.5); a forged success is caught when the hub fetches the object (storage section 8). |
| lease batch | each lease | Replay a batch: the provider refuses leases past their delivery window and repeats the others without effect (storage section 10.4). Drop or delay it: the hub sends it again, and objects fail toward deletion. Forge an acknowledgement in the answer: storage section 10.5 covers it. Change, swap or replace refusals, also with an older answer of the same length: refusals are not signed, so the hub treats them as hints and sends the leases again (section 6.4). |
| download | nothing | See which content ids each address fetches. Change the bytes or any header: the viewer detects it by storage section 5.3 and tries another location. Forge a 404: the viewer tries another location. |
| delist page | the hub grant key | Withhold or delay pages, or replay an earlier page for the same provider and cursor, which delays delistings and does nothing else (section 7.3). Forge an error answer: the provider treats it as a failed poll and retries the same cursor (section 7.1). It cannot add, remove or skip an entry, move the provider's cursor back, or pass off a page for another provider or another cursor. |

### 4.2 Hostile clients

Anyone can send any request to a provider. A provider is protected as follows:

- An upload without a valid grant for this provider is refused before the first byte of the body is read (section 5.3). So no one stores bytes the hub did not approve.
- A lease batch costs at most 16 signature verifications and 8.7 MB of body, both checked before the work they bound. Section 10 lets a provider limit how often each address sends one.
- A download serves only bytes that a grant brought in and that are live.

### 4.3 What this binding does not protect

- Timely delisting, against an attacker that blocks or delays a provider's requests to the hub. See section 7.3.
- The authenticity of the provider description. See section 3.2.
- Viewer privacy from the provider and the network. See section 11.
- The confidentiality of unpublished media. An observer who can read the application messages can learn content ids from grant requests and uploads and the signed manifest envelope from registration. A provider serves any available object to a requester who knows its content id. The gate controls what the hub serves. Confidentiality of unpublished media is outside this version's application-layer guarantees. Application-layer confidentiality for unpublished media is future work (storage section 4).
- The secrecy of delisted content ids, including ids that were granted but never published. See section 7.4.

## 5. Upload

### 5.1 Decision: one request, or parts

An upload is one HTTP request that carries the whole object. Every provider takes that, and a failed one starts again from the first byte. A provider MAY also take an object in parts, and keep what arrived while it waits for the next one (section 5.8).

Why both:

- Most objects are small. Photos are a few MiB, and a second try costs little. One request is the least a provider has to do.
- A video of up to 4 GiB over an unstable link may never arrive in one request. With parts, a broken connection costs seconds.
- Parts need no new right and no change to a grant. The grant is the proof that a part belongs to the upload, as it is for a whole object.

Either way an upload must complete before its grant's validity ends, at most 3900 seconds after it was issued (storage section 10.3). At 8 Mbit/s that is about 3.6 GiB, at 1 Mbit/s about 465 MiB. Section 14 lists this as an open question.

Rejected alternatives:

- The resumable uploads draft of the IETF HTTP working group, and tus. Both give each upload an address of its own, which is a second right to it beside the grant.
- A chunked upload of separate objects, with a list object that names them. It changes what a content id names for originals, which every manifest relies on.

### 5.2 The request

```
POST {base}/v1/uploads
Whitespace-Grant: <the grant envelope in base64url>
Content-Length: <the object's size>
Content-Type: application/octet-stream
Expect: 100-continue (not from a browser)

<the object's bytes>
```

The grant travels in the `Whitespace-Grant` header: the base64url encoding, without padding, of the grant envelope exactly as the hub signed it. The value is at most 7680 characters, so it carries an envelope of at most 5760 bytes. A grant without extensions is 3509 bytes, 4679 characters. Storage section 10.1 limits a grant's extension list to 2252 bytes, so every valid grant fits the header.

Decision: 7680 characters. A grant envelope is 42 bytes of header, 156 bytes of fixed payload, a 3310-byte signature and its extension list. The signature has that size for every grant: the hub grant key signs with ML-DSA-65, the only parameter set storage sections 6.3 and 15 allow it. With the extension list at its limit, 42 + 156 + 3310 + 2252 = 5760 bytes, which base64url encodes in 7680 characters. The 2252 bytes are enough for two extensions with values of the largest size, 1024 bytes (2057 bytes of list). The field line of the largest value is 7700 bytes: 16 for the name, 2 for the separator, 7680 for the value and 2 for the line end. That is below 8000 bytes, so it fits the default limit of common servers for one header line, 8 KiB, with room to spare. The full extension list of storage section 6.6, 8225 bytes, would need a value of 15644 characters, which those defaults refuse. That is why storage section 10.1 gives grants a smaller limit.

So an operator of a `ws-node` behind a reverse proxy needs to configure nothing with the defaults of common proxies, such as a buffer of 8 KiB per header line. An operator who lowered such a limit MUST keep it at 7700 bytes for one header line or more, and keep room in the whole header block for this field and the other headers of the request.

The body is the object's bytes and nothing else. `Content-Length` MUST be present and equal the grant's size. A request without it, such as an HTTP/1.1 request with chunked transfer coding, is refused with `length_required`. A client other than a browser SHOULD send `Expect: 100-continue`, so that a refusal before the first byte costs no upload traffic. A browser cannot send it, and section 3.4 says how a browser uploads.

Clients MUST NOT follow upload redirects: a redirect would hand the grant and the unpublished bytes to another origin. Clients, providers and intermediaries they operate MUST redact `Whitespace-Grant` from logs, traces and diagnostics. A grant read from a log lets its reader hold the grant's reservation, and tells it the content id of an object that is not published yet (section 4.1).

### 5.3 What the provider does

A provider MUST, in this order:

1. Refuse a request without a `Whitespace-Grant` header with `missing_grant`, and one with more than one with `malformed`.
2. Decode the header: a value above 7680 characters gives `over_limit`, an empty value or one that is not strict base64url gives `malformed`.
3. Refuse a request without `Content-Length` with `length_required`, and one whose `Content-Length` is above the max object size of its description with `too_large`.
4. Take steps 1 to 4 of storage section 10.3 before the first byte: verify the grant, check that `Content-Length` equals the grant's size (`size_mismatch` otherwise), check the delist list, and reserve the grant id. Then create the staged storage generation.
5. Only then read the body: send `100 Continue` if the client asked for it, and stage the bytes as they arrive (storage section 10.3).
6. When the body has ended, verify the bytes and take steps 1 to 3 after the bytes verify (storage section 10.3).
7. Answer `204 No Content`.

A provider MAY apply the limits of section 10 before step 4, and SHOULD apply them before step 5. A refusal before step 4 leaves the grant as it was.

A provider that refuses after step 4 and before the body has ended releases the reservation as storage section 10.3 says for a failed upload, so that the grant can be used again. A provider that answers before reading the whole body closes the connection afterwards, or reads and discards the rest of the body, as HTTP requires.

The answer does not say whether this upload's bytes became the stored copy or the provider held the object already. Both are success (storage section 10.3, step 2).

### 5.4 Answers

| Outcome of storage section 10.3 | Status | Code |
|---|---|---|
| the upload completed | 204 | none |
| the grant envelope or payload breaks the format | 400 | `malformed`, `over_limit`, `unknown_version`, `unknown_critical_extension`, `unsupported_algorithm`, `unknown_media_type` or `wrong_structure_type` |
| the grant is not for this provider, not signed by an eligible hub grant key, not valid yet or expired | 403 | `wrong_provider`, `wrong_signer`, `bad_signature`, `not_yet_valid` or `expired` |
| `Content-Length` differs from the grant's size, or the bytes have another size | 422 | `size_mismatch` |
| the bytes have another hash | 422 | `hash_mismatch` |
| the content id is delisted, before the first byte or at step 2 | 403 | `delisted` |
| a record exists for the grant id, or a later request took an upload in parts | 409 | `grant_in_use` |
| a part starts at another offset than the one reached (section 5.8) | 409 | `offset_mismatch` |
| the upload is over a limit of the provider at the reservation, or attaching the bytes at step 2 would give an account a charge over its byte limit (section 10) | 429 | `rate_limited`, with `Retry-After` |
| the reservation was removed while the upload ran | 409 | `reservation_lost` |
| the completion deadline passed at step 1 or step 2 | 403 | `expired` |
| the provider's storage failed | 500 | `provider_failure` |
| the provider is not ready, such as before its restart recovery | 503 | `unavailable` |

### 5.5 Dropped connections and retries

If the connection ends before the body has ended, the transfer ended early (storage section 10.3): the provider discards the staged bytes and releases the reservation. It sends no answer, since there is no one to receive it. The grant is usable again once the release has run. An upload in parts waits instead (section 5.8).

If the connection ends after the body has ended and before the answer arrived, the client cannot tell what happened. The provider finishes the steps it started, and the upload may have completed. So a client that got no answer:

1. Sends the same upload again with the same grant, while the grant is valid.
2. On `204`, is done.
3. On `grant_in_use`, sends `HEAD {base}/v1/objects/{content id}` (section 8). On `200`, the provider holds the object and the client treats the upload as done. A `404` means the provider does not currently serve the object. The earlier upload may still be running, its reservation may already have been released, or its grant may be closed. For example, a refusal for a limit at step 2 completes the grant record without attaching the object (section 10). On `404`, count one round for this grant. If this is the third such round or the grant has expired, ask the hub for a new grant. Otherwise wait a few seconds and go back to step 1.
4. On any other refusal of section 5.4 that sending again cannot fix, asks the hub for a new grant.

The client counts only rounds of `grant_in_use` followed by `404`, which it observes itself, for each grant on its own. The client switches grants after the third such round or when the grant expires, whichever comes first. The waits after the first two rounds give a running or releasing upload time to finish. A new grant costs one round trip to the hub. An upload under it passes the same checks as any other upload, the limits of the reservation included.

Treating a `200` to `HEAD` as success is safe: the hub fetches and checks the object itself before anything is published (storage section 8). The object may have come from another upload of the same bytes, which serves just as well.

A thief with a copy of the grant can reserve it first and send bytes slowly, causing the app's upload attempts under that grant to get `grant_in_use`. If the object remains unavailable, the app asks the hub for a new grant under the rule above. The new grant names a new grant id. That costs one round trip to the hub.

### 5.6 Size limits and timeouts

| Item | Limit |
|---|---|
| `Whitespace-Grant` value | 7680 characters |
| grant envelope in the header | 5760 bytes |
| upload body | the grant's size, at most the max object size of the description, at most 4 GiB |

Timeouts:

- A provider SHOULD allow at least 60 seconds without a received byte before it gives up on an upload, and MAY then answer `request_timeout` if the connection is still open. It treats this as a transfer that ended early.
- A provider SHOULD stop receiving once its provider clock has reached the completion deadline, the grant's expires at plus 300 seconds: step 1 after the bytes verify would fail with `expired` anyway.
- A provider SHOULD allow at least 30 seconds to receive the request headers.
- The hub picks each grant's lifetime, up to 3600 seconds, to fit the object's size (storage section 10.3). It SHOULD allow for a slow link of about 1 Mbit/s.

### 5.7 Decision: no signed request for uploads

An upload is authenticated by its grant alone. It does not carry a signed request of identity section 10.

Why:

- The grant binds the exact bytes, the size and the provider. A signed request would let only the device that asked for the grant use it. A thief who copies the grant can only upload the bytes the creator meant to upload, to the provider the hub chose, which harms no one but costs the app a new grant at worst (section 5.5).
- A provider would need the identity chain of every device that uploads to it: the account's root key, its certificates and its revocations, from the key directory, fresh within its bound of a day (directory section 10). A self-hosted provider would depend on the directory for every upload.
- It would add a 4511-character header to every upload, and a replay record per request on the provider.

The grant's account and device key fields still let a provider account for storage and audit uploads (storage section 10.3).

Rejected alternative: require a signed request whose audience is the provider id (identity section 10.2). It is possible: the audience rule already allows it. It protects nothing the grant does not, at the cost above.

### 5.8 Uploads in parts

A provider MAY implement this section. One that does names `Whitespace-Upload-Offset` in the `Access-Control-Allow-Headers` of its upload preflight (section 3.4). A client sends parts only to a provider that it knows to take them: another one refuses the first part with `size_mismatch`, or stores the object if that part is all of it.

Every request goes to `{base}/v1/uploads` with the same `Whitespace-Grant` value. `Whitespace-Upload-Offset` is a count of bytes in decimal digits: in a request the place of its first byte in the object, in an answer the bytes that the provider has.

| Request | What it does | Answer |
|---|---|---|
| `POST` with the offset, `Content-Length` and the bytes from there | begins the upload at offset 0, or goes on with it | `202` with the new offset, or `204` once the object is stored |
| `HEAD` | asks how far the upload is | `204` with the offset, 0 if there is none |
| `DELETE` | gives the upload up | `204`, also if there is none |

What the provider does:

1. A part passes steps 1 to 3 of section 5.3. The first one also passes step 4, without the check of its length, and reserves the grant's whole size. The part with the last byte ends the upload, with steps 6 and 7.
2. **One request at a time.** A `POST` with an offset, a `HEAD` or a `DELETE` takes the upload from the request before it, also if that one still sends. The provider ends the write that request is in, writes none of its later bytes, and only then acts on the new request. The older request gets `409 grant_in_use`. If the write does not end in time, the new one gets `503 unavailable`.
3. **Bytes count, not requests.** What arrived of a part that broke off stays. A part at another offset than the one reached gets `409 offset_mismatch`, and one that is empty or longer than what is missing gets `422 size_mismatch`. The provider writes nothing of either.
4. **An answer with an offset** says that the upload is still there, whatever its status, and where to go on. `offset_mismatch` with 0 says that there is none. The offset changes with each part, so every answer of the upload endpoint carries `Cache-Control: no-store`.
5. **Waiting.** Between two requests the upload keeps its reservation and its staged bytes, and counts against the account. A provider SHOULD wait 10 minutes after the last byte that arrived. A request that brings none, such as a `HEAD`, does not begin that time anew. No upload waits past the completion deadline: from then on a part gets `403 expired` without an offset, and `HEAD` gives 0. A provider MAY limit how many uploads wait, and lets go of the longest waiting one first, but SHOULD NOT let go of one for another within 15 seconds: it is only between two parts. It then discards the upload as one that ended early (storage section 10.3), as it does after `DELETE`, after a failure of its storage, and for an upload without a byte.
6. A `POST` without the offset is a whole upload. While an upload in parts under its grant exists, it gets `409 grant_in_use`.

A lost last answer. The provider has the object, and the grant has a completed record. If the client sends its last part again, no new upload begins: it gets `offset_mismatch` with 0, or `grant_in_use` if that part began at offset 0. `HEAD` gives 0. So a client that sent the last byte and finds nothing asks for the object itself, as in step 3 of section 5.5, before it begins again.

The bytes are the client's claim until the end: a thief with the grant can end an upload, or add wrong bytes to it. The hash over the whole object finds them (`hash_mismatch`), and the app begins again. Nobody can read an unfinished upload.

Decision: the provider need not keep an unfinished upload over a restart. Rejected: a promise to, which needs staged bytes that open again and a second read of them for the hash.

## 6. Leases

### 6.1 The request

The hub delivers leases to a provider in batches:

```
POST {base}/v1/leases
Content-Type: application/vnd.whitespace.lease-batch

<lease batch>
```

The lease batch:

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| lease count | `u16` | 1 to 16 |
| leases | see below | `lease count` entries |
| extensions | extension list | storage section 6.6 |

Each entry:

| Field | Type | Rule |
|---|---|---|
| length | `u32` | 1 to 540672 |
| envelope | `bytes[length]` | a lease envelope, exactly as the hub signed it |

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. Lease count 0: `malformed`.
3. Lease count above 16: `over_limit`.
4. For each entry: length 0 gives `malformed`, length above 540672 gives `over_limit`, both before the envelope is read.
5. The extension list, then no trailing bytes.

The batch only frames the envelopes. Parsing it does not parse them: the provider verifies each lease on its own, so that one bad lease does not hold up the others. The same envelope may appear more than once, and a provider handles each copy as a separate lease.

A batch is at most 8659044 bytes: the version, the count, 16 entries of 4 + 540672 bytes and the largest extension list. Before parsing, a provider MUST reject a body exceeding 8659044 bytes with `413 too_large` and MUST enforce that cap while reading. Within that cap, a framing error uses its parser code. After successful parsing, a count above the provider's advertised maximum gives `413 too_large`. Within the body cap, a count of 17 yields `400 over_limit` for a supported batch version, regardless of the advertised maximum. So every body has exactly one outcome.

### 6.2 What the provider does

A provider MUST:

1. Parse the batch. If it fails, answer the whole request with the problem of section 9 for its code.
2. For each lease, in the batch's order, accept the lease as storage section 10.4 says: verify it, apply it in one atomic step, and decide each object's state. Each lease is accepted only after the one before it has been handled.
3. Answer 200 with a lease batch answer, after the step that applied each accepted lease is durable.

A provider that is not ready, such as before its restart recovery, answers the whole request with `unavailable` and accepts none of the leases.

### 6.3 The answer

The lease batch answer, media type `application/vnd.whitespace.lease-batch-answer`:

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| result count | `u16` | 1 to 16, the lease count of the batch |
| results | see below | one per lease, in the batch's order |
| extensions | extension list | storage section 6.6 |

Each result starts with a tag:

| Tag | Then | Meaning |
|---|---|---|
| 1 | length `u16`, 1 to 10309, then the lease acknowledgement of storage section 10.5 in `length` bytes | the provider accepted the lease |
| 2 | length `u8`, 1 to 32, then a problem code of section 9 in ASCII | the provider refused the lease |

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. Result count 0: `malformed`.
3. Result count above 16: `over_limit`.
4. For each result: a tag other than 1 or 2 gives `malformed`.
5. For an acknowledgement: length 0 gives `malformed`, length above 10309 gives `over_limit`, then the acknowledgement is parsed by storage section 10.5 from exactly `length` bytes, with its own error codes.
6. For a refusal: length above 32 gives `over_limit`, before the code is read. Then the code must be a lowercase ASCII letter followed by lowercase letters, digits and `_`, otherwise `malformed`. This covers a length of 0.
7. The extension list, then no trailing bytes.

10309 bytes is the largest acknowledgement: version, lease id, count, 2048 states and the largest extension list.

Checks after parsing. The hub holds the batch it sent:

1. The result count differs from the batch's lease count: `lease_mismatch`.
2. An acknowledgement's lease id is not the content id of the envelope at its position: `lease_mismatch`.

Then the hub checks each acknowledgement against its lease by storage section 10.5. An answer that fails to parse or fails these checks counts as no answer to any lease of the batch.

A refusal code is one of section 9, for the check of storage sections 6.2 and 10.4 that failed: for example `expired` for a lease past its delivery window, `wrong_provider`, `wrong_signer` or `bad_signature`; `storage_full` for a lease over the account's byte limit (section 10); and `account_not_served` for a lease of an account the provider does not store for (section 10) or ended (section 13). A failure of the provider's own storage gives `provider_failure`. A receiver keeps a code it does not know and treats it like `provider_failure`.

The answer is not signed, like the acknowledgement it carries (storage section 10.5).

### 6.4 What the hub does

- It sends each lease in a batch of at most the provider's max lease batch, and at most 16.
- It treats every lease of a batch as unanswered when the request fails, times out, gets any status but 200, or gets an answer that fails section 6.3.
- The hub MUST treat unsigned refusal codes as diagnostic hints, and MUST NOT stop listing a provider solely because of an unsigned refusal.
- The hub MUST retry unanswered or refused leases with bounded backoff while their delivery windows last. It MAY use `Retry-After` to increase the delay up to its configured backoff ceiling, and MUST disregard a value that would prevent a retry before the delivery window ends. It sends the same envelopes again, with an increasing delay, such as from one second up to five minutes. A `Retry-After` applies to the leases its answer refused, whether a refusal of the whole batch or a 200 answer that refuses single leases. It is not signed, so a network attacker can set any value, and the bounds above keep such a value from stopping delivery.
- A lease whose window has passed gets a new lease, signed anew (storage section 10.4). A refusal that points at a cause the hub can check itself, such as `expired` for a lease whose window has passed or `wrong_signer` after a key rotation, MAY make it sign a new lease at once.
- A provider that keeps refusing is a reason to check the provider by means the hub can verify, such as fetching its objects (storage section 8), and to alert the hub's operator. The refusal alone is not evidence: a network attacker can forge it, swap it with another refusal of the same answer, or replay an older answer of the same length.
- It MAY send several batches to one provider at the same time.
- It SHOULD wait at least 60 seconds for an answer.

Sending a lease again is safe. Accepting a lease twice raises no retain until further than accepting it once (storage section 10.4). So the batch needs no idempotency key: the lease envelope is its own key. Each answer reports the states the provider decided when it handled that copy, and each valid acknowledgement of present counts for the publish gate (storage section 8).

### 6.5 Decision: batches with a result per lease

Rejected alternatives:

- One lease per request. A post with photos on several providers, and a story renewal across many objects, need many leases. A request per lease costs a connection round trip each and makes the provider's rate limits harder to set.
- A batch that fails as a whole when one lease fails. One expired or misdirected lease would hold up the publication of unrelated posts.
- An answer that names each lease by its lease id instead of its position. A refusal of a lease whose bytes do not parse has no reliable lease id. The position is always known, and each acknowledgement still names its lease, which the hub checks.

## 7. Delisting

### 7.1 How a provider learns delistings

The hub keeps a delist list for each provider and signs each page of it with the hub grant key. Storage section 16 defines the list, the page and how a provider verifies it. A provider fetches its list from the hub:

```
GET {hub}/storage/v1/providers/{provider id}/delistings?after={cursor}
```

`after` is a decimal number without leading zeros, 0 to the largest `u64`. Any other form is `malformed`. The hub answers 200 with a delist page envelope, media type `application/vnd.whitespace.delist-page`, exactly as it signed it. The page names the provider id of the path and the cursor of the request, and holds the first entries whose sequence numbers are above the cursor, at most 1024, in the order of their sequence numbers. Its next is the sequence number of the last entry on the page, or the cursor itself for an empty page. The hub makes entries visible in sequence order and never skips one (storage section 16.2).

For a known provider, the hub accepts cursor 0, including for an empty list, or a cursor equal to an existing entry's sequence number. It answers `404 not_found` for any other cursor. For a provider id it keeps no list for, it answers `404 not_found` whatever the cursor.

Every cursor a provider stores is 0 or an existing entry's sequence number: next is the sequence number of the last entry of a page, or the cursor itself for an empty page, and an entry, once in a list, stays. A saved cursor remains valid while the hub preserves the original list. After data loss, the hub MUST restore the original entries and their sequence numbers before resuming the feed for that provider. A sequence number MUST never be reused for a different entry.

Decision: 404 for a provider id the hub does not know, and for a cursor that is neither 0 nor an entry's sequence number. Signing an empty page for any provider id that anyone names would make the endpoint a service that signs statements with the hub grant key on request, and would let anyone make the hub spend a signature per request. Accepting every cursor up to the last sequence number would do the same within one list, since each such cursor gets a page with its own signature. With the rule above, the hub signs only for providers it works with and for cursor 0 and existing entry sequence numbers, so each provider has at most one distinct request per entry of its list, plus one for cursor 0, and the hub may answer repeats with the same signed page for 60 seconds. A request at cursor 0 reveals whether the hub keeps a list for that provider. For a provider with a list, a request at a positive cursor reveals whether that sequence number exists. Public posts do not necessarily reveal either fact. Provider ids themselves are public: every manifest names its locations, and the key directory lists providers. Rejected alternative: a signed empty page for every provider id, which hides that fact at the cost above.

A provider:

1. Starts with the cursor 0, or with the next it stored last.
2. Verifies the page by storage section 16.2 against its own provider id, the cursor it asked with and its provider clock. It applies nothing from a page that fails. It asks again at once, once, for a page refused as `expired`, and otherwise after a pause that grows on each failure.
3. For each content id of the page, records the delisting (storage section 16), in one atomic step per content id under its lock.
4. Stores next durably, only after every delisting of the page is durable.
5. Asks again at once while more is set, and otherwise after a pause.

A provider SHOULD ask at least every five minutes.

A provider MUST treat every non-200 response as a failed poll and retry the same cursor with backoff. It MAY use `Retry-After` to increase the delay, up to 300 seconds, and MUST disregard a larger value, so that a forged value cannot stop its polls (section 10). On `404 not_found` it SHOULD alert its operator. It MUST reset to cursor 0 only when its saved cursor is lost or an operator explicitly orders recovery. Recording a delisting twice changes nothing, so a reset is safe and costs only a longer fetch. A `404 not_found` for a saved cursor means that the hub lost entries or its record of this provider, or that the answer is forged. The answer is not signed, so the provider cannot tell which. A provider that reset on it would let a forged 404 send it back to cursor 0 again and again: it would never reach newer entries, while the early pages it fetched stayed fresh.

A provider that has verified no fresh page for 1800 seconds SHOULD alert its operator (storage section 16.3). A failed poll yields no fresh page, so this alert also covers a provider whose polls keep failing, whether from forged errors, a blocked network or an outage of the hub.

The hub MUST send `Cache-Control: no-store` on every answer of this endpoint. A cache on the way could otherwise serve an old page or an old 404 to a provider that asks on time, and the provider would learn delistings late.

Version 1 has no relisting. An entry, once in a list, stays. A provider records each delisting for good (storage section 16), so it never accepts those bytes again. Section 14 lists this as an open question.

The hub's own hosted provider learns of delistings from inside the hub, without this request.

### 7.2 How a viewer learns delistings

Storage section 16 requires the hub to tell viewers which objects are delisted wherever it serves a manifest or a derivation that lists them. The hub's API for the app is outside this document, but it MUST do so this way:

- Every answer that carries a manifest or a derivation also carries the content ids among its entries that the hub delisted, as of the moment it answers. A viewer MUST NOT display those objects, and deletes its cached copies (storage section 16).
- The hub MAY instead stop serving the post.

A viewer learns of a delisting only when it fetches the manifest or derivation from the hub again. So a viewer SHOULD fetch a post from the hub again before it displays cached objects of it that it last checked more than 24 hours ago.

A provider's answer tells a viewer nothing about delisting: a provider answers 404 for a delisted object as for an absent one (section 8.4), and a viewer trusts no provider answer anyway.

Rejected alternatives:

- A public list of every delisted content id that viewers fetch. It would hand anyone the address of every delisted object, harmful content included, for fetching from a provider that ignores delisting. The per-provider list of section 7.1 limits each list to content ids that its provider held or was meant to hold.
- A query by content id from the viewer. It tells the hub which objects each viewer holds.

The delisted content ids in the hub's answer are not signed, unlike the pages a provider gets. A network attacker that changes them can hide a delisting, which is the same as replaying an older answer (storage section 4, "Freshness"). Or it can invent one. An invented delisting makes that one viewer hide the object and delete its cached copy: the viewer shows the preview or nothing, as when the fetch of the object is blocked, and fetches the bytes again once it gets a true answer. Nothing changes at any provider or at the hub, and no other viewer is affected. So inventing a delisting here is no worse than blocking the fetch, which the attacker can do anyway. At a provider the same lie would delete the object for every viewer and for good, which is why provider pages are signed.

### 7.3 Decision: the pages are signed, and what remains

Each delist page is signed by the hub grant key, and names the provider and the cursor it answers (storage section 16.1 gives the reasons). An attacker between the hub and a provider who does not hold the hub grant key cannot:

- add a content id to a page, and so cannot make a provider delete an object;
- remove a content id from a page, or make a provider skip entries: the cursor moves only to a signed next, an empty page leaves it where it was, and the hub never skips an entry;
- pass off a page for another provider or for another cursor.

What remains:

- Withholding. The attacker can block the requests or the answers. The provider applies no new delisting meanwhile and keeps serving delisted objects. It notices: after 1800 seconds without a fresh page it SHOULD alert its operator (section 7.1).
- Delay by replay. The attacker can send an earlier page for the same provider and cursor while it is fresh. A replay can verify before the provider clock reaches `issued_at + 900`; a provider clock that lags the hub extends the elapsed replay window by the amount it lags. It lists the first entries of a fresh answer, or nothing, so the provider records true delistings and asks again. That delays and does nothing else, as blocking the request would.
- Forged errors. Error answers are not signed. The provider treats every one, `not_found` included, as a failed poll: it retries the same cursor with backoff and keeps its saved cursor (section 7.1). So a forged error delays, as blocking does, and the 1800-second alert covers it. A forged `not_found` also makes the provider alert its operator, if it follows the SHOULD of section 7.1.
- Reading. The pages are signed, not encrypted, and anyone can fetch them (section 7.4).

A provider SHOULD still fetch its list over HTTPS, which keeps the list from the network. No security property depends on it.

Rejected alternative: the hub pushes pages to providers. A signed page would be as safe pushed as pulled, but each provider would need an endpoint that anyone can call and that it must rate-limit, and the hub would need to know when each provider is reachable. With successful polls, the provider normally discovers new entries on its next poll. The hub does not need an inbound endpoint at each provider or a schedule of when each provider is reachable.

### 7.4 Who may read a provider's list

The request is not authenticated. Anyone who knows a provider id can read its list.

The feed exposes the content ids and delisting status of objects associated with the provider, including objects for which the hub issued a grant but never published a manifest. Anyone who learns an id can try to fetch the object from a provider that still serves it. A provider can continue serving a delisted object until it applies the delisting, including while its polls are delayed or blocked. A provider that ignores the delisting can continue serving it afterward.

Decision: version 1 does not authenticate the poll. A provider could sign it with its provider identity key, as a signed request of identity section 10 whose audience is the hub. That does not fit in a few paragraphs here. A signed request names an account and is verified against a device key that a certificate of that account covers (identity section 10.6), and a provider has neither. A provider's request would need its own key lookup by provider id, its own rule for the account field and its own replay records, and it would give the provider identity key, which signs only connection statements (storage section 6.7), a second use. That changes the identity protocol, and this document adds no signed structure. It would also not remove the disclosure above: each provider can still read its own list, including ids that were granted to it and never published. Section 14 lists provider authentication as an open question.

## 8. Download

### 8.1 The request

```
GET {base}/v1/objects/{content id}
HEAD {base}/v1/objects/{content id}
```

The content id is in text form. A path segment that is not 66 lowercase hex digits gives `malformed`, an algorithm byte other than `0x01` gives `unsupported_algorithm`.

A download is not authenticated. A provider MUST NOT require credentials, cookies or any other identifying header for it, and MUST NOT set cookies. A client SHOULD send no cookies, no credentials and a `User-Agent` that names the app and its version only.

A client MAY append the query `?attribution=none`. A provider that counts what it served then counts the bytes of this download for no account. The answer is the same. A client MUST append it for the attachment of a private message (messaging section 10), whose sender could otherwise read off their own usage that somebody opened it. The provider learns nothing new: an attachment is `application/octet-stream` there. The query protects a reader and proves nothing, so anyone can keep the bytes they load from the uploader's count. A provider MUST ignore every other query, and one that counts for no account can ignore this one too. Rejected: a header, which costs a browser a preflight for each photo.

`HEAD` answers with the status and headers that a `GET` without a `Range` header would get, and no body. The app uses it after `grant_in_use` (section 5.5).

A provider MUST send `Cache-Control: no-store` on every response from the object endpoint, including `HEAD` and 404 responses. A cache on the way could otherwise serve a 404, obtained while an upload was in progress, to every later `HEAD`, and the app would never see that its upload completed (section 8.5).

### 8.2 Ranges

A client MAY ask for one range of the object with a `Range` header of RFC 9110 section 14.2 on a `GET`, for example to resume an interrupted download. It feeds the bytes of each range in order into one running hash, and uses no byte before the whole object has verified (storage section 5.4).

A provider MUST ignore `Range` on `HEAD` and evaluate `Range` on `GET` only after the object's serving check and then the ordinary request preconditions succeed. The serving check includes that the provider still has the object's bytes. So a request for an object the provider does not serve, or whose bytes it has lost, gets 404 whatever its preconditions and range, and a `HEAD` gets the answer of a `GET` without a range. Then a provider:

- MUST support `bytes=first-last` and `bytes=first-`.
- MAY support suffix ranges, `bytes=-suffix`. A provider that does not implement suffix ranges MUST ignore them. A provider that implements them returns 416 for `bytes=-0`.
- Shortens a range whose last byte is past the end of the object to end at its last byte, as RFC 9110 says.
- Answers `416` with `range_not_satisfiable` and `Content-Range: bytes */{size}` for a range that starts at or after the end of the object, and for `bytes=-0` if it implements suffix ranges.
- Answers a header that asks for more than one range, or that it cannot parse, as if the header were absent: 200 with the whole object. It never answers `multipart/byteranges`.

A client needs no `If-Range`: the bytes under a content id never change.

### 8.3 Headers of an object

A provider that serves an object answers 200 for the whole object or 206 for a range, with:

| Header | Value |
|---|---|
| `Content-Length` | the number of bytes in this answer |
| `Content-Range` | for 206, `bytes {first}-{last}/{size}` |
| `Content-Type` | the media type that the provider stored for the object, as the string of storage section 7.1 |
| `ETag` | the content id in text form, in double quotes |
| `Accept-Ranges` | `bytes` |
| `Cache-Control` | `no-store` |
| `X-Content-Type-Options` | `nosniff` |
| `Content-Security-Policy` | `sandbox; default-src 'none'` |
| `Access-Control-Allow-Origin` | `*` |
| `Access-Control-Expose-Headers` | `Content-Range, Accept-Ranges, ETag, Retry-After` |
| `Cross-Origin-Resource-Policy` | `cross-origin` |

`X-Content-Type-Options` and `Content-Security-Policy` keep a browser from running an object as a page. The last three let a web app fetch it and read the headers it needs (section 3.4). The stored media type is a hint for other software (storage section 10.3). Storage section 7.1 keeps every media type code away from types such as `text/html`.

If the provider observes that an object became non-live during an active download, because it expired or was delisted, it ends the answer early under the transport admission rule below. It closes the connection in HTTP/1.1 and resets the stream in HTTP/2 and HTTP/3. A transport call is a write, a flush or a shutdown, the calls that can hand bytes to the transport, and the adapter admits a call when it decides that the call may start. The HTTP adapter MUST stop admitting transport calls for an active answer when it observes that the object is no longer live, including calls for bytes already buffered by the adapter. A call admitted before that observation may run to completion. Bytes already handed to the transport may still arrive. If fewer bytes arrive than the answer declares, the client rejects the transfer. Under storage section 5.3, a completed body with the wrong size gives `size_mismatch`.

When the adapter observes the change depends on where it comes from. For a delisting or deletion decision recorded by the provider instance that sends the answer, that instance sets the download's end signal in the task that records the decision, after the decision is durable. Before deleting the generation's bytes, any provider instance sets the end signals for that generation in its own registry.

For expiry or a delisting recorded by another process, the sending process observes the change when a fresh check finds that the object is no longer served. The reference provider compares system time with the last known expiry on each watch tick, one second by default. On each tick, the watcher attempts a state read if the last known expiry has passed or the configured recheck interval has elapsed since its last read attempt, measured from watcher startup until the first attempt. The recheck interval defaults to 30 seconds. Scheduling and state-store latency can delay observation beyond these intervals.

A provider MUST NOT redirect a download. A client MUST NOT follow a redirect from a provider, and treats it as a failure of that location. A redirect would hand the viewer's address to a party that no location names (section 11).

### 8.4 Decision: one answer for every object that is not served

A provider answers 404 with `not_found` for every content id it does not serve: one it never had, one that expired or was deleted, one that is delisted, one whose stored bytes it found missing, and one whose upload has not made it servable yet (storage section 10.3). For a given method and request, the provider uses the same status, problem fields and representation headers for every `not_found` reason. Timing, prior observations and the delist feed can still reveal changes in availability.

Why:

- A viewer cannot trust the reason anyway: a provider or a network attacker can claim any reason. The viewer's response is the same in each case: try the next location.
- A different answer for a delisted object would let anyone ask any provider which content ids the hub delisted.
- A provider forgets an object once it has deleted it (storage section 10.4). It cannot say "expired" without keeping a record of every object it ever held.

Rejected alternatives: 410 for an expired object, and 451 for a delisted one. Both need the records above and give the answers above to anyone who asks.

### 8.5 Decision: no HTTP caching

Objects are immutable: the bytes under a content id never change. An object stops being served when it ceases to be live or is delisted. The provider has up to one hour to remove expired bytes. And an object that a provider does not serve yet becomes servable when its upload completes. So a provider sends `Cache-Control: no-store` on every answer of the object endpoint, 404 and `HEAD` included (section 8.1).

A cache that a provider controls, such as its own content delivery network, is a copy under storage section 10.4: it serves an object only while its storage generation is attached, and drops the copy when the object ends. Such a cache MAY keep the object, but it MUST NOT pass the provider's `no-store` on to clients as anything weaker.

A viewer's app keeps its own copies of verified objects by the rules of storage section 11, and deletes them when the manifest expires or the object is delisted. An HTTP cache in the app or in a browser would keep a second copy outside those rules.

Rejected alternative: `Cache-Control: public, max-age=31536000, immutable`. It suits immutable bytes, but every cache on the way, which the provider cannot purge, would serve an expired story or a delisted object until the time ran out.

### 8.6 What a viewer must not trust

A viewer trusts nothing in a provider's answer but the bytes, and those only after storage section 5.3. In particular:

- The status. A 404 may hide an object the provider holds, and a 200 may carry other bytes. The viewer tries the next location on any failure.
- `Content-Length`. The viewer reads at most the signed size, and stops as soon as more bytes arrive (storage section 5.3, step 2). It never allocates by `Content-Length`.
- `Content-Range`. The viewer checks that a range starts where it asked. Wrong bytes fail the hash.
- `Content-Type`. The viewer decodes the object as the media type of its signed entry (storage section 11, step 6).
- `ETag`. It is a copy of the content id the viewer asked for and proves nothing.
- A problem body. The viewer reads at most 4 KiB of it and uses only the status and the `code`, for its logs and its retry decision.

The same holds for the hub when it fetches an object for the publish gate (storage section 8).

## 9. Errors

Error responses carry a problem details body, except on `HEAD`, which sends no body, and except for the answers to requests rejected before dispatch, below. The body is problem details of RFC 9457, media type `application/problem+json`, with these members:

- `type`: `about:blank`.
- `title`: the reason phrase of the status.
- `status`: the status code.
- `code`: one of the codes below. It is an extension member in the sense of RFC 9457: a lowercase ASCII letter followed by lowercase letters, digits and `_`, at most 32 bytes.
- `detail`: optional, text for a human.

A client decides by the status and the `code` only. It reads at most 4 KiB of an error body, and treats an error body it cannot parse, or a `code` it does not know, as a failure of the status alone. Error answers are not signed: a network attacker can change any of them (section 4.1).

Requests rejected before dispatch. A server can reject malformed HTTP before it dispatches the request to an endpoint: framing it does not accept, such as conflicting `Content-Length` values, a request line or header section it cannot parse, or a header section over its size limit. Such an answer MAY have any 4xx status the HTTP implementation gives, such as 400, 414 or 431, MAY have no body, and need not carry the CORS headers of section 3.4. The server closes the connection after it. A client handles such an answer by its status alone. A server MAY also close a connection without any answer when the client does not send a complete header section in time (section 5.6), or when it is too loaded to answer at all (section 10).

Codes of storage section 18, as a provider sends them:

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | a body, header, path segment or query breaks its format |
| `over_limit` | 400 | a length, count or size in a body or header above its limit |
| `unknown_version` | 400 | a version byte of an envelope or a body that the receiver does not know |
| `unknown_critical_extension` | 400 | a critical extension of unknown type in an envelope or a body |
| `unsupported_algorithm` | 400 | a hash algorithm, signature algorithm or key parameter set version 1 does not allow |
| `unknown_media_type` | 400 | a grant with a media type the provider does not know |
| `wrong_structure_type` | 400 | the `Whitespace-Grant` header holds another structure than a grant |
| `wrong_signer` | 403 | a grant signed by another key than an eligible hub grant key (storage section 12) |
| `bad_signature` | 403 | a grant whose signature does not verify |
| `not_yet_valid` | 403 | a grant issued more than the clock skew in the future |
| `expired` | 403 | a grant that expired, or an upload that missed its completion deadline (storage section 10.3) |
| `wrong_provider` | 403 | a grant for another provider |
| `delisted` | 403 | an upload of a delisted content id |
| `not_found` | 404 | an object the provider does not serve (section 8.4), or a path it does not know |
| `grant_in_use` | 409 | an upload whose grant id has a record (storage section 10.3, step 4), or a request that a later one with the same grant ended (section 5.8) |
| `reservation_lost` | 409 | an upload whose reservation was removed while it ran |
| `storage_full` | none | Inside a 200 lease batch answer, a per-lease refusal when accepting the lease would exceed the account's byte limit. |
| `range_not_satisfiable` | 416 | on `GET` only, after the object was found servable: a range that starts at or after the end of the object, or `bytes=-0` at a provider that implements suffix ranges (section 8.2) |
| `size_mismatch` | 422 | a `Content-Length` other than the grant's size, or uploaded bytes of another size |
| `hash_mismatch` | 422 | uploaded bytes with another hash than the grant's content id |

Codes of this document:

| Code | Status | When |
|---|---|---|
| `missing_grant` | 400 | an upload without a `Whitespace-Grant` header |
| `account_not_served` | 403 | an upload for an account the provider does not store for (section 10), or under a grant the provider revoked when it ended the grant's account, or for an account it ended (section 13); without a status, inside a 200 lease batch answer, a lease of an account the provider does not store for or ended |
| `unknown_protocol_version` | 404 | a path under a protocol version the provider does not speak |
| `method_not_allowed` | 405 | a method the path does not take; the answer carries `Allow` |
| `request_timeout` | 408 | an upload that sent no byte for too long (section 5.6) |
| `offset_mismatch` | 409 | a part of an upload that starts at another offset than the one reached; the answer carries the right one (section 5.8) |
| `length_required` | 411 | an upload without `Content-Length` |
| `precondition_failed` | 412 | on the object endpoint, an `If-Match` header that names no entity tag of the object (RFC 9110 section 13.1.1) |
| `too_large` | 413 | an upload above the provider's max object size, a lease batch body above 8659044 bytes, or a valid lease batch with more leases than the provider's max lease batch (section 6.1) |
| `unsupported_media_type` | 415 | a body with another `Content-Type` than the endpoint takes, if the provider checks it |
| `rate_limited` | 429 | a request over one of the provider's limits (section 10); the answer carries `Retry-After` |
| `provider_failure` | 500 | a failure of the provider's own storage, such as its disk or database; sending again may succeed |
| `unavailable` | 503 | the provider is not ready, overloaded or shutting down; the answer SHOULD carry `Retry-After` |

The hub's delist endpoint uses the same codes: `malformed` for a bad cursor or provider id, `not_found` for a provider id the hub keeps no list for or a cursor that is neither 0 nor the sequence number of an entry of that provider's list (section 7.1), `rate_limited` and `unavailable`. A provider treats each of them as a failed poll.

The codes `manifest_mismatch`, `unknown_source`, `lease_mismatch` and `cursor_mismatch` are never sent over HTTP. These codes report local verification failures at the receiver. A refusal inside a lease batch answer (section 6.3) uses the codes of this section without a status.

Why 403 for `delisted` and not 451: a delisting can follow a scan as well as a legal request (storage section 16), and its reason is the hub's to give.

## 10. Abuse limits

A provider MAY limit:

- requests per client address, on every endpoint;
- concurrent uploads per account, which the grant names, and per client address, and per device key, where the grant names one: for an organisation, and when the hub uploads itself, it names the hub grant key;
- bytes stored or uploaded per account in a period;
- concurrent downloads and bandwidth per client address;
- lease batches per client address.

The provider uses `storage_full` for per-lease byte admission, `rate_limited` with `Retry-After` for rate limits, and `unavailable` for overload. It never uses an absent acknowledgement to enforce a limit. An upload over an account limit, the byte limit included, is a rate limit. A quota refusal at reservation leaves the grant usable. A quota refusal after the upload verifies completes the grant record without attaching the object. Both return `429 rate_limited` with `Retry-After`. A client cannot tell the two apart from the answer: it retries with the same grant. A closed grant can lead to `grant_in_use` followed by `404` while its completed record remains and the object is unavailable, and section 5.5 bounds that retry. If another upload has made the object available, `HEAD` answers `200` and the client treats the upload as done. A provider MAY refuse uploads and leases for accounts it does not store for, for example a self-hosted provider that serves only its operator's accounts, with `account_not_served`. Its operator then tells the hub, which stops issuing grants for other accounts to it.

A provider that limits the bytes stored per account counts every hold of that account, lease or upload hold, as section 13 describes for the reference provider. It MAY refuse a lease that would add a hold over the account's limit with `storage_full` (storage section 10.4), and changes nothing for that lease. A lease on an absent object can record retention before the provider knows the object's size. When an upload would attach those bytes, the provider admits the resulting live charges together with the attachment. If a resulting charge exceeds an account's limit, the upload is refused and the object remains absent. The uploader gets `rate_limited`, as for any upload over a byte limit, and its grant id stays recorded, so a retry needs a new grant. The acknowledgement that recorded such a hold reported the object absent because it was absent then, not to enforce a limit. A hub receiving `storage_full` over HTTP follows the retry rules in section 6.4. The hosted hub can report a quota refusal received directly from its in-process provider to the registering account.

A provider MUST apply its limits only by refusing, and never by a false protocol answer:

- It MUST NOT answer 404 to a download it refuses for a limit. A viewer would take the object for absent at that location.
- It MUST NOT report an object absent in a lease acknowledgement to shed load. It refuses the lease, or the batch, with `rate_limited` or `unavailable`, and the hub sends it again with backoff, as for any refusal (section 6.4). A provider that refuses single leases of a batch for a limit MAY send `Retry-After` with its 200 answer.
- It SHOULD check upload limits before it reserves the grant id (section 5.3), so that a refusal leaves the grant usable.

A client that gets `rate_limited` or `unavailable` waits a few seconds before it sends again, and backs off on each repeat, up to a configured ceiling. It MAY use `Retry-After` to increase the delay up to that ceiling. `Retry-After` is not signed, so a network attacker can set any value, and a client MUST disregard a value that would prevent a retry while the request can still succeed:

- The hub delivering leases follows section 6.4.
- The app retrying an upload disregards a value that would delay the retry past the grant's expires at, and asks the hub for a new grant once the grant has expired, or after the rounds of `grant_in_use` followed by `404` that section 5.5 allows.
- A provider polling its delist list follows section 7.1, and never waits more than 300 seconds between polls because of `Retry-After`.

A viewer MAY try the next location at once instead.

## 11. What a provider operator sees

The plan accepts that the operator of a self-hosted provider sees the addresses of people who load media from it (plan, "Storage providers"). In full, an operator sees:

- From each download: the client's IP address, the time, the content id, the range, and the headers the client sends, such as `User-Agent`.
- From each upload: the uploader's IP address and the time, and from the grant the account id, the key id of the device key that asked for it, or of the hub grant key when the account is an organisation's or the hub uploads itself, the content id, the size and the media type.
- From each lease: the account id, the manifest id it serves (its reference), the content ids it keeps and how long.
- From the delist list: which of its objects the hub delisted.

Together: a lease names the manifest whose objects it keeps, and manifests are public with their posts, so an operator can tell which post each address looked at, and which account posted what from which address.

What limits it:

- A viewer's app sends nothing that names the viewer: no cookies, no credentials, no account id, and a `User-Agent` that names only the app and its version (section 8.1).
- No redirects (section 8.3), so no party but the location the viewer chose sees the request.
- The app's proxy option, which the plan describes, fetches objects through the hub's proxy, so that the provider sees the proxy's address instead of the viewer's. It changes nothing in this document: the proxy is a client like any other, and the viewer checks every byte against its content id.

A provider SHOULD keep request logs with client addresses only as long as it needs them to run and defend the service, and SHOULD publish how long that is.

## 12. Test vectors

The file `crates/ws-protocol/tests/vectors/storage-http-v1.json` holds machine-readable test vectors for the bodies and the header of this document, and for the delist page of storage section 16. As for the storage vectors, they decide when this document and the reference implementation disagree, and the reference tests check every vector and regenerate the file on each change.

The file is JSON with these members. Each case has a `name`, a `description` and `expected`: either `{"result": "error", "code": ...}`, or `{"result": "ok", "contents": ...}` with every parsed field. Byte fields are hex and content ids are in text form.

- `lease_batches`: `bytes` of the body of a lease batch request, and `max_lease_batch`: the max lease batch the provider advertises. If `pad_with_zeros_to_len` is present, append zero bytes until the body has that length. The expected outcome is the provider's answer by section 6.1: the batch, or the problem code, which can be `too_large`. The contents list the envelopes, their lease ids and the extensions. The envelopes of the valid case are real leases, signed with the key `hub-grant` of the storage vectors.
- `lease_batch_answers`: `bytes` of an answer, and `batch`: the name of the lease batch case it answers, or `null`. If `batch` is set, parse the answer, then run the checks after parsing of section 6.3 against that batch.
- `provider_descriptions`: `bytes` of a description.
- `delist_pages`: the `envelope` of a delist page in hex, the name of the `key` in the storage vectors to verify it with, the name of the key whose key id is the verifying `provider`'s own id, the cursor `after` that the provider asked with, and `now`, its provider clock. Verify the envelope by storage section 6.2 and the page by storage section 16.2. The contents give every field of the page. The envelopes are signed in the deterministic mode of FIPS 204, so they can be reproduced from the seeds.
- `grant_headers`: the `value` of a `Whitespace-Grant` header. The contents give the envelope it carries.
- `problem_codes`: a `code`, valid or not.

The command that regenerates the file is in its `regenerate` member:

```sh
WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test http_vectors
```

The vectors cover the bodies, not the behaviour of a provider. The conformance suite of the plan tests a running provider over HTTP.

## 13. The reference provider

This section is informative. It says what the provider in this repository does today, and what is still open.

`crates/ws-storage` implements storage sections 10.3 to 17 without HTTP. `crates/ws-storage-http` serves this binding over it: an axum router with every endpoint, a connection loop, and the delist poller of section 7.1. `bins/ws-conformance` tests any implementation of this binding over HTTP, including the reference provider: its checks cover the description (3.2, 3.3), uploads and their refusals (5, 5.3, 5.4), leases and their acknowledgements (6, 6.3), downloads with ranges, conditionals and headers (8, 8.1, 8.2, 8.3, 8.4), CORS preflights and answer headers (3.4), uploads in parts where the provider takes them (5.8) and error responses (9).

What the provider does that this binding relies on:

1. It keeps the delist cursor and the time of the last fresh page durably (section 7.1), and reports when the alert of storage section 16.3 is due.
2. It verifies each delist page by storage section 16.2 before it records a delisting. The page's own deletion of bytes starts only after every entry of the page is recorded and next is stored, so a deletion of its own that blocks or fails holds up no entry; the sweep retries a failed deletion. A sweep that runs at the same time can already delete a generation the page listed while later entries are still being recorded. That is safe, because the object stopped being served before its generation was listed.
3. It keeps a third cut-off per retired hub grant key for delist pages (storage section 12).
4. It checks the grant's account before the reservation, so `account_not_served` costs no reservation (section 10).
5. It counts stored and pending bytes and concurrent uploads per account, in the state store, so the limits hold across processes (section 10). An account pays for a stored object while one of its own holds keeps it: the upload hold of an upload under its grant, or a lease that names it, once per object. A pending upload counts its size unless a live hold of the account with a size covers the same object. Every step that adds to an account's usage (reserving a grant, admitting a lease, attaching bytes) runs under a lock of the account, reads the provider clock once under the clock lock for the quota and every other check of the step, and computes the net increment from the same snapshot it checks against the byte limit, so no step takes an account above its limit. A hold whose retain until has passed counts as no hold, and a lease that names its object again records it as a new hold. A hold keeps charging its size while its object is absent, for example after the provider found the file missing, so the capacity stays reserved for a new upload of the same bytes, which adds nothing while that hold is live. The provider sizes a hold only on a file it holds: a lease checks the file of each attached object, under the object's lock and before it admits any charge, and treats an object whose file is gone or of another length as absent. The account's live hold with a size keeps it, and a new hold gets none, so a lease is never refused for a charge on bytes the provider lost. An accepted ordinary lease detaches the generation in the same step. A lease refused for a charge on another object rolls back and leaves the generation attached. Step 2 of an upload checks an attached generation's file the same way before it discards the upload as a copy, and, if admission succeeds, attaches the upload in place of a generation whose file is gone. A lease on an absent object can record retention before the provider knows the object's size. When an upload would attach those bytes, the provider admits the resulting live charges together with the attachment. If a resulting charge exceeds an account's limit, the upload is refused and the object remains absent. So every attached object that is live has a live hold with a size, apart from the exceptions at the end of this item. A lease over the limit gets `storage_full` and changes nothing. A hold ends at its retain until plus the clock skew, as an object does, so an uploader stops paying once only another account's lease keeps the bytes, and the sweep removes ended holds in batches. A retain-until recorded before per-account holds can keep an attached generation live without a charge, including a generation attached later under that deadline. A newer per-account hold charges the object while that hold is live. A pending upload stored before accounts were noted counts for no account.
6. It opens an object for an open-ended or suffix range without knowing the size first (section 8.2).
7. A provider instance sets the end signals of its registered downloads after its own delisting or deletion decision becomes durable. Before deleting a generation's bytes, it also sets any end signals for that generation in its own registry. A download observes expiry or a delisting by another process when a fresh check finds that the object is no longer served, as described in section 8.3. Setting a signal runs the transport callback before the setter proceeds.
8. Before evaluating request preconditions or ranges, the provider checks that the selected generation has a regular file of the recorded length. A download that finds a generation whose file is missing or has the wrong length reconciles it under the generation's fence. The provider checks once more for a replacement generation before returning `not_found`. If an accepted ordinary lease finds such a file during its admission step, it detaches the generation under the content id lock and reports the object absent. If the ordinary lease finds the loss on its check after commit, it reconciles the generation under its fence and reports the object absent. A new upload of the same bytes under a new grant attaches the replacement if its admission succeeds.
9. One process at a time owns the provider state and its backend directory, through a claim on the state database. Startup automatically binds an empty database to an empty backend, and existing unbound storage requires validated adoption before recovery. A new binding writes and syncs a binding intent file with a fresh id in the directory before it commits that id in the database, and resumes an interrupted binding only in the directory that holds that intent, so two directories never get the same id. It makes the instance id visible and syncs the directory before it marks the binding bound, and commits each change of the owner row synchronously. Adoption requires a regular file of the recorded size for each attachment. A lost claim stops new provider state steps.
10. The hosted hub's in-process provider also offers a lease that applies only if every listed object is present, decided in the same step. Neither the storage protocol nor this binding has that operation; over HTTP a lease applies to every listed content id.
11. The hosted hub's provider can end an account, when the hub deletes it. In steps over its state, each under the locks of the provider's lock order, it first puts the account on its list of ended accounts, under the account's lock, so that from then on it refuses every lease of the account, ordinary or conditional, and every reservation of an upload of it, with `account_not_served`; a lease or a reservation that held the account's lock before commits first, and the later steps find what it wrote. Step 2 of an upload of the account that reads the list after the insert attaches nothing; one that read it before may still attach, and the revocation and the ending of holds below end what it wrote. Then it revokes the account's grants that the hub names and those its grant records name, so an upload under one of them, also one that already runs, is refused with `account_not_served` and leaves nothing attached. Then it ends every upload hold and lease hold of the account, removes the account from its grant records and objects, and, for each object whose retain until a hold of that account set, lowers the retain until to the latest retain until of the holds of other accounts, or, with none, to the stored provider clock less 300 seconds (time 0 if the provider clock was never read), if that is earlier than its retain until, so that the object is no longer live by the provider clock. These steps read the stored provider clock and store no reading, so they can run in another process than the provider's, whose system time may differ. The provider stops serving such an object at once, and the sweep deletes its bytes within the hour as for any object that ended. An object that another account holds keeps the latest retain until of that account's holds, stays served, and is charged to that account. The provider keeps each revocation until its provider clock passes the grant's expires at plus 300 seconds, when the grant would be refused anyway. It keeps the account on the list of ended accounts until its sweep's reading reaches 4200 seconds after the reading of the first sweep that finds the entry. That sweep reads its clock after it found the entry, so after the ending. The hub signed every lease of the account before it deleted it, so with a hub clock at most 300 seconds ahead of the provider's the lease's issued at is at most that reading plus 300 seconds, and the delivery window of storage section 10.4 refuses it as `expired` from that reading plus 4200 seconds on. The hub also ends the hold of an account that goes on, for one object of a manifest it deleted, by the last of these steps, or lowers the hold to the retain until of another manifest of the account that is not renewed. Neither the storage protocol nor this binding has an operation for this; a provider the hub does not run is not told of a deletion.

What the adapter adds:

- The order of checks of sections 5.3 and 6.1, the answers of section 9, CORS (section 3.4), conditional requests and ranges (section 8.2), and `HEAD` answers with the headers of the `GET` (section 8.1).
- Ending an active download when its object stops being live, also while its client reads nothing: the download's end signal first records a request to end the download, which the adapter reads under the lock that every write to the transport holds each time it admits a write, flush or shutdown. It then takes that lock and marks the connection aborted, before the provider's step goes on, and the connection loop drops the connection. So once the request is recorded, the adapter admits no write, flush or shutdown of the connection; a call it admitted before runs to completion first. The download stays stoppable until the transport has taken its last byte, also after the HTTP server dropped the body with the last chunk still in its own buffer. A host that runs the router in a server of its own must do the same, as the crate documentation says.
- Limits on connections, uploads, downloads and lease batches at once, a total deadline for a lease body, and a write-idle deadline for downloads that counts only while bytes wait for the transport, so a slow storage read never ends a download whose client keeps reading (section 10). Each overload answers `unavailable` with `Retry-After` where an answer is still possible.
- Uploads in parts (section 5.8), in the memory of the process: the open staged generation and the hash so far. One waits 10 minutes after its last byte; at most 2 of one account and 32 in all wait at once, counted once they have waited 15 seconds. A restart loses them.
- A deadline for each delist poll, whatever the source of pages, and the alert of storage section 16.3 also while a poll is outstanding.
- Answers before dispatch, as section 9 allows: HTTP that the connection loop cannot parse gets the empty `400`, `414` or `431` of the HTTP server, without CORS headers, and the connection closes. A client that does not send its header section within the header read timeout loses its connection without an answer. A connection over the connection limit gets `503 unavailable` with a problem body, `Retry-After` and `Access-Control-Allow-Origin: *`, unless 64 such refusals already wait for their clients; it is then closed without an answer.

`bins/ws-node` is the self-hostable binary. It serves the router at the root of its address, learns the hub grant keys from the hub key certificates (directory section 6), stores only for the accounts its operator connected, polls the hub for delist pages over HTTPS, and runs the sweep. The hub's hosted storage mounts the same router in `bins/ws-api` under `/hosted-storage`.

What is still open:

- Reading hub key certificates while the hosted hub runs (directory section 6.4). Its own provider takes the hub grant keys and the rotation time of a retired one from configuration. The hosted hub checks that configuration against the hub key certificates at start, and does not start unless they certify the current key as active and retire the configured retired key at its configured time. A revoked key stops the start, so the operator removes it. The hosted hub reads the certificates only at start: a certificate that revokes or retires its grant key while it runs counts from its next start, and until then the hub keeps signing grants and leases with the key and its provider keeps accepting them.
- HTTP/2, which section 1 recommends. The connection loop speaks HTTP/1.1 only.
- TLS termination. A host puts a proxy in front; no security property depends on it.
- Limits per client address and per device key (section 10). A proxy in front can apply the per-address ones.

## 14. Open questions

These are undecided. None of them blocks version 1 of this binding.

1. Large uploads on slow links. An upload must finish within its grant's validity, at most 3900 seconds after it was issued (section 5.1). At 1 Mbit/s that is about 465 MiB, far below the 4 GiB limit for originals. Parts (section 5.8) do not raise it: that needs a longer grant lifetime. Storage section 20, question 14, covers the lifetime.
2. Relisting. Version 1 cannot undo a delisting at a provider, and a delisted content id can never be stored there again (section 7.1). A relisting would need its own entry in the list and a change to storage section 16.
3. Provider authentication. The provider identity key signs only connection statements (storage section 6.7), so the description is unauthenticated and anyone can read any provider's delist list (sections 3.2 and 7.4). A signed description, and polls signed by the provider identity key with the hub as audience, would close both, and the hub SHOULD then require signed polls. A signed poll needs a form of the signed request of identity section 10 for a signer that has no account and no certificate. A provider could still read its own list. Storage section 20, question 7, asks for the same key to sign receipts.
4. How the hub pushes delistings to viewers that hold cached objects, instead of waiting for the next fetch (section 7.2).
5. The limits in sections 5.6, 6.1 and 7.1, the 60-second idle timeout, the five-minute delist poll, and the age bound and alert time of delist pages in storage section 16.3 need checking against real use before version 1 is frozen.
