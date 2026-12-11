//! Nobody learns anything about another account's graph beyond what the
//! plan allows: whether the caller follows X, and whether X follows the
//! caller.
//!
//! The test builds two worlds that are the same from moss's side and
//! differ everywhere else in quill's graph: whom quill follows, who
//! follows quill, quill's counts, and whether quill is at the follow
//! limit. In both worlds quill follows moss, so moss is entitled to see
//! quill in its followers list. Then moss, and a caller without a
//! signature, go through every route of the module with the same
//! requests, writes included. Every answer must be exactly the same in
//! both worlds: status, headers and body. An answer that told moss
//! anything about quill's graph would differ.
//!
//! The routes come from the module's API description. The test fails if
//! the module has a route that the script below does not call.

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
            // Quill is at the follow limit, followed by wren, and
            // follows moss last.
            site.fill_following(quill, ws_social::FOLLOWING_LIMIT - 1)
                .await;
            site.follow(wren, quill)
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
                if let Some(cursor) = reply.next_cursor() {
                    let next = format!(
                        "{}?limit=1&cursor={cursor}",
                        path.split('?').next().unwrap_or_default()
                    );
                    let reply = site.call("GET", &next, caller).await;
                    out.push((format!("GET {next}"), reply));
                }
                out.push((format!("{method} {path}"), reply));
            }
        }
    }
    out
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
    let mut quill_sees = Vec::new();
    for which in [1, 2] {
        reset(&site).await;
        build(&site, which).await;
        quill_sees.push(site.me(account(QUILL)).await.body);
        let moss = script(&site, &routes, Some(account(MOSS))).await;
        let stranger = script(&site, &routes, None).await;
        worlds.push((moss, stranger));
    }

    // The worlds differ where moss must not look.
    assert_ne!(quill_sees[0], quill_sees[1]);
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
        a.assert_refused(StatusCode::UNAUTHORIZED, "missing_signature");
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
