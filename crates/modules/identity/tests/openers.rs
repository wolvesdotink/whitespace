//! The openers of an account: what the hub takes from whom, what it gives to a
//! device that signs in, and what a new root key takes along.

use crate::common;

use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_crypto::SigningKey;
use ws_protocol::identity::{
    Audience, EarlierBackups, Opener, OpenerEntry, OpenerKind, OpenerShare, Openers,
    backup_key_pair,
};
use ws_protocol::limits::{MAX_OPENER_REQUEST_AGE_SECS, NEW_DEVICE_SECS};
use ws_protocol::{AccountId, UnixTime};

const NO_CONTENT: StatusCode = StatusCode::NO_CONTENT;
const BAD: StatusCode = StatusCode::BAD_REQUEST;
const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;
const CONFLICT: StatusCode = StatusCode::CONFLICT;
const TODAY: u64 = T0 / 86_400;

/// The entry of the key file whose bytes are all `byte`, for the account.
fn entry_named(hub: &Hub, account: &Account, byte: u8, name: &str) -> OpenerEntry {
    let kind = OpenerKind::KeyFile;
    entry_of(hub, account, byte, kind, name)
}

fn entry_of(hub: &Hub, account: &Account, byte: u8, kind: OpenerKind, name: &str) -> OpenerEntry {
    let (root, now) = (account.root.verifying_key(), UnixTime::from_secs(T0));
    Opener::from_secret(&[byte; 32])
        .entry(&hub.audience, account.id, root, kind, name, now)
        .unwrap()
}

fn entry(hub: &Hub, account: &Account, byte: u8) -> OpenerEntry {
    entry_named(hub, account, byte, "file")
}

fn id(entry: &OpenerEntry) -> String {
    hex(entry.public_key_hash().as_bytes())
}

/// The copy of `root` for the opener of `entry`.
fn share(account: &Account, root: &SigningKey, entry: &OpenerEntry) -> OpenerShare {
    OpenerShare::seal(account.id, root, entry.public_key()).unwrap()
}

/// The list with this `number`, signed by `root` for the hub `audience`.
fn list_for(
    audience: Audience,
    account: &Account,
    root: &SigningKey,
    entries: &[&OpenerEntry],
    number: u32,
) -> Vec<u8> {
    let entries = entries.iter().copied().cloned().collect();
    let list = Openers::new(
        audience,
        account.id,
        entries,
        number,
        UnixTime::from_secs(T0),
    );
    list.unwrap().sign(root).unwrap().as_bytes().to_vec()
}

fn list(hub: &Hub, account: &Account, entries: &[&OpenerEntry], number: u32) -> Vec<u8> {
    list_for(hub.audience, account, &account.root, entries, number)
}

fn body(list: &[u8], shares: &[&OpenerShare]) -> Value {
    let shares: Vec<String> = shares.iter().map(|share| b64(share.as_bytes())).collect();
    json!({"openers": b64(list), "shares": shares})
}

/// Sends the list from `device` with a copy for each opener of `sealed`.
async fn put(
    hub: &Hub,
    account: &Account,
    device: &SigningKey,
    list: &[u8],
    sealed: &[&OpenerEntry],
) -> Reply {
    let shares: Vec<_> = sealed
        .iter()
        .map(|e| share(account, &account.root, e))
        .collect();
    let body = body(list, &shares.iter().collect::<Vec<_>>());
    put_body(hub, account, device, &body).await
}

async fn put_body(hub: &Hub, account: &Account, device: &SigningKey, body: &Value) -> Reply {
    let path = "/identity/openers";
    hub.send(hub.put_request(account, device, path, body)).await
}

async fn read(hub: &Hub, account: &Account) -> Value {
    let path = "/identity/openers";
    let request = hub.signed_request("GET", path, String::new(), &account.device, account.id);
    hub.send(request)
        .await
        .assert_status(StatusCode::OK)
        .clone()
}

async fn find(hub: &Hub, entry: &OpenerEntry) -> Reply {
    let body = json!({"opener": id(entry)});
    hub.post("/identity/opener-lookups", body).await
}

async fn opened(hub: &Hub, account: &Account, entry: &OpenerEntry) -> Reply {
    let body = json!({"opener": id(entry)}).to_string();
    let path = "/identity/openers/opened";
    hub.send(hub.signed_request("PUT", path, body, &account.device, account.id))
        .await
}

fn note(entry: &OpenerEntry, by: &SigningKey, taken_on: u64, opened: Option<u64>) -> Value {
    json!({
        "opener": id(entry),
        "taken_on": taken_on,
        "taken_by": hex(key_id(by).as_bytes()),
        "first_opened_on": opened,
    })
}

async fn asks(hub: &Hub, account: &Account, device: &SigningKey, entry: &OpenerEntry) -> Reply {
    let body = hub.asks(account, device, entry);
    let path = "/identity/opener-request";
    hub.send(hub.put_request(account, device, path, &body))
        .await
}

/// The devices whose requests the account's own devices read, sorted.
async fn asking(hub: &Hub, account: &Account) -> Vec<String> {
    let requests = read(hub, account).await["requests"].clone();
    let requests = requests.as_array().unwrap().iter();
    requests
        .map(|request| request["device"].as_str().unwrap().to_owned())
        .collect()
}

fn named(device: &SigningKey) -> String {
    hex(key_id(device).as_bytes())
}

async fn told_devices(hub: &Hub) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM ws_core.events WHERE topic = 'identity.account_keys_changed'",
    )
    .fetch_one(&hub.pool)
    .await
    .unwrap()
}

/// What a sign-in asks for, and what the account's own devices read.
#[sqlx::test(migrations = false)]
async fn an_opener_finds_its_copy_until_somebody_removes_it(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let (account, other) = (hub.create_account().await, hub.create_account().await);
    assert_eq!(
        read(&hub, &account).await,
        json!({"openers": null, "notes": [], "requests": [], "earlier_backups": null})
    );
    let one = entry(&hub, &account, 1);
    let first = list(&hub, &account, &[&one], 1);
    let copy = share(&account, &account.root, &one);
    let sent = body(&first, &[&copy]);
    let reply = put_body(&hub, &account, &account.device, &sent).await;
    reply.assert_status(NO_CONTENT);

    let found = find(&hub, &one).await;
    let expected = json!({
        "account": account.hex(),
        "share": b64(copy.as_bytes()),
        "openers": b64(&first),
    });
    assert_eq!(found.assert_status(StatusCode::OK), &expected);
    opened(&hub, &other, &one)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "opener_not_found");
    opened(&hub, &account, &one).await.assert_status(NO_CONTENT);
    hub.clock.advance(86_400);
    opened(&hub, &account, &one).await.assert_status(NO_CONTENT);
    let notes = [note(&one, &account.device, TODAY, Some(TODAY))];
    let kept = json!({"openers": b64(&first), "notes": notes, "requests": [],
                      "earlier_backups": null});
    assert_eq!(read(&hub, &account).await, kept);

    // The same key file for a second account would open only one of the two.
    let taken = entry(&hub, &other, 1);
    let theirs = list(&hub, &other, &[&taken], 1);
    let reply = put(&hub, &other, &other.device, &theirs, &[&taken]).await;
    reply.assert_refused(CONFLICT, "opener_in_use");

    let none = list(&hub, &account, &[], 2);
    let reply = put(&hub, &account, &account.device, &none, &[]).await;
    reply.assert_status(NO_CONTENT);
    find(&hub, &one)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "opener_not_found");
    let reply = put(&hub, &other, &other.device, &theirs, &[&taken]).await;
    reply.assert_status(NO_CONTENT);
    // One for each list that changed something.
    assert_eq!(told_devices(&hub).await, 3);
}

/// Otherwise one list with the highest number ends every later change.
#[sqlx::test(migrations = false)]
async fn a_list_is_taken_only_with_the_next_number_and_from_the_root_key(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let (account, other) = (hub.create_account().await, hub.create_account().await);
    let (one, two) = (entry(&hub, &account, 1), entry(&hub, &account, 2));
    let by_device =
        async |list: Vec<u8>| put(&hub, &account, &account.device, &list, &[&one, &two]).await;
    let both = [&one, &two];
    for number in [2, u32::MAX] {
        let reply = by_device(list(&hub, &account, &both, number)).await;
        reply.assert_refused(CONFLICT, "broken_chain");
    }
    let foreign = list_for(hub.audience, &account, &other.root, &both, 1);
    by_device(foreign)
        .await
        .assert_refused(FORBIDDEN, "wrong_signer");
    let elsewhere = Audience::of(other.root.verifying_key());
    let elsewhere = list_for(elsewhere, &account, &account.root, &both, 1);
    by_device(elsewhere)
        .await
        .assert_refused(FORBIDDEN, "wrong_audience");
    // An opener that was made for another root key opens the account never.
    let theirs = Account {
        id: account.id,
        root: other.root,
        device: device_key(),
    };
    let foreign = [&one, &entry(&hub, &theirs, 2)];
    by_device(list(&hub, &account, &foreign, 1))
        .await
        .assert_refused(FORBIDDEN, "opener_mismatch");

    let first = list(&hub, &account, &both, 1);
    // The second time is the answer that got lost.
    for _ in 0..2 {
        by_device(first.clone()).await.assert_status(NO_CONTENT);
    }
    for number in [1, 3, u32::MAX] {
        let reply = by_device(list(&hub, &account, &[&one, &two], number)).await;
        // The hedged signature makes another envelope with the same number.
        reply.assert_refused(CONFLICT, "broken_chain");
    }
    // Two devices sign the next one at the same time: both wait for the account.
    let mut held = hub.pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM identity.accounts WHERE account = $1 FOR NO KEY UPDATE")
        .bind(&account.id.as_bytes()[..])
        .execute(&mut *held)
        .await
        .unwrap();
    let release = async {
        hub.wait_for_lock_waiters(2).await;
        held.commit().await.unwrap();
    };
    let copies = [&one, &two];
    let (left, right) = (
        list(&hub, &account, &[&one], 2),
        list(&hub, &account, &[&two], 2),
    );
    let (left, right, ()) = tokio::join!(
        put(&hub, &account, &account.device, &left, &copies[..1]),
        put(&hub, &account, &account.device, &right, &copies[1..]),
        release,
    );
    let mut answers = [left.status, right.status];
    answers.sort();
    assert_eq!(answers, [NO_CONTENT, CONFLICT]);
}

/// A thief with a stolen passkey has a new device. It may add, so that a
/// person's own next device can, and must not lock anybody out.
#[sqlx::test(migrations = false)]
async fn a_new_device_adds_openers_and_touches_none_that_is_there(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let account = hub.create_account().await;
    let new = device_key();
    hub.add_device(&account, &new).await;
    let (one, two) = (entry(&hub, &account, 1), entry(&hub, &account, 2));
    let first = list(&hub, &account, &[&one, &two], 1);
    let reply = put(&hub, &account, &account.device, &first, &[&one, &two]).await;
    reply.assert_status(NO_CONTENT);

    let many: Vec<OpenerEntry> = (3..14).map(|byte| entry(&hub, &account, byte)).collect();
    let more: Vec<&OpenerEntry> = many.iter().collect();
    let with = |added: usize| [&[&one, &two], &more[..added]].concat();
    let renamed = entry_named(&hub, &account, 2, "mine");
    let refused: [(&str, Vec<&OpenerEntry>, Vec<&OpenerEntry>); 5] = [
        ("one removed", vec![&one, more[0]], vec![more[0]]),
        (
            "one changed",
            vec![&one, &renamed, more[0]],
            vec![&renamed, more[0]],
        ),
        ("a copy replaced", with(1), vec![more[0], &one]),
        ("nothing added", with(0), vec![]),
        ("13 openers", with(11), more.clone()),
    ];
    for (what, entries, sealed) in &refused {
        let list = list(&hub, &account, entries, 2);
        let reply = put(&hub, &account, &new, &list, sealed).await;
        assert_eq!(reply.body["code"], "device_too_new", "{what}");
    }
    let twelve = list(&hub, &account, &with(10), 2);
    let reply = put(&hub, &account, &new, &twelve, &more[..10]).await;
    reply.assert_status(NO_CONTENT);
    let notes = read(&hub, &account).await["notes"].clone();
    let notes = notes.as_array().unwrap();
    assert!(notes.contains(&note(&one, &account.device, TODAY, None)));
    assert!(notes.contains(&note(more[0], &new, TODAY, None)));

    hub.clock.advance(NEW_DEVICE_SECS);
    let gone = list(&hub, &account, &[&renamed], 3);
    let reply = put(&hub, &account, &new, &gone, &[&renamed]).await;
    reply.assert_status(NO_CONTENT);
    // Another entry with the same key is another opener.
    let days = NEW_DEVICE_SECS / 86_400;
    let left = json!([note(&renamed, &new, TODAY + days, None)]);
    assert_eq!(read(&hub, &account).await["notes"], left);
}

#[sqlx::test(migrations = false)]
async fn each_new_opener_comes_with_a_copy_of_the_root_key(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let (account, other) = (hub.create_account().await, hub.create_account().await);
    // As large as a list gets.
    let entries: Vec<OpenerEntry> = (1..=16)
        .map(|byte| {
            let credential_id = vec![byte; 1023].into();
            let kind = OpenerKind::Passkey { credential_id };
            entry_of(&hub, &account, byte, kind, &"n".repeat(64))
        })
        .collect();
    let all: Vec<&OpenerEntry> = entries.iter().collect();
    let first = list(&hub, &account, &all, 1);
    let own = |entry| share(&account, &account.root, entry);
    let copies: Vec<OpenerShare> = entries.iter().map(own).collect();
    let copies: Vec<&OpenerShare> = copies.iter().collect();
    let send = async |list: &[u8], copies: &[&OpenerShare]| {
        put_body(&hub, &account, &account.device, &body(list, copies)).await
    };
    let foreign_root = share(&account, &other.root, all[14]);
    let foreign_account = share(&other, &account.root, all[14]);
    let stranger = share(&account, &account.root, &entry(&hub, &account, 17));
    // The first two stand in the place of a right one, the others come on top.
    let fewer = list(&hub, &account, &all[..15], 1);
    for (what, right, copy, code) in [
        ("another root key", 14, &foreign_root, "wrong_account"),
        ("another account", 14, &foreign_account, "wrong_account"),
        ("an opener that is not listed", 15, &stranger, "malformed"),
        ("an opener that has one", 15, copies[0], "malformed"),
    ] {
        let reply = send(&fewer, &[&copies[..right], &[copy]].concat()).await;
        assert_eq!(reply.body["code"], code, "{what}");
    }
    let reply = send(&first, &copies[..15]).await;
    reply.assert_refused(BAD, "malformed");
    // Before the hub reads one of them.
    let many = json!({"openers": b64(&first), "shares": vec!["?"; 17]});
    let reply = put_body(&hub, &account, &account.device, &many).await;
    reply.assert_refused(BAD, "over_limit");
    send(&first, &copies).await.assert_status(NO_CONTENT);

    // A copy that does not open, from a thief, can be made good.
    let again = share(&account, &account.root, all[0]);
    let second = list(&hub, &account, &all, 2);
    send(&second, &[&again]).await.assert_status(NO_CONTENT);
    let found = find(&hub, all[0]).await;
    let found = found.assert_status(StatusCode::OK);
    assert_eq!(found["share"], b64(again.as_bytes()));
    assert_eq!(found["openers"], b64(&second));
}

/// A new root key without its list would lock out everybody who has no words.
#[sqlx::test(migrations = false)]
async fn a_new_root_key_takes_the_openers_along_that_stay(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let account = hub.create_account().await;
    let (stays, goes) = (entry(&hub, &account, 1), entry(&hub, &account, 2));
    let both = [&stays, &goes];
    let before = list(&hub, &account, &both, 1);
    let reply = put(&hub, &account, &account.device, &before, &both).await;
    reply.assert_status(NO_CONTENT);
    opened(&hub, &account, &stays)
        .await
        .assert_status(NO_CONTENT);
    hub.clock.advance(86_400);

    let new = Account {
        id: account.id,
        root: root_key(),
        device: device_key(),
    };
    let comes = entry(&hub, &new, 3);
    let change = hub.root_key_change(&account, &new.root, None, &[&account.device], &[]);
    let asked = asks(&hub, &account, &account.device, &entry(&hub, &account, 4)).await;
    asked.assert_status(NO_CONTENT);
    let backups = |root: &SigningKey| b64(&hub.backup_key(&account, root, 1));
    let (backup_key, old_backup_key) = (backups(&new.root), backups(&account.root));
    let path = format!("/identity/accounts/{}/root-key-changes", account.hex());
    let send_with = async |openers: Option<Value>, backup_key: &str| {
        let mut body = json!({"change": b64(&change), "backup_key": backup_key});
        if let Some(openers) = openers {
            body["openers"] = openers;
        }
        hub.send(hub.signed_post(&path, &body, &account.device, account.id))
            .await
    };
    let send = async |openers| send_with(openers, &backup_key).await;
    let next = [&stays, &comes];
    let copies = next.map(|entry| share(&new, &new.root, entry));
    let copies = [&copies[0], &copies[1]];
    send(None).await.assert_refused(CONFLICT, "openers_missing");
    for (list, copies, code) in [
        (list(&hub, &account, &next, 2), &copies[..], "wrong_signer"),
        (list(&hub, &new, &next, 2), &copies[..], "broken_chain"),
        (list(&hub, &new, &next, 1), &copies[1..], "malformed"),
    ] {
        let reply = send(Some(body(&list, copies))).await;
        assert_eq!(reply.body["code"], code);
    }
    // The change stands in the same step, and goes with it.
    let other = hub.create_account().await;
    hub.put_first_opener(&other).await;
    let theirs = entry(&hub, &new, 7);
    let taken = body(
        &list(&hub, &new, &[&theirs], 1),
        &[&share(&new, &new.root, &theirs)],
    );
    let reply = send(Some(taken)).await;
    reply.assert_refused(CONFLICT, "opener_in_use");
    let after = list(&hub, &new, &next, 1);
    let reply = send_with(Some(body(&after, &copies)), &old_backup_key).await;
    reply.assert_refused(FORBIDDEN, "wrong_signer");
    // Nothing of the refused ones stayed: the old list still follows itself.
    let view = read(&hub, &account).await;
    assert_eq!(view["openers"], b64(&before));
    assert_eq!(view["requests"].as_array().unwrap().len(), 1);
    assert_eq!(hub.read_backup_key(&account).await, Value::Null);

    // The second time is the answer that got lost.
    for status in [StatusCode::CREATED, StatusCode::OK] {
        send(Some(body(&after, &copies)))
            .await
            .assert_status(status);
    }
    let view = read(&hub, &account).await;
    assert_eq!(view["openers"], b64(&after));
    assert_eq!(view["requests"], json!([]), "it names the old root key");
    assert_eq!(hub.read_backup_key(&account).await, backup_key);
    let notes = view["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 2);
    assert!(notes.contains(&note(&stays, &account.device, TODAY, Some(TODAY))));
    assert!(notes.contains(&note(&comes, &account.device, TODAY + 1, None)));
    let found = find(&hub, &stays).await;
    assert_eq!(
        found.assert_status(StatusCode::OK)["share"],
        b64(copies[0].as_bytes())
    );
    find(&hub, &goes)
        .await
        .assert_refused(StatusCode::NOT_FOUND, "opener_not_found");
}

/// Whoever took the only passkey signs in with it and pauses the owner's
/// device, which may then add no opener. The new root key brings one.
#[sqlx::test(migrations = false)]
async fn a_paused_device_replaces_the_root_key_with_an_opener_of_its_own(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let account = hub.create_account().await;
    let taken = entry(&hub, &account, 1);
    let before = list(&hub, &account, &[&taken], 1);
    let reply = put(&hub, &account, &account.device, &before, &[&taken]).await;
    reply.assert_status(NO_CONTENT);
    let thief = device_key();
    hub.add_device(&account, &thief).await;
    let blocks = revocation(
        &account.root,
        account.id,
        key_id(&account.device),
        hub.now(),
    );
    let request = hub.revocation_request(&account, &blocks, &thief);
    hub.send(request).await.assert_status(StatusCode::ACCEPTED);
    let two = [&taken, &entry(&hub, &account, 2)];
    let added = list(&hub, &account, &two, 2);
    let reply = put(&hub, &account, &account.device, &added, &two).await;
    reply.assert_refused(FORBIDDEN, "device_paused");

    let new = Account {
        id: account.id,
        root: root_key(),
        device: device_key(),
    };
    let own = entry(&hub, &new, 3);
    let change = hub.root_key_change(&account, &new.root, None, &[&account.device], &[&thief]);
    let after = list(&hub, &new, &[&own], 1);
    let copy = share(&new, &new.root, &own);
    let send = async |opened: &OpenerEntry| {
        let along = json!({"change": b64(&change), "openers": body(&after, &[&copy]),
                           "opened": id(opened)});
        let path = format!("/identity/accounts/{}/root-key-changes", account.hex());
        hub.send(hub.signed_post(&path, &along, &account.device, account.id))
            .await
    };
    send(&taken).await.assert_refused(BAD, "malformed");
    // The second time is the answer that got lost.
    for status in [StatusCode::CREATED, StatusCode::OK] {
        send(&own).await.assert_status(status);
    }

    let view = read(&hub, &account).await;
    let noted = note(&own, &account.device, TODAY, Some(TODAY));
    assert_eq!(view["notes"], json!([noted]));
    let found = find(&hub, &own).await;
    let found = found.assert_status(StatusCode::OK);
    assert_eq!(found["share"], b64(copy.as_bytes()));
    let gone = find(&hub, &taken).await;
    gone.assert_refused(StatusCode::NOT_FOUND, "opener_not_found");
    // The pause is over, and the thief's device with it.
    let same = put(&hub, &new, &account.device, &after, &[&own]).await;
    same.assert_status(NO_CONTENT);
    let late = put(&hub, &new, &thief, &after, &[&own]).await;
    late.assert_refused(StatusCode::UNAUTHORIZED, "wrong_signer");
}

#[sqlx::test(migrations = false)]
async fn a_new_root_key_can_end_every_opener(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let account = hub.create_account().await;
    hub.put_first_opener(&account).await;
    let new = Account {
        id: account.id,
        root: root_key(),
        device: device_key(),
    };
    let change = hub.root_key_change(&account, &new.root, None, &[&account.device], &[]);
    let none = list(&hub, &new, &[], 1);
    let along = json!({"change": b64(&change), "openers": body(&none, &[])});
    let path = format!("/identity/accounts/{}/root-key-changes", account.hex());
    let reply = hub.send(hub.signed_post(&path, &along, &account.device, account.id));
    reply.await.assert_status(StatusCode::CREATED);
    let kept = json!({"openers": b64(&none), "notes": [], "requests": [],
                      "earlier_backups": null});
    assert_eq!(read(&hub, &account).await, kept);
}

/// The backup keys of the earlier root keys go from one root key to the next,
/// until a device that is not new says that it is done with them.
#[sqlx::test(migrations = false)]
async fn earlier_backup_keys_follow_the_root_key_until_a_device_is_done(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let (account, other) = (hub.create_account().await, hub.create_account().await);
    let (second, third) = (root_key(), root_key());
    let earlier = |of: AccountId, root: &SigningKey, of_roots: &[&SigningKey]| {
        let pairs: Vec<_> = (of_roots.iter())
            .map(|root| backup_key_pair(root).unwrap())
            .collect();
        b64(EarlierBackups::seal(of, root, &pairs).unwrap().as_bytes())
    };
    let send = async |change: &[u8], earlier: Option<&str>| {
        let mut body = json!({"change": b64(change)});
        if let Some(earlier) = earlier {
            body["earlier_backups"] = json!(earlier);
        }
        let path = format!("/identity/accounts/{}/root-key-changes", account.hex());
        hub.send(hub.signed_post(&path, &body, &account.device, account.id))
            .await
    };
    let kept = async || read(&hub, &account).await["earlier_backups"].clone();

    // An account without any may change its root key with and without.
    let to_second = hub.root_key_change(&account, &second, None, &[&account.device], &[]);
    // Nor may it bring more keys than it had root keys: whoever holds the root
    // key could fill the copy, and the owner could not replace theirs any more.
    let too_many = earlier(account.id, &second, &[&account.root, &third]);
    let reply = send(&to_second, Some(&too_many)).await;
    reply.assert_refused(StatusCode::BAD_REQUEST, "over_limit");
    let for_second = earlier(account.id, &second, &[&account.root]);
    let reply = send(&to_second, Some(&for_second)).await;
    reply.assert_status(StatusCode::CREATED);
    assert_eq!(kept().await, for_second);

    let now = Account {
        id: account.id,
        root: second,
        device: device_key(),
    };
    let previous = Some(&to_second[..]);
    let to_third = hub.root_key_change(&now, &third, previous, &[&account.device], &[]);
    let of_other = earlier(other.id, &third, &[&account.root]);
    for (earlier, status, code) in [
        (None, CONFLICT, "earlier_backups_missing"),
        (Some(&*for_second), FORBIDDEN, "wrong_signer"),
        (Some(&*of_other), FORBIDDEN, "wrong_account"),
        (Some("AQ"), StatusCode::BAD_REQUEST, "malformed"),
    ] {
        let reply = send(&to_third, earlier).await;
        reply.assert_refused(status, code);
    }
    let for_third = earlier(account.id, &third, &[&now.root, &account.root]);
    let reply = send(&to_third, Some(&for_third)).await;
    reply.assert_status(StatusCode::CREATED);

    let new = Account { root: third, ..now };
    let laptop = device_key();
    hub.add_device(&new, &laptop).await;
    let done = async |by: &SigningKey, of: AccountId, root: &SigningKey| {
        let path = format!("/identity/earlier-backups/{}", named(root));
        hub.send(hub.signed_request("DELETE", &path, String::new(), by, of))
            .await
    };
    let reply = done(&laptop, account.id, &new.root).await;
    reply.assert_refused(FORBIDDEN, "device_too_new");
    // One device is done with the keys of the change before, and the other
    // account has none.
    for (by, of, root) in [
        (&account.device, account.id, &now.root),
        (&other.device, other.id, &new.root),
    ] {
        done(by, of, root).await.assert_status(NO_CONTENT);
    }
    assert_eq!(kept().await, for_third);
    let reply = done(&account.device, account.id, &new.root).await;
    reply.assert_status(NO_CONTENT);
    assert_eq!(kept().await, Value::Null);
}

#[sqlx::test(migrations = false)]
async fn what_a_device_asks_stands_until_its_opener_is_in_the_list(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let (account, other) = (hub.create_account().await, hub.create_account().await);
    let phone = device_key();
    hub.add_device(&account, &phone).await;
    let (one, two) = (entry(&hub, &account, 1), entry(&hub, &account, 2));
    let first = list(&hub, &account, &[&one], 1);
    let reply = put(&hub, &account, &account.device, &first, &[&one]).await;
    reply.assert_status(NO_CONTENT);
    let told = told_devices(&hub).await;

    let foreign = Account {
        id: account.id,
        root: root_key(),
        device: device_key(),
    };
    for (entry, status, code) in [
        (&one, CONFLICT, "opener_in_use"),
        (&entry(&hub, &foreign, 2), FORBIDDEN, "opener_mismatch"),
    ] {
        let reply = asks(&hub, &account, &phone, entry).await;
        reply.assert_refused(status, code);
    }
    let path = "/identity/opener-request";
    let body = hub.asks(&account, &account.device, &two);
    let reply = hub.send(hub.put_request(&account, &phone, path, &body));
    reply.await.assert_refused(FORBIDDEN, "wrong_signer");
    assert_eq!(told_devices(&hub).await, told);

    // The last one counts, and a repeat is the answer that got lost.
    let reply = asks(&hub, &account, &phone, &entry(&hub, &account, 3)).await;
    reply.assert_status(NO_CONTENT);
    let body = hub.asks(&account, &phone, &two);
    for _ in 0..2 {
        let reply = hub.send(hub.put_request(&account, &phone, path, &body));
        reply.await.assert_status(NO_CONTENT);
    }
    assert_eq!(told_devices(&hub).await, told + 2);
    let request = json!({"device": named(&phone), "request": body["request"]});
    assert_eq!(read(&hub, &account).await["requests"], json!([request]));
    assert_eq!(asking(&hub, &other).await, [""; 0]);

    let second = list(&hub, &account, &[&one, &two], 2);
    let reply = put(&hub, &account, &account.device, &second, &[&two]).await;
    reply.assert_status(NO_CONTENT);
    assert_eq!(asking(&hub, &account).await, [""; 0]);
}

#[sqlx::test(migrations = false)]
async fn a_request_ends_with_a_no_with_its_device_and_after_a_week(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let (account, other) = (hub.create_account().await, hub.create_account().await);
    let (phone, laptop) = (device_key(), device_key());
    for (device, byte) in [(&phone, 1), (&laptop, 2)] {
        hub.add_device(&account, device).await;
        let reply = asks(&hub, &account, device, &entry(&hub, &account, byte)).await;
        reply.assert_status(NO_CONTENT);
    }
    let mut both = [named(&phone), named(&laptop)];
    both.sort();
    let drops = async |by: &SigningKey, of: AccountId, device: &SigningKey| {
        let path = format!("/identity/opener-requests/{}", named(device));
        hub.send(hub.signed_request("DELETE", &path, String::new(), by, of))
            .await
    };
    // A thief's new device cannot silence the owner's.
    let reply = drops(&laptop, account.id, &phone).await;
    reply.assert_refused(FORBIDDEN, "device_too_new");
    let reply = drops(&other.device, other.id, &phone).await;
    reply.assert_status(NO_CONTENT);
    assert_eq!(asking(&hub, &account).await, both);
    for (by, device) in [(&laptop, &laptop), (&account.device, &phone)] {
        let reply = drops(by, account.id, device).await;
        reply.assert_status(NO_CONTENT);
    }
    assert_eq!(asking(&hub, &account).await, [""; 0]);

    for (device, byte) in [(&phone, 1), (&laptop, 2)] {
        let reply = asks(&hub, &account, device, &entry(&hub, &account, byte)).await;
        reply.assert_status(NO_CONTENT);
    }
    let ended = sign_out(&laptop, account.id, hub.now());
    let reply = hub.sign_out(&account, &ended).await;
    reply.assert_status(StatusCode::CREATED);
    assert_eq!(asking(&hub, &account).await, [named(&phone)]);
    hub.clock.advance(MAX_OPENER_REQUEST_AGE_SECS + 299);
    assert_eq!(asking(&hub, &account).await, [named(&phone)]);
    hub.clock.advance(1);
    assert_eq!(asking(&hub, &account).await, [""; 0]);
}
