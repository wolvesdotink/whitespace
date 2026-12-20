# ws-comments

The comments module: signed comments under posts, their review, and the published list of each post, in the Postgres schema `comments`. A writer signs a comment with a device key; the hub checks it, signs a comment record with the hub media key and keeps the comment waiting. A review in the worker asks a `CommentReviewer` about the manner of the text and publishes the comment, sends it back with a reason, or holds it. Everyone sees a post's published comments, in one answer that is the same for every caller. Only the writer sees a comment that is not published.

The module depends on no other module crate and reads no other module's tables. It asks the identity module about keys and accounts through `KeyDirectory` and `AccountStanding` of ws-core, the posts module whether a post is published and whose it is through `PublishedPosts`, and the directory module for signed key standings through `HubDirectory`. The wire format of a comment and its record is in [docs/protocol/comments.md](../../../docs/protocol/comments.md).

The crate docs (`cargo doc -p ws-comments --open`) hold the full rules. `src/store.rs` gives the lock order of every transaction and argues why no comment lands after its post's or its writer's deletion. This file is the short version.

## Routes

Every answer carries `Cache-Control: no-store`, so a deleted comment stops being served at once.

| Route | Signed | Does | Answers |
|---|---|---|---|
| `PUT /comments/{comment_id}` | yes | Sends a comment, or a new one in place of one the reviewer sent back or the hub could not review | 202 received, 200 already held, 400, 401, 403, 404, 409, 410, 413, 422, 503 |
| `GET /comments/{comment_id}` | yes | One of the caller's comments, in any state, with its reason | 200, 400, 401, 404, 410, 413 |
| `DELETE /comments/{comment_id}` | yes | Deletes one of the caller's comments, in any state | 204, 400, 401, 404, 410, 413 |
| `GET /comments/mine` | yes | The caller's comments that are not published, newest first, in pages | 200, 400, 401, 410, 413 |
| `GET /comments/by-post/{post_id}` | no | The post's published comments, oldest first, in pages, with the directory answers to verify them | 200, 400, 404, 500, 503 |

Rate limit classes of `ws-api`: `PUT` and `DELETE /comments/{comment_id}` are `comment_write`, limited per client and per account, because each comment sent costs a review. A refused `PUT` spends the budget as a repeated one does. The two signed reads are `account_read`, the post's list is `post_read`, as the post reads are. See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers.

Bodies:

- `PUT /comments/{comment_id}` takes `{"comment": "<base64url envelope>", "replaces": "<66 hex digits>"?}`. The comment id in the path is the content id of the envelope's bytes. A 202 has `Location: /comments/{comment_id}`.
- `PUT`, `GET /comments/{comment_id}` and each entry of `GET /comments/mine` answer the writer's view: `{"comment_id", "post_id", "state": "waiting"|"published"|"rephrase"|"held"|"unreviewable", "reason": "<code>"|null, "received_at", "published_at": n|null, "replaces": "<id>"|null, "comment": "<base64url envelope>", "record": "<base64url record>"|null}`. The record is shown once the comment is published.
- `GET /comments/mine`: `{"comments": [...], "next_cursor": "<opaque>"|null}`, with `limit` (1 to 50, default 20) and `cursor`. Newest first by receipt time; comments received in the same second come by comment id, descending.
- `GET /comments/by-post/{post_id}`: `{"comments": [{"comment_id", "comment", "record", "published_at"}, ...], "directory": {"key_standings": [...], "hub_key_certificates": [...]}, "next_cursor": "<opaque>"|null}`, with `limit` and `cursor` as above.
- A route that takes no body refuses one of a byte or more with 413.

An example: a writer sends a comment, and later reads the post's list.

```
PUT /comments/01d6...0c   {"comment": "d3NzcAFA..."}
202 {"comment_id": "01d6...0c", "post_id": "0197...78", "state": "waiting", "reason": null,
     "received_at": 1800000000, "published_at": null, "replaces": null,
     "comment": "d3NzcAFA...", "record": null}

GET /comments/by-post/0197...78?limit=20
200 {"comments": [{"comment_id": "01d6...0c", "comment": "d3NzcAFA...", "record": "d3NzcAFB...",
                   "published_at": 1800000004}],
     "directory": {"key_standings": ["..."], "hub_key_certificates": ["..."]},
     "next_cursor": null}
```

Refusals are problem details with a `code`:

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | A path id that is not 66 lowercase hex digits, a body that is not the JSON above or not base64url, a query parameter the route does not take, or one twice |
| `comment_id_mismatch` | 400 | The comment id in the path is not the content id of the envelope |
| `over_limit`, `unknown_version`, `unknown_critical_extension`, `unsupported_algorithm`, `wrong_structure_type` | 400 | The envelope or payload does not parse, as section 10 of the protocol says |
| `invalid_cursor` | 400 | `cursor` is malformed, or a cursor of the other list |
| `invalid_limit` | 400 | `limit` is not a whole number from 1 to 50 |
| `wrong_signer`, `bad_signature`, `wrong_account` | 403 | The signing key is not an active key of the comment's account at the receipt time, the signature does not verify, or the comment names another account than the request's signer |
| `post_not_found` | 404 | The hub serves no such post: never published, deleted, or its account deleted |
| `comment_not_found` | 404 | The caller has no comment of this id, or `replaces` names none of the caller's |
| `comment_deleted` | 409 | The writer deleted or replaced this comment, and the hub never accepts it again |
| `not_replaceable` | 409 | `replaces` names a comment that is neither sent back nor unreviewable, or that answers another post |
| `account_deleted` | 410 | The hub deleted the caller's account |
| `not_yet_valid`, `invalid_characters`, `not_normalized`, `invalid_format`, `cluster_too_long`, `too_long` | 422 | The creation time is ahead of the hub clock by more than the skew, or the text breaks the publish rule: more than 2000 grapheme clusters or more than 10000 bytes for `too_long` |
| `unreviewed_extension` | 422 | The comment carries an extension. The reviewer reads only the text and its language, so the hub refuses what it would publish unread (section 10 of the protocol) |
| `hub_key_unusable` | 503 | The hub media key cannot sign at the receipt time |
| `busy` | 503 | A page could not be assembled in three attempts while keys were revoked under it |

The codes that a post also has mean the same as for a post, so a client handles them alike. `packages/api-client/src/errors.ts` lists the module's codes as `commentProblemCodes`, and `packages/api-client/test/codes.test.ts` checks the list against `src/error.rs`.

## States and who sees what

| State | Means | The writer | The post's author | Everyone else |
|---|---|---|---|---|
| `waiting` | Received and signed, not reviewed yet | Sees it, with no reason | Nothing | Nothing |
| `published` | The reviewer passed it | Sees it | Sees it in the post's list | Sees it in the post's list |
| `rephrase` | Sent back, with a reason; the writer may send a rephrasing in its place | Sees it, with the reason | Nothing | Nothing |
| `held` | Held, with a reason; it stays unpublished | Sees it, with the reason | Nothing | Nothing |
| `unreviewable` | The hub could not review it: its reviews failed three times while the reviewer answered about other comments. No reason, and no judgement of its manner. The writer may send a new comment in its place | Sees it, with no reason | Nothing | Nothing |
| deleted | The writer deleted or replaced it. The row keeps only the id, the writer, the post, the post's account and the receipt time, so the id is never accepted again | Nothing (404) | Nothing | Nothing |

The reasons are a closed set about manner, never about opinion: `personal_attack`, `mockery`, `demeaning_language`, `threat`, `sexual_remark` (section 11.1 of the protocol, with a sentence for each in English and German). The app shows each in the writer's language. The reviewer's own words never reach the writer.

The post's list is unsigned and the same for every caller, the post's author included; `tests/privacy.rs` checks it. The module stores nothing about who reads what: a read is a query and nothing else, and `tests/privacy.rs` checks that reads change no row. No log line names a comment, a post or an account; `bins/ws-api/tests/comment_logs.rs` captures every line at `TRACE` and searches it.

Counts: no answer holds a count. A stranger counts the published comments of a post by paging, as anyone may who sees them. The cursor holds the position of the last comment of its page, and positions count every comment ever published under the post, deleted or withheld ones included. So a reader learns how many comments the post had published up to that point, and nothing about comments waiting, sent back or held. The post's author gets no count either, see the decisions.

`tests/privacy.rs` builds two worlds that are the same from one account's side and differ in other accounts' comments that are not published, under a post of that account too. That account and a caller without a signature go through every route, writes included, and every answer must be the same in both worlds. It takes the routes from the module's API description, so it fails when a route is added without being called.

## Review

The review runs in `ws-worker`, as the module task `review` (`src/review.rs`), never in a request. The reviewer gets a `ReviewInput`: the text and its language, nothing that names the writer, the post or the comment. No transaction, row lock or database connection is held while the reviewer answers.

The queue is the table itself: the waiting rows, with two columns of the review. `review_after` is the hub clock time before which no worker asks about the comment; a claim moves it ahead, so it is also the claim. `review_attempts` counts the failed reviews that count against the comment.

A round:

1. Claims up to 10 due comments (`ROUND_SIZE`) in one statement, taking turns across accounts: each account's oldest due comment first, then each account's second, and so on. The claim sets `review_after` 60 seconds ahead (`LEASE`). Rows another worker is claiming are skipped (`FOR UPDATE SKIP LOCKED`), and the next ones in turn are taken.
2. Asks the reviewer about all of them at once, each call bounded by 30 seconds (`REVIEW_TIMEOUT`), each in a task of its own, so a reviewer that panics on one comment fails that review only.
3. Records the verdicts in the order the hub received the comments, each in its own transaction, which changes the comment only if it still waits.
4. Records the failures. A failure counts against its comment only if the reviewer gave a verdict about another comment in the same round: then the reviewer was up, and the fault lies with this comment. A counted failure is retried after 30, then 60 seconds; the third moves the comment to `unreviewable`. A failure in a round without any verdict is an outage: not counted, retried after 30 seconds (`OUTAGE_RETRY`), and the loop pauses for those 30 seconds.

What this gives, with today's numbers:

- No account stalls another. A round asks about each account's oldest due comment before anyone's second, and asks about all of them at once, so it takes at most 30 seconds plus its queries. While fewer than 10 accounts have comments due, a due comment is claimed by the next round and decided within about 60 seconds: the round in progress, then its own. One account's backlog does not change that: 19 comments of one writer that the reviewer never answers delay another writer's comment by at most one round. With A accounts due, a comment waits at most A / 10 rounds, rounded up, plus one.
- One review per comment at a time. A claim lasts 60 seconds, longer than a review may take, so two workers never ask about one comment. A worker that dies leaves its claims, which run out after 60 seconds, and another worker takes them.
- An outage loses nothing. With no reviewer configured, the task has nothing to run and comments wait, unchanged, for as long as it takes. While the reviewer answers no one, every failure is an outage and none counts, so no comment is used up. Once it answers again, a waiting comment is asked again at most 60 seconds after its last failure, and the comments first in turn within 30 seconds of the loop's pause.
- A comment the reviewer cannot answer does not come back for ever. After three counted failures it leaves the queue as `unreviewable`, which its writer sees, and the writer may send a new comment in its place. What a writer who knows the rule can still do: keep its comments in the queue while no other comment is reviewed, as each failure alone looks like an outage, at a cost of one review per comment every 30 seconds; and with a text that makes the reviewer slow for everyone, make other comments' reviews fail in a round where its own passes, which counts against them. Such a comment comes back as `unreviewable`, and its writer can send it again.

It converges:

- Reviewed twice, after a claim ran out: the verdict's transaction locks the row and records it only if the comment still waits. The second finds it decided and changes nothing. A publication takes the next position of the post under the post's row lock, so the comment is published once.
- A worker stopped mid-review: nothing was recorded, and the comment is due again when its claim runs out. Only the holder of a claim records a failure, so a late failure never undoes a newer claim's work.
- The writer, the post or the post's account is deleted while a comment waits: the comment is never sent to the reviewer. It is put off by an hour, and the deletion handler removes it.
- The writer deletes the comment during its review: the verdict finds no waiting row and changes nothing.

The worker builds its state with `ws_app::handler_state`, which has no reviewer until the HTTP adapter comes. `CommentReviewer` lives in ws-core, so `ws-worker` can be handed an implementation through `AppState::with_comment_reviewer`, and so can `ws-api`, though nothing there calls it.

What bounds the reviewer's cost today: the rate limit, 20 comments per 10 minutes per account, times the accounts, and at most three counted failures, one claim at a time, for each comment. What does not bound it: the length of the queue and the reviewer's spend, see "Not here yet".

## Storage

Two tables in the schema `comments` (`migrations/0001_comments.sql`):

- `comments`: one row per comment id: the writer, the post and its account, the state, the receipt time, the envelope and its signing key id, the record and the media key id, the reason, the position and publication time once published, the comment it replaced, the counted failed reviews and when it is due or until when it is claimed. A deleted comment keeps only its id, its writer, its post, its post's account and its receipt time, which orders the export; every other column is NULL or 0.
- `commented_posts`: one row per post with a published comment: its account and the last position given out.

## Decisions

These are the rules and defaults of the first version. The project owner may change any of them.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the review runs | A task of `ws-worker`, with the waiting rows as its queue | In the request: a writer would wait for a model, and a reviewer that is down would refuse comments. Outbox events: a delivery gives up after 20 attempts, and a comment must wait for a reviewer as long as it takes |
| Order of the queue | Turns across accounts: each account's oldest due comment, then each one's second | Oldest first: one account's backlog decides when everyone else's comments are reviewed. At most one comment per account in a round: a writer's second comment would wait a round even on an idle hub |
| Concurrency | 10 reviews at once per worker, all of a round's, each bounded by 30 seconds; a worker setting would replace the constant `ROUND_SIZE` | One at a time: a round of 20 comments the reviewer never answers took 10 minutes. Unbounded: the queue's length would decide the load on the reviewer |
| Claims | `review_after` moved 60 seconds ahead in one statement with `SKIP LOCKED`; no lock is held while the reviewer answers | No claim: two workers asked about every comment, two reviews each. A row lock held during the review: a connection per review, held for up to 30 seconds. A separate lease column: two columns that must agree, where one says both "not before" and "not while claimed" |
| Telling an outage from a comment the reviewer cannot answer | A failure counts only in a round in which another review got a verdict | Every failure counts: an outage would use up every waiting comment. A time window since the last verdict: state per worker that a restart loses, for no better answer on a busy hub |
| A comment the reviewer cannot answer | After 3 counted failures, the state `unreviewable`, with no reason; the writer may send a new comment in its place, with `replaces` | Retrying for ever: such comments came back every hour and kept the reviewer busy. `held` with a reason outside the five: held is a judgement of manner, which a later appeal will question, and an export would show it as one. Removing the comment: the writer would lose its text without being told |
| When the hub signs the record | At receipt, in the request, with the receipt time; served only once published | At publication: the worker would need the hub media key. No record: a viewer could not check the receipt time against a revocation |
| Threads | None: every comment answers the post. The critical extension 2 is reserved for a reply, so an old client refuses a reply rather than show it flat | Replies now: more states and a moderation question per level, for no screen that needs them |
| Text limit | 2000 grapheme clusters and 10000 bytes, no media | 5000: long texts are where a review costs most. 500: too short to disagree well. Clusters only: 2000 clusters of up to 16 code points reach 65535 bytes, and the reviewer would read that much |
| Extensions on a comment | Refused with `unreviewed_extension` before anything is stored | Keeping and serving them, as a viewer may: the hub would publish signed bytes its reviewer never read |
| Rephrasing | A new comment with `replaces` naming the one sent back. The old one becomes deleted in the same transaction | A signed field naming the replaced comment: it would put a link into the signed bytes that only the hub needs. Editing in place: a signed comment cannot change |
| Which comments can be replaced | Only one in `rephrase` or `unreviewable`, on the same post | Held ones too: a held comment is one the reviewer thinks should not be published in any wording |
| Deleted ids | A row in state deleted with only the id, the writer, the post, the post's account and the receipt time, so the hub never accepts the id again. It goes with the account or the post | Removing the row: the same signed bytes could be sent again and published after the writer deleted them |
| Order of a post's list | A position per post, given out under the post's row in `commented_posts` | A global sequence: a gap between two positions would show how many comments were published elsewhere. A Postgres sequence: its numbers are not given out in commit order, so a walk could miss a comment |
| Cursor | The position of the last comment of the page | A cursor of the comment id: it breaks when the comment is erased, and the position leaks no more than paging does |
| The post's author's count | Not yet: no screen needs it | A total for the author, like likes: one more row to keep exact under deletions, for no reader yet |
| A waiting comment of a writer who is no longer in good standing | Never reviewed; postponed by an hour, removed by the deletion handler | Reviewing it: the reviewer would read text that is about to be erased |
| Sending a comment the hub holds | 200 with its state now and the first receipt time | 409: a retry after a lost answer must succeed |
| Reasons | Five codes about manner, each something a reviewer can see in the text alone. No reason for promotion or repetition: that is purpose, not manner, and belongs to rate limits and later to reporting | `off_topic_promotion`, or `spam`: the reviewer would judge the writer's intent from one text |
| Caching of the public list | `Cache-Control: no-store` on every answer, the post's public list included | `public, no-cache` with an `ETag`, as for profiles: every read still reaches the hub, and the hub would keep a version per post for little gain. A lifetime such as `max-age=60`: a comment its writer deleted, or one under a deleted post, would stay served by caches for that long |
| Rate limit | `comment_write`: 20 per 10 minutes per account, for sending and deleting | The posts' class: a comment costs a review, a post does not |
| Author removal of a comment | Not here. It needs a migration of the checks on `state` and `reason` in `migrations/0001_comments.sql`, and no new column or table: a removal would be a new state with a reason set by the post's author, and the writer keeps seeing it | A separate table: two places to look for one comment |

## Account deletion

From the moment the hub accepts a deletion, the deleted account's comments leave the post lists, its requests get 410, its posts' lists 404, and its waiting comments are not reviewed. The handler `comments.erase_account` removes, in batches of 100, every comment of the account in every state, every comment on its posts, and its posts' rows in `commented_posts`. Each batch only deletes, so the handler is idempotent.

A post's comments leave with the post: the handler `comments.remove_post_comments` of `posts.post_deleted` removes them in every state, and the post's row. So when a post or its author is deleted, the comments under it go too, those of other writers included, and their writers lose them without being asked. An export a writer took earlier still lists them: it is a copy the hub cannot reach. A comment in flight holds the post id's lock shared, so it commits before the deletion and the handler sees it, or it waits and gets 404.

`bins/ws-api/tests/deletion.rs` searches every column of every table for the deleted account's ids, comment ids and post ids, the comments tables included.

## Account export

The module adds the section `comments` to the account export, oldest first by receipt time, and comments received in the same second by comment id, ascending; 100 per query:

| Kind | Data |
|---|---|
| `comment` (one per comment of the account in a state other than deleted) | The writer's view above: `comment_id`, `post_id`, `state`, `reason`, `received_at`, `published_at`, `replaces`, `comment`, `record` |
| `deleted_comment` (one per comment it deleted or replaced) | `comment_id`, `post_id`, `received_at`: what the row keeps about the comment. The row also keeps the post's account, which describes the post, not the comment; an export names another account only as the other end of a follow or a like |

Comments of others on the account's posts are not in its export: they are their writers'.

## Tests

- `tests/routes.rs`: sending, each refusal code with the text limit at its bound, sending twice and two sends at once, the record, deleting in every state, reading one's own, the writer's list in pages and its order within one second, the record shown only once published, the publication time, a deleted writer's comments left out of the post's list while the directory still answers for its key, and requests that take no body or query.
- `tests/review.rs`: each verdict and what the reviewer gets, no reviewer, an outage that uses up nothing and the wait after recovery, a comment that becomes unreviewable and is sent again, a reviewer that panics on one comment, one writer's backlog against another writer's comment, two workers at once, two reviews after a claim ran out, a failure that comes after its claim ran out, a review cut off before its verdict, a deletion during a review, waiting comments of a deleted writer, post or author, rephrasing, and the order of a post's list while comments are published, deleted and sent back between two pages.
- `tests/deletion.rs`: account deletion as writer and as post's author, post deletion, each with comments in every state, and the export with every state and across its pages.
- `tests/privacy.rs`: the two-world test of every route, and that reads store nothing.
- `bins/ws-api/tests/comments.rs`: the routes with real signatures and the real identity, posts and directory modules, a viewer that holds only the hub root key verifying a served comment, and a revoked key.
- `bins/ws-api/tests/comment_logs.rs`: no log line and no event names a comment, a post or an account.
- `bins/ws-api/tests/deletion.rs`: the column search after an account deletion, and the export section.
- `bins/ws-worker/tests/process.rs`: the worker runs the review task, which says that comments wait without a reviewer.
- `crates/ws-protocol/tests/comment_vectors.rs`: the test vectors of a comment and its record (section 15 of the comments protocol), which it regenerates and checks.

## Not here yet

- The reviewer service and its HTTP adapter, the guideline, the prompt and the test corpus.
- Appeals and a moderator's view.
- Removal of a comment by the post's author, pinning, hiding, blocking.
- Comments for followers only, and comments turned off for a post.
- Notifications of comments.
- Comments on stories, and likes of comments.
- Signing comments in `crates/ws-ffi`, and comments in the app.
- Bounds that only the rate limit sets today: no maximum of comments per post, of comments per writer under one post, of the review queue's length, or of the reviewer's spend. A writer can keep 20 comments in 10 minutes coming under one post for as long as it likes, and every one is reviewed.
- A deletion spends the sending budget: `DELETE` is in the class `comment_write`, so a writer who deletes 20 comments in 10 minutes cannot send one until the budget refills, one comment every 30 seconds.
