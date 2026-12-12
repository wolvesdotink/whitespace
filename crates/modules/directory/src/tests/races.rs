//! A key standing lookup against a revocation of the same key, and two
//! lookups against each other. The order of each race comes from gates
//! and lock waits, never from sleeps.

use std::sync::Arc;

use sqlx::PgPool;
use ws_core::KeyDirectory;
use ws_protocol::identity::DeviceRevocation;
use ws_protocol::post::KeyStatus;

use super::common::{START, TestIdentity, hex, t, verify_standing};
use super::gated_site;
use crate::hooks::Point;

#[sqlx::test(migrations = false)]
async fn a_revocation_waits_for_a_lookup_and_gets_an_r_at_or_after_its_answer(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = Arc::new(site.account(1).await);
    let phone = Arc::new(site.device(&quill, 11).await);

    // The lookup holds the key's shared lock and has read the clock it
    // signs with.
    let signing = gates.arm(Point::StandingsSigning);
    let lookup = {
        let site = site.clone();
        let key = phone.key_id();
        tokio::spawn(async move {
            let path = format!("/directory/key-standings/{}", hex(key.as_bytes()));
            site.get(&path).await.bytes("answer")
        })
    };
    signing.reached().await;

    // The clock moves on, and the revocation starts: it waits for the
    // lookup's lock before it reads the clock for R.
    site.set_clock(START + 40).await;
    let revocation = {
        let site = site.clone();
        let (quill, phone) = (Arc::clone(&quill), Arc::clone(&phone));
        tokio::spawn(async move { site.revoke(&quill, &phone).await })
    };
    site.wait_for_lock_waiters(1).await;
    signing.release();

    let active = lookup.await.unwrap_or_else(|err| panic!("{err}"));
    let r = revocation.await.unwrap_or_else(|err| panic!("{err}"));
    let verified = verify_standing(&site, &quill, &active, START + 40)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    // The answer was signed with the clock read before the revocation got
    // the lock, and R was read after the answer's commit.
    assert_eq!(verified.status(), KeyStatus::Active);
    assert_eq!(verified.answered_at(), t(START));
    assert_eq!(r, START + 40);
    assert!(t(r) >= verified.answered_at());

    // The next lookup serves the revocation, although the stored answer is
    // fresh.
    let revoked = site.standing(&phone).await.bytes("answer");
    let verified = verify_standing(&site, &quill, &revoked, START + 40)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(verified.status(), KeyStatus::RevokedAt(t(START + 40)));
}

#[sqlx::test(migrations = false)]
async fn a_lookup_that_waits_for_a_revocation_serves_it(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;
    let active = site.standing(&phone).await.bytes("answer");

    // A revocation holds the key's row and has read R, but has not
    // committed.
    let mut tx = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT 1 FROM test_identity.devices WHERE key_id = $1 FOR NO KEY UPDATE")
        .bind(&phone.key_id().as_bytes()[..])
        .execute(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let r = TestIdentity
        .hub_clock(&mut tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    // A lookup starts and waits for the row: it has read nothing yet.
    let locked_before = gates.count(Point::StandingsLocked);
    let locked = gates.arm(Point::StandingsLocked);
    let lookup = {
        let site = site.clone();
        let path = format!(
            "/directory/key-standings/{}",
            hex(phone.key_id().as_bytes())
        );
        tokio::spawn(async move { site.get(&path).await.bytes("answer") })
    };
    site.wait_for_lock_waiters(1).await;
    assert_eq!(gates.count(Point::StandingsLocked), locked_before);

    let envelope = DeviceRevocation::new(quill.id, phone.key_id(), r)
        .sign(&quill.root)
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query(
        "UPDATE test_identity.devices SET revocation = $2, revoked_at = $3 WHERE key_id = $1",
    )
    .bind(&phone.key_id().as_bytes()[..])
    .bind(envelope.as_bytes())
    .bind(i64::try_from(r.as_secs()).unwrap_or(0))
    .execute(&mut *tx)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));

    locked.reached().await;
    locked.release();
    let served = lookup.await.unwrap_or_else(|err| panic!("{err}"));
    assert_ne!(served, active);
    let verified = verify_standing(&site, &quill, &served, START)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(verified.status(), KeyStatus::RevokedAt(r));
}

#[sqlx::test(migrations = false)]
async fn two_lookups_of_a_stale_answer_sign_it_once(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;
    let path = format!(
        "/directory/key-standings/{}",
        hex(phone.key_id().as_bytes())
    );

    // The first holds the signing lock and has not signed yet.
    let signing = gates.arm(Point::StandingsSigning);
    let first = {
        let site = site.clone();
        let path = path.clone();
        tokio::spawn(async move { site.get(&path).await.bytes("answer") })
    };
    signing.reached().await;
    // The second finds no answer either and waits for the signing lock.
    let second = {
        let site = site.clone();
        let path = path.clone();
        tokio::spawn(async move { site.get(&path).await.bytes("answer") })
    };
    site.wait_for_advisory_lock_waiters(1).await;
    signing.release();

    let first = first.await.unwrap_or_else(|err| panic!("{err}"));
    let second = second.await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(first, second);
    assert_eq!(gates.count(Point::StandingsSigning), 1);
    assert_eq!(gates.count(Point::StandingsStored), 1);
    assert_eq!(site.stored_standings().await, 1);
}
