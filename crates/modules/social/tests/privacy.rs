//! Nobody learns anything about another account's graph or likes beyond
//! what the plan allows: whether the caller follows X, whether X follows
//! the caller, whether the caller likes a post, and who likes the caller's
//! own posts and stories.
//!
//! The test builds two worlds that are the same from moss's side and
//! differ everywhere else in quill's graph: whom quill follows, who
//! follows quill, both of quill's counts, and whether quill is at the
//! follow limit. They differ in the likes of quill's post too: its total
//! and who likes it, though moss likes it in both, and in the likes quill
//! gives. In both worlds quill follows moss and likes moss's post, so moss
//! is entitled to see quill in its followers list and in the likes of its
//! post. Moss's own graph, its own likes, the likes of its post, the order
//! of its lists and their positions are the same in both. The test asserts all of
//! that before it compares, so an edit of the worlds cannot make them the
//! same where they must differ. Then moss, and a caller without a
//! signature, go through every route of the module with the same
//! requests, writes included. Every answer must be exactly the same in
//! both worlds: status, headers and body. An answer that told moss
//! anything about quill's graph or the likes of quill's post would
//! differ. So no answer of a likes route, to a liker who is not the author
//! or to a stranger, holds a count or another account's like.
//!
//! The routes come from the module's API description. The test fails if
//! the module has a route that the script below does not call.
//! `tests/registration.rs` checks how the module registers routes and
//! passes the router to the app. axum answers `HEAD` through the handler
//! of `GET` without `HEAD` being in the description, so the script sends
//! every `GET` as `HEAD` too.

use crate::common;

use std::collections::BTreeSet;

use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_protocol::{AccountId, ContentId};

const QUILL: u8 = 1;
const MOSS: u8 = 2;
/// An account quill follows in one world, and that follows quill in the
/// other.
const WREN: u8 = 3;
/// Moss's other follower, the same in both worlds.
const FERN: u8 = 4;
/// An account that follows quill in the second world only.
const ROOK: u8 = 5;
/// An account quill blocks in both worlds.
const LARK: u8 = 6;
/// An account quill blocks in the second world only.
const DOVE: u8 = 7;
/// An id that no account in either world uses.
const NOBODY: u8 = 0x99;

/// Quill's post, which moss likes in both worlds.
fn quills_post() -> ContentId {
    post(1)
}

/// Moss's post, which quill likes in both worlds.
fn mosss_post() -> ContentId {
    post(2)
}

/// Quill's story, which moss likes in both worlds, and wren in the second.
fn quills_story() -> ContentId {
    story(1)
}

/// Moss's story, which quill likes in both worlds.
fn mosss_story() -> ContentId {
    story(2)
}

/// Wren's post, which quill likes in the second world only.
fn wrens_post() -> ContentId {
    post(3)
}

/// A post quill deleted, which moss liked.
fn deleted_post() -> ContentId {
    post(4)
}

/// A post id the hub never published.
fn unknown_post() -> ContentId {
    post(0x99)
}

/// Quill's graph in the world `which`. Moss's side is the same in both:
/// quill and fern follow moss, and moss follows nobody.
async fn build(site: &Site, which: u8) {
    let (quill, moss, wren, fern) = (account(QUILL), account(MOSS), account(WREN), account(FERN));
    for (post, author) in [
        (quills_post(), quill),
        (mosss_post(), moss),
        (wrens_post(), wren),
        (deleted_post(), quill),
    ] {
        TestPosts::publish(&site.pool, post, author).await;
    }
    for (story, author) in [(quills_story(), quill), (mosss_story(), moss)] {
        TestStories::publish(&site.pool, story, author).await;
    }
    for (liker, story) in [(moss, quills_story()), (quill, mosss_story())] {
        let reply = site.like_story(liker, story).await;
        reply.assert_status(StatusCode::OK);
    }
    site.follow(fern, moss)
        .await
        .assert_status(StatusCode::CREATED);
    site.like(moss, deleted_post())
        .await
        .assert_status(StatusCode::OK);
    TestPosts::delete(&site.pool, deleted_post()).await;
    match which {
        1 => {
            site.like(moss, quills_post())
                .await
                .assert_status(StatusCode::OK);
            site.like(quill, mosss_post())
                .await
                .assert_status(StatusCode::OK);
            site.follow(quill, wren)
                .await
                .assert_status(StatusCode::CREATED);
            site.follow(quill, moss)
                .await
                .assert_status(StatusCode::CREATED);
            site.follow(fern, quill)
                .await
                .assert_status(StatusCode::CREATED);
            // Quill blocks lark alone in this world.
            site.block(quill, account(LARK))
                .await
                .assert_status(StatusCode::CREATED);
        }
        _ => {
            // Quill's post has three more likes, before and after moss's,
            // and quill likes wren's post too.
            site.like(wren, quills_post())
                .await
                .assert_status(StatusCode::OK);
            site.like(moss, quills_post())
                .await
                .assert_status(StatusCode::OK);
            site.like(account(ROOK), quills_post())
                .await
                .assert_status(StatusCode::OK);
            site.like(quill, quills_post())
                .await
                .assert_status(StatusCode::OK);
            site.like(quill, wrens_post())
                .await
                .assert_status(StatusCode::OK);
            site.like(quill, mosss_post())
                .await
                .assert_status(StatusCode::OK);
            let reply = site.like_story(wren, quills_story()).await;
            reply.assert_status(StatusCode::OK);
            // Quill is at the follow limit, followed by wren and rook, and
            // follows moss last.
            site.fill_following(quill, ws_social::FOLLOWING_LIMIT - 1)
                .await;
            site.follow(wren, quill)
                .await
                .assert_status(StatusCode::CREATED);
            site.follow(account(ROOK), quill)
                .await
                .assert_status(StatusCode::CREATED);
            site.follow(quill, moss)
                .await
                .assert_status(StatusCode::CREATED);
            site.follow(wren, fern)
                .await
                .assert_status(StatusCode::CREATED);
            // Quill blocks dove and lark in this world.
            site.block(quill, account(DOVE))
                .await
                .assert_status(StatusCode::CREATED);
            site.block(quill, account(LARK))
                .await
                .assert_status(StatusCode::CREATED);
        }
    }
}

/// The requests for one route of the module, by its path in the API
/// description: each method and the concrete paths to call.
fn requests(template: &str, method: &str) -> Option<Vec<String>> {
    let others = [
        id(account(QUILL)),
        id(account(MOSS)),
        id(account(WREN)),
        id(account(FERN)),
        id(account(ROOK)),
        id(account(LARK)),
        id(account(DOVE)),
        id(account(NOBODY)),
        "not-an-id".to_owned(),
    ];
    let lists = |path: &str| {
        [
            "",
            "?limit=1",
            "?limit=100",
            "?limit=0",
            "?cursor=nope",
            "?sort=followers",
        ]
        .map(|query| format!("{path}{query}"))
        .to_vec()
    };
    let with_account = |prefix: &str| {
        others
            .iter()
            .map(|other| format!("{prefix}/{other}"))
            .collect()
    };
    let posts = [
        quills_post().to_text(),
        mosss_post().to_text(),
        wrens_post().to_text(),
        deleted_post().to_text(),
        unknown_post().to_text(),
        "not-a-post".to_owned(),
    ];
    let stories = [
        quills_story().to_text(),
        mosss_story().to_text(),
        story(99).to_text(),
        "not-a-story".to_owned(),
    ];
    let with_ids = |prefix: &str, ids: &[String], suffix: &str| {
        ids.iter()
            .map(|id| format!("{prefix}/{id}{suffix}"))
            .collect::<Vec<_>>()
    };
    let with_post = |prefix: &str, suffix: &str| with_ids(prefix, &posts, suffix);
    let with_story = |suffix: &str| with_ids("/social/story-likes", &stories, suffix);
    match (method, template) {
        ("put" | "delete", "/social/post-likes/{post_id}") => {
            Some(with_post("/social/post-likes", ""))
        }
        ("get", "/social/post-likes") => Some(vec![
            format!("/social/post-likes?post_ids={}", posts[..5].join(",")),
            format!("/social/post-likes?post_ids={}", posts[0]),
            "/social/post-likes".to_owned(),
            "/social/post-likes?post_ids=nope".to_owned(),
        ]),
        ("get", "/social/post-likes/{post_id}/likers") => Some(
            with_post("/social/post-likes", "/likers")
                .iter()
                .flat_map(|path| lists(path))
                .collect(),
        ),
        ("put" | "delete", "/social/story-likes/{story_id}") => Some(with_story("")),
        ("get", "/social/story-likes") => Some(lists("/social/story-likes")),
        ("get", "/social/story-likes/{story_id}/likers") => Some(
            with_story("/likers")
                .iter()
                .flat_map(|path| lists(path))
                .collect(),
        ),
        ("get" | "put" | "delete", "/social/following/{account}") => {
            Some(with_account("/social/following"))
        }
        ("delete", "/social/followers/{account}") => Some(with_account("/social/followers")),
        ("get", "/social/following") => Some(lists("/social/following")),
        ("get", "/social/followers") => Some(lists("/social/followers")),
        ("get", "/social/pages/{page}") => Some(with_account("/social/pages")),
        ("get", "/social/me") => Some(vec!["/social/me".to_owned()]),
        ("get" | "put" | "delete", "/social/blocks/{account}") => {
            Some(with_account("/social/blocks"))
        }
        ("get", "/social/blocks") => Some(lists("/social/blocks")),
        _ => None,
    }
}

/// The order in which the script calls the methods: reads, then the
/// writes, then the reads again to see what the writes did. The first
/// `put` pass makes no block, so the `delete` pass after it ends live
/// follows; the last `put` pass blocks too, which ends the follows it
/// made, and the passes after it lift the blocks and read once more.
const ORDER: [&str; 7] = ["get", "put", "delete", "get", "put", "delete", "get"];

/// The index in [`ORDER`] of the `put` pass that makes no block.
const PUT_WITHOUT_BLOCKS: usize = 1;

/// Every route of the module as (path, method), from its API description.
fn routes(site: &Site) -> BTreeSet<(String, String)> {
    let doc = serde_json::to_value(&site.openapi).unwrap_or_else(|err| panic!("{err}"));
    let paths = doc["paths"]
        .as_object()
        .unwrap_or_else(|| panic!("no paths: {doc:#}"));
    let mut routes = BTreeSet::new();
    for (path, item) in paths {
        for method in item.as_object().into_iter().flatten().map(|(m, _)| m) {
            if [
                "get", "put", "post", "delete", "patch", "head", "options", "trace",
            ]
            .contains(&method.as_str())
            {
                routes.insert((path.clone(), method.clone()));
            }
        }
    }
    routes
}

/// Runs the script as `caller` and returns every request with its answer,
/// following each list's `next_cursor` for one more page.
async fn script(
    site: &Site,
    routes: &BTreeSet<(String, String)>,
    caller: Option<AccountId>,
) -> Vec<(String, Reply)> {
    let mut out = Vec::new();
    // Before any `PUT`: taking back a like the caller never gave answers
    // the same whether or not somebody else likes the post. Nobody likes
    // wren's post in the first world, and quill does in the second.
    let never_liked = format!("/social/post-likes/{}", wrens_post().to_text());
    let reply = site.call("DELETE", &never_liked, caller).await;
    out.push((format!("delete {never_liked} before any put"), reply));
    for (pass, method) in ORDER.into_iter().enumerate() {
        // Sort follow routes before block routes within a put pass, so
        // the follows succeed before blocks prevent them.
        let mut templates: Vec<_> = routes
            .iter()
            .filter(|(t, m)| m == method && !(pass == PUT_WITHOUT_BLOCKS && t.contains("/blocks")))
            .map(|(t, _)| t.as_str())
            .collect();
        if method == "put" {
            templates.sort_by(|a, b| {
                let rank = |t: &str| -> u8 {
                    if t.contains("/following") {
                        0
                    } else if t.contains("-likes") {
                        1
                    } else {
                        2
                    }
                };
                rank(a).cmp(&rank(b)).then(a.cmp(b))
            });
        }
        for template in &templates {
            let paths = requests(template, method)
                .unwrap_or_else(|| panic!("the privacy script does not call {method} {template}"));
            for path in paths {
                let reply = site.call(&method.to_uppercase(), &path, caller).await;
                let next = reply.next_cursor().map(|cursor| {
                    format!(
                        "{}?limit=1&cursor={cursor}",
                        path.split('?').next().unwrap_or_default()
                    )
                });
                let mut answered = vec![(path, reply)];
                // Only a list read with `GET` gives a cursor.
                if let Some(next) = next {
                    let reply = site.call("GET", &next, caller).await;
                    answered.push((next, reply));
                }
                for (path, reply) in answered {
                    out.push((format!("{method} {path}"), reply));
                    if method == "get" {
                        // The same handler answers, and axum keeps the
                        // status and the headers, the length of the body
                        // included.
                        let reply = site.call("HEAD", &path, caller).await;
                        out.push((format!("head {path}"), reply));
                    }
                }
            }
        }
    }
    out
}

/// What an account's own routes show of its graph and its likes: its
/// counts, its following list and its followers list, each walked to the
/// end, its blocks, the likes of its post and of its story, and which posts
/// and stories it likes.
#[derive(Debug, PartialEq)]
struct Graph {
    following_count: u64,
    follower_count: u64,
    following: Vec<String>,
    followers: Vec<String>,
    blocks: Vec<String>,
    likes_of_own_post: (u64, Vec<String>),
    likes: Vec<bool>,
    likes_of_own_story: Value,
    liked_stories: Value,
}

async fn graph(
    site: &Site,
    account: AccountId,
    own_post: ContentId,
    own_story: ContentId,
) -> Graph {
    let (following_count, follower_count) = site.counts(account).await;
    Graph {
        following_count,
        follower_count,
        following: site.walk(account, false, 100).await,
        followers: site.walk(account, true, 100).await,
        blocks: site.walk_blocks(account, 100).await,
        likes_of_own_post: site.walk_likers(account, own_post, 100).await,
        likes: site
            .liked(
                account,
                &[quills_post(), mosss_post(), wrens_post(), deleted_post()],
            )
            .await,
        likes_of_own_story: site.story_likers(account, own_story).await.body,
        liked_stories: site.liked_stories(account).await,
    }
}

/// The rows of `account` as stored: its account row, and every follow from
/// or to it with the position that orders its own list.
async fn stored(
    site: &Site,
    account: AccountId,
) -> (Vec<(i32, i64, i64, i64)>, Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let row = sqlx::query_as(
        "SELECT following_count, follower_count, following_issued, follower_issued
         FROM social.accounts WHERE account = $1",
    )
    .bind(account.as_bytes().to_vec())
    .fetch_all(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let follows: Vec<(Vec<u8>, Vec<u8>, i64, i64)> = sqlx::query_as(
        "SELECT follower, followee, following_position, follower_position
         FROM social.follows WHERE follower = $1 OR followee = $1
         ORDER BY follower, followee",
    )
    .bind(account.as_bytes().to_vec())
    .fetch_all(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    // The position that orders moss's own list, with the other account.
    // The position in the other account's list is not moss's to see.
    let own = follows
        .into_iter()
        .map(
            |(follower, followee, following_position, follower_position)| {
                if follower == account.as_bytes() {
                    [
                        b"following ".to_vec(),
                        followee,
                        following_position.to_be_bytes().to_vec(),
                    ]
                    .concat()
                } else {
                    [
                        b"follower ".to_vec(),
                        follower,
                        follower_position.to_be_bytes().to_vec(),
                    ]
                    .concat()
                }
            },
        )
        .collect();
    // The likes of moss's post with their positions, and the posts moss
    // likes. The position of moss's like in another post's list is not
    // moss's to see.
    let likes: Vec<(Vec<u8>, Vec<u8>, i64)> = sqlx::query_as(
        "SELECT l.post_id, l.liker, l.position
         FROM social.post_likes l JOIN social.liked_posts p ON p.post_id = l.post_id
         WHERE p.author = $1 OR l.liker = $1
         ORDER BY l.post_id, l.liker",
    )
    .bind(account.as_bytes().to_vec())
    .fetch_all(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let likes = likes
        .into_iter()
        .map(|(post, liker, position)| {
            if post == mosss_post().to_bytes() {
                [post, liker, position.to_be_bytes().to_vec()].concat()
            } else {
                [post, liker].concat()
            }
        })
        .collect();
    (row, own, likes)
}

/// Empties the module's tables and the outbox, so the next world starts
/// from nothing.
async fn reset(site: &Site) {
    sqlx::query(
        "TRUNCATE social.follows, social.blocks, social.accounts, social.post_likes,
                  social.liked_posts, test_posts.posts, test_stories.stories,
                  ws_core.events CASCADE",
    )
    .execute(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
}

#[sqlx::test(migrations = false)]
async fn no_answer_tells_moss_or_a_stranger_anything_about_quills_graph(pool: PgPool) {
    let site = Site::start(pool).await;
    let routes = routes(&site);
    // Every route the module has is in the script.
    for (template, method) in &routes {
        assert!(
            requests(template, method).is_some(),
            "{method} {template} is not in the privacy script"
        );
    }
    assert_eq!(routes.len(), 20, "{routes:?}");

    let mut worlds = Vec::new();
    let mut quill_has = Vec::new();
    let mut moss_has = Vec::new();
    for which in [1, 2] {
        reset(&site).await;
        build(&site, which).await;
        quill_has.push(graph(&site, account(QUILL), quills_post(), quills_story()).await);
        moss_has.push((
            graph(&site, account(MOSS), mosss_post(), mosss_story()).await,
            stored(&site, account(MOSS)).await,
        ));
        let moss = script(&site, &routes, Some(account(MOSS))).await;
        let stranger = script(&site, &routes, None).await;
        worlds.push((moss, stranger));
    }

    // The worlds differ in each of quill's counts and lists, where moss
    // must not look, and are the same in moss's own graph and positions.
    let (a, b) = (&quill_has[0], &quill_has[1]);
    assert_ne!(a.following_count, b.following_count);
    assert_ne!(a.follower_count, b.follower_count);
    assert_ne!(a.following, b.following);
    assert_ne!(a.followers, b.followers);
    assert_ne!(a.blocks, b.blocks);
    assert_ne!(a.likes_of_own_post.0, b.likes_of_own_post.0);
    assert_ne!(a.likes_of_own_post.1, b.likes_of_own_post.1);
    assert_ne!(a.likes, b.likes);
    assert_ne!(a.likes_of_own_story["total"], b.likes_of_own_story["total"]);
    assert_eq!(moss_has[0], moss_has[1]);
    assert_eq!(
        moss_has[0].0.likes_of_own_post,
        (1, vec![id(account(QUILL))])
    );
    assert_eq!(moss_has[0].0.likes, [true, false, false, false]);
    assert_eq!(
        moss_has[0].0.liked_stories,
        json!([quills_story().to_text()])
    );
    assert_eq!(
        moss_has[0].0.followers,
        [id(account(QUILL)), id(account(FERN))]
    );
    let (one, two) = (&worlds[0], &worlds[1]);
    assert_eq!(one.0.len(), two.0.len());
    for ((request, a), (_, b)) in one.0.iter().zip(&two.0) {
        assert_eq!(
            a, b,
            "moss: {request} answers differently in the two worlds"
        );
    }
    for ((request, a), (_, b)) in one.1.iter().zip(&two.1) {
        assert_eq!(
            a, b,
            "stranger: {request} answers differently in the two worlds"
        );
        if request.starts_with("head ") {
            // The refusal without its body.
            assert_eq!(a.status, StatusCode::UNAUTHORIZED, "{request}");
            assert_eq!(a.body, serde_json::Value::Null, "{request}");
            assert_eq!(
                a.header("content-type"),
                Some("application/problem+json"),
                "{request}"
            );
        } else {
            a.assert_refused(StatusCode::UNAUTHORIZED, "missing_signature");
        }
    }

    // The script saw what moss is entitled to see, so the comparison is
    // not empty: quill and fern follow moss.
    let followers = one
        .0
        .iter()
        .find(|(request, _)| request == "get /social/followers")
        .map(|(_, reply)| reply.accounts())
        .unwrap_or_else(|| panic!("no followers request"));
    assert_eq!(followers, [id(account(QUILL)), id(account(FERN))]);
    // Each `HEAD` got the status and the headers of its `GET`, so a body
    // that differed in length between the worlds would show: the two
    // requests are next to each other in the script.
    let mut heads = 0;
    for pair in one.0.windows(2) {
        let [(get, got), (head, headed)] = pair else {
            continue;
        };
        let Some(path) = head.strip_prefix("head ") else {
            continue;
        };
        assert_eq!(*get, format!("get {path}"));
        assert_eq!(headed.status, got.status, "{head}");
        assert_eq!(headed.headers, got.headers, "{head}");
        assert_eq!(headed.body, serde_json::Value::Null, "{head}");
        assert!(
            headed
                .header("content-length")
                .is_some_and(|length| length != "0"),
            "{head}: {:?}",
            headed.headers
        );
        heads += 1;
    }
    // Every path of the script, and the page that a cursor leads to.
    assert!(heads > 2 * (9 + 6 + 6 + 1 + 4 + 6 * 6), "{heads}");
    assert!(
        one.0
            .iter()
            .any(|(request, _)| request.starts_with("head /social/followers?limit=1&cursor=")),
        "no HEAD of a page that a cursor leads to"
    );
    // Moss's writes went through in both worlds. The script runs follows
    // before blocks, so moss follows quill first (201), then the block
    // ends that follow. The result is the same in both worlds.
    let follow = one
        .0
        .iter()
        .find(|(request, _)| *request == format!("put /social/following/{}", id(account(QUILL))))
        .map(|(_, reply)| reply.status);
    assert_eq!(follow, Some(StatusCode::CREATED));

    // The likes routes showed moss its own likes and the likes of its own
    // post and story, and no other account's like and no other total.
    let others = [WREN, FERN, ROOK, LARK, DOVE].map(|seed| id(account(seed)));
    let own = [
        format!("/social/post-likes/{}/likers", mosss_post().to_text()),
        format!("/social/story-likes/{}/likers", mosss_story().to_text()),
    ];
    let mut totals = [0, 0];
    for (request, reply) in &one.0 {
        if !request.contains("-likes") || request.starts_with("head ") {
            continue;
        }
        let body = reply.body.to_string();
        for other in &others {
            assert!(!body.contains(other.as_str()), "{request}: {body}");
        }
        if !reply.body["total"].is_null() {
            let of = own.iter().position(|path| request.contains(path));
            totals[of.unwrap_or_else(|| panic!("{request}: {body}"))] += 1;
        } else if request.contains("/likers") && reply.status != StatusCode::BAD_REQUEST {
            let story = request.contains("/story-likes");
            let code = if story {
                "story_not_found"
            } else {
                "post_not_found"
            };
            reply.assert_refused(StatusCode::NOT_FOUND, code);
        }
    }
    assert!(
        totals.iter().all(|&total| total > 0),
        "moss never read the likes of its own post or story: {totals:?}"
    );
    let liked = one
        .0
        .iter()
        .find(|(request, _)| request.starts_with("get /social/post-likes?post_ids="))
        .map(|(_, reply)| reply.body["likes"].clone())
        .unwrap_or_else(|| panic!("no request of moss's likes"));
    assert_eq!(
        liked.as_array().map(|likes| likes
            .iter()
            .map(|like| like["liked"].clone())
            .collect::<Vec<_>>()),
        Some(vec![
            json!(true),
            json!(false),
            json!(false),
            json!(false),
            json!(false)
        ])
    );
}

#[sqlx::test(migrations = false)]
async fn the_module_stores_nothing_about_reads(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss) = (account(QUILL), account(MOSS));
    site.follow(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);
    TestPosts::publish(&site.pool, quills_post(), quill).await;
    site.like(moss, quills_post())
        .await
        .assert_status(StatusCode::OK);
    TestStories::publish(&site.pool, quills_story(), quill).await;
    site.like_story(moss, quills_story())
        .await
        .assert_status(StatusCode::OK);
    let snapshot = |site: Site| async move {
        let rows: Vec<(Vec<u8>, i32, i64, i64, i64)> = sqlx::query_as(
            "SELECT account, following_count, follower_count, following_issued, follower_issued
             FROM social.accounts ORDER BY account",
        )
        .fetch_all(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        let edges: Vec<(Vec<u8>, Vec<u8>, i64, i64)> = sqlx::query_as(
            "SELECT follower, followee, following_position, follower_position
             FROM social.follows ORDER BY follower, followee",
        )
        .fetch_all(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        let likes: Vec<(Vec<u8>, Vec<u8>, i64)> = sqlx::query_as(
            "SELECT liker, post_id, position FROM social.post_likes ORDER BY liker, post_id",
        )
        .fetch_all(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        let posts: Vec<(Vec<u8>, Vec<u8>, i64, i64)> = sqlx::query_as(
            "SELECT post_id, author, like_total, likes_issued FROM social.liked_posts
             ORDER BY post_id",
        )
        .fetch_all(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        let blocks: Vec<(Vec<u8>, Vec<u8>, i64)> = sqlx::query_as(
            "SELECT blocker, blocked, position FROM social.blocks ORDER BY blocker, blocked",
        )
        .fetch_all(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        (rows, edges, likes, posts, blocks, site.all_events().await)
    };
    let before = snapshot(site.clone()).await;
    // Every read, by every kind of caller, about every kind of account.
    for caller in [Some(quill), Some(moss), Some(account(NOBODY)), None] {
        for path in [
            format!("/social/following/{}", id(moss)),
            format!("/social/following/{}", id(account(NOBODY))),
            "/social/following".to_owned(),
            "/social/followers".to_owned(),
            "/social/me".to_owned(),
            format!("/social/pages/{}", id(moss)),
            format!(
                "/social/post-likes?post_ids={},{}",
                quills_post().to_text(),
                unknown_post().to_text()
            ),
            format!("/social/post-likes/{}/likers", quills_post().to_text()),
            format!("/social/post-likes/{}/likers", unknown_post().to_text()),
            "/social/story-likes".to_owned(),
            format!("/social/story-likes/{}/likers", quills_story().to_text()),
            format!("/social/blocks/{}", id(account(MOSS))),
            format!("/social/blocks/{}", id(account(NOBODY))),
            "/social/blocks".to_owned(),
        ] {
            site.call("GET", &path, caller).await;
        }
    }
    assert_eq!(snapshot(site.clone()).await, before);
}
