# ws-collaborations

The collaborations module: requests to a person or an organisation to work together, the terms that both sides of an accepted one sign, and the project it then has, in the Postgres schema `collaborations`. It follows [decision 0011](../../../docs/decisions/0011-collaborations.md). A request holds a title and a brief, and whoever is asked accepts or declines it. Each account chooses who may send it requests. The module knows an account only by the `AccountId` of a signed request. It depends on no other module crate and reads no other module's tables. Through `ws-core` it asks the identity module about accounts, device keys and the hub clock, the directory module which keys are the hub's own, the organisations module who acts for an organisation and whether its page is public, the projects module for a new project, and the social module about blocks and follows.

## Routes

Every route is signed. The account that acts or reads is the signer, or an organisation if the signed query parameter `organisation` names one of which the signer is an owner or admin. To everybody else that parameter answers 404 `organisation_not_found`. Every answer carries `Cache-Control: no-store`.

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
| `POST /collaborations/requests/{id}/terms` | A side writes a new version. A retry with the same words finds it | 201 written, 200 there already, 400, 401, 404, 409, 410, 413, 422 |
| `POST /collaborations/requests/{id}/signatures` | A side signs the newest version. A repeat changes nothing | 200, 400, 401, 403, 404, 409, 410, 413, 422 |

Rate limit classes of `ws-api`: setting who may ask is `block`, open to a suspended account, because it protects from others. Sending, answering, taking back, writing terms and signing them are `invitation_write`, of which a suspended account may only take back. The reads are `account_read`. See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers.

Bodies:

- `GET` and `PUT /collaborations/requests-from`: `{"requests_from": "everyone"|"verified_organisations"|"following"|"nobody"}`. `following` means the accounts that the one who is asked follows. An organisation follows nobody, so for one it is `malformed`.
- `GET /collaborations/reach/{account}`: `{"reachable": true}`.
- `POST /collaborations/requests`: `{"account": "<32 hex digits>", "title": "...", "brief": "...", "creation_key": "<32 hex digits>"}`. Answers a request: `{"id", "account", "title", "brief", "state", "sent_at", "expires_at", "ended_at"?}`. `account` is always the other side, and missing once its account is deleted. `is_organisation` is there, and true, if that is one. `ended_at` is there once it was answered. `removed` is there, and true, once a moderator removed an answered one, whose `title` and `brief` are then empty.
- `GET /collaborations/requests/sent` and `/received`: `{"requests": [<a request>], "next_cursor": "..."|null}`, with a `cursor` and a `limit` of 1 to 100, 50 by default.
- `GET /collaborations/requests/ended`: the same pages, with `{"id", "account", "title", "brief", "sent_at"}` for each request, and `is_organisation` as above.
- `POST /collaborations/requests/{id}/terms`: `{"number": 1, "owner": "first"|"second", "answer_days": 7, "change_rounds": 2, "public_days": 90, "shares_figures": true, "title": "...", "agreed": "...", "parts": [{"kind": "post"|"story", "by": "first"|"second", "last_day": 20833, "shows": "..."}], "note": "..."}`. The first side is who sent the request. `last_day` counts days since 1970-01-01.
- `POST /collaborations/requests/{id}/signatures`: `{"number": 1, "signature": "<envelope>"}`.
- All three routes of the terms answer `{"side", "holds": 1|null, "project": "<32 hex digits>"|null, "organisations": ["first"|"second"], "versions": [{"number", "written_by", "written_at", "note", "terms", "signatures": [{"side", "account", "signature", "received_at"}]}]}`. `side` is the side that reads, `holds` the number of the version that holds, `organisations` those of `first` and `second` that are organisations, `project` the project they have, and `terms` the exact bytes that a side signs. `removed` is there, and true, once a moderator removed the request. Bytes are in base64url without padding.

A title has 1 to 100 characters by the rules of a display name, a brief 1 to 2000 with at most 60 line breaks by the rules of a bio (`ws_core::text`).

The codes of these routes: `not_reachable` (422), `request_open`, `asked_recently`, `open_request_limit_reached`, `daily_request_limit_reached`, `request_answered` and `page_not_public` (409), `request_not_found` (404), `invalid_title` and `invalid_brief` (400). Those of the terms: `invalid_terms` and `invalid_note` (400), `terms_changed`, `version_limit_reached`, `page_not_public` and `request_removed` (409), `last_day_passed` and `not_reachable` (422), and for a signature that does not verify the code of section 8 of the [protocol](../../../docs/protocol/collaborations.md): 403 for a wrong key, signature or person, 422 for other terms or a time that lies ahead, 400 for bytes that do not parse. `src/error.rs` lists every code.

## Who may ask whom

`not_reachable` stands for every reason alike: the setting, a block in either direction, the caller's own account, and one that is closed, deleted or unknown. It comes before every other refusal of a request, so the rest tell the caller only about their own.

An organisation is one side, whichever of its owners and admins acts: it has one setting, and the limits below count for it, not for them. It sends and is asked while its page is public, which is while it is verified and no decision withholds the page. Otherwise it gets `page_not_public`, and whoever asks it `not_reachable`. `verified_organisations`, the setting of everybody who chose nothing, therefore means every organisation that sends. No hub has accounts of organisations yet ([decision 0007](../../../docs/decisions/0007-organisation-voice.md)), so there the setting reaches nobody.

One request between two accounts is open at a time, whoever asked. After a no the same account asks again in 30 days, and whoever said no may ask at once. Whoever takes a request back asks the same account again in 7 days, and whoever sent one that a moderator removed 30 days after its sending. An account has at most 20 open requests it sent and sends at most 10 in 24 hours, those it took back included.

## States

A request is open for 30 days. Then it is expired. An accepted or a declined one stays in both lists. A withdrawn or an expired one leaves them and answers 404 `request_not_found` to whoever it asked. That account still finds it in the list of the ended ones, to read and to report it.

While a block stands between the two or a moderator has closed the sender's account, the one who is asked neither answers an open request nor sees it in the list of those they received. It stands among the ended ones, so that somebody can block first and report then. To the sender it stays open. Once the block is lifted it is back in its list, if it has not expired. A request that was answered stays in the list: it can neither expire nor be withdrawn, so its absence would tell of the block.

A task of the worker removes a request that was declined, withdrawn or never answered 184 days after its end, once an hour. An accepted one stays, because the later steps build on it.

The list of the ended ones never says why a request is there: a withdrawal, the 30 days, a block or a closed account. It has no time of the end, and keeps each for 60 days from its sending, whatever ended it. Otherwise somebody could tell a block by the other side.

## A removal by a moderator

The [moderation module](../moderation/README.md) asks `RequestRecords` for what one side wrote in a request: the title and the brief, if it sent it, and the newest version of its terms with the note. A side can report it in whatever state it is, also behind a block. A removal puts the id of its case into `removed_by`, and a reversal takes it out. While one is there:

- Nobody finds or accepts an open request. A new one between the two may be sent, by its sender after 30 days.
- An answered one stays in both lists, without its title and brief.
- Neither side writes or signs terms: `request_removed`. Both read the versions that both signed, with their bytes and signatures and without the notes, and no other version.
- The export of each side has the same, and beside it that side's own title, brief, versions and notes.
- The project stays as it is. It has its own report.

## Terms

The two sides of an accepted request write versions of their terms. A version never changes. It has a number, which its writer gives: one more than the newest they read. If somebody wrote one in between, the answer is `terms_changed`, so nobody replaces words they have not seen. The hub sets the request and the two sides in the terms itself, trims the texts, and checks the rules of section 6 of the [protocol](../../../docs/protocol/collaborations.md). The bytes it answers are the ones a side signs. Beside them stands a note of up to 500 characters, which neither side signs.

Only the newest version can be signed. The hub verifies the signature as section 8 of the protocol says, with its own clock as the time of receipt. A version holds once both sides signed it, and until both signed a newer one. Nobody takes a signature back. Whoever signed and no longer wants to agree writes a new version, and then the other side cannot sign the old one.

The last day of a part has not passed when a version is written or signed, and is at most 366 days ahead. A part of the version that holds may stay as it is in a new one, also after its last day.

Behind a block, or once the account of the other side is closed or deleted, neither side writes or signs. To the side that is left all these answer `not_reachable` alike. Behind a block both go on reading. Of a side that is closed the other goes on reading everything, and of one that is deleted what both signed. The terms of one request have at most 100 versions of at most 32,768 bytes each. One side alone can write them all, and then nobody can change the terms any more: the two begin again with a new request. A route answers three of them: the newest, the one before it, from which an app shows what changed, and the one that holds. The export has all.

## The project

The second signature under the first version that holds makes the project, in the same transaction. The title is its name, and it is private. The side that the terms name owns it, and the other is an admin. From then on it is a project like any other, so its members change it in the [projects module](../projects/README.md): who owns it, its name, who else belongs to it. A newer version of the terms does none of that, and is refused if it names another owner. The request keeps the id of the project, also after that is gone, so no second one is made.

An organisation owns and joins projects while its page is public. If the page of the side that signs second is not, the answer is `page_not_public`, and `not_reachable` if it is the page of the other side.

## What the other side is told

A new request, a yes, a new version and a signature each publish `collaborations.changed` (`ws_core::CollaborationChanged`) in their transaction, with the request and the side that did not cause it. A repeat publishes nothing. Neither does a no or a withdrawal. The [notifications module](../notifications/README.md) makes the notification. When the account reads its list, that module asks `RequestRecords`, the implementation of `ws_core::CollaborationRequests`, what the account is to the request now: asked, or a side of an accepted one. The answer keeps to the rules of the lists above, so a notification stays no longer than the request it leads to.

## Deleted accounts and export

The deletion of an account removes its setting and every request it sent or received. From the moment the hub accepts the deletion no list shows them.

A request for which both sides signed terms stays for the other side until its account is deleted too. It keeps the versions that both signed, with both signatures and with the person who signed. The title and the brief, if the deleted account wrote them, its notes and every other version go.

The section `collaborations` of the export has a `setting`, if the account chose one, a `request_sent` for every request it sent, in every state, and a `request_received` for each that its own list shows. That leaves out the withdrawn and the expired ones, which the hub removes 184 days after their end, and open ones that are behind a block or that a moderator removed. After an accepted request follows a `terms` for each version of its terms.

## Storage

Four tables: `sides`, with an account and who may ask it, `requests`, `terms` with a row for each version, and `signatures`. The view `agreed` names the versions that both sides signed. Whoever sends a request locks the rows of both sides in `sides`, in the order of their ids, after the standing of both accounts. So the setting, the limits and the rule of one open request hold for two that are sent at once. Whoever writes or signs terms locks the row of the request after the accounts and the block, so of two at once the second sees the version of the first. A report takes the same lock shared and a removal takes it alone, so the case has the newest words, and nobody accepts, writes or signs beside a removal. That is why `removed_by` is a column of `requests`.

## Decisions

The decisions of the product are in 0011. Those of this step:

| Question | Decision | Rejected |
| --- | --- | --- |
| Who may ask an account that chose nothing | Verified organisations, in the one constant `RequestsFrom::DEFAULT`. An account that chose nothing has no value stored, so a change of the constant reaches it | Storing the default for each account: a change would have to rewrite them, and nobody could tell a choice from a default |
| Work with a price and partnerships | A request does not say which kind it is or who would pay, because nothing with a price can follow it yet. Both come with the step that opens them | The fields now: people would ask for paid work that no terms can hold |
| Asking again after taking a request back | After 7 days, so that one person reads at most one text a week from the same sender this way | At once: ten texts a day could reach one person. After 30 days as after a no: whoever took one back to correct it did nothing wrong |
| How a request expires | It has a time, and every read compares it | A task that sets the state: until it ran, a request would be open for one reader and expired by its date |
| What becomes of an open request when a block comes | The one who is asked no longer sees it, and the sender goes on seeing it | Ending it: the sender would read that, and know. Showing it on: who blocks somebody wants to hear nothing of them |
| An organisation whose page is not public | It sends no request and gets none. What it has goes on: it answers, takes back and reads, and it signs until a project has to be made | Ending its requests: a proof of the website that fails for a week would end them for good |
| Limits | In the table, by counting | A rate limit class of its own: it counts tries, also refused ones, and starts at zero with each restart |
| The number of a version | The writer gives it, and the hub takes only the next one | The hub counts: of two who write at once the second would replace words they never saw |
| Reading the terms | One answer with the newest version, the one before and the one that holds | Every version at once: up to 3 megabytes. A list and a route for each version: no screen shows an older one, and the export has them |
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
| How far ahead a last day lies | At most 366 days | No limit: a mistyped year holds both sides to a part that never comes due |

## Not here yet

The screens of the app to work together as an organisation (step 2), and figures in a request (step 22). The message thread, drafts and money. While a part is open, both sides can leave the project already and its owner can archive it; the step with the drafts ends that.
