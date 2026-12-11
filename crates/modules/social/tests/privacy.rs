//! Nobody learns anything about another account's graph beyond what the
//! plan allows: whether the caller follows X, and whether X follows the
//! caller.
//!
//! The test builds two worlds that are the same from moss's side and
//! differ everywhere else in quill's graph: whom quill follows, who
//! follows quill, both of quill's counts, and whether quill is at the
//! follow limit. In both worlds quill follows moss, so moss is entitled to
//! see quill in its followers list. Moss's own graph, the order of its
//! lists and their positions are the same in both. The test asserts all of
//! that before it compares, so an edit of the worlds cannot make them the
//! same where they must differ. Then moss, and a caller without a
//! signature, go through every route of the module with the same
//! requests, writes included. Every answer must be exactly the same in
//! both worlds: status, headers and body. An answer that told moss
//! anything about quill's graph would differ.
//!
//! The routes come from the module's API description. The test fails if
//! the module has a route that the script below does not call.
//! `tests/registration.rs` checks how the module registers routes and
//! passes the router to the app. axum answers `HEAD` through the handler
//! of `GET` without `HEAD` being in the description, so the script sends
//! every `GET` as `HEAD` too.

mod common;

use std::collections::BTreeSet;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use ws_protocol::AccountId;

const QUILL: u8 = 1;
const MOSS: u8 = 2;
/// An account quill follows in one world, and that follows quill in the
/// other.
const WREN: u8 = 3;
/// Moss's other follower, the same in both worlds.
const FERN: u8 = 4;
/// An account that follows quill in the second world only.
const ROOK: u8 = 5;
/// An id that no account in either world uses.
const NOBODY: u8 = 0x99;

/// Quill's graph in the world `which`. Moss's side is the same in both:
/// quill and fern follow moss, and moss follows nobody.
async fn build(site: &Site, which: u8) {
    let (quill, moss, wren, fern) = (account(QUILL), account(MOSS), account(WREN), account(FERN));
    site.follow(fern, moss)
        .await
        .assert_status(StatusCode::CREATED);
    match which {
        1 => {
            site.follow(quill, wren)
                .await
                .assert_status(StatusCode::CREATED);
            site.follow(quill, moss)
                .await
                .assert_status(StatusCode::CREATED);
            site.follow(fern, quill)
                .await
                .assert_status(StatusCode::CREATED);
        }
        _ => {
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
    match (method, template) {
        ("get" | "put" | "delete", "/social/following/{account}") => {
            Some(with_account("/social/following"))
        }
        ("delete", "/social/followers/{account}") => Some(with_account("/social/followers")),
        ("get", "/social/following") => Some(lists("/social/following")),
        ("get", "/social/followers") => Some(lists("/social/followers")),
        ("get", "/social/me") => Some(vec!["/social/me".to_owned()]),
        _ => None,
    }
}

/// The order in which the script calls the methods: reads, then the
/// writes, then the reads again to see what the writes did.
const ORDER: [&str; 5] = ["get", "put", "delete", "get", "put"];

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
    for method in ORDER {
        for (template, route_method) in routes {
            if route_method != method {
                continue;
            }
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

/// What an account's own routes show of its graph: its counts, its
/// following list and its followers list, each walked to the end.
#[derive(Debug, PartialEq)]
struct Graph {
    following_count: u64,
    follower_count: u64,
    following: Vec<String>,
    followers: Vec<String>,
}

async fn graph(site: &Site, account: AccountId) -> Graph {
    let (following_count, follower_count) = site.counts(account).await;
    Graph {
        following_count,
        follower_count,
        following: site.walk(account, false, 100).await,
        followers: site.walk(account, true, 100).await,
    }
}

/// The rows of `account` as stored: its account row, and every follow from
/// or to it with the position that orders its own list.
async fn stored(site: &Site, account: AccountId) -> (Vec<(i32, i64, i64, i64)>, Vec<Vec<u8>>) {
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
    (row, own)
}

/// Empties the module's tables and the outbox, so the next world starts
/// from nothing.
async fn reset(site: &Site) {
    sqlx::query("TRUNCATE social.follows, social.accounts, ws_core.events CASCADE")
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
    assert_eq!(routes.len(), 7, "{routes:?}");

    let mut worlds = Vec::new();
    let mut quill_has = Vec::new();
    let mut moss_has = Vec::new();
    for which in [1, 2] {
        reset(&site).await;
        build(&site, which).await;
        quill_has.push(graph(&site, account(QUILL)).await);
        moss_has.push((
            graph(&site, account(MOSS)).await,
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
    assert_eq!(moss_has[0], moss_has[1]);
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
    assert!(heads > 2 * (7 + 6 + 6 + 1), "{heads}");
    assert!(
        one.0
            .iter()
            .any(|(request, _)| request.starts_with("head /social/followers?limit=1&cursor=")),
        "no HEAD of a page that a cursor leads to"
    );
    // Moss's writes went through in both worlds, quill's follow limit
    // aside: moss followed quill, and removed quill as a follower.
    let follow = one
        .0
        .iter()
        .find(|(request, _)| *request == format!("put /social/following/{}", id(account(QUILL))))
        .map(|(_, reply)| reply.status);
    assert_eq!(follow, Some(StatusCode::CREATED));
}

#[sqlx::test(migrations = false)]
async fn the_module_stores_nothing_about_reads(pool: PgPool) {
    let site = Site::start(pool).await;
    let (quill, moss) = (account(QUILL), account(MOSS));
    site.follow(quill, moss)
        .await
        .assert_status(StatusCode::CREATED);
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
        (rows, edges, site.all_events().await)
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
        ] {
            site.call("GET", &path, caller).await;
        }
    }
    assert_eq!(snapshot(site.clone()).await, before);
}
