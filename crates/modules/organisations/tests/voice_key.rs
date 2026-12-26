//! Who acts for an organisation and decides about its voice key, and that its
//! account ends with it. `bins/ws-api/tests/organisation_accounts.rs` has the
//! real accounts.

use crate::common;

use axum::http::StatusCode;
use common::{Reply, Site, TestStanding, account, hex};
use serde_json::json;
use sqlx::PgPool;
use ws_core::{ActingRole, ActsFor, VoicesOpen, parse_hex};
use ws_organisations::{Organisations, Roles};
use ws_protocol::AccountId;

async fn with_voices(pool: PgPool) -> Site {
    Site::with_state(pool, Organisations::new(), |s| s.with_extension(VoicesOpen)).await
}

/// Both decisions about the voice key of `org`, as `caller`.
async fn decide(site: &Site, caller: AccountId, org: &str) -> [Reply; 2] {
    let (key, path) = ("5a".repeat(32), format!("/{org}/voice-key"));
    let approval = json!({"key_id": key, "replaces": key});
    let revocation = json!({"revocation": "AAAA"});
    [
        site.tell("PUT", caller, &format!("{path}/approval"), approval)
            .await,
        site.tell("POST", caller, &format!("{path}/revocations"), revocation)
            .await,
    ]
}

#[sqlx::test]
async fn only_an_owner_decides_about_the_voice_key(pool: PgPool) {
    let site = with_voices(pool).await;
    let org = site.org_of(1).await;
    let admin = site.join(&org, 2, 2).await;
    let stranger = site.person(9).await;
    let [approved, revoked] = decide(&site, account(1), &org).await;
    assert_eq!(approved.assert_status(StatusCode::OK)["expires_at"], 2);
    assert_eq!(revoked.assert_status(StatusCode::OK)["recorded_at"], 3);
    for reply in decide(&site, admin, &org).await {
        reply.assert_refused(StatusCode::FORBIDDEN, "forbidden");
    }
    let unknown = decide(&site, stranger, &hex(&[0xaa; 16])).await;
    unknown[0].assert_refused(StatusCode::NOT_FOUND, "not_found");
    assert_eq!(decide(&site, stranger, &org).await, unknown);

    let path = format!("/{org}/voice-key/approval");
    for (root_key, replaces) in [(None, None), (Some("AAAA"), Some("5a".repeat(32)))] {
        let body = json!({"key_id": "5a".repeat(32), "root_key": root_key, "replaces": replaces});
        let reply = site.tell("PUT", account(1), &path, body).await;
        reply.assert_refused(StatusCode::BAD_REQUEST, "malformed");
    }
}

#[sqlx::test]
async fn an_owner_made_while_they_ask_is_heard_as_one(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    let admin = site.join(&org, 2, 2).await;
    let path = format!("/{org}");
    let mut promotion = site.pool.begin().await.unwrap();
    for sql in [
        "SELECT 1 FROM organisations.organisations FOR UPDATE",
        "UPDATE organisations.members SET role = 3",
    ] {
        sqlx::query(sql).execute(&mut *promotion).await.unwrap();
    }
    let (closed, ()) = tokio::join!(site.ask("DELETE", admin, &path), async {
        site.until_waiting(1).await;
        promotion.commit().await.unwrap();
    });
    closed.assert_status(StatusCode::NO_CONTENT);
}

#[sqlx::test]
async fn a_role_acts_for_its_organisation_and_ends_only_after_the_act(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    for (seed, role) in [(2, 2), (3, 1), (4, 0)] {
        site.join(&org, seed, role).await;
    }
    let id = AccountId::from_bytes(parse_hex(org.as_bytes()).unwrap());
    let mut act = site.pool.begin().await.unwrap();
    for (seed, acts) in [
        (1, [true, true, true]),
        (2, [true, true, false]),
        (3, [true, false, false]),
        (4, [false; 3]),
        (9, [false; 3]),
    ] {
        let roles = [ActingRole::Editor, ActingRole::Admin, ActingRole::Owner];
        for (role, acts) in roles.into_iter().zip(acts) {
            let answer = Roles.acts_for(&mut act, &account(seed), &id, role).await;
            assert_eq!(answer.unwrap(), acts, "{seed} as {role:?}");
        }
    }
    let (demoted, ()) = tokio::join!(site.set_role(1, &org, 3, "member"), async {
        site.until_waiting(1).await;
        act.commit().await.unwrap();
    });
    demoted.assert_status(StatusCode::OK);
}

#[sqlx::test]
async fn the_account_of_an_organisation_ends_with_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let closed = site.org_of(1).await;
    let reply = site.ask("DELETE", account(1), &format!("/{closed}")).await;
    reply.assert_status(StatusCode::NO_CONTENT);
    let (led, left) = (site.org_of(2).await, site.org_of(3).await);
    site.join(&led, 4, 2).await;
    site.join(&left, 5, 1).await;
    for owner in [2, 3] {
        TestStanding::delete(&site.pool, account(owner)).await;
    }
    site.run_outbox().await;
    let ended = "SELECT encode(account, 'hex') FROM test_identity.deleted";
    let ended: Vec<String> = sqlx::query_scalar(ended)
        .fetch_all(&site.pool)
        .await
        .unwrap();
    for (org, expected) in [(closed, true), (led, false), (left, true)] {
        assert_eq!(ended.contains(&org), expected);
    }
}
