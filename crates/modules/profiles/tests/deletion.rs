//! Account deletion and the profiles section of the account export,
//! through the routes and the outbox. The account standing is the
//! stand-in of `tests/common`.

use crate::common;

use axum::http::StatusCode;
use common::*;
use serde_json::json;

fn secs(at: u64) -> i64 {
    i64::try_from(at).unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn a_deleted_account_s_profile_is_hidden_at_once_and_erased_by_its_handler(
    pool: sqlx::PgPool,
) {
    let site = Site::start(pool.clone()).await;
    let gone = account(1);
    let other = account(2);
    TestStanding::add(&pool, gone).await;
    TestStanding::add(&pool, other).await;
    // `quill` is given up and held, `fern` is the profile's handle, and
    // `moss` was given up so long ago that its hold ended.
    site.put_handle(gone, "moss")
        .await
        .assert_status(StatusCode::CREATED);
    site.clock.advance(14 * DAY);
    site.put_handle(gone, "quill")
        .await
        .assert_status(StatusCode::OK);
    site.clock.advance(31 * DAY);
    site.put_handle(gone, "fern")
        .await
        .assert_status(StatusCode::OK);
    site.put_handle(other, "reed")
        .await
        .assert_status(StatusCode::CREATED);
    let quill_until = T0 + 14 * DAY + 31 * DAY + 30 * DAY;

    TestStanding::delete(&pool, gone).await;

    // Hidden from the moment of the deletion, before any handler ran.
    site.get("/profiles/fern").await.assert_refused(
        StatusCode::NOT_FOUND,
        "profile_not_found",
        None,
    );
    site.get(&format!("/profiles/by-account/{}", hex(gone.as_bytes())))
        .await
        .assert_refused(StatusCode::NOT_FOUND, "profile_not_found", None);
    site.own(gone)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "profile_not_found", None);
    site.put_handle(gone, "fern")
        .await
        .assert_refused(StatusCode::GONE, "account_deleted", None);
    site.delete(gone)
        .await
        .assert_refused(StatusCode::GONE, "account_deleted", None);
    site.get("/profiles/reed")
        .await
        .assert_status(StatusCode::OK);

    site.run_outbox().await;
    let now = site.now();
    let rows = site.handle_rows().await;
    assert_eq!(
        rows,
        [
            ("fern".to_owned(), String::new(), Some(secs(now + 30 * DAY))),
            ("quill".to_owned(), String::new(), Some(secs(quill_until))),
            ("reed".to_owned(), hex(other.as_bytes()), None),
        ],
        "the ended hold of moss went, the other handles are held for nobody"
    );
    for sql in [
        "SELECT count(*) FROM profiles.profiles WHERE account = $1",
        "SELECT count(*) FROM profiles.accounts WHERE account = $1",
    ] {
        let rows: i64 = sqlx::query_scalar(sql)
            .bind(&gone.as_bytes()[..])
            .fetch_one(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(rows, 0, "{sql}");
    }
    // The handler published nothing, and the erasure finished.
    assert_eq!(site.events("profiles.profile_deleted").await, 0);
    let pending: i64 = sqlx::query_scalar("SELECT count(*) FROM ws_core.erasures")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(pending, 0);

    // A held handle stays held for everyone until its hold ends.
    site.put_handle(other, "fern").await.assert_refused(
        StatusCode::CONFLICT,
        "handle_held",
        Some("/handle"),
    );
    site.clock.set(now + 30 * DAY - 1);
    site.put(other, &json!({"handle": "fern", "display_name": "Reed"}))
        .await
        .assert_refused(StatusCode::CONFLICT, "handle_held", Some("/handle"));
    site.clock.set(now + 30 * DAY);
    site.put_handle(other, "fern")
        .await
        .assert_status(StatusCode::OK);
    // The deletion held quill until its own hold ended, which is the same
    // moment here.
    assert_eq!(quill_until, now + 30 * DAY);
    site.put_handle(account(3), "quill")
        .await
        .assert_status(StatusCode::CREATED);
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn the_export_holds_the_profile_and_the_held_handles(pool: sqlx::PgPool) {
    let site = Site::start(pool.clone()).await;
    let owner = account(1);
    site.put(
        owner,
        &json!({"handle": "moss", "display_name": "Quill Fern", "bio": "Hello"}),
    )
    .await
    .assert_status(StatusCode::CREATED);
    site.clock.advance(14 * DAY);
    site.put_handle(owner, "fern")
        .await
        .assert_status(StatusCode::OK);
    site.put_handle(account(2), "reed")
        .await
        .assert_status(StatusCode::CREATED);

    let records = site.export(owner).await;
    assert_eq!(
        records,
        [
            json!({"kind": "account", "data": {"handle_changed_at": T0 + 14 * DAY}}),
            json!({"kind": "profile", "data": {
                "handle": "fern",
                "display_name": "Quill Fern",
                "bio": "Hello", "goal": null, "goal_public": false, "links": [],
                "title": null, "legal_notice": null,
                "created_at": T0,
                "updated_at": T0 + 14 * DAY,
            }}),
            json!({"kind": "held_handle", "data": {"handle": "moss", "held_until": T0 + 44 * DAY}}),
        ]
    );
    assert!(site.export(account(3)).await.is_empty());
}
