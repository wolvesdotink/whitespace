# ws-notifications

The notifications module: for each account, a list of things that happened which the account should know of, in the Postgres schema `notifications`. It builds the first steps of the module `notifications` in [docs/PLAN.md](../../../docs/PLAN.md): eight kinds, one of your posts was removed, one of your comments was removed, one of your stories was removed, your profile was removed, your account was suspended, your account was closed, one of your reports was decided, and one of your complaints was decided. Article 17 of the Digital Services Act asks that the author of removed content gets the statement of reasons at the latest when the removal takes effect, article 16(5) that a person who reported content is told of the decision on the report without undue delay, and article 20(5) that a complainant is informed of the reasoned decision; the hub held each for the person to read and told no one. Now the person's device can learn of them from the hub.

The module depends on no other module crate and reads no other module's tables. It asks `ws_core::AccountStanding` whether an account exists before it writes, and handles `moderation.post_removed` (`ws_core::PostRemoved`), `moderation.comment_removed` (`ws_core::CommentRemoved`), `moderation.story_removed` (`ws_core::StoryRemoved`), `moderation.profile_removed` (`ws_core::ProfileRemoved`), `moderation.account_suspended` (`ws_core::AccountSuspended`), `moderation.report_decided` (`ws_core::ReportDecided`), `moderation.complaint_decided` (`ws_core::ComplaintDecided`) and `identity.account_deleted`. It publishes no events.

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

## The kinds

A notification is a pointer: what happened (`kind`), the ids to follow, and when. It holds no content of its own. `about` carries `kind`, and each kind names its own members, so a later kind adds a variant and changes nothing of the shape.

- `post_removed`, with `case_id`: a moderator's decision removed one of the account's posts. The client leads the person to the statement with this case id at `GET /moderation/statements` (section 6 of [moderation requests](../../../docs/protocol/moderation.md)). It does not name the post, the reasons or who reported.

The handler `notifications.notify_post_removed` writes it. `moderation.post_removed` exists if and only if a decision withheld a post, so a removal of a post its author had deleted before the decision makes no notification: the author has no statement to read either. An event of a post whose author's account was deleted before the decision names nobody and makes none. A removal that a reporter's reversed complaint made publishes the same event and notifies the author the same way.

- `comment_removed`, with `case_id`: a moderator's decision removed one of the account's comments. The client leads the person to the statement with this case id at `GET /moderation/statements`, under `comment_statements`. It does not name the comment, the post it stood under, the reasons or who reported.

The handler `notifications.notify_comment_removed` writes it, as `notify_post_removed` writes `post_removed`. `moderation.comment_removed` exists if and only if a decision withheld a comment whose writer's account stands, for the decision of a comment's case and for the removal a reporter's reversed complaint makes, so a removal of a comment that was gone before the decision makes none. A reversal of the removal makes none either, and a removal made before this kind existed makes none.

- `story_removed`, with `case_id`: a moderator's decision removed one of the account's live stories. The client leads the person to the statement with this case id at `GET /moderation/statements`, under `story_statements`. It does not name the story, the reasons or who reported.

The handler `notifications.notify_story_removed` writes it, as `notify_post_removed` writes `post_removed`. A removal of a story that had ended withholds nothing and makes none.

- `profile_removed`, with `case_id`: a moderator's decision removed the account's profile or a part of it. The client leads the person to the statement with this case id at `GET /moderation/statements`, under `profile_statements`, which gives the removed words. The notification names neither the words, the reasons nor who reported.

The handler `notifications.notify_profile_removed` writes it, as `notify_comment_removed` writes `comment_removed`. A removal that names only what the owner had changed before the decision withholds nothing and makes none.

- `account_suspended`, with `case_id`: a moderator's decision suspended the account for a time. The client leads the person to the statement with this case id at `GET /moderation/statements`, which says until when, why and how to contest it. The notification names none of these.

- `account_closed`, with `case_id`: a moderator's decision closed the account for good. The client leads to the statement in the same way.

The handler `notifications.notify_account_suspended` writes both, beside the notification of the removal when the decision also withheld something.

- `report_decided`, with `report_id`: a moderator decided the case of one of the account's reports. The client leads the person to their reports at `GET /moderation/reports` (section 7 of [moderation requests](../../../docs/protocol/moderation.md)), where they read the decision, its ground, the redress and a later reversal. It does not name the outcome, the content, its author or another reporter.

The handler `notifications.notify_report_decided` writes it. The moderation module publishes `moderation.report_decided` once for each report of a case it decides, whatever the outcome, also for the case of a comment and for the open case that the removal on a reversed reporter's complaint decides, and only for a report that still names its reporter. So every reporter of the case gets one, the author of the post too when they reported it, and a person who reported the same content in an earlier, closed case gets none for this one. A reversal tells the reporters of the reversed decision nothing: they read `reversed_at` and `replaced_by` in their list. A decision made before this kind existed makes none either, since a handler gets no event published before it subscribed, and nothing fills them in afterwards.

- `complaint_decided`, with `complaint_id`: a moderator decided one of the account's complaints. The client leads the person to their statements at `GET /moderation/statements` (author or writer) or to their reports at `GET /moderation/reports` (reporter), where they read the outcome and the moderator's reasons in the complaint. It does not name the outcome, the content, the case or the other side.

The handler `notifications.notify_complaint_decided` writes it. The moderation module publishes `moderation.complaint_decided` once per complaint whose complainant's account still stands, in the transaction that decides it, whatever the outcome, for the author's complaint on a post's case, the writer's on a comment's case and a reporter's. A complaint whose complainant's account was deleted, which the moderation module records as `complainant IS NULL`, publishes nothing. A reversal of a reporter's complaint against no action also decides the content's open case if one exists, or a new case that has no reports, and publishes `report_decided` for the reporters of that case, never the reporters of the contested case. The reporter who complained gets `report_decided` from the reversal only if they also sent a later report that sits in the open case; otherwise they get `complaint_decided` alone. A decision made before this kind existed makes none.

The table holds one row per thing that happened: a unique key on the account, the kind and the id it points to. So the same event delivered again adds nothing. The handler locks the account's standing first and writes nothing for a deleted or unknown account. A payload that does not parse is logged by its event id and dropped, so its delivery ends at once instead of failing every attempt. Each event names one account, so it holds only that account's erasure, and only until its delivery ends: a reporter who deleted their account before the delivery gets nothing, and the other reporters' events go on.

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
- **The handler decodes the event itself.** A payload that does not parse ends its delivery with a log line, so it cannot hold up the account's erasure. Rejected: decoding through `Delivery<PostRemoved>`, where such a payload fails every attempt for about nine hours and then stops the erasure of every account it names. All kinds share the handler and differ only in what they read from their event.
- **A removed comment points to the case, as a removed post does.** The writer reads the comment, the post and the reasons in the statement, which the case id finds. Rejected: the comment id or the post id as well, which the phone app would not show and which would make the row say more than the decision's page does.
- **A decided report points to the report, not to the decision.** The reporter reads the decision on their report, and the report id is what their list and their export name. The notification says nothing of the outcome, so a later reversal does not make it false. Rejected: the outcome in the notification, which a reversal would contradict, and the case id, which no answer to a reporter names.
- **A decided complaint points to the complaint id.** The complaint id is what the confirmation gave every complainant, and the person's reads (statements or reports) each show the complaint by its id. Rejected: the case id for the author or writer and the report id for a reporter, which would need two notification kinds for one event and two code paths for the same behaviour.
- **When the reporter who complained also has a report in the case the reversal decides, they get both `complaint_decided` and `report_decided`.** Each points to `GET /moderation/reports`, where the person reads both decisions, and dropping either would leave a gap in what article 20(5) or article 16(5) asks. Rejected: suppressing either, which would need the notifications handler to read the moderation module's data to match the two events.
- **One event per report, not per case.** The moderation module's README gives the reason: an event holds the erasure of every account it names until its deliveries end.

## Not here

Each is a later change: push to a device; a mark for something new outside the app's account page; email; a daily digest; settings per kind; a notification of a reversal to the author, the writer and the reporters, which needs an event of the moderation module that does not exist yet; filling in the decisions made before `report_decided` existed; likes, comments, follows and messages.
