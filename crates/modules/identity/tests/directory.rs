//! The identity module's `KeyDirectory`: what another module reads about
//! device keys inside its own transaction, and how that read orders
//! against the recording of a revocation.

use crate::common;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use ws_core::{AccountStanding, AccountSuspension, KeyDirectory, LookupError};
use ws_identity::IdentityDirectory;
use ws_protocol::{AccountId, KeyId, UnixTime};

async fn begin(pool: &PgPool) -> sqlx::Transaction<'static, sqlx::Postgres> {
    let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx
}

/// R of `key`, as the identity module recorded it.
async fn recorded_r(pool: &PgPool, key: KeyId) -> u64 {
    let value: i64 =
        sqlx::query_scalar("SELECT recorded_at FROM identity.revocations WHERE key_id = $1")
            .bind(&key.as_bytes()[..])
            .fetch_one(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    u64::try_from(value).unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn answers_with_the_account_the_key_and_r(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let directory = IdentityDirectory::with_clock(hub.clock.clone());
    let account = hub.create_account().await;
    let second = device_key();
    hub.add_device(&account, &second).await;
    let first_id = key_id(&account.device);
    let second_id = key_id(&second);
    let unknown = KeyId::from_bytes([7; 32]);

    let mut tx = begin(&pool).await;
    let record = directory
        .lock_device_key(&mut tx, &first_id)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("no record"));
    assert_eq!(record.account, account.id);
    assert_eq!(record.key, account.device.verifying_key().as_bytes());
    assert_eq!(record.revoked_at, None);
    let none = directory
        .lock_device_key(&mut tx, &unknown)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(none, None);
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));

    hub.clock.advance(5);
    hub.revoke(
        &account,
        &revocation(&account.root, account.id, second_id, hub.now()),
    )
    .await
    .assert_status(StatusCode::CREATED);

    let mut conn = pool.acquire().await.unwrap_or_else(|err| panic!("{err}"));
    let mut records = directory
        .device_keys(&mut conn, &[first_id, second_id, unknown])
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    records.sort_by_key(|(id, _)| *id);
    let mut expected = vec![
        (first_id, None),
        (second_id, Some(UnixTime::from_secs(T0 + 5))),
    ];
    expected.sort_by_key(|(id, _)| *id);
    let got: Vec<_> = records
        .iter()
        .map(|(id, record)| (*id, record.revoked_at))
        .collect();
    assert_eq!(got, expected);
    assert!(
        records
            .iter()
            .all(|(_, record)| record.account == account.id)
    );
}

#[sqlx::test(migrations = false)]
async fn a_revocation_waits_for_a_shared_lock_and_dates_r_after_its_clock_reading(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let directory = IdentityDirectory::with_clock(hub.clock.clone());
    let account = hub.create_account().await;
    let device = key_id(&account.device);

    hub.clock.advance(10);
    let mut tx = begin(&pool).await;
    let record = directory
        .lock_device_key(&mut tx, &device)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(record.and_then(|r| r.revoked_at), None);
    let reading = directory
        .hub_clock(&mut tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(reading.as_secs(), T0 + 10);

    // A second holder of the shared lock does not wait.
    let mut other = begin(&pool).await;
    directory
        .lock_device_key(&mut other, &device)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    other.commit().await.unwrap_or_else(|err| panic!("{err}"));

    // The revocation waits for the holder. Meanwhile the system time goes
    // back, which must not date R before the holder's reading.
    let task = {
        let hub = hub.clone();
        let envelope = sign_out(&account.device, account.id, hub.now());
        tokio::spawn(async move { hub.sign_out(&account, &envelope).await })
    };
    hub.wait_for_lock_waiters(1).await;
    hub.clock.set(T0);
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    task.await
        .unwrap_or_else(|err| panic!("{err}"))
        .assert_status(StatusCode::CREATED);
    assert_eq!(recorded_r(&pool, device).await, T0 + 10);
}

/// A publication that locked its key before the decision commits before it.
/// A later one fails, unless the key is not of the account that sends it.
#[sqlx::test(migrations = false)]
async fn a_suspension_waits_for_a_publication_and_shows_to_no_stranger(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let directory = IdentityDirectory::with_clock(hub.clock.clone());
    let account = hub.create_account().await;
    let device = key_id(&account.device);
    let mut publisher = begin(&pool).await;
    let locked = directory.lock_publishing_key(&mut publisher, &account.id, &device);
    assert!(matches!(locked.await, Ok(Some(_))));

    let mut decision = begin(&pool).await;
    let until = UnixTime::from_secs(T0 + 86_400);
    let (suspended, published) = tokio::join!(
        directory.suspend(&mut decision, &account.id, [7; 16], Some(until)),
        async {
            hub.wait_for_lock_waiters(1).await;
            publisher.commit().await
        }
    );
    assert!(matches!(suspended, Ok(true)), "{suspended:?}");
    assert!(published.is_ok() && decision.commit().await.is_ok());

    let mut later = begin(&pool).await;
    let own = directory.lock_publishing_key(&mut later, &account.id, &device);
    assert!(matches!(own.await, Err(LookupError::Busy)));
    let stranger = AccountId::from_bytes([9; 16]);
    let seen = directory.lock_publishing_key(&mut later, &stranger, &device);
    assert!(matches!(seen.await, Ok(Some(_))));
    drop(later);

    let mut conn = pool.acquire().await.unwrap_or_else(|err| panic!("{err}"));
    let both = [account.id, stranger];
    let barred = directory.barred(&mut conn, &both).await;
    assert!(matches!(barred.as_deref(), Ok([one]) if *one == account.id));
    // The hub lets a suspended account delete itself, by a layer that this
    // module does not have.
    hub.clock.advance(86_400);
    let barred = directory.barred(&mut conn, &both).await;
    assert!(matches!(barred.as_deref(), Ok([])));
    let deleted = hub.delete_account(&account).await;
    deleted.assert_status(StatusCode::ACCEPTED);
}

#[sqlx::test(migrations = false)]
async fn a_lock_after_a_revocation_sees_it(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let directory = IdentityDirectory::with_clock(hub.clock.clone());
    let account = hub.create_account().await;
    let device = key_id(&account.device);
    hub.clock.advance(3);
    hub.sign_out(&account, &sign_out(&account.device, account.id, hub.now()))
        .await
        .assert_status(StatusCode::CREATED);

    // The system time goes back, and the hub clock does not.
    hub.clock.set(T0);
    let mut tx = begin(&pool).await;
    let record = directory
        .lock_device_key(&mut tx, &device)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .unwrap_or_else(|| panic!("no record"));
    let reading = directory
        .hub_clock(&mut tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(record.revoked_at, Some(UnixTime::from_secs(T0 + 3)));
    assert!(reading >= UnixTime::from_secs(T0 + 3));
    assert_eq!(stored_clock(&pool).await, T0 + 3);
}

/// A peek reads the clock while another transaction holds the clock row,
/// without waiting for it, and stores nothing. A reading with the peek as
/// its floor stores at least the peek, also after the system time went
/// back.
#[sqlx::test(migrations = false)]
async fn a_peek_waits_for_no_lock_and_a_floor_keeps_the_clock_from_going_back(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let directory = IdentityDirectory::with_clock(hub.clock.clone());
    let before = stored_clock(&pool).await;

    // A transaction moves the clock forward and holds the row.
    hub.clock.set(before + 4);
    let mut holder = begin(&pool).await;
    let held = directory
        .hub_clock(&mut holder)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(held.as_secs(), before + 4);

    // A peek in another transaction answers at once: the system time,
    // since the holder has not committed its value.
    let mut peeker = begin(&pool).await;
    let peek = tokio::time::timeout(WAIT_LIMIT, directory.peek_hub_clock(&mut peeker))
        .await
        .unwrap_or_else(|_| panic!("the peek waited for the clock row"))
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(peek.as_secs(), before + 4);
    holder.commit().await.unwrap_or_else(|err| panic!("{err}"));

    // The system time goes back. The peek stored nothing, and a reading
    // with the peek as its floor stores the peek.
    hub.clock.set(before + 6);
    let later = directory
        .peek_hub_clock(&mut peeker)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(later.as_secs(), before + 6);
    assert_eq!(stored_clock(&pool).await, before + 4);
    hub.clock.set(before + 1);
    let stored = directory
        .hub_clock_at_least(&mut peeker, later)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    peeker.commit().await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(stored.as_secs(), before + 6);
    assert_eq!(stored_clock(&pool).await, before + 6);

    // Without a floor, the stored value wins over the system time.
    let mut plain = begin(&pool).await;
    let reading = directory
        .hub_clock_at_least(&mut plain, UnixTime::from_secs(0))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    plain.commit().await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(reading.as_secs(), before + 6);
}
