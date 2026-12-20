# ws-moderation

The moderation module: reports of content, the cases moderators work on and their decisions, in the Postgres schema `moderation`. It builds the first cut of "Reports", "Cases", "Decisions and the statement of reasons" and "Signed objects" under "Moderation" in [docs/PLAN.md](../../../docs/PLAN.md): a signed-in person reports a published post, the report opens a case or joins the post's open case, and staff with the permission `moderate` read the queue and each case, and decide it.

It depends on no other module crate and reads no other module's tables. It asks `ws_core::PublishedPosts` whether a post is published and whose it is, `ws_core::AccountStanding` whether the reporter's account was deleted, and writes each case read and each decision to the staff log through `ws_core::StaffLog`. It publishes one event, `moderation.post_removed` (`ws_core::PostRemoved`), which the posts module and, for a decision that delists media, the media module handle.

## Routes

| Route | Signed | Does | Answers |
|---|---|---|---|
| `POST /moderation/reports` | by an account | Reports a post: opens its case or joins the open one | 200, 201, 400, 401, 404, 410, 422 |
| `GET /moderation/cases` | by staff with `moderate` | The open cases, 50 a page | 200, 400, 401, 403 |
| `GET /moderation/cases/{case_id}` | by staff with `moderate` | One case with its reports and its decision; writes `case_read` to the staff log | 200, 400, 401, 403, 404 |
| `POST /moderation/cases/{case_id}/decision` | by staff with `moderate` | Decides the case and closes it; writes `case_decide` to the staff log | 200, 201, 400, 401, 403, 404, 409, 422 |

[Moderation requests](../../../docs/protocol/moderation.md) gives the bodies and codes. A report answers 201 with its id and the time the hub received it, the reporter's confirmation. The same account reporting the same post again while its case is open gets 200 with its first report, unchanged, whatever the new body says.

Rate limit classes of `ws-api`: the report is `report`, with a budget per account, so one person cannot flood the queue. The three staff routes are `staff`, spent against the client address like every staff route. See "Rate limits" in the [root README](../../../README.md#rate-limits).

## What a case holds

- **A case**: its id, 16 random bytes; the content it names, kind `post` with the post's author and post id; its state, `open` or `closed`; the time it opened. A post has at most one open case, also when two reports arrive at the same moment: a report opens the case or finds the open one in one statement on a unique index. The case does not copy the post; the admin app reads it through `GET /posts/{post_id}`, as anyone does.
- **A report**: its id, its case, the reporter's account id until that account is deleted, the time the hub received it, the category, the ground (`illegal` or `guideline`) and the explanation, at most 2000 characters of plain text. A report on the ground `illegal` exists only with the reporter's statement that they believe it accurate and complete in good faith, and outside the category `child_sexual_abuse` it holds the reporter's name and email address. The name is at most 200 characters on one line, the email address at most 254. This is what article 16(2) of the Digital Services Act asks of a notice. The email address is checked only for one `@` with text on both sides; no mail is sent.

The queue lists open cases with an `illegal` report first, since a notice of illegal content must be handled in a timely way, then the others; oldest first within each group. A case moves to the first group when it gets its first `illegal` report, so a moderator who has paged past that group meets it on the next pass from the top; no case shows twice in one pass. Each entry carries the number of reports and whether one says `illegal`. That number is for the queue alone.

A case read shows the reports in the order received, each with its category, ground, explanation, time and, for an `illegal` report, the name and email address. It never shows the reporter's account id: a moderator does not need it to decide, and the plan lets a moderator see nothing else about anyone. Every case read writes one entry to the staff log on the route's transaction: who, the action `case_read` and the case id, never content, a name or an address. A case can hold a reporter's name and email address, and the log is how an owner sees who read it. The read is answered only once the entry committed, and a moderator revoked or stripped of `moderate` since the request was accepted gets `not_staff`.

## Deciding a case

A moderator with `moderate` decides an open case: `no_action`, or `removed`, the content is no longer shown. The outcome is a closed set that suspending and closing accounts will add to. A decision holds the facts article 17(3) of the Digital Services Act asks a statement of reasons to hold:

- what the moderator gives: the outcome; for `removed` the ground, `illegal` or `guideline`, and what it rests on, for `illegal` the law the moderator names (at most 200 characters on one line), for `guideline` the rule; and for every outcome an explanation for the person who will read it, plain text of at most 2000 characters, the rule of a report's explanation. For `illegal`, also whether to delist the post's media (see "Delisting the media").
- what the hub adds without being told: that a report started the case, that no automated means decided, that the decision reaches the whole platform with no end date, the moderator's staff id, and the time, from the database clock.

The repository holds a guideline for comments, not for posts. Until the owner writes the guideline's text for posts, the rules of a `guideline` removal are the report categories.

One decision per case. A decision locks the case row, stores the decision, closes the case, publishes `moderation.post_removed` for a removal and appends the entry `case_decide` to the staff log, and `media_delist` after it for a decision that delists media, in one transaction: all of it commits or none. Each entry names who, the action and the case id, never the ground, the law, the rule, the explanation or a content id. Two moderators deciding at once: the second waits for the row, finds the first decision and is refused with 409 `case_closed`, changing nothing. The same moderator sending the same decision again gets 200 with the first, and nothing is written. A closed case leaves the queue, and `GET /moderation/cases/{case_id}` shows its decision. A new report of the content opens a new case, which the open-case index allows; but a removed post is no longer published, and the report route refuses it with `post_not_found` as it refuses any post that is not published.

A removal reaches the posts module as `moderation.post_removed`, with the case id, the post id and the author's account. The posts module withholds the post from every route and from every module that asks `PublishedPosts`, and keeps the signed post, its record and its manifest, with the case id, so that a later change can lift the decision. On every route that serves posts, to everyone, the author included, a withheld post answers as a deleted one. The author's account export still holds it, and comments and likes stay (see below). The post stays served until the dispatcher has delivered the event; a report that arrives in that time opens a new case for it. `no_action` publishes nothing.

What a withheld post's neighbours do:

- **Media.** Without `delist_media`, not withheld at the provider. The manifest stays, since the post still names it, and the media module refuses to delete it. The hub's provider serves an object to anyone who knows its content id, as it does for a deleted post's objects while their manifest lives, for as long as the manifest lives. Stopping the leases of a withheld post's manifest, so that its objects go when their lease ends, is the next change. With `delist_media`, see "Delisting the media".
- **Comments.** Kept, not served: the comments of the post are listed only for a post `PublishedPosts` finds, and new comments are refused. A comment in review stays waiting and counts against its writer's cap until the writer deletes it or a later change lifts the decision. A deleted post's comments are removed instead. A writer still reads their own published comment under the post by its id.
- **Likes.** Kept, not served: the author's list of likes answers `post_not_found`, a liker's own view shows the post as gone, and new likes are refused.

A deletion removes comments and likes through `posts.post_deleted`; a withheld post publishes no such event, so they stay for the case where the decision is lifted.

### Delisting the media

A moderator who removes a post on the ground `illegal` can set `delist_media`. The event then carries `delist_media`, and the media module's handler `media.delist_removed_media` asks the posts module, through `ManifestUsers::post_manifest` of ws-core, which manifest the post names, and delists every object of it (section 16 of the storage protocol): the hub's hosted provider stops serving the bytes and never stores them again, whatever their leases, the hub issues no grant for them, and every answer that serves a manifest that lists one names it as delisted. That acts on bytes, not on the post:

- It cannot be undone: version 1 of the storage protocol has no relisting. Lifting the decision later can bring back the post, never its media.
- It takes the same bytes out of every other post that holds them, of any account. A viewer of such a post gets the post with the object listed in `delisted`, and the provider answers 404 for it.
- A post can be illegal for its words and carry a harmless picture.

So a person decides it, for this post. It happens when the dispatcher delivers the event, shortly after the answer, as the withholding does. A post its author deleted before then names no manifest, and nothing is delisted: the bytes stay served while that manifest lives, the decision still says `delist_media` and the staff log holds `media_delist`. The time between the answer and the delivery is usually about a second while the worker runs, and longer when a delivery fails and is tried again; the author gets no sign of the decision in it; a second delivery, a post without media and an object already delisted change nothing. The provider of the hub learns of it from inside; a provider run by someone else would learn it only from the delist feed, which is not built.

## Who learns what

No route tells the post's author, or anyone but staff with `moderate`, that a post was reported, by whom or how often, or how a case was decided. The decision stores what the statement of reasons to the author and the outcome to the reporter need; telling them is a later change. A withheld post answers as a deleted one on every route, so no route shows that a moderator took it down. A decision with `delist_media` is the exception: every answer that serves the manifest names its objects as delisted, as section 7.2 of the storage binding asks, the author's own manifest read and every other post that shows the same bytes included, and a grant for the bytes is refused with `delisted`. So the author, and anyone who knows the content id, can learn that the hub delisted the media, though not who decided or why. The reporter's answer names only their own report, so the reporter cannot list or count other people's reports. The staff routes refuse an account's signature.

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
- **Times from the database clock.** A report, a case and a decision are dated by the database's `now()`, and ordered by a sequence the database assigns. Rejected: the hub clock of the identity module, which orders key revocations: no rule here compares a report's time with a revocation.
- **The report categories as guideline rules.** A `guideline` removal names one of the report categories as its rule until the guideline for posts names its own. Rejected: free text, which no statement of reasons can point to and no transparency number can count.
- **A repeat converges only for the same moderator and the same body.** Another moderator, or another body, gets `case_closed`. Rejected: answering the first decision to anyone who decides a closed case, which would let a second moderator believe their decision stood.
- **A removal withholds, it does not delete.** The posts module keeps the post with the case id, and its comments and likes stay. Rejected: deleting the post as its author would, which could not be undone after a successful complaint.
- **The author cannot delete a withheld post.** Their deletion answers as for a deleted post and changes nothing, so the content stays for a complaint. Rejected: letting the deletion go through, which would end the decision's object before a complaint can reach it. An account deletion still removes it, see "Not here".
- **Delisting is the moderator's choice, for an `illegal` removal only.** Rejected: delisting on every `illegal` removal, which would take a harmless picture of a post illegal for its words off every post that shows it, for good.
- **A delisting gets a staff log entry of its own, `media_delist`.** It is the one act of a decision that cannot be undone, so an auditor can count them without reading decisions. The entry commits with the decision and so records the order to delist, not that the hub has delisted. The entry names the case, never a content id. Rejected: only the decision's `case_decide`, which an auditor cannot tell apart from a removal that delists nothing without reading the decisions.
- **The choice rides on `moderation.post_removed`.** The media module subscribes to it as the posts module does. Rejected: a new event `moderation.media_delisted`, which would be published in the same transaction with the same post, and a second hop through the posts module, which would make the posts module publish an event about media.
- **The event names the content kind in its topic.** `moderation.post_removed` is for posts; a removal of a comment or a profile gets its own topic. Rejected: one topic with a kind member, which every handler would have to filter.

## Not here

Each is a later change: telling the reporter the outcome and the author the statement of reasons, in the app and by email; the author's view of their own withheld post, which looks deleted to them too until then; stopping the leases of a removed post's manifest, so that media not delisted goes when its lease ends; relisting; delisting by a media scan hit or by an authority's order without a case; a hash list shared with other platforms; the delist feed for providers run by others; complaints, and lifting a decision; decisions on comments, profiles and stories; keeping removed content for six months against account deletion; how long a closed case and its decision are kept; reports of comments, profiles and stories; reports without an account; the comment appeal as a case; orders of an authority; media scan hits; suspending or closing accounts, and a warning before a suspension; a second moderator for complaints; the Commission's transparency database; setting aside the reports of a person who often reports without ground; how long a closed case keeps a reporter's name and email address, which needs the owner's and a lawyer's word; the transparency numbers; sending email; the admin app.
