//! The routes of a writer: sending a comment, what the writer gets while
//! it waits, reading and listing its own comments, and deleting them. The
//! routes of a post's author: hiding a comment, showing it again, listing
//! what it hid, and turning comments off for a post and on again. The
//! collaborators are the stand-ins of `tests/common`.

use crate::common;

use axum::http::StatusCode;
use common::*;
use serde_json::json;
use ws_protocol::{ContentId, KeyId};

#[sqlx::test(migrations = false)]
async fn a_sent_comment_waits_and_only_its_writer_sees_it(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = ada.comment(post, "The light is lovely.");
    let id = comment_id(&envelope);

    let sent = site.comment(ada.account, &envelope).await;
    let body = sent.assert_status(StatusCode::ACCEPTED);
    assert_eq!(
        sent.header("location"),
        Some(format!("/comments/{id}").as_str())
    );
    assert_eq!(sent.header("cache-control"), Some("no-store"));
    assert_eq!(
        *body,
        json!({
            "comment_id": id,
            "post_id": post.to_text(),
            "state": "waiting",
            "reason": null,
            "received_at": START,
            "published_at": null,
            "replaces": null,
            "comment": b64(&envelope),
            "record": null,
        })
    );
    // The writer reads it back, in the same shape.
    let own = site.own(ada.account, &id).await;
    assert_eq!(own.assert_status(StatusCode::OK), body);
    // The post's author and a stranger see nothing of it.
    for other in [account(9), account(2)] {
        site.own(other, &id)
            .await
            .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
    }
    assert!(site.page(post, "").await.comment_ids().is_empty());
}

#[sqlx::test(migrations = false)]
async fn sending_twice_answers_with_the_first_receipt(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = ada.comment(post, "Lovely.");
    site.comment(ada.account, &envelope)
        .await
        .assert_status(StatusCode::ACCEPTED);
    // Later, and after the review, the same comment answers 200 with
    // the state now and the first receipt time.
    site.set_time(START + 50).await;
    let again = site.comment(ada.account, &envelope).await;
    assert_eq!(again.assert_status(StatusCode::OK)["received_at"], START);
    assert_eq!(again.body["state"], "waiting");
    site.review().await;
    let after = site.comment(ada.account, &envelope).await;
    let body = after.assert_status(StatusCode::OK);
    assert_eq!(body["state"], "published");
    assert_eq!(body["received_at"], START);
    assert!(body["record"].is_string());
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM comments.comments")
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(rows, 1);
}

#[sqlx::test(migrations = false)]
async fn two_sends_at_once_make_one_comment(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = ada.comment(post, "Lovely.");
    let (a, b) = tokio::join!(
        site.comment(ada.account, &envelope),
        site.comment(ada.account, &envelope)
    );
    let mut statuses = [a.status, b.status];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::ACCEPTED]);
    assert_eq!(a.body["received_at"], b.body["received_at"]);
    assert_eq!(a.body["comment"], b.body["comment"]);
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM comments.comments")
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(rows, 1);
}

#[sqlx::test(migrations = false)]
async fn the_record_names_the_comment_the_post_the_writer_and_the_receipt(pool: sqlx::PgPool) {
    use ws_protocol::comment::PublishedComment;
    use ws_protocol::post::{DirectoryAnswers, KeyStatus};

    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    site.set_time(START + 7).await;
    let envelope = ada.comment(post, "Lovely.");
    site.comment(ada.account, &envelope)
        .await
        .assert_status(StatusCode::ACCEPTED);
    site.review().await;
    let own = site.own(ada.account, &comment_id(&envelope)).await;
    let record = unb64(own.body["record"].as_str().unwrap_or_default());
    let media = TestMediaKey::from_seed(&MEDIA_SEED);
    let directory = DirectoryAnswers::from_hub_records()
        .with_device_key(ada.key.verifying_key(), ada.account, KeyStatus::Active)
        .with_hub_media_key(media.verifying_key(), KeyStatus::Active);
    let now = ws_protocol::UnixTime::from_secs(START + 7);
    let shown = PublishedComment::verify_bytes(&record, &envelope, &directory, Some(&post), now)
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(shown.record().contents().received_at().as_secs(), START + 7);
    assert_eq!(shown.record().contents().account(), ada.account);
}

#[sqlx::test(migrations = false)]
async fn every_refusal_of_a_send_has_its_code(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let bob = site.writer(account(2), 2).await;
    let good = ada.comment(post, "Lovely.");
    let id = comment_id(&good);

    // The body and the path.
    site.put_raw(ada.account, &id, &json!({"comment": "***"}))
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.put_raw(
        ada.account,
        &id,
        &json!({"comment": b64(&good), "extra": 1}),
    )
    .await
    .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.put_raw(ada.account, "not-an-id", &json!({"comment": b64(&good)}))
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    let other = comment_id(&ada.comment(post, "Other."));
    site.put_raw(ada.account, &other, &json!({"comment": b64(&good)}))
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "comment_id_mismatch");
    let short = &good[..10];
    site.comment(ada.account, short)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.put_raw(
        ada.account,
        &id,
        &json!({"comment": b64(&good), "replaces": "nope"}),
    )
    .await
    .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    // Unsigned.
    site.send(request(
        "PUT",
        &format!("/comments/{id}"),
        None,
        axum::body::Body::from(json!({"comment": b64(&good)}).to_string()),
    ))
    .await
    .assert_refused(StatusCode::UNAUTHORIZED, "missing_signature");

    // The post.
    let elsewhere = ada.comment(ContentId::of(b"no such post"), "Lovely.");
    site.comment(ada.account, &elsewhere)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    // The signer and the account: a comment of ada sent by bob.
    site.comment(bob.account, &good)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    // A comment that names bob, signed with ada's key.
    let forged = ws_protocol::comment::Comment::new(
        bob.account,
        post,
        ws_protocol::UnixTime::from_secs(START),
        "Forged.",
    )
    .and_then(|c| c.sign(&ada.key))
    .unwrap_or_else(|err| panic!("{err}"));
    site.comment(ada.account, forged.as_bytes())
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_account");
    // A key the hub has no record of.
    let stranger = Writer {
        account: ada.account,
        key: device_key(77),
    };
    site.comment(ada.account, &stranger.comment(post, "Hi."))
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    // Bytes changed after signing.
    let mut changed = good.clone();
    let at = changed.windows(6).position(|w| w == b"Lovely").unwrap_or(0);
    changed[at] = b'M';
    site.comment(ada.account, &changed)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "bad_signature");
    // The time.
    let ahead = ada.comment_at(post, "From the future.", START + 301);
    site.comment(ada.account, &ahead)
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "not_yet_valid");
    let within = ada.comment_at(post, "Just in time.", START + 300);
    site.comment(ada.account, &within)
        .await
        .assert_status(StatusCode::ACCEPTED);
    // The publish rule, at and one past the limit.
    let longest = ada.comment(post, &"a".repeat(2000));
    site.comment(ada.account, &longest)
        .await
        .assert_status(StatusCode::ACCEPTED);
    let too_long = ada.comment(post, &"a".repeat(2001));
    site.comment(ada.account, &too_long)
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "too_long");
    // And in bytes: 10000, in clusters of eight bytes each.
    let heaviest = ada.comment(post, &"👍🏽".repeat(1250));
    site.comment(ada.account, &heaviest)
        .await
        .assert_status(StatusCode::ACCEPTED);
    let too_heavy = ada.comment(post, &format!("{}a", "👍🏽".repeat(1250)));
    site.comment(ada.account, &too_heavy)
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "too_long");
    let spaced = ada.comment(post, "Trailing space ");
    site.comment(ada.account, &spaced)
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "invalid_format");
    let decomposed = ada.comment(post, "Cafe\u{301}");
    site.comment(ada.account, &decomposed)
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "not_normalized");
    // A revoked key.
    site.set_time(START + 10).await;
    site.revoke(&bob).await;
    site.comment(bob.account, &bob.comment(post, "After the theft."))
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    // A deleted writer.
    let cy = site.writer(account(3), 3).await;
    let late = cy.comment(post, "Hello.");
    site.delete_account(cy.account).await;
    site.comment(cy.account, &late)
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
}

/// The reviewer reads the text and its language, nothing else. So the hub
/// refuses a comment that carries an extension, which it would otherwise
/// publish unread, and stores nothing of it.
#[sqlx::test(migrations = false)]
async fn a_comment_with_an_extension_is_refused_and_nothing_is_stored(pool: sqlx::PgPool) {
    use ws_protocol::comment::Comment;
    use ws_protocol::{Extension, UnixTime};
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    // An optional extension of a type no reader knows, signed correctly.
    let envelope = Comment::new(
        ada.account,
        post,
        UnixTime::from_secs(START),
        "Look at this.",
    )
    .and_then(|c| c.with_extensions(vec![Extension::new(3, b"unread")?]))
    .and_then(|c| c.sign(&ada.key))
    .unwrap_or_else(|err| panic!("{err}"));
    site.comment(ada.account, envelope.as_bytes())
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "unreviewed_extension");
    assert_eq!(site.rows_naming(ada.account).await, 0);
    site.own(ada.account, &comment_id(envelope.as_bytes()))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
}

#[sqlx::test(migrations = false)]
async fn a_deleted_writer_is_refused_before_its_key_is_checked(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = ada.comment(post, "Hello.");
    // The account is deleted, its key still recorded: the standing decides.
    sqlx::query("INSERT INTO test_identity.deleted (account) VALUES ($1)")
        .bind(&ada.account.as_bytes()[..])
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("DELETE FROM test_identity.accounts WHERE account = $1")
        .bind(&ada.account.as_bytes()[..])
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    site.comment(ada.account, &envelope)
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
    site.delete(ada.account, &comment_id(&envelope))
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
    site.mine(ada.account, "")
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
    // The switch answers the same on a post the hub holds and on one it
    // does not, so it tells a deleted caller nothing about a post.
    for any in [post, common::post("no such post")] {
        site.close(ada.account, any)
            .await
            .assert_refused(StatusCode::GONE, "account_deleted");
        site.open(ada.account, any)
            .await
            .assert_refused(StatusCode::GONE, "account_deleted");
    }
}

#[sqlx::test(migrations = false)]
async fn a_comment_on_a_deleted_post_or_of_a_deleted_author_is_refused(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let gone = post("gone");
    let orphan = post("orphan");
    site.publish_post(gone, account(9)).await;
    site.publish_post(orphan, account(8)).await;
    let ada = site.writer(account(1), 1).await;
    site.delete_post(gone).await;
    sqlx::query("INSERT INTO test_identity.deleted (account) VALUES ($1)")
        .bind(&account(8).as_bytes()[..])
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("DELETE FROM test_identity.accounts WHERE account = $1")
        .bind(&account(8).as_bytes()[..])
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    for post in [gone, orphan] {
        site.comment(ada.account, &ada.comment(post, "Hello."))
            .await
            .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
        site.page(post, "")
            .await
            .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    }
}

#[sqlx::test(migrations = false)]
async fn a_writer_deletes_its_comment_in_every_state_and_never_sends_it_again(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let waiting = ada.comment(post, "Waiting.");
    let published = ada.comment(post, "Published.");
    let rephrase = ada.comment(post, "rephrase this.");
    let held = ada.comment(post, "hold this.");
    for envelope in [&published, &rephrase, &held] {
        site.comment(ada.account, envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    site.review().await;
    site.comment(ada.account, &waiting)
        .await
        .assert_status(StatusCode::ACCEPTED);
    assert_eq!(
        site.page(post, "").await.comment_ids(),
        [comment_id(&published)]
    );

    for envelope in [&waiting, &published, &rephrase, &held] {
        let id = comment_id(envelope);
        // Another account cannot delete it, and learns nothing.
        site.delete(account(9), &id)
            .await
            .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
        site.delete(ada.account, &id)
            .await
            .assert_status(StatusCode::NO_CONTENT);
        site.delete(ada.account, &id)
            .await
            .assert_status(StatusCode::NO_CONTENT);
        site.own(ada.account, &id)
            .await
            .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
        site.comment(ada.account, envelope)
            .await
            .assert_refused(StatusCode::CONFLICT, "comment_deleted");
    }
    assert!(site.page(post, "").await.comment_ids().is_empty());
    assert!(site.mine(ada.account, "").await.comment_ids().is_empty());
    // A deleted waiting comment never reaches the reviewer.
    let before = site.reviewer.inputs().len();
    assert_eq!(site.review().await, ws_comments::Round::default());
    assert_eq!(site.reviewer.inputs().len(), before);
    site.delete(ada.account, &comment_id(&ada.comment(post, "Never sent.")))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
}

/// Comments the hub received at the same second are listed by comment id,
/// descending in the writer's list as the times are, and a page boundary
/// between two of them misses none and repeats none.
#[sqlx::test(migrations = false)]
async fn the_writer_s_list_orders_one_receipt_time_by_comment_id(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let mut ids = Vec::new();
    for i in 0..4 {
        let envelope = ada.comment(post, &format!("Same second {i}."));
        site.comment(ada.account, &envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
        ids.push(comment_id(&envelope));
    }
    ids.sort();
    ids.reverse();
    let mut listed = Vec::new();
    let mut query = "limit=1".to_owned();
    loop {
        let page = site.mine(ada.account, &query).await;
        listed.extend(page.comment_ids());
        match page.cursor() {
            Some(cursor) => query = format!("limit=1&cursor={cursor}"),
            None => break,
        }
    }
    assert_eq!(listed, ids);
    assert_eq!(site.mine(ada.account, "").await.comment_ids(), ids);
}

#[sqlx::test(migrations = false)]
async fn the_writer_s_list_holds_what_is_not_published_newest_first(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let mut ids = Vec::new();
    for (i, text) in ["Published.", "rephrase one.", "hold one."]
        .iter()
        .enumerate()
    {
        site.set_time(START + i as u64).await;
        let envelope = ada.comment(post, text);
        site.comment(ada.account, &envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
        ids.push(comment_id(&envelope));
    }
    site.review().await;
    let mut waiting = Vec::new();
    for i in 0..3u64 {
        site.set_time(START + 10 + i).await;
        let envelope = ada.comment(post, &format!("Waiting {i}."));
        site.comment(ada.account, &envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
        waiting.push(comment_id(&envelope));
    }
    let expected = [
        waiting[2].clone(),
        waiting[1].clone(),
        waiting[0].clone(),
        ids[2].clone(),
        ids[1].clone(),
    ];
    let first = site.mine(ada.account, "limit=2").await;
    assert_eq!(first.comment_ids(), expected[..2]);
    let cursor = first.cursor().unwrap_or_else(|| panic!("no cursor"));
    let second = site
        .mine(ada.account, &format!("limit=2&cursor={cursor}"))
        .await;
    assert_eq!(second.comment_ids(), expected[2..4]);
    let cursor = second.cursor().unwrap_or_else(|| panic!("no cursor"));
    let third = site
        .mine(ada.account, &format!("limit=2&cursor={cursor}"))
        .await;
    assert_eq!(third.comment_ids(), expected[4..]);
    assert_eq!(third.cursor(), None);
    // The signed answers for the keys that signed the page come with it.
    assert_eq!(
        third.body["directory"]["key_standings"],
        json!([b64(&TestHubDirectory::standing(&KeyId::of(
            ada.key.verifying_key()
        )))])
    );
    let all = site.mine(ada.account, "").await;
    let states: Vec<&str> = all.body["comments"]
        .as_array()
        .map(|list| {
            list.iter()
                .map(|c| c["state"].as_str().unwrap_or_default())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        states,
        ["waiting", "waiting", "waiting", "held", "rephrase"]
    );
    assert_eq!(all.body["comments"][3]["reason"], "threat");
    assert_eq!(all.body["comments"][4]["reason"], "mockery");
    // Another account's list is its own, and empty.
    assert!(site.mine(account(9), "").await.comment_ids().is_empty());
    // Bad queries.
    site.mine(ada.account, "limit=0")
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "invalid_limit");
    site.mine(ada.account, "cursor=zz")
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "invalid_cursor");
    site.mine(ada.account, "other=1")
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    let post_cursor = format!("01{}", "00".repeat(8));
    site.mine(ada.account, &format!("cursor={post_cursor}"))
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "invalid_cursor");
}

/// The writer sees its comment's record only once it is published: while
/// it waits, is sent back or is held, the record is null in every view
/// (section 7.3 of the protocol).
#[sqlx::test(migrations = false)]
async fn the_writer_sees_no_record_before_publication(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let reviewed: Vec<Vec<u8>> = ["Published.", "rephrase one.", "hold one."]
        .iter()
        .map(|text| ada.comment(post, text))
        .collect();
    for envelope in &reviewed {
        site.comment(ada.account, envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    site.review().await;
    let waiting = ada.comment(post, "Waiting.");
    site.comment(ada.account, &waiting)
        .await
        .assert_status(StatusCode::ACCEPTED);

    for (envelope, state) in [
        (&reviewed[1], "rephrase"),
        (&reviewed[2], "held"),
        (&waiting, "waiting"),
    ] {
        let own = site.own(ada.account, &comment_id(envelope)).await;
        let body = own.assert_status(StatusCode::OK);
        assert_eq!(body["state"], state);
        assert_eq!(body["record"], serde_json::Value::Null, "{state}");
    }
    let published = site.own(ada.account, &comment_id(&reviewed[0])).await;
    let record = published.assert_status(StatusCode::OK)["record"].clone();
    assert!(record.is_string(), "a published comment has its record");
    // The list gives the same views.
    let mine = site.mine(ada.account, "").await;
    for shown in mine.body["comments"].as_array().into_iter().flatten() {
        if shown["state"] == "published" {
            assert_eq!(shown["record"], record);
        } else {
            assert_eq!(shown["record"], serde_json::Value::Null);
        }
    }
}

/// `published_at` is the hub clock when the review published the comment,
/// not its receipt time, in the writer's view and in the post's list.
#[sqlx::test(migrations = false)]
async fn published_at_is_the_time_of_publication(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let ada = site.writer(account(1), 1).await;
    let envelope = ada.comment(post, "Lovely.");
    let id = comment_id(&envelope);
    let sent = site.comment(ada.account, &envelope).await;
    assert_eq!(
        sent.assert_status(StatusCode::ACCEPTED)["published_at"],
        serde_json::Value::Null
    );
    site.set_time(START + 100).await;
    site.review().await;

    let own = site.own(ada.account, &id).await;
    let body = own.assert_status(StatusCode::OK);
    assert_eq!(body["received_at"], START);
    assert_eq!(body["published_at"], START + 100);
    let page = site.page(post, "").await;
    assert_eq!(page.comment_ids(), [id]);
    assert_eq!(page.body["comments"][0]["published_at"], START + 100);
}

/// The post's list leaves out the comments of a deleted writer from the
/// moment the deletion commits, even while the directory still answers
/// for the writer's key and before the deletion handler has run.
#[sqlx::test(migrations = false)]
async fn the_post_s_list_leaves_out_a_deleted_writer_whose_keys_still_answer(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    site.publish_post(post, account(9)).await;
    let mut sent = Vec::new();
    for (i, (seed, text)) in [(1, "Ada's."), (2, "Bob's."), (3, "Cy's.")]
        .into_iter()
        .enumerate()
    {
        let writer = site.writer(account(seed), seed).await;
        site.set_time(START + i as u64).await;
        let envelope = writer.comment_at(post, text, START + i as u64);
        site.comment(writer.account, &envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
        sent.push((writer.account, comment_id(&envelope)));
    }
    site.review().await;
    let ids: Vec<String> = sent.iter().map(|(_, id)| id.clone()).collect();
    assert_eq!(site.all_published(post, 50).await, ids);

    // The middle writer, in the order of the list and of the accounts, so
    // that a filter that looks only at the first or the last writer fails.
    site.delete_account_keeping_its_keys(sent[1].0).await;
    let kept = [ids[0].clone(), ids[2].clone()];
    assert_eq!(site.all_published(post, 50).await, kept);
    let page = site.page(post, "").await;
    assert_eq!(page.comment_ids(), kept);
    assert_eq!(page.cursor(), None);
}

#[sqlx::test(migrations = false)]
async fn signed_reads_take_no_body_and_no_query(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let id = ContentId::of(b"x").to_text();
    site.call("GET", &format!("/comments/{id}?a=1"), Some(account(1)))
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.send(request(
        "DELETE",
        &format!("/comments/{id}"),
        Some(account(1)),
        axum::body::Body::from("x"),
    ))
    .await
    .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.call("GET", "/comments/nope", Some(account(1)))
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
}

#[sqlx::test(migrations = false)]
async fn the_post_s_author_hides_a_comment_and_shows_it_again_in_its_place(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    let author = account(9);
    site.publish_post(post, author).await;
    let ada = site.writer(account(1), 1).await;
    let [first, hidden, last] = ["First.", "Second.", "Third."].map(|t| ada.comment(post, t));
    for (at, envelope) in (START..).zip([&first, &hidden, &last]) {
        site.set_time(at).await;
        site.comment(ada.account, envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
        site.review().await;
    }
    site.set_time(START + 3).await;
    let waiting = ada.comment(post, "Waiting.");
    site.comment(ada.account, &waiting)
        .await
        .assert_status(StatusCode::ACCEPTED);
    let [first, hidden, last, waiting] = [&first, &hidden, &last, &waiting].map(|e| comment_id(e));
    let path = |id: &str| format!("/comments/{id}/hidden");
    let hidden_list = format!("/comments/by-post/{}/hidden", post.to_text());

    // Twice, and twice at once, end in one state.
    site.call("PUT", &path(&hidden), Some(author))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let hide = path(&hidden);
    let (one, two) = tokio::join!(
        site.call("PUT", &hide, Some(author)),
        site.call("PUT", &hide, Some(author)),
    );
    one.assert_status(StatusCode::NO_CONTENT);
    two.assert_status(StatusCode::NO_CONTENT);
    // Out of the post's list, and pages of one go across it.
    assert_eq!(
        site.all_published(post, 1).await,
        [first.clone(), last.clone()]
    );
    // The writer sees it hidden, with no reason, among its own comments.
    let own = site.own(ada.account, &hidden).await;
    let own = own.assert_status(StatusCode::OK);
    assert_eq!(own["state"], "hidden");
    assert_eq!(own["reason"], json!(null));
    assert_eq!(
        site.mine(ada.account, "").await.comment_ids(),
        [waiting.clone(), hidden.clone()]
    );
    // Only the author finds it in the list of what it hid.
    assert_eq!(
        site.call("GET", &hidden_list, Some(author))
            .await
            .comment_ids(),
        std::slice::from_ref(&hidden)
    );
    site.call("GET", &hidden_list, Some(ada.account))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    // Each list of the post refuses a cursor of the other.
    let of_published = format!("cursor=01{}", "00".repeat(8));
    site.call(
        "GET",
        &format!("{hidden_list}?{of_published}"),
        Some(author),
    )
    .await
    .assert_refused(StatusCode::BAD_REQUEST, "invalid_cursor");
    // The hidden list pages by the cursor it hands out.
    site.call("PUT", &path(&last), Some(author))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let page = site
        .call("GET", &format!("{hidden_list}?limit=1"), Some(author))
        .await;
    assert_eq!(page.comment_ids(), std::slice::from_ref(&hidden));
    let cursor = page.cursor().unwrap_or_default();
    let page = site
        .call(
            "GET",
            &format!("{hidden_list}?limit=1&cursor={cursor}"),
            Some(author),
        )
        .await;
    assert_eq!(page.comment_ids(), std::slice::from_ref(&last));
    assert_eq!(page.cursor(), None);
    site.call("DELETE", &path(&last), Some(author))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    // Nobody but the post's author hides or shows a comment, and the
    // author none that is not published or hidden: the same 404 as for an
    // id the hub never received.
    let never = ContentId::of(b"never sent").to_text();
    for (caller, id) in [
        (ada.account, &first),
        (ada.account, &hidden),
        (author, &waiting),
        (author, &never),
    ] {
        for method in ["PUT", "DELETE"] {
            site.call(method, &path(id), Some(caller))
                .await
                .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
        }
    }
    // Its writer cannot replace it.
    site.replace(ada.account, &ada.comment(post, "Again."), &hidden)
        .await
        .assert_refused(StatusCode::CONFLICT, "not_replaceable");

    // Shown again, twice, it is back in its place.
    for _ in 0..2 {
        site.call("DELETE", &path(&hidden), Some(author))
            .await
            .assert_status(StatusCode::NO_CONTENT);
    }
    assert_eq!(
        site.all_published(post, 1).await,
        [first.clone(), hidden.clone(), last.clone()]
    );
    assert!(
        site.call("GET", &hidden_list, Some(author))
            .await
            .comment_ids()
            .is_empty()
    );

    // The writer deletes a hidden comment, and it is gone for the author.
    site.call("PUT", &path(&last), Some(author))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.delete(ada.account, &last)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.call("DELETE", &path(&last), Some(author))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
    assert_eq!(site.all_published(post, 50).await, [first, hidden]);
}

#[sqlx::test(migrations = false)]
async fn the_post_s_author_pins_one_comment_which_the_first_page_names(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    let author = account(9);
    site.publish_post(post, author).await;
    let ada = site.writer(account(1), 1).await;
    let ben = site.writer(account(2), 2).await;
    let (first, last) = (ada.comment(post, "First."), ben.comment(post, "Last."));
    for (at, who, envelope) in [(START, &ada, &first), (START + 1, &ben, &last)] {
        site.set_time(at).await;
        site.comment(who.account, envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
        site.review().await;
    }
    let waiting = ada.comment(post, "Waiting.");
    site.comment(ada.account, &waiting)
        .await
        .assert_status(StatusCode::ACCEPTED);
    let [first, last, waiting] = [&first, &last, &waiting].map(|e| comment_id(e));
    let path = |id: &str| format!("/comments/{id}/pinned");
    let pinned = async || {
        let page = site.page(post, "limit=1").await;
        page.assert_status(StatusCode::OK)["pinned"].clone()
    };
    assert_eq!(pinned().await, json!(null));

    // Pinning another replaces it, and a repeat changes nothing.
    for id in [&first, &last, &last] {
        site.call("PUT", &path(id), Some(author))
            .await
            .assert_status(StatusCode::NO_CONTENT);
    }
    // The page has it although the comment itself comes later, with what a
    // reader needs to verify it, and it keeps its place in the list.
    let page = site.page(post, "limit=1").await;
    let second = site
        .page(post, &format!("limit=1&cursor={}", page.cursor().unwrap()))
        .await;
    let (page, second) = (
        page.assert_status(StatusCode::OK),
        second.assert_status(StatusCode::OK),
    );
    assert_eq!(page["pinned"], second["comments"][0]);
    assert_eq!(page["pinned"]["comment_id"], last);
    assert_eq!(second["pinned"], json!(null));
    let standings =
        |page: &serde_json::Value| page["directory"]["key_standings"].as_array().unwrap().len();
    assert_eq!((standings(page), standings(second)), (2, 1));
    assert_eq!(
        site.all_published(post, 1).await,
        [first.clone(), last.clone()]
    );

    // Nobody but the post's author pins, and only what is published there.
    let never = ContentId::of(b"never sent").to_text();
    for (caller, id) in [
        (ada.account, &first),
        (ben.account, &last),
        (author, &waiting),
        (author, &never),
    ] {
        for method in ["PUT", "DELETE"] {
            site.call(method, &path(id), Some(caller))
                .await
                .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
        }
    }

    // Taking away a pin that is not there leaves the other one.
    for (id, left) in [(&first, json!(last)), (&last, json!(null))] {
        site.call("DELETE", &path(id), Some(author))
            .await
            .assert_status(StatusCode::NO_CONTENT);
        assert_eq!(pinned().await["comment_id"], left);
    }
}

#[sqlx::test(migrations = false)]
async fn a_pin_falls_with_its_comment_and_does_not_come_back(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    let author = account(9);
    site.publish_post(post, author).await;
    let ada = site.writer(account(1), 1).await;
    let ben = site.writer(account(2), 2).await;
    let texts = ["Hidden.", "Withheld.", "Blocked.", "Deleted."];
    let envelopes = texts.map(|text| ada.comment(post, text));
    let bens = ben.comment(post, "Of an account that goes.");
    for (who, envelope) in envelopes.iter().map(|e| (&ada, e)).chain([(&ben, &bens)]) {
        site.comment(who.account, envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    site.review_until_idle().await;
    let pin = async |id: &str| {
        site.call("PUT", &format!("/comments/{id}/pinned"), Some(author))
            .await
            .assert_status(StatusCode::NO_CONTENT);
        let page = site.page(post, "").await;
        assert_eq!(
            page.assert_status(StatusCode::OK)["pinned"]["comment_id"],
            id
        );
    };
    let fallen = async |why: &str| {
        let page = site.page(post, "").await;
        assert_eq!(
            page.assert_status(StatusCode::OK)["pinned"],
            json!(null),
            "{why}"
        );
    };
    let [hidden, withheld, blocked, deleted] = envelopes.each_ref().map(|e| comment_id(e));

    pin(&hidden).await;
    for (method, why) in [("PUT", "hidden"), ("DELETE", "shown again")] {
        site.call(method, &format!("/comments/{hidden}/hidden"), Some(author))
            .await
            .assert_status(StatusCode::NO_CONTENT);
        fallen(why).await;
    }
    pin(&withheld).await;
    assert!(site.withhold(&withheld, [7; 16]).await);
    fallen("withheld").await;
    site.lift(&withheld, [7; 16]).await;
    fallen("lifted").await;
    pin(&deleted).await;
    site.delete(ada.account, &deleted)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    fallen("deleted").await;
    pin(&blocked).await;
    TestBlockCheck::block(&site.pool, author, ada.account).await;
    let event = ws_core::AccountBlocked {
        blocker: hex(author.as_bytes()),
        blocked: hex(ada.account.as_bytes()),
    };
    let mut tx = site.pool.begin().await.unwrap();
    ws_core::publish(&mut tx, &event).await.unwrap();
    tx.commit().await.unwrap();
    site.run_outbox().await;
    fallen("blocked").await;
    // Before the erasure ran, too, although the pin still stands then.
    pin(&comment_id(&bens)).await;
    site.delete_account_keeping_its_keys(ben.account).await;
    fallen("of a deleted account").await;
    site.run_outbox().await;
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM comments.pins")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[sqlx::test(migrations = false)]
async fn a_withheld_comment_answers_as_deleted_but_to_its_writer_until_its_case_lifts(
    pool: sqlx::PgPool,
) {
    let site = Site::start(pool).await;
    let post = post("a photo");
    let author = account(9);
    site.publish_post(post, author).await;
    let ada = site.writer(account(1), 1).await;
    let envelopes = ["Published.", "Hidden.", "Kept.", "Deleted."].map(|t| ada.comment(post, t));
    for envelope in &envelopes {
        site.comment(ada.account, envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    site.review().await;
    let [published, hidden, kept, deleted] = envelopes.each_ref().map(|e| comment_id(e));
    let places = site.all_published(post, 50).await;
    let path = |id: &str| format!("/comments/{id}/hidden");
    site.call("PUT", &path(&hidden), Some(author))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.delete(ada.account, &deleted)
        .await
        .assert_status(StatusCode::NO_CONTENT);

    // A published and a hidden comment are withheld; a second case keeps
    // the first. A deleted comment and an unknown id withhold nothing.
    let (case, later) = ([1; 16], [2; 16]);
    for id in [&published, &hidden, &published] {
        assert!(site.withhold(id, case).await, "{id}");
    }
    assert!(site.withhold(&published, later).await);
    // Each keeps whether it was hidden, for a later lifting.
    for (id, was_hidden) in [(&published, false), (&hidden, true)] {
        let bytes = ContentId::from_text(id).unwrap_or_else(|err| panic!("{err:?}"));
        let stored: bool = sqlx::query_scalar(
            "SELECT withheld_hidden FROM comments.comments WHERE comment_id = $1",
        )
        .bind(&bytes.to_bytes()[..])
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(stored, was_hidden, "{id}");
    }
    let never = ContentId::of(b"never sent").to_text();
    for id in [&deleted, &never] {
        assert!(!site.withhold(id, case).await, "{id}");
    }

    // Out of every list, and the post's author cannot show either.
    assert_eq!(
        site.all_published(post, 50).await,
        std::slice::from_ref(&kept)
    );
    let hidden_list = format!("/comments/by-post/{}/hidden", post.to_text());
    assert!(
        site.call("GET", &hidden_list, Some(author))
            .await
            .comment_ids()
            .is_empty()
    );
    for id in [&published, &hidden] {
        for method in ["PUT", "DELETE"] {
            site.call(method, &path(id), Some(author))
                .await
                .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
        }
        // The writer's own reads answer as for a deleted comment, and so
        // does sending it again.
        site.own(ada.account, id)
            .await
            .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
    }
    assert!(site.mine(ada.account, "").await.comment_ids().is_empty());
    site.comment(ada.account, &envelopes[0])
        .await
        .assert_refused(StatusCode::CONFLICT, "comment_deleted");

    // The writer alone reads it, with the case.
    let withheld = |id: &str| format!("/comments/withheld/{id}");
    let read = site
        .call("GET", &withheld(&published), Some(ada.account))
        .await;
    assert_eq!(
        *read.assert_status(StatusCode::OK),
        json!({"comment_id": published, "post_id": post.to_text(), "case_id": hex(&case),
               "received_at": START, "published_at": START, "comment": b64(&envelopes[0]),
               "directory": {"key_standings": [b64(&TestHubDirectory::standing(&KeyId::of(ada.key.verifying_key())))],
                             "hub_key_certificates": []}})
    );
    for (caller, id) in [
        (author, &published),
        (ada.account, &kept),
        (ada.account, &deleted),
    ] {
        site.call("GET", &withheld(id), Some(caller))
            .await
            .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
    }
    let exported = site.export(ada.account).await;
    let state = |id: &str| {
        exported
            .iter()
            .find(|r| r["data"]["comment_id"] == id)
            .map(|r| (r["data"]["state"].clone(), r["data"]["record"].clone()))
    };
    assert_eq!(state(&published), Some((json!("withheld"), json!(null))));

    // Its writer may delete it, and then it is gone for good.
    site.delete(ada.account, &published)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.call("GET", &withheld(&published), Some(ada.account))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
    assert!(!site.withhold(&published, case).await);

    // A lifting by another case, or of a deleted comment, changes nothing.
    assert!(site.withhold(&kept, later).await);
    for (id, by) in [(&hidden, later), (&kept, case), (&published, case)] {
        site.lift(id, by).await;
    }
    assert!(site.all_published(post, 50).await.is_empty());
    let hidden_ids = site.call("GET", &hidden_list, Some(author)).await;
    assert!(hidden_ids.comment_ids().is_empty());
    // By its case, it puts a comment back in the state it had, in its
    // place; a second one changes nothing.
    for _ in 0..2 {
        site.lift(&hidden, case).await;
        site.lift(&kept, later).await;
    }
    assert_eq!(
        site.call("GET", &hidden_list, Some(author))
            .await
            .comment_ids(),
        std::slice::from_ref(&hidden)
    );
    site.call("DELETE", &path(&hidden), Some(author))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let back: Vec<String> = places
        .into_iter()
        .filter(|id| *id == hidden || *id == kept)
        .collect();
    assert_eq!(site.all_published(post, 50).await, back);
    for id in [&hidden, &kept] {
        site.call("GET", &withheld(id), Some(ada.account))
            .await
            .assert_refused(StatusCode::NOT_FOUND, "comment_not_found");
    }
}

// Closing comments for a post.

#[sqlx::test(migrations = false)]
async fn closing_and_opening_comments(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let p = post("a photo");
    let author = account(9);
    site.publish_post(p, author).await;
    let ada = site.writer(account(1), 1).await;
    site.add_account(account(2)).await;

    // Only the author can switch; another account and an unknown post get 404.
    site.close(account(2), p)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    site.open(account(2), p)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    site.close(author, post("no such post"))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");

    // The list says comments are open.
    assert_eq!(
        site.page(p, "")
            .await
            .assert_status(StatusCode::OK)
            .get("closed"),
        None
    );

    // Publish a comment, then close.
    let published = ada.comment(p, "Published before the switch.");
    site.comment(ada.account, &published)
        .await
        .assert_status(StatusCode::ACCEPTED);
    site.review().await;
    let ids = site.page(p, "").await.comment_ids();
    assert_eq!(ids.len(), 1);

    site.close(author, p)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    // Idempotent.
    site.close(author, p)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    // The list says closed, and published comments stay.
    let reply = site.page(p, "").await;
    let body = reply.assert_status(StatusCode::OK);
    assert_eq!(body["closed"], true);
    assert_eq!(reply.comment_ids(), ids);

    // A send under a closed post is refused and costs no review.
    let before = site.reviewer.texts().len();
    let refused = ada.comment(p, "Great work!");
    site.comment(ada.account, &refused)
        .await
        .assert_refused(StatusCode::CONFLICT, "comments_closed");
    assert_eq!(site.reviewer.texts().len(), before);
    site.review().await;
    assert_eq!(site.reviewer.texts().len(), before);

    // Open again (idempotent), the list says open, and new comments go through.
    site.open(author, p)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.open(author, p)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    assert_eq!(
        site.page(p, "")
            .await
            .assert_status(StatusCode::OK)
            .get("closed"),
        None
    );
    let after = ada.comment(p, "Now accepted.");
    site.comment(ada.account, &after)
        .await
        .assert_status(StatusCode::ACCEPTED);
    site.review().await;
    assert_eq!(site.page(p, "").await.comment_ids().len(), 2);
}

#[sqlx::test(migrations = false)]
async fn a_waiting_comment_is_deferred_while_comments_are_off(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let p = post("a photo");
    let author = account(9);
    site.publish_post(p, author).await;
    let ada = site.writer(account(1), 1).await;

    // Send a comment while comments are open.
    let envelope = ada.comment(p, "Looks good.");
    site.comment(ada.account, &envelope)
        .await
        .assert_status(StatusCode::ACCEPTED);

    // Close before the review runs.
    site.close(author, p)
        .await
        .assert_status(StatusCode::NO_CONTENT);

    // The review defers it: the reviewer is never asked.
    let round = site.review().await;
    assert_eq!(round.decided, 0);
    assert!(site.reviewer.texts().is_empty());
    assert_eq!(site.state_of(ada.account, &envelope).await, "waiting");
    assert!(site.page(p, "").await.comment_ids().is_empty());

    // Open comments and advance past the deferral, then review: it publishes.
    site.open(author, p)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.set_time(START + 3601).await;
    site.review().await;
    assert_eq!(site.state_of(ada.account, &envelope).await, "published");
    assert_eq!(site.page(p, "").await.comment_ids().len(), 1);
}

#[sqlx::test(migrations = false)]
async fn a_post_for_followers_takes_comments_of_followers_and_its_author_only(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let p = post("a photo");
    let author = site.writer(account(9), 9).await;
    let (fan, other) = (
        site.writer(account(1), 1).await,
        site.writer(account(2), 2).await,
    );
    site.publish_post(p, author.account).await;
    TestGraph::follow(&site.pool, fan.account, author.account).await;
    let standing = other.comment(p, "Written before.");
    let sent = site.comment(other.account, &standing).await;
    sent.assert_status(StatusCode::ACCEPTED);
    site.review().await;
    let waiting = other.comment(p, "Waiting then.");
    let sent = site.comment(other.account, &waiting).await;
    sent.assert_status(StatusCode::ACCEPTED);

    // From nobody to followers: the later choice stands.
    for set in [
        site.close(author.account, p).await,
        site.limit(author.account, p).await,
    ] {
        set.assert_status(StatusCode::NO_CONTENT);
    }
    let page = site.page(p, "").await;
    let body = page.assert_status(StatusCode::OK);
    assert_eq!(body["followers_only"], true);
    assert_eq!(body.get("closed"), None);

    for by in [&fan, &author] {
        let taken = site.comment(by.account, &by.comment(p, "From me.")).await;
        taken.assert_status(StatusCode::ACCEPTED);
    }
    // Whom the author blocks reads what everybody reads who does not follow.
    let refused = other.comment(p, "And me?");
    for blocked in [false, true] {
        if blocked {
            TestBlockCheck::block(&site.pool, author.account, other.account).await;
        }
        site.comment(other.account, &refused)
            .await
            .assert_refused(StatusCode::CONFLICT, "followers_only");
    }
    TestBlockCheck::unblock(&site.pool).await;

    // What stands stays. What waited is put off, and what followers sent is not.
    site.review().await;
    assert_eq!(site.state_of(other.account, &waiting).await, "waiting");
    assert_eq!(site.page(p, "").await.comment_ids().len(), 3);

    let back = site.close(author.account, p).await;
    back.assert_status(StatusCode::NO_CONTENT);
    let late = fan.comment(p, "Too late.");
    site.comment(fan.account, &late)
        .await
        .assert_refused(StatusCode::CONFLICT, "comments_closed");
}

#[sqlx::test(migrations = false)]
async fn a_verdict_under_a_closed_post_defers_the_comment(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let p = post("a photo");
    let author = account(9);
    site.publish_post(p, author).await;
    let ada = site.writer(account(1), 1).await;

    // Send a comment, let the reviewer hold it at the gate.
    let envelope = ada.comment(p, "slow good comment");
    site.comment(ada.account, &envelope)
        .await
        .assert_status(StatusCode::ACCEPTED);
    let mut gate = site.reviewer.slow_gate();

    // Start the review in a background task; it claims the comment and
    // asks the reviewer, which waits at the gate.
    let state = site.state.clone();
    let review = tokio::spawn(async move { ws_comments::review_round(&state).await });
    gate.arrival().await;

    // The reviewer holds the comment. Close comments now.
    site.close(author, p)
        .await
        .assert_status(StatusCode::NO_CONTENT);

    // Let the reviewer answer. apply sees the post is closed and defers.
    gate.open();
    let round = review.await.unwrap().unwrap();
    assert_eq!(round.decided, 0);
    assert_eq!(round.unchanged, 1);
    assert_eq!(site.state_of(ada.account, &envelope).await, "waiting");
    assert!(site.page(p, "").await.comment_ids().is_empty());
}

#[sqlx::test(migrations = false)]
async fn a_block_refuses_comments_both_ways_also_one_that_waited_for_it(pool: sqlx::PgPool) {
    let site = Site::start(pool).await;
    let ada = site.writer(account(1), 1).await;
    let ben = site.writer(account(2), 2).await;
    let (adas, bens) = (post("of ada"), post("of ben"));
    site.publish_post(adas, ada.account).await;
    site.publish_post(bens, ben.account).await;

    let mut block = site.pool.begin().await.unwrap();
    TestBlockCheck::block(&mut *block, ada.account, ben.account).await;
    let (sender, writer) = (site.clone(), ben.account);
    let envelope = ben.comment(adas, "In the moment of the block.");
    let sent = tokio::spawn(async move { sender.comment(writer, &envelope).await });
    site::lock_waiters(&site.pool, 1).await;
    block.commit().await.unwrap();
    sent.await
        .unwrap()
        .assert_refused(StatusCode::CONFLICT, "comment_not_allowed");

    site.comment(ada.account, &ada.comment(bens, "Nor this way."))
        .await
        .assert_refused(StatusCode::CONFLICT, "comment_not_allowed");
}

#[sqlx::test(migrations = false)]
async fn a_block_hides_what_the_blocked_account_wrote_under_the_blocker_s_posts(
    pool: sqlx::PgPool,
) {
    let site = Site::start(pool).await;
    let ada = site.writer(account(1), 1).await;
    let ben = site.writer(account(2), 2).await;
    let (adas, bens) = (post("of ada"), post("of ben"));
    site.publish_post(adas, ada.account).await;
    site.publish_post(bens, ben.account).await;
    let (shown, withheld) = (ben.comment(adas, "One."), ben.comment(adas, "Two."));
    let (own, other) = (ada.comment(adas, "Mine."), ada.comment(bens, "Yours."));
    for (who, envelope) in [
        (&ben, &shown),
        (&ben, &withheld),
        (&ada, &own),
        (&ada, &other),
    ] {
        site.comment(who.account, envelope)
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    site.review_until_idle().await;
    let case = [7; 16];
    assert!(site.withhold(&comment_id(&withheld), case).await);
    let publish = async || {
        let event = ws_core::AccountBlocked {
            blocker: hex(ada.account.as_bytes()),
            blocked: hex(ben.account.as_bytes()),
        };
        let mut tx = site.pool.begin().await.unwrap();
        ws_core::publish(&mut tx, &event).await.unwrap();
        tx.commit().await.unwrap();
    };

    // An event whose block ada is lifting changes nothing, also when ben
    // blocks ada by then.
    TestBlockCheck::block(&site.pool, ada.account, ben.account).await;
    publish().await;
    let mut lift = site.pool.begin().await.unwrap();
    TestBlockCheck::unblock(&mut *lift).await;
    TestBlockCheck::block(&mut *lift, ben.account, ada.account).await;
    let worker = site.clone();
    let handled = tokio::spawn(async move { worker.run_outbox().await });
    site::lock_waiters(&site.pool, 1).await;
    lift.commit().await.unwrap();
    handled.await.unwrap();
    assert_eq!(site.state_of(ben.account, &shown).await, "published");

    // More of them than one transaction hides.
    sqlx::query(
        "INSERT INTO comments.comments
         SELECT (jsonb_populate_record(c, jsonb_build_object(
             'comment_id', substring(comment_id FOR 29) || int4send(i), 'position', 1000 + i))).*
         FROM comments.comments c, generate_series(1, 100) i
         WHERE comment_id = decode($1, 'hex')",
    )
    .bind(comment_id(&shown))
    .execute(&site.pool)
    .await
    .unwrap();
    TestBlockCheck::block(&site.pool, ada.account, ben.account).await;
    publish().await;
    site.run_outbox().await;
    TestBlockCheck::unblock(&site.pool).await;
    site.lift(&comment_id(&withheld), case).await;
    assert_eq!(site.all_published(adas, 50).await, [comment_id(&own)]);
    assert_eq!(site.all_published(bens, 50).await, [comment_id(&other)]);
    assert_eq!(site.state_of(ben.account, &withheld).await, "hidden");
}
