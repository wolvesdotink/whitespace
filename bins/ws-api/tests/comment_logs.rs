//! Comments leave no trace of who wrote or read what in the logs or the
//! outbox. The test captures every log line of the process at the `TRACE`
//! level while an account comments, a review round fails and then
//! publishes, readers page through the post's comments and the writer
//! deletes, and checks that no line holds a comment id, a post id or an
//! account id, and that no event names the writer. A test binary of its
//! own, so that its log subscriber is the process's global one and sees
//! every line of every thread.

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex, PoisonError};

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::comments::{comment, comment_id, review, send};
use common::devices::{Device, Setup, hex, now};
use common::get;
use serde_json::json;
use sqlx::PgPool;
use ws_core::{CommentReviewer, ReviewError, ReviewFuture, ReviewInput};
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

/// A reviewer that is down.
struct DownReviewer;

impl CommentReviewer for DownReviewer {
    fn review<'a>(&'a self, _input: &'a ReviewInput) -> ReviewFuture<'a> {
        Box::pin(async { Err(ReviewError("the reviewer is down".to_owned())) })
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

#[sqlx::test(migrations = false)]
async fn no_log_line_and_no_event_names_a_comment_or_its_writer(pool: PgPool) {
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
    let post = publish(&setup, &quill, "A photo.").await;
    let envelope = comment(&moss, &post, "The light is lovely.");
    let id = comment_id(&envelope);
    for status in [StatusCode::ACCEPTED, StatusCode::OK] {
        assert_eq!(send(&setup, &moss, &envelope).await.status, status);
    }
    // A round with a reviewer that is down, then one that passes.
    let down = setup.state.clone().with_comment_reviewer(DownReviewer);
    let round = ws_comments::review_round(&down)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(round.failed, 1);
    sqlx::query("UPDATE comments.comments SET review_after = 0")
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(review(&setup).await.decided, 1);
    let page = setup
        .send(get(&format!("/comments/by-post/{post}?limit=1")))
        .await;
    assert_eq!(page.status, StatusCode::OK, "{:?}", page.body);
    for device in [&quill, &moss] {
        setup.call(device, "GET", &format!("/comments/{id}")).await;
        setup.call(device, "GET", "/comments/mine").await;
    }
    let reply = setup
        .call(&moss, "DELETE", &format!("/comments/{id}"))
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);

    let moss_id = hex(moss.account.as_bytes());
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
        // One tells the post's author, and names the post and the author.
        if topic.contains("comment") {
            let author = hex(quill.account.as_bytes());
            assert_eq!(*payload, json!({"post_id": post, "author": author}));
        }
    }

    let logs = String::from_utf8_lossy(&captured.0.lock().unwrap_or_else(PoisonError::into_inner))
        .into_owned();
    // The capture works: the request spans of the comment routes and the
    // failed review are there.
    assert!(logs.contains("/comments/{comment_id}"), "{logs}");
    assert!(logs.contains("/comments/by-post/{post_id}"), "{logs}");
    assert!(logs.contains("the reviewer gave no verdict"), "{logs}");
    let mut needles = Vec::new();
    for text in [&post, &id] {
        let content = ContentId::from_text(text).unwrap_or_else(|err| panic!("{err}"));
        needles.extend(forms(&content.to_bytes()));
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
