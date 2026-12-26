//! Expiry, deletion and record removal, sections 10.3, 10.4 and 17.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

use crate::common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::*;
use sqlx::{PgConnection, PgPool};
use ws_protocol::{ContentId, ObjectState, ProviderId, UnixTime};
use ws_storage::{
    Decision, PgStateStore, Provider, ProviderOptions, RenewedFuture, StateStore, UploadPolicy,
};

#[sqlx::test(migrations = false)]
async fn the_whole_life_of_a_story_object(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(1, 4000);
    let id = f.put(&bytes).await;

    // A story's lease keeps it until the story expires a day later.
    let expires = T0 + 86_400;
    let ack = f
        .provider
        .accept_lease(&f.lease(&[id], t(expires)))
        .await
        .unwrap();
    assert_eq!(states(&ack), vec![ObjectState::Present]);

    // Live until expires + 300 by the provider clock.
    f.clock.set(t(expires + 299));
    let report = f.provider.sweep().await.unwrap();
    assert_eq!(report.objects_deleted, 0);
    assert_eq!(f.read(id).await.unwrap(), bytes);

    f.clock.set(t(expires + 300));
    let report = f.provider.sweep().await.unwrap();
    assert_eq!(report.objects_deleted, 1);
    assert_eq!(report.generations_deleted, 1);
    assert_eq!(code(f.read(id).await), "not_found");
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
    assert_eq!(f.retain_until(id).await, None);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );
    // The grant record went too, in the earlier sweep: its grant expired
    // long before.
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.grant_records")
            .await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn the_upload_hold_alone_keeps_an_object_six_hours(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let id = f.put(&object(2, 100)).await;
    f.clock.set(t(T0 + 21_600 + 299));
    f.provider.sweep().await.unwrap();
    f.read(id).await.unwrap();
    f.clock.set(t(T0 + 21_600 + 300));
    assert_eq!(f.provider.sweep().await.unwrap().objects_deleted, 1);
    assert!(f.files().objects.is_empty());
}

#[sqlx::test(migrations = false)]
async fn a_lease_without_end_keeps_an_object_forever(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let id = f.put(&object(3, 100)).await;
    f.accept(&f.lease(&[id], UnixTime::NEVER)).await.unwrap();
    f.clock.set(UnixTime::NEVER);
    f.provider.sweep().await.unwrap();
    f.read(id).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn a_retain_until_without_an_object_is_removed_once_passed(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let id = ContentId::of(b"leased, never uploaded");
    f.accept(&f.lease(&[id], t(T0 + 1000))).await.unwrap();
    f.clock.set(t(T0 + 1299));
    assert_eq!(f.provider.sweep().await.unwrap().retain_untils_removed, 0);
    f.clock.set(t(T0 + 1300));
    assert_eq!(f.provider.sweep().await.unwrap().retain_untils_removed, 1);
    assert_eq!(f.retain_until(id).await, None);
}

#[sqlx::test(migrations = false)]
async fn bytes_uploaded_again_after_deletion_are_kept(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(4, 100);
    let id = f.put(&bytes).await;
    let first_file = f.files().objects;
    f.clock.set(t(T0 + 21_600 + 300));
    f.provider.sweep().await.unwrap();
    assert_eq!(code(f.read(id).await), "not_found");
    // The same bytes arrive again: a new generation under a new id.
    f.put(&bytes).await;
    let second_file = f.files().objects;
    assert_ne!(first_file, second_file);
    assert_eq!(f.read(id).await.unwrap(), bytes);
    f.provider.sweep().await.unwrap();
    assert_eq!(f.files().objects, second_file);
}

#[sqlx::test(migrations = false)]
async fn records_are_kept_until_the_completion_deadline(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(5, 100);
    let grant = f.grant(&bytes);
    f.upload(&grant, &bytes).await.unwrap();
    f.clock.set(t(T0 + GRANT_LIFETIME + 299));
    assert_eq!(f.provider.sweep().await.unwrap().records_removed, 0);
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("completed"));
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    assert_eq!(f.provider.sweep().await.unwrap().records_removed, 1);
    assert_eq!(f.record_state(&grant).await, None);
    // A grant whose record was removed is refused as expired: the clock
    // that allowed the removal never goes back.
    f.clock.set(t(T0));
    assert_eq!(code(f.provider.start_upload(&grant, None).await), "expired");
}

#[sqlx::test(migrations = false)]
async fn an_abandoned_reservation_goes_with_its_grant(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(6, 100);
    let grant = f.grant(&bytes);
    let mut upload = f.provider.start_upload(&grant, None).await.unwrap();
    upload.write(&bytes[..10]).await.unwrap();
    // The transport loses the upload without dropping it, as a hung
    // connection would.
    std::mem::forget(upload);
    assert_eq!(f.files().staging.len(), 1);
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    assert_eq!(f.provider.sweep().await.unwrap().records_removed, 1);
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
}

#[sqlx::test(migrations = false)]
async fn delisting_deletes_whatever_the_leases_say(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(7, 100);
    let id = f.put(&bytes).await;
    f.accept(&f.lease(&[id], UnixTime::NEVER)).await.unwrap();
    f.provider.delist(id).await.unwrap();
    assert_eq!(code(f.read(id).await), "not_found");
    assert!(f.files().objects.is_empty());
    assert_eq!(
        refusal(f.provider.start_upload(&f.grant(&bytes), None).await),
        ws_storage::Refusal::Delisted
    );
}

#[sqlx::test(migrations = false)]
async fn an_upload_after_the_end_attaches_its_own_bytes(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(9, 100);
    let id = f.put(&bytes).await;
    let old = f.files().objects;
    // The object ended. No sweep ran.
    f.clock.set(t(T0 + 21_600 + 300));

    let receipt = f.upload(&f.grant(&bytes), &bytes).await.unwrap();
    // The ended generation is not brought back: the new one is attached.
    assert!(receipt.attached);
    assert_eq!(f.read(id).await.unwrap(), bytes);
    assert_eq!(f.retain_until(id).await, Some(T0 + 21_600 + 300 + 21_600));
    f.provider.sweep().await.unwrap();
    let now = f.files().objects;
    assert_eq!(now.len(), 1);
    assert_ne!(now, old);
}

#[sqlx::test(migrations = false)]
async fn generations_that_cannot_be_deleted_do_not_hold_up_the_others(pool: PgPool) {
    use ws_storage::{GenerationId, ProviderError};
    let f = Fixture::new(pool).await;
    // More generations that always fail than one batch of the cleanup
    // holds, all sorted before one that can be deleted. Each failing one
    // is a directory with a file in it, which an unlink never removes.
    let objects = f.dir.path().join("objects");
    let list = |generation: GenerationId| {
        sqlx::query("INSERT INTO storage.generations_to_delete (generation) VALUES ($1)")
            .bind(generation.as_bytes().to_vec())
            .execute(&f.pool)
    };
    for i in 0..300u32 {
        let mut bytes = [0u8; 16];
        bytes[12..].copy_from_slice(&i.to_be_bytes());
        let stuck = GenerationId::from_bytes(bytes);
        let path = objects.join(stuck.to_text());
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("inner"), b"x").unwrap();
        list(stuck).await.unwrap();
    }
    let last = GenerationId::from_bytes([0xff; 16]);
    std::fs::write(objects.join(last.to_text()), b"deletable").unwrap();
    list(last).await.unwrap();

    // Every pass tries every entry and reports the failures at the end.
    for _ in 0..2 {
        let result = f.provider.sweep().await;
        assert!(
            matches!(result, Err(ProviderError::Storage(_))),
            "{result:?}"
        );
    }
    assert!(!objects.join(last.to_text()).exists());
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        300
    );
}

/// Stands in for a hub that renews the objects [`waits`] names, and counts
/// the objects it is asked for.
fn about_half<'c>(
    _: &'c mut PgConnection,
    _: ProviderId,
    _: UnixTime,
    ids: &'c [ContentId],
) -> RenewedFuture<'c> {
    ASKED.fetch_add(ids.len(), Ordering::Relaxed);
    Box::pin(async move { Ok(ids.iter().copied().filter(waits).collect()) })
}

static ASKED: AtomicUsize = AtomicUsize::new(0);

fn waits(id: &ContentId) -> bool {
    id.to_bytes()[32].is_multiple_of(2)
}

/// Several batches of objects ended at the same second, and about half of
/// them wait. One sweep deletes the others and looks at each object once,
/// and once more at each it deletes.
#[sqlx::test(migrations = false)]
async fn a_sweep_passes_objects_that_wait_for_a_renewal_once(pool: PgPool) {
    let setup: Setup = Arc::new(|p: Parts| {
        let store = p.store.renewed_by(p.id, about_half);
        Provider::new(p.id, p.backend, store, p.keys, p.clock).expect("the backend is free")
    });
    let f = Fixture::with_setup(pool, setup).await;
    let ids: Vec<ContentId> = (0..1000_u32)
        .map(|i| ContentId::of(&i.to_be_bytes()))
        .collect();
    sqlx::query("INSERT INTO storage.objects (content_id, retain_until) SELECT UNNEST($1), $2")
        .bind(
            ids.iter()
                .map(|id| id.to_bytes().to_vec())
                .collect::<Vec<_>>(),
        )
        .bind(i64::try_from(T0).unwrap() + i64::MIN)
        .execute(&f.pool)
        .await
        .unwrap();
    f.clock.set(t(T0 + 1000));
    let ended = ids.iter().filter(|id| !waits(id)).count();
    let report = f.provider.sweep().await.unwrap();
    assert_eq!(report.retain_untils_removed, ended);
    assert_eq!(ASKED.load(Ordering::Relaxed), ids.len() + ended);
    let waiting = ids.iter().find(|id| waits(id)).unwrap();
    let store = PgStateStore::new(f.pool.clone()).renewed_by(f.provider_id, about_half);
    let decision = store.decide_deletion(*waiting, &f.clock).await.unwrap();
    assert_eq!(decision, Decision::Live);
}

/// Stands in for a hub that renews every object but one.
fn all_but_the_deleted<'c>(
    _: &'c mut PgConnection,
    _: ProviderId,
    _: UnixTime,
    ids: &'c [ContentId],
) -> RenewedFuture<'c> {
    let deleted = ContentId::of(DELETED);
    Box::pin(async move { Ok(ids.iter().copied().filter(|id| *id != deleted).collect()) })
}

const DELETED: &[u8] = b"deleted";

/// Another account uploads the bytes of an object that waits, and a late
/// lease of its own fills its byte limit before the upload ends. An object
/// that ended and that nobody renews makes way for an upload.
#[sqlx::test(migrations = false)]
async fn an_upload_of_the_same_bytes_does_not_end_an_object_that_waits(pool: PgPool) {
    const OTHER: [u8; 16] = [9; 16];
    let setup: Setup = Arc::new(|p: Parts| {
        let options = ProviderOptions {
            uploads: UploadPolicy::new().max_stored_bytes(150),
            ..ProviderOptions::default()
        };
        let store = p.store.renewed_by(p.id, all_but_the_deleted);
        Provider::with_options(p.id, p.backend, store, p.keys, p.clock, options)
            .expect("the backend is free")
    });
    let f = Fixture::with_setup(pool, setup).await;
    let (shared, own) = (object(1, 100), object(2, 100));
    let id = f.put(&shared).await;
    f.put(DELETED).await;
    let grant = |bytes: &[u8]| f.grant_with(GrantSpec::new(&f, bytes).account(OTHER));
    let own_id = f.upload(&grant(&own), &own).await.unwrap().content_id;
    f.clock.set(t(T0 + 86_400));

    let started = f.provider.start_upload(&grant(&shared), None).await;
    let mut upload = started.unwrap();
    upload.write(&shared).await.unwrap();
    let until = t(T0 + 2 * 86_400);
    let late = f.lease_for(OTHER, f.now(), &[own_id], until, f.provider_id, &f.hub);
    assert_eq!(f.accept(&late).await.unwrap(), [ObjectState::Present]);
    upload.finish().await.unwrap();
    let late = f.accept(&f.lease(&[id], until)).await;
    assert_eq!(late.unwrap(), [ObjectState::Present]);
    let again = f.upload(&f.grant(DELETED), DELETED).await.unwrap();
    assert!(again.attached);
}
