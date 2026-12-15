//! Ending an account, rule 6 of the state store: the hub deleted the
//! account, and the provider ends its holds, revokes its grants and keeps
//! no row that names it, while another account's holds keep what they
//! keep.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

mod common;

use common::*;
use sqlx::PgPool;
use ws_protocol::{AccountId, ContentId, UnixTime};
use ws_storage::{AccountEnded, AccountUsage, end_account};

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
    let ended = end_account(&f.pool, gone, &grants, &f.clock).await.unwrap();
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
    let again = end_account(&f.pool, gone, &grants, &f.clock).await.unwrap();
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

/// A legacy or another account's later retain until stays: only a retain
/// until that the ended account's hold set is lowered.
#[sqlx::test(migrations = false)]
async fn a_later_retain_until_of_another_account_stays(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(5, 300);
    let id = f.put(&bytes).await;
    f.accept(&f.lease(&[id], t(T0 + WEEK))).await.unwrap();
    let longer = t(T0 + 2 * WEEK);
    let theirs = f.lease_for(STAYS, f.now(), &[id], longer, f.provider_id, &f.hub);
    f.accept(&theirs).await.unwrap();
    let ended = end_account(&f.pool, AccountId::from_bytes(GONE), &[], &f.clock)
        .await
        .unwrap();
    assert_eq!((ended.holds_ended, ended.objects_lowered), (1, 0));
    assert_eq!(f.retain_until(id).await, Some(T0 + 2 * WEEK));

    // The other way round: the ended account's hold is the later one, so
    // the retain until goes down to the other account's.
    let bytes = object(6, 300);
    let id = f.put(&bytes).await;
    let theirs = f.lease_for(STAYS, f.now(), &[id], t(T0 + WEEK), f.provider_id, &f.hub);
    f.accept(&theirs).await.unwrap();
    f.accept(&f.lease(&[id], longer)).await.unwrap();
    let ended = end_account(&f.pool, AccountId::from_bytes(GONE), &[], &f.clock)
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
    let clock = ws_storage::ManualClock::new(t(T0));
    let ended = end_account(&pool, account, &[], &clock).await.unwrap();
    assert_eq!(ended, AccountEnded::default());
    let schema: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_namespace WHERE nspname = 'storage')")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!schema);
}
