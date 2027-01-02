# ws-posts

The posts module: publishing, reading and deleting posts with text, images, video and sound, a creator's posts and the following feed, in the Postgres schema `posts`. A post is the signed envelope of [the post protocol](../../../docs/protocol/posts.md). The hub publishes it by section 12.1, signs a publication record with its media key, and serves both exactly as stored. The module depends on no other module crate and reads no other module's tables. It reads key standing and the hub clock through the `KeyDirectory` of ws-core, which the identity module implements, the follow graph through the `FollowGraph`, which the social module implements, the manifests posts name, the display hints of their images and what the scan found of their videos and sound through the `ManifestRecords`, which the media module implements, and the signed directory answers it serves next to posts through the `HubDirectory`, which the directory module implements. It answers other modules through two interfaces of ws-core: `ManifestUsers`, whether a post names a manifest and which manifest a post names, for the media module, and `PublishedPosts`, whether a post id names a published post that is not deleted or withheld for a moderation decision and that everyone reads, and whose it is, for the likes of the social module, how often it was viewed, for the figures that a sender attaches to a request to work together and those of a part, and the withholding itself and its lifting, for the moderation module's decisions.

The crate docs (`cargo doc -p ws-posts --open`) hold the full rules. This file is the short version.

## Routes

Every answer carries `Cache-Control: no-store`, so a deleted post stops being served at once.

| Route | Signed | Does | Answers |
|---|---|---|---|
| `PUT /posts/{post_id}` | yes | Publishes a post of the caller, where they say | 201 published, 200 published before, 400, 401, 403, 404, 409, 410, 413, 422, 503 |
| `GET /posts/{post_id}` | no | The post and its record | 200, 400, 401, 404, 500, 503 |
| `DELETE /posts/{post_id}` | yes | Deletes a post of the caller | 204, 400, 401, 403, 404, 410, 413 |
| `PUT /posts/{post_id}/pages` | yes | Says where a post of the caller shows, or with `organisation` one in the voice of an organisation, for its owners and admins, and in a project for an editor it named there | 204, 400, 401, 404, 409, 410, 413 |
| `DELETE /posts/{post_id}/pages/{page}` | yes | Takes a post off an organisation or a project, for its owners and admins. With `organisation`, for whoever acts for an organisation that is owner or admin of the project | 204, 400, 401, 404, 410, 413 |
| `PUT /posts/{post_id}/topic` | yes | Says what a post of the caller is about, or with `organisation` one in the voice of an organisation, for its editors, admins and owners | 204, 400, 401, 404, 409, 410, 413 |
| `PUT /posts/{post_id}/area` | yes | Says which [place](#places) a post of the caller is about, or with `organisation` one in the voice of an organisation, for its editors, admins and owners | 204, 400, 401, 403, 404, 409, 410, 413 |
| `GET /posts/own` | yes | The caller's own posts, also those nobody else reads, or those that one device signed, newest first, in pages | 200, 400, 401, 404, 413, 500, 503 |
| `GET /posts/{post_id}/publisher` | yes | Which member published a post of an organisation | 200, 400, 401, 404, 413 |
| `GET /posts/by-account/{account}` | no | The posts on the page of a person, an organisation or a project, newest first, in pages | 200, 400, 401, 500, 503 |
| `GET /posts/by-project/{project}` | yes | The posts in a project for its members, also while it is not public, newest first, in pages | 200, 400, 401, 413, 500, 503 |
| `GET /posts/{post_id}/in-project` | yes | A post in a project for its members, also while it is not public | 200, 400, 401, 404, 413, 500, 503 |
| `GET /posts/highlights/{account}` | no | The highlights of a person, newest first, all in one answer | 200, 400, 401, 500, 503 |
| `GET /posts/explore` | no | A random sample of recent posts, in pages | 200, 400, 401, 500, 503 |
| `GET /posts/by-topic/{topic}` | no | The posts of one topic, newest first, in pages, see "Topics" | 200, 400, 401, 500, 503 |
| `GET /posts/areas` | no | The [places](#places) a post can be about, and which of them have posts, all in one answer | 200, 400 |
| `GET /posts/by-area/{area}` | no | The posts about one [place](#places) and those inside it, newest first, in pages | 200, 400, 401, 500, 503 |
| `GET /posts/search` | no | The posts with the words a person looks for, newest or oldest first, in pages, see "Search" | 200, 400, 401, 500, 503 |
| `GET /posts/feed` | yes | The caller's following feed, newest first, in pages | 200, 400, 401, 410, 413, 500, 503 |
| `GET /posts/withheld/{post_id}` | yes | A post of the caller that a moderator removed | 200, 400, 401, 404, 413, 500, 503 |
| `POST /posts/views` | yes | Counts a view of each post the caller's device showed | 204, 400, 401, 413 |
| `GET /posts/views` | yes | How often posts of the caller were viewed | 200, 400, 401, 404, 413 |
| `GET /posts/collections` | no | The [collections](#collections) in Explore | 200, 400, 401 |
| `GET /posts/collections/{id}` | no | A collection with its posts, all in one answer | 200, 400, 401, 404, 500, 503 |
| `GET /posts/collections/mine` | yes | The [collections](#collections) that show a post of the caller, or with `organisation` one in the voice of an organisation, for its editors, admins and owners | 200, 400, 401, 404, 413 |
| `PUT /posts/collections/mine` | yes | Keeps all posts of the caller out of collections, or with `organisation` those of an organisation, for its admins and owners, or lets curators choose them again | 204, 400, 401, 403, 404, 410, 413 |
| `GET /posts/{post_id}/collections` | yes | Whether the author keeps a post out of collections, with `organisation` for its editors, admins and owners | 200, 400, 401, 404, 413 |
| `PUT /posts/{post_id}/collections` | yes | Keeps a post of the caller out of collections, or with `organisation` one in the voice of an organisation, for its editors, admins and owners, or lets curators choose it again | 204, 400, 401, 403, 404, 410, 413 |
| `GET /posts/staff/collections` | staff | The [collections](#collections), also ended ones | 200, 401, 403 |
| `PUT /posts/staff/collections/{id}` | staff | Opens a collection or changes it | 200, 400, 401, 403, 404, 409, 413, 422 |
| `DELETE /posts/staff/collections/{id}` | staff | Ends a collection now | 204, 400, 401, 403, 404 |
| `GET /posts/staff/candidates/{post_id}` | staff | A post as everyone reads it, and why no collection takes it | 200, 400, 401, 403, 404, 500, 503 |

The unsigned reads take a reading pass, since [an account can keep its content for people who are signed in](../identity/README.md#who-may-read-what-an-account-publishes). Without one, a post, a creator's posts and their highlights answer 401 `sign_in_required`, whether the account has any or not, and explore, the collections, a topic, a place and the search leave the posts out.

Rate limit classes of `ws-api`: the publication, the deletion, the placing, the topic and the place of a post and what its author says of collections are `post_write` and the feed is `feed`, both limited per client and per account. The public reads but the search, including explore, are `post_read`, limited per client only, since a viewer does not sign them. The search is `post_search`, limited per client too. The author's own list, a project's list and a post in it for its members and the author's read of a withheld post are `account_read`, limited per client and per account, like every signed read of the caller's own records, among them that of its views. A report of views is `view`. What curators read and write is `staff`. See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers and the reasons.

Bodies. Envelopes are base64url without padding, post ids 66 lowercase hex digits, account ids 32 and key ids 64:

- `PUT /posts/{post_id}` takes `{"post": "<envelope>", "pages": {…}, "highlight": true|false, "comments": "followers"|"nobody", "topic": "<topic>", "partnership": "<32 hex digits>", "shared_draft": {"id": "<32 hex digits>", "version": <number>}}` and answers `{"post_id": "…", "publication": "<record>"}`. A 201 also has `Location: /posts/{post_id}`. `pages` is the body of `PUT /posts/{post_id}/pages`, or left out for a post on its author's timeline alone. `comments` says whose comments the post takes, and is left out for everyone's; the comments module stores it in the same transaction, so nobody finds the post without it. `highlight` is left out for an ordinary post, see "Highlights". `topic` says what the post is about, and is left out for none. `partnership` names the request of a partnership that the post counts for, see "Who paid for a post". `shared_draft` names the [draft of the organisation](../organisations/README.md#shared-drafts) that the post was made from, in the version the member read, and only with a post of that organisation. The draft ends in the transaction that publishes the post. A retry changes none of them.
- `GET /posts/{post_id}`: `{"post_id", "post", "publication", "manifest", "display_hints", "delisted", "directory"}`.
- A creator's posts: `{"posts": [{"post_id", "post", "publication", "manifest", "display_hints", "delisted"}], "next_cursor": "…"|null, "rule": "newest_first"}`.
- `manifest` is the envelope of the manifest the post names, exactly as the media module accepted it, or null. `display_hints` holds one entry for each original of that manifest, in the manifest's order: `{"original", "width", "height", "blurhash", "dominant_colour": "#rrggbb", "luminance"}`. `delisted` lists the content ids of that manifest's objects the hub delisted (section 16 of the storage protocol), which a viewer does not show and deletes from its cache. See "Posts with images".
- `GET /posts/withheld/{post_id}`: the answer of `GET /posts/{post_id}` plus `"case_id"`, 32 lowercase hex digits, the case whose decision withholds the post.
- `POST /posts/views` takes `{"ids": ["…"]}`, 1 to 50 post ids. `GET /posts/views?ids=…,…` takes as many, and `organisation`, and answers `{"counts": [{"id", "views"}]}` for those that are posts of the caller or of the organisation. See "Views".
- `organisation` and `project`, 32 lowercase hex digits each, stand beside a post that shows on such a page, in every answer. A post on none has neither member. `topic` stands there for a post that has one, `area` for one that is about a [place](#places), as `GET /posts/areas` lists it, and `"marked_as_ad": true` for one with [the hub's mark](#the-mark-of-an-advertisement). `paid_by`, 32 lowercase hex digits, stands beside a post that an organisation [paid for](#who-paid-for-a-post). `"highlight": true` stands beside a highlight, and no other post has it.
- `GET /posts/highlights/{account}`: the same shape as a creator's posts, with `next_cursor` always null.
- `PUT /posts/{post_id}/pages` takes `{"organisation": "<id>"|null, "project": "<id>"|null, "on_timeline": true|false}`: the whole answer to where the post shows, so what it leaves out ends.
- `members_only: true` beside a `project`, there and in the `pages` of a new post, says that the app told the author that only the members of the project read the post. The hub then refuses a project that is public, asked under the lock under which it publishes, unless the request shows the post nowhere new: a repeat succeeds, and one that adds the timeline or an organisation does not, nor one for a post whose author left before the project went public, which nobody else sees there yet. A post can wait on a device for longer than the seven days in which a project is announced. Without the field a public project takes the post, as before. Rejected: a question of the app before it sends, which leaves out what the app sends again by itself, and a refusal of `on_timeline: false` in a public project, which an author may want.
- `PUT /posts/{post_id}/topic` takes `{"topic": "<topic>"|null}`. `GET /posts/by-topic/{topic}`: the same shape as a creator's posts.
- `PUT /posts/{post_id}/area` takes `{"area": "<id>"|null}`. `GET /posts/areas`: `{"areas": [{"id", "within", "name": {"en", "de"}}], "with_posts": ["<id>"]}`, where `within` is the id of the place around it and absent for a country. `GET /posts/by-area/{area}`: the same shape as a creator's posts.
- `PUT /posts/collections/mine` and `PUT /posts/{post_id}/collections` take `{"kept_out": true|false}`, and `GET /posts/{post_id}/collections` answers it. `GET /posts/collections/mine`: `{"kept_out", "collections": [{"id", "title", "sentence", "ends_at", "post_id"}]}`.
- `GET /posts/own`: the same shape as a creator's posts. Each post also has `on_timeline`, names its pages whether everyone reads them or not, and says in `readers` who reads it now: `everyone` (or everyone who is signed in, as its author decided), `project` for the members of its project alone, or `author` for nobody else. No other answer says so. Rejected: letting the app work it out from the pages, whose standing it does not know. With the query `organisation`, the posts in the voice of an organisation, for its members. Those below admin do not find there what stands in a project that is not public, unless they are in it, nor what the organisation left behind in one that then went public. With the query `device`, a key id, only the caller's posts that this device key signed, the highlights among them, also after the key ended: whoever blocked a device looks through what it published. A key of another account gives an empty list. Rejected: an index by key, since a page reads at the worst all posts of the one account that asks, and that is rare.
- `GET /posts/search?q=<query>`, with `sort=newest` (the default) or `sort=oldest`: the same shape as a creator's posts, with `"rule": "newest_first"` or `"oldest_first"`.
- The explore sample: the same shape as a creator's posts, with `"rule": "explore_sample"`.
- The feed: the same, plus `"mark": "…"|null`, `"new_posts": 0..50|null` and `"caught_up": true|false|null`.
- Cursors and marks are 18 lowercase hex digits: a kind byte (01 a creator's cursor, 02 a feed cursor, 03 a mark, 04 an explore cursor, 05 a cursor of one's own list, 08 a cursor of a topic, 09 one of a place) and 8 payload bytes, big-endian. A cursor of a search has 34: 06 for the newest first or 07 for the oldest first, and 16 payload bytes. Clients pass them back unchanged.

Pages take `cursor` and `limit` (1 to 50, 20 by default). The feed also takes `since`, on any page.

## Refusals

Every refusal is a problem detail with a `code`. When one block is at fault, the problem also has `block`, the block's index from 0: for a refusal of the publish rule, and for a block that does not parse, such as a text block that declares a text length of zero. A parse error of the whole post has no `block`.

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The path, the query or the body does not parse, or the envelope or the post breaks the format, with `block` when one block does |
| `post_id_mismatch` | 400 | The path names another post id than the content id of the envelope |
| `over_limit`, `unknown_version`, `unknown_critical_extension`, `unsupported_algorithm`, `wrong_structure_type` | 400 | The envelope or the post, as section 18 says |
| `invalid_cursor` | 400 | A cursor or mark is malformed or of another kind |
| `invalid_limit` | 400 | `limit` is not a whole number from 1 to 50 |
| `wrong_signer` | 403 | The hub has no record of the post's key, the key is no device or voice key of the post's account, or its revocation is recorded at or before the receipt time. The same for the manifest's key, against the manifest's receipt time |
| `bad_signature` | 403 | The post's or the manifest's signature does not verify |
| `wrong_account` | 403 | The post names another account than the request, which is no organisation the caller may publish for, or the manifest another account than the post |
| `not_yet_valid` | 422 | The post's or the manifest's created at is more than 300 seconds after the hub clock |
| `manifest_mismatch` | 409 | The hub holds no manifest of the id the post names: it never accepted one, its account deleted it, or the hub did because nobody published with it for seven days |
| `expired` | 422 | The manifest's expiry, plus 300 seconds, has passed |
| `expiring_manifest` | 422 | The manifest is a story's, with an expiry |
| `unknown_source` | 422 | A block names no original of the manifest |
| `media_mismatch` | 422 | A block names an original of a media type that does not fit, such as an image block a video |
| `unsupported_block`, `invalid_characters`, `not_normalized`, `invalid_format`, `cluster_too_long` | 422 | A block breaks the publish rule, with `block`. `unsupported_block` also answers a block whose original has a media type this version does not know |
| `too_long` | 422 | The text blocks together have more than 5000 grapheme clusters, an alt text more than 1500 or the title of a recording more than 200, with `block` for the last two |
| `unused_media` | 422 | No block names an original of the manifest |
| `media_not_scanned` | 409 | The hub has not finished with a file, with `block`: it holds no pixel size for an image, whose manifest the media module accepted before it kept them, or no verdict or no derivation for a video or a recording. Registering the manifest again does what is missing or says why not. A delisted image, poster or cover gets this code too, and stays so |
| `media_refused` | 422 | The hub refused or delisted a video or a recording, with `block`. No post with it passes |
| `poster_missing` | 422 | A video block has no poster, with `block` |
| `duration_mismatch` | 422 | A video or a recording plays for another time than its block states, with `block` |
| `aspect_mismatch` | 422 | An image's pixel size does not match its block's aspect ratio (section 10.5), a video is shown at another size than its block states, or a poster does not have the shape of its video, with `block` |
| `unsupported_ratio` | 422 | A video is narrower than 9:16 or wider than 16:9, with `block` |
| `post_deleted` | 409 | The post id was deleted and is never published again |
| `too_many_highlights` | 409 | The caller has as many highlights as there can be (`MAX_HIGHLIGHTS`) |
| `page_not_found` | 404 | No organisation or project with this id takes from the caller what they ask: they are no member of one they attach a post to, or neither owner nor admin of one they take it off, or the project is archived. The same for every page while the hub has not opened attaching |
| `page_not_public` | 409 | The post names an organisation the caller may publish for, or the caller attaches it to one they are a member of, whose website is not verified, whose page a moderator removed, or none of whose owners has an open account. Or the post is a part with a price for another project than that of its collaboration, which not everybody reads |
| `project_public` | 409 | The request says `members_only`, the project is public or goes public with this paid part, and the request shows the post where it did not show before |
| `draft_not_approved` | 409 | The post is a draft of a [collaboration](../collaborations/README.md) that the other side did not approve, or a newer draft or newer terms took its place, or the money for its part is not there |
| `project_opens_later` | 409 | The post is a part with a price, and its project goes public with it only from the time in `until` on, because members have 7 days from the first price ([projects module](../projects/README.md#going-public)). It can be published elsewhere now. The same for its author who moves it there while the side that paid can object |
| `shared_draft_changed` | 409 | Somebody saved another version of the draft that `shared_draft` names |
| `shared_draft_gone` | 409 | The organisation has no such draft any more: somebody published or deleted it, or it ended |
| `partnership_not_running` | 409 | No paid month runs in the partnership that `partnership` names, or the post's author does not deliver in it. The same for an unknown one |
| `missing_partnership_label` | 422 | A post with `partnership` does not carry the paid-partnership label |
| `post_not_found` | 404 | No post the hub serves has this id, or, for a deletion, no post of the caller, or, for the author's read of a withheld post, no post of the caller that a moderation decision withholds |
| `topic_removed` | 409 | A moderator took this topic off the post, and the decision stands |
| `area_removed` | 409 | A moderator took this place off the post, and the decision stands |
| `collection_not_found` | 404 | The hub keeps no collection with this id |
| `collection_changed` | 409 | Somebody changed the collection since the version the curator names |
| `collection_ended` | 409 | The collection ended, and nobody changes it any more |
| `too_many_collections` | 409 | 6 collections run already |
| `post_unfit` | 422 | An advertisement, a highlight or a post that its author keeps out, with its place in the collection in `block` |
| `same_account` | 422 | The collection has another post of the same account before it, with `block` |
| `invalid_end` | 422 | The end is not later than now, or more than 30 days after the start |
| `invalid_words` | 422 | A title or a sentence is empty, too long or has a line break |
| `account_deleted` | 410 | The hub deleted the caller's account: a deletion of a post or the feed |
| `hub_key_unusable` | 503 | `hub_key_unusable` covers signing or directory configuration failures and media keys the hub cannot supply for verification |
| `busy` | 503 | `busy` covers the directory's work limit or three unsuccessful post eligibility checks and carries `Retry-After: 1` |

A read answers 500 when the directory finds that a signing key's recorded certificate, revocation or sign-out does not verify at the time the hub recorded it. The identity module checks new records, but can still accept activity from a legacy device whose recorded evidence fails this check, so a publish can succeed and a later read of that post fail. The hub keeps the recorded times as they are.

## Publishing

The checks run in the order of section 12.1. The first one that fails decides the answer:

1. The path, the query (none is taken) and the body.
2. The path's post id against the content id of the envelope's raw bytes.
3. The envelope layout.
4. For a post that names another account than the request, whether it is an organisation the caller may publish for, its rate limit and its page, see "The voice of an organisation".
5. Steps 4 to 11 of section 11, with the hub's receipt times of the post and of its manifest, its records of both signing keys and the hub clock. The manifest comes last, at step 11, after `not_yet_valid` of the post.
6. A deleted post id gets `post_deleted`. A published one gets 200 with the first record.
7. Steps 3 to 6 of section 12.1: the publish rule for each block in order, then `too_long`, then `unused_media`, then the files of each block in order, see "The order of the checks".

Then the hub records the receipt time and the publication time, two readings of the hub clock, signs the publication record with the hub media key, and stores the envelope, the record, the publication request and the event, in one transaction.

The checks of step 5 that need no time and the publish rule run before the hub locks the publication counter. Then the hub reads the receipt time, and waits for the counter. Under the counter it reads the publication time and repeats only the checks that need a time: the revocation against the receipt time, and `not_yet_valid` against the publication time, the hub's current time at that check. When the checks before the counter refuse a post, the hub runs all of step 5 with the clock instead, so a post with two faults gets the error the order above names first.

### The voice of an organisation

A post that names an organisation as its account is signed with its voice key, and a member's own device signs the request ([decision 0007](../../../docs/decisions/0007-organisation-voice.md#posts)). For the module it is then the organisation's post in every respect: its lists, media, likes, comments, cases and events name the organisation alone.

`ws_core::may_act` asks in the transaction that publishes whether the caller is at least an editor, and holds the role and the organisation's account until the commit. The page is asked in the same transaction and can stop being public just before the commit. What ended when the hub asks refuses the publication:

| What ended | Answer |
|---|---|
| The role, the membership or the organisation | `wrong_account`, as for a stranger |
| The page: the website is no longer verified, a moderator removed it, or none of the owners has an open account | `page_not_public`, for a new post |
| The voice key, revoked | `wrong_signer`. A replaced key works until it is revoked |
| The member's own account, suspended | 403 `account_suspended`, or 503 `busy` if it happens during the publication |

`published_by` keeps the member. `GET /posts/{post_id}/publisher` gives it to owners and admins, and `PublishedPosts::published_by` lets the moderation module show members the statements about what they published themselves. No event, log line or other answer names them. Their export lists these posts as `voice_post`, and their erasure clears the column and the stored request. With the query `organisation`, an editor or above deletes a post of the organisation, and its owners, its admins and the member who published it read it once it is withheld.

A publication spends the `post_write` budget of the member and of the organisation, so several members send no more than one. The cost: one editor can use up the organisation's budget alone, also with posts that the hub then refuses. A deletion spends the member's alone. Rejected: the organisation's as well, because a member who floods it would then keep the others from taking the posts down.

### Highlights

A highlight is what the app makes of a story that its author keeps on their profile: an ordinary post with a manifest of its own ([storage protocol, section 17.3](../../../docs/protocol/storage.md)), published with `highlight` and by a person. It shows in the row of `GET /posts/highlights/{account}` and nowhere else, so it is on no timeline and on no page, and `PUT /posts/{post_id}/pages` does not find it. It is liked, commented on, reported, removed and deleted like any post. Rejected: a story without an end, which every viewer refuses after a day.

| Reads a highlight | Leaves it out |
|---|---|
| `GET /posts/{post_id}` and the search, which say that it is one, so that whoever comes by a link understands why no list has it | The feed, a creator's posts, the author's own list, which `GET /posts/highlights/{account}` completes, and explore, both ways to draw it |
| The views, the author's read of a withheld post, the export, the cases of the moderation | The pages of organisations and projects, where none can stand |

- **At most 50 for each person** (`MAX_HIGHLIGHTS`), so that one answer holds them all. The publication counts them under the counter, and one that a moderator removed counts until its author deletes it. One whose author does not know of its case does not count, since a refusal at 49 would tell them, so a reversal can lead beyond 50 and the row shows them all. Rejected: pages of them, which would make a second list of posts out of a row.
- **Newest first.** Rejected: an order of the author's own, which needs a route and a column for a row that fits on a screen or two.
- **No link to the story.** Rejected: the id of the story in the row, which would keep a trace of what ended.

### The publication request

Section 12.2 asks the hub to record the publication request that asked for the post. The row keeps what the first accepted request carried, through `SignedRequest::signed_parts` of ws-core: the value of its `Whitespace-Signature` header, which holds the account, the key id, the time, the nonce and the signature of identity section 10.5, the method, the path and the raw query, and the body with its BLAKE3 hash. With the hub's audience, which never travels, that is enough to verify the signature again with `RequestSignature::verify`, at the request's own time (`claimed_time`). A retry changes nothing, so the first request stays. No answer shows any of it.

The module keeps the exact body bytes rather than rebuilding them from the envelope: two clients can write the same JSON with other spacing, and the signature covers the bytes. A deletion clears the body, which holds the post envelope, and keeps the header value, the method, the path, the query and the body hash, none of which holds content. The signature still verifies over the stored hash.

### Times and revocation

Both times come from the identity module's hub clock. The receipt time is read after the shared lock on the post's signing key and before the wait for the publication counter, with a reading that stores nothing and takes no lock (`KeyDirectory::peek_hub_clock`). So it is when the hub received the envelope, however long the publication then waits. The publication time is read under the counter and stored, with the receipt time as its floor (`KeyDirectory::hub_clock_at_least`), so it is never before the receipt time and the hub clock never goes back behind either.

The receipt reading must not lock the clock row. A reading that moves the clock forward locks that row until the commit, so a publication that waited for the counter while holding it would block the publication that holds the counter and wants the row for its own time: a deadlock. `src/store.rs` gives the one lock order of the publication, the retry, the deletion and the identity module's transactions, and why no two wait for each other in a cycle.

A revocation of the signing key locks the key's row first. So it either commits before the publication takes its shared lock, and the publication sees an R at or before the receipt time and refuses the post, or it waits until the publication commits and then reads the clock, so R is at or after the publication time. R is never before the receipt time of a post the hub accepted before the revocation. If R equals the receipt time, the post was published, and the hub stops serving it, as section 15 says.

A copy that reaches the publication transaction while the first holds the post id lock waits for that lock. If the retry passes verification against the original receipt time and the post is still published, the hub returns the original record with both timestamps intact. A revocation recorded at the original receipt time makes the retry fail with `wrong_signer`. A retry leaves the original record's timestamps unchanged. A refused envelope leaves nothing behind, not even a receipt time.

## Where a post shows

A post shows on its author's timeline, on the page of at most one organisation and in at most one project: three columns of its row ([decision 0007](../../../docs/decisions/0007-organisation-voice.md#3-attaching-a-members-post)). They are the hub's word. The author signs the post and not where it shows, so every list names the author, whose signature a reader verifies, and the page beside it. A post keeps its place in time whatever becomes of the columns.

One function, `store::places::shown`, decides for every read. It asks the `Pages` of ws-core, which the organisations and the projects module implement, in the snapshot of the read:

| The post | Who reads it |
|---|---|
| On a timeline, or on a page that everyone reads | Everyone. The answer names only such pages |
| In a project that is not public, wherever else it stands | The members of the project now, at `GET /posts/by-project/{project}` and `GET /posts/{post_id}/in-project`, and moderators with a case about it. Its author at `GET /posts/own`, also once they left |
| In a project that went public after its author left it | Its author alone, wherever else it stands, until they say again where it shows |
| In a public project whose page a moderator removed, and nowhere else | The members of the project now, and its author |
| On no page, or only on one of an organisation that is not public, that a moderator removed or whose website is no longer verified | Its author alone |
| In the voice of an organisation whose page not everyone reads | Its members alone, wherever it stands. In a project that is not public, those below admin only if they are in it |

A post starts where its publication says, or on its author's timeline and nowhere else. The hub takes the pages in the transaction that publishes, so a post for a private project is at no moment public. A retry of the publication changes no page. Rejected: only a second request after the publication, during which everyone reads the post. Then:

| Who | Can |
|---|---|
| The author | Say where it shows, at any time: `PUT /posts/{post_id}/pages`. To add a page they must be a member then, whatever their role: of an organisation whose page everyone reads, or of a project that is not archived. A page the post is on already stays, also after they left it or while it is not public, unless it ends meanwhile |
| An owner or admin of the page, also through an organisation | Take it off that page: `DELETE /posts/{post_id}/pages/{page}`. It stays where else it shows. Off a project that is not public it shows nowhere, until its author says so. The author [hears of it](#hearing-of-a-post-taken-off) |
| Any other member, an editor included | Neither |
| A moderator | Remove the post or the page, which leaves the columns as they are |

Both roles are asked again in the transaction that writes, under the lock of the page's row. The row keeps the author's latest request, which the export shows them.

### Hearing of a post taken off

Whoever takes a post off a page publishes `posts.taken_off_page` (`ws_core::TakenOffPage`) in the same transaction, and the notifications module tells the author. It names the page and not who did it. The author gets nothing for what they took off themselves, or an organisation for what somebody did for it, nor for a post they deleted that a case still keeps. The deletion of a page tells nobody. The stories module publishes the same for [a story in a project](../stories/README.md#a-story-in-a-project). Rejected: no notice for a withheld post, whose absence would tell of a removal that an authority keeps silent. Rejected: naming who did it, which sets members against each other over what the page decided. Rejected: a notice from the deletion of a page, one for each post in it.

### The voice of an organisation

A post in the voice of an organisation is attached to no organisation. It stands in a project that the organisation is a member of, and its owners and admins put it there and take it out, as they act for it in all of the project. So does an editor whom it named for this project; every other editor publishes on its page alone. The hub does not keep who placed it later, because they may delete their account while the post stays. Who published it is known to its owners and admins (`GET /posts/{post_id}/publisher`), also when the publication named the project. Rejected: every editor, who would learn that a private project exists.

The author finds their posts at `GET /posts/own` wherever they show, and every member those in the voice of their organisation, also while its page is down. A member below admin does not find there what stands in a private project they are not in, nor what the organisation left behind in one that then went public, and `GET /posts/withheld/{post_id}` tells them of no project. `GET /posts/{post_id}` does not know its reader and answers 404 for a post that shows nowhere, also to its author.

In a project that is not public:

- **Its members read, like, comment and report in their own name**, and so does whoever acts there for an organisation that is a member: its owners, its admins and whom it named (`Pages::read_by`), for the owner to confirm. An organisation likes and comments on nothing. Rejected: naming the organisation in each of these requests, which would then need rules for whose name stands there.
- **Who leaves reads nothing of it any more**, their own posts apart. The author of a post there does not see who likes it or wrote under it, neither in the lists nor in the notifications, nor who likes it in the export, and cannot close the comments. The post stays in the project until they take it out.
- **Going public takes the posts of its present members along.** The end of a membership marks the member's posts in its own transaction (`PublishedPosts::author_left`), and joining again while the project is private takes the mark off. So does the author's request that says where the post shows, but only once the project is public: before that they may not know that it will be. Rejected: asking for the memberships when a post is read, which cannot tell who left before that day from who left after it, unless the hub keeps who was in a project. Rejected: an event that a worker handles, because the project can go public before the worker does its round.
- **The list shows every post, also between two members who block each other**, for the owner to confirm: it is a page and not a feed, and the project's work must be complete for everyone in it. The feed and the explore sample never hold such a post.

`PublishedPosts::lock_post` and `post_accounts` ask the same function for the person who acts, so nobody likes, comments on or reports a post they cannot read, and what others wrote under it is not shown. They are back with the post. The test `only_its_members_find_a_post_in_a_private_project` asks every operation of the API that names a post, and fails for a new one it does not know.

What an author decides holds on a page as on their profile: their posts are not there while a moderator closed their account, and not for a reader without a pass if they show them to signed-in people only. An unsigned list does not know its reader, so it shows a post also to somebody its author blocked, as a profile does.

When an organisation closes, its page comes off the posts and they stay where else they show. When a public project ends, the same, except a post its author left behind, which then shows nowhere until they say so. The posts of a project that never was public show nowhere afterwards, neither on a timeline nor on the page of an organisation, until their author says so.

One act of somebody else still makes private posts public: when the owner announces a private project, everyone reads the posts of its present members 7 days later.

A limit: a node serves an original by its content id without asking the hub, so whoever read a post while they could, before it became private or before they left its project, can still fetch its media at the address they know.

Rejected: a filter in the SQL of each read, which one read would forget. Rejected: a route for each kind of page, with the same list three times.

## Posts with images, video and sound

A post with an image, a video or a recording names a manifest (section 10): the media module's record of the objects the creator uploaded. The media module accepted it only through its publish gate, which scanned every object with `ws-imaging`. A video or a recording passed the media module's scan by `ws-video`. This module reads the manifest and what the scans found through the `ManifestRecords` of ws-core and never opens a file itself.

### The order of the checks

Section 11 with the manifest, then section 12.1, with `ws-protocol` doing every check it defines:

1. `SignedPost::verify_detailed` with the envelope the media module holds, the receipt times of the post and of the manifest, and the standings of both signing keys: the post's checks, `not_yet_valid`, then the manifest at step 11 (`manifest_mismatch`, its signer, signature and account, `expired`, `expiring_manifest`, `unknown_source`, `media_mismatch`). A manifest the hub never accepted and one its account deleted both give `manifest_mismatch`: the hub holds no envelope to check, as for a viewer who has none.
2. Step 2 of section 12.1 holds by construction: the hub holds a manifest only after its gate.
3. `Post::check_publishable` with the manifest: each block with its text, title and alt text, the text together, then `unused_media`.
4. Step 6, for each block in order. An image: the pixel size of its original as the scan found it, after the EXIF orientation, against the block's ratio by `AspectRatio::matches` (section 10.5): `aspect_mismatch`. A video: `poster_missing`, then `media_refused` or `media_not_scanned`, `duration_mismatch`, `aspect_mismatch` for its size, `unsupported_ratio`, and `aspect_mismatch` for the shape of the poster. A recording: the same for its file and its duration alone. An image, a poster or a cover without a pixel size gives `media_not_scanned` in the place of its own check.

A story takes a video where `WS_API_VIDEO_STORIES` is on: otherwise ws-stories refuses the block with `unsupported_block`.

`media_not_supported` is gone, together with every place that read it.

### Locks

A publication of a post with a manifest takes the post id lock, the directory's configuration row, then the manifest's lock, shared, then the shared locks of the post's and the manifest's signing keys in ascending key id order, then the counter and the clock as before. One that comes from a shared draft locks the row of the draft after the places where the post shows and before the keys. The media module takes a manifest's lock first in every transaction, exclusively to register or delete it, so the order holds across both modules, see `src/store.rs`. The manifest id comes from the post's payload before its signature is checked (`SignedPost::unverified_manifest`): a forged id only makes the publication lock another manifest, and the checks then refuse it.

What converges, each tested in `src/tests/media.rs`:

- Two copies of one publication: the second waits for the post id lock and gets the first record.
- Two posts naming one manifest: both hold its lock shared, and neither waits for the other.
- A deletion of the manifest while a publication holds its lock: the deletion waits, then finds the post and is refused with `manifest_in_use`. A publication that waits for a deletion finds no envelope and gets `manifest_mismatch`.
- A revocation of the manifest's signing key: as for the post's key, with the manifest's receipt time. A revocation that waits for a publication reads R after it; if R equals the manifest's receipt time, the post was published and the hub withholds it from then on, otherwise it stays served. A publication that waits for a revocation at or before the manifest's receipt time is refused with `wrong_signer`.

A manifest that a post names is not deleted. The media module asks this module, through `ManifestUsers` of ws-core, whether a post the hub keeps names the manifest, under the manifest's exclusive lock, and refuses the deletion with 409 `manifest_in_use`. The account deletes the post first. A deleted post keeps no manifest id, and `media.manifest_released`, in the deletion's transaction, tells the media module to delete the manifest. For a withheld post, the module answers that moderators alone need the manifest (`ManifestUse`), and publishes the same event when a removal withholds the post and when a reversal serves it again.

### Pixel size and display hints

The media module owns them: its scan computes them with `ws-imaging`'s `derive`, on a blocking thread and within the scan's bounds, and keeps them per object with the verdict. They name no account. This module reads them, for the originals of one manifest, through `ManifestRecords::image_hints` in the publication transaction and in each read. Objects the media module scanned before it kept hints have none: their verdicts were removed, and registering the manifest again scans them. A post naming such a manifest gets `media_not_scanned` until then. See the media module's README for the cost of `derive`.

### What a read serves

Every route that serves posts serves each one in one shape, `PostView`: the post id, the post envelope and the publication record as stored, the manifest envelope as the media module holds it (or null), `display_hints`, one entry per original in the manifest's order, `delisted`, the manifest's objects the hub delisted, which the media module answers through `ManifestRecords::delisted` (section 7.2 of the storage binding: every answer that serves a manifest names them), and `image_versions`, the signed derivations of the post's images (below). The hints are the hub's own data: nobody signed them, and the publication record does not cover them. A viewer can check the width and height against the original once it fetched it, and uses the rest only to draw a placeholder. The directory answers of a page also hold the standing of each manifest's signing key, so a viewer can run section 11 with the manifest.

What this adds to an answer: a manifest with one image is about 3.4 KB, 4.6 KB in base64, and each further image about 60 bytes more. Each original's hints are about 200 bytes of JSON with the blurhash `ws-imaging` makes (4 by 3 components). So a post with one image adds about 5 KB, and a page of 20 such posts about 100 KB, about half as much again as the posts and records themselves (about 185 KB for 20 short text posts). A manifest signed by another device key than the post adds that key's standing once per page. No answer holds a count.

`GET /posts/{post_id}`, and the author's read of a withheld post, also answer `derivations`: what plays each video and each recording of the post, in the shape and with the meaning of the media module's `GET /media/manifests/{manifest_id}`, from `ManifestRecords::derivations`. It is read only once the reader may read the post. No list carries it, since a signed derivation of a long video lists about a hundred objects for ten minutes of video and a reader plays few of the posts on a page. Rejected: a route of its own, which would need the same decision about who may read a second time.

`image_versions` holds a derivation of each photo, poster and cover that the hub made smaller versions of, from `ManifestRecords::image_versions`. Each is about 4.8 KB in base64, so a page with 30 photos grows by about 145 KB, and a detailed photo then loads with several hundred KB less. The certificates of the page cover the keys that signed them, which after a rotation are not those of the records. The hub leaves out a derivation whose key no viewer accepts any more, or with a version that is lost or delisted, and the viewer shows the original. Rejected:

- The versions among `derivations`, on the read of one post alone: a feed would read each post again before it draws it.
- A 503 for a derivation under a key that ended, as for a publication record: the original stands in for a version, and nothing stands in for a record.
- The sizes and content ids alone, without the signature: a tenth of the bytes, but nobody could check them.

A post whose manifest the hub no longer holds, or whose manifest's signing key may not serve it, is withheld like a post whose own key may not.

## Order

The creator's posts and the following feed use one rule, `newest_first`: newest first by publication time, and among posts of the same second the one the hub published later first. The explore sample uses `explore_sample`, described below, and a collection `chosen_by_staff`, the order that curators stored. The sequence order comes from one number. Every published post gets a hub-wide publication sequence number from a single counter row. A publication locks that row, then reads the publication time from the hub clock, and holds the row until it commits. So publications commit in the order of their numbers, no lower number becomes visible after a higher one, and the publication time never decreases as the number grows. Sorting by the number, highest first, is the rule. The order is total, and the creator controls neither the number nor the time. `src/store.rs` gives the lock order (post id, manifest, signing keys, counter, hub clock) and why it cannot deadlock with the identity module, which takes a key and then the clock and never the counter. The receipt reading comes before the counter and takes no lock, so it has no place in the order.

The cost: publications commit one after another through a section that reads the clock, runs the two checks that need it, signs the record with ML-DSA-65, writes the rows and commits. The signature check of the post and the publish rule come before it.

The rule is a function in `src/ordering.rs` over an `OrderingInput`, which holds only public post attributes (post id, account, pages, topic, publication time, sequence number), the reader's follow graph and a random seed. It has no member for likes, comments, views or dwell time, and a compile-fail test checks that such a member cannot be added unnoticed. Every page names the rule in `rule`, and the API description of the `posts` tag says "How this is sorted".

A cursor is the sequence number of the last post a page served, and the next page holds the posts below it. A post published during a walk lands above the walk's place, so a walk never skips or repeats a post, whatever second the posts share.

A page holds only posts the hub serves, and so do its end, its cursor and what it says about new posts. It reads on past withheld rows, in batches that double from `limit + 1` up to 1024 rows, until it holds `limit + 1` servable posts or the rows end. Each batch is one query, with one bounded index read per followed account, and one key directory lookup. A page whose rows are all servable takes one batch. A withheld row among them can make the page take another, larger batch, which reads every followed account again: with `limit=20`, 21 servable rows take one batch of 21, and the same rows behind one withheld row take a batch of 21 and one of 42. Nothing but the rows bounds the number of batches. A run of withheld posts makes a page read batch after batch until it is past the run, so the work of that page grows with the length of the run, which is part of the history.

Only a holder of an account's keys can make a run of withheld posts, and only of that account's posts. A post is withheld only when its key's revocation is recorded in the second of its receipt time (R is never before the receipt time, see "Times and revocation"). A revocation is signed by the account's root key, or by the device key itself as a sign-out. So the holder must publish posts and revoke the key that signed them within one second, once per key. The cost falls on the pages of that account's list and of its followers' feeds. An answer with a withheld post is the answer with that post deleted: the same posts, end, cursors, `new_posts` and `caught_up`. It is not the answer the hub would give had the post never been published. The publication took a sequence number, and the `mark` of a first feed page is the exact latest sequence number of the whole hub, also when that publication is withheld, deleted, or of an account outside the caller's follow set. So an empty feed answers mark 1 when the hub's only publication is withheld or deleted, and mark 0 when there was none. The mark does not tell those three cases apart.

The feed holds what shows on the pages the caller follows, and nothing else: a person's timeline, what an organisation publishes and what its members attached to it, and what is in a project. A post that several of them show comes once, at its one place in time, and names its pages as every list does. The hub stores nothing about what anyone has seen.

Left out, also on a page the caller follows: the caller's own posts, and those of an account they block or that blocks them. A page that is down brings nothing until it is back. A post on it that shows elsewhere comes only to those who also follow another place where it shows.

## New posts in the feed

- A page read without `cursor` starts a walk. Its `mark` is the highest sequence number of the snapshot that served it. The walk shows no post published after that page was read, because such a post lands above the walk's place.
- The app passes the mark it kept as `since`, on the first page of a walk and on every page after it. A post is new if its number is above the mark. `since` changes no post of a page, only what the answer says about the posts: `new_posts`, how many posts at the start of the page are new, and `caught_up`, true when no new post follows the page. Both are null without `since`.
- The order is the order of the numbers, so the new posts of a walk are a prefix of it. The app draws "you have seen everything new" after post `new_posts` of the first page with `caught_up: true`, and keeps scrolling into older posts with the same cursor. If that page holds only new posts, the marker comes after its last post.
- The app keeps the `mark` of the walk's first page for the next walk.
- A mark from the future makes nothing new, and a mark of 0 everything. Neither costs more than any other page, and since a mark changes no post, a forged one reveals or hides nothing.
- A deleted post is in no walk.

Follows that change during a walk: each page shows the posts of the accounts followed when it is read, at their places. A newly followed account's posts below the walk's place show on it. Its posts above the place are not on this walk, and they are not new on the next walk if that walk's mark was taken after they were published. A client that follows an account and wants its posts starts a new walk. An unfollowed account's posts leave every page read after the unfollow. So "every new post is shown as new" holds while the follow set stays the same. The same holds for a post attached to a followed page after the mark: it comes at its own place and is not new.

What the numbers show: a cursor or a mark is a sequence number, so two of them show how many posts the whole hub published in between. That holds for the unsigned creator's list too, whose cursors show the numbers of an account's posts. It shows nothing per account that the list does not show anyway: the posts, and their order. Hiding the numbers would need a keyed encoding, which is new cryptography, so they stay plain.

## The work of a page

A page reads each followed account and page through an index, in a lateral join over them, merges their numbers and drops the repeats, and then fetches the posts of one batch. Each batch of a page makes one bounded index read per followed person and project and two per organisation, one for its own posts and one for the attached ones: at most the batch's rows below the cursor, through `posts_by_timeline_seq`, `posts_by_organisation_seq` and `posts_by_project_seq`. A page with no withheld rows in its way takes one batch of `limit + 1`. The cost of a batch depends on the number of followed accounts and the batch size. It does not depend on how far down the cursor is, how long the histories are, or `since`, which never reaches the query. The number of batches depends on the withheld rows a page passes, see "Order".

Two things keep each account's read to that one plan. The transaction of a page turns bitmap scans off, which would read an account's whole history below the cursor and sort it. And the uniqueness of sequence numbers uses a hash index, which cannot serve a range, so no plan can read a range of numbers across all accounts.

The social module lets an account follow up to 5000 accounts. On a test table with 5000 followed accounts of 100 posts each (500000 rows), a first page of 20, which is also a refresh with `since=1`, read 105000 numbers (21 per account) and 15000 buffers in about 90 ms, on a development machine busy with other work, and a continuation with 50 posts left per account as many. Fetching each row, as before, read 120600 buffers in about 200 ms. The reads of followed organisations and projects did that longer: with 2000 followed people, 1500 organisations and 1500 projects, of 60000 posts that each stand in one of both, a first page read 120357 buffers, and 15515 since their indexes answer alone.

Cursors and marks are always accepted again: each one the server returns is the number of a post it served or the value of the counter, all within the accepted range, and none is computed.

`posts_by_timeline_seq` holds an author's timeline alone, so what they keep off it costs their followers nothing. Its key is an expression, because Postgres would otherwise take `posts_by_account_seq`, which leads past every such post: it knows how many posts of the hub are off a timeline, not how many of one author. The index also holds the two columns of that expression, so that a feed reads the numbers from it alone. So do `posts_by_organisation_seq` and `posts_by_project_seq` with the two columns that the read checks, `deleted` and `withheld_by`. That works for the pages of the table that a vacuum has seen, so the table asks for one after every hundredth new row.

The list of a page is the same query for one id of each kind. The reads of the other kinds find nothing. A run of posts that the reader may not read costs further batches, as withheld rows do.

## Views

An author reads one number for each post: how often it was viewed. For a post of an organisation its editors, admins and owners read it. Nobody reads who viewed a post, and the hub does not keep it.

An app reports the posts it showed, and the hub adds one to the number of each in `posts.views`, up to half a minute later (see "When a view is written"). The app decides when it showed a post; `apps/mobile/README.md` says when it does. The hub leaves out of a report:

- a post that not everyone can read: deleted, withheld by a moderator, or on no public page,
- a post of the caller, or one they published for an organisation,
- a post of an account that a moderator closed,
- a post of an account with a block between the two, in either direction,
- a post the same device key reported less than ten minutes ago (`VIEW_MEMORY`).

It answers 204 whatever it counted, so a report tells nothing about a post.

**What the hub knows while it handles a report.** The request is signed, so it knows the account, the device, the address, and which posts of the list the device showed, together and within the time the app collects them. The list is in the body and not in the path, so that no proxy in front of the hub logs it. What stays:

| Where | What | Until |
|---|---|---|
| `posts.views` | The post id and the number | The author deletes the post, or their account |
| Memory of one process (`RecentViews` of ws-core) | A hash of the device key and the post id, under a key drawn at the start of the process | Ten minutes, or less once 500,000 are held. Later than that on a hub that gets no report, which is what forgets them |
| Memory of one process (`WaitingViews` of ws-core) | A post id and how many views wait to be written | Half a minute (`VIEW_WRITE_INTERVAL`), or the stop of the hub |
| Memory of one process, the rate limiter | The account, with the budget of the class `view` | As for every signed route |
| `identity` | The replay record of the signed request: the device key, a random number and the time | As for every signed request. It names no route |
| Row versions and the write-ahead log of the database, with the backups of the log | In which transaction a number changed, by how much, and between which signed requests | A row version until Postgres cleans it up, a log as long as the operator keeps it |

Somebody who reads the memory of the running hub holds the key of the hashes too, and could test whether a device they know viewed a post they know in the last ten minutes. Nothing of it is written to disk.

**When a view is written.** A report writes nothing itself. Its signature leaves the replay record in a transaction of its own, and Postgres notes with every row version and in its log which transaction wrote it. If a report changed the numbers in the next transaction, somebody with the database or the log could read which device viewed which post. So the hub collects the views in memory and writes those of all readers in one transaction, every half minute and when it stops, in the order of the post ids.

What that does not hide: the log and the row versions still show which numbers grew within one half minute, and which devices sent signed requests in it. On a busy hub those are many. On a quiet one they can be few, and where one device alone sent requests in that time, they name it. Only somebody with the database, its log or their backups can look there.

**Why the count has a table of its own.** Counting updates one narrow row that no other transaction locks but the deletion of the post. A publication, a like and a list never wait for it, and the author reads the last committed number without waiting. A report waits for none of it, since it only reads. The row is there from the publication, so a view that arrives after a deletion changes nothing.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Whose table | One in `posts` and one in `stories`, with the same routes | One module for both: the number would need an event for the end of a story, and could outlive what it counts |
| One's own view | Does not count, nor that of the member who published for an organisation. Another member's view counts | Leaving out every member: the hub would have to look up the roles of every reader |
| The same device again | Counts again after ten minutes | Never again: the hub would have to remember who viewed what. Every time: one device could raise the number at will |
| A second device of the account | Counts for itself | One memory per account: the plan sets the limit per device |
| A restart, or a second process of the hub | A device may count once more | The memory in the database, or shared: it is what must not be written down |
| When the hub writes the views | Those of all readers together, every half minute | With each report: the next transaction after a device's replay record would name what it viewed. Less often: the author waits longer, and a crash loses more |
| A crash, or a write that fails | The views of the last half minute are lost | Writing them again: the hub cannot tell whether a commit without an answer happened, and would count some twice |
| A report that fails | Its views are lost | Sending it again: the hub remembers the views before it counts them, and a number that is a little low harms nobody |
| Who reads the number of a post of an organisation | Editors, admins and owners, as for its stories (question 9 of `docs/decisions/0007-organisation-voice.md`). **For the owner:** every member reads how many like it | Every member: the plan's first text. The number is for those who publish |

## Key standing

Every answer that serves posts carries a `directory` member with the signed answers of the key directory a viewer needs for section 11: a key standing for each device key that signed a post of the answer, signed by the hub directory key, and the hub key certificates of each hub media key that signed a record of the answer and of the directory key. The module gets them through the `HubDirectory` of ws-core, which the directory module implements. Each read attempt asks the directory for one batch covering the page and its lookahead, and sends the standing and certificate material for the posts on the returned page. A page of 50 posts by 3 device keys asks for at most 4 standings, one more for the lookahead post's key. A viewer can verify the post from this response after it authenticates and pins the account's root key, with `DirectoryState::verify_published_post`. A viewer starting with the hub root public key first verifies the directory key certificate, then verifies and pins the account root key statement, then verifies the post's key standing. Nothing of it depends on TLS: every part is signed.

The directory answers are read after the posts, in the directory module's own transaction, because it may sign and store new answers. The directory reads standings after the post snapshot. If a standing is missing, names a different account, or records R at or before a post's receipt time, or if a retained hub certificate names the device key, the posts module retries the read. The check includes the post that determines whether another page exists. A read makes at most three attempts to assemble a page whose posts and lookahead agree with the directory's standings. The lookahead needs a device standing for eligibility and contributes no media certificate to the response. After three attempts the route answers 503 `busy` with `Retry-After: 1`. So the hub never serves a post with a standing that withholds it.

A post whose signing key was revoked at or before its receipt time reads as `post_not_found` and is left out of every list. A post read returns 503 `hub_key_unusable` if a publication record's media key is missing, revoked or outside its certificate window. The hub stops serving with that key at the latest certificate's `valid_until`. Verifiers allow a further 300 seconds of clock skew. A post whose device key a retained hub key certificate also names, for any role, reads as `post_not_found` and is left out of every list, because a verifier leaves such a device key out of a post's directory answers (section 10.3 of the directory protocol, step 5). A publication of a post signed by such a key is refused with 403 `wrong_signer`, as for a key the hub has no record of.

## Hub media key

`ws-api` reads the seed of the hub media key from `WS_HUB_MEDIA_KEY_SEED`, 64 lowercase hex digits, and refuses to start without it, or without a certificate for it from the hub root key that lets it sign now (see the directory module's README). The seed is a secret: keep it in a secret store, never in a file in the repository. To rotate the key, start the hub with a new seed and a certificate for it. The module keeps the current key and every earlier key that signed a stored record in its table `media_keys`, for later signing and serving decisions. No route reads it yet.

`ws-api` gives the key its signing window from its certificates: from 300 seconds before the earliest issued at up to the latest valid until, or the since of a retirement if that comes first. A new publication outside the media key's signing window returns 503 `hub_key_unusable` and commits the hub clock reading. Nothing of the post is stored, so the hub never signs a record no verifier accepts, and a system clock that steps back never makes the key usable again. A retry returns the existing publication record while its media signer remains usable for verification. If the record's signer is revoked or no longer usable, the retry returns 503 `hub_key_unusable` until a verifiable record is available. The window is fixed when the hub starts: a renewed certificate takes effect after a restart. Every publication also takes the directory module's configuration row shared. A configuration mismatch returns 503 `hub_key_unusable` before the publication transaction changes any post or publication record. Signed-request acceptance has already recorded the request's nonce, so a retry needs a fresh signed request. See the directory module's README.

## Explore

A random sample of recent posts, the same for every caller at one time. The first request of an hour draws it: from the posts of the last 24 hours, not deleted and not withheld, the three newest of each account, in the order of BLAKE3(seed, post id) and dealt out in rounds, see below, and of those the first 500 that everyone reads and whose account the hub did not delete. The seed is 32 random bytes, dropped after the draw, so nobody can know an order before it is drawn or choose a post's place in it. Nothing about the caller and no count decides anything: the request is not signed, and the hub stores nothing about who looked.

It draws equally from every topic. A round has 13 places, one for each topic of the list and one more. A topic with at least ten posts among the candidates takes its place in every round, until it has no more. All other places go to all other posts: those without a topic, and those of a topic with fewer than ten. So two posts about a rare topic have no better chance than any other post, and do not stand first all day. The price: once many topics are large, a post without a topic shows less often than one with, down to one place in 13 for all of them together. The app says so where it explains the order and where an author chooses. The hub asks who reads a post after it has ordered them, so a post that not everyone reads can count among the ten and is then left out.

If the 24 hours give fewer than 100 posts, the sample is small. It then holds the newest 100 posts of any age that are among the three newest of their account, or all there are, in the same random order. A small sample is drawn again within the hour by the first request that finds it from an earlier minute and the publication counter moved since. So a hub that has posts always shows some, a new post appears after a minute at most, and asking more often draws nothing. Each draw takes a new seed. Somebody could publish until a draw places them well, but cannot know a place beforehand, and the next draw ends it. Once the 24 hours give 100 posts, a sample holds until the hour ends.

The draw is stored, and a page reads the stored order with the checks of every public read, so a post that is deleted, withheld or signed by a revoked key leaves the sample at once. Nothing takes its place until the next draw. The draw itself leaves out deleted and withheld posts and those that not everyone reads, but not those of a revoked key. One that not everyone reads, or of a revoked key, still uses one of its account's three places. A cursor goes on in the draw it came from until the hour ends, so a walk within one hour shows each post once, also past a new draw. The hub keeps the draws of this hour and the last.

A draw reads all posts of the day: 0.65 seconds and 60 MB with 500,000 posts, once an hour, while the other requests for Explore wait. A hub with many more draws in the worker, which is a later change. A small draw also walks back through `posts_by_published_at` until it has its 100 posts: 3 ms among 500,000 posts of 100,000 accounts. Where 100 cannot be had it reads every post: 0.36 seconds for 330,000 posts of 33 accounts, once a minute at most.

The constants of `src/ordering.rs`:

| Name | Value | Why |
|---|---|---|
| `EXPLORE_WINDOW_SECS` | 86400 | 24 hours: recent enough for fresh content, wide enough for variety |
| `EXPLORE_PERIOD_SECS` | 3600 | 1 hour: long enough that a walk finishes, short enough that the sample stays fresh |
| `EXPLORE_ENOUGH` | 100 | Five full pages: fewer posts in the window make a small sample |
| `EXPLORE_REDRAW_SECS` | 60 | A new post appears soon, and strangers who ask on purpose cause one draw a minute at most |
| `EXPLORE_MAX_SAMPLE` | 500 | About 25 full pages of 20, more than a person scrolls in an hour |
| `EXPLORE_POSTS_PER_ACCOUNT` | 3 | Prevents one prolific account from crowding the sample |
| `EXPLORE_TOPIC_ENOUGH` | 10 | Each of ten posts stands on the first page of 20 in 15 of 100 draws, less often than one of 100 without any topics. At least four accounts |

## Topics

A post has at most one topic of a fixed list, `Topic` in `ws-core`, or none. Its author says it with the publication or later, and an editor, an admin or an owner of an organisation for a post in its voice. The post keeps its record and its place in every list. The words that the list does not have are refused. A stored word that left the list reads as no topic, and so does one that an app does not know.

No signature of the post covers the topic, so a reader takes the hub's word for it. The hub could name another one, or none. It keeps the first choice with the publication request, and no request for a later one.

A moderator's decision can take a topic off a post that it does not fit, with `PublishedPosts::take_topic` on the transaction of the decision. The post stays as it is. `topics_removed` keeps the word, so that nobody gives the post the same topic again while the decision stands, and `PublishedPosts::give_topic` ends that on a reversal. A post that was deleted and is signed anew starts without the refusal. The current sample of explore keeps the post in its place until the next one is drawn, an hour or less.

`GET /posts/by-topic/{topic}` lists the posts of a topic, `newest_first`, for the same readers as explore: a post in a private project is in no topic's list until the project is public. No answer says how many posts a topic has.

## Places

A post is about at most one place, a country, a region or a town of the list `Area` in [`ws-core`](../../ws-core/README.md#places), or about none. "This post is about Leipzig" does not say that anybody is there. In the code a place is an `area`, since `places` are the pages where a post shows.

- Whoever may change the topic of a post may change its place, with a request of its own. The publication names none: the hub keeps the first publication request until the post is deleted, so a place in it could not be taken back. Rejected: a field of the signed post, for the same reason.
- The hub keeps the current place alone, no earlier one but those that a moderator took off, and no request for it. Backups hold an earlier one until they expire. A deletion clears it. An id that left the list reads as no place.
- `GET /posts/by-area/{area}` lists the posts about the place and about every place inside it, `newest_first`, for the same readers as explore: a post in a private project is in no place's list until the project is public. It reads one index range for each of these places. `src/tests/plan.rs` holds the largest country to that. Rejected: the country and the region of a town in columns of their own, a second copy that drifts when the list moves a town.
- `GET /posts/areas` says of each place whether it has posts, so that an app shows those first: at least 10 from at least 4 accounts, posts about the places inside counted, among the newest 1024. Only what everybody reads without an account counts. The worker's task `find_areas` looks once an hour, so a removal shows there within an hour. Rejected: the number of posts, which would rank places by size. Rejected: a lower limit, which would say something about one person. Rejected: looking when somebody asks, who would wait for some 1,100 reads.
- `GET /posts/areas` gives the whole list, and nobody can search it at the hub, which would tell it what somebody types.
- A moderator's decision can take the place off, with `PublishedPosts::take_area`, as it takes a [topic](#topics) off: `areas_removed` keeps the id until a reversal or the deletion of the post, so that nobody gives the post the same place again.
- No list has the posts of one account by place, and no answer says how many posts a place has.

## Collections

Staff with the permission `curate` choose posts for collections in Explore: 3 to 20 posts in their order, at most one of each account, with a title and a sentence in German and English, from the moment it opens until an end at most 30 days later. At most 6 run at once. [Decision 0012](../../../docs/decisions/0012-explore-collections-and-places.md) says why they are as they are.

- A collection takes what everyone reads who is signed in, and no advertisement, labelled or marked, and no highlight. The candidate read of a curator is the public read: it refuses what that refuses, posts in private projects included, and names a reason only for a post that everyone reads. Rejected: a read of its own for staff, which would open to them what its author keeps for a project.
- `PUT` takes the whole collection and the version the curator read, 0 for a new one, and refuses if somebody changed it since. The same body again changes nothing, so an answer that got lost harms nobody. Rejected: a request for each change, of which two curators could make a mix that nobody chose.
- A post that is in it already is not asked again: a change of the title does not fail because a post was marked meanwhile. Readers do not find it there.
- The staff log has an entry for each thing that changed, with the post in it: `collection_open`, `collection_edit`, `collection_order`, `collection_close`, `collection_add` and `collection_take`.
- A collection shows its reader the posts that they could open by id, without those that are an advertisement by now, and is not there for whom it has fewer than 3, neither in the list nor by its id. So a removal, a closed account and a private project count at once and end with their reason, and nobody changes the collection. Rejected: taking such a post out for good, which a curator would have to undo after each reversal.
- One that ended answers 404 to readers from that second on. The hub keeps it for 184 days, for a complaint about it, and curators read it meanwhile. Then the worker's task `drop_collections` deletes it.
- The author of a post is told as it goes in, by the event `posts.post_collected`, and can leave: with one post, or with all of theirs, later ones too. The post leaves every collection at once, also one that ended, and no curator can choose it until the author allows it again, which puts it back nowhere. The candidate read tells the curator that the author keeps it out. Nobody is told when a curator takes a post out or a collection ends. Rejected: asking the author first, so that a post waits for days and a no must be explained.
- Of a curator who chooses a post and an author who leaves at the same moment the author counts: the collection refuses the post, or takes it and loses it again. A repeat of the curator then refuses it too, since a post that left counts as a new one.
- `GET /posts/collections/mine` says what readers find: a collection that shows them no post of the account is not in it. So an editor learns nothing there of a post in a private project that they are not in.
- A deletion takes the post out of every collection. Of a curator and an author at the same moment the author counts: the collection waits for the deletion and refuses the post, or the deletion waits and takes it out.

## The mark of an advertisement

The label for a paid partnership is the author's, inside the signed post. When a moderator finds that a post is an advertisement without it, `PublishedPosts::mark_as_ad` sets `marked_as_ad` on the transaction of the decision, and every read says so as the hub's word. A post with the label, a withheld and a deleted one get no mark. A reversal takes it off, a deletion clears it, and the orders ignore it. What the author publishes again with the label is another post and starts without it.

## Who paid for a post

A post can be a part of a collaboration with a price. The transaction that publishes it asks the collaborations module whether the money is there (`CollaborationDrafts::draft_goes_live`), and the same answer names the organisation that paid. This module keeps it in `posts.paid` and serves it as `paid_by`, beside the author's label, which such a post always has. A read of any number of posts asks once who paid and once which of those pages are public.

A post can also count for a month of a [partnership](../collaborations/README.md#partnerships), if its author names that in `partnership`. Nobody approves it before. The transaction asks `CollaborationDrafts::counts_for_partnership`, which notes the post for the month and answers who pays. Such a post needs the label, and it begins on its author's timeline alone, so that everyone who reads the author can read it. Its author can show it on other pages later. Rejected: a part of a project or a highlight from the start, which a visitor of the profile would not see among the posts.

While the page of the organisation is not public, no read names it, also not the author's own list. Staff read the name in a case all the same, since they judge the label, and so does the author in the export of the account. A block changes nothing: the name stands for whoever blocks the organisation or is blocked by it, as `organisation` does beside a post in its voice.

## Search

A search finds the posts whose text blocks have every word a person typed, in any order and in any of the blocks. It does not look into the text beside an image or the title of a recording, nor for the name of the author, whom the search for people finds.

What finds what:

- A word finds every word it starts: `Haus` finds `Haustür`. A word of one character finds only itself.
- A word finds its other forms in German and in English: `Haus` finds `Häuser`, `photo` finds `photos`. Every post is read in both languages, whatever language it names, because many name none and many mix them.
- A German compound is found by its beginning and not by its later parts: `Tür` does not find `Haustür`.
- Marks of ASCII separate words, in the post as in the query.

No text is refused. The first 8 different words of the first 100 characters count, and a text without a word finds nothing.

The person chooses the order, the newest first or the oldest first, and the answer names it in `rule`. Nothing else decides it: the index does not hold how often or where in a post a word stands, so nothing could be ranked by that. No answer says how many match.

A search finds what the same reader can open. It asks `places::shown` and leaves out what every other public read leaves out: closed and deleted accounts, posts in a project that is not public, posts of a revoked key and, without a reading pass, those of an account that keeps them for people who are signed in. A page reads on past what it leaves out, and ends the search when 1000 matches did not fill it, as the [search for people](../profiles/README.md#search) does.

The hub stores nothing about a search. The request is not signed, and no log line, metric or staff log holds its words.

The words are a column of the post, `words`. The publication writes it in its transaction. A deletion clears it, and a removal takes the post out of the index, each in the transaction that does it. The column is empty for the posts from before the search: the worker reads their words from the envelopes at its start and then looks every 5 minutes. Until it has read a post, a search does not find it. If a deletion comes first, the worker finds the post deleted once it gets the row, and writes nothing.

What it costs, measured with Postgres 19 in memory:

- The migration that adds the column reads no post and takes a few milliseconds. The one that builds the two indexes holds up publications and no reads: 13 ms for 10,000 posts, in proportion 0.15 s for 100,000. Working out and storing the words of 10,000 posts takes Postgres 2.3 s. The worker stores each post on its own, so that it holds no lock for longer than one.
- With 100,000 posts of 25 words the index takes 31 MB and the column 45 MB. A search takes 0.5 to 2.3 ms. It reads the next 1000 posts of the order first, which fills a page of a common word, and asks the index only if they do not.
- A publication works out the words while it holds the counter: 0.3 ms for a short post and 2.5 ms for one of 5000 letters.

## Decisions

These are the choices of the first version. The project owner may change any of them.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Reading other modules' records | Interfaces in ws-core (`KeyDirectory`, `FollowGraph`) that identity and social implement, wired in by `ws-api` | Events: a revocation must be seen inside the publishing transaction, under a lock |
| Telling the social module about posts | `PublishedPosts` of ws-core: a like takes the post id lock shared through `lock_post` and reads the post's account, so a deletion of the post waits for it. The social module removes the likes of a deleted post on `posts.post_deleted` | Events alone (`posts.post_published` into a copy of the post's account in the social module): the copy would lag behind the post, and a like could land after the deletion's event had been handled |
| Reading manifests | Through `ManifestRecords` of ws-core, which the media module implements, in the publication transaction | Calling `ws-imaging` or the provider from this module: it would fetch and decode every image again, on the publication request |
| Order of the media checks | Section 11 with the manifest, then section 12.1, all in `ws-protocol`, then the aspect ratio | A check of the manifest before `not_yet_valid` of the post: section 11 puts the manifest last |
| A manifest the hub does not hold | `manifest_mismatch` (409), at step 11 | A code of its own: a viewer without the envelope fails the same step the same way |
| An image without a pixel size | `media_not_scanned` (409), at step 6 | Publishing without the aspect check: the protocol requires it. Scanning in this module: see the first row |
| Deleting a manifest a post names | Refused by the media module with `manifest_in_use` while the post is kept | Deleting it and withholding the post: the post would be served by nobody but stay published. Deleting the post with it: a module would delete another's records |
| Lock of the manifest | Shared, after the configuration row and before the keys, from the unverified payload | Exclusive: two posts of one manifest would wait for each other. Locking after the signature check: the keys would come before the manifest, against the media module's order |
| Read shape | The envelope, the record, the manifest envelope and the hints, in one `PostView` for every route, and the directory's signed answers for them | The hints inside the record: the record is signed and the hints are not the creator's. A route of its own for manifests: a viewer would need two requests for one post |
| Key standings | The directory's signed answers. Each read attempt asks the directory for one batch covering the page and its lookahead, and sends the standing and certificate material for the posts on the returned page | Unsigned standings: a viewer that trusted them would depend on TLS, which sections 11 and 15 rule out. One set per post: a list would ask and send the same answer many times |
| A media key outside its window | 503 `hub_key_unusable`, nothing stored but the clock reading | Signing anyway: no verifier would accept the record, and nobody would notice |
| A post withheld by the directory's standings after the read | Read again, up to 3 times, then 503 `busy` | Serving the post with a standing that withholds it: a viewer would refuse it, and the hub would serve what it withholds |
| Deleted or unknown post | The same 404 `post_not_found` | Telling them apart: it would show that a deleted post existed |
| Deleting another account's post | 404, like an unknown post | 403: it would confirm the post exists |
| Second deletion | 204, no event | 404: a retry of a deletion must not fail |
| What a deletion keeps | The post id, the account, the times and the publication request without its body. The envelope, the record and the request body are cleared | Removing the row: the id must stay refused for ever |
| Stored publication request | The header value as received, the method, the path, the raw query, the body hash and the body | Only the signer's key id: the request could not be verified again. Storing the audience too: it is the hub's own and never travels |
| Status of a successful retry | 200 with the first record | 201 again: the client could not tell it changed nothing |
| A retry whose stored record's media key a verifier cannot use | 503 `hub_key_unusable`, the record unchanged | Returning the record: a verifier refuses it, and a GET of the post refuses it too. Signing it again: not in this version |
| A device key that a hub key certificate also names | `wrong_signer` at publication, withheld at reads | Serving it: a verifier leaves the key out (directory section 10.3, step 5) and refuses the post |
| Unsigned reads | One post and a creator's posts | Signed reads: posts are public in version 1 |
| Own posts in the feed | Left out, also on a page the reader follows | Mixing them in: the feed is about others |
| A post on several followed pages | Once. The query merges three rows for each post it needs, since a post has at most three sources, and drops the repeats | Dropping them after the query: a page of repeats would need another batch. A condition in each read: it would have to know every other source |
| Who a search tells the hub | Nobody: it is unsigned, with a reading pass. The app leaves out whom the reader blocks. Somebody blocked learns nothing they cannot open today | A signed search that leaves out blocks in both directions: the hub would get the account and its words together |
| Where the words live | A column of the post, written and cleared with it, in the index of Postgres | A table or a module of its own, fed by events: a second copy that lags behind a removal. An engine beside Postgres: the same, and one more service to run |
| German compounds | Found by their beginning | A dictionary that takes them apart: one more file to choose, install and keep. Matching any three letters in a row: `Tür` would then also find `Natürlich` |
| Collapsing runs of one account | Left to the app | Doing it on the hub: it would be a second rule |
| Page size | 20 by default, 50 at most | |
| Withheld posts in a list | A page reads on past withheld rows until it holds `limit` servable posts and knows whether one more follows. The answers equal the answers with the withheld post deleted, and a cursor names only a post the hub served. The `mark` still counts the withheld publication, as it counts every publication on the hub | Dropping withheld rows after a fixed `LIMIT`: the cursor named a withheld post and its time, and a withheld row decided whether the page before it advertised a continuation |
| Display order | The hub's publication sequence number, highest first. The publication time never decreases along it | Publication time and post id: "new" then needed a second order, a second walk and a hand-over between them, which missed posts after a follow, served a post twice after a future mark, and read the whole range above an old mark |
| Publication sequence | One counter row, locked before the hub clock is read and held until the commit | A Postgres sequence: numbers are handed out at once, so a lower number could become visible after a higher one. Reading the clock before the counter: a later number could get an earlier time |
| What runs under the counter | Reading the clock, the revocation and `not_yet_valid` checks, signing the record, the writes and the commit | All checks: the signature check of the post would join the serialized section |
| What is new in the feed | Posts with a higher sequence number than `since`, a prefix of every walk | |
| `since` | On every page of a walk, changing only `new_posts` and `caught_up` | `since` on a first page only, starting its own walk: two walks and a hand-over |
| The answer about new posts | `new_posts` (how many posts at the start of the page are new) and `caught_up`, both null without `since` | A post id to draw the marker after: the marker can fall between pages, and the app knows the page anyway |
| Follows during a walk | Each page reads the follow set when it is read. A newly followed account's posts above the place are on neither this walk nor, as new, the next | Freezing the follow set in the cursor: a cursor would grow with the follow set |
| Cursors and marks | The plain sequence number with a kind byte, also on the unsigned creator's list. It shows hub-wide publication counts between two posts | Hiding it: needs a keyed encoding, which is new cryptography |
| Feed query | One ordered index scan per followed account and page, two for an organisation, at most a batch each, merged | One scan over all followed accounts with `account = ANY(...)`: it read and sorted every post of every followed account for each page |
| Index | One for each kind of source, by its id and `seq DESC`, the only ones a page can use | An index on publication time and post id: no longer the order |
| Uniqueness of sequence numbers | An exclusion constraint over a hash index | `UNIQUE`: its B-tree let the planner read a range of numbers across all accounts |
| Bitmap scans in a page | Off for the page's transaction | Left on: Postgres picked them for accounts it expected to be short, and read their whole history below the cursor |
| A post a moderator removed | Withheld with the case id and kept, answering as a deleted post on every route that serves posts to everyone, its author's requests included; the author's deletion takes effect only if the withholding is lifted | Deleting it: a decision lifted after a complaint could not bring it back. Clearing the envelope but keeping the row: the same |
| The author's deletion of a withheld post, or of one a case needs | Kept and marked, and deleted when a reversal lifts the withholding or no case needs it | Ignoring it, which would let a reversal bring back a post its author deleted. Deleting it at once, which would take the object of the decision away from a complaint and from the moderator who decides it |
| The author's view of a withheld post | `GET /posts/withheld/{post_id}`, signed, answering only the post's author and only for a post a moderation decision withholds, with the case id | The public read answering the author with the post: a cache or a proxy between hub and client could then hold a withheld post under the address everyone asks, and one route would answer two ways by who signed. A list of the caller's withheld posts: the statements of reasons already list them by post id |
| Counts | None in any answer. `new_posts` counts posts of the page only | A creator's list is public and can be walked, so the number of public posts is not secret |
| Explore: per-account limit | At most the 3 newest posts of an account | Exactly 1: too restrictive for an account with varied content in the window |
| Topics (owner decision) | One of twelve, in the code | Free words: nobody finds them again, and each is a text to moderate. Several for a post: it would take several places |
| Who says the topic (owner decision) | The author, beside the post, at any time. The hub vouches for it | A field of the signed post: a new version of the format in every client, and whoever mistook the topic would have to post again |
| The topic of an organisation's post (owner decision) | Its editors change it, who also publish and delete there | Owners and admins alone, who say where a post shows: a topic puts it on nobody's page |
| The topic a moderator took off | Refused for this post, any other one is free | Allowing it: the author undoes the decision with one tap, and a statement of reasons would describe a restriction that is gone. Refusing every topic: more than the decision found wrong |
| An advertisement without the label | The hub's own mark beside the post, by a moderator's decision | The label itself: the author signs it. Removing the post: see the [moderation module](../moderation/README.md#decisions) |
| Explore: posts without a topic (owner decision) | They share the places that the large topics leave, one in 13 at least | Places by their number: topics would no longer be drawn equally |
| Explore: a topic with few posts | No place of its own below ten posts | A place for every topic: its two posts would stand first in every sample of the day. Remembering what earlier samples showed: more state for the same end |
| Explore: drawn once per period | The hub draws the sample once per period, an hour or less, with a random seed and stores it. A request reads stored rows by position | Per request from a public seed: a poster can pick their place, and every request sorts a day's posts. A seed keyed by a hub secret without a stored sample: keeps the per-request cost and the sliding walk |
| Explore: a hub with few posts | Below 100 posts in the window, the newest 100 of any age, drawn again after a minute if something was published | A longer window for every hub: a quiet hub still runs empty, and a busy one reads more. Putting new posts into a drawn sample: a walk would miss or repeat posts. Keeping the seed for the hour, so that the order stays: whoever reads it knows where a post will land |
| Explore: end of the window | The moment of the draw | The start of the hour: a young hub would show its first posts after up to an hour |
| Explore: cursor of an earlier hour | Starts the current sample from the beginning | Refusing with a code: the user gets an error for no good reason |
| Explore: rate limit class | `post_read`, like the other unsigned reads | A class of its own: the cost of a page is a few rows by primary key |

## Events

| Topic | Payload |
|---|---|
| `posts.post_published` | `{"post_id": "…", "account": "…"}` |
| `posts.post_deleted` | `{"post_id": "…", "account": "…"}` |
| `media.manifest_released`, when a post that names a manifest is deleted, withheld or served again | `{"manifest_id": "…", "account": "…"}` |

A retry, a second deletion, and a refused or failed request publish nothing. `posts.post_deleted` comes once, also for a post whose row stays for a case, see "Kept for a case". The module subscribes to two events, `identity.account_deleted` and `moderation.post_removed` (see "Withheld by a moderation decision"), and only the handler of the second publishes: `media.manifest_released`. `PostDeleted` is defined in ws-core, so that the social module can subscribe to it and remove the post's likes without depending on this crate. An account deletion publishes no `posts.post_deleted` for the account's posts: the social module removes the likes of a deleted account's posts in its own handler of `identity.account_deleted`.

## Withheld by a moderation decision

A moderator's removal calls `PublishedPosts::withhold` on the decision's transaction. It records the case id on the post (`withheld_by`), under the post id lock, exclusive, so a deletion, a like, a comment or a report of the post waits for it or it for them, and answers whether the post is withheld; a post that is gone is not. The decision takes the post id lock before its case row and the staff log's lock, which no transaction of this module takes, so the locks keep one order (see the moderation module's README). When the decision does not commit, nothing is withheld. From its commit on the post answers as a deleted one: a read gives `post_not_found`, every list leaves it out with the same answers as had it been deleted, `PublishedPosts` finds it no more, so the social, comments and moderation modules refuse likes, comments and reports of it and stop serving its likes and comments. The author gets the same on those routes: a deletion answers 204, publishes `posts.post_deleted` and keeps the post, marked to be deleted if the withholding is lifted (see below); if it never is, the post stays while the moderation module needs it (see "Kept for a case"), and the author reads it at `GET /posts/withheld/{post_id}` until then, and a publication of its id gets `post_deleted`. The post keeps its envelope, record, publication request and manifest, and `ManifestUsers` still names the manifest, so the media module keeps it for moderators alone, and answers which manifest the post names, so the media module can delist its objects when the decision asks for it. The account export holds it, until its author deletes it, as any deleted post from then on. The removal publishes no `posts.post_deleted`, so the post's likes and comments stay until its author deletes it. A new post that names the manifest of a withheld one gets `manifest_mismatch`, as for a deleted manifest, so a photo of a removed post comes back only through a registration of its own, which scans it; rejected: releasing the old manifest, with which the photo would be public again without a check. A second withholding, and one of a post that is gone, change nothing. The handler `posts.withhold_removed_post` of `moderation.post_removed` withholds the same way on its own transaction and publishes `media.manifest_released`: a decision withholds before it publishes the event, so the handler changes nothing of the post, but a hub that upgrades with undelivered events of decisions an earlier version recorded still withholds those posts.

### Lifting a withholding

A moderator who reverses a removal on the author's complaint calls `PublishedPosts::lift` with the case id, on the transaction of the complaint's decision, under the post id lock, exclusive, at the place the withholding took it. It records the case as lifted for the post, in the table `posts.lifted`, which holds every case lifted for a post and not only the last, and clears `withheld_by` when that case withholds the post. If the caller names another case that withholds it too, `withheld_by` holds that one instead, and the post is neither served nor deleted. Otherwise, from the commit on, the post is served again where it was before: by id, in its account's list and in the feed, with the same sequence number, and `PublishedPosts` finds it published, so its likes and comments are served again; `GET /posts/withheld/{post_id}` answers it no more. A post its author deleted while it was withheld (`delete_on_lift`) is deleted by the lifting instead, without a second `posts.post_deleted`, so a reversal never brings back a post its author removed. That is why `lift` takes the caller's transaction and not a connection: the outbox writes an event only inside one. A later withholding for any case lifted for the post, such as a late delivery of its `moderation.post_removed`, changes nothing, even after other cases withheld the post and were lifted since. A post the case does not withhold is served or withheld as before, and a deleted one and one erased with its account stay as they are, so a second lifting changes nothing. The deletion of a post removes its rows of `posts.lifted`, since nothing withholds a deleted post, and the erasure of its account removes them with the post. A post of a deleted account that the erasure has not reached yet is not served after a lifting either, since every read checks the account's standing. Media the removal delisted stays delisted: delisting acts on bytes and cannot be undone, so the post comes back with its images listed in `delisted`.

The author reads the post at `GET /posts/withheld/{post_id}`, signed by a device key of the account, so they can see which post the statement of reasons (`GET /moderation/statements`) names, and a later complaint has its object. The answer holds the members `GET /posts/{post_id}` answers for a published post, from the same code and as they stand now: the post and its record as stored, the manifest, the display hints, `delisted` and the directory answers, so the device verifies it as any post. It adds `case_id`, the case that withheld it first. The route reads only a row of the signer's account with a case id, and then applies every other rule of a read: a post the hub may not serve for its keys or its manifest, a deleted account's post in a snapshot after the deletion, and a published, deleted or unknown post or another account's all get the same `post_not_found`. So nobody but the author learns from it that a post exists or was withheld. An unsigned request, a revoked or signed-out device key and a key of a deleted account are refused with 401 by the identity module's verifier of signed requests before the handler runs. The read writes nothing of its own: no event and no row that names the caller. The directory may store a key standing it signs, as for every read, and the hub's request log records only the route template, as for every route. The public read stays as it is, so no cache between hub and client can hold the withheld post under the address everyone asks.

A moderator reads the post through its case, `GET /moderation/cases/{case_id}/post` of the moderation module, which asks `PublishedPosts::held_post`. That answers every post whose row is not deleted, with whether a decision withholds it and whether its author deleted it, and applies no other rule of a read.

### Kept for a case

When an author deletes a post, the module asks `ContentCases` of ws-core, which the moderation module answers, whether a case needs it. If so, the post is `kept`: its row stays, withheld for that case, and answers as a deleted post on every route, in every list, at `GET /posts/withheld/{post_id}` and in the export. Its deletion publishes its events at once, as that of a removed post does, so its likes and comments go as those of any deleted post, and its photos go for everybody but moderators. A removal takes a kept post over: from then on it is a removed post its author deleted, which they can read. The worker's task `release_kept` asks again every five minutes about each post its author deleted and deletes those no case needs, with `media.manifest_released` a second time, which frees the photos.

What the author's device can fetch of the post's images follows from the media module, which this route does not change. After a removal without delisting, the provider serves the images to nobody until a reversal, and `delisted` is empty. After a removal with delisting, `delisted` names every object of the manifest, the provider no longer serves their bytes once the media module's handler told it, and the hub issues no grant to upload them again: the device shows the text and the alt texts, and an image only from its own copy. Withheld rows stay in `posts_by_account_seq`, which pages pass as a filter: each one needs a moderator's decision, so they are few.

## Account deletion

A post read whose snapshot begins after account deletion commits withholds the account's posts. The media module's handler removes the account's manifests on its own; a post whose manifest is gone before this module's handler runs is withheld too. A read already using an earlier snapshot can still finish delivery. A publication of the account is refused with `wrong_signer`, because its key is gone, and a deletion of one of its posts and its feed with `account_deleted`. Once an organisation is deleted, the posts it paid for stay without `paid_by`.

The handler `posts.erase_account` removes every row of the account: its posts with their envelopes, publication records and publication requests, and its deleted post ids. It deletes in batches of 100 rows, each its own transaction, so it is idempotent and goes on after a crash with the rows that are left. It keeps the hub media keys, which belong to the hub, not to the account. A post the account published for an organisation stays without `published_by` and the stored request. When an organisation closes, the same handler takes its page off the posts that stood there, and `posts.leave_deleted_project` does it for a project, see "Where a post shows".

Section 12.1 keeps a deleted post id so that the hub never publishes it again. After an account deletion that holds without the id: a publication needs an accepted request of the post's account, and the hub accepts no request of a deleted account again (identity section 9.5).

`src/store.rs` gives the lock order of every transaction and argues why no post and no event of the account lands after the deletion.

## Account export

The module adds the section `posts` to the account export of the identity module (bundle format in `crates/modules/identity/README.md`). First every post that is not deleted, then every deleted post id, each oldest first by publication sequence number:

| Kind | Data |
|---|---|
| `post` | `post_id`, `seq` (the hub's publication sequence number), `received_at`, `published_at`, `words`, a list of what the envelope says in words: its texts, the titles of its recordings and the descriptions of its media, `envelope` (as received), `signer_key_id`, `record` (the publication record envelope), `media_key_id` (the hub media key that signed the record), `request`, `places`, `topic`, `area` as readers get it, `marked_as_ad` and `not_in_collections` where they are true, `paid_by` for a post that an organisation paid for, `views`, `collections` with the title, the start and the end of each [collection](#collections) it is in, if any. For an organisation `published_by`, the member who published it, in place of `request` |
| `deleted_post` | `post_id`, `seq`, `received_at`, `published_at`, `request` without `body` |
| `voice_post` | `post_id`, `organisation`, `published_at`: a post the account published in the name of an organisation, with nothing about what became of it |
| `not_in_collections` | `all_posts`, true: the account keeps all its posts out of [collections](#collections). Absent for one that does not |

The export holds what the module holds, with one exception: a deleted post whose row stays for a case, or for a removal, is a `deleted_post` like any other. To show it, or to say that something is left out, would tell the author that somebody reported them, or that an authority had it removed. The lawyer has to confirm that (`docs/legal-texts.md`).

An organisation's export leaves out the requests, because a member's own device signed them. `published_by` is absent once that member deleted their account.

A post's envelope names its manifest. The manifest itself is in the media module's section of the export.

`request` is the publication request as the first accepted request carried it: `key_id` (the device key that signed it), `signature` (the value of its `Whitespace-Signature` header, base64url), `method`, `path`, `query`, `body_hash` (BLAKE3, hex) and `body` (base64url). A post that is not on its author's timeline alone, or whose author placed it later, also has `places`: `organisation`, `project`, `on_timeline` and `author_left`, whether they left the project while it was private, as they are now, and in `request` the latest request after the publication that said so, or null, with `key_id`, `signature`, `method`, `path`, `query` and `body`. A post that the hub withholds because its key was revoked is in the export too: the hub still holds it.

## Tests

- `tests/images.rs`: an image post published and served on every route, verified with its manifest; every refusal of a post with media, each alone and in pairs at its place in the order; aspect ratios at each edge, with the size as the scan reports it (the media module tests the EXIF orientation); the manifest's signer revoked after the manifest's receipt, with a retry, and at it; a post whose manifest is gone withheld from every route.
- `src/tests/media.rs`: with test hooks, two posts naming one manifest, a publication against a deletion of its manifest both ways, and a publication against a revocation of the manifest's signing key both ways, with R at the manifest's receipt time and later.
- `tests/publish.rs`: every refusal code of a publication, the order of checks when two things are wrong, also when one of them is checked again under the counter, retries, and a post that verifies with `PublishedPost::verify_bytes`. The post and the record come from the read route, and the directory answers from the hub's own records and the configured hub media key, as a stand-in for the signed key directory.
- `tests/routes.rs`: reading, deleting, a post withheld for a moderation decision on every route and in `PublishedPosts`, read by its author with the case id and by nobody else, not while it is published, deleted or withheld for its key, kept with its manifest, by the event and then by `PublishedPosts::withhold`, which changes nothing, and a deleted post that is not withheld, a lifted post served again by id, in its list and its follower's feed and withheld no more by a late event, and one its author deleted while withheld deleted by the lifting, rotating the hub media key, the outbox, the API description, and that no answer holds a count or unsigned key standing.
- `tests/directory.rs`: the directory answers of a read and of both lists, one call per answer with each key once, every media key of a page after a rotation, nothing asked for an empty page, and the media key's signing window pinned at its first and last second and one second either side.
- `tests/lists.rs`: the mark of an empty feed before any publication and after one that is withheld, deleted or of an account the reader does not follow, the order within one second whatever the post ids, cursors under inserts and deletes, a follow between pages with the documented outcome, new posts as a prefix and where the marker falls, deletions between pages and between walks, a mark from the future with a publication during the walk, forged cursors and marks (zero, the future, the largest values, another kind), and the same answers, `new_posts` and `caught_up` included, with a withheld post and with that post deleted, at the first place, in the middle, at a page boundary, at the end and at a mark.
- `src/tests/feed.rs`: with test hooks, one that waits for the counter signs the receipt time it read on arrival and reads the publication time after the commit before it, the feed's order agrees with the signed publication times, and no lower number becomes visible after a higher one.
- `src/tests/plan.rs`: on 200 accounts with 100 posts each and 100 without, a first page (also every refresh), a continuation, a deep continuation and the largest batch each read at most one batch per followed account and page through the index of its kind, whatever is attached, also past an author's posts off the timeline, under custom and generic plans, by `EXPLAIN (ANALYZE, BUFFERS)` in a transaction that the store's `begin_page` opens, so with the planner setting of a real page.
- `src/routes.rs`: unit tests of malformed cursors, the page limit, the body limit, and `new_posts` and `caught_up`.
- `src/tests/concurrency.rs`: two copies of one publication, also one that arrives while the first waits for the counter, publication against deletion both ways, publication against revocation both ways, with R at exactly the receipt time, a revocation between the receipt reading and the publication, and two publications and two revocations through the waits that would deadlock if the receipt reading locked the clock row. The stand-in key directory reads and stores the clock as the identity module does, so those lock waits happen in the tests.
- `tests/deletion.rs`: what a deleted account looks like before and after its handler, the handler and the export across their page edges, and every field of the export.
- `src/tests/deletion.rs`: a publication and a deletion of a post, each in flight at the account deletion and each arriving while it holds its locks; the post lookup the social module makes before a like, waiting for a deletion of the post and then finding it gone, and holding the post so that its deletion waits.
- `bins/ws-api/tests/posts.rs`: the routes with real signatures, the real key directory and follow graph.
- `bins/ws-api/tests/races.rs`: with the real identity module, a revocation that commits between the posts read and the directory answers of a single read, an account list and a feed: the post is left out, and the list and the feed read again, with the cursor and the new posts of the page they serve.
- `bins/ws-api/tests/clock.rs`: the media key at its last second, at valid until, after the system time goes back, and at a restart, with the real identity clock; a deployment with another media key stops an older running one from publishing and serving; a retry of a post whose media key a later deployment revoked gets 503 and leaves the record as it was, and a retry while the key is usable gets the record; a device key that a later start certifies as a hub key: its earlier post is withheld from the read and the list, a new post and a retry get `wrong_signer`, and another account's post is still served.
- `bins/ws-api/tests/viewer.rs`: a viewer that starts with the hub root key and pins the account's root key from the root key statement verifies a served post with `DirectoryState::verify_published_post`, before and after a revocation.

- `src/ordering.rs` (unit tests): without topics, the explore order depends on the seed and the post ids only; with them, each round takes equally from every large topic.
- `tests/areas.rs`: who changes a place and what stays, ids that are no place, a walk through a country, and which places have posts.
- `tests/topics.rs`: who changes a topic and what stays, words that are no topic, and a walk through a topic.
- `tests/explore.rs` and `src/tests/deletion.rs`: one sample for an hour, also with two first requests at once; a full sample with posts of its window only; a small one that reaches back and is drawn again; three posts per account; walks past deleted, withheld and revoked posts and a new draw; an account erased during the draw.

The tests here use stand-ins for the verifier, the key directory, the follow graph and the signing directory, in `tests/common`.

## Not here yet

- A filter by topic in the search.
- An account's choice to stay out of explore: needs an owner decision on how to present the opt-out.
- Stories in explore.
- Alt texts and the titles of recordings in the search.
- Making posts with video and sound on the phones, and playing them there: they show the fallback card. On the web the composer offers them behind a switch. Build steps 14 to 17 of [the decision](../../../docs/decisions/0004-video-and-audio.md).
- Previews (section 10.4) for readers. The media module keeps one only for an image on a node, for moderators. A viewer draws the blurhash until the original arrives.
- Signing stored records again. This version does not sign stored publication records again under a current media key, which section 6.4 of the directory protocol allows in place of renewing a retired media key's certificate. Until then a record of a revoked or expired media key is not served.
