# ws-posts

The posts module: publishing, reading and deleting text posts, a creator's posts and the following feed, in the Postgres schema `posts`. A post is the signed envelope of [the post protocol](../../../docs/protocol/posts.md). The hub publishes it by section 12.1, signs a publication record with its media key, and serves both exactly as stored. The module depends on no other module crate and reads no other module's tables. It reads key standing and the hub clock through the `KeyDirectory` of ws-core, which the identity module implements, and the follow graph through the `FollowGraph`, which the social module implements.

The crate docs (`cargo doc -p ws-posts --open`) hold the full rules. This file is the short version.

## Routes

Every answer carries `Cache-Control: no-store`, so a deleted post stops being served at once.

| Route | Signed | Does | Answers |
|---|---|---|---|
| `PUT /posts/{post_id}` | yes | Publishes a post of the caller | 201 published, 200 published before, 400, 401, 403, 409, 413, 422 |
| `GET /posts/{post_id}` | no | The post and its record | 200, 400, 404 |
| `DELETE /posts/{post_id}` | yes | Deletes a post of the caller | 204, 400, 401, 404, 413 |
| `GET /posts/by-account/{account}` | no | A creator's posts, newest first, in pages | 200, 400 |
| `GET /posts/feed` | yes | The caller's following feed, newest first, in pages | 200, 400, 401, 413 |

Bodies. Envelopes are base64url without padding, post ids 66 lowercase hex digits, account ids 32 and key ids 64:

- `PUT /posts/{post_id}` takes `{"post": "<envelope>"}` and answers `{"post_id": "…", "publication": "<record>"}`. A 201 also has `Location: /posts/{post_id}`.
- `GET /posts/{post_id}`: `{"post_id", "post", "publication"}`.
- A creator's posts: `{"posts": [{"post_id", "post", "publication"}], "next_cursor": "…"|null, "rule": "newest_first"}`.
- The feed: the same, plus `"mark": "…"|null` and `"caught_up": true|false`.
- Cursors and marks are lowercase hex, and opaque to clients: a creator's cursor 84 digits, a feed cursor 118, a mark 18.

Pages take `cursor` and `limit` (1 to 50, 20 by default). The feed also takes `since`, on a first page only.

## Refusals

Every refusal is a problem detail with a `code`. When one block is at fault, the problem also has `block`, the block's index from 0: for a refusal of the publish rule, and for a block that does not parse, such as a text block that declares a text length of zero. A parse error of the whole post has no `block`.

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The path, the query or the body does not parse, or the envelope or the post breaks the format, with `block` when one block does |
| `post_id_mismatch` | 400 | The path names another post id than the content id of the envelope |
| `over_limit`, `unknown_version`, `unknown_critical_extension`, `unsupported_algorithm`, `wrong_structure_type` | 400 | The envelope or the post, as section 18 says |
| `invalid_cursor` | 400 | A cursor or mark is malformed or of another kind |
| `malformed` | 400 | The feed gets both `cursor` and `since` |
| `invalid_limit` | 400 | `limit` is not a whole number from 1 to 50 |
| `wrong_signer` | 403 | The hub has no record of the post's key, the key acts for another account than the request, or its revocation is recorded at or before the receipt time |
| `bad_signature` | 403 | The post's signature does not verify |
| `wrong_account` | 403 | The post names another account than the request |
| `not_yet_valid` | 422 | Created at is more than 300 seconds after the hub clock |
| `media_not_supported` | 422 | The post names a media manifest. Temporary, see below |
| `unsupported_block`, `invalid_characters`, `not_normalized`, `invalid_format`, `cluster_too_long` | 422 | A text block breaks the publish rule, with `block` |
| `too_long` | 422 | The text blocks together have more than 5000 grapheme clusters |
| `post_deleted` | 409 | The post id was deleted and is never published again |
| `post_not_found` | 404 | No post the hub serves has this id, or, for a deletion, no post of the caller |

## Publishing

The checks run in the order of section 12.1. The first one that fails decides the answer:

1. The path, the query (none is taken) and the body.
2. The path's post id against the content id of the envelope's raw bytes.
3. The envelope layout.
4. Steps 4 to 11 of section 11, with the hub's receipt time, its record of the signing key and the hub clock. Step 9 is where `media_not_supported` comes.
5. A deleted post id gets `post_deleted`. A published one gets 200 with the first record.
6. The publish rule for each text block in order, then `too_long`.

Then the hub records the receipt time and the publication time, both the hub clock's reading, signs the publication record with the hub media key, and stores the envelope, the record, the publication request and the event, in one transaction.

### The publication request

Section 12.2 asks the hub to record the publication request that asked for the post. The row keeps what the first accepted request carried, through `SignedRequest::signed_parts` of ws-core: the value of its `Whitespace-Signature` header, which holds the account, the key id, the time, the nonce and the signature of identity section 10.5, the method, the path and the raw query, and the body with its BLAKE3 hash. With the hub's audience, which never travels, that is enough to verify the signature again with `RequestSignature::verify`, at the request's own time (`claimed_time`). A retry changes nothing, so the first request stays. No answer shows any of it.

The module keeps the exact body bytes rather than rebuilding them from the envelope: two clients can write the same JSON with other spacing, and the signature covers the bytes. A deletion clears the body, which holds the post envelope, and keeps the header value, the method, the path, the query and the body hash, none of which holds content. The signature still verifies over the stored hash.

### Times and revocation

The receipt time comes from the identity module's hub clock, read after the shared lock on the post's signing key. A revocation of that key locks the same row first, so it either commits before the publication reads, and the publication sees R, or it waits until the publication commits and then reads the clock itself. So R is never before a receipt time recorded while the key was in good standing. If R equals the receipt time, the post was published, and the hub stops serving it, as section 15 says. `src/store.rs` explains the locks and their order.

A retry is checked with the receipt time recorded the first time, gets the first record, and changes no time. A refused envelope leaves nothing behind, not even a receipt time.

## Order

Both lists use one rule, `newest_first`: newest first by publication time, then by post id, larger first, among posts of the same second. The order is total, so a cursor never skips or repeats a post. The rule is a function in `src/ordering.rs` over an `OrderingInput`, which holds only public post attributes (post id, account, publication time), the reader's follow graph and a random seed. It has no member for likes, comments, views or dwell time, and a compile-fail test checks that such a member cannot be added unnoticed. Every page names the rule in `rule`, and the API description of the `posts` tag says "How this is sorted".

A page holds only posts the hub serves, and so do its end and its cursor. It reads on past withheld rows, in batches that double from `limit + 1` up to 1024 rows, until it holds `limit + 1` servable posts or the rows end. A withheld post is rare: its key's revocation must be recorded at or before its receipt time, in the very second it came in. Each one costs a page one row read more, and every 1024 of them in a row one query and one key directory lookup more.

The feed holds the posts of the accounts the caller follows, and nothing else. The caller's own posts are not in it. The hub stores nothing about what anyone has seen.

## New posts in the feed

Which posts are new does not come from the display order. Every published post gets a hub-wide sequence number, and numbers become visible in the order of the commits: a publication takes its number from a single counter row as the last lock it takes, and holds the row until it commits. `src/store.rs` gives the lock order (post id, signer key, hub clock, counter) and the argument.

- A page read without `cursor` starts a walk. Its `mark` is the highest sequence number of the snapshot that served it, and the walk shows only posts up to that number, so a post published during the walk is never shown twice.
- `GET /posts/feed?since=<mark>` walks exactly the posts of followed accounts with a higher number, newest first by publication time and post id, in pages. A post of the same second with a smaller post id, and a post whose publication read the clock first and committed last, are new although they land below posts the app showed. The page with the last new post says `caught_up: true`, and its first page carries the new mark.
- The `next_cursor` after the last new post starts the walk of the older posts: every post of a followed account up to the old mark, from the top. The two walks together show every post of the feed up to the new mark once. So the app shows the new posts, then a marker, then the older posts, and misses or repeats none.
- A cursor carries its walk, so `since` goes only with a first page.
- A follow adds the account's earlier posts to the walk of the older posts, at their places, not to the new ones. A deleted post is in neither walk.
- The display order never uses the sequence number.

Known property: the mark tells a signed-in caller how many publications the hub has had, and two marks tell how many came in between. Hiding it would need a keyed encoding, which is new cryptography, so the mark stays a plain number that clients treat as opaque.

## The work of a feed page

A page reads each followed account through an index, in a lateral join over the followed accounts, and merges the results:

- From the top or below a cursor (the first walk and the walk of older posts), it reads at most one batch per followed account, `limit + 1` rows on a page without withheld posts, through `posts_by_account` in display order. Posts published since the walk began are read and skipped.
- In the walk of new posts, it reads each followed account's posts above the mark through `posts_by_account_seq`, and sorts them. Each account costs one index descent, which finds nothing when the account has no new post.

So a page costs one index descent per followed account, even for an account without posts, plus the rows above. The social module lets an account follow up to 5000 accounts. On a test table with 5000 followed accounts of 100 posts each (500000 rows), a first page of 20 read 105000 rows (21 per account), about 120000 buffers, in about 85 ms. A walk of 30 new posts read 30 rows and about 15000 buffers (3 per account) in 12 to 20 ms. These are the custom and generic plans of `src/tests/plan.rs`, whose ignored test prints them. The cost grows with the number of followed accounts, not with the length of their histories.

Cursors and marks are always accepted again: every field of one the server returns is copied from an accepted input, from a post it served or from the counter, and none is computed. A walk from the top says so with a flag instead of a made-up place. A property test checks this for arbitrary accepted inputs.

## Key standing

The module serves no key standing: not the account and revocation time of the device key that signed a post, and not the hub media keys. Sections 11 and 15 of the protocol require a viewer to use signature-authenticated key standing, also when the hub supplies it, and an unsigned answer would make that depend on TLS. So a viewer cannot complete section 11 from this module's answers alone until the signed key directory exists. That directory, and the hub key that signs its answers, get their own protocol document and module change later.

The hub itself still decides by key standing what it serves: a post whose signing key was revoked at or before its receipt time reads as `post_not_found` and is left out of every list.

## Hub media key

`ws-api` reads the seed of the hub media key from `WS_HUB_MEDIA_KEY_SEED`, 64 lowercase hex digits, and refuses to start without it. The seed is a secret: keep it in a secret store, never in a file in the repository. To rotate the key, start the hub with a new seed. The module keeps the current key and every earlier key that signed a stored record in its table `media_keys`, for later signing and serving decisions. No route reads it yet.

## Decisions

These are the choices of the first version. The project owner may change any of them.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Reading other modules' records | Interfaces in ws-core (`KeyDirectory`, `FollowGraph`) that identity and social implement, wired in by `ws-api` | Events: a revocation must be seen inside the publishing transaction, under a lock |
| Media | Refused with `media_not_supported` (422), the module's own code | Designing a media interface now: the storage side does not exist yet |
| Read shape | The envelope and the record, nothing else | |
| Key standings | Not served until signed directory answers exist | Serving them unsigned: a viewer that trusted them would depend on TLS, which sections 11 and 15 rule out |
| Deleted or unknown post | The same 404 `post_not_found` | Telling them apart: it would show that a deleted post existed |
| Deleting another account's post | 404, like an unknown post | 403: it would confirm the post exists |
| Second deletion | 204, no event | 404: a retry of a deletion must not fail |
| What a deletion keeps | The post id, the account, the times and the publication request without its body. The envelope, the record and the request body are cleared | Removing the row: the id must stay refused for ever |
| Stored publication request | The header value as received, the method, the path, the raw query, the body hash and the body | Only the signer's key id: the request could not be verified again. Storing the audience too: it is the hub's own and never travels |
| Status of a retry | 200 with the first record | 201 again: the client could not tell it changed nothing |
| Unsigned reads | One post and a creator's posts | Signed reads: posts are public in version 1 |
| Own posts in the feed | Left out | Mixing them in: the feed is about others |
| Collapsing runs of one account | Left to the app | Doing it on the hub: it would be a second rule |
| Page size | 20 by default, 50 at most | |
| Withheld posts in a list | A page reads on past withheld rows until it holds `limit` servable posts and knows whether one more follows. The answers are the same with or without a withheld row, and a cursor names only a post the hub served | Dropping withheld rows after a fixed `LIMIT`: the cursor named a withheld post and its time, and a withheld row decided whether the page before it advertised a continuation |
| What is new in the feed | Posts with a higher publication sequence number than the mark | The place in the display order: a post of the same second with a smaller id, or one that committed late, fell below the mark and was missed |
| Publication sequence | One counter row, locked as the last lock until the commit, so publications commit one after another through that short section | A Postgres sequence: numbers are handed out at once, so a lower number could become visible after a higher one |
| The mark | The plain sequence number, opaque to clients. It shows a signed-in caller the hub-wide number of publications | Hiding it: needs a keyed encoding, which is new cryptography |
| After the last new post | The next cursor starts the walk of the older posts from the top, bounded by the old mark | A cursor just above the mark's place: it needed arithmetic on the place that could overflow, and it missed posts of accounts followed since |
| `since` with a cursor | Refused as `malformed`: a cursor carries its walk | Ignoring one of them: the client could not tell which walk it got |
| Feed query | One ordered index scan per followed account, at most a batch each, merged | One scan over all followed accounts with `account = ANY(...)`: it read and sorted every post of every followed account for each page |
| Index of the walk of new posts | `posts_by_account_seq` on `(account, seq)` | The display order index: it would read an account's whole history to find it has no new post |
| Lower sequence bound in the walk of older posts | None in the query | A bound of 0 that holds for every post: the generic plan took it for a narrow range and read every post through the sequence index |
| Counts | None in any answer | A creator's list is public and can be walked, so the number of public posts is not secret |

## Events

| Topic | Payload |
|---|---|
| `posts.post_published` | `{"post_id": "…", "account": "…"}` |
| `posts.post_deleted` | `{"post_id": "…", "account": "…"}` |

A retry, a second deletion, and a refused or failed request publish nothing.

## Tests

- `tests/publish.rs`: every refusal code of a publication, the order of checks when two things are wrong, retries, and a post that verifies with `PublishedPost::verify_bytes`. The post and the record come from the read route, and the directory answers from the hub's own records and the configured hub media key, as a stand-in for the signed key directory.
- `tests/routes.rs`: reading, deleting, rotating the hub media key, the outbox, the API description, and that no answer holds a count or key standing.
- `tests/lists.rs`: the order, cursors under inserts and deletes, ties in one second, the feed under follows and unfollows, `since` with a post of the same second and a smaller id, a follow and a deletion between two refreshes, forged cursors at the edges of their ranges, and the same answers with and without a withheld post at the first place, in the middle, at a page boundary and at the end.
- `src/tests/feed.rs`: a publication that reads the clock first and commits last is new, and a publication that waits for the counter cannot make a lower number visible after a higher one.
- `src/tests/plan.rs`: on 400 accounts with 100 posts each and 200 without, a first page reads at most one batch per followed account, and a walk of new posts reads only the new posts, both under custom and generic plans, by `EXPLAIN (ANALYZE, BUFFERS)`.
- `src/routes.rs`: a property test that every cursor and mark of an answer is accepted again.
- `src/tests/concurrency.rs`: two copies of one publication, publication against deletion both ways, and publication against revocation both ways, with R at exactly the receipt time.
- `bins/ws-api/tests/posts.rs`: the routes with real signatures, the real key directory and follow graph.

The tests here use stand-ins for the verifier, the key directory and the follow graph, in `tests/common`.

## Not here yet

- Image and video posts, which need the hub side of the storage protocol.
- Revoking a hub media key, and signing new records for the posts of a revoked one (section 12.5).
- Signed key directory answers, and the hub key that signs them. Until they exist, a viewer cannot complete section 11 from this module's answers alone.
- Rate limiting, which belongs in a shared layer of `ws-api`.
