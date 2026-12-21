# ws-notifications

The notifications module: for each account, a list of things that happened which the account should know of, in the Postgres schema `notifications`. It builds the first step of the module `notifications` in [docs/PLAN.md](../../../docs/PLAN.md): one kind, one of your posts was removed. Article 17 of the Digital Services Act asks that the author of removed content gets the statement of reasons at the latest when the removal takes effect; the hub held the statement for the author to read and told no one. Now the author's device can learn of it from the hub.

The module depends on no other module crate and reads no other module's tables. It asks `ws_core::AccountStanding` whether an account exists before it writes, and handles `moderation.post_removed` (`ws_core::PostRemoved`) and `identity.account_deleted`. It publishes no events.

## Routes

| Route | Signed | Does | Answers |
|---|---|---|---|
| `GET /notifications/mine` | by an account | The caller's notifications, newest first, 50 a page | 200, 400, 401 |

Rate limit class of `ws-api`: `account_read`, like every signed read of the caller's own records. See "Rate limits" in the [root README](../../../README.md#rate-limits).

The query takes `cursor`, the `next_cursor` of the page before, and `newer_than`, the highest `id` the device has shown; both are optional and combine. The route names no account: it reads the notifications of the account that signed the request, by a key of one of its devices. A request of a deleted account's key is refused as section 10 of the [identity protocol](../../../docs/protocol/identity.md) says.

```
GET /notifications/mine?newer_than=4   (signed)
200 {"notifications": [{"id": 5, "made_at": 1800000000,
                        "about": {"kind": "post_removed", "case_id": "9a3e...0c"}}],
     "next_cursor": null}
```

`id` grows with each notification of the account, so a newer one has a higher id. It counts per account and tells nothing about other accounts. `made_at` is when the thing happened, for a removal when the decision was recorded.

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The query names `cursor` or `newer_than` more than once |
| `invalid_cursor` | 400 | `cursor` or `newer_than` is not an id: decimal digits, at most 18 |

## The kind

A notification is a pointer: what happened (`kind`), the ids to follow, and when. It holds no content of its own. `about` carries `kind`, and each kind names its own members, so a later kind adds a variant and changes nothing of the shape.

- `post_removed`, with `case_id`: a moderator's decision removed one of the account's posts. The client leads the person to the statement with this case id at `GET /moderation/statements` (section 6 of [moderation requests](../../../docs/protocol/moderation.md)). It does not name the post, the reasons or who reported.

The handler `notifications.notify_post_removed` writes it. `moderation.post_removed` exists if and only if a decision withheld a post, so a removal of a post its author had deleted before the decision makes no notification: the author has no statement to read either. A removal that a reporter's reversed complaint made publishes the same event and notifies the author the same way.

The table holds one row per thing that happened: a unique key on the account, the kind and the id it points to. So the same event delivered again adds nothing. The handler locks the account's standing first and writes nothing for a deleted or unknown account. A payload that does not parse is logged by its event id and dropped, so its delivery ends at once instead of failing every attempt.

## Who learns what

Only the account reads its own notifications. No answer counts them for anyone else, and no public answer names them. Reading writes nothing: no read mark, no time of reading. The request log records what it records for every route, and the rate limiter keeps the caller's account in its `account_read` budget, in memory.

## How long a notification stays

The hub keeps the newest 500 notifications of an account (`KEPT`) and removes older ones in the transaction that adds a new one. A notification is a pointer, and what it points to has its own retention: the statement stays at `GET /moderation/statements` whether or not its notification does.

An account deletion removes every notification of the account: the handler `notifications.erase_account` of `identity.account_deleted` deletes its rows, at most 500, in one statement, so a second run finds nothing.

## Account export

The module adds the section `notifications` to the account export (bundle format in `crates/modules/identity/README.md`): one record of kind `notification` for each notification the hub keeps, oldest first, with the members of the route's answer (`id`, `made_at`, `about`).

## What the rule of the plan means here

The plan's principle "No pull-back mechanics" limits what this module may ever hold: things done to the account or decided about it, such as a decision about its content, its report or its complaint, a comment, a like or a follow, and messages. Never a reminder to come back, a suggestion, a summary of other people's activity or anything that exists to bring a person back to the app. A notification never asks a person to return. Nothing in this module sends anything to a device, counts or ranks.

## Decisions

- **The hub keeps no record of what a person has read, for the owner to confirm.** The device remembers the highest `id` it has shown and asks with `newer_than`; the hub stores no read state and writes nothing when the list is read. Rejected: a read mark at the hub, which would sync across a person's devices but tell the hub when a person looked, a record of behaviour the plan keeps out.
- **The newest 500 per account, removed as a new one comes.** It needs no clock and no worker task, and bounds an account's rows once later kinds such as likes come often. Rejected: a time after which a row goes, which needs a task and a retention period nobody has decided; and an unbounded table.
- **An id per account, not one sequence for the hub.** A sequence shared by all accounts would let a person count how many notifications the hub made for others between two of theirs. Each write locks its account, so ids grow in commit order and `newer_than` misses nothing.
- **One row per account, kind and id.** The unique key makes a redelivery add nothing, without a column for the event id. Rejected: the event id as the key, which a later kind that does not come from an event would not have. An event delivered again after its row was removed by the bound would come back as the newest; that needs 500 newer notifications between two deliveries of one event.
- **The route is `GET /notifications/mine`, with no account in the path.** A route that names no account cannot be asked about another. Rejected: a path with the account, which every handler would compare with the signer.
- **The handler decodes the event itself.** A payload that does not parse ends its delivery with a log line, so it cannot hold up the account's erasure. Rejected: decoding through `Delivery<PostRemoved>`, where such a payload fails every attempt for about nine hours and then stops the erasure of every account it names.

## Tests

`tests/inbox.rs`, on a real database and outbox, with stand-ins for signed requests and account standings: a removal notifies its author once, also when delivered again, and nobody else; the refusals of the query; a removal for a deleted account and payloads that do not parse end their deliveries without a notification; 501 removals keep the newest 500, in pages, and `newer_than` answers only the newer ones; an account deletion erases the account's notifications and not another's. `bins/ws-api/tests/deletion.rs` checks the export section with the real modules.

## Not here

Each is a later change: push to a device; a mark for something new outside the app's account page; email; a daily digest; settings per kind; the kinds for a decision on a report, a complaint's outcome and a reversal, which each need an event of the moderation module that does not exist yet; likes, comments, follows and messages.
