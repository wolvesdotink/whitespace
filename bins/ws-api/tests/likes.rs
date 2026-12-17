//! Likes of posts in the complete application: real signatures, the real
//! posts module behind `PublishedPosts`, the middleware, the outbox and
//! the handler of `posts.post_deleted`.
//!
//! A like is a statement to the post's author that only the social
//! module's tables hold. The test captures every log line of the process
//! at the `TRACE` level while accounts like, take back and read, and checks
//! that no line holds a post id or an account id, and that no event in the
//! outbox names the liker. A test binary of its own, so that its log
//! subscriber is the process's global one and sees every line of every
//! thread.

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex, PoisonError};

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex, now};
use serde_json::json;
use sqlx::PgPool;
use ws_core::{Dispatcher, DispatcherConfig};
use ws_protocol::ContentId;
use ws_protocol::post::{Block, Post, TextBlock};

/// A writer that keeps every log line in memory.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

async fn publish(setup: &Setup, device: &Device, text: &str) -> String {
    let block = Block::Text(TextBlock::new(text).unwrap_or_else(|err| panic!("{err}")));
    let envelope = Post::new(device.account, now(), None, vec![block])
        .and_then(|post| post.sign(&device.key))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec();
    let id = ContentId::of(&envelope).to_text();
    let body = json!({ "post": URL_SAFE_NO_PAD.encode(&envelope) }).to_string();
    let reply = setup
        .send(setup.signed(device, "PUT", &format!("/posts/{id}"), &body))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    id
}

async fn run_outbox(pool: &PgPool) {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let dispatcher = Dispatcher::new(
        ws_app::handler_state(pool.clone()),
        &registry,
        DispatcherConfig::default(),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    dispatcher
        .run_until_idle()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let open: Vec<(String, String)> =
        sqlx::query_as("SELECT handler, status FROM ws_core.deliveries WHERE status <> 'done'")
            .fetch_all(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert!(open.is_empty(), "deliveries that are not done: {open:?}");
}

async fn like_rows(pool: &PgPool) -> (i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM social.post_likes),
                (SELECT count(*) FROM social.liked_posts)",
    )
    .fetch_one(pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn likes_reach_the_author_alone_and_leave_with_the_post(pool: PgPool) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap_or_else(|err| panic!("{err}"));

    let setup = Setup::start(pool.clone()).await;
    let quill = setup.device().await;
    let moss = setup.device().await;
    let wren = setup.device().await;
    let moss_id = hex(moss.account.as_bytes());
    let post = publish(&setup, &quill, "Liked by moss.").await;
    let other = publish(&setup, &wren, "Not liked.").await;
    let like_path = format!("/social/post-likes/{post}");

    for _ in 0..2 {
        let reply = setup.call(&moss, "PUT", &like_path).await;
        assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
        assert_eq!(reply.json(), json!({"post_id": post, "liked": true}));
        assert_eq!(reply.header("cache-control"), "no-store");
    }
    let state = setup
        .call(
            &moss,
            "GET",
            &format!("/social/post-likes?post_ids={post},{other}"),
        )
        .await;
    assert_eq!(state.status, StatusCode::OK, "{:?}", state.body);
    assert_eq!(
        state.json(),
        json!({"likes": [{"post_id": post, "liked": true}, {"post_id": other, "liked": false}]})
    );
    let likers = format!("/social/post-likes/{post}/likers");
    let reply = setup.call(&quill, "GET", &likers).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(
        reply.json(),
        json!({"post_id": post, "total": 1, "accounts": [{"account": moss_id}], "next_cursor": null})
    );
    // The liker who is not the author, and an account that has nothing to
    // do with the post, get the answer of a post that does not exist.
    let nowhere = setup
        .call(
            &quill,
            "GET",
            &format!(
                "/social/post-likes/{}/likers",
                ContentId::of(b"none").to_text()
            ),
        )
        .await;
    for device in [&moss, &wren] {
        let reply = setup.call(device, "GET", &likers).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND);
        assert_eq!(reply.body, nowhere.body);
        assert_eq!(reply.json()["code"], "post_not_found");
    }
    // A like of the second post, taken back.
    let other_path = format!("/social/post-likes/{other}");
    assert_eq!(
        setup.call(&moss, "PUT", &other_path).await.status,
        StatusCode::OK
    );
    let reply = setup.call(&moss, "DELETE", &other_path).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);
    assert_eq!(like_rows(&pool).await, (1, 2));

    // The author deletes the post through its route. At once no answer
    // shows the like; the handler then removes it.
    let reply = setup
        .call(&quill, "DELETE", &format!("/posts/{post}"))
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);
    let state = setup
        .call(&moss, "GET", &format!("/social/post-likes?post_ids={post}"))
        .await;
    assert_eq!(state.json()["likes"][0]["liked"], false);
    let reply = setup.call(&quill, "GET", &likers).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let reply = setup.call(&moss, "PUT", &like_path).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{:?}", reply.body);
    assert_eq!(like_rows(&pool).await, (1, 2));
    run_outbox(&pool).await;
    assert_eq!(like_rows(&pool).await, (0, 1));

    // No event names the liker: likes publish none, and the deletion's
    // event names the post and its author.
    let events: Vec<(String, serde_json::Value)> =
        sqlx::query_as("SELECT topic, payload FROM ws_core.events")
            .fetch_all(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    for (topic, payload) in &events {
        assert!(
            !payload.to_string().contains(&moss_id),
            "{topic}: {payload}"
        );
        assert!(!topic.contains("like"), "{topic}");
    }

    let logs = String::from_utf8_lossy(&captured.0.lock().unwrap_or_else(PoisonError::into_inner))
        .into_owned();
    // The capture works: the request spans of the likes routes are there.
    assert!(logs.contains("/social/post-likes/{post_id}"), "{logs}");
    assert!(
        logs.contains("/social/post-likes/{post_id}/likers"),
        "{logs}"
    );
    let mut needles = vec![post.clone(), other.clone()];
    for text in [&post, &other] {
        let id = ContentId::from_text(text).unwrap_or_else(|err| panic!("{err}"));
        needles.extend(forms(&id.to_bytes()));
    }
    needles.extend(forms(quill.account.as_bytes()));
    needles.extend(forms(moss.account.as_bytes()));
    for needle in needles {
        assert!(
            !logs.contains(needle.as_str()),
            "a log line holds {needle}: {logs}"
        );
    }
}

/// The forms a log line could hold an id in: hex in both cases, base64url,
/// and the decimal list that `Debug` prints for bytes. The first eight
/// bytes are enough to tell an id from anything else in the logs.
fn forms(bytes: &[u8]) -> Vec<String> {
    let head: Vec<String> = bytes.iter().take(8).map(u8::to_string).collect();
    vec![
        hex(bytes),
        hex(bytes).to_uppercase(),
        URL_SAFE_NO_PAD.encode(bytes),
        head.join(", "),
    ]
}
