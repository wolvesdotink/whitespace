//! Each route of the identity module: the happy path and every refusal
//! the identity protocol names, with the exact error code.

use crate::common;

use std::num::NonZeroU16;

use axum::body::Body;
use axum::http::{Request, StatusCode, Uri};
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_crypto::SigningKey;
use ws_identity::SignUp;
use ws_protocol::identity::DeviceCertificate;
use ws_protocol::{AccountId, StructureType, UnixTime};

const BAD: StatusCode = StatusCode::BAD_REQUEST;
const UNAUTHORIZED: StatusCode = StatusCode::UNAUTHORIZED;
const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;
const NOT_FOUND: StatusCode = StatusCode::NOT_FOUND;
const CONFLICT: StatusCode = StatusCode::CONFLICT;
const UNPROCESSABLE: StatusCode = StatusCode::UNPROCESSABLE_ENTITY;

/// A copy of `envelope` with one bit of its signature flipped.
fn tampered(envelope: &[u8]) -> Vec<u8> {
    let mut bytes = envelope.to_vec();
    let last = bytes.len() - 1;
    bytes[last - 100] ^= 1;
    bytes
}

/// A copy of `envelope` with another envelope version.
fn other_version(envelope: &[u8]) -> Vec<u8> {
    let mut bytes = envelope.to_vec();
    bytes[4] = 2;
    bytes
}

/// A device certificate payload with a critical extension of unknown type.
fn payload_with_critical_extension(account: AccountId, device: &SigningKey) -> Vec<u8> {
    let mut payload =
        DeviceCertificate::new(account, device.verifying_key(), UnixTime::from_secs(T0))
            .and_then(|c| c.to_payload_bytes())
            .unwrap_or_else(|err| panic!("{err}"));
    // The empty extension list is one count byte. Replace it with one
    // extension of the critical (even) type 2 and no value.
    payload.pop();
    payload.extend_from_slice(&[1, 0, 2, 0, 0]);
    payload
}

// POST /identity/reservations

#[sqlx::test(migrations = false)]
async fn reserve_hands_out_fresh_ids(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let root = root_key();
    let reply = hub
        .post(
            "/identity/reservations",
            json!({"root_key": b64(root.verifying_key().as_bytes())}),
        )
        .await;
    let body = reply.assert_status(StatusCode::CREATED);
    assert_eq!(body["account"].as_str().map(str::len), Some(32), "{body}");
    assert_eq!(body["expires_at"], T0 + 600);

    // The same root key gets another id every time.
    let first = hub.reserve(&root).await;
    let second = hub.reserve(&root).await;
    assert_ne!(first, second);
}

#[sqlx::test(migrations = false)]
async fn reserve_refuses_bad_root_keys(pool: PgPool) {
    let hub = Hub::start(pool).await;
    for (body, code) in [
        (json!({"root_key": 1}), "malformed"),
        (json!({}), "malformed"),
        (json!({"root_key": "not base64!"}), "malformed"),
        (json!({"root_key": b64(&[0x41, 1, 2, 3])}), "malformed"),
        (
            json!({"root_key": b64(device_key().verifying_key().as_bytes())}),
            "unsupported_algorithm",
        ),
    ] {
        hub.post("/identity/reservations", body)
            .await
            .assert_refused(BAD, code);
    }
    hub.send(post_request("/identity/reservations", "{"))
        .await
        .assert_refused(BAD, "malformed");
}

// POST /identity/account-lookups

#[sqlx::test(migrations = false)]
async fn a_root_key_names_its_one_account_until_the_account_is_deleted(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let find = async |root: &SigningKey| {
        let root_key = b64(root.verifying_key().as_bytes());
        hub.post("/identity/account-lookups", json!({"root_key": root_key}))
            .await
    };
    let stranger = root_key();
    let nobody = find(&stranger).await;
    nobody.assert_refused(NOT_FOUND, "unknown_account");
    // A reservation takes no proof of the root key, so it names no account.
    hub.reserve(&stranger).await;
    assert_eq!(find(&stranger).await.body, nobody.body);

    let mut account = hub.create_account().await;
    let found = find(&account.root).await;
    let found = found.assert_status(StatusCode::OK);
    assert_eq!(found, &json!({"account": account.hex()}));

    // The same root key gets no second account while it has this one.
    let device = device_key();
    let second = hub.reserve(&account.root).await;
    let certified = certificate(&account.root, second, &device, T0);
    hub.complete(second, &certified, &device)
        .await
        .assert_refused(CONFLICT, "account_exists");
    assert_eq!(find(&account.root).await.body, *found);

    // A replaced one still finds it, and both find nothing once it is deleted.
    let new_root = root_key();
    let change = hub.root_key_change(&account, &new_root, None, &[&account.device], &[]);
    let changed = hub
        .change_root_key(&account, &change, &account.device)
        .await;
    changed.assert_status(StatusCode::CREATED);
    let replaced = std::mem::replace(&mut account.root, new_root);
    for root in [&replaced, &account.root] {
        assert_eq!(find(root).await.body, *found);
    }
    hub.delete_account(&account)
        .await
        .assert_status(StatusCode::ACCEPTED);
    for root in [&replaced, &account.root] {
        let deleted = find(root).await;
        assert_eq!((deleted.status, &deleted.body), (NOT_FOUND, &nobody.body));
    }
}

// POST /identity/accounts

#[sqlx::test(migrations = false)]
async fn create_account_records_the_root_key_and_the_certificate(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let root = root_key();
    let device = device_key();
    let account = hub.reserve(&root).await;
    hub.clock.advance(5);
    let certificate = certificate(&root, account, &device, hub.now());

    let (request, copy) = copies(hub.creation(account, &certificate, &device)).await;
    let reply = hub.send(request).await;
    let body = reply.assert_status(StatusCode::CREATED).clone();
    assert_eq!(
        body,
        json!({
            "account": hex(account.as_bytes()),
            "root_key_id": hex(key_id(&root).as_bytes()),
            "device_key_id": hex(key_id(&device).as_bytes()),
            "recorded_at": T0 + 5,
        })
    );

    // A copy of the creation request, nonce and all, is a replay.
    hub.send(copy)
        .await
        .assert_refused(UNAUTHORIZED, "replayed");

    // A retry, signed again, answers with the same acknowledgement.
    let again = hub.complete(account, &certificate, &device).await;
    assert_eq!(again.assert_status(StatusCode::OK), &body);

    // Another first certificate for the same account is refused.
    let stranger = device_key();
    let other = certificate_for(&root, account, &stranger, hub.now());
    hub.complete(account, &other, &stranger)
        .await
        .assert_refused(CONFLICT, "account_exists");

    // The new device can sign requests, and the signed route lists it.
    let account = Account {
        id: account,
        root,
        device,
    };
    let keys = hub.read_keys(&account, &account.device).await;
    let keys = keys.assert_status(StatusCode::OK);
    assert_eq!(
        keys["devices"],
        json!([{
            "key_id": hex(key_id(&account.device).as_bytes()),
            "recorded_at": T0 + 5,
            "new_until": null,
            "revoked_at": null,
            "revocation_due_at": null,
        }])
    );
}

#[sqlx::test(migrations = false)]
async fn a_creation_retry_matches_only_the_creation_certificate(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let account = hub.create_account().await;
    let laptop = device_key();
    let later = certificate(&account.root, account.id, &laptop, T0);
    hub.add_certificate(&account, &later, &laptop)
        .await
        .assert_status(StatusCode::CREATED);
    let acknowledgement = json!({
        "account": account.hex(),
        "root_key_id": hex(key_id(&account.root).as_bytes()),
        "device_key_id": hex(key_id(&account.device).as_bytes()),
        "recorded_at": T0,
    });

    // A later certificate of the account, exactly as recorded and signed by
    // its device, is not the creation certificate. It gets no answer about
    // the account's keys.
    let reply = hub.complete(account.id, &later, &laptop).await;
    reply.assert_refused(CONFLICT, "account_exists");
    assert!(reply.body.get("devices").is_none(), "{:#}", reply.body);

    // The creation certificate itself, re-signed by a newer certificate of
    // the same device key, is not it either.
    let resigned = certificate(&account.root, account.id, &account.device, T0 + 1);
    hub.complete(account.id, &resigned, &account.device)
        .await
        .assert_refused(CONFLICT, "account_exists");

    // The creation certificate is: the retry is acknowledged, nothing more.
    let original: Vec<u8> =
        sqlx::query_scalar("SELECT certificate FROM identity.device_keys WHERE key_id = $1")
            .bind(&key_id(&account.device).as_bytes()[..])
            .fetch_one(&hub.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    let reply = hub.complete(account.id, &original, &account.device).await;
    assert_eq!(reply.assert_status(StatusCode::OK), &acknowledgement);

    // Once that device is revoked, its creation certificate is refused too.
    hub.sign_out(&account, &sign_out(&account.device, account.id, T0))
        .await
        .assert_status(StatusCode::CREATED);
    hub.complete(account.id, &original, &account.device)
        .await
        .assert_refused(CONFLICT, "revoked");
}

/// The SHA-256 of `terms v1`, from `sha256sum`.
const VERSION_1: &str = "d24a52646caca68ff74fe2234eb81cea6588e7166fc195d54961ec7c0a6a6535";
/// That of `terms v2`.
const VERSION_2: &str = "a217e56b4b1f666dfab492b64d8075f24e9536449081d04ecb4031292d810d4f";

#[sqlx::test(migrations = false)]
async fn a_hub_with_terms_records_which_ones_a_new_account_accepted(pool: PgPool) {
    let first = Hub::start(pool.clone()).await;
    let hub = first.publishing(&["terms v1", "Bedingungen v1"]);
    let changed = hub.publishing(&["terms v2"]);
    let (root, device) = (root_key(), device_key());
    let body = |id: AccountId, terms: &Value| {
        let envelope = certificate(&root, id, &device, T0);
        let mut body = json!({"account": hex(id.as_bytes()), "certificate": b64(&envelope)});
        if !terms.is_null() {
            body["terms"] = terms.clone();
        }
        body
    };
    let creation =
        |id: AccountId, body: &Value| hub.signed_post("/identity/accounts", body, &device, id);
    let accepted = json!({"version": VERSION_1, "minimum_age": 16});

    for (case, server, terms) in [
        ("no acceptance", &hub, &Value::Null),
        ("a text that changed since", &changed, &accepted),
        ("a hub without terms", &first, &accepted),
        (
            "another age",
            &hub,
            &json!({"version": VERSION_1, "minimum_age": 15}),
        ),
    ] {
        let id = hub.reserve(&root).await;
        let reply = server.send(creation(id, &body(id, terms))).await;
        assert_eq!(reply.status, CONFLICT, "{case}: {reply:?}");
        assert_eq!(reply.body["code"], "terms_not_current", "{case}");
    }

    // The hub keeps the body and the signature, so nothing else may vary.
    let id = hub.reserve(&root).await;
    let original = body(id, &accepted);
    let mut padded = original.clone();
    padded["padding"] = json!("x".repeat(32 * 1024));
    hub.send(creation(id, &padded))
        .await
        .assert_refused(BAD, "over_limit");
    let mut asked = creation(id, &original);
    *asked.uri_mut() = Uri::from_static("/identity/accounts?a=b");
    hub.send(asked).await.assert_refused(BAD, "malformed");

    let request = creation(id, &original);
    let signature = request.headers()["whitespace-signature"].clone();
    hub.send(request).await.assert_status(StatusCode::CREATED);
    // The answer was lost and the terms changed: the retry finds the account.
    hub.clock.advance(5);
    changed
        .send(creation(id, &original))
        .await
        .assert_status(StatusCode::OK);

    let account = Account { id, root, device };
    // Its devices hear that the terms changed, from a hub that serves others.
    for (case, server, told) in [
        ("the accepted terms", &hub, json!([])),
        ("a hub without terms", &first, json!([])),
        ("other terms", &changed, json!([VERSION_2])),
    ] {
        let reply = server.read_keys(&account, &account.device).await;
        assert_eq!(
            reply.assert_status(StatusCode::OK)["changed_terms"],
            told,
            "{case}"
        );
    }
    let lines = changed.export_lines(&account).await;
    let records: Vec<&Value> = lines.iter().filter(|r| r["kind"] == "terms").collect();
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0]["data"],
        json!({
            "version": VERSION_1,
            "text": "terms v1",
            "minimum_age": 16,
            "accepted_at": T0,
            "request": {
                "body": b64(original.to_string().as_bytes()),
                "signature": signature.to_str().unwrap_or_default(),
            },
        })
    );

    changed
        .delete_account(&account)
        .await
        .assert_status(StatusCode::ACCEPTED);
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM identity.terms_acceptances")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(left, 0);
}

fn certificate_for(root: &SigningKey, account: AccountId, device: &SigningKey, at: u64) -> Vec<u8> {
    certificate(root, account, device, at)
}

#[sqlx::test(migrations = false)]
async fn create_account_refuses_certificates_that_do_not_verify(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let root = root_key();
    let device = device_key();
    let account = hub.reserve(&root).await;
    let good = certificate(&root, account, &device, T0);
    let other_root = root_key();
    let other_account = AccountId::from_bytes([7; 16]);
    let revocation = revocation(&root, account, key_id(&device), T0);
    let mut too_long = good.clone();
    too_long.resize(600_000, 0);

    let cases: Vec<(Vec<u8>, StatusCode, &str)> = vec![
        (vec![1, 2, 3], BAD, "malformed"),
        (too_long, BAD, "over_limit"),
        (other_version(&good), BAD, "unknown_version"),
        (revocation, BAD, "wrong_structure_type"),
        (
            // Type 16 signed with an ML-DSA-65 key.
            raw_envelope(
                StructureType::DeviceCertificate,
                key_id(&root),
                &device,
                &DeviceCertificate::new(account, device.verifying_key(), UnixTime::from_secs(T0))
                    .and_then(|c| c.to_payload_bytes())
                    .unwrap_or_else(|err| panic!("{err}")),
            ),
            BAD,
            "unsupported_algorithm",
        ),
        (
            raw_envelope(
                StructureType::DeviceCertificate,
                key_id(&root),
                &root,
                &payload_with_critical_extension(account, &device),
            ),
            BAD,
            "unknown_critical_extension",
        ),
        (
            certificate(&other_root, account, &device, T0),
            FORBIDDEN,
            "wrong_signer",
        ),
        (tampered(&good), FORBIDDEN, "bad_signature"),
        (
            certificate(&root, other_account, &device, T0),
            FORBIDDEN,
            "wrong_account",
        ),
        (
            certificate(&root, account, &device, T0 + 301),
            UNPROCESSABLE,
            "not_yet_valid",
        ),
    ];
    for (certificate, status, code) in cases {
        hub.complete(account, &certificate, &device)
            .await
            .assert_refused(status, code);
    }

    // A certificate dated 300 seconds ahead is still fine, and nothing above
    // used up the reservation.
    hub.complete(
        account,
        &certificate(&root, account, &device, T0 + 300),
        &device,
    )
    .await
    .assert_status(StatusCode::CREATED);
}

#[sqlx::test(migrations = false)]
async fn create_account_refuses_bad_input_and_unknown_ids(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let root = root_key();
    let device = device_key();
    let account = hub.reserve(&root).await;
    let good = certificate(&root, account, &device, T0);

    for body in [
        json!({"account": hex(account.as_bytes())}),
        json!({"account": "ABC", "certificate": b64(&good)}),
        json!({"account": hex(account.as_bytes()).to_uppercase(), "certificate": b64(&good)}),
        json!({"account": hex(account.as_bytes()), "certificate": format!("{}=", b64(&good))}),
    ] {
        let request = hub.signed_post("/identity/accounts", &body, &device, account);
        hub.send(request).await.assert_refused(BAD, "malformed");
    }

    // The request must be signed.
    hub.post(
        "/identity/accounts",
        json!({"account": hex(account.as_bytes()), "certificate": b64(&good)}),
    )
    .await
    .assert_refused(UNAUTHORIZED, "missing_signature");

    // An id that was never reserved.
    let unknown = AccountId::from_bytes([9; 16]);
    hub.complete(unknown, &certificate(&root, unknown, &device, T0), &device)
        .await
        .assert_refused(NOT_FOUND, "unknown_account");

    // An expired reservation.
    hub.clock.advance(601);
    hub.complete(
        account,
        &certificate(&root, account, &device, hub.now()),
        &device,
    )
    .await
    .assert_refused(NOT_FOUND, "unknown_account");
}

#[sqlx::test(migrations = false)]
async fn create_account_refuses_taken_and_revoked_device_keys(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let first = hub.create_account().await;

    // The device key of the first account, for a second account.
    let root = root_key();
    let second = hub.reserve(&root).await;
    hub.complete(
        second,
        &certificate(&root, second, &first.device, T0),
        &first.device,
    )
    .await
    .assert_refused(CONFLICT, "key_in_use");

    // Nothing was recorded, and the reservation is still open.
    let accounts: i64 = sqlx::query_scalar("SELECT count(*) FROM identity.accounts")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(accounts, 1);

    // Once the key is revoked, the code says so.
    hub.sign_out(&first, &sign_out(&first.device, first.id, T0))
        .await
        .assert_status(StatusCode::CREATED);
    hub.complete(
        second,
        &certificate(&root, second, &first.device, T0),
        &first.device,
    )
    .await
    .assert_refused(CONFLICT, "revoked");

    // With a fresh device key the reservation completes.
    let fresh = device_key();
    hub.complete(second, &certificate(&root, second, &fresh, T0), &fresh)
        .await
        .assert_status(StatusCode::CREATED);
}

#[sqlx::test(migrations = false)]
async fn a_refused_creation_leaves_no_rows_and_keeps_the_clock(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let root = root_key();
    let device = device_key();
    let account = hub.reserve(&root).await;

    // The system time moves past the reservation's expiry. The request is
    // fresh, so only the hub clock reading in the creation refuses it.
    hub.clock.set(T0 + 601);
    hub.complete(
        account,
        &certificate(&root, account, &device, T0 + 601),
        &device,
    )
    .await
    .assert_refused(NOT_FOUND, "unknown_account");

    // Nothing of the request is left. The reading it acted on is stored.
    let rows: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM identity.accounts),
                (SELECT count(*) FROM identity.device_keys),
                (SELECT count(*) FROM identity.replay_records)",
    )
    .fetch_one(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(rows, (0, 0, 0));
    assert_eq!(stored_clock(&pool).await, T0 + 601);

    // A new hub on the same database, whose system time is back at T0,
    // still starts from that reading.
    let restarted = Hub::start(pool.clone()).await;
    assert_eq!(restarted.now(), T0);
    let reply = restarted
        .post(
            "/identity/reservations",
            json!({"root_key": b64(root_key().verifying_key().as_bytes())}),
        )
        .await;
    assert_eq!(
        reply.assert_status(StatusCode::CREATED)["expires_at"],
        T0 + 601 + 600
    );
}

// POST /identity/accounts/{account}/certificates

/// The payloads of the events of `topic`.
async fn published(hub: &Hub, topic: &str) -> Vec<serde_json::Value> {
    sqlx::query_scalar("SELECT payload FROM ws_core.events WHERE topic = $1")
        .bind(topic)
        .fetch_all(&hub.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn add_certificate_records_a_second_device(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let account = hub.create_account().await;
    let laptop = device_key();
    hub.clock.advance(10);
    let certificate = certificate(&account.root, account.id, &laptop, hub.now());

    let reply = hub.add_certificate(&account, &certificate, &laptop).await;
    let body = reply.assert_status(StatusCode::CREATED).clone();
    assert_eq!(
        body,
        json!({
            "key_id": hex(key_id(&laptop).as_bytes()),
            "certificate": b64(&certificate),
            "recorded_at": T0 + 10,
        })
    );

    // Again, or with another certificate for the same key: the hub keeps
    // the first one.
    hub.clock.advance(10);
    let newer = certificate_for(&account.root, account.id, &laptop, hub.now());
    for certificate in [&certificate, &newer] {
        let again = hub.add_certificate(&account, certificate, &laptop).await;
        assert_eq!(again.assert_status(StatusCode::OK), &body);
    }

    // The second device signs requests and sees both devices.
    let keys = hub.read_keys(&account, &laptop).await;
    let devices = keys.assert_status(StatusCode::OK)["devices"].clone();
    assert_eq!(devices.as_array().map(Vec::len), Some(2));
    assert_eq!(devices[1]["key_id"], body["key_id"]);

    // It is new for 14 days.
    let until = T0 + 10 + 14 * 86_400;
    for (now, new_until) in [(until - 1, json!(until)), (until, json!(null))] {
        hub.clock.set(now);
        let keys = hub.read_keys(&account, &laptop).await;
        let devices = &keys.assert_status(StatusCode::OK)["devices"];
        assert_eq!(devices[1]["new_until"], new_until);
    }

    // One event, for the second device: none for the first, which has no
    // other device to tell, and none for the repeats.
    let new = hex(key_id(&laptop).as_bytes());
    assert_eq!(
        published(&hub, "identity.account_keys_changed").await,
        [json!({"account": hex(account.id.as_bytes()), "device_key_id": new})]
    );
}

#[sqlx::test(migrations = false)]
async fn add_certificate_refuses_what_section_8_refuses(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let account = hub.create_account().await;
    let other = hub.create_account().await;
    let device = device_key();
    let good = certificate(&account.root, account.id, &device, T0);

    let cases: Vec<(Vec<u8>, StatusCode, &str)> = vec![
        (vec![0; 10], BAD, "malformed"),
        (other_version(&good), BAD, "unknown_version"),
        (
            sign_out(&account.device, account.id, T0),
            BAD,
            "wrong_structure_type",
        ),
        (
            certificate(&other.root, account.id, &device, T0),
            FORBIDDEN,
            "wrong_signer",
        ),
        (tampered(&good), FORBIDDEN, "bad_signature"),
        (
            certificate(&account.root, other.id, &device, T0),
            FORBIDDEN,
            "wrong_account",
        ),
        (
            certificate(&account.root, account.id, &device, T0 + 301),
            UNPROCESSABLE,
            "not_yet_valid",
        ),
    ];
    for (certificate, status, code) in cases {
        hub.add_certificate(&account, &certificate, &device)
            .await
            .assert_refused(status, code);
    }

    // The other account's device key, even signed by that key.
    hub.add_certificate(
        &account,
        &certificate(&account.root, account.id, &other.device, T0),
        &other.device,
    )
    .await
    .assert_refused(CONFLICT, "key_in_use");

    // A revoked key is never certified again, not even for its account.
    hub.sign_out(&account, &sign_out(&account.device, account.id, T0))
        .await
        .assert_status(StatusCode::CREATED);
    hub.add_certificate(
        &account,
        &certificate(&account.root, account.id, &account.device, T0),
        &account.device,
    )
    .await
    .assert_refused(CONFLICT, "revoked");

    // Unknown and malformed account ids.
    let unknown = Account {
        id: AccountId::from_bytes([3; 16]),
        root: root_key(),
        device: device_key(),
    };
    hub.add_certificate(
        &unknown,
        &certificate(&unknown.root, unknown.id, &device, T0),
        &device,
    )
    .await
    .assert_refused(NOT_FOUND, "unknown_account");
    hub.post(
        "/identity/accounts/xyz/certificates",
        json!({"certificate": b64(&good)}),
    )
    .await
    .assert_refused(BAD, "malformed");
    let request = hub.signed_post(
        &format!("/identity/accounts/{}/certificates", account.hex()),
        &json!({"certificate": 1}),
        &device,
        account.id,
    );
    hub.send(request).await.assert_refused(BAD, "malformed");
}

/// A POST with a fixed `Whitespace-Signature` value.
fn post_with_signature(path: &str, body: &serde_json::Value, header: &str) -> Request<Body> {
    Request::post(path)
        .header("whitespace-signature", header)
        .body(Body::from(body.to_string()))
        .unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn a_device_key_seen_in_flight_cannot_be_claimed_by_another_account(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let owner = hub.create_account().await;
    let attacker = hub.create_account().await;
    let tablet = device_key();

    // The owner's enrolment of the tablet, as an attacker on the path sees
    // it: the certificate holds the tablet's public key.
    let path = format!("/identity/accounts/{}/certificates", owner.hex());
    let body = json!({"certificate": b64(&certificate(&owner.root, owner.id, &tablet, T0))});
    let header = sign(
        &tablet,
        owner.id,
        &hub.audience,
        "POST",
        &path,
        "",
        body.to_string().as_bytes(),
        T0,
        None,
    );

    // The attacker certifies the tablet's key with their own root key and
    // tries to record it first, for their own account.
    let claim = certificate(&attacker.root, attacker.id, &tablet, T0);
    let claim_path = format!("/identity/accounts/{}/certificates", attacker.hex());
    let claim_body = json!({"certificate": b64(&claim)});
    // Unsigned.
    hub.post(&claim_path, claim_body.clone())
        .await
        .assert_refused(UNAUTHORIZED, "missing_signature");
    // Signed by the attacker's own device key.
    hub.add_certificate(&attacker, &claim, &attacker.device)
        .await
        .assert_refused(UNAUTHORIZED, "wrong_signer");
    // With the owner's signature, which names the owner's account.
    hub.send(post_with_signature(&claim_path, &claim_body, &header))
        .await
        .assert_refused(UNAUTHORIZED, "wrong_account");

    // The same for a new account of the attacker.
    let root = root_key();
    let reserved = hub.reserve(&root).await;
    hub.complete(
        reserved,
        &certificate(&root, reserved, &tablet, T0),
        &attacker.device,
    )
    .await
    .assert_refused(UNAUTHORIZED, "wrong_signer");

    // Nothing was recorded for the tablet's key.
    let recorded: i64 =
        sqlx::query_scalar("SELECT count(*) FROM identity.device_keys WHERE key_id = $1")
            .bind(&key_id(&tablet).as_bytes()[..])
            .fetch_one(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(recorded, 0);

    // The owner's enrolment goes through. A copy of it is a replay, and a
    // retry signed again is accepted and answers with the recorded key.
    let enrolled = hub.send(post_with_signature(&path, &body, &header)).await;
    let device = enrolled.assert_status(StatusCode::CREATED).clone();
    hub.send(post_with_signature(&path, &body, &header))
        .await
        .assert_refused(UNAUTHORIZED, "replayed");
    let retry = hub
        .add_certificate(
            &owner,
            &certificate(&owner.root, owner.id, &tablet, T0),
            &tablet,
        )
        .await;
    assert_eq!(retry.assert_status(StatusCode::OK), &device);

    // The first request of the tablet's key left a replay record, like
    // every accepted request.
    let records: i64 =
        sqlx::query_scalar("SELECT count(*) FROM identity.replay_records WHERE key_id = $1")
            .bind(&key_id(&tablet).as_bytes()[..])
            .fetch_one(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(records, 2);
}

#[sqlx::test(migrations = false)]
async fn an_enrolment_request_is_checked_like_a_signed_request(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let account = hub.create_account().await;
    let tablet = device_key();
    let path = format!("/identity/accounts/{}/certificates", account.hex());
    let body = json!({"certificate": b64(&certificate(&account.root, account.id, &tablet, T0))});
    let signed = |time: u64, audience: &ws_protocol::identity::Audience, payload: &[u8]| {
        sign(
            &tablet, account.id, audience, "POST", &path, "", payload, time, None,
        )
    };
    let other_audience = ws_protocol::identity::Audience::from_bytes([1; 32]);
    let cases = [
        (
            signed(T0, &other_audience, body.to_string().as_bytes()),
            "bad_signature",
        ),
        (signed(T0, &hub.audience, b"{}"), "bad_signature"),
        (
            signed(T0 + 301, &hub.audience, body.to_string().as_bytes()),
            "not_yet_valid",
        ),
        (
            signed(T0 - 301, &hub.audience, body.to_string().as_bytes()),
            "expired",
        ),
    ];
    for (header, code) in cases {
        hub.send(post_with_signature(&path, &body, &header))
            .await
            .assert_refused(UNAUTHORIZED, code);
    }

    // A request the signature check let through, but the hub clock is past
    // its expiry: refused, and the key is not recorded.
    hub.clock.set(T0 + 400);
    sqlx::query("UPDATE identity.clock SET value = $1")
        .bind(i64::try_from(T0 + 701).unwrap_or_default())
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let header = signed(T0 + 400, &hub.audience, body.to_string().as_bytes());
    hub.send(post_with_signature(&path, &body, &header))
        .await
        .assert_refused(UNAUTHORIZED, "expired");
    let recorded: i64 = sqlx::query_scalar("SELECT count(*) FROM identity.device_keys")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(recorded, 1);
}

#[sqlx::test(migrations = false)]
async fn a_copy_of_a_request_of_a_revoked_key_is_refused_by_its_standing(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let root = root_key();
    let phone = device_key();
    let id = hub.reserve(&root).await;
    let (creation, creation_copy) =
        copies(hub.creation(id, &certificate(&root, id, &phone, T0), &phone)).await;
    hub.send(creation).await.assert_status(StatusCode::CREATED);
    let account = Account {
        id,
        root,
        device: phone,
    };

    let laptop = device_key();
    let (enrolment, enrolment_copy) = copies(hub.signed_post(
        &format!("/identity/accounts/{}/certificates", account.hex()),
        &json!({"certificate": b64(&certificate(&account.root, account.id, &laptop, T0))}),
        &laptop,
        account.id,
    ))
    .await;
    hub.send(enrolment).await.assert_status(StatusCode::CREATED);
    let (read, read_copy) =
        copies(hub.signed_keys_request(account.id, &laptop, account.id, T0)).await;
    hub.send(read).await.assert_status(StatusCode::OK);
    assert_eq!(replay_records_of(&pool, key_id(&laptop)).await, 2);

    // Revoking both keys deletes their replay records.
    for key in [&account.device, &laptop] {
        hub.sign_out(&account, &sign_out(key, account.id, T0))
            .await
            .assert_status(StatusCode::CREATED);
    }
    assert_eq!(replay_records_of(&pool, key_id(&account.device)).await, 0);
    assert_eq!(replay_records_of(&pool, key_id(&laptop)).await, 0);

    // Every copy is still inside its time window, so the clock lets it
    // through. The key's standing refuses it, and no record is written.
    assert_eq!(hub.now(), T0);
    hub.send(creation_copy)
        .await
        .assert_refused(CONFLICT, "revoked");
    hub.send(enrolment_copy)
        .await
        .assert_refused(CONFLICT, "revoked");
    hub.send(read_copy)
        .await
        .assert_refused(UNAUTHORIZED, "wrong_signer");
    assert_eq!(replay_records_of(&pool, key_id(&account.device)).await, 0);
    assert_eq!(replay_records_of(&pool, key_id(&laptop)).await, 0);
}

/// The order of the checks for an enrolment copy (section 10.8): system
/// time, then the key's record, then the replay clock. With the system time
/// set back, a copy for a revoked key passes the first check. The replay
/// clock is past its window, but the recorded revocation answers first.
#[sqlx::test(migrations = false)]
async fn a_revoked_enrolment_copy_is_refused_as_revoked_when_the_replay_clock_is_past_it(
    pool: PgPool,
) {
    let hub = Hub::start(pool.clone()).await;
    let root = root_key();
    let phone = device_key();
    let id = hub.reserve(&root).await;
    let (creation, creation_copy) =
        copies(hub.creation(id, &certificate(&root, id, &phone, T0), &phone)).await;
    hub.send(creation).await.assert_status(StatusCode::CREATED);
    let account = Account {
        id,
        root,
        device: phone,
    };
    let laptop = device_key();
    let (enrolment, enrolment_copy) = copies(hub.signed_post(
        &format!("/identity/accounts/{}/certificates", account.hex()),
        &json!({"certificate": b64(&certificate(&account.root, account.id, &laptop, T0))}),
        &laptop,
        account.id,
    ))
    .await;
    hub.send(enrolment).await.assert_status(StatusCode::CREATED);

    // Both requests carry the time T0. The revocations are recorded one
    // second after their time windows ended, which moves the replay clock
    // there.
    hub.clock.set(T0 + 301);
    for key in [&account.device, &laptop] {
        hub.sign_out(&account, &sign_out(key, account.id, T0 + 301))
            .await
            .assert_status(StatusCode::CREATED);
    }
    assert_eq!(stored_clock(&pool).await, T0 + 301);

    // With the true time, the system time check refuses the copies first.
    let (creation_late, creation_back) = copies(creation_copy).await;
    let (enrolment_late, enrolment_back) = copies(enrolment_copy).await;
    hub.send(creation_late)
        .await
        .assert_refused(UNAUTHORIZED, "expired");
    hub.send(enrolment_late)
        .await
        .assert_refused(UNAUTHORIZED, "expired");

    // With the system time set back, they pass that check and meet the
    // recorded revocation before the replay clock.
    hub.clock.set(T0);
    hub.send(creation_back)
        .await
        .assert_refused(CONFLICT, "revoked");
    hub.send(enrolment_back)
        .await
        .assert_refused(CONFLICT, "revoked");
    assert_eq!(stored_clock(&pool).await, T0 + 301);
    assert_eq!(replay_records_of(&pool, key_id(&account.device)).await, 0);
    assert_eq!(replay_records_of(&pool, key_id(&laptop)).await, 0);
}

// POST /identity/accounts/{account}/revocations

#[sqlx::test(migrations = false)]
async fn revocation_records_r_and_stops_the_key(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let account = hub.create_account().await;
    let phone = &device_key();
    hub.add_device(&account, phone).await;

    hub.clock.advance(20);
    let envelope = revocation(&account.root, account.id, key_id(phone), T0);
    let reply = hub.revoke(&account, &envelope).await;
    let body = reply.assert_status(StatusCode::CREATED).clone();
    // The answer names the key, the kind and R, and nothing the request did
    // not carry: no certificate.
    assert_eq!(
        body,
        json!({
            "key_id": hex(key_id(phone).as_bytes()),
            "kind": "device_revocation",
            "recorded_at": T0 + 20,
        })
    );

    // R is the hub's time, not the signed time, and a second revocation of
    // the same key does not move it.
    hub.clock.advance(20);
    let later = revocation(&account.root, account.id, key_id(phone), hub.now());
    for envelope in [&envelope, &later] {
        assert_eq!(
            hub.revoke(&account, envelope)
                .await
                .assert_status(StatusCode::OK),
            &body
        );
    }

    let events = published(&hub, "identity.device_revoked").await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["signed_out"], false);

    // The revoked key's requests are refused. The other device still works
    // and sees the revocation.
    hub.read_keys(&account, phone)
        .await
        .assert_refused(UNAUTHORIZED, "wrong_signer");
    let keys = hub.read_keys(&account, &account.device).await;
    let listed = keys.assert_status(StatusCode::OK)["devices"]
        .as_array()
        .and_then(|devices| devices.iter().find(|d| d["key_id"] == body["key_id"]))
        .cloned()
        .unwrap_or_default();
    assert_eq!(listed["revoked_at"], T0 + 20);
}

#[sqlx::test(migrations = false)]
async fn revocation_counts_only_for_a_device_key_of_the_signing_account(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let account = hub.create_account().await;
    let other = hub.create_account().await;

    // The root key of one account revokes the other account's device.
    hub.revoke(
        &account,
        &revocation(&account.root, account.id, key_id(&other.device), T0),
    )
    .await
    .assert_refused(FORBIDDEN, "wrong_account");

    // A key id that no account has. Recording it would block that key.
    let unused = device_key();
    hub.revoke(
        &account,
        &revocation(&account.root, account.id, key_id(&unused), T0),
    )
    .await
    .assert_refused(FORBIDDEN, "wrong_account");

    // Nothing was recorded: no revocation, no ban on the key id.
    let revocations: i64 = sqlx::query_scalar("SELECT count(*) FROM identity.revocations")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(revocations, 0);
    hub.read_keys(&other, &other.device)
        .await
        .assert_status(StatusCode::OK);
    hub.add_device(&other, &unused).await;
}

#[sqlx::test(migrations = false)]
async fn revocation_refuses_what_section_9_1_refuses(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let account = hub.create_account().await;
    let other = hub.create_account().await;
    let laptop = device_key();
    hub.add_device(&account, &laptop).await;
    let target = key_id(&laptop);
    let good = revocation(&account.root, account.id, target, T0);

    let cases: Vec<(Vec<u8>, StatusCode, &str)> = vec![
        (vec![0; 10], BAD, "malformed"),
        (other_version(&good), BAD, "unknown_version"),
        (
            certificate(&account.root, account.id, &device_key(), T0),
            BAD,
            "wrong_structure_type",
        ),
        (
            // A device key cannot revoke: type 17 needs ML-DSA-87.
            raw_envelope(
                StructureType::DeviceRevocation,
                key_id(&account.device),
                &account.device,
                &ws_protocol::identity::DeviceRevocation::new(
                    account.id,
                    target,
                    UnixTime::from_secs(T0),
                )
                .to_payload_bytes()
                .unwrap_or_else(|err| panic!("{err}")),
            ),
            BAD,
            "unsupported_algorithm",
        ),
        (
            revocation(&other.root, account.id, target, T0),
            FORBIDDEN,
            "wrong_signer",
        ),
        (tampered(&good), FORBIDDEN, "bad_signature"),
        (
            revocation(&account.root, other.id, target, T0),
            FORBIDDEN,
            "wrong_account",
        ),
        (
            revocation(&account.root, account.id, target, T0 + 301),
            UNPROCESSABLE,
            "not_yet_valid",
        ),
        (
            revocation(&account.root, account.id, key_id(&account.device), T0),
            FORBIDDEN,
            "wrong_signer",
        ),
    ];
    for (envelope, status, code) in cases {
        hub.revoke(&account, &envelope)
            .await
            .assert_refused(status, code);
    }

    // None of that revoked anything.
    hub.read_keys(&account, &laptop)
        .await
        .assert_status(StatusCode::OK);
}

// POST /identity/accounts/{account}/sign-outs

#[sqlx::test(migrations = false)]
async fn sign_out_revokes_the_signing_key(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let account = hub.create_account().await;
    let laptop = device_key();
    hub.add_device(&account, &laptop).await;

    hub.clock.advance(30);
    // Backdated: R is still the time the hub records it.
    let envelope = sign_out(&laptop, account.id, T0 - 10_000);
    let reply = hub.sign_out(&account, &envelope).await;
    let body = reply.assert_status(StatusCode::CREATED).clone();
    assert_eq!(
        body,
        json!({
            "key_id": hex(key_id(&laptop).as_bytes()),
            "kind": "sign_out",
            "recorded_at": T0 + 30,
        })
    );

    // Again: the first record stands. A root key revocation afterwards
    // does not move R either.
    assert_eq!(
        hub.sign_out(&account, &envelope)
            .await
            .assert_status(StatusCode::OK),
        &body
    );
    let late = revocation(&account.root, account.id, key_id(&laptop), hub.now());
    assert_eq!(
        hub.revoke(&account, &late)
            .await
            .assert_status(StatusCode::OK),
        &body
    );

    let events = published(&hub, "identity.device_revoked").await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["signed_out"], true);

    hub.read_keys(&account, &laptop)
        .await
        .assert_refused(UNAUTHORIZED, "wrong_signer");
    hub.read_keys(&account, &account.device)
        .await
        .assert_status(StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn sign_out_refuses_what_section_9_2_refuses(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let account = hub.create_account().await;
    let other = hub.create_account().await;
    let good = sign_out(&account.device, account.id, T0);
    let payload = ws_protocol::identity::SignOut::new(account.id, UnixTime::from_secs(T0))
        .to_payload_bytes()
        .unwrap_or_else(|err| panic!("{err}"));

    let cases: Vec<(Vec<u8>, StatusCode, &str)> = vec![
        (vec![0; 10], BAD, "malformed"),
        (other_version(&good), BAD, "unknown_version"),
        (
            revocation(&account.root, account.id, key_id(&account.device), T0),
            BAD,
            "wrong_structure_type",
        ),
        (
            // Names the device key but carries an ML-DSA-87 signature.
            raw_envelope(
                StructureType::SignOut,
                key_id(&account.device),
                &account.root,
                &payload,
            ),
            BAD,
            "unsupported_algorithm",
        ),
        (
            // A device key of another account.
            sign_out(&other.device, account.id, T0),
            FORBIDDEN,
            "wrong_signer",
        ),
        (tampered(&good), FORBIDDEN, "bad_signature"),
        (
            sign_out(&account.device, other.id, T0),
            FORBIDDEN,
            "wrong_account",
        ),
        (
            sign_out(&account.device, account.id, T0 + 301),
            UNPROCESSABLE,
            "not_yet_valid",
        ),
    ];
    for (envelope, status, code) in cases {
        hub.sign_out(&account, &envelope)
            .await
            .assert_refused(status, code);
    }
    let unknown = Account {
        id: AccountId::from_bytes([3; 16]),
        root: root_key(),
        device: device_key(),
    };
    hub.sign_out(&unknown, &good)
        .await
        .assert_refused(NOT_FOUND, "unknown_account");

    hub.read_keys(&account, &account.device)
        .await
        .assert_status(StatusCode::OK);
    hub.read_keys(&other, &other.device)
        .await
        .assert_status(StatusCode::OK);
}

// GET /identity/accounts/{account}/keys, and signed requests in general

#[sqlx::test(migrations = false)]
async fn only_the_accounts_own_devices_read_its_keys(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let reader = hub.create_account().await;
    let target = hub.create_account().await;
    // The answer does not say whether the account exists.
    for named in [target.id, AccountId::from_bytes([5; 16])] {
        let request = hub.signed_keys_request(reader.id, &reader.device, named, T0);
        hub.send(request)
            .await
            .assert_refused(FORBIDDEN, "wrong_account");
    }

    let path = "/identity/accounts/nothex/keys";
    let header = sign(
        &reader.device,
        reader.id,
        &hub.audience,
        "GET",
        path,
        "",
        b"",
        T0,
        None,
    );
    let request = Request::get(path)
        .header("whitespace-signature", header)
        .body(Body::empty())
        .unwrap_or_else(|err| panic!("{err}"));
    hub.send(request).await.assert_refused(BAD, "malformed");
}

/// A GET of the account's keys with these signature header values.
fn keys_request(account: &Account, headers: &[&str]) -> Request<Body> {
    let mut builder = Request::get(format!("/identity/accounts/{}/keys", account.hex()));
    for value in headers {
        builder = builder.header("whitespace-signature", *value);
    }
    builder
        .body(Body::empty())
        .unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn signature_header_refusals_follow_section_10_5(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let account = hub.create_account().await;
    let good = hub
        .signed_keys_request(account.id, &account.device, account.id, T0)
        .headers()["whitespace-signature"]
        .to_str()
        .unwrap_or_default()
        .to_owned();
    let block = unb64(&good);
    let with_block = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut bytes = block.clone();
        change(&mut bytes);
        b64(&bytes)
    };
    let too_long = "A".repeat(8193);
    let padded = format!("{good}=");
    let version_2 = with_block(&|b| b[0] = 2);
    let short = with_block(&|b| b.truncate(72));
    let no_signature = with_block(&|b| b.truncate(73));
    let unknown_tag = with_block(&|b| b[73] = 0x99);
    let wrong_length = with_block(&|b| {
        b.pop();
    });

    let cases: Vec<(Vec<&str>, StatusCode, &str)> = vec![
        (vec![], UNAUTHORIZED, "missing_signature"),
        (vec![&good, &good], BAD, "malformed"),
        (vec![&too_long], BAD, "over_limit"),
        (vec![&padded], BAD, "malformed"),
        (vec![&short], BAD, "malformed"),
        (vec![&version_2], BAD, "unknown_version"),
        (vec![&no_signature], BAD, "malformed"),
        (vec![&wrong_length], BAD, "malformed"),
        (vec![&unknown_tag], BAD, "unsupported_algorithm"),
    ];
    for (headers, status, code) in cases {
        hub.send(keys_request(&account, &headers))
            .await
            .assert_refused(status, code);
    }
}

#[sqlx::test(migrations = false)]
async fn request_verification_refusals_follow_section_10_6(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let account = hub.create_account().await;
    let other = hub.create_account().await;
    let path = format!("/identity/accounts/{}/keys", account.hex());
    let get = |header: String, uri: &str| -> Request<Body> {
        Request::get(uri)
            .header("whitespace-signature", header)
            .body(Body::empty())
            .unwrap_or_else(|err| panic!("{err}"))
    };
    let signed = |device: &SigningKey,
                  account: AccountId,
                  audience: &ws_protocol::identity::Audience,
                  query: &str,
                  body: &[u8],
                  time: u64|
     -> String {
        sign(
            device, account, audience, "GET", &path, query, body, time, None,
        )
    };

    // A key the hub does not know, and a known key claiming another account.
    let stranger = device_key();
    let cases = [
        (
            signed(&stranger, account.id, &hub.audience, "", b"", T0),
            path.clone(),
            "wrong_signer",
        ),
        (
            signed(&other.device, account.id, &hub.audience, "", b"", T0),
            path.clone(),
            "wrong_signer",
        ),
        (
            // For another service.
            signed(
                &account.device,
                account.id,
                &ws_protocol::identity::Audience::from_bytes([1; 32]),
                "",
                b"",
                T0,
            ),
            path.clone(),
            "bad_signature",
        ),
        (
            // Signed with a query and a body the request does not carry.
            signed(&account.device, account.id, &hub.audience, "a=1", b"", T0),
            path.clone(),
            "bad_signature",
        ),
        (
            signed(&account.device, account.id, &hub.audience, "", b"{}", T0),
            path.clone(),
            "bad_signature",
        ),
        (
            signed(
                &account.device,
                account.id,
                &hub.audience,
                "",
                b"",
                T0 + 301,
            ),
            path.clone(),
            "not_yet_valid",
        ),
        (
            signed(
                &account.device,
                account.id,
                &hub.audience,
                "",
                b"",
                T0 - 301,
            ),
            path.clone(),
            "expired",
        ),
        (
            // A query that breaks the canonical form.
            signed(&account.device, account.id, &hub.audience, "", b"", T0),
            format!("{path}?a=%zz"),
            "malformed",
        ),
    ];
    for (header, uri, code) in cases {
        let status = if code == "malformed" {
            BAD
        } else {
            UNAUTHORIZED
        };
        hub.send(get(header, &uri))
            .await
            .assert_refused(status, code);
    }

    // The edges of the clock skew are accepted.
    for time in [T0 - 300, T0 + 300] {
        hub.send(get(
            signed(&account.device, account.id, &hub.audience, "", b"", time),
            &path,
        ))
        .await
        .assert_status(StatusCode::OK);
    }

    // A query is signed in canonical form: order and escapes may change.
    let header = signed(
        &account.device,
        account.id,
        &hub.audience,
        "b=2&a=x+y",
        b"",
        T0,
    );
    hub.send(get(header, &format!("{path}?a=x%20y&b=2")))
        .await
        .assert_status(StatusCode::OK);

    // The same request twice.
    let header = signed(&account.device, account.id, &hub.audience, "", b"", T0);
    hub.send(get(header.clone(), &path))
        .await
        .assert_status(StatusCode::OK);
    hub.send(get(header, &path))
        .await
        .assert_refused(UNAUTHORIZED, "replayed");
}

#[sqlx::test(migrations = false)]
async fn routes_that_need_no_signature_ignore_the_header(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let root = root_key();
    let request = Request::post("/identity/reservations")
        .header("whitespace-signature", "garbage")
        .body(Body::from(
            json!({"root_key": b64(root.verifying_key().as_bytes())}).to_string(),
        ))
        .unwrap_or_else(|err| panic!("{err}"));
    hub.send(request).await.assert_status(StatusCode::CREATED);
}

// POST /identity/accounts/{account}/root-key-changes

/// The key ids that `values` hold as `member`, sorted.
fn ids_in(values: &[Value], member: &str) -> Vec<String> {
    let ids = values
        .iter()
        .map(|v| v[member].as_str().unwrap_or_default());
    let mut ids: Vec<String> = ids.map(str::to_owned).collect();
    ids.sort();
    ids
}

/// The key ids of `keys`, sorted.
fn ids_of(keys: &[&SigningKey]) -> Vec<String> {
    let mut ids: Vec<String> = keys.iter().map(|k| hex(key_id(k).as_bytes())).collect();
    ids.sort();
    ids
}

#[sqlx::test(migrations = false)]
async fn a_root_key_change_ends_the_old_root_key_and_the_devices_it_does_not_keep(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let old = hub.create_account().await;
    let [phone, signed_out, laptop, tablet] = [(); 4].map(|()| device_key());
    for device in [&phone, &signed_out, &laptop, &tablet] {
        hub.add_device(&old, device).await;
    }
    hub.sign_out(&old, &sign_out(&signed_out, old.id, T0))
        .await
        .assert_status(StatusCode::CREATED);
    // Signed by an ended device before the change, and arrives after it.
    let late = hub.signed_keys_request(old.id, &laptop, old.id, T0);

    hub.clock.advance(10);
    let new = Account {
        id: old.id,
        root: root_key(),
        device: device_key(),
    };
    let kept = [&old.device, &phone];
    let first = hub.root_key_change(&old, &new.root, None, &kept, &[&signed_out, &laptop]);
    let reply = hub.change_root_key(&old, &first, &old.device).await;
    let receipt = json!({"recorded_at": T0 + 10});
    assert_eq!(reply.assert_status(StatusCode::CREATED), &receipt);

    // The kept device still signs, and sees the kept ones only.
    let keys = hub.read_keys(&old, &phone).await;
    let devices = keys.assert_status(StatusCode::OK)["devices"].as_array();
    let listed = devices.map(|devices| ids_in(devices, "key_id"));
    assert_eq!(listed, Some(ids_of(&kept)));
    let gone = hub.send(late).await;
    gone.assert_refused(UNAUTHORIZED, "wrong_signer");

    // Only the new root key counts. What it revokes again keeps R.
    let again = |root| revocation(root, old.id, key_id(&laptop), hub.now());
    hub.revoke(&old, &again(&old.root))
        .await
        .assert_refused(FORBIDDEN, "wrong_signer");
    let revoked = hub.revoke(&old, &again(&new.root)).await;
    assert_eq!(
        revoked.assert_status(StatusCode::OK),
        &json!({
            "key_id": hex(key_id(&laptop).as_bytes()),
            "kind": "root_key_change",
            "recorded_at": T0 + 10,
        })
    );

    // A repeat after a lost answer, when a later change is recorded too.
    hub.clock.advance(10);
    let second = hub.root_key_change(&new, &root_key(), Some(&first), &kept, &[]);
    let reply = hub.change_root_key(&old, &second, &old.device).await;
    reply.assert_status(StatusCode::CREATED);
    let reply = hub.change_root_key(&old, &first, &old.device).await;
    assert_eq!(reply.assert_status(StatusCode::OK), &receipt);

    // One event for each key a change ended, and one for each change, with
    // the device that asked, which gets no push. The other four are of the
    // enrolments.
    let changed = published(&hub, "identity.account_keys_changed").await;
    let asked = [
        &phone,
        &signed_out,
        &laptop,
        &tablet,
        &old.device,
        &old.device,
    ];
    assert_eq!(ids_in(&changed, "device_key_id"), ids_of(&asked));
    let revoked = published(&hub, "identity.device_revoked").await;
    let ended = [&signed_out, &laptop, &tablet];
    assert_eq!(ids_in(&revoked, "device_key_id"), ids_of(&ended));
}

#[sqlx::test(migrations = false)]
async fn a_root_key_change_refuses_what_section_9_6_refuses(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let mut account = hub.create_account().await;
    let other = hub.create_account().await;
    let [new, revoked, stranger] = [(); 3].map(|()| device_key());
    hub.add_device(&account, &new).await;
    hub.add_device(&account, &revoked).await;
    hub.sign_out(&account, &sign_out(&revoked, account.id, T0))
        .await
        .assert_status(StatusCode::CREATED);
    let root = root_key();
    let device = &account.device;
    let change = |previous, kept: &[&_], ended: &[&_]| {
        hub.root_key_change(&account, &root, previous, kept, ended)
    };
    let good = change(None, &[device], &[]);
    let foreign = hub.root_key_change(&other, &root, None, &[device], &[]);
    for (code, status, envelope) in [
        ("malformed", BAD, vec![1]),
        ("wrong_signer", FORBIDDEN, foreign),
    ] {
        let reply = hub.change_root_key(&account, &envelope, device).await;
        reply.assert_refused(status, code);
    }
    // The change before, the devices that go on and those that end.
    let cases: [(_, _, Option<&[u8]>, &[&_], &[&_]); 4] = [
        ("broken_chain", CONFLICT, Some(&[1]), &[device], &[]),
        ("wrong_signer", FORBIDDEN, None, &[&new], &[device]),
        ("wrong_account", FORBIDDEN, None, &[device], &[&stranger]),
        ("revoked", CONFLICT, None, &[device, &revoked], &[]),
    ];
    for (code, status, previous, kept, ended) in cases {
        let envelope = change(previous, kept, ended);
        let reply = hub.change_root_key(&account, &envelope, device).await;
        reply.assert_refused(status, code);
    }
    // A new device, refused also while another transaction holds the account.
    let mut held = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT 1 FROM identity.accounts FOR UPDATE")
        .execute(&mut *held)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let envelope = change(None, &[&new], &[]);
    let refused = hub.change_root_key(&account, &envelope, &new);
    let refused = tokio::time::timeout(WAIT_LIMIT, refused).await;
    let refused = refused.unwrap_or_else(|_| panic!("the change waits for the account"));
    refused.assert_refused(FORBIDDEN, "device_too_new");
    drop(held);
    let path = format!("/identity/accounts/{}/root-key-changes", account.hex());
    let body = json!({"change": b64(&good)});
    hub.send(hub.signed_post(&path, &body, &other.device, other.id))
        .await
        .assert_refused(FORBIDDEN, "wrong_account");

    // A day and the skew after it was signed, and no longer.
    let latest = T0 + 86_400 + 300;
    hub.clock.set(latest + 1);
    let late = hub.change_root_key(&account, &good, device).await;
    late.assert_refused(UNPROCESSABLE, "expired");
    let good = change(None, &[device], &[]);
    hub.clock.set(latest + 1 + 86_400 + 300);
    let recorded = hub.change_root_key(&account, &good, device).await;
    recorded.assert_status(StatusCode::CREATED);

    // The next change follows it and brings a root key of its own.
    let first_root = std::mem::replace(&mut account.root, root);
    let next = |root: &_, previous| hub.root_key_change(&account, root, previous, &[device], &[]);
    for (code, envelope) in [
        ("broken_chain", next(&root_key(), None)),
        ("root_key_in_use", next(&first_root, Some(&good))),
        ("root_key_in_use", next(&other.root, Some(&good))),
    ] {
        let reply = hub.change_root_key(&account, &envelope, device).await;
        reply.assert_refused(CONFLICT, code);
    }
    // 31 more, each a copy of it, so that the last one is named alike.
    sqlx::query(
        "INSERT INTO identity.root_key_changes
         SELECT account, n, envelope, hash, recorded_at, sha256(n::text::bytea)
         FROM identity.root_key_changes, generate_series(2, 32) n WHERE account = $1",
    )
    .bind(&account.id.as_bytes()[..])
    .execute(&hub.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let envelope = next(&root_key(), Some(&good));
    let reply = hub.change_root_key(&account, &envelope, device).await;
    reply.assert_refused(BAD, "over_limit");
}

/// 3360 is what a thief can add in the 14 days in which their devices are new.
#[sqlx::test(migrations = false)]
async fn a_root_key_change_ends_every_device_a_thief_can_add(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let account = hub.create_account().await;
    sqlx::query(
        "INSERT INTO identity.device_keys
         SELECT sha256(n::text::bytea), $1, '\\x42', '\\x43', $2, NULL
         FROM generate_series(1, 3359) n",
    )
    .bind(&account.id.as_bytes()[..])
    .bind(i64::try_from(T0).unwrap_or_default())
    .execute(&hub.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let change = hub.root_key_change(&account, &root_key(), None, &[&account.device], &[]);
    let reply = hub
        .change_root_key(&account, &change, &account.device)
        .await;
    reply.assert_status(StatusCode::CREATED);
    let keys = hub.read_keys(&account, &account.device).await;
    let devices = &keys.assert_status(StatusCode::OK)["devices"];
    assert_eq!(devices.as_array().map(Vec::len), Some(1));
    let ended = published(&hub, "identity.device_revoked").await;
    assert_eq!(ended.len(), 3359);
}

#[sqlx::test(migrations = false)]
async fn the_list_of_keys_comes_in_pages_without_those_a_change_ended(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let account = hub.create_account().await;
    let other = hub.create_account().await;
    // 1025 more keys, two in each second, all revoked, so that every member
    // has a value.
    for query in [
        "INSERT INTO identity.device_keys
         SELECT sha256(n::text::bytea), $1, '\\x42', '\\x43', $2 + n / 2, NULL
         FROM generate_series(1, 1025) n",
        "INSERT INTO identity.revocations (key_id, kind, envelope, recorded_at)
         SELECT key_id, 'sign_out', '\\x44', $2 FROM identity.device_keys
         WHERE account = $1 AND certificate = '\\x43'",
    ] {
        sqlx::query(query)
            .bind(&account.id.as_bytes()[..])
            .bind(i64::try_from(T0).unwrap_or_default())
            .execute(&hub.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
    let recorded: Vec<String> = sqlx::query_scalar(
        "SELECT encode(key_id, 'hex') FROM identity.device_keys WHERE account = $1
         ORDER BY recorded_at, key_id",
    )
    .bind(&account.id.as_bytes()[..])
    .fetch_all(&hub.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    // A root key change ends the last key of the first page and one of the
    // second.
    let end = async |key: &str| {
        sqlx::query(
            "UPDATE identity.device_keys SET left_out = false WHERE key_id = decode($1, 'hex')",
        )
        .bind(key)
        .execute(&hub.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    };
    let read = async |query: &str| {
        let path = format!("/identity/accounts/{}/keys", account.hex());
        let (device, now) = (&account.device, hub.now());
        let signature = sign(
            device,
            account.id,
            &hub.audience,
            "GET",
            &path,
            query,
            b"",
            now,
            None,
        );
        let request =
            Request::get(format!("{path}?{query}")).header("whitespace-signature", signature);
        let request = request.body(Body::empty());
        hub.send(request.unwrap_or_else(|err| panic!("{err}")))
            .await
    };
    let ids = |page: &Reply| -> Vec<String> {
        let devices = page.assert_status(StatusCode::OK)["devices"].as_array();
        let ids = devices.into_iter().flatten().map(|d| d["key_id"].as_str());
        ids.map(|id| id.unwrap_or_default().to_owned()).collect()
    };

    let first = read("").await;
    assert_eq!(ids(&first), recorded[..1024]);
    assert!(first.body.to_string().len() < 200_000);
    assert_eq!(first.body["next_cursor"], recorded[1023]);
    end(&recorded[1023]).await;
    end(&recorded[1024]).await;
    let second = read(&format!("cursor={}", recorded[1023])).await;
    assert_eq!(ids(&second), recorded[1025..]);
    assert_eq!(second.body["next_cursor"], json!(null));
    // Without them, all others fit on one page.
    let left = [&recorded[..1023], &recorded[1025..]].concat();
    let only = read("").await;
    assert_eq!(ids(&only), left);
    assert_eq!(only.body["next_cursor"], json!(null));

    let stranger = hex(key_id(&other.device).as_bytes());
    for cursor in ["cursor=x".to_owned(), format!("cursor={stranger}")] {
        read(&cursor)
            .await
            .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    }
}

/// Reserves an account for `root` with the code `typed`.
async fn reserve_with(hub: &Hub, root: &SigningKey, typed: &str) -> Reply {
    let root_key = b64(root.verifying_key().as_bytes());
    let body = json!({"root_key": root_key, "invitation": typed});
    hub.post("/identity/reservations", body).await
}

#[sqlx::test(migrations = false)]
async fn a_new_account_needs_what_the_operator_set_and_a_new_device_never_does(pool: PgPool) {
    let open = Hub::start(pool).await;
    let account = open.create_account().await;
    for (sign_up, says, code) in [
        (SignUp::Everybody, "everybody", Value::Null),
        (SignUp::Invited, "invited", json!("invitation_unknown")),
        (SignUp::Nobody, "nobody", json!("sign_up_closed")),
    ] {
        let hub = open.open_to(sign_up);
        let asked = Request::get("/identity/sign-up").body(Body::empty());
        let view = hub.send(asked.unwrap_or_else(|err| panic!("{err}"))).await;
        assert_eq!(view.body, json!({"sign_up": says}));
        let reply = reserve_with(&hub, &root_key(), "0000-0000-0000").await;
        assert_eq!(reply.body["code"], code, "{says}");
        hub.add_device(&account, &device_key()).await;
    }
}

#[sqlx::test(migrations = false)]
async fn an_account_spends_one_use_of_its_invitation_and_a_retry_none(pool: PgPool) {
    let open = Hub::start(pool.clone()).await;
    // Stores the test's time, which `invite` then counts from.
    open.reserve(&root_key()).await;
    let hub = open.open_to(SignUp::Invited);
    let invite = async |uses| {
        let uses = NonZeroU16::new(uses).unwrap_or(NonZeroU16::MIN);
        let code = ws_identity::invite(&pool, uses, NonZeroU16::MIN).await;
        code.unwrap_or_else(|err| panic!("{err}"))
    };
    let code = invite(2).await;
    let mut people = Vec::new();
    for _ in 0..3 {
        let (root, device) = (root_key(), device_key());
        let reply = reserve_with(&hub, &root, &code).await;
        let id = account_of(reply.assert_status(StatusCode::CREATED));
        people.push((id, certificate(&root, id, &device, T0), device));
    }
    let mut answers = Vec::new();
    for (id, certificate, device) in &people {
        // The answer is lost, and the same creation comes again.
        for _ in 0..2 {
            let reply = hub.complete(*id, certificate, device).await;
            answers.push((reply.status.as_u16(), reply.body["code"].clone()));
        }
    }
    let [created, again] = [201, 200].map(|status| (status, Value::Null));
    let used_up = (403, json!("invitation_over"));
    // That refusal closed the reservation.
    let closed = (404, json!("unknown_account"));
    let expected = [&created, &again, &created, &again, &used_up, &closed];
    assert!(answers.iter().eq(expected), "{answers:?}");

    let late = invite(5).await;
    let in_time = reserve_with(&hub, &root_key(), &late).await;
    in_time.assert_status(StatusCode::CREATED);
    let end: i64 = sqlx::query_scalar("SELECT max(ends_at) FROM identity.invitations")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    for (case, code, now) in [("used up", &code, T0), ("late", &late, end.unsigned_abs())] {
        hub.clock.set(now);
        let reply = reserve_with(&hub, &root_key(), code).await;
        assert_eq!(reply.body["code"], "invitation_over", "{case}");
    }
    // Both are forgotten 30 days after their end, which for the used one was
    // its last use, a day before the other's.
    let (unknown, over) = ("invitation_unknown", "invitation_over");
    let forgotten = end.unsigned_abs() + 30 * 86_400 + 1;
    for (now, answers) in [
        (forgotten - 86_400, [unknown, over]),
        (forgotten, [unknown, unknown]),
    ] {
        hub.clock.set(now);
        open.reserve(&root_key()).await;
        for (code, answer) in [&code, &late].into_iter().zip(answers) {
            let reply = reserve_with(&hub, &root_key(), code).await;
            assert_eq!(reply.body["code"], answer, "{now}");
        }
    }
}

// PUT and GET /identity/backup-key

/// The statement of the current root key with the highest number holds, and
/// one of a new root key follows any of the old one.
#[sqlx::test(migrations = false)]
async fn an_older_backup_key_never_takes_the_place_of_a_newer_one(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let mut account = hub.create_account().await;
    let other = hub.create_account().await;
    assert_eq!(hub.read_backup_key(&account).await, Value::Null);
    let foreign = hub.backup_key(&account, &other.root, 1);
    let reply = hub.put_backup_key(&account, &foreign).await;
    reply.assert_refused(FORBIDDEN, "wrong_signer");

    let first = hub.backup_key(&account, &account.root, 1);
    hub.clock.set(T0 + 1);
    let same_number = hub.backup_key(&account, &account.root, 1);
    let third = hub.backup_key(&account, &account.root, 3);
    let second = hub.backup_key(&account, &account.root, 2);
    // A repeat is the answer that got lost.
    for (envelope, taken) in [
        (&first, true),
        (&first, true),
        (&same_number, false),
        (&third, true),
        (&second, false),
        (&first, false),
    ] {
        let reply = hub.put_backup_key(&account, envelope).await;
        if taken {
            reply.assert_status(StatusCode::NO_CONTENT);
        } else {
            reply.assert_refused(CONFLICT, "broken_chain");
        }
    }
    assert_eq!(hub.read_backup_key(&account).await, b64(&third));

    let new_root = root_key();
    let change = hub.root_key_change(&account, &new_root, None, &[&account.device], &[]);
    let changed = hub.change_root_key(&account, &change, &account.device);
    changed.await.assert_status(StatusCode::CREATED);
    let late = hub.backup_key(&account, &account.root, 4);
    account.root = new_root;
    let reply = hub.put_backup_key(&account, &late).await;
    reply.assert_refused(FORBIDDEN, "wrong_signer");
    assert_eq!(hub.read_backup_key(&account).await, b64(&third));
    let replaced = hub.backup_key(&account, &account.root, 1);
    let reply = hub.put_backup_key(&account, &replaced).await;
    reply.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(hub.read_backup_key(&account).await, b64(&replaced));
    assert_eq!(hub.read_backup_key(&other).await, Value::Null);
}
