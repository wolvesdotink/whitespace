# ws-social

The social module: the follow graph, blocks and the likes of posts and stories. It keeps who follows whom and the two counts of each account, who blocks whom, and who likes which post or story and the total of each, in the Postgres schema `social`. The following feed, notifications and later modules build on it. The module knows an account only by the `AccountId` of a signed request or of a path. It depends on no other module crate and reads no other module's tables. It asks the identity module whether an account was deleted through `AccountStanding` of ws-core, the posts module whether a post exists and whose it is through `PublishedPosts`, and the stories module whether a story is live and whose it is through `PublishedStories`. Whether an id is of an organisation or a project and whether its page is public, it asks the modules of those through `Pages`.

The crate docs (`cargo doc -p ws-social --open`) hold the full rules. This file is the short version.

## Routes

Every route is signed. The account that acts or reads is the signer. With the query `organisation=<32 hex digits>`, the four routes of blocks act for that organisation if the signer is an admin or owner of it, and the two routes ending in `/likers` answer every member of it. Everybody else gets 404 `organisation_not_found` ([decision 0007](../../../docs/decisions/0007-organisation-voice.md#comments-likes-and-blocks)). Every answer carries `Cache-Control: no-store`.

| Route | Does | Answers |
|---|---|---|
| `PUT /social/following/{account}` | The caller follows a person, or an organisation or project whose page is public | 201 began, 200 already following, 400, 401, 404, 409, 410, 413, 422 |
| `DELETE /social/following/{account}` | The caller stops following | 204, 400, 401, 410, 413 |
| `GET /social/following/{account}` | Whether the caller follows the account | 200, 400, 401, 410, 413 |
| `GET /social/following` | The accounts the caller follows, in pages | 200, 400, 401, 410, 413 |
| `GET /social/followers` | The accounts that follow the caller, in pages | 200, 400, 401, 410, 413 |
| `DELETE /social/followers/{account}` | The caller removes one of its followers | 204, 400, 401, 410, 413 |
| `GET /social/me` | The caller's two counts | 200, 400, 401, 410, 413 |
| `GET /social/pages/{page}` | For the members of an organisation or project: how many follow it. With `organisation`, for the owners and admins of an organisation that is a member of the project | 200, 400, 401, 404, 410, 413 |
| `PUT /social/blocks/{account}` | The caller blocks the account | 201 began, 200 already blocked, 400, 401, 404, 409, 410, 413, 422 |
| `DELETE /social/blocks/{account}` | The caller lifts the block | 204, 400, 401, 404, 410, 413 |
| `GET /social/blocks/{account}` | Whether the caller blocks the account | 200, 400, 401, 404, 410, 413 |
| `GET /social/blocks` | The accounts the caller blocks, in pages | 200, 400, 401, 404, 410, 413 |
| `PUT /social/post-likes/{post_id}` | The caller likes the post | 200, 400, 401, 404, 409, 410, 413 |
| `DELETE /social/post-likes/{post_id}` | The caller takes back its like | 204, 400, 401, 410, 413 |
| `GET /social/post-likes` | Whether the caller likes each post of `post_ids` | 200, 400, 401, 410, 413 |
| `GET /social/post-likes/{post_id}/likers` | For the post's author: the total and the accounts that like it, in pages | 200, 400, 401, 404, 410, 413 |
| `PUT /social/story-likes/{story_id}` | The caller likes the live story | 200, 400, 401, 404, 409, 410, 413 |
| `DELETE /social/story-likes/{story_id}` | The caller takes back its like | 204, 400, 401, 410, 413 |
| `GET /social/story-likes` | The live stories the caller likes, in pages | 200, 400, 401, 410, 413 |
| `GET /social/story-likes/{story_id}/likers` | For the author of the live story: as for a post | 200, 400, 401, 404, 410, 413 |

Rate limit classes of `ws-api`: the three routes that change follows (`PUT` and `DELETE /social/following/{account}`, `DELETE /social/followers/{account}`) are `follow`, the two that change blocks (`PUT` and `DELETE /social/blocks/{account}`) are `block`, the four that change likes (`PUT` and `DELETE` of `/social/post-likes/{post_id}` and `/social/story-likes/{story_id}`) are `like`, and the reads are `account_read`. All are limited per client and per account. See "Rate limits" in the [root README](../../../README.md#rate-limits) for the numbers and the reasons.

Bodies:

- `PUT` and `GET /social/following/{account}`: `{"account": "<32 hex digits>", "following": true|false}`. A 201 also has `Location: /social/following/{account}`.
- `PUT` and `GET /social/blocks/{account}`: `{"account": "<32 hex digits>", "blocked": true|false}`. A 201 also has `Location: /social/blocks/{account}`.
- The lists of accounts: `{"accounts": [{"account": "<32 hex digits>"}, ...], "next_cursor": "<opaque>"|null}`. An entry of `GET /social/following` also has `"kind": "person"|"organisation"|"project"`.
- `GET /social/pages/{page}`: `{"page": "<32 hex digits>", "follower_count": n}`.
- `GET /social/me`: `{"following_count": n, "follower_count": n, "following_limit": 5000}`.
- `PUT /social/post-likes/{post_id}`: `{"post_id": "<66 hex digits>", "liked": true}`, the same for a new like and a retry.
- `GET /social/post-likes?post_ids=<id>,<id>,...`: 1 to 50 post ids, separated by commas. Answers `{"likes": [{"post_id": "…", "liked": true|false}, ...]}`, one entry per id of the request, in its order.
- `GET /social/post-likes/{post_id}/likers`: `{"post_id": "…", "total": n, "accounts": [{"account": "…"}, ...], "next_cursor": "<opaque>"|null}`, with `cursor` and `limit` as the lists of follows take them. For an organisation it takes neither, and `accounts` is empty.
- `PUT /social/story-likes/{story_id}` and `GET /social/story-likes/{story_id}/likers`: as for a post, with `story_id` in place of `post_id`.
- `GET /social/story-likes`: `{"story_ids": ["…", ...], "next_cursor": "<opaque>"|null}`, in the order of the ids, with `cursor` and no `limit`. A page before the last can be short or empty.
- No route takes a body. A body of one byte or more gets 413.

Refusals are problem details with a `code`:

| Code | Status | When |
|---|---|---|
| `malformed` | 400 | An account id in the path is not 32 lowercase hex digits, or the query has a parameter the route does not take, or one twice |
| `invalid_cursor` | 400 | `cursor` is malformed, or it is a cursor of another list |
| `invalid_limit` | 400 | `limit` is not a whole number from 1 to 100 |
| `cannot_follow_self` | 422 | `PUT /social/following/{account}` names the caller |
| `cannot_block_self` | 422 | `PUT /social/blocks/{account}` names the caller |
| `following_limit_reached` | 409 | The caller already follows 5,000 accounts |
| `follow_not_allowed` | 409 | A block between the two accounts prevents the follow |
| `like_not_allowed` | 409 | A block between the caller and the account of the post or story prevents the like |
| `block_limit_reached` | 409 | The caller already has 5,000 blocks |
| `account_deleted` | 410 | The hub deleted the caller's account, or the write names an account the hub deleted, or a follow one it closed |
| `page_not_found` | 404 | `PUT /social/following/{account}` names no person, public organisation or public project. `GET /social/pages/{page}` names no organisation or project of the caller |
| `organisation_not_found` | 404 | The query names an organisation in which the signer holds no role that may do this, or one without a voice key |
| `post_not_found` | 404 | `PUT /social/post-likes/{post_id}` names a post the hub never published, deleted, or whose account it deleted or closed. `GET /social/post-likes/{post_id}/likers` the same, or a post of another account than the caller |
| `story_not_found` | 404 | The same for a story, and for one that ended or that a moderator removed |

`post_not_found` and `story_not_found` are the codes of the posts and the stories module for what they do not serve, with the same meaning, so a client handles both the same way. `malformed` also answers a post or story id that is not 66 lowercase hex digits, and a `post_ids` that is missing, empty, longer than 50 ids or holds a malformed one.

No refusal has a `pointer` member: no route takes a body, so no body member can be at fault.

## Who sees what

Follower and following counts are visible to the account they belong to and to nobody else, and so are the lists: an account that could page through another's list could count it. One exception: whoever joins the directory of the [collaborations module](../collaborations/README.md#the-directory) shows a band of their followers there. This module answers it through `ws_core::FollowGraph`, in five steps and never as a number. A band begins up to a tenth above its round number, by a hash of the account with the key in `social.band_key`. The key stands in no log line and no answer: whoever knows it can narrow down the number by watching the band. It is never changed, because limits drawn anew would tell the number after enough months. About another account X, the caller learns exactly three facts: whether the caller follows X (`GET /social/following/{X}`), whether the caller blocks X (`GET /social/blocks/{X}`), and whether X follows the caller (its own followers list). An admin of an organisation also learns whether that blocks X. Only a follow also tells whether a person or a public page has the id X. The counts of others are that of an organisation's or a project's followers and that of the likes of an organisation's post or story, for its members and without names. An admin who blocks somebody for the organisation can see from the number of followers whether they followed. A stranger and a former member get the 404 of an id that nothing has. `tests/privacy.rs` builds two worlds that differ only in another account's graph, and checks that every route, as the other account and without a signature, answers the same in both. It takes the routes from the module's API description, so it fails when a route is added without being called. It sends every `GET` as `HEAD` too, which axum answers through the same handler. `tests/registration.rs` checks how the module registers routes and passes the router to the app. axum cannot list the routes of a built router, so the check reads the sources: routes are added only as `.routes(limited(..., routes!(...)))` in `router` in `src/routes.rs`, and `Social::routes` returns that router unchanged.

The module stores nothing about who looks at what. A read is a query and nothing else, and `tests/privacy.rs` checks that reads change no row.

### Blocks

Only the blocker reads its blocks. No route tells anyone else that a block exists, how many an account made or how many name it. The blocked account sees that its follow and, if a person blocks it, its likes ended, and a new one is refused with a code that names no reason (`follow_not_allowed`, `like_not_allowed`). No route shows the blocker's own number of blocks.

Other modules ask through `ws_core::BlockCheck`, which this module implements: which of up to a page of accounts block the caller or are blocked by it, in one query. The organisations module uses it for invitations. The comments module and the decision of an appeal ask with `lock_blocked_between`, which says who blocks whom and holds the answer until their transaction ends; no answer of a route passes on which of the two it is.

### Likes

A like is a statement the liker makes to the post's author. The liker sees its own like (`GET /social/post-likes`), and the author sees the total and who liked (`GET /social/post-likes/{post_id}/likers`). The members of an organisation see the total of its posts, and nobody sees who liked them: whoever likes a post tells its author, and not every member of an organisation, whom they do not know. The author of a post in a project that is not public learns neither once they left the project. Nobody else learns either, and nothing else learns that a pair of liker and post exists: the two tables of the module hold it, and no event, log line or metric carries it. Request logs name the route template, never the post id in the path (`bins/ws-api/src/middleware.rs`).

- For any post but the caller's own, the list route answers exactly as for a post that does not exist: 404 `post_not_found`, the same body, no header that differs. So a total cannot be read from a status, a code, a page size or a cursor.
- `GET /social/post-likes` answers `false` for a post the caller does not like, a post that does not exist and a deleted one alike.
- `PUT` tells whether a post exists, which the public `GET /posts/{post_id}` tells anyway.

All of this holds for a story as long as it is live. From its end on its author reads its likes no more either, and the rows go. A story for the members of a project alone is liked, listed and found by them alone, and for anybody else it is one that does not exist.

`tests/privacy.rs` covers it with the same two worlds as the graph: quill's post has another total and other likers in each world, moss likes it in both, and quill likes moss's post in both. Every likes route, called by moss (a liker who is not the author) and without a signature, answers the same in both worlds, and the test checks that no answer to moss holds another account's id or a total of a post that is not moss's. `bins/ws-api/tests/likes.rs` captures the hub's logs at the `TRACE` level while accounts like, take back and read, and checks that no line holds a post id or an account id, and that the outbox holds no event of a like.

## Lists

The lists of follows have one order: newest follow first. A follow that ends and begins again counts as new. There is no ranking and no suggestion. The API description states the order for both routes, as the plan's "Every list states its rule" asks.

A page holds `limit` accounts, 50 by default and 100 at most. `next_cursor` leads to the next page and is null on the last one. A walk through the pages shows each account at most once, and shows every follow that existed when the walk began and was not removed before the walk reached it. A follow that begins after the first page was read is not in the walk. Each list is ordered by a position that the account whose list it is gives out under its own row lock, so in one list positions follow the order of the commits.

A cursor is a position in the caller's own list of that kind, and nothing more. Any well-formed cursor of the right list is accepted, including one the caller made up or one taken from another account's list, and it can only move the caller through its own list: the page holds the caller's accounts below that position. A position above the newest follow gives the list from the newest, as the first page does. A cursor is refused with `invalid_cursor` only if it is malformed (not 18 lowercase hex digits, position 0, or a position above the largest the database holds) or belongs to another list. Clients must still treat a cursor as opaque, because its format may change. See "Cursors" under decisions.

What a position tells the owner of the list:

- In the following list, a position counts the follows the caller itself began, including those it ended since. That is only the caller's own actions.
- In the followers list, a position counts every follow of the caller that began up to that one, including follows that ended since, by an unfollow or a removal, and an account that followed, left and followed again. From two issued cursors, the caller can work out how many follows of it began between those positions, including follows it never saw in its list or count. It does not learn who, and it learns nothing about any other account's graph.

Under the rule that an account sees its own followers, this is about the caller's own followers, and each of those follows was in its list while it lasted. So it does not break the rule. It is still more than the list and the count show at one moment, and the [notifications](../notifications/README.md) made from `social.followed` tell the account about new followers anyway.

The blocks of an account are a list with the same paging, newest block first. The likes of a post are another: newest like first, with a position per post given out under the post's row lock. The cursors of each list have a tag of their own, and every other list refuses them. A like taken back and given again counts as new. A position counts every like of the post that began up to it, including likes taken back since, so two cursors show the author how many likes of its post began between them. That is about the author's own post, whose likes the author sees anyway.

## Decisions

These are the rules and defaults of the first version. The project owner may change any of them.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Following oneself | Refused with `cannot_follow_self` (422). `DELETE` and `GET` for oneself answer as for any account the caller does not follow | Accepting it: a follow of oneself means nothing and would count |
| Whom one can follow | A person, and an organisation or a project whose page is public, which `ws_core::Pages` answers. The kind is stored with the follow. While the hub has no `VoicesOpen`, no organisation. Any id can be blocked | Any id, as before: a follow would tell nothing about a page, but would stand for one nobody may see |
| A page that is not public | A follow of it gets the 404 of an id that nothing has, before the module looks at blocks, the limit or an earlier follow | A code of its own, or 200 for someone who follows it: it would tell a stranger that the page exists |
| A followed page that stops being public | The follow stays, and the lists, `GET /social/following/{account}` and the caller's count leave it out until the page is public again. It still counts for the page's members and towards the limit, `DELETE` ends it, and the export holds it | Removing it: an organisation that changes its website would lose its followers. Showing it: the reader would see that a page they may not read still exists |
| A followed page that ends | The event of its end removes its follows. Until then the reads leave it out | Asking on each read alone: the rows would stay for good |
| A follow from before the kind was stored | It counts as one of the organisation or project that has its id, and else as one of a person. While the hub has no `ws_core::Pages` of a kind, it counts such a page as a person too: organisations until `VoicesOpen` | Filling the kind in a migration: it would have to read other modules' tables. Removing it: the person asked to follow that id |
| Followers of a page | Every member reads the number, in any role, and nobody the names | The names too: they would reach many people whom the follower did not choose |
| A follow of a deleted account | Refused with `account_deleted` (410). The hub's deletion status is public anyway (`GET /identity/accounts/{account}/deletion`), so the answer tells nothing new | Answering as for any account: the edge would land after the deletion and keep the deleted account's id |
| A closed account | A follow of it and a like of its posts are refused as for a deleted account. The lists and the counts keep it, because a reversal must bring the follow back and the reader must be able to unfollow | Hiding its rows: a filter in the query of each page |
| Ending a follow with a deleted account | 204 and no change, no event: the deletion handler removes the edge | Removing it in the request: the handler does it anyway, and an event would name the deleted account again |
| Follow limit | 5,000 accounts per follower, `following_limit_reached` (409) above it. Following an account the caller already follows succeeds at the limit | No limit: one account could store as many rows as it likes |
| Removing a follower | The follower may follow again at once. To stop it, block the account | A removal that also blocks: the two are separate actions with separate events |
| Status of a follow | 201 when it began, 200 when it existed | 204 for both: the caller could not tell whether it changed anything |
| Status of `GET /social/following/{account}` | 200 with `following` true or false | 404 when not following: it would read as "no such account", which the module cannot know |
| Query parameters | 400 for a value that does not parse or is out of range, with its own code | 422: a query is part of the request's syntax, not a field with a rule |
| Page size | 50 by default, 100 at most | |
| When a follow began | Not shown, and not stored | A time per follow: no feature needs it yet, it is more data about people, and it would need a module clock. The outbox records when each event happened, for notifications |
| Counts | Stored on the account's row and changed with the edge, in the same transaction, under the same locks | Counting rows on every read: the cost grows with the count, and an account can have millions of followers |
| Cursors | A plain position in the caller's own list with the list's tag. Any well-formed one is accepted, whoever made it. It can only address the caller's own list, which the caller may read anyway | An authenticated or encrypted cursor bound to the caller: it would refuse made-up cursors but protect nothing, since positions are per list and a cursor reads only the caller's own list, and it would need a secret key and its management |
| Order of a list | A position per list, given out by the account whose list it is | A global sequence: gaps between the positions in a caller's own list would show how many follows happened elsewhere in the meantime |
| Body | None is read: any body gets 413 | Reading and ignoring it: the module would read input it does not need |
| Owner of likes | This module, next to the follow graph: both are statements of one account about another's work or person, read by their owner only, with the same paging | A module `likes` of its own: a second copy of the paging, the standing checks and the erasure in batches, for two tables. A column of the posts module: the posts module would hold who liked, and every like would wait for the publication counter's neighbours |
| How the module learns about posts | Both: `PublishedPosts` of ws-core inside the like's transaction, which locks the post id shared and gives the post's account, and the event `posts.post_deleted`, whose handler removes the post's likes | Events alone, keeping a copy of the posts from `posts.post_published`: a like could pass the copy after the post was deleted and before its event was handled, and land for good. The trait alone: the likes of a deleted post would stay in the tables |
| The window between a post's deletion and its event | Every read asks `PublishedPosts` and leaves the post out: `GET /social/post-likes` answers `false`, the author's list 404. A like waits for a deletion in progress and then gets 404. The rows stay until the handler removes them | Removing the likes in the deletion's transaction: the posts module would write this module's tables |
| A post's account | Stored on the post's row in `liked_posts` when the first like inserts it. A post id names one post, and its account never changes, so the copy cannot drift. It lets the erasure of an author remove the likes of its posts after the posts module has removed the posts | Asking the posts module at erasure: its own handler may have removed the posts already, and an account deletion publishes no `posts.post_deleted` |
| A like of a post that does not exist, was deleted, or whose account was deleted | 404 `post_not_found`, one answer for the three | 410 for a deleted account's post: it would tell the liker which of the three it is, for nothing |
| Liking one's own post | Allowed, and counted | Refusing it with a code of its own: the total is the author's alone to see, so a like of one's own post misleads nobody, and a refusal is a code clients must handle |
| Withheld posts | A post whose signing key was revoked at or before its receipt can still be liked: `PublishedPosts` answers whether a post is published and not deleted, not whether the hub serves it now | Asking the key directory in the like's transaction: a like would read and lock device keys for a case that a viewer cannot reach, since such a post is served to nobody |
| What a like stores | A row per liker and post, with the position that orders the post's list. A row per post, with its account, the total and the last position | A time per like: no feature needs it, and it is more data about people. |
| Likes of stories | In the tables of the likes of posts, with a column that says which are of stories. A content id names a post or a story and never both, so the locks, the totals, the paging, the blocks, the erasure and the export are the same statements for both. The tables keep their names, although `post_id` can hold a story id, so a process of the version before works on while the hub upgrades | Tables of their own, each query and handler twice: two places to keep right for one rule |
| Routes of the likes of stories | Of their own. Each kind has its own list and code, and no route answers for the other kind | One route for any content id: a client could not tell which of the two is missing |
| How a viewer learns which stories the caller likes | `GET /social/story-likes`, all of them in pages: at most those of one day | A question about single stories, as for posts: the hub would learn which stories a person opens, which the plan leaves on the phone |
| The end of a story | Its likes go with it, for everyone at once, by `PublishedStories`, and from the tables by `stories.story_ended` | Keeping the total for the author: the table would hold a statement about something nobody can look at any more |
| Answer of a like | 200 with `{"post_id", "liked": true}`, for a new like and a retry alike | 201 and 200 as follows have: a client must treat both as success, and the difference tells it nothing it acts on |
| Answer of an unlike | 204, whether or not the caller liked the post, and whether or not the post exists | 404 for a post that is gone: a retry of an unlike after a deletion must not fail |
| The caller's likes for a page of posts | A batch read of this module, `GET /social/post-likes?post_ids=…`, up to 50 ids, the most a page of posts holds | A field of the posts module's `PostView` filled through a ws-core trait: the post reads are unsigned and public, and a per-caller field would make the feed and the creator's list signed, and put the liker's state into a shape that is otherwise the same for everyone |
| Total | Stored on the post's row and changed with the like, under the same lock | Counting rows on every read: the cost grows with the likes of a post |
| How many likes an account may give | No limit but the rate limit, `like`: 120, then one every 5 seconds | A limit like the follow limit: a like is not shown to anyone but its author, so many likes cost only rows, and the rate limit bounds those |
| What a blocked follow answers | 409 `follow_not_allowed` with "This account cannot follow that account.", the same for both directions: it does not say who blocked whom, or that a block is the reason | The limit's code (`following_limit_reached`): hides nothing and makes a client say something false. A code that names the block: tells a hostile person more than the refusal has to |
| What a block does to the likes between the two | It removes them in its transaction, in both directions, and refuses new ones. A lift does not bring them back, as it does not bring back the follows. A block for an organisation keeps the old ones, or an admin could read from the total whether a named person likes a post | Leaving them, and the app hiding them in the author's list: the total would not match the list, and the person would keep meeting the account they blocked |
| Whether the blocker can follow the blocked | Neither side can follow while the block stands. A block means "I do not want this account near me", and a follow from the blocker would contradict that | Allowing the blocker to follow: it surprises because the blocker asked for distance |
| Block limit | 5,000 blocks per account, the same as the follow limit, `block_limit_reached` (409) above it | No limit: one account could store as many rows as it likes |
| Rate limit class of blocks | `block`, a class of its own: the class says what a suspended account may do, and it may protect itself but not follow | `follow`, which would close blocking to a suspended account |

## Concurrency

Every write runs at `READ COMMITTED`. It first takes shared locks on the standing of both its accounts (`ws_core::AccountStanding`, which an account deletion locks exclusively), and a follow of an organisation or project one on its page, a block or a lift for an organisation also one on the caller's standing and the organisation's row, then exactly two locks of this module: the rows of its two accounts in `accounts`, the smaller account id first. A block then locks the posts whose likes it removes, as described under likes below. A follow or a block inserts a missing row just before it locks it. The edge, the block and the counts change only while both locks are held, and every writer holds both rows, so the statements on the edge or the block never wait. So no two writes wait for each other in a cycle: each waits only for the row of a larger id than any row it holds.

The limit is read from the follower's locked row, so two follows of one account at once never pass it together. The counts change in the same transaction as the edge, so they never drift from the rows.

A popular account's row is locked by every follow of it, one after the other. That is the cost of exact counts and of the lock order. If it ever limits throughput, the follower count can move to several rows per account that are summed on read.

A like takes, in this order: the post id's lock, shared, through `PublishedPosts::lock_post` (the posts module's deletion and publication take it exclusively); the shared locks on the standing of the liker and of the post's account; then the post's row in `liked_posts`, inserted just before it is locked if it is missing. The like and the total change only while the row is held, so two likes of one account never add two rows, and a like and an unlike of one account end as the one that took the row later. An unlike takes the liker's standing, then the post's row. Between the standings and the post's row, a like also takes the rows of `accounts` of the liker and the post's account, shared: a block between the two takes them exclusively, so a block that commits first refuses the like, and one that commits later removes it. A block takes the rows of `liked_posts` after those of `accounts` too, in ascending post id order. The handlers lock only rows of `liked_posts`, in ascending post id order. No transaction of this module holds a row and then waits for a post id lock or a standing, so likes and follows cannot wait for each other in a cycle. A like of a story takes the story's row, shared, through `PublishedStories::lock_live`, in place of the post id's lock.

`src/store.rs` explains each step, gives the lock order of every transaction and argues why no edge and no like lands after an account deletion, and no like after its post's deletion. `src/tests/concurrency.rs` and `src/tests/deletion.rs` test the races with hooks and observed lock waits, never with sleeps.

## Events

Each change publishes exactly one event through the outbox, in the same transaction. A block that also ends follows publishes the unfollow and follower-removed events in the same transaction as the block event. A request that changes nothing, a refused one and a failed one publish nothing. Each payload names the two accounts and nothing else, as 32 lowercase hex digits:

| Topic | Who acted | Payload |
|---|---|---|
| `social.followed` | the follower | `{"follower": "…", "followee": "…"}` |
| `social.unfollowed` | the follower | `{"follower": "…", "followee": "…"}` |
| `social.follower_removed` | the followee | `{"follower": "…", "followee": "…"}` |
| `social.blocked` | the blocker | `{"blocker": "…", "blocked": "…"}` |
| `social.unblocked` | the blocker | `{"blocker": "…", "blocked": "…"}` |

A like and an unlike publish nothing: nothing consumes them yet, and an event would carry the pair of liker and post into the outbox.

The module subscribes to four events, and no handler publishes anything:

| Topic | Handler | Does |
|---|---|---|
| `identity.account_deleted` | `social.erase_account` | Removes the account's blocks and follows, its likes and the likes of its posts and stories, see below |
| `projects.deleted` | `social.erase_project` | Removes the follows of the project and the blocks of its id, as for an account |
| `posts.post_deleted` | `social.remove_post_likes` | Removes every like of the post, in batches of 100, and the post's row |
| `stories.story_ended` | `social.remove_story_likes` | The same for a story |

## Account deletion

From the moment the hub accepts a deletion, every route leaves the deleted account out: lists skip it, and `GET /social/following/{account}` and `GET /social/blocks/{account}` answer `false` for it. Requests signed by a deleted account's former devices normally receive 401 `wrong_signer`; a request already authenticated can receive 410 `account_deleted` from a subsequent standing check. The page size and continuation cursor are determined by follows whose other account is visible in the read snapshot. Until the handler below has run, the counts of other accounts still include their follows with the deleted account.

The handler `social.erase_account` first removes every block of and naming the deleted account, in batches, taking the block count from the other end. Then it removes every follow of and to the deleted account, takes each from the counts at its other end, and then removes the account's row. Blocks go first because the foreign keys from blocks to accounts must be gone before the account row is deleted. It works in batches of 100 accounts at the other end, each batch its own transaction, so a large graph never holds many locks for long. A batch that finds the account's row gone ends at once, so the handler is idempotent, and after a crash the next delivery goes on where the last committed batch stopped.

Then it removes the likes the account gave, in batches of 100, each taking its like from its post's total, and then every like of the account's posts with their rows, as the handler of `posts.post_deleted` does for one post. It finds the account's posts by the account stored on each post's row in `liked_posts`. Each batch only deletes, so this part is idempotent too. The module keeps nothing about the deleted account.

From the moment the hub accepts the deletion, a like by the account gets 410 and a like of its posts 404, and the reads leave both out: `GET /social/post-likes` answers `false` for the account's posts, and the author's list skips the account. Until the handler has run, the total of another account's post still counts the deleted account's like. A like in flight at the deletion holds the shared lock on the standing, so the deletion waits for it, and the handler, which runs after the deletion, removes it. `src/tests/likes.rs` tests both, for the liker and for the author.

A post's likes leave with the post: `posts.post_deleted` is published in the transaction that deletes the post, and a like in flight holds the post id's lock, so it commits before the deletion and the handler sees it, or it waits and gets 404. No like of the post can be added after the deletion, because the hub never publishes a deleted post id again. The likes of a story leave with `stories.story_ended` in the same way.

## Account export

The module adds the section `social` to the account export of the identity module (bundle format in `crates/modules/identity/README.md`):

| Kind | Data |
|---|---|
| `following` (one per person or page the account follows, newest follow first) | `account`: 32 lowercase hex digits. `kind`: `person`, `organisation` or `project`, also while the page is not public. Missing for a follow from before the kind was stored |
| `follower` (one per account that follows the account, newest follow first) | `account`: 32 lowercase hex digits |
| `block` (one per account the account blocks, newest block first) | `account`: 32 lowercase hex digits |
| `post_like` (one per post the account likes, in the order of the post ids) | `post_id`: 66 lowercase hex digits |
| `like_received` (one per like of a post of the account that is not in a private project the account left, by post id and in each post newest like first) | `post_id`, `account`: the account that likes the post |
| `followers` (one, for an organisation in place of `follower`) | `total` |
| `likes_received` (one per liked post, with the same exception, for an organisation in place of `like_received`) | `post_id`, `total` |
| `story_like`, `story_like_received`, `story_likes_received` | The same for stories, with `story_id` |

Deleted accounts are left out, also before the deletion handler has run. For a person the counts and totals are not exported: they are the numbers of the records. An organisation's export has them in place of the names, as its members read them. The export holds the blocks the account made and not who blocked it. A like of a post that its account deleted is in the export of the liker and of the author until the handler of `posts.post_deleted` has run: the export holds what the hub holds.

The likes an account's posts received are in its export. The author can read them through the API while the post exists, as it reads its followers, which are exported too, and the export is the way to keep what the hub shows an account about itself. The likes are also in each liker's export, as `post_like`.

## Tests

- `tests/routes.rs`: every route, every refusal code, idempotence, the limit at its edge, page sizes at their bounds, and walks while the lists change.
- `tests/privacy.rs`: the two-world test of every route, and that reads store nothing.
- `tests/registration.rs`: how the module registers routes and passes the router to the app.
- `tests/outbox.rs`: one event per change, none for a request that changes nothing or is refused.
- `tests/deletion.rs`: what a deleted account looks like before and after its handler, the handler across several batches, and the export with its page edge.
- `src/tests/deletion.rs`: a follow in flight at the deletion, writes that wait for the deletion, two erasures at once, and a handler stopped between batches.
- `tests/blocks.rs`: what a block does to the follows and the counts, the blocker's list, lifting, both twice, the deletion of an account that blocks and is blocked, the export and the events.
- `tests/pages.rs`: follows of organisations and projects while their pages are public and while they are not, and who reads how many follow one.
- `tests/graph.rs`: the traits other modules ask, `FollowGraph` and `BlockCheck`.
- `src/tests/concurrency.rs`: the limit under concurrent follows, opposite follows and removals without deadlock, counts equal to rows after a concurrent mix, an event that commits with its change or not at all, and a follow in flight at a block that never stands beside it.
- `bins/ws-api/tests/social.rs`: the routes with real signatures, including the signed query and a path that is not UTF-8, which gets `malformed` only after the signature check.
- `tests/likes.rs`: liking and taking back twice, every refusal, a page of posts in one request, the author's walk with likes that come and go, a stranger and a liker who is not the author, a deleted post with more likes than one batch, a deleted liker and a deleted author, the export of both kinds across their pages, and every order of up to four like and unlike calls of two accounts, each ending in the state of each account's last call.
- `src/tests/likes.rs`: two likes at once, a like against an unlike in both orders, a like in flight when its post, its author or its liker is deleted, a like that waits for its post's deletion, and the removal of a post's likes committing each batch.
- `bins/ws-api/tests/likes.rs`: the likes routes with real signatures and the real posts module, a post deleted through its route and the handler that follows, and the logs and the outbox searched for the pair of liker and post.

## Not here yet

- Keeping the blocker's posts from the blocked account. They are public and served without a signature, so a block cannot do that.
- Blocking by a moderator.
- Muting.
- View counts and notifications of likes.
