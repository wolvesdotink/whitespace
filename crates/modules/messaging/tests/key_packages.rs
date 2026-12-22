//! Key package tests: publish, fetch, consume, last-resort, delete, limits,
//! account deletion and the owner's count.
//!
//! Each test runs against a real Postgres with the module's migration.

use sqlx::PgPool;
use ws_core::Standing;
use ws_protocol::{AccountId, KeyId};

/// A stand-in `AccountStanding` for tests: every account is active unless
/// listed.
struct TestStanding {
    deleted: Vec<AccountId>,
}

impl TestStanding {
    fn active() -> Self {
        Self {
            deleted: Vec::new(),
        }
    }

    fn with_deleted(deleted: Vec<AccountId>) -> Self {
        Self { deleted }
    }
}

impl ws_core::AccountStanding for TestStanding {
    fn lock_standing<'a>(
        &'a self,
        _conn: &'a mut sqlx::PgConnection,
        accounts: &'a [AccountId],
    ) -> ws_core::LookupFuture<'a, Vec<Standing>> {
        let standings = accounts
            .iter()
            .map(|a| {
                if self.deleted.contains(a) {
                    Standing::Deleted
                } else {
                    Standing::Active
                }
            })
            .collect();
        Box::pin(async move { Ok(standings) })
    }

    fn deleted<'a>(
        &'a self,
        _conn: &'a mut sqlx::PgConnection,
        accounts: &'a [AccountId],
    ) -> ws_core::LookupFuture<'a, Vec<AccountId>> {
        let deleted = accounts
            .iter()
            .filter(|a| self.deleted.contains(a))
            .copied()
            .collect();
        Box::pin(async move { Ok(deleted) })
    }
}

fn account(n: u8) -> AccountId {
    AccountId::from_bytes([n; 16])
}

fn device_key(n: u8) -> KeyId {
    KeyId::from_bytes([n; 32])
}

/// A key package entry for publishing, with a unique id from its data.
fn test_entry(n: u8, last_resort: bool) -> ws_messaging::store::PublishEntry {
    let data = vec![n; 100];
    let hash = ws_crypto::ContentHash::of(&data);
    let hash_bytes = hash.as_bytes();
    let pkg_id = match hash_bytes.get(..16) {
        Some(s) => <[u8; 16]>::try_from(s).unwrap_or([0; 16]),
        None => [0; 16],
    };
    let expires_at = if last_resort {
        2_000_000_000i64.saturating_add(ws_messaging::store::LAST_RESORT_LIFETIME_SECS)
    } else {
        2_000_000_000i64.saturating_add(ws_messaging::store::REGULAR_LIFETIME_SECS)
    };
    ws_messaging::store::PublishEntry {
        pkg_id,
        key_package: data,
        last_resort,
        expires_at,
    }
}

const NOW: i64 = 2_000_000_000;

#[sqlx::test]
async fn publish_stores_and_converges(pool: PgPool) {
    let standing = TestStanding::active();
    let a = account(1);
    let dk = device_key(1);
    let entry = test_entry(10, false);
    let pkg_id = entry.pkg_id;

    let inserted = ws_messaging::store::publish(&pool, &standing, &a, &dk, &[entry], NOW)
        .await
        .expect("publish");
    assert_eq!(inserted, 1);

    // Same bytes: 0 inserted (convergence).
    let entry2 = test_entry(10, false);
    assert_eq!(entry2.pkg_id, pkg_id);
    let inserted = ws_messaging::store::publish(&pool, &standing, &a, &dk, &[entry2], NOW)
        .await
        .expect("publish");
    assert_eq!(inserted, 0);
}

#[sqlx::test]
async fn fetch_returns_one_per_device_and_consumes(pool: PgPool) {
    let standing = TestStanding::active();
    let owner = account(1);
    let dk1 = device_key(1);
    let dk2 = device_key(2);

    ws_messaging::store::publish(
        &pool,
        &standing,
        &owner,
        &dk1,
        &[test_entry(10, false), test_entry(11, false)],
        NOW,
    )
    .await
    .expect("publish dk1");
    ws_messaging::store::publish(
        &pool,
        &standing,
        &owner,
        &dk2,
        &[test_entry(20, false)],
        NOW,
    )
    .await
    .expect("publish dk2");

    let fetcher = account(2);
    let packages = ws_messaging::store::fetch(&pool, &standing, &fetcher, &owner, NOW)
        .await
        .expect("fetch");
    assert_eq!(packages.len(), 2, "one per device");

    let packages2 = ws_messaging::store::fetch(&pool, &standing, &fetcher, &owner, NOW)
        .await
        .expect("fetch 2");
    assert_eq!(packages2.len(), 1, "dk1 has one left, dk2 is consumed");

    let packages3 = ws_messaging::store::fetch(&pool, &standing, &fetcher, &owner, NOW)
        .await
        .expect("fetch 3");
    assert_eq!(packages3.len(), 0, "all consumed");
}

#[sqlx::test]
async fn last_resort_is_handed_out_when_no_regular_left(pool: PgPool) {
    let standing = TestStanding::active();
    let owner = account(1);
    let dk = device_key(1);

    ws_messaging::store::publish(
        &pool,
        &standing,
        &owner,
        &dk,
        &[test_entry(10, false), test_entry(99, true)],
        NOW,
    )
    .await
    .expect("publish");

    let fetcher = account(2);

    let p1 = ws_messaging::store::fetch(&pool, &standing, &fetcher, &owner, NOW)
        .await
        .expect("fetch 1");
    assert_eq!(p1.len(), 1);
    assert_ne!(p1[0].key_package, vec![99u8; 100], "not the last-resort");

    let p2 = ws_messaging::store::fetch(&pool, &standing, &fetcher, &owner, NOW)
        .await
        .expect("fetch 2");
    assert_eq!(p2.len(), 1);
    assert_eq!(p2[0].key_package, vec![99u8; 100], "the last-resort");

    // Last-resort is not consumed, so it appears again.
    let p3 = ws_messaging::store::fetch(&pool, &standing, &fetcher, &owner, NOW)
        .await
        .expect("fetch 3");
    assert_eq!(p3.len(), 1);
    assert_eq!(p3[0].key_package, vec![99u8; 100], "last-resort again");
}

#[sqlx::test]
async fn publishing_a_new_last_resort_replaces_the_old(pool: PgPool) {
    let standing = TestStanding::active();
    let owner = account(1);
    let dk = device_key(1);

    ws_messaging::store::publish(&pool, &standing, &owner, &dk, &[test_entry(99, true)], NOW)
        .await
        .expect("publish 1");

    ws_messaging::store::publish(&pool, &standing, &owner, &dk, &[test_entry(98, true)], NOW)
        .await
        .expect("publish 2");

    let fetcher = account(2);
    let packages = ws_messaging::store::fetch(&pool, &standing, &fetcher, &owner, NOW)
        .await
        .expect("fetch");

    assert_eq!(packages.len(), 1);
    assert_eq!(
        packages[0].key_package,
        vec![98u8; 100],
        "the new last-resort"
    );
}

#[sqlx::test]
async fn device_limit_is_enforced(pool: PgPool) {
    let standing = TestStanding::active();
    let owner = account(1);

    for i in 1..=10u8 {
        ws_messaging::store::publish(
            &pool,
            &standing,
            &owner,
            &device_key(i),
            &[test_entry(i, false)],
            NOW,
        )
        .await
        .expect("publish");
    }

    let result = ws_messaging::store::publish(
        &pool,
        &standing,
        &owner,
        &device_key(11),
        &[test_entry(11, false)],
        NOW,
    )
    .await;
    assert!(result.is_err(), "11th device refused");
}

#[sqlx::test]
async fn package_limit_per_device_is_enforced(pool: PgPool) {
    let standing = TestStanding::active();
    let owner = account(1);
    let dk = device_key(1);

    for batch_start in (0..100u8).step_by(20) {
        let entries: Vec<_> = (batch_start..batch_start.saturating_add(20))
            .map(|i| test_entry(i, false))
            .collect();
        ws_messaging::store::publish(&pool, &standing, &owner, &dk, &entries, NOW)
            .await
            .expect("publish batch");
    }

    let result = ws_messaging::store::publish(
        &pool,
        &standing,
        &owner,
        &dk,
        &[test_entry(200, false)],
        NOW,
    )
    .await;
    assert!(result.is_err(), "101st package refused");
}

#[sqlx::test]
async fn delete_by_id_and_all(pool: PgPool) {
    let standing = TestStanding::active();
    let owner = account(1);
    let dk = device_key(1);

    let entry = test_entry(10, false);
    let pkg_id = entry.pkg_id;
    ws_messaging::store::publish(
        &pool,
        &standing,
        &owner,
        &dk,
        &[entry, test_entry(11, false)],
        NOW,
    )
    .await
    .expect("publish");

    let deleted = ws_messaging::store::delete_by_ids(&pool, &dk, &[pkg_id])
        .await
        .expect("delete by id");
    assert_eq!(deleted, 1);

    let counts = ws_messaging::store::count(&pool, &owner)
        .await
        .expect("count");
    assert_eq!(counts.len(), 1);
    assert_eq!(counts[0].regular, 1);

    let deleted = ws_messaging::store::delete_all_for_device(&pool, &dk)
        .await
        .expect("delete all");
    assert_eq!(deleted, 1);

    let counts = ws_messaging::store::count(&pool, &owner)
        .await
        .expect("count");
    assert_eq!(counts.len(), 0);
}

#[sqlx::test]
async fn account_deletion_removes_all_packages(pool: PgPool) {
    let standing = TestStanding::active();
    let owner = account(1);
    let dk = device_key(1);

    ws_messaging::store::publish(
        &pool,
        &standing,
        &owner,
        &dk,
        &[test_entry(10, false), test_entry(99, true)],
        NOW,
    )
    .await
    .expect("publish");

    let mut conn = pool.acquire().await.expect("conn");
    let erased = ws_messaging::store::erase_account(&mut conn, &owner)
        .await
        .expect("erase");
    assert_eq!(erased, 2);

    let counts = ws_messaging::store::count(&pool, &owner)
        .await
        .expect("count");
    assert_eq!(counts.len(), 0);
}

#[sqlx::test]
async fn deleted_account_cannot_publish(pool: PgPool) {
    let owner = account(1);
    let dk = device_key(1);
    let standing = TestStanding::with_deleted(vec![owner]);

    let result =
        ws_messaging::store::publish(&pool, &standing, &owner, &dk, &[test_entry(10, false)], NOW)
            .await;
    assert!(result.is_err(), "deleted account cannot publish");
}

#[sqlx::test]
async fn count_shows_regular_and_last_resort(pool: PgPool) {
    let standing = TestStanding::active();
    let owner = account(1);
    let dk1 = device_key(1);
    let dk2 = device_key(2);

    ws_messaging::store::publish(
        &pool,
        &standing,
        &owner,
        &dk1,
        &[
            test_entry(10, false),
            test_entry(11, false),
            test_entry(99, true),
        ],
        NOW,
    )
    .await
    .expect("publish dk1");
    ws_messaging::store::publish(
        &pool,
        &standing,
        &owner,
        &dk2,
        &[test_entry(20, false)],
        NOW,
    )
    .await
    .expect("publish dk2");

    let counts = ws_messaging::store::count(&pool, &owner)
        .await
        .expect("count");
    assert_eq!(counts.len(), 2);

    let dk1_count = counts
        .iter()
        .find(|c| c.device_key_id == dk1.as_bytes().to_vec());
    let dk2_count = counts
        .iter()
        .find(|c| c.device_key_id == dk2.as_bytes().to_vec());

    assert_eq!(dk1_count.map(|c| c.regular), Some(2));
    assert_eq!(dk1_count.map(|c| c.last_resort), Some(true));
    assert_eq!(dk2_count.map(|c| c.regular), Some(1));
    assert_eq!(dk2_count.map(|c| c.last_resort), Some(false));
}

#[sqlx::test]
async fn expired_packages_are_not_fetched(pool: PgPool) {
    let standing = TestStanding::active();
    let owner = account(1);
    let dk = device_key(1);

    let mut entry = test_entry(10, false);
    entry.expires_at = 1_000_000_000;
    ws_messaging::store::publish(&pool, &standing, &owner, &dk, &[entry], NOW)
        .await
        .expect("publish");

    let fetcher = account(2);
    let packages = ws_messaging::store::fetch(&pool, &standing, &fetcher, &owner, 1_500_000_000)
        .await
        .expect("fetch");
    assert_eq!(packages.len(), 0, "expired packages not served");
}

#[sqlx::test]
async fn remove_expired_cleans_up(pool: PgPool) {
    let standing = TestStanding::active();
    let owner = account(1);
    let dk = device_key(1);

    let mut entry = test_entry(10, false);
    entry.expires_at = 1_000_000_000;
    ws_messaging::store::publish(&pool, &standing, &owner, &dk, &[entry], NOW)
        .await
        .expect("publish");

    let removed = ws_messaging::remove_expired(&pool, 1_500_000_000)
        .await
        .expect("remove expired");
    assert_eq!(removed, 1);

    let counts = ws_messaging::store::count(&pool, &owner)
        .await
        .expect("count");
    assert_eq!(counts.len(), 0);
}
