//! Account deletion and the posts section of the account export, through
//! the routes and the outbox. The account standing and the key directory
//! are the stand-ins of `tests/common`.

use crate::common;

use axum::http::StatusCode;
use common::*;
use serde_json::json;
use ws_crypto::ContentHash;
use ws_protocol::ContentId;

#[sqlx::test(migrations = false)]
async fn a_deleted_account_s_posts_are_hidden_at_once_and_erased_by_their_handler(
    pool: sqlx::PgPool,
) {
    let site = Site::start(pool.clone()).await;
    let quill = site.creator(account(1), 1).await;
    let fern = site.creator(account(2), 2).await;
    let mut ids = Vec::new();
    for text in ["One.", "Two.", "Three."] {
        let envelope = quill.post(text);
        site.publish(&quill, &envelope)
            .await
            .assert_status(StatusCode::CREATED);
        ids.push(post_id(&envelope));
    }
    site.delete(quill.account, &ids[1])
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let kept = fern.post("Fern stays.");
    site.publish(&fern, &kept)
        .await
        .assert_status(StatusCode::CREATED);
    site.follow(quill.account, fern.account).await;
    site.follow(fern.account, quill.account).await;
    let media_keys: i64 = sqlx::query_scalar("SELECT count(*) FROM posts.media_keys")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    TestStanding::delete(&pool, quill.account).await;

    // Hidden from the moment of the deletion, before any handler ran.
    for id in &ids {
        site.read(id)
            .await
            .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    }
    assert!(site.walk_account(quill.account, 10).await.is_empty());
    assert_eq!(site.walk_feed(fern.account, 10).await, Vec::<String>::new());
    site.feed(quill.account, "")
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
    site.delete(quill.account, &ids[0])
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
    // Its keys are gone, so a publication finds no signer.
    let late = quill.post("Too late.");
    site.publish(&quill, &late)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    assert_eq!(site.rows_of(quill.account).await, 3);
    assert_eq!(site.events("posts.post_deleted").await, 1);

    site.run_outbox().await;
    assert_eq!(site.rows_of(quill.account).await, 0);
    assert_eq!(site.rows_of(fern.account).await, 1);
    site.read(&post_id(&kept))
        .await
        .assert_status(StatusCode::OK);
    let after: i64 = sqlx::query_scalar("SELECT count(*) FROM posts.media_keys")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(after, media_keys, "the hub media keys stay");
    // The handler published nothing, and once the erasure finished, the
    // outbox holds only the event that does not name the deleted account.
    let topics: Vec<String> = site
        .all_events()
        .await
        .into_iter()
        .map(|(t, _)| t)
        .collect();
    assert_eq!(topics, ["posts.post_published"]);
}

/// The reads check the author's standing themselves, in their own
/// snapshot: a post of a deleted account is not served even while the key
/// directory still has its keys and the follow graph still has its edges,
/// as before the other modules' handlers ran.
#[sqlx::test(migrations = false)]
async fn every_read_leaves_out_a_deleted_author_by_its_standing(pool: sqlx::PgPool) {
    let site = Site::start(pool.clone()).await;
    let quill = site.creator(account(1), 1).await;
    let fern = site.creator(account(2), 2).await;
    let mut quills = Vec::new();
    for text in ["One.", "Two."] {
        let envelope = quill.post(text);
        site.publish(&quill, &envelope)
            .await
            .assert_status(StatusCode::CREATED);
        quills.push(post_id(&envelope));
    }
    let kept = fern.post("Fern stays.");
    site.publish(&fern, &kept)
        .await
        .assert_status(StatusCode::CREATED);
    let reader = account(3);
    site.follow(reader, quill.account).await;
    site.follow(reader, fern.account).await;
    let before = site.walk_feed(reader, 10).await;
    assert_eq!(before.len(), 3);

    // Only the standing changes: no key goes, no edge goes.
    sqlx::query("INSERT INTO test_identity.deleted (account) VALUES ($1)")
        .bind(&quill.account.as_bytes()[..])
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    for id in &quills {
        site.read(id)
            .await
            .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    }
    assert!(site.walk_account(quill.account, 10).await.is_empty());
    assert_eq!(site.walk_feed(reader, 10).await, [post_id(&kept)]);
    site.read(&post_id(&kept))
        .await
        .assert_status(StatusCode::OK);
}

/// Gives `creator` `live` posts and then `deleted` more that it deleted:
/// one of each through the routes, and the rest as copies of those rows.
/// Returns the post ids of both, in publication order.
async fn fill(
    site: &Site,
    creator: &Creator,
    live: usize,
    deleted: usize,
) -> (Vec<String>, Vec<String>) {
    let mut seq = 0;
    let mut lists = Vec::new();
    for (count, delete) in [(live, false), (deleted, true)] {
        let envelope = creator.post(&format!("Deleted: {delete}."));
        site.publish(creator, &envelope)
            .await
            .assert_status(StatusCode::CREATED);
        let original = ContentId::of(&envelope);
        if delete {
            site.delete(creator.account, &post_id(&envelope))
                .await
                .assert_status(StatusCode::NO_CONTENT);
        }
        seq += 1;
        let mut ids = vec![post_id(&envelope)];
        for n in 1..count {
            let copy = ContentId::of(format!("copy {n}, deleted: {delete}").as_bytes());
            seq += 1;
            site.copy_post(original, copy, seq, START).await;
            ids.push(copy.to_text());
        }
        lists.push(ids);
    }
    let gone = lists.pop().unwrap_or_default();
    (lists.pop().unwrap_or_default(), gone)
}

/// One batch more than a batch of live posts, and exactly one batch of
/// deleted ones: the handler goes on until both are gone. The export
/// reads them in pages of the same size, so the same fill crosses its
/// page edges: one page and one more of posts, exactly one of deleted
/// posts.
#[sqlx::test(migrations = false)]
async fn the_handler_and_the_export_go_through_every_page(pool: sqlx::PgPool) {
    let site = Site::start(pool.clone()).await;
    let quill = site.creator(account(1), 1).await;
    let (kept, gone) = fill(&site, &quill, 101, 100).await;

    let records = site.export(quill.account).await;
    let of = |kind: &str| -> Vec<String> {
        records
            .iter()
            .filter(|record| record["kind"] == kind)
            .map(|record| {
                record["data"]["post_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect()
    };
    assert_eq!(of("post"), kept);
    assert_eq!(of("deleted_post"), gone);
    assert_eq!(records.len(), 201);

    TestStanding::delete(&pool, quill.account).await;
    site.run_outbox().await;
    assert_eq!(site.rows_of(quill.account).await, 0);
}

#[sqlx::test(migrations = false)]
async fn the_export_holds_every_stored_field(pool: sqlx::PgPool) {
    let site = Site::start(pool.clone()).await;
    let quill = site.creator(account(1), 1).await;
    let first = quill.post("Kept.");
    let reply = site.publish(&quill, &first).await;
    reply.assert_status(StatusCode::CREATED);
    let record = reply.record();
    let second = quill.post("Deleted.");
    site.publish(&quill, &second)
        .await
        .assert_status(StatusCode::CREATED);
    site.delete(quill.account, &post_id(&second))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let fern = site.creator(account(2), 2).await;
    site.publish(&fern, &fern.post("Not in the export."))
        .await
        .assert_status(StatusCode::CREATED);

    let records = site.export(quill.account).await;
    assert_eq!(records.len(), 2, "{records:#?}");
    let (received, published) = signed_times(&record);
    let body = |envelope: &[u8]| json!({ "post": b64(envelope) }).to_string().into_bytes();
    let request = |id: &str, body: &[u8], kept: bool| {
        let mut request = json!({
            "key_id": hex(&REQUEST_KEY_ID),
            "signature": b64(signature(quill.account).as_bytes()),
            "method": "PUT",
            "path": format!("/posts/{id}"),
            "query": "",
            "body_hash": hex(ContentHash::of(body).as_bytes()),
        });
        if kept {
            request["body"] = json!(b64(body));
        }
        request
    };
    let post = &records[0];
    assert_eq!(post["kind"], "post");
    let data = &post["data"];
    let id = post_id(&first);
    assert_eq!(data["post_id"], json!(id));
    assert_eq!(data["seq"], 1);
    assert_eq!(data["received_at"], received);
    assert_eq!(data["published_at"], published);
    assert_eq!(data["words"], json!(["Kept."]));
    assert_eq!(unb64(data["envelope"].as_str().unwrap_or_default()), first);
    assert_eq!(unb64(data["record"].as_str().unwrap_or_default()), record);
    assert_eq!(data["signer_key_id"], json!(hex(quill.key_id().as_bytes())));
    assert_eq!(
        data["media_key_id"],
        json!(hex(TestMediaKey::from_seed(&MEDIA_SEED)
            .key_id()
            .as_bytes()))
    );
    assert_eq!(data["request"], request(&id, &body(&first), true));

    let deleted = &records[1];
    assert_eq!(deleted["kind"], "deleted_post");
    let data = &deleted["data"];
    let id = post_id(&second);
    assert_eq!(data["post_id"], json!(id));
    assert_eq!(data["seq"], 2);
    for gone in [
        "words",
        "envelope",
        "record",
        "signer_key_id",
        "media_key_id",
    ] {
        assert!(data[gone].is_null(), "{gone}: {data}");
    }
    assert_eq!(data["request"], request(&id, &body(&second), false));
}
