# Data export and account deletion

This page says what a person can get out of the hub, what happens when they delete their account, and what the hub still holds afterwards. It describes what the code does today. The rules and the reasons behind them are in the module READMEs it links to.

## What a person gets

A person can download the identity, profile, social, post, comment, story, manifest, moderation, usage, organisation, project, encrypted group and payment records listed below; the bundle excludes internal outbox history, social counters and positions, the directory's stored answers, and the media records other than manifests and the storage node. The app asks for the account export with a request signed by one of the account's devices. After validating the signed request and obtaining an export slot, the hub streams the records in the export inventory. The hub does not store a completed export file. The request names a fresh ML-KEM-1024 encapsulation key. The requesting device retains the corresponding decapsulation key.

The hub signs a header with its directory key that names the account, the request and that key, and seals the bundle in chunks. It is the directory key that the directory module loads from `WS_HUB_DIRECTORY_KEY_SEED` and checks at start, and the answer carries the certificates of that key that the hub holds, at most eight. The device checks the header with the hub root key it already knows, decrypts the chunks, and accepts the file only if the stream ends with the chunk marked last. A network observer can see the export request, the signed header, the certificate frames and ciphertext lengths, but not the records. The device authenticates the signed header and chunks, with or without TLS. Section 10.9 of the [identity protocol](protocol/identity.md) gives the details. The TypeScript client checks only the framing and hands the sealed bytes to the caller; the app must open them with the Rust code in `ws-protocol` before it uses any of it.

Inside, the file is JSON Lines: one JSON object per line. The first line names the format, the account, the hub and the time of the export. Then come the records, grouped by module, and a last line that counts them. A file without that last line, or whose count does not match, is incomplete. It holds:

- Identity contains the account ID, its root public key, its signed device certificates, stored revocations and sign-outs, and the replay records the hub still holds.
- **Profiles**: the profile (handle, display name, bio, when it was created and changed), when the handle last changed, the handles held for the account after it gave them up, and those a moderator's decision removed, each with its case id.
- **Social**: the accounts the person follows and the accounts that follow them, newest first; the posts the person likes; and for each of the person's posts, the accounts that like it, newest like first. Deleted accounts are left out.
- **Posts**: every post as the person signed it, with the hub's publication record and times, and the publication request the hub stored with it. A deleted post shows its id, its times and its request, without the content.
- **Comments**: every comment the person wrote, in every state but deleted, as their device signed it, with its state, the reason when it was sent back or held, its receipt and publication times, the comment it replaced, whether an appeal against the reviewer is open or was rejected, and the hub's record; a comment the person deleted or replaced shows only its id, its post and its receipt time. Oldest first by receipt time, and by comment id within one second. Other people's comments on the person's posts are not in it: they are their writers'.
- **Stories**: every story the hub still holds for the account, as the person signed it, with the hub's publication record and its publication time: the live stories, and those that ended and that the worker has not removed yet, which it does about five minutes after the end when it runs. A deleted story the hub still holds shows its id and publication time, without the content. Oldest first by publication time, and by story id within one second. The file leaves out an ended story the hub keeps only for a report's case. The hub keeps no publication request for a story.
- **Media**: the storage node the person connected, with its provider id and address, when they last connected one, and how many failed attempts count against the daily limit; and every manifest the hub accepted for the account, as the person signed it, with the time the hub received it and its expiry time for a story. A deleted manifest shows its id and times, without the envelope.
- **Moderation**: every report the person sent, with their text and the name and email address they gave; every complaint they lodged against a decision, and every appeal against the reviewer's verdict on a comment of theirs, each with its decision; and the words of the person's profile that a moderator's decision removed, each with its case id. The statements of reasons are not in it yet; the app shows them. Nor does the file say that someone reported the person's profile when no decision removed it: that would tell them of the report.
- **Costs**: what the account used of the hub per UTC day: bytes kept on the hub's storage in byte-seconds, bytes served of the objects it uploaded and holds alone, and milliseconds of transcoding, oldest day first. The current UTC day is left out until it is over.
- **Organisations and projects**: the memberships of the account, each with its role, and the open invitations it received. For an organisation the account owns, its website and its legal notice too, which can hold the owner's own name and address. As on the account's own list, an invitation is left out while a block stands between the account and its inviter, in either direction: the file would otherwise tell of a block that the hub shows nobody but the one who made it.
- **Messaging**: the encrypted groups and direct chats that the account's devices are in, each with its id, the key ids of the account's devices in it and the other accounts in it. This says with whom, not what was said. Deleted accounts are left out, and so are the others in a group that none of these devices follows any more. A group the account left is listed until another member's device has removed it.
- **Payments**: for a person who set up to receive money, when they stated that they are an adult and know about the legal notice, the version of those words, their country, the id of their account at the payment provider and whether it can receive. The hub never sees the documents they show the provider.

What the file leaves out: past outbox messages (`ws_core.events` payloads and their deliveries), the stored follower and following counts and list positions, the stored like totals and the positions of likes, the directory's stored answers about the account, the account's media records other than its manifests and its storage node (upload grants, leases, the scans of its videos, the bytes of the objects, and the derivations that list what the hub made from an original, such as the segments of a video), and the review columns of its comments (`failed_reviews`, `counted_failures`, `review_after`). Outbox messages and deliveries are internal history and can describe past changes absent from the exported records. The dispatcher removes events naming the deleted account after their deliveries are done. The export omits stored follow counts and positions. The lengths of its lists count visible follows in the export snapshot. Stored counters can still include edges awaiting deletion cleanup. The directory's stored answers are signed copies of the identity records the file already holds. The objects' bytes are not in the file: each manifest in it lists its objects by content id, and the app fetches them from the provider while the provider serves them. A derivation is the hub's own signed statement about copies it made of an original in the file, and adds nothing the person gave. Grants and leases are the hub's short-lived instructions to the provider. A scan names the account that reported a video only until the hub has a verdict, and at most for a day. It also leaves out the account's key packages, which are public keys for others to fetch, and what waits in the queues of its devices: that is encrypted for one device, which fetches it itself, and the hub cannot read it. The review columns are the hub's bookkeeping of when to ask the reviewer again and how many of its failures counted; they say nothing about the comment, and the writer sees the state they lead to, which the file holds.

The export reflects the snapshot of its successful export transaction. Once deletion commits, new origin reads of the account's profile, posts, follows and likes withhold them. Counts and like totals can still include them until the cleanup has run. Reads already using an earlier snapshot and bytes already generated by an export can still finish delivery. Cached profiles from before the revalidation rule can remain fresh for their original lifetime. The worker resumes pending cleanup after restart.

Limits: The hub allows four export transactions across all processes and one per account. The 15-minute deadline covers export preparation and bundle generation, including waits for room in the output channel. Bytes already queued can reach the device later. If generation stops before the final chunk is queued, the response is incomplete. A second export of the same account gets 409 `export_in_progress`, and a fifth export 429 `export_busy`; when all four are busy, a second export of the same account also gets 429. There is no daily limit. The hub returns 503 `export_unavailable` when its directory key is not active and certified at the hub clock reading the header carries, and 503 `hub_key_unusable` when another process has since started with a different hub key configuration; the export checks that configuration in its own transaction, as every other use of the directory key does. The database server enforces the same deadline, approximately, slightly after the hub does. A shorter lock, statement, idle or transaction timeout that the session inherits from the server, the database or the role stays in force and can end an export earlier; during preparation that answers 429 `export_busy`, or 503 in the one case the identity README names.

The format, version 1, is described in [`crates/modules/identity/README.md`](../crates/modules/identity/README.md) and the README of each module.

## What deletion removes

A person deletes their account with their root key, the key that created the account. A device alone cannot do it, so someone who steals a phone cannot delete its owner's account. The deletion names the hub. The hub accepts a correctly signed deletion when its clock is within 300 seconds of the signing time. Deletion status becomes `complete` once all deliveries for events naming the account are done and the dispatcher removes those events and their deliveries.

The deletion takes effect at once. There is no waiting period and no undo.

From the moment the hub accepts the deletion:

- The export reflects the snapshot of its successful export transaction. Once deletion commits, new origin reads of the account's profile, posts, follows and likes withhold them. Counts and like totals can still include them until the cleanup has run. Reads already using an earlier snapshot and bytes already generated by an export can still finish delivery. Cached profiles from before the revalidation rule can remain fresh for their original lifetime. The worker resumes pending cleanup after restart.
- Requests signed by any of the account's former devices are refused, normally with 401 `wrong_signer`.
- Nobody can follow the account or add anything to it.

A profile found by a public read may be stored by a cache only if the cache asks the hub again before each use (`Cache-Control: public, no-cache`). Answers cached before this rule, with a lifetime of 60 seconds, can be served until that lifetime ends. The posts and social reads are never cached (`no-store`).

The deletion transaction removes the stored root public key, device keys and certificates, revocations, sign-outs, and remembered requests. It retains the account tombstone and unlinked device key IDs.

Then each other module removes its data in the background:

- **Profiles**: the profile and everything linked to the account. A handle a moderator's decision removed is held for 30 days, for nobody, and is then free, like the profile's own.
- **Social**: every follow of and to the account, in both directions, every like the account gave, and every like of its posts. The counts of the other accounts and the like totals of other accounts' posts go down to match.
- **Posts**: every post, its publication record and request, and the ids of deleted posts.
- **Stories**: every story and every deleted story id of the account. Apart from a deletion, a story and its record go at its end, 24 hours after the hub published it, and the row of a deleted story at the same time: from its end on, no route but the owner's own export serves a story, and the worker removes its row at its next round, every five minutes. When someone reported the story, the hub keeps it for the moderators of its case: while the case is open, for 184 days after its decision, and while a complaint is open. The author can delete a story until its end, and a removed one also after it; from the end on they learn nothing of one the hub keeps for its case. The deletion of the account removes it at any time.
- **Comments**: every comment the account wrote, in every state, the rows that keep deleted comment ids included, and every comment under the account's posts, those of other writers included. Deleting a single post removes the comments under it in the same way. Those other writers lose their comments without being asked; an export they took before still lists them.
- **Moderation**: the account id comes off the cases about its posts and comments, its appeals included, off its reports and off its complaints. The case stays with its decision, the id of the post or comment and what people wrote in it, a report's text and the name and email address of a report of illegal content included, so that a moderator can still decide it and the platform can show what it decided. A decision after the deletion tells the account nothing. The words of a reported profile go from its case with the account id, since they name the person. For accounts deleted before the hub did this, see "Cases of accounts deleted earlier".
- **Costs**: the account's usage per day. Usage measured before the deletion and delivered after it is dropped, so no row comes back. The platform's daily totals stay unchanged: they name no account.
- **Organisations**: the account's memberships, the invitations it received, and its id on those it sent. When it was the last owner, the admin who has been a member longest becomes the owner, and the legal notice and the verification go, because the notice can hold the name and address of the person who left. With no admin the organisation closes, and everything the hub holds about it goes. While another owner remains, the notice stays and that owner can change it.
- **Messaging**: the key packages of the account, its place in every encrypted group, and the queue of each of its devices with everything that waits there, welcomes included. Each other member device of these groups gets a notice that names the account, so that one of them removes it from the group's encryption: only a member can do that, not the hub. The notice tells them what they would see anyway, and nobody outside the group gets it. A group in which no device is left that could change it goes at once; what still waits in the queue of a former member stays for at most 30 days.
- **Payments**: the account id comes off the row about receiving money. The rest of the row stays, see the table below. The hub asks nothing of the payment provider, where the person's account and what they gave the provider stay under the provider's own rules. A transfer that was due is still sent, and one that was not due waits for the owner's decision.
- **Directory**: the key standing answers and root key statements it stored about the account. From the moment the hub accepts the deletion, the directory serves no answer about the account's root key or device keys, as section 9.5 of the identity protocol requires.
- **Media**: the account's registered manifests with their signed envelopes, the lists of their objects, also of those the hub derived from an original, with the derivations, their leases, the account's upload grants, which storage node it connected with its attempts, and the scans of videos and files of sound it reported that have no verdict yet. Such a scan names the content id, the media type and the account; it goes with the account, or a day after the report. The verdict of a finished scan, with the duration, the size and the list of the segments, names no account and stays, as does the record of a checked image. The record that the hub verified a content id and size names no account and stays, because other manifests may name the same bytes. The hub's own storage provider ends the account: it refuses every upload under the account's grants, also one already running, and every lease of the account, also one the hub signed before the deletion that arrives late; it drops the account's holds and its name from its records, so the account is charged nothing, and stops serving at once each object of the account that no other account keeps. An object another account also holds stays, served and charged to that account. This works with hosted storage off and while the API process is down. With hosted storage off and no provider state in the database there is nothing to end. Otherwise the provider's rows are ended at once. The bytes of the objects that no other account keeps go at the provider's next sweep, within the hour the storage protocol allows, or, while the API process is down or hosted storage is off, at the first sweep after the API process starts again with hosted storage on. The provider's list entries go when the table below says.

A storage provider the hub does not run is not told of the deletion. It keeps the account's objects until their leases end, which the hub no longer renews: for a manifest without an expiry time at most one lease term, seven days by default, plus 300 seconds; for a story, its expiry time. The hub sends no media to such a provider yet, also not to a storage node a person connected.

The hub accepts a correctly signed deletion when its clock is within 300 seconds of the signing time. Deletion status becomes `complete` once all deliveries for events naming the account are done and the dispatcher removes those events and their deliveries. Anyone can look up that status by account id.

## What stays, and for how long

| What | Why | How long |
|---|---|---|
| The account id and the time of the deletion | So the hub never gives the same id to someone else, and can say that the id was deleted | For good |
| The ids of the account's device keys, without the account | So the hub never accepts these keys again for any account | For good |
| The ids of the account's upload grants, at the hub's storage provider, without the account | So no upload under such a grant completes after the deletion | Until the grant's expiry plus 300 seconds |
| The account id, on the hub's storage provider's list of ended accounts | So that a lease or an upload grant the hub signed for the account before the deletion, and that reaches the provider after it, is refused and leaves no hold that names the account | Until the provider's sweep reads a time 4200 seconds after the reading of the first sweep that finds the entry: the longest a lease signed before the deletion can still be accepted, its delivery window of 3600 seconds plus twice the clock skew of 300 seconds. With the default sweep interval of 300 seconds, 70 to 80 minutes after the erasure. While the API process is down, or while hosted storage is off on a database that holds provider state, the provider does not sweep, and the entry stays until its sweeps run again |
| The provider id, key and address of a storage node the account connected, without the account | So an old connect code cannot connect the node again. An address can name a person, such as by their domain | Until 3900 seconds after the time of the node's last connect code, and at most ten minutes more while the API process runs. Longer while another account uploads to the node or a live manifest names it |
| The record that the hub fetched and verified a content id and size | It names no account, and other manifests may name the same bytes | For good |
| The provider id of that node, without the account, and which objects the hub granted or leased to a storage provider it does not run, by content id, and which of them it delisted | It names no account. The provider can still hold the bytes, and has to learn of a delisting. The hub sends no media to such a provider yet | For good |
| Its reports and complaints in moderation, without the account: their text, and the name and email address of a report of illegal content | The decisions rest on them, and a moderator can still decide an open one | No limit is decided yet |
| The ids of the account's posts and comments that a moderation case names, in the case and in the event of a post's removal decided after the deletion | So the platform can show what it decided about. An id is a digest that holds no account id; who kept a copy of the post or comment can match it | No limit is decided yet |
| What other people and moderators wrote in reports, complaints and decisions | A decision rests on it. It can name the account in words, which the hub does not search for | No limit is decided yet |
| The account id, the key ids of its devices and their MLS certificates, in the stored state of each encrypted group it was in | The other members compute their keys from this state, so the hub cannot change it alone | Until a device of another member has fetched the notice and committed the removal. Without a limit if none ever does, for example in a direct chat whose other person does not come back |
| What names the account in the queues of other devices: the notice, changes of a group that added the account or that it made, the encrypted messages it sent, each with its account id and the key id of the device that sent it, and the group state that a new device joins with | Each device needs everything its group received, in order | Until the device fetched it, and at most 30 days from when the hub received it, plus up to an hour until the worker removes it. A device that joins before the account is removed from the group gets a state that names it, with 30 days of its own |
| The key id of a device that was revoked before the deletion, in the notice of that revocation in the queues of other devices | So the members remove the device | As the row above |
| The platform's usage per day, the deleted account's share included | It names no account, and it records what the platform used on that day | For good |
| The id of the person's account at the payment provider, its state, their country, and when they made which version of the statement, without the account | So the hub can still pay out or close what is there, and show that the statement was made. The provider knows whose account it is | No limit is decided yet: questions 9 for the lawyer and 2 for the tax adviser in [decision 0006](decisions/0006-money.md) |
| The account's handle, linked to no account | So nobody can take the handle right away and pretend to be the person | A current handle, and one a moderation decision removed, becomes an unassigned hold for 30 days from profile cleanup; a previously held handle keeps its existing deadline, and expired rows can remain until a later profile write sweeps them. |

The retained identifiers and times can still be linked using previously observed certificates, directory statements or handle information. Other accounts' own text and aggregate ordering positions remain. The database test checks selected fixture identifiers and encodings in SQL-visible base tables, those of the hub's storage provider included. It registers a manifest with stored objects, so it covers the media rows.

## When something goes wrong

- If the hub crashes before the deletion is recorded, nothing changed and the person can send it again.
- The export reflects the snapshot of its successful export transaction. Once deletion commits, new origin reads of the account's profile, posts, follows and likes withhold them. Counts and like totals can still include them until the cleanup has run. Reads already using an earlier snapshot and bytes already generated by an export can still finish delivery. Cached profiles from before the revalidation rule can remain fresh for their original lifetime. The worker resumes pending cleanup after restart.
- A background step that fails is retried. With the default settings, a delivery stops after 20 failed attempts, with about eight hours of scheduled backoff plus handler runtime and dispatcher delays. The deletion then stays not complete: the hub still refuses the account's requests and withholds its data from new reads, but the data that step removes stays stored until an operator fixes the cause and starts the step again, as the next section shows. If the stopped step is the media module's, the hub's storage provider also keeps serving the account's objects to anyone who knows their content ids until then. The operator must watch for this.
- If the export still holds the account lock after five seconds of waiting for that lock, or if a write of the account holds it that long, the hub returns 409 `account_busy` and records no deletion. A write holds it from before its first row to its commit: a profile, post, follow or like write, or a media grant, registration or manifest deletion, which can wait for the hub's storage provider meanwhile. The person can send a newly signed deletion when the export or the write is done.
- An export that fails, runs past its deadline or loses its reader ends without its last chunk. The device sees an incomplete export and can ask again. The hub closes the export's database connection without waiting for the database, so its pool connection is free at once. The database then ends the export's session and releases its slot and the account lock: at once if the session is idle, within about one second during a running statement where the server can check the connection, and otherwise when the statement returns, at the latest at the server-side deadline, slightly after the hub's.

## Recovering a stopped background step

A background step is a delivery of the outbox: one event and one handler. List the deliveries that stopped:

```sql
-- Dead deliveries, oldest first.
SELECT event_id, handler, attempts, last_error, updated_at
FROM ws_core.deliveries
WHERE status = 'dead'
ORDER BY updated_at;
```

Account-erasure handlers sanitize database errors. Other handlers and deliveries carried forward from earlier releases can have free-form text in `last_error`. After fixing the cause, identify the delivery by event ID and handler, reset its attempt count, set its next attempt time to now, and return it to `pending`. Bind the event ID as `$1` and the handler as `$2`, for example with `\bind` in psql:

```sql
-- Start one dead delivery again.
UPDATE ws_core.deliveries
SET status = 'pending', attempts = 0, next_attempt_at = now(), updated_at = now()
WHERE event_id = $1 AND handler = $2 AND status = 'dead';
```

The statement changes exactly one row, or none if the delivery is not dead. A running dispatcher picks up the delivery when it is due and reaches it in a claim batch. The deletion becomes `complete` after all deliveries for events naming the account are done and the dispatcher removes those events. The test `an_operator_restarts_a_dead_delivery` in `crates/ws-core/tests/outbox.rs` runs both statements from this page.

## Cases of accounts deleted earlier

A hub that ran a version before the migration `0011_deleted_author` of the moderation module still names the accounts deleted then as the authors of their cases. Their deletion events are gone, and only the identity module knows these accounts, so no handler and no migration takes them off. After every process runs the new version, run this once:

```sql
-- Take accounts deleted earlier off their cases.
UPDATE moderation.cases SET author = NULL
WHERE kind <> 'profile'
  AND author IN (SELECT account FROM identity.deleted_accounts);
```

A second run changes nothing. No earlier version had a case of a profile, so the statement leaves those to the erasure handler, which also clears their words. A hub that starts on this version or a later one needs none.

## Backups

A backup taken before a deletion still holds the account's data, encrypted, for at most 22 days. A restore replays the database's log to its end, so the deletion is there again, and the hub removes the account's files at its start. Only a deletion of the last minute before a loss of the database server can be missing from the backups. [deploy.md](deploy.md), "What the backups hold, and for how long", gives the terms.

## Where it is implemented

| Part | Where |
|---|---|
| The signed deletion request | Section 9.5 of [`docs/protocol/identity.md`](protocol/identity.md) |
| Deletion, export route, format | [`crates/modules/identity`](../crates/modules/identity/README.md) |
| The sealed export: header, sealing and opening | Section 10.9 of [`docs/protocol/identity.md`](protocol/identity.md), `crates/ws-protocol/src/identity/export.rs` |
| The hub directory key: settings, start checks, export header signer | `bins/ws-api/src/config.rs`, [`crates/modules/directory`](../crates/modules/directory/README.md) (`src/export.rs`) |
| Directory: removal of stored answers | `crates/modules/directory/src/erase.rs` |
| Profiles: removal and export | [`crates/modules/profiles`](../crates/modules/profiles/README.md) |
| Social: removal and export of follows and likes, and removal of the likes of a deleted post | [`crates/modules/social`](../crates/modules/social/README.md) |
| Posts: removal and export | [`crates/modules/posts`](../crates/modules/posts/README.md) |
| Stories: removal and export, and removal at a story's end | [`crates/modules/stories`](../crates/modules/stories/README.md) |
| Comments: removal and export, and removal of the comments of a deleted post | [`crates/modules/comments`](../crates/modules/comments/README.md) |
| Moderation: export, and taking the account off its cases, reports and complaints | [`crates/modules/moderation`](../crates/modules/moderation/README.md) |
| Messaging: removal, notices and export | [`crates/modules/messaging`](../crates/modules/messaging/README.md) |
| Costs: removal and export | [`crates/modules/costs`](../crates/modules/costs/README.md) |
| Payments: export, and taking the account off its row | [`crates/modules/payments`](../crates/modules/payments/README.md) |
| Waiting until every module is done | `crates/ws-core/src/erasure.rs` |
| The interfaces each module implements | `crates/ws-core/src/export.rs` and `crates/ws-core/src/records.rs` |
| The test that searches the database | `bins/ws-api/tests/deletion.rs` |

Register each new data-owning module, implement its export section, subscribe its erasure handler, and index the accounts named by its events. Coordinate account writes with identity standing. The database test discovers SQL-visible base tables and searches for configured fixture values.

## Open

These are not covered yet:

- **Log retention.** Request tracing records route templates, such as `/identity/accounts/{account}/export`, not concrete paths. API route failures, account-erasure handler failures, failed dispatcher rounds and failed writes of delivery results sanitize database messages to the error kind, SQLSTATE and constraint where available. When the lease of a final attempt expires, the dispatcher logs the event, the handler and the attempt count, not the stored `last_error`. Messages from other event handlers, startup failures such as a failed migration, and readiness check failures can include raw database messages. The logs of the hosting provider are not covered here. How long logs are kept is not decided.
- **Messaging.** Messages wait in the queues of other devices like everything else there, so a deletion leaves the ones the person sent for 30 days at most, and it never reaches copies on other people's devices. A group that nobody changes any more keeps the account id without a limit; [section 17, question 11, of the messaging protocol](protocol/messaging.md) holds what could end such a group.
- **Media.** The export names the objects of each manifest but does not carry their bytes. A storage provider the hub does not run is not told of a deletion, see "What deletion removes".

## Decisions to confirm

- The root key alone can delete an account, and a device cannot.
- When a post or its author is deleted, the comments under it go too, those of other writers included. Keeping them without their post would leave answers to nothing; handing them back to their writers would need a place to show them.
- No waiting period and no undo.
- A handle stays reserved for nobody for 30 days.
- The account id and the device key ids stay for good.
- An export and a deletion keep a shorter lock, statement, idle or transaction timeout that the session inherits from the server, the database or the role, instead of lifting it to their own limits.
- At most four export transactions at once on the hub, one per account, 15 minutes each from acceptance, pool acquisition included. When all four are busy, the hub refuses before it looks at the account, so a second export of the same account gets 429, not 409.
- A failed background step stops after 20 tries and needs an operator.
- The hub directory key signs export headers, the same key the directory module loads and checks at start. An export is fenced by the active hub key configuration, like every other use of that key, and answers 503 `hub_key_unusable` when it is not active.
- When the directory key has more than eight certificates, the export carries the earliest issued and the seven valid longest.
- The export leaves out the directory's stored answers, and of the account's media records it carries only the manifests and the storage node.
- The export names the other accounts in each encrypted group. The alternative, the ids of the groups alone, tells the person nothing they can use.
- The other members of an encrypted group are told that an account in it was deleted, and one of their devices removes it. The alternative, an id that stays in the group until somebody happens to change it, keeps it longer and tells the members nothing.
- Deletion removes the directory's stored answers about the account and its media records, and the hub's storage provider stops serving the account's objects at once, not after the 300 seconds of clock skew a lease would leave. Only another account's hold keeps such an object.
- The hub's storage provider keeps the account id on its list of ended accounts for 70 to 80 minutes after the erasure with the default sweep interval, longer while it does not sweep, so that a lease signed before the deletion and delivered after it leaves nothing. The alternative, ending the account a second time once every such lease has passed its delivery window and reporting `complete` only then, keeps no account id but makes every deletion wait that long.
- Which historical records belong in portability: the file leaves out past outbox messages, the follow counts and the list positions.
- A deletion leaves the platform's past usage totals as they were, the deleted account's share included. Taking the share out would make the totals disagree with what the platform used, and they name nobody.
- Drain previous-release API and worker processes before applying this upgrade. Start the new processes after the migrations and subscription registration complete. The outbox migration rejects previous-release event inserts. Previous-release readers can still serve records while deletion cleanup is pending. Allow a maintenance window for the backfills and index builds. The media module's migration 10 needs the same: an API process of the previous release cannot store the verdict of a video scan after it. The directory module's migration 2 builds an index on `directory.key_standings`, and its erasure handler is one more subscription, so the same order applies to it. The media module's migration 2 records the account of each media event stored before this release, so the erasure finds those events too; its erasure handler is one more subscription, the hosted provider's migration 6 adds the table of revoked grants, and its migration 7 the list of ended accounts. The costs module adds the schema `costs` and two subscriptions, its usage handler and its erasure handler, and the hosted provider's migration 8 adds the metering cursor; a previous-release worker runs no costs handler, so the usage events wait for the new one. The media module's migration 4 needs the same drain: its check on kept verdicts refuses an accepted verdict as a previous-release process writes it, so that process fails every registration whose scan accepts an image, and a previous-release process deletes a manifest without asking the posts module, which could remove one that a new process's post names and withhold that post for good. The posts module's migration 3 needs it too: a previous-release process fails to delete a post with an image, and serves such a post without its manifest, which no viewer can verify. Exports need no settings of their own: they use the hub key settings the directory already needs.
- A found profile is cached only with revalidation (`no-cache`), so every read of a profile reaches the hub.
