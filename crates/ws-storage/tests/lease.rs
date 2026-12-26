//! Leases and acknowledgements, sections 10.4 and 10.5.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

use crate::common;

use common::*;
use sqlx::PgPool;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::{ContentId, ObjectState, ProviderId, SignedLease, UnixTime};

const PRESENT: ObjectState = ObjectState::Present;
const ABSENT: ObjectState = ObjectState::Absent;

#[sqlx::test(migrations = false)]
async fn a_lease_raises_retain_until_and_reports_each_object(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let held = f.put(&object(1, 100)).await;
    let missing = ContentId::of(b"never uploaded");
    let lease = f.lease(&[missing, held], t(T0 + 100_000));
    let ack = f.provider.accept_lease(&lease).await.unwrap();

    // The acknowledgement answers this lease, in the lease's order, and
    // parses back as the hub would read it.
    let verified = SignedLease::from_bytes(&lease)
        .unwrap()
        .verify(f.hub.verifying_key(), &f.provider_id, f.now())
        .unwrap();
    let parsed = ws_protocol::LeaseAcknowledgement::from_bytes(&ack.to_bytes().unwrap()).unwrap();
    assert_eq!(parsed.absent(&verified).unwrap(), vec![missing]);
    assert_eq!(states(&ack), vec![ABSENT, PRESENT]);

    assert_eq!(f.retain_until(held).await, Some(T0 + 100_000));
    // A retain until is created for a content id the provider does not
    // hold, so a later upload is covered too.
    assert_eq!(f.retain_until(missing).await, Some(T0 + 100_000));
}

#[sqlx::test(migrations = false)]
async fn a_lease_never_moves_retain_until_earlier(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let id = f.put(&object(2, 100)).await;
    // The upload hold, T0 + 21600, is later than this lease.
    f.accept(&f.lease(&[id], t(T0 + 1000))).await.unwrap();
    assert_eq!(f.retain_until(id).await, Some(T0 + 21_600));
    f.accept(&f.lease(&[id], UnixTime::NEVER)).await.unwrap();
    assert_eq!(f.retain_until(id).await, Some(u64::MAX));
    f.accept(&f.lease(&[id], t(T0 + 50_000))).await.unwrap();
    assert_eq!(f.retain_until(id).await, Some(u64::MAX));
}

#[sqlx::test(migrations = false)]
async fn a_lease_before_the_upload_covers_it(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(3, 100);
    let id = ContentId::of(&bytes);
    assert_eq!(
        f.accept(&f.lease(&[id], t(T0 + 90_000))).await.unwrap(),
        vec![ABSENT]
    );
    f.put(&bytes).await;
    assert_eq!(f.retain_until(id).await, Some(T0 + 90_000));
    assert_eq!(
        f.accept(&f.lease(&[id], t(T0 + 90_000))).await.unwrap(),
        vec![PRESENT]
    );
}

#[sqlx::test(migrations = false)]
async fn a_replayed_lease_changes_nothing(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let id = f.put(&object(4, 100)).await;
    let lease = f.lease(&[id], t(T0 + 40_000));
    f.accept(&lease).await.unwrap();
    f.accept(&lease).await.unwrap();
    assert_eq!(f.retain_until(id).await, Some(T0 + 40_000));
}

#[sqlx::test(migrations = false)]
async fn lease_refusals_carry_their_codes(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let id = f.put(&object(5, 100)).await;
    let hub = &f.hub;

    // Envelope.
    assert_eq!(code(f.provider.accept_lease(b"").await), "malformed");
    let other = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let foreign = f.lease_with(f.now(), &[id], t(T0 + 9999), f.provider_id, &other);
    assert_eq!(
        code(f.provider.accept_lease(&foreign).await),
        "wrong_signer"
    );
    let grant = f.grant(b"bytes");
    assert_eq!(
        code(f.provider.accept_lease(&grant).await),
        "wrong_structure_type"
    );
    let mut tampered = f.lease(&[id], t(T0 + 9999));
    let last = tampered.len() - 1;
    tampered[last] ^= 1;
    assert_eq!(
        code(f.provider.accept_lease(&tampered).await),
        "bad_signature"
    );

    // Check 1: another provider.
    let elsewhere = f.lease_with(
        f.now(),
        &[id],
        t(T0 + 9999),
        ProviderId::from_bytes([8; 32]),
        hub,
    );
    assert_eq!(
        code(f.provider.accept_lease(&elsewhere).await),
        "wrong_provider"
    );
    // Check 2: issued more than the skew in the future.
    let future = f.lease_with(t(T0 + 301), &[id], t(T0 + 9999), f.provider_id, hub);
    assert_eq!(
        code(f.provider.accept_lease(&future).await),
        "not_yet_valid"
    );
    let edge = f.lease_with(t(T0 + 300), &[id], t(T0 + 9999), f.provider_id, hub);
    f.accept(&edge).await.unwrap();
    // Check 3: the delivery window, issued at plus 3900 seconds.
    let late = f.lease_with(t(T0 - 3900), &[id], t(T0 + 9999), f.provider_id, hub);
    assert_eq!(code(f.provider.accept_lease(&late).await), "expired");
    let edge = f.lease_with(t(T0 - 3899), &[id], t(T0 + 9999), f.provider_id, hub);
    f.accept(&edge).await.unwrap();
    // Check 4: the retain until plus the skew has passed.
    let ended = f.lease_with(t(T0 - 1000), &[id], t(T0 - 300), f.provider_id, hub);
    assert_eq!(code(f.provider.accept_lease(&ended).await), "expired");
    let edge = f.lease_with(t(T0 - 1000), &[id], t(T0 - 299), f.provider_id, hub);
    f.accept(&edge).await.unwrap();

    // None of the refused leases moved the retain until.
    assert_eq!(f.retain_until(id).await, Some(T0 + 21_600));
}

#[sqlx::test(migrations = false)]
async fn a_lease_of_many_objects_locks_them_in_order(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let mut ids: Vec<ContentId> = Vec::new();
    for seed in 0..20 {
        ids.push(f.put(&object(100 + seed, 50)).await);
    }
    ids.push(ContentId::of(b"absent one"));
    // Two leases listing the same ids in opposite orders run at once.
    // Locking in ascending order means neither can deadlock the other.
    let forward = f.lease(&ids, t(T0 + 70_000));
    let mut reversed_ids = ids.clone();
    reversed_ids.reverse();
    let backward = f.lease(&reversed_ids, t(T0 + 80_000));
    let a = f.provider.clone();
    let b = f.provider.clone();
    let (x, y) = tokio::join!(a.accept_lease(&forward), b.accept_lease(&backward));
    let (x, y) = (x.unwrap(), y.unwrap());
    assert_eq!(states(&x).last(), Some(&ABSENT));
    assert_eq!(states(&y).first(), Some(&ABSENT));
    assert_eq!(states(&x)[..20], vec![PRESENT; 20][..]);
    for id in &ids {
        assert_eq!(f.retain_until(*id).await, Some(T0 + 80_000));
    }
}

#[sqlx::test(migrations = false)]
async fn a_delisted_object_is_reported_absent(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let id = f.put(&object(7, 100)).await;
    f.provider.delist(id).await.unwrap();
    assert_eq!(
        f.accept(&f.lease(&[id], UnixTime::NEVER)).await.unwrap(),
        vec![ABSENT]
    );
}

#[sqlx::test(migrations = false)]
async fn a_lease_never_brings_back_an_object_that_ended(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(7, 100);
    let id = f.put(&bytes).await;
    // The upload hold ended. No sweep ran, so the generation is still
    // attached and its bytes are on disk.
    f.clock.set(t(T0 + 21_600 + 300));
    assert_eq!(f.files().objects.len(), 1);

    let states = f.accept(&f.lease(&[id], t(T0 + 100_000))).await.unwrap();
    assert_eq!(states, vec![ObjectState::Absent]);
    assert_eq!(code(f.read(id).await), "not_found");
    // The lease created a new retain until, for a later upload.
    assert_eq!(f.retain_until(id).await, Some(T0 + 100_000));
    // The ended generation is detached and listed. The sweep deletes it.
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        1
    );
    f.provider.sweep().await.unwrap();
    assert!(f.files().objects.is_empty());

    // The app uploads again and the lease covers the new upload.
    f.put(&bytes).await;
    assert_eq!(f.read(id).await.unwrap(), bytes);
    assert_eq!(f.retain_until(id).await, Some(T0 + 100_000));
}

#[sqlx::test(migrations = false)]
async fn a_renewal_keeps_an_object_that_is_live_only_by_the_skew(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(8, 100);
    let id = f.put(&bytes).await;
    let generation = f.files().objects;
    let old_end = T0 + 21_600;

    // The retain until has passed, but the object is live for one more
    // second by the skew. A renewal keeps it, with the same bytes.
    f.clock.set(t(old_end + 299));
    let renewed = old_end + 86_400;
    let states = f.accept(&f.lease(&[id], t(renewed))).await.unwrap();
    assert_eq!(states, vec![PRESENT]);
    assert_eq!(f.files().objects, generation);
    assert_eq!(f.retain_until(id).await, Some(renewed));
    f.provider.sweep().await.unwrap();
    assert_eq!(f.read(id).await.unwrap(), bytes);
    assert_eq!(f.files().objects, generation);

    // The paired case: at the old retain until plus 300 seconds, the same
    // renewal finds the object ended.
    let ended = object(9, 100);
    let ended_id = f.put(&ended).await;
    let ended_end = old_end + 299 + 21_600;
    f.clock.set(t(ended_end + 300));
    let states = f
        .accept(&f.lease(&[ended_id], t(ended_end + 86_400)))
        .await
        .unwrap();
    assert_eq!(states, vec![ABSENT]);
    assert_eq!(code(f.read(ended_id).await), "not_found");
}
