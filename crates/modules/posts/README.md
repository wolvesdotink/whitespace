# ws-posts

The posts module: publishing, reading and deleting text posts, a creator's posts and the following feed, in the Postgres schema `posts`. A post is the signed envelope of [the post protocol](../../../docs/protocol/posts.md). The hub publishes it by section 12.1, signs a publication record with its media key, and serves both exactly as stored. The module depends on no other module crate and reads no other module's tables. It reads key standing and the hub clock through the `KeyDirectory` of ws-core, which the identity module implements, and the follow graph through the `FollowGraph`, which the social module implements.

The crate docs (`cargo doc -p ws-posts --open`) hold the full rules. This file is the short version.

## Routes

Every answer carries `Cache-Control: no-store`, so a deleted post stops being served at once.

| Route | Signed | Does | Answers |
|---|---|---|---|
| `PUT /posts/{post_id}` | yes | Publishes a post of the caller | 201 published, 200 published before, 400, 401, 403, 409, 413, 422 |
| `GET /posts/{post_id}` | no | The post, its record and the key standings to verify them | 200, 400, 404 |
| `DELETE /posts/{post_id}` | yes | Deletes a post of the caller | 204, 400, 401, 404, 413 |
| `GET /posts/by-account/{account}` | no | A creator's posts, newest first, in pages | 200, 400 |
| `GET /posts/feed` | yes | The caller's following feed, newest first, in pages | 200, 400, 401, 413 |
| `GET /posts/media-keys` | no | The hub media keys | 200, 400 |

Bodies. Envelopes and keys are base64url without padding, post ids 66 lowercase hex digits, account ids 32 and key ids 64:

- `PUT /posts/{post_id}` takes `{"post": "<envelope>"}` and answers `{"post_id": "…", "publication": "<record>"}`. A 201 also has `Location: /posts/{post_id}`.
- `GET /posts/{post_id}`: `{"post_id", "post", "publication", "keys": [KeyView]}`.
- `KeyView`: `{"key_id", "role": "device"|"hub_media", "account": "…"|null, "key", "revoked_at": seconds|null}`. `keys` holds the device key that signed the post and the hub media key that signed the record.
- A creator's posts: `{"posts": [{"post_id", "post", "publication"}], "keys": [KeyView], "next_cursor": "…"|null, "rule": "newest_first"}`.
- The feed: the same, plus `"mark": "…"|null` and `"caught_up": true|false`.
- `GET /posts/media-keys`: `{"keys": [{"key_id", "key", "current": true|false, "revoked_at": null}]}`.

Pages take `cursor` and `limit` (1 to 50, 20 by default). The feed also takes `since`.

## Refusals

Every refusal is a problem detail with a `code`. A refusal of the publish rule for one block also has `block`, the block's index from 0.

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The path, the query or the body does not parse, or the envelope or the post breaks the format |
| `post_id_mismatch` | 400 | The path names another post id than the content id of the envelope |
| `over_limit`, `unknown_version`, `unknown_critical_extension`, `unsupported_algorithm`, `wrong_structure_type` | 400 | The envelope or the post, as section 18 says |
| `invalid_cursor` | 400 | A cursor or mark is malformed or of another kind |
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

Then the hub records the receipt time and the publication time, both the hub clock's reading, signs the publication record with the hub media key, and stores the envelope, the record, the key id of the request and the event, in one transaction.

### Times and revocation

The receipt time comes from the identity module's hub clock, read after the shared lock on the post's signing key. A revocation of that key locks the same row first, so it either commits before the publication reads, and the publication sees R, or it waits until the publication commits and then reads the clock itself. So R is never before a receipt time recorded while the key was in good standing. If R equals the receipt time, the post was published, and the hub stops serving it, as section 15 says. `src/store.rs` explains the locks and their order.

A retry is checked with the receipt time recorded the first time, gets the first record, and changes no time. A refused envelope leaves nothing behind, not even a receipt time.

## Order

Both lists use one rule, `newest_first`: newest first by publication time, then by post id, larger first, among posts of the same second. The order is total, so a cursor never skips or repeats a post. The rule is a function in `src/ordering.rs` over an `OrderingInput`, which holds only public post attributes (post id, account, publication time), the reader's follow graph and a random seed. It has no member for likes, comments, views or dwell time, and a compile-fail test checks that such a member cannot be added unnoticed. Every page names the rule in `rule`, and the API description of the `posts` tag says "How this is sorted".

The feed holds the posts of the accounts the caller follows, and nothing else. The caller's own posts are not in it. To know where the new posts end, the app keeps the `mark` of the first post it showed and passes it back as `since`. The page that reaches the mark has `caught_up: true`, and its `next_cursor` leads on to the posts at and below the mark. The hub stores nothing about what anyone has seen.

## Hub media key

`ws-api` reads the seed of the hub media key from `WS_HUB_MEDIA_KEY_SEED`, 64 lowercase hex digits, and refuses to start without it. The seed is a secret: keep it in a secret store, never in a file in the repository. To rotate the key, start the hub with a new seed. `GET /posts/media-keys` lists the current key and every earlier key that signed a stored record, so old records keep verifying. The answers there are not signed: the app pins the hub media keys it trusts.

## Decisions

These are the choices of the first version. The project owner may change any of them.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Reading other modules' records | Interfaces in ws-core (`KeyDirectory`, `FollowGraph`) that identity and social implement, wired in by `ws-api` | Events: a revocation must be seen inside the publishing transaction, under a lock |
| Media | Refused with `media_not_supported` (422), the module's own code | Designing a media interface now: the storage side does not exist yet |
| Read shape | The envelope, the record and the key standings in one answer | Separate routes for standings: a viewer would need two requests per post |
| Key standings | Served by the hub, unsigned, until the key directory document exists | Signing them now: there is no hub root key yet |
| Deleted or unknown post | The same 404 `post_not_found` | Telling them apart: it would show that a deleted post existed |
| Deleting another account's post | 404, like an unknown post | 403: it would confirm the post exists |
| Second deletion | 204, no event | 404: a retry of a deletion must not fail |
| What a deletion keeps | The post id, the account and the times. The envelope and the record are cleared | Removing the row: the id must stay refused for ever |
| Status of a retry | 200 with the first record | 201 again: the client could not tell it changed nothing |
| Unsigned reads | One post, a creator's posts and the media keys | Signed reads: posts are public in version 1 |
| Own posts in the feed | Left out | Mixing them in: the feed is about others |
| Collapsing runs of one account | Left to the app | Doing it on the hub: it would be a second rule |
| Page size | 20 by default, 50 at most | |
| Short pages | A page can hold fewer posts than `limit` while more follow, when the hub may not serve a post it selected | Filling up pages: a page would read an unknown number of rows |
| Counts | None in any answer | A creator's list is public and can be walked, so the number of public posts is not secret |

## Events

| Topic | Payload |
|---|---|
| `posts.post_published` | `{"post_id": "…", "account": "…"}` |
| `posts.post_deleted` | `{"post_id": "…", "account": "…"}` |

A retry, a second deletion, and a refused or failed request publish nothing.

## Tests

- `tests/publish.rs`: every refusal code of a publication, the order of checks when two things are wrong, retries, and a post that verifies with `PublishedPost::verify_bytes` from what the read route returns.
- `tests/routes.rs`: reading, deleting, the media keys and their rotation, the outbox, the API description, and that no answer holds a count.
- `tests/lists.rs`: the order, cursors under inserts and deletes, ties in one second, the feed under follows and unfollows, and `since`.
- `src/tests/concurrency.rs`: two copies of one publication, publication against deletion both ways, and publication against revocation both ways, with R at exactly the receipt time.
- `bins/ws-api/tests/posts.rs`: the routes with real signatures, the real key directory and follow graph.

The tests here use stand-ins for the verifier, the key directory and the follow graph, in `tests/common`.

## Not here yet

- Image and video posts, which need the hub side of the storage protocol.
- Revoking a hub media key, and signing new records for the posts of a revoked one (section 12.5).
- A signed key directory document, which will replace the unsigned key standings.
- Rate limiting, which belongs in a shared layer of `ws-api`.
