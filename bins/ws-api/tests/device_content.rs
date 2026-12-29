//! What one device of an account published, which its person looks through
//! after they blocked it.

use crate::common;

use std::sync::Arc;

use axum::http::StatusCode;
use common::comments::{comment, comment_id, publish, review, send};
use common::devices::{Device, Setup, hex, now};
use common::hub::{certificates, settings};
use common::organisations::key_id;
use common::stories;
use serde_json::Value;
use sqlx::PgPool;
use ws_identity::ManualClock;
use ws_protocol::post::TextBlock;
use ws_protocol::story::StoryContent;

/// The ids `name` of the entries `list` of the answer to `by` at `target`.
async fn listed(setup: &Setup, by: &Device, target: &str, [list, name]: [&str; 2]) -> Vec<String> {
    let reply = setup.call(by, "GET", target).await;
    assert_eq!(reply.status, StatusCode::OK, "{target}: {:?}", reply.body);
    let entries = reply.json()[list].as_array().cloned().unwrap_or_default();
    let id = |entry: &Value| entry[name].as_str().unwrap_or_default().to_owned();
    entries.iter().map(id).collect()
}

const POSTS: [&str; 2] = ["posts", "post_id"];
const COMMENTS: [&str; 2] = ["comments", "comment_id"];
const STORIES: [&str; 2] = ["stories", "story_id"];

#[sqlx::test(migrations = false)]
async fn a_person_finds_what_a_device_they_blocked_published_and_nobody_else_does(pool: PgPool) {
    // check-allow(test-clock): the hub's certificates start from a time the test then sets by hand.
    let start = now().as_secs() + 100_000;
    let clock = Arc::new(ManualClock::new(start));
    let hub = settings(certificates(start));
    let setup = Setup::start_manual(pool.clone(), clock.clone(), hub).await;
    let setup = setup.unwrap_or_else(|err| panic!("{err}"));
    let (phone, stranger) = (setup.device().await, setup.device().await);
    let stolen = setup.second_device(&phone).await;

    let mut signed = Vec::new();
    for (device, words) in [(&phone, "Moss."), (&stolen, "Buy my moss.")] {
        let post = publish(&setup, device, words).await;
        let highlight = publish(&setup, device, &format!("{words} Again.")).await;
        let (out, waits) = (
            comment(device, &post, &format!("{words} Yes.")),
            comment(device, &post, &format!("{words} No.")),
        );
        send(&setup, device, &out).await;
        assert_eq!(review(&setup).await.decided, 1);
        clock.advance(1);
        send(&setup, device, &waits).await;
        let block = TextBlock::new(words).unwrap_or_else(|err| panic!("{err}"));
        let story = stories::signed(device, setup.now().as_secs(), StoryContent::Text(block));
        stories::put(&setup, device, &story).await;
        signed.push([
            vec![highlight, post],
            vec![comment_id(&waits), comment_id(&out)],
            vec![stories::id(&story)],
        ]);
        // The next round reviews only what the next device sends.
        sqlx::query(
            "UPDATE comments.comments SET review_after = 9000000000 WHERE state = 'waiting'",
        )
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }
    sqlx::query("UPDATE posts.posts SET highlight = true, on_timeline = false WHERE seq % 2 = 0")
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    clock.advance(1);
    setup.revoke(&stolen).await;

    for (device, of) in [&phone, &stolen].into_iter().zip(&signed) {
        let key = hex(key_id(device).as_bytes());
        for ((path, names), ids) in [
            (format!("/posts/own?device={key}"), POSTS),
            (format!("/comments/mine?device={key}"), COMMENTS),
            (format!("/stories/by-device/{key}"), STORIES),
        ]
        .into_iter()
        .zip(of)
        {
            assert_eq!(&listed(&setup, &phone, &path, names).await, ids);
            assert_eq!(listed(&setup, &stranger, &path, names).await, [""; 0]);
            if names == STORIES {
                continue;
            }
            // A page ends in the list of the same device.
            let first = setup.call(&phone, "GET", &format!("{path}&limit=1")).await;
            let cursor = first.json()["next_cursor"].clone();
            let next = format!("{path}&cursor={}", cursor.as_str().unwrap_or_default());
            assert_eq!(&listed(&setup, &phone, &next, names).await, &ids[1..]);
        }
    }

    let org = "00".repeat(16);
    let key = hex(key_id(&stolen).as_bytes());
    for wrong in [
        "/posts/own?device=00",
        &format!("/posts/own?device={key}&organisation={org}"),
        "/comments/mine?device=00",
        "/stories/by-device/00",
    ] {
        let refused = setup.call(&phone, "GET", wrong).await;
        assert_eq!(
            refused.assert_problem(StatusCode::BAD_REQUEST)["code"],
            "malformed"
        );
    }
}
