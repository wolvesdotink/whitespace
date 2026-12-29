//! Another root key for an organisation, with the real accounts: a planned
//! change, a replacement of a lost or stolen one, and what a thief can do.
//! `crates/modules/organisations/tests/verification.rs` has the website that
//! vouches for a replacement.

use crate::common;
use crate::organisation_accounts::{
    NOTIFICATIONS, handed, join, moderated, not_acting, of_org, post_of, receiver, refused,
    replaced, revoke, sealed, share_with, stored, suspend, voiced, with_voices,
};

use std::sync::Arc;
use std::time::Duration;

use axum::http::{StatusCode, header};
use common::devices::{Device, Setup, hex, manual_registry_with, request};
use common::organisations::{b64, key_id, path, tell, with_account};
use common::{Reply, get, lock_waiters};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::sync::Semaphore;
use ws_api::config::Limits;
use ws_crypto::{ContentHash, SignatureAlgorithm, SigningKey};
use ws_fetch::{Answer, CheckedAddress, Egress, FetchError};
use ws_organisations::{CodePlace, Organisations, ReadFuture, RecordFuture, WebsiteReader};
use ws_protocol::KeyId;
use ws_protocol::identity::{
    DeviceState, RecoveryAddress, RecoveryConsent, RootKeyChange, RootKeyChangeFields,
    RootKeyRecovery, RootKeyReplacement,
};
use ws_protocol::limits::MAX_ROOT_KEY_CHANGE_AGE_SECS;

use DeviceState::{Ended, GoesOn};

fn root_key() -> Arc<SigningKey> {
    Arc::new(SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap())
}

/// The organisation `org` once `root` is its root key.
fn under(org: &Device, root: &Arc<SigningKey>) -> Device {
    Device {
        account: org.account,
        key: SigningKey::from_random_seed(org.key.algorithm(), org.key.export_seed()),
        root: Arc::clone(root),
    }
}

/// What a change of `org` says that keeps its voice key alone, after the
/// change `previous`.
fn fields(setup: &Setup, org: &Device, previous: Option<&[u8]>) -> RootKeyChangeFields {
    RootKeyChangeFields {
        account: org.account,
        audience: setup.audience,
        previous_change: previous.map(ContentHash::of),
        signed_at: setup.now(),
        devices: vec![(key_id(org), GoesOn)],
        extensions: Vec::new(),
    }
}

fn planned(fields: RootKeyChangeFields, org: &Device, root: &SigningKey) -> Vec<u8> {
    let change = RootKeyChange::sign(fields, &org.root, root).unwrap();
    change.as_bytes().to_vec()
}

/// The way back by mail, which only a person has.
fn recovery(fields: RootKeyChangeFields, org: &Device, root: &SigningKey) -> Vec<u8> {
    let address = RecoveryAddress::WayBack(ContentHash::of(b"an address"));
    let (audience, account, at) = (fields.audience, fields.account, fields.signed_at);
    let consent = RecoveryConsent::new(audience, account, 1, address, at).unwrap();
    let consent = consent.sign(&org.root).unwrap();
    let old = org.root.verifying_key();
    let change = RootKeyRecovery::sign(fields, old, consent, root).unwrap();
    change.as_bytes().to_vec()
}

fn replacement(fields: RootKeyChangeFields, org: &Device, root: &SigningKey) -> Vec<u8> {
    let old = org.root.verifying_key();
    let change = RootKeyReplacement::sign(fields, old, root).unwrap();
    change.as_bytes().to_vec()
}

async fn change(setup: &Setup, by: &Device, org: &Device, envelope: &[u8]) -> Reply {
    let route = format!("{}/root-key-changes", path(org));
    tell(setup, by, "POST", &route, &json!({"change": b64(envelope)})).await
}

/// The changes of the root key that `by` reads.
async fn changes(setup: &Setup, by: &Device, org: &Device) -> Reply {
    let route = of_org("/identity/root-key-changes", org);
    setup.call(by, "GET", &route).await
}

#[sqlx::test(migrations = false)]
async fn an_owner_changes_the_root_key_and_the_voice_goes_on(pool: PgPool) {
    let site = moderated(pool).await;
    let org = with_account(&site).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let (admin, editor) = (setup.device().await, setup.device().await);
    let heir = setup.device().await;
    for (who, role) in [(&admin, "admin"), (&editor, "editor"), (&heir, "owner")] {
        join(setup, owner, who, &path(&org), role).await;
    }
    let key = receiver(setup, &heir).await;
    let voice = sealed(&org, &org.key, &key);
    stored(&share_with(setup, owner, &heir, &voice).await);
    stored(&share_with(setup, owner, &heir, &sealed(&org, &org.root, &key)).await);

    let root = root_key();
    let envelope = planned(fields(setup, &org, None), &org, &root);
    refused(
        &change(setup, &admin, &org, &envelope).await,
        403,
        "forbidden",
    );
    let stranger = setup.device().await;
    refused(
        &change(setup, &stranger, &org, &envelope).await,
        404,
        "not_found",
    );
    let recorded = change(setup, owner, &org, &envelope).await;
    assert_eq!(recorded.status, StatusCode::CREATED, "{:?}", recorded.body);
    let again = change(setup, &heir, &org, &envelope).await;
    assert_eq!(
        (again.status, again.json()),
        (StatusCode::OK, recorded.json())
    );

    // A root key leads to the account of a person alone.
    for key in [&org.root, &root] {
        let body = json!({"root_key": b64(key.verifying_key().as_bytes())}).to_string();
        let lookup = request("POST", "/identity/account-lookups", body, None);
        let found = setup.send(lookup).await;
        refused(&found, 404, "unknown_account");
    }

    refused(&revoke(setup, owner, &org).await, 403, "wrong_signer");
    let changed = under(&org, &root);
    refused(&revoke(setup, owner, &changed).await, 409, "last_voice_key");
    assert_eq!(handed(setup, &heir, &org).await, [b64(voice.as_bytes())]);
    post_of(setup, &editor, &changed).await;
    let served = format!(
        "/directory/accounts/{}/root-key",
        hex(org.account.as_bytes())
    );
    let served = setup.send(get(&served)).await.json();
    assert_eq!(served["changes"], json!([b64(&envelope)]));

    let shown = changes(setup, &admin, &org).await.json();
    let by = json!({"recorded_at": recorded.json()["recorded_at"], "replacement": false,
                    "changed_by": hex(owner.account.as_bytes())});
    assert_eq!(shown, json!({"changes": [by]}));
    not_acting(&changes(setup, &editor, &org).await);
    site.run_outbox().await;
    let about =
        json!({"kind": "organisation_key_changed", "organisation": hex(org.account.as_bytes())});
    for (who, told) in [(owner, 1), (&heir, 1), (&admin, 1), (&editor, 0)] {
        let list = site.own(who, NOTIFICATIONS).await;
        let list = list["notifications"].as_array().unwrap().iter();
        assert_eq!(list.filter(|entry| entry["about"] == about).count(), told);
    }

    let bundle = setup.export(owner).await.1.unwrap();
    let bundle = String::from_utf8_lossy(&bundle);
    assert!(
        bundle.contains(r#""organisation_root_key_change""#),
        "{bundle}"
    );
    let deleted = setup.send(setup.deletion(owner)).await;
    assert_eq!(deleted.status, StatusCode::ACCEPTED, "{:?}", deleted.body);
    let shown = changes(setup, &heir, &org).await.json();
    assert_eq!(shown["changes"][0]["changed_by"], Value::Null);
}

/// The hub looks at no website before everything else holds, so the last
/// answer shows that a replacement passed all of it.
#[sqlx::test(migrations = false)]
async fn a_change_of_the_root_key_is_refused_unless_it_keeps_the_voice(pool: PgPool) {
    let setup = with_voices(pool.clone()).await;
    let owner = setup.device().await;
    let org = voiced(&setup, &owner).await;
    let second = replaced(&setup, &owner, &org).await;
    let (old, current, theirs) = (key_id(&org), key_id(&second), key_id(&owner));
    let root = root_key();
    let good = || RootKeyChangeFields {
        devices: vec![(current, GoesOn), (old, Ended)],
        ..fields(&setup, &org, None)
    };
    let listing = |devices: Vec<(KeyId, DeviceState)>| RootKeyChangeFields { devices, ..good() };
    let late = good().signed_at.as_secs() - MAX_ROOT_KEY_CHANGE_AGE_SECS - 301;
    for (fields, status, code) in [
        (listing(vec![(current, GoesOn)]), 409, "voice_key_replaced"),
        (
            listing(vec![(current, Ended), (old, GoesOn)]),
            409,
            "voice_key_replaced",
        ),
        (
            listing(vec![(current, GoesOn), (old, GoesOn)]),
            409,
            "voice_key_replaced",
        ),
        (
            listing(vec![(current, GoesOn), (old, Ended), (theirs, Ended)]),
            403,
            "wrong_account",
        ),
        (
            RootKeyChangeFields {
                previous_change: Some(ContentHash::of(b"none")),
                ..good()
            },
            409,
            "broken_chain",
        ),
        (
            RootKeyChangeFields {
                account: owner.account,
                ..good()
            },
            403,
            "wrong_account",
        ),
        (
            RootKeyChangeFields {
                signed_at: ws_protocol::UnixTime::from_secs(late),
                ..good()
            },
            422,
            "expired",
        ),
    ] {
        for sign in [planned, replacement] {
            refused(
                &change(&setup, &owner, &org, &sign(fields.clone(), &org, &root)).await,
                status,
                code,
            );
        }
    }
    // Not even with the consent of its own root key.
    let ended = listing(vec![(current, Ended), (old, Ended)]);
    refused(
        &change(&setup, &owner, &org, &recovery(ended, &org, &root)).await,
        400,
        "wrong_structure_type",
    );
    let used = planned(good(), &org, &owner.root);
    refused(
        &change(&setup, &owner, &org, &used).await,
        409,
        "root_key_in_use",
    );
    let foreign = planned(good(), &under(&org, &root_key()), &root);
    refused(
        &change(&setup, &owner, &org, &foreign).await,
        403,
        "wrong_signer",
    );
    let tablet = setup.second_device(&owner).await;
    let whole = planned(good(), &org, &root);
    refused(
        &change(&setup, &tablet, &org, &whole).await,
        403,
        "device_too_new",
    );
    refused(
        &change(&setup, &owner, &owner, &whole).await,
        404,
        "not_found",
    );
    let heir = setup.device().await;
    join(&setup, &owner, &heir, &path(&org), "owner").await;
    suspend(&setup, &heir).await;
    refused(
        &change(&setup, &heir, &org, &whole).await,
        403,
        "account_suspended",
    );

    // Planned changes leave places for the way back.
    sqlx::query(
        "INSERT INTO identity.root_key_changes
             (account, number, envelope, hash, recorded_at, replaced_root_key)
         SELECT $1, n, '', sha256(n::text::bytea), 0, sha256(n::text::bytea)
         FROM generate_series(1, 24) n",
    )
    .bind(&org.account.as_bytes()[..])
    .execute(&pool)
    .await
    .unwrap();
    let last: Vec<u8> = sqlx::query_scalar("SELECT sha256('24'::bytea)")
        .fetch_one(&pool)
        .await
        .unwrap();
    let after = || RootKeyChangeFields {
        previous_change: Some(ContentHash::from_bytes(&last).unwrap()),
        ..good()
    };
    let one_more = planned(after(), &org, &root);
    refused(
        &change(&setup, &owner, &org, &one_more).await,
        409,
        "root_key_changes_over",
    );
    let way_back = replacement(after(), &org, &root);
    refused(
        &change(&setup, &owner, &org, &way_back).await,
        409,
        "website_unproven",
    );
}

/// Every website shows every code of a root key, in its DNS.
#[derive(Clone)]
struct Vouching {
    /// Gets a permit when a look starts.
    started: Arc<Semaphore>,
    /// A look ends when it can take a permit.
    finish: Arc<Semaphore>,
}

impl WebsiteReader for Vouching {
    fn read<'a>(&'a self, _: &'a CheckedAddress, _: CodePlace, _: &'a Egress) -> ReadFuture<'a> {
        Box::pin(async { Err::<Answer, _>(FetchError::Unavailable) })
    }

    fn has_record<'a>(
        &'a self,
        _: &'a CheckedAddress,
        place: CodePlace,
        _: &'a str,
        _: &'a Egress,
    ) -> RecordFuture<'a> {
        Box::pin(async move {
            self.started.add_permits(1);
            self.finish.acquire().await.unwrap().forget();
            Ok(place.record == "_whitespace-root-key")
        })
    }
}

/// Two owners of an organisation with a voice, whose website vouches for each
/// root key once a look takes one of the `permits`.
async fn vouched(pool: &PgPool, permits: usize) -> (Setup, Vouching, [Device; 3]) {
    let mut setup = with_voices(pool.clone()).await;
    let web = Vouching {
        started: Arc::new(Semaphore::new(0)),
        finish: Arc::new(Semaphore::new(permits)),
    };
    let clock = setup.clock.clone().unwrap();
    let registry = manual_registry_with(&clock, Organisations::with_reader(web.clone()));
    setup.app = ws_api::app(
        &registry,
        setup.state.clone().with_extension(ws_core::VoicesOpen),
        Limits::default(),
    )
    .unwrap();
    let (owner, other) = (setup.device().await, setup.device().await);
    let org = voiced(&setup, &owner).await;
    join(&setup, &owner, &other, &path(&org), "owner").await;
    for sql in [
        "UPDATE organisations.organisations SET website = 'https://example.org', website_code = '0'",
        "INSERT INTO organisations.verified_websites (website, organisation)
         SELECT website, id FROM organisations.organisations",
        "INSERT INTO organisations.proven_websites
         SELECT id, website, now() - interval '14 days' FROM organisations.organisations",
    ] {
        sqlx::query(sql).execute(pool).await.unwrap();
    }
    (setup, web, [owner, other, org])
}

/// The thief has a device of an owner that is not new, with the root key.
#[sqlx::test(migrations = false)]
async fn a_replacement_takes_the_root_key_back_from_a_thief(pool: PgPool) {
    let (setup, _, [owner, thief, org]) = vouched(&pool, 2).await;
    let stolen = root_key();
    let taken = planned(fields(&setup, &org, None), &org, &stolen);
    let reply = change(&setup, &thief, &org, &taken).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    let theirs = under(&org, &stolen);

    // Both name the thief's change, and the hub takes one of them. If the
    // thief was first, the owner names that one next.
    let (ours, again) = (root_key(), root_key());
    let back = replacement(fields(&setup, &org, Some(&taken)), &theirs, &ours);
    let second = planned(fields(&setup, &org, Some(&taken)), &theirs, &again);
    let (back, more) = tokio::join!(
        change(&setup, &owner, &org, &back),
        change(&setup, &thief, &org, &second),
    );
    let thief_first = more.status == StatusCode::CREATED;
    let (won, lost) = if thief_first {
        (more, back)
    } else {
        (back, more)
    };
    assert_eq!(won.status, StatusCode::CREATED, "{:?}", won.body);
    refused(&lost, 403, "wrong_signer");
    if thief_first {
        let back = fields(&setup, &org, Some(&second));
        let back = replacement(back, &under(&org, &again), &ours);
        look_now(&pool).await;
        let reply = change(&setup, &owner, &org, &back).await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    }
    let restored = under(&org, &ours);
    refused(
        &revoke(&setup, &owner, &restored).await,
        409,
        "last_voice_key",
    );
    let shown = changes(&setup, &owner, &org).await.json();
    let kinds = [
        &shown["changes"][0]["replacement"],
        &shown["changes"][1]["replacement"],
    ];
    assert_eq!(kinds, [&json!(true), &json!(false)]);
    post_of(&setup, &owner, &restored).await;
}

/// As if every owner had asked for their last look long ago.
async fn look_now(pool: &PgPool) {
    let ago = "UPDATE organisations.members SET root_key_look_at = NULL";
    sqlx::query(ago).execute(pool).await.unwrap();
}

/// The hub waits for a website for some seconds and holds no lock meanwhile, in
/// which the owner blocks the device that a thief has, or a moderator suspends
/// the owner.
#[sqlx::test(migrations = false)]
async fn a_device_that_ends_during_the_look_replaces_no_root_key(pool: PgPool) {
    let (setup, web, [owner, other, org]) = vouched(&pool, 0).await;
    let envelope = replacement(fields(&setup, &org, None), &org, &root_key());
    for (sql, status, code) in [
        (
            "INSERT INTO identity.waiting_revocations VALUES ($1, '', 9000000000)",
            403,
            "device_paused",
        ),
        (
            "INSERT INTO identity.suspensions
             SELECT account, account, 9000000000 FROM identity.device_keys WHERE key_id = $1",
            403,
            "account_suspended",
        ),
        (
            "INSERT INTO identity.revocations (key_id, kind, envelope, recorded_at)
             VALUES ($1, 'device_revocation', '', 0)",
            401,
            "wrong_signer",
        ),
    ] {
        look_now(&pool).await;
        let (reply, ()) = tokio::join!(change(&setup, &owner, &org, &envelope), async {
            tokio::time::timeout(Duration::from_secs(10), web.started.acquire())
                .await
                .expect("the hub looks at the website")
                .unwrap()
                .forget();
            let ended = sqlx::query(sql).bind(key_id(&owner).as_bytes().to_vec());
            ended.execute(&pool).await.unwrap();
            web.finish.add_permits(1);
        });
        refused(&reply, status, code);
        let sign_again = reply.headers.contains_key(header::WWW_AUTHENTICATE);
        assert_eq!(sign_again, status == 401);
        for sql in [
            "DELETE FROM identity.waiting_revocations",
            "DELETE FROM identity.suspensions",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
    }
    let shown = changes(&setup, &other, &org).await.json();
    assert_eq!(shown, json!({"changes": []}));
}

/// Both want one root key. The change of the organisation holds the owner's
/// account and waits, and the owner's own change comes then.
#[sqlx::test(migrations = false)]
async fn two_changes_to_one_root_key_wait_for_each_other_in_one_order(pool: PgPool) {
    let setup = with_voices(pool.clone()).await;
    let owner = setup.device().await;
    let org = voiced(&setup, &owner).await;
    let root = root_key();
    let of_org = planned(fields(&setup, &org, None), &org, &root);
    let own = b64(&planned(fields(&setup, &owner, None), &owner, &root));
    let route = format!(
        "/identity/accounts/{}/root-key-changes",
        hex(owner.account.as_bytes())
    );
    let mut held = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM organisations.organisations FOR UPDATE")
        .execute(&mut *held)
        .await
        .unwrap();
    let (of_org, own, ()) = tokio::join!(
        change(&setup, &owner, &org, &of_org),
        async {
            lock_waiters(&pool, 1).await;
            tell(&setup, &owner, "POST", &route, &json!({"change": own})).await
        },
        async {
            lock_waiters(&pool, 2).await;
            held.commit().await.unwrap();
        },
    );
    assert_eq!(of_org.status, StatusCode::CREATED, "{:?}", of_org.body);
    refused(&own, 409, "root_key_in_use");
}
