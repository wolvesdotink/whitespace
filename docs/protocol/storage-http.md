# Whitespace storage protocol, HTTP binding, version 1

Status: draft, 2026-12-12. The reference implementation of the bodies and headers is the `http` module of `crates/ws-protocol`.

This document defines how the structures of the storage protocol travel over HTTP: the API of a storage provider, and the part of the hub's API that providers call. It is written so that anyone can build a provider, a client of one, or the provider-facing side of a hub from this text and the storage protocol alone, under any licence, without our code.

The storage protocol, `docs/protocol/storage.md`, defines what is signed and what each party does with it. This document refers to its sections as "storage section N", and to the identity protocol, `docs/protocol/identity.md`, as "identity section N". It adds no signed structure and changes the meaning of none.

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
13. What the reference provider still needs
14. Open questions

## 1. Conventions

The key words MUST, MUST NOT, SHOULD, SHOULD NOT and MAY have the meanings of storage section 1, and so do the other conventions there.

Also:

- HTTP means HTTP/1.1 or a later version, with the semantics of RFC 9110. A provider SHOULD support HTTP/2.
- Base64url means the URL-safe alphabet of RFC 4648 section 5, without padding, decoded strictly as identity section 10.5 says: no padding, no whitespace, no length that leaves one character over, and zero bits where the last character carries no data.
- A content id in a path or a body is in the text form of storage section 5.1: 66 lowercase hex digits. A provider id in a path is 64 lowercase hex digits.
- `{base}` is a provider's base URL (section 3.1) and `{hub}` is the hub's API base URL.

Bodies. Every request and answer body this document defines, except problem details, uses the fixed binary layout of storage section 6.1: big-endian integers in a fixed order, explicit counts and lengths, an extension list of storage section 6.6 at the end, and no trailing bytes. Each body starts with its own version byte, and running out of bytes inside a field is `malformed`. A parser checks the fields in the order of the tables, and the first check that fails decides the error code. Each value has exactly one encoding.

Media types. Each body has a media type, which a sender puts in `Content-Type`:

| Body | Media type |
|---|---|
| object bytes of an upload | `application/octet-stream` |
| lease batch | `application/vnd.whitespace.lease-batch` |
| lease batch answer | `application/vnd.whitespace.lease-batch-answer` |
| provider description | `application/vnd.whitespace.provider-description` |
| delist page | `application/vnd.whitespace.delist-page` |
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
| learn delistings | `GET {hub}/storage/v1/providers/{provider id}/delistings` | provider, hub | TLS only, see section 7.3 |

No request to a provider uses the signed requests of identity section 10. Section 5.7 says why. Every security property of a provider request comes from a signed structure in it, or from the content id that names the bytes.

## 3. Discovery and versioning

### 3.1 Base URL

A provider is reached at a base URL: an absolute `https` URL with a host, an optional port and an optional path, and no user name, password, query or fragment. Its path does not end with `/`. Examples: `https://media.example.org` and `https://example.org/whitespace`. Every path in this document is appended to it.

A client learns a provider's base URL from the key directory, which maps a provider id to its current addresses (storage section 12). Until the directory exists, the hub's operator configures the base URL of each provider the hub works with, and the hub names it to the app with each grant and with each location it tells a viewer about. A provider SHOULD keep its base URL stable. A client MAY use `http` only for a provider on a loopback address, during development.

TLS keeps the content of requests and the identity of objects from the network. No security property of the storage protocol depends on it, with the one exception of section 7.3. A provider SHOULD serve only over HTTPS.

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

The description is not signed. The provider identity key signs nothing in version 1 (storage section 3). So a client uses the description only to choose a version and to stay within the limits, and never to decide whom it talks to. A client that finds a provider id other than the one it expected MUST NOT use the provider at that base URL, and SHOULD report the mismatch: it is a wrong address or a wrong configuration. It proves nothing in the other direction, since anyone can copy a provider id. What protects a client is that grants and leases name the provider id, and that every object is checked against its content id.

A provider SHOULD send `Cache-Control: max-age=300` with the description. A client SHOULD fetch it again at least once a day, and after any `unknown_protocol_version` or `too_large` from that provider.

### 3.3 Versions

Every other path starts with `/v` and the protocol version in decimal: `/v1/` for version 1 of the storage protocol, whose envelope version is 1 (storage section 15). Body layouts carry their own version bytes, which change on their own.

A provider that receives a request for a version it does not speak answers 404 with `unknown_protocol_version`, whatever the rest of the path. A client that gets it fetches the description, picks the highest version both speak, and tries that one. If they share none, the client treats the provider as unavailable and tries the next location.

Versions do not negotiate inside a request: there is no header that asks for another version. A forged description can make a client use a lower version that both speak. Version 1 is the only version, so this has no effect today. A later version that fixes a security flaw of an older one MUST say whether clients may still fall back to it.

## 4. Threats

Storage section 4 states what each attacker can do against the formats. This section states what HTTP adds.

### 4.1 Requests and what a network attacker can do

The attacker can read, change, replay, delay and drop every message between any two parties.

| Request | Authenticated by | What a network attacker can do |
|---|---|---|
| provider description | nothing | Forge the limits, so that the hub issues grants that the provider refuses with `too_large`, or a client gives up on the provider. Forge the version list, see section 3.3. It cannot make a client trust the provider for anything, because nothing in the protocol rests on the description. |
| upload | the grant | Read the grant and the object bytes, which belong to a post that is not published yet; media is public once published, and storage section 4 does not protect the confidentiality of media. Replay the upload: the provider refuses the copy with `grant_in_use`, or accepts it in place of a failed original, which stores the same bytes. Hold a stolen grant's reservation with a slow upload until the grant ends, so that the app needs a new grant (section 5.5). Change the bytes: the provider refuses them with `hash_mismatch`. Change the answer: a forged failure makes the app retry and find the object present (section 5.5); a forged success is caught when the hub fetches the object (storage section 8). |
| lease batch | each lease | Replay a batch: the provider refuses leases past their delivery window and repeats the others without effect (storage section 10.4). Drop or delay it: the hub sends it again, and objects fail toward deletion. Forge an acknowledgement in the answer: storage section 10.5 covers it. Change a refusal into another refusal: the hub sends the lease again or signs a new one. |
| download | nothing | See which content ids each address fetches. Change the bytes or any header: the viewer detects it by storage section 5.3 and tries another location. Forge a 404: the viewer tries another location. |
| delist page | TLS only | Without TLS, everything section 7.3 lists: make a provider delete objects, or keep serving delisted ones. |

### 4.2 Hostile clients

Anyone can send any request to a provider. A provider is protected as follows:

- An upload without a valid grant for this provider is refused before the first byte of the body is read (section 5.3). So no one stores bytes the hub did not approve.
- A lease batch costs at most 16 signature verifications and 8.7 MB of body, both checked before the work they bound. Section 10 lets a provider limit how often each address sends one.
- A download serves only bytes that a grant brought in and that are live.

### 4.3 What this binding does not protect

- The authenticity of the delist list a provider fetches, without TLS. See section 7.3.
- The authenticity of the provider description. See section 3.2.
- Viewer privacy from the provider and the network. See section 11.
- Unpublished media from the network, without TLS.

## 5. Upload

### 5.1 Decision: one request per upload

An upload is one HTTP request that carries the whole object. A failed upload starts again from the first byte.

Why:

- It is what storage section 10.3 describes. A reservation belongs to one upload, and a failed upload releases it at once, so that the app can retry with the same grant. A resumable upload needs a reservation and its staged bytes to outlive the connection. That needs rules the storage protocol does not have: how long an abandoned reservation is kept, who may resume it, and how a resumed upload proves it is the same one without a signature.
- The grant already bounds the damage of a lost upload: the app retries with the same grant while it is valid.
- Most objects are small. Photos are a few MiB, and video reaches viewers as HLS segments of at most 32 MiB (storage section 5.4).

Cost: a large original over a slow or unstable link may never finish. An upload must complete before its grant's validity ends, at most 3900 seconds after it was issued (storage section 10.3). At 8 Mbit/s that is about 3.6 GiB, at 1 Mbit/s about 465 MiB, whether or not uploads can resume. Section 14 lists this as an open question.

Rejected alternatives:

- Resumable uploads, as in the resumable uploads draft of the IETF HTTP working group. Rejected for version 1 for the reasons above. A later version can add them when the storage protocol says how a reservation survives a connection.
- A chunked upload of separate objects, with a list object that names them. It changes what a content id names for originals, which every manifest relies on.

### 5.2 The request

```
POST {base}/v1/uploads
Whitespace-Grant: <the grant envelope in base64url>
Content-Length: <the object's size>
Content-Type: application/octet-stream
Expect: 100-continue

<the object's bytes>
```

The grant travels in the `Whitespace-Grant` header: the base64url encoding, without padding, of the grant envelope exactly as the hub signed it. The value is at most 8192 characters, so it carries an envelope of at most 6144 bytes. A grant without extensions is 3509 bytes, 4679 characters. The hub MUST NOT issue a grant whose envelope is longer than 6144 bytes.

The body is the object's bytes and nothing else. `Content-Length` MUST be present and equal the grant's size. A request without it, such as an HTTP/1.1 request with chunked transfer coding, is refused with `length_required`. A client SHOULD send `Expect: 100-continue`, so that a refusal before the first byte costs no upload traffic.

### 5.3 What the provider does

A provider MUST, in this order:

1. Refuse a request without a `Whitespace-Grant` header with `missing_grant`, and one with more than one with `malformed`.
2. Decode the header: a value above 8192 characters gives `over_limit`, an empty value or one that is not strict base64url gives `malformed`.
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
| a record exists for the grant id | 409 | `grant_in_use` |
| the reservation was removed while the upload ran | 409 | `reservation_lost` |
| the completion deadline passed at step 1 or step 2 | 403 | `expired` |
| the provider's storage failed | 500 | `provider_failure` |
| the provider is not ready, such as before its restart recovery | 503 | `unavailable` |

### 5.5 Dropped connections and retries

If the connection ends before the body has ended, the transfer ended early (storage section 10.3): the provider discards the staged bytes and releases the reservation. It sends no answer, since there is no one to receive it. The grant is usable again once the release has run.

If the connection ends after the body has ended and before the answer arrived, the client cannot tell what happened. The provider finishes the steps it started, and the upload may have completed. So a client that got no answer:

1. Sends the same upload again with the same grant, while the grant is valid.
2. On `204`, is done.
3. On `grant_in_use`, sends `HEAD {base}/v1/objects/{content id}` (section 8). On `200`, the provider holds the object and the client treats the upload as done. On `404`, the earlier upload is still running, still being released, or held by someone else: the client waits a few seconds and goes back to step 1.
4. When the grant has expired, or on any other refusal of section 5.4 that sending again cannot fix, asks the hub for a new grant.

Treating a `200` to `HEAD` as success is safe: the hub fetches and checks the object itself before anything is published (storage section 8). The object may have come from another upload of the same bytes, which serves just as well.

A thief with a copy of the grant can reserve it first and send bytes slowly, so that the app gets `grant_in_use` until the grant ends. The app then needs a new grant from the hub, which names a new grant id. That costs one round trip to the hub.

### 5.6 Size limits and timeouts

| Item | Limit |
|---|---|
| `Whitespace-Grant` value | 8192 characters |
| grant envelope in the header | 6144 bytes |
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
- A provider would need the identity chain of every device that uploads to it: the account's root key, its certificates and its revocations, from a key directory that does not exist yet. A self-hosted provider would depend on the directory for every upload.
- It would add a 4511-character header to every upload, and a replay record per request on the provider.

The grant's account and device key fields still let a provider account for storage and audit uploads (storage section 10.3).

Rejected alternative: require a signed request whose audience is the provider id (identity section 10.2). It is possible: the audience rule already allows it. It protects nothing the grant does not, at the cost above.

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

A batch is at most 8659044 bytes. A provider MAY refuse a body above that before reading it, with `too_large`, and MUST refuse a batch with more leases than the max lease batch of its description with `too_large`.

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

A refusal code is one of section 9, for the check of storage sections 6.2 and 10.4 that failed: for example `expired` for a lease past its delivery window, `wrong_provider`, `wrong_signer` or `bad_signature`. A failure of the provider's own storage gives `provider_failure`. A receiver keeps a code it does not know and treats it like `provider_failure`.

The answer is not signed, like the acknowledgement it carries (storage section 10.5).

### 6.4 What the hub does

- It sends each lease in a batch of at most the provider's max lease batch, and at most 16.
- It treats every lease of a batch as unanswered when the request fails, times out, gets any status but 200, or gets an answer that fails section 6.3. It sends unanswered leases again, the same envelopes, with an increasing delay, such as from one second up to five minutes, while their delivery window lasts. A lease whose window has passed gets a new lease, signed anew (storage section 10.4).
- For a lease refused with `provider_failure`, `unavailable` or a code it does not know, it sends the same envelope again as above. For a lease refused with another code, sending it again gives the same answer: it fixes the cause, such as signing a new lease for `expired`, or stops listing the provider.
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

The hub keeps a delist list for each provider: every content id it delisted for which it issued a grant to that provider, sent that provider a lease, or saw that provider as a location of an entry it serves. Each entry has a sequence number in that list, which only grows.

A provider fetches its list from the hub:

```
GET {hub}/storage/v1/providers/{provider id}/delistings?after={cursor}
```

`after` is a decimal number without leading zeros, 0 to the largest `u64`. Any other form is `malformed`. The hub answers 200 with a delist page, media type `application/vnd.whitespace.delist-page`, holding the entries whose sequence numbers are above the cursor, in the order of their sequence numbers. Its next is the sequence number of the last entry on the page, or the cursor itself for an empty page:

| Field | Type | Rule |
|---|---|---|
| version | `u8` | 1 |
| next | `u64` | the cursor to ask with next |
| more | `u8` | 1 if more entries follow this page, 0 otherwise |
| count | `u16` | 0 to 1024 |
| content ids | `bytes[33]` each | delisted content ids, no content id twice |
| extensions | extension list | storage section 6.6 |

Parsing, in this order:

1. Version other than 1: `unknown_version`.
2. More other than 0 or 1: `malformed`.
3. Count above 1024: `over_limit`.
4. Count 0 with more set: `malformed`.
5. For each content id: an algorithm byte other than `0x01` gives `unsupported_algorithm`, one equal to an earlier one `malformed`.
6. The extension list, then no trailing bytes.

Checks after parsing, against the cursor the provider asked with: a next below that cursor, or equal to it while the page lists content ids, gives `malformed`. A provider that skipped this check could be kept asking for the same page forever.

A provider:

1. Starts with the cursor 0, or with the next it stored last.
2. For each content id of the page, records the delisting (storage section 16), in one atomic step per content id under its lock.
3. Stores next durably, only after every delisting of the page is durable.
4. Asks again at once while more is set, and otherwise after a pause.

A provider SHOULD ask at least every five minutes. Recording a delisting twice changes nothing, so a provider that loses its cursor starts again at 0.

The hub answers a provider id it does not know with an empty page whose next equals the cursor and whose more is 0, so that the endpoint does not tell which provider ids the hub works with. It SHOULD send `Cache-Control: no-store`.

Version 1 has no relisting. An entry, once in a list, stays. A provider records each delisting for good (storage section 16), so it never accepts those bytes again. Section 14 lists this as an open question.

The hub's own hosted provider learns of delistings from inside the hub, without this request.

### 7.2 How a viewer learns delistings

Storage section 16 requires the hub to tell viewers which objects are delisted wherever it serves a manifest or a derivation that lists them. The hub's API for the app is outside this document, but it MUST do so this way:

- Every answer that carries a manifest or a derivation also carries the content ids among its entries that the hub delisted, as of the moment it answers. A viewer MUST NOT display those objects, and deletes its cached copies (storage section 16).
- The hub MAY instead stop serving the post.

A viewer learns of a delisting only when it fetches the manifest or derivation from the hub again. So a viewer SHOULD fetch a post from the hub again before it displays cached objects of it that it last checked more than 24 hours ago.

A provider's answer tells a viewer nothing about delisting: a provider answers 404 for a delisted object exactly as for an absent one (section 8.4), and a viewer trusts no provider answer anyway.

Rejected alternatives:

- A public list of every delisted content id that viewers fetch. It would hand anyone the address of every delisted object, harmful content included, for fetching from a provider that ignores delisting. The per-provider list of section 7.1 limits each list to content ids that its provider held or was meant to hold.
- A query by content id from the viewer. It tells the hub which objects each viewer holds.

The delisted content ids in the hub's answer are not signed. A network attacker that changes them can hide a delisting, which is the same as replaying an older answer (storage section 4, "Freshness"), or invent one, which hides content as blocking the fetch would.

### 7.3 The gap: the delist list is not signed

Version 1 has no signed delisting notice (storage section 20, question 3). So nothing authenticates a delist page but TLS. This is the one place where the HTTP binding relies on TLS for a security property, against the plan's rule that no security property depends on TLS.

An attacker who can change the answers between the hub and a provider can:

- Add content ids. The provider stops serving those objects and deletes them, for every viewer and for good, since a delisting is permanent at the provider. The creator cannot store those bytes at that provider again.
- Remove content ids, or replay an older page. The provider keeps serving delisted objects.

An attacker who can only read the answers learns which delisted content ids a provider held.

Until a signed notice exists:

- A provider MUST fetch its delist list over HTTPS and validate the hub's certificate.
- The hub's hosted provider takes its delistings from inside the hub, so this gap does not touch it.

A signed notice, when version 1's question 3 is answered, would carry the same content ids in the same page, in a new page version, and would close the gap without changing this request.

Rejected alternatives for version 1:

- The hub pushes delistings to providers. The provider would have to accept an unsigned request that deletes objects from anyone who can reach it, which is worse than a pull over TLS.
- A signature over the page with an existing hub key. That is a new signed structure, which question 3 leaves to a revision of the storage protocol.

### 7.4 Who may read a provider's list

The request is not authenticated. The provider identity key signs nothing in version 1, so a provider cannot prove that it is the provider it names. Anyone who knows a provider id can read its list.

What that reveals: the content ids that the hub delisted among the objects of that provider. Anyone who saw the posts knew those content ids already. What is new is the fact of the delisting. A provider that follows this document no longer serves those objects. One that ignores delisting serves them anyway, to anyone who knows the content ids.

Section 14 lists provider authentication as an open question.

## 8. Download

### 8.1 The request

```
GET {base}/v1/objects/{content id}
HEAD {base}/v1/objects/{content id}
```

The content id is in text form. A path segment that is not 66 lowercase hex digits gives `malformed`, an algorithm byte other than `0x01` gives `unsupported_algorithm`.

A download is not authenticated. A provider MUST NOT require credentials, cookies or any other identifying header for it, and MUST NOT set cookies. A client SHOULD send no cookies, no credentials and a `User-Agent` that names the app and its version only.

`HEAD` answers with the headers of `GET` and no body. The app uses it after `grant_in_use` (section 5.5).

### 8.2 Ranges

A client MAY ask for one range of the object with a `Range` header of RFC 9110 section 14.2, for example to resume an interrupted download. It feeds the bytes of each range in order into one running hash, and uses no byte before the whole object has verified (storage section 5.4).

A provider:

- MUST support `bytes=first-last` and `bytes=first-`, and SHOULD support `bytes=-suffix`.
- Shortens a range whose last byte is past the end of the object to end at its last byte, as RFC 9110 says.
- Answers `416` with `range_not_satisfiable` and `Content-Range: bytes */{size}` for a range that starts at or after the end of the object, or a suffix of 0 bytes.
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
| `Cross-Origin-Resource-Policy` | `cross-origin` |

The last four keep a browser from running an object as a page, and let a web app fetch it. The stored media type is a hint for other software (storage section 10.3). Storage section 7.1 keeps every media type code away from types such as `text/html`.

If the object stops being live while the provider sends it, because it expired or was delisted, the provider stops sending at once (storage section 10.4) and ends the answer early: it closes the connection in HTTP/1.1 and resets the stream in HTTP/2 and HTTP/3. The client receives fewer bytes than the size and gets `size_mismatch` by storage section 5.3.

A provider MUST NOT redirect a download. A client MUST NOT follow a redirect from a provider, and treats it as a failure of that location. A redirect would hand the viewer's address to a party that no location names (section 11).

### 8.4 Decision: one answer for every object that is not served

A provider answers 404 with `not_found` for every content id it does not serve: one it never had, one that expired or was deleted, one that is delisted, and one whose upload has not made it servable yet (storage section 10.3). The answer is the same in each case, byte for byte apart from the `Date` header.

Why:

- A viewer cannot trust the reason anyway: a provider or a network attacker can claim any reason. The viewer's response is the same in each case: try the next location.
- A different answer for a delisted object would let anyone ask any provider which content ids the hub delisted.
- A provider forgets an object once it has deleted it (storage section 10.4). It cannot say "expired" without keeping a record of every object it ever held.

Rejected alternatives: 410 for an expired object, and 451 for a delisted one. Both need the records above and give the answers above to anyone who asks.

### 8.5 Decision: no HTTP caching

Objects are immutable: the bytes under a content id never change. But they stop being served: an expired object within an hour, a delisted one at once (storage section 10.4). So a provider sends `Cache-Control: no-store`.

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

Every error answer has a problem details body of RFC 9457, media type `application/problem+json`, with these members:

- `type`: `about:blank`.
- `title`: the reason phrase of the status.
- `status`: the status code.
- `code`: one of the codes below. It is an extension member in the sense of RFC 9457: a lowercase ASCII letter followed by lowercase letters, digits and `_`, at most 32 bytes.
- `detail`: optional, text for a human.

A client decides by the status and the `code` only. It reads at most 4 KiB of an error body, and treats an error body it cannot parse, or a `code` it does not know, as a failure of the status alone. Error answers are not signed: a network attacker can change any of them (section 4.1).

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
| `grant_in_use` | 409 | an upload whose grant id has a record (storage section 10.3, step 4) |
| `reservation_lost` | 409 | an upload whose reservation was removed while it ran |
| `range_not_satisfiable` | 416 | a range that starts at or after the end of the object (section 8.2) |
| `size_mismatch` | 422 | a `Content-Length` other than the grant's size, or uploaded bytes of another size |
| `hash_mismatch` | 422 | uploaded bytes with another hash than the grant's content id |

Codes of this document:

| Code | Status | When |
|---|---|---|
| `missing_grant` | 400 | an upload without a `Whitespace-Grant` header |
| `account_not_served` | 403 | an upload for an account the provider does not store for (section 10) |
| `unknown_protocol_version` | 404 | a path under a protocol version the provider does not speak |
| `method_not_allowed` | 405 | a method the path does not take; the answer carries `Allow` |
| `request_timeout` | 408 | an upload that sent no byte for too long (section 5.6) |
| `length_required` | 411 | an upload without `Content-Length` |
| `too_large` | 413 | an upload above the provider's max object size, or a lease batch above its limits |
| `unsupported_media_type` | 415 | a body with another `Content-Type` than the endpoint takes, if the provider checks it |
| `rate_limited` | 429 | a request over one of the provider's limits (section 10); the answer carries `Retry-After` |
| `provider_failure` | 500 | a failure of the provider's own storage, such as its disk or database; sending again may succeed |
| `unavailable` | 503 | the provider is not ready, overloaded or shutting down; the answer SHOULD carry `Retry-After` |

The hub's delist endpoint uses the same codes: `malformed` for a bad cursor or provider id, `rate_limited` and `unavailable`.

The codes `manifest_mismatch`, `unknown_source` and `lease_mismatch` are never sent over HTTP. They are the results of checks that a viewer or the hub makes on what it received. A refusal inside a lease batch answer (section 6.3) uses the codes of this section without a status.

Why 403 for `delisted` and not 451: a delisting can follow a scan as well as a legal request (storage section 16), and its reason is the hub's to give.

## 10. Abuse limits

A provider MAY limit:

- requests per client address, on every endpoint;
- concurrent uploads per account and per device key, which the grant names, and per client address;
- bytes stored or uploaded per account in a period;
- concurrent downloads and bandwidth per client address;
- lease batches per client address.

It answers a request over a limit with `rate_limited` and a `Retry-After` header, and an overload with `unavailable`. A provider MAY refuse uploads for accounts it does not store for, for example a self-hosted provider that serves only its operator's accounts, with `account_not_served`. Its operator then tells the hub, which stops issuing grants for other accounts to it.

A provider MUST apply its limits only by refusing, and never by a false protocol answer:

- It MUST NOT answer 404 to a download it refuses for a limit. A viewer would take the object for absent at that location.
- It MUST NOT report an object absent in a lease acknowledgement to shed load. It refuses the lease, or the batch, with `rate_limited` or `unavailable`, and the hub sends it again.
- It SHOULD check upload limits before it reserves the grant id (section 5.3), so that a refusal leaves the grant usable.

A client that gets `rate_limited` or `unavailable` waits at least as long as `Retry-After` says, or a few seconds if it says nothing, and backs off on each repeat. A viewer MAY try the next location at once instead.

## 11. What a provider operator sees

The plan accepts that the operator of a self-hosted provider sees the addresses of people who load media from it (plan, "Storage providers"). In full, an operator sees:

- From each download: the client's IP address, the time, the content id, the range, and the headers the client sends, such as `User-Agent`.
- From each upload: the uploader's IP address and the time, and from the grant the account id, the key id of the device key that asked for it, the content id, the size and the media type.
- From each lease: the account id, the manifest id it serves (its reference), the content ids it keeps and how long.
- From the delist list: which of its objects the hub delisted.

Together: a lease names the manifest whose objects it keeps, and manifests are public with their posts, so an operator can tell which post each address looked at, and which account posted what from which address.

What limits it:

- A viewer's app sends nothing that names the viewer: no cookies, no credentials, no account id, and a `User-Agent` that names only the app and its version (section 8.1).
- No redirects (section 8.3), so no party but the location the viewer chose sees the request.
- The app's proxy option, which the plan describes, fetches objects through the hub's proxy, so that the provider sees the proxy's address instead of the viewer's. It changes nothing in this document: the proxy is a client like any other, and the viewer checks every byte against its content id.

A provider SHOULD keep request logs with client addresses only as long as it needs them to run and defend the service, and SHOULD publish how long that is.

## 12. Test vectors

The file `crates/ws-protocol/tests/vectors/storage-http-v1.json` holds machine-readable test vectors for the bodies and the header of this document. As for the storage vectors, they decide when this document and the reference implementation disagree, and the reference tests check every vector and regenerate the file on each change.

The file is JSON with these members. Each case has a `name`, a `description` and `expected`: either `{"result": "error", "code": ...}`, or `{"result": "ok", "contents": ...}` with every parsed field. Byte fields are hex and content ids are in text form.

- `lease_batches`: `bytes` of a lease batch. The contents list the envelopes, their lease ids and the extensions. The envelopes of the valid case are real leases, signed with the key `hub-grant` of the storage vectors.
- `lease_batch_answers`: `bytes` of an answer, and `batch`: the name of the lease batch case it answers, or `null`. If `batch` is set, parse the answer, then run the checks after parsing of section 6.3 against that batch.
- `provider_descriptions`: `bytes` of a description.
- `delist_pages`: `bytes` of a page, and `after`: the cursor it answers, or `null`. If `after` is set, run the cursor check of section 7.1.
- `grant_headers`: the `value` of a `Whitespace-Grant` header. The contents give the envelope it carries.
- `problem_codes`: a `code`, valid or not.

The command that regenerates the file is in its `regenerate` member:

```sh
WS_PROTOCOL_WRITE_VECTORS=1 cargo test -p ws-protocol --test http_vectors
```

The vectors cover the bodies, not the behaviour of a provider. The conformance suite of the plan tests a running provider over HTTP.

## 13. What the reference provider still needs

This section is informative. The provider in this repository implements storage sections 10.3 to 17 without HTTP. Before it can serve this API it needs:

1. A durable place for the delist cursor (section 7.1). Without one, a provider starts at cursor 0 after each restart, which is correct but fetches the whole list again.
2. A check of the grant's account before the reservation, for `account_not_served` (section 10). Today the account is readable only from an upload that has already reserved the grant id, so a refusal costs a reservation and its release.
3. Per-account accounting of stored bytes, for quotas, and a count of concurrent uploads per account that holds across processes (section 10).
4. Opening an object for an open-ended or suffix range without knowing its size first (section 8.2). Today the HTTP layer opens the object once to learn its size and again with the range.

It needs nothing new for uploads, leases, downloads, delisting or the error mapping of section 9: a protocol refusal maps to its code, a failure of storage to `provider_failure`, and a request before restart recovery to `unavailable`.

## 14. Open questions

These are undecided. None of them blocks version 1 of this binding.

1. Large uploads on slow links. An upload must finish within its grant's validity, at most 3900 seconds after it was issued (section 5.1). At 1 Mbit/s that is about 465 MiB, far below the 4 GiB limit for originals. Raising it needs a longer grant lifetime or resumable uploads, and resumable uploads need the storage protocol to say how a reservation survives a connection. Storage section 20, question 14, covers the lifetime.
2. A signed delisting notice (storage section 20, question 3). It would close the gap of section 7.3. Constraints this document puts on it: it carries a list of content ids that a provider can apply in order, with a cursor, so that it fits the page of section 7.1 in a new page version.
3. Relisting. Version 1 cannot undo a delisting at a provider, and a delisted content id can never be stored there again (section 7.1). A relisting would need its own entry in the list and a change to storage section 16.
4. Provider authentication. The provider identity key signs nothing, so the description is unauthenticated and anyone can read any provider's delist list (sections 3.2 and 7.4). A signed description, and requests signed by the provider identity key with the hub as audience, would close both. Storage section 20, question 7, asks for the same key to sign receipts.
5. How the hub pushes delistings to viewers that hold cached objects, instead of waiting for the next fetch (section 7.2).
6. Whether providers should serve objects to web viewers through a stricter origin policy than `Access-Control-Allow-Origin: *`.
7. The limits in sections 5.6, 6.1 and 7.1, the 60-second idle timeout and the five-minute delist poll need checking against real use before version 1 is frozen.
