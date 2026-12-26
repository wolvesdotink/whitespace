//! Handle holds, the change limit, and the module clock at their edges.

use crate::common;

use axum::http::StatusCode;
use common::*;
use serde_json::json;
use sqlx::PgPool;
use ws_profiles::{HANDLE_CHANGE_INTERVAL_SECS, HOLD_SECS};

#[test]
fn the_documented_durations() {
    assert_eq!(HOLD_SECS, 30 * DAY);
    assert_eq!(HANDLE_CHANGE_INTERVAL_SECS, 14 * DAY);
}

/// Quill takes `old.quill`, then renames to `new.quill` at T0, so
/// `old.quill` is held for quill until T0 + 30 days. Then the clock moves
/// to T0 + `offset`, and moss tries to take `old.quill`.
async fn take_held_handle_at(pool: PgPool, offset: u64) -> Site {
    let site = Site::start(pool).await;
    site.put_handle(account(1), "old.quill")
        .await
        .assert_status(StatusCode::CREATED);
    site.put_handle(account(1), "new.quill")
        .await
        .assert_status(StatusCode::OK);
    site.clock.set(T0 + offset);
    site
}

#[sqlx::test(migrations = false)]
async fn a_held_handle_is_refused_just_before_the_hold_ends(pool: PgPool) {
    let site = take_held_handle_at(pool, HOLD_SECS - 1).await;
    site.put_handle(account(2), "old.quill")
        .await
        .assert_refused(StatusCode::CONFLICT, "handle_held", Some("/handle"));
    site.put_handle(account(2), "OLD.Quill")
        .await
        .assert_refused(StatusCode::CONFLICT, "handle_held", Some("/handle"));
    site.get("/profiles/old.quill").await.assert_refused(
        StatusCode::NOT_FOUND,
        "profile_not_found",
        None,
    );
}

#[sqlx::test(migrations = false)]
async fn a_held_handle_is_free_when_the_hold_ends(pool: PgPool) {
    let site = take_held_handle_at(pool, HOLD_SECS).await;
    let reply = site.put_handle(account(2), "old.quill").await;
    assert_eq!(
        reply.assert_status(StatusCode::CREATED)["account"],
        hex(account(2).as_bytes())
    );
    site.get("/profiles/old.quill")
        .await
        .assert_status(StatusCode::OK);
    // Quill no longer has it held.
    assert_eq!(site.own(account(1)).await.body["held_handles"], json!([]));
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn a_held_handle_is_free_after_the_hold_ends(pool: PgPool) {
    let site = take_held_handle_at(pool, HOLD_SECS + DAY).await;
    site.put_handle(account(2), "old.quill")
        .await
        .assert_status(StatusCode::CREATED);
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn the_account_sees_its_held_handles_and_can_take_them_back(pool: PgPool) {
    let site = take_held_handle_at(pool, 0).await;
    let quill = account(1);
    let own = site.own(quill).await;
    let own = own.assert_status(StatusCode::OK);
    assert_eq!(
        own["held_handles"],
        json!([{"handle": "old.quill", "held_until": T0 + HOLD_SECS}])
    );
    assert_eq!(
        own["next_handle_change_at"],
        T0 + HANDLE_CHANGE_INTERVAL_SECS
    );

    // At the change limit's edge, the account takes its old handle back,
    // and the handle it leaves is held in turn.
    site.clock.set(T0 + HANDLE_CHANGE_INTERVAL_SECS);
    let reply = site.put_handle(quill, "old.quill").await;
    let own = reply.assert_status(StatusCode::OK);
    assert_eq!(own["handle"], "old.quill");
    let now = T0 + HANDLE_CHANGE_INTERVAL_SECS;
    assert_eq!(
        own["held_handles"],
        json!([{"handle": "new.quill", "held_until": now + HOLD_SECS}])
    );
    assert_eq!(
        own["next_handle_change_at"],
        now + HANDLE_CHANGE_INTERVAL_SECS
    );
    site.get("/profiles/old.quill")
        .await
        .assert_status(StatusCode::OK);
    site.get("/profiles/new.quill").await.assert_refused(
        StatusCode::NOT_FOUND,
        "profile_not_found",
        None,
    );
    site.put_handle(account(2), "new.quill")
        .await
        .assert_refused(StatusCode::CONFLICT, "handle_held", Some("/handle"));
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn the_first_handle_is_not_a_change(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    site.put_handle(quill, "typo.quil")
        .await
        .assert_status(StatusCode::CREATED);
    let own = site.own(quill).await;
    assert_eq!(own.body["next_handle_change_at"], json!(null));
    // The fix of a typo goes through at once.
    site.put_handle(quill, "typo.quill")
        .await
        .assert_status(StatusCode::OK);
    // That was a change, so the next one waits.
    let reply = site.put_handle(quill, "third.quill").await;
    reply.assert_refused(
        StatusCode::CONFLICT,
        "handle_change_too_soon",
        Some("/handle"),
    );
}

/// Quill creates its profile, changes its handle at T0, and tries another
/// change at T0 + `offset`.
async fn second_change_at(pool: PgPool, offset: u64) -> (Site, Reply) {
    let site = Site::start(pool).await;
    let quill = account(1);
    site.put_handle(quill, "first.quill")
        .await
        .assert_status(StatusCode::CREATED);
    site.put_handle(quill, "second.quill")
        .await
        .assert_status(StatusCode::OK);
    site.clock.set(T0 + offset);
    let reply = site.put_handle(quill, "third.quill").await;
    (site, reply)
}

#[sqlx::test(migrations = false)]
async fn a_change_just_before_the_limit_is_refused_with_its_time(pool: PgPool) {
    let (site, reply) = second_change_at(pool, HANDLE_CHANGE_INTERVAL_SECS - 1).await;
    reply.assert_refused(
        StatusCode::CONFLICT,
        "handle_change_too_soon",
        Some("/handle"),
    );
    // T0 + 14 days is Fri, 29 Jan 2027 08:00:00 GMT.
    assert_eq!(
        reply.header("retry-after"),
        Some("Fri, 29 Jan 2027 08:00:00 GMT")
    );
    assert_eq!(reply.header("cache-control"), Some(ws_profiles::NO_STORE));
    let own = site.own(account(1)).await;
    assert_eq!(own.body["handle"], "second.quill");
    assert_eq!(
        own.body["next_handle_change_at"],
        T0 + HANDLE_CHANGE_INTERVAL_SECS
    );
    // Other fields still change while the handle cannot.
    let reply = site
        .put(
            account(1),
            &json!({"handle": "second.quill", "display_name": "Quill Again"}),
        )
        .await;
    assert_eq!(
        reply.assert_status(StatusCode::OK)["display_name"],
        "Quill Again"
    );
    // A refused change leaves third.quill free for others.
    site.put_handle(account(2), "third.quill")
        .await
        .assert_status(StatusCode::CREATED);
}

#[sqlx::test(migrations = false)]
async fn a_change_at_the_limit_goes_through(pool: PgPool) {
    let (site, reply) = second_change_at(pool, HANDLE_CHANGE_INTERVAL_SECS).await;
    let own = reply.assert_status(StatusCode::OK);
    assert_eq!(own["handle"], "third.quill");
    // Both earlier handles are held.
    let held: Vec<&str> = own["held_handles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|held| held["handle"].as_str())
        .collect();
    assert_eq!(held, ["first.quill", "second.quill"]);
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn a_change_after_the_limit_goes_through(pool: PgPool) {
    let (_site, reply) = second_change_at(pool, HANDLE_CHANGE_INTERVAL_SECS + DAY).await;
    assert_eq!(reply.assert_status(StatusCode::OK)["handle"], "third.quill");
}

#[sqlx::test(migrations = false)]
async fn deleting_a_profile_holds_its_handle(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    site.put_handle(quill, "quill.fern")
        .await
        .assert_status(StatusCode::CREATED);
    site.delete(quill)
        .await
        .assert_status(StatusCode::NO_CONTENT);

    site.clock.set(T0 + HOLD_SECS - 1);
    site.put_handle(account(2), "quill.fern")
        .await
        .assert_refused(StatusCode::CONFLICT, "handle_held", Some("/handle"));
    // The account takes it back with a new profile. Its first handle was
    // not a change, so nothing limits this one.
    site.put_handle(quill, "quill.fern")
        .await
        .assert_status(StatusCode::CREATED);
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn a_profile_created_again_counts_as_a_change(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    site.put_handle(quill, "one.quill")
        .await
        .assert_status(StatusCode::CREATED);
    site.delete(quill)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.put_handle(quill, "two.quill")
        .await
        .assert_status(StatusCode::CREATED);
    site.delete(quill)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    // Deleting and creating again cannot gather handles faster than
    // changing them.
    site.put_handle(quill, "three.quill").await.assert_refused(
        StatusCode::CONFLICT,
        "handle_change_too_soon",
        Some("/handle"),
    );
    // Taking back a held handle is a change too.
    site.put_handle(quill, "one.quill").await.assert_refused(
        StatusCode::CONFLICT,
        "handle_change_too_soon",
        Some("/handle"),
    );
    site.clock.set(T0 + HANDLE_CHANGE_INTERVAL_SECS);
    site.put_handle(quill, "one.quill")
        .await
        .assert_status(StatusCode::CREATED);
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn holds_and_limits_survive_the_system_clock_going_back(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    site.put_handle(quill, "old.quill")
        .await
        .assert_status(StatusCode::CREATED);
    site.clock.set(T0 + DAY);
    site.put_handle(quill, "new.quill")
        .await
        .assert_status(StatusCode::OK);
    let changed = T0 + DAY;

    // The system clock goes back ten days. Nothing recorded goes back
    // with it, and the hold and the limit last as long as before.
    site.clock.set(changed - 10 * DAY);
    let reply = site
        .put(
            quill,
            &json!({"handle": "new.quill", "display_name": "Later"}),
        )
        .await;
    let own = reply.assert_status(StatusCode::OK);
    assert_eq!(own["updated_at"], changed);
    assert_eq!(
        own["next_handle_change_at"],
        changed + HANDLE_CHANGE_INTERVAL_SECS
    );
    site.put_handle(account(2), "old.quill")
        .await
        .assert_refused(StatusCode::CONFLICT, "handle_held", Some("/handle"));
    site.put_handle(quill, "third.quill").await.assert_refused(
        StatusCode::CONFLICT,
        "handle_change_too_soon",
        Some("/handle"),
    );

    // The system clock jumps past the hold, a write records that time,
    // and the clock goes back again. The module clock keeps the later
    // time, so the hold stays over.
    site.clock.set(changed + HOLD_SECS);
    site.put(
        quill,
        &json!({"handle": "new.quill", "display_name": "Later still"}),
    )
    .await
    .assert_status(StatusCode::OK);
    site.clock.set(T0);
    site.put_handle(account(2), "old.quill")
        .await
        .assert_status(StatusCode::CREATED);
    let own = site.own(account(2)).await;
    assert_eq!(own.body["created_at"], changed + HOLD_SECS);
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn get_own_reads_no_time_before_the_stored_clock(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    site.put_handle(quill, "old.quill")
        .await
        .assert_status(StatusCode::CREATED);
    site.put_handle(quill, "new.quill")
        .await
        .assert_status(StatusCode::OK);

    // A write records a time past the hold and the limit. Then the system
    // clock goes back to before both ended.
    site.clock.set(T0 + HOLD_SECS);
    site.put(
        quill,
        &json!({"handle": "new.quill", "display_name": "Later"}),
    )
    .await
    .assert_status(StatusCode::OK);
    site.clock.set(T0);

    // The read shows what the stored clock says: the hold and the limit
    // are over. The writes that follow agree.
    let own = site.own(quill).await;
    let own = own.assert_status(StatusCode::OK);
    assert_eq!(own["held_handles"], json!([]));
    assert_eq!(own["next_handle_change_at"], json!(null));
    site.put_handle(account(2), "old.quill")
        .await
        .assert_status(StatusCode::CREATED);
    site.put_handle(quill, "third.quill")
        .await
        .assert_status(StatusCode::OK);
    site.assert_consistent().await;
}

#[sqlx::test(migrations = false)]
async fn ended_holds_are_deleted_by_later_writes(pool: PgPool) {
    let site = take_held_handle_at(pool, HOLD_SECS + 1).await;
    // A write by anyone stores the clock, and the next one cleans up.
    site.put_handle(account(2), "moss.lark")
        .await
        .assert_status(StatusCode::CREATED);
    site.put_handle(account(3), "wren.ash")
        .await
        .assert_status(StatusCode::CREATED);
    let handles: Vec<String> = site
        .handle_rows()
        .await
        .into_iter()
        .map(|(handle, _, _)| handle)
        .collect();
    assert_eq!(handles, ["moss.lark", "new.quill", "wren.ash"]);
}

#[sqlx::test(migrations = false)]
async fn an_account_has_at_most_four_handles_at_a_time(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    // As fast as the rules allow: the first handle, a change at once, and
    // a change every 14 days, then a deletion.
    site.put_handle(quill, "one.quill")
        .await
        .assert_status(StatusCode::CREATED);
    for (day, handle) in [(0, "two.quill"), (14, "three.quill"), (28, "four.quill")] {
        site.clock.set(T0 + day * DAY);
        site.put_handle(quill, handle)
            .await
            .assert_status(StatusCode::OK);
    }
    site.clock.set(T0 + 29 * DAY);
    site.delete(quill)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let mine = |rows: Vec<(String, String, Option<i64>)>| {
        rows.into_iter()
            .filter(|(_, owner, _)| *owner == hex(quill.as_bytes()))
            .count()
    };
    assert_eq!(mine(site.handle_rows().await), 4);
    // A new profile is a change, and the last one was a day ago.
    site.put_handle(quill, "five.quill").await.assert_refused(
        StatusCode::CONFLICT,
        "handle_change_too_soon",
        Some("/handle"),
    );
    // By the time a change is possible, the oldest hold has ended.
    site.clock.set(T0 + 42 * DAY);
    site.put_handle(quill, "five.quill")
        .await
        .assert_status(StatusCode::CREATED);
    let held_now: Vec<String> = site
        .handle_rows()
        .await
        .into_iter()
        .filter(|(_, owner, until)| {
            *owner == hex(quill.as_bytes())
                && until.is_none_or(|until| until > i64::try_from(T0 + 42 * DAY).unwrap_or(0))
        })
        .map(|(handle, _, _)| handle)
        .collect();
    assert!(held_now.len() <= 4, "{held_now:?}");
    site.assert_consistent().await;
}
