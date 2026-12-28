# ws-collaborations

The collaborations module: requests to a person or an organisation to work together, the terms that both sides of an accepted one sign, the project it then has, the drafts of what they agreed on, who belongs to its message thread, and the directory of people who are open to work together, in the Postgres schema `collaborations`. It follows [decision 0011](../../../docs/decisions/0011-collaborations.md). A request holds a title, a brief and the figures its sender attached, and whoever is asked accepts or declines it. Each account chooses who may send it requests. The module knows an account only by the `AccountId` of a signed request. It depends on no other module crate and reads no other module's tables. Through `ws-core` it asks the identity module about accounts, device keys and the hub clock, the directory module which keys are the hub's own, the organisations module who acts for an organisation and whether its page is public, the projects module for a new project, the posts module whether a draft could be published, whose a post is and how often it was viewed, the media module for the manifest of one, the payments module which parts are paid and to give money back, the messaging module which group carries a thread, and the social module about blocks, follows and the band of somebody's followers, the followers of a sender and the likes of a post, and the profiles module whose profile everybody sees.

## Routes

Every route is signed. The account that acts or reads is the signer, or, except in the directory, an organisation if the signed query parameter `organisation` names one of which the signer is an owner or admin. To everybody else that parameter answers 404 `organisation_not_found`. Every answer carries `Cache-Control: no-store`.

| Route | Does | Answers |
|---|---|---|
| `GET /collaborations/requests-from` | Who may send the caller requests. `verified_organisations` for an account that never chose | 200, 400, 401, 404, 410, 413 |
| `PUT /collaborations/requests-from` | Sets that. Requests that are there already stay | 204, 400, 401, 404, 410, 413 |
| `GET /collaborations/reach/{account}` | Whether the caller may send the account a request, limits and earlier requests aside, for the button on its page | 200, 400, 401, 404, 410, 413 |
| `POST /collaborations/requests` | The caller asks an account to work together. A retry with the same `creation_key` returns the request that is there and compares nothing of the body | 201 sent, 200 there already, 400, 401, 404, 409, 410, 413, 422 |
| `GET /collaborations/requests/sent` | The requests the caller sent that are open, accepted or declined, newest first, in pages | 200, 400, 401, 404, 410, 413 |
| `GET /collaborations/requests/received` | The same of those the caller received | 200, 400, 401, 404, 410, 413 |
| `GET /collaborations/requests/ended` | The requests the caller received and can answer no more, for 60 days from their sending | 200, 400, 401, 404, 410, 413 |
| `POST /collaborations/requests/{id}/accept` | The caller accepts a request they received | 204, 400, 401, 404, 409, 410, 413 |
| `POST /collaborations/requests/{id}/decline` | The caller declines one | 204, 400, 401, 404, 409, 410, 413 |
| `DELETE /collaborations/requests/{id}` | The caller takes back a request they sent. 204 also when there is none to take back | 204, 400, 401, 404, 409, 410, 413 |
| `GET /collaborations/requests/{id}/terms` | The terms of an accepted request, for either side | 200, 400, 401, 404, 410, 413 |
| `POST /collaborations/requests/{id}/terms` | A side writes a new version. A retry with the same words finds it | 201 written, 200 there already, 400, 401, 403, 404, 409, 410, 413, 422 |
| `POST /collaborations/requests/{id}/signatures` | A side signs the newest version. A repeat changes nothing | 200, 400, 401, 403, 404, 409, 410, 413, 422 |
| `GET /collaborations/directory` | The people in the directory, in the order of the day, in pages | 200, 400, 401, 410, 413 |
| `GET /collaborations/requests/{id}/parts` | The parts of the terms that hold, with their drafts and figures and where the money of each is, for either side | 200, 400, 401, 404, 410, 413 |
| `GET /collaborations/requests/{id}/drafts/{draft}` | One draft with what verifies it, for either side | 200, 400, 401, 404, 410, 413, 503 |
| `POST /collaborations/requests/{id}/drafts` | The side that delivers a part submits a draft. A retry with the same envelope finds it | 201 submitted, 200 there already, 400, 401, 403, 404, 409, 410, 413, 422, 503 |
| `POST /collaborations/requests/{id}/drafts/{draft}/approval` | The other side approves this draft. A repeat changes nothing | 200, 400, 401, 404, 409, 410, 413, 422 |
| `POST /collaborations/requests/{id}/drafts/{draft}/changes` | The other side asks for changes, with a note. A repeat with the same words changes nothing | 200, 400, 401, 404, 409, 410, 413, 422 |
| `POST /collaborations/requests/{id}/drafts/{draft}/figures` | The side that delivered a part, which is live, shares its likes and views of now. A repeat changes nothing | 200, 400, 401, 404, 409, 410, 413, 422 |
| `POST /collaborations/requests/{id}/parts/return` | The side that pays takes back the money for a part that did not come. A repeat changes nothing | 200, 400, 401, 404, 409, 410, 413 |
| `GET /collaborations/directory/entry` | What the caller says in the directory, and the band that others read there, or would read if the caller joined now | 200, 400, 401, 410, 413 |
| `PUT /collaborations/directory/entry` | The caller joins the directory, or changes what they say there | 200, 400, 401, 410, 413 |
| `DELETE /collaborations/directory/entry` | The caller leaves it. 204 also when they were not in it | 204, 400, 401, 410, 413 |
| `GET /collaborations/requests/{id}/thread` | The message thread of an accepted request, for each person who belongs to it. It takes no `organisation` | 200, 400, 401, 404, 410, 413 |
| `PUT /collaborations/requests/{id}/thread/people/{account}` | For an organisation, an owner or admin adds a member to the thread. With one's own account: that one takes part, which whoever hides the membership has to say. A repeat changes nothing | 204, 400, 401, 404, 409, 410, 413, 422 |
| `DELETE /collaborations/requests/{id}/thread/people/{account}` | Takes either back. 204 also when there is nothing to take back | 204, 400, 401, 404, 410, 413 |

Rate limit classes of `ws-api`: setting who may ask is `block`, open to a suspended account, because it protects from others. Sending, answering, taking back, writing terms, signing them, submitting drafts, answering them, sharing figures, naming people for a thread, and joining and leaving the directory are `invitation_write`, of which a suspended account may only take back and leave. For an organisation a suspended person takes back nothing but their own word that they take part in a thread. The reads are `account_read`. See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers.

Bodies:

- `GET` and `PUT /collaborations/requests-from`: `{"requests_from": "everyone"|"verified_organisations"|"following"|"nobody"}`. `following` means the accounts that the one who is asked follows. An organisation follows nobody, so for one it is `malformed`.
- `GET /collaborations/reach/{account}`: `{"reachable": true}`.
- `POST /collaborations/requests`: `{"account": "<32 hex digits>", "title": "...", "brief": "...", "figures": {"followers": true, "post_ids": ["<66 hex digits>"]}, "creation_key": "<32 hex digits>"}`. `figures` and both of its members may be missing. Answers a request: `{"id", "account", "title", "brief", "figures"?, "state", "sent_at", "expires_at", "ended_at"?}`. `account` is always the other side, and missing once its account is deleted. `is_organisation` is there, and true, if that is one. `ended_at` is there once it was answered. `removed` is there, and true, once a moderator removed an answered one, whose `title` and `brief` are then empty. `figures` is there if the sender attached some: `{"followers"?: 1200, "posts": [{"post_id", "likes", "views"}]}`, see "The figures in a request".
- `GET /collaborations/requests/sent` and `/received`: `{"requests": [<a request>], "next_cursor": "..."|null}`, with a `cursor` and a `limit` of 1 to 100, 50 by default.
- `GET /collaborations/requests/ended`: the same pages, with `{"id", "account", "title", "brief", "sent_at"}` for each request, and `is_organisation` as above.
- `POST /collaborations/requests/{id}/terms`: `{"number": 1, "owner": "first"|"second", "answer_days": 7, "change_rounds": 2, "public_days": 90, "shares_figures": true, "title": "...", "agreed": "...", "parts": [{"kind": "post"|"story", "by": "first"|"second", "last_day": 20833, "shows": "...", "price": 50000}], "payer": "first"|"second", "note": "..."}`. A price is in euro cents. `price` and `payer` are missing where nothing is paid. The first side is who sent the request. `last_day` counts days since 1970-01-01.
- `POST /collaborations/requests/{id}/signatures`: `{"number": 1, "signature": "<envelope>"}`.
- All three routes of the terms answer `{"side", "holds": 1|null, "project": "<32 hex digits>"|null, "organisations": ["first"|"second"], "versions": [{"number", "written_by", "written_at", "note", "terms", "signatures": [{"side", "account", "signature", "received_at"}]}]}`. `side` is the side that reads, `holds` the number of the version that holds, `organisations` those of `first` and `second` that are organisations, `project` the project they have, and `terms` the exact bytes that a side signs. `removed` is there, and true, once a moderator removed the request. Bytes are in base64url without padding.
- `GET /collaborations/directory`: `{"people": [{"account": "<32 hex digits>", "topics", "languages", "work", "band", "reachable": true}], "next_cursor": "..."|null}`, with a `cursor`, a `limit` of 1 to 100, 50 by default, and the filters `topic`, `language`, `work` and `band`, each at most once. `work` is `paid` or `unpaid`, and each also finds who looks for both. `reachable` says of each person what `GET /collaborations/reach/{account}` says, so it is false for the caller.
- `POST /collaborations/requests/{id}/drafts`: `{"number": 1, "part": 0, "post": "<envelope>"}`, and for a part that is a story `"story"` in place of `"post"`, with `"mention"` if it mentions somebody, as `PUT /stories/{story_id}` takes them. `number` is the version that holds and `part` the place of the part in it, from 0. The body is as large as that of `PUT /posts/{post_id}`.
- `GET /collaborations/requests/{id}/drafts/{draft}`: `{"post"|null, "story"|null, "mention"|null, "submitted_at", "manifest"|null, "manifest_received_at"|null, "delisted": [...], "directory": {"key_standings", "hub_key_certificates"}}`. An app verifies it by section 10 of the [protocol](../../../docs/protocol/collaborations.md). `delisted` names the objects of the manifest that nobody shows. For the other side a picture that a list of known pictures knows is among them, because the hub would withhold the published post for it.
- `POST /collaborations/requests/{id}/drafts/{draft}/changes`: `{"note": "..."}`, of 1 to 500 characters.
- `POST /collaborations/requests/{id}/parts/return`: `{"number": 1, "part": 0}`, as for a draft.
- `GET /collaborations/requests/{id}/parts`, the routes that change a draft and the one that takes money back answer `{"paid_work_open", "commission"|null, "holds": 1|null, "parts": [{"money": "not_paid"|"paid"|"released"|"returned"|null, "drafts": [{"id", "submitted_at", "answer_by", "answer": "approved"|"approved_by_silence"|"changes"|null, "answered_at"|null, "note"|null, "live_at"|null, "figures_due"?, "figures_at"?, "figures_record"?}]}]}`, with the parts in the order of the terms and the newest draft first. `id` is the id of the post or story. `money` is null without a price. `commission` is what the hub would write into a new version now, in hundredths of a percent, and null while the hub takes no prices.
- `PUT /collaborations/directory/entry`: `{"topics": ["film", "music"], "languages": ["de", "en"], "work": "paid"|"unpaid"|"both"}`, with 1 to 3 topics of the list that posts have too (`ws_core::Topic`) and 1 to 5 languages, codes of 2 or 3 lowercase letters. It and `GET` answer `{"entry": <those words>|null, "band": "under_1000"|"from_1000"|"from_10000"|"from_100000"|"from_1000000"}`.
- `GET /collaborations/requests/{id}/thread`: `{"open": true, "group": "<64 hex digits>"|null, "side": "first"|"second", "people": [{"account", "side"}], "waiting": ["<account>"]}`. The outer `side` is that of the caller. `named` is there, and true, for a member that an owner or admin of the caller's side added. `left` is there, and true, for somebody who left the group. `waiting` holds who of that side would belong to it, but hides the membership and did not say that they take part: all of them for its owners and admins, at most themselves for everybody else. Both lists are by account id, since another order would tell the other side who is an owner or admin. `PUT` and `DELETE` have no body.

A title has 1 to 100 characters by the rules of a display name, a brief 1 to 2000 with at most 60 line breaks by the rules of a bio (`ws_core::text`).

The codes of these routes: `not_reachable` (422), `request_open`, `asked_recently`, `open_request_limit_reached`, `daily_request_limit_reached`, `request_answered` and `page_not_public` (409), `request_not_found` and `post_not_found` (404), `invalid_title` and `invalid_brief` (400). Those of the terms: `invalid_terms` and `invalid_note` (400), `paid_work_closed` (403), `terms_changed`, `version_limit_reached`, `page_not_public`, `price_fixed` and `request_removed` (409), `last_day_passed` and `not_reachable` (422), and for a signature that does not verify the code of section 8 of the [protocol](../../../docs/protocol/collaborations.md): 403 for a wrong key, signature or person, 422 for other terms or a time that lies ahead, 400 for bytes that do not parse. Those of a draft: `part_not_found` and `draft_not_found` (404), `draft_waits`, `draft_changed`, `no_rounds_left`, `part_live`, `part_not_paid`, `part_disputed`, `draft_used`, `figures_agreed`, `terms_changed` and `request_removed` (409), `wrong_account` (403), `last_day_passed`, `missing_partnership_label` and `not_reachable` (422), and every refusal of `PUT /posts/{post_id}` for the post itself. Those of taking money back: `part_not_found` (404), `part_open`, `part_live` and `terms_changed` (409). Those of the thread: `request_not_found` (404), also for whoever neither belongs to it nor stands under `waiting`, and for a member who wants to take part and was not added, `not_a_member` (422) and `thread_people_limit_reached` (409). `src/error.rs` lists every code of this module.

## Who may ask whom

`not_reachable` stands for every reason alike: the setting, a block in either direction, the caller's own account, and one that is closed, deleted or unknown. It comes before every other refusal of a request, so the rest tell the caller only about their own.

An organisation is one side, whichever of its owners and admins acts: it has one setting, and the limits below count for it, not for them. It sends and is asked while its page is public, which is while it is verified and no decision withholds the page. Otherwise it gets `page_not_public`, and whoever asks it `not_reachable`. `verified_organisations`, the setting of everybody who chose nothing, therefore means every organisation that sends. No hub has accounts of organisations yet ([decision 0007](../../../docs/decisions/0007-organisation-voice.md)), so there the setting reaches nobody.

One request between two accounts is open at a time, whoever asked. After a no the same account asks again in 30 days, and whoever said no may ask at once. Whoever takes a request back asks the same account again in 7 days, and whoever sent one that a moderator removed 30 days after its sending. An account has at most 20 open requests it sent and sends at most 10 in 24 hours, those it took back included.

## The figures in a request

Counts are for their owner alone ([the plan](../../../docs/PLAN.md), "Counts"), so the other side of a request learns only what the sender attaches: how many follow the sender, and the likes and views of up to three of its posts. For an organisation that is its followers and the posts in its voice, which its owners and admins read anyway.

The hub writes the numbers in the transaction that stores the request, so they are those of its `sent_at`. The sender chooses them anew for each request and sends no number, and nothing changes them later: a retry answers the first ones, and the deletion of a post takes its numbers out of no request. The views of the last half minute may be missing (see "Views" in the [posts module](../posts/README.md)). Any other post than one of the sender's own that everyone reads answers `post_not_found`, whatever the reason, and nothing is sent.

Both sides read the figures in their lists and in their export. No other route has them, and staff with a case read the title and the brief alone. Taking the request back deletes them, and so does the deletion of the sender's account. While a moderator's removal stands, neither side reads them, also not in the export. The list of the ended ones never has them.

## States

A request is open for 30 days. Then it is expired. An accepted or a declined one stays in both lists. A withdrawn or an expired one leaves them and answers 404 `request_not_found` to whoever it asked. That account still finds it in the list of the ended ones, to read and to report it.

While a block stands between the two or a moderator has closed the sender's account, the one who is asked neither answers an open request nor sees it in the list of those they received. It stands among the ended ones, so that somebody can block first and report then. To the sender it stays open. Once the block is lifted it is back in its list, if it has not expired. A request that was answered stays in the list: it can neither expire nor be withdrawn, so its absence would tell of the block.

A task of the worker removes a request that was declined, withdrawn or never answered 184 days after its end, once an hour. An accepted one stays, because the later steps build on it.

The list of the ended ones never says why a request is there: a withdrawal, the 30 days, a block or a closed account. It has no time of the end, and keeps each for 60 days from its sending, whatever ended it. Otherwise somebody could tell a block by the other side.

## A removal by a moderator

The [moderation module](../moderation/README.md) asks `RequestRecords` for what one side wrote in a request: the title and the brief, if it sent it, the newest version of its terms with the note, the words of its drafts that the hub keeps, and what it said to drafts of the other side. A side can report it in whatever state it is, also behind a block. A removal puts the id of its case into `removed_by`, and a reversal takes it out. While one is there:

- Nobody finds or accepts an open request. A new one between the two may be sent, by its sender after 30 days.
- An answered one stays in both lists, without its title, brief and figures.
- Neither side writes or signs terms: `request_removed`. Both read the versions that both signed, with their bytes and signatures and without the notes, and no other version.
- The export of each side has the same, and beside it that side's own title, brief, versions and notes, but no figures.
- The project stays as it is. It has its own report.

## Terms

The two sides of an accepted request write versions of their terms. A version never changes. It has a number, which its writer gives: one more than the newest they read. If somebody wrote one in between, the answer is `terms_changed`, so nobody replaces words they have not seen. The hub sets the request and the two sides in the terms itself, trims the texts, and checks the rules of section 6 of the [protocol](../../../docs/protocol/collaborations.md). The bytes it answers are the ones a side signs. Beside them stands a note of up to 500 characters, which neither side signs.

Only the newest version can be signed. The hub verifies the signature as section 8 of the protocol says, with its own clock as the time of receipt. A version holds once both sides signed it, and until both signed a newer one. Nobody takes a signature back. Whoever signed and no longer wants to agree writes a new version, and then the other side cannot sign the old one.

The last day of a part has not passed when a version is written or signed, and is at most 366 days ahead. A part of the version that holds may stay as it is in a new one, also after its last day.

Behind a block, or once the account of the other side is closed or deleted, neither side writes or signs. To the side that is left all these answer `not_reachable` alike. Behind a block both go on reading. Of a side that is closed the other goes on reading everything, and of one that is deleted what both signed. The terms of one request have at most 100 versions of at most 32,768 bytes each. One side alone can write them all, and then nobody can change the terms any more: the two begin again with a new request. A route answers three of them: the newest, the one before it, from which an app shows what changed, and the one that holds. The export has all.

## Prices

A part has a price if the terms name the side that pays. That side is an organisation, and the page of every organisation in the request is public when a version with prices is written and signed. No hub takes one yet: without `ws_core::PaidWorkOpen` in the `AppState` both answer `paid_work_closed`. It holds the source of the hub's rate, which the hub writes into the terms as the commission. While the terms that hold have a price, every new version keeps their commission.

The payments module asks `SignedParts` (`ws_core::AgreedParts`) what a part costs, who pays and who delivers it. A part is to pay in the version that holds, from 45 days before its last day until that day is over, and not after a removal of the request. Its key for the payment comes from its words, as for its drafts, and not from its price, so nobody pays it twice under two prices.

A new version keeps the price of a part that somebody paid or submitted a draft of, or it leaves the part out: `price_fixed`. A part that left comes back with a price only if neither happened, so a draft that nobody had to label never goes live as paid work. The hub looks when the version is written and again at each signature, since somebody can pay in between. The second signature gives back the money of the paid parts that the version leaves out (`ws_core::PartMoney`), in its own transaction, and ends the open pages of the others. A charge asks for the request too, so of the two the second sees what the first did. Of two parts with the same words and different prices the order counts: whoever signs one of them away should sign the last.

**The money of a part.** A part with a price takes a draft only while its money is there: `part_not_paid`. The money moves with the publication, in its transaction. If it is gone by then, or the payer's bank asks for it, nothing is published. For a story that is the moment it runs, and its end after a day changes nothing. From then on the [payments module](../payments/README.md) counts the seven days and lets the money go. Rejected: a task here. When an account is deleted its drafts go, and the task could no longer find the live part.

From the day after the last day the side that pays can take the money back, unless a draft waits for its answer or was approved in the last 3 days: `part_open`. It works also behind a block, and after the other account was closed or the request was removed. An owner or admin does it for an organisation, since they can sign the part away too. Whoever comes first counts, the publication or the payer. While the payer's bank asks for the money, the return is noted. If the bank only inquires and has taken nothing yet, the money goes back at once, which ends most inquiries. Otherwise it waits for the bank: if the bank gives the money to the payer, the hub sends nothing. A part whose money went back is over: it takes no draft and holds nobody in the project.

Both sides read where the money is, without an amount or a reason: `not_paid`, `paid`, `disputed`, `released` or `returned`.

**While the payer's bank asks for the money** of a part that waits or is live, both read `disputed`, because whoever delivers has to know it before they go on working. The part takes no new draft: `part_disputed`. A draft that waits is answered as always, and silence is a yes, but nobody publishes it before the bank has decided. The seven days of a live part run, and its money waits. If the bank decides for the payment, the part reads `paid` again, and otherwise `returned`. Rejected: `part_not_paid` for the draft. The part was paid, and an app would send the other side to pay.

## Drafts

A draft is the signed post that would go live. The side that delivers a part submits it, until the last day of the part has passed. The posts module checks it with the code of a publication (`ws_core::PostDrafts`), so nobody approves a post that the hub would refuse, and publishes nothing. For a part with a price the draft carries the paid-partnership label, or the answer is `missing_partnership_label`. A draft of a story is a signed story, which the stories module checks in the same way (`ws_core::StoryDrafts`). For a photo or a video it names a manifest that lasts, because the other side has days to answer, and a story that runs loses its media after one. So nobody can publish the draft of a photo or video story by mistake: the hub refuses such a manifest. A text story names no manifest, so for the five minutes after its signing its author can publish the draft without a yes.

The two sides read a draft, for an organisation its owners and admins, and nobody else: no other member of the project. A moderator reads its words, not its photos, in the case that a report of the request opens. `GET /media/relay-for-members/{post_or_story_id}/v1/objects/{object_id}` serves the same people the photos of a draft that are on a node (`ws_core::CollaborationDrafts`). After a removal of the request nobody reads drafts, and none is submitted. Behind a block both go on reading, and none is submitted.

A part is known by its words: its kind, its side, its last day and its text, and by which one it is of several that are alike. A new version of the terms that keeps a part keeps its drafts. One that changes a word of it has another part, and both sides signed that the old one is gone.

The other side answers a draft by its id: it approves it, or it asks for changes with a note. The answer is final, so of two admins of an organisation who answer at once the first counts, and the other reads `draft_changed`. After changes the side that delivers submits another draft, as often as the terms name rounds. When none is left the other side approves or stays silent, or both agree on other terms. After an approval another draft may come too, for example when its author found a mistake: it waits for an answer of its own, and the earlier approval counts for nothing. Only the newest draft of a part keeps its post and its manifest. Of the others the time, the answer and the note stay.

Silence is a yes. On the day before `answer_by` the worker (`answer_drafts`, each minute) sends the reminder, and at `answer_by` it approves. If the reminder comes late, `answer_by` moves with it, so a whole day always lies between the two. If the days were over before the hub stored a reminder, they begin again. The silence of a side that cannot answer says nothing: while a block stands between the two, an account is closed or deleted, the request is removed, or the person is suspended, for an organisation all its owners and admins. The worker looks once an hour whether that is so. Afterwards a new reminder comes first.

`DraftManifests` tells the media module that a draft needs its manifest. So nobody deletes the manifest while the draft is there, and the hub renews the leases of its media as it does for a published post.

An approved draft goes live when its author publishes it, with `PUT /posts/{post_id}` like any post. The posts module asks here first, in the transaction of the publication (`ws_core::CollaborationDrafts`): it refuses a draft with `draft_not_approved` unless it is the newest of its part, the other side approved it, and the terms that hold still name the part. So a draft that was sent for approval never appears before the yes. A post under any other id is no part and needs no approval. The hub does not prescribe on which page the post shows, and an approved draft may go live after the last day, too. An approval stands behind a block that came later. The receipt time in the publication record is the one of the draft, so a draft goes live also when the device that signed it was revoked since. Once the part is live it takes no more drafts, and `GET /posts/{post_id}` serves the post.

A story is signed when it runs, so it is another envelope than its draft and names a manifest that expires. Its author names the approved draft in `PUT /stories/{story_id}`, and the stories module asks here whether the story shows the same: the account, the block with its original, the words, the language, the label and the mentioned account. Without `draft` a story is no part. The approved draft stays for both sides when the story has ended, with its photo or video, for 191 days: 7 until the part is done and 184 after. The hub forgets whom it mentions when the story runs, so that the mentioned person takes their name out in one place.

A part is open until it is live, its money went back or its last day is over, and longer while a draft waits for its answer or was approved in the last 3 days. While a part is open, neither side leaves the project or is removed from it, and nobody archives it: the projects module answers `part_open`. That ends where the two can no longer work on it: behind a block, after an account was closed or deleted, and after a removal of the request.

60 days after the last day of a part the hub forgets the content of its drafts that did not go live, and releases their manifests (`forget_old_drafts`, each hour). One that still waited then waits no longer.

## The figures of a part

The other side reads no likes and views of a part but those that were shared with it. The hub takes both numbers once for a part, and nothing changes them later. There are two ways:

- **The terms that hold share them** (`shares_figures`). Then the worker takes those of a post 7 days after it went live (`take_figures`, each hour), and those of a story when it ends. `figures_due` names the next time it looks, or the end of the story, for both sides. It promises no figures. Until then the side that delivered a post cannot share them itself (`figures_agreed`), so it does not choose the best day.
- **The terms do not.** Then that side, for an organisation an owner or admin, may share those of a post at any time after it went live, as they are at that moment.

A story keeps no numbers after its end. So the stories module hands the views of each part among the stories that end to this module, in the transaction that forgets them (`ws_core::CollaborationDrafts::stories_ended`), and this module adds the likes. The terms that hold then decide, and later ones come too late. There are no figures of a story that its author deleted before, that a moderator withholds at its end or that was taken off its project. The record names the draft that both sides know, and not the story.

The worker takes none of a post that is deleted or that a moderator withholds, and none while the terms do not share them. It looks again each day, until 60 days after the part went live. `figures_due` moves on with it. So the worker takes them later once the post is back or both sides agree on it. After that the side that delivered it can share them itself. Whichever came first counts. A block, a closed account and a removal of the request do not keep the worker from taking them, but the rules for reading drafts hold for them too, so nobody reads them while a removal stands.

`figures_record` is the hub's signed statement of the two numbers and their time (section 11 of the [protocol](../../../docs/protocol/collaborations.md)), which the other side can keep. The hub keeps the numbers and signs them at each read with its media key of the day, through `ws_core::FiguresSigner`. While that key may not sign, `figures_record` is missing beside `figures_at`, and both sides read and answer their parts as before.

The author may delete the post afterwards, and the figures stay. They go with the drafts of the side that delivered it, when its account is deleted. Staff read them nowhere, a case has no copy of them, and for everybody else likes and views stay what they are: for their owner alone. No device signs them, so the revocation of a device changes nothing.

## The project

## The project

The second signature under the first version that holds makes the project, in the same transaction. The title is its name, and it is private. The side that the terms name owns it, and the other is an admin. From then on it is a project like any other, so its members change it in the [projects module](../projects/README.md): who owns it, its name, who else belongs to it. A newer version of the terms does none of that, and is refused if it names another owner. The request keeps the id of the project, also after that is gone, so no second one is made.

An organisation owns and joins projects while its page is public. If the page of the side that signs second is not, the answer is `page_not_public`, and `not_reachable` if it is the page of the other side.

## The directory

A person who wants to be found for work together joins the directory, and leaves it at any time. Nobody is in it who did not choose so. It lists people only. An organisation is found through its own search.

An entry shows the band of the person's followers. This is the one place where others learn something about somebody's followers, so the answer to a person who has not joined holds the band that would show. The band never comes with a number.

The band is taken when the person joins and then once a month: in the first hour of the month, in UTC, a task of the worker gives every entry the band of that moment. A change of the entry does not take it again.

Every signed-in person reads the list, with or without an entry of their own. Nobody else does, so the choice of an account to be read by signed-in people only needs nothing here. The list leaves out whom the reader blocks or is blocked by, who is deleted, closed or suspended, who takes requests from nobody, and whose profile nobody is shown, because they have none or a moderator withheld its handle. Their entries stay, and show again once that ends. A page is never short for them.

Who takes requests, but not from the reader, stands in the list with `reachable` false, so that the app can say so and leave out the button. The setting itself shows to nobody.

The order is shuffled anew each day, in UTC, and is the same for every reader. The place of an account comes from the day, its id and a secret of the hub, so nobody can make an account that stands first on a day they choose. Nothing moves anybody up, and nothing can be bought. Whoever reads on past midnight stays in the order they began with. A cursor of an earlier day than yesterday is `invalid_cursor`.

**What a watcher can learn.** A band begins up to a tenth above its round number. How far is a secret of the hub, different for each account and always the same for it. So whoever follows and unfollows somebody with many accounts, and compares the months, learns their number of followers to within a tenth at best, and only near the limit of a band. A band is never too high: `from_1000` means at least 1,000 followers, but somebody with 1,050 may still read as `under_1000`. When the band changes, a watcher knows that the number passed the limit since the last month. Who follows somebody shows nowhere. The [social module](../social/README.md) works out the band and holds the secret, which stands in no answer, log line or export.

## The message thread

An accepted request has one encrypted thread, a group of the [messaging module](../messaging/README.md#the-thread-of-a-collaboration). This module says who belongs to it and knows nothing of what they write. `thread()` in `src/thread.rs` works the list out for each question and stores only what was said about the members:

- A side that is a person.
- Of an organisation its owners, its admins, and the members one of them added for this request, at most 20. That counts only for the membership in which it was said, so whoever leaves and joins again is not in by an old word, whether or not the hub handled the event of the leave yet.
- Of these, whoever hides the membership only once they said so themselves, for this request. Nobody can say it for them: some hide for their safety, and the other side reads who takes part. An owner or admin says it at once, everybody else after they were added. Whoever begins to hide leaves the thread unless they had said it. Whoever was taken out and added again says it again. If an admin who said it is lowered to member and added later, that word still counts.
- Nobody whose account is closed or deleted. Somebody whom a moderator closes comes back with the reversal.

Whoever hides the membership and is added gets a notification (`thread_offered`), which leads them to the thread to say it. It goes with the wait: once they said it, are taken out or no longer hide, it is gone. Nobody else is told. The owner or admin who added them reads that they wait, as before. Whoever does not hide is brought in by a device of somebody in the thread, and finds the conversation in their app.

The thread is open while no block stands between the two sides, neither side is closed, no moderator removed the request, and both sides have somebody. While it is not, nobody writes, and `open` gives no reason. A block or a removed request takes nobody out, so the thread is open again after an unblock or a reversal. The two sides are the accounts of the request. A block between two people of whom one stands there for an organisation changes nothing here: the rule for groups holds (section 7.2 of [the messaging protocol](../../../docs/protocol/messaging.md)).

What is taken back and the deletion of a side publish `collaborations.thread_people_changed`, which names the request and nobody. A new name publishes nothing: a device of a member reads the list and brings the person in. When the account of one side is deleted, the thread of a request without signed terms ends for all. Where both signed, the other side stays in it and the thread is closed.

## What the other side is told

A new request, a yes, a new version, a signature, a draft, each answer to one and the reminder each publish `collaborations.changed` (`ws_core::CollaborationChanged`) in their transaction, with the request and the side to tell: the one that did not cause it, and for the reminder the one whose answer is missing. The offer of a thread publishes it too, with the member it is for. The payments module publishes it when a part is paid or its money went back. A repeat publishes nothing. Neither does a no or a withdrawal. The [notifications module](../notifications/README.md) makes the notification. When the account reads its list, that module asks `RequestRecords`, the implementation of `ws_core::CollaborationRequests`, what the account is to the request now: asked, or a side of an accepted one. The answer keeps to the rules of the lists above, so a notification stays no longer than the request it leads to.

## Deleted accounts and export

The deletion of an account removes its setting, its entry in the directory and every request it sent or received. From the moment the hub accepts the deletion no list shows them.

A request for which both sides signed terms stays for the other side until its account is deleted too. It keeps the versions that both signed, with both signatures and with the person who signed. The hub forgets whom a draft of a story mentions when that account is deleted, if the story did not run before. The title, the brief and the figures, if the deleted account sent them, its drafts, its notes, also those on the drafts of the other side, and every other version go.

The section `collaborations` of the export has a `setting`, if the account chose one, a `directory_entry` with the band that others read, if it stands in the directory, a `request_sent` for every request it sent, in every state, and a `request_received` for each that its own list shows. That leaves out the withdrawn and the expired ones, which the hub removes 184 days after their end, and open ones that are behind a block or that a moderator removed. After an accepted request follows a `terms` for each version of its terms and a `draft` for each draft, with the signed post or story if the account submitted it and the hub still has it, and with `figures_at` and the `figures` of its part, if the hub took them: `{"likes", "views"}`. The hub signs the export as a whole, so there is no record of them in it. While a decision withholds the request, the drafts of the other side are left out, except for those that the account wrote a note to. A `named_for_thread` stands for what was said about a member and a thread, that they were added and that they take part, in the export of the organisation and in that of the member.

## Storage

Eight tables: `sides`, with an account and who may ask it, `requests`, `terms` with a row for each version, `signatures`, `drafts`, `directory` with a row for each person in it, `directory_key` with the secret of its order, and `thread_people` with the members who were added to a thread or said that they take part. The view `agreed` names the versions that both sides signed. Whoever sends a request locks the rows of both sides in `sides`, in the order of their ids, after the standing of both accounts. So the setting, the limits and the rule of one open request hold for two that are sent at once. Whoever writes or signs terms locks the row of the request after the accounts and the block, so of two at once the second sees the version of the first. A report takes the same lock shared and a removal takes it alone, so the case has the newest words, and nobody accepts, writes, signs, submits, answers or shares figures beside a removal. The worker takes the locks of somebody who answers, in the same order. For figures it locks the request alone, so new terms come before or after it. The numbers are columns of `drafts`, because a part has one draft that went live. A draft locks its media manifest before the accounts, as a publication does. That is why `removed_by` is a column of `requests`.

## Decisions

The decisions of the product are in 0011. Those of this step:

| Question | Decision | Rejected |
| --- | --- | --- |
| Who may ask an account that chose nothing | Verified organisations, in the one constant `RequestsFrom::DEFAULT`. An account that chose nothing has no value stored, so a change of the constant reaches it | Storing the default for each account: a change would have to rewrite them, and nobody could tell a choice from a default |
| Work with a price and partnerships | A request does not say which kind it is or who would pay, because no hub is open for paid work. Both come with the step that opens it | The fields now: people would ask for paid work that no hub takes |
| The figures in a request | Numbers in the request, taken once | Reading them anew for each reader: a view into the account that nobody ends. Numbers that the sender types: nobody could trust them. A signed report as for a part: the hub answers for its own list, and nobody carries a request elsewhere |
| A post whose author deletes it after the request | Its numbers stay in the request | Removing them: the request would say something else than what was sent, and the sender can take back an open one |
| Asking again after taking a request back | After 7 days, so that one person reads at most one text a week from the same sender this way | At once: ten texts a day could reach one person. After 30 days as after a no: whoever took one back to correct it did nothing wrong |
| How a request expires | It has a time, and every read compares it | A task that sets the state: until it ran, a request would be open for one reader and expired by its date |
| What becomes of an open request when a block comes | The one who is asked no longer sees it, and the sender goes on seeing it | Ending it: the sender would read that, and know. Showing it on: who blocks somebody wants to hear nothing of them |
| An organisation whose page is not public | It sends no request and gets none. What it has goes on: it answers, takes back and reads, and it signs until a project has to be made | Ending its requests: a proof of the website that fails for a week would end them for good |
| Limits | In the table, by counting | A rate limit class of its own: it counts tries, also refused ones, and starts at zero with each restart |
| The number of a version | The writer gives it, and the hub takes only the next one | The hub counts: of two who write at once the second would replace words they never saw |
| Reading the terms | One answer with the newest version, the one before and the one that holds | Every version at once: up to 3 megabytes. A list and a route for each version: no screen shows an older one, and the export has them |
| Another price for a part that has a draft | Not possible. The other side answers a draft for the price it read, and a draft for a part without a price needs no label | Only a paid part keeps its price: an approved draft could go live as paid work that nobody labelled |
| Taking a signature back | Only by a new version | A route for it: it could cross the other side's signature, and one of the two would believe in terms that do not hold |
| Terms behind a block | Reading goes on, writing and signing end | Hiding them: both signed them, and their absence would tell of the block |
| What both signed, after one account is deleted | It stays for the other side until its account goes too, as 0011 says. The signatures name the persons, and with them an admin who signed for an organisation | Removing the names: a signature without its signer proves nothing to the side that is left |
| The role of the side that does not own the project | Admin, so it invites and changes members too | Contributor, which can post and nothing else: both sides run the work |
| The owner in a newer version | Stays as in the version that holds | A new version hands the project over: the project may have another owner by then, or be gone, and a signature would move what a member decided there |
| When the project is made | With the first terms that hold, and never again | Again after it was deleted: whoever deleted it wanted it gone |
| A no | The sender is not told, and sees it in their list | A notification: it would hand somebody a rejection at a time they did not choose, and there is nothing to do |
| What both signed, after a removal | It stays, with its bytes and both signatures, and `removed` tells the app to say that a decision ended the writing | Withholding the version that holds the removed words: each side needs it to prove what was agreed, and could still show it from its export |
| Asking again after a removal | The sender after 30 days from the sending, as after a no; the other side at once | At once: the same words could come again within the minute. Never: the next request can be a decent one, and there is a report for it |
| How long an ended request can be read | 60 days from its sending: its 30 days, and 30 more to report it | Counting from the end: an open one behind a block has none, so it would stand there longer than the others |
| What a draft is checked by | The code that publishes a post, which stops before it writes. So the two cannot differ | A list of the checks in this module: it would miss the next one |
| What names a part in the drafts | Its words, and which one of several alike | Its place in the terms: a new version could move the drafts of one part to another. A number that the terms carry: the signed bytes of version 1 have none |
| What an approval is | A signed request that names the post id. The hub keeps the answer | A signature that both can show, as under the terms: the terms are signed because they are the agreement, and an approval only lets the post go live, which then shows itself |
| The silence of a side that cannot answer | Says nothing, and after that a new reminder comes first | Counting on: whoever is blocked or suspended could not say no. Ending the part: a block would end work that both signed |
| Taking an approval back | Not possible | Until the post is public: the side that delivers would plan with a yes that is none |
| A draft that waits | Its author cannot take it back, and waits for the answer | A route for it: whoever asks for changes says the same, and the days to answer would begin again |
| What a draft shows of its media | The originals its manifest names | Smaller pictures and videos that play everywhere: the hub makes them for published posts, and a draft may never be one |
| The words of an entry in the directory | Topics, languages and the kind of work. The app shows the profile's bio beside them, which has its own report | A sentence for the entry, as 0011 had it: nobody could report it, and a moderator could not remove it |
| When the band is taken | On joining and in the first round of a month, and stored | At each read: whoever looks every hour sees the moment of the thousandth follower and knows the number. At each change of the entry: whoever leaves out a topic would show a new band |
| The limits of the bands | Up to a tenth above the round number, secret and fixed for each account | The round numbers: whoever adds and removes followers of their own around the turn of a month finds the exact number. A limit drawn anew each month: the average of many months gives the number too |
| The order of the directory | Shuffled each day, the same for everybody, by a hash with a secret | The largest band first: a ranking by reach. The newest first: whoever leaves and joins again stands on top. A hash without a secret: somebody could make accounts until one comes first |
| Who has no profile | Is left out until they have one | Showing the entry: the app could show nothing but an id |
| Who takes requests from nobody | Is left out until they change that | Showing the entry: it says that somebody is open to work, and nobody could ask them. Refusing one of the two settings: the order in which somebody sets them would matter |
| Who takes requests, but not from the reader | Stays in the list with `reachable` false | Leaving them out: most people keep the default, so a person would read an almost empty directory and no word why |
| Where an approved post goes | Where its author publishes it. The app puts it on the author's own page, and other pages come afterwards | The project alone: the terms do not say it, and while the project is private only its members would read the post |
| What ends an open part early | Terms without the part that both sign, or a block | A button for one side: the other relies on a part that both signed |
| What both sides keep of a story that ran | The draft that the other side approved, which shows the same | The story itself: its media end after a day, its leases with them, and the record would need a second copy of both. A longer life for every story: people post them because they end |
| How long an unpublished draft is kept | 60 days after the last day of its part | For good: nobody but the two sides saw it, and its photos take the author's space |
| Who names a member for a thread | The owners and admins of the organisation, for the owner of the platform to confirm. They answer the request too | Any member: somebody could bring themselves into a talk with a stranger |
| A block or a removal while a thread is there | It falls silent for all and nobody is taken out | Ending it: a block that is lifted or a decision that is reversed could not bring it back |
| A block between one person of an organisation and the person on the other side | Both stay in the thread, as in every group. The device of whoever blocked hides what the other writes | Taking that one out: it would tell them at once who blocked them, and whoever blocks could not report them from the thread any more. Closing the thread: the quarrel of one would stop the work of the organisation |
| A member who hides the membership | Belongs to a thread by their own word alone | A sentence beside the setting: the other side would read their name from the acceptance on, before they knew of the request. Letting any hidden member take part without being added: nobody below admin brings themselves in, and one who was taken out could come back |
| How far ahead a last day lies | At most 366 days | No limit: a mistyped year holds both sides to a part that never comes due |
| When the hub takes the figures that the terms share | Those of a post 7 days after it went live, the days in which 0011 lets a side object | At once: there are none yet. When "stays up" is over: that may be a year, or no day |
| When it takes those of a story | At its end, in the transaction that forgets them | After 7 days as for a post: the hub would have to keep the numbers of every story, or count on for these alone. On an event after the end: the likes go by the same event, and either could come first |
| The figures of a story while the terms do not share them | None, also not by hand | A button for the author: it would be there for a day, and whoever presses early shares a number that says little |
| Whether a part can have a second report | No | One at any time: the side that delivers would be asked for it each week, which is the live number again |
| Who signs the figures, and when | The hub's API at each read. The worker writes the numbers alone | The worker: it would need the media key, which one process holds. Keeping the envelope: all would have to be signed again when the key changes |
| A read while the key may not sign | The parts without the record, and `figures_at` says that the hub took them | An error: nobody could approve a draft either |

## Not here yet

Money. The other side gets no notification when a part goes live or when its figures are there.
