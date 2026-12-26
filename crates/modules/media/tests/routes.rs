//! The routes of the media module: grants, registration, reading and
//! deletion, with the stand-in verifier, key directory and provider.

use crate::common;

use axum::http::StatusCode;
use serde_json::json;
use sqlx::PgPool;
use ws_media::{Limits, NO_STORE, grant_lifetime};
use ws_protocol::limits::{MAX_GRANT_LIFETIME_SECS, MAX_PREVIEW_SIZE};
use ws_protocol::{ContentId, ObjectRole, ProviderId, SignedGrant, UnixTime};
use ws_storage::AccountUsage;

use common::*;

fn limits(max_stored_bytes: u64, max_uploads: u32) -> Option<Limits> {
    Some(Limits {
        max_stored_bytes,
        max_uploads,
        lease_term_secs: TERM,
    })
}

// Grants.

#[sqlx::test(migrations = false)]
async fn a_grant_names_the_caller_the_object_and_the_hosted_provider(pool: PgPool) {
    let site = Site::start(pool).await;
    let bytes = object(1, 5000);
    let id = ContentId::of(&bytes);
    let reply = site.grant(account(1), id, 5000, 1, 1).await;
    let body = reply.assert_status(StatusCode::OK);
    assert_eq!(reply.header("cache-control"), Some(NO_STORE));
    assert_eq!(body["base_url"], BASE_URL);
    assert_eq!(body["provider_id"], hex(PROVIDER.as_bytes()));
    assert_eq!(body["expires_at"], START + 900);

    let signed = SignedGrant::from_bytes(&unb64(body["grant"].as_str().unwrap_or_default()))
        .unwrap_or_else(|err| panic!("{err}"));
    let key = ws_media::GrantKey::from_seed(&GRANT_SEED);
    let grant = signed
        .verify(key.verifying_key(), &PROVIDER, UnixTime::from_secs(START))
        .unwrap_or_else(|err| panic!("{err}"));
    let fields = grant.contents().fields();
    assert_eq!(fields.account, account(1));
    assert_eq!(fields.device_key.as_bytes(), &REQUEST_KEY_ID);
    assert_eq!(fields.object, id);
    assert_eq!(fields.size, 5000);
    assert_eq!(fields.issued_at.as_secs(), START);
    assert_eq!(fields.expires_at.as_secs(), START + 900);
    assert_eq!(
        body["grant_id"],
        hex(fields.id.as_bytes()),
        "the answer names the grant's id"
    );
    // The hub stored the clock reading the grant carries.
    assert_eq!(site.stored_clock().await, START);
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM media.grants WHERE grant_id = $1")
        .bind(&fields.id.as_bytes()[..])
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(stored, 1);
}

#[test]
fn a_grant_lives_for_the_upload_at_one_megabit_plus_a_minute_within_bounds() {
    // 60 + ceil(size / 125000), clamped to 900 and 3600.
    for (size, lifetime) in [
        (1, 900),
        (104_875_000, 900),
        (105_000_000, 900),
        (105_000_001, 901),
        (442_375_000, 3599),
        (442_500_000, 3600),
        (442_500_001, 3600),
        (u64::MAX, MAX_GRANT_LIFETIME_SECS),
    ] {
        assert_eq!(grant_lifetime(size), lifetime, "{size}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_grant_request_is_checked_against_the_protocol(pool: PgPool) {
    let site = Site::start(pool).await;
    let id = ContentId::of(b"x");
    let caller = account(1);
    site.grant(caller, id, 0, 1, 1)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.grant(caller, id, 1, 0, 1)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.grant(caller, id, 1, 1, 0)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.grant(caller, id, 1, 99, 1)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "unknown_media_type");
    // The size limit of the role, at the limit and one above.
    let preview = ObjectRole::Preview.code();
    site.grant(caller, id, MAX_PREVIEW_SIZE, 1, preview)
        .await
        .assert_status(StatusCode::OK);
    site.grant(caller, id, MAX_PREVIEW_SIZE + 1, 1, preview)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "over_limit");
    let body = json!({"content_id": "zz", "size": 1, "media_type": 1, "role": 1});
    site.call_with(
        "POST",
        "/media/grants",
        Some(caller),
        body.to_string().into_bytes(),
    )
    .await
    .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    let body = json!({"content_id": id.to_text(), "size": 1, "media_type": 1, "role": 1, "x": 1});
    site.call_with(
        "POST",
        "/media/grants",
        Some(caller),
        body.to_string().into_bytes(),
    )
    .await
    .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.call("POST", "/media/grants", None)
        .await
        .assert_refused(StatusCode::UNAUTHORIZED, "missing_signature");
}

#[sqlx::test(migrations = false)]
async fn the_byte_limit_holds_at_its_boundary(pool: PgPool) {
    let site = Site::build(pool, |media| media, limits(10_000, 8)).await;
    site.storage.state().usage = AccountUsage {
        stored_bytes: 6_000,
        pending_bytes: 1_000,
        uploads: 1,
    };
    let id = ContentId::of(b"x");
    // 6000 + 1000 + 2999, 3000 and 3001 against 10000.
    site.grant(account(1), id, 2_999, 1, 1)
        .await
        .assert_status(StatusCode::OK);
    site.grant(account(1), id, 3_000, 1, 1)
        .await
        .assert_status(StatusCode::OK);
    site.grant(account(1), id, 3_001, 1, 1)
        .await
        .assert_refused(StatusCode::CONFLICT, "storage_full");
}

#[sqlx::test(migrations = false)]
async fn the_upload_limit_holds_at_its_boundary(pool: PgPool) {
    let site = Site::build(pool, |media| media, limits(10_000, 3)).await;
    let id = ContentId::of(b"x");
    for (uploads, refused) in [(2, false), (3, true), (4, true)] {
        site.storage.state().usage = AccountUsage {
            stored_bytes: 0,
            pending_bytes: 0,
            uploads,
        };
        let reply = site.grant(account(1), id, 1, 1, 1).await;
        if refused {
            reply.assert_refused(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
            assert_eq!(reply.header("retry-after"), Some("5"));
        } else {
            reply.assert_status(StatusCode::OK);
        }
    }
}

/// With hosted storage off, every route answers `hosted_storage_off` for
/// a request that is otherwise valid, also for a manifest the hub
/// registered while hosted storage was on.
#[sqlx::test(migrations = false)]
async fn a_hub_without_hosted_storage_refuses_all_four_routes(pool: PgPool) {
    let on = Site::start(pool.clone()).await;
    let quill = on.creator(account(1), 1).await;
    let bytes = object(1, 10);
    on.storage.put(&bytes);
    let envelope = quill.manifest(&[&bytes]);
    let id = manifest_id(&envelope);
    on.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    on.read(&id).await.assert_status(StatusCode::OK);

    let off = Site::without_storage(pool).await;
    off.grant(account(1), ContentId::of(&bytes), 10, 1, 1)
        .await
        .assert_refused(StatusCode::SERVICE_UNAVAILABLE, "hosted_storage_off");
    off.register(&quill, &envelope)
        .await
        .assert_refused(StatusCode::SERVICE_UNAVAILABLE, "hosted_storage_off");
    off.read(&id)
        .await
        .assert_refused(StatusCode::SERVICE_UNAVAILABLE, "hosted_storage_off");
    off.delete(quill.account, &id)
        .await
        .assert_refused(StatusCode::SERVICE_UNAVAILABLE, "hosted_storage_off");
    // The manifest is untouched, and the renewal renews nothing.
    assert_eq!(off.lease(&id).await.map(|lease| lease.2), Some(true));
    assert_eq!(off.renew().await, ws_media::RenewReport::default());
    on.read(&id).await.assert_status(StatusCode::OK);
}

/// The hub scans nothing yet, so a registered manifest has not passed the
/// whole publish gate. Nobody but its creator can learn its envelope, its
/// objects or where they are.
#[sqlx::test(migrations = false)]
async fn an_unscanned_registration_stays_private_to_its_creator(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let bytes = object(1, 10);
    site.storage.put(&bytes);
    let envelope = quill.manifest(&[&bytes]);
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);

    let secrets = [
        b64(&envelope),
        BASE_URL.to_owned(),
        ContentId::of(&bytes).to_text(),
        id_of(quill.account),
    ];
    let reveals = |reply: &Reply| {
        let text = format!("{:?} {}", reply.headers, reply.body);
        secrets.iter().any(|secret| text.contains(secret.as_str()))
    };

    // Anonymous: the signature is required.
    let anonymous = site.read_as(None, &id).await;
    anonymous.assert_refused(StatusCode::UNAUTHORIZED, "missing_signature");
    assert!(!reveals(&anonymous), "{anonymous:?}");
    // Another account: the answer of a manifest id the hub never accepted.
    let other = site.read_as(Some(wren.account), &id).await;
    other.assert_refused(StatusCode::NOT_FOUND, "manifest_not_found");
    assert!(!reveals(&other), "{other:?}");
    let unknown = site
        .read_as(Some(wren.account), &ContentId::of(b"never").to_text())
        .await;
    assert_eq!(other.status, unknown.status);
    assert_eq!(other.body, unknown.body);
    // The creator sees it.
    let own = site.read_as(Some(quill.account), &id).await;
    own.assert_status(StatusCode::OK);
    assert!(reveals(&own), "{own:?}");
    assert_eq!(own.body["manifest"], b64(&envelope));
}

/// An account holds at most `MAX_OPEN_GRANTS` grants that have not
/// expired, apart from the provider's upload limits. Once they expire,
/// their rows are reclaimed and the account gets grants again.
#[sqlx::test(migrations = false)]
async fn grant_issuance_has_a_limit_of_its_own(pool: PgPool) {
    let site = Site::start(pool).await;
    let limit = u8::try_from(ws_media::MAX_OPEN_GRANTS).unwrap_or(u8::MAX);
    for seed in 0..limit {
        site.grant(account(1), ContentId::of(&[seed]), 1, 1, 1)
            .await
            .assert_status(StatusCode::OK);
    }
    site.grant(account(1), ContentId::of(b"one more"), 1, 1, 1)
        .await
        .assert_refused(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
    // Another account is not limited by these.
    site.grant(account(2), ContentId::of(b"one more"), 1, 1, 1)
        .await
        .assert_status(StatusCode::OK);
    // A grant counts until its validity ends: its expiry plus the skew.
    let ends = START + grant_lifetime(1) + 300;
    site.set_clock(ends - 1).await;
    site.grant(account(1), ContentId::of(b"one more"), 1, 1, 1)
        .await
        .assert_refused(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
    site.set_clock(ends).await;
    site.grant(account(1), ContentId::of(b"one more"), 1, 1, 1)
        .await
        .assert_status(StatusCode::OK);
    // The rows stay one more skew, for a provider whose clock lags: the
    // erasure of a deleted account revokes every grant it finds.
    assert_eq!(site.renew().await.grants_reclaimed, 0);
    site.set_clock(ends + 300).await;
    let report = site.renew().await;
    assert_eq!(report.grants_reclaimed, u64::from(limit) + 1);
}

#[sqlx::test(migrations = false)]
async fn a_provider_that_is_not_ready_answers_unavailable(pool: PgPool) {
    let site = Site::start(pool).await;
    site.storage.state().unavailable = true;
    let reply = site.grant(account(1), ContentId::of(b"x"), 1, 1, 1).await;
    reply.assert_refused(StatusCode::SERVICE_UNAVAILABLE, "unavailable");
    assert_eq!(reply.header("retry-after"), Some("5"));
}

// Registration and reading.

#[sqlx::test(migrations = false)]
async fn a_registered_manifest_is_served_with_its_receipt_and_locations(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let (a, b) = (object(1, 4000), object(2, 100));
    site.storage.put(&a);
    site.storage.put(&b);
    let items = [Item::of(&a).at(vec![PROVIDER]), Item::of(&b)];
    let envelope = quill.manifest_with(&items, START, None);
    let id = manifest_id(&envelope);
    site.set_clock(START + 7).await;

    let reply = site.register(&quill, &envelope).await;
    let body = reply.assert_status(StatusCode::CREATED).clone();
    assert_eq!(
        reply.header("location"),
        Some(format!("/media/manifests/{id}").as_str())
    );
    assert_eq!(
        body,
        json!({"manifest_id": id, "received_at": START + 7, "expires_at": null})
    );
    assert_eq!(site.events("media.manifest_registered").await, 1);

    // A retry gets the first receipt.
    site.set_clock(START + 100).await;
    let retry = site.register(&quill, &envelope).await;
    assert_eq!(retry.assert_status(StatusCode::OK), &body);

    let read = site.read(&id).await;
    let view = read.assert_status(StatusCode::OK);
    assert_eq!(read.header("cache-control"), Some(NO_STORE));
    assert_eq!(view["account"], id_of(account(1)));
    assert_eq!(
        unb64(view["manifest"].as_str().unwrap_or_default()),
        envelope
    );
    assert_eq!(view["received_at"], START + 7);
    let location = json!([{"provider_id": hex(PROVIDER.as_bytes()), "base_url": BASE_URL}]);
    assert_eq!(
        view["objects"],
        json!([
            {"content_id": ContentId::of(&a).to_text(), "size": 4000, "media_type": 1, "role": 1, "locations": location, "lost": false, "unconfirmed": false, "delisted": false},
            {"content_id": ContentId::of(&b).to_text(), "size": 100, "media_type": 1, "role": 1, "locations": location, "lost": false, "unconfirmed": false, "delisted": false},
        ])
    );
}

fn id_of(account: ws_protocol::AccountId) -> String {
    id(account)
}

#[sqlx::test(migrations = false)]
async fn a_registration_is_checked_in_the_protocol_order(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let bytes = object(1, 10);
    site.storage.put(&bytes);
    let envelope = quill.manifest(&[&bytes]);

    // The path against the body.
    let body = json!({ "manifest": b64(&envelope) })
        .to_string()
        .into_bytes();
    let other = ContentId::of(b"other").to_text();
    site.call_with(
        "PUT",
        &format!("/media/manifests/{other}"),
        Some(quill.account),
        body,
    )
    .await
    .assert_refused(StatusCode::BAD_REQUEST, "manifest_id_mismatch");
    site.call_with(
        "PUT",
        &format!("/media/manifests/{}", manifest_id(&envelope)),
        Some(quill.account),
        b"{}".to_vec(),
    )
    .await
    .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    // Another account's request.
    site.register_as(wren.account, &envelope)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_account");
    // A key the hub has no record of.
    let stranger = Creator {
        account: account(1),
        key: device_key(9),
    };
    site.register(&stranger, &stranger.manifest(&[&bytes]))
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    // A key of another account signs a manifest of account 1.
    let borrowed = Creator {
        account: account(1),
        key: device_key(2),
    };
    site.register(&borrowed, &borrowed.manifest(&[&bytes]))
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    // A revocation recorded before the registration.
    let lark = site.creator(account(3), 3).await;
    site.revoke_at(lark.key_id(), START).await;
    site.register(&lark, &lark.manifest(&[&bytes]))
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    assert_eq!(site.rows().await, 0);
    assert_eq!(site.storage.state().leases.len(), 0);
}

#[sqlx::test(migrations = false)]
async fn not_yet_valid_holds_at_its_boundary(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 10);
    site.storage.put(&bytes);
    // Created at 299, 300 and 301 seconds after the hub clock.
    for (ahead, accepted) in [(299, true), (300, true), (301, false)] {
        let envelope = quill.manifest_with(&[Item::of(&bytes)], START + ahead, None);
        let reply = site.register(&quill, &envelope).await;
        if accepted {
            reply.assert_status(StatusCode::CREATED);
        } else {
            reply.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "not_yet_valid");
        }
    }
}

#[sqlx::test(migrations = false)]
async fn the_age_of_a_story_holds_at_its_boundary(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 10);
    site.storage.put(&bytes);
    // The hub clock 299, 300 and 301 seconds after created at.
    let created = START + 1000;
    for (age, accepted) in [(299, true), (300, false), (301, false)] {
        site.set_clock(created + age).await;
        let envelope = quill.manifest_with(&[Item::of(&bytes)], created, Some(created + 3600));
        let reply = site.register(&quill, &envelope).await;
        if accepted {
            reply.assert_status(StatusCode::CREATED);
        } else {
            reply.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "expired");
        }
    }
}

#[sqlx::test(migrations = false)]
async fn a_story_is_served_until_exactly_its_expiry_time(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 10);
    let object_id = site.storage.put(&bytes);
    let expires = START + 3600;
    let envelope = quill.manifest_with(&[Item::of(&bytes)], START, Some(expires));
    let id = manifest_id(&envelope);
    let reply = site.register(&quill, &envelope).await;
    assert_eq!(
        reply.assert_status(StatusCode::CREATED)["expires_at"],
        expires
    );
    // The lease ends at the expiry time and is never renewed.
    assert_eq!(site.storage.retain_until(object_id), Some(expires));
    assert_eq!(site.lease(&id).await, Some((START, expires, false)));

    site.set_clock(expires - 1).await;
    site.read(&id).await.assert_status(StatusCode::OK);
    site.set_clock(expires).await;
    site.read(&id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "manifest_not_found");
    // The read at the expiry time was the only operation to see that
    // time. The system clock now goes back, with no write in between, and
    // the story stays hidden, also after a restart.
    site.set_system_time(expires - 600).await;
    site.read(&id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "manifest_not_found");
    assert_eq!(site.stored_clock().await, expires);
    let restarted = Site::start(site.pool.clone()).await;
    restarted
        .read(&id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "manifest_not_found");
    restarted.set_clock(expires + 1).await;
    restarted
        .read(&id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "manifest_not_found");
    // A retry by the creator gets the original receipt, by the retry
    // contract, and runs no gate.
    let retry = restarted.register(&quill, &envelope).await;
    assert_eq!(
        retry.assert_status(StatusCode::OK),
        &json!({"manifest_id": id, "received_at": START, "expires_at": expires})
    );
    assert_eq!(site.storage.leases_for(ContentId::of(&envelope)).len(), 1);
}

/// A retry of a known story after the age of a story has passed gets the
/// original receipt, or `manifest_deleted` once its account deleted it.
#[sqlx::test(migrations = false)]
async fn a_story_retry_after_the_age_boundary_follows_the_retry_contract(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let bytes = object(1, 10);
    site.storage.put(&bytes);
    let created = START + 1000;
    site.set_clock(created + 299).await;
    let envelope = quill.manifest_with(&[Item::of(&bytes)], created, Some(created + 3600));
    let id = manifest_id(&envelope);
    let first = site.register(&quill, &envelope).await;
    let receipt = first.assert_status(StatusCode::CREATED).clone();

    for age in [300, 301] {
        site.set_clock(created + age).await;
        let retry = site.register(&quill, &envelope).await;
        assert_eq!(
            retry.assert_status(StatusCode::OK),
            &receipt,
            "at age {age}"
        );
    }
    // Another account still gets its own refusal.
    site.register_as(wren.account, &envelope)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_account");
    site.delete(quill.account, &id)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    for age in [302, 4000] {
        site.set_clock(created + age).await;
        site.register(&quill, &envelope)
            .await
            .assert_refused(StatusCode::CONFLICT, "manifest_deleted");
    }
    assert_eq!(site.storage.leases_for(ContentId::of(&envelope)).len(), 1);
}

#[sqlx::test(migrations = false)]
async fn the_gate_names_the_objects_at_fault(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let (held, missing, short, wrong) =
        (object(1, 10), object(2, 10), object(3, 10), object(4, 10));
    site.storage.put(&held);
    let short_id = ContentId::of(&short);
    site.storage.put_as(short_id, &short[..5]);
    let wrong_id = ContentId::of(&wrong);
    site.storage.put_as(wrong_id, &object(5, 10));

    let envelope = quill.manifest(&[&held, &missing]);
    site.register(&quill, &envelope)
        .await
        .assert_refused_objects(
            StatusCode::CONFLICT,
            "objects_missing",
            &[ContentId::of(&missing)],
        );
    let envelope = quill.manifest(&[&held, &short]);
    site.register(&quill, &envelope)
        .await
        .assert_refused_objects(
            StatusCode::UNPROCESSABLE_ENTITY,
            "size_mismatch",
            &[short_id],
        );
    let envelope = quill.manifest(&[&wrong, &held]);
    site.register(&quill, &envelope)
        .await
        .assert_refused_objects(
            StatusCode::UNPROCESSABLE_ENTITY,
            "hash_mismatch",
            &[wrong_id],
        );
    let elsewhere = ProviderId::from_bytes([0x71; 32]);
    let envelope = quill.manifest_with(&[Item::of(&held).at(vec![elsewhere])], START, None);
    site.register(&quill, &envelope)
        .await
        .assert_refused_objects(
            StatusCode::UNPROCESSABLE_ENTITY,
            "unsupported_location",
            &[ContentId::of(&held)],
        );
    assert_eq!(site.rows().await, 0);
    // No refused manifest got a lease: each failed before the lease step.
    assert_eq!(site.storage.state().leases.len(), 0);
}

// Deletion.

#[sqlx::test(migrations = false)]
async fn a_deleted_manifest_is_gone_and_its_id_never_comes_back(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let bytes = object(1, 10);
    site.storage.put(&bytes);
    let envelope = quill.manifest(&[&bytes]);
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);

    site.delete(wren.account, &id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "manifest_not_found");
    site.delete(quill.account, &ContentId::of(b"none").to_text())
        .await
        .assert_refused(StatusCode::NOT_FOUND, "manifest_not_found");
    let reply = site.delete(quill.account, &id).await;
    reply.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(reply.header("cache-control"), Some(NO_STORE));
    site.delete(quill.account, &id)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.read(&id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "manifest_not_found");
    site.register(&quill, &envelope)
        .await
        .assert_refused(StatusCode::CONFLICT, "manifest_deleted");
    assert_eq!(site.events("media.manifest_deleted").await, 1);
    site.call_with(
        "DELETE",
        &format!("/media/manifests/{id}"),
        Some(quill.account),
        b"x".to_vec(),
    )
    .await
    .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.call("DELETE", "/media/manifests/zz", Some(quill.account))
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.call(
        "GET",
        &format!("/media/manifests/{id}?a=b"),
        Some(quill.account),
    )
    .await
    .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.call_with(
        "GET",
        &format!("/media/manifests/{id}"),
        Some(quill.account),
        b"x".to_vec(),
    )
    .await
    .assert_refused(StatusCode::BAD_REQUEST, "malformed");
}

/// A manifest that a post names stays: the posts module would serve a
/// post whose images no viewer could check.
#[sqlx::test(migrations = false)]
async fn a_manifest_a_post_names_is_not_deleted_until_the_post_is(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let bytes = object(1, 10);
    site.storage.put(&bytes);
    let envelope = quill.manifest(&[&bytes]);
    let id = manifest_id(&envelope);
    site.register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let content_id = ContentId::from_text(&id).unwrap_or_else(|err| panic!("{err}"));
    site.name_manifest(&content_id, true).await;

    site.delete(quill.account, &id)
        .await
        .assert_refused(StatusCode::CONFLICT, "manifest_in_use");
    site.read(&id).await.assert_status(StatusCode::OK);
    assert_eq!(site.events("media.manifest_deleted").await, 0);

    site.name_manifest(&content_id, false).await;
    site.delete(quill.account, &id)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.read(&id)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "manifest_not_found");
}

#[sqlx::test(migrations = false)]
async fn every_route_is_described(pool: PgPool) {
    let site = Site::start(pool).await;
    let paths: Vec<&String> = site.openapi.paths.paths.keys().collect();
    assert_eq!(
        paths,
        vec![
            "/media/attachments",
            "/media/attachments/{content_id}",
            "/media/backups",
            "/media/backups/{device_key_id}",
            "/media/grants",
            "/media/manifests/{manifest_id}",
            "/media/member-pictures/{page}/{content_id}",
            "/media/nodes",
            "/media/pictures/{page}",
            "/media/pictures/{page}/{content_id}",
            "/media/relay-for-members/{post_or_story_id}/v1/objects/{object_id}",
            "/media/relay/{post_or_story_id}/v1/objects/{object_id}",
            "/media/scans/{media_type}/{content_id}",
            "/storage/v1/providers/{provider_id}/delistings",
        ],
        "{paths:?}"
    );
}

/// The account export holds every manifest of the account, the deleted
/// ones as their ids and times, by manifest id, across the page edge, and
/// nothing of another account.
#[sqlx::test(migrations = false)]
async fn the_export_holds_every_manifest_of_the_account(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = site.creator(account(1), 1).await;
    let wren = site.creator(account(2), 2).await;
    let bytes = object(1, 10);
    site.storage.put(&bytes);
    let items = [Item::of(&bytes)];
    // One more than a page of the export.
    let mut kept = Vec::new();
    for at in 0..101 {
        let envelope = quill.manifest_with(&items, START + at, None);
        site.register(&quill, &envelope)
            .await
            .assert_status(StatusCode::CREATED);
        kept.push(envelope);
    }
    let story = quill.manifest_with(&items, START, Some(START + 86_400));
    site.register(&quill, &story)
        .await
        .assert_status(StatusCode::CREATED);
    kept.push(story);
    let gone = kept.remove(0);
    site.set_clock(START + 50).await;
    site.delete(quill.account, &manifest_id(&gone))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    site.register(&wren, &wren.manifest(&[&bytes]))
        .await
        .assert_status(StatusCode::CREATED);

    let records = site.export(quill.account).await;
    let ids: Vec<&str> = records
        .iter()
        .map(|record| record["data"]["manifest_id"].as_str().unwrap_or_default())
        .collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    assert_eq!(ids, sorted, "not by manifest id");
    assert_eq!(records.len(), 102);
    let signer = hex(quill.key_id().as_bytes());
    for record in &records {
        let data = &record["data"];
        assert_eq!(data["signer_key_id"], json!(signer), "{record}");
        assert_eq!(data["received_at"], json!(START), "{record}");
        if data["manifest_id"] == json!(manifest_id(&gone)) {
            assert_eq!(record["kind"], "deleted_manifest");
            assert_eq!(data["deleted_at"], json!(START + 50));
            assert!(data.get("envelope").is_none(), "{record}");
            assert_eq!(data["expires_at"], json!(null));
            continue;
        }
        assert_eq!(record["kind"], "manifest", "{record}");
        let envelope = unb64(data["envelope"].as_str().unwrap_or_default());
        assert!(kept.contains(&envelope), "{record}");
        let expires_at = if envelope == kept[kept.len() - 1] {
            json!(START + 86_400)
        } else {
            json!(null)
        };
        assert_eq!(data["expires_at"], expires_at, "{record}");
    }
    assert!(site.export(account(3)).await.is_empty());
}
