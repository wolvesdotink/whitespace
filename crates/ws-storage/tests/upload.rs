//! Uploads, sections 5.3, 6.2, 10.2 and 10.3.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

use crate::common;

use common::*;
use sqlx::PgPool;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::{ContentId, Error, MediaType, ProviderId};
use ws_storage::{ProviderError, Refusal};

#[sqlx::test(migrations = false)]
async fn upload_then_read_back(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(1, 5000);
    let receipt = f.upload(&f.grant(&bytes), &bytes).await.unwrap();
    assert_eq!(receipt.content_id, ContentId::of(&bytes));
    assert_eq!(receipt.size, 5000);
    assert!(receipt.attached);
    assert_eq!(f.read(receipt.content_id).await.unwrap(), bytes);

    let download = f.provider.open(receipt.content_id, None).await.unwrap();
    assert_eq!(download.media_type(), MediaType::Jpeg);
    assert_eq!(download.object_size(), 5000);

    // One durable file, nothing staged, a completed record, and the upload
    // hold: retain until is the provider clock plus 21600 seconds.
    let files = f.files();
    assert_eq!(files.objects.len(), 1);
    assert!(files.staging.is_empty());
    assert_eq!(f.retain_until(receipt.content_id).await, Some(T0 + 21_600));
}

#[sqlx::test(migrations = false)]
async fn a_completed_grant_id_lets_no_further_upload_pass(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(2, 100);
    let grant = f.grant(&bytes);
    f.upload(&grant, &bytes).await.unwrap();
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("completed"));
    let again = f.provider.start_upload(&grant, None).await;
    assert_eq!(refusal(again), Refusal::GrantInUse);
    assert_eq!(Refusal::GrantInUse.code(), "grant_in_use");
}

#[sqlx::test(migrations = false)]
async fn a_reserved_grant_id_lets_no_second_upload_pass(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(3, 100);
    let grant = f.grant(&bytes);
    let first = f.provider.start_upload(&grant, None).await.unwrap();
    assert_eq!(
        refusal(f.provider.start_upload(&grant, None).await),
        Refusal::GrantInUse
    );
    first.abort().await;
    // After the abort the grant can be used again while it is valid.
    f.upload(&grant, &bytes).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn grant_envelope_refusals_carry_their_codes(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(4, 64);

    // Section 6.2 parsing and verification.
    assert_eq!(
        code(f.provider.start_upload(b"not an envelope", None).await),
        "malformed"
    );
    let mut tampered = f.grant(&bytes);
    let last = tampered.len() - 1;
    tampered[last] ^= 1;
    assert_eq!(
        code(f.provider.start_upload(&tampered, None).await),
        "bad_signature"
    );
    let other_key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let spec = GrantSpec::new(&f, &bytes);
    let foreign = ws_protocol::UploadGrant::new(spec.fields)
        .unwrap()
        .sign(&other_key)
        .unwrap();
    assert_eq!(
        code(f.provider.start_upload(foreign.as_bytes(), None).await),
        "wrong_signer"
    );
    let lease = f.lease(&[ContentId::of(&bytes)], t(T0 + 1000));
    assert_eq!(
        code(f.provider.start_upload(&lease, None).await),
        "wrong_structure_type"
    );

    // Section 10.2 checks after parsing.
    let mut spec = GrantSpec::new(&f, &bytes);
    spec.fields.provider = ProviderId::from_bytes([9; 32]);
    assert_eq!(
        code(f.provider.start_upload(&f.grant_with(spec), None).await),
        "wrong_provider"
    );
    let mut spec = GrantSpec::new(&f, &bytes);
    spec.fields.issued_at = t(T0 + 301);
    spec.fields.expires_at = t(T0 + 1000);
    assert_eq!(
        code(f.provider.start_upload(&f.grant_with(spec), None).await),
        "not_yet_valid"
    );
    let mut spec = GrantSpec::new(&f, &bytes);
    spec.fields.issued_at = t(T0 - 2000);
    spec.fields.expires_at = t(T0 - 300);
    assert_eq!(
        code(f.provider.start_upload(&f.grant_with(spec), None).await),
        "expired"
    );
    // The edges: valid while issued_at - 300 <= now < expires_at + 300.
    let mut spec = GrantSpec::new(&f, &bytes);
    spec.fields.issued_at = t(T0 + 300);
    spec.fields.expires_at = t(T0 + 1000);
    f.upload(&f.grant_with(spec), &bytes).await.unwrap();
    let mut spec = GrantSpec::new(&f, &bytes);
    spec.fields.issued_at = t(T0 - 2000);
    spec.fields.expires_at = t(T0 - 299);
    f.upload(&f.grant_with(spec), &bytes).await.unwrap();

    // Nothing above left a record, apart from the two that succeeded.
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.grant_records")
            .await,
        2
    );
}

#[sqlx::test(migrations = false)]
async fn an_expired_grant_is_refused_and_reserves_nothing(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(5, 64);
    let grant = f.grant(&bytes);
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    assert_eq!(code(f.provider.start_upload(&grant, None).await), "expired");
    assert_eq!(f.record_state(&grant).await, None);
}

#[sqlx::test(migrations = false)]
async fn a_declared_length_other_than_the_size_is_refused(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(6, 64);
    let grant = f.grant(&bytes);
    assert_eq!(
        code(f.provider.start_upload(&grant, Some(65)).await),
        "size_mismatch"
    );
    assert_eq!(f.record_state(&grant).await, None);
    f.upload(&grant, &bytes).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn oversized_upload_stops_at_the_first_extra_byte(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(7, 3000);
    let grant = f.grant(&bytes);
    let mut upload = f.provider.start_upload(&grant, None).await.unwrap();
    upload.write(&bytes).await.unwrap();
    assert_eq!(code(upload.write(b"x").await), "size_mismatch");
    // Discarded at once: no bytes in either directory, no record, and the
    // upload accepts nothing more.
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
    assert_eq!(f.record_state(&grant).await, None);
    assert!(upload.write(b"").await.is_err());
    assert!(upload.finish().await.is_err());
    // The grant stays usable.
    f.upload(&grant, &bytes).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn an_oversized_piece_is_refused_before_it_is_written(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(8, 10);
    let grant = f.grant(&bytes);
    let mut upload = f.provider.start_upload(&grant, None).await.unwrap();
    assert_eq!(code(upload.write(&object(8, 11)).await), "size_mismatch");
    assert!(f.files().staging.is_empty());
}

#[sqlx::test(migrations = false)]
async fn short_upload_is_refused_and_discarded(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(9, 3000);
    let grant = f.grant(&bytes);
    let mut upload = f.provider.start_upload(&grant, None).await.unwrap();
    upload.write(&bytes[..2999]).await.unwrap();
    assert_eq!(code(upload.finish().await), "size_mismatch");
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
    assert_eq!(f.record_state(&grant).await, None);
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");
}

#[sqlx::test(migrations = false)]
async fn wrong_bytes_of_the_right_size_are_refused(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(10, 3000);
    let grant = f.grant(&bytes);
    let mut wrong = bytes.clone();
    wrong[1234] ^= 0x40;
    assert_eq!(code(f.upload(&grant, &wrong).await), "hash_mismatch");
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");
    assert_eq!(code(f.read(ContentId::of(&wrong)).await), "not_found");
    f.upload(&grant, &bytes).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn a_dropped_upload_releases_its_reservation(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(11, 100);
    let grant = f.grant(&bytes);
    {
        let mut upload = f.provider.start_upload(&grant, None).await.unwrap();
        upload.write(&bytes[..50]).await.unwrap();
    }
    // The release runs in the background; wait for its effect.
    let deadline = std::time::Instant::now() + WAIT_LIMIT;
    while f.record_state(&grant).await.is_some() {
        assert!(std::time::Instant::now() < deadline);
        tokio::task::yield_now().await;
    }
    f.upload(&grant, &bytes).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn a_delisted_content_id_is_refused_before_any_byte(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(12, 100);
    f.provider.delist(ContentId::of(&bytes)).await.unwrap();
    let grant = f.grant(&bytes);
    assert_eq!(
        refusal(f.provider.start_upload(&grant, None).await),
        Refusal::Delisted
    );
    assert_eq!(f.record_state(&grant).await, None);
}

#[sqlx::test(migrations = false)]
async fn a_second_grant_never_changes_the_stored_media_type(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(13, 100);
    f.put(&bytes).await;
    let mut spec = GrantSpec::new(&f, &bytes);
    spec.fields.media_type = MediaType::Png;
    let receipt = f.upload(&f.grant_with(spec), &bytes).await.unwrap();
    assert!(!receipt.attached);
    let download = f.provider.open(receipt.content_id, None).await.unwrap();
    assert_eq!(download.media_type(), MediaType::Jpeg);
    // The second upload's bytes were discarded; one file remains.
    assert_eq!(f.files().objects.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn step_one_refuses_after_the_deadline(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(14, 100);
    let grant = f.grant(&bytes);
    let mut upload = f.provider.start_upload(&grant, None).await.unwrap();
    upload.write(&bytes).await.unwrap();
    // The bytes arrived slowly: the deadline passed before the end.
    f.clock.set(t(T0 + GRANT_LIFETIME + 300));
    assert_eq!(code(upload.finish().await), "expired");
    // Step 1 changes no record. The upload then failed, and its release
    // deletes the reservation and the staged bytes in one step, as after
    // any failed upload.
    assert_eq!(f.record_state(&grant).await, None);
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );
    assert_eq!(code(f.read(ContentId::of(&bytes)).await), "not_found");
    // The grant is expired, so it cannot reserve again.
    assert_eq!(code(f.provider.start_upload(&grant, None).await), "expired");
}

#[sqlx::test(migrations = false)]
async fn the_last_second_before_the_deadline_completes(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(15, 100);
    let grant = f.grant(&bytes);
    let mut upload = f.provider.start_upload(&grant, None).await.unwrap();
    upload.write(&bytes).await.unwrap();
    f.clock.set(t(T0 + GRANT_LIFETIME + 299));
    upload.finish().await.unwrap();
    assert_eq!(
        f.retain_until(ContentId::of(&bytes)).await,
        Some(T0 + GRANT_LIFETIME + 299 + 21_600)
    );
}

#[sqlx::test(migrations = false)]
async fn nothing_is_accepted_before_recovery(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let bytes = object(16, 100);
    let fresh = f.restart().await;
    assert!(matches!(
        fresh.start_upload(&f.grant(&bytes), None).await,
        Err(ProviderError::NotRecovered)
    ));
    assert!(matches!(
        fresh.open(ContentId::of(&bytes), None).await,
        Err(ProviderError::NotRecovered)
    ));
    assert!(matches!(
        fresh
            .accept_lease(&f.lease(&[ContentId::of(&bytes)], t(T0 + 10)))
            .await,
        Err(ProviderError::NotRecovered)
    ));
}

#[test]
fn refusal_codes_are_the_spec_codes() {
    assert_eq!(Refusal::Protocol(Error::Expired).code(), "expired");
    assert_eq!(
        Refusal::Protocol(Error::HashMismatch).code(),
        "hash_mismatch"
    );
    assert_eq!(Refusal::Delisted.code(), "delisted");
}

#[test]
fn provider_refusal_codes_are_listed_in_section_18() {
    let spec = include_str!("../../../docs/protocol/storage.md");
    let section = &spec[spec.find("## 18. Error codes").unwrap()..spec.find("## 19.").unwrap()];
    for refusal in [
        Refusal::GrantInUse,
        Refusal::ReservationLost,
        Refusal::Delisted,
        Refusal::NotFound,
        Refusal::RangeNotSatisfiable,
    ] {
        let row = format!("| `{}`", refusal.code());
        assert!(section.contains(&row), "{row} is not in section 18");
    }
}

#[sqlx::test(migrations = false)]
async fn a_release_whose_unlink_fails_leaves_the_generation_listed(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(14, 100);
    let grant = f.grant(&bytes);
    let mut upload = f.provider.start_upload(&grant, None).await.unwrap();
    upload.write(&bytes[..10]).await.unwrap();
    // While a directory stands at the staged name, unlinking it fails.
    let staged = f.dir.path().join("staging").join(&f.files().staging[0]);
    std::fs::remove_file(&staged).unwrap();
    std::fs::create_dir(&staged).unwrap();
    std::fs::write(staged.join("inner"), b"x").unwrap();

    upload.abort().await;
    // The grant is free again, and the generation is listed for deletion.
    assert_eq!(f.record_state(&grant).await, None);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        1
    );

    // The failure passes. The next sweep deletes the file.
    std::fs::remove_dir_all(&staged).unwrap();
    std::fs::write(&staged, b"staged bytes").unwrap();
    f.provider.sweep().await.unwrap();
    assert_eq!(
        f.files(),
        Files {
            objects: vec![],
            staging: vec![]
        }
    );
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.generations_to_delete")
            .await,
        0
    );
    f.upload(&grant, &bytes).await.unwrap();
}
