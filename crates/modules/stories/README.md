# ws-stories

The stories module: publishing text, image and video stories, serving an account's live stories until each ends, telling a person which accounts they follow have a live story, and deleting stories, in the Postgres schema `stories`. A story is the signed envelope of [the stories protocol](../../../docs/protocol/stories.md). The hub publishes a story by section 10, signs the publication record of the posts protocol (section 12.4 of [posts.md](../../../docs/protocol/posts.md)) with the hub media key, and serves both exactly as stored until the story ends, 86400 seconds after the publication time in the record. For an image or a video story the manifest must already be published through the media module, and the hub serves it with the manifest envelope, display hints and delisted objects, and for a video what the hub derived from it, as the posts module does for a post with media.

The module depends on no other module crate and reads no other module's tables. It reads key standings and the hub clock through `KeyDirectory`, account standings through `AccountStanding`, blocks through `BlockCheck`, whom an account follows through `FollowGraph`, the signed directory answers it serves through `HubDirectory`, and the media manifests through `ManifestRecords`, all of ws-core. It signs records through `HubRecordSigner`. It publishes `stories.story_ended` when a story ended, is deleted or loses its project, `stories.mention_changed` when a story mentions somebody or nobody any more, and `media.manifest_released` when one with media ends, is deleted, withheld or served again. The social module keeps the likes of live stories and asks through `PublishedStories` which are live. This module keeps nothing about who read a story: only how often each was viewed. `src/store.rs` gives the locks.

## Routes

Every answer carries `Cache-Control: no-store`, so no cache serves a story past its end or its deletion.

| Route | Signed | Does | Answers |
|---|---|---|---|
| `PUT /stories/{story_id}` | yes | Publishes a story of the caller, also in a project | 201 published, 200 published before, 400, 401, 403, 404, 409, 410, 413, 422, 503 |
| `DELETE /stories/{story_id}` | yes | Deletes a story of the caller | 204, 400, 401, 403, 404, 410, 413 |
| `DELETE /stories/{story_id}/pages/{project}` | yes | The owner or an admin takes a story off their project | 204, 400, 401, 403, 404, 410, 413 |
| `DELETE /stories/{story_id}/mention` | yes | The person a story mentions takes their name out of it | 204, 400, 401, 413 |
| `GET /stories/{story_id}/publisher` | yes | Which member published a story of an organisation | 200, 400, 401, 404, 413 |
| `GET /stories/by-account/{account}` | no | The live stories of an account or of a public project, newest first | 200, 400, 401, 500, 503 |
| `POST /stories/views` | yes | Counts a view of each story the caller's device showed | 204, 400, 401, 413 |
| `GET /stories/views` | yes | How often live stories of the caller were viewed | 200, 400, 401, 404, 413 |
| `GET /stories/by-project/{project}` | yes | The live stories of a project, for its members also while it is not public | 200, 400, 401, 413, 500, 503 |
| `GET /stories/by-device/{device}` | yes | The caller's live stories that one of their devices signed, newest first | 200, 400, 401, 410, 413, 500, 503 |
| `GET /stories/following` | yes | The accounts and projects the caller follows that have a live story, by their newest story | 200, 400, 401, 410, 413, 500, 503 |

The read by account takes a reading pass, since [an account can keep its content for people who are signed in](../identity/README.md#who-may-read-what-an-account-publishes). Without one it then answers 401 `sign_in_required`, whether the account has a live story or not.

Rate limit classes of `ws-api`: `PUT` and `DELETE /stories/{story_id}`, `DELETE /stories/{story_id}/pages/{project}` and `DELETE /stories/{story_id}/mention` are `post_write`, the class of publishing and deleting posts: a story costs the hub what a post costs, a signature check and a signature with the hub media key, so one budget per account covers both. The read by account is `post_read`, a public read limited per client only, as a creator's posts are. `GET /stories/{story_id}/publisher`, `GET /stories/by-project/{project}`, `GET /stories/by-device/{device}` and `GET /stories/views` are `account_read`, and a report of views is `view`. `GET /stories/following` is `feed`, limited per client and per account: the app reads it as it reads the following feed, from the same follow set, and its refusals are the feed's for the same causes. See "Rate limits" in the [root README](../../../README.md#rate-limits).

Bodies. Envelopes are base64url without padding, story ids 66 lowercase hex digits, account ids 32:

- `PUT /stories/{story_id}` takes `{"story": "<envelope>"}`, for one in a project also `"project": "<32 hex digits>"` and, if the author was told that only its members read the story, `"members_only": true`, for one signed with a mention also `"mention": "<its opening>"`, for the part of a collaboration also `"draft": "<the id of its approved draft>"`, for one that counts for a partnership also `"partnership": "<the id of its request>"`, and answers `{"story_id": "…", "publication": "<record>"}`.
- `GET /stories/by-account/{account}` takes no query and answers `{"stories": [{"story_id", "story", "publication", "manifest", "display_hints": [...], "delisted": [...]}], "directory": {"key_standings": [...], "hub_key_certificates": [...]}, "rule": "newest_first"}`. For a text story, `manifest` is null and `display_hints` and `delisted` are empty. A story in a project also has `project`, and the caller's own that was taken off it `"taken_off": true`. One that a moderator found to be an advertisement without its author's label has `"marked_as_ad": true`, the hub's word, as [for posts](../posts/README.md#the-mark-of-an-advertisement). One that an organisation paid for has `paid_by`, by the rules [for posts](../posts/README.md#who-paid-for-a-post). A story with a mention also has `mention`, its opening, while the name stands. A video story also has `derivations`, as `GET /posts/{post_id}` answers them.
- `POST /stories/views` and `GET /stories/views` take and answer what [the routes for posts](../posts/README.md#views) do, with story ids.
- `GET /stories/by-device/{device}` answers in the same shape the caller's stories that this device key signed, at most 50, also those in a project and those taken off one, and also after the key ended. A key of another account gives an empty list. Rejected: pages, since a story ends after a day, and once the first 50 are deleted the next read shows the rest.
- `GET /stories/following` takes no query and no body and answers `{"accounts": [{"account", "kind", "newest_story_id"}], "rule": "newest_first"}`.

An example: a creator publishes a story, and a viewer reads the account's stories.

```
PUT /stories/01a4...9e   {"story": "d3NzcAFC..."}
201 {"story_id": "01a4...9e", "publication": "d3NzcAFB..."}

GET /stories/by-account/5f0c...21
200 {"stories": [{"story_id": "01a4...9e", "story": "d3NzcAFC...", "publication": "d3NzcAFB...",
     "manifest": null, "display_hints": [], "delisted": []}],
     "directory": {"key_standings": ["..."], "hub_key_certificates": ["..."]},
     "rule": "newest_first"}
```

The app of a person who follows that account learns that it has a live story, and which is the newest:

```
GET /stories/following   (signed)
200 {"accounts": [{"account": "5f0c...21", "kind": "person", "newest_story_id": "01a4...9e"}], "rule": "newest_first"}
```

A viewer verifies each story with `DirectoryState::verify_published_story`, from the answer alone, once it holds the hub root key and has pinned the account's root key, and shows it until 300 seconds before its end by its own clock (section 8).

## Refusals

Every refusal is a problem detail with a `code`.

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | The path, the query or the body does not parse, or the envelope or the story breaks the format |
| `story_id_mismatch` | 400 | The path names another story id than the content id of the envelope |
| `over_limit`, `unknown_version`, `unknown_critical_extension`, `unsupported_algorithm`, `wrong_structure_type` | 400 | The envelope or the story, as section 12 of the protocol says |
| `wrong_signer` | 403 | The hub has no record of the story's key, the key is no device or voice key of the story's account, its revocation is recorded at or before the receipt time, or a hub key certificate names it. For a story with media, the same for the manifest's signing key |
| `bad_signature` | 403 | The story's signature does not verify |
| `wrong_account` | 403 | The story names another account than the request, which is no organisation the caller may publish for, or the manifest names another account than the story |
| `manifest_mismatch` | 409 | A story names a manifest the hub does not hold, that was deleted, or that moderators alone need |
| `media_not_scanned` | 409 | The hub holds no pixel size for the image or the poster, which was delisted or not scanned yet, or has not finished with the video |
| `story_deleted` | 409 | The story id was deleted and is never published again |
| `page_not_public` | 409 | The story names an organisation the caller may publish for, whose website is not verified, whose page a moderator removed, or none of whose owners has an open account. Or the story is a part with a price for another project than that of its collaboration, which not everybody reads |
| `project_public` | 409 | The request says `members_only`, and the project is public or goes public with this paid part |
| `draft_not_approved` | 409 | The other side of the collaboration did not approve `draft`, or the story shows something else than it, or the money for its part is not there. Or the story is a draft itself |
| `project_opens_later` | 409 | The story is a part with a price, and its project goes public with it only from the time in `until` on, because members have 7 days from the first price ([projects module](../projects/README.md#going-public)). It can be published elsewhere now |
| `partnership_not_running` | 409 | No paid month runs in the partnership that `partnership` names, or the story's account does not deliver in it. The same for an unknown one |
| `missing_partnership_label` | 422 | A story with `partnership` does not carry the paid-partnership label |
| `mention_refused` | 409 | The story cannot mention this account: the story's own, no person with an open account, one that is not on the list of members of the private project the story is for, or one in a block with the story's account or with the member who asks. The answer does not say which |
| `unsupported_block` | 422 | The story's block is one this version cannot show, or a video while `WS_API_VIDEO_STORIES` is `off` |
| `not_yet_valid` | 422 | The story's created at is more than 300 seconds after the hub clock |
| `expired` | 422 | The story's created at is 300 seconds or more before the hub clock, the manifest is too old for the story, or a retry's story has ended |
| `unknown_source` | 422 | The block names no original of the manifest |
| `media_mismatch` | 422 | An original has a known type that is not what the block shows it as |
| `poster_missing` | 422 | The video has no poster |
| `media_refused` | 422 | The scan refused the video, or the hub delisted it |
| `duration_mismatch` | 422 | The video does not play for as long as the block states |
| `video_too_long` | 422 | The video of a draft plays for more than 60 seconds. The media module says it of a story |
| `lasting_manifest` | 422 | A story names a manifest without an expiry time |
| `expiring_manifest` | 422 | A draft of a story, which the collaborations module asks about, names one with an expiry time |
| `aspect_mismatch` | 422 | The image's pixel size does not match 9:16, the video is not shown at the size its block states, or the poster has another shape. A video block that is not 9:16 is `malformed` |
| `unused_media` | 422 | The manifest lists an original the story does not show |
| `invalid_characters`, `not_normalized`, `invalid_format`, `cluster_too_long`, `too_long` | 422 | The text or alt text breaks the publish rule of posts section 9.1, or exceeds its limit (section 9.5, as section 14 of the stories protocol says until stories get their own limit) |
| `story_not_found` | 404 | No story of the caller, or of the organisation, has this id, also a story of another account |
| `page_not_found` | 404 | The story names a project that its account is not in or that is archived, the caller is an editor of the organisation whom it did not name for the project, or somebody takes a story off it who is neither its owner nor an admin, nor acts for an organisation that is one |
| `organisation_not_found` | 404 | The query names an organisation for which the caller lacks the role |
| `account_suspended` | 403 | A suspended person publishes nothing, and deletes nothing for an organisation |
| `account_deleted` | 410 | The hub deleted the caller's account |
| `hub_key_unusable` | 503 | The hub media key cannot sign now, a verifier cannot use the key that signed a retry's record, or the hub key configuration of this process is not the active one |
| `busy` | 503 | The directory reached its work limit, or a story's eligibility changed during all three read attempts. With `Retry-After: 1` |

## Publishing

1. The path, the body, the story id against the content id of the envelope, the envelope layout.
2. Under the story id's lock, the configuration row, the earlier row, and for a story that names another account than the request, whether it is an organisation the caller may publish for, and its rate limit, see "The voice of an organisation". A retry checks the signer's standing at the stored P, the account and the signature, and answers from the row; no manifest read. For a new publication: a video is refused unless this hub takes them; for a story with media the manifest's lock shared, a missing or deleted manifest handed to verification as Missing; for a story of an organisation, whether its page is public; the shared locks on the story's signing key and the manifest's in ascending key id order, then one reading of the hub clock is now, the receipt time and the publication time P.
3. Steps 5 to 12 of section 9 with the request's account, or the organisation it may publish for, through `Signed<Story>::verify_for_publication` of ws-protocol, then `Manifest::check_publishable` at P (the manifest's freshness and expiry), then the publish rule through `Story::check_publishable`.
4. An image's pixel size matches 9:16 (posts section 10.5). A video has a poster of its shape, its scan is accepted, and it is as long and as large as its block states. The media module has refused one of more than 60 seconds before, with its manifest. The manifest lists no original the story does not show. A delisted original is refused with `media_not_scanned`.
5. A deleted story id gets `story_deleted`. A published one gets 200 with its first record while it is live, and `expired` once it has ended.
6. The opening of the mention opens what the story was signed with, or both are missing, `malformed` otherwise; and the story may mention the account, see "A mention". This comes after the signature, so that nobody learns of a block by a story that is not theirs.
7. A story with `partnership` carries the paid-partnership label. It is on its account's page and is no draft. The collaborations module counts it for the month once nothing else can refuse it, by the rules [for posts](../posts/README.md#who-paid-for-a-post).
8. The hub checks that its media key may sign at P, signs the record with the receipt and publication time P and, for a story with media, the manifest receipt, and stores the story and the record in the same transaction. Every refusal commits the transaction so the hub clock reading is stored.

The hub clock never goes back, so P never decreases. A revocation of the signing key waits for its shared lock and then reads the same clock, so it is either recorded at or before P, and the story is refused, or at or after P.

## A mention

A story can mention one person ([section 7.6 of the protocol](../../../docs/protocol/stories.md)). The signed story holds a commitment, and the hub the opening that names the account, in the column `mention` of the story's row: no event and no log line holds it, and the module keeps no request. The collaborations module holds the opening of a draft that two sides look at, until the story runs. `stories.mention_changed` says that a mention began or ended, with the story id alone. The notifications module then asks `PublishedStories::lock_mentioned` whom the story mentions now, and tells that person or removes what it told them.

Whom a story can mention is asked once, when the story is published, under locks on the accounts and on a block between the story's account and the person, so that a deletion or a block that begins meanwhile finds the row. For a story of an organisation a block between the person and the member who asks counts too. In a private project only those on its list of members can be mentioned: a mention would tell anybody else that the story is there. Whoever acts there for an organisation reads the story and is refused all the same, because the other members do not learn who that is. That holds too for a paid part that takes its project public as it runs. The lock leaves the person the row in `social.accounts` that a like or a follow makes too, with their account id and nothing of the story or its author; it stays until their account is deleted.

The opening goes, and never comes back, when

- the mentioned person takes their name out, which nobody is told, the author included;
- a block begins between them and the story's account, by the handler `stories.end_mentions` of `social.blocked`;
- their account is deleted, by the handler of the account's deletion;
- the story's bytes go.

While the mentioned account is closed by a moderator, the reads leave the opening out. A retry of the publication changes nothing about it.

## The voice of an organisation

A story that names an organisation as its account is signed with its voice key, and a member's own device signs the request ([decision 0007](../../../docs/decisions/0007-organisation-voice.md#stories)). For the module it is then the organisation's story in every respect: the reads, media, cases and events name the organisation alone. The role, the page, the budget and what each refusal answers are those of a post ("The voice of an organisation" in the [posts README](../posts/README.md)), and so are the 300 seconds of the story's created at.

While the page of an organisation is not public, neither read serves its stories, and a retry still gets its record. The hours do not wait: a page that opens again shows only what has not ended. A follower's row holds an organisation once, as it holds a person.

`published_by` keeps the member until the story's bytes go, with its deletion or its end. `GET /stories/{story_id}/publisher` gives it to owners and admins, and `PublishedStories::published_by` lets the moderation module show members the statements about what they published themselves. No event, log line or other answer names them.

The hub counts no view of any story, so nobody reads one for an organisation either.

## A story in a project

A story names at most one project, in the request and not in its envelope, and is on that project's page in place of its account's. Who may publish there, which decisions this rests on and the alternatives: [decision 0007](../../../docs/decisions/0007-organisation-voice.md#3-attaching-a-members-post), "A story in a project". One sent while the project is private is `for_members`: only who is in the project now reads it, until it ends. Everybody else meets no trace of it, also not by a report. The project is that of the first publication: a retry that names another gets 200 and moves nothing. A story taken off the project is read by its author alone, and one in the voice of an organisation by nobody. The author [hears of it](../posts/README.md#hearing-of-a-post-taken-off), unless they did it themselves.

A project's page leaves out a story whose author a moderator closed, whose organisation has no public page or whose author keeps it from the reader. They count for the 50 newest that one answer reads, so a page can hold fewer, or none, while older stories live: which authors are closed only other modules know, one page at a time. When the project is deleted its stories show nowhere from that moment, and end as others do. The handler of `projects.deleted` then takes each off the project, so that no report and no like finds it either, and publishes `stories.story_ended` for it.

## Expiry of the media

The story's expiry (E, P plus 86400 seconds) and the manifest's expiry are two times, and the hub serves a story with media only while its clock is before both (section 17.2 of the storage protocol). A manifest whose expiry time is its created at plus 86400 seconds expires at most 300 seconds before E, when viewers have stopped showing the story, because the hub publishes the story only with a manifest whose created at lies after P minus 300 seconds. A creator can sign an earlier expiry time, and the story then leaves both reads at it. A retry still gets the record until E. The media module signs one lease up to the manifest's expiry time and never extends it past that. The hosted provider stops serving the objects once every lease and upload hold that keeps them has ended, plus clock skew. When a story ends or is deleted early, the media module hears `media.manifest_released` and deletes the manifest, unless a post or another story still names it, or a case needs this one. That ends the account's hold on the objects at the hosted provider.

A story holds its manifest until E by the hub clock, also a story that left the reads when its manifest expired: the stories module registers as a `ManifestUsers` through `ChainedManifestUsers`, which reads the hub clock with `peek_hub_clock` and counts a story only while its publication time is after the latest ended-by time. The publication takes the manifest's lock shared, so the deletion, which takes it exclusively, waits for the commit, and from then on the row names the manifest. From E on, `manifest_use` counts a story only if a case needs it, and says that moderators alone need its manifest, as it does for a withheld story and a deleted one a case needs. A viewer verifies every story from the answer alone: the read serves the manifest's envelope, its signing key's standing and its receipt time with the story.

## How long a video can still play

The hub's storage gives out the pieces of a video and its poster as it gives out the photo of an image story. After a deletion or a removal it refuses them once the worker has handled `media.manifest_released`, seconds later. At the end of the story it refuses them once the worker's next round has released the manifest, within about five minutes. Without the worker it refuses them when the lease ends: the manifest's expiry time plus the clock skew, and since a device's clock may be 300 seconds ahead, at most 600 seconds after E. Every answer with a piece carries `Cache-Control: no-store`, so no cache on the way holds one. What is left is what an open page has loaded: it can go on playing that, and play it again. The player of the web app loads each piece that starts within the next 30 seconds, whole, so this can be all of a video of 60 seconds. At the story's own end the page has to stop by itself, 300 seconds before E, as section 8.2 of the protocol asks.

## The end of a story

A story ends at E, P plus 86400 seconds. Every read compares E with a reading of the hub clock and serves a story only while the clock is before E, so the end does not depend on the worker. A retry from E on gets `expired`.

The task `remove_ended` of `ws-worker` removes the row of every story that has ended, deleted or not, unless a moderation case needs it, every five minutes (`REMOVAL_INTERVAL`), in transactions of at most 100 rows. So a story's envelope and record stay on the hub about five minutes past E when the worker runs, and longer when it does not. In that time no route serves them but the owner's own export. After the task ran, the hub keeps nothing of a story no case needs. If it ran as a part of a collaboration, the collaborations module takes its likes and views in the same transaction, if the terms share them ([figures of a part](../collaborations/README.md#the-figures-of-a-part)).

A story id that ended or was deleted is never published again, also after its row is gone. A publication needs P less than 300 seconds after the story's created at (section 8.3), and created at lies at most 300 seconds after the P it was first published at, so from E on every publication of the same envelope is refused: with `expired`, or with `story_deleted` while the row of a deleted story is still there. Until the worker removes it, the row of a deleted story keeps its id, its account and P.

## Views

An author reads how often each live story was viewed, and the editors, admins and owners of an organisation read it for its stories. Everything [the posts module says about views](../posts/README.md#views) holds here, with the table `stories.views`: also when the hub writes a view, and what the log and the row versions of the database can still narrow down on a quiet hub. What a story adds:

- From the second the story ends no view counts, and the author reads no number any more. The views from before the end that still wait in memory are written within `VIEW_WRITE_INTERVAL` after it, so the number is final half a minute after the end. The row goes with the story's own, at the next round of the worker.
- A report of an ended story answers 204 like any other. Rejected: refusing it, which `docs/PLAN.md` says, because one report holds several stories and the others would be lost with it.

## A moderation case

`StoryRecords` implements `PublishedStories` of ws-core for the moderation module, on that module's transaction. `lock_live` finds a live story for a report and locks its row shared. `withhold` records the case in `withheld_by` for a story that has not ended: from the commit on no read serves it, its photo is for moderators alone, a retry gets `story_deleted`, and its author still finds it in their export and can delete it, but once it ended only if they may know of the case. `lift` clears the mark of that case, and the story is served again until E, or puts in its place another case that withholds it too. `held_story` gives a moderator the story in any state.

Before the worker removes ended stories it asks `ContentCases`, which the moderation module implements, which of them a case needs, and marks those `kept`. They stay with envelope, record and manifest id, and the next rounds ask again. A story its author deletes stays in the same way if a case needs it then, marked `author_deleted`: to its author it is a deleted story, no reversal serves it again, and each round asks about it too, before its end and after it. The author reads a kept story nowhere, unless a removal withheld it: their export leaves it out and `DELETE` answers `story_not_found`. An account deletion removes it with the account's other rows. The moderation module's README says how long a case needs a story, and why the row stays here.

## The story row

`GET /stories/following` answers each account the caller follows of which `GET /stories/by-account/{account}` would serve at least one story at the same reading of the hub clock, with the id of the first story that read would serve, which is its newest live story. Accounts come newest story first, and in one second by story id, highest first (section 15 of the protocol). The caller's own stories are in it only if the caller follows itself, which the social module refuses (`cannot_follow_self`). The answer holds at most 500 accounts (`MAX_FOLLOWED_WITH_STORIES`) and no story: the app reads an account's stories by account when the person opens them, and verifies each.

Live is one rule in `src/store/read.rs`, shared by both reads: `shown` leaves out an account that a moderator closed and an organisation while its page is not public, `unended` selects the stories that are not deleted and not ended at the reading, and `servable` keeps those whose signing key acts for the account, has no revocation recorded at or before P, and is named by no hub key certificate, and for an image story whose manifest is live at the reading by the same rule. An account deletion removes its keys, so its stories fail that check from the deletion's commit on. The row reads the follow set through `FollowGraph`, the hub clock and the key standings in one snapshot, then the newest unended story of each followed account; for an account whose newest story the key check withholds, it reads the account's 50 newest as the read by account does, and takes the first that passes. So the two reads agree at one reading of the clock, but for a project: its row leaves out the caller's own stories and those of an account that one of the two blocks.

Where they can still differ, the row shows an account whose viewer finds no story, or the read answers an error, and the row is a hint the viewer checks anyway:

- Time. The two are two requests: a story can end, be deleted or be withheld between them.
- The directory's answers. The read by account also checks each story against the directory's signed key standings, read after its snapshot, and retries up to three times; the row does not read them, since it serves no story to verify. A revocation that commits between the snapshot and those answers withholds a story from the read and not from a row read in the same moment.
- A media key outside its certificate window. The read answers 503 `hub_key_unusable`; the row still lists the account.

The hub writes nothing for this route. The request log records the method, the route template and a request id, as for every route, and never the caller, an account or a story; the rate limiter keeps the caller's account in its `feed` budget, in memory, as for the feed.

## Account deletion and export

A read whose snapshot begins after the account deletion commits serves none of the account's stories, and its keys are gone, so no publication of it is accepted. The handler `stories.erase_account` of `identity.account_deleted` removes every row of the account in batches of 100, each its own transaction, so it is idempotent. A story the account published for an organisation stays without `published_by`, one that mentions it without the mention, and one that it paid for without `paid_by`.

The module adds the section `stories` to the account export (bundle format in `crates/modules/identity/README.md`): every row the module holds for the account, oldest first by P and by story id within one second:

| Kind | Data |
|---|---|
| `story` | `story_id`, `published_at` (P), `words`, a list of what the envelope says in words: its text or the description of its photo or video, then the words on the picture, `envelope` (as received), `record` (the publication record envelope), `project` or null, `for_members`, whether it is for the project's members alone, `taken_off`, whether it was taken off it, `marked_as_ad`, whether it has the hub's mark of an advertisement, `mention`, the opening of its mention, or null, and `views`; for a story that an organisation paid for `paid_by`; for an organisation also `published_by`, the member who published it, until they delete their account |
| `deleted_story` | `story_id`, `published_at` |
| `voice_story` | `story_id`, `organisation`, `published_at`: a story the account published in the name of an organisation, until its end. It says nothing about what became of it, and leaves out one that was deleted or that only a case keeps |
| `story_mention` | `story_id`, `published_at`: a story of somebody else that mentions the account, while the name stands. It says nothing about whose it is, and leaves out one that only a case keeps |

## Decisions

These are the choices of the first version. The project owner may change any of them.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Stories of an organisation whose page is not public | Served to nobody; for the owner to confirm | Serving them to its members: a read that a story of a day does not repay. Serving them to everybody: a moderator who removed the page would leave its stories up |
| Image stories | Published when the manifest is already published through the media module, with an expiry time, as fresh as the story, and holding exactly one 9:16 original. The reads serve the manifest envelope, display hints and delisted objects with the story, as the posts module does for a post with images | Publishing the manifest and the story in one request: the app sends `PUT /media/manifests/{id}` first, then `PUT /stories/{story_id}`. One-request publishing is a later change |
| Video stories | At most 60 seconds long; for the owner to confirm | The ten minutes of a post: a story is one full screen that nobody pages through, and a reader sees no length before it plays. Fifteen seconds: people would cut a clip into several stories |
| Who takes video stories | `WS_API_VIDEO_STORIES`, `off` until the operator sets it, asked for a new story alone | Taking them as soon as the hub can: every app from before would count them as stories it cannot show. Asking for a retry too: a person whose first answer was lost would hear that a published story was refused |
| What a viewer plays | The derivations beside the story in the read by account, for its video stories | A second read for each video: the page would ask again before it can show a story of the answer it just got |
| Receipt and publication time | One reading of the hub clock, under the signing key's lock | Two readings and a publication counter, as posts: stories have no feed walk to keep in order, and one reading gives the same revocation argument |
| Order | Newest first by P, then by story id, highest first | A sequence number as posts: the order within one second matters to no viewer of one account's stories |
| Size of the read | The 50 newest live stories, no pages | Pages with cursors: an account that publishes more than 50 stories a day is rare, and the cap bounds an answer the rate limit would let reach megabytes |
| What the hub keeps | The envelope, its signer, the record, P and the manifest id, until E plus at most five minutes | The publication request, which posts keep (posts section 12.2): section 10 of the stories protocol asks for a signed request, not for keeping it, and the plan asks to keep nothing of a story after its end |
| Where the opening of a mention lies | In the story's own row, so one statement takes the name out and it goes with the story's bytes | A table of mentions: a second place to clear in every path that ends a story |
| Taking a name out | 204 for every story id, whether the story mentions the caller or not | 404 for a story that does not mention them: anybody could ask which ids are stories |
| Whom a story can mention | Everybody whom no block separates from the author; for the owner to confirm | Only who follows the author: the person has the way out either way, and the author would learn from the refusal who does not follow them |
| A deleted story's row | Kept until E, without envelope, record and manifest id. While a case needs the story these stay, for moderators alone; for the owner to confirm | Letting them go with a case open: an author could end a case by deleting. Removing the row at once: the id could be published again until E. Keeping it for good: the freshness rule refuses the id from E on |
| What the export holds | Every row the module still holds, live, withheld, ended before the worker's round, or deleted, but not one kept only for a case, which would tell the author of a report. Beside the moderator's read of a case, this is the one route that serves a story after its end, to its owner alone, and section 10 of the stories protocol names it among its exceptions | Live stories only: the export has no hub clock, and the person should get every record the hub holds about them |
| Withheld and ended | A story withheld by a removal still ends at E, and a reversal after it serves nothing | Giving the author the lost hours back: the publication record is signed, and viewers read E from it |
| Signer and verification | `Signed<Story>::verify_for_publication` in ws-protocol, which shares steps 5 to 12 with the viewer's `verify_bytes` | Signing a record first and verifying it as a viewer: the hub would sign records it then throws away |
| Events | `stories.story_ended`, with the story id and its account, when the author deletes a story, in the round that finds it ended and when its project is deleted, so the social module removes its likes. A story that a case kept past its end publishes it again when no case needs it any more. `media.manifest_released` when a story with media ends, is deleted, withheld or served again, reported or not, so the media module asks who still needs its manifest | A `stories.story_published` event: nothing subscribes. The mentioned account in `stories.mention_changed`: the outbox keeps its events, and the hub would not forget the name |
| The story row's answer | Each followed account with a live story and the id of its newest one | The stories and their directory answers: the answer would grow with every followed account's stories and the hub would sign answers for stories nobody opens. Accounts alone: the app could not tell a new story from one the person opened |
| Size of the story row | One answer of at most 500 accounts, the newest first. Its work is two bounded index reads per followed account or project, of `stories_by_account` and `stories_by_project`, and the social module caps follows at 5000 | Pages with a cursor: a second parameter and a second request for a row whose end nobody scrolls to, and each page would still read every followed account, since the order needs each one's newest story. With 3000 follows, the cap is reached only when one in six posted a story within 24 hours |
| One rule of live | The read by account and the row share the query of unended stories and the key check | A second query for the row with its own conditions: the two could drift, and the row would show accounts whose viewer finds nothing |
| An account whose newest story is withheld | Read again as the read by account reads it, its 50 newest, for those accounts only | Reading the 50 newest of every followed account: up to 250000 rows for a row of at most 500. Dropping such an account: the row would miss an account the read serves |
| Directory answers in the row | Not read: the row carries no story | The read by account's retry against the directory's signed standings: it would sign key standings for every followed account on every row, to settle a race the viewer settles anyway |
| Rate limit class of the row | `feed` | A class of its own: the app reads the row with the feed, and a second budget would add a setting without a reason to differ |
| The row's order name | `newest_first`, the rule of one account's stories applied to each account's newest | A new name: it would say the same thing |
| Directory answers | The same retry rule as posts and comments, with the code copied from them | Moving it to ws-core: the three copies differ in what they check, and a shared one would need a trait for what a page holds |

## Tests

- `bins/ws-api/tests/stories.rs`, with the real identity and directory modules on a hub clock the tests set: a story served with its record and verified by a viewer that holds only the hub root key, a retry, the order, an answer with no count; the last second before E and E itself, before and after the worker's round; a deletion, by another account and twice, a deleted id refused before and after E; a key revoked in the second of a publication; every refusal of section 10 for a text story at its edge.
- `bins/ws-api/tests/stories.rs`, the row: with the real social module, an account the reader follows and one it does not, its own story, the order of two accounts and in one second, an account's newest story id, a deleted story, a newest story withheld by a revocation in its second, the last second before E and E itself, an unfollow, each checked against the read by account at the same clock; the cap; an unsigned request, a query and a body. The rate limit tests check the route's class with every other route's.
- `bins/ws-api/tests/image_stories.rs`, with the real identity, directory and media modules on hub clocks the tests set: a story with a fresh expiring 9:16 manifest is published and served with its manifest, verified by `ws_protocol::directory::DirectoryState::verify_published_story`, and the manifest cannot be deleted while the story is live; the exact freshness bounds (created at = P minus 300 refused, P minus 299 published; expires at = P refused, P plus 1 published); a story whose manifest expires before E served until that second by both reads; each of expired, lasting manifest, wrong account, unknown source, aspect mismatch and unused media refused with its code; the order (expired manifest before not normalized, bad signature before manifest mismatch); a retry after the story and manifest are deleted answers story deleted; a retry after the manifest expired answers 200; the story appears in the following list; after the story ends the manifest deletion succeeds.
- `bins/ws-api/tests/deletion.rs`: a story and a deleted story of a deleted account leave nothing in the database, and the export holds both kinds; a follower's row lists the account before its deletion and not after, and the deleted account's own request is refused.

## Not here yet

- Publishing the manifest and the story in one request: the app sends `PUT /media/manifests/{id}` first. The hub verifies the manifest against the signed request and runs the publish gate, then accepts the story.
- The app's camera.
- Video stories on the phones: the web app writes and plays them, and the phones count one as a story they cannot show.
