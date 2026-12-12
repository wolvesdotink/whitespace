# Data export and account deletion

This page says what a person can get out of the hub, what happens when they delete their account, and what the hub still holds afterwards. It describes what the code does today. The rules and the reasons behind them are in the module READMEs it links to.

## What a person gets

A person can download the identity, profile, social and post records listed below; the bundle excludes internal outbox history and social counters and positions. The app asks for the account export with a request signed by one of the account's devices. The hub answers at once, as a stream, and never stores the file.

The hub encrypts the bundle for the requesting device and binds it to the signed export request. The request names a fresh encryption key (ML-KEM-1024) that only that device holds. The hub signs a header with its directory key that names the account, the request and that key, and seals the bundle in chunks. The device checks the header with the hub root key it already knows, decrypts the chunks, and accepts the file only if the stream ends with the chunk marked last. Nobody on the network path can read the file or change it unnoticed, with or without TLS. Section 10.9 of the [identity protocol](protocol/identity.md) gives the details. The TypeScript client checks only the framing and hands the sealed bytes to the caller; the app must open them with the Rust code in `ws-protocol` before it uses any of it.

Inside, the file is JSON Lines: one JSON object per line. The first line names the format, the account, the hub and the time of the export. Then come the records, grouped by module, and a last line that counts them. A file without that last line, or whose count does not match, is incomplete. It holds:

- **Identity**: the account id, its root key, its device certificates as signed by the account's root key, every revocation and sign-out, and the requests the hub still remembers to refuse replays.
- **Profiles**: the profile (handle, display name, bio, when it was created and changed), when the handle last changed, and the handles held for the account after it gave them up.
- **Social**: the accounts the person follows and the accounts that follow them, newest first. Deleted accounts are left out.
- **Posts**: every post as the person signed it, with the hub's publication record and times, and the publication request the hub stored with it. A deleted post shows its id, its times and its request, without the content.

What the file leaves out, and why:

| Record | In the file | Why |
|---|---|---|
| Past outbox messages (`ws_core.events` payloads and their deliveries) | No | They are internal messages between modules. Each repeats a change that the file already shows as a record, and they are deleted once delivered for a deleted account |
| The person's follower and following counts | No | They are the lengths of the two lists in the file |
| The positions that order each follow list | No | They are ordering numbers inside the hub's tables. The lists come newest first instead |

The file shows the hub's records at the moment the export started. A change made while it downloads is not in it.

Limits: one export per account at a time (409 `export_in_progress`), and at most four running at once across every process of the hub (429 `export_busy`); when all four are busy, a second export of the same account also gets 429. An export may take 15 minutes from the moment the hub accepted the request, locks and writing included; a longer one ends without its last chunk. There is no daily limit. Without a configured directory key the hub refuses exports with 503 `export_unavailable`.

The format, version 1, is described in [`crates/modules/identity/README.md`](../crates/modules/identity/README.md) and the README of each module.

## What deletion removes

A person deletes their account with their root key, the key that created the account. A device alone cannot do it, so someone who steals a phone cannot delete its owner's account. The deletion names the hub and is valid for five minutes after it is signed.

The deletion takes effect at once. There is no waiting period and no undo.

From the moment the hub accepts the deletion:

- The hub stops returning the account's profile, posts and follows to new origin requests when deletion commits; a previously cached profile can still be served until its freshness expires.
- Requests signed by any of the account's former devices are refused, normally with 401 `wrong_signer`.
- Nobody can follow the account or add anything to it.

A profile found by a public read may be stored by a cache only if the cache asks the hub again before each use (`Cache-Control: public, no-cache`). Answers cached before this rule, with a lifetime of 60 seconds, can be served until that lifetime ends. The posts and social reads are never cached (`no-store`).

Then each module removes its data in the background:

- **Identity**: the root key, every device key and certificate, every revocation and sign-out, and the remembered requests.
- **Profiles**: the profile and everything linked to the account.
- **Social**: every follow of and to the account, in both directions. The counts of the other accounts go down to match.
- **Posts**: every post, its publication record and request, and the ids of deleted posts.

When every module is done, the hub also deletes its own internal messages about the account, and the deletion status shows `complete`. Anyone can look up that status by account id.

## What stays, and for how long

| What | Why | How long |
|---|---|---|
| The account id and the time of the deletion | So the hub never gives the same id to someone else, and can say that the id was deleted | For good |
| The ids of the account's device keys, without the account | So the hub never accepts these keys again for any account | For good |
| The account's handle, linked to no account | So nobody can take the handle right away and pretend to be the person | A current handle becomes an unassigned hold for 30 days from profile cleanup; a previously held handle keeps its existing deadline, and expired rows can remain until a later profile write sweeps them. |

The retained identifiers and times can still be linked using previously observed certificates, directory statements or handle information. Other accounts' own text and aggregate ordering positions remain. The database test checks selected fixture identifiers and encodings in SQL-visible base tables.

## When something goes wrong

- If the hub crashes before the deletion is recorded, nothing changed and the person can send it again.
- Once it is recorded, the account is deleted for every route, even if the hub crashes right after. The background work starts again after a restart.
- A background step that fails is retried. With the default settings, a delivery stops after 20 failed attempts, with about eight hours of scheduled backoff plus handler runtime and dispatcher delays. The deletion then stays not complete, and the data stays hidden but stored until an operator fixes the cause and starts the step again, as the next section shows. The operator must watch for this.
- If an export of the account is running, the deletion waits up to five seconds and then refuses with 409 `account_busy`, and nothing changes. The person can send a newly signed deletion when the export is done.
- An export that fails, runs past its deadline or loses its reader ends without its last chunk, and the hub releases its slot and locks at once. The device sees an incomplete export and can ask again.

## Recovering a stopped background step

A background step is a delivery of the outbox: one event and one handler. List the deliveries that stopped:

```sql
-- Dead deliveries, oldest first.
SELECT event_id, handler, attempts, last_error, updated_at
FROM ws_core.deliveries
WHERE status = 'dead'
ORDER BY updated_at;
```

`last_error` names the kind of failure and, for a database error, its SQLSTATE; it never quotes the data. After fixing the cause, identify the delivery by event ID and handler, reset its attempt count, set its next attempt time to now, and return it to `pending`. Bind the event ID as `$1` and the handler as `$2`, for example with `\bind` in psql:

```sql
-- Start one dead delivery again.
UPDATE ws_core.deliveries
SET status = 'pending', attempts = 0, next_attempt_at = now(), updated_at = now()
WHERE event_id = $1 AND handler = $2 AND status = 'dead';
```

The statement changes exactly one row, or none if the delivery is not dead. A running dispatcher picks the delivery up at its next poll, and the deletion turns `complete` once every delivery of the account is done. The test `an_operator_restarts_a_dead_delivery` in `crates/ws-core/tests/outbox.rs` runs both statements from this page.

## Where it is implemented

| Part | Where |
|---|---|
| The signed deletion request | Section 9.5 of [`docs/protocol/identity.md`](protocol/identity.md) |
| Deletion, export route, format | [`crates/modules/identity`](../crates/modules/identity/README.md) |
| The sealed export: header, sealing and opening | Section 10.9 of [`docs/protocol/identity.md`](protocol/identity.md), `crates/ws-protocol/src/identity/export.rs` |
| The hub directory key settings | `bins/ws-api/src/config.rs`, `bins/ws-api/src/export_signer.rs` |
| Profiles: removal and export | [`crates/modules/profiles`](../crates/modules/profiles/README.md) |
| Social: removal and export | [`crates/modules/social`](../crates/modules/social/README.md) |
| Posts: removal and export | [`crates/modules/posts`](../crates/modules/posts/README.md) |
| Waiting until every module is done | `crates/ws-core/src/erasure.rs` |
| The interfaces each module implements | `crates/ws-core/src/export.rs` and `crates/ws-core/src/records.rs` |
| The test that searches the database | `bins/ws-api/tests/deletion.rs` |

A new module, such as media, joins the export by implementing `AccountExport` and joins deletion by handling the `identity.account_deleted` event. Nothing else has to change, and the database test searches its tables without being told about them.

## Open

These are not covered yet:

- **Backups.** A backup taken before a deletion still holds the account's data. How long backups are kept, and what happens to deleted accounts in them, is not decided.
- **Log retention.** Request tracing records route templates, such as `/identity/accounts/{account}/export`, not concrete paths, and database errors are logged by their SQLSTATE and constraint only. Other log lines and the logs of the hosting provider are not covered here. How long logs are kept is not decided.
- **Messaging.** There is no messaging yet. When it comes, it must decide what a deletion does to messages the person sent to others.
- **Media and hosted storage.** Images and videos are not on the hub yet. The media module will have to join both the export and the deletion.

## Decisions to confirm

- The root key alone can delete an account, and a device cannot.
- No waiting period and no undo.
- A handle stays reserved for nobody for 30 days.
- The account id and the device key ids stay for good.
- At most four exports at once on the hub, one per account, 15 minutes each from acceptance. When all four are busy, the hub refuses before it looks at the account, so a second export of the same account gets 429, not 409.
- A failed background step stops after 20 tries and needs an operator.
- The hub directory key signs export headers. Exports are off until the operator configures that key and its certificate.
- Which historical records belong in portability: the file leaves out past outbox messages, the follow counts and the list positions.
- During the rollout of this release, a process of the previous release that publishes an event fails, because the outbox now requires each event to record the accounts it names. Old and new processes should not run side by side.
- A found profile is cached only with revalidation (`no-cache`), so every read of a profile reaches the hub.
