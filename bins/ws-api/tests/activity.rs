//! What other accounts did, in the notifications of the account it was done
//! to, with the real comments, social and organisations modules and outbox.

mod common;

use axum::http::StatusCode;
use common::comments::{comment, comment_id, publish, review, send};
use common::devices::{Device, Setup, hex};
use common::run_outbox;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::{AccountDeleted, AccountSuspension, Event, ProfileRemoved};
use ws_identity::IdentityDirectory;

/// How many followers the list keeps: `ACTIVITY_KEPT` of the module.
const KEPT: usize = 15;

/// The id and the subject of each notification of `device` newer than
/// `newer_than`, after every event was handled.
async fn told(setup: &Setup, device: &Device, newer_than: i64) -> Vec<(i64, Value)> {
    run_outbox(setup.state.pool()).await;
    let path = format!("/notifications/mine?newer_than={newer_than}");
    let reply = setup.call(device, "GET", &path).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    let list = reply.json()["notifications"].as_array().cloned();
    list.unwrap_or_default()
        .into_iter()
        .map(|entry| (entry["id"].as_i64().unwrap_or(0), entry["about"].clone()))
        .collect()
}

async fn ok(setup: &Setup, device: &Device, method: &str, path: &str) {
    let reply = setup.call(device, method, path).await;
    assert!(reply.status.is_success(), "{path}: {:?}", reply.body);
}

/// `device` comments on `post`, not reviewed yet. Returns the comment's path.
async fn write(setup: &Setup, device: &Device, post: &str, text: &str) -> String {
    let envelope = comment(device, post, text);
    let reply = send(setup, device, &envelope).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{:?}", reply.body);
    format!("/comments/{}", comment_id(&envelope))
}

async fn deliver<E: Event>(setup: &Setup, event: &E) {
    let begun = setup.state.pool().begin().await;
    let mut tx = begun.unwrap_or_else(|err| panic!("{err}"));
    let published = ws_core::publish(&mut tx, event).await;
    published.unwrap_or_else(|err| panic!("{err}"));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    run_outbox(setup.state.pool()).await;
}

/// Closes the account of `device` as a decision does, or opens it again.
async fn close(setup: &Setup, device: &Device, closed: bool) {
    let mut conn = setup.state.pool().acquire().await;
    let conn = conn.as_mut().unwrap_or_else(|err| panic!("{err}"));
    let identity = IdentityDirectory::new();
    let done = if closed {
        let closing = identity.suspend(conn, &device.account, [7; 16], None).await;
        closing.map(|_| ())
    } else {
        identity.lift(conn, [7; 16]).await
    };
    done.unwrap_or_else(|err| panic!("{err}"));
}

/// Moves every notification into the past, instead of waiting.
async fn a_minute_later(setup: &Setup) {
    sqlx::query("UPDATE notifications.notifications SET made_at = made_at - 60")
        .execute(setup.state.pool())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
}

fn on(what: &str, other: &Device) -> String {
    format!("/social/{what}/{}", hex(other.account.as_bytes()))
}

#[sqlx::test(migrations = false)]
async fn a_post_has_one_entry_while_a_comment_the_author_may_read_stands(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let (quill, moss) = (setup.device().await, setup.device().await);
    let (wren, finch) = (setup.device().await, setup.device().await);
    let post = publish(&setup, &quill, "What do you think?").await;
    let first = write(&setup, &moss, &post, "Good.").await;
    review(&setup).await;
    let entry = json!({"kind": "post_commented", "post_id": post});
    let shown = told(&setup, &quill, 0).await;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].1, entry);
    assert_eq!(told(&setup, &moss, 0).await, []);

    a_minute_later(&setup).await;
    write(&setup, &quill, &post, "Thank you.").await;
    review(&setup).await;
    assert_eq!(told(&setup, &quill, shown[0].0).await, []);

    write(&setup, &finch, &post, "You again.").await;
    let second = write(&setup, &wren, &post, "Not good.").await;
    review(&setup).await;
    let moved = told(&setup, &quill, shown[0].0).await;
    assert_eq!(moved.len(), 1);
    assert_eq!(told(&setup, &quill, 0).await, moved);

    // The writer's own block leaves the comment public, and the entry does
    // not tell of it.
    ok(&setup, &quill, "PUT", &format!("{second}/hidden")).await;
    close(&setup, &moss, true).await;
    ok(&setup, &finch, "PUT", &on("blocks", &quill)).await;
    assert_eq!(told(&setup, &quill, 0).await, moved);
    ok(&setup, &quill, "PUT", &on("blocks", &finch)).await;
    assert_eq!(told(&setup, &quill, 0).await, []);
    close(&setup, &moss, false).await;
    assert_eq!(told(&setup, &quill, 0).await, moved);
    ok(&setup, &moss, "DELETE", &first).await;
    assert_eq!(told(&setup, &quill, 0).await, []);
}

#[sqlx::test(migrations = false)]
async fn a_follow_shows_while_it_stands_and_is_new_once(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let (quill, moss) = (setup.device().await, setup.device().await);
    let follow = on("following", &quill);
    ok(&setup, &moss, "PUT", &follow).await;
    let shown = told(&setup, &quill, 0).await;
    let about = json!({"kind": "followed", "account": hex(moss.account.as_bytes())});
    assert_eq!(shown, [(1, about)]);
    ok(&setup, &moss, "DELETE", &follow).await;
    assert_eq!(told(&setup, &quill, 0).await, []);
    a_minute_later(&setup).await;
    ok(&setup, &moss, "PUT", &follow).await;
    assert_eq!(told(&setup, &quill, 0).await, shown);

    // The follower's account goes, and with it the newest notification.
    deliver(&setup, &AccountDeleted::new(&moss.account)).await;
    assert_eq!(told(&setup, &quill, 0).await, []);
    let wren = setup.device().await;
    ok(&setup, &wren, "PUT", &follow).await;
    assert_eq!(told(&setup, &quill, 1).await.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn an_invitation_shows_while_it_is_open_and_no_block_stands(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let (quill, moss) = (setup.device().await, setup.device().await);
    let post = async |path: &str, body: Value| {
        let request = setup.signed(&moss, "POST", path, &body.to_string());
        let reply = setup.send(request).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        reply.json()["id"].as_str().unwrap_or_default().to_owned()
    };
    let key = "ab".repeat(16);
    let body = json!({"name": "Press", "creation_key": key});
    let press = post("/organisations", body).await;
    let path = format!("/organisations/{press}/invitations");
    let quills = json!({"account": hex(quill.account.as_bytes()), "role": "editor"});
    let invitation = post(&path, quills.clone()).await;
    let shown = told(&setup, &quill, 0).await;
    let about = json!({"kind": "organisation_invited", "organisation": press});
    assert_eq!(shown, [(1, about)]);
    ok(&setup, &quill, "PUT", &on("blocks", &moss)).await;
    assert_eq!(told(&setup, &quill, 0).await, []);
    ok(&setup, &quill, "DELETE", &on("blocks", &moss)).await;
    assert_eq!(told(&setup, &quill, 0).await, shown);
    ok(&setup, &moss, "DELETE", &format!("{path}/{invitation}")).await;
    assert_eq!(told(&setup, &quill, 0).await, []);
    // The same organisation asks again: nothing new.
    post(&path, quills).await;
    assert_eq!(told(&setup, &quill, 0).await, shown);
}

#[sqlx::test(migrations = false)]
async fn a_flood_of_followers_keeps_a_decision_on_the_first_page(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let removal = ProfileRemoved {
        case_id: "0c".repeat(16),
        account: hex(quill.account.as_bytes()),
    };
    deliver(&setup, &removal).await;
    let decision = told(&setup, &quill, 0).await;
    assert_eq!(decision.len(), 1);

    for _ in 0..=KEPT {
        let follower = setup.device().await;
        ok(&setup, &follower, "PUT", &on("following", &quill)).await;
    }
    let shown = told(&setup, &quill, 0).await;
    assert_eq!(shown.len(), KEPT + 1);
    assert_eq!(shown.last(), decision.last());
}
