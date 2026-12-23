//! A key standing lookup against a revocation of the same key, and two
//! lookups against each other. The order of each race comes from gates
//! and lock waits, never from sleeps.

use std::sync::Arc;

use sqlx::PgPool;
use ws_core::KeyDirectory;
use ws_protocol::identity::DeviceRevocation;
use ws_protocol::post::KeyStatus;

use super::common::{START, TestIdentity, WAIT_LIMIT, hex, t, verify_standing};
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
async fn a_lookup_that_signs_waits_for_a_revocation_and_serves_it(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;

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

    // A lookup that must sign waits for the row.
    let lookup = {
        let site = site.clone();
        let path = format!(
            "/directory/key-standings/{}",
            hex(phone.key_id().as_bytes())
        );
        tokio::spawn(async move { site.get(&path).await.bytes("answer") })
    };
    site.wait_for_lock_waiters(1).await;
    assert_eq!(gates.count(Point::StandingsSigning), 0);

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

    let served = lookup.await.unwrap_or_else(|err| panic!("{err}"));
    let verified = verify_standing(&site, &quill, &served, START)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(verified.status(), KeyStatus::RevokedAt(r));
}

/// A page whose answers are stored waits for nobody who writes about its
/// keys, its configuration or the clock.
#[sqlx::test(migrations = false)]
async fn a_lookup_of_stored_answers_waits_for_no_lock(pool: PgPool) {
    let (site, _gates) = gated_site(pool).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;
    let stored = site.standing(&phone).await.bytes("answer");
    site.set_clock(START + 40).await;
    let mut writer = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::raw_sql(
        "SELECT 1 FROM test_identity.devices FOR UPDATE;
         SELECT 1 FROM test_identity.clock FOR UPDATE;
         SELECT 1 FROM directory.configuration FOR UPDATE;",
    )
    .execute(&mut *writer)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let served = tokio::time::timeout(WAIT_LIMIT, site.standing(&phone))
        .await
        .unwrap_or_else(|_| panic!("the lookup waited for a lock"));
    assert_eq!(served.bytes("answer"), stored);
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

fn standing_path(key: &ws_protocol::KeyId) -> String {
    format!("/directory/key-standings/{}", hex(key.as_bytes()))
}

fn list_path(account: &ws_protocol::AccountId) -> String {
    format!(
        "/directory/accounts/{}/key-standings",
        hex(account.as_bytes())
    )
}

/// The answers of a list, verified for `account` at `at`, by key id.
async fn verified_list(
    site: &super::common::Site,
    account: &super::common::Account,
    answers: &[Vec<u8>],
    at: u64,
) -> Vec<ws_protocol::directory::VerifiedKeyStanding> {
    let mut verified = Vec::new();
    for answer in answers {
        verified.push(
            verify_standing(site, account, answer, at)
                .await
                .unwrap_or_else(|err| panic!("{err}")),
        );
    }
    verified
}

/// The list signs the answers that are stale at its first reading. While
/// it signs, the clock jumps, and another answer of the list turns stale.
/// The list checks every answer again at its final reading and signs that
/// one too before it answers.
#[sqlx::test(migrations = false)]
async fn a_list_signs_again_what_turned_stale_while_it_signed(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;
    let laptop = site.device(&quill, 12).await;
    site.standing(&phone).await;
    site.set_clock(START + 10_000).await;
    site.standing(&laptop).await;
    // The phone's answer is stale now, the laptop's is not.
    site.set_clock(START + 21_600).await;
    let before = gates.count(Point::StandingsSigning);

    let signing = gates.arm(Point::StandingsSigning);
    let lookup = {
        let site = site.clone();
        let path = list_path(&quill.id);
        tokio::spawn(async move { site.get(&path).await })
    };
    signing.reached().await;
    // The laptop's answer turns stale at the final reading.
    site.set_clock(START + 31_600).await;
    signing.release();

    let reply = lookup.await.unwrap_or_else(|err| panic!("{err}"));
    let answers = reply.list("answers");
    assert_eq!(answers.len(), 2);
    for verified in verified_list(&site, &quill, &answers, START + 31_600).await {
        assert!(
            verified.answered_at() > t(START + 31_600 - 21_600),
            "a stale answer was served: {:?}",
            verified.answered_at()
        );
    }
    // Two transactions signed: the phone's, then the laptop's.
    assert_eq!(gates.count(Point::StandingsSigning) - before, 2);
}

/// The directory key's window closes while a refresh signs: the answer
/// is not stored, the request is refused, and the reading is stored.
#[sqlx::test(migrations = false)]
async fn a_refresh_that_crosses_the_key_expiry_stores_nothing(pool: PgPool) {
    let (site, gates) = super::gated_site_with(pool, super::common::hub_certificates(30_000)).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;

    let signing = gates.arm(Point::StandingsSigning);
    let lookup = {
        let site = site.clone();
        let path = standing_path(&phone.key_id());
        tokio::spawn(async move { site.get(&path).await })
    };
    signing.reached().await;
    site.set_clock(START + 30_000).await;
    signing.release();

    let reply = lookup.await.unwrap_or_else(|err| panic!("{err}"));
    reply.assert_refused(
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
        "hub_key_unusable",
    );
    assert_eq!(site.stored_standings().await, 0);
    assert_eq!(gates.count(Point::StandingsStored), 0);
    let stored: i64 = sqlx::query_scalar("SELECT value FROM test_identity.clock")
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(stored.unsigned_abs(), START + 30_000);
}

/// A list of more keys than one transaction signs, cancelled while it
/// signs its second chunk: the first chunk is stored, and the next lookup
/// signs only the rest.
#[sqlx::test(migrations = false)]
async fn a_cancelled_list_keeps_the_chunks_it_stored(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.account(1).await;
    let count = crate::SIGN_CHUNK + 8;
    for i in 0..count {
        let mut seed = [0xc0; 32];
        seed[0] = u8::try_from(i).unwrap_or(0);
        site.device_of_seed(&quill, &seed).await;
    }

    let first = gates.arm(Point::StandingsSigning);
    let lookup = {
        let site = site.clone();
        let path = list_path(&quill.id);
        tokio::spawn(async move { site.get(&path).await })
    };
    first.reached().await;
    let second = gates.arm(Point::StandingsSigning);
    first.release();
    second.reached().await;
    lookup.abort();
    assert!(lookup.await.is_err_and(|err| err.is_cancelled()));
    assert_eq!(
        site.stored_standings().await,
        i64::try_from(crate::SIGN_CHUNK).unwrap_or(0)
    );

    let signed_before = gates.count(Point::StandingsSigning);
    let reply = site.get(&list_path(&quill.id)).await;
    assert_eq!(reply.list("answers").len(), count);
    assert_eq!(gates.count(Point::StandingsSigning) - signed_before, 1);
    assert_eq!(
        site.stored_standings().await,
        i64::try_from(count).unwrap_or(0)
    );
}

/// A list and a lookup of one of its keys at once: the lookup waits for
/// the list's signing lock, then serves the answer the list stored.
#[sqlx::test(migrations = false)]
async fn a_lookup_during_a_list_serves_what_the_list_signed(pool: PgPool) {
    let (site, gates) = gated_site(pool).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 11).await;
    site.device(&quill, 12).await;
    site.device(&quill, 13).await;

    let signing = gates.arm(Point::StandingsSigning);
    let list = {
        let site = site.clone();
        let path = list_path(&quill.id);
        tokio::spawn(async move { site.get(&path).await })
    };
    signing.reached().await;
    let single = {
        let site = site.clone();
        let path = standing_path(&phone.key_id());
        tokio::spawn(async move { site.get(&path).await })
    };
    site.wait_for_advisory_lock_waiters(1).await;
    signing.release();

    let list = list.await.unwrap_or_else(|err| panic!("{err}"));
    let single = single.await.unwrap_or_else(|err| panic!("{err}"));
    assert!(list.list("answers").contains(&single.bytes("answer")));
    assert_eq!(gates.count(Point::StandingsSigning), 1);
    assert_eq!(site.stored_standings().await, 3);
}
