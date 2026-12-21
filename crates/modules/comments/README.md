# ws-comments

The comments module: signed comments under posts, their review, and the published list of each post, in the Postgres schema `comments`. A writer signs a comment with a device key; the hub checks it, signs a comment record with the hub media key and keeps the comment waiting. A review in the worker asks a `CommentReviewer` about the manner of the text and publishes the comment, sends it back with a reason, or holds it. Everyone sees a post's published comments, in one answer that is the same for every caller. The post's author can hide a published comment and show it again. Only the writer sees a comment that is not published, except a hidden one, which the post's author also sees in the list of what they hid.

The module depends on no other module crate and reads no other module's tables. It asks the identity module about keys and accounts through `KeyDirectory` and `AccountStanding` of ws-core, the posts module whether a post is published and whose it is through `PublishedPosts`, and the directory module for signed key standings through `HubDirectory`. It answers other modules, through `PublishedComments` of ws-core, whether a comment is published, who wrote it and under which post; the moderation module asks it for a report of a comment. The wire format of a comment and its record is in [docs/protocol/comments.md](../../../docs/protocol/comments.md).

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
| `PUT /comments/{comment_id}/hidden` | yes | The post's author hides a published comment under the post | 204, 400, 401, 404, 410, 413 |
| `DELETE /comments/{comment_id}/hidden` | yes | The post's author shows a hidden comment again, in its place | 204, 400, 401, 404, 410, 413 |
| `GET /comments/by-post/{post_id}/hidden` | yes | The comments the caller hid under one of its posts, oldest first, in pages, with the directory answers | 200, 400, 401, 404, 410, 413, 500, 503 |

Rate limit classes of `ws-api`: `PUT` and `DELETE /comments/{comment_id}` are `comment_write`, limited per client and per account, because each comment sent costs a review. A refused `PUT` spends the budget as a repeated one does. The three signed reads are `account_read`, the post's list is `post_read`, as the post reads are. Hiding and showing again are `comment_hide`, limited per client and per account, so an author clearing a pile of comments spends nothing of the budget for writing them. See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers.

Bodies:

- `PUT /comments/{comment_id}` takes `{"comment": "<base64url envelope>", "replaces": "<66 hex digits>"?}`. The comment id in the path is the content id of the envelope's bytes. A 202 has `Location: /comments/{comment_id}`.
- `PUT`, `GET /comments/{comment_id}` and each entry of `GET /comments/mine` answer the writer's view: `{"comment_id", "post_id", "state": "waiting"|"published"|"rephrase"|"held"|"unreviewable"|"hidden", "reason": "<code>"|null, "received_at", "published_at": n|null, "replaces": "<id>"|null, "comment": "<base64url envelope>", "record": "<base64url record>"|null}`. The record is shown once the comment is published.
- `GET /comments/mine`: `{"comments": [...], "next_cursor": "<opaque>"|null}`, with `limit` (1 to 50, default 20) and `cursor`. Newest first by receipt time; comments received in the same second come by comment id, descending.
- `GET /comments/by-post/{post_id}`: `{"comments": [{"comment_id", "comment", "record", "published_at"}, ...], "directory": {"key_standings": [...], "hub_key_certificates": [...]}, "next_cursor": "<opaque>"|null}`, with `limit` and `cursor` as above. `GET /comments/by-post/{post_id}/hidden` answers the same shape with the hidden comments.
- `PUT` and `DELETE /comments/{comment_id}/hidden` take no body and answer 204, also when the comment was already in the state asked for.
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
| `post_not_found` | 404 | The hub serves no such post: never published, deleted, or its account deleted. For the list of hidden comments also a post of another account |
| `comment_not_found` | 404 | The caller has no comment of this id, or `replaces` names none of the caller's. For hiding and showing again: no published or hidden comment of this id answers a post of the caller |
| `comment_deleted` | 409 | The writer deleted or replaced this comment, and the hub never accepts it again |
| `not_replaceable` | 409 | `replaces` names a comment that is neither sent back nor unreviewable, or that answers another post |
| `too_many_waiting` | 409 | The caller has 20 comments waiting for review. Nothing is stored; the writer can delete a waiting comment or wait until one is reviewed. A replacement counts as a send |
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
| `published` | The reviewer passed it | Sees it | Sees it in the post's list, and can hide it | Sees it in the post's list |
| `rephrase` | Sent back, with a reason; the writer may send a rephrasing in its place | Sees it, with the reason | Nothing | Nothing |
| `held` | Held, with a reason; it stays unpublished | Sees it, with the reason | Nothing | Nothing |
| `unreviewable` | The hub could not review it: its reviews failed five times while the reviewer was healthy for other comments, and the hub received it at least an hour ago. No reason, and no judgement of its manner. The writer may send a new comment in its place | Sees it, with no reason | Nothing | Nothing |
| `hidden` | Published, then hidden by the post's author. It keeps its position and publication time. No reason, and no judgement of its manner. The writer may delete it, not replace it | Sees it, with no reason | Sees it in the list of what it hid, and can show it again | Nothing |
| deleted | The writer deleted or replaced it. The row keeps only the id, the writer, the post, the post's account and the receipt time, so the id is never accepted again | Nothing (404) | Nothing | Nothing |

The reasons are a closed set about manner, never about opinion: `personal_attack`, `mockery`, `demeaning_language`, `threat`, `sexual_remark` (section 11.1 of the protocol, with a sentence for each in English and German). The app shows each in the writer's language. The reviewer's own words never reach the writer.

The post's list is unsigned and the same for every caller, the post's author included; `tests/privacy.rs` checks it. The module stores nothing about who reads what: a read is a query and nothing else, and `tests/privacy.rs` checks that reads change no row. No log line names a comment, a post or an account; `bins/ws-api/tests/comment_logs.rs` captures every line at `TRACE` and searches it.

Counts: no answer holds a count. A stranger counts the published comments of a post by paging, as anyone may who sees them. The cursor holds the position of the last comment of its page, and positions count every comment ever published under the post, deleted or withheld ones included. So a reader learns how many comments the post had published up to that point, and nothing about comments waiting, sent back or held. A hidden comment leaves a gap in the positions as a deleted one does, so a reader cannot tell the two apart. A comment shown again comes back at its old position: a walk that already passed that position does not see it, and a reader who compares two walks sees it reappear. The post's author gets no count either, see the decisions.

`tests/privacy.rs` builds two worlds that are the same from one account's side and differ in other accounts' comments that are not published, under a post of that account too, and in a comment that its writer deleted in one world and the post's author hid in the other. That account and a caller without a signature go through every route, writes included, and every answer must be the same in both worlds. It takes the routes from the module's API description, so it fails when a route is added without being called.

## Review

The review runs in `ws-worker`, as the module task `review` (`src/review.rs`), never in a request. The reviewer gets a `ReviewInput`: the text and its language, nothing that names the writer, the post or the comment. No transaction, row lock or database connection is held while the reviewer answers.

### The queue's data

There is no queue apart from the comments. The review reads and writes:

| Data | Means | Written by |
|---|---|---|
| `state = 'waiting'` | The comment is in the queue | a send inserts it; a verdict, the last failure, a deletion and the erasure handlers take it out |
| `received_at` | When the hub received the comment | a send |
| `review_after` | The hub clock time from which the comment is due; the queue's order is the order comments became due | a send (the receipt time), a claim (now plus the lease), a failure (now plus the back-off), a deferral for a deleted writer, post or post's account (now plus an hour) |
| `failed_reviews` | Every failed review of the comment; it sets the back-off, and a review of a comment with none is a first review | a failure, by the worker that holds the claim |
| `counted_failures` | The failures that came while the reviewer was healthy | a failure, by the worker that holds the claim |
| `reviewer_health`, one row per minute of the hub clock | How many first reviews gave a verdict and how many failed in that minute, over every worker | every round adds its first reviews in one statement, which also deletes the rows older than the window |

### A round

1. Claims up to 10 due comments (`ROUND_SIZE`) in one statement. It reads the first 200 due comments (`CANDIDATES`, 10 times the 20 waiting comments an account may have) in the order they became due, from an index, takes each account's first among them before any account's second, and within a turn the order they became due. It sets their `review_after` 60 seconds ahead (`LEASE`: the 30-second timeout and a margin of 30 seconds, `LEASE_MARGIN`, for the publish checks before the calls and the recording after them). Rows another worker is claiming are skipped (`FOR UPDATE SKIP LOCKED`). Until autovacuum runs, the claim also passes the index entries of rows that left the queue: after 200,000 rows of churn with autovacuum off, the first claim read 410,000 buffers in 31 ms, the next 5,245 in 16 ms.
2. Asks the reviewer about all of them at once, each call bounded by 30 seconds (`REVIEW_TIMEOUT`), each in a task of its own, so a reviewer that panics on one comment fails that review only.
3. Records the verdicts in the order the hub received the comments, each in its own transaction, which changes the comment only if it still waits.
4. Adds the round's first reviews to the reviewer's health and reads the window of it: the current minute of the hub clock and the four before it (`HEALTH_WINDOW_MINUTES`), so between 4 and 5 minutes, every worker's rounds included. A first review is one of a comment that had no failed review when the round claimed it. A retry adds nothing, whatever its outcome.
5. Records the failures. Every failure makes its comment wait longer: 30 seconds after the first failed review (`FIRST_RETRY`), doubled after each further one, at most 15 minutes (`MAX_RETRY`). A failure counts against its comment only while the reviewer is healthy: at least 20 first-review verdicts in the window (`HEALTH_MIN_VERDICTS`) and at most one first review in ten failed (`HEALTH_ONE_FAILURE_IN`). After 5 counted failures (`MAX_COUNTED_FAILURES`), and no sooner than an hour after the hub received it (`GIVE_UP_AFTER`), the comment leaves the queue as `unreviewable`, which its writer sees.

The health counts first reviews only. A comment the reviewer never answers is asked 8 times in its first hour and 4 times an hour after. When those retries counted, such comments held the share of failures above one in ten once they were more than about 1.5 percent of the comments: at one in 50, 97 of 100 were still waiting after 8 hours, asked 388 times an hour after the traffic stopped, because nothing counted. For a reviewer whose failures do not depend on the comment, a first review fails as often as any other, so the health still tells an outage from a comment it cannot answer.

The loop starts the next round at once after a full round, and waits 2 seconds (`POLL_INTERVAL`) after a round that was not full. A reviewer that answers bounds the rate of calls by its own speed, since a worker never has more than 10 calls open. A reviewer that is down and fails every call at once gets the first pass over the queue as fast as the calls fail (a simulation measured at least 430 calls a second with 20,000 comments waiting), then each waiting comment 8 times in its first hour and 4 times an hour after, by the back-off.

### What this gives

Below, q is the time a round's queries take, and the numbers come from the constants above.

- **No account stalls another.** A comment that is due waits at most ⌈N / 10⌉ + 2 rounds, where N is the number of comments that became due before it: the round in progress when it became due, at most ⌈N / 10⌉ rounds that take comments due before it (each takes 10 of them, and a comment a round takes leaves the queue or is due again only after it), and its own. N counts at most 20 comments of each other account. A round lasts at most 30 seconds plus q, so a round of hanging reviews costs 30 seconds plus q, and the loop waits 2 seconds after a round that was not full. Of the rounds before a comment's own, only the one in progress when it became due can be one that was not full: a round that is not full claims every due comment no other worker is claiming.
  - While fewer than 10 accounts have due comments, every round takes each account's first due comment, so a comment is decided in the round after the one in progress: within 62 seconds plus 2q when every other review hangs. 19 comments of one writer that the reviewer never answers do not change that.
  - A accounts with one due comment each (N ≤ A − 1): when every other review hangs, a comment waits at most (⌈(A − 1) / 10⌉ + 2) × (30 s + q) + 2 s, for 500 accounts 52 rounds, 26 minutes plus queries. When the reviewer answers each call in r seconds, (⌈(A − 1) / 10⌉ + 2) × (r + q) + 2 s, for 500 accounts and r = 1 s about a minute.
  - 10 other accounts with 20 hanging comments each, all due before it: at most 22 rounds, 22 × 30 s + 2 s, 11 minutes plus queries.
  - What bounds everyone's wait while reviews hang is the number of accounts. Each hanging review holds a slot of its round for the 30-second timeout, and a worker has 10 slots. Enough accounts whose comments the reviewer does not answer in time use up the reviewer's time, and then every comment waits, see "Not here yet". Comments that fail at once cost a round only its queries, and one worker answers several hundred such calls a second, so they do the same only with thousands of accounts at the cap.
- **One review per comment at a time, while a round's queries take less than the margin.** A claim lasts 60 seconds, 30 more than a review may take. A round whose publish checks and recording outlast the margin can let another worker ask about the same comment again. That converges: the first verdict recorded stays, a later one changes nothing and gives no second position, and only the holder of a claim records a failure. A worker that dies leaves its claims, which run out after 60 seconds, and another worker takes them.
- **A reviewer whose failures do not depend on the comment rarely uses one up.** Assume each call fails with a chance p, independent of the comment and of every other call. A comment leaves only after failing every review for at least an hour. When rounds reach it as soon as it is due, that takes at least 9 failed reviews, at 0, 30, 90, 210, 450, 930, 1830, 2730 and 3630 seconds, so the chance is at most p to the power of 9; a queue that lags behind can leave room for fewer, never fewer than 5. And 5 of them must count, which needs at most one first review in ten failed over the window. For p = 0.1 the chance is at most one in 10⁹. For larger p the window seldom shows the reviewer healthy: at p = 0.2, p⁹ is 5 × 10⁻⁷, and a window of 20 first reviews looks healthy only when none failed, a chance of 0.8 to the power of 20, about 0.012; over every size of the window the largest such chance is about 0.15, at 22 first reviews. The tests use up none of 200 comments at one failure in three and four in five; a simulation measured none of 5,000 used up at 1 in 3, 4 in 5, 1 in 9 and 1 in 11, and with outages that came and went.
- **An outage loses nothing.** Without a reviewer configured, the task has nothing to run and comments wait, unchanged, for as long as it takes. While the reviewer answers no one, no failure counts. After the outage ends, a waiting comment is asked again no later than 30 seconds plus the time from its first failed review to the end of the outage, and never later than 15 minutes after the end, and then as soon as a round reaches it. The back-off doubles, so the wait after the last failure is at most 30 seconds more than all the waits before it. For a reviewer that times out, whose first failure comes 30 seconds into the outage, that is no later than the outage lasted.
- **On a quiet hub, a comment the reviewer cannot answer waits.** With fewer than 20 first-review verdicts in the window no failure counts. Such a comment is asked at 0, 30, 90, 210, 450, 930, 1830 and 2730 seconds, then every 15 minutes, four times an hour, until other comments show the reviewer healthy, and leaves after its fifth counted failure.
- **Comments the reviewer cannot answer leave a busy hub,** as `unreviewable`, and each writer may send a new comment in its place. Their retries add nothing to the health, so while first reviews show the reviewer healthy, every failure of theirs counts: each leaves at its first review an hour or more after receipt, at 3630 seconds after 9 calls when rounds keep up with the queue. With one comment in 50 that the reviewer never answers on a busy hub, all of them leave this way and no honest comment is used up (`tests/queue.rs`, 960 comments of 49 writers over two hours; a larger simulation had 5,000 comments of 500 writers over four hours).
- **What the rule assumes: a retry fails no more often than a first review.** It cannot tell a comment the reviewer cannot answer from a comment whose retries fail for a cause outside it, such as a gateway in front of the reviewer that keeps an error per input. Both leave as `unreviewable` after the hour while first reviews look healthy, and their writers may send them again. In a simulation, when 1 first review in 20 failed and every retry of those failed, 262 of 5,000 comments left this way.
- **Bounds per account.** An account has at most 20 waiting comments, so the queue holds at most 20 times the number of accounts. What one account's comments that the reviewer never answers cost it, at most:
  - Leaving 20 to be retried: each is asked 8 times in its first hour and 4 times an hour after, so at most 160 calls in the first hour and 80 an hour after.
  - Deleting its comments and sending again at the rate limit: `comment_write` allows 120 requests an hour, and at 20 waiting each new comment needs a deletion, so at most 60 new comments an hour, each asked at once and after 30, 90, 210, 450 and 930 seconds. With 20 waiting and 60 replaced an hour, a comment waits 20 minutes on average and is asked 6 times: 360 calls an hour. The best mix of waits just past 930 and 1830 seconds, 6 and 7 calls, gives about 380.
  - Commenting on posts of its own and deleting the posts: a post's deletion removes its comments, so the account frees its waiting comments without a comment request, and only `post_write` (30, then one every 20 seconds) bounds the deletions. All 120 requests an hour of `comment_write` are then new comments. With 20 waiting and 120 replaced an hour, a comment waits 600 seconds on average. Waits just past 450 seconds (5 calls) and just past 930 seconds (6 calls) in the mix that averages 600 seconds, 11 in 16 of the shorter, give about 5.3 calls a comment: about 640 calls an hour, which is at most 5.3 hours of reviewer time an hour at the 30-second timeout.
- **What an attacker who knows the rule can still do.** Hold the health down with new comments that fail their first review, so that no failure counts and nothing is given up: its comments then stay in the queue, and so do other comments the reviewer cannot answer. To do that it needs more than one first-review failure for every nine first-review verdicts in the window. Retries do not help it. The rate limit bounds what one account causes: `comment_write` allows a burst of 20 and then one request every 30 seconds. Past 20 waiting comments each new one needs room, and the account need not spend a comment request on it: it comments on a post of its own and deletes the post, which removes the comments and costs a request of `post_write` (30, then one every 20 seconds). So every comment request can be a new comment: one account causes at most 30 first-review failures in its first five minutes (20 at once from a full budget, then 10 more as the budget refills) and at most 10 in every five minutes after (10 requests). A failure holds the health down while failures are more than one in ten of the window's first reviews, so f failures hold down a window with fewer than 9 × f verdicts: one account holds down a hub with fewer than about 90 first-review verdicts in the window, about 1,080 an hour, and for its first minutes one with fewer than about 270. The number of accounts it uses is the bound nobody set. It can also send a text that makes the reviewer slow for everyone; other comments' failures then count only while the reviewer stays healthy, and those comments' writers can send them again.

The hub clock never goes back: when the system clock jumps back by J seconds, the hub clock stands still until the system clock catches up. Leases, back-offs, the hour before giving up and the health window are hub clock times, so those that run across the jump stretch by up to J seconds. When the system clock jumps forward by J seconds, the hub clock jumps with it, and those that run across the jump end up to J seconds early: after a jump of a day, a comment with 4 counted failures received 10 minutes before became unreviewable at its next counted failure, as soon as the window held 20 fresh verdicts. Claims that end early can let a second worker ask again, which converges. The window starts empty, so no failure counts until it holds 20 verdicts.

It converges:

- Reviewed twice, after a claim ran out: the verdict's transaction locks the row and records it only if the comment still waits. The second finds it decided and changes nothing. A publication takes the next position of the post under the post's row lock, so the comment is published once.
- A worker stopped mid-review: nothing was recorded, and the comment is due again when its claim runs out. Only the holder of a claim records a failure, so a late failure never undoes a newer claim's work.
- Two workers at once add to the same health rows, each in one statement that adds to the row of its minute.
- The writer, the post or the post's account is deleted while a comment waits: the comment is never sent to the reviewer. It is put off by an hour, and the deletion handler removes it.
- The writer deletes the comment during its review: the verdict finds no waiting row and changes nothing.
- Sends of one writer at the same moment: each takes the writer's sending lock, an advisory lock, before it reads the comments it holds, so they count the waiting comments one after another and the bound of 20 holds exactly.

The worker builds its state with `ws_app::handler_state`, which holds no reviewer, and adds the `HttpReviewer` that `WS_REVIEWER_URL` names (`ws_app::config::comment_reviewer`). Without the setting, comments wait. `CommentReviewer` lives in ws-core, so `ws-worker` can be handed an implementation through `AppState::with_comment_reviewer`, and so can `ws-api`, though nothing there calls it.

## Storage

Three tables in the schema `comments` (`migrations/0001_comments.sql`; `migrations/0002_hidden.sql` adds the state `hidden` to the checks and to the index of the writer's list):

- `comments`: one row per comment id: the writer, the post and its account, the state, the receipt time, the envelope and its signing key id, the record and the media key id, the reason, the position and publication time once published, the comment it replaced, and for the review when it is due or until when it is claimed, its failed reviews and those that counted. A deleted comment keeps only its id, its writer, its post, its post's account and its receipt time, which orders the export; every other column is NULL or 0.
- `commented_posts`: one row per post with a published comment: its account and the last position given out.
- `reviewer_health`: one row per minute of the hub clock of the window, the current minute and the four before it: how many first reviews gave a verdict and how many failed. It names no comment, writer or post.

## Decisions

These are the rules and defaults of the first version. The project owner may change any of them.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the review runs | A task of `ws-worker`, with the waiting rows as its queue | In the request: a writer would wait for a model, and a reviewer that is down would refuse comments. Outbox events: a delivery gives up after 20 attempts, and a comment must wait for a reviewer as long as it takes |
| Order of the queue | The order comments became due, reading only the first 200 due comments (10 times the cap of 20 per account), and among them each account's first before any account's second | Oldest first without turns: one account's backlog decides when everyone else's comments are reviewed. At most one comment per account in a round: a writer's second comment would wait a round even on an idle hub. Turns across every due comment of the queue: each claim sorted the whole queue, 535 ms on 100,000 waiting comments, and the queue's length was in an attacker's hands. A table of the accounts with waiting comments, for strict turns per account: a second record of who waits, which must agree with the comments |
| Concurrency | 10 reviews at once per worker, all of a round's, each bounded by 30 seconds; a worker setting would replace the constant `ROUND_SIZE` | One at a time: a round of 20 comments the reviewer never answers took 10 minutes. Unbounded: the queue's length would decide the load on the reviewer |
| Claims | `review_after` moved 60 seconds ahead in one statement with `SKIP LOCKED`, the 30-second timeout and a margin of 30 seconds for the round's queries, checked at compile time to outlast the timeout; no lock is held while the reviewer answers | No claim: two workers asked about every comment, two reviews each. A row lock held during the review: a connection per review, held for up to 30 seconds. A separate lease column: two columns that must agree, where one says both "not before" and "not while claimed" |
| Telling a failing reviewer from a comment it cannot answer | The reviewer's health in a table every worker adds to, of first reviews only: a failure counts against its comment only while the window holds at least 20 first-review verdicts and at most one failure in ten first reviews | Health of every review, retries included: comments the reviewer never answers held it down by being asked again, and at one comment in 50, 97 of 100 never left. Leaving out only the failing comment's own earlier failures: one more number per comment to subtract, and the other stuck comments' retries would still count. Every failure counts: an outage would use up every waiting comment. A failure counts when another review of the same round got a verdict (the rule of round 1): a reviewer that failed one call in three used up 11 of 200 honest comments, and one that failed four in five used up 92. Giving up by age alone: a reviewer down for an hour would use up every comment older than an hour. Health per worker: state a restart loses, and two workers would judge one reviewer differently |
| Waiting after a failure | A back-off from 30 seconds, doubled after each failed review, counted or not, up to 15 minutes | A fixed retry of 30 seconds: one account's comments that the reviewer never answers took 5 reviewer-hours an hour. A back-off of counted failures only: during an outage every comment would be asked every 30 seconds. A pause of the whole loop for 30 seconds after a round without a verdict: each round of hanging reviews took a minute, and 500 accounts' comments took 50 minutes |
| The loop after a full round in which reviews failed | Starts the next round at once, as after any full round; it waits 2 seconds only after a round that was not full. A reviewer that answers bounds the rate by its own speed, at most 10 calls open per worker. One that is down and fails every call at once gets the first pass over the queue as fast as the calls fail, then each waiting comment 8 times in its first hour and 4 times an hour after, by the back-off | A wait of 2 seconds after a round in which reviews failed and none decided a comment: a reviewer that is down got 300 calls a minute per worker in place of about 430 a second with 20,000 waiting, but comments the reviewer refuses at once then held a worker to 5 a second. Accounts at the cap are due 20 times in 15 minutes each once the back-off reaches its longest wait, so about 225 such accounts stalled everyone, where without the wait it takes thousands. 30 seconds: a round of hanging reviews took a minute |
| A comment the reviewer cannot answer | After 5 counted failures and no sooner than an hour after receipt, the state `unreviewable`, with no reason; the writer may send a new comment in its place, with `replaces` | Retrying for ever: such comments came back every hour and kept the reviewer busy. `held` with a reason outside the five: held is a judgement of manner, which a later appeal will question, and an export would show it as one. Removing the comment: the writer would lose its text without being told |
| A quiet hub | Under 20 first-review verdicts in the window nothing counts, so a comment the reviewer cannot answer waits and is asked four times an hour for as long as the hub stays quiet. To revisit when the reviewer service exists and its failures are known | A window that grows back until it holds 20 first-review verdicts, up to a day: on a quiet hub old verdicts would make an outage look healthy, and an outage of an hour would use up the comments that arrived at its start |
| Retries that fail more often than first reviews | Not told apart from comments the reviewer cannot answer: while first reviews look healthy their failures count, and they leave as `unreviewable` after the hour; their writers may send them again | Counting a retry's failure in the health when its comment's first failure came while the hub was healthy: comments the reviewer never answers would again hold the health down with their own retries, and so keep themselves from ever leaving, which counting first reviews only removed |
| Comments removed by a post's deletion | Count against their writers' caps no more: the cap counts waiting comments, and a deleted post's comments wait no longer. So an account that comments on its own post and deletes the post frees its cap without a comment request, which `post_write` bounds | A count per writer of the comments removed that way, kept against the cap for the rest of their wait: a second record of what waits, which must agree with the comments, to bound an attacker whom the rate limit of posts already bounds |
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
| Waiting comments per account | At most 20; a send beyond is refused with `too_many_waiting` before anything is stored, and sends of one writer count under an advisory lock of the writer | No bound but the rate limit: a writer whose comments the reviewer never answers had 2,879 waiting after a day, and the queue grew without end |
| A module task that ends | The worker stops with a failure when a module task panics or returns, and its supervisor restarts it. A review task that panics every time keeps the worker in a restart loop, and the delivery of events for every module, the erasure handlers included, runs only in the time between two starts | Restarting the task inside the worker with a back-off: the worker would look healthy to its supervisor while no comment is reviewed, and the hub has no alerting yet that would show it |
| Hiding a comment | The post's author hides a published comment with a new state, `hidden`, by a migration of the checks on `state`, `position` and `published_at`. No reason: the check on `reason` stays as it was | A separate table: two places to look for one comment. A reason such as `hidden_by_author` beside the reviewer's five: it would mix the author's choice with judgements of manner, and an export would show it as one |
| What the writer of a hidden comment sees | The state `hidden`, in its own list and its export | Telling the writer nothing, so it still reads as published: the writer would believe others read it. The cost: the writer learns the author hid it, and may resent it |
| Showing a hidden comment again | It comes back at its old position and with its old publication time | A new position at the end: it would read as a new comment, and the post's position count would grow by a comment nobody wrote |
| The author's view of what it hid | A signed list per post, in the same pages and shape as the post's list | A list across all the author's posts: a new index and cursor for no screen that needs it yet. No list: the author could not find a comment to show it again |
| Rate limit of hiding | `comment_hide`: 120 per 10 minutes per account, for hiding and showing again | `comment_write`: an author clearing a pile of comments would spend the budget for writing, 20 at a time |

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

- `tests/routes.rs`: hiding a comment and showing it again by the post's author, twice and at once, the list of what it hid, the 404 for everyone else, and a hidden comment its writer deletes or tries to replace. Sending, each refusal code with the text limit at its bound, sending twice and two sends at once, the record, deleting in every state, reading one's own, the writer's list in pages and its order within one second, the record shown only once published, the publication time, a deleted writer's comments left out of the post's list while the directory still answers for its key, and requests that take no body or query.
- `tests/review.rs`: each verdict and what the reviewer gets, no reviewer, a reviewer that panics on one comment beside a slow one, the 30-second timeout on tokio's paused clock, the loop's two rules on the paused clock (1000 due comments all decided before the clock moves, and an idle queue that gets a comment each second claimed at most once every 2 seconds), one writer's backlog against another writer's comment, two workers at once, two reviews after a claim ran out, a late verdict after another worker decided, a failure that comes after its claim ran out, a review cut off before its verdict, a deletion during a review, waiting comments of a deleted writer, post or author, rephrasing, and the order of a post's list while comments are published, deleted and sent back between two pages.
- `tests/deletion.rs`: account deletion as writer and as post's author, post deletion, each with comments in every state, and the export with every state and across its pages.
- `tests/migration.rs`: the migration of the hidden state on a table with a comment in every state of the first migration.
- `tests/privacy.rs`: the two-world test of every route, and that reads store nothing.
- `bins/ws-api/tests/comments.rs`: the routes with real signatures and the real identity, posts and directory modules, a viewer that holds only the hub root key verifying a served comment, and a revoked key.
- `bins/ws-api/tests/comment_logs.rs`: no log line and no event names a comment, a post or an account.
- `bins/ws-api/tests/deletion.rs`: the column search after an account deletion, and the export section.
- `tests/queue.rs`: reviewers that fail one call in three and four in five use up none of 200 comments of 50 writers; a comment the reviewer never answers becomes unreviewable after its fifth counted failure and not before the hour; one comment in 50 that the reviewer never answers, on a busy hub for two hours, leaves at 3630 seconds and uses up no honest comment; on a quiet hub it waits and backs off over six hours; two workers add to the same health; the first review after outages of two minutes and six hours; the bound of 20 waiting comments, sends at once against it, and a writer at the rate limit for a day; a claim among thousands of comments that are not due, and one that reads the comments that became due first though others were received before them; and the health rule, the window and the hour at their bounds, with health rows the test writes.
- `bins/ws-worker/tests/process.rs`: the worker runs the review task, which says that comments wait without a reviewer (`runs_the_module_tasks`); a task that panics or returns stops the worker with a failure (`a_task_that_panics_or_returns_stops_the_worker_with_a_failure`); and the worker exits after SIGTERM while a task never returns (`sigterm_with_a_task_that_never_returns_still_exits`).
- `crates/ws-protocol/tests/comment_vectors.rs`: the test vectors of a comment and its record (section 15 of the comments protocol), which it regenerates and checks.

## Not here yet

- The reviewer service and its HTTP adapter, the guideline, the prompt and the test corpus.
- Appeals and a moderator's view.
- Pinning, and blocking an account.
- Comments for followers only, and comments turned off for a post.
- Notifications of comments.
- Comments on stories, and likes of comments.
- Comments in the app. Signing and verifying them is in `crates/ws-ffi` and `packages/crypto`.
- Bounds that only the rate limit sets today: no maximum of comments per post or of comments per writer under one post. A writer can keep 20 comments in 10 minutes coming under one post for as long as it likes, and every one is reviewed. The reviewer's spend is bounded per account (see "What this gives"), not in all.
- A bound on everyone's wait while reviews hang. Today the number of accounts bounds it: each hanging review costs a slot for the 30-second timeout, a worker has 10 slots, so enough accounts at the cap of 20 comments that the reviewer hangs on use up the reviewer's time, and every comment then waits. An attacker with fewer than thousands of accounts needs a text the reviewer hangs on: comments that fail at once cost a round only its queries, and one worker answers several hundred such calls a second. With honest comments every 10 seconds and accounts whose 20 comments all hang and stay waiting, one worker gives the waits below, where q is the time a round's queries take. The rows for 1 and 10 accounts are bounds the README derives; those for 100 and 500 come from a model of one worker, not from a hub:

  | Accounts at the cap, comments hang | Honest wait | Honest comments still waiting | Source |
  |---|---|---|---|
  | 1 | at most 62 s plus 2q | none | the bound under "No account stalls another", fewer than 10 accounts with due comments |
  | 10 | at most 22 rounds, 662 s plus 22q | none | the same bound, 200 hanging comments due before it |
  | 100 | median 7,800 s, longest 8,260 s | 826 after 6 hours, growing | a model of one worker, round by round |
  | 500 | median 31,500 s, longest 33,030 s | 3,301 of 4,318 after 12 hours | a model of one worker, round by round |

  No honest comment is used up, and comments are served in the order they became due, so the median and the longest wait lie close together. What would bound it: a share of the reviewer's time per account, or a budget of review attempts per account, so that each account's hanging comments take at most its share of the slots.
- A deletion spends the sending budget: `DELETE` is in the class `comment_write`, so a writer who deletes 20 comments in 10 minutes cannot send one until the budget refills, one comment every 30 seconds. The deletion of a post spends `post_write` instead and removes the post's comments, see "Bounds per account".
