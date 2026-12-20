# ws-stories

The stories module: publishing text stories, serving an account's live stories until each ends, telling a person which accounts they follow have a live story, and deleting stories, in the Postgres schema `stories`. A story is the signed envelope of [the stories protocol](../../../docs/protocol/stories.md). The hub publishes a text story by section 10, signs the publication record of the posts protocol (section 12.4 of [posts.md](../../../docs/protocol/posts.md)) with the hub media key, and serves both exactly as stored until the story ends, 86400 seconds after the publication time in the record.

The module depends on no other module crate and reads no other module's tables. It reads key standings and the hub clock through `KeyDirectory`, account standings through `AccountStanding`, whom an account follows through `FollowGraph`, and the signed directory answers it serves through `HubDirectory`, all of ws-core. It signs records through `HubRecordSigner`. It publishes no events and keeps nothing about who read a story. `src/store.rs` gives the locks.

## Routes

Every answer carries `Cache-Control: no-store`, so no cache serves a story past its end or its deletion.

| Route | Signed | Does | Answers |
|---|---|---|---|
| `PUT /stories/{story_id}` | yes | Publishes a text story of the caller | 201 published, 200 published before, 400, 401, 403, 409, 413, 422, 503 |
| `DELETE /stories/{story_id}` | yes | Deletes a story of the caller | 204, 400, 401, 404, 410, 413 |
| `GET /stories/by-account/{account}` | no | The account's live stories, newest first | 200, 400, 500, 503 |
| `GET /stories/following` | yes | The accounts the caller follows that have a live story, by their newest story | 200, 400, 401, 410, 413, 500, 503 |

Rate limit classes of `ws-api`: `PUT` and `DELETE /stories/{story_id}` are `post_write`, the class of publishing and deleting posts: a story costs the hub what a post costs, a signature check and a signature with the hub media key, so one budget per account covers both. The read by account is `post_read`, a public read limited per client only, as a creator's posts are. `GET /stories/following` is `feed`, limited per client and per account: the app reads it as it reads the following feed, from the same follow set, and its refusals are the feed's for the same causes. See "Rate limits" in the [root README](../../../README.md#rate-limits).

Bodies. Envelopes are base64url without padding, story ids 66 lowercase hex digits, account ids 32:

- `PUT /stories/{story_id}` takes `{"story": "<envelope>"}` and answers `{"story_id": "…", "publication": "<record>"}`.
- `GET /stories/by-account/{account}` takes no query and answers `{"stories": [{"story_id", "story", "publication"}], "directory": {"key_standings": [...], "hub_key_certificates": [...]}, "rule": "newest_first"}`.
- `GET /stories/following` takes no query and no body and answers `{"accounts": [{"account", "newest_story_id"}], "rule": "newest_first"}`.

An example: a creator publishes a story, and a viewer reads the account's stories.

```
PUT /stories/01a4...9e   {"story": "d3NzcAFC..."}
201 {"story_id": "01a4...9e", "publication": "d3NzcAFB..."}

GET /stories/by-account/5f0c...21
200 {"stories": [{"story_id": "01a4...9e", "story": "d3NzcAFC...", "publication": "d3NzcAFB..."}],
     "directory": {"key_standings": ["..."], "hub_key_certificates": ["..."]},
     "rule": "newest_first"}
```

The app of a person who follows that account learns that it has a live story, and which is the newest:

```
GET /stories/following   (signed)
200 {"accounts": [{"account": "5f0c...21", "newest_story_id": "01a4...9e"}], "rule": "newest_first"}
```

A viewer verifies each story with `DirectoryState::verify_published_story`, from the answer alone, once it holds the hub root key and has pinned the account's root key, and shows it until 300 seconds before its end by its own clock (section 8).

## Refusals

Every refusal is a problem detail with a `code`.

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The path, the query or the body does not parse, or the envelope or the story breaks the format |
| `story_id_mismatch` | 400 | The path names another story id than the content id of the envelope |
| `over_limit`, `unknown_version`, `unknown_critical_extension`, `unsupported_algorithm`, `wrong_structure_type` | 400 | The envelope or the story, as section 12 of the protocol says |
| `wrong_signer` | 403 | The hub has no record of the story's key, the key acts for another account than the request, its revocation is recorded at or before the receipt time, or a hub key certificate names it |
| `bad_signature` | 403 | The story's signature does not verify |
| `wrong_account` | 403 | The story names another account than the request |
| `story_deleted` | 409 | The story id was deleted and is never published again |
| `image_story_not_supported` | 422 | The story shows an image. The module's own code |
| `unsupported_block` | 422 | The story's block is one this version cannot show |
| `not_yet_valid` | 422 | The story's created at is more than 300 seconds after the hub clock |
| `expired` | 422 | The story's created at is 300 seconds or more before the hub clock, or a retry's story has ended |
| `invalid_characters`, `not_normalized`, `invalid_format`, `cluster_too_long`, `too_long` | 422 | The text breaks the publish rule of posts section 9.1, or has more than 5000 grapheme clusters (section 9.5, as section 14 of the stories protocol says until stories get their own limit) |
| `story_not_found` | 404 | No story of the caller has this id, also a story of another account |
| `account_deleted` | 410 | The hub deleted the caller's account |
| `hub_key_unusable` | 503 | The hub media key cannot sign now, a verifier cannot use the key that signed a retry's record, or the hub key configuration of this process is not the active one |
| `busy` | 503 | The directory reached its work limit, or a story's eligibility changed during all three read attempts. With `Retry-After: 1` |

## Publishing

1. The path, the body, the story id against the content id of the envelope, the envelope layout.
2. An image story is refused with `image_story_not_supported`, read from the payload before the signature is checked.
3. Under the story id's lock, the configuration row and the signing key's shared lock, one reading of the hub clock is now, the receipt time and the publication time P. For a retry, P is the time it was first published.
4. Steps 5 to 12 of section 9 with the request's account, through `Signed<Story>::verify_for_publication` of ws-protocol, then the publish rule through `Story::check_publishable`.
5. A deleted story id gets `story_deleted`. A published one gets 200 with its first record while it is live, and `expired` once it has ended.
6. The hub checks that its media key may sign at P, signs the record with the receipt and publication time P and no manifest, and stores the story and the record in the same transaction.

The hub clock never goes back, so P never decreases. A revocation of the signing key waits for its shared lock and then reads the same clock, so it is either recorded at or before P, and the story is refused, or at or after P.

## The end of a story

A story ends at E, P plus 86400 seconds. Every read compares E with a reading of the hub clock and serves a story only while the clock is before E, so the end does not depend on the worker. A retry from E on gets `expired`.

The task `remove_ended` of `ws-worker` removes the row of every story that has ended, deleted or not, every five minutes (`REMOVAL_INTERVAL`), in transactions of at most 100 rows. So a story's envelope and record stay on the hub about five minutes past E when the worker runs, and longer when it does not. In that time no route serves them but the owner's own export. After the task ran, the hub keeps nothing of the story.

A story id that ended or was deleted is never published again, also after its row is gone. A publication needs P less than 300 seconds after the story's created at (section 8.3), and created at lies at most 300 seconds after the P it was first published at, so from E on every publication of the same envelope is refused: with `expired`, or with `story_deleted` while the row of a deleted story is still there. Until the worker removes it, the row of a deleted story keeps its id, its account and P.

## The story row

`GET /stories/following` answers each account the caller follows of which `GET /stories/by-account/{account}` would serve at least one story at the same reading of the hub clock, with the id of the first story that read would serve, which is its newest live story. Accounts come newest story first, and in one second by story id, highest first (section 15 of the protocol). The caller's own stories are in it only if the caller follows itself, which the social module refuses (`cannot_follow_self`). The answer holds at most 500 accounts (`MAX_FOLLOWED_WITH_STORIES`) and no story: the app reads an account's stories by account when the person opens them, and verifies each.

Live is one rule in `src/store.rs`, shared by both reads: `unended` selects the stories that are not deleted and not ended at the reading, and `servable` keeps those whose signing key acts for the account, has no revocation recorded at or before P, and is named by no hub key certificate. An account deletion removes its keys, so its stories fail that check from the deletion's commit on. The row reads the follow set through `FollowGraph`, the hub clock and the key standings in one snapshot, then the newest unended story of each followed account; for an account whose newest story the key check withholds, it reads the account's 50 newest as the read by account does, and takes the first that passes. So the two reads agree at one reading of the clock.

Where they can still differ, the row shows an account whose viewer finds no story, or the read answers an error, and the row is a hint the viewer checks anyway:

- Time. The two are two requests: a story can end, be deleted or be withheld between them.
- The directory's answers. The read by account also checks each story against the directory's signed key standings, read after its snapshot, and retries up to three times; the row does not read them, since it serves no story to verify. A revocation that commits between the snapshot and those answers withholds a story from the read and not from a row read in the same moment.
- A media key outside its certificate window. The read answers 503 `hub_key_unusable`; the row still lists the account.

The hub writes nothing for this route. The request log records the method, the route template and a request id, as for every route, and never the caller, an account or a story; the rate limiter keeps the caller's account in its `feed` budget, in memory, as for the feed.

## Account deletion and export

A read whose snapshot begins after the account deletion commits serves none of the account's stories, and its keys are gone, so no publication of it is accepted. The handler `stories.erase_account` of `identity.account_deleted` removes every row of the account in batches of 100, each its own transaction, so it is idempotent.

The module adds the section `stories` to the account export (bundle format in `crates/modules/identity/README.md`): every row the module holds for the account, oldest first by P and by story id within one second:

| Kind | Data |
|---|---|
| `story` | `story_id`, `published_at` (P), `envelope` (as received), `record` (the publication record envelope) |
| `deleted_story` | `story_id`, `published_at` |

## Decisions

These are the choices of the first version. The project owner may change any of them.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Image stories | Refused with `image_story_not_supported`, from the unverified payload, before verification | Publishing them without the manifest and the media gate, which section 10 steps 2 and 4 require. Refusing after verification: a creator learns no more from the order, and the check needs no key |
| Receipt and publication time | One reading of the hub clock, under the signing key's lock | Two readings and a publication counter, as posts: stories have no feed walk to keep in order, and one reading gives the same revocation argument |
| Order | Newest first by P, then by story id, highest first | A sequence number as posts: the order within one second matters to no viewer of one account's stories |
| Size of the read | The 50 newest live stories, no pages | Pages with cursors: an account that publishes more than 50 stories a day is rare, and the cap bounds an answer the rate limit would let reach megabytes |
| What the hub keeps | The envelope, its signer, the record and P, until E plus at most five minutes | The publication request, which posts keep (posts section 12.2): section 10 of the stories protocol asks for a signed request, not for keeping it, and the plan asks to keep nothing of a story after its end |
| A deleted story's row | Kept until E, without envelope and record | Removing it at once: the id could be published again until E. Keeping it for good: the freshness rule refuses the id from E on |
| What the export holds | Every row the module still holds, live, ended before the worker's round, or deleted. This is the one route that serves a story after its end, to its owner alone, and section 10 of the stories protocol names it among its exceptions | Live stories only: the export has no hub clock, and the person should get every record the hub holds about them |
| Signer and verification | `Signed<Story>::verify_for_publication` in ws-protocol, which shares steps 5 to 12 with the viewer's `verify_bytes` | Signing a record first and verifying it as a viewer: the hub would sign records it then throws away |
| Events | None | A `stories.story_published` event: nothing subscribes, and a story's end needs no event |
| The story row's answer | Each followed account with a live story and the id of its newest one | The stories and their directory answers: the answer would grow with every followed account's stories and the hub would sign answers for stories nobody opens. Accounts alone: the app could not tell a new story from one the person opened |
| Size of the story row | One answer of at most 500 accounts, the newest first. Its work is one bounded index read of `stories_by_account` per followed account, and the social module caps follows at 5000 | Pages with a cursor: a second parameter and a second request for a row whose end nobody scrolls to, and each page would still read every followed account, since the order needs each one's newest story. With 3000 follows, the cap is reached only when one in six posted a story within 24 hours |
| One rule of live | The read by account and the row share the query of unended stories and the key check | A second query for the row with its own conditions: the two could drift, and the row would show accounts whose viewer finds nothing |
| An account whose newest story is withheld | Read again as the read by account reads it, its 50 newest, for those accounts only | Reading the 50 newest of every followed account: up to 250000 rows for a row of at most 500. Dropping such an account: the row would miss an account the read serves |
| Directory answers in the row | Not read: the row carries no story | The read by account's retry against the directory's signed standings: it would sign key standings for every followed account on every row, to settle a race the viewer settles anyway |
| Rate limit class of the row | `feed` | A class of its own: the app reads the row with the feed, and a second budget would add a setting without a reason to differ |
| The row's order name | `newest_first`, the rule of one account's stories applied to each account's newest | A new name: it would say the same thing |
| Directory answers | The same retry rule as posts and comments, with the code copied from them | Moving it to ws-core: the three copies differ in what they check, and a shared one would need a trait for what a page holds |

## Tests

- `bins/ws-api/tests/stories.rs`, with the real identity and directory modules on a hub clock the tests set: a story served with its record and verified by a viewer that holds only the hub root key, a retry, the order, an answer with no count; the last second before E and E itself, before and after the worker's round; a deletion, by another account and twice, a deleted id refused before and after E; a key revoked in the second of a publication; every refusal of section 10 for a text story at its edge.
- `bins/ws-api/tests/stories.rs`, the row: with the real social module, an account the reader follows and one it does not, its own story, the order of two accounts and in one second, an account's newest story id, a deleted story, a newest story withheld by a revocation in its second, the last second before E and E itself, an unfollow, each checked against the read by account at the same clock; the cap; an unsigned request, a query and a body. The rate limit tests check the route's class with every other route's.
- `bins/ws-api/tests/deletion.rs`: a story and a deleted story of a deleted account leave nothing in the database, and the export holds both kinds; a follower's row lists the account before its deletion and not after, and the deleted account's own request is refused.

## Not here yet

- Image stories: the manifest, the media gate and the 9:16 check (section 10 steps 2 and 4), and serving the manifest with the story.
- The client core's read of the story row, the row in the app and the seen state on the phone; likes of a story, the view count, the archive, highlights and collaboration records with the paid-partnership check (section 10 step 5).
- Stories of organisations and projects, and writing a story in the app. The client core signs and verifies text stories (`crates/ws-ffi`, `packages/crypto`), and the app shows an account's live stories (`apps/mobile/README.md`).
