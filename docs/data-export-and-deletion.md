# Data export and account deletion

This page says what a person can get out of the hub, what happens when they delete their account, and what the hub still holds afterwards. It describes what the code does today. The rules and the reasons behind them are in the module READMEs it links to.

## What a person gets

A person can download everything the hub holds about their account in one file, the account export. The app asks for it with a request signed by one of the account's devices. The hub answers with the file at once, as a stream. It never stores the file.

The file is JSON Lines: one JSON object per line. The first line names the format, the account, the hub and the time of the export. Then come the records, grouped by module, and a last line that counts them. A file without that last line is incomplete. It holds:

- **Identity**: the account id, its root key, every device key with its certificate as the person's device signed it, every revocation and sign-out, and the requests the hub still remembers to refuse replays.
- **Profiles**: the profile (handle, display name, bio, when it was created and changed), when the handle last changed, and the handles held for the account after it gave them up.
- **Social**: the accounts the person follows and the accounts that follow them, newest first. Deleted accounts are left out.
- **Posts**: every post as the person signed it, with the hub's publication record and times, and the publication request the hub stored with it. A deleted post shows its id, its times and its request, without the content.

The file shows the hub's records at the moment the export started. A change made while it downloads is not in it.

Limits: one export per account at a time, at most four on the whole hub at once, and 15 minutes per export. There is no daily limit.

The format, version 1, is described in [`crates/modules/identity/README.md`](../crates/modules/identity/README.md) and the README of each module.

## What deletion removes

A person deletes their account with their root key, the key that created the account. A device alone cannot do it, so someone who steals a phone cannot delete its owner's account. The deletion names the hub and is valid for five minutes after it is signed.

The deletion takes effect at once. There is no waiting period and no undo.

From the moment the hub accepts the deletion:

- no route shows the account's profile, posts or follows;
- the hub refuses every request signed by any of the account's devices;
- nobody can follow the account or add anything to it.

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
| The account's handle, linked to no account | So nobody can take the handle right away and pretend to be the person | 30 days after the deletion, or less for a handle the person had already given up. After that anyone can take it, and the profile changes that follow remove the row, as for any hold that ended |

Nothing else stays in the hub's database. A test fills every module with an account's data, deletes the account and searches every column of every table for anything that still points to it. It finds only the rows in this table.

## When something goes wrong

- If the hub crashes before the deletion is recorded, nothing changed and the person can send it again.
- Once it is recorded, the account is deleted for every route, even if the hub crashes right after. The background work starts again after a restart.
- A background step that fails is retried. After 20 failures, which takes about nine hours, it stops and the deletion stays not complete. The data stays hidden but stored until an operator fixes the cause and starts the step again. The operator must watch for this.
- If an export of the account is running, the deletion waits up to five seconds and then refuses with `account_busy`. The person can send a new deletion when the export is done.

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
- **Log retention.** The hub's logs do not contain account ids from the deletion and export code, but other log lines and the logs of the hosting provider are not covered here. How long logs are kept is not decided.
- **Messaging.** There is no messaging yet. When it comes, it must decide what a deletion does to messages the person sent to others.
- **Media and hosted storage.** Images and videos are not on the hub yet. The media module will have to join both the export and the deletion.

## Decisions to confirm

- The root key alone can delete an account, and a device cannot.
- No waiting period and no undo.
- A handle stays reserved for nobody for 30 days.
- The account id and the device key ids stay for good.
- At most four exports at once on the hub, one per account, 15 minutes each.
- A failed background step stops after 20 tries and needs an operator.
