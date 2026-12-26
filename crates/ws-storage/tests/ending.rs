//! Ending an account, rule 6 of the state store: the hub deleted the
//! account, and the provider ends its holds, revokes its grants and keeps
//! no row that names it, while another account's holds keep what they
//! keep.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

use crate::common;

use common::*;
use sqlx::PgPool;
use ws_protocol::{AccountId, ContentId, UnixTime};
use ws_storage::{AccountEnded, AccountUsage, PgStateStore, end_account};

/// The account that ends: the default account of the test grants.
const GONE: [u8; 16] = [1; 16];
/// An account that stays.
const STAYS: [u8; 16] = [5; 16];

const WEEK: u64 = 7 * 86_400;

/// The grant id and expires at of a grant envelope, as the hub keeps them.
fn issued(f: &Fixture, grant: &[u8]) -> (ws_protocol::GrantId, UnixTime) {
    (grant_id_of(grant), f.now().saturating_add(GRANT_LIFETIME))
}

/// How many rows of the provider state name `account`.
async fn naming(f: &Fixture, account: [u8; 16]) -> i64 {
    sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM storage.account_holds WHERE account = $1)
              + (SELECT count(*) FROM storage.grant_records WHERE account = $1)
              + (SELECT count(*) FROM storage.objects WHERE account = $1)",
    )
    .bind(&account[..])
    .fetch_one(&f.pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = false)]
async fn an_ended_account_keeps_nothing_and_another_accounts_object_stays(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let gone = AccountId::from_bytes(GONE);
    let stays = AccountId::from_bytes(STAYS);
    let until = t(T0 + WEEK);

    // Only the ending account keeps `only`. Both keep `shared`.
    let only = object(1, 300);
    let shared = object(2, 400);
    let mut grants = Vec::new();
    for bytes in [&only, &shared] {
        let grant = f.grant(bytes);
        grants.push(issued(&f, &grant));
        f.upload(&grant, bytes).await.unwrap();
    }
    let (only_id, shared_id) = (ContentId::of(&only), ContentId::of(&shared));
    f.accept(&f.lease(&[only_id, shared_id], until))
        .await
        .unwrap();
    let theirs = f.lease_for(STAYS, f.now(), &[shared_id], until, f.provider_id, &f.hub);
    f.accept(&theirs).await.unwrap();

    // An upload under way, and a grant not used yet.
    let third = object(3, 200);
    let grant = f.grant(&third);
    grants.push(issued(&f, &grant));
    let mut running = f.provider.start_upload(&grant, None).await.unwrap();
    running.write(&third).await.unwrap();
    let fourth = object(4, 100);
    let unused = f.grant(&fourth);
    grants.push(issued(&f, &unused));

    let stored = f.provider.account_usage(stays).await.unwrap().stored_bytes;
    assert_eq!(stored, 400);
    let ended = end_account(&f.pool, gone, &grants).await.unwrap();
    assert!(ended.state);
    assert_eq!(ended.grants_revoked, 4);
    // The upload hold and the lease hold of each object are one hold. The
    // other account's lease keeps `shared` until the same time, so only
    // the retain until of `only` goes down.
    assert_eq!(ended.holds_ended, 2);
    assert_eq!(ended.objects_lowered, 1);

    // Serving `only` stops at once; `shared` stays, charged to the
    // account that keeps it.
    assert_eq!(code(f.read(only_id).await), "not_found");
    assert_eq!(f.read(shared_id).await.unwrap(), shared);
    assert_eq!(
        f.provider.account_usage(gone).await.unwrap(),
        AccountUsage::default()
    );
    assert_eq!(
        f.provider.account_usage(stays).await.unwrap().stored_bytes,
        400
    );
    assert_eq!(naming(&f, GONE).await, 0);

    // The upload under way attaches nothing, and the unused grant uploads
    // nothing.
    assert_eq!(code(running.finish().await), "account_not_served");
    assert_eq!(code(f.upload(&unused, &fourth).await), "account_not_served");
    assert_eq!(code(f.read(ContentId::of(&third)).await), "not_found");
    assert_eq!(naming(&f, GONE).await, 0);

    // The sweep removes the bytes that only the ended account kept.
    let before = f.files().objects.len();
    let report = f.provider.sweep().await.unwrap();
    assert_eq!(report.objects_deleted, 1);
    assert_eq!(f.files().objects.len(), before - 1);
    assert_eq!(f.read(shared_id).await.unwrap(), shared);

    // A second ending finds nothing left to do.
    let again = end_account(&f.pool, gone, &grants).await.unwrap();
    assert_eq!(
        (again.holds_ended, again.objects_lowered),
        (0, 0),
        "{again:?}"
    );

    // Once every grant passed its completion deadline, the sweep removes
    // the revocations, and the grants are refused as expired.
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    let report = f.provider.sweep().await.unwrap();
    assert_eq!(report.revocations_removed, 4);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.revoked_grants")
            .await,
        0
    );
    assert_eq!(code(f.upload(&unused, &fourth).await), "expired");
    assert_eq!(f.read(shared_id).await.unwrap(), shared);
}

/// Another account's later retain until stays: only a retain until that
/// the ended account's hold set is lowered.
#[sqlx::test(migrations = false)]
async fn a_later_retain_until_of_another_account_stays(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(5, 300);
    let id = f.put(&bytes).await;
    f.accept(&f.lease(&[id], t(T0 + WEEK))).await.unwrap();
    let longer = t(T0 + 2 * WEEK);
    let theirs = f.lease_for(STAYS, f.now(), &[id], longer, f.provider_id, &f.hub);
    f.accept(&theirs).await.unwrap();
    let ended = end_account(&f.pool, AccountId::from_bytes(GONE), &[])
        .await
        .unwrap();
    assert_eq!((ended.holds_ended, ended.objects_lowered), (1, 0));
    assert_eq!(f.retain_until(id).await, Some(T0 + 2 * WEEK));

    // The other way round: the ended account's hold is the later one, so
    // the retain until goes down to the other account's. A second account
    // ends here, since the provider refuses everything of the first now.
    const ALSO_GONE: [u8; 16] = [6; 16];
    let bytes = object(6, 300);
    let grant = f.grant_with(GrantSpec::new(&f, &bytes).account(STAYS));
    let id = f.upload(&grant, &bytes).await.unwrap().content_id;
    let theirs = f.lease_for(STAYS, f.now(), &[id], t(T0 + WEEK), f.provider_id, &f.hub);
    f.accept(&theirs).await.unwrap();
    let mine = f.lease_for(ALSO_GONE, f.now(), &[id], longer, f.provider_id, &f.hub);
    f.accept(&mine).await.unwrap();
    let ended = end_account(&f.pool, AccountId::from_bytes(ALSO_GONE), &[])
        .await
        .unwrap();
    assert_eq!((ended.holds_ended, ended.objects_lowered), (1, 1));
    assert_eq!(f.retain_until(id).await, Some(T0 + WEEK));
    assert_eq!(f.read(id).await.unwrap(), bytes);
}

/// A database on which hosted storage never ran has nothing to end, and
/// the ending creates no provider state.
#[sqlx::test(migrations = false)]
async fn without_provider_state_there_is_nothing_to_end(pool: PgPool) {
    let account = AccountId::from_bytes(GONE);
    let ended = end_account(&pool, account, &[]).await.unwrap();
    assert_eq!(ended, AccountEnded::default());
    let schema: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_namespace WHERE nspname = 'storage')")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!schema);
}

/// A stored time as a number of seconds, as the state store encodes it.
fn decode(value: i64) -> u64 {
    u64::from_ne_bytes(value.to_ne_bytes()) ^ (1 << 63)
}

fn encode(secs: u64) -> i64 {
    i64::from_ne_bytes((secs ^ (1 << 63)).to_ne_bytes())
}

/// The entry of `account` on the list of ended accounts: `None` if there is
/// none, else the first reading the sweep noted, if any.
async fn listed(pool: &PgPool, account: [u8; 16]) -> Option<Option<u64>> {
    let row: Option<Option<i64>> =
        sqlx::query_scalar("SELECT seen_at FROM storage.ended_accounts WHERE account = $1")
            .bind(&account[..])
            .fetch_optional(pool)
            .await
            .unwrap();
    row.map(|seen| seen.map(decode))
}

/// A lease and an upload of an ended account are refused while the
/// account is on the list, and leave nothing. The first sweep that reads
/// the entry notes its reading R, however late, and a sweep removes the
/// entry at R + 4200: the first reading at which the provider refuses, as
/// expired, a lease issued at R + 300, the latest a hub clock 300 seconds
/// ahead could sign before the deletion.
#[sqlx::test(migrations = false)]
async fn an_ended_account_stays_listed_until_its_last_lease_has_expired(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let gone = AccountId::from_bytes(GONE);
    let until = t(T0 + WEEK);
    // An object that another account keeps present.
    let bytes = object(7, 300);
    let id = ContentId::of(&bytes);
    let grant = f.grant_with(GrantSpec::new(&f, &bytes).account(STAYS));
    f.upload(&grant, &bytes).await.unwrap();
    let theirs = f.lease_for(STAYS, f.now(), &[id], until, f.provider_id, &f.hub);
    f.accept(&theirs).await.unwrap();
    let kept = f.retain_until(id).await;
    // A lease and a grant the hub signed before the deletion. The hub
    // names no grant to revoke, so only the list refuses the upload.
    let late = f.lease(&[id], until);
    let other = object(8, 200);
    let unrevoked = f.grant(&other);
    end_account(&f.pool, gone, &[]).await.unwrap();
    assert_eq!(listed(&f.pool, GONE).await, Some(None));

    assert_eq!(code(f.accept(&late).await), "account_not_served");
    assert_eq!(
        code(f.provider.accept_lease_if_present(&late).await),
        "account_not_served"
    );
    assert_eq!(
        code(f.upload(&unrevoked, &other).await),
        "account_not_served"
    );
    assert_eq!(naming(&f, GONE).await, 0);
    assert_eq!(
        f.provider.account_usage(gone).await.unwrap(),
        AccountUsage::default()
    );
    assert_eq!(f.retain_until(id).await, kept);
    assert_eq!(code(f.read(ContentId::of(&other)).await), "not_found");

    // Time without a sweep does not count: the first sweep notes R.
    let r = T0 + 10_000;
    f.clock.set(t(r));
    assert_eq!(f.provider.sweep().await.unwrap().endings_removed, 0);
    assert_eq!(listed(&f.pool, GONE).await, Some(Some(r)));
    let ahead = f.lease_for(GONE, t(r + 300), &[id], until, f.provider_id, &f.hub);
    f.clock.set(t(r + 4199));
    assert_eq!(f.provider.sweep().await.unwrap().endings_removed, 0);
    assert_eq!(listed(&f.pool, GONE).await, Some(Some(r)));
    assert_eq!(code(f.accept(&ahead).await), "account_not_served");
    f.clock.set(t(r + 4200));
    assert_eq!(f.provider.sweep().await.unwrap().endings_removed, 1);
    assert_eq!(listed(&f.pool, GONE).await, None);
    assert_eq!(code(f.accept(&ahead).await), "expired");
    assert_eq!(naming(&f, GONE).await, 0);
    assert_eq!(f.read(id).await.unwrap(), bytes);
}

/// A second ending keeps the reading the sweep first noted, so a retry of
/// the erasure never moves the removal later than it has to be, nor
/// earlier.
#[sqlx::test(migrations = false)]
async fn a_second_ending_keeps_the_first_reading(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let gone = AccountId::from_bytes(GONE);
    end_account(&f.pool, gone, &[]).await.unwrap();
    f.provider.sweep().await.unwrap();
    assert_eq!(listed(&f.pool, GONE).await, Some(Some(T0)));
    f.clock.set(t(T0 + 100));
    end_account(&f.pool, gone, &[]).await.unwrap();
    f.provider.sweep().await.unwrap();
    assert_eq!(listed(&f.pool, GONE).await, Some(Some(T0)));
}

/// The ending reads the stored provider clock and stores no reading of
/// its own, whatever the system time of its process. An object only the
/// ended account kept is still not served at once: its retain until goes
/// to the stored value less the skew.
#[sqlx::test(migrations = false)]
async fn an_ending_stores_no_clock_reading(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(9, 300);
    let id = f.put(&bytes).await;
    f.accept(&f.lease(&[id], t(T0 + WEEK))).await.unwrap();
    // A sweep stores the provider's reading.
    f.clock.set(t(T0 + 50));
    f.provider.sweep().await.unwrap();
    assert_eq!(f.read(id).await.unwrap(), bytes);
    let stored = f.stored_clock().await;
    assert_eq!(stored, T0 + 50);

    let ended = end_account(&f.pool, AccountId::from_bytes(GONE), &[])
        .await
        .unwrap();
    assert_eq!((ended.holds_ended, ended.objects_lowered), (1, 1));
    assert_eq!(f.stored_clock().await, stored);
    assert_eq!(f.retain_until(id).await, Some(stored - 300));
    // The provider's clock has not moved, and the object is not served.
    assert_eq!(code(f.read(id).await), "not_found");
}

/// A provider state whose clock no step ever read stores the earliest
/// time. The ending then lowers to the earliest time, which every real
/// reading is far past, and still stores nothing.
#[sqlx::test(migrations = false)]
async fn an_ending_on_a_state_without_a_clock_reading_lowers_to_the_earliest_time(pool: PgPool) {
    PgStateStore::new(pool.clone()).migrate().await.unwrap();
    let id = ContentId::of(b"kept by the ended account alone");
    let gone = AccountId::from_bytes(GONE);
    sqlx::query("INSERT INTO storage.objects (content_id, retain_until) VALUES ($1, $2)")
        .bind(&id.to_bytes()[..])
        .bind(encode(T0 + WEEK))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO storage.account_holds (content_id, account, retain_until) \
         VALUES ($1, $2, $3)",
    )
    .bind(&id.to_bytes()[..])
    .bind(&GONE[..])
    .bind(encode(T0 + WEEK))
    .execute(&pool)
    .await
    .unwrap();
    let clock = || async {
        let value: i64 = sqlx::query_scalar("SELECT value FROM storage.provider_clock")
            .fetch_one(&pool)
            .await
            .unwrap();
        decode(value)
    };
    assert_eq!(clock().await, 0);
    let ended = end_account(&pool, gone, &[]).await.unwrap();
    assert_eq!((ended.holds_ended, ended.objects_lowered), (1, 1));
    assert_eq!(clock().await, 0);
    let retain_until: i64 =
        sqlx::query_scalar("SELECT retain_until FROM storage.objects WHERE content_id = $1")
            .bind(&id.to_bytes()[..])
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(decode(retain_until), 0);
}
