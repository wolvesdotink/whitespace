//! Comments with the real identity, posts and directory modules: an
//! account comments on another's post over the HTTP routes, a review round
//! publishes it, and a viewer that holds only the hub root public key and
//! the writer's pinned root key verifies what the hub serves with
//! `DirectoryState::verify_published_comment`. The routes' own tests are
//! in `crates/modules/comments/tests`.

mod common;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::comments::{comment, comment_id, publish, review, send};
use common::devices::{Device, Setup, hex, now};
use common::get;
use common::hub::{Viewer, list};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_protocol::ContentId;

/// A viewer that learned the hub keys and pinned `writer`'s root key.
async fn viewer(setup: &Setup, writer: &Device) -> Viewer {
    let mut viewer = Viewer::of_test_root();
    let hub_keys = setup.send(get("/directory/hub-keys")).await;
    viewer
        .learn(&hub_keys.json(), now())
        .unwrap_or_else(|err| panic!("{err}"));
    let path = format!(
        "/directory/accounts/{}/root-key",
        hex(writer.account.as_bytes())
    );
    let statement = setup.send(get(&path)).await;
    viewer
        .pin(&writer.account, &statement.json(), now())
        .unwrap_or_else(|err| panic!("{err}"));
    viewer
}

fn unb64(value: &Value) -> Vec<u8> {
    URL_SAFE_NO_PAD
        .decode(value.as_str().unwrap_or_default())
        .unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn a_viewer_with_only_the_root_key_verifies_served_comments(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let moss = setup.device().await;
    let post = publish(&setup, &quill, "A photo.").await;
    let envelope = comment(&moss, &post, "The light is lovely.");

    let sent = send(&setup, &moss, &envelope).await;
    assert_eq!(sent.status, StatusCode::ACCEPTED, "{:?}", sent.body);
    assert_eq!(sent.json()["state"], "waiting");
    // Nobody but the writer sees it yet.
    let page = setup.send(get(&format!("/comments/by-post/{post}"))).await;
    assert_eq!(page.json()["comments"], json!([]));
    let path = format!("/comments/{}", comment_id(&envelope));
    let theirs = setup.call(&quill, "GET", &path).await;
    assert_eq!(
        theirs.assert_problem(StatusCode::NOT_FOUND)["code"],
        "comment_not_found"
    );

    assert_eq!(review(&setup).await.decided, 1);
    let page = setup.send(get(&format!("/comments/by-post/{post}"))).await;
    assert_eq!(page.status, StatusCode::OK, "{:?}", page.body);
    let body = page.json();
    let comments = body["comments"].as_array().cloned().unwrap_or_default();
    assert_eq!(comments.len(), 1);
    let mut viewer = viewer(&setup, &moss).await;
    for certificate in list(&body["directory"]["hub_key_certificates"]) {
        viewer
            .state
            .keyring_mut()
            .add(&certificate, now())
            .unwrap_or_else(|err| panic!("{err}"));
    }
    let standings = list(&body["directory"]["key_standings"]);
    let requested = ContentId::from_text(&post).unwrap_or_else(|err| panic!("{err}"));
    let shown = viewer
        .state
        .verify_published_comment(
            &unb64(&comments[0]["record"]),
            &unb64(&comments[0]["comment"]),
            standings.iter().map(Vec::as_slice),
            Some(&requested),
            now(),
        )
        .unwrap_or_else(|err| panic!("the served comment does not verify: {err}"));
    assert_eq!(shown.comment().contents().text(), "The light is lovely.");
    assert_eq!(shown.record().contents().account(), moss.account);
    // The answer of another post does not verify for this one.
    let elsewhere = ContentId::of(b"another post");
    assert!(
        viewer
            .state
            .verify_published_comment(
                &unb64(&comments[0]["record"]),
                &unb64(&comments[0]["comment"]),
                standings.iter().map(Vec::as_slice),
                Some(&elsewhere),
                now(),
            )
            .is_err()
    );

    // The writer deletes it; the post's author cannot.
    let reply = setup.call(&quill, "DELETE", &path).await;
    assert_eq!(
        reply.assert_problem(StatusCode::NOT_FOUND)["code"],
        "comment_not_found"
    );
    let reply = setup.call(&moss, "DELETE", &path).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);
    let page = setup.send(get(&format!("/comments/by-post/{post}"))).await;
    assert_eq!(page.json()["comments"], json!([]));
}

#[sqlx::test(migrations = false)]
async fn a_comment_signed_with_a_revoked_key_is_refused(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let moss = setup.device().await;
    let post = publish(&setup, &quill, "A photo.").await;
    let second = setup.second_device(&moss).await;
    setup.revoke(&second).await;
    let reply = send(
        &setup,
        &second,
        &comment(&second, &post, "From a lost phone."),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{:?}", reply.body);
    // Signed by the other device, the request passes, and the comment
    // signed with the revoked key does not.
    let envelope = comment(&second, &post, "Signed by the lost phone.");
    let reply = send(&setup, &moss, &envelope).await;
    assert_eq!(
        reply.assert_problem(StatusCode::FORBIDDEN)["code"],
        "wrong_signer"
    );
}

/// The worker's reviewer setting, with a stub model server on 127.0.0.1
/// that passes every comment: a waiting comment is published.
#[sqlx::test(migrations = false)]
async fn a_waiting_comment_is_published_through_the_model_server_the_setting_names(pool: PgPool) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let base = format!(
        "http://{}",
        listener.local_addr().unwrap_or_else(|err| panic!("{err}"))
    );
    let answer = json!({"choices": [{
        "message": {"role": "assistant", "content": r#"{"verdict":"pass","reason":null}"#},
        "finish_reason": "stop",
    }]});
    let model_server = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move || async move { axum::Json(answer) }),
    );
    tokio::spawn(async move { axum::serve(listener, model_server).await });

    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let moss = setup.device().await;
    let post = publish(&setup, &quill, "A photo.").await;
    let envelope = comment(&moss, &post, "The colours are flat.");
    assert_eq!(
        send(&setup, &moss, &envelope).await.status,
        StatusCode::ACCEPTED
    );

    let settings = [
        ("WS_REVIEWER_URL", base),
        ("WS_REVIEWER_MODEL", "m".to_owned()),
    ];
    let vars = ws_app::config::Vars::new(|name| {
        settings
            .iter()
            .find(|(var, _)| *var == name)
            .map(|(_, value)| value.clone())
    });
    let reviewer = ws_app::config::comment_reviewer(&vars)
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("the setting names no reviewer"));
    let state = setup.state.clone().with_comment_reviewer(reviewer);
    let round = ws_comments::review_round(&state)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(round.decided, 1, "{round:?}");
    let page = setup.send(get(&format!("/comments/by-post/{post}"))).await;
    let shown = page.json()["comments"][0]["comment"].clone();
    assert_eq!(unb64(&shown), envelope);
}

/// The event of a block reaches the comments module through the worker's
/// own state.
#[sqlx::test(migrations = false)]
async fn a_block_takes_a_published_comment_out_of_the_post(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let quill = setup.device().await;
    let moss = setup.device().await;
    let post = publish(&setup, &quill, "A photo.").await;
    send(&setup, &moss, &comment(&moss, &post, "Nice light.")).await;
    assert_eq!(review(&setup).await.decided, 1);

    let block = format!("/social/blocks/{}", hex(moss.account.as_bytes()));
    let blocked = setup.call(&quill, "PUT", &block).await;
    assert_eq!(blocked.status, StatusCode::CREATED);
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let config = ws_core::DispatcherConfig::default();
    ws_core::Dispatcher::new(ws_app::handler_state(pool), &registry, config)
        .unwrap_or_else(|err| panic!("{err}"))
        .run_until_idle()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let page = setup.send(get(&format!("/comments/by-post/{post}"))).await;
    assert_eq!(page.json()["comments"], json!([]));
}
