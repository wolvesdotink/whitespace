# ws-identity

The identity module: accounts, device keys, revocations, the verification of signed requests for every other module, account deletion and the account export. It is the hub's half of `docs/protocol/identity.md`.

The crate docs (`cargo doc -p ws-identity --open`) hold the full rules, the error codes and the lock order. This file covers account deletion and the export bundle, which other modules and other implementations need to know.

## Routes for deletion and export

| Route | Signed | Answers |
|---|---|---|
| `POST /identity/accounts/{account}/deletion` | no, the body holds a deletion signed by the root key | 202 recorded, 200 deleted before, 400, 403, 404, 409, 422 |
| `GET /identity/accounts/{account}/deletion` | no | 200 deleted, 400, 404 `not_deleted` |
| `GET /identity/accounts/{account}/export` | yes, by a device key of this account | 200 bundle, 400, 401, 403, 409, 410, 429 |

The routes for an account's keys, certificates, revocations and sign-outs answer 410 `account_deleted` for a deleted account. A request signed by a key of a deleted account gets 401 `wrong_signer`, like a key the hub never knew.

## Account deletion

**Who.** The account's root key signs an account deletion, structure type 21 (section 9.5 of the identity protocol). It names the account and this hub, and is valid for 300 seconds on each side of its signing time. A device key cannot delete an account, so a stolen phone cannot end its owner's account. A person who lost every device still holds the root key and can delete.

**When.** At once. There is no delay and no way to cancel. Only the root key can ask, a delay would keep data the person asked to remove, and a cancel would need another root-key statement for little gain.

**A retry.** A deletion for an account the hub already deleted answers 200 with the same `deleted_at`, whoever signed it, because the hub no longer has the root key to check it. The body says whether the cleanup is `complete`.

**What happens.** One transaction locks the account, then its device keys, then reads the hub clock, and:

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

**Who and how often.** The account itself, with a request signed by any of its device keys for its own account id. One export per account runs at a time (409 `export_in_progress`), and the hub runs at most four at once (429 `export_busy`). There is no other limit: each export costs a signed request and runs with bounded memory.

**Delivery.** The answer to the request is the bundle, streamed as JSON Lines (`application/x-ndjson`), with `Cache-Control: no-store`. It is never stored on the hub. An export may run for 15 minutes; one that takes longer ends without its end line.

**Snapshot.** The bundle shows the hub's records as they were when the export started: one `REPEATABLE READ` transaction reads every section. A change made during the export is not in the bundle. A deletion of the account waits while an export runs and gives 409 `account_busy` after 5 seconds; sign a new deletion and send it when the export ended.

**Memory and locks.** Each module reads its rows in pages of at most 100, and the lines pass through a channel of 64 lines, so a slow reader slows the export down instead of filling memory. The export holds a shared lock on the account row, which only a deletion waits for, and takes no other row locks. Plain reads in Postgres wait for no writer.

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
