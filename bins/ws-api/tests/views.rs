//! How often posts and stories are viewed, in the complete application: what
//! counts, who reads the number, and that nothing the hub keeps or logs joins
//! somebody who viewed with what they viewed. A test binary of its own, so
//! that its log subscriber is the process's global one and sees every line.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::sync::{Arc, Mutex, PoisonError};

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex, now};
use common::hub::{certificates, settings};
use common::{Reply, stories};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::AccountSuspension;
use ws_identity::ManualClock;
use ws_protocol::post::{Block, Post, TextBlock};
use ws_protocol::story::StoryContent;
use ws_protocol::{ContentId, KeyId};

fn text() -> TextBlock {
    TextBlock::new("Moss.").unwrap()
}

async fn post(setup: &Setup, by: &Device) -> String {
    let post = Post::new(by.account, setup.now(), None, vec![Block::Text(text())]);
    let envelope = post.unwrap().sign(&by.key).unwrap().as_bytes().to_vec();
    let id = ContentId::of(&envelope).to_text();
    let body = json!({"post": URL_SAFE_NO_PAD.encode(&envelope)}).to_string();
    let request = setup.signed(by, "PUT", &format!("/posts/{id}"), &body);
    let reply = setup.send(request).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    id
}

async fn story(setup: &Setup, by: &Device) -> String {
    let story = stories::signed(by, setup.now().as_secs(), StoryContent::Text(text()));
    let reply = stories::put(setup, by, &story).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    stories::id(&story)
}

async fn report(setup: &Setup, by: &Device, of: &str, body: &Value) -> Reply {
    let request = setup.signed(by, "POST", &format!("/{of}/views"), &body.to_string());
    setup.send(request).await
}

/// `by` shows the `of` of `ids` on their device, which reports it.
async fn see(setup: &Setup, by: &Device, of: &str, ids: &[&str]) {
    let reply = report(setup, by, of, &json!({"ids": ids})).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);
}

/// What `by` reads about the `of` of `ids` once the hub wrote the views that
/// wait: the id and the views of each.
async fn views(setup: &Setup, by: &Device, of: &str, ids: &[&str]) -> Vec<(String, u64)> {
    ws_api::write_views(&setup.state).await;
    let path = format!("/{of}/views?ids={}", ids.join(","));
    let answer = setup.call(by, "GET", &path).await;
    assert_eq!(answer.status, StatusCode::OK, "{:?}", answer.body);
    let answer = answer.json();
    let counts = answer["counts"].as_array().unwrap().iter();
    counts
        .map(|count| {
            let id = count["id"].as_str().unwrap().to_owned();
            (id, count["views"].as_u64().unwrap())
        })
        .collect()
}

#[sqlx::test(migrations = false)]
async fn a_view_counts_once_for_somebody_elses_content_and_its_author_reads_it(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let (quill, moss, wren) = (
        setup.device().await,
        setup.device().await,
        setup.device().await,
    );
    let tablet = setup.second_device(&moss).await;
    for (of, id, other) in [
        (
            "posts",
            post(&setup, &quill).await,
            post(&setup, &moss).await,
        ),
        (
            "stories",
            story(&setup, &quill).await,
            story(&setup, &moss).await,
        ),
    ] {
        let unknown = ContentId::of(b"nothing").to_text();
        let all = [&other[..], &id, &unknown];
        assert_eq!(views(&setup, &quill, of, &all).await, [(id.clone(), 0)]);
        // The author, a reader twice and named twice, and their other device.
        see(&setup, &quill, of, &all).await;
        see(&setup, &moss, of, &[&id, &id]).await;
        see(&setup, &moss, of, &all).await;
        see(&setup, &tablet, of, &all).await;
        assert_eq!(views(&setup, &quill, of, &all).await, [(id.clone(), 2)]);
        assert_eq!(views(&setup, &moss, of, &all).await, [(other.clone(), 1)]);
        assert_eq!(views(&setup, &wren, of, &all).await, []);

        for bad in [json!({"ids": []}), json!({"ids": ["moss"]}), json!([])] {
            let refused = report(&setup, &wren, of, &bad).await;
            let problem = refused.assert_problem(StatusCode::BAD_REQUEST);
            assert_eq!(problem["code"], "malformed", "{bad}");
        }
        let path = format!("/{of}/views?ids={id}&sort=views");
        let refused = setup.call(&quill, "GET", &path).await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    }
}

/// How many transactions wrote the rows of `posts.views` and `stories.views`,
/// and the sum of their numbers.
async fn written(pool: &PgPool) -> [(i64, i64); 2] {
    let of = async |table: &str| {
        let sql = format!("SELECT count(DISTINCT xmin::text), sum(views)::bigint FROM {table}");
        let sql = sqlx::query_as(sqlx::AssertSqlSafe(sql));
        sql.fetch_one(pool).await.unwrap()
    };
    [of("posts.views").await, of("stories.views").await]
}

/// A report that changed a number itself would do it in the transaction after
/// the one that keeps the device key of the request, and so name the device.
#[sqlx::test(migrations = false)]
async fn a_report_writes_no_number_and_those_of_all_readers_come_in_one_transaction(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let quill = setup.device().await;
    let posts = [post(&setup, &quill).await, post(&setup, &quill).await];
    let stories = [story(&setup, &quill).await, story(&setup, &quill).await];
    for (post, story) in posts.iter().zip(&stories) {
        let reader = setup.device().await;
        see(&setup, &reader, "posts", &[post]).await;
        see(&setup, &reader, "stories", &[story]).await;
    }
    assert_eq!(written(&pool).await, [(2, 0), (2, 0)]);
    ws_api::write_views(&setup.state).await;
    assert_eq!(written(&pool).await, [(1, 2), (1, 2)]);
    ws_api::write_views(&setup.state).await;
    assert_eq!(written(&pool).await, [(1, 2), (1, 2)]);
}

#[sqlx::test(migrations = false)]
async fn a_view_of_a_closed_account_does_not_count(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let (quill, moss) = (setup.device().await, setup.device().await);
    let (post, story) = (post(&setup, &quill).await, story(&setup, &quill).await);
    let mut tx = pool.begin().await.unwrap();
    let identity = ws_identity::IdentityDirectory::new();
    let closed = identity.suspend(&mut tx, &quill.account, [7; 16], None);
    assert!(matches!(closed.await, Ok(true)));
    tx.commit().await.unwrap();
    see(&setup, &moss, "posts", &[&post]).await;
    see(&setup, &moss, "stories", &[&story]).await;
    ws_api::write_views(&setup.state).await;
    assert_eq!(written(&pool).await, [(1, 0), (1, 0)]);
}

#[sqlx::test(migrations = false)]
async fn a_view_across_a_block_does_not_count(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let (quill, moss, wren) = (
        setup.device().await,
        setup.device().await,
        setup.device().await,
    );
    let (post, story) = (post(&setup, &quill).await, story(&setup, &quill).await);
    for (by, other) in [(&quill, &moss), (&wren, &quill)] {
        let path = format!("/social/blocks/{}", hex(other.account.as_bytes()));
        let blocked = setup.call(by, "PUT", &path).await;
        assert!(blocked.status.is_success(), "{:?}", blocked.body);
    }
    for (of, id) in [("posts", post), ("stories", story)] {
        see(&setup, &moss, of, &[&id]).await;
        see(&setup, &wren, of, &[&id]).await;
        assert_eq!(views(&setup, &quill, of, &[&id]).await, [(id, 0)]);
    }
}

#[sqlx::test(migrations = false)]
async fn the_number_is_in_the_export_and_goes_with_what_it_counts(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let (quill, moss) = (setup.device().await, setup.device().await);
    let wren = setup.device().await;
    let (post, story) = (post(&setup, &quill).await, story(&setup, &quill).await);
    see(&setup, &moss, "posts", &[&post]).await;
    see(&setup, &moss, "stories", &[&story]).await;
    // A post that a moderator withholds keeps its number for its author.
    let withhold = "UPDATE posts.posts SET withheld_by = $1";
    let withheld = sqlx::query(withhold).bind(&[1_u8; 16][..]);
    withheld.execute(&pool).await.unwrap();
    assert_eq!(
        views(&setup, &quill, "posts", &[&post]).await,
        [(post.clone(), 1)]
    );
    let bundle = String::from_utf8(setup.export(&quill).await.1.unwrap()).unwrap();
    let records = bundle
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let counted: Vec<Value> = records
        .filter(|record| ["post", "story"].contains(&record["kind"].as_str().unwrap_or("")))
        .map(|record| record["data"]["views"].clone())
        .collect();
    assert_eq!(counted, [1, 1]);
    let lifted = sqlx::query(withhold).bind(None::<&[u8]>);
    lifted.execute(&pool).await.unwrap();

    let tablet = setup.second_device(&moss).await;
    for (of, id) in [("posts", post), ("stories", story)] {
        // One view waits when the author deletes, one is reported after it.
        see(&setup, &wren, of, &[&id]).await;
        let deleted = setup.call(&quill, "DELETE", &format!("/{of}/{id}")).await;
        assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{:?}", deleted.body);
        see(&setup, &tablet, of, &[&id]).await;
        assert_eq!(views(&setup, &quill, of, &[&id]).await, []);
    }
    let left = "SELECT (SELECT count(*) FROM posts.views) + (SELECT count(*) FROM stories.views)";
    let left: i64 = sqlx::query_scalar(left).fetch_one(&pool).await.unwrap();
    assert_eq!(left, 0);
}

#[sqlx::test(migrations = false)]
async fn the_number_of_a_story_stands_still_from_its_end(pool: PgPool) {
    // check-allow(test-clock): the hub's certificates start from a time the test then sets by hand.
    let start = now().as_secs() + 100_000;
    let clock = Arc::new(ManualClock::new(start));
    let started = Setup::start_manual(pool.clone(), clock.clone(), settings(certificates(start)));
    let setup = started.await.unwrap_or_else(|err| panic!("{err}"));
    let (quill, moss, wren) = (
        setup.device().await,
        setup.device().await,
        setup.device().await,
    );
    let story = story(&setup, &quill).await;
    // The last view from before the end is written after it, one from the end
    // on never.
    clock.advance(stories::DAY - 1);
    see(&setup, &moss, "stories", &[&story]).await;
    clock.advance(1);
    see(&setup, &wren, "stories", &[&story]).await;
    assert_eq!(views(&setup, &quill, "stories", &[&story]).await, []);
    let stored = "SELECT views FROM stories.views";
    let stored: Vec<i64> = sqlx::query_scalar(stored).fetch_all(&pool).await.unwrap();
    assert_eq!(stored, [1]);
    let removed = ws_stories::remove_ended_now(&setup.state).await;
    assert_eq!(removed, Ok(1));
}

/// A writer that keeps every log line in memory.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let mut lines = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        lines.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Every row of every table as text, with the table before it.
async fn rows(pool: &PgPool) -> BTreeSet<(String, String)> {
    let tables = "SELECT table_schema || '.' || table_name FROM information_schema.tables
                  WHERE table_schema NOT IN ('pg_catalog', 'information_schema')";
    let tables: Vec<String> = sqlx::query_scalar(tables).fetch_all(pool).await.unwrap();
    let mut all = BTreeSet::new();
    for table in tables {
        let sql = sqlx::AssertSqlSafe(format!("SELECT t::text FROM {table} t"));
        let rows: Vec<String> = sqlx::query_scalar(sql).fetch_all(pool).await.unwrap();
        all.extend(rows.into_iter().map(|row| (table.clone(), row)));
    }
    all
}

/// The forms a line could hold an id in: hex in both cases, base64url, and the
/// list that `Debug` prints for bytes, of which eight are enough.
fn forms(bytes: &[u8]) -> [String; 4] {
    let head: Vec<String> = bytes.iter().take(8).map(u8::to_string).collect();
    let digits = hex(bytes);
    let upper = digits.to_uppercase();
    [
        digits,
        upper,
        URL_SAFE_NO_PAD.encode(bytes),
        head.join(", "),
    ]
}

#[sqlx::test(migrations = false)]
async fn nothing_the_hub_keeps_or_logs_says_who_viewed_what(pool: PgPool) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let setup = Setup::start(pool.clone()).await;
    let (quill, moss) = (setup.device().await, setup.device().await);
    let (post, story) = (post(&setup, &quill).await, story(&setup, &quill).await);
    let before = rows(&pool).await;
    see(&setup, &moss, "posts", &[&post]).await;
    see(&setup, &moss, "stories", &[&story]).await;
    for by in [&quill, &moss] {
        views(&setup, by, "posts", &[&post]).await;
        views(&setup, by, "stories", &[&story]).await;
    }
    let after = rows(&pool).await;

    // What changed is the two numbers, and of the signed requests what every
    // one leaves: that a device sent one, and not to which route.
    let mut changed: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (table, row) in after.difference(&before) {
        changed.entry(table).or_default().push(row);
    }
    let of = |id: &str| [format!("(\"\\\\x{id}\",1)")];
    assert_eq!(changed.remove("posts.views").unwrap(), of(&post));
    assert_eq!(changed.remove("stories.views").unwrap(), of(&story));
    let device = KeyId::of(moss.key.verifying_key());
    for (table, rows) in &changed {
        for id in [&post, &story] {
            let named = rows.iter().any(|row| row.contains(&id[2..]));
            assert!(!named, "{table}: {rows:?}");
        }
    }
    assert!(!changed.is_empty(), "the scan does not see the requests");

    let logs = captured.0.lock().unwrap_or_else(PoisonError::into_inner);
    let logs = String::from_utf8_lossy(&logs).into_owned();
    assert!(logs.contains("path=/posts/views"), "{logs}");
    assert!(logs.contains("UPDATE stories.views"), "{logs}");
    for id in [&post, &story] {
        let id = ContentId::from_text(id).unwrap().to_bytes();
        for needle in forms(&id) {
            assert!(!logs.contains(&needle), "a log line holds {needle}");
        }
    }
    for needle in [forms(moss.account.as_bytes()), forms(device.as_bytes())].concat() {
        assert!(!logs.contains(&needle), "a log line holds {needle}");
    }
}
