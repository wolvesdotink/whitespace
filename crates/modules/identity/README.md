# ws-identity

The identity module: accounts, device keys, revocations, the verification of signed requests for every other module, account deletion and the account export. It is the hub's half of `docs/protocol/identity.md`.

The crate docs (`cargo doc -p ws-identity --open`) hold the full rules, the error codes and the lock order. This file covers account deletion and the export bundle, which other modules and other implementations need to know.

## Routes for deletion and export

| Route | Signed | Answers |
|---|---|---|
| `POST /identity/accounts/{account}/deletion` | no, the body holds a deletion signed by the root key | 202 recorded, 200 deleted before, 400, 403, 404, 409, 422 |
| `GET /identity/accounts/{account}/deletion` | no | 200 deleted, 400, 404 `not_deleted` |
| `POST /identity/accounts/{account}/export` | yes, by a device key of this account | 200 sealed export, 400, 401, 403, 409, 410, 429, 503 |

The routes for an account's keys, certificates, revocations and sign-outs answer 410 `account_deleted` for a deleted account. A request signed by a key of a deleted account gets 401 `wrong_signer`, like a key the hub never knew.

## Account deletion

**Who.** The account's root key signs an account deletion, structure type 21 (section 9.5 of the identity protocol). It names the account and this hub, and is valid for 300 seconds on each side of its signing time. A device key cannot delete an account, so a stolen phone cannot end its owner's account. A person who lost every device still holds the root key and can delete.

**When.** At once. There is no delay and no way to cancel. Only the root key can ask, a delay would keep data the person asked to remove, and a cancel would need another root-key statement for little gain.

**A retry.** A deletion for an account the hub already deleted answers 200 with the same `deleted_at`, whoever signed it, because the hub no longer has the root key to check it. The body says whether the cleanup is `complete`.

**What happens.** The hub first reads the account's root key and the hub clock without locks and verifies the deletion. A deletion that does not verify is refused without taking or waiting for any lock. A deletion that verified but expired stores the clock reading it acted on, so a clock set back cannot accept it later. Then one transaction, under a lock timeout of 5 seconds, locks the account, confirms that the root key is still the one it verified with, locks the device keys, reads the hub clock, and:

1. records the account in `deleted_accounts` with the clock reading;
2. copies the key ids into `retired_keys`, without the account;
3. deletes the account's replay records, revocations, device keys and account row, and clears when the id was handed out;
4. publishes `identity.account_deleted` and records the erasure in `ws_core.erasures`.

From the commit on, no route serves the account's data and no request of its keys is accepted. The other modules remove their data in their handlers of the event: profiles, social and posts. Each handler is idempotent. Once every handler is done with every event that names the account, the dispatcher deletes those events too, and the deletion is `complete`.

**What stays.**

| What | Where | Why | How long |
|---|---|---|---|
| The account id | `identity.account_ids`, `identity.deleted_accounts` | The hub must never hand the id out again (section 5.1), and answers 410 and the deletion status from it | For good |
| When the hub deleted it | `identity.deleted_accounts` | The deletion status and its retry answer | For good |
| The key ids of its device keys, without the account | `identity.retired_keys` | A key id is never certified again (section 6) | For good |
| Its handles, held for nobody: the handle in use and any it gave up less than 30 days before | `profiles.handles`, the handle text without the account | No one else can take the handle at once and pass for the person | The hold ends 30 days after the profiles handler ran, or sooner for a handle given up before. Later profile writes remove the row, as for any hold that ended |

Post ids are not kept, deleted ones included: a publication needs an accepted request of the post's account, and the hub accepts no request of a deleted account again (posts section 12.1, identity section 9.5).

**A crash.** The deletion is one transaction: before it commits nothing changed, after it the account is deleted for every route, and the outbox holds the event and the erasure row, so the handlers run after a restart. A handler that crashes is retried. With the default settings, a delivery stops after 20 failed attempts, with about eight hours of scheduled backoff plus handler runtime and dispatcher delays, and is marked `dead`; the data stays hidden but stored, and the deletion stays not `complete`. After fixing the cause, identify the delivery by event ID and handler, reset its attempt count, set its next attempt time to now, and return it to `pending`. The statements are in [`docs/data-export-and-deletion.md`](../../../docs/data-export-and-deletion.md#recovering-a-stopped-background-step), and a test runs them.

## The account export

**Who and how often.** The account itself, with a request signed by any of its device keys for its own account id. One export per account runs at a time (409 `export_in_progress`), and the hub runs at most four at once in all its processes (429 `export_busy`). The four slots are Postgres advisory locks of class `0x69646578`, and the account's own lock is a `FOR NO KEY UPDATE NOWAIT` lock on its row of `identity.account_ids`, so neither can collide with another account. When every slot is taken, the slots decide first: a second export of the same account then also gets 429. There is no daily limit: each export costs a signed request and runs with bounded memory.

**Delivery.** The hub encrypts the bundle for the requesting device and binds it to the signed export request. The request body names a fresh ML-KEM-1024 encapsulation key, `{"recipient_key": "<base64url>"}`. The answer is a sealed export (`application/vnd.whitespace.sealed-export`, `Cache-Control: no-store`), laid out in section 10.9 of the identity protocol: an export header signed by the hub directory key, the certificate of that key by the hub root key, and the bundle in chunks of at most 32 KiB sealed with XChaCha20-Poly1305. The device verifies and decrypts it with `open_sealed_export` of `ws-protocol`, then checks the bundle with `check_bundle` of `ws-core`. It is never stored on the hub. Without a configured directory key (`WS_HUB_ROOT_KEY`, `WS_HUB_DIRECTORY_KEY_SEED`, `WS_HUB_DIRECTORY_KEY_CERTIFICATE` in `ws-api`), the route answers 503 `export_unavailable`.

**Deadline and ending.** An export may take 15 minutes from the moment the route accepted the request: that covers taking the locks and writing the whole bundle. The stream ends with the chunk marked last only when the bundle is complete. When a module fails, the deadline passes or the reader goes away, the hub ends the stream without that chunk, cancels the running query and releases its slot and locks. A device that sees the stream end early knows the export is incomplete.

**Snapshot.** The bundle shows the hub's records as they were when the export started: one `REPEATABLE READ`, read-only transaction reads every section. A change made during the export is not in the bundle. When a row the export locks changed after its snapshot, the hub rolls back and looks again on a new snapshot: a committed deletion answers 410 `account_deleted`, and any other change makes it try again, three tries in all, then 429 `export_busy`. A deletion of the account waits while an export runs and gives 409 `account_busy` after its lock timeout of 5 seconds; sign a new deletion and send it when the export ended. An export holds the account for at most its deadline.

**Memory and locks.** Each module reads its rows in pages of at most 100, and sealed chunks pass through a channel of 8 chunks, so a slow reader slows the export down instead of filling memory. The export holds a slot, its account's export lock and a shared lock on the account row, which only a deletion waits for, and takes no other row locks. Plain reads in Postgres wait for no writer.

**What is in it, and what is not.** The bundle holds the records each module lists in its section: the identity records below, the profile and handles, both follow lists, and every post with its record and request. It leaves out:

- The outbox history: past event payloads in `ws_core.events` and their deliveries. They are internal messages between modules, each one repeats a change the bundle already shows as a record, and the dispatcher deletes them once delivered for a deleted account.
- The follower and following counts, and the positions that order each follow list. The counts are the lengths of the two lists in the bundle. The positions are ordering numbers the hub gives out, which mean nothing outside its tables; the lists come newest first instead.

### Bundle format, version 1

Every line is one JSON object followed by a newline. Ids are lowercase hex, keys and envelopes base64url without padding, times seconds since the Unix epoch by the hub clock.

The first line is the header:

```json
{"type": "header", "format": "whitespace-account-export", "version": 1,
 "account": "<32 hex digits>", "hub": "<64 hex digits: the hub's audience>",
 "exported_at": 1800000000, "sections": ["identity", "profiles", "social", "posts"]}
```

Then one line per record, sections in the order of `sections`:

```json
{"type": "record", "section": "identity", "kind": "device", "data": {...}}
```

The last line is the end line. A bundle without it is incomplete:

```json
{"type": "end", "records": 42}
```

`records` counts the record lines. A reader ignores members and kinds it does not know; a later module adds a section, and a later version of a section may add kinds and members.

### The identity section

| Kind | Data |
|---|---|
| `account` (one) | `account`, `root_key`, `root_key_id`, `recorded_at` (when the hub recorded the root key), `id_issued_at` (when the hub handed out the id) |
| `device` (one per device key, by key id) | `key_id`, `certificate` (the envelope as received), `recorded_at`, `revocation`: `null` or `kind` (`device_revocation` or `sign_out`), `envelope`, `recorded_at` (R) |
| `replay_record` (one per accepted request still remembered) | `key_id`, `nonce`, `expires_at` |

The other sections are described in the README of their module: `crates/modules/profiles`, `crates/modules/social` and `crates/modules/posts`.
