# ws-media

The media module: upload grants, media manifests and the leases that keep their objects at the hub's hosted storage provider, in the Postgres schema `media`. It implements the hub side of [the storage protocol](../../../docs/protocol/storage.md) for the hub's own provider. The module depends on no other module crate and reads no other module's tables. It reads key standing and the hub clock through the `KeyDirectory` of ws-core, which the identity module implements, and reaches the provider through its own `HostedStorage` trait, which `ProviderStorage` implements over a `ws_storage::Provider` in the same process. It implements `ManifestRecords` of ws-core as `MediaRecords`, for the posts module later.

The crate docs (`cargo doc -p ws-media --open`) hold the full rules, and the store's module docs the locks. This file is the short version.

## Routes

Every answer carries `Cache-Control: no-store`, so a deleted manifest stops being served at once.

| Route | Signed | Does | Answers |
|---|---|---|---|
| `POST /media/grants` | yes | Signs an upload grant for the caller | 200, 400, 401, 409, 413, 429, 503 |
| `PUT /media/manifests/{manifest_id}` | yes | Registers a manifest of the caller | 201 accepted, 200 accepted before, 400, 401, 403, 409, 413, 422, 503 |
| `GET /media/manifests/{manifest_id}` | no | The manifest, its receipt and its objects | 200, 400, 404 |
| `DELETE /media/manifests/{manifest_id}` | yes | Deletes a manifest of the caller | 204, 400, 401, 404, 413 |

Bodies. Envelopes are base64url without padding, content ids and manifest ids 66 lowercase hex digits, account ids 32, provider ids 64 and grant ids 32. Times are seconds since the Unix epoch.

- `POST /media/grants` takes `{"content_id", "size", "media_type", "role"}` with the codes of sections 7.1 and 7.2, and answers `{"grant", "grant_id", "provider_id", "base_url", "expires_at"}`. The app uploads to `base_url` by [the HTTP binding](../../../docs/protocol/storage-http.md).
- `PUT /media/manifests/{manifest_id}` takes `{"manifest": "<envelope>"}` and answers `{"manifest_id", "received_at", "expires_at"}`, with `expires_at` null for a manifest that does not expire. A 201 also has `Location: /media/manifests/{manifest_id}`.
- `GET /media/manifests/{manifest_id}`: `{"manifest_id", "account", "manifest", "received_at", "expires_at", "objects": [{"content_id", "size", "media_type", "role", "locations": [{"provider_id", "base_url"}]}]}`.

## Refusals

Every refusal is an RFC 9457 problem with a stable `code`. A refusal about some objects also lists their content ids in `objects`, in the manifest's order, so the app knows which to upload again.

| Status | Codes |
|---|---|
| 400 | `malformed`, `over_limit`, `unknown_version`, `unknown_critical_extension`, `unsupported_algorithm`, `wrong_structure_type`, `unknown_media_type`, `manifest_id_mismatch` |
| 403 | `wrong_signer`, `bad_signature`, `wrong_account` |
| 404 | `manifest_not_found` |
| 409 | `objects_missing`, `storage_full`, `manifest_deleted` |
| 422 | `not_yet_valid`, `expired`, `unsupported_location`, `size_mismatch`, `hash_mismatch` |
| 429 | `rate_limited`, with `Retry-After: 5` |
| 503 | `hosted_storage_off`, `unavailable` with `Retry-After: 5` |

The codes of section 18 of the storage protocol keep their names, and so do `rate_limited` of the binding and `wrong_account` of the post protocol. `manifest_id_mismatch`, `unsupported_location`, `objects_missing`, `storage_full`, `manifest_deleted`, `manifest_not_found` and `hosted_storage_off` are the module's own.

## Registering a manifest

In this order (section 8 of the storage protocol):

1. Without a lock: the hub verifies the manifest against its record of the signing key at the hub clock, checks that every entry lists no location or only the hosted provider, and fetches and verifies every object it has not verified before (gate steps 1 and 2). A content id names exact bytes, so a verified content id and size stays verified.
2. It takes the manifest id's lock. A manifest id it has a row for is a retry: the first receipt if the manifest still verifies with its recorded receipt time and is not deleted, else the first refusal.
3. It signs one lease for all objects (a manifest has at most 64, a lease may list 2048), delivers it, and checks the acknowledgement (gate step 4). An object reported absent refuses the manifest with `objects_missing`.
4. It takes the shared lock of the signing key, then reads and stores the receipt time from the hub clock, after every acknowledgement arrived.
5. It verifies the manifest again at the receipt time and records it.

A revocation of the signing key either committed before step 4, so the hub sees it and refuses, or waits for the key until the registration commits and then reads the clock, so its R is at or after the receipt time. The store's module docs give the whole argument and the lock order.

## Leases and deletion

- A story's lease keeps its objects until the story's expiry time and is never renewed (section 17).
- A manifest without an expiry time gets a lease of the configured term. The binary calls `renew_leases` every ten minutes, which renews each lease once less than half the term remains, while the manifest is live: not deleted, and its signing key not revoked at or before its receipt time. With the shortest term of two days that is at least a day before the lease ends, as section 10.4 asks.
- A deletion stops the renewals. The hub never signs a lease for a manifest after its deletion committed. The objects leave hosted storage once the leases of every manifest that names them ended: the provider stops serving an object at its latest retain until plus 300 seconds, or the end of the six-hour upload hold if that is later, and deletes the bytes within an hour after. A renewal sets a full term, so with the default term of seven days a deleted manifest's objects are gone at most seven days, five minutes, one sweep interval and an hour after the deletion.
- An object that another live manifest names, of any account, stays, because that manifest's leases keep being renewed. The hub counts nothing: the provider decides by the latest lease alone.

This needs a change to the storage protocol, see "Protocol change" below.

## Settings

The binary reads them. All four of the first group must be set for hosted storage to run. With none of them, the hub starts with hosted storage off: grant and registration answer `hosted_storage_off`. With only some of them, the hub refuses to start and names the missing ones.

| Variable | Default | Meaning |
|---|---|---|
| `WS_STORAGE_DIR` | none | The directory of the filesystem backend. One hub process per directory. |
| `WS_STORAGE_PROVIDER_ID` | none | The provider id, 64 lowercase hex digits. |
| `WS_STORAGE_BASE_URL` | none | The provider's public base URL, ending in `/hosted-storage`, by section 3 of the binding. |
| `WS_HUB_GRANT_KEY_SEED` | none | The seed of the hub grant key, 64 lowercase hex digits. A secret. |
| `WS_STORAGE_MAX_ACCOUNT_BYTES` | 10737418240 (10 GiB) | The most bytes one account may store, uploads in progress included. At least 1. |
| `WS_STORAGE_MAX_UPLOADS` | 8 | The most uploads one account may run at once, 1 to 1024. |
| `WS_STORAGE_SWEEP_INTERVAL_SECS` | 300 | How often the provider sweeps, 1 to 600, so that a deletion falls well inside the hour the protocol allows. |
| `WS_MEDIA_LEASE_DAYS` | 7 | The lease term of a manifest without an expiry time, 2 to 365 days. |

The defaults are proposals for the owner to confirm. 10 GiB holds a few thousand full-size photos per account; 8 uploads at once lets an app send a post of several photos in parallel. Seven days keeps the work of renewal low (one lease per manifest every three and a half days) and bounds how long a deleted post's objects stay.

The grant lifetime is not a setting: the time to upload the object at 1 Mbit/s plus a minute, at least 15 minutes and at most the protocol's hour.

## Protocol change

Sections 8 (publish gate step 4), 9.2, 10.4 and question 4 of section 20 of the storage protocol said that a manifest without an expiry time gets a lease without end. Such a lease can never be shortened in version 1, so its objects could never leave the provider, not after the post is deleted, and not after the account is deleted, which the product plan requires ("A storage provider deletes an object once no live reference to it remains"). The change allows a lease with an end that the hub renews while the manifest is live, and says what follows for deletion.

## Not here yet

- Scanning, step 3 of the publish gate. The hub fetches and verifies every object and scans none. Section 8 requires a scan before the hub publishes a manifest, so a scanner must exist before posts name manifests. The posts module still refuses posts with media.
- Providers other than the hosted one, and the hub delist feed (binding section 7.1). An entry that lists another provider is refused with `unsupported_location`.
- Derivations, thumbnails, video handling, moderation and usage metering.
- Grant revocation: a grant stays valid until it expires, also after the device key that asked for it is revoked. The provider checks only the grant.

## Events

| Topic | Payload |
|---|---|
| `media.manifest_registered` | `manifest_id`, `account` |
| `media.manifest_deleted` | `manifest_id`, `account` |

A retry, a second deletion, and a refused or failed request publish nothing.

## Tests

- `src/tests/concurrency.rs`: the races, ordered with test hooks and lock waits, never with sleeps: two copies of one registration, a registration against a revocation in both orders and with R equal to and after the receipt time, a registration against a deletion in both orders, an object lost between its check and the lease, and a renewal against a deletion in both orders.
- `tests/routes.rs`: the routes, every refusal, and the boundaries: grant lifetime, the byte and upload limits, the role's size limit, `not_yet_valid`, the age of a story, and a story's expiry time, each at the boundary and one step either side.
- `tests/leases.rs`: the lease at registration, the renewal boundary, a story that is never renewed, an object two manifests share, revocations, and a provider that loses an object or is not ready.
- `tests/provider.rs`: the same module with a real `ws_storage::Provider`: grant, upload, registration, deletion, and the provider's sweep once the last lease ended, a shared object, a story, and the provider enforcing the limits.

The tests need Postgres at `DATABASE_URL`. `tests/common` stands in for the request verifier, the key directory and the provider. The tests in `bins/ws-api` run the routes with the real identity module and a real provider.
