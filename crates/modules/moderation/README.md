# ws-moderation

The moderation module: reports of content and the cases moderators work on, in the Postgres schema `moderation`. It builds the first cut of "Reports" and "Cases" under "Moderation" in [docs/PLAN.md](../../../docs/PLAN.md): a signed-in person reports a published post, the report opens a case or joins the post's open case, and staff with the permission `moderate` read the queue and each case.

It depends on no other module crate and reads no other module's tables. It asks `ws_core::PublishedPosts` whether a post is published and whose it is, `ws_core::AccountStanding` whether the reporter's account was deleted, and writes each case read to the staff log through `ws_core::StaffLog`. It publishes no events.

## Routes

| Route | Signed | Does | Answers |
|---|---|---|---|
| `POST /moderation/reports` | by an account | Reports a post: opens its case or joins the open one | 200, 201, 400, 401, 404, 410, 422 |
| `GET /moderation/cases` | by staff with `moderate` | The open cases, 50 a page | 200, 400, 401, 403 |
| `GET /moderation/cases/{case_id}` | by staff with `moderate` | One case with its reports; writes `case_read` to the staff log | 200, 400, 401, 403, 404 |

[Moderation requests](../../../docs/protocol/moderation.md) gives the bodies and codes. A report answers 201 with its id and the time the hub received it, the reporter's confirmation. The same account reporting the same post again while its case is open gets 200 with its first report, unchanged, whatever the new body says.

Rate limit classes of `ws-api`: the report is `report`, with a budget per account, so one person cannot flood the queue. The two staff routes are `staff`, spent against the client address like every staff route. See "Rate limits" in the [root README](../../../README.md#rate-limits).

## What a case holds

- **A case**: its id, 16 random bytes; the content it names, kind `post` with the post's author and post id; its state, `open` for now; the time it opened. A post has at most one open case, also when two reports arrive at the same moment: a report opens the case or finds the open one in one statement on a unique index. The case does not copy the post; the admin app reads it through `GET /posts/{post_id}`, as anyone does.
- **A report**: its id, its case, the reporter's account id until that account is deleted, the time the hub received it, the category, the ground (`illegal` or `guideline`) and the explanation, at most 2000 characters of plain text. A report on the ground `illegal` exists only with the reporter's statement that they believe it accurate and complete in good faith, and outside the category `child_sexual_abuse` it holds the reporter's name and email address. The name is at most 200 characters on one line, the email address at most 254. This is what article 16(2) of the Digital Services Act asks of a notice. The email address is checked only for one `@` with text on both sides; no mail is sent.

The queue lists open cases with an `illegal` report first, since a notice of illegal content must be handled in a timely way, then the others; oldest first within each group. A case moves to the first group when it gets its first `illegal` report, so a moderator who has paged past that group meets it on the next pass from the top; no case shows twice in one pass. Each entry carries the number of reports and whether one says `illegal`. That number is for the queue alone.

A case read shows the reports in the order received, each with its category, ground, explanation, time and, for an `illegal` report, the name and email address. It never shows the reporter's account id: a moderator does not need it to decide, and the plan lets a moderator see nothing else about anyone. Every case read writes one entry to the staff log on the route's transaction: who, the action `case_read` and the case id, never content, a name or an address. A case can hold a reporter's name and email address, and the log is how an owner sees who read it. The read is answered only once the entry committed, and a moderator revoked or stripped of `moderate` since the request was accepted gets `not_staff`.

## Who learns what

No route tells the post's author, or anyone but staff with `moderate`, that a post was reported, by whom or how often. The reporter's answer names only their own report, so the reporter cannot list or count other people's reports. The staff routes refuse an account's signature.

## Account export and deletion

The module adds the section `moderation` to the account export (bundle format in `crates/modules/identity/README.md`): each of the account's own reports, by report id, as the kind `report` with `report_id`, `received_at`, `post_id`, `category`, `ground`, `explanation`, `name` and `email`.

The handler `moderation.unlink_reporter` of `identity.account_deleted` takes the account id off each of its reports, in batches of 100; a second run finds nothing to change. The reports stay with their cases, with the name and email address of an `illegal` report. A report after the deletion is refused with `account_deleted`: a report locks the post, then the reporter's standing, before it touches this module's tables. When the reported post's author is deleted or the post is unpublished, the case stays open and still names the content.

## Decisions

The owner may change any of them.

- **Categories.** `violence_or_threat`, `harassment`, `hate`, `sexual_content`, `child_sexual_abuse`, `self_harm`, `fraud`, `intellectual_property`, `privacy`, `spam`, `other`: a proposal. Rejected: a free text category, which no transparency number can count.
- **A deleted reporter's notice stays.** The name and email address of an `illegal` report stay with the case after the reporter's account is deleted, because the notice must remain usable: the decision and a complaint rest on it. Rejected: deleting them with the account, which would leave a notice of illegal content that no longer meets article 16(2). How long a closed case keeps them needs the owner's and a lawyer's word.
- **No more personal data than the notice needs.** A name and an email address are refused on a report that does not ask for them: one on the ground `guideline`, or in the category `child_sexual_abuse`. So is a good faith statement on a `guideline` report. Rejected: accepting them when given, which would store personal data the hub has no use for.
- **A report names the post by its post id.** The posts routes name a post by its post id alone, and the hub learns the author from the posts module. Rejected: a body that also names the author, which the hub would have to check against the post and could only refuse.
- **Every case read is logged, and reads wait on the log.** An append takes the staff log's lock until the read commits, so case reads run one at a time with every other staff action. While staff are few that costs nothing that matters. Rejected: logging only reads of cases with a name and email address, which would leave the log silent on most of what a moderator saw.
- **One budget per reporter.** `report` allows an account 10 reports, then one every 6 minutes. Rejected: the budget of comments, `comment_write`, which a lively conversation spends.
- **Times from the database clock.** A report and a case are dated by the database's `now()`, and ordered by a sequence the database assigns. Rejected: the hub clock of the identity module, which orders key revocations: no rule here compares a report's time with a revocation.

## Not here

Each is a later change: decisions and the statement of reasons; telling the reporter or the author anything after the confirmation; complaints; reports of comments, profiles and stories; reports without an account; the comment appeal as a case; orders of an authority; media scan hits; suspending accounts; setting aside the reports of a person who often reports without ground; how long a closed case keeps a reporter's name and email address, which needs the owner's and a lawyer's word; the transparency numbers; sending email; the admin app.
