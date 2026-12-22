//! The records of root key changes: what the old root key signed against a
//! change that commits first, what the directory module reads, and the
//! migration that adds them.

use axum::http::StatusCode;
use sqlx::PgPool;
use ws_core::{KeyDirectory, KeyRecords, Module, RecordedRevocation, RecordedRootKey};
use ws_protocol::UnixTime;

use super::common::*;
use crate::{Identity, IdentityDirectory};

/// An enrolment, a revocation and a deletion that the old root key signed
/// pass their verification, then wait for a change, which holds the
/// account. Each is refused, and a lookup that waited too reads the new root
/// key with the change that made it.
#[sqlx::test(migrations = false)]
async fn a_change_that_commits_first_refuses_what_the_old_root_key_signed(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let account = hub.create_account().await;
    let kept = device_key();
    hub.add_device(&account, &kept).await;
    let (id, path) = (account.id, format!("/identity/accounts/{}", account.hex()));
    let new_root = root_key();

    let mut change = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    let envelope = change_root_key(&mut change, id, 1, &new_root, &[], T0).await;

    let new_device = device_key();
    let enrolment = hub.signed_post(
        &format!("{path}/certificates"),
        &serde_json::json!({"certificate": b64(&certificate(&account.root, id, &new_device, T0))}),
        &new_device,
        id,
    );
    let revoked = revocation(&account.root, id, key_id(&kept), T0);
    let revoked = serde_json::json!({"revocation": b64(&revoked)}).to_string();
    let deleted = deletion(&account.root, id, &hub.audience, T0);
    let deleted = serde_json::json!({"deletion": b64(&deleted)}).to_string();
    let refused: Vec<_> = [
        enrolment,
        post_request(&format!("{path}/revocations"), &revoked),
        post_request(&format!("{path}/deletion"), &deleted),
    ]
    .into_iter()
    .map(|request| {
        let hub = hub.clone();
        tokio::spawn(async move { hub.send(request).await })
    })
    .collect();
    let lookup = tokio::spawn({
        let (pool, clock) = (pool.clone(), hub.clock.clone());
        async move {
            let mut tx = pool.begin().await?;
            let directory = IdentityDirectory::with_clock(clock);
            Ok::<_, sqlx::Error>(directory.lock_root_key(&mut tx, &id).await)
        }
    });
    hub.wait_for_lock_waiters(4).await;
    change.commit().await.unwrap_or_else(|err| panic!("{err}"));

    for reply in refused {
        reply
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    }
    let read = lookup.await.unwrap_or_else(|err| panic!("{err}"));
    let read = read.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        read.unwrap_or_else(|err| panic!("{err}")),
        Some(RecordedRootKey {
            root_key: new_root.verifying_key().as_bytes().to_vec(),
            recorded_at: UnixTime::from_secs(T0),
            changes: vec![envelope],
        })
    );
    // The device goes on, and the account has no third one.
    let keys = hub.read_keys(&account, &kept).await;
    let devices = &keys.assert_status(StatusCode::OK)["devices"];
    assert_eq!(devices.as_array().map(Vec::len), Some(2));
}

#[sqlx::test(migrations = false)]
async fn a_change_is_the_revocation_of_the_keys_it_ends_and_hides_those_it_leaves_out(
    pool: PgPool,
) {
    let hub = Hub::start(pool.clone()).await;
    let directory = IdentityDirectory::with_clock(hub.clock.clone());
    let account = hub.create_account().await;
    let (revoked, ended, left_out) = (device_key(), device_key(), device_key());
    hub.add_device(&account, &revoked).await;
    hub.add_device(&account, &ended).await;
    hub.add_device(&account, &left_out).await;
    let revocation = revocation(&account.root, account.id, key_id(&revoked), T0);
    hub.revoke(&account, &revocation)
        .await
        .assert_status(StatusCode::CREATED);

    let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    // Stored in the other order, so only their numbers say which is older.
    let (id, root) = (account.id, root_key());
    let second = change_root_key(&mut tx, id, 2, &root, &[], T0 + 7).await;
    let first = change_root_key(&mut tx, id, 1, &root, &[key_id(&ended)], T0 + 5).await;
    let read = directory.root_key(&mut tx, &id).await;
    let read = read.unwrap_or_else(|err| panic!("{err}"));
    let changes = read.map(|r| r.changes);
    assert_eq!(changes, Some(vec![first.clone(), second]));
    for (key, expected) in [
        (&account.device, None),
        (&revoked, Some((revocation, T0))),
        (&ended, Some((first, T0 + 5))),
    ] {
        let device = directory
            .lock_recorded_device(&mut tx, &key_id(key))
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            device.and_then(|d| d.revocation),
            expected.map(|(envelope, at)| RecordedRevocation {
                envelope,
                revoked_at: UnixTime::from_secs(at),
            })
        );
    }
    // The mark is what a lookup goes by. No route writes it yet.
    let hidden = key_id(&left_out);
    sqlx::query("UPDATE identity.device_keys SET left_out = (key_id = $2) WHERE key_id = ANY($1)")
        .bind([key_id(&ended), hidden].map(|key| key.as_bytes().to_vec()))
        .bind(&hidden.as_bytes()[..])
        .execute(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    for (key, shown) in [(key_id(&ended), true), (hidden, false)] {
        let recorded = directory.lock_recorded_device(&mut tx, &key).await;
        assert_eq!(recorded.map(|d| d.is_some()).ok(), Some(shown));
        let locked = directory.lock_device_key(&mut tx, &key).await;
        assert_eq!(locked.map(|d| d.is_some()).ok(), Some(shown));
        let listed = directory.device_keys(&mut tx, &[key]).await;
        assert_eq!(listed.map(|l| l.len()).ok(), Some(usize::from(shown)));
    }
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    hub.read_keys(&account, &ended)
        .await
        .assert_refused(StatusCode::UNAUTHORIZED, "wrong_signer");
    // Until step 6 of identity section 19 the list has no kind for a change.
    // It must not show the ended key as one that still acts.
    hub.read_keys(&account, &account.device)
        .await
        .assert_status(StatusCode::INTERNAL_SERVER_ERROR);
}

#[sqlx::test(migrations = false)]
async fn the_migration_keeps_accounts_and_their_revocations(pool: PgPool) {
    let migrations = Identity::new().migrations();
    let before = migrations.partition_point(|m| m.version() < 7);
    ws_core::migrate(&pool, "identity", &migrations[..before])
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::raw_sql(
        r"INSERT INTO identity.account_ids VALUES (decode(repeat('aa', 16), 'hex'), 1);
          BEGIN;
          INSERT INTO identity.accounts
          VALUES (decode(repeat('aa', 16), 'hex'), '\x41', 1, decode(repeat('01', 32), 'hex'));
          INSERT INTO identity.device_keys
          SELECT decode(repeat('0' || n, 32), 'hex'), decode(repeat('aa', 16), 'hex'), '\x42', '\x43', 1
          FROM generate_series(1, 3) n;
          COMMIT;
          INSERT INTO identity.revocations VALUES
          (decode(repeat('01', 32), 'hex'), 'device_revocation', '\x44', 2),
          (decode(repeat('02', 32), 'hex'), 'sign_out', '\x45', 3);",
    )
    .execute(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));

    ws_core::migrate(&pool, "identity", &migrations)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let kept: Vec<(String, Option<Vec<u8>>, i64)> = sqlx::query_as(
        "SELECT kind, envelope, recorded_at FROM identity.revocations ORDER BY key_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        kept,
        [
            ("device_revocation".to_owned(), Some(vec![0x44]), 2),
            ("sign_out".to_owned(), Some(vec![0x45]), 3),
        ]
    );
    // A row names a change or holds an envelope, never both and never none.
    let record = |kind: &'static str, envelope: Option<&'static [u8]>, change: Option<i32>| {
        sqlx::query(
            "INSERT INTO identity.revocations (key_id, kind, envelope, change_number, recorded_at)
             VALUES (decode(repeat('03', 32), 'hex'), $1, $2, $3, 4)",
        )
        .bind(kind)
        .bind(envelope)
        .bind(change)
        .execute(&pool)
    };
    assert!(record("sign_out", None, None).await.is_err());
    assert!(record("root_key_change", None, None).await.is_err());
    assert!(
        record("root_key_change", Some(b"D"), Some(1))
            .await
            .is_err()
    );
    assert!(record("root_key_change", None, Some(1)).await.is_ok());
}
