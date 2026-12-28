//! Account deletion and the account export through the routes: section
//! 9.5 of the identity protocol and the identity section of the bundle.

use crate::common;

use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::{AppState, Dispatcher, DispatcherConfig, ModuleRegistry};
use ws_identity::Identity;
use ws_protocol::StructureType;
use ws_protocol::identity::{Audience, EarlierBackups, backup_key_pair};
use ws_protocol::limits::NEW_DEVICE_SECS;

/// Works off the outbox once, so that a finished erasure is finished.
async fn run_outbox(pool: &PgPool) {
    let mut registry = ModuleRegistry::new();
    registry
        .register(Identity::new())
        .unwrap_or_else(|err| panic!("{err}"));
    let dispatcher = Dispatcher::new(
        AppState::new(pool.clone()),
        &registry,
        DispatcherConfig::default(),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    dispatcher
        .run_until_idle()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
}

async fn count(pool: &PgPool, sql: &'static str, bytes: &[u8]) -> i64 {
    sqlx::query_scalar(sql)
        .bind(bytes)
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn a_deletion_removes_the_account_and_refuses_everything_after(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let mut account = hub.create_account().await;
    let second = device_key();
    hub.add_device(&account, &second).await;
    hub.revoke(
        &account,
        &revocation(&account.root, account.id, key_id(&second), hub.now()),
    )
    .await
    .assert_status(StatusCode::CREATED);
    hub.read_keys(&account, &account.device)
        .await
        .assert_status(StatusCode::OK);
    let other = hub.create_account().await;
    let backup_key = hub.backup_key(&account, &account.root, 1);
    hub.put_backup_key(&account, &backup_key)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let new_root = root_key();
    let change = hub.root_key_change(&account, &new_root, None, &[&account.device], &[]);
    let pair = backup_key_pair(&account.root).unwrap();
    let earlier = EarlierBackups::seal(account.id, &new_root, &[pair]).unwrap();
    let path = format!("/identity/accounts/{}/root-key-changes", account.hex());
    let body = json!({"change": b64(&change), "earlier_backups": b64(earlier.as_bytes())});
    let changed = hub.send(hub.signed_post(&path, &body, &account.device, account.id));
    changed.await.assert_status(StatusCode::CREATED);
    account.root = new_root;

    hub.put_first_opener(&account).await;
    hub.ask_for_opener(&account).await;
    hub.add_paused_device(&account).await;

    let reply = hub.delete_account(&account).await;
    let body = reply.assert_status(StatusCode::ACCEPTED);
    assert_eq!(
        body,
        &json!({"account": account.hex(), "deleted_at": hub.now(), "complete": false})
    );

    // No request of its keys is accepted, and no key is added.
    hub.read_keys(&account, &account.device)
        .await
        .assert_refused(StatusCode::UNAUTHORIZED, "wrong_signer");
    let third = device_key();
    hub.add_certificate(
        &account,
        &certificate(&account.root, account.id, &third, hub.now()),
        &third,
    )
    .await
    .assert_refused(StatusCode::GONE, "account_deleted");
    hub.sign_out(&account, &sign_out(&account.device, account.id, hub.now()))
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");

    // Only the account id, the deletion and the bare key ids stay.
    let id = &account.id.as_bytes()[..];
    for sql in [
        "SELECT count(*) FROM identity.accounts WHERE account = $1",
        "SELECT count(*) FROM identity.device_keys WHERE account = $1",
        "SELECT count(*) FROM identity.root_key_changes WHERE account = $1",
        "SELECT count(*) FROM identity.backup_keys WHERE account = $1",
        "SELECT count(*) FROM identity.earlier_backups WHERE account = $1",
        "SELECT count(*) FROM identity.openers WHERE account = $1",
        "SELECT count(*) FROM identity.opener_lists WHERE account = $1",
        "SELECT count(*) FROM identity.opener_requests WHERE account = $1",
        "SELECT count(*) FROM identity.waiting_revocations WHERE $1 IS NOT NULL",
        "SELECT count(*) FROM identity.reservations WHERE account = $1",
        "SELECT count(*) FROM identity.account_ids WHERE account = $1 AND issued_at IS NOT NULL",
    ] {
        assert_eq!(count(&pool, sql, id).await, 0, "{sql}");
    }
    for key in [key_id(&account.device), key_id(&second)] {
        let key = &key.as_bytes()[..];
        for sql in [
            "SELECT count(*) FROM identity.revocations WHERE key_id = $1",
            "SELECT count(*) FROM identity.replay_records WHERE key_id = $1",
        ] {
            assert_eq!(count(&pool, sql, key).await, 0, "{sql}");
        }
        assert_eq!(
            count(
                &pool,
                "SELECT count(*) FROM identity.retired_keys WHERE key_id = $1",
                key
            )
            .await,
            1
        );
    }
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM identity.account_ids WHERE account = $1",
            id
        )
        .await,
        1,
        "the id is never assigned again"
    );
    // The other account keeps everything.
    hub.read_keys(&other, &other.device)
        .await
        .assert_status(StatusCode::OK);

    // The erasure finishes once the outbox is worked off.
    let status_path = format!("/identity/accounts/{}/deletion", account.hex());
    let status = hub.send(get_request(&status_path)).await;
    assert_eq!(status.assert_status(StatusCode::OK)["complete"], false);
    run_outbox(&pool).await;
    let status = hub.send(get_request(&status_path)).await;
    assert_eq!(
        status.assert_status(StatusCode::OK),
        &json!({"account": account.hex(), "deleted_at": T0, "complete": true})
    );

    // The hub knows none of its keys any more, so a retry reads the status.
    hub.delete_account(&account)
        .await
        .assert_refused(StatusCode::UNAUTHORIZED, "wrong_signer");
    hub.send(get_request(&format!(
        "/identity/accounts/{}/deletion",
        other.hex()
    )))
    .await
    .assert_refused(StatusCode::NOT_FOUND, "not_deleted");
}

#[sqlx::test(migrations = false)]
async fn a_key_of_a_deleted_account_is_never_certified_again(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let deleted = hub.create_account().await;
    hub.delete_account(&deleted)
        .await
        .assert_status(StatusCode::ACCEPTED);

    // Not for an existing account ...
    let other = hub.create_account().await;
    let reply = hub
        .add_certificate(
            &other,
            &certificate(&other.root, other.id, &deleted.device, hub.now()),
            &deleted.device,
        )
        .await;
    reply.assert_refused(StatusCode::CONFLICT, "revoked");
    // ... and not for a new one.
    let root = root_key();
    let id = hub.reserve(&root).await;
    hub.complete(
        id,
        &certificate(&root, id, &deleted.device, hub.now()),
        &deleted.device,
    )
    .await
    .assert_refused(StatusCode::CONFLICT, "revoked");
    // The reservation stays open for another key.
    let fresh = device_key();
    hub.complete(id, &certificate(&root, id, &fresh, hub.now()), &fresh)
        .await
        .assert_status(StatusCode::CREATED);
}

#[sqlx::test(migrations = false)]
async fn only_a_valid_deletion_by_the_root_key_for_this_hub_is_recorded(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let account = hub.create_account().await;
    let elsewhere = Audience::of(root_key().verifying_key());
    let cases: Vec<(Vec<u8>, StatusCode, &str)> = vec![
        (
            deletion(&account.root, account.id, &elsewhere, T0),
            StatusCode::FORBIDDEN,
            "wrong_audience",
        ),
        (
            deletion(&root_key(), account.id, &hub.audience, T0),
            StatusCode::FORBIDDEN,
            "wrong_signer",
        ),
        (
            deletion(
                &account.root,
                hub.create_account().await.id,
                &hub.audience,
                T0,
            ),
            StatusCode::FORBIDDEN,
            "wrong_account",
        ),
        (
            raw_envelope(
                StructureType::AccountDeletion,
                key_id(&account.device),
                &account.device,
                &deletion_payload(&account, &hub.audience, T0),
            ),
            StatusCode::BAD_REQUEST,
            "unsupported_algorithm",
        ),
        (
            revocation(&account.root, account.id, key_id(&account.device), T0),
            StatusCode::BAD_REQUEST,
            "wrong_structure_type",
        ),
        (
            deletion(&account.root, account.id, &hub.audience, T0 + 301),
            StatusCode::UNPROCESSABLE_ENTITY,
            "not_yet_valid",
        ),
        (
            deletion(&account.root, account.id, &hub.audience, T0 - 301),
            StatusCode::UNPROCESSABLE_ENTITY,
            "expired",
        ),
    ];
    for (envelope, status, code) in cases {
        hub.delete(&account, &envelope)
            .await
            .assert_refused(status, code);
        hub.read_keys(&account, &account.device)
            .await
            .assert_status(StatusCode::OK);
    }
    // The root key signed it, and the device that sends it is new.
    let new = device_key();
    hub.add_device(&account, &new).await;
    let valid = deletion(&account.root, account.id, &hub.audience, T0);
    hub.send(hub.deletion_request(&account, &valid, &new))
        .await
        .assert_refused(StatusCode::FORBIDDEN, "device_too_new");
    // The device that sends it is not new, and of another account.
    let other = hub.create_account().await;
    let path = format!("/identity/accounts/{}/deletion", account.hex());
    let body = json!({"deletion": b64(&valid)});
    hub.send(hub.signed_post(&path, &body, &other.device, other.id))
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_account");
    let recorded: i64 = sqlx::query_scalar("SELECT count(*) FROM identity.deleted_accounts")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(recorded, 0, "no refused deletion recorded anything");

    // Once the device is not new, and exactly 300 seconds old by the system
    // clock, it is valid.
    hub.clock.advance(NEW_DEVICE_SECS);
    let valid = deletion(&account.root, account.id, &hub.audience, hub.now() - 300);
    hub.send(hub.deletion_request(&account, &valid, &new))
        .await
        .assert_status(StatusCode::ACCEPTED);
}

#[sqlx::test(migrations = false)]
async fn the_hub_clock_decides_expiry_when_it_is_ahead(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let account = hub.create_account().await;
    let envelope = deletion(&account.root, account.id, &hub.audience, T0);
    // By the system clock the deletion verifies. The hub clock stored a later
    // reading before, and the step that records the deletion compares with it.
    hub.clock.advance(150);
    let set_clock = |value: u64| {
        let pool = pool.clone();
        async move {
            sqlx::query("UPDATE identity.clock SET value = $1")
                .bind(i64::try_from(value).unwrap_or_default())
                .execute(&pool)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
    };
    set_clock(T0 + 301).await;
    hub.delete(&account, &envelope)
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "expired");
    assert_eq!(stored_clock(&pool).await, T0 + 301);
    set_clock(T0 + 300).await;
    hub.read_keys(&account, &account.device)
        .await
        .assert_status(StatusCode::OK);
    let reply = hub.delete(&account, &envelope).await;
    assert_eq!(
        reply.assert_status(StatusCode::ACCEPTED)["deleted_at"],
        T0 + 300
    );
}

fn deletion_payload(account: &Account, audience: &Audience, at: u64) -> Vec<u8> {
    ws_protocol::identity::AccountDeletion::new(
        account.id,
        *audience,
        ws_protocol::UnixTime::from_secs(at),
    )
    .to_payload_bytes()
    .unwrap_or_else(|err| panic!("{err}"))
}

fn get_request(path: &str) -> axum::http::Request<axum::body::Body> {
    axum::http::Request::get(path)
        .body(axum::body::Body::empty())
        .unwrap_or_else(|err| panic!("{err}"))
}

// The export.

#[sqlx::test(migrations = false)]
async fn the_export_holds_every_key_record_of_the_account(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let mut account = hub.create_account().await;
    let (second, ended) = (device_key(), device_key());
    hub.add_device(&account, &second).await;
    hub.add_device(&account, &ended).await;
    let revoked = hub
        .revoke(
            &account,
            &revocation(&account.root, account.id, key_id(&second), hub.now()),
        )
        .await;
    revoked.assert_status(StatusCode::CREATED);
    let new_root = root_key();
    let change = hub.root_key_change(&account, &new_root, None, &[&account.device], &[]);
    let changed = hub.change_root_key(&account, &change, &account.device);
    changed.await.assert_status(StatusCode::CREATED);
    account.root = new_root;
    let backup_key = hub.backup_key(&account, &account.root, 1);
    let put = hub.put_backup_key(&account, &backup_key).await;
    put.assert_status(StatusCode::NO_CONTENT);
    let openers = hub.put_first_opener(&account).await;
    let asked = hub.ask_for_opener(&account).await;
    let (paused, waiting) = hub.add_paused_device(&account).await;
    // Enough requests that the replay records take more than one page.
    for _ in 0..99 {
        hub.read_keys(&account, &account.device)
            .await
            .assert_status(StatusCode::OK);
    }
    let other = hub.create_account().await;

    let (request, recipient) = hub.begin_export(account.id, &account.device, account.id);
    let (status, headers, sealed, failed) = hub.send_stream(request).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!failed);
    assert_eq!(
        headers.get("content-type").map(|v| v.as_bytes()),
        Some(&b"application/vnd.whitespace.sealed-export"[..])
    );
    assert_eq!(
        headers.get("cache-control").map(|v| v.as_bytes()),
        Some(&b"no-store"[..])
    );
    // What a network observer sees holds nothing of the bundle.
    let wire = String::from_utf8_lossy(&sealed);
    for needle in [
        account.hex(),
        b64(account.root.verifying_key().as_bytes())[..40].to_owned(),
        "whitespace-account-export".to_owned(),
        "replay_record".to_owned(),
    ] {
        assert!(!wire.contains(&needle), "{needle}");
    }
    let body = hub
        .open_export(&recipient, &sealed)
        .unwrap_or_else(|err| panic!("{err}"));
    // A changed byte anywhere in the chunks fails authentication.
    let mut changed = sealed.clone();
    let at = changed.len() - 20;
    changed[at] ^= 1;
    assert_eq!(
        hub.open_export(&recipient, &changed),
        Err(ws_protocol::identity::ExportOpenError::Tampered)
    );
    let lines = json_lines(&body);
    let header = &lines[0];
    assert_eq!(
        header,
        &json!({
            "type": "header",
            "format": "whitespace-account-export",
            "version": 1,
            "account": account.hex(),
            "hub": hex(hub.audience.as_bytes()),
            "exported_at": hub.now(),
            "sections": ["identity"],
        })
    );
    let records: Vec<&Value> = lines[1..lines.len() - 1].iter().collect();
    assert_eq!(
        lines.last(),
        Some(&json!({"type": "end", "records": records.len()}))
    );
    let of_kind = |kind: &str| -> Vec<&Value> {
        records
            .iter()
            .copied()
            .filter(|r| r["kind"] == kind)
            .collect()
    };
    assert!(
        records
            .iter()
            .all(|r| r["type"] == "record" && r["section"] == "identity")
    );
    let accounts = of_kind("account");
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0]["data"]["account"], account.hex());
    assert_eq!(
        accounts[0]["data"]["root_key"],
        b64(account.root.verifying_key().as_bytes())
    );
    assert_eq!(accounts[0]["data"]["id_issued_at"], T0);
    let devices = of_kind("device");
    assert_eq!(devices.len(), 5);
    let member_of = |key: &_, member: &str| {
        let id = hex(key_id(key).as_bytes());
        let device = devices.iter().find(|d| d["data"]["key_id"] == id);
        device.unwrap_or_else(|| panic!("the device is missing"))["data"][member].clone()
    };
    assert_eq!(
        member_of(&second, "revocation")["kind"],
        "device_revocation"
    );
    assert_eq!(
        member_of(&ended, "revocation"),
        json!({"kind": "root_key_change", "envelope": null, "change": 1, "recorded_at": T0})
    );
    assert_eq!(
        member_of(&paused, "waiting_revocation"),
        json!({
            "envelope": b64(&waiting),
            "due_at": T0 + NEW_DEVICE_SECS,
        })
    );
    let changes = of_kind("root_key_change");
    assert_eq!(changes.len(), 1);
    assert_eq!(
        changes[0]["data"],
        json!({"number": 1, "envelope": b64(&change), "recorded_at": T0})
    );
    let backup_keys = of_kind("backup_key");
    assert_eq!(backup_keys.len(), 1);
    assert_eq!(
        backup_keys[0]["data"],
        json!({"statement": b64(&backup_key)})
    );
    let lists = of_kind("openers");
    assert_eq!(lists.len(), 1);
    assert_eq!(lists[0]["data"], json!({"list": openers["openers"]}));
    let notes = of_kind("opener");
    assert_eq!(notes.len(), 1);
    let note = notes[0]["data"].as_object().unwrap();
    // The sealed copy is not in it.
    let members = ["first_opened_on", "opener", "taken_by", "taken_on"];
    assert!(note.keys().eq(members), "{note:?}");
    assert_eq!(note["taken_by"], hex(key_id(&account.device).as_bytes()));
    let requests = of_kind("opener_request");
    assert_eq!(requests.len(), 1);
    let device = hex(key_id(&account.device).as_bytes());
    assert_eq!(
        requests[0]["data"],
        json!({"device": device, "request": asked["request"]})
    );
    // The creation, the revocation, the root key change, the backup key, the openers and the request for one, 99 reads, three of the new devices, and the export's own request. The records of
    // the revoked keys went with their revocations.
    let replay = of_kind("replay_record");
    assert_eq!(replay.len(), 109);
    let mut nonces: Vec<&str> = replay
        .iter()
        .map(|r| r["data"]["nonce"].as_str().unwrap_or_default())
        .collect();
    nonces.sort_unstable();
    nonces.dedup();
    assert_eq!(nonces.len(), 109, "no record twice across pages");
    assert_eq!(records.len(), 1 + 1 + 1 + 3 + 5 + 109);
    // Nothing of the other account.
    assert!(!String::from_utf8_lossy(&body).contains(&other.hex()));

    // An account exports only itself.
    hub.send(hub.export_request(account.id, &other.device, other.id))
        .await
        .assert_refused(StatusCode::FORBIDDEN, "wrong_account");
    // After the deletion, no key of the account signs anything.
    hub.delete_account(&account)
        .await
        .assert_status(StatusCode::ACCEPTED);
    hub.send(hub.export_request(account.id, &account.device, account.id))
        .await
        .assert_refused(StatusCode::UNAUTHORIZED, "wrong_signer");
}

/// `reply`, or a panic naming `what` if it takes longer than
/// [`WAIT_LIMIT`].
async fn bounded(what: &str, reply: impl std::future::Future<Output = Reply>) -> Reply {
    tokio::time::timeout(WAIT_LIMIT, reply)
        .await
        .unwrap_or_else(|_| panic!("{what} waited for a second connection"))
}

#[sqlx::test(migrations = false)]
async fn a_deletion_needs_one_connection_of_the_pool(pool: PgPool) {
    // As a hub with `WS_DATABASE_POOL_SIZE=1`: a deletion that held one
    // connection while it waited for another would wait until the pool
    // gives up, longer than the bound here.
    let single = single_connection_pool(&pool).await;
    let hub = Hub::start(single.clone()).await;
    let account = hub.create_account().await;

    // Signed too long ago: refused, with its clock reading stored.
    let old = deletion(&account.root, account.id, &hub.audience, hub.now() - 400);
    bounded("an expired deletion", hub.delete(&account, &old))
        .await
        .assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "expired");
    let first = bounded("a deletion", hub.delete_account(&account)).await;
    first.assert_status(StatusCode::ACCEPTED);
    let status_path = format!("/identity/accounts/{}/deletion", account.hex());
    bounded("the deletion status", hub.send(get_request(&status_path)))
        .await
        .assert_status(StatusCode::OK);
    single.close().await;
}
