//! The ending of an account against the steps that run while it runs,
//! rule 6 of the state store: a lease delivered late, a lease, a
//! reservation and step 2 that hold the account's lock, restart recovery
//! of a completed record, and the sweep's removal of revocations.

use sqlx::PgPool;
use ws_protocol::{AccountId, ContentId, UnixTime};

use super::common::*;
use super::{Hooked, Pause, crash_at, is_crash};
use crate::hooks::HookPoint;
use crate::{AccountUsage, end_account};

/// The account that ends: the default account of the test grants and
/// leases.
const GONE: [u8; 16] = [1; 16];
/// An account that stays.
const STAYS: [u8; 16] = [5; 16];

const WEEK: u64 = 7 * 86_400;

/// How many rows of the provider state name `account`, the list of ended
/// accounts aside.
async fn naming(f: &Hooked, account: [u8; 16]) -> i64 {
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

/// Ends `GONE` in a task of its own, naming `grants`.
fn spawn_end(
    f: &Hooked,
    grants: Vec<(ws_protocol::GrantId, UnixTime)>,
) -> tokio::task::JoinHandle<crate::AccountEnded> {
    let pool = f.pool.clone();
    tokio::spawn(async move {
        end_account(&pool, AccountId::from_bytes(GONE), &grants)
            .await
            .unwrap()
    })
}

/// An object that `STAYS` uploaded and keeps present until a week on.
async fn kept_by_another(f: &Hooked, seed: u8) -> (Vec<u8>, ContentId) {
    let bytes = object(seed, 300);
    let id = ContentId::of(&bytes);
    let grant = f.grant_with(GrantSpec::new(f, &bytes).account(STAYS));
    f.upload(&grant, &bytes).await.unwrap();
    let theirs = f.lease_for(STAYS, f.now(), &[id], t(T0 + WEEK), f.provider_id, &f.hub);
    f.accept(&theirs).await.unwrap();
    (bytes, id)
}

/// A lease of the account verified before the ending, whose atomic step
/// runs only after the ending finished, as when the hub dropped the
/// request while the provider's task went on. The step finds the account
/// on the list and refuses the lease, which leaves no hold, for the
/// conditional lease of a registration and for an ordinary one alike.
#[sqlx::test(migrations = false)]
async fn a_lease_applied_after_the_ending_is_refused_and_leaves_nothing(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let (bytes, id) = kept_by_another(&f, 1).await;
    let kept = f.retain_until(id).await;
    for conditional in [true, false] {
        let lease = f.lease(&[id], t(T0 + 2 * WEEK));
        let verified = Pause::install(&f.hooks, HookPoint::LeaseVerified, 1);
        let p = f.provider.clone();
        let accept = tokio::spawn(async move {
            if conditional {
                p.accept_lease_if_present(&lease).await.map(|_| ())
            } else {
                p.accept_lease(&lease).await.map(|_| ())
            }
        });
        verified.reached(1).await;
        let ended = join(spawn_end(&f, Vec::new())).await;
        assert_eq!(ended.holds_ended, 0);
        verified.release(1);
        assert_eq!(code(join(accept).await), "account_not_served");
        assert_eq!(naming(&f, GONE).await, 0);
        assert_eq!(f.retain_until(id).await, kept);
        assert_eq!(
            f.provider
                .account_usage(AccountId::from_bytes(GONE))
                .await
                .unwrap(),
            AccountUsage::default()
        );
    }
    assert_eq!(f.read(id).await.unwrap(), bytes);
}

/// A lease that holds the account's lock when the ending starts: the
/// ending's insert into the list waits for it, the lease commits its hold
/// first, and the ending then ends that hold.
#[sqlx::test(migrations = false)]
async fn an_ending_waits_for_a_lease_that_holds_the_account_lock(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let (_, id) = kept_by_another(&f, 2).await;
    let kept = f.retain_until(id).await;
    let lease = f.lease(&[id], t(T0 + 2 * WEEK));
    let locked = Pause::install(&f.hooks, HookPoint::LeaseLocked, 1);
    let p = f.provider.clone();
    let accept = tokio::spawn(async move { p.accept_lease(&lease).await });
    locked.reached(1).await;
    let end = spawn_end(&f, Vec::new());
    lock_waiters(&f.pool, 1).await;
    locked.release(1);
    join(accept).await.unwrap();
    let ended = join(end).await;
    assert_eq!((ended.holds_ended, ended.objects_lowered), (1, 1));
    assert_eq!(naming(&f, GONE).await, 0);
    // The later retain until of the ended account's hold goes; the other
    // account's stays.
    assert_eq!(f.retain_until(id).await, kept);
}

/// A reservation that holds the account's lock when the ending starts
/// commits its record first. The ending, which the hub told of no grant,
/// finds the record by its account, revokes its grant and clears the
/// account; the upload then attaches nothing.
#[sqlx::test(migrations = false)]
async fn an_ending_waits_for_a_reservation_and_revokes_its_grant(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(3, 300);
    let grant = f.grant(&bytes);
    let locked = Pause::install(&f.hooks, HookPoint::ReserveLocked, 1);
    let p = f.provider.clone();
    let start = tokio::spawn(async move { p.start_upload(&grant, None).await });
    locked.reached(1).await;
    let end = spawn_end(&f, Vec::new());
    lock_waiters(&f.pool, 1).await;
    locked.release(1);
    let mut upload = join(start).await.unwrap();
    let ended = join(end).await;
    assert_eq!(ended.grants_revoked, 1);
    assert_eq!(naming(&f, GONE).await, 0);
    upload.write(&bytes).await.unwrap();
    assert_eq!(code(upload.finish().await), "account_not_served");
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");
    assert_eq!(naming(&f, GONE).await, 0);
}

/// Step 2 of an upload holds the grant record row and has found neither
/// the account on the list nor the grant revoked when the ending starts.
/// The ending puts the account on the list and inserts the revocation,
/// whose update of the record row then waits for step 2. Step 2 attaches
/// the object and commits the upload hold after the revocation insert;
/// the revocation then clears the record's account, and the scan of the
/// holds that follows ends the upload hold, so the object, which only
/// that hold kept, is no longer served.
#[sqlx::test(migrations = false)]
async fn an_ending_ends_the_hold_of_a_step_two_in_flight(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(4, 300);
    let id = ContentId::of(&bytes);
    let grant = f.grant(&bytes);
    let issued = (grant_id_of(&grant), f.now().saturating_add(GRANT_LIFETIME));
    let checked = Pause::install(&f.hooks, HookPoint::ServableChecked, 1);
    let p = f.provider.clone();
    let b = bytes.clone();
    let task = tokio::spawn(async move { upload(&p, &grant, &b).await });
    checked.reached(1).await;
    let end = spawn_end(&f, vec![issued]);
    lock_waiters(&f.pool, 1).await;
    let revoked = f
        .sql_count("SELECT count(*) FROM storage.revoked_grants")
        .await;
    assert_eq!(revoked, 0, "the revocation is not committed yet");
    checked.release(1);
    join(task).await.unwrap();
    let ended = join(end).await;
    assert_eq!(ended.grants_revoked, 1);
    assert_eq!((ended.holds_ended, ended.objects_lowered), (1, 1));
    assert_eq!(naming(&f, GONE).await, 0);
    assert_eq!(code(f.read(id).await), "not_found");
}

/// An upload that crashed after step 1 leaves a completed record that
/// restart recovery attaches. If the hub ended the account in between,
/// the revocation cleared the record's account, and recovery attaches
/// nothing: it lists the staged bytes for deletion.
#[sqlx::test(migrations = false)]
async fn recovery_attaches_nothing_for_a_record_revoked_after_step_one(pool: PgPool) {
    let mut f = Hooked::new(pool).await;
    let bytes = object(5, 3000);
    let id = ContentId::of(&bytes);
    let grant = f.grant(&bytes);
    let issued = (grant_id_of(&grant), f.now().saturating_add(GRANT_LIFETIME));
    crash_at(&f.hooks, HookPoint::Completed);
    let result = f.upload(&grant, &bytes).await;
    assert!(is_crash(&result), "{result:?}");
    f.hooks.clear(HookPoint::Completed);
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("completed"));

    let ended = join(spawn_end(&f, vec![issued])).await;
    assert_eq!(ended.grants_revoked, 1);
    assert_eq!(naming(&f, GONE).await, 0);
    let report = f.restart_and_recover().await;
    assert_eq!(report.records_attached, 0);
    assert_eq!(report.records_discarded, 1);
    assert_eq!(code(f.read(id).await), "not_found");
    assert_eq!(naming(&f, GONE).await, 0);
    assert!(f.files().objects.is_empty(), "{:?}", f.files().objects);
}

/// The sweep removes a passed revocation while an ending revokes the same
/// grant again. The ending's insert waits for the removal to commit, then
/// puts the grant back on the list; neither waits for the other in a
/// cycle, and the next sweep removes it again.
#[sqlx::test(migrations = false)]
async fn a_revocation_racing_its_removal_is_kept_and_removed_again(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let bytes = object(6, 300);
    let grant = f.grant(&bytes);
    let issued = (grant_id_of(&grant), f.now().saturating_add(GRANT_LIFETIME));
    join(spawn_end(&f, vec![issued])).await;
    let revocations = || f.sql_count("SELECT count(*) FROM storage.revoked_grants");
    assert_eq!(revocations().await, 1);

    // Past the grant's completion deadline, the sweep removes it.
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    let deleted = Pause::install(&f.hooks, HookPoint::RevocationsDeleted, 1);
    let p = f.provider.clone();
    let sweep = tokio::spawn(async move { p.sweep().await });
    deleted.reached(1).await;
    let end = spawn_end(&f, vec![issued]);
    lock_waiters(&f.pool, 1).await;
    deleted.release(1);
    assert_eq!(join(sweep).await.unwrap().revocations_removed, 1);
    assert_eq!(join(end).await.grants_revoked, 1);
    assert_eq!(revocations().await, 1);
    // The grant is refused as expired, and the next sweep removes the
    // revocation again.
    assert_eq!(code(f.upload(&grant, &bytes).await), "expired");
    assert_eq!(f.provider.sweep().await.unwrap().revocations_removed, 1);
    assert_eq!(revocations().await, 0);
}

/// An ending commits after the sweep read its clock and before the sweep
/// stamps the entries. The sweep must not stamp that entry with a reading
/// from before its commit: a lease the hub signed after that reading could
/// then outlast the entry. The entry stays unseen, and the next sweep
/// stamps it with its own reading.
#[sqlx::test(migrations = false)]
async fn an_ending_that_commits_after_the_sweeps_reading_stays_unseen(pool: PgPool) {
    let f = Hooked::new(pool).await;
    let seen = || async {
        sqlx::query_as::<_, (Option<i64>,)>(
            "SELECT seen_at FROM storage.ended_accounts WHERE account = $1",
        )
        .bind(&GONE[..])
        .fetch_optional(&f.pool)
        .await
        .unwrap()
    };

    let read = Pause::install(&f.hooks, HookPoint::EndingsRead, 1);
    let p = f.provider.clone();
    let sweep = tokio::spawn(async move { p.sweep().await });
    read.reached(1).await;
    // The sweep holds the clock row. The ending's insert takes no clock
    // row, so the entry commits now; the rest of the ending may wait.
    let end = spawn_end(&f, Vec::new());
    let mut tries = 0;
    while seen().await.is_none() {
        tries += 1;
        assert!(tries < 1000, "the ending did not list the account");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    read.release(1);
    join(sweep).await.unwrap();
    join(end).await;
    assert_eq!(seen().await, Some((None,)));

    // The next sweep reads the entry before its clock and stamps it.
    f.clock.set(t(T0 + 60));
    f.provider.sweep().await.unwrap();
    assert!(matches!(seen().await, Some((Some(_),))));
}
