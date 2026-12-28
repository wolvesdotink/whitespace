//! Revocations that a new device asks for, section 9.7 of
//! `docs/protocol/identity.md`: they wait, pause their target, and count from
//! the second they are due, by the clock of each step.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::{Caller, KeyDirectory, OrganisationAccounts};
use ws_crypto::SigningKey;
use ws_protocol::AccountId;
use ws_protocol::limits::{MAX_OPENER_REQUEST_AGE_SECS, NEW_DEVICE_SECS};

use super::common::*;
use super::gated_hub;
use crate::IdentityDirectory;
use crate::env::Env;
use crate::hooks::Point;
use crate::store::opener_requests::delete_expired;
use crate::store::organisations::delete_expired_approvals;
use crate::store::write_due_revocations;

const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;
const UNAUTHORIZED: StatusCode = StatusCode::UNAUTHORIZED;

/// `signer` asks for the revocation of `target`, now.
async fn block(hub: &Hub, account: &Account, signer: &SigningKey, target: &SigningKey) -> Reply {
    let envelope = revocation(&account.root, account.id, key_id(target), hub.now());
    hub.send(hub.revocation_request(account, &envelope, signer))
        .await
}

fn waits(target: &SigningKey, due_at: u64) -> Value {
    json!({"key_id": hex(key_id(target).as_bytes()), "due_at": due_at})
}

/// An account with a phone that is not new and a laptop that is.
async fn phone_and_laptop(hub: &Hub) -> (Account, SigningKey, SigningKey) {
    let account = hub.create_account().await;
    let (phone, laptop) = (device_key(), device_key());
    hub.add_device(&account, &phone).await;
    hub.clock.advance(NEW_DEVICE_SECS);
    hub.add_device(&account, &laptop).await;
    (account, phone, laptop)
}

#[sqlx::test(migrations = false)]
async fn what_a_new_device_may_block_goes_by_when_the_two_signed_in(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let (account, phone, laptop) = phone_and_laptop(&hub).await;
    let due = hub.now() + NEW_DEVICE_SECS;
    hub.clock.advance(10);
    let mut later = [(); 2].map(|()| device_key());
    later.sort_by_key(key_id);
    for device in &later {
        hub.add_device(&account, device).await;
    }
    let [smaller, larger] = &later;

    // New against new and older, also by the key id in the same second.
    for (signer, target) in [(smaller, &laptop), (larger, smaller)] {
        let reply = block(&hub, &account, signer, target).await;
        reply.assert_refused(FORBIDDEN, "device_too_new");
    }
    // New otherwise. Another revocation of the phone changes nothing.
    for (signer, target, due) in [
        (&laptop, &phone, due),
        (smaller, &phone, due),
        (smaller, larger, due + 10),
        (&laptop, smaller, due),
    ] {
        let reply = block(&hub, &account, signer, target).await;
        assert_eq!(
            reply.assert_status(StatusCode::ACCEPTED),
            &waits(target, due)
        );
    }
    // Not new: at once, also for one that waits.
    let reply = block(&hub, &account, &account.device, &phone).await;
    let recorded = &reply.assert_status(StatusCode::CREATED)["recorded_at"];
    assert_eq!(recorded, hub.now());
}

#[sqlx::test(migrations = false)]
async fn a_paused_device_reads_its_list_signs_out_and_lifts_the_pause_and_nothing_else(
    pool: PgPool,
) {
    let hub = Hub::start(pool.clone()).await;
    let (mut account, phone, laptop) = phone_and_laptop(&hub).await;
    let tablet = device_key();
    hub.add_device(&account, &tablet).await;
    let due = hub.now() + NEW_DEVICE_SECS;
    let first = &account.device;
    for target in [&phone, first] {
        let reply = block(&hub, &account, &laptop, target).await;
        reply.assert_status(StatusCode::ACCEPTED);
    }
    // The end of the device that asked ends no pause.
    let ended = sign_out(&laptop, account.id, hub.now());
    let ended = hub.sign_out(&account, &ended).await;
    ended.assert_status(StatusCode::CREATED);

    let certificate = certificate(&account.root, account.id, &phone, hub.now());
    let (export, _) = hub.begin_export(account.id, &phone, account.id);
    let deleted = deletion(&account.root, account.id, &hub.audience, hub.now());
    for refused in [
        hub.send(hub.deletion_request(&account, &deleted, &phone))
            .await,
        block(&hub, &account, &phone, &tablet).await,
        hub.add_certificate(&account, &certificate, &phone).await,
        hub.send(export).await,
    ] {
        refused.assert_refused(FORBIDDEN, "device_paused");
    }
    let keys = hub.read_keys(&account, &phone).await;
    let devices = keys.assert_status(StatusCode::OK)["devices"].as_array();
    let listed = |key: &SigningKey| {
        let id = hex(key_id(key).as_bytes());
        let device = devices.into_iter().flatten().find(|d| d["key_id"] == id);
        device.map(|d| (d["revoked_at"].clone(), d["revocation_due_at"].clone()))
    };
    assert_eq!(listed(&phone), Some((Value::Null, json!(due))));
    assert_eq!(listed(&tablet), Some((Value::Null, Value::Null)));
    // Two pushes for the two pauses, and none to the laptop that asked.
    let pushed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ws_core.events
         WHERE topic = 'identity.account_keys_changed' AND payload->>'device_key_id' = $1",
    )
    .bind(hex(key_id(&laptop).as_bytes()))
    .fetch_one(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    // The third is of its own enrolment.
    assert_eq!(pushed, 3);

    let ended = sign_out(first, account.id, hub.now());
    let ended = hub.sign_out(&account, &ended).await;
    assert_eq!(ended.assert_status(StatusCode::CREATED)["kind"], "sign_out");
    let new_root = root_key();
    let change = hub.root_key_change(&account, &new_root, None, &[&phone, &tablet], &[]);
    let changed = hub.change_root_key(&account, &change, &phone).await;
    changed.assert_status(StatusCode::CREATED);
    account.root = new_root;
    let reply = block(&hub, &account, &phone, &tablet).await;
    reply.assert_status(StatusCode::CREATED);
}

/// Each enrolment is refused because the revocation is due by the clock, which
/// then steps back.
#[sqlx::test(migrations = false)]
async fn a_key_refused_as_due_stays_revoked_when_the_clock_steps_back(pool: PgPool) {
    let hub = Hub::start(pool).await;
    for creates in [false, true] {
        let (account, phone, laptop) = phone_and_laptop(&hub).await;
        let reply = block(&hub, &account, &laptop, &phone).await;
        reply.assert_status(StatusCode::ACCEPTED);
        // Before it is due: a reservation stores the clock too.
        hub.clock.advance(NEW_DEVICE_SECS - 60);
        let root = root_key();
        let id = hub.reserve(&root).await;
        hub.clock.advance(60);
        let reply = if creates {
            hub.complete(id, &certificate(&root, id, &phone, hub.now()), &phone)
                .await
        } else {
            let again = certificate(&account.root, account.id, &phone, hub.now());
            hub.add_certificate(&account, &again, &phone).await
        };
        reply.assert_refused(StatusCode::CONFLICT, "revoked");
        let due = hub.now();
        hub.clock.set(due - 1);
        let reply = hub.read_keys(&account, &phone).await;
        reply.assert_refused(UNAUTHORIZED, "wrong_signer");
        hub.clock.set(due);
    }
}

/// Nothing runs [`write_due_revocations`] here.
#[sqlx::test(migrations = false)]
async fn a_due_revocation_counts_in_every_step_without_the_worker(pool: PgPool) {
    let hub = Hub::start(pool).await;
    for step in ["request", "enrolment", "revocation", "sign-out", "change"] {
        let (account, phone, laptop) = phone_and_laptop(&hub).await;
        let reply = block(&hub, &account, &laptop, &phone).await;
        reply.assert_status(StatusCode::ACCEPTED);
        hub.clock.advance(NEW_DEVICE_SECS - 1);
        let keys = hub.read_keys(&account, &phone).await;
        keys.assert_status(StatusCode::OK);
        hub.clock.advance(1);
        match step {
            "request" => {
                let reply = hub.read_keys(&account, &phone).await;
                reply.assert_refused(UNAUTHORIZED, "wrong_signer");
            }
            "enrolment" => {
                let again = certificate(&account.root, account.id, &phone, hub.now());
                let reply = hub.add_certificate(&account, &again, &phone).await;
                reply.assert_refused(StatusCode::CONFLICT, "revoked");
            }
            "change" => {
                let kept = [&account.device, &phone];
                let change = hub.root_key_change(&account, &root_key(), None, &kept, &[]);
                let reply = hub.change_root_key(&account, &change, &account.device);
                let reply = reply.await;
                reply.assert_refused(StatusCode::CONFLICT, "revoked");
            }
            _ => {
                // The one that waited is the first, with R of this step.
                let reply = if step == "revocation" {
                    block(&hub, &account, &account.device, &phone).await
                } else {
                    let ended = sign_out(&phone, account.id, hub.now());
                    hub.sign_out(&account, &ended).await
                };
                let receipt = reply.assert_status(StatusCode::OK);
                assert_eq!(receipt["kind"], "device_revocation");
                assert_eq!(receipt["recorded_at"], hub.now());
            }
        }
    }
}

/// The hub accepted the request of the phone when another device blocks the
/// phone, and the revocation is due or not when the phone's step runs.
#[sqlx::test(migrations = false)]
async fn a_device_paused_meanwhile_revokes_and_deletes_nothing(pool: PgPool) {
    let (hub, gates) = gated_hub(pool).await;
    let revokes = Point::RevocationVerified;
    let deletes = Point::DeletionVerified;
    for (step, passed, status, code) in [
        (revokes, 0, FORBIDDEN, "device_paused"),
        (revokes, NEW_DEVICE_SECS, UNAUTHORIZED, "wrong_signer"),
        (deletes, 0, FORBIDDEN, "device_paused"),
        (deletes, NEW_DEVICE_SECS, UNAUTHORIZED, "wrong_signer"),
    ] {
        let (account, phone, laptop) = phone_and_laptop(&hub).await;
        let request = if step == revokes {
            let first = key_id(&account.device);
            let envelope = revocation(&account.root, account.id, first, hub.now());
            hub.revocation_request(&account, &envelope, &phone)
        } else {
            let envelope = deletion(&account.root, account.id, &hub.audience, hub.now());
            hub.deletion_request(&account, &envelope, &phone)
        };
        let verified = gates.arm(step);
        let reply = tokio::spawn({
            let hub = hub.clone();
            async move { hub.send(request).await }
        });
        verified.reached().await;
        let paused = block(&hub, &account, &laptop, &phone).await;
        paused.assert_status(StatusCode::ACCEPTED);
        hub.clock.advance(passed);
        verified.release();
        let reply = reply.await.unwrap_or_else(|err| panic!("{err}"));
        reply.assert_refused(status, code);
        let keys = hub.read_keys(&account, &account.device).await;
        keys.assert_status(StatusCode::OK);
    }
}

/// A thief with a stolen passkey blocks the owner's device first. The owner
/// then sees which opener is the thief's, and a new root key leaves it behind.
#[sqlx::test(migrations = false)]
async fn a_paused_device_reads_the_openers_and_a_new_root_key_ends_the_thiefs(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let account = hub.create_account().await;
    hub.put_first_opener(&account).await;
    let thief = device_key();
    hub.add_device(&account, &thief).await;
    let mut added = hub.openers(&account, &[7, 9], 2);
    // The copy for the opener that was there is not the thief's to send.
    added["shares"].as_array_mut().unwrap().remove(0);
    let reply = hub
        .send(hub.put_request(&account, &thief, "/identity/openers", &added))
        .await;
    reply.assert_status(StatusCode::NO_CONTENT);
    hub.ask_for_opener(&account).await;

    let read = async || {
        let path = "/identity/openers";
        let request = hub.signed_request("GET", path, String::new(), &account.device, account.id);
        hub.send(request)
            .await
            .assert_status(StatusCode::OK)
            .clone()
    };
    let asking = async || read().await["requests"].as_array().map(Vec::len);
    assert_eq!(asking().await, Some(1));
    let blocked = block(&hub, &account, &thief, &account.device).await;
    blocked.assert_status(StatusCode::ACCEPTED);
    // Whoever blocked it does not see what it asks.
    assert_eq!(asking().await, Some(0));
    let view = read().await;
    assert_eq!(view["openers"], added["openers"]);
    let senders = |view: &Value| -> Vec<Value> {
        let notes = view["notes"].as_array().into_iter().flatten();
        notes.map(|note| note["taken_by"].clone()).collect()
    };
    let (mine, theirs) = (key_id(&account.device), key_id(&thief));
    let (mine, theirs) = (json!(hex(mine.as_bytes())), json!(hex(theirs.as_bytes())));
    let mut both = senders(&view);
    both.sort_by_key(|sender| *sender == theirs);
    assert_eq!(both, [mine.clone(), theirs]);
    let alone = hub.openers(&account, &[7], 3);
    let request = hub.put_request(&account, &account.device, "/identity/openers", &alone);
    hub.send(request)
        .await
        .assert_refused(FORBIDDEN, "device_paused");

    let new = root_key();
    let change = hub.root_key_change(&account, &new, None, &[&account.device], &[&thief]);
    let owner = Account {
        id: account.id,
        root: new,
        device: device_key(),
    };
    let along = json!({"change": b64(&change), "openers": hub.openers(&owner, &[7], 1)});
    let path = format!("/identity/accounts/{}/root-key-changes", account.hex());
    let request = hub.signed_post(&path, &along, &account.device, account.id);
    hub.send(request).await.assert_status(StatusCode::CREATED);
    assert_eq!(senders(&read().await), [mine]);
}

/// The same for what a device puts: its step comes after the acceptance.
#[sqlx::test(migrations = false)]
async fn a_device_paused_meanwhile_changes_no_opener_and_no_receiving_key(pool: PgPool) {
    let (hub, gates) = gated_hub(pool).await;
    let hub = hub.with_voices();
    let (paused, ended) = (
        (0, FORBIDDEN, "device_paused"),
        (NEW_DEVICE_SECS, UNAUTHORIZED, "wrong_signer"),
    );
    let unpaused = (0, UNAUTHORIZED, "wrong_signer");
    for (path, (passed, status, code)) in [
        ("/identity/openers", paused),
        ("/identity/openers", ended),
        ("/identity/opener-request", ended),
        ("/identity/opener-requests/", ended),
        ("/identity/earlier-backups/", paused),
        ("/identity/earlier-backups/", ended),
        ("/identity/receiving-key", unpaused),
    ] {
        let (account, phone, laptop) = phone_and_laptop(&hub).await;
        let body = match path {
            "/identity/openers" => hub.openers(&account, &[7], 1),
            "/identity/opener-request" => hub.asks(&account, &phone, &hub.key_file(&account, 8)),
            _ => json!({"receiving_key": b64(b"nobody reads it")}),
        };
        let request = if path.ends_with('/') {
            // No row needs to be there, nor a root key of this name.
            let own = format!("{path}{}", hex(key_id(&phone).as_bytes()));
            hub.signed_request("DELETE", &own, String::new(), &phone, account.id)
        } else {
            hub.put_request(&account, &phone, path, &body)
        };
        let passes = gates.arm(Point::RequestPassed);
        let reply = tokio::spawn({
            let hub = hub.clone();
            async move { hub.send(request).await }
        });
        passes.reached().await;
        let blocked = block(&hub, &account, &laptop, &phone).await;
        blocked.assert_status(StatusCode::ACCEPTED);
        hub.clock.advance(passed);
        passes.release();
        let reply = reply.await.unwrap_or_else(|err| panic!("{err}"));
        reply.assert_refused(status, code);
        if passed > 0 {
            // Once refused as due it stays so, also when the clock steps back.
            let due = hub.now();
            hub.clock.set(due - 1);
            let reply = hub.read_keys(&account, &phone).await;
            reply.assert_refused(UNAUTHORIZED, "wrong_signer");
            hub.clock.set(due);
        }
    }
}

#[sqlx::test(migrations = false)]
async fn a_due_revocation_counts_for_the_other_modules_before_the_worker_writes_it_down(
    pool: PgPool,
) {
    let hub = Hub::start(pool.clone()).await;
    let env = Env::new(hub.clock.clone());
    let directory = IdentityDirectory::with_clock(hub.clock.clone());
    let (account, phone, laptop) = phone_and_laptop(&hub).await;
    let reply = block(&hub, &account, &laptop, &phone).await;
    reply.assert_status(StatusCode::ACCEPTED);
    let due = hub.now() + NEW_DEVICE_SECS;
    let mut seen = Vec::new();
    // The last round finds nothing left to write.
    for (passed, writes) in [
        (NEW_DEVICE_SECS - 1, true),
        (5, false),
        (0, true),
        (60, true),
    ] {
        hub.clock.advance(passed);
        if writes {
            let written = write_due_revocations(&pool, &env).await;
            assert!(written.is_ok(), "{written:?}");
        }
        let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
        let key = directory.lock_device_key(&mut tx, &key_id(&phone)).await;
        let key = key.unwrap_or_else(|err| panic!("{err}"));
        seen.push(key.and_then(|key| key.revoked_at).map(|at| at.as_secs()));
    }
    // The due time, then R when the worker ran.
    assert_eq!(seen, [None, Some(due), Some(due + 4), Some(due + 4)]);
    let told: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ws_core.events WHERE topic = 'identity.device_revoked'",
    )
    .fetch_one(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(told, 1);
}

/// The worker deletes the opener requests whose time is over, no second before,
/// and waits for no transaction that holds one.
#[sqlx::test(migrations = false)]
async fn expired_opener_requests_go_without_waiting_for_one_in_use(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let env = Env::new(hub.clock.clone());
    let asks = async || {
        let account = hub.create_account().await;
        hub.ask_for_opener(&account).await;
        key_id(&account.device).as_bytes().to_vec()
    };
    let left = async || -> Vec<Vec<u8>> {
        let left = "SELECT device FROM identity.opener_requests ORDER BY ends_at, device";
        sqlx::query_scalar(left).fetch_all(&pool).await.unwrap()
    };
    let (held, _expired) = (asks().await, asks().await);
    hub.clock.advance(MAX_OPENER_REQUEST_AGE_SECS + 299);
    delete_expired(&pool, &env).await.unwrap();
    assert_eq!(left().await.len(), 2);
    let open = asks().await;
    hub.clock.advance(1);
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM identity.opener_requests WHERE device = $1 FOR UPDATE")
        .bind(&held)
        .execute(&mut *tx)
        .await
        .unwrap();
    tokio::time::timeout(WAIT_LIMIT, delete_expired(&pool, &env))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(left().await, [held, open]);
}

/// The worker deletes the approvals of voice keys that expired, and waits for
/// no transaction that holds one.
#[sqlx::test(migrations = false)]
async fn expired_approvals_go_without_waiting_for_one_in_use(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let env = Env::new(hub.clock.clone());
    let directory = IdentityDirectory::with_clock(hub.clock.clone());
    let owner = hub.create_account().await;
    let owner = Caller::new(owner.id, key_id(&owner.device));
    let [held, expired, open] = [1, 2, 3].map(|seed| AccountId::from_bytes([seed; 16]));
    for organisation in [held, expired, open] {
        if organisation == open {
            hub.clock.advance(601);
        }
        let mut tx = ws_core::begin_write(&pool).await.unwrap();
        let (root, key) = (root_key().verifying_key().clone(), key_id(&device_key()));
        let reserved = directory.reserve(&mut tx, &organisation, root.as_bytes(), key, &owner);
        reserved.await.unwrap();
        tx.commit().await.unwrap();
    }
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM identity.voice_approvals WHERE account = $1 FOR UPDATE")
        .bind(&held.as_bytes()[..])
        .execute(&mut *tx)
        .await
        .unwrap();
    tokio::time::timeout(WAIT_LIMIT, delete_expired_approvals(&pool, &env))
        .await
        .unwrap()
        .unwrap();
    let left = "SELECT account FROM identity.voice_approvals ORDER BY account";
    let left: Vec<[u8; 16]> = sqlx::query_scalar(left).fetch_all(&pool).await.unwrap();
    assert_eq!(left, [*held.as_bytes(), *open.as_bytes()]);
}

/// The worker deletes the boxes that expired, and no open one with them.
#[sqlx::test(migrations = false)]
async fn a_box_for_a_new_device_goes_once_its_time_is_over(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let env = Env::new(hub.clock.clone());
    let put = async |name: &str| {
        let path = format!("/identity/approval-boxes/{name}/messages/1");
        let request = axum::http::Request::put(path).body(r#"{"message":"AA"}"#.into());
        hub.send(request.unwrap_or_else(|err| panic!("{err}")))
            .await
            .status
    };
    let (old, open) = (hex(&[1; 32]), hex(&[2; 32]));
    assert_eq!(put(&old).await, StatusCode::CREATED);
    hub.clock.advance(1);
    assert_eq!(put(&open).await, StatusCode::CREATED);
    hub.clock.advance(599);
    let deleted = crate::approval::delete_expired(&pool, &env).await;
    assert!(deleted.is_ok(), "{deleted:?}");
    let left: Vec<Vec<u8>> = sqlx::query_scalar("SELECT name FROM identity.approval_boxes")
        .fetch_all(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(left, [vec![2; 32]]);
}
