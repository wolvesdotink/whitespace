# ws-collaborations

The collaborations module: requests of one person to another to work together, in the Postgres schema `collaborations`. It is step 1 of [decision 0011](../../../docs/decisions/0011-collaborations.md). A request holds a title and a brief, and the person who is asked accepts or declines it. Each account chooses who may send it requests. The module knows an account only by the `AccountId` of a signed request. It depends on no other module crate and reads no other module's tables. Through `ws-core` it asks the identity module about accounts, and the social module about blocks and follows.

## Routes

Every route is signed. The account that acts or reads is always the signer, and every answer carries `Cache-Control: no-store`.

| Route | Does | Answers |
|---|---|---|
| `GET /collaborations/requests-from` | Who may send the caller requests. `verified_organisations` for an account that never chose | 200, 400, 401, 410, 413 |
| `PUT /collaborations/requests-from` | Sets that. Requests that are there already stay | 204, 400, 401, 403, 410, 413 |
| `GET /collaborations/reach/{account}` | Whether the caller may send the account a request, limits and earlier requests aside, for the button on its page | 200, 400, 401, 410, 413 |
| `POST /collaborations/requests` | The caller asks an account to work together. A retry with the same `creation_key` returns the request that is there and compares nothing of the body | 201 sent, 200 there already, 400, 401, 409, 410, 413, 422 |
| `GET /collaborations/requests/sent` | The requests the caller sent that are open, accepted or declined, newest first, in pages | 200, 400, 401, 410, 413 |
| `GET /collaborations/requests/received` | The same of those the caller received | 200, 400, 401, 410, 413 |
| `POST /collaborations/requests/{id}/accept` | The caller accepts a request they received | 204, 400, 401, 404, 409, 410, 413 |
| `POST /collaborations/requests/{id}/decline` | The caller declines one | 204, 400, 401, 404, 409, 410, 413 |
| `DELETE /collaborations/requests/{id}` | The caller takes back a request they sent. 204 also when there is none to take back | 204, 400, 401, 409, 410, 413 |

Rate limit classes of `ws-api`: setting who may ask is `block`, open to a suspended account, because it protects from others. Sending, answering and taking back are `invitation_write`, of which a suspended account may only take back. The reads are `account_read`. See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers.

Bodies:

- `GET` and `PUT /collaborations/requests-from`: `{"requests_from": "everyone"|"verified_organisations"|"following"|"nobody"}`. `following` means the accounts that the one who is asked follows.
- `GET /collaborations/reach/{account}`: `{"reachable": true}`.
- `POST /collaborations/requests`: `{"account": "<32 hex digits>", "title": "...", "brief": "...", "creation_key": "<32 hex digits>"}`. Answers a request: `{"id", "account", "title", "brief", "state", "sent_at", "expires_at", "ended_at"?}`. `account` is always the other side. `ended_at` is there once it was answered.
- `GET /collaborations/requests/sent` and `/received`: `{"requests": [<a request>], "next_cursor": "..."|null}`, with a `cursor` and a `limit` of 1 to 100, 50 by default.

A title has 1 to 100 characters by the rules of a display name, a brief 1 to 2000 with at most 60 line breaks by the rules of a bio (`ws_core::text`).

The codes of these routes: `not_reachable` (422), `requests_closed` (403), `request_open`, `asked_recently`, `open_request_limit_reached`, `daily_request_limit_reached` and `request_answered` (409), `request_not_found` (404), `invalid_title` and `invalid_brief` (400). `src/error.rs` lists every code.

## Who may ask whom

`not_reachable` stands for every reason alike: the setting, a block in either direction, the caller's own account, and one that is closed, deleted or unknown. It comes before every other refusal of a request, so the rest tell the caller only about their own.

Until step 2 of the decision nobody can report a request. So without `RequestsOpen` in its state, which no hub has yet, the hub refuses the settings `everyone` and `following` with `requests_closed`. No organisation sends or receives a request before that step either. An account with the setting `verified_organisations` therefore receives none, and that is the setting of everybody who chose nothing.

One request between two accounts is open at a time, whoever asked. After a no the same account asks again in 30 days, and whoever said no may ask at once. Whoever takes a request back asks the same account again in 7 days. An account has at most 20 open requests it sent and sends at most 10 in 24 hours, those it took back included.

## States

A request is open for 30 days. Then it is expired. An accepted or a declined one stays in both lists. A withdrawn or an expired one leaves them and answers 404 `request_not_found` to whoever it asked.

While a block stands between the two or a moderator has closed the sender's account, the one who is asked neither sees an open request nor answers it. To the sender it stays open. Once the block is lifted it is there again, if it has not expired. A request that was answered stays in the list: it can neither expire nor be withdrawn, so its absence would tell of the block.

A task of the worker removes a request that was declined, withdrawn or never answered 184 days after its end, once an hour. An accepted one stays, because the later steps build on it.

## Deleted accounts and export

The deletion of an account removes its setting and every request it sent or received. From the moment the hub accepts the deletion no list shows them.

The section `collaborations` of the export has a `setting`, if the account chose one, a `request_sent` for every request it sent, in every state, and a `request_received` for each that its own list shows. That leaves out the withdrawn and the expired ones, which the hub removes 184 days after their end, and open ones behind a block, of which the file would tell.

## Storage

Two tables: `sides`, with an account and who may ask it, and `requests`. Whoever sends a request locks the rows of both sides in `sides`, in the order of their ids, after the standing of both accounts. So the setting, the limits and the rule of one open request hold for two that are sent at once.

## Decisions

The decisions of the product are in 0011. Those of this step:

| Question | Decision | Rejected |
| --- | --- | --- |
| Who may ask an account that chose nothing | Verified organisations, in the one constant `RequestsFrom::DEFAULT`. An account that chose nothing has no value stored, so a change of the constant reaches it | Storing the default for each account: a change would have to rewrite them, and nobody could tell a choice from a default |
| Work with a price and partnerships | A request does not say which kind it is or who would pay, because nothing with a price can follow it yet. Both come with the step that opens them | The fields now: people would ask for paid work that no terms can hold |
| Asking again after taking a request back | After 7 days, so that one person reads at most one text a week from the same sender this way | At once: ten texts a day could reach one person. After 30 days as after a no: whoever took one back to correct it did nothing wrong |
| How a request expires | It has a time, and every read compares it | A task that sets the state: until it ran, a request would be open for one reader and expired by its date |
| What becomes of an open request when a block comes | The one who is asked no longer sees it, and the sender goes on seeing it | Ending it: the sender would read that, and know. Showing it on: who blocks somebody wants to hear nothing of them |
| Limits | In the table, by counting | A rate limit class of its own: it counts tries, also refused ones, and starts at zero with each restart |

## Not here yet

A notification of a request, which comes with the app (step 3 of the decision), since nobody can open one before; organisations, figures and reports of a request (step 2); the message thread, terms, drafts and money.
