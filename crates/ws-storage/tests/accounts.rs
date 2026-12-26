//! The abuse limits of section 10 of the HTTP binding that the provider
//! decides: which accounts it stores for, how many uploads of one account
//! run at once, and how many bytes one account stores.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

use crate::common;

use common::*;
use sqlx::PgPool;
use ws_protocol::{AccountId, ContentId};
use ws_storage::{
    FsBackend, HubKeys, PgStateStore, Provider, ProviderError, ProviderOptions, UploadPolicy,
};

const SERVED: [u8; 16] = [1; 16];
const OTHER: [u8; 16] = [5; 16];

/// Restarts the fixture with a provider that has `policy`.
async fn with_policy(f: &mut Fixture, policy: UploadPolicy) -> TestProvider {
    f.close_provider().await;
    let p = Provider::with_options(
        f.provider_id,
        f.backend.clone(),
        PgStateStore::new(f.pool.clone()),
        HubKeys::new(f.hub.verifying_key().clone()),
        f.clock.clone(),
        ProviderOptions {
            uploads: policy,
            ..ProviderOptions::default()
        },
    )
    .unwrap();
    p.recover().await.unwrap();
    p
}

#[sqlx::test(migrations = false)]
async fn an_account_the_provider_does_not_serve_gets_no_upload_and_no_lease(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let p = with_policy(&mut f, serve_only(Some(SERVED))).await;
    let bytes = object(1, 300);
    let grant = f.grant_with(GrantSpec::new(&f, &bytes).account(OTHER));
    assert_eq!(code(upload(&p, &grant, &bytes).await), "account_not_served");
    assert_eq!(f.record_state(&grant).await, None);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.grant_records")
            .await,
        0
    );

    let id = ContentId::of(&bytes);
    let lease = |account| {
        f.lease_for(
            account,
            f.now(),
            &[id],
            t(T0 + 90_000),
            f.provider_id,
            &f.hub,
        )
    };
    let refused = p.accept_lease(&lease(OTHER)).await;
    assert_eq!(code(refused), "account_not_served");
    assert_eq!(f.retain_until(id).await, None);

    // A served account uploads and renews as usual.
    let grant = f.grant_with(GrantSpec::new(&f, &bytes).account(SERVED));
    upload(&p, &grant, &bytes).await.unwrap();
    p.accept_lease(&lease(SERVED)).await.unwrap();
    assert_eq!(f.retain_until(id).await, Some(T0 + 90_000));

    // A list that cannot be read is a failure to try again, no refusal.
    let (served, grant) = (
        lease(SERVED),
        f.grant_with(GrantSpec::new(&f, &bytes).account(SERVED)),
    );
    p.close().await;
    let p = with_policy(&mut f, serve_only(None)).await;
    let renewed = p.accept_lease(&served).await;
    assert!(matches!(renewed, Err(ProviderError::Storage(_))));
    let uploaded = upload(&p, &grant, &bytes).await;
    assert!(matches!(uploaded, Err(ProviderError::Storage(_))));
}

#[sqlx::test(migrations = false)]
async fn the_account_check_comes_after_the_grant_checks_and_before_the_delist_list(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let bytes = object(1, 300);
    f.provider
        .apply_delist_page(0, &f.page(0, &[ws_protocol::ContentId::of(&bytes)], false))
        .await
        .unwrap();
    let p = with_policy(&mut f, serve_only(Some(SERVED))).await;
    let grant = f.grant_with(GrantSpec::new(&f, &bytes).account(OTHER));
    // A wrong declared length is found first.
    assert_eq!(code(p.start_upload(&grant, Some(1)).await), "size_mismatch");
    // A delisted content id of an account not served: the account first.
    assert_eq!(
        code(p.start_upload(&grant, Some(300)).await),
        "account_not_served"
    );
    let grant = f.grant_with(GrantSpec::new(&f, &bytes).account(SERVED));
    assert_eq!(code(p.start_upload(&grant, Some(300)).await), "delisted");
    // A grant that fails verification is never asked about its account.
    let mut other = GrantSpec::new(&f, &bytes).account(OTHER);
    other.fields.provider = ws_protocol::ProviderId::from_bytes([3; 32]);
    let grant = f.grant_with(other);
    assert_eq!(code(p.start_upload(&grant, None).await), "wrong_provider");
}

#[sqlx::test(migrations = false)]
async fn concurrent_uploads_of_one_account_are_limited(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let p = with_policy(&mut f, UploadPolicy::new().max_concurrent_uploads(2)).await;
    let mut held = Vec::new();
    for seed in 0..2 {
        let bytes = object(seed, 100);
        held.push(p.start_upload(&f.grant(&bytes), None).await.unwrap());
    }
    let bytes = object(9, 100);
    let grant = f.grant(&bytes);
    assert_eq!(code(p.start_upload(&grant, None).await), "rate_limited");
    // The refusal reserved nothing: the same grant works once a slot is
    // free.
    assert_eq!(f.record_state(&grant).await, None);
    let usage = p
        .account_usage(AccountId::from_bytes(SERVED))
        .await
        .unwrap();
    assert_eq!((usage.uploads, usage.pending_bytes), (2, 200));
    // Another account has its own count.
    let other = object(10, 100);
    let other_grant = f.grant_with(GrantSpec::new(&f, &other).account(OTHER));
    upload(&p, &other_grant, &other).await.unwrap();

    held.pop().unwrap().abort().await;
    upload(&p, &grant, &bytes).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn the_upload_limit_holds_across_processes(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let policy = UploadPolicy::new().max_concurrent_uploads(1);
    let first = with_policy(&mut f, policy.clone()).await;
    // A second process: its own byte store, the same state store. It
    // recovers before the first one starts any upload.
    let dir = TempDir::new();
    let second = Provider::with_options(
        f.provider_id,
        FsBackend::open(dir.path()).await.unwrap(),
        PgStateStore::new(f.pool.clone()),
        HubKeys::new(f.hub.verifying_key().clone()),
        f.clock.clone(),
        ProviderOptions {
            uploads: policy,
            ..ProviderOptions::default()
        },
    )
    .unwrap();
    second.recover().await.unwrap();

    let a = object(1, 100);
    let running = first.start_upload(&f.grant(&a), None).await.unwrap();
    let b = object(2, 100);
    let grant = f.grant(&b);
    assert_eq!(
        code(second.start_upload(&grant, None).await),
        "rate_limited"
    );
    running.abort().await;
    upload(&second, &grant, &b).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn stored_bytes_count_per_account(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let p = with_policy(&mut f, UploadPolicy::new().max_stored_bytes(250)).await;
    let account = AccountId::from_bytes(SERVED);

    let first = object(1, 100);
    let first_id = upload(&p, &f.grant(&first), &first)
        .await
        .unwrap()
        .content_id;
    let usage = p.account_usage(account).await.unwrap();
    assert_eq!((usage.stored_bytes, usage.pending_bytes), (100, 0));

    // An upload in flight counts too.
    let second = object(2, 100);
    let running = p.start_upload(&f.grant(&second), None).await.unwrap();
    let third = object(3, 100);
    let grant = f.grant(&third);
    assert_eq!(code(p.start_upload(&grant, None).await), "rate_limited");
    running.abort().await;
    // An upload of bytes the provider holds already attaches nothing and
    // adds nothing.
    upload(&p, &f.grant(&first), &first).await.unwrap();
    assert_eq!(p.account_usage(account).await.unwrap().stored_bytes, 100);

    upload(&p, &grant, &third).await.unwrap();
    assert_eq!(p.account_usage(account).await.unwrap().stored_bytes, 200);
    let fourth = object(4, 100);
    assert_eq!(
        code(upload(&p, &f.grant(&fourth), &fourth).await),
        "rate_limited"
    );

    // A delisted object no longer counts.
    p.apply_delist_page(0, &f.page(0, &[first_id], false))
        .await
        .unwrap();
    assert_eq!(p.account_usage(account).await.unwrap().stored_bytes, 100);
    upload(&p, &f.grant(&fourth), &fourth).await.unwrap();
    // So does an object that ended and was swept.
    f.clock.set(t(T0 + 21_600 + 300 + GRANT_LIFETIME + 300));
    p.sweep().await.unwrap();
    assert_eq!(p.account_usage(account).await.unwrap().stored_bytes, 0);
}

/// An account pays for an object while its own hold keeps it: the upload
/// hold of its upload, or its lease. Once the uploader's hold ends and only
/// another account's lease keeps the bytes, the lease's account pays and
/// the uploader may use the bytes again.
#[sqlx::test(migrations = false)]
async fn the_account_whose_hold_keeps_an_object_pays_for_it(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let p = with_policy(&mut f, UploadPolicy::new().max_stored_bytes(150)).await;
    let (uploader, retainer) = (AccountId::from_bytes(SERVED), AccountId::from_bytes(OTHER));
    let stored = |p: &TestProvider, account| {
        let p = p.clone();
        async move { p.account_usage(account).await.unwrap().stored_bytes }
    };

    let first = object(1, 100);
    let id = upload(&p, &f.grant(&first), &first)
        .await
        .unwrap()
        .content_id;
    assert_eq!(
        (stored(&p, uploader).await, stored(&p, retainer).await),
        (100, 0)
    );
    let lease = f.lease_for(
        OTHER,
        f.now(),
        &[id],
        t(T0 + 2 * 86_400),
        f.provider_id,
        &f.hub,
    );
    p.accept_lease(&lease).await.unwrap();
    assert_eq!(
        (stored(&p, uploader).await, stored(&p, retainer).await),
        (100, 100)
    );
    let second = object(2, 100);
    assert_eq!(
        code(upload(&p, &f.grant(&second), &second).await),
        "rate_limited"
    );

    // The upload hold lasts until the hold end plus the clock skew.
    let hold_end = T0 + 21_600 + 300;
    f.clock.set(t(hold_end - 1));
    assert_eq!(stored(&p, uploader).await, 100);
    f.clock.set(t(hold_end));
    assert_eq!(
        (stored(&p, uploader).await, stored(&p, retainer).await),
        (0, 100)
    );
    assert_eq!(read(&p, id, None).await.unwrap(), first);
    upload(&p, &f.grant(&second), &second).await.unwrap();
    assert_eq!(stored(&p, uploader).await, 100);

    // A new upload of bytes the provider holds would start a new hold of
    // the uploader, so the limit counts it like any upload.
    assert_eq!(
        code(upload(&p, &f.grant(&first), &first).await),
        "rate_limited"
    );
}

/// Section 13 of the HTTP binding: a lease that would add a hold over the
/// account's byte limit is refused with `storage_full`, and changes
/// nothing.
#[sqlx::test(migrations = false)]
async fn a_lease_over_the_byte_limit_is_refused_and_changes_nothing(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let p = with_policy(&mut f, UploadPolicy::new().max_stored_bytes(150)).await;
    let (served, other) = (AccountId::from_bytes(SERVED), AccountId::from_bytes(OTHER));
    let own = object(1, 100);
    let own_id = upload(&p, &f.grant(&own), &own).await.unwrap().content_id;
    let foreign = object(2, 100);
    let foreign_id = upload(
        &p,
        &f.grant_with(GrantSpec::new(&f, &foreign).account(OTHER)),
        &foreign,
    )
    .await
    .unwrap()
    .content_id;

    let until = t(T0 + 2 * 86_400);
    let lease = f.lease_for(SERVED, f.now(), &[foreign_id], until, f.provider_id, &f.hub);
    assert_eq!(code(p.accept_lease(&lease).await), "storage_full");
    assert_eq!(f.retain_until(foreign_id).await, Some(T0 + 21_600));
    assert_eq!(p.account_usage(served).await.unwrap().stored_bytes, 100);
    assert_eq!(p.account_usage(other).await.unwrap().stored_bytes, 100);

    // A lease of an object the account pays for already adds nothing.
    let lease = f.lease_for(SERVED, f.now(), &[own_id], until, f.provider_id, &f.hub);
    p.accept_lease(&lease).await.unwrap();
    assert_eq!(f.retain_until(own_id).await, Some(T0 + 2 * 86_400));
    assert_eq!(p.account_usage(served).await.unwrap().stored_bytes, 100);
}

/// A lease that names an absent object records a hold without a size,
/// which charges nothing. The upload that brings the bytes admits the
/// hold's charge together with its own, so the lease's account pays once
/// its bytes are kept, also after the uploader's hold ends.
#[sqlx::test(migrations = false)]
async fn a_hold_on_an_absent_object_charges_once_the_bytes_attach(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let p = with_policy(&mut f, UploadPolicy::new().max_stored_bytes(150)).await;
    let (served, other) = (AccountId::from_bytes(SERVED), AccountId::from_bytes(OTHER));
    let bytes = object(3, 100);
    let id = ws_protocol::ContentId::of(&bytes);
    let lease = f.lease_for(
        OTHER,
        f.now(),
        &[id],
        t(T0 + 2 * 86_400),
        f.provider_id,
        &f.hub,
    );
    p.accept_lease(&lease).await.unwrap();
    assert_eq!(p.account_usage(other).await.unwrap().stored_bytes, 0);

    upload(&p, &f.grant(&bytes), &bytes).await.unwrap();
    assert_eq!(p.account_usage(served).await.unwrap().stored_bytes, 100);
    assert_eq!(p.account_usage(other).await.unwrap().stored_bytes, 100);
    f.clock.set(t(T0 + 21_600 + 300));
    assert_eq!(p.account_usage(served).await.unwrap().stored_bytes, 0);
    assert_eq!(p.account_usage(other).await.unwrap().stored_bytes, 100);
    // OTHER is near its limit, so a new hold of 100 bytes is refused.
    let more = object(4, 100);
    let more_id = upload(&p, &f.grant(&more), &more).await.unwrap().content_id;
    let lease = f.lease_for(
        OTHER,
        f.now(),
        &[more_id],
        t(T0 + 2 * 86_400),
        f.provider_id,
        &f.hub,
    );
    assert_eq!(code(p.accept_lease(&lease).await), "storage_full");
}

/// A hold without a size whose account cannot afford the bytes when they
/// attach keeps the upload out: the attachment admits every charge it
/// makes, and one does not fit, so nothing attaches, the object stays
/// absent, the hold stays as it was and charges nothing, and the uploader
/// gets `rate_limited`. Once the account has room, the same upload
/// attaches and the hold charges the size.
#[sqlx::test(migrations = false)]
async fn an_attachment_that_would_charge_a_hold_over_its_limit_is_refused(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let p = with_policy(&mut f, UploadPolicy::new().max_stored_bytes(100)).await;
    let (served, other) = (AccountId::from_bytes(SERVED), AccountId::from_bytes(OTHER));
    // OTHER stores 100 bytes, its whole limit, under a short lease, and
    // leases an absent object for longer.
    let own = object(1, 100);
    let own_id = upload(
        &p,
        &f.grant_with(GrantSpec::new(&f, &own).account(OTHER)),
        &own,
    )
    .await
    .unwrap()
    .content_id;
    let short = t(T0 + 3600);
    let lease = f.lease_for(OTHER, f.now(), &[own_id], short, f.provider_id, &f.hub);
    p.accept_lease(&lease).await.unwrap();
    let absent = object(2, 100);
    let absent_id = ws_protocol::ContentId::of(&absent);
    let long = t(T0 + 2 * 86_400);
    let lease = f.lease_for(OTHER, f.now(), &[absent_id], long, f.provider_id, &f.hub);
    assert_eq!(
        states(&p.accept_lease(&lease).await.unwrap()),
        vec![ws_protocol::ObjectState::Absent]
    );
    assert_eq!(p.account_usage(other).await.unwrap().stored_bytes, 100);

    // Another account uploads the absent object: OTHER's charge would not
    // fit, so the upload is refused and nothing attaches.
    assert_eq!(
        code(upload(&p, &f.grant(&absent), &absent).await),
        "rate_limited"
    );
    assert_eq!(code(read(&p, absent_id, None).await), "not_found");
    assert_eq!(p.account_usage(served).await.unwrap(), Default::default());
    assert_eq!(p.account_usage(other).await.unwrap().stored_bytes, 100);
    assert_eq!(
        f.sql_count(
            "SELECT count(*) FROM storage.account_holds \
             WHERE account = '\\x05050505050505050505050505050505' AND size IS NULL"
        )
        .await,
        1
    );

    // OTHER's own lease and upload hold end, so its charge fits now and
    // the upload attaches, charging both accounts.
    f.clock.set(t(T0 + 21_600 + 300));
    upload(&p, &f.grant(&absent), &absent).await.unwrap();
    assert_eq!(read(&p, absent_id, None).await.unwrap(), absent);
    assert_eq!(p.account_usage(served).await.unwrap().stored_bytes, 100);
    assert_eq!(p.account_usage(other).await.unwrap().stored_bytes, 100);
}

/// Refused attachments never leave retained bytes that no account pays
/// for: an uploader whose own hold has ended tries batch after batch of
/// objects that another account leased while absent and cannot afford,
/// and every one stays absent.
#[sqlx::test(migrations = false)]
async fn refused_attachments_retain_nothing_after_the_uploader_hold_ends(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let p = with_policy(&mut f, UploadPolicy::new().max_stored_bytes(100)).await;
    let served = AccountId::from_bytes(SERVED);
    let full = object(1, 100);
    let full_id = upload(
        &p,
        &f.grant_with(GrantSpec::new(&f, &full).account(OTHER)),
        &full,
    )
    .await
    .unwrap()
    .content_id;
    let long = t(T0 + 10 * 86_400);
    let lease = f.lease_for(OTHER, f.now(), &[full_id], long, f.provider_id, &f.hub);
    p.accept_lease(&lease).await.unwrap();
    for batch in 0..3u8 {
        // Past every upload hold of the batch before.
        f.clock
            .set(t(T0 + u64::from(batch) * (21_600 + 301) + 21_600 + 301));
        let mut ids = Vec::new();
        for i in 0..2u8 {
            let bytes = object(10 + batch * 2 + i, 50);
            ids.push((ws_protocol::ContentId::of(&bytes), bytes));
        }
        let mut leased: Vec<_> = ids.iter().map(|(id, _)| *id).collect();
        leased.sort();
        let lease = f.lease_for(OTHER, f.now(), &leased, long, f.provider_id, &f.hub);
        p.accept_lease(&lease).await.unwrap();
        for (id, bytes) in &ids {
            assert_eq!(
                code(upload(&p, &f.grant(bytes), bytes).await),
                "rate_limited"
            );
            assert_eq!(code(read(&p, *id, None).await), "not_found");
        }
        assert_eq!(p.account_usage(served).await.unwrap(), Default::default());
        p.sweep().await.unwrap();
        // Only OTHER's own object is attached, charged to OTHER.
        assert_eq!(
            f.sql_count("SELECT count(*) FROM storage.objects WHERE generation IS NOT NULL")
                .await,
            1
        );
    }
}

/// An expired hold is no hold. An account whose sized hold on an object
/// has passed, but which no sweep has removed yet, leases the object
/// again while its bytes are detached. The new hold has no size, so it
/// charges nothing until the bytes attach, and the account's capacity
/// stays free.
#[sqlx::test(migrations = false)]
async fn a_lease_does_not_revive_the_size_of_an_expired_hold(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let p = with_policy(&mut f, UploadPolicy::new().max_stored_bytes(100)).await;
    let served = AccountId::from_bytes(SERVED);
    let bytes = object(1, 100);
    let id = upload(&p, &f.grant(&bytes), &bytes)
        .await
        .unwrap()
        .content_id;
    let short = f.lease_for(SERVED, f.now(), &[id], t(T0 + 600), f.provider_id, &f.hub);
    p.accept_lease(&short).await.unwrap();
    let long = f.lease_for(
        OTHER,
        f.now(),
        &[id],
        t(T0 + 10 * 86_400),
        f.provider_id,
        &f.hub,
    );
    p.accept_lease(&long).await.unwrap();

    // Past the upload hold and the short lease, before any sweep.
    f.clock.set(t(T0 + 21_600 + 301));
    assert_eq!(p.account_usage(served).await.unwrap(), Default::default());
    let files = f.files().objects;
    std::fs::remove_file(f.dir.path().join("objects").join(&files[0])).unwrap();
    assert_eq!(code(read(&p, id, None).await), "not_found");

    let again = f.lease_for(
        SERVED,
        f.now(),
        &[id],
        t(T0 + 5 * 86_400),
        f.provider_id,
        &f.hub,
    );
    assert_eq!(
        states(&p.accept_lease(&again).await.unwrap()),
        vec![ws_protocol::ObjectState::Absent]
    );
    assert_eq!(p.account_usage(served).await.unwrap(), Default::default());
    assert_eq!(
        f.sql_count(
            "SELECT count(*) FROM storage.account_holds \
             WHERE size IS NOT NULL AND account = decode('01010101010101010101010101010101', 'hex')"
        )
        .await,
        0
    );
    let other = object(2, 100);
    upload(&p, &f.grant(&other), &other).await.unwrap();
}

/// A lease of an object for which the account has an upload in progress
/// counts those bytes once: the new hold covers the pending upload, in the
/// same snapshot as the admission.
#[sqlx::test(migrations = false)]
async fn a_lease_counts_a_pending_upload_of_the_same_object_once(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let p = with_policy(&mut f, UploadPolicy::new().max_stored_bytes(100)).await;
    let served = AccountId::from_bytes(SERVED);
    let bytes = object(1, 100);
    let mut running = p.start_upload(&f.grant(&bytes), None).await.unwrap();
    running.write(&bytes).await.unwrap();
    let usage = p.account_usage(served).await.unwrap();
    assert_eq!((usage.stored_bytes, usage.pending_bytes), (0, 100));
    // Another account attaches the same object first.
    let id = upload(
        &p,
        &f.grant_with(GrantSpec::new(&f, &bytes).account(OTHER)),
        &bytes,
    )
    .await
    .unwrap()
    .content_id;
    let lease = f.lease_for(
        SERVED,
        f.now(),
        &[id],
        t(T0 + 2 * 86_400),
        f.provider_id,
        &f.hub,
    );
    assert_eq!(
        states(&p.accept_lease(&lease).await.unwrap()),
        vec![ws_protocol::ObjectState::Present]
    );
    let usage = p.account_usage(served).await.unwrap();
    assert_eq!((usage.stored_bytes, usage.pending_bytes), (100, 0));
    running.finish().await.unwrap();
    let usage = p.account_usage(served).await.unwrap();
    assert_eq!((usage.stored_bytes, usage.pending_bytes), (100, 0));
}

/// The conditional lease of the hosted hub: applied only if every object
/// is present, its bytes included, and otherwise nothing changes. A
/// generation whose file is gone is detached on the way.
#[sqlx::test(migrations = false)]
async fn a_conditional_lease_applies_only_if_every_object_is_present(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let p = with_policy(&mut f, UploadPolicy::new().max_stored_bytes(1000)).await;
    let other = AccountId::from_bytes(OTHER);
    let until = t(T0 + 2 * 86_400);
    let (a, b) = (object(1, 100), object(2, 100));
    let a_id = upload(&p, &f.grant(&a), &a).await.unwrap().content_id;
    let b_id = ws_protocol::ContentId::of(&b);
    let mut ids = vec![a_id, b_id];
    ids.sort();

    let lease = f.lease_for(OTHER, f.now(), &ids, until, f.provider_id, &f.hub);
    assert_eq!(
        p.accept_lease_if_present(&lease).await.unwrap(),
        ws_storage::Conditional::NotApplied { absent: vec![b_id] }
    );
    assert_eq!(f.retain_until(a_id).await, Some(T0 + 21_600));
    assert_eq!(f.retain_until(b_id).await, None);
    assert_eq!(p.account_usage(other).await.unwrap().stored_bytes, 0);

    // With b uploaded and a's file gone, a is absent and detached.
    let b_id = upload(&p, &f.grant(&b), &b).await.unwrap().content_id;
    let a_file = f.dir.path().join("objects");
    let a_generation: Vec<u8> =
        sqlx::query_scalar("SELECT generation FROM storage.objects WHERE content_id = $1")
            .bind(a_id.to_bytes().to_vec())
            .fetch_one(&f.pool)
            .await
            .unwrap();
    std::fs::remove_file(
        a_file.join(
            ws_storage::GenerationId::from_slice(&a_generation)
                .unwrap()
                .to_text(),
        ),
    )
    .unwrap();
    let lease = f.lease_for(OTHER, f.now(), &ids, until, f.provider_id, &f.hub);
    assert_eq!(
        p.accept_lease_if_present(&lease).await.unwrap(),
        ws_storage::Conditional::NotApplied { absent: vec![a_id] }
    );
    assert_eq!(f.retain_until(b_id).await, Some(T0 + 21_600));
    assert_eq!(p.account_usage(other).await.unwrap().stored_bytes, 0);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.objects WHERE generation IS NOT NULL")
            .await,
        1
    );

    // Once both are present, the lease applies and reports both present.
    upload(&p, &f.grant(&a), &a).await.unwrap();
    let lease = f.lease_for(OTHER, f.now(), &ids, until, f.provider_id, &f.hub);
    let ws_storage::Conditional::Applied(ack) = p.accept_lease_if_present(&lease).await.unwrap()
    else {
        panic!("not applied");
    };
    assert_eq!(states(&ack), vec![ws_protocol::ObjectState::Present; 2]);
    assert_eq!(f.retain_until(a_id).await, Some(T0 + 2 * 86_400));
    assert_eq!(p.account_usage(other).await.unwrap().stored_bytes, 200);
}

/// A stored object whose file is gone: the lease that finds it reports it
/// absent and detaches it, its hold keeps the capacity reserved so the
/// account cannot spend it elsewhere, and a new upload of the same bytes
/// replaces the missing file and needs no more capacity.
#[sqlx::test(migrations = false)]
async fn a_missing_file_keeps_its_capacity_reserved_for_the_repair(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let p = with_policy(&mut f, UploadPolicy::new().max_stored_bytes(150)).await;
    let served = AccountId::from_bytes(SERVED);
    let bytes = object(5, 100);
    let id = upload(&p, &f.grant(&bytes), &bytes)
        .await
        .unwrap()
        .content_id;
    let until = t(T0 + 2 * 86_400);
    let lease = f.lease_for(SERVED, f.now(), &[id], until, f.provider_id, &f.hub);
    assert_eq!(
        states(&p.accept_lease(&lease).await.unwrap()),
        vec![ws_protocol::ObjectState::Present]
    );

    let files = f.files().objects;
    assert_eq!(files.len(), 1);
    std::fs::remove_file(f.dir.path().join("objects").join(&files[0])).unwrap();
    let lease = f.lease_for(SERVED, f.now(), &[id], until, f.provider_id, &f.hub);
    assert_eq!(
        states(&p.accept_lease(&lease).await.unwrap()),
        vec![ws_protocol::ObjectState::Absent]
    );
    assert_eq!(code(read(&p, id, None).await), "not_found");
    assert_eq!(p.account_usage(served).await.unwrap().stored_bytes, 100);

    // The capacity the missing object held is not free for other bytes.
    let other = object(6, 100);
    assert_eq!(
        code(upload(&p, &f.grant(&other), &other).await),
        "rate_limited"
    );
    // The repair upload fits, and attaches the replacement bytes.
    upload(&p, &f.grant(&bytes), &bytes).await.unwrap();
    assert_eq!(read(&p, id, None).await.unwrap(), bytes);
    let lease = f.lease_for(SERVED, f.now(), &[id], until, f.provider_id, &f.hub);
    assert_eq!(
        states(&p.accept_lease(&lease).await.unwrap()),
        vec![ws_protocol::ObjectState::Present]
    );
    assert_eq!(p.account_usage(served).await.unwrap().stored_bytes, 100);
}

/// A download that finds the file of an attached object gone detaches it,
/// so the next lease reports it absent without reading the file again.
#[sqlx::test(migrations = false)]
async fn a_download_that_finds_the_file_gone_detaches_the_object(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(7, 100);
    let id = f.put(&bytes).await;
    let files = f.files().objects;
    std::fs::remove_file(f.dir.path().join("objects").join(&files[0])).unwrap();
    assert!(f.read(id).await.is_err());
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.objects WHERE generation IS NOT NULL")
            .await,
        0
    );
    assert_eq!(
        f.accept(&f.lease(&[id], t(T0 + 86_400))).await.unwrap(),
        vec![ws_protocol::ObjectState::Absent]
    );
    f.put(&bytes).await;
    assert_eq!(f.read(id).await.unwrap(), bytes);
}

fn encode_time(secs: u64) -> i64 {
    i64::from_ne_bytes((secs ^ (1 << 63)).to_ne_bytes())
}

fn decode_time(value: i64) -> u64 {
    u64::from_ne_bytes(value.to_ne_bytes()) ^ (1 << 63)
}

/// The path of the file of the generation attached to `id`.
async fn attached_path(f: &Fixture, id: ws_protocol::ContentId) -> std::path::PathBuf {
    let generation: Vec<u8> =
        sqlx::query_scalar("SELECT generation FROM storage.objects WHERE content_id = $1")
            .bind(id.to_bytes().to_vec())
            .fetch_one(&f.pool)
            .await
            .unwrap();
    f.dir.path().join("objects").join(
        ws_storage::GenerationId::from_slice(&generation)
            .unwrap()
            .to_text(),
    )
}

/// An account at its byte limit renews a lease over a healthy object it
/// pays for and an object another account retains, whose file is gone or
/// cut short while Postgres still has it attached. The account's own hold
/// on that object has passed. The lease decides presence by the file
/// before it admits any charge: it is accepted, renews the healthy
/// object, and reports the lost one absent, with a new hold that has no
/// size.
async fn a_lease_at_the_limit_finds_the_lost_file_before_the_quota(pool: PgPool, truncate: bool) {
    let mut f = Fixture::new(pool).await;
    let p = with_policy(&mut f, UploadPolicy::new().max_stored_bytes(100)).await;
    let served = AccountId::from_bytes(SERVED);
    // OTHER stores Y and keeps it with a long lease.
    let y = object(11, 100);
    let y_id = upload(&p, &f.grant_with(GrantSpec::new(&f, &y).account(OTHER)), &y)
        .await
        .unwrap()
        .content_id;
    let long = f.lease_for(
        OTHER,
        f.now(),
        &[y_id],
        t(T0 + 10 * 86_400),
        f.provider_id,
        &f.hub,
    );
    p.accept_lease(&long).await.unwrap();
    // SERVED held Y for a short while.
    let short = f.lease_for(SERVED, f.now(), &[y_id], t(T0 + 600), f.provider_id, &f.hub);
    p.accept_lease(&short).await.unwrap();
    assert_eq!(p.account_usage(served).await.unwrap().stored_bytes, 100);

    // That hold passed, and no sweep removed it. SERVED stores X and is at
    // its limit.
    f.clock.set(t(T0 + 1000));
    let x = object(12, 100);
    let x_id = upload(&p, &f.grant(&x), &x).await.unwrap().content_id;
    assert_eq!(p.account_usage(served).await.unwrap().stored_bytes, 100);

    // Y's file is lost outside the provider.
    let path = attached_path(&f, y_id).await;
    if truncate {
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(99).unwrap();
    } else {
        std::fs::remove_file(&path).unwrap();
    }

    let mut ids = vec![x_id, y_id];
    ids.sort();
    let until = T0 + 2 * 86_400;
    let lease = f.lease_for(SERVED, f.now(), &ids, t(until), f.provider_id, &f.hub);
    let ack = p.accept_lease(&lease).await.unwrap();
    let expected: Vec<_> = ids
        .iter()
        .map(|id| {
            if *id == x_id {
                ws_protocol::ObjectState::Present
            } else {
                ws_protocol::ObjectState::Absent
            }
        })
        .collect();
    assert_eq!(states(&ack), expected);
    // X is renewed, and SERVED's hold on it runs to the lease's end.
    assert_eq!(f.retain_until(x_id).await, Some(until));
    let held: i64 = sqlx::query_scalar(
        "SELECT retain_until FROM storage.account_holds WHERE content_id = $1 AND account = $2",
    )
    .bind(x_id.to_bytes().to_vec())
    .bind(SERVED.to_vec())
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(decode_time(held), until);
    // Y is detached, and SERVED's new hold on it has no size.
    assert_eq!(code(read(&p, y_id, None).await), "not_found");
    let size: Option<i64> = sqlx::query_scalar(
        "SELECT size FROM storage.account_holds WHERE content_id = $1 AND account = $2",
    )
    .bind(y_id.to_bytes().to_vec())
    .bind(SERVED.to_vec())
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(size, None);
    assert_eq!(p.account_usage(served).await.unwrap().stored_bytes, 100);
}

#[sqlx::test(migrations = false)]
async fn a_lease_at_the_limit_finds_a_removed_file_before_the_quota(pool: PgPool) {
    a_lease_at_the_limit_finds_the_lost_file_before_the_quota(pool, false).await;
}

#[sqlx::test(migrations = false)]
async fn a_lease_at_the_limit_finds_a_truncated_file_before_the_quota(pool: PgPool) {
    a_lease_at_the_limit_finds_the_lost_file_before_the_quota(pool, true).await;
}

/// A retain until recorded before per-account holds can keep an attached
/// generation live without a charge, including a generation attached
/// later under that deadline. A newer per-account hold charges the object
/// while that hold is live.
#[sqlx::test(migrations = false)]
async fn a_legacy_retain_until_keeps_a_later_generation_live_without_a_charge(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let p = with_policy(&mut f, UploadPolicy::new().max_stored_bytes(1000)).await;
    let served = AccountId::from_bytes(SERVED);
    let bytes = object(13, 100);
    let id = ws_protocol::ContentId::of(&bytes);
    // A lease from before the accounting left the object absent with a
    // long retain until and no account hold.
    let legacy = T0 + 30 * 86_400;
    sqlx::query("INSERT INTO storage.objects (content_id, retain_until) VALUES ($1, $2)")
        .bind(id.to_bytes().to_vec())
        .bind(encode_time(legacy))
        .execute(&f.pool)
        .await
        .unwrap();

    // A current upload attaches under that deadline, and its upload hold
    // charges the uploader while it is live.
    assert!(upload(&p, &f.grant(&bytes), &bytes).await.unwrap().attached);
    assert_eq!(f.retain_until(id).await, Some(legacy));
    assert_eq!(p.account_usage(served).await.unwrap().stored_bytes, 100);

    // Once the upload hold ends, the object stays live and served, and no
    // account pays for it.
    f.clock.set(t(T0 + 21_600 + 301));
    p.sweep().await.unwrap();
    assert_eq!(p.account_usage(served).await.unwrap().stored_bytes, 0);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.account_holds")
            .await,
        0
    );
    assert_eq!(f.retain_until(id).await, Some(legacy));
    assert_eq!(read(&p, id, None).await.unwrap(), bytes);
}
