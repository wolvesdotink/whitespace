//! The costs module through the outbox and its route: events in, totals
//! out, once per event, only to their owner, and gone with a deletion.

mod common;

use axum::body::Body;
use axum::http::StatusCode;
use common::{Site, TestStanding, account, day, hex, request, usage};
use serde_json::json;
use sqlx::PgPool;
use ws_core::{UsageKind, UsageRecorded};

#[sqlx::test(migrations = false)]
async fn usage_from_the_outbox_reaches_its_owner_once(pool: PgPool) {
    let site = Site::start(pool).await;
    let owner = account(1);
    TestStanding::add(&site.pool, owner).await;
    site.publish(&usage(
        owner,
        "2026-12-15",
        UsageKind::StoredByteSeconds,
        86_400_000,
    ))
    .await;
    site.publish(&usage(owner, "2026-12-16", UsageKind::ServedBytes, 5_000))
        .await;
    site.publish(&usage(owner, "2026-12-16", UsageKind::ServedBytes, 7))
        .await;
    site.run_outbox().await;
    // A redelivery of every event changes nothing.
    site.redeliver_all().await;
    site.run_outbox().await;

    let reply = site.usage(Some(owner), "").await;
    let body = reply.assert_status(StatusCode::OK);
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    assert_eq!(
        body,
        &json!({
            "days": [
                {
                    "day": "2026-12-16",
                    "stored_byte_seconds": "0",
                    "served_bytes": "5007",
                    "transcode_milliseconds": "0",
                },
                {
                    "day": "2026-12-15",
                    "stored_byte_seconds": "86400000",
                    "served_bytes": "0",
                    "transcode_milliseconds": "0",
                },
            ],
            "next_before": null,
        })
    );
    let platform = ws_costs::platform_totals(&site.pool, day("2026-12-15"), day("2026-12-16"))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        platform,
        [
            (day("2026-12-15"), UsageKind::StoredByteSeconds, 86_400_000),
            (day("2026-12-16"), UsageKind::ServedBytes, 5_007),
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn amounts_past_the_u64_range_keep_every_digit(pool: PgPool) {
    let site = Site::start(pool).await;
    let owner = account(1);
    TestStanding::add(&site.pool, owner).await;
    let big = u128::from(u64::MAX) * 3;
    for _ in 0..2 {
        site.publish(&usage(
            owner,
            "2026-01-01",
            UsageKind::StoredByteSeconds,
            big,
        ))
        .await;
    }
    site.run_outbox().await;
    let reply = site.usage(Some(owner), "").await;
    assert_eq!(
        reply.assert_status(StatusCode::OK)["days"][0]["stored_byte_seconds"],
        (big * 2).to_string()
    );
}

#[sqlx::test(migrations = false)]
async fn a_stranger_sees_only_its_own_usage(pool: PgPool) {
    let site = Site::start(pool).await;
    let (owner, stranger) = (account(1), account(2));
    TestStanding::add(&site.pool, owner).await;
    TestStanding::add(&site.pool, stranger).await;
    site.publish(&usage(owner, "2026-12-16", UsageKind::ServedBytes, 99))
        .await;
    site.run_outbox().await;

    let reply = site.usage(Some(stranger), "").await;
    assert_eq!(
        reply.assert_status(StatusCode::OK),
        &json!({"days": [], "next_before": null})
    );
    // The route takes no account: naming one is refused, whoever asks.
    let named = format!("account={}", hex(owner.as_bytes()));
    site.usage(Some(stranger), &named)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    // Without a signature there is no caller.
    let unsigned = site.usage(None, "").await;
    unsigned.assert_refused(StatusCode::UNAUTHORIZED, "missing_signature");
    // The owner still sees its own.
    let reply = site.usage(Some(owner), "").await;
    assert_eq!(
        reply.assert_status(StatusCode::OK)["days"][0]["served_bytes"],
        "99"
    );
}

#[sqlx::test(migrations = false)]
async fn pages_walk_back_day_by_day(pool: PgPool) {
    let site = Site::start(pool).await;
    let owner = account(1);
    TestStanding::add(&site.pool, owner).await;
    let days = ["2026-12-10", "2026-12-12", "2026-12-13", "2027-01-01"];
    for on in days {
        site.publish(&usage(owner, on, UsageKind::ServedBytes, 1))
            .await;
    }
    site.run_outbox().await;
    let mut seen = Vec::new();
    let mut query = "limit=3".to_owned();
    loop {
        let reply = site.usage(Some(owner), &query).await;
        let body = reply.assert_status(StatusCode::OK).clone();
        for entry in body["days"].as_array().cloned().unwrap_or_default() {
            seen.push(entry["day"].as_str().unwrap_or_default().to_owned());
        }
        match body["next_before"].as_str() {
            Some(before) => query = format!("limit=3&before={before}"),
            None => break,
        }
    }
    let mut expected: Vec<String> = days.iter().map(|d| (*d).to_owned()).collect();
    expected.reverse();
    assert_eq!(seen, expected);
}

#[sqlx::test(migrations = false)]
async fn a_query_that_does_not_parse_is_refused(pool: PgPool) {
    let site = Site::start(pool).await;
    let owner = account(1);
    TestStanding::add(&site.pool, owner).await;
    for (query, code) in [
        ("limit=0", "invalid_limit"),
        ("limit=367", "invalid_limit"),
        ("limit=ten", "invalid_limit"),
        ("before=2026-02-30", "invalid_day"),
        ("before=yesterday", "invalid_day"),
        ("limit=1&limit=2", "malformed"),
        ("cursor=1", "malformed"),
        ("before=2026-01-01&limit=1&x=1", "malformed"),
    ] {
        site.usage(Some(owner), query)
            .await
            .assert_refused(StatusCode::BAD_REQUEST, code);
    }
    let body = request("GET", "/costs/usage", Some(owner), Body::from("x"));
    assert_eq!(site.send(body).await.status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[sqlx::test(migrations = false)]
async fn a_deletion_removes_the_accounts_usage_and_keeps_the_platform_totals(pool: PgPool) {
    let site = Site::start(pool).await;
    let (gone, kept) = (account(1), account(2));
    TestStanding::add(&site.pool, gone).await;
    TestStanding::add(&site.pool, kept).await;
    let both = UsageRecorded {
        source: "test".to_owned(),
        entries: vec![
            ws_core::UsageEntry::new(&gone, day("2026-12-16"), UsageKind::ServedBytes, 10),
            ws_core::UsageEntry::new(&kept, day("2026-12-16"), UsageKind::ServedBytes, 10),
        ],
        platform: vec![ws_core::PlatformEntry::new(
            day("2026-12-16"),
            UsageKind::ServedBytes,
            10,
        )],
    };
    site.publish(&both).await;
    site.run_outbox().await;
    assert_eq!(site.rows(gone).await.len(), 1);

    // Usage published before the deletion and delivered after it, and
    // usage published after it: neither brings a row back.
    site.publish(&usage(gone, "2026-12-16", UsageKind::ServedBytes, 5))
        .await;
    TestStanding::delete(&site.pool, gone).await;
    site.publish(&usage(gone, "2026-12-17", UsageKind::ServedBytes, 6))
        .await;
    site.run_outbox().await;
    site.redeliver_all().await;
    site.run_outbox().await;

    assert!(site.rows(gone).await.is_empty());
    assert_eq!(site.rows(kept).await.len(), 1);
    site.usage(Some(gone), "")
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
    // The platform keeps every byte it served, the deleted account's too.
    let platform = ws_costs::platform_totals(&site.pool, day("2026-12-16"), day("2026-12-17"))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        platform,
        [
            (day("2026-12-16"), UsageKind::ServedBytes, 15),
            (day("2026-12-17"), UsageKind::ServedBytes, 6),
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn the_export_lists_every_day_and_kind(pool: PgPool) {
    let site = Site::start(pool).await;
    let owner = account(1);
    let other = account(2);
    TestStanding::add(&site.pool, owner).await;
    TestStanding::add(&site.pool, other).await;
    // More rows than one export page holds.
    let start = day("2025-01-01");
    for n in 0..260 {
        let on = ws_core::format_day(start + time::Duration::days(n));
        site.publish(&usage(owner, &on, UsageKind::ServedBytes, 1))
            .await;
        site.publish(&usage(owner, &on, UsageKind::StoredByteSeconds, 2))
            .await;
    }
    site.publish(&usage(other, "2025-01-01", UsageKind::ServedBytes, 3))
        .await;
    site.run_outbox().await;
    let records = site.export(owner).await;
    assert_eq!(records.len(), 520);
    assert_eq!(
        records[0],
        json!({"kind": "usage", "data": {"day": "2025-01-01", "kind": "served_bytes", "amount": "1"}})
    );
    assert_eq!(
        records[1],
        json!({"kind": "usage", "data": {"day": "2025-01-01", "kind": "stored_byte_seconds", "amount": "2"}})
    );
    let last = ws_core::format_day(start + time::Duration::days(259));
    assert_eq!(records[519]["data"]["day"], last);
    assert!(site.export(account(9)).await.is_empty());
}
