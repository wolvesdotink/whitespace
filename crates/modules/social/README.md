# ws-social

The social module: the follow graph. It keeps who follows whom and the two counts of each account, in the Postgres schema `social`. The following feed, notifications and later modules build on it. The module knows an account only by the `AccountId` of a signed request or of a path. It depends on no other module crate and reads no other module's tables.

The crate docs (`cargo doc -p ws-social --open`) hold the full rules. This file is the short version.

## Routes

Every route is signed. The account that acts or reads is always the signer, and every answer carries `Cache-Control: no-store`.

| Route | Does | Answers |
|---|---|---|
| `PUT /social/following/{account}` | The caller follows the account | 201 began, 200 already following, 400, 401, 409, 413, 422 |
| `DELETE /social/following/{account}` | The caller stops following | 204, 400, 401, 413 |
| `GET /social/following/{account}` | Whether the caller follows the account | 200, 400, 401, 413 |
| `GET /social/following` | The accounts the caller follows, in pages | 200, 400, 401, 413 |
| `GET /social/followers` | The accounts that follow the caller, in pages | 200, 400, 401, 413 |
| `DELETE /social/followers/{account}` | The caller removes one of its followers | 204, 400, 401, 413 |
| `GET /social/me` | The caller's two counts | 200, 400, 401, 413 |

Bodies:

- `PUT` and `GET /social/following/{account}`: `{"account": "<32 hex digits>", "following": true|false}`. A 201 also has `Location: /social/following/{account}`.
- The two lists: `{"accounts": [{"account": "<32 hex digits>"}, ...], "next_cursor": "<opaque>"|null}`.
- `GET /social/me`: `{"following_count": n, "follower_count": n, "following_limit": 5000}`.
- No route takes a body. A body of one byte or more gets 413.

Refusals are problem details with a `code`:

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | An account id in the path is not 32 lowercase hex digits, or the query has a parameter the route does not take, or one twice |
| `invalid_cursor` | 400 | `cursor` is malformed, or it is a cursor of the other list |
| `invalid_limit` | 400 | `limit` is not a whole number from 1 to 100 |
| `cannot_follow_self` | 422 | `PUT /social/following/{account}` names the caller |
| `following_limit_reached` | 409 | The caller already follows 5,000 accounts |

No refusal has a `pointer` member: no route takes a body, so no body member can be at fault.

## Who sees what

Follower and following counts are visible to the account they belong to and to nobody else, and so are the lists: an account that could page through another's list could count it. About another account X, the caller learns exactly two facts: whether the caller follows X (`GET /social/following/{X}`), and whether X follows the caller (its own followers list). Every answer is the same whether or not an account has the id X, timing aside. `tests/privacy.rs` builds two worlds that differ only in another account's graph, and checks that every route, as the other account and without a signature, answers the same in both. It takes the routes from the module's API description, so it fails when a route is added without being called. It sends every `GET` as `HEAD` too, which axum answers through the same handler. `tests/registration.rs` checks how the module registers routes and passes the router to the app. axum cannot list the routes of a built router, so the check reads the sources: routes are added only as `.routes(routes!(...))` in `router` in `src/routes.rs`, and `Social::routes` returns that router unchanged.

The module stores nothing about who looks at what. A read is a query and nothing else, and `tests/privacy.rs` checks that reads change no row.

## Lists

Both lists have one order: newest follow first. A follow that ends and begins again counts as new. There is no ranking and no suggestion. The API description states the order for both routes, as the plan's "Every list states its rule" asks.

A page holds `limit` accounts, 50 by default and 100 at most. `next_cursor` leads to the next page and is null on the last one. A walk through the pages shows each account at most once, and shows every follow that existed when the walk began and was not removed before the walk reached it. A follow that begins after the first page was read is not in the walk. Each list is ordered by a position that the account whose list it is gives out under its own row lock, so in one list positions follow the order of the commits.

A cursor is a position in the caller's own list of that kind, and nothing more. Any well-formed cursor of the right list is accepted, including one the caller made up or one taken from another account's list, and it can only move the caller through its own list: the page holds the caller's accounts below that position. A position above the newest follow gives the list from the newest, as the first page does. A cursor is refused with `invalid_cursor` only if it is malformed (not 18 lowercase hex digits, position 0, or a position above the largest the database holds) or belongs to the other list. Clients must still treat a cursor as opaque, because its format may change. See "Cursors" under decisions.

What a position tells the owner of the list:

- In the following list, a position counts the follows the caller itself began, including those it ended since. That is only the caller's own actions.
- In the followers list, a position counts every follow of the caller that began up to that one, including follows that ended since, by an unfollow or a removal, and an account that followed, left and followed again. From two issued cursors, the caller can work out how many follows of it began between those positions, including follows it never saw in its list or count. It does not learn who, and it learns nothing about any other account's graph.

Under the rule that an account sees its own followers, this is about the caller's own followers, and each of those follows was in its list while it lasted. So it does not break the rule. It is still more than the list and the count show at one moment, and the notifications planned on `social.followed` would tell the account about each follow anyway.

## Decisions

These are the rules and defaults of the first version. The project owner may change any of them.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Following oneself | Refused with `cannot_follow_self` (422). `DELETE` and `GET` for oneself answer as for any account the caller does not follow | Accepting it: a follow of oneself means nothing and would count |
| Accounts that do not exist | Any well-formed account id can be followed. A follow of an id no account has is inert | Checking: the module reads no other module's data, and the identity module publishes no events yet. When it publishes account deletion, this module subscribes and removes every follow of and to the deleted account |
| Follow limit | 5,000 accounts per follower, `following_limit_reached` (409) above it. Following an account the caller already follows succeeds at the limit | No limit: one account could store as many rows as it likes |
| Removing a follower | The follower may follow again at once | Blocking: it comes with moderation, later |
| Status of a follow | 201 when it began, 200 when it existed | 204 for both: the caller could not tell whether it changed anything |
| Status of `GET /social/following/{account}` | 200 with `following` true or false | 404 when not following: it would read as "no such account", which the module cannot know |
| Query parameters | 400 for a value that does not parse or is out of range, with its own code | 422: a query is part of the request's syntax, not a field with a rule |
| Page size | 50 by default, 100 at most | |
| When a follow began | Not shown, and not stored | A time per follow: no feature needs it yet, it is more data about people, and it would need a module clock. The outbox records when each event happened, for notifications |
| Counts | Stored on the account's row and changed with the edge, in the same transaction, under the same locks | Counting rows on every read: the cost grows with the count, and an account can have millions of followers |
| Cursors | A plain position in the caller's own list with the list's tag. Any well-formed one is accepted, whoever made it. It can only address the caller's own list, which the caller may read anyway | An authenticated or encrypted cursor bound to the caller: it would refuse made-up cursors but protect nothing, since positions are per list and a cursor reads only the caller's own list, and it would need a secret key and its management |
| Order of a list | A position per list, given out by the account whose list it is | A global sequence: gaps between the positions in a caller's own list would show how many follows happened elsewhere in the meantime |
| Body | None is read: any body gets 413 | Reading and ignoring it: the module would read input it does not need |

## Concurrency

Every write runs at `READ COMMITTED` and takes exactly two locks: the rows of its two accounts in `accounts`, the smaller account id first. A follow inserts a missing row just before it locks it. The edge and both counts change only while both locks are held, and every writer of an edge holds both rows, so the statements on the edge never wait. So no two writes wait for each other in a cycle: each waits only for the row of a larger id than any row it holds. Two follows in opposite directions between the same two accounts both ask for the smaller id first, and do not deadlock.

The limit is read from the follower's locked row, so two follows of one account at once never pass it together. The counts change in the same transaction as the edge, so they never drift from the rows.

A popular account's row is locked by every follow of it, one after the other. That is the cost of exact counts and of the lock order. If it ever limits throughput, the follower count can move to several rows per account that are summed on read.

`src/store.rs` explains each step. `src/tests/concurrency.rs` tests the races with hooks and observed lock waits, never with sleeps.

## Events

Each change publishes exactly one event through the outbox, in the same transaction. A request that changes nothing, a refused one and a failed one publish nothing. Each payload names the two accounts and nothing else, as 32 lowercase hex digits:

| Topic | Who acted | Payload |
|---|---|---|
| `social.followed` | the follower | `{"follower": "…", "followee": "…"}` |
| `social.unfollowed` | the follower | `{"follower": "…", "followee": "…"}` |
| `social.follower_removed` | the followee | `{"follower": "…", "followee": "…"}` |

The module subscribes to nothing yet. See "Accounts that do not exist".

## Tests

- `tests/routes.rs`: every route, every refusal code, idempotence, the limit at its edge, page sizes at their bounds, and walks while the lists change.
- `tests/privacy.rs`: the two-world test of every route, and that reads store nothing.
- `tests/registration.rs`: how the module registers routes and passes the router to the app.
- `tests/outbox.rs`: one event per change, none for a request that changes nothing or is refused.
- `src/tests/concurrency.rs`: the limit under concurrent follows, opposite follows and removals without deadlock, counts equal to rows after a concurrent mix, and an event that commits with its change or not at all.
- `bins/ws-api/tests/social.rs`: the routes with real signatures, including the signed query and a path that is not UTF-8, which gets `malformed` only after the signature check.

## Not here yet

- Removing the follows of a deleted account. That needs an account deletion event from the identity module.
- Blocking, which comes with moderation.
- Rate limiting. It belongs in a shared layer of `ws-api`.
