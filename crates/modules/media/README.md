# ws-media

The media module: upload grants, media manifests and the leases that keep their objects at the hub's hosted storage provider, in the Postgres schema `media`. It implements the hub side of [the storage protocol](../../../docs/protocol/storage.md) for the hub's own provider. The module depends on no other module crate and reads no other module's tables. It reads key standing and the hub clock through the `KeyDirectory` of ws-core, which the identity module implements, and reaches the provider through its own `HostedStorage` trait, which `ProviderStorage` implements over a `ws_storage::Provider` in the same process. It implements `ManifestRecords` of ws-core as `MediaRecords`, for the posts module later.

The crate docs (`cargo doc -p ws-media --open`) hold the full rules, and the store's module docs the locks. This file is the short version.

## Routes

Every answer carries `Cache-Control: no-store`, so a deleted manifest stops being served at once.

| Route | Signed | Does | Answers |
|---|---|---|---|
| `POST /media/grants` | yes | Signs an upload grant for the caller | 200, 400, 401, 409, 410, 413, 429, 503 |
| `PUT /media/manifests/{manifest_id}` | yes | Registers a manifest of the caller | 201 accepted, 200 accepted before, 400, 401, 403, 409, 410, 413, 422, 503 |
| `GET /media/manifests/{manifest_id}` | yes | A manifest of the caller, its receipt and its objects | 200, 400, 401, 404, 413, 503 |
| `DELETE /media/manifests/{manifest_id}` | yes | Deletes a manifest of the caller | 204, 400, 401, 404, 410, 413, 503 |

The hub authorizes `GET` and `DELETE` only for the creating account. Any other account gets the same 404 as for a manifest id the hub never accepted, from the same lookup, and an unsigned request gets 401. DELETE checks ownership before acquiring the manifest's advisory lock. A foreign or unknown manifest ID returns `manifest_not_found` without acquiring that lock.

What this does not hide. An observer who can read the application messages can learn content ids from grant requests and uploads and the signed manifest envelope from registration. A provider serves any available object to a requester who knows its content id. The gate controls what the hub serves. Confidentiality of unpublished media is outside this version's application-layer guarantees. No security property depends on TLS. Application-layer confidentiality for unpublished media is open work, see "Not here yet".

Bodies. Envelopes are base64url without padding, content ids and manifest ids 66 lowercase hex digits, account ids 32, provider ids 64 and grant ids 32. Times are seconds since the Unix epoch.

- `POST /media/grants` takes `{"content_id", "size", "media_type", "role"}` with the codes of sections 7.1 and 7.2, and answers `{"grant", "grant_id", "provider_id", "base_url", "expires_at"}`. The app uploads to `base_url` by [the HTTP binding](../../../docs/protocol/storage-http.md).
- `PUT /media/manifests/{manifest_id}` takes `{"manifest": "<envelope>"}` and answers `{"manifest_id", "received_at", "expires_at"}`, with `expires_at` null for a manifest that does not expire. A 201 also has `Location: /media/manifests/{manifest_id}`.
- `GET /media/manifests/{manifest_id}`: `{"manifest_id", "account", "manifest", "received_at", "expires_at", "objects": [{"content_id", "size", "media_type", "role", "locations": [{"provider_id", "base_url"}], "lost", "unconfirmed"}]}`. `lost` means the latest recorded acknowledgement reported the object absent. When the latest acknowledgement reports it present, the hub uses the greatest acknowledged retention deadline recorded for the manifest. The object is `unconfirmed` and has no location once the hub clock reaches that deadline. A lost object has no location either. The JSON receipt is for creator workflow. A viewer must obtain a hub-signed or directory-signed receipt before checking the signer's standing.

Rate limit classes of `ws-api`: `POST /media/grants` is `media_grant`, limited per client and per account: the limit of 64 unexpired grants per account, each at least 900 seconds long, bounds the grants issued, and the account budget also bounds the requests the module refuses. `PUT` and `DELETE /media/manifests/{manifest_id}` are `media_manifest` and `GET` is `account_read`, limited per client and per account. The routes of the hosted provider under `/hosted-storage` are outside the layer and keep the provider's own limits. See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers and the reasons.

## Refusals

Every refusal is an RFC 9457 problem with a stable `code`. Missing-object, size-mismatch, and hash-mismatch responses list the affected content ids in `objects`, in the manifest's order, so the app knows which to upload again. `unsupported_location`, `media_type_not_supported` and the refusals of the scan list the entries at fault the same way.

| Status | Codes |
|---|---|
| 400 | `malformed`, `over_limit`, `unknown_version`, `unknown_critical_extension`, `unsupported_algorithm`, `wrong_structure_type`, `unknown_media_type`, `manifest_id_mismatch` |
| 403 | `wrong_signer`, `bad_signature`, `wrong_account` |
| 404 | `manifest_not_found` |
| 409 | `objects_missing`, `storage_full`, `manifest_deleted`. `storage_full` answers a grant whose object would pass the account's byte limit (an object a live hold of the account already charges adds nothing), and a registration whose lease the provider refused for that limit |
| 410 | `account_deleted`: the caller's account was deleted while the request ran. A request signed after the deletion fails earlier, at the signature check, because the account's device keys are gone |
| 422 | `not_yet_valid`, `expired`, `unsupported_location`, `size_mismatch`, `hash_mismatch`, `media_type_not_supported`, and the refusals of the scan: `image_type_mismatch`, `image_over_limit`, `image_truncated`, `image_trailing_data`, `image_malformed`, `image_unsupported_orientation`, `image_location_metadata`, `image_personal_metadata` (see "Scanning") |
| 429 | `rate_limited`: the account is at its concurrent-upload limit or its unexpired-grant limit. The response includes `Retry-After`. |
| 503 | `hosted_storage_off`, `unavailable` with `Retry-After: 5` |

The codes of section 18 of the storage protocol keep their names, and so do `rate_limited` of the binding and `wrong_account` of the post protocol. `manifest_id_mismatch`, `unsupported_location`, `objects_missing`, `storage_full`, `manifest_deleted`, `manifest_not_found`, `account_deleted`, `hosted_storage_off`, `media_type_not_supported` and the `image_` codes are the module's own.

## Registering a manifest

In this order (section 8 of the storage protocol):

1. Without a lock: the hub verifies the manifest against its record of the signing key at the hub clock, checks that every entry lists no location or only the hosted provider, asks the provider whether it serves every object at its size, and then fetches, verifies and scans every object it holds no verdict for (gate steps 1 to 3, see "Scanning"). A content id names exact bytes, so a verdict for a content id, size and media type holds for every later entry with the same three, while the scanner stays the same.
2. It takes the manifest id's lock. A manifest id it has a row for is a retry. An authenticated retry of a known manifest returns its original receipt, or `manifest_deleted` if its account deleted it. The hub verifies the envelope and its account against the recorded acceptance first (`wrong_signer`, `wrong_account`), and runs no time check, so a retry after the age of a story has passed gets the same answer.
3. It signs one lease for all objects (a manifest has at most 64, a lease may list 2048), to the story's expiry time or for one term, and delivers it on the condition that every listed object is present. The in-process provider applies the lease only when every listed object is present at the atomic lease decision. An `objects_missing` refusal from this decision leaves existing holds unchanged and creates no holds. A subsequent loss can make an object unavailable after that decision. A refusal for the account's byte limit gives `storage_full`, and the provider changed nothing. Otherwise the hub checks the acknowledgement (gate step 4).
4. It takes the shared lock of the signing key, then reads and stores the receipt time from the hub clock, after every acknowledgement arrived.
5. It verifies the manifest again at the receipt time and records it.

A revocation of the signing key either committed before step 4, so the hub sees it and refuses, or waits for the key until the registration commits and then reads the clock, so its R is at or after the receipt time. The store's module docs give the whole argument and the lock order.

Registration and renewal hold the exclusive manifest lock while awaiting the in-process provider. Both wait before taking the hub clock lock. A retry takes the exclusive manifest lock and the shared signing-key lock, then verifies against the recorded receipt time. A renewal takes the exclusive manifest lock, delivers the lease if due, then takes the hub clock lock before updating media rows.

### What a registration can leave behind

For a new registration, the hub fetches, verifies and scans the objects it has no kept verdict for. It then sends one lease for the intended retention. The in-process provider applies the lease only when every listed object is present at the atomic lease decision. An `objects_missing` refusal from this decision leaves existing holds unchanged and creates no holds. A subsequent loss can make an object unavailable after that decision. If the provider applies a lease and the hub later refuses or fails to record the registration, the resulting holds can remain chargeable through the applied lease's deadline plus provider clock skew.

That is the orphan-hold policy, and these are its invariants:

- A registration refused before step 3 delivers no lease and leaves no hold. A refusal in step 3 (`objects_missing`, `storage_full`) leaves no hold either: the provider applied nothing.
- A registration that fails after the provider applied its lease, from a revocation that commits during step 3, a story that became too old, a database failure, or an answer that never reached the hub, leaves the holds that lease created. The hub keeps no record of that lease and never renews it, because renewal reads only recorded manifests. The holds stay chargeable through the lease's deadline plus the provider's clock skew of 300 seconds, at most one term, and then the provider releases them. A retry of the same registration delivers a new lease, which replaces nothing and raises the holds' retain until again.
- The conditional lease is an operation of the in-process provider only. The protocol and its HTTP binding have no such operation. A remote provider over HTTP applies a lease to every listed content id, present or not, so a registration refused for a missing object would leave holds on the present objects through that lease's deadline plus skew. The hub talks to no remote provider yet. A short preliminary lease can limit the holds left by an initial missing-object result. A later ordinary lease can still apply when an object disappears between deliveries.

Every answer that acts on a hub clock reading stores that reading first: a refusal in step 1, a read that finds a story expired, and a read that withholds a location because the acknowledged retention passed. So a story that the hub once found expired stays expired when the system clock goes back, also across a restart.

## Leases and deletion

- A story's lease keeps its objects until the story's expiry time and is never renewed (section 17).
- A manifest without an expiry time gets a lease of the configured term, renewed while the manifest is live: not deleted, and its signing key not revoked at or before its receipt time. The renewal worker starts attempting renewal before the current lease ends, with scheduling margin for polling, backlog and failed attempts. The binary calls `renew_leases` every ten minutes. Each lease has a next attempt time of its own: one hour before half the term remains after a complete renewal, so a two-day lease is first tried more than a day before it ends, as section 10.4 asks. A pass reads every due lease in pages of 256, earliest first.
- A failed attempt counts against the lease and moves its next attempt a backoff later (10 minutes, doubling up to an hour), apart from its retain until, so leases that keep failing never hold back the others. Renewal transactions for a manifest run one at a time. If a transaction ends before recording its outcome, a later failure update applies only if the attempt counter still matches.
- A complete renewal schedules its next attempt from the effective acknowledged retain-until. After the operator lowers the term, a renewal that would not extend the stored lease delivers nothing and schedules its next attempt from the stored retain until, unless an object of the manifest is lost. While a manifest has a lost object, renewal remains eligible even if the current term would leave retention unchanged. The worker schedules retries with a backoff capped at one hour. Polling, backlog, downtime, and unsuccessful deliveries can delay the next successful presence check.
- A renewal whose acknowledgement reports objects absent still records the new lease, which the provider applied to every listed content id. It marks those objects lost, the read names no location for them, and the next attempt comes after the same backoff. An accepted renewal that finds the file missing reports the object absent and reconciles the missing generation. A renewal refused for quota changes no attachment. After the creator uploads a missing object under a new grant, renewal restores its location once the provider confirms that the replacement bytes are available. A replacement adds zero projected bytes while a live sized hold of the account covers it, or when an equivalent pending upload already counts. The `lost` flag can outlast both. The grant check counts the replacement as new bytes once neither a live sized hold nor an equivalent pending upload covers it.
- Deleting a manifest stops future renewals. It shortens no lease the provider already applied: the provider stops serving the objects after every lease and upload hold that keeps them ends, including clock skew, and removes the bytes through cleanup. The hub records the greatest lease deadline whose acknowledgement it successfully stored, which can reflect an older, longer term than the last renewal's. The provider continues to honor every applied lease and upload hold through its deadline plus clock skew, including a lease whose acknowledgement the hub failed to record.
- An object that another live manifest names, of any account, stays, because that manifest's leases keep being renewed. The provider charges an object to every account whose lease or upload hold keeps it, and stops charging an account once its own holds end. The provider admits a new account hold only if it fits within the account's byte limit, including pending uploads and reserved capacity for absent objects. A registration whose lease the provider refuses for that limit gets `storage_full`.

This needs a change to the storage protocol, see "Protocol change" below.

## Account deletion

The module handles `identity.account_deleted`. Its handler removes every row that names the account: the account's manifests in `media.manifests`, each with its `media.manifest_objects` and `media.leases` rows, and its grants in `media.grants`. `media.scanned_objects` names no account and stays, because other manifests may name the same bytes. The events the module published name the account, and the outbox removes them when the erasure finishes.

Before it removes the grant rows, the handler ends the account at the hosted provider (`ws_storage::end_account`, rule 6 in the docs of `ws_storage::state::postgres`):

- It puts the account on the provider's list of ended accounts. While the account is listed, the provider refuses every lease of the account with `account_not_served`, ordinary or conditional, also one the hub signed before the deletion that arrives late, and every new upload under a grant of the account. The provider's sweep removes the entry once it reads a time 4200 seconds after the reading of the first sweep that found the entry: by then the provider refuses any lease signed before the deletion as expired. With the default sweep interval of 300 seconds that is 70 to 80 minutes after the erasure, and longer while the provider does not sweep, as while `ws-api` is down or hosted storage is off on a database that holds provider state.
- It revokes every grant of the account the hub has a row for. An upload under a revoked grant is refused with `account_not_served`, also one that was already running. The hub keeps a grant's row until its expires at plus twice the clock skew, so every grant a provider may still accept is found.
- It ends every upload hold and lease hold of the account and removes the account from the provider's rows, so the account's usage is zero.
- An object that no other account holds stops being served at once, and the next sweep removes its bytes. An object another account holds stays served and charged to that account.

The handler runs in the worker, on the hub's database. It works on the provider's rows, not through the provider, so it needs neither `ws-api` nor hosted storage to be running. With hosted storage off, and no provider state in the database, there is nothing to end and the handler removes the module's rows. With `ws-api` down, or hosted storage off on a database that holds provider state, the rows are gone at once and the bytes go at the provider's first sweep after `ws-api` starts again with hosted storage on. Each step removes what is left, so the dispatcher's retries are safe.

A registration or a renewal can be in flight when the erasure runs: the hub signed its lease before the deletion and delivers it after. The provider refuses that lease with `account_not_served`, so it leaves no hold. A registration maps the refusal to 410 `account_deleted`. A renewal stops the manifest's renewals and records no loss, because the objects were not lost: the account is gone.

A grant, a registration and a manifest deletion hold the account's standing, shared, until they commit, and refuse a deleted account with `account_deleted`. So each either commits before the deletion, and the handler finds its rows, or writes nothing.

The hub runs only its own provider. A provider the hub does not run learns nothing of the deletion: it keeps the account's objects until their leases end, because the hub stops renewing them. Telling such providers is open work, see "Not here yet".

### Object availability as the hub reports it

These are the invariants of the `locations`, `lost` and `unconfirmed` fields of a read:

- The hub names the hosted provider as a location for an object only while its latest recorded acknowledgement for the manifest reported the object present and the hub clock is before the greatest acknowledged retention deadline recorded for the manifest. The provider keeps the object at least until then plus its clock skew, so a named location is never one the provider may already have dropped for retention reasons. A file loss reaches the manifest read when a renewal acknowledgement reporting absence is successfully recorded. Stories have no renewals, and an attempted renewal can fail, so a read can name a location whose file is gone until its retention deadline.
- `lost` means the latest recorded acknowledgement reported the object absent. When the latest acknowledgement reports it present, the hub uses the greatest acknowledged retention deadline recorded for the manifest. The object is `unconfirmed` and has no location once the hub clock reaches that deadline. An object reported absent has `lost` set, even after that deadline passes.
- A read that withholds a location because the retention passed stores the hub clock reading first, so a system clock set back later never restores it.
- While a manifest has a lost object, renewal remains eligible even if the current term would leave retention unchanged. The worker schedules retries with a backoff capped at one hour. Polling, backlog, downtime, and unsuccessful deliveries can delay the next successful presence check.

What this cannot guarantee: an object the hub names can still be missing when a viewer fetches it, if the provider lost the file after its latest acknowledgement. The provider answers 404 for it then. The read marks it lost only once a renewal acknowledgement reporting it absent is successfully recorded; stories have no renewals, and an attempted renewal can fail.

## Settings

The binary reads them, see the top-level README for the whole list. Hosted storage runs when `WS_STORAGE_DIR`, `WS_STORAGE_PROVIDER_ID`, `WS_STORAGE_BASE_URL` and `WS_HUB_GRANT_KEY_SEED` are set. When no setting of this table other than `WS_HUB_GRANT_KEY_SEED` is set, hosted storage is off, and all four media routes return 503 `hosted_storage_off` for otherwise valid requests. When any setting of this table other than `WS_HUB_GRANT_KEY_SEED` is set and one of those four is missing, the hub refuses to start, names the first missing one and lists all four. `WS_HUB_GRANT_KEY_SEED` alone does not turn hosted storage on: the key directory certifies the grant key also without hosted storage.

| Variable | Default | Meaning |
|---|---|---|
| `WS_STORAGE_DIR` | none | The directory of the filesystem backend. Run one hosted provider process per storage database and its bound filesystem directory. Startup rejects another process or a mismatched directory for that state. Startup automatically binds an empty database to an empty backend, and existing unbound storage requires validated adoption before recovery: run `ws-api --adopt-storage` once, see the top-level README. |
| `WS_STORAGE_PROVIDER_ID` | none | The provider id, 64 lowercase hex digits. |
| `WS_STORAGE_BASE_URL` | none | The provider's public base URL, by section 3 of the binding. Must be an HTTP or HTTPS base URL ending in `/hosted-storage`, without credentials, a query, a fragment or a trailing slash. |
| `WS_HUB_GRANT_KEY_SEED` | none | The seed of the hub grant key, 64 lowercase hex digits. A secret. The same key needs a certificate for the grant role, which the hub checks at start and the key directory serves. |
| `WS_HUB_RETIRED_GRANT_KEY` | none | The ML-DSA-65 verification key of the hub grant key used before the current one, after a rotation, as `ws-api --print-grant-key` prints it: base64url without padding. Public. Set it together with `WS_HUB_GRANT_KEY_ROTATED_AT`, or neither. A hub key certificate must retire it at that time. |
| `WS_HUB_GRANT_KEY_ROTATED_AT` | none | When the retired grant key stopped signing, in seconds since the Unix epoch. |
| `WS_STORAGE_MAX_ACCOUNT_BYTES` | 10737418240 (10 GiB) | The most bytes one account may store, uploads in progress included. At least 1. |
| `WS_STORAGE_MAX_UPLOADS` | 8 | The most uploads one account may run at once, 1 to 1024. |
| `WS_STORAGE_SWEEP_INTERVAL_SECS` | 300 | How often the provider sweeps, 1 to 600, so that a deletion falls well inside the hour the protocol allows. |
| `WS_STORAGE_METER_INTERVAL_SECS` | 300 | How often the provider hands the bytes it stored and served to the costs module, 1 to 3600. See `crates/modules/costs/README.md`. |
| `WS_STORAGE_METER_LOCK_TIMEOUT_MS` | 3000 | How long a metering step may hold account standings, 100 to 4000. See `crates/modules/costs/README.md`. |
| `WS_STORAGE_METER_READ_TIMEOUT_MS` | 30000 | How long a metering step may read the provider's holds, 100 to 600000. See `crates/modules/costs/README.md`. |
| `WS_MEDIA_LEASE_DAYS` | 7 | The lease term of a manifest without an expiry time, 2 to 365 days. |

The defaults are proposals for the owner to confirm. 10 GiB holds a few thousand full-size photos per account; 8 uploads at once lets an app send a post of several photos in parallel. Seven days keeps the work of renewal low (one lease per manifest every three and a half days) and bounds how long a deleted post's objects stay.

The grant lifetime is not a setting: the time to upload the object at 1 Mbit/s plus a minute, at least 15 minutes and at most the protocol's hour.

Grant issuance has a limit of its own, apart from upload admission: an account holds at most 64 grants that have not expired by the hub clock with the clock skew, counted under a lock of the account. The background task periodically removes grants that have expired by the hub clock plus the allowed skew, including while hosted storage is disabled.

Rotating the hub grant key. Certify the new key for the grant role and the old key as retired at the time T it stops signing, with `ws-rootkey certify`. Start the hub with those certificates, the new signing seed, the retired key's ML-DSA-65 verification key and T. They go in `WS_HUB_GRANT_KEY_SEED`, `WS_HUB_RETIRED_GRANT_KEY` and `WS_HUB_GRANT_KEY_ROTATED_AT`. To get the verification key, run `ws-api --print-grant-key` with the old seed in `WS_HUB_GRANT_KEY_SEED` before the rotation; it prints the key and exits without starting the server. The hosted provider keeps accepting what the old key signed through the cut-offs of section 12: grants and leases until 3900 seconds after the rotation, delist pages until 900 seconds after it. As every provider does, it stops accepting the old key once its certificates end, so no cut-off is later than the latest valid until of the old key's certificates that the hub loaded at start, plus 300 seconds. The hub signs every new grant and lease with the new key. The retired key must differ from the current one. The hub refuses to start hosted storage if no certificate retires the old key at T, if a certificate revokes it, or if a certificate retires the new key, so the hosted provider's cut-offs are the ones every provider takes from the certificates (section 6.4 of the directory protocol). After the cut-offs, remove both settings.

## Scanning

Step 3 of the publish gate (section 8 of the storage protocol): the hub scans every object a manifest lists before it sends the lease. `src/scan.rs` holds the scanner and its bounds, `scan_objects` in `src/store.rs` the steps.

**What a scan is.** The hub scans by media type, for every role alike: original, rendition, preview, HLS playlist and segment, and roles it does not know, since section 8 makes no exception. An entry of type JPEG, PNG or WebP is fetched from the hosted provider (the only provider; another location is still `unsupported_location`), verified against its content id and size (section 5.3), and inspected by `ws-imaging` as the type the entry declares, which is the type a viewer decodes it as (section 7.1). The scanner runs with the default limits of `ws-imaging` (64 MiB of input, 16384 pixels on a side, 2^26 pixels, 512 MiB of decoder memory, one frame, 64 KiB of metadata), whose README gives the reason for each. Every object must pass. Any other type, video, AVIF, HEIC and codes the protocol does not know, is refused with `media_type_not_supported` and the entries in `objects`, before anything is fetched. An image that the provider serves at a size larger than the scanner reads is refused with `image_over_limit` without a fetch, so its hash is not checked.

A refusal of the scanner refuses the manifest. Its code is the scanner's code with `image_` in front, `unsupported_type` aside, which the hub never meets, because it refuses AVIF and HEIC before the scan; were it met, the image would be refused as `image_malformed`. A refusal `ws-imaging` adds later is refused as `image_malformed` too, and a test of the codes `ws-imaging` documents fails until someone decides its code. The detail says what to fix, and the problem names no byte of the file:

| Code | The composer fixes it by |
|---|---|
| `image_type_mismatch` | uploading an image of the declared type |
| `image_over_limit` | staying within the limits above, and sending a still image: animation is refused |
| `image_truncated` | uploading the whole file |
| `image_trailing_data` | removing what follows the image |
| `image_malformed` | encoding again as baseline JPEG, PNG or WebP. A progressive JPEG is refused here |
| `image_unsupported_orientation` | applying the orientation of a PNG or WebP to its pixels |
| `image_location_metadata` | removing GPS data |
| `image_personal_metadata` | removing the metadata `ws-imaging` lists under "Metadata" |

The hub first asks the provider, for every object, whether it serves it and at which size, without reading the bytes. Objects the provider does not serve are refused first (`objects_missing`), then objects it serves with another size (`size_mismatch`); in both cases nothing is fetched or scanned, and no kept verdict is looked up. Only then does it look up the verdict of each object, or fetch and scan it, and answer: other bytes first (`hash_mismatch`), then the scan, with the code of the first object the scan refused, in the manifest's order, and every object refused for that code in `objects`. An object that goes away between the provider's first answer and its fetch is refused with `objects_missing` too.

What the scan does not do: it checks the structure, the limits and the metadata of an image, not what the picture shows. Moderation (`ModerationScanner` in the plan) is open work, see "Not here yet".

**Where the work runs and what it costs.** A registration scans its objects one after the other. For each object without a kept verdict it waits, inside the request, for the turn of its account, of which each account has one. With the turn it starts a task of its own, which looks for a verdict again, waits for one of `SCAN_SLOTS` (2) slots of the process, fetches the object, scans it on a blocking thread (`spawn_blocking`), never on a thread of the async runtime, keeps the verdict and frees the slot and the turn. The task goes on when the request ends, so the place in line belongs to the account, not to the request. So:

- The memory of scanning is bounded by the slots: one scan holds up to 512 MiB that the decoder may use and the 64 MiB input, so two slots hold about 1.2 GiB at most. A task that waits for a slot holds no bytes of its object and no database connection: it fetches only once it has the slot. The time of one scan is bounded by the limits: about 0.3 seconds for a 12-megapixel photo, 4.5 seconds for the largest JPEG `ws-imaging` accepts.
- One account has at most one scan task, waiting or running, however many registrations it sends. Its other registrations wait for its turn in their requests, and hold no slot and no connection while they wait. A request that ends there gives up only that wait: what it waits for is its account's own earlier scan, which goes on. The slots serve the waiting tasks in the order they asked, and each account has at most one task there, so the slots go to the accounts in turn.
- The wait for one object is about (accounts in line) times (scan time) divided by the slots. With two slots, 200 accounts that each keep a 0.33-second file in line make about 33 seconds for each object, and 20 accounts with 4.5-second files about 45 seconds. A registration that ends at the request timeout (`WS_API_REQUEST_TIMEOUT_SECS`, 30 seconds by default, answered with 503) keeps its scan in line, and its retry finds the verdict or waits for that scan, then goes on with the next object. So it completes after a number of retries that grows with the number of accounts in line. The rate limit class `media_manifest` (30 registrations per account in 10 minutes) bounds the work of one account; nothing but `account_creation` (100 accounts per 10 minutes per address) bounds the number of accounts.
- What an operator sees when the line is long: a scan that waited 10 seconds or more for its slot logs the warning `media: a scan waited long for a slot`, with the seconds it waited and the number of scans still waiting, at most once a minute for the process. The line names no account and no object. The clients get 503 at the request timeout and retry.
- A registration takes at most 64 scans. A 12-megapixel photo takes 0.3 to 0.5 seconds, so a registration of 64 such photos can pass the 30-second timeout even on an idle hub and finish on a retry.
- The bounds hold per process. Two `ws-api` processes scan up to twice as much.

While it waits, the client sees nothing but the open request. A story's 300 seconds (section 8, "The age of a story") run across the registration and its retries: when scans wait long enough, retries are refused with `expired`, and the client must sign the story again; the verdicts stay.

**State and convergence.** The module owns the verdicts, in `media.scanned_objects`: one row for each content id, size, media type and scanner version, with the verdict, `accepted` or one of the `image_` codes. `media_type_not_supported` is never kept: the hub answers it before it asks the provider anything. A verdict is a function of those four, so it is kept per object, not per manifest, and reused across manifests and accounts. It names no account and no manifest, and no answer shows it except as the refusal of the caller's own manifest. The hub answers with a kept verdict only about an object the provider serves at this moment at the entry's size, which anyone who knows its content id can fetch and scan: a kept verdict tells nothing that those bytes do not. About an object the provider no longer serves, a kept verdict tells nothing: the answer is `objects_missing`, as for an id nobody uploaded. The time a reuse saves shows that someone registered bytes the provider serves before, but not who. A refused verdict is kept too, so a hostile file is decoded once.

- The same manifest registered twice: the second finds every verdict and scans nothing, then gets the original receipt.
- Two registrations at once: both wait for the account's turn, and the one that gets it second finds the verdict of the first and does not fetch again. A writer of a verdict that another process wrote first writes nothing (`ON CONFLICT DO NOTHING`), since both verdicts are the same.
- A registration cut off after some objects, by a provider failure, the request timeout or a restart: each verdict was kept when its scan ended, so the retry scans only the rest. A restart loses only the scans that were running.

The scanner version is `ws-imaging r<SCANNER_REVISION>` with every field of the limits. A change of the limits, or a raise of `SCANNER_REVISION` for a change of `ws-imaging` that changes any verdict, makes the hub find no verdict and scan again. A manifest the hub accepted stays accepted. Manifests accepted before migration 3 were never scanned. Rows of an older version stay until a migration removes them.

**What the scan yields for later.** Nothing beyond the verdict. `ws-imaging` derives the display hints of posts section 10.4 and a preview with `derive`, which costs the same decode again. This change does not store them: no route or module reads them yet, and their owner and shape belong to the change that serves them, see "Not here yet".

**Failure.** Each failure has one outcome, and none keeps a verdict:

| Failure | Answer | What the app does |
|---|---|---|
| The provider is not ready | 503 `unavailable` with `Retry-After` | Sends the same registration again |
| The provider fails otherwise | 500 | Sends it again later |
| The object is absent, also when it goes away while its scan waits for a slot | 409 `objects_missing`; no verdict | Uploads it again under a new grant |
| The provider holds another size, or more bytes than the entry names: the fetch stops at the first chunk past the entry's size | 422 `size_mismatch` | Signs a manifest with the right size, or uploads again |
| The bytes do not hash to the content id | 422 `hash_mismatch` | Uploads again |
| The scanner refuses | 422 with the `image_` code; the verdict is kept | Fixes the image, uploads it as a new object and signs a new manifest |
| The scanner panics | 500, logged, no verdict | Sends it again; the hub scans again |
| The database fails, or its pool is closed, while a verdict is read or kept | 503 with `Retry-After` and no `code`; no verdict | Sends it again |
| The request times out | 503 at `ws-api`'s timeout; the scan task of the object goes on, waits for its slot if it has none yet, and keeps its verdict | Sends it again |
| The hub restarts or shuts down | The request ends; a scan task that waits is dropped and keeps nothing; a scan that runs on its blocking thread runs to its end, and its verdict is kept only if the task still runs then | Sends it again; the hub scans what it holds no verdict for |

The fetch reads at most the entry's size, which is at most the scanner's 64 MiB input limit, and holds the bytes in memory for the scan. It reserves that size once, before the first byte arrives, so the bytes are never copied as they grow; a reservation that fails answers 500. Only the scan can make the size a fetch takes (`ScanSize`), and only for an entry within the scanner's input limit. The in-process provider reads a local file and has no time bound of its own; the request timeout bounds the request.

**Metering and events.** The fetch is the hub's own read (`Download::unmetered`), so it counts as served bytes for nobody, as the costs module's README already says ("The hub's own check of an upload reads the object too"). The scan publishes no event: nothing would consume one.

### Decisions

These are choices the owner may want different. Each names the alternative we rejected.

1. **The client waits for the scan in the registration request; the scan runs in a task the registration starts.** The client keeps one request open and gets its answer at once for the composer's images. When the line is long, the request ends at the timeout, the task goes on, and the retry finds the verdict. Rejected: a job the worker runs while the registration answers "pending", which needs a state for pending registrations, a route or an event to learn the outcome, and a change to the API and the app, for scans that take a fraction of a second for the composer's images.
2. **Two scan slots per process, as a constant (`SCAN_SLOTS`).** It bounds the memory of scanning at about 1.2 GiB. Rejected: a setting, which can come once an operator needs another number; slots by the number of cores, which would let memory grow with them.
3. **One scan task per account, and its place in line belongs to the account.** A registration waits for its account's turn in the request; the task that has the turn keeps its place at the slots after the request ends. Rejected: refusing a second registration of the same account with `rate_limited` while one scans, which would make two copies of one registration answer differently; and a place at the slots that belongs to the request, which a request gives up at the timeout: past about 20 accounts with 4.5-second files, or about 200 with 0.33-second files, no scan of another account ever started, however often it retried.
4. **Verdicts kept per object, across accounts.** Rejected: verdicts per manifest or per account, which would decode the same bytes again for every manifest, refused files included, and tell nobody anything new.
5. **Refused verdicts are kept.** A hostile file is decoded once. Rejected: keeping only accepted verdicts.
6. **A scanner panic keeps no verdict.** A panic is a defect of the hub, not of the file. Rejected: keeping it as `image_malformed`, which would refuse a valid file for good after a bug.
7. **The scan stays on to the end of the manifest.** The app learns every object the scan refuses for the first reason in one answer. Rejected: stopping at the first refusal, which saves work only for manifests the hub refuses, and whose verdicts are kept anyway.
8. **Every media type but JPEG, PNG and WebP is refused, for every role.** Rejected: passing HLS playlists and segments or previews unscanned, which section 8 forbids.
9. **The scanner version is a revision number with the limits.** Rejected: the crate's version, which the workspace does not raise per crate; a hash of the scanner's code, which no build step computes.
10. **No display hints stored yet**, see above. Rejected: calling `derive` and keeping the hints now, which builds state nobody reads, before the posts change decides the shape.
11. **Many accounts in line make every registration wait longer, and nothing else.** Every account gets its turn at the slots, and the wait grows with the number of accounts in line. Rejected: a scan budget per account in pixels or seconds, which an attacker with many accounts stays under and which needs state per account; refusing early with 503 when the line is long, with which an honest registration makes no progress either; and a registration that answers "pending" with a job in the worker, which needs the state, the route and the client change that decision 1 rejects.
12. **Migration 3 drops `checked_objects` in the same release that stops reading it.** While a deploy runs, a hub process that still runs the old binary looks for that table on every registration, logs a database error and answers 503 with `Retry-After` until it restarts with the new binary. Rejected: dropping the table one release later, which keeps a table that no code writes for a release, to spare registrations during the minutes of a deploy.

## Protocol change

Sections 8 (publish gate step 4), 9.2, 10.4 and question 4 of section 20 of the storage protocol said that a manifest without an expiry time gets a lease without end. Such a lease can never be shortened in version 1, so its objects could never leave the provider, not after the post is deleted, and not after the account is deleted, which the product plan requires ("A storage provider deletes an object once no live reference to it remains"). The change allows a lease with an end that the hub renews while the manifest is live, and says what follows for deletion.

A lease with an end also changes what publication promises. The changed text says so:

- Section 9.2: "Before serving a derivation, the hub MUST fetch, verify and scan each listed object and receive a present acknowledgement from each listed provider for a lease covering that object at least until the manifest expires. For a manifest without an expiry time, that lease may have no end or an end the hub renews while it serves the derivation."
- Section 10.4, the failure bullet: "Initial lease acknowledgements protect publication against failed initial delivery. For a finite lease, missed renewals can still make an already published object unavailable." The hub's own text in section 10.4 adds that other leases and upload holds can still keep the objects of a lease that ended.
- Section 17.3, the table of retention reasons: a highlight's lease has no end, or an end the hub renews while it keeps the highlight.
- Section 17.5, the row on dropped or delayed leases: renewals that keep failing until a finite lease ends make the object unavailable.
- Question 4 of section 20: "If the hub gives these leases an end and stops renewing them at deletion, the last such lease ends at the greatest deadline of the applied leases. Other leases and upload holds can retain the same bytes, and provider skew and cleanup still apply."

The HTTP binding's section 13 says how the hosted provider counts stored bytes: an account pays for an object while its own upload hold or one of its leases keeps it. The provider admits a new account hold with a known size only if it fits within the account's byte limit, including pending uploads. A lease on an absent object can record retention before the provider knows the object's size. When an upload would attach those bytes, the provider admits the resulting live charges together with the attachment. If a resulting charge exceeds an account's limit, the upload is refused and the object remains absent. The uploader then gets `rate_limited`, as for any upload over a byte limit. Section 10 of the binding adds the `storage_full` refusal of a lease.

## Not here yet

- Posts with media. The posts module still refuses them; it does not read manifests yet.
- Scanning of video, AVIF and HEIC, which the hub refuses with `media_type_not_supported`, and moderation of what an image shows. See "Scanning".
- Display hints and previews from the scan (posts section 10.4).
- A sweep of `media.scanned_objects`. Its rows are never removed: rows of an older scanner version stay, and so do rows of objects the provider no longer holds, which outlive the objects and the accounts that uploaded them. One account can add about 3 rows a second (64 objects in each of the 30 registrations `media_manifest` allows in 10 minutes), and many accounts together as many as the slots scan, hundreds a second for small images. A row of an object that is gone tells nobody anything, since the hub answers a kept verdict only about an object the provider serves, so the cost is space. The open work is a sweep that removes the verdicts of objects the provider no longer holds, and those of older scanner versions.
- A viewer endpoint for published manifests, and a hub-signed receipt for it. The JSON receipt is for creator workflow. A viewer must obtain a hub-signed or directory-signed receipt before checking the signer's standing (section 12 of the storage protocol); for the manifest of a post the publication record carries it.
- Repair of lost objects by the hub. The hub has no second copy, so the creator uploads a lost object again.
- Application-layer confidentiality for unpublished media. An observer who can read the application messages can learn content ids from grant requests and uploads and the signed manifest envelope from registration. A provider serves any available object to a requester who knows its content id. The gate controls what the hub serves. Confidentiality of unpublished media is outside this version's application-layer guarantees. Closing that needs encryption at the application layer, which is an owner decision.
- Providers other than the hosted one, and the hub delist feed (binding section 7.1). An entry that lists another provider is refused with `unsupported_location`.
- Derivations, thumbnails, video handling and usage metering.
- Grant revocation: a grant stays valid until it expires, also after the device key that asked for it is revoked. The provider checks only the grant. Only the deletion of an account revokes grants, those of that account at the hosted provider.
- Telling a provider the hub does not run that an account was deleted. Such a provider keeps the account's objects until their leases end.

## Events

| Topic | Payload |
|---|---|
| `media.manifest_registered` | `manifest_id`, `account` |
| `media.manifest_deleted` | `manifest_id`, `account` |

A retry, a second deletion, and a refused or failed request publish nothing.

Each event names its account in `ws_core.event_accounts`, so the erasure of a deleted account removes it. Migration 2 records the account of every event stored before the outbox kept that table.

## Tests

- `src/tests/concurrency.rs`: the races, ordered with test hooks and lock waits, never with sleeps: two copies of one registration, a registration against a revocation in both orders and with R equal to and after the receipt time, a registration against a deletion in both orders, an object lost between its check and the lease, a deletion during a registration and a deletion by another account that never wait for the lock, a renewal against a deletion in both orders, two renewal passes at once with a delivered and with a failed lease, and a failure noted late that must not undo a later renewal. And account deletion: a deletion that waits for a registration and for a manifest deletion, a grant, a registration and a manifest deletion that wait for a deletion and are refused, and an erasure that waits for a renewal.
- `src/tests/renewal.rs`: a full page of failing leases followed by a healthy one, and a pass over several pages.
- `src/tests/scan.rs`: the bounds and the convergence of scanning, with a scanner that counts the scans that run and holds each until the test lets it go: more scans asked for than there are slots never run more at once, an account's second registration waits for its turn while another account takes the free slot, a manifest registered twice and two registrations of one manifest at once scan each object once, a registration cut off after two of three objects scans only the third on retry, a scan whose request went away keeps its verdict and its slot until it ends, a scanner panic keeps no verdict and frees its turn, a scan whose request ended while it waited for a slot keeps its verdict with no request alive and the retry scans nothing, thirty registrations of one account at once run one scan task, a registration of four objects behind six accounts that each keep a scan in line at one slot, dropped after four scans and sent again, completes within (4 times 7) / 4 + 1 = 8 attempts where a place held by the request never completed, a failed fetch, an object gone while its scan waited, a failed write of the verdict and a closed pool each free the turn and the slot, and the order of the answers: a kept refusal or acceptance of an object that is gone answers `objects_missing`, an entry above the scanner's input limit is `objects_missing` until the provider serves it and `image_over_limit` after, unfetched, and an absent object comes before a refused one, also when it goes away between the provider's answer and the fetch. And the table of verdicts keeps and reads back every verdict the code can give. And the scanner's version: a scanner of another version finds no verdict, scans again and keeps a second row, and a pinned table of small images made in the test, one for each verdict the hub can keep, holds the verdicts of `ImageScanner`; when one changes, the test says to raise `SCANNER_REVISION`. `src/scan.rs` and `src/hosted.rs` test the gate's bookkeeping, the verdict texts, the types the hub scans, that a change of any limit changes the scanner's version, that every refusal `ws-imaging` documents and returns maps to the code this README's table names and every such code is a verdict the store keeps, a fetch that stops at the first chunk past its size, that a fetch reserves its size once and fails without an abort when it cannot, and that a fetch size is at most the scanner's input limit.
- `tests/routes.rs`: the routes, every refusal, and the boundaries: grant lifetime, the byte and upload limits, the role's size limit, `not_yet_valid`, the age of a story, and a story's expiry time, each at the boundary and one step either side.
- `tests/leases.rs`: the one lease at registration, the renewal boundary with its margin, a two-day lease that becomes due between ticks, a story that is never renewed, an object two manifests share, revocations, a provider that loses an object or is not ready, an object that becomes unconfirmed when renewals fail across its acknowledged retain until, a registration refused with `storage_full`, a registration refused for a missing object that applies no lease, a lower term after a restart that defers the renewal, a lower term that keeps rechecking a lost object until its bytes are back, and a system clock set back after a read found an object unconfirmed.
- `tests/provider.rs`: the same module with a real `ws_storage::Provider`: grant, upload, registration, deletion, and the provider's sweep once the last lease ended, a shared object and what each account is charged, a story, the provider enforcing the limits, a renewal at the old term plus 299 and plus 300 seconds with and without a restart, a restart after the retention deadline, grants that compete at upload admission, the reclaim of expired grants, a two-object manifest whose provider loses one file and gets it back by a new upload, a lease over the byte limit that refuses the registration, a replacement grant at the exact byte limit after a loss, a registration refused for a missing object that charges nothing, and the holds of a lease the hub failed to record, which end with that lease. And the erasure of a deleted account: its rows gone, its objects no longer served and their bytes swept, its unused grant refused, and another account's copy of the same bytes kept and charged; an erasure with hosted storage off; a registration and a renewal whose lease is delivered after the erasure, which leave nothing at the provider; and a lease refused for an ended account, which stops the renewal without a loss and refuses a registration with `account_deleted`, also for bytes another account keeps. And the scan with the real scanner: a manifest of a JPEG, a PNG and a PNG preview that registers; each refusal of the scanner with its code (a file that is no image, a declared type that does not match, an image too wide, an animation, GPS data, an author's name, a cut file, trailing bytes and a progressive JPEG); the first refusal setting the code; a video and an AVIF refused before any fetch; an absent object and a wrong size, refused unscanned; an image larger than the scanner reads that nobody uploaded, answered `objects_missing`; and one verdict for the same bytes in two accounts, with another verdict for another declared type.

The tests need Postgres at `DATABASE_URL`. `tests/common` stands in for the request verifier, the key directory and the provider, and its `PassScanner`, which accepts everything, stands in for the scanner in the tests of everything but the scan. `tests/common/images.rs` builds the test images in code or takes them from the fixtures of `ws-imaging`. The tests in `bins/ws-api` run the routes with the real identity module and a real provider.
