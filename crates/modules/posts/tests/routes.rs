//! Reading, deleting, withholding for a moderation decision, rotating the
//! hub media key, the outbox, the API description, and the rule that no
//! answer holds a count.

use crate::common;

use std::sync::atomic::{AtomicBool, Ordering};

use axum::body::Body;
use axum::http::StatusCode;
use common::*;
use serde_json::Value;
use sqlx::PgPool;
use ws_core::{AppState, ContentCases, LookupFuture, PostRemoved, PostStanding, PublishedPosts};
use ws_posts::{Code, PostsRecords};
use ws_protocol::ContentId;
use ws_protocol::post::AspectRatio;

#[sqlx::test(migrations = false)]
async fn unknown_and_deleted_posts_read_the_same(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("Here and gone.");
    let id = post_id(&envelope);
    site.publish(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    site.read(&id).await.assert_status(StatusCode::OK);
    site.delete(quill.account, &id)
        .await
        .assert_status(StatusCode::NO_CONTENT);

    let deleted = site.read(&id).await;
    deleted.assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    let never = site.read(&post_id(b"never published")).await;
    never.assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    assert_eq!(deleted.body, never.body);
    assert_eq!(deleted.headers, never.headers);
}

#[sqlx::test(migrations = false)]
async fn a_read_refuses_a_malformed_id_or_a_query(pool: PgPool) {
    let site = Site::start(pool).await;
    for bad in ["abc", &"AB".repeat(33), &format!("02{}", "ab".repeat(32))] {
        site.read(bad)
            .await
            .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    }
    let id = post_id(b"x");
    site.call("GET", &format!("/posts/{id}?a=1"), None)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.call("GET", &format!("/posts/{id}?%zz"), None)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
}

#[sqlx::test(migrations = false)]
async fn a_post_whose_key_was_revoked_at_its_receipt_time_is_not_served(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let at_r = quill.post("Received at R.");
    site.publish(&quill, &at_r)
        .await
        .assert_status(StatusCode::CREATED);
    site.set_clock(START + 1).await;
    // A post received one second later, to tell the two apart by time.
    let later = quill.post_at(&["Received after."], START + 1);
    site.publish(&quill, &later)
        .await
        .assert_status(StatusCode::CREATED);

    // R equals the receipt time of the first post and comes before the
    // second's: neither is served.
    site.revoke_at(quill.key_id(), START).await;
    site.read(&post_id(&at_r))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    site.read(&post_id(&later))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    assert!(
        site.account_page(quill.account, "")
            .await
            .post_ids()
            .is_empty()
    );

    // R one second after the first receipt time serves the first post. The
    // answer holds no unsigned key standing, and the post verifies with the
    // hub's own record of R.
    site.revoke_at(quill.key_id(), START + 1).await;
    let read = site.read(&post_id(&at_r)).await;
    let body = read.assert_status(StatusCode::OK);
    assert!(body.get("keys").is_none(), "{body:#}");
    let configured = TestMediaKey::from_seed(&MEDIA_SEED);
    site.verify_read(&read, configured.verifying_key(), START + 1)
        .await;
    site.read(&post_id(&later))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    assert_eq!(
        site.account_page(quill.account, "").await.post_ids(),
        [post_id(&at_r)]
    );
}

#[sqlx::test(migrations = false)]
async fn a_post_is_deleted_by_its_own_account_only(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = account(2);
    let envelope = quill.post("Mine.");
    let id = post_id(&envelope);
    site.publish(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);

    // Another account, an unknown post and a malformed id.
    site.delete(wren, &id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    let unknown = site.delete(quill.account, &post_id(b"unknown")).await;
    unknown.assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    site.delete(quill.account, "abc")
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    // No signature, a query, a body.
    site.call("DELETE", &format!("/posts/{id}"), None)
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    site.call("DELETE", &format!("/posts/{id}?x=1"), Some(quill.account))
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.send(request(
        "DELETE",
        &format!("/posts/{id}"),
        Some(quill.account),
        Body::from("{}"),
    ))
    .await
    .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.read(&id).await.assert_status(StatusCode::OK);

    // The owner deletes it, and deleting again is no error.
    for _ in 0..2 {
        let reply = site.delete(quill.account, &id).await;
        reply.assert_status(StatusCode::NO_CONTENT);
        assert_eq!(reply.header("cache-control"), Some("no-store"));
    }
    // Another account still learns nothing about it.
    site.delete(wren, &id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    assert_eq!(site.events("posts.post_deleted").await, 1);

    // The row keeps the id and nothing of the post.
    let kept: (bool, Option<Vec<u8>>, Option<Vec<u8>>) =
        sqlx::query_as("SELECT deleted, envelope, record FROM posts.posts")
            .fetch_one(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(kept, (true, None, None));
}

/// Delivers `moderation.post_removed` for the post `id` of `creator`, in
/// the case `case`, through the outbox.
async fn remove(site: &Site, case: [u8; 16], id: &str, creator: &Creator) {
    let event = PostRemoved {
        case_id: case.iter().map(|b| format!("{b:02x}")).collect(),
        post_id: id.to_owned(),
        account: Some(id_of(creator)),
        delist_media: false,
    };
    let mut tx = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    ws_core::publish(&mut tx, &event)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    site.run_outbox().await;
}

/// A moderator's removal withholds a post from every route and from the
/// modules that ask for published posts, as a deletion would, and the hub
/// keeps the post with its manifest: through the event of a decision an
/// earlier version recorded, and through `PublishedPosts::withhold`, which
/// then finds it withheld and changes nothing. Its author alone reads it
/// at `GET /posts/withheld/{post_id}`, which serves no published, deleted
/// or unknown post and none withheld for its key. A deleted post is not
/// withheld.
#[sqlx::test(migrations = false)]
async fn a_removed_post_is_withheld_everywhere_and_kept(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let reader = account(2);
    site.follow(reader, quill.account).await;
    let images = [Image::new(1, 1200, 1500)];
    let manifest = quill.manifest(&images);
    let manifest_id = site.accept_manifest(&quill, &manifest, &images).await;
    let envelope = quill.image_post(
        &manifest,
        vec![images[0].block(AspectRatio::Portrait4x5, "")],
    );
    let id = post_id(&envelope);
    let record = site.publish(&quill, &envelope).await;
    record.assert_status(StatusCode::CREATED);
    let post = ContentId::from_text(&id).unwrap_or_else(|err| panic!("{err}"));
    let unknown = site.withheld(Some(reader), &post_id(b"unknown")).await;
    unknown.assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    assert_eq!(
        site.withheld(Some(quill.account), &id).await,
        unknown,
        "published"
    );
    let published = || async {
        let mut tx = site
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let locked = PostsRecords::default()
            .lock_post(&mut tx, &post, None)
            .await
            .ok()
            .flatten();
        let listed = PostsRecords::default()
            .post_accounts(&mut tx, &[post], None)
            .await
            .unwrap_or_default();
        tx.rollback().await.unwrap_or_else(|err| panic!("{err}"));
        (locked, listed.len())
    };
    assert_eq!(published().await, (Some(quill.account), 1));

    for (case, by_event) in [([1; 16], true), ([2; 16], false)] {
        match by_event {
            true => remove(&site, case, &id, &quill).await,
            false => assert!(withhold(&site, post, case).await),
        }
        site.read(&id)
            .await
            .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
        assert!(
            site.account_page(quill.account, "")
                .await
                .post_ids()
                .is_empty()
        );
        assert!(site.feed(reader, "").await.post_ids().is_empty());
        assert_eq!(published().await, (None, 0));
        // Only its author reads it, as published, with the first case.
        let read = site.withheld(Some(quill.account), &id).await;
        let body = read.assert_status(StatusCode::OK);
        assert_eq!(unb64(body["post"].as_str().unwrap_or_default()), envelope);
        assert_eq!(read.record(), record.record());
        assert_eq!(
            unb64(body["manifest"].as_str().unwrap_or_default()),
            manifest
        );
        assert_eq!(body["case_id"], hex(&[1; 16]));
        assert_eq!(read.header("cache-control"), Some("no-store"));
        assert_eq!(
            site.withheld(Some(reader), &id).await,
            unknown,
            "another account"
        );
        let unsigned = site.withheld(None, &id).await;
        unsigned.assert_status(StatusCode::UNAUTHORIZED);
        assert_eq!(unsigned, site.withheld(None, &post_id(b"unknown")).await);
        // A new post does not bring its photos back.
        let again = quill.image_post(
            &manifest,
            vec![images[0].block(AspectRatio::Portrait4x5, "Again.")],
        );
        site.publish(&quill, &again)
            .await
            .assert_refused(StatusCode::CONFLICT, "manifest_mismatch");
        // To its author it looks deleted on every other route, and it stays
        // as it is.
        site.delete(quill.account, &id)
            .await
            .assert_status(StatusCode::NO_CONTENT);
        site.publish(&quill, &envelope)
            .await
            .assert_refused(StatusCode::CONFLICT, "post_deleted");
        assert!(!site.delete_manifest(&manifest_id).await);
        let kept: (bool, Option<Vec<u8>>, bool) =
            sqlx::query_as("SELECT deleted, withheld_by, envelope IS NOT NULL FROM posts.posts")
                .fetch_one(&site.pool)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(kept, (false, Some(vec![1; 16]), true));
    }
    assert_eq!(site.events("posts.post_deleted").await, 0);
    let deleted = quill.post("Deleted before the decision.");
    site.publish(&quill, &deleted)
        .await
        .assert_status(StatusCode::CREATED);
    site.delete(quill.account, &post_id(&deleted))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let deleted_id = post_id(&deleted);
    let deleted = ContentId::from_text(&deleted_id).unwrap_or_else(|err| panic!("{err}"));
    assert!(!withhold(&site, deleted, [3; 16]).await);
    assert_eq!(
        site.withheld(Some(quill.account), &deleted_id).await,
        unknown,
        "deleted"
    );
    // A key revoked at or before its receipt time withholds it for its keys.
    site.revoke_at(quill.key_id(), START).await;
    assert_eq!(
        site.withheld(Some(quill.account), &id).await,
        unknown,
        "revoked"
    );
    // The moderator of its case still reads it, with its manifest, also after
    // a round that a complaint came into.
    let state = AppState::new(site.pool.clone()).with_content_cases(Late::default());
    assert_eq!(ws_posts::release_kept(&state).await, Ok(()));
    let mut conn = site
        .pool
        .acquire()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let held = PostsRecords::default()
        .held_post(&mut conn, &post, &TestManifests)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("the post is held"));
    assert_eq!(held.standing, PostStanding::WithheldDeleted);
    assert_eq!(held.envelope, envelope);
    assert_eq!(held.manifest.map(|m| m.envelope), Some(manifest));
}

/// Cases that need nothing when first asked, and everything from then on.
#[derive(Default)]
struct Late(AtomicBool);

impl ContentCases for Late {
    fn needed<'a>(
        &'a self,
        _conn: &'a mut sqlx::PgConnection,
        content_ids: &'a [ContentId],
        _deleted: bool,
    ) -> LookupFuture<'a, Vec<(ContentId, [u8; 16])>> {
        let ids = if self.0.swap(true, Ordering::Relaxed) {
            content_ids
        } else {
            &[]
        };
        Box::pin(async move { Ok(ids.iter().map(|id| (*id, [1; 16])).collect()) })
    }
}

/// Withholds `post` for `case` through `PublishedPosts`, as a decision
/// does, and commits.
async fn withhold(site: &Site, post: ContentId, case: [u8; 16]) -> bool {
    let mut tx = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let withheld = PostsRecords::default()
        .withhold(&mut tx, &post, case)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    withheld
}

/// Lifts the withholding of `post` by `case` through `PublishedPosts`, as
/// a reversed decision does, and commits.
async fn lift(site: &Site, post: ContentId, case: [u8; 16]) {
    let mut tx = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    PostsRecords::default()
        .lift(&mut tx, &post, case)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
}

/// Lifting a case's withholding serves the post again by id, in its
/// account's list and in the feed, and no longer at the withheld address;
/// a late event of that case's removal withholds it no more. A post its
/// author deleted while it was withheld is deleted by the lifting, with
/// its event. A second lifting, and one of a post that is gone, change
/// nothing.
#[sqlx::test(migrations = false)]
async fn a_lifted_post_is_served_again_unless_its_author_deleted_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let reader = account(2);
    site.follow(reader, quill.account).await;
    let (back, deleted) = (quill.post("Back."), quill.post("Deleted meanwhile."));
    let (back_id, deleted_id) = (post_id(&back), post_id(&deleted));
    let parse = |id: &str| ContentId::from_text(id).unwrap_or_else(|err| panic!("{err}"));
    let (back_post, deleted_post) = (parse(&back_id), parse(&deleted_id));
    for (envelope, post, case) in [
        (&back, back_post, [1; 16]),
        (&deleted, deleted_post, [2; 16]),
    ] {
        site.publish(&quill, envelope)
            .await
            .assert_status(StatusCode::CREATED);
        assert!(withhold(&site, post, case).await);
    }
    site.delete(quill.account, &deleted_id)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.withheld(Some(quill.account), &deleted_id)
        .await
        .assert_status(StatusCode::OK);

    for _ in 0..2 {
        lift(&site, back_post, [1; 16]).await;
        lift(&site, deleted_post, [2; 16]).await;
        lift(&site, parse(&post_id(b"gone")), [3; 16]).await;
    }
    // A later case withholds and is lifted before the first case's removal
    // event arrives.
    assert!(withhold(&site, back_post, [4; 16]).await);
    lift(&site, back_post, [4; 16]).await;
    remove(&site, [1; 16], &back_id, &quill).await;
    site.read(&back_id).await.assert_status(StatusCode::OK);
    assert_eq!(
        site.account_page(quill.account, "").await.post_ids(),
        std::slice::from_ref(&back_id)
    );
    assert_eq!(
        site.feed(reader, "").await.post_ids(),
        std::slice::from_ref(&back_id)
    );
    for id in [&back_id, &deleted_id] {
        site.withheld(Some(quill.account), id)
            .await
            .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    }
    site.read(&deleted_id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "post_not_found");
    assert_eq!(site.events("posts.post_deleted").await, 1);
}

#[sqlx::test(migrations = false)]
async fn publish_and_delete_go_to_the_outbox(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let envelope = quill.post("An event.");
    let id = post_id(&envelope);
    site.publish(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    site.publish(&quill, &envelope)
        .await
        .assert_status(StatusCode::OK);
    site.publish(&quill, &quill.post("trailing "))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    site.delete(quill.account, &id)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.delete(quill.account, &id)
        .await
        .assert_status(StatusCode::NO_CONTENT);

    let payload = serde_json::json!({ "post_id": id, "account": id_of(&quill) });
    assert_eq!(
        site.all_events().await,
        [
            ("posts.post_published".to_owned(), payload.clone()),
            ("posts.post_deleted".to_owned(), payload),
        ]
    );
}

fn id_of(creator: &Creator) -> String {
    id(creator.account)
}

#[sqlx::test(migrations = false)]
async fn a_rotated_media_key_signs_new_records_and_old_ones_still_verify(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let quill = site.creator(account(1), 1).await;
    let first = TestMediaKey::from_seed(&MEDIA_SEED);
    let old = quill.post("Signed by the first key.");
    site.publish(&quill, &old)
        .await
        .assert_status(StatusCode::CREATED);

    // The operator rotates the key.
    let second = TestMediaKey::from_seed(&[0x77; 32]);
    let rotated = Site::build(pool, |posts| posts, Some(second.clone())).await;

    // The old post still reads and verifies with the first key, and a new
    // one gets a record of the second.
    let read = rotated.read(&post_id(&old)).await;
    rotated
        .verify_read(&read, first.verifying_key(), START)
        .await;
    let new = quill.post("Signed by the second key.");
    rotated
        .publish(&quill, &new)
        .await
        .assert_status(StatusCode::CREATED);
    let read = rotated.read(&post_id(&new)).await;
    rotated
        .verify_read(&read, second.verifying_key(), START)
        .await;

    // The module keeps both keys in its own table, and serves neither.
    let stored: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT key_id FROM posts.media_keys ORDER BY first_used_at, key_id")
            .fetch_all(&rotated.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(stored.len(), 2);
    assert!(stored.contains(&first.key_id().as_bytes().to_vec()));
    assert!(stored.contains(&second.key_id().as_bytes().to_vec()));
    rotated
        .call("GET", "/posts/media-keys", None)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
}

/// Every member name of a JSON value, at any depth.
fn member_names(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (name, inner) in map {
                out.push(name.clone());
                member_names(inner, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| member_names(item, out)),
        _ => {}
    }
}

/// Whether a member name speaks of a count, by its words.
fn counts(name: &str) -> bool {
    name.split('_').any(|word| {
        matches!(
            word,
            "count" | "counts" | "total" | "likes" | "views" | "followers" | "following"
        )
    })
}

#[sqlx::test(migrations = false)]
async fn no_answer_holds_a_count(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let reader = account(3);
    site.follow(reader, quill.account).await;
    let envelope = quill.post("Counted by nobody.");
    let id = post_id(&envelope);
    let replies = vec![
        site.publish(&quill, &envelope).await,
        site.publish(&quill, &envelope).await,
        site.read(&id).await,
        site.account_page(quill.account, "").await,
        site.feed(reader, "").await,
    ];
    for reply in replies {
        assert!(reply.status.is_success(), "{:#}", reply.body);
        let mut names = Vec::new();
        member_names(&reply.body, &mut names);
        for name in names {
            assert!(!counts(&name), "{name} in {:#}", reply.body);
        }
    }
    // The API description has no such member either.
    let description = serde_json::to_value(&site.openapi).unwrap_or_default();
    let schemas = &description["components"]["schemas"];
    for name in ["PublishedView", "PostView", "PostPage", "FeedPage"] {
        let mut names = Vec::new();
        member_names(&schemas[name]["properties"], &mut names);
        assert!(!names.is_empty(), "{name} has no properties");
        assert!(!names.iter().any(|n| counts(n)), "{name}: {names:?}");
    }
}

#[sqlx::test(migrations = false)]
async fn every_route_is_described_with_its_codes(pool: PgPool) {
    let site = Site::start(pool).await;
    let description = serde_json::to_value(&site.openapi).unwrap_or_default();
    let paths = &description["paths"];
    for (path, methods) in [
        ("/posts/{post_id}", &["put", "get", "delete"][..]),
        ("/posts/by-account/{account}", &["get"]),
        ("/posts/feed", &["get"]),
    ] {
        for method in methods {
            let operation = &paths[path][method];
            assert!(operation.is_object(), "{method} {path} is not described");
            assert_eq!(operation["tags"][0], "posts", "{method} {path}");
            let signed = !operation["security"][0]["whitespace_signature"].is_null();
            assert_eq!(
                signed,
                matches!((*method, path), ("put" | "delete", _) | (_, "/posts/feed")),
                "{method} {path}"
            );
        }
    }
    // The module serves no unsigned key standing: only the directory's
    // signed answers, in `directory`.
    assert!(paths["/posts/media-keys"].is_null(), "{paths:#}");
    let schemas = &description["components"]["schemas"];
    for name in [
        "KeyView",
        "KeyRole",
        "MediaKeyView",
        "MediaKeysView",
        "PostRead",
    ] {
        assert!(schemas[name].is_null(), "{name} is described");
    }
    for name in ["PostView", "PostAnswer", "PostPage", "FeedPage"] {
        assert!(
            schemas[name]["properties"]["keys"].is_null(),
            "{name} has keys"
        );
    }
    for name in ["PostPage", "FeedPage"] {
        assert!(
            schemas[name]["properties"]["directory"].is_object(),
            "{name} has no directory answers"
        );
        assert_eq!(
            schemas[name]["properties"]["posts"]["items"]["$ref"], "#/components/schemas/PostView",
            "{name}"
        );
    }
    // One post is a PostView with the directory answers beside it: every
    // route serves a post in one shape.
    let answer = &schemas["PostAnswer"]["allOf"];
    assert_eq!(
        answer[0]["$ref"], "#/components/schemas/PostView",
        "{answer:#}"
    );
    assert!(
        answer[1]["properties"]["directory"].is_object(),
        "{answer:#}"
    );
    let view = &schemas["PostView"]["properties"];
    for field in [
        "post_id",
        "post",
        "publication",
        "manifest",
        "display_hints",
    ] {
        assert!(view[field].is_object(), "PostView has no {field}");
    }
    let answers = &schemas["DirectoryAnswers"]["properties"];
    assert!(answers["key_standings"].is_object(), "{answers:#}");
    assert!(answers["hub_key_certificates"].is_object(), "{answers:#}");
    // Every code appears in the description of some answer.
    let text = description.to_string();
    for code in Code::ALL {
        assert!(
            text.contains(&format!("`{}`", code.as_str())),
            "{} is not described",
            code.as_str()
        );
    }
    // The rule of every list is described.
    let feed = &description["components"]["schemas"]["Rule"];
    assert!(feed.is_object(), "{description:#}");
}
