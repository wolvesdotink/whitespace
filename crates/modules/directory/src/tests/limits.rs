//! The work limits of a lookup: the signature budget of one lookup, the
//! signing permits that post reads have to themselves, the admission of
//! route requests, and two overlapping batches. The order of each race
//! comes from gates and lock waits, never from sleeps.

use std::collections::BTreeMap;
use std::time::Duration;

use axum::http::StatusCode;
use sqlx::PgPool;
use ws_protocol::KeyId;

use super::common::{Account, Device, Site, WAIT_LIMIT, hex};
use super::gated_site_with_limits;
use crate::hooks::Point;
use crate::store::Limits;

fn list_path(account: &Account) -> String {
    format!(
        "/directory/accounts/{}/key-standings",
        hex(account.id.as_bytes())
    )
}

fn standing_path(key: &KeyId) -> String {
    format!("/directory/key-standings/{}", hex(key.as_bytes()))
}

/// Records `count` devices for `account`, with seeds that start with
/// `tag`, and returns them in ascending order of key id.
async fn devices(site: &Site, account: &Account, tag: u8, count: usize) -> Vec<Device> {
    let mut devices = Vec::with_capacity(count);
    for i in 0..count {
        let mut seed = [tag; 32];
        seed[1] = u8::try_from(i).unwrap_or(0);
        devices.push(site.device_of_seed(account, &seed).await);
    }
    devices.sort_by_key(Device::key_id);
    devices
}

/// The key standings `answers` gives for `keys`, by key id.
async fn post_read(site: &Site, keys: &[KeyId]) -> BTreeMap<KeyId, Vec<u8>> {
    let hub = site
        .state
        .hub_directory()
        .unwrap_or_else(|| panic!("no hub directory"));
    let answers = hub
        .answers(&site.state, keys, &[])
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    answers
        .standings
        .iter()
        .map(|s| s.key_id)
        .zip(answers.key_standings)
        .collect()
}

/// A lookup charges every signature against its budget and never signs
/// more than is left. Here the budget is 6 and a chunk 4.
///
/// First, another lookup signs one key of the list's first chunk while
/// the list waits for that key's signing lock, so the list's first chunk
/// signs 3. Its second chunk may sign only the 3 left, and its third pass
/// may only reuse: 2 keys are still stale, so it answers `busy` after 6
/// signatures. Second, a list of 7 cold keys signs 4 and then 3 would
/// finish it, but only 2 are left: it stops at 6 and answers `busy`, also
/// though the next chunk would have been its last.
#[sqlx::test(migrations = false)]
async fn a_lookup_never_signs_more_than_its_budget(pool: PgPool) {
    let limits = Limits {
        sign_chunk: 4,
        max_signed: 6,
        ..Limits::default()
    };
    let (site, gates) = gated_site_with_limits(pool, limits).await;
    let quill = site.account(1).await;
    let keys = devices(&site, &quill, 0xa0, 9).await;

    // A lookup of the first key holds its signing lock, unsigned.
    let signing = gates.arm(Point::StandingsSigning);
    let single = {
        let site = site.clone();
        let path = standing_path(&keys[0].key_id());
        tokio::spawn(async move { site.get(&path).await })
    };
    signing.reached().await;
    // The list finds all 9 stale and waits for that lock.
    let list = {
        let site = site.clone();
        let path = list_path(&quill);
        tokio::spawn(async move { site.get(&path).await })
    };
    site.wait_for_advisory_lock_waiters(1).await;
    signing.release();

    let single = single.await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(single.status, StatusCode::OK, "{:#}", single.body);
    let list = list.await.unwrap_or_else(|err| panic!("{err}"));
    list.assert_refused(StatusCode::SERVICE_UNAVAILABLE, "busy");
    // One by the single lookup, then 3 and 3 by the list.
    assert_eq!(site.stored_standings().await, 1 + 6);
    // The next request signs the 2 left and answers.
    assert_eq!(site.get(&list_path(&quill)).await.list("answers").len(), 9);
    assert_eq!(site.stored_standings().await, 9);

    let ink = site.account(2).await;
    devices(&site, &ink, 0xb0, 7).await;
    site.get(&list_path(&ink))
        .await
        .assert_refused(StatusCode::SERVICE_UNAVAILABLE, "busy");
    assert_eq!(site.stored_standings().await, 9 + 6);
    assert_eq!(site.get(&list_path(&ink)).await.list("answers").len(), 7);
}

/// Signatures that a later check discards count against the budget. The
/// clock jumps by the refresh age while a list signs its only chunk, so
/// both answers are stale at the final reading and neither is stored. The
/// budget of 2 is spent, so the next pass answers `busy` without signing
/// again: 2 signatures, 0 stored answers.
#[sqlx::test(migrations = false)]
async fn a_discarded_signature_counts_against_the_budget(pool: PgPool) {
    let limits = Limits {
        sign_chunk: 2,
        max_signed: 2,
        ..Limits::default()
    };
    let (site, gates) = gated_site_with_limits(pool, limits).await;
    let quill = site.account(1).await;
    devices(&site, &quill, 0xc0, 2).await;

    let signing = gates.arm(Point::StandingsSigning);
    let list = {
        let site = site.clone();
        let path = list_path(&quill);
        tokio::spawn(async move { site.get(&path).await })
    };
    signing.reached().await;
    let clock = site.clock().await;
    site.set_clock(clock + crate::fresh::REFRESH_AGE_SECS).await;
    signing.release();

    let list = list.await.unwrap_or_else(|err| panic!("{err}"));
    list.assert_refused(StatusCode::SERVICE_UNAVAILABLE, "busy");
    assert_eq!(gates.count(Point::StandingSigned), 2);
    assert_eq!(gates.count(Point::StandingsStored), 1);
    assert_eq!(site.stored_standings().await, 0);
}

/// Route requests hold every route signing permit and every place, and a
/// post read that needs a new answer still signs at once with a permit of
/// its own. A third route request gets `busy` once its wait, here none, is
/// over.
#[sqlx::test(migrations = false)]
async fn a_post_read_signs_while_route_requests_take_every_route_permit(pool: PgPool) {
    let limits = Limits {
        route_lookups: 2,
        route_wait: Duration::ZERO,
        route_signing: 1,
        post_signing: 1,
        ..Limits::default()
    };
    let (site, gates) = gated_site_with_limits(pool, limits).await;
    let quill = site.account(1).await;
    devices(&site, &quill, 0xc0, 3).await;
    let ink = site.account(2).await;
    let routed = site.device(&ink, 21).await;
    let posted = site.device(&ink, 22).await;

    // A cold account list holds the only route signing permit, unsigned.
    let signing = gates.arm(Point::StandingsSigning);
    let list = {
        let site = site.clone();
        let path = list_path(&quill);
        tokio::spawn(async move { site.get(&path).await })
    };
    signing.reached().await;
    // A second route request holds the other place.
    let locked = gates.arm(Point::StandingsLocked);
    let second = {
        let site = site.clone();
        let path = standing_path(&routed.key_id());
        tokio::spawn(async move { site.get(&path).await })
    };
    locked.reached().await;

    // Every place is taken: a third gets `busy`.
    for path in [
        "/directory/hub-keys".to_owned(),
        standing_path(&posted.key_id()),
        list_path(&ink),
    ] {
        let busy = tokio::time::timeout(WAIT_LIMIT, site.get(&path))
            .await
            .unwrap_or_else(|_| panic!("{path} waits past its time"));
        busy.assert_refused(StatusCode::SERVICE_UNAVAILABLE, "busy");
        assert_eq!(
            busy.headers
                .get("retry-after")
                .and_then(|v| v.to_str().ok()),
            Some("1")
        );
    }

    // A post read of a cold key signs now.
    let answered = tokio::time::timeout(WAIT_LIMIT, post_read(&site, &[posted.key_id()]))
        .await
        .unwrap_or_else(|_| panic!("the post read waited for a route request"));
    assert_eq!(answered.len(), 1);

    locked.release();
    signing.release();
    let list = list.await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(list.list("answers").len(), 3);
    let second = second.await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(second.status, StatusCode::OK, "{:#}", second.body);
    assert_eq!(site.stored_standings().await, 5);
}

/// With every place taken, one route request waits for its turn and then
/// answers. One more than may wait gets `busy` while the first still waits.
#[sqlx::test(migrations = false)]
async fn a_route_request_waits_for_its_turn_in_a_short_queue(pool: PgPool) {
    let limits = Limits {
        route_lookups: 1,
        route_waiting: 1,
        route_wait: WAIT_LIMIT,
        ..Limits::default()
    };
    let (site, gates) = gated_site_with_limits(pool, limits).await;
    let quill = site.account(1).await;
    let phone = site.device(&quill, 21).await;

    let locked = gates.arm(Point::StandingsLocked);
    let first = {
        let site = site.clone();
        let path = standing_path(&phone.key_id());
        tokio::spawn(async move { site.get(&path).await })
    };
    locked.reached().await;
    // Asked in this order. The place is given back only after the refusal.
    let (waited, ()) = tokio::join!(biased; site.get("/directory/hub-keys"), async {
        let refused = site.get("/directory/hub-keys").await;
        refused.assert_refused(StatusCode::SERVICE_UNAVAILABLE, "busy");
        locked.release();
    });
    assert_eq!(waited.status, StatusCode::OK, "{:#}", waited.body);
    let first = first.await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(first.status, StatusCode::OK, "{:#}", first.body);
}

/// Two batches of answers for post reads overlap in one key, and each
/// finds a different set of keys stale: the first signs a and b, the
/// second waits for b's signing lock, then signs only c and serves the b
/// the first signed.
#[sqlx::test(migrations = false)]
async fn two_overlapping_batches_sign_each_answer_once(pool: PgPool) {
    let (site, gates) = gated_site_with_limits(pool, Limits::default()).await;
    let quill = site.account(1).await;
    let keys: Vec<KeyId> = devices(&site, &quill, 0xd0, 3)
        .await
        .iter()
        .map(Device::key_id)
        .collect();
    let (a, b, c) = (keys[0], keys[1], keys[2]);

    let signing = gates.arm(Point::StandingsSigning);
    let first = {
        let site = site.clone();
        tokio::spawn(async move { post_read(&site, &[a, b]).await })
    };
    signing.reached().await;
    let second = {
        let site = site.clone();
        tokio::spawn(async move { post_read(&site, &[b, c]).await })
    };
    site.wait_for_advisory_lock_waiters(1).await;
    signing.release();

    let first = first.await.unwrap_or_else(|err| panic!("{err}"));
    let second = second.await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(first.keys().copied().collect::<Vec<_>>(), [a, b]);
    assert_eq!(second.keys().copied().collect::<Vec<_>>(), [b, c]);
    assert_eq!(first[&b], second[&b]);
    // Two signing transactions, which stored 2 and 1 answers.
    assert_eq!(gates.count(Point::StandingsSigning), 2);
    assert_eq!(gates.count(Point::StandingsStored), 2);
    assert_eq!(site.stored_standings().await, 3);
}

/// A list that signs in several chunks gives its signing permit back
/// after each chunk: with one route signing permit, a lookup that comes
/// while the list is between chunks signs and answers before the list's
/// next chunk.
#[sqlx::test(migrations = false)]
async fn a_list_gives_its_signing_permit_back_between_chunks(pool: PgPool) {
    let limits = Limits {
        sign_chunk: 2,
        route_signing: 1,
        ..Limits::default()
    };
    let (site, gates) = gated_site_with_limits(pool, limits).await;
    let quill = site.account(1).await;
    devices(&site, &quill, 0xe0, 4).await;
    let ink = site.account(2).await;
    let phone = site.device(&ink, 31).await;

    let committed = gates.arm(Point::StandingsCommitted);
    let list = {
        let site = site.clone();
        let path = list_path(&quill);
        tokio::spawn(async move { site.get(&path).await })
    };
    committed.reached().await;
    assert_eq!(site.stored_standings().await, 2);

    let single = tokio::time::timeout(WAIT_LIMIT, site.standing(&phone))
        .await
        .unwrap_or_else(|_| panic!("the lookup waited for the list's next chunk"));
    assert_eq!(single.status, StatusCode::OK, "{:#}", single.body);
    assert_eq!(site.stored_standings().await, 3);

    committed.release();
    let list = list.await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(list.list("answers").len(), 4);
    assert_eq!(site.stored_standings().await, 5);
}
