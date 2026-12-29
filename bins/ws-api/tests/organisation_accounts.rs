//! The account of an organisation with the real identity and organisations
//! modules: how owners decide about its voice key, how it ends, and who reads
//! and contests what a moderator decides about it. Then its money and that of a
//! project: who sets it up, who reads it, and what a decision or a handover changes.

use crate::common;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::comments::{comment, comment_id, review, send};
use common::devices::{self, Device, Setup, hex, manual_registry};
use common::organisations::{
    b64, key_id, limited, open_voices, organisation, path, reserve, tell, verify, with_account,
};
use common::reports::{Site, id, removal, removed, reversed, text};
use common::staff::staff_call;
use common::storage::{PROVIDER, TempDir, grant_body, manifest, photo_post, set_picture, upload};
use common::{LEGAL_TEXTS, Reply, get, hub, lock_waiters, relay, run_outbox, stories};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use ws_api::config::{ClassLimits, Limits, Quota, RateLimits};
use ws_api::hosted::Hosted;
use ws_api::metering::OutboxSink;
use ws_app::config::Vars;
use ws_app::legal::{LEGAL_TEXTS_DIR, LegalTexts};
use ws_core::payment_double::{Fault, InMemoryProvider};
use ws_core::{
    AccountStatus, AccountSuspended, AgreedParts, AgreedWork, Agreements, AppState, BalanceOwner,
    BalanceTransactionKind, BasisPoints, ChargeId, CheckoutId, CheckoutState, ConnectedAccountId,
    Currency, DisputeStatus, FixedRate, ForPartnership, LimitClass, LookupError, LookupFuture,
    Money, MonthMoney, OrganisationAccounts, PaidWorkOpen, PartMoney, PartName, PartStage,
    PartToPay, PaymentProvider, PayoutStatus, ProjectsOpen, ShareOffers, SubscriptionId,
    SubscriptionState, UsageKind, VoicesOpen, WebhookEvent, begin_write, parse_hex,
};
use ws_crypto::{DecapsulationKey, KemAlgorithm, SignatureAlgorithm, SigningKey};
use ws_fetch::{CheckedAddress, NodeObject, Pieces, Trial, Upload};
use ws_identity::{IdentityDirectory, IdentityVerifier, ManualClock};
use ws_media::{NodeAccess, NodeFuture, Nodes};
use ws_payments::{
    PartPayments, PaymentService, Seen, SupportKind, apply, closing_step, monthly_step, move_part,
    part_step, payout_step, refund_step, transfer_step,
};
use ws_protocol::http::LeaseResult;
use ws_protocol::identity::{DeviceRevocation, KeyShare, ReceivingKey};
use ws_protocol::limits::NEW_DEVICE_SECS;
use ws_protocol::post::{AspectRatio, Block, ImageBlock, Post, TextBlock};
use ws_protocol::story::{Story, StoryContent};
use ws_protocol::terms::{PartKind, Side, Terms as SignedWords, TermsSignature};
use ws_protocol::{
    AccountId, ConnectionStatement, ContentId, KeyId, MediaType, ProviderId, UnixTime,
    encode_connect_code,
};
use ws_storage::{UsageReport, UsageSink};

/// `by` revokes the voice key `org.key`.
pub(crate) async fn revoke(setup: &Setup, by: &Device, org: &Device) -> Reply {
    let revocation = DeviceRevocation::new(org.account, key_id(org), setup.now());
    let envelope = revocation.sign(&org.root).unwrap();
    let body = json!({"revocation": b64(envelope.as_bytes())});
    let path = format!("{}/voice-key/revocations", path(org));
    tell(setup, by, "POST", &path, &body).await
}

/// `by` invites `who` with `role` to the organisation or project at `path`,
/// and they accept. Returns the path of their membership.
pub(crate) async fn join(
    setup: &Setup,
    by: &Device,
    who: &Device,
    path: &str,
    role: &str,
) -> String {
    let who_id = hex(who.account.as_bytes());
    let body = json!({"account": who_id, "role": role});
    let invited = tell(setup, by, "POST", &format!("{path}/invitations"), &body).await;
    assert_eq!(invited.status, StatusCode::CREATED, "{:?}", invited.body);
    let accept = format!("{}/accept", invited.header("location"));
    let accepted = setup.call(who, "POST", &accept).await;
    assert_eq!(accepted.status, StatusCode::OK, "{:?}", accepted.body);
    format!("{path}/members/{who_id}")
}

/// What following `org`, reading whether `by` does, and reading how many do
/// answer `by`.
async fn follow(setup: &Setup, by: &Device, org: &Device) -> (StatusCode, Value, Value) {
    follow_page(setup, by, &hex(org.account.as_bytes())).await
}

/// [`follow`] for the page with this id.
async fn follow_page(setup: &Setup, by: &Device, id: &str) -> (StatusCode, Value, Value) {
    let path = format!("/social/following/{id}");
    let followed = setup.call(by, "PUT", &path).await.status;
    let following = setup.call(by, "GET", &path).await.json()["following"].clone();
    let count = setup.call(by, "GET", &format!("/social/pages/{id}")).await;
    (followed, following, count.json()["follower_count"].clone())
}

/// Whether the hub ended the account of `org`.
async fn ended(setup: &Setup, org: &Device) -> bool {
    let path = format!(
        "/identity/accounts/{}/deletion",
        hex(org.account.as_bytes())
    );
    let status = setup.send(common::get(&path)).await.status;
    assert!([StatusCode::OK, StatusCode::NOT_FOUND].contains(&status));
    status == StatusCode::OK
}

/// A hub on its own clock whose organisations have a voice and whose projects
/// can go public.
pub(crate) async fn with_voices(pool: PgPool) -> Setup {
    let clock = Arc::new(ManualClock::new(1_800_000_000));
    let settings = hub::settings(hub::certificates(1_800_000_000));
    let setup = Setup::start_manual(pool, clock.clone(), settings).await;
    let mut setup = setup.unwrap_or_else(|err| panic!("{err}"));
    let state = setup.state.clone().with_extension(VoicesOpen);
    let state = state.with_extension(ProjectsOpen);
    let limits = ws_api::config::Limits::default();
    setup.app = ws_api::app(&manual_registry(&clock), state, limits).unwrap();
    setup
}

#[sqlx::test(migrations = false)]
async fn no_organisation_of_a_hub_gets_a_voice_or_a_follower_yet(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let owner = setup.device().await;
    let (org, _) = organisation(&setup, &owner).await;
    for reply in [
        reserve(&setup, &owner, &org).await,
        revoke(&setup, &owner, &org).await,
    ] {
        let problem = reply.assert_problem(StatusCode::FORBIDDEN);
        assert_eq!(problem["code"], "voices_closed");
    }
    for list in [NOTIFICATIONS, STATEMENTS, "/costs/usage", "/media/nodes"] {
        let list = format!("{list}?organisation={}", id(&org));
        not_acting(&setup.call(&owner, "GET", &list).await);
    }
    verify(&setup, &org).await;
    let post = post_by(&setup, &org, &org, "Moss.");
    refused(&put(&setup, &owner, &post).await, 403, "wrong_account");
    let story = story_by(&setup, &org, &org, "Moss.");
    let story_id = stories::id(&story);
    let reply = stories::put(&setup, &owner, &story).await;
    refused(&reply, 403, "wrong_account");
    let of_org = format!("organisation={}", id(&org));
    let removed = post.0.replace("/posts/", "/posts/withheld/");
    for (method, path) in [
        ("DELETE", format!("{}?{of_org}", post.0)),
        ("GET", format!("{}/publisher?{of_org}", post.0)),
        ("GET", format!("{removed}?{of_org}")),
        ("DELETE", format!("/stories/{story_id}?{of_org}")),
        ("GET", format!("/stories/{story_id}/publisher?{of_org}")),
    ] {
        not_acting(&setup.call(&owner, method, &path).await);
    }
    let own = post_of(&setup, &owner, &owner).await;
    let new = post_by(&setup, &owner, &owner, "Lichen.");
    let page = id(&org);
    let detach = format!("/posts/{own}/pages/{page}");
    for reply in [
        attach(&setup, &owner, &own, [Some(&page), None], true).await,
        attach(&setup, &owner, &own, [None, None], false).await,
        put(&setup, &owner, &at(&new, [None, None])).await,
        setup.call(&owner, "DELETE", &detach).await,
        setup.call(&owner, "GET", "/posts/own").await,
    ] {
        refused(&reply, 404, "page_not_found");
    }
    let refused = (StatusCode::NOT_FOUND, json!(false), Value::Null);
    assert_eq!(follow(&setup, &owner, &org).await, refused);
}

#[sqlx::test(migrations = false)]
async fn an_organisation_is_followed_while_its_page_is_public(pool: PgPool) {
    let setup = with_voices(pool.clone()).await;
    let (owner, stranger) = (setup.device().await, setup.device().await);
    let (org, _) = organisation(&setup, &owner).await;
    let (yes, no, none) = (json!(true), json!(false), Value::Null);
    let hidden = (StatusCode::NOT_FOUND, no.clone(), none.clone());
    assert_eq!(follow(&setup, &stranger, &org).await, hidden);
    verify(&setup, &org).await;
    let began = (StatusCode::CREATED, yes, none.clone());
    assert_eq!(follow(&setup, &stranger, &org).await, began);
    // A moderator removes the page.
    sqlx::query("UPDATE organisations.organisations SET removed_by = '{x}'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(follow(&setup, &stranger, &org).await, hidden);
    let counted = (StatusCode::NOT_FOUND, no.clone(), json!(1));
    assert_eq!(follow(&setup, &owner, &org).await, counted);

    let closed = setup.call(&owner, "DELETE", &path(&org)).await;
    assert_eq!(closed.status, StatusCode::NO_CONTENT, "{:?}", closed.body);
    run_outbox(&pool).await;
    assert_eq!(
        follow(&setup, &stranger, &org).await,
        (StatusCode::GONE, no, none)
    );
    let left = "SELECT count(*) FROM social.follows";
    let left: i64 = sqlx::query_scalar(left).fetch_one(&pool).await.unwrap();
    assert_eq!(left, 0);
}

#[sqlx::test(migrations = false)]
async fn a_project_is_followed_once_it_is_public_and_until_it_goes(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let (owner, stranger) = (setup.device().await, setup.device().await);
    let body = json!({"name": "Moss Film", "creation_key": "02".repeat(16)});
    let project = tell(&setup, &owner, "POST", "/projects", &body).await;
    let id = project.json()["id"].as_str().unwrap().to_owned();
    let project = format!("/projects/{id}");
    // No hub publishes one before step 16 of decision 0007.
    let publication = format!("{project}/publication");
    let closed = setup.call(&owner, "PUT", &publication).await;
    let closed = closed.assert_problem(StatusCode::FORBIDDEN);
    assert_eq!(closed["code"], "projects_closed");

    let ask = async |by: &Device| follow_page(&setup, by, &id).await;
    let (no, none) = (json!(false), Value::Null);
    let hidden = (StatusCode::NOT_FOUND, no.clone(), none.clone());
    assert_eq!(ask(&stranger).await, hidden);
    sqlx::query("UPDATE projects.projects SET public_at = now()")
        .execute(&pool)
        .await
        .unwrap();
    let began = (StatusCode::CREATED, json!(true), none);
    assert_eq!(ask(&stranger).await, began);
    let count = format!("/social/pages/{id}");
    let counted = setup.call(&owner, "GET", &count).await;
    assert_eq!(counted.json()["follower_count"], 1);

    for route in ["archive", "leave"] {
        assert_eq!(ask(&stranger).await.1, true, "{route}");
        let path = format!("{project}/{route}");
        let done = setup.call(&owner, "POST", &path).await;
        assert_eq!(done.status, StatusCode::NO_CONTENT, "{route}");
    }
    run_outbox(&pool).await;
    assert_eq!(ask(&stranger).await, hidden);
}

/// `org` with a new voice key, which `owner` approved. The old one is not
/// revoked.
pub(crate) async fn replaced(setup: &Setup, owner: &Device, org: &Device) -> Device {
    let (next, enrolment) = setup.enrolment(org);
    let body = json!({"key_id": hex(key_id(&next).as_bytes()),
                      "replaces": hex(key_id(org).as_bytes())});
    let approval = format!("{}/voice-key/approval", path(org));
    let approved = tell(setup, owner, "PUT", &approval, &body).await;
    assert_eq!(approved.status, StatusCode::OK, "{:?}", approved.body);
    let enrolled = setup.send(enrolment).await;
    assert_eq!(enrolled.status, StatusCode::CREATED, "{:?}", enrolled.body);
    next
}

#[sqlx::test(migrations = false)]
async fn an_owner_gives_an_organisation_a_voice_key_and_replaces_it(pool: PgPool) {
    let setup = with_voices(pool).await;
    let owner = setup.device().await;
    let (org, enrolment) = organisation(&setup, &owner).await;
    let ok = |reply: Reply| assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    ok(reserve(&setup, &owner, &org).await);
    let enrolled = setup.send(enrolment).await;
    assert_eq!(enrolled.status, StatusCode::CREATED, "{:?}", enrolled.body);

    let next = replaced(&setup, &owner, &org).await;
    ok(revoke(&setup, &owner, &org).await);
    let last = revoke(&setup, &owner, &next).await;
    assert_eq!(
        last.assert_problem(StatusCode::CONFLICT)["code"],
        "last_voice_key"
    );

    assert!(!ended(&setup, &org).await);
    let closed = setup.call(&owner, "DELETE", &path(&org)).await;
    assert_eq!(closed.status, StatusCode::NO_CONTENT);
    assert!(ended(&setup, &org).await);
}

/// A new receiving key that names the account of `who`, signed by `signer`.
fn receiving_key_for(setup: &Setup, who: &Device, signer: &SigningKey) -> String {
    let key = DecapsulationKey::generate(KemAlgorithm::MlKem1024).unwrap();
    let key = ReceivingKey::new(who.account, key.encapsulation_key(), setup.now()).unwrap();
    b64(key.sign(signer).unwrap().as_bytes())
}

fn receiving_key(setup: &Setup, device: &Device) -> String {
    receiving_key_for(setup, device, &device.key)
}

/// `by` names the receiving key `envelope`.
async fn name_key(setup: &Setup, by: &Device, envelope: &str) -> Reply {
    let body = json!({"receiving_key": envelope});
    tell(setup, by, "PUT", "/identity/receiving-key", &body).await
}

/// `devices` each name a new receiving key. Returns the keys.
async fn named(setup: &Setup, devices: &[&Device]) -> Vec<String> {
    let mut keys = Vec::new();
    for device in devices {
        let key = receiving_key(setup, device);
        let reply = name_key(setup, device, &key).await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);
        keys.push(key);
    }
    keys
}

pub(crate) fn of_org(path: &str, org: &Device) -> String {
    format!("{path}?organisation={}", id(org))
}

/// The receiving keys that `by` is shown for `org`, over all pages.
async fn receivers(setup: &Setup, by: &Device, org: &Device) -> Vec<String> {
    let path = of_org("/identity/receiving-keys", org);
    let (mut page, mut keys) = (path.clone(), Vec::new());
    loop {
        let reply = setup.call(by, "GET", &page).await;
        assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
        let list = reply.json();
        for device in list["devices"].as_array().unwrap() {
            keys.push(device["receiving_key"].as_str().unwrap().to_owned());
        }
        match list["next_cursor"].as_str() {
            Some(cursor) => page = format!("{path}&cursor={cursor}"),
            None => break,
        }
    }
    keys.sort();
    keys
}

fn sorted(keys: &[&String]) -> Vec<String> {
    let mut keys: Vec<String> = keys.iter().map(|key| (*key).clone()).collect();
    keys.sort();
    keys
}

/// An organisation of `owner` with an account, on a hub without a moderator.
pub(crate) async fn voiced(setup: &Setup, owner: &Device) -> Device {
    let (org, enrolment) = organisation(setup, owner).await;
    let reserved = reserve(setup, owner, &org).await;
    assert_eq!(reserved.status, StatusCode::OK, "{:?}", reserved.body);
    let enrolled = setup.send(enrolment).await;
    assert_eq!(enrolled.status, StatusCode::CREATED, "{:?}", enrolled.body);
    org
}

#[sqlx::test(migrations = false)]
async fn a_closed_hub_passes_on_no_key_of_an_organisation_that_has_an_account(pool: PgPool) {
    let mut setup = with_voices(pool).await;
    let owner = setup.device().await;
    let org = voiced(&setup, &owner).await;
    let clock = setup.clock.clone().unwrap();
    let limits = ws_api::config::Limits::default();
    setup.app = ws_api::app(&manual_registry(&clock), setup.state.clone(), limits).unwrap();
    for route in ["receiving-keys", "key-shares", "voice-key"] {
        let route = of_org(&format!("/identity/{route}"), &org);
        not_acting(&setup.call(&owner, "GET", &route).await);
    }
    not_acting(&name_key(&setup, &owner, &receiving_key(&setup, &owner)).await);
    let to = DecapsulationKey::generate(KemAlgorithm::MlKem1024).unwrap();
    let share = sealed(&org, &org.key, &to);
    not_acting(&share_with(&setup, &owner, &owner, &share).await);
}

#[sqlx::test(migrations = false)]
async fn whoever_shares_the_voice_key_sees_the_devices_that_may_publish_now(pool: PgPool) {
    let setup = with_voices(pool).await;
    let owner = setup.device().await;
    let org = voiced(&setup, &owner).await;
    let [admin, editor, member] = [
        setup.device().await,
        setup.device().await,
        setup.device().await,
    ];
    for (who, role) in [(&admin, "admin"), (&editor, "editor"), (&member, "member")] {
        join(&setup, &owner, who, &path(&org), role).await;
    }
    let phone = setup.second_device(&editor).await;
    let keys = named(&setup, &[&owner, &admin, &editor, &phone, &member]).await;
    let may_publish = sorted(&[&keys[0], &keys[1], &keys[2], &keys[3]]);
    for by in [&owner, &admin] {
        assert_eq!(receivers(&setup, by, &org).await, may_publish);
    }
    let list = of_org("/identity/receiving-keys", &org);
    let list = setup.call(&admin, "GET", &list).await.json();
    let devices = list["devices"].as_array().unwrap().iter();
    let owners: Vec<&Value> = devices.filter(|device| device["owner"] == true).collect();
    assert_eq!(owners.len(), 1);
    assert_eq!(owners[0]["receiving_key"], *keys[0]);
    for by in [&editor, &member] {
        let list = of_org("/identity/receiving-keys", &org);
        not_acting(&setup.call(by, "GET", &list).await);
    }
    // The new phone asks to end the editor's first device, which pauses it.
    assert_eq!(block(&setup, &phone, &editor).await, StatusCode::ACCEPTED);
    let shown = sorted(&[&keys[0], &keys[1], &keys[3]]);
    assert_eq!(receivers(&setup, &owner, &org).await, shown);
    setup.revoke(&phone).await;
    let shown = sorted(&[&keys[0], &keys[1]]);
    assert_eq!(receivers(&setup, &owner, &org).await, shown);
    suspend(&setup, &admin).await;
    assert_eq!(receivers(&setup, &owner, &org).await, [keys[0].clone()]);
}

#[sqlx::test(migrations = false)]
async fn a_long_list_of_receiving_devices_comes_in_pages(pool: PgPool) {
    let setup = with_voices(pool).await;
    let owner = setup.device().await;
    let org = voiced(&setup, &owner).await;
    let editors = [setup.device().await, setup.device().await];
    let mut keys = named(&setup, &[&owner, &editors[0], &editors[1]]).await;
    for editor in &editors {
        join(&setup, &owner, editor, &path(&org), "editor").await;
        for _ in 0..9 {
            let device = setup.second_device(editor).await;
            keys.extend(named(&setup, &[&device]).await);
        }
    }
    keys.sort();
    assert_eq!(receivers(&setup, &owner, &org).await, keys);
}

#[sqlx::test(migrations = false)]
async fn a_receiving_key_is_the_one_its_device_signed_last(pool: PgPool) {
    let setup = with_voices(pool).await;
    let (owner, other) = (setup.device().await, setup.device().await);
    let org = voiced(&setup, &owner).await;
    let mut old = named(&setup, &[&owner]).await;
    let clock = setup.clock.as_ref().unwrap();
    clock.advance(1000);
    let early = receiving_key(&setup, &owner);
    clock.set(1_800_000_000);
    let second = setup.second_device(&owner).await;
    let of_other = receiving_key_for(&setup, &other, &second.key);
    for (by, envelope, status, code) in [
        (&second, receiving_key(&setup, &owner), 403, "wrong_signer"),
        (&second, of_other, 403, "wrong_account"),
        (&owner, early, 422, "not_yet_valid"),
    ] {
        refused(&name_key(&setup, by, &envelope).await, status, code);
    }
    assert_eq!(receivers(&setup, &owner, &org).await, old);
    old = named(&setup, &[&owner]).await;
    assert_eq!(receivers(&setup, &owner, &org).await, old);
    let (_, bundle) = setup.export(&owner).await;
    let bundle = String::from_utf8(bundle.unwrap()).unwrap();
    let kept = bundle.lines().filter(|line| line.contains(&old[0]));
    assert_eq!(kept.count(), 1);
    clock.advance(1000);
    let list = of_org("/identity/receiving-keys", &org);
    let list = setup.call(&owner, "GET", &list).await.json();
    assert_eq!(list["devices"][0]["recorded_at"], json!(1_800_000_000));
}

/// `device` names a receiving key of its own. Returns the key.
pub(crate) async fn receiver(setup: &Setup, device: &Device) -> DecapsulationKey {
    let key = DecapsulationKey::generate(KemAlgorithm::MlKem1024).unwrap();
    let named = name_key(setup, device, &naming(setup, device, &key)).await;
    assert_eq!(named.status, StatusCode::NO_CONTENT, "{:?}", named.body);
    key
}

fn naming(setup: &Setup, device: &Device, key: &DecapsulationKey) -> String {
    let key = ReceivingKey::new(device.account, key.encapsulation_key(), setup.now()).unwrap();
    b64(key.sign(&device.key).unwrap().as_bytes())
}

pub(crate) fn sealed(org: &Device, key: &SigningKey, to: &DecapsulationKey) -> KeyShare {
    KeyShare::seal(org.account, key, to.encapsulation_key()).unwrap()
}

/// `by` passes on `share` to the device `to`.
pub(crate) async fn share_with(setup: &Setup, by: &Device, to: &Device, share: &KeyShare) -> Reply {
    let route = format!("/identity/key-shares/{}", hex(key_id(to).as_bytes()));
    let body = json!({"share": b64(share.as_bytes())});
    tell(setup, by, "PUT", &route, &body).await
}

/// `by` asks to end `device`, both of one person.
async fn block(setup: &Setup, by: &Device, device: &Device) -> StatusCode {
    let revocation = DeviceRevocation::new(device.account, key_id(device), setup.now());
    let revocation = revocation.sign(&device.root).unwrap();
    let body = json!({"revocation": b64(revocation.as_bytes())});
    let revocations = format!("/identity/accounts/{}/revocations", id(device));
    tell(setup, by, "POST", &revocations, &body).await.status
}

/// `device` says that its share of the key `key` of `org` did not open.
async fn drop_share(setup: &Setup, device: &Device, org: &Device, key: &str) -> Reply {
    let route = format!("{}&key_id={key}", of_org("/identity/key-shares", org));
    setup.call(device, "DELETE", &route).await
}

#[track_caller]
pub(crate) fn stored(reply: &Reply) {
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);
}

/// The shares of the keys of `org` that `device` is handed.
pub(crate) async fn handed(setup: &Setup, device: &Device, org: &Device) -> Vec<String> {
    let reply = setup
        .call(device, "GET", &of_org("/identity/key-shares", org))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    serde_json::from_value(reply.json()["shares"].clone()).unwrap()
}

/// The kinds of shares that `by` is told `device` has.
async fn shared(setup: &Setup, by: &Device, org: &Device, device: &Device) -> Value {
    let list = of_org("/identity/receiving-keys", org);
    let list = setup.call(by, "GET", &list).await.json();
    let device = hex(key_id(device).as_bytes());
    let found = list["devices"].as_array().unwrap().iter();
    let mut found = found.filter(|entry| entry["key_id"] == json!(device));
    found.next().unwrap()["shares"].clone()
}

#[sqlx::test(migrations = false)]
async fn a_shared_key_reaches_the_device_it_was_sealed_to_and_no_other(pool: PgPool) {
    let setup = with_voices(pool).await;
    let (owner, admin) = (setup.device().await, setup.device().await);
    let (heir, member) = (setup.device().await, setup.device().await);
    let org = voiced(&setup, &owner).await;
    for (who, role) in [(&admin, "admin"), (&heir, "owner"), (&member, "member")] {
        join(&setup, &owner, who, &path(&org), role).await;
    }
    let tablet = setup.second_device(&heir).await;
    let key = receiver(&setup, &heir).await;
    receiver(&setup, &tablet).await;
    let voice = sealed(&org, &org.key, &key);
    let root = sealed(&org, &org.root, &key);
    stored(&share_with(&setup, &admin, &heir, &voice).await);
    stored(&share_with(&setup, &owner, &heir, &root).await);
    let shares = [b64(voice.as_bytes()), b64(root.as_bytes())];
    assert_eq!(handed(&setup, &heir, &org).await, shares);
    assert_eq!(handed(&setup, &tablet, &org).await, [""; 0]);
    let list = of_org("/identity/key-shares", &org);
    not_acting(&setup.call(&member, "GET", &list).await);
    let opened = voice.open(&org.account, org.key.verifying_key(), &key);
    assert_eq!(opened.unwrap().verifying_key(), org.key.verifying_key());
    let both = json!(["voice", "root"]);
    assert_eq!(shared(&setup, &owner, &org, &heir).await, both);
    assert_eq!(shared(&setup, &admin, &org, &heir).await, json!(["voice"]));
    let (_, bundle) = setup.export(&heir).await;
    let bundle = String::from_utf8(bundle.unwrap()).unwrap();
    let kept = bundle.lines().filter(|line| line.contains("key_share"));
    assert_eq!(kept.count(), 2);
    assert!(!bundle.contains(&shares[0]) && !bundle.contains(&shares[1]));
}

#[sqlx::test(migrations = false)]
async fn a_key_goes_only_from_whoever_may_share_it_to_whoever_may_hold_it(pool: PgPool) {
    let setup = with_voices(pool).await;
    let (owner, admin) = (setup.device().await, setup.device().await);
    let (editor, member) = (setup.device().await, setup.device().await);
    let org = voiced(&setup, &owner).await;
    for (who, role) in [(&admin, "admin"), (&editor, "editor"), (&member, "member")] {
        join(&setup, &owner, who, &path(&org), role).await;
    }
    let old = receiver(&setup, &editor).await;
    let to_editor = receiver(&setup, &editor).await;
    let to_admin = receiver(&setup, &admin).await;
    let to_member = receiver(&setup, &member).await;
    let next = replaced(&setup, &owner, &org).await;
    let voice = |to| sealed(&org, &next.key, to);
    let absent = Device {
        account: editor.account,
        key: SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap(),
        root: Arc::clone(&editor.root),
    };
    let not_found = (404, "organisation_not_found");
    let nobody = (409, "not_a_recipient");
    let false_root = SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap();
    for (by, to, share, (status, code)) in [
        (&editor, &editor, voice(&to_editor), not_found),
        (
            &admin,
            &admin,
            sealed(&org, &org.root, &to_admin),
            not_found,
        ),
        (&owner, &admin, sealed(&org, &org.root, &to_admin), nobody),
        (&admin, &member, voice(&to_member), nobody),
        (&admin, &absent, voice(&to_editor), nobody),
        (&admin, &editor, voice(&old), nobody),
        (
            &admin,
            &editor,
            sealed(&org, &org.key, &to_editor),
            (409, "voice_key_replaced"),
        ),
        (
            &owner,
            &owner,
            sealed(&org, &false_root, &to_admin),
            (403, "wrong_account"),
        ),
    ] {
        refused(&share_with(&setup, by, to, &share).await, status, code);
    }
    stored(&share_with(&setup, &admin, &editor, &voice(&to_editor)).await);
    suspend(&setup, &editor).await;
    let late = share_with(&setup, &admin, &editor, &voice(&to_editor)).await;
    refused(&late, 409, "not_a_recipient");
}

#[sqlx::test(migrations = false)]
async fn a_share_ends_with_what_it_rests_on(pool: PgPool) {
    let setup = with_voices(pool).await;
    let (owner, heir) = (setup.device().await, setup.device().await);
    let mut org = voiced(&setup, &owner).await;
    let place = join(&setup, &owner, &heir, &path(&org), "owner").await;
    let mut key = receiver(&setup, &heir).await;
    let role = async |role: &str| {
        let body = json!({"role": role});
        let set = tell(&setup, &owner, "PUT", &place, &body).await;
        assert_eq!(set.status, StatusCode::OK, "{:?}", set.body);
    };
    let share = async |org: &Device, key: &DecapsulationKey| {
        for shared in [&org.key, &*org.root] {
            stored(&share_with(&setup, &owner, &heir, &sealed(org, shared, key)).await);
        }
    };
    let kinds = async |org: &Device| shared(&setup, &owner, org, &heir).await;

    share(&org, &key).await;
    // The same key again, as an app does that did not get the answer.
    stored(&name_key(&setup, &heir, &naming(&setup, &heir, &key)).await);
    assert_eq!(kinds(&org).await, json!(["voice", "root"]));
    role("editor").await;
    role("owner").await;
    assert_eq!(kinds(&org).await, json!(["voice"]));
    role("member").await;
    role("owner").await;
    assert_eq!(kinds(&org).await, json!([]));

    share(&org, &key).await;
    org = replaced(&setup, &owner, &org).await;
    assert_eq!(kinds(&org).await, json!(["root"]));

    share(&org, &key).await;
    key = receiver(&setup, &heir).await;
    assert_eq!(kinds(&org).await, json!([]));

    share(&org, &key).await;
    let left = setup.call(&owner, "DELETE", &place).await;
    assert_eq!(left.status, StatusCode::NO_CONTENT, "{:?}", left.body);
    join(&setup, &owner, &heir, &path(&org), "owner").await;
    assert_eq!(kinds(&org).await, json!([]));

    share(&org, &key).await;
    let mut conn = setup.state.pool().acquire().await.unwrap();
    let suspension = setup.state.account_suspension().unwrap();
    let closed = suspension.suspend(&mut conn, &heir.account, [7; 16], None);
    assert!(closed.await.unwrap());
    suspension.lift(&mut conn, [7; 16]).await.unwrap();
    assert_eq!(kinds(&org).await, json!([]));

    // Nothing is left to ask for these: a share that stayed would fail them.
    share(&org, &key).await;
    setup.revoke(&heir).await;
    receiver(&setup, &owner).await;
    let to = receiver(&setup, &owner).await;
    stored(&share_with(&setup, &owner, &owner, &sealed(&org, &org.key, &to)).await);
    let closed = setup.call(&owner, "DELETE", &path(&org)).await;
    assert_eq!(closed.status, StatusCode::NO_CONTENT, "{:?}", closed.body);
    assert!(ended(&setup, &org).await);
}

#[sqlx::test(migrations = false)]
async fn owners_and_admins_learn_that_a_new_device_got_a_key(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let org = with_account(&site).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let (admin, editor) = (setup.device().await, setup.device().await);
    let place = join(setup, owner, &admin, &path(&org), "admin").await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    let share = async |to: &Device| {
        let key = receiver(setup, to).await;
        stored(&share_with(setup, owner, to, &sealed(&org, &org.key, &key)).await);
        key
    };
    // The ids of the notifications that `who` reads of it.
    let told = async |who: &Device| {
        site.run_outbox().await;
        let list = site.own(who, NOTIFICATIONS).await;
        let about = json!({"kind": "key_shared", "organisation": hex(org.account.as_bytes())});
        let list = list["notifications"].as_array().unwrap().iter();
        let list = list.filter(|entry| entry["about"] == about);
        list.map(|entry| entry["id"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };

    share(&editor).await;
    let old = setup.second_device(&editor).await;
    let age = "UPDATE identity.device_keys SET recorded_at = recorded_at - $1";
    let age = sqlx::query(age).bind(i64::try_from(NEW_DEVICE_SECS).unwrap());
    age.execute(&pool).await.unwrap();
    share(&old).await;
    assert_eq!(told(owner).await, [0; 0]);

    let new = setup.second_device(&editor).await;
    let key = share(&new).await;
    let first = told(owner).await;
    assert_eq!((first.len(), told(&admin).await.len()), (1, 1));
    assert_eq!(told(&editor).await, [0; 0]);

    // The outbox has whole seconds of the system, in which nothing may move.
    let earlier = "UPDATE notifications.notifications SET made_at = 0";
    sqlx::query(earlier).execute(&pool).await.unwrap();
    let again = sealed(&org, &org.key, &key);
    stored(&share_with(setup, &admin, &new, &again).await);
    assert_eq!(told(owner).await, first);
    stored(&drop_share(setup, &new, &org, &hex(key_id(&org).as_bytes())).await);
    stored(&share_with(setup, &admin, &new, &again).await);
    assert_eq!(told(owner).await, first);
    share(&setup.second_device(&editor).await).await;
    let second = told(owner).await;
    assert!(second.len() == 1 && second[0] > first[0], "{second:?}");

    let lower = json!({"role": "editor"});
    let lowered = tell(setup, owner, "PUT", &place, &lower).await;
    assert_eq!(lowered.status, StatusCode::OK, "{:?}", lowered.body);
    assert_eq!(told(&admin).await, [0; 0]);
}

/// The clock stands still, so its row holds the current value already. A later
/// reading of the same transaction could still move it, and would then wait for
/// an enrolment that holds the row and waits for the shares.
#[sqlx::test(migrations = false)]
async fn an_end_holds_the_clock_from_before_it_deletes_shares(pool: PgPool) {
    let setup = with_voices(pool.clone()).await;
    let owner = setup.device().await;
    let org = voiced(&setup, &owner).await.account;
    let taken = async || {
        let probe = sqlx::query("SELECT 1 FROM identity.clock FOR UPDATE NOWAIT");
        probe.execute(&pool).await.is_err()
    };

    let mut tx = begin_write(&pool).await.unwrap();
    let suspension = setup.state.account_suspension().unwrap();
    let closed = suspension.suspend(&mut tx, &owner.account, [7; 16], None);
    assert!(closed.await.unwrap());
    assert!(taken().await);
    tx.rollback().await.unwrap();

    let mut tx = begin_write(&pool).await.unwrap();
    assert!(!taken().await);
    let accounts = IdentityDirectory::new();
    accounts.end(&mut tx, &org).await.unwrap();
    assert!(taken().await);
}

#[sqlx::test(migrations = false)]
async fn an_owner_alone_reads_which_voice_key_is_current(pool: PgPool) {
    let setup = with_voices(pool).await;
    let (owner, admin) = (setup.device().await, setup.device().await);
    let org = voiced(&setup, &owner).await;
    join(&setup, &owner, &admin, &path(&org), "admin").await;
    let route = of_org("/identity/voice-key", &org);
    let current = async || setup.call(&owner, "GET", &route).await.json()["key_id"].clone();
    assert_eq!(current().await, hex(key_id(&org).as_bytes()));
    let next = replaced(&setup, &owner, &org).await;
    assert_eq!(current().await, hex(key_id(&next).as_bytes()));
    not_acting(&setup.call(&admin, "GET", &route).await);
    let unnamed = setup.call(&owner, "GET", "/identity/voice-key").await;
    refused(&unnamed, 400, "malformed");
}

const DAY: u64 = 86_400;

/// The start of the day `number` days after the one on which the test starts.
fn day(number: u64) -> Value {
    json!((1_800_000_000 / DAY + number) * DAY)
}

/// What `owner` reads of the day since which the voice key of `org` is due.
async fn replace_since(setup: &Setup, owner: &Device, org: &Device) -> Value {
    let route = of_org("/identity/voice-key", org);
    setup.call(owner, "GET", &route).await.json()["replace_since"].clone()
}

#[sqlx::test(migrations = false)]
async fn an_owner_reads_since_when_the_voice_key_should_be_replaced(pool: PgPool) {
    let setup = with_voices(pool).await;
    let clock = setup.clock.as_ref().unwrap();
    let owner = setup.device().await;
    let mut org = voiced(&setup, &owner).await;
    let other = voiced(&setup, &owner).await;
    let share = async |org: &Device, to: &Device| {
        let key = receiver(&setup, to).await;
        stored(&share_with(&setup, &owner, to, &sealed(org, &org.key, &key)).await);
    };
    let since = async |org: &Device| replace_since(&setup, &owner, org).await;
    let gone = async |place: &str| {
        let left = setup.call(&owner, "DELETE", place).await;
        assert_eq!(left.status, StatusCode::NO_CONTENT, "{:?}", left.body);
    };

    let (editor, idle) = (setup.device().await, setup.device().await);
    let place = join(&setup, &owner, &editor, &path(&org), "editor").await;
    let without = join(&setup, &owner, &idle, &path(&org), "editor").await;
    join(&setup, &owner, &editor, &path(&other), "editor").await;
    // None of these leaves the key with somebody who should not have it.
    share(&org, &editor).await;
    share(&org, &editor).await;
    stored(&drop_share(&setup, &editor, &org, &hex(key_id(&org).as_bytes())).await);
    let browser = setup.second_device(&editor).await;
    share(&org, &browser).await;
    setup.revoke(&browser).await;
    gone(&without).await;
    assert_eq!(since(&org).await, Value::Null);

    share(&org, &editor).await;
    clock.advance(DAY);
    gone(&place).await;
    assert_eq!(since(&org).await, day(1));
    assert_eq!(since(&other).await, Value::Null);

    // The first loss counts until a new key takes over.
    join(&setup, &owner, &editor, &path(&org), "editor").await;
    let phone = setup.second_device(&editor).await;
    share(&org, &phone).await;
    clock.advance(DAY);
    assert_eq!(block(&setup, &editor, &phone).await, StatusCode::CREATED);
    assert_eq!(since(&org).await, day(1));
    org = replaced(&setup, &owner, &org).await;
    assert_eq!(since(&org).await, Value::Null);

    let closed = setup.device().await;
    join(&setup, &owner, &closed, &path(&org), "admin").await;
    share(&org, &closed).await;
    clock.advance(DAY);
    let mut conn = setup.state.pool().acquire().await.unwrap();
    let suspension = setup.state.account_suspension().unwrap();
    let ended = suspension.suspend(&mut conn, &closed.account, [7; 16], None);
    assert!(ended.await.unwrap());
    assert_eq!(since(&org).await, day(3));

    org = replaced(&setup, &owner, &org).await;
    let phone = setup.second_device(&editor).await;
    share(&org, &phone).await;
    clock.advance(DAY);
    assert_eq!(block(&setup, &editor, &phone).await, StatusCode::CREATED);
    assert_eq!(since(&org).await, day(4));
}

#[sqlx::test(migrations = false)]
async fn a_device_that_had_the_voice_key_counts_as_lost_however_it_ends(pool: PgPool) {
    let setup = with_voices(pool).await;
    let owner = setup.device().await;
    let mut org = voiced(&setup, &owner).await;
    let editor = setup.device().await;
    let place = join(&setup, &owner, &editor, &path(&org), "editor").await;
    let share = async |org: &Device, to: &Device| {
        let key = receiver(&setup, to).await;
        stored(&share_with(&setup, &owner, to, &sealed(org, &org.key, &key)).await);
    };
    let since = async |org: &Device| replace_since(&setup, &owner, org).await;

    // A block that a new device asks for counts once its wait is over.
    let phone = setup.second_device(&editor).await;
    share(&org, &editor).await;
    let ask = async || block(&setup, &phone, &editor).await;
    assert_eq!(ask().await, StatusCode::ACCEPTED);
    assert_eq!(since(&org).await, Value::Null);
    setup.clock.as_ref().unwrap().advance(NEW_DEVICE_SECS);
    assert_eq!(ask().await, StatusCode::OK);
    assert_eq!(since(&org).await, day(NEW_DEVICE_SECS / DAY));

    // So does one that a sign-out overtakes, which can be the thief's.
    org = replaced(&setup, &owner, &org).await;
    let tablet = setup.second_device(&phone).await;
    share(&org, &phone).await;
    assert_eq!(block(&setup, &tablet, &phone).await, StatusCode::ACCEPTED);
    assert_eq!(since(&org).await, Value::Null);
    setup.revoke(&phone).await;
    assert_eq!(since(&org).await, day(NEW_DEVICE_SECS / DAY));

    // And a device that named another receiving key after it got the key.
    org = replaced(&setup, &owner, &org).await;
    share(&org, &tablet).await;
    receiver(&setup, &tablet).await;
    assert_eq!(handed(&setup, &tablet, &org).await, [""; 0]);
    let left = setup.call(&owner, "DELETE", &place).await;
    assert_eq!(left.status, StatusCode::NO_CONTENT, "{:?}", left.body);
    assert_eq!(since(&org).await, day(NEW_DEVICE_SECS / DAY));
}

#[sqlx::test(migrations = false)]
async fn a_device_says_that_a_key_did_not_open_and_gets_it_again(pool: PgPool) {
    let setup = with_voices(pool).await;
    let (owner, heir) = (setup.device().await, setup.device().await);
    let org = voiced(&setup, &owner).await;
    join(&setup, &owner, &heir, &path(&org), "owner").await;
    let tablet = setup.second_device(&heir).await;
    let share = async |to: &Device, key: &DecapsulationKey, of: &SigningKey| {
        stored(&share_with(&setup, &owner, to, &sealed(&org, of, key)).await);
    };
    let kinds = async |of: &Device| shared(&setup, &owner, &org, of).await;
    let (key, other) = (
        receiver(&setup, &heir).await,
        receiver(&setup, &tablet).await,
    );
    share(&heir, &key, &org.key).await;
    share(&heir, &key, &org.root).await;
    share(&tablet, &other, &org.key).await;

    refused(
        &drop_share(&setup, &heir, &org, "voice").await,
        400,
        "malformed",
    );
    // One of another key, such as of an earlier voice key, drops nothing.
    let earlier = hex(key_id(&heir).as_bytes());
    stored(&drop_share(&setup, &heir, &org, &earlier).await);
    assert_eq!(kinds(&heir).await, json!(["voice", "root"]));
    let voice = hex(key_id(&org).as_bytes());
    stored(&drop_share(&setup, &heir, &org, &voice).await);
    assert_eq!(kinds(&heir).await, json!(["root"]));
    assert_eq!(kinds(&tablet).await, json!(["voice"]));
    assert_eq!(handed(&setup, &heir, &org).await.len(), 1);
    share(&heir, &key, &org.key).await;
    assert_eq!(kinds(&heir).await, json!(["voice", "root"]));
}

#[sqlx::test(migrations = false)]
async fn a_new_device_takes_no_organisation_and_no_project_from_its_owner(pool: PgPool) {
    let setup = with_voices(pool).await;
    let (owner, partner) = (setup.device().await, setup.device().await);
    let thief = setup.device().await;
    let (org, _) = organisation(&setup, &owner).await;
    let body = json!({"name": "Moss Film", "creation_key": "02".repeat(16)});
    let project = tell(&setup, &owner, "POST", "/projects", &body).await;
    let project = format!("/projects/{}", project.json()["id"].as_str().unwrap());
    let new = setup.second_device(&owner).await;
    // Everything below the role of admin is open to it.
    let partner = join(&setup, &owner, &partner, &path(&org), "owner").await;
    let member = join(&setup, &new, &thief, &path(&org), "editor").await;
    let contributor = join(&setup, &new, &thief, &project, "contributor").await;
    let as_role = |role| json!({"account": "ab".repeat(16), "role": role});
    let invitations = format!("{}/invitations", path(&org));
    let publication = format!("{project}/publication");
    let archive = format!("{project}/archive");
    let (to_owner, to_admin) = (json!({"role": "owner"}), json!({"role": "admin"}));
    for reply in [
        reserve(&setup, &new, &org).await,
        revoke(&setup, &new, &org).await,
        tell(&setup, &new, "POST", &invitations, &as_role("owner")).await,
        tell(&setup, &new, "POST", &invitations, &as_role("admin")).await,
        tell(&setup, &new, "PUT", &member, &to_owner).await,
        tell(&setup, &new, "PUT", &member, &to_admin).await,
        tell(&setup, &new, "PUT", &partner, &to_admin).await,
        setup.call(&new, "DELETE", &partner).await,
        setup
            .call(&new, "POST", &format!("{}/leave", path(&org)))
            .await,
        setup.call(&new, "DELETE", &path(&org)).await,
        tell(&setup, &new, "PUT", &contributor, &to_owner).await,
        setup.call(&new, "PUT", &publication).await,
        setup.call(&new, "POST", &archive).await,
    ] {
        let problem = reply.assert_problem(StatusCode::FORBIDDEN);
        assert_eq!(problem["code"], "device_too_new");
    }
    // It stops what the lost phone announced.
    for (device, method) in [(&owner, "PUT"), (&new, "DELETE")] {
        let reply = setup.call(device, method, &publication).await;
        assert_eq!(reply.status, StatusCode::OK, "{method}: {:?}", reply.body);
    }
    let archived = setup.call(&owner, "POST", &archive).await;
    assert_eq!(archived.status, StatusCode::NO_CONTENT);
    let left = setup.call(&new, "POST", &format!("{project}/leave")).await;
    let problem = left.assert_problem(StatusCode::FORBIDDEN);
    assert_eq!(problem["code"], "device_too_new");
    setup.clock.as_ref().unwrap().advance(NEW_DEVICE_SECS);
    let closed = setup.call(&new, "DELETE", &path(&org)).await;
    assert_eq!(closed.status, StatusCode::NO_CONTENT);
}

#[sqlx::test(migrations = false)]
async fn only_an_owner_waits_for_the_account_and_holds_nothing_meanwhile(pool: PgPool) {
    let setup = with_voices(pool.clone()).await;
    let (owner, stranger) = (setup.device().await, setup.device().await);
    let (org, _) = organisation(&setup, &owner).await;
    let mut enrolling = begin_write(&pool).await.unwrap();
    let accounts = IdentityDirectory::new();
    let locked = accounts.lock_organisation(&mut enrolling, &org.account);
    locked.await.unwrap();
    let refused = reserve(&setup, &stranger, &org);
    let refused = tokio::time::timeout(Duration::from_secs(20), refused).await;
    let refused = refused.expect("a stranger waits for the account");
    refused.assert_problem(StatusCode::NOT_FOUND);
    let (approved, ()) = tokio::join!(reserve(&setup, &owner, &org), async {
        lock_waiters(&pool, 1).await;
        let free = "SELECT id FROM organisations.organisations FOR UPDATE NOWAIT";
        sqlx::query(free).execute(&mut *enrolling).await.unwrap();
        enrolling.commit().await.unwrap();
    });
    assert_eq!(approved.status, StatusCode::OK, "{:?}", approved.body);
}

#[sqlx::test(migrations = false)]
async fn an_organisation_that_nobody_leads_ends_with_its_last_owner(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let owner = setup.device().await;
    let (org, _) = organisation(&setup, &owner).await;
    let deleted = setup.send(setup.deletion(&owner)).await;
    assert_eq!(deleted.status, StatusCode::ACCEPTED);
    run_outbox(&pool).await;
    assert!(ended(&setup, &org).await);
}

/// The outbox, too, forgets who was a member of it.
#[sqlx::test(migrations = false)]
async fn the_other_members_hear_that_their_organisation_is_deleted(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let (owner, member) = (setup.device().await, setup.device().await);
    let hears = async |who: &Device| {
        let heard = setup.call(who, "GET", NOTIFICATIONS).await.json();
        let heard = heard["notifications"].as_array().unwrap().iter();
        let about = heard.map(|one| one["about"].clone());
        about
            .filter(|about| about["kind"] == "organisation_deleted")
            .collect::<Vec<_>>()
    };
    let (by_an_owner, _) = organisation(&setup, &owner).await;
    let (with_its_owner, _) = organisation(&setup, &owner).await;
    for org in [&by_an_owner, &with_its_owner] {
        join(&setup, &owner, &member, &path(org), "editor").await;
    }
    let gone = |org| json!({"kind": "organisation_deleted", "organisation": id(org)});
    let deleted = setup.call(&owner, "DELETE", &path(&by_an_owner)).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{:?}", deleted.body);
    run_outbox(&pool).await;
    assert_eq!(hears(&member).await, [gone(&by_an_owner)]);
    assert_eq!(hears(&owner).await, [] as [Value; 0]);

    let deleted = setup.send(setup.deletion(&owner)).await;
    assert_eq!(deleted.status, StatusCode::ACCEPTED);
    run_outbox(&pool).await;
    assert_eq!(
        hears(&member).await,
        [&with_its_owner, &by_an_owner].map(gone)
    );
    let kept = "SELECT count(*) FROM ws_core.events WHERE topic = 'organisations.deleted'";
    let kept: i64 = sqlx::query_scalar(kept).fetch_one(&pool).await.unwrap();
    assert_eq!(kept, 0);
}

pub(crate) const NOTIFICATIONS: &str = "/notifications/mine";
const STATEMENTS: &str = "/moderation/statements";
const COMPLAINTS: &str = "/moderation/complaints";

#[track_caller]
pub(crate) fn refused(reply: &Reply, status: u16, code: &str) {
    let problem = reply.assert_problem(StatusCode::from_u16(status).unwrap());
    assert_eq!(problem["code"], code);
}

#[track_caller]
pub(crate) fn not_acting(reply: &Reply) {
    refused(reply, 404, "organisation_not_found");
}

/// A hub with a moderator whose organisations have a voice and whose projects
/// can go public.
pub(crate) async fn moderated(pool: PgPool) -> Site {
    limited(pool, RateLimits::off()).await
}

/// The path and the body that publish the text `text` in the name of `author`,
/// signed with the key of `signer`.
pub(crate) fn post_by(
    setup: &Setup,
    author: &Device,
    signer: &Device,
    text: &str,
) -> (String, String) {
    let blocks = vec![Block::Text(TextBlock::new(text).unwrap())];
    let post = Post::new(author.account, setup.now(), None, blocks).unwrap();
    published(&post, signer)
}

pub(crate) fn published(post: &Post, signer: &Device) -> (String, String) {
    let post = post.sign(&signer.key).unwrap();
    let id = ContentId::of(post.as_bytes()).to_text();
    let body = json!({"post": b64(post.as_bytes())}).to_string();
    (format!("/posts/{id}"), body)
}

/// What the hub answers `by`, who asks it to publish `post`.
pub(crate) async fn put(setup: &Setup, by: &Device, post: &(String, String)) -> Reply {
    setup.send(setup.signed(by, "PUT", &post.0, &post.1)).await
}

/// A post that `by` published for `author`, an organisation or themself.
pub(crate) async fn post_of(setup: &Setup, by: &Device, author: &Device) -> String {
    let post = post_by(setup, author, author, "Moss.");
    let reply = put(setup, by, &post).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    post.0.replace("/posts/", "")
}

/// The case of a post that `by` published for `org`, or for themself.
async fn post_case(site: &Site, by: &Device, org: Option<&Device>) -> String {
    let author = org.unwrap_or(by);
    let post = post_of(&site.setup, by, author).await;
    let content = json!({"kind": "post", "author": id(author), "post_id": post});
    site.case_of(json!({"post_id": post}), content).await
}

async fn case(site: &Site, case_id: &str) -> Value {
    let path = format!("/moderation/cases/{case_id}");
    site.staff("GET", &path, None).await
}

/// What the notifications in the list at `path` point to, in no order.
pub(crate) async fn told(site: &Site, by: &Device, path: &str) -> Vec<String> {
    let list = site.own(by, path).await["notifications"].clone();
    let list = list.as_array().unwrap().iter();
    let mut told: Vec<_> = list.map(|entry| entry["about"].to_string()).collect();
    told.sort();
    told
}

#[sqlx::test(migrations = false)]
async fn a_decision_about_an_organisation_is_for_whoever_acts_for_it(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let (setup, owner, reporter) = (&site.setup, &site.owner, &site.reporter);
    let (admin, editor) = (setup.device().await, setup.device().await);
    let other = setup.device().await;
    let org = with_account(&site).await;
    join(setup, owner, &admin, &path(&org), "admin").await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    join(setup, owner, &other, &path(&org), "editor").await;
    assert_eq!(follow(setup, reporter, &org).await.0, StatusCode::CREATED);

    let written = post_of(setup, &editor, &org).await;
    let content = json!({"kind": "post", "author": id(&org), "post_id": written});
    let post = site.case_of(json!({"post_id": written}), content).await;
    let read = case(&site, &post).await;
    assert_eq!(read["author_organisation"], "Moss Works");
    assert_eq!(read["author_record"], Value::Null);
    assert!(!read.to_string().contains(&id(&editor)), "{read}");
    let mut grave = removed();
    grave["close_account"] = json!("after_suspension");
    let decision = format!("/moderation/cases/{post}/decision");
    let (status, answer) = site.try_staff("POST", &decision, Some(grave)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    let named = json!({"organisation_id": id(&org)});
    let content = json!({"kind": "organisation", "author": null, "organisation_id": id(&org)});
    let page = site.case_of(named, content).await;
    for case in [&post, &page] {
        assert_eq!(site.decide(case, removed()).await["withheld"], true);
    }
    site.run_outbox().await;

    let of_org = |list: &str| format!("{list}?organisation={}", id(&org));
    let about = [
        json!({"kind": "organisation_removed", "case_id": page}).to_string(),
        json!({"kind": "post_removed", "case_id": post}).to_string(),
    ];
    let mut about = about.to_vec();
    about.sort();
    for by in [owner, &admin, &editor] {
        assert_eq!(told(&site, by, &of_org(NOTIFICATIONS)).await, about);
        assert_eq!(told(&site, by, NOTIFICATIONS).await, Vec::<String>::new());
        let own = site.own(by, STATEMENTS).await;
        assert_eq!(own["organisation_statements"], json!([]));
        assert_eq!(own["statements"], json!([]));
    }
    for by in [owner, &admin] {
        let read = site.own(by, &of_org(STATEMENTS)).await;
        assert_eq!(read["statements"][0]["case_id"], json!(post));
        assert_eq!(read["organisation_statements"][0]["case_id"], json!(page));
        for hidden in [reporter, &editor] {
            assert!(!read.to_string().contains(&id(hidden)), "{read}");
        }
    }
    // Its export holds them too, and that of its owner does not.
    let exported = site.exported_statements(owner, Some(org.account)).await;
    let read = site.own(owner, &of_org(STATEMENTS)).await;
    for list in ["statements", "organisation_statements"] {
        assert!(exported.contains(&read[list][0]), "{exported:?}");
    }
    assert_eq!(exported.len(), 2);
    let own = site.exported_statements(owner, None).await;
    assert_eq!(own, Vec::<Value>::new());

    // Who published it reads why it is gone and the post, and nothing else.
    let read = site.own(&editor, &of_org(STATEMENTS)).await;
    assert_eq!(read["statements"][0]["case_id"], json!(post));
    let state = &read["statements"][0]["complaint"]["state"];
    assert_eq!(state, "not_available");
    assert_eq!(read["organisation_statements"], json!([]));
    let none = site.own(&other, &of_org(STATEMENTS)).await;
    assert_eq!(none["statements"], json!([]));
    let withheld = format!("/posts/withheld/{written}");
    for by in [owner, &admin, &editor] {
        let read = site.own(by, &of_org(&withheld)).await;
        assert_eq!(read["case_id"], json!(post));
    }
    for (by, path) in [(&other, of_org(&withheld)), (&editor, withheld.clone())] {
        refused(&setup.call(by, "GET", &path).await, 404, "post_not_found");
    }

    // It has one complaint, whoever of them sends it.
    let complaint = json!({"case_id": post, "explanation": "It mocks nobody."});
    let complain = async |by, path: &str| site.send(by, "POST", path, &complaint).await;
    let own = complain(owner, COMPLAINTS).await;
    let own = own.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(own["code"], "decision_not_found");
    not_acting(&complain(&editor, &of_org(COMPLAINTS)).await);
    let first = complain(&admin, &of_org(COMPLAINTS)).await;
    assert_eq!(first.status, StatusCode::CREATED, "{:?}", first.body);
    let again = complain(owner, &of_org(COMPLAINTS)).await;
    assert_eq!((again.status, again.json()), (StatusCode::OK, first.json()));
    let read = case(&site, &post).await;
    assert!(!read.to_string().contains(&id(&admin)), "{read}");
    let complaint_id = first.json()["complaint_id"].clone();
    let decision = format!("{COMPLAINTS}/{}/decision", complaint_id.as_str().unwrap());
    site.staff("POST", &decision, Some(reversed(None))).await;
    site.run_outbox().await;
    let decided = json!({"kind": "complaint_decided", "complaint_id": complaint_id});
    let read = told(&site, &editor, &of_org(NOTIFICATIONS)).await;
    assert!(read.contains(&decided.to_string()), "{read:?}");

    // A stranger waits for nobody who holds the organisation. A member does,
    // and whose role ends meanwhile reads nothing more, as a stranger.
    let mut ending = begin_write(&pool).await.unwrap();
    let accounts = IdentityDirectory::new();
    let lock = accounts.lock_organisation(&mut ending, &org.account);
    lock.await.unwrap();
    let list = of_org(STATEMENTS);
    tokio::select! {
        reply = setup.call(reporter, "GET", &list) => not_acting(&reply),
        () = lock_waiters(&pool, 1) => panic!("a stranger waited for the organisation"),
    }
    let (left, ()) = tokio::join!(setup.call(&admin, "GET", &list), async {
        lock_waiters(&pool, 1).await;
        let leave = "DELETE FROM organisations.members WHERE account = $1";
        let leave = sqlx::query(leave).bind(&admin.account.as_bytes()[..]);
        leave.execute(&mut *ending).await.unwrap();
        ending.commit().await.unwrap();
    });
    not_acting(&left);
    for by in [&admin, reporter] {
        for list in [NOTIFICATIONS, STATEMENTS, &withheld] {
            not_acting(&setup.call(by, "GET", &of_org(list)).await);
        }
        not_acting(&complain(by, &of_org(COMPLAINTS)).await);
    }
}

#[sqlx::test(migrations = false)]
async fn a_topic_taken_off_a_post_of_an_organisation_is_gone_for_its_editors(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let editor = setup.device().await;
    let org = with_account(&site).await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    let post = post_of(setup, &editor, &org).await;
    let topic = format!("/posts/{post}/topic?organisation={}", id(&org));
    let music = json!({"topic": "music"});
    let set = tell(setup, &editor, "PUT", &topic, &music).await;
    assert_eq!(set.status, StatusCode::NO_CONTENT, "{:?}", set.body);
    let content = json!({"kind": "post", "author": id(&org), "post_id": post});
    let case_id = site.case_of(json!({"post_id": post}), content).await;
    let mut decision = removed();
    decision["outcome"] = json!("topic_removed");
    decision["topic"] = json!("music");
    site.decide(&case_id, decision).await;
    site.run_outbox().await;

    let again = tell(setup, &editor, "PUT", &topic, &music).await;
    refused(&again, 409, "topic_removed");
    let of_org = |list: &str| format!("{list}?organisation={}", id(&org));
    let about = json!({"kind": "topic_removed", "case_id": case_id}).to_string();
    assert_eq!(told(&site, owner, &of_org(NOTIFICATIONS)).await, [about]);
    let read = site.own(owner, &of_org(STATEMENTS)).await;
    assert_eq!(read["statements"][0]["topic"], "music");
    let complaint = json!({"case_id": case_id, "explanation": "It is a song."});
    let lodged = site
        .send(owner, "POST", &of_org(COMPLAINTS), &complaint)
        .await;
    assert_eq!(lodged.status, StatusCode::CREATED, "{:?}", lodged.body);
}

#[sqlx::test(migrations = false)]
async fn a_closed_owner_complains_for_an_organisation_that_then_ends(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let org = with_account(&site).await;
    let removal_case = post_case(&site, &site.owner, Some(&org)).await;
    site.decide(&removal_case, removed()).await;
    // A removal that a reporter's complaint brings is the organisation's too.
    let kept = post_case(&site, &site.owner, Some(&org)).await;
    let decision = json!({"outcome": "no_action", "explanation": "A joke."});
    site.decide(&kept, decision).await;
    let sent = site.own(&site.reporter, "/moderation/reports").await["reports"].clone();
    let sent = sent.as_array().unwrap().iter();
    let mut sent = sent.filter(|report| report["decision"]["outcome"] == "no_action");
    let named = json!({"report_id": sent.next().unwrap()["report_id"]});
    site.reverse(&site.reporter, named, Some(removal())).await;
    sqlx::query("INSERT INTO identity.suspensions VALUES ($1, $1, NULL)")
        .bind(&site.owner.account.as_bytes()[..])
        .execute(&pool)
        .await
        .unwrap();
    let of_org = |list: &str| format!("{list}?organisation={}", id(&org));
    let read = site.own(&site.owner, &of_org(STATEMENTS)).await;
    assert_eq!(read["statements"].as_array().unwrap().len(), 2);

    let complaint = json!({"case_id": removal_case, "explanation": "It mocks nobody."});
    let path = of_org(COMPLAINTS);
    let lodged = site.send(&site.owner, "POST", &path, &complaint).await;
    assert_eq!(lodged.status, StatusCode::CREATED, "{:?}", lodged.body);

    site.delete_account(&site.owner).await;
    site.run_outbox().await;
    assert!(ended(&site.setup, &org).await);
    let lodged = lodged.json()["complaint_id"].clone();
    let decision = format!("{COMPLAINTS}/{}/decision", lodged.as_str().unwrap());
    site.staff("POST", &decision, Some(reversed(None))).await;
    site.run_outbox().await;
    let read = case(&site, &removal_case).await;
    assert_eq!(read["content"]["author"], Value::Null);
    let left = "SELECT count(*) FROM notifications.notifications WHERE account = $1";
    let left = sqlx::query_scalar(left).bind(&org.account.as_bytes()[..]);
    let left: i64 = left.fetch_one(&pool).await.unwrap();
    assert_eq!(left, 0);
}

/// The removals that the account's export says name it as an owner: the case
/// and the organisation of each.
async fn owned_removals(site: &Site, of: &Device) -> Vec<(String, Value)> {
    let bundle = site.export(of).await;
    let lines = bundle.lines().filter(|line| line.contains("owned_removal"));
    lines
        .map(|line| {
            let data = &serde_json::from_str::<Value>(line).unwrap()["data"];
            assert_eq!(data["kind"], "post");
            assert!(data["decided_at"].is_i64());
            let case_id = data["case_id"].as_str().unwrap().to_owned();
            (case_id, data["organisation_id"].clone())
        })
        .collect()
}

#[sqlx::test(migrations = false)]
async fn a_moderator_sees_what_a_persons_organisations_had_removed(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let owner = &site.owner;
    let (first, second) = (with_account(&site).await, with_account(&site).await);
    let removal = post_case(&site, owner, Some(&first)).await;
    assert_eq!(case(&site, &removal).await["owner_removals"], Value::Null);
    site.decide(&removal, removed()).await;
    let closed = site.setup.call(owner, "DELETE", &path(&first)).await;
    assert_eq!(closed.status, StatusCode::NO_CONTENT, "{:?}", closed.body);
    site.run_outbox().await;

    // The organisation is gone, and the next one of the same owner shows it.
    let other = post_case(&site, owner, Some(&second)).await;
    assert_eq!(case(&site, &other).await["owner_removals"], 1);
    site.decide(&other, removed()).await;
    let own = post_case(&site, owner, None).await;
    let read = case(&site, &own).await;
    assert_eq!(read["owner_removals"], 2);
    assert_eq!(read["author_record"]["removals"], json!([]));
    let complaint = json!({"case_id": other, "explanation": "It mocks nobody."});
    let path = format!("{COMPLAINTS}?organisation={}", id(&second));
    let lodged = site.send(owner, "POST", &path, &complaint).await.json();
    let lodged = lodged["complaint_id"].as_str().unwrap();
    let decision = format!("{COMPLAINTS}/{lodged}/decision");
    site.staff("POST", &decision, Some(reversed(None))).await;
    assert_eq!(case(&site, &own).await["owner_removals"], 1);
    let gone = [(removal.clone(), Value::Null), (other, json!(id(&second)))];
    let mut listed = gone.to_vec();
    listed.sort_by(|(a, _), (b, _)| a.cmp(b));
    assert_eq!(owned_removals(&site, owner).await, listed);
    // An owner of another organisation reads nothing of these.
    let stranger = site.setup.device().await;
    organisation(&site.setup, &stranger).await;
    assert_eq!(owned_removals(&site, &stranger).await, []);

    // The hub forgets the owners with the time to complain, or their account.
    let owners = async || {
        let kept = "SELECT count(*) FROM moderation.decisions WHERE owners <> '{}'";
        let kept: i64 = sqlx::query_scalar(kept).fetch_one(&pool).await.unwrap();
        kept
    };
    sqlx::query("UPDATE moderation.decisions SET decided_at = decided_at - $1 WHERE case_id = $2")
        .bind(185_i64 * 86_400)
        .bind(parse_hex::<16>(removal.as_bytes()))
        .execute(&pool)
        .await
        .unwrap();
    let cleared = ws_moderation::clear_contacts_now(&site.setup.state).await;
    assert_eq!((cleared, owners().await), (Ok(0), 1));
    assert_eq!(owned_removals(&site, owner).await, gone[1..]);
    site.delete_account(owner).await;
    site.run_outbox().await;
    assert_eq!(owners().await, 0);
}

#[sqlx::test(migrations = false)]
async fn a_removed_project_page_is_for_its_members_until_a_reversal(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let member = setup.device().await;
    let body = json!({"name": "Moss Film", "creation_key": "02".repeat(16)});
    let project = tell(setup, owner, "POST", "/projects", &body).await;
    let project = project.json()["id"].as_str().unwrap().to_owned();
    let path = format!("/projects/{project}");
    let membership = join(setup, owner, &member, &path, "admin").await;
    let named = || json!({"project_id": project});
    let report = async |named: Value| {
        let reply = site.report_of(stranger, named).await;
        reply.assert_problem(StatusCode::NOT_FOUND)
    };
    let unknown = report(json!({"project_id": "0f".repeat(16)})).await;
    assert_eq!(unknown["code"], "project_not_found");
    assert_eq!(report(named()).await, unknown);

    sqlx::query("UPDATE projects.projects SET public_at = now()")
        .execute(&pool)
        .await
        .unwrap();
    let list = format!("{path}/members");
    let reads = async |by: &Device| {
        let page = setup.call(by, "GET", &path).await.status;
        let members = setup.call(by, "GET", &list).await.status;
        let follows = follow_page(setup, by, &project).await.0;
        [page, members, follows]
    };
    let began = [StatusCode::OK, StatusCode::OK, StatusCode::CREATED];
    assert_eq!(reads(stranger).await, began);
    let content = json!({"kind": "project", "author": null, "project_id": project});
    let before = site.case_of(named(), content.clone()).await;
    // What the owner says of the fund is on the page, so this is another one.
    let fund = json!({"purpose": "Paint and brushes.", "replaces": ""});
    let said = tell(setup, owner, "PUT", &format!("{path}/fund"), &fund).await;
    let fund = said.json();
    let funded = site.case_of(named(), content.clone()).await;
    assert_ne!(funded, before);
    // So is what it collects money for, while others see it.
    for hidden in [
        "UPDATE projects.projects SET goal = 'A mural.'",
        "UPDATE projects.projects SET goal_public = true, archived_at = now()",
    ] {
        run(&pool, hidden).await;
        let joined = site.report_of(stranger, named()).await;
        assert_eq!(joined.status, StatusCode::OK, "the same report again");
    }
    run(&pool, "UPDATE projects.projects SET archived_at = NULL").await;
    let removal = site.case_of(named(), content).await;
    assert_ne!(removal, funded);
    assert_eq!(site.decide(&removal, removed()).await["withheld"], true);
    site.run_outbox().await;

    let hidden = [StatusCode::NOT_FOUND; 3];
    assert_eq!(reads(stranger).await, hidden);
    assert_eq!(reads(&member).await[..2], [StatusCode::OK; 2]);
    let kept = site.own(&member, &path).await;
    assert_eq!(kept["is_private"], true);
    assert_eq!(kept["removed_by_cases"], json!([removal]));
    assert_eq!(report(named()).await, unknown);
    let staff_read = format!("/moderation/cases/{removal}/project");
    let words = json!({"name": "Moss Film", "description": "", "website": null,
                       "legal_notice": null, "fund": fund, "goal": "A mural."});
    assert_eq!(
        site.staff("GET", &staff_read, None).await,
        json!({"project_id": project, "state": "withheld", "reported": words, "now": words,
               "pictures": {"reported": null, "now": null, "removed": false}})
    );
    run(&pool, "UPDATE projects.projects SET archived_at = now()").await;
    let archived = site.staff("GET", &staff_read, None).await;
    let goals = ["reported", "now"].map(|at| &archived[at]["goal"]);
    assert_eq!(goals, [&json!("A mural."), &Value::Null]);
    run(&pool, "UPDATE projects.projects SET archived_at = NULL").await;
    let sent = site.own(stranger, "/moderation/reports").await;
    assert_eq!(sent["project_reports"][0]["project_id"], json!(project));
    let exported = format!("\"project_id\":\"{project}\"");
    assert!(site.export(stranger).await.contains(&exported));
    let other = format!("/moderation/cases/{removal}/organisation");
    let (status, _) = site.try_staff("GET", &other, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Its owner alone is told, and whoever owns it now contests it.
    let row = json!({"kind": "project_removed", "case_id": removal}).to_string();
    assert!(told(&site, owner, NOTIFICATIONS).await.contains(&row));
    assert!(!told(&site, &member, NOTIFICATIONS).await.contains(&row));
    let handed = json!({"role": "owner"});
    let handed = tell(setup, owner, "PUT", &membership, &handed).await;
    assert_eq!(handed.status, StatusCode::OK, "{:?}", handed.body);
    let statements = site.own(owner, STATEMENTS).await;
    assert_eq!(statements["project_statements"], json!([]));
    let statements = site.own(&member, STATEMENTS).await;
    let statement = &statements["project_statements"][0];
    assert_eq!(statement["case_id"], json!(removal));
    assert_eq!(statement["project"]["name"], "Moss Film");
    let complaint = json!({"case_id": removal, "explanation": "It mocks nobody."});
    let refused = site.send(owner, "POST", COMPLAINTS, &complaint).await;
    refused.assert_problem(StatusCode::NOT_FOUND);
    site.reverse(&member, json!({"case_id": removal}), None)
        .await;
    // Whoever followed it still does.
    assert_eq!(reads(stranger).await, [StatusCode::OK; 3]);
}

/// As [`moderated`], with hosted storage and the way to people's nodes.
pub(crate) async fn storing(pool: &PgPool, node: Arc<AnyNode>) -> (Site, Hosted, TempDir) {
    let (mut site, hosted, dir) = Site::start_hosted(pool).await;
    let nodes = Nodes::with_access(site.setup.hub_root.verifying_key(), node);
    let state = site.setup.state.clone().with_extension(VoicesOpen);
    site.setup.state = state.with_extension(nodes.with_uploads());
    let limits = Limits {
        rate: RateLimits::off(),
        ..Limits::default()
    };
    let registry = ws_app::registry().unwrap();
    let app = ws_api::app(&registry, site.setup.state.clone(), limits).unwrap();
    site.setup.app = ws_api::mount_storage(app, hosted.router.clone());
    (site, hosted, dir)
}

/// Every node is what its connect code says. The next check runs the statement
/// first, as if it happened while the hub asks the node.
#[derive(Default)]
pub(crate) struct AnyNode(Mutex<Option<(PgPool, &'static str)>>);

impl NodeAccess for AnyNode {
    fn check<'a>(&'a self, _: &'a CheckedAddress, _: Trial<'a>) -> NodeFuture<'a> {
        let meanwhile = self.0.lock().unwrap().take();
        Box::pin(async {
            if let Some((pool, statement)) = meanwhile {
                sqlx::query(statement).execute(&pool).await.unwrap();
            }
            Ok(())
        })
    }

    fn confirm<'a>(&'a self, _: &'a CheckedAddress, _: ProviderId) -> NodeFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn fetch<'a>(
        &'a self,
        _: &'a CheckedAddress,
        _: ContentId,
        _: u64,
    ) -> NodeFuture<'a, NodeObject> {
        panic!("nothing is at a node here")
    }

    fn upload<'a>(&'a self, _: &'a CheckedAddress, _: String, _: Pieces) -> NodeFuture<'a, Upload> {
        panic!("nothing goes to a node here")
    }

    fn lease<'a>(&'a self, _: &'a CheckedAddress, _: Vec<u8>) -> NodeFuture<'a, LeaseResult> {
        panic!("nothing is at a node here")
    }
}

/// `by` asks for a grant for `photo`, for `org` or for themself.
pub(crate) async fn granted(
    setup: &Setup,
    by: &Device,
    org: Option<&Device>,
    photo: &[u8],
) -> Reply {
    let query = org.map_or(String::new(), |org| format!("?organisation={}", id(org)));
    let body = grant_body((photo, MediaType::Png));
    let path = format!("/media/grants{query}");
    setup.send(setup.signed(by, "POST", &path, &body)).await
}

#[sqlx::test(migrations = false)]
async fn an_organisation_keeps_what_its_editors_upload(pool: PgPool) {
    let (site, hosted, _dir) = storing(&pool, Arc::default()).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let (editor, leaver) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    let leaving = join(setup, owner, &leaver, &path(&org), "editor").await;
    let member = setup.device().await;
    join(setup, owner, &member, &path(&org), "member").await;
    let photo = common::images::png(12_600, 0x5a);
    let size = u64::try_from(photo.len()).unwrap();
    let held = async |account: &Device| {
        let usage = hosted.media.storage().account_usage(account.account).await;
        let usage = usage.unwrap();
        (usage.stored_bytes, usage.pending_bytes)
    };

    // The storage provider learns the organisation and not who uploads.
    let grant = granted(setup, &editor, Some(&org), &photo).await;
    assert_eq!(grant.status, StatusCode::OK, "{:?}", grant.body);
    let grant = grant.json()["grant"].as_str().unwrap().to_owned();
    let envelope = URL_SAFE_NO_PAD.decode(&grant).unwrap();
    let names = |id: &[u8]| envelope.windows(id.len()).any(|bytes| bytes == id);
    assert!(names(org.account.as_bytes()));
    assert!(!names(key_id(&editor).as_bytes()));
    upload(setup, &grant, &photo).await;

    let (manifest_id, body) = manifest(&org, &[(&photo, MediaType::Png)], setup.now(), None);
    let own = format!("/media/manifests/{}", manifest_id.to_text());
    let of_org = |path: &str| format!("{path}?organisation={}", id(&org));
    let register = async |by, path: &str| setup.send(setup.signed(by, "PUT", path, &body)).await;
    let refused = register(&editor, &own).await;
    let refused = refused.assert_problem(StatusCode::FORBIDDEN);
    assert_eq!(refused["code"], "wrong_account");
    let registered = register(&editor, &of_org(&own)).await;
    assert_eq!(
        registered.status,
        StatusCode::CREATED,
        "{:?}",
        registered.body
    );
    let scan = format!("/media/scans/16/{}", ContentId::of(&photo).to_text());
    let read = async |by, path: &str| setup.call(by, "GET", path).await.status;
    assert_eq!(read(&editor, &own).await, StatusCode::NOT_FOUND);
    assert_eq!(read(&editor, &of_org(&own)).await, StatusCode::OK);
    assert_eq!(
        setup.call(&editor, "PUT", &of_org(&scan)).await.status,
        StatusCode::OK
    );
    assert_eq!(read(&editor, &of_org(&scan)).await, StatusCode::OK);
    assert_eq!(held(&org).await, (size, 0));
    assert_eq!(held(&editor).await, (0, 0));
    let other = setup
        .call(&editor, "GET", &format!("{own}?account=1"))
        .await;
    other.assert_problem(StatusCode::BAD_REQUEST);

    let photo_block = ImageBlock::new(ContentId::of(&photo), AspectRatio::Square, "Moss.");
    let blocks = vec![Block::Image(photo_block.unwrap())];
    let post = Post::new(org.account, setup.now(), Some(manifest_id), blocks).unwrap();
    let post = put(setup, &editor, &published(&post, &org)).await;
    assert_eq!(post.status, StatusCode::CREATED, "{:?}", post.body);

    let tall = common::images::png(22_090, 0x5a);
    let grant = granted(setup, &editor, Some(&org), &tall).await.json();
    upload(setup, grant["grant"].as_str().unwrap(), &tall).await;
    let at = setup.now();
    let files = [(&tall[..], MediaType::Png)];
    let (shown, body) = manifest(&org, &files, at, Some(at.saturating_add(stories::DAY)));
    let shown_at = of_org(&format!("/media/manifests/{}", shown.to_text()));
    let registered = setup.send(setup.signed(&editor, "PUT", &shown_at, &body));
    assert_eq!(registered.await.status, StatusCode::CREATED);
    let image = ImageBlock::new(ContentId::of(&tall), AspectRatio::Portrait9x16, "Moss.");
    let content = StoryContent::Image {
        manifest: shown,
        image: image.unwrap(),
    };
    let story = stories::signed(&org, at.as_secs(), content);
    let story = stories::put(setup, &editor, &story).await;
    assert_eq!(story.status, StatusCode::CREATED, "{:?}", story.body);

    not_acting(&setup.call(&editor, "GET", &of_org("/media/nodes")).await);
    let (second, body) = manifest(
        &org,
        &[(&photo, MediaType::Png)],
        UnixTime::from_secs(1),
        None,
    );
    let second = of_org(&format!("/media/manifests/{}", second.to_text()));
    let registered = setup
        .send(setup.signed(&editor, "PUT", &second, &body))
        .await;
    assert_eq!(registered.status, StatusCode::CREATED);
    let deleted = setup.call(&editor, "DELETE", &second).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{:?}", deleted.body);

    // Who left uploads with a grant they hold, and can register nothing.
    let late = common::images::png(300, 0x3c);
    let grant = granted(setup, &leaver, Some(&org), &late).await;
    let grant = grant.json()["grant"].as_str().unwrap().to_owned();
    let left = setup.call(owner, "DELETE", &leaving).await;
    assert_eq!(left.status, StatusCode::NO_CONTENT, "{:?}", left.body);
    upload(setup, &grant, &late).await;
    for by in [&leaver, &member, stranger] {
        not_acting(&granted(setup, by, Some(&org), &photo).await);
        not_acting(&register(by, &of_org(&own)).await);
        for (method, path) in [("GET", &own), ("DELETE", &own), ("PUT", &scan)] {
            not_acting(&setup.call(by, method, &of_org(path)).await);
        }
    }

    suspend(setup, &editor).await;
    let refused = setup.call(&editor, "DELETE", &of_org(&own)).await;
    let refused = refused.assert_problem(StatusCode::FORBIDDEN);
    assert_eq!(refused["code"], "account_suspended");

    // It outlives who uploaded it, and goes with the organisation.
    site.delete_account(&editor).await;
    site.run_outbox().await;
    assert_eq!(read(owner, &of_org(&own)).await, StatusCode::OK);
    let closed = setup.call(owner, "DELETE", &path(&org)).await;
    assert_eq!(closed.status, StatusCode::NO_CONTENT, "{:?}", closed.body);
    site.run_outbox().await;
    assert_eq!(held(&org).await, (0, 0));
    let left =
        "SELECT (SELECT count(*) FROM media.manifests) + (SELECT count(*) FROM media.grants)";
    let left: i64 = sqlx::query_scalar(left).fetch_one(&pool).await.unwrap();
    assert_eq!(left, 0);
}

/// Puts `picture` on a list of known pictures.
async fn list_as_known(pool: &PgPool, picture: &[u8]) {
    let known = "INSERT INTO media.known_images (content_id, state, list, category, exact)
                 VALUES ($1, 'match', 'test list', 'test', true)";
    let known = sqlx::query(known).bind(ContentId::of(picture).to_bytes().to_vec());
    known.execute(pool).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn an_organisation_reads_that_the_picture_of_its_page_waits(pool: PgPool) {
    let (site, _hosted, _dir) = storing(&pool, Arc::default()).await;
    let org = with_account(&site).await;
    let picture = common::images::jpeg(64, 64, 1);
    let named = ContentId::of(&picture);
    list_as_known(&pool, &picture).await;
    worked(&set_picture(&site.setup, &site.owner, &id(&org), &picture).await);
    let passed = ws_media::ask_about_waiting_pictures(&site.setup.state).await;
    passed.unwrap_or_else(|err| panic!("{err}"));
    let held = of_org("/moderation/held", &org);
    let held = site.own(&site.owner, &held).await["held"].clone();
    assert_eq!(held[0]["picture"], named.to_text(), "{held}");
}

#[sqlx::test(migrations = false)]
async fn a_node_is_an_organisations_once_an_owner_connects_it_as_such(pool: PgPool) {
    let node_access = Arc::new(AnyNode::default());
    let (site, _hosted, _dir) = storing(&pool, node_access.clone()).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let admin = setup.device().await;
    let org = with_account(&site).await;
    join(setup, owner, &admin, &path(&org), "admin").await;
    let node = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let connect = async |by: &Device, of: &Device, path: &str| {
        let root = KeyId::of(setup.hub_root.verifying_key());
        let address = b"https://node.example.org";
        // The hub takes only a newer code of the same node.
        let age = if path == "/media/nodes" { 60 } else { 0 };
        let at = UnixTime::from_secs(setup.now().as_secs() - age);
        let statement = ConnectionStatement::new(root, of.account, address, at);
        let signed = statement.unwrap().sign(&node).unwrap();
        let code = encode_connect_code(&signed, node.verifying_key()).unwrap();
        tell(setup, by, "POST", path, &json!({"code": code})).await
    };
    let of_org = format!("/media/nodes?organisation={}", id(&org));
    let photo = common::images::png(300, 0x5a);
    let target = async |by: &Device, org: Option<&Device>| {
        let grant = granted(setup, by, org, &photo).await.json();
        grant["provider_id"].as_str().unwrap().to_owned()
    };
    let (hub, node_id) = (
        hex(&PROVIDER),
        hex(ProviderId::of(node.verifying_key()).as_bytes()),
    );

    // An owner's own node takes nothing of the organisation's.
    let own = connect(owner, owner, "/media/nodes").await;
    assert_eq!(own.status, StatusCode::OK, "{:?}", own.body);
    assert_eq!(target(owner, None).await, node_id);
    assert_eq!(target(owner, Some(&org)).await, hub);
    let wrong = connect(owner, owner, &of_org).await;
    assert_eq!(wrong.status, StatusCode::FORBIDDEN, "{:?}", wrong.body);

    let new = setup.second_device(owner).await;
    not_acting(&connect(&admin, &org, &of_org).await);
    let refused = connect(&new, &org, &of_org).await;
    let refused = refused.assert_problem(StatusCode::FORBIDDEN);
    assert_eq!(refused["code"], "device_too_new");
    let demote = "UPDATE organisations.members SET role = 2 WHERE role = 3";
    *node_access.0.lock().unwrap() = Some((pool.clone(), demote));
    not_acting(&connect(owner, &org, &of_org).await);
    sqlx::query("UPDATE organisations.members SET role = 3 WHERE account = $1")
        .bind(&owner.account.as_bytes()[..])
        .execute(&pool)
        .await
        .unwrap();
    let connected = connect(owner, &org, &of_org).await;
    assert_eq!(connected.status, StatusCode::OK, "{:?}", connected.body);
    assert_eq!(target(&admin, Some(&org)).await, node_id);
    assert_eq!(target(&admin, None).await, hub);

    let read = setup.call(&admin, "GET", &of_org).await.json();
    assert_eq!(read["node"]["provider_id"], json!(node_id));
    not_acting(&setup.call(&admin, "DELETE", &of_org).await);
    let ended = setup.call(owner, "DELETE", &of_org).await;
    assert_eq!(ended.status, StatusCode::NO_CONTENT, "{:?}", ended.body);
    assert_eq!(target(&admin, Some(&org)).await, hub);
    assert_eq!(target(owner, None).await, node_id);
}

#[sqlx::test(migrations = false)]
async fn the_usage_of_an_organisation_is_for_its_owners_and_admins(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let (admin, editor) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    join(setup, owner, &admin, &path(&org), "admin").await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    let (day, kind) = (
        ws_core::parse_day("2026-01-05").unwrap(),
        UsageKind::ServedBytes,
    );
    let used = UsageReport {
        accounts: vec![(org.account, day, kind, 700)],
        platform: vec![(day, kind, 700)],
    };
    let sink = OutboxSink::new(IdentityDirectory::new(), Duration::from_secs(3));
    let mut tx = begin_write(&pool).await.unwrap();
    sink.record(&mut tx, &used).await.unwrap();
    tx.commit().await.unwrap();
    site.run_outbox().await;

    let of_org = format!("/costs/usage?limit=5&organisation={}", id(&org));
    for by in [owner, &admin] {
        assert_eq!(
            site.own(by, &of_org).await["days"][0]["served_bytes"],
            "700"
        );
        assert_eq!(site.own(by, "/costs/usage").await["days"], json!([]));
    }
    not_acting(&setup.call(&editor, "GET", &of_org).await);
}

/// Suspends `who` for a time.
pub(crate) async fn suspend(setup: &Setup, who: &Device) {
    let suspended = "INSERT INTO identity.suspensions VALUES ($1, $1, 9000000000)";
    let suspended = sqlx::query(suspended).bind(&who.account.as_bytes()[..]);
    suspended.execute(setup.state.pool()).await.unwrap();
}

/// `by` comments under `post`, and the review publishes it. Returns the id.
async fn commented(setup: &Setup, by: &Device, post: &str) -> String {
    let envelope = comment(by, post, "Lovely moss.");
    let sent = send(setup, by, &envelope).await;
    assert_eq!(sent.status, StatusCode::ACCEPTED, "{:?}", sent.body);
    review(setup).await;
    comment_id(&envelope)
}

/// The ids of the comments in the list at `path`, as `by` reads it.
async fn comments_of(site: &Site, by: &Device, path: &str) -> Vec<String> {
    let list = site.own(by, path).await["comments"].clone();
    let list = list.as_array().unwrap().iter();
    let text = |entry: &Value| entry["comment_id"].as_str().unwrap().to_owned();
    list.map(text).collect()
}

#[sqlx::test(migrations = false)]
async fn editors_keep_the_comments_under_a_post_of_the_organisation(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let (editor, member) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    let membership = join(setup, owner, &editor, &path(&org), "editor").await;
    join(setup, owner, &member, &path(&org), "member").await;
    let post = post_of(setup, &editor, &org).await;
    let written = commented(setup, stranger, &post).await;

    let hidden = format!("/comments/{written}/hidden");
    let list = format!("/comments/by-post/{post}/hidden");
    let closed = format!("/comments/by-post/{post}/closed");
    let of_org = |path: &str| format!("{path}?organisation={}", id(&org));
    let pinned = format!("/comments/{written}/pinned");
    let all = [("PUT", &hidden), ("DELETE", &hidden), ("GET", &list)];
    let all = [&all[..], &[("PUT", &pinned), ("DELETE", &pinned)]].concat();
    let all = [&all[..], &[("PUT", &closed), ("DELETE", &closed)]].concat();
    for (method, path) in &all {
        for by in [&member, stranger] {
            not_acting(&setup.call(by, method, &of_org(path)).await);
        }
        // Who publishes for the organisation is not the author themself.
        let own = setup.call(&editor, method, path).await;
        let code = own.assert_problem(StatusCode::NOT_FOUND)["code"].clone();
        assert_ne!(code, "organisation_not_found");
    }

    let public = format!("/comments/by-post/{post}");
    let hide = setup.call(&editor, "PUT", &of_org(&hidden)).await;
    assert_eq!(hide.status, StatusCode::NO_CONTENT, "{:?}", hide.body);
    assert_eq!(
        comments_of(&site, owner, &of_org(&list)).await,
        [&written[..]]
    );
    let read = setup.send(common::get(&public)).await.json();
    assert_eq!(read["comments"], json!([]));
    let show = setup.call(owner, "DELETE", &of_org(&hidden)).await;
    assert_eq!(show.status, StatusCode::NO_CONTENT, "{:?}", show.body);
    let read = setup.send(common::get(&public)).await.json();
    assert_eq!(read["comments"][0]["comment_id"], json!(written));
    let pin = setup.call(&editor, "PUT", &of_org(&pinned)).await;
    assert_eq!(pin.status, StatusCode::NO_CONTENT, "{:?}", pin.body);
    let read = setup.send(common::get(&public)).await.json();
    assert_eq!(read["pinned"]["comment_id"], json!(written));

    let refused = comment(stranger, &post, "And another.");
    let close = setup.call(&editor, "PUT", &of_org(&closed)).await;
    assert_eq!(close.status, StatusCode::NO_CONTENT, "{:?}", close.body);
    let sent = send(setup, stranger, &refused).await;
    let problem = sent.assert_problem(StatusCode::CONFLICT);
    assert_eq!(problem["code"], "comments_closed");
    let open = setup.call(owner, "DELETE", &of_org(&closed)).await;
    assert_eq!(open.status, StatusCode::NO_CONTENT, "{:?}", open.body);
    let sent = send(setup, stranger, &refused).await;
    assert_eq!(sent.status, StatusCode::ACCEPTED, "{:?}", sent.body);

    // For followers of its page, and for its members without a follow.
    let follower = setup.device().await;
    let limited = format!("{closed}?except=followers&organisation={}", id(&org));
    let limit = setup.call(&editor, "PUT", &limited).await;
    assert_eq!(limit.status, StatusCode::NO_CONTENT, "{:?}", limit.body);
    assert_eq!(follow(setup, &follower, &org).await.0, StatusCode::CREATED);
    for by in [&follower, &member] {
        let sent = send(setup, by, &comment(by, &post, "Soft green.")).await;
        assert_eq!(sent.status, StatusCode::ACCEPTED, "{:?}", sent.body);
    }
    let sent = send(setup, stranger, &comment(stranger, &post, "Third.")).await;
    let problem = sent.assert_problem(StatusCode::CONFLICT);
    assert_eq!(problem["code"], "followers_only");

    let left = setup.call(owner, "DELETE", &membership).await;
    assert_eq!(left.status, StatusCode::NO_CONTENT, "{:?}", left.body);
    for (method, path) in &all {
        not_acting(&setup.call(&editor, method, &of_org(path)).await);
    }
}

#[sqlx::test(migrations = false)]
async fn a_post_takes_the_comments_its_publication_says(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let org = with_account(&site).await;
    let (path, body) = post_by(setup, &org, &org, "Moss.");
    let with = |limit: &str| {
        let mut body: Value = serde_json::from_str(&body).unwrap();
        body["comments"] = json!(limit);
        (path.clone(), body.to_string())
    };
    let created = put(setup, owner, &with("followers")).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    // A retry changes nothing.
    let again = put(setup, owner, &with("nobody")).await;
    assert_eq!(again.status, StatusCode::OK, "{:?}", again.body);

    let post = path.replace("/posts/", "");
    let written = comment(stranger, &post, "Soft green.");
    refused(
        &send(setup, stranger, &written).await,
        409,
        "followers_only",
    );
    let closed = format!("/comments/by-post/{post}/closed");
    let open = setup.call(owner, "DELETE", &as_org(&closed, &org)).await;
    assert_eq!(open.status, StatusCode::NO_CONTENT, "{:?}", open.body);
    let sent = send(setup, stranger, &written).await;
    assert_eq!(sent.status, StatusCode::ACCEPTED, "{:?}", sent.body);
}

#[sqlx::test(migrations = false)]
async fn members_read_how_many_like_a_post_or_story_of_the_organisation_and_nobody_who(
    pool: PgPool,
) {
    let site = moderated(pool).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let (editor, member) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    let membership = join(setup, owner, &member, &path(&org), "member").await;
    let post = post_of(setup, &editor, &org).await;
    let likes = |post: &str| format!("/social/post-likes/{post}");
    let liked = setup.call(stranger, "PUT", &likes(&post)).await;
    assert_eq!(liked.status, StatusCode::OK, "{:?}", liked.body);

    let own = format!("{}/likers", likes(&post));
    let of_org = format!("{own}?organisation={}", id(&org));
    for by in [&member, owner] {
        let total = json!({"post_id": post, "total": 1, "accounts": [], "next_cursor": null});
        assert_eq!(site.own(by, &of_org).await, total);
    }
    let story = story_of(setup, &editor, &org, "Moss.").await;
    let like = format!("/social/story-likes/{story}");
    let liked = setup.call(stranger, "PUT", &like).await;
    assert_eq!(liked.status, StatusCode::OK, "{:?}", liked.body);
    let likers = format!("{like}/likers?organisation={}", id(&org));
    let total = json!({"story_id": story, "total": 1, "accounts": [], "next_cursor": null});
    assert_eq!(site.own(&member, &likers).await, total);
    not_acting(&setup.call(stranger, "GET", &of_org).await);
    for by in [&editor, owner, stranger] {
        let refused = setup.call(by, "GET", &own).await;
        let problem = refused.assert_problem(StatusCode::NOT_FOUND);
        assert_eq!(problem["code"], "post_not_found");
    }
    // Membership opens the organisation's posts and no other.
    let other = post_of(setup, stranger, stranger).await;
    let other = format!("{}/likers?organisation={}", likes(&other), id(&org));
    let refused = setup.call(&member, "GET", &other).await;
    let problem = refused.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(problem["code"], "post_not_found");

    let left = setup.call(owner, "DELETE", &membership).await;
    assert_eq!(left.status, StatusCode::NO_CONTENT, "{:?}", left.body);
    not_acting(&setup.call(&member, "GET", &of_org).await);
}

#[sqlx::test(migrations = false)]
async fn editors_read_how_often_content_of_the_organisation_was_viewed(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let (editor, member) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    join(setup, owner, &member, &path(&org), "member").await;
    let block = TextBlock::new("Moss.").unwrap();
    let story = Story::new(org.account, setup.now(), StoryContent::Text(block)).unwrap();
    let story = story.sign(&org.key).unwrap().as_bytes().to_vec();
    let published = stories::put(setup, &editor, &story).await;
    assert_eq!(
        published.status,
        StatusCode::CREATED,
        "{:?}",
        published.body
    );
    let post = post_of(setup, &editor, &org).await;
    for (of, content) in [("posts", post), ("stories", stories::id(&story))] {
        // The view of who published it does not count, another member's does.
        for by in [&editor, &member, stranger] {
            let seen = json!({"ids": [content]});
            let reply = tell(setup, by, "POST", &format!("/{of}/views"), &seen).await;
            assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);
        }
        ws_api::write_views(&setup.state).await;
        let own = format!("/{of}/views?ids={content}");
        let of_org = format!("{own}&organisation={}", id(&org));
        for by in [&editor, owner] {
            let counts = json!({"counts": [{"id": content, "views": 2}]});
            assert_eq!(site.own(by, &of_org).await, counts, "{of}");
            assert_eq!(site.own(by, &own).await, json!({"counts": []}), "{of}");
        }
        not_acting(&setup.call(&member, "GET", &of_org).await);
        not_acting(&setup.call(stranger, "GET", &of_org).await);
    }
}

#[sqlx::test(migrations = false)]
async fn admins_block_for_the_organisation(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let (admin, editor) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    join(setup, owner, &admin, &path(&org), "admin").await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    let post = post_of(setup, &editor, &org).await;
    let written = commented(setup, stranger, &post).await;
    let like = format!("/social/post-likes/{post}");
    let liked = setup.call(stranger, "PUT", &like).await;
    assert_eq!(liked.status, StatusCode::OK, "{:?}", liked.body);

    let of_org = |path: &str| format!("{path}?organisation={}", id(&org));
    let block = format!("/social/blocks/{}", id(stranger));
    let all = [("GET", "/social/blocks"), ("GET", &block), ("PUT", &block)];
    for (method, path) in [&all[..], &[("DELETE", &block)]].concat() {
        not_acting(&setup.call(&editor, method, &of_org(path)).await);
    }
    let blocked = setup.call(&admin, "PUT", &of_org(&block)).await;
    assert_eq!(blocked.status, StatusCode::CREATED, "{:?}", blocked.body);
    site.run_outbox().await;

    let list = json!([{"account": id(stranger)}]);
    assert_eq!(
        site.own(owner, &of_org("/social/blocks")).await["accounts"],
        list
    );
    assert_eq!(site.own(owner, &of_org(&block)).await["blocked"], true);
    // It is no block of who asked for it.
    assert_eq!(
        site.own(&admin, "/social/blocks").await["accounts"],
        json!([])
    );
    assert_eq!(site.own(&admin, &block).await["blocked"], false);
    let hidden = of_org(&format!("/comments/by-post/{post}/hidden"));
    assert_eq!(comments_of(&site, &editor, &hidden).await, [written]);
    let likers = of_org(&format!("{like}/likers"));
    // The number does not say whether the blocked account likes the post.
    assert_eq!(site.own(&editor, &likers).await["total"], 1);
    let refused = setup.call(stranger, "PUT", &like).await;
    refused.assert_problem(StatusCode::CONFLICT);
    let itself = of_org(&format!("/social/blocks/{}", id(&org)));
    let refused = setup.call(&admin, "PUT", &itself).await;
    let problem = refused.assert_problem(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(problem["code"], "cannot_block_self");

    suspend(setup, &admin).await;
    let refused = setup.call(&admin, "DELETE", &of_org(&block)).await;
    let problem = refused.assert_problem(StatusCode::FORBIDDEN);
    assert_eq!(problem["code"], "account_suspended");
    let lifted = setup.call(owner, "DELETE", &of_org(&block)).await;
    assert_eq!(lifted.status, StatusCode::NO_CONTENT, "{:?}", lifted.body);
    let liked = setup.call(stranger, "PUT", &like).await;
    assert_eq!(liked.status, StatusCode::OK, "{:?}", liked.body);
}

/// Whether `answer` names `bytes` anywhere, also inside what is encoded.
fn names(answer: &Value, bytes: &[u8]) -> bool {
    match answer {
        Value::String(text) => {
            let decoded = URL_SAFE_NO_PAD.decode(text).unwrap_or_default();
            text.contains(&hex(bytes)) || decoded.windows(bytes.len()).any(|part| part == bytes)
        }
        Value::Array(items) => items.iter().any(|item| names(item, bytes)),
        Value::Object(members) => members.values().any(|member| names(member, bytes)),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

#[sqlx::test(migrations = false)]
async fn editors_publish_as_the_organisation_and_only_its_admins_read_who_did(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let (admin, editor, member) = (
        setup.device().await,
        setup.device().await,
        setup.device().await,
    );
    let org = with_account(&site).await;
    for (who, role) in [(&admin, "admin"), (&editor, "editor"), (&member, "member")] {
        join(setup, owner, who, &path(&org), role).await;
    }
    assert_eq!(follow(setup, stranger, &org).await.0, StatusCode::CREATED);

    let post = post_by(setup, &org, &org, "Moss grows.");
    for by in [&member, stranger] {
        refused(&put(setup, by, &post).await, 403, "wrong_account");
    }
    let forged = post_by(setup, &org, &editor, "Signed by a member.");
    refused(&put(setup, &editor, &forged).await, 403, "wrong_signer");
    let first = put(setup, &editor, &post).await;
    assert_eq!(first.status, StatusCode::CREATED, "{:?}", first.body);
    let again = put(setup, &admin, &post).await;
    assert_eq!((again.status, again.json()), (StatusCode::OK, first.json()));

    let list = format!("/posts/by-account/{}", id(&org));
    for answer in [
        setup.send(get(&post.0)).await.json(),
        setup.send(get(&list)).await.json(),
        site.own(stranger, "/posts/feed").await,
    ] {
        assert!(names(&answer, org.account.as_bytes()), "{answer}");
        assert!(names(&answer, key_id(&org).as_bytes()), "{answer}");
        assert!(!names(&answer, editor.account.as_bytes()), "{answer}");
        assert!(!names(&answer, key_id(&editor).as_bytes()), "{answer}");
    }
    let publisher = |post: &str| format!("{post}/publisher?organisation={}", id(&org));
    for by in [owner, &admin] {
        let read = site.own(by, &publisher(&post.0)).await;
        assert_eq!(read, json!({"published_by": id(&editor)}));
    }
    for by in [&editor, &member, stranger] {
        not_acting(&setup.call(by, "GET", &publisher(&post.0)).await);
    }
    let theirs = format!("/posts/{}", post_of(setup, stranger, stranger).await);
    let read = setup.call(owner, "GET", &publisher(&theirs)).await;
    refused(&read, 404, "post_not_found");
}

#[sqlx::test(migrations = false)]
async fn what_an_organisation_published_goes_with_its_page_also_after_the_voices_close(
    pool: PgPool,
) {
    let mut site = Site::start(pool.clone()).await;
    let closed = site.setup.state.clone();
    open_voices(&mut site.setup, RateLimits::off());
    let org = with_account(&site).await;
    let (setup, owner, reader) = (&site.setup, &site.owner, &site.reporter);
    join(setup, owner, reader, &path(&org), "member").await;
    assert_eq!(follow(setup, reader, &org).await.0, StatusCode::CREATED);
    let post = post_of(setup, owner, &org).await;
    // By a member, on the page of the organisation and not on their own.
    let attached = post_of(setup, reader, reader).await;
    place(setup, reader, &attached, [Some(&id(&org)), None], false).await;
    let story = story_of(setup, owner, &org, "Moss grows.").await;

    let registry = ws_app::registry().unwrap();
    site.setup.app = ws_api::app(&registry, closed, Limits::default()).unwrap();
    let (setup, owner, reader) = (&site.setup, &site.owner, &site.reporter);
    let own = format!("/posts/by-account/{}", id(&org));
    let read = async || {
        let mut found = Vec::new();
        for (path, content) in [
            (&format!("/posts/{post}"), &post),
            (&own, &post),
            (&format!("/posts/{attached}"), &attached),
            (&format!("/stories/by-account/{}", id(&org)), &story),
        ] {
            let answer = setup.send(get(path)).await;
            found.push(
                answer.status.is_success() && answer.json().to_string().contains(content.as_str()),
            );
        }
        let feed = site.own(reader, "/posts/feed").await;
        found.push(feed.to_string().contains(&post));
        found
    };
    assert_eq!(read().await, [true; 5]);
    let new = put(setup, owner, &post_by(setup, &org, &org, "New.")).await;
    refused(&new, 409, "page_not_public");
    let new = story_by(setup, &org, &org, "New.");
    let new = stories::put(setup, owner, &new).await;
    refused(&new, 409, "page_not_public");
    assert_eq!(follow(setup, owner, &org).await.0, StatusCode::NOT_FOUND);

    run(&pool, PAGES_DOWN).await;
    assert_eq!(read().await, [false; 5]);
}

/// What `asked`, a publication for `org`, answers if `sql` commits for `who`
/// while it waits for the organisation.
async fn while_waiting(
    pool: &PgPool,
    org: &Device,
    asked: impl Future<Output = Reply>,
    sql: &'static str,
    who: &Device,
) -> Reply {
    let mut other = begin_write(pool).await.unwrap();
    let accounts = IdentityDirectory::new();
    let lock = accounts.lock_organisation(&mut other, &org.account);
    lock.await.unwrap();
    let (reply, ()) = tokio::join!(asked, async {
        lock_waiters(pool, 1).await;
        let changed = sqlx::query(sql).bind(&who.account.as_bytes()[..]);
        changed.execute(&mut *other).await.unwrap();
        other.commit().await.unwrap();
    });
    reply
}

#[sqlx::test(migrations = false)]
async fn a_post_needs_the_role_the_page_and_the_key_when_it_is_published(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let editor = setup.device().await;
    let org = with_account(&site).await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    let change = async |sql: &'static str, who: &Device| {
        let changed = sqlx::query(sql).bind(&who.account.as_bytes()[..]);
        changed.execute(&pool).await.unwrap();
    };
    let meanwhile = async |sql: &'static str, who: &Device| {
        let post = post_by(setup, &org, &org, "Moss.");
        while_waiting(&pool, &org, put(setup, &editor, &post), sql, who).await
    };

    let removed = "UPDATE organisations.organisations SET removed_by = ARRAY[id] WHERE id = $1";
    let page = meanwhile(removed, &org).await;
    refused(&page, 409, "page_not_public");
    let shown = "UPDATE organisations.organisations SET removed_by = '{}' WHERE id = $1";
    change(shown, &org).await;
    let unverified = "DELETE FROM organisations.verified_websites WHERE organisation = $1";
    change(unverified, &org).await;
    let post = post_by(setup, &org, &org, "Moss.");
    refused(&put(setup, &editor, &post).await, 409, "page_not_public");
    verify(setup, &org).await;

    let next = replaced(setup, owner, &org).await;
    post_of(setup, &editor, &org).await;
    let revoked = revoke(setup, owner, &org).await;
    assert_eq!(revoked.status, StatusCode::OK, "{:?}", revoked.body);
    let late = post_by(setup, &org, &org, "Moss.");
    refused(&put(setup, &editor, &late).await, 403, "wrong_signer");
    let post = post_of(setup, &editor, &next).await;

    let suspended = "INSERT INTO identity.suspensions VALUES ($1, $1, 9000000000)";
    refused(&meanwhile(suspended, &editor).await, 503, "busy");
    let delete = format!("/posts/{post}?organisation={}", id(&org));
    for reply in [
        put(setup, &editor, &post_by(setup, &org, &next, "Moss.")).await,
        setup.call(&editor, "DELETE", &delete).await,
    ] {
        refused(&reply, 403, "account_suspended");
    }
    change(
        "DELETE FROM identity.suspensions WHERE account = $1",
        &editor,
    )
    .await;
    let left = "DELETE FROM organisations.members WHERE account = $1";
    refused(&meanwhile(left, &editor).await, 403, "wrong_account");

    // Who left deletes nothing, and who stays does, whoever published it.
    not_acting(&setup.call(&editor, "DELETE", &delete).await);
    let own = setup
        .call(&editor, "DELETE", &format!("/posts/{post}"))
        .await;
    refused(&own, 404, "post_not_found");
    let deleted = setup.call(owner, "DELETE", &delete).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{:?}", deleted.body);
    let read = setup.send(get(&format!("/posts/{post}"))).await;
    assert_eq!(read.status, StatusCode::NOT_FOUND);
    let closed = setup.call(owner, "DELETE", &path(&org)).await;
    assert_eq!(closed.status, StatusCode::NO_CONTENT, "{:?}", closed.body);
    let late = post_by(setup, &org, &next, "Moss.");
    refused(&put(setup, owner, &late).await, 403, "wrong_account");
}

#[sqlx::test(migrations = false)]
async fn a_former_member_takes_their_name_and_leaves_the_post(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let editor = setup.device().await;
    let org = with_account(&site).await;
    let membership = join(setup, owner, &editor, &path(&org), "editor").await;
    let post = post_of(setup, &editor, &org).await;
    let left = setup.call(owner, "DELETE", &membership).await;
    assert_eq!(left.status, StatusCode::NO_CONTENT, "{:?}", left.body);

    let bundle = site.export(&editor).await;
    let entries: Vec<&str> = bundle.lines().filter(|line| line.contains(&post)).collect();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert!(entries[0].contains("voice_post"), "{entries:?}");
    assert!(entries[0].contains(&id(&org)), "{entries:?}");
    assert!(!entries[0].contains("envelope"), "{entries:?}");

    site.delete_account(&editor).await;
    site.run_outbox().await;
    let read = setup.send(get(&format!("/posts/{post}"))).await;
    assert_eq!(read.status, StatusCode::OK, "{:?}", read.body);
    let publisher = format!("/posts/{post}/publisher?organisation={}", id(&org));
    let read = site.own(owner, &publisher).await;
    assert_eq!(read, json!({"published_by": null}));
    let row = "SELECT to_jsonb(p)::text || coalesce(encode(request_signature, 'escape'), '')
               FROM posts.posts p";
    let row: String = sqlx::query_scalar(row).fetch_one(&pool).await.unwrap();
    assert!(!row.contains(&id(&editor)), "{row}");
    assert!(!row.contains(&hex(key_id(&editor).as_bytes())), "{row}");
    assert!(row.contains(r#""request_signature": null"#), "{row}");
}

#[sqlx::test(migrations = false)]
async fn the_members_of_an_organisation_share_its_budget_of_posts(pool: PgPool) {
    let two = ClassLimits {
        client: None,
        account: Some(Quota::new(2, 600).unwrap()),
    };
    let rate = RateLimits::off().with_class(LimitClass::PostWrite, two);
    let site = limited(pool, rate).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let (editor, other) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    join(setup, owner, &other, &path(&org), "editor").await;
    let post = post_by(setup, &org, &org, "Moss.");
    refused(&put(setup, stranger, &post).await, 403, "wrong_account");
    post_of(setup, &editor, &org).await;
    let last = post_of(setup, owner, &org).await;
    let flood = put(setup, owner, &post).await;
    refused(&flood, 429, "rate_limited");
    assert!(flood.headers.contains_key("retry-after"));
    let story = story_by(setup, &org, &org, "Moss.");
    let flood = stories::put(setup, &other, &story).await;
    refused(&flood, 429, "rate_limited");
    // Nobody can keep the others from taking a post down.
    let delete = format!("/posts/{last}?organisation={}", id(&org));
    let deleted = setup.call(&editor, "DELETE", &delete).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{:?}", deleted.body);
}

/// A story of the text `text` in the name of `author`, signed with the key of
/// `signer`.
fn story_by(setup: &Setup, author: &Device, signer: &Device, text: &str) -> Vec<u8> {
    let content = StoryContent::Text(TextBlock::new(text).unwrap());
    let story = Story::new(author.account, setup.now(), content).unwrap();
    story.sign(&signer.key).unwrap().as_bytes().to_vec()
}

/// The id of a story that `by` published for `org`.
async fn story_of(setup: &Setup, by: &Device, org: &Device, text: &str) -> String {
    let story = story_by(setup, org, org, text);
    let reply = stories::put(setup, by, &story).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    stories::id(&story)
}

#[sqlx::test(migrations = false)]
async fn editors_publish_stories_as_the_organisation_for_who_follows_it(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let (admin, editor) = (setup.device().await, setup.device().await);
    let member = setup.device().await;
    let org = with_account(&site).await;
    for (who, role) in [(&admin, "admin"), (&editor, "editor"), (&member, "member")] {
        join(setup, owner, who, &path(&org), role).await;
    }
    assert_eq!(follow(setup, stranger, &org).await.0, StatusCode::CREATED);

    let story = story_by(setup, &org, &org, "Moss grows.");
    for by in [&member, stranger] {
        refused(&stories::put(setup, by, &story).await, 403, "wrong_account");
    }
    let forged = story_by(setup, &org, &editor, "Signed by a member.");
    let forged = stories::put(setup, &editor, &forged).await;
    refused(&forged, 403, "wrong_signer");
    let text = StoryContent::Text(TextBlock::new("Old moss.").unwrap());
    let old = stories::signed(&org, setup.now().as_secs() - 301, text);
    refused(&stories::put(setup, &editor, &old).await, 422, "expired");
    let first = stories::put(setup, &editor, &story).await;
    assert_eq!(first.status, StatusCode::CREATED, "{:?}", first.body);
    let again = stories::put(setup, &admin, &story).await;
    assert_eq!((again.status, again.json()), (StatusCode::OK, first.json()));
    let second = story_of(setup, owner, &org, "Moss still grows.").await;

    let list = stories::live(setup, &org).await;
    assert_eq!(stories::ids(&list).len(), 2);
    assert!(names(&list, key_id(&org).as_bytes()), "{list}");
    let row = site.own(stranger, "/stories/following").await;
    let entries = row["accounts"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{row}");
    assert_eq!(entries[0]["account"], json!(id(&org)));
    for answer in [&first.json(), &list, &row] {
        for by in [&editor, owner] {
            assert!(!names(answer, by.account.as_bytes()), "{answer}");
            assert!(!names(answer, key_id(by).as_bytes()), "{answer}");
        }
    }
    let of_org = |path: &str| format!("{path}?organisation={}", id(&org));
    let publisher = |story: &str| of_org(&format!("/stories/{story}/publisher"));
    let first = stories::id(&story);
    for (story, who) in [(&first, &editor), (&second, owner)] {
        let read = site.own(&admin, &publisher(story)).await;
        assert_eq!(read, json!({"published_by": id(who)}));
    }
    for by in [&editor, &member, stranger] {
        not_acting(&setup.call(by, "GET", &publisher(&first)).await);
    }
    for by in [&member, stranger] {
        let delete = of_org(&format!("/stories/{first}"));
        not_acting(&setup.call(by, "DELETE", &delete).await);
    }
    let theirs = story_of(setup, stranger, stranger, "My own moss.").await;
    let read = setup.call(owner, "GET", &publisher(&theirs)).await;
    refused(&read, 404, "story_not_found");

    let block = of_org(&format!("/social/blocks/{}", id(stranger)));
    let blocked = setup.call(&admin, "PUT", &block).await;
    assert_eq!(blocked.status, StatusCode::CREATED, "{:?}", blocked.body);
    let row = site.own(stranger, "/stories/following").await;
    assert_eq!(row["accounts"], json!([]));
}

#[sqlx::test(migrations = false)]
async fn a_story_needs_the_role_the_page_and_the_key(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let (editor, leaver) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    join(setup, owner, &leaver, &path(&org), "editor").await;
    assert_eq!(follow(setup, stranger, &org).await.0, StatusCode::CREATED);
    let kept = story_by(setup, &org, &org, "Kept moss.");
    let first = stories::put(setup, &editor, &kept).await;
    assert_eq!(first.status, StatusCode::CREATED, "{:?}", first.body);
    let seen = async || {
        let live = stories::ids(&stories::live(setup, &org).await);
        let row = site.own(stranger, "/stories/following").await;
        (live.len(), row["accounts"].as_array().unwrap().len())
    };
    assert_eq!(seen().await, (1, 1));

    // Without a public page nobody meets its stories, and none is new.
    let new = story_by(setup, &org, &org, "New moss.");
    let removed = "UPDATE organisations.organisations SET removed_by = ARRAY[id] WHERE id = $1";
    let asked = stories::put(setup, &editor, &new);
    let page = while_waiting(&pool, &org, asked, removed, &org).await;
    refused(&page, 409, "page_not_public");
    let again = stories::put(setup, &editor, &kept).await;
    assert_eq!(again.status, StatusCode::OK, "{:?}", again.body);
    assert_eq!(seen().await, (0, 0));
    sqlx::query("UPDATE organisations.organisations SET removed_by = '{}'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(seen().await, (1, 1));

    let next = replaced(setup, owner, &org).await;
    let revoked = revoke(setup, owner, &org).await;
    assert_eq!(revoked.status, StatusCode::OK, "{:?}", revoked.body);
    let late = stories::put(setup, &editor, &new).await;
    refused(&late, 403, "wrong_signer");
    let theirs = story_of(setup, &leaver, &next, "Their moss.").await;
    let new = story_by(setup, &next, &next, "Newer moss.");
    let suspended = "INSERT INTO identity.suspensions VALUES ($1, $1, 9000000000)";
    let asked = stories::put(setup, &editor, &new);
    let suspension = while_waiting(&pool, &org, asked, suspended, &editor).await;
    refused(&suspension, 503, "busy");
    let left = "DELETE FROM organisations.members WHERE account = $1";
    let asked = stories::put(setup, &leaver, &new);
    let role = while_waiting(&pool, &org, asked, left, &leaver).await;
    refused(&role, 403, "wrong_account");

    // Who left deletes nothing, and who stays does, whoever published it.
    let own = format!("/stories/{theirs}");
    let delete = format!("{own}?organisation={}", id(&org));
    not_acting(&setup.call(&leaver, "DELETE", &delete).await);
    let refusal = setup.call(&leaver, "DELETE", &own).await;
    refused(&refusal, 404, "story_not_found");
    let refusal = setup.call(&editor, "DELETE", &delete).await;
    refused(&refusal, 403, "account_suspended");
    let deleted = setup.call(owner, "DELETE", &delete).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{:?}", deleted.body);
    let publisher = delete.replace("?", "/publisher?");
    let read = setup.call(owner, "GET", &publisher).await;
    refused(&read, 404, "story_not_found");
    let live = stories::live(setup, &org).await;
    assert!(!stories::ids(&live).contains(&theirs), "{live}");
}

#[sqlx::test(migrations = false)]
async fn who_published_a_story_reads_why_it_went_and_takes_their_name_away(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let (editor, other) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    let membership = join(setup, owner, &editor, &path(&org), "editor").await;
    join(setup, owner, &other, &path(&org), "editor").await;
    let story = story_of(setup, &editor, &org, "Moss.").await;
    let gone = story_of(setup, &editor, &org, "Rude moss.").await;
    let content = json!({"kind": "story", "author": id(&org), "story_id": gone});
    let removal = site.case_of(json!({"story_id": gone}), content).await;
    site.decide(&removal, removed()).await;
    let read = case(&site, &removal).await;
    assert!(!read.to_string().contains(&id(&editor)), "{read}");
    let live = stories::live(setup, &org).await;
    assert_eq!(stories::ids(&live), [&story[..]]);

    let of_org = format!("{STATEMENTS}?organisation={}", id(&org));
    let read = site.own(&editor, &of_org).await;
    assert_eq!(read["story_statements"][0]["case_id"], json!(removal));
    let state = &read["story_statements"][0]["complaint"]["state"];
    assert_eq!(state, "not_available");
    let state = site.own(owner, &of_org).await;
    assert_eq!(
        state["story_statements"][0]["complaint"]["state"],
        "possible"
    );
    let none = site.own(&other, &of_org).await;
    assert_eq!(none["story_statements"], json!([]));

    let left = setup.call(owner, "DELETE", &membership).await;
    assert_eq!(left.status, StatusCode::NO_CONTENT, "{:?}", left.body);
    let bundle = site.export(&editor).await;
    let entry = bundle.lines().find(|line| line.contains(&story)).unwrap();
    assert!(entry.contains("voice_story"), "{entry}");
    assert!(entry.contains(&id(&org)), "{entry}");
    assert!(!entry.contains("envelope"), "{entry}");

    site.delete_account(&editor).await;
    site.run_outbox().await;
    let live = stories::live(setup, &org).await;
    assert_eq!(stories::ids(&live), [&story[..]]);
    let publisher = format!("/stories/{story}/publisher?organisation={}", id(&org));
    let read = site.own(owner, &publisher).await;
    assert_eq!(read, json!({"published_by": null}));
}

async fn run(pool: &PgPool, sql: &'static str) {
    sqlx::query(sql).execute(pool).await.unwrap();
}

/// The id of a new project of the owner, private, one for each `key`.
async fn project(site: &Site, key: &str) -> String {
    let body = json!({"name": "Moss Film", "creation_key": key.repeat(16)});
    let project = tell(&site.setup, &site.owner, "POST", "/projects", &body).await;
    project.json()["id"].as_str().unwrap().to_owned()
}

/// What the hub answers `by`, who asks it to show `post` on the pages with
/// these ids, and on its author's timeline if `on_timeline`.
async fn attach(
    setup: &Setup,
    by: &Device,
    post: &str,
    pages: [Option<&str>; 2],
    on_timeline: bool,
) -> Reply {
    let [organisation, project] = pages;
    let body = json!({"organisation": organisation, "project": project,
                      "on_timeline": on_timeline});
    tell(setup, by, "PUT", &format!("/posts/{post}/pages"), &body).await
}

/// [`attach`], which works.
async fn place(
    setup: &Setup,
    by: &Device,
    post: &str,
    pages: [Option<&str>; 2],
    on_timeline: bool,
) {
    let placed = attach(setup, by, post, pages, on_timeline).await;
    let status = placed.status;
    assert_eq!(status, StatusCode::NO_CONTENT, "{:?}", placed.body);
}

const PUBLIC: &str = "UPDATE projects.projects SET public_at = now()";
const PRIVATE: &str = "UPDATE projects.projects SET public_at = NULL";
/// The projects go public after the authors of their posts left.
const LEFT_BEHIND: &str = "WITH posts AS (UPDATE posts.posts SET author_left = true)
                           UPDATE projects.projects SET public_at = now()";

/// The operations that name a post and show nobody one of somebody else. A new
/// operation belongs here only if one of the reasons holds for it, and otherwise
/// in the test below.
const NO_READ_OF_ANOTHERS_POST: &[&str] = &[
    // A photo on a node: `a_photo_on_a_node_is_for_who_reads_what_shows_it`.
    "GET /media/previews-for-members/{post_or_story_id}/{object_id}",
    "GET /media/previews/{post_or_story_id}/{object_id}",
    "GET /media/relay-for-members/{post_or_story_id}/v1/objects/{object_id}",
    "GET /media/relay/{post_or_story_id}/v1/objects/{object_id}",
    // For its author, or the members of the organisation that is.
    "DELETE /comments/by-post/{post_id}/closed",
    "DELETE /posts/{post_id}",
    "DELETE /posts/{post_id}/pages/{page}",
    "GET /comments/by-post/{post_id}/hidden",
    "GET /notifications/mine",
    "GET /posts/own",
    "GET /posts/withheld/{post_id}",
    "GET /posts/{post_id}/collections",
    "GET /posts/{post_id}/publisher",
    "GET /social/post-likes/{post_id}/likers",
    "PUT /comments/by-post/{post_id}/closed",
    "PUT /posts/{post_id}",
    "PUT /posts/{post_id}/area",
    "PUT /posts/{post_id}/collections",
    "PUT /posts/{post_id}/pages",
    "PUT /posts/{post_id}/topic",
    // The figures of a post in a request to work together: everyone read it when
    // its author attached them, as the test below asks.
    "GET /collaborations/requests/received",
    "GET /collaborations/requests/sent",
    "POST /collaborations/requests",
    // A highlight stands in no project.
    "GET /posts/highlights/{account}",
    // A draft that nobody published, for the two sides of its request.
    "GET /collaborations/requests/{id}/drafts/{draft}",
    "POST /collaborations/requests/{id}/drafts",
    // The drafts of a part, or what counts for a month, for staff who decide about
    // an objection to it.
    "GET /collaborations/objections/{id}",
    // The ids of what its author counted for a partnership, for the two sides.
    "GET /collaborations/requests/{id}/partnership",
    "POST /collaborations/requests/{id}/partnership/confirm",
    "POST /collaborations/requests/{id}/partnership/end",
    "PUT /collaborations/requests/{id}/partnership/page",
    // What the caller wrote, liked or reported, or a decision about it.
    "DELETE /social/post-likes/{post_id}",
    "GET /comments/mine",
    "GET /comments/withheld/{comment_id}",
    "GET /comments/{comment_id}",
    "GET /moderation/held",
    "GET /moderation/reports",
    "GET /moderation/statements",
    "POST /moderation/open-reports/state",
    // The caller's post in a collection that everyone finds.
    "GET /posts/collections/mine",
    // For curators: the ids that they chose while everyone read the posts, and
    // whether everyone does now.
    "GET /posts/staff/collections",
    // For moderators, about a case or an order.
    "GET /moderation/cases",
    "GET /moderation/cases/{case_id}",
    "GET /moderation/cases/{case_id}/post",
    "GET /moderation/complaints",
    "GET /moderation/orders",
    "POST /moderation/orders",
    "POST /moderation/orders/{order_id}/answer",
    "POST /moderation/orders/{order_id}/end",
    "POST /moderation/orders/{order_id}/silence",
];

/// Whether `part` of the API description `doc` has one of `names`, itself, as a
/// parameter or in a schema it refers to.
fn has_a_name(doc: &Value, part: &Value, names: &[&str], seen: &mut Vec<String>) -> bool {
    let Value::Object(members) = part else {
        let mut items = part.as_array().into_iter().flatten();
        return items.any(|item| has_a_name(doc, item, names, seen));
    };
    if let Some(schema) = members.get("$ref").and_then(Value::as_str) {
        let new = !seen.contains(&schema.to_owned());
        seen.push(schema.to_owned());
        let schema = doc.pointer(schema.trim_start_matches('#')).unwrap();
        return new && has_a_name(doc, schema, names, seen);
    }
    let parameter = members.get("name").and_then(Value::as_str);
    let properties = members.get("properties").and_then(Value::as_object);
    properties.is_some_and(|all| names.iter().any(|name| all.contains_key(*name)))
        || parameter.is_some_and(|name| names.contains(&name))
        || members
            .values()
            .any(|part| has_a_name(doc, part, names, seen))
}

/// The operations of the API whose description has one of `names`.
fn named_by(names: &[&str]) -> BTreeSet<String> {
    let doc = ws_api::openapi(&ws_app::registry().unwrap()).unwrap();
    let doc = serde_json::to_value(doc).unwrap();
    let mut naming = BTreeSet::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        for (method, operation) in item.as_object().unwrap() {
            let parts = ["parameters", "requestBody", "responses"].map(|part| &operation[part]);
            let named = |part| has_a_name(&doc, part, names, &mut Vec::new());
            if parts.into_iter().any(named) {
                naming.insert(format!("{} {path}", method.to_uppercase()));
            }
        }
    }
    naming
}

/// Fails also for a new operation that names a post and is neither asked here
/// nor in the list above.
#[sqlx::test(migrations = false)]
async fn only_its_members_find_a_post_in_a_private_project(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, follower) = (&site.setup, &site.owner, &site.reporter);
    let (author, stranger) = (setup.device().await, setup.device().await);
    let (admin, editor) = (setup.device().await, setup.device().await);
    let (member, former) = (setup.device().await, setup.device().await);
    let (org, project) = (with_account(&site).await, project(&site, "02").await);
    for (who, role) in [(&author, "member"), (&admin, "admin"), (&editor, "editor")] {
        join(setup, owner, who, &path(&org), role).await;
    }
    let project_path = format!("/projects/{project}");
    for who in [&author, &member, &former] {
        join(setup, owner, who, &project_path, "contributor").await;
    }
    let place_of_org = invited(setup, owner, &org, &project_path, "contributor").await;
    let accept = as_org(&format!("{place_of_org}/accept"), &org);
    worked(&setup.call(&admin, "POST", &accept).await);
    let leave = format!("{project_path}/leave");
    worked(&setup.call(&former, "POST", &leave).await);
    let post = post_of(setup, &author, &author).await;
    let written = commented(setup, &author, &post).await;
    run(site.setup.state.pool(), PUBLIC).await;
    for page in [id(&author), id(&org), project.clone()] {
        let followed = follow_page(setup, follower, &page).await.0;
        assert_eq!(followed, StatusCode::CREATED);
    }
    // Also on its author's timeline and on the page of an organisation.
    let pages = [Some(&*id(&org)), Some(&*project)];
    place(setup, &author, &post, pages, true).await;
    let (topic, nature) = (format!("/posts/{post}/topic"), json!({"topic": "nature"}));
    worked(&tell(setup, &author, "PUT", &topic, &nature).await);
    let (area, saxony) = (format!("/posts/{post}/area"), json!({"area": "de-sn"}));
    worked(&tell(setup, &author, "PUT", &area, &saxony).await);

    // Staff chose it for a collection while everyone read it, beside three that
    // everyone still does.
    let mut chosen = vec![post.clone()];
    let mut others = Vec::new();
    for _ in 0..3 {
        let other = setup.device().await;
        chosen.push(post_of(setup, &other, &other).await);
        others.push(other);
    }
    let words = json!({"de": "Moos", "en": "Moss"});
    let collection = |posts: &[String]| {
        json!({"version": 0, "title": words, "sentence": words,
               "ends_at": setup.now().as_secs() + 60, "posts": posts})
    };
    let collected = "08".repeat(16);
    let path_of = |id: &str| format!("/posts/staff/collections/{id}");
    site.staff("PUT", &path_of(&collected), Some(collection(&chosen)))
        .await;

    let naming = named_by(&["post", "post_id", "post_ids", "post_or_story_id"]);
    let report = json!({"category": "hate", "ground": "guideline", "post_id": post,
                        "explanation": "It mocks."});
    let mut about_comment = report.clone();
    about_comment["comment_id"] = json!(written);
    let mut open_report = report.clone();
    let page = |page: &str| get(&format!("/posts/by-account/{page}"));
    let [single, like, liked, comments] = [
        format!("/posts/{post}"),
        format!("/social/post-likes/{post}"),
        format!("/social/post-likes?post_ids={post}"),
        format!("/comments/by-post/{post}"),
    ];
    // Who liked it while they read it finds not even that.
    for by in [&editor, &former, follower] {
        worked(&setup.call(by, "PUT", &like).await);
    }
    let in_project = format!("{comments}/in-project");
    // The members of the project, and those who act for one. Not somebody who
    // follows all three pages.
    for (sql, by, reads) in [
        (PUBLIC, &stranger, true),
        (PRIVATE, &member, true),
        (PRIVATE, &admin, true),
        (PRIVATE, &editor, false),
        (PRIVATE, &former, false),
        (PRIVATE, follower, false),
        (LEFT_BEHIND, &member, false),
    ] {
        run(site.setup.state.pool(), sql).await;
        let comment = comment(by, &post, "And mine.");
        let sent = json!({"comment": b64(&comment)}).to_string();
        let comment = format!("/comments/{}", comment_id(&comment));
        let feed = setup.signed(follower, "GET", "/posts/feed", "");
        let as_by = |method: &str, path: &str, body: &str| setup.signed(by, method, path, body);
        let reported = as_by("POST", "/moderation/reports", &report.to_string());
        open_report["request_id"] = json!(id(by).repeat(2));
        let path = "/moderation/open-reports";
        let opened = devices::request("POST", path, open_report.to_string(), None);
        let asked = [
            ("GET /posts/{post_id}", get(&single)),
            ("GET /posts/by-account/{account}", page(&id(&author))),
            ("GET /posts/by-account/{account}", page(&id(&org))),
            ("GET /posts/by-account/{account}", page(&project)),
            ("GET /posts/explore", get("/posts/explore")),
            (
                "GET /posts/collections/{id}",
                get(&format!("/posts/collections/{collected}")),
            ),
            ("GET /posts/search", get("/posts/search?q=moss")),
            ("GET /posts/by-topic/{topic}", get("/posts/by-topic/nature")),
            ("GET /posts/by-area/{area}", get("/posts/by-area/de")),
            ("GET /posts/feed", feed),
            ("GET /comments/by-post/{post_id}", get(&comments)),
            (
                "GET /posts/by-project/{project}",
                as_by("GET", &format!("/posts/by-project/{project}"), ""),
            ),
            (
                "GET /posts/{post_id}/in-project",
                as_by("GET", &format!("{single}/in-project"), ""),
            ),
            (
                "GET /comments/by-post/{post_id}/in-project",
                as_by("GET", &in_project, ""),
            ),
            ("PUT /comments/{comment_id}", as_by("PUT", &comment, &sent)),
            ("PUT /social/post-likes/{post_id}", as_by("PUT", &like, "")),
            ("GET /social/post-likes", as_by("GET", &liked, "")),
            ("POST /moderation/reports", reported),
            (
                "POST /moderation/reports",
                as_by("POST", "/moderation/reports", &about_comment.to_string()),
            ),
            ("POST /moderation/open-reports", opened),
        ];
        let mut known: BTreeSet<String> = asked.iter().map(|asked| asked.0.to_owned()).collect();
        known.extend(NO_READ_OF_ANOTHERS_POST.iter().map(|&o| o.to_owned()));
        // Staff who choose posts for Explore find what everyone finds.
        known.insert("GET /posts/staff/candidates/{post_id}".to_owned());
        assert_eq!(naming, known);
        let candidate = format!("/posts/staff/candidates/{post}");
        let (status, _) = site.try_staff("GET", &candidate, None).await;
        assert_eq!(status.is_success(), sql == PUBLIC, "{status}");
        let none = ["1", "2"].map(|end| {
            let end = if post.ends_with(end) { "0" } else { end };
            format!("{}{end}", &post[..65])
        });
        let [first, second] = none;
        let wanted = collection(&[post.clone(), first, second]);
        let put = path_of(&"07".repeat(16));
        let (_, refused) = site.try_staff("PUT", &put, Some(wanted)).await;
        // The first post that nobody finds.
        assert_eq!(refused["block"], u32::from(sql == PUBLIC), "{refused}");
        for (operation, request) in asked {
            // The others do not know who asks.
            let signed = request.headers().contains_key("whitespace-signature");
            let expected = sql == PUBLIC || (reads && signed && !operation.ends_with("/feed"));
            let reply = setup.send(request).await;
            // What an answer that finds the post holds.
            let needle = match operation {
                "GET /social/post-likes" => "\"liked\":true",
                _ if operation.starts_with("GET /comments") => &written,
                _ if operation.starts_with("POST") => "",
                _ => &post,
            };
            let body = String::from_utf8_lossy(&reply.body);
            let found = reply.status.is_success() && body.contains(needle);
            assert_eq!(found, expected, "{operation} {}: {body}", reply.status);
        }
        // What a member writes there is published for the others.
        review(setup).await;
        if sql == PRIVATE {
            let written = comments_of(&site, &member, &in_project).await;
            assert_eq!(written.contains(&comment.replace("/comments/", "")), reads);
        }
    }
    for (other, post) in others.iter().zip(&chosen[1..]) {
        worked(&setup.call(other, "DELETE", &format!("/posts/{post}")).await);
    }
    assert!(!site.export(owner).await.contains(&post));
    run(
        site.setup.state.pool(),
        "UPDATE posts.posts SET author_left = false",
    )
    .await;
    // Its author attaches its figures to a request while everyone reads it.
    let from = json!({"requests_from": "everyone"});
    worked(
        &tell(
            setup,
            &member,
            "PUT",
            "/collaborations/requests-from",
            &from,
        )
        .await,
    );
    let asked = json!({"account": id(&member), "title": "Moss", "brief": "Ten photos.",
                       "creation_key": "0a".repeat(16), "figures": {"post_ids": [post]}});
    for (sql, status) in [
        (PUBLIC, StatusCode::CREATED),
        (PRIVATE, StatusCode::NOT_FOUND),
    ] {
        run(
            site.setup.state.pool(),
            "DELETE FROM collaborations.requests",
        )
        .await;
        run(site.setup.state.pool(), sql).await;
        let sent = tell(setup, &author, "POST", "/collaborations/requests", &asked).await;
        assert_eq!(sent.status, status, "{:?}", sent.body);
    }

    // Its author reads who likes it and who wrote under it until they leave.
    let likers = format!("{like}/likers");
    let hidden = format!("{comments}/hidden");
    let closed = format!("{comments}/closed");
    let commented = json!({"kind": "post_commented", "post_id": post}).to_string();
    let collected = json!({"kind": "post_collected", "post_id": post}).to_string();
    site.run_outbox().await;
    for status in [StatusCode::OK, StatusCode::NOT_FOUND] {
        let there = status == StatusCode::OK;
        for list in [&likers, &hidden, &in_project] {
            assert_eq!(
                setup.call(&author, "GET", list).await.status,
                status,
                "{list}"
            );
        }
        let told = told(&site, &author, NOTIFICATIONS).await;
        assert_eq!(told.contains(&commented), there, "{told:?}");
        assert_eq!(told.contains(&collected), there, "{told:?}");
        let bundle = site.export(&author).await;
        assert_eq!(bundle.contains("like_received"), there);
        assert!(bundle.contains(&post));
        let own = placed(&site, &author, "/posts/own?").await;
        assert_eq!(own[0].0, post);
        let close = setup.call(&author, "PUT", &closed).await;
        assert_eq!(close.status.is_success(), there, "{:?}", close.body);
        if there {
            worked(&setup.call(&author, "POST", &leave).await);
        }
    }
    // It stays in the project, and shows there alone.
    for (page, posts) in [(&project, 1), (&id(&author), 0)] {
        let list = format!("/posts/by-project/{page}?");
        assert_eq!(placed(&site, &member, &list).await.len(), posts);
    }
    // A sample drawn now does not hold it later either.
    run(site.setup.state.pool(), "DELETE FROM posts.explore_draws").await;
    for sql in [PRIVATE, PUBLIC] {
        run(site.setup.state.pool(), sql).await;
        let explore = setup.send(get("/posts/explore")).await.json();
        assert_eq!(explore["posts"], json!([]), "{sql}");
    }
    // A page that a moderator took down takes no post with it.
    place(setup, &author, &post, pages, true).await;
    let read = async || setup.send(get(&format!("/posts/{post}"))).await.json();
    assert_eq!(read().await["project"], json!(project));
    run(
        site.setup.state.pool(),
        "UPDATE projects.projects SET removed_by = ARRAY[id]",
    )
    .await;
    assert_eq!(read().await["project"], Value::Null);
    assert_eq!(read().await["organisation"], json!(id(&org)));
    let list = setup.send(page(&project)).await.json();
    assert_eq!(list["posts"], json!([]));
}

/// The photos of a post and of a story in a private project, and the hub's
/// previews of them, come to its members alone, who sign for them. Everyone gets that of the post once the project is
/// public.
#[sqlx::test(migrations = false)]
async fn a_photo_on_a_node_is_for_who_reads_what_shows_it(pool: PgPool) {
    let (mut site, hosted, _dir) = Site::start_hosted(&pool).await;
    let node = Arc::new(relay::PhotoNode::default());
    site.setup.state = site.setup.state.clone().with_extension(ProjectsOpen);
    relay::relay_from(&mut site.setup, &hosted, node.clone());
    let project = project(&site, "02").await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let member = setup.device().await;
    let project_path = format!("/projects/{project}");
    join(setup, owner, &member, &project_path, "contributor").await;
    let (photo, tall) = (
        common::images::png(12_600, 1),
        common::images::png(22_090, 2),
    );
    let post = photo_post(setup, owner, &photo).await;
    place(setup, owner, &post, [None, Some(&project)], false).await;
    let (grant, _) = common::storage::grant(setup, owner, &tall).await;
    upload(setup, &grant, &tall).await;
    let at = setup.now();
    let expiry = Some(at.saturating_add(stories::DAY));
    let manifest = common::storage::register(setup, owner, &[&tall], at, expiry).await;
    let image = ImageBlock::new(ContentId::of(&tall), AspectRatio::Portrait9x16, "Moss.");
    let image = image.unwrap();
    let story = stories::signed(owner, at.as_secs(), StoryContent::Image { manifest, image });
    let body = json!({"story": b64(&story), "project": project});
    let story = stories::id(&story);
    let sent = tell(setup, owner, "PUT", &format!("/stories/{story}"), &body).await;
    assert_eq!(sent.status, StatusCode::CREATED, "{:?}", sent.body);
    relay::move_photos(&pool).await;

    // Each stands in for the preview of the other.
    relay::give_preview(&pool, &photo, &tall).await;
    relay::give_preview(&pool, &tall, &photo).await;

    for (content, photo, small) in [(&post, &photo, &tall), (&story, &tall, &photo)] {
        node.hold(photo);
        let (relayed, preview) = (
            relay::path(content, photo),
            relay::preview_path(content, photo),
        );
        for (sql, public, bytes) in [
            (PRIVATE, &relayed, photo),
            (PRIVATE, &preview, small),
            (PUBLIC, &relayed, photo),
            (PUBLIC, &preview, small),
        ] {
            run(&pool, sql).await;
            let signed = public
                .replace("/relay/", "/relay-for-members/")
                .replace("/previews/", "/previews-for-members/");
            // What was sent while the project was private stays with its members.
            let everyone = sql == PUBLIC && content == &post;
            for (request, reads) in [
                (get(public), everyone),
                (setup.signed(stranger, "GET", &signed, ""), everyone),
                (setup.signed(&member, "GET", &signed, ""), true),
            ] {
                let reply = setup.send(request).await;
                let found = reply.status == StatusCode::OK && reply.body == *bytes;
                assert_eq!(found, reads, "{sql} {}: {public}", reply.status);
                // A shared copy would reach people outside the project.
                assert_eq!(reply.header("cache-control"), "no-store");
                assert!(reads || reply.status == StatusCode::NOT_FOUND);
            }
        }
    }
}

#[sqlx::test(migrations = false)]
async fn a_page_shows_the_posts_attached_to_it_in_their_place_in_time(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let author = setup.device().await;
    let org = with_account(&site).await;
    join(setup, owner, &author, &path(&org), "member").await;
    let page = id(&org);
    let mut posts = Vec::new();
    for by in [&author, &org, &author] {
        let text = format!("Moss {}.", posts.len());
        let post = post_by(setup, by, by, &text);
        let caller = if by.account == org.account { owner } else { by };
        assert_eq!(put(setup, caller, &post).await.status, StatusCode::CREATED);
        posts.push(post.0.replace("/posts/", ""));
    }
    place(setup, &author, &posts[2], [None, None], true).await;
    place(setup, &author, &posts[0], [Some(&page), None], false).await;
    // The posts of `of` one by one, each with the page it names.
    let shown = async |of: &str| {
        let (mut found, mut cursor) = (Vec::new(), String::new());
        loop {
            let list = format!("/posts/by-account/{of}?limit=1{cursor}");
            let list = setup.send(get(&list)).await.json();
            for post in list["posts"].as_array().unwrap() {
                let place = posts.iter().position(|id| post["post_id"] == json!(id));
                found.push((place.unwrap(), post["organisation"] == json!(page)));
            }
            let Some(next) = list["next_cursor"].as_str() else {
                return found;
            };
            cursor = format!("&cursor={next}");
        }
    };
    let status = async |post: usize| {
        let read = format!("/posts/{}", posts[post]);
        setup.send(get(&read)).await.status
    };
    assert_eq!(shown(&page).await, [(1, false), (0, true)]);
    assert_eq!(shown(&id(&author)).await, [(2, false)]);
    assert_eq!(status(0).await, StatusCode::OK);
    follow(setup, owner, &author).await;
    let feed = site.own(owner, "/posts/feed").await["posts"].clone();
    assert_eq!(feed.as_array().map(Vec::len), Some(1), "{feed}");

    // What an author decides holds on a page too.
    let readers = json!({"readers": "signed_in"});
    tell(setup, &author, "PUT", "/identity/readers", &readers).await;
    assert_eq!(shown(&page).await, [(1, false)]);
    assert_eq!(status(0).await, StatusCode::UNAUTHORIZED);
    let readers = json!({"readers": "everybody"});
    tell(setup, &author, "PUT", "/identity/readers", &readers).await;

    // While the page is down, so are the posts that stand nowhere else.
    run(
        site.setup.state.pool(),
        "DELETE FROM organisations.verified_websites",
    )
    .await;
    assert_eq!(shown(&page).await, []);
    for post in [0, 1] {
        assert_eq!(status(post).await, StatusCode::NOT_FOUND, "{post}");
    }
    place(setup, &author, &posts[0], [Some(&page), None], true).await;
    assert_eq!(shown(&id(&author)).await, [(2, false), (0, false)]);
    verify(setup, &org).await;
    assert_eq!(shown(&id(&author)).await, [(2, false), (0, true)]);

    suspend(setup, &author).await;
    run(
        site.setup.state.pool(),
        "UPDATE identity.suspensions SET ends_at = NULL",
    )
    .await;
    assert_eq!(shown(&page).await, [(1, false)]);
    run(site.setup.state.pool(), "DELETE FROM identity.suspensions").await;

    let closed = setup.call(owner, "DELETE", &path(&org)).await;
    assert_eq!(closed.status, StatusCode::NO_CONTENT, "{:?}", closed.body);
    site.run_outbox().await;
    assert_eq!(shown(&id(&author)).await, [(2, false), (0, false)]);
    let kept = "SELECT count(*) FROM posts.posts WHERE organisation IS NOT NULL";
    let kept: i64 = sqlx::query_scalar(kept).fetch_one(&pool).await.unwrap();
    assert_eq!(kept, 0);
}

#[sqlx::test(migrations = false)]
async fn the_end_of_a_private_project_makes_none_of_its_posts_public(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let org = with_account(&site).await;
    let ends = [
        (PRIVATE, "02", StatusCode::NOT_FOUND),
        (PUBLIC, "03", StatusCode::OK),
    ];
    for (sql, key, status) in ends {
        let project = project(&site, key).await;
        run(site.setup.state.pool(), sql).await;
        let post = post_by(setup, owner, owner, sql);
        assert_eq!(put(setup, owner, &post).await.status, StatusCode::CREATED);
        let post_id = post.0.replace("/posts/", "");
        let pages = [Some(&*id(&org)), Some(&*project)];
        place(setup, owner, &post_id, pages, true).await;
        for route in ["archive", "leave"] {
            let path = format!("/projects/{project}/{route}");
            let done = setup.call(owner, "POST", &path).await;
            assert_eq!(done.status, StatusCode::NO_CONTENT, "{:?}", done.body);
        }
        site.run_outbox().await;
        let read = setup.send(get(&post.0)).await;
        assert_eq!(read.status, status, "{sql}");
        assert!(read.status != StatusCode::OK || read.json()["project"].is_null());
    }
}

#[sqlx::test(migrations = false)]
async fn a_post_that_moves_while_its_page_ends_stays_where_it_moved(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let (org, new_org) = (with_account(&site).await, with_account(&site).await);
    let (public, private) = (project(&site, "02").await, project(&site, "03").await);
    let publish = "UPDATE projects.projects SET public_at = now() WHERE id = decode($1, 'hex')";
    let published = sqlx::query(publish).bind(&public).execute(&pool).await;
    published.unwrap();
    let (org_id, new_org) = (id(&org), id(&new_org));
    let project_path = format!("/projects/{public}");
    let ends = [
        (
            [Some(&*org_id), None],
            [Some(&*new_org), None],
            vec![("DELETE", path(&org))],
        ),
        (
            [None, Some(&*public)],
            [None, Some(&*private)],
            ["archive", "leave"]
                .map(|end| ("POST", format!("{project_path}/{end}")))
                .to_vec(),
        ),
    ];
    for (from, to, end) in ends {
        let post = post_of(setup, owner, owner).await;
        place(setup, owner, &post, from, true).await;
        for (method, path) in end {
            let ended = setup.call(owner, method, &path).await;
            assert_eq!(ended.status, StatusCode::NO_CONTENT, "{:?}", ended.body);
        }
        let mut moving = begin_write(&pool).await.unwrap();
        let moves = "UPDATE posts.posts SET organisation = decode($2, 'hex'),
                         project = decode($3, 'hex') WHERE post_id = decode($1, 'hex')";
        let moved = sqlx::query(moves).bind(&post).bind(to[0]).bind(to[1]);
        moved.execute(&mut *moving).await.unwrap();
        tokio::join!(site.run_outbox(), async {
            lock_waiters(&pool, 1).await;
            moving.commit().await.unwrap();
        });
        let stands = "SELECT encode(organisation, 'hex'), encode(project, 'hex')
                      FROM posts.posts WHERE post_id = decode($1, 'hex')";
        let stands: (Option<String>, Option<String>) = sqlx::query_as(stands)
            .bind(&post)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!([stands.0.as_deref(), stands.1.as_deref()], to);
    }

    // Nor does a request that keeps a page bring back one that ends.
    let post = post_of(setup, owner, owner).await;
    place(setup, owner, &post, [None, Some(&*private)], true).await;
    let mut ending = begin_write(&pool).await.unwrap();
    let ends = sqlx::query("UPDATE posts.posts SET project = NULL");
    ends.execute(&mut *ending).await.unwrap();
    let path = format!("/posts/{post}/pages");
    let kept = json!({"organisation": null, "project": private, "on_timeline": true});
    let (kept, ()) = tokio::join!(tell(setup, owner, "PUT", &path, &kept), async {
        lock_waiters(&pool, 1).await;
        ending.commit().await.unwrap();
    });
    refused(&kept, 404, "page_not_found");
}

/// The posts of the list at `path` as `by` reads it, one page each, and where
/// it says they show.
async fn placed(site: &Site, by: &Device, path: &str) -> Vec<(String, [Value; 3])> {
    let (mut found, mut cursor) = (Vec::new(), String::new());
    loop {
        let list = site.own(by, &format!("{path}limit=1{cursor}")).await;
        for post in list["posts"].as_array().unwrap() {
            let places = ["organisation", "project", "on_timeline"];
            let places = places.map(|place| post[place].clone());
            found.push((post["post_id"].as_str().unwrap().to_owned(), places));
        }
        let Some(next) = list["next_cursor"].as_str() else {
            return found;
        };
        cursor = format!("&cursor={next}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_member_adds_their_own_post_to_a_page_and_a_former_one_does_not(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let author = setup.device().await;
    let (org, project) = (with_account(&site).await, project(&site, "02").await);
    let org_id = id(&org);
    let (at_org, at_project) = ([Some(&*org_id), None], [None, Some(&*project)]);
    let project_path = format!("/projects/{project}");
    let memberships = [
        join(setup, owner, &author, &path(&org), "member").await,
        join(setup, owner, &author, &project_path, "contributor").await,
    ];
    let (post, theirs) = (
        post_of(setup, &author, &author).await,
        post_of(setup, stranger, stranger).await,
    );
    let person = id(&author);
    for (by, post, pages) in [
        (stranger, &theirs, at_org),
        (stranger, &theirs, at_project),
        // A page of the wrong kind, and a person.
        (&author, &post, [Some(&*project), None]),
        (&author, &post, [None, Some(&*org_id)]),
        (&author, &post, [Some(&*person), None]),
    ] {
        let reply = attach(setup, by, post, pages, true).await;
        refused(&reply, 404, "page_not_found");
    }
    let voice = post_of(setup, owner, &org).await;
    let deleted = post_of(setup, &author, &author).await;
    let own = format!("/posts/{deleted}");
    let gone = setup.call(&author, "DELETE", &own).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT);
    let taken_down = post_of(setup, &author, &author).await;
    let content = json!({"kind": "post", "author": person, "post_id": taken_down});
    let case = site.case_of(json!({"post_id": taken_down}), content).await;
    site.decide(&case, removed()).await;
    for (by, post) in [
        (owner, &post),
        (owner, &voice),
        (&author, &deleted),
        (&author, &taken_down),
    ] {
        let reply = attach(setup, by, post, at_org, true).await;
        refused(&reply, 404, "post_not_found");
    }

    run(
        site.setup.state.pool(),
        "DELETE FROM organisations.verified_websites",
    )
    .await;
    let reply = attach(setup, &author, &post, at_org, true).await;
    refused(&reply, 409, "page_not_public");
    let reply = attach(setup, stranger, &theirs, at_org, true).await;
    refused(&reply, 404, "page_not_found");
    verify(setup, &org).await;

    let both = [Some(&*org_id), Some(&*project)];
    place(setup, &author, &post, both, true).await;
    for membership in &memberships {
        let left = setup.call(owner, "DELETE", membership).await;
        assert_eq!(left.status, StatusCode::NO_CONTENT, "{:?}", left.body);
    }
    // What is there stays, and what they drop they cannot add again.
    place(setup, &author, &post, both, false).await;
    place(setup, &author, &post, at_org, true).await;
    place(setup, &author, &post, [None, None], true).await;
    for pages in [at_org, at_project] {
        let reply = attach(setup, &author, &post, pages, true).await;
        refused(&reply, 404, "page_not_found");
    }
    let mine = post_of(setup, owner, owner).await;
    let archived = format!("{project_path}/archive");
    let archived = setup.call(owner, "POST", &archived).await;
    assert_eq!(archived.status, StatusCode::NO_CONTENT);
    let reply = attach(setup, owner, &mine, at_project, true).await;
    refused(&reply, 404, "page_not_found");
}

#[sqlx::test(migrations = false)]
async fn a_role_that_ends_while_a_request_waits_places_nothing(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let (org, project) = (with_account(&site).await, project(&site, "02").await);
    let (org_id, project_path) = (id(&org), format!("/projects/{project}"));
    let pages = [
        (
            path(&org),
            [Some(&*org_id), None],
            "SELECT id FROM organisations.organisations FOR UPDATE",
            "DELETE FROM organisations.members WHERE account = $1",
        ),
        (
            project_path,
            [None, Some(&*project)],
            "SELECT id FROM projects.projects FOR UPDATE",
            "DELETE FROM projects.members WHERE member = $1",
        ),
    ];
    for (path, at, lock, leave) in pages {
        for detaches in [false, true] {
            let admin = setup.device().await;
            join(setup, owner, &admin, &path, "admin").await;
            let post = post_of(setup, &admin, &admin).await;
            let page = at[0].or(at[1]).unwrap();
            let request = if detaches {
                place(setup, &admin, &post, at, true).await;
                let detach = format!("/posts/{post}/pages/{page}");
                setup.signed(&admin, "DELETE", &detach, "")
            } else {
                let body = json!({"organisation": at[0], "project": at[1], "on_timeline": true});
                let attach = format!("/posts/{post}/pages");
                setup.signed(&admin, "PUT", &attach, &body.to_string())
            };
            let mut other = begin_write(&pool).await.unwrap();
            sqlx::query(lock).execute(&mut *other).await.unwrap();
            let (reply, ()) = tokio::join!(setup.send(request), async {
                lock_waiters(&pool, 1).await;
                let left = sqlx::query(leave).bind(&admin.account.as_bytes()[..]);
                left.execute(&mut *other).await.unwrap();
                other.commit().await.unwrap();
            });
            refused(&reply, 404, "page_not_found");
        }
    }
}

/// Whoever wrote for the members of a project publishes nothing for everybody,
/// also if the project goes public while the request waits for it.
#[sqlx::test(migrations = false)]
async fn what_was_meant_for_members_does_not_go_to_a_public_project(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let project = project(&site, "02").await;
    let old = post_of(setup, owner, owner).await;
    let story = story_by(setup, owner, owner, "Moss.");
    let (new, envelope) = post_by(setup, owner, owner, "Moss.");
    let mut new_body: Value = serde_json::from_str(&envelope).unwrap();
    let there = json!({"organisation": null, "project": project, "on_timeline": false});
    new_body["pages"] = there.clone();
    let mut asked = [
        (new, new_body),
        (format!("/posts/{old}/pages"), there),
        (
            format!("/stories/{}", stories::id(&story)),
            json!({"story": b64(&story), "project": project}),
        ),
    ];
    for (path, body) in &mut asked {
        run(&pool, PRIVATE).await;
        let before = body.clone();
        let is_new_post = body.get("post").is_some();
        let says = if is_new_post {
            &mut body["pages"]
        } else {
            &mut *body
        };
        says["members_only"] = json!(true);
        let request = setup.signed(owner, "PUT", path, &body.to_string());
        let mut other = begin_write(&pool).await.unwrap();
        let lock = "SELECT id FROM projects.projects FOR UPDATE";
        sqlx::query(lock).execute(&mut *other).await.unwrap();
        let (reply, ()) = tokio::join!(setup.send(request), async {
            lock_waiters(&pool, 1).await;
            let public = "UPDATE projects.projects SET public_at = clock_timestamp()";
            sqlx::query(public).execute(&mut *other).await.unwrap();
            other.commit().await.unwrap();
        });
        refused(&reply, 409, "project_public");
        // Once more, and now for everybody.
        let sent = tell(setup, owner, "PUT", path, &before).await;
        let done = [StatusCode::CREATED, StatusCode::NO_CONTENT];
        assert!(done.contains(&sent.status), "{path}: {:?}", sent.body);
    }
}

/// So a post that is in the project already shows nowhere new, neither where the
/// move adds it nor in the project that its author left before it went public.
#[sqlx::test(migrations = false)]
async fn a_move_meant_for_members_shows_nothing_more_once_the_project_is_public(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let project = project(&site, "02").await;
    let (org, _) = organisation(setup, owner).await;
    verify(setup, &org).await;
    let post = post_of(setup, owner, owner).await;
    place(setup, owner, &post, [None, Some(&project)], false).await;
    let path = format!("/posts/{post}/pages");
    let single = format!("/posts/{post}");
    let moves = async |organisation: Option<&str>, on_timeline: bool| {
        let body = json!({"organisation": organisation, "project": project,
                          "on_timeline": on_timeline, "members_only": true});
        tell(setup, owner, "PUT", &path, &body).await
    };
    let org = id(&org);
    run(&pool, PUBLIC).await;
    worked(&moves(None, false).await);
    refused(&moves(None, true).await, 409, "project_public");
    refused(&moves(Some(&org), false).await, 409, "project_public");
    run(&pool, LEFT_BEHIND).await;
    refused(&moves(None, false).await, 409, "project_public");
    let read = setup.send(get(&single)).await;
    assert_eq!(read.status, StatusCode::NOT_FOUND);
    // While only the members read it, it shows to nobody else wherever it is.
    run(&pool, PRIVATE).await;
    worked(&moves(Some(&org), true).await);
}

#[sqlx::test(migrations = false)]
async fn a_highlight_is_a_person_s_own_and_stands_on_no_page(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let org = with_account(&site).await;
    run(setup.state.pool(), PUBLIC).await;
    let timeline = json!({"organisation": null, "project": null, "on_timeline": true});
    let publish = async |author: &Device, pages: &Value| {
        let (path, body) = post_by(setup, author, author, "Moss at dawn.");
        let mut body: Value = serde_json::from_str(&body).unwrap();
        body["highlight"] = json!(true);
        body["pages"] = pages.clone();
        let reply = put(setup, owner, &(path.clone(), body.to_string())).await;
        (path, reply)
    };
    let (_, elsewhere) = publish(owner, &timeline).await;
    refused(&elsewhere, 400, "malformed");
    let (_, of_org) = publish(&org, &Value::Null).await;
    refused(&of_org, 400, "malformed");

    let (path, reply) = publish(owner, &Value::Null).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    // It is not among one's posts, and never becomes one of them.
    assert!(placed(&site, owner, "/posts/own?").await.is_empty());
    let places = setup.signed(
        owner,
        "PUT",
        &format!("{path}/pages"),
        &timeline.to_string(),
    );
    refused(&setup.send(places).await, 404, "post_not_found");
}

#[sqlx::test(migrations = false)]
async fn a_page_takes_a_post_off_and_only_its_author_makes_it_public(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let (author, editor, admin) = (
        setup.device().await,
        setup.device().await,
        setup.device().await,
    );
    let (org, project) = (with_account(&site).await, project(&site, "02").await);
    let (org_id, project_path) = (id(&org), format!("/projects/{project}"));
    for (who, role, in_project) in [
        (&author, "member", "contributor"),
        (&editor, "editor", "contributor"),
        (&admin, "admin", "admin"),
    ] {
        join(setup, owner, who, &path(&org), role).await;
        join(setup, owner, who, &project_path, in_project).await;
    }
    let post = post_of(setup, &author, &author).await;
    let both = [Some(&*org_id), Some(&*project)];
    let read = format!("/posts/{post}");
    let off = |page: &str| format!("{read}/pages/{page}");
    let shows = async || placed(&site, &author, "/posts/own?").await[0].1.clone();
    run(site.setup.state.pool(), PUBLIC).await;
    place(setup, &author, &post, both, true).await;
    for by in [&author, &editor, stranger] {
        for page in both.into_iter().flatten() {
            let reply = setup.call(by, "DELETE", &off(page)).await;
            refused(&reply, 404, "page_not_found");
        }
    }
    for by in [&admin, owner] {
        let taken = setup.call(by, "DELETE", &off(&org_id)).await;
        assert_eq!(taken.status, StatusCode::NO_CONTENT, "{:?}", taken.body);
        assert_eq!(shows().await, [Value::Null, json!(project), json!(true)]);
    }
    // Off a public project it stays on the timeline, off a private one it is
    // for its author alone.
    for (sql, status, on_timeline) in [
        (PUBLIC, StatusCode::OK, true),
        (PRIVATE, StatusCode::NOT_FOUND, false),
    ] {
        run(site.setup.state.pool(), sql).await;
        place(setup, &author, &post, both, true).await;
        let taken = setup.call(&admin, "DELETE", &off(&project)).await;
        assert_eq!(taken.status, StatusCode::NO_CONTENT, "{:?}", taken.body);
        let org = json!(on_timeline.then_some(&org_id));
        assert_eq!(shows().await, [org, Value::Null, json!(on_timeline)]);
        assert_eq!(setup.send(get(&read)).await.status, status);
    }
    place(setup, &author, &post, [None, None], true).await;
    assert_eq!(setup.send(get(&read)).await.status, StatusCode::OK);
}

/// The page, and not who did it. An organisation hears of its own in its list,
/// which shows an editor no project.
#[sqlx::test(migrations = false)]
async fn an_author_hears_that_somebody_else_took_what_they_published_off_a_page(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let (author, editor) = (setup.device().await, setup.device().await);
    let (org, project) = (with_account(&site).await, project(&site, "02").await);
    let (org_id, project_path) = (id(&org), format!("/projects/{project}"));
    for (who, role) in [(&author, "member"), (&editor, "editor")] {
        join(setup, owner, who, &path(&org), role).await;
        join(setup, owner, who, &project_path, "contributor").await;
    }
    let database = site.setup.state.pool();
    run(database, PUBLIC).await;
    // The newest first, without what else happened.
    let hear = async |by: &Device, list: &str| {
        site.run_outbox().await;
        let told = site.own(by, list).await["notifications"].clone();
        let told = told.as_array().cloned().unwrap_or_default().into_iter();
        let told = told.map(|entry| entry["about"].clone());
        let off = told.filter(|about| about["kind"].to_string().contains("_off_"));
        off.collect::<Vec<_>>()
    };
    let take_off = async |by: &Device, content: &str, page: &str| {
        let off = format!("{content}/pages/{page}");
        worked(&setup.call(by, "DELETE", &off).await);
    };
    let post = post_of(setup, &author, &author).await;
    let at_post = format!("/posts/{post}");
    let both = [Some(&*org_id), Some(&*project)];
    place(setup, &author, &post, both, true).await;
    take_off(owner, &at_post, &org_id).await;
    let off_org = json!({"kind": "post_off_organisation", "post_id": post,
                         "organisation": org_id});
    let off_project = json!({"kind": "post_off_project", "post_id": post, "project": project});
    let one = std::slice::from_ref(&off_org);
    assert_eq!(hear(&author, NOTIFICATIONS).await, one);
    take_off(owner, &at_post, &project).await;
    let two = [off_project.clone(), off_org.clone()];
    assert_eq!(hear(&author, NOTIFICATIONS).await, two);

    // Once more moves it up, and one that is not there says nothing.
    run(
        database,
        "UPDATE notifications.notifications SET made_at = 0",
    )
    .await;
    take_off(owner, &at_post, &project).await;
    assert_eq!(hear(&author, NOTIFICATIONS).await, two);
    place(setup, &author, &post, both, true).await;
    take_off(owner, &at_post, &org_id).await;
    let told = [off_org, off_project];
    assert_eq!(hear(&author, NOTIFICATIONS).await, told);

    // So does one that a decision withholds, of which they may not know, but not
    // one they deleted, which a case keeps.
    for (kept, heard) in [
        ("UPDATE posts.posts SET withheld_by = account", 1),
        (
            "UPDATE posts.posts SET delete_on_lift = true,
             project = (SELECT id FROM projects.projects)",
            0,
        ),
    ] {
        run(database, "DELETE FROM notifications.notifications").await;
        run(database, kept).await;
        take_off(owner, &at_post, &project).await;
        assert_eq!(hear(&author, NOTIFICATIONS).await, told[1..][..heard]);
    }
    // Nor does anybody hear of what they did themselves.
    let own = post_of(setup, owner, owner).await;
    place(setup, owner, &own, both, true).await;
    take_off(owner, &format!("/posts/{own}"), &org_id).await;
    let (sent, story) = story_in(setup, (owner, owner), &project, "Moss.").await;
    worked(&sent);
    take_off(owner, &format!("/stories/{story}"), &project).await;
    assert_eq!(hear(&author, NOTIFICATIONS).await, [""; 0]);
    assert_eq!(hear(owner, NOTIFICATIONS).await, [""; 0]);

    let (sent, story) = story_in(setup, (&author, &author), &project, "Fern.").await;
    worked(&sent);
    take_off(owner, &format!("/stories/{story}"), &project).await;
    let off = json!({"kind": "story_off_project", "story_id": story, "project": project});
    assert_eq!(hear(&author, NOTIFICATIONS).await, [off]);
    run(database, "DELETE FROM notifications.notifications").await;
    take_off(owner, &format!("/stories/{story}"), &project).await;
    assert_eq!(hear(&author, NOTIFICATIONS).await, [""; 0]);

    let to_org = invited(setup, owner, &org, &project_path, "contributor").await;
    let accept = as_org(&format!("{to_org}/accept"), &org);
    worked(&setup.call(owner, "POST", &accept).await);
    let voiced = post_by(setup, &org, &org, "Moss of ours.");
    worked(&put(setup, owner, &at(&voiced, [None, Some(&project)])).await);
    take_off(owner, &voiced.0, &project).await;
    let list = as_org(NOTIFICATIONS, &org);
    let post_id = voiced.0.replace("/posts/", "");
    let off = json!({"kind": "post_off_project", "post_id": post_id, "project": project});
    assert_eq!(hear(owner, &list).await, [off]);
    assert_eq!(hear(&editor, &list).await, [""; 0]);
}

/// Who reads each post of the list at `path`, as it tells `by`.
async fn readers(site: &Site, by: &Device, path: &str) -> Vec<Value> {
    let list = site.own(by, path).await;
    let posts = list["posts"].as_array().unwrap().iter();
    posts.map(|post| post["readers"].clone()).collect()
}

#[sqlx::test(migrations = false)]
async fn an_author_finds_their_posts_wherever_they_show(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let (org, project) = (with_account(&site).await, project(&site, "02").await);
    let org_id = id(&org);
    let member = setup.device().await;
    join(setup, owner, &member, &path(&org), "member").await;
    let mut posts = Vec::new();
    for _ in 0..3 {
        posts.push(post_of(setup, owner, owner).await);
    }
    let voice = post_of(setup, owner, &org).await;
    place(setup, owner, &posts[1], [None, None], false).await;
    let both = [Some(&*org_id), Some(&*project)];
    place(setup, owner, &posts[0], both, false).await;
    run(
        site.setup.state.pool(),
        "DELETE FROM organisations.verified_websites",
    )
    .await;
    let own = [
        (posts[2].clone(), [Value::Null, Value::Null, json!(true)]),
        (posts[1].clone(), [Value::Null, Value::Null, json!(false)]),
        (
            posts[0].clone(),
            [json!(org_id), json!(project), json!(false)],
        ),
    ];
    assert_eq!(placed(&site, owner, "/posts/own?").await, own);
    let of_org = format!("/posts/own?organisation={org_id}&");
    let in_voice = [(voice, [Value::Null, Value::Null, json!(true)])];
    assert_eq!(placed(&site, &member, &of_org).await, in_voice);
    let of_org = of_org.trim_end_matches('&');
    not_acting(&setup.call(stranger, "GET", of_org).await);
    let own = readers(&site, owner, "/posts/own").await;
    assert_eq!(own, ["everyone", "author", "project"]);
    assert_eq!(readers(&site, &member, of_org).await, ["author"]);
    verify(setup, &org).await;
    assert_eq!(readers(&site, &member, of_org).await, ["everyone"]);
    // Nobody else learns it.
    let public = format!("/posts/by-account/{org_id}");
    assert_eq!(readers(&site, owner, &public).await, [Value::Null]);

    let bundle = site.export(owner).await;
    let mut lines = bundle.lines().filter(|line| line.contains(&posts[0]));
    let entry: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let places = &entry["data"]["places"];
    assert_eq!(places["organisation"], json!(org_id));
    assert_eq!(places["project"], json!(project));
    assert_eq!(places["on_timeline"], json!(false));
    let asked = format!("/posts/{}/pages", posts[0]);
    assert_eq!(places["request"]["path"], json!(asked));
}

#[sqlx::test(migrations = false)]
async fn the_feed_brings_each_post_of_a_followed_page_once(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, reader) = (&site.setup, &site.owner, &site.reporter);
    let author = setup.device().await;
    let (org, project) = (with_account(&site).await, project(&site, "02").await);
    let (org_id, project_path) = (id(&org), format!("/projects/{project}"));
    run(site.setup.state.pool(), PUBLIC).await;
    for who in [&author, reader] {
        join(setup, owner, who, &path(&org), "member").await;
        join(setup, owner, who, &project_path, "contributor").await;
    }
    let (at_org, at_project) = (Some(&*org_id), Some(&*project));
    let mut posts = Vec::new();
    for (by, account, pages, on_timeline) in [
        (&author, &author, Some([None, None]), true),
        (&author, &author, Some([at_org, None]), false),
        (&author, &author, Some([None, at_project]), false),
        (owner, &org, None, true),
        (&author, &author, Some([at_org, at_project]), true),
        // The reader's own, on the pages they follow.
        (reader, reader, Some([at_org, at_project]), true),
    ] {
        let post = post_of(setup, by, account).await;
        if let Some(pages) = pages {
            place(setup, by, &post, pages, on_timeline).await;
        }
        posts.push(post);
    }
    // The posts of the feed by their place above, one on each page of it.
    let feed = async || -> Vec<usize> {
        let feed = placed(&site, reader, "/posts/feed?").await;
        let place = |post: &String| posts.iter().position(|id| id == post).unwrap();
        feed.iter().map(|(post, _)| place(post)).collect()
    };
    assert_eq!(feed().await, [0; 0]);
    let follows = async |page: &str| {
        let followed = follow_page(setup, reader, page).await.0;
        assert_eq!(followed, StatusCode::CREATED);
        feed().await
    };
    // Without what the author keeps off their timeline.
    assert_eq!(follows(&id(&author)).await, [4, 0]);
    assert_eq!(follows(&org_id).await, [4, 3, 1, 0]);
    assert_eq!(follows(&project).await, [4, 3, 2, 1, 0]);
    // The same in one page. The pages it stands on come with a post.
    let whole = site.own(reader, "/posts/feed").await["posts"].clone();
    assert_eq!(whole.as_array().unwrap().len(), 5);
    assert_eq!(whole[0]["organisation"], json!(org_id));
    assert_eq!(whole[0]["project"], json!(project));

    // A block ends the follow of the author, and hides them on the pages.
    for (by, other) in [(reader, &author), (&author, reader)] {
        let block = format!("/social/blocks/{}", id(other));
        let blocked = setup.call(by, "PUT", &block).await.status;
        assert!(blocked.is_success(), "{blocked}");
        assert_eq!(feed().await, [3]);
        let lifted = setup.call(by, "DELETE", &block).await.status;
        assert!(lifted.is_success(), "{lifted}");
        assert_eq!(feed().await, [4, 3, 2, 1]);
    }

    // A page that is down brings nothing, also what stands elsewhere.
    run(
        site.setup.state.pool(),
        "DELETE FROM organisations.verified_websites",
    )
    .await;
    assert_eq!(feed().await, [4, 2]);
    run(
        site.setup.state.pool(),
        "UPDATE projects.projects SET removed_by = ARRAY[id]",
    )
    .await;
    assert_eq!(feed().await, [0; 0]);
}

/// `path` with the parameter that lets a request act for `org`.
pub(crate) fn as_org(path: &str, org: &Device) -> String {
    format!("{path}?organisation={}", id(org))
}

#[track_caller]
fn worked(reply: &Reply) {
    assert!(reply.status.is_success(), "{:?}", reply.body);
}

/// `by` invites `who` for `org` to the project at `path`. Returns the path of
/// the invitation.
async fn invited(setup: &Setup, by: &Device, who: &Device, path: &str, role: &str) -> String {
    let body = json!({"account": id(who), "role": role});
    let reply = tell(setup, by, "POST", &format!("{path}/invitations"), &body).await;
    worked(&reply);
    reply.header("location").to_owned()
}

/// Whether the list of `org` tells `by` of `about`.
async fn hears(site: &Site, by: &Device, org: &Device, about: &Value) -> bool {
    let told = told(site, by, &as_org(NOTIFICATIONS, org)).await;
    told.contains(&about.to_string())
}

/// Asserts that no operation below `module` acts for `org` when one of `others`
/// asks with the body `words`. Returns how many there are. `filled` holds what
/// stands in a path, and what to write there.
async fn refused_to(
    site: &Site,
    org: &Device,
    others: [&Device; 2],
    (module, filled): (&str, &[(&str, &str)]),
    words: &Value,
) -> usize {
    let doc = site.own(others[0], "/openapi.json").await;
    let mut asked = 0;
    for (route, operations) in doc["paths"].as_object().unwrap() {
        // A signature is in the body, so the test of the terms asks that one. A
        // thread is read by each of its people for themselves, and staff act for
        // nobody.
        let own = route.ends_with("/signatures")
            || route.ends_with("/thread")
            || route.starts_with("/collaborations/objections");
        if !route.starts_with(module) || own || route == "/projects/named" {
            continue;
        }
        let fill = |at: String, (name, value): &(&str, &str)| at.replace(name, value);
        let at = as_org(&filled.iter().fold(route.clone(), fill), org);
        for (method, operation) in operations.as_object().unwrap() {
            // An unsigned read acts for nobody.
            if operation["security"] != json!([{ws_core::SIGNATURE_SECURITY_SCHEME: []}]) {
                continue;
            }
            let mut words = words.clone();
            // The other routes name a part by its place.
            if route.contains("/objections") {
                words["part"] = json!("07".repeat(32));
                words["text"] = json!("Later.");
            }
            if route.ends_with("/fund") {
                words["replaces"] = json!("");
            }
            let body = operation.get("requestBody").map(|_| words.to_string());
            let body = body.as_deref().unwrap_or_default();
            for by in others {
                let request = site.setup.signed(by, &method.to_uppercase(), &at, body);
                let reply = site.setup.send(request).await;
                // The directory lists people, so nothing in it takes an
                // organisation.
                if route.starts_with("/collaborations/directory") {
                    refused(&reply, 400, "malformed");
                } else {
                    not_acting(&reply);
                }
            }
            asked += 1;
        }
    }
    asked
}

/// Fails also for a new operation on a project that takes no organisation.
#[sqlx::test(migrations = false)]
async fn only_owners_and_admins_act_for_an_organisation_in_a_project(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let (admin, editor) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    join(setup, owner, &admin, &path(&org), "admin").await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    let new = json!({"name": "Moss Film", "creation_key": "02".repeat(16)});
    let created = tell(setup, &admin, "POST", &as_org("/projects", &org), &new).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let project = created.json();
    assert_eq!(project["role"], "owner");
    let project = format!("/projects/{}", project["id"].as_str().unwrap());

    // The project is the organisation's, and not the admin's.
    let list = async |by: &Device, path: &str| site.own(by, path).await["projects"].clone();
    assert_eq!(list(&admin, "/projects").await, json!([]));
    let own = list(owner, &as_org("/projects", &org)).await;
    assert_eq!(own[0]["role"], "owner");
    for by in [&admin, owner] {
        refused(&setup.call(by, "GET", &project).await, 404, "not_found");
    }
    let members = as_org(&format!("{project}/members"), &org);
    let members = site.own(owner, &members).await["members"].clone();
    let member = [&members[0]["account"], &members[0]["kind"]];
    assert_eq!(member, [&json!(id(&org)), &json!("organisation")]);

    let words = json!({"name": "Moss", "description": "", "creation_key": "03".repeat(16),
                       "account": id(stranger), "role": "admin",
                       "replaces": {"name": "Moss Film", "description": ""},
                       "purpose": "Moss", "spent_on": "2026-05-31", "amount": 1, "words": "Moss"});
    let (theirs, unknown) = (id(stranger), "0e".repeat(16));
    let filled = [
        ("/projects/{id}", project.as_str()),
        ("{account}", &theirs),
        ("{invitation_id}", &unknown),
        ("{entry}", &unknown),
    ];
    let below = ("/projects", &filled[..]);
    let asked = refused_to(&site, &org, [&editor, stranger], below, &words).await;
    // Which projects named the caller is asked for nobody else.
    assert_eq!(asked, 22);
    assert_eq!(
        site.own(owner, &as_org(&project, &org)).await["name"],
        "Moss Film"
    );
}

/// Asserts that the project at `path`, in which something was posted, is no
/// project of `org` to `by`, who also gets no post of it.
async fn no_place_in(site: &Site, by: &Device, org: &Device, path: &str) {
    not_acting(&site.setup.call(by, "GET", &as_org(path, org)).await);
    let posts = path.replace("/projects/", "/posts/by-project/");
    assert_eq!(site.own(by, &posts).await["posts"], json!([]));
}

/// The new name of a project without a description, in place of the `old` one.
fn words_of(new: &str, old: &str) -> Value {
    json!({"name": new, "description": "", "replaces": {"name": old, "description": ""}})
}

/// Two projects that `org` is a member of with `role`, invited by its creator,
/// who owns both and posted in each. Returns their ids.
async fn projects_of(site: &Site, org: &Device, role: &str) -> [String; 2] {
    let (setup, creator) = (&site.setup, &site.reporter);
    let mut projects = Vec::new();
    for key in ["02", "03"] {
        let new = json!({"name": "Moss Film", "creation_key": key.repeat(16)});
        let made = tell(setup, creator, "POST", "/projects", &new).await.json();
        let project = made["id"].as_str().unwrap().to_owned();
        come_in(site, org, &project, role).await;
        let post = post_by(setup, creator, creator, "Moss.");
        worked(&put(setup, creator, &at(&post, [None, Some(&*project)])).await);
        projects.push(project);
    }
    projects.try_into().unwrap()
}

/// The organisation `org` of the site's owner joins `project` with `role`.
async fn come_in(site: &Site, org: &Device, project: &str, role: &str) {
    let path = format!("/projects/{project}");
    let place = invited(&site.setup, &site.reporter, org, &path, role).await;
    let accept = as_org(&format!("{place}/accept"), org);
    worked(&site.setup.call(&site.owner, "POST", &accept).await);
}

/// The path at which `org` names `who` for `project`.
fn name_in(project: &str, who: &Device, org: &Device) -> String {
    as_org(&format!("/projects/{project}/named/{}", id(who)), org)
}

#[sqlx::test(migrations = false)]
async fn whom_an_organisation_names_acts_for_it_in_that_project_alone(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let (setup, owner, creator) = (&site.setup, &site.owner, &site.reporter);
    let [admin, editor, member, author] = [
        setup.device().await,
        setup.device().await,
        setup.device().await,
        setup.device().await,
    ];
    let org = with_account(&site).await;
    for (who, role) in [(&admin, "admin"), (&editor, "editor"), (&member, "member")] {
        join(setup, owner, who, &path(&org), role).await;
    }
    let [project, other] = projects_of(&site, &org, "admin").await;
    let (page, elsewhere) = (format!("/projects/{project}"), format!("/projects/{other}"));
    join(setup, creator, &author, &page, "contributor").await;
    let there = [None, Some(&*project)];

    // Its owners and admins name members of it, and nobody else does.
    for (by, who) in [(&editor, &member), (creator, &member), (&member, &member)] {
        not_acting(&setup.call(by, "PUT", &name_in(&project, who, &org)).await);
    }
    let stranger = setup
        .call(&admin, "PUT", &name_in(&project, &author, &org))
        .await;
    refused(&stranger, 422, "not_a_member");
    let unknown = setup
        .call(&admin, "PUT", &name_in(&"0e".repeat(16), &member, &org))
        .await;
    refused(&unknown, 404, "not_found");
    let own = format!("{page}/named/{}", id(&member));
    refused(&setup.call(&admin, "PUT", &own).await, 400, "malformed");
    no_place_in(&site, &editor, &org, &page).await;
    for who in [&editor, &member, &member] {
        worked(
            &setup
                .call(&admin, "PUT", &name_in(&project, who, &org))
                .await,
        );
    }
    let list = as_org(&format!("{page}/named"), &org);
    let mut both = [id(&editor), id(&member)];
    both.sort();
    assert_eq!(site.own(owner, &list).await, json!({"people": both}));
    not_acting(&setup.call(&editor, "GET", &list).await);
    let mine = site.own(&member, "/projects/named").await;
    let entry = json!({"id": project, "name": "Moss Film", "organisation": id(&org),
                       "role": "admin", "archived_at": null});
    assert_eq!(mine, json!({"projects": [entry], "next_cursor": null}));

    // They read it as its members do, and the other project not at all.
    let post = post_by(setup, &author, &author, "Moss.");
    worked(&put(setup, &author, &at(&post, there)).await);
    let posts = format!("/posts/by-project/{project}");
    for by in [&editor, &member] {
        assert_eq!(site.own(by, &as_org(&page, &org)).await["role"], "admin");
        let members = as_org(&format!("{page}/members"), &org);
        assert_eq!(
            site.own(by, &members).await["members"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert_eq!(
            site.own(by, &posts).await["posts"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        no_place_in(&site, by, &org, &elsewhere).await;
    }

    // They do what an admin of the project does.
    let words = words_of("Fern Film", "Moss Film");
    worked(&tell(setup, &member, "PUT", &as_org(&page, &org), &words).await);
    let guest = setup.device().await;
    join_project(setup, &member, &org, &guest, &page).await;
    let guest = as_org(&format!("{page}/members/{}", id(&guest)), &org);
    worked(&tell(setup, &member, "PUT", &guest, &json!({"role": "admin"})).await);
    worked(&setup.call(&member, "DELETE", &guest).await);
    let picture = format!("/media/pictures/{project}");
    worked(&setup.call(&member, "DELETE", &picture).await);
    let picture = format!("/media/pictures/{other}");
    refused(
        &setup.call(&member, "DELETE", &picture).await,
        404,
        "not_found",
    );
    let off = as_org(&format!("{}/pages/{project}", post.0), &org);
    worked(&setup.call(&member, "DELETE", &off).await);
    let (story, told) = story_in(setup, (&author, &author), &project, "Moss.").await;
    worked(&story);
    let off = as_org(&format!("/stories/{told}/pages/{project}"), &org);
    worked(&setup.call(&member, "DELETE", &off).await);

    // What ends or binds the organisation there its owners and admins decide.
    let own = as_org(&format!("{page}/members/{}", id(&org)), &org);
    let lower = tell(setup, &member, "PUT", &own, &json!({"role": "contributor"})).await;
    refused(&lower, 403, "forbidden");
    refused(&setup.call(&member, "DELETE", &own).await, 403, "forbidden");
    for (method, rest) in [
        ("POST", "leave"),
        ("POST", "archive"),
        ("PUT", "publication"),
    ] {
        let at = as_org(&format!("{page}/{rest}"), &org);
        not_acting(&setup.call(&member, method, &at).await);
    }

    // To publish in its name they need the role for that too.
    let moss = post_by(setup, &org, &org, "Moss of ours.");
    refused(
        &put(setup, &member, &at(&moss, there)).await,
        403,
        "wrong_account",
    );
    let not_there = put(setup, &editor, &at(&moss, [None, Some(&*other)])).await;
    refused(&not_there, 404, "page_not_found");
    worked(&put(setup, &editor, &at(&moss, there)).await);
    let (story, _) = story_in(setup, (&editor, &org), &project, "Ours.").await;
    worked(&story);
    let (story, _) = story_in(setup, (&editor, &org), &other, "Ours.").await;
    refused(&story, 404, "page_not_found");
    // An editor moves its posts into and out of the project, and nowhere else.
    let later = post_of(setup, &editor, &org).await;
    let moves = as_org(&format!("/posts/{later}/pages"), &org);
    let to = |project: Option<&str>, on_timeline: bool| json!({"organisation": null, "project": project, "on_timeline": on_timeline});
    for (wanted, may) in [
        (to(None, false), false),
        (to(Some(&other), true), false),
        (to(Some(&project), false), false),
        (to(Some(&project), true), true),
        (to(Some(&other), true), false),
        (to(None, false), false),
        (to(None, true), true),
    ] {
        let moved = tell(setup, &editor, "PUT", &moves, &wanted).await;
        if may {
            worked(&moved)
        } else {
            not_acting(&moved)
        }
        not_acting(&tell(setup, &member, "PUT", &moves, &wanted).await);
    }

    // In a project that the organisation owns they are no more than an admin.
    let new = json!({"name": "Moss Film", "creation_key": "04".repeat(16)});
    let made = tell(setup, owner, "POST", &as_org("/projects", &org), &new).await;
    let owned = made.json()["id"].as_str().unwrap().to_owned();
    let page = format!("/projects/{owned}");
    join_project(setup, owner, &org, &author, &page).await;
    worked(
        &setup
            .call(owner, "PUT", &name_in(&owned, &member, &org))
            .await,
    );
    let there = as_org(&page, &org);
    let mine = site.own(&member, "/projects/named").await;
    assert_eq!(mine["projects"][0]["role"], "admin");
    assert_eq!(site.own(&member, &there).await["role"], "admin");
    assert_eq!(site.own(owner, &there).await["role"], "owner");
    let saved = tell(
        setup,
        &member,
        "PUT",
        &there,
        &words_of("Fern Film", "Moss Film"),
    )
    .await;
    assert_eq!(saved.json()["role"], "admin");
    let heir = as_org(&format!("{page}/members/{}", id(&author)), &org);
    let heir = tell(setup, &member, "PUT", &heir, &json!({"role": "owner"})).await;
    refused(&heir, 422, "invalid_role");
    worked(
        &setup
            .call(owner, "DELETE", &name_in(&owned, &member, &org))
            .await,
    );

    // The bundle of each says so, and nobody else reads of it.
    let bundle = site.export(&member).await;
    let named = bundle
        .lines()
        .find(|line| line.contains("named_at"))
        .unwrap();
    let named: Value = serde_json::from_str(named).unwrap();
    let parts = ["project", "organisation", "person"].map(|part| named["data"][part].clone());
    assert_eq!(parts, [json!(project), json!(id(&org)), json!(id(&member))]);
}

#[sqlx::test(migrations = false)]
async fn a_name_ends_with_what_it_rests_on(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let (setup, owner, creator) = (&site.setup, &site.owner, &site.reporter);
    let org = with_account(&site).await;
    let [project, other] = projects_of(&site, &org, "contributor").await;
    let page = format!("/projects/{project}");
    let name = async |who: &Device| {
        worked(
            &setup
                .call(owner, "PUT", &name_in(&project, who, &org))
                .await,
        );
        worked(&setup.call(who, "GET", &as_org(&page, &org)).await);
    };
    let member = setup.device().await;
    let place = join(setup, owner, &member, &path(&org), "member").await;

    // The hub tells the person, and nobody else of it.
    name(&member).await;
    site.run_outbox().await;
    let about = json!({"kind": "project_named", "project": project});
    let heard = told(&site, &member, NOTIFICATIONS).await;
    assert_eq!(heard, [about.to_string()]);
    assert!(!hears(&site, owner, &org, &about).await);

    // Taken back by an owner, and by the person, also while suspended.
    let own = name_in(&project, &member, &org);
    for _ in 0..2 {
        worked(&setup.call(owner, "DELETE", &own).await);
        no_place_in(&site, &member, &org, &page).await;
    }
    let heard = told(&site, &member, NOTIFICATIONS).await;
    assert_eq!(heard, Vec::<String>::new());
    name(&member).await;
    suspend(setup, &member).await;
    worked(&setup.call(&member, "DELETE", &own).await);
    no_place_in(&site, &member, &org, &page).await;
    run(&pool, "DELETE FROM identity.suspensions").await;

    // Whoever leaves the organisation is out at once, and comes back without it.
    name(&member).await;
    site.run_outbox().await;
    let leave = format!("{}/leave", path(&org));
    worked(&setup.call(&member, "POST", &leave).await);
    no_place_in(&site, &member, &org, &page).await;
    let mine = site.own(&member, "/projects/named").await;
    assert_eq!(mine["projects"], json!([]));
    let heard = told(&site, &member, NOTIFICATIONS).await;
    assert_eq!(heard, Vec::<String>::new());
    join(setup, owner, &member, &path(&org), "member").await;
    site.run_outbox().await;
    no_place_in(&site, &member, &org, &page).await;
    // A name from since then stays when the worker takes the old one.
    name(&member).await;
    worked(&setup.call(&member, "POST", &leave).await);
    join(setup, owner, &member, &path(&org), "member").await;
    name(&member).await;
    site.run_outbox().await;
    worked(&setup.call(&member, "GET", &as_org(&page, &org)).await);
    // A role that is lowered takes nothing that was said for the project.
    name(&member).await;
    let role = async |role: &str| {
        worked(&tell(setup, owner, "PUT", &place, &json!({"role": role})).await);
        site.run_outbox().await;
    };
    role("editor").await;
    role("member").await;
    worked(&setup.call(&member, "GET", &as_org(&page, &org)).await);

    // With the organisation's own membership, also if it comes back.
    let leave = as_org(&format!("{page}/leave"), &org);
    worked(&setup.call(owner, "POST", &leave).await);
    come_in(&site, &org, &project, "contributor").await;
    no_place_in(&site, &member, &org, &page).await;

    // 20 at most. An archived project takes no name, and gives one back.
    for _ in 0..20 {
        let next = setup.device().await;
        join(setup, owner, &next, &path(&org), "member").await;
        name(&next).await;
    }
    let more = setup.call(owner, "PUT", &own).await;
    refused(&more, 409, "named_limit_reached");
    let last = name_in(&other, &member, &org);
    worked(&setup.call(owner, "PUT", &last).await);
    let archive = format!("/projects/{other}/archive");
    worked(&setup.call(creator, "POST", &archive).await);
    refused(
        &setup.call(owner, "PUT", &last).await,
        409,
        "project_archived",
    );
    let there = as_org(&format!("/projects/{other}"), &org);
    worked(&setup.call(&member, "GET", &there).await);
    worked(&setup.call(owner, "DELETE", &last).await);

    // The hub keeps none of an account that is deleted.
    run(
        &pool,
        "DELETE FROM projects.named WHERE person <> (SELECT min(person) FROM projects.named)",
    )
    .await;
    name(&member).await;
    site.delete_account(&member).await;
    // Nor takes one before the organisation's list is done with it.
    refused(&setup.call(owner, "PUT", &own).await, 422, "not_a_member");
    site.run_outbox().await;
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM projects.named")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 1);
}

/// An act that waits for the project while the name is taken back does nothing.
#[sqlx::test(migrations = false)]
async fn a_name_taken_back_while_a_request_waits_acts_no_more(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let (org, editor) = (with_account(&site).await, setup.device().await);
    join(setup, owner, &editor, &path(&org), "editor").await;
    let [project, _] = projects_of(&site, &org, "admin").await;
    let name = name_in(&project, &editor, &org);
    let there = [None, Some(&*project)];
    let page = as_org(&format!("/projects/{project}"), &org);
    let words = words_of("Fern Film", "Moss Film");
    let post = post_of(setup, &editor, &org).await;
    let moves = as_org(&format!("/posts/{post}/pages"), &org);
    let to = json!({"organisation": null, "project": project, "on_timeline": true});
    worked(&setup.call(owner, "PUT", &name).await);
    let inside = post_of(setup, &editor, &org).await;
    let leaves = as_org(&format!("/posts/{inside}/pages"), &org);
    worked(&tell(setup, &editor, "PUT", &leaves, &to).await);
    let out = json!({"organisation": null, "project": null, "on_timeline": true});
    let off = as_org(&format!("/posts/{post}/pages/{project}"), &org);
    let new = at(&post_by(setup, &org, &org, "Moss."), there);
    let story = story_by(setup, &org, &org, "Moss.");
    let told = format!("/stories/{}", stories::id(&story));
    let story = json!({"story": b64(&story), "project": project}).to_string();
    let story_off = as_org(&format!("{told}/pages/{project}"), &org);
    let picture = format!("/media/pictures/{project}");
    for (method, at, body, code) in [
        ("PUT", &page, words.to_string(), "not_found"),
        ("PUT", &new.0, new.1.clone(), "page_not_found"),
        ("PUT", &moves, to.to_string(), "organisation_not_found"),
        ("PUT", &leaves, out.to_string(), "organisation_not_found"),
        ("DELETE", &off, String::new(), "page_not_found"),
        ("PUT", &told, story, "page_not_found"),
        ("DELETE", &story_off, String::new(), "page_not_found"),
        ("DELETE", &picture, String::new(), "not_found"),
    ] {
        worked(&setup.call(owner, "PUT", &name).await);
        let request = setup.signed(&editor, method, at, &body);
        let mut other = begin_write(&pool).await.unwrap();
        let lock = "SELECT id FROM projects.projects FOR UPDATE";
        sqlx::query(lock).execute(&mut *other).await.unwrap();
        let (reply, ()) = tokio::join!(setup.send(request), async {
            lock_waiters(&pool, 1).await;
            let taken = sqlx::query("DELETE FROM projects.named");
            taken.execute(&mut *other).await.unwrap();
            other.commit().await.unwrap();
        });
        refused(&reply, 404, code);
    }
}

/// Take the pages of every organisation down, and bring them back.
const PAGES_DOWN: &str = "UPDATE organisations.organisations SET removed_by = ARRAY[id]";
const PAGES_UP: &str = "UPDATE organisations.organisations SET removed_by = '{}'";

#[sqlx::test(migrations = false)]
async fn an_organisation_joins_a_project_through_its_admins(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, creator) = (&site.setup, &site.owner, &site.reporter);
    let (admin, editor) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    join(setup, owner, &admin, &path(&org), "admin").await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    let new = json!({"name": "Moss Film", "creation_key": "02".repeat(16)});
    let project = tell(setup, creator, "POST", "/projects", &new).await.json();
    let project = format!("/projects/{}", project["id"].as_str().unwrap());
    let invitation = json!({"account": id(&org), "role": "contributor"});
    let invitations = format!("{project}/invitations");
    let invite = async || tell(setup, creator, "POST", &invitations, &invitation).await;

    // Not while the organisation blocks who invites, nor without a public page.
    let block = as_org(&format!("/social/blocks/{}", id(creator)), &org);
    worked(&setup.call(&admin, "PUT", &block).await);
    refused(&invite().await, 422, "cannot_invite_account");
    worked(&setup.call(&admin, "DELETE", &block).await);
    run(site.setup.state.pool(), PAGES_DOWN).await;
    refused(&invite().await, 422, "cannot_invite_account");
    let own = tell(setup, &admin, "POST", &as_org("/projects", &org), &new).await;
    refused(&own, 409, "page_not_public");
    run(site.setup.state.pool(), PAGES_UP).await;
    let reply = invite().await;
    worked(&reply);
    assert_eq!(reply.json()["kind"], "organisation");

    // Those who act for it there are told, and see the invitation.
    site.run_outbox().await;
    let invitation = json!({"kind": "project_invited", "project": reply.json()["project"]});
    assert!(hears(&site, &admin, &org, &invitation).await);
    assert!(!hears(&site, &editor, &org, &invitation).await);
    let list = as_org("/projects/invitations", &org);
    let list = site.own(&admin, &list).await["invitations"].clone();
    assert_eq!(list[0]["id"], reply.json()["id"]);

    let accept = format!("{}/accept", reply.header("location"));
    let own = setup.call(&admin, "POST", &accept).await;
    refused(&own, 404, "invitation_not_found");
    run(site.setup.state.pool(), PAGES_DOWN).await;
    let down = setup.call(&admin, "POST", &as_org(&accept, &org)).await;
    refused(&down, 409, "page_not_public");
    // A block hides the invitation, whatever the page says.
    worked(&setup.call(&admin, "PUT", &block).await);
    let hidden = setup.call(&admin, "POST", &as_org(&accept, &org)).await;
    refused(&hidden, 404, "invitation_not_found");
    worked(&setup.call(&admin, "DELETE", &block).await);
    run(site.setup.state.pool(), PAGES_UP).await;
    for _ in 0..2 {
        let joined = setup.call(&admin, "POST", &as_org(&accept, &org)).await;
        assert_eq!(joined.json()["role"], "contributor");
    }
    let page = as_org(&project, &org);
    assert_eq!(site.own(owner, &page).await["role"], "contributor");
    worked(
        &setup
            .call(&admin, "POST", &as_org(&format!("{project}/leave"), &org))
            .await,
    );
    refused(&setup.call(owner, "GET", &page).await, 404, "not_found");
}

/// The limits, the states and the terms are those of two people, so this asks
/// what an organisation adds.
#[sqlx::test(migrations = false)]
async fn an_organisation_and_a_person_ask_each_other_to_work_together(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, person) = (&site.setup, &site.owner, &site.reporter);
    let (admin, editor) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    join(setup, owner, &admin, &path(&org), "admin").await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    let requests = "/collaborations/requests";
    let (unread, draft) = post_by(setup, &org, person, "The door.");
    let draft: Value = serde_json::from_str(&draft).unwrap();
    let words = |to: &Device| {
        json!({
            "part": 0, "post": draft["post"],
            "account": id(to), "title": "A walk", "brief": "Come alone.",
            "creation_key": "0a".repeat(16), "requests_from": "everyone",
            "number": 1, "owner": "first", "answer_days": 7, "change_rounds": 2,
            "public_days": 90, "shares_figures": false, "agreed": "", "note": "Later.",
            "month": "07".repeat(32), "shown": true,
            "parts": [{"kind": "post", "by": "first", "shows": "The door.", "last_day": 20_833}],
        })
    };
    let (theirs, unknown) = (id(person), "0e".repeat(16));
    let filled = [
        ("{account}", theirs.as_str()),
        ("{id}", &unknown),
        ("{draft}", unread.trim_start_matches("/posts/")),
    ];
    let below = ("/collaborations", &filled[..]);
    let asked = refused_to(&site, &org, [&editor, person], below, &words(person)).await;
    assert_eq!(asked, 32);

    // Whoever chose nothing takes requests from an organisation while its page
    // is public, and none from its admin.
    let send = async |by: &Device, path: &str, to: &Device| {
        tell(setup, by, "POST", path, &words(to)).await
    };
    let for_org = as_org(requests, &org);
    let own = send(&admin, requests, person).await;
    refused(&own, 422, "not_reachable");
    run(setup.state.pool(), PAGES_DOWN).await;
    let down = send(&admin, &for_org, person).await;
    refused(&down, 409, "page_not_public");
    run(setup.state.pool(), PAGES_UP).await;
    let sent = send(&admin, &for_org, person).await;
    worked(&sent);
    let sent = sent.json()["id"].clone();
    let listed = async |by: &Device, path: &str| site.own(by, path).await["requests"].clone();
    let received = listed(person, "/collaborations/requests/received").await;
    let from = (&received[0]["account"], &received[0]["is_organisation"]);
    assert_eq!(from, (&json!(id(&org)), &json!(true)));
    let list = "/collaborations/requests/sent";
    assert_eq!(listed(owner, &as_org(list, &org)).await[0]["id"], sent);
    assert_eq!(listed(&admin, list).await, json!([]));

    // A removal is the organisation's, and counts for who owned it.
    let named = json!({"collaboration_request_id": sent});
    let mut content = json!({"kind": "request", "author": id(&org)});
    content["collaboration_request_id"] = sent;
    let removal = site.case_of(named, content).await;
    site.decide(&removal, removed()).await;
    site.run_outbox().await;
    let statements = as_org(STATEMENTS, &org);
    for (by, shown) in [(&admin, json!(removal)), (&editor, Value::Null)] {
        let read = site.own(by, &statements).await["request_statements"].clone();
        assert_eq!(read[0]["case_id"], shown);
    }
    let about = json!({"kind": "request_removed", "case_id": removal});
    assert!(hears(&site, &admin, &org, &about).await);
    let next = post_case(&site, owner, Some(&org)).await;
    assert_eq!(case(&site, &next).await["owner_removals"], 1);

    // It says who may ask it, as a person does. It follows nobody.
    let closed = send(person, requests, &org).await;
    refused(&closed, 422, "not_reachable");
    let setting = as_org("/collaborations/requests-from", &org);
    let following = json!({"requests_from": "following"});
    let odd = tell(setup, &admin, "PUT", &setting, &following).await;
    refused(&odd, 400, "malformed");
    worked(&tell(setup, &admin, "PUT", &setting, &words(person)).await);
    run(setup.state.pool(), PAGES_DOWN).await;
    let closed = send(person, requests, &org).await;
    refused(&closed, 422, "not_reachable");
    run(setup.state.pool(), PAGES_UP).await;
    let sent = send(person, requests, &org).await;
    worked(&sent);
    let sent = sent.json()["id"].clone();
    site.run_outbox().await;
    let about = json!({"kind": "collaboration_requested", "request": sent});
    assert!(hears(&site, &admin, &org, &about).await);
    assert!(!hears(&site, &editor, &org, &about).await);

    // An admin reports for it, and the report is the organisation's.
    let reports = "/moderation/reports";
    let report = json!({"category": "harassment", "ground": "guideline",
                        "explanation": "It mocks us.", "collaboration_request_id": sent});
    let mut other = report.clone();
    other["collaboration_request_id"] = Value::Null;
    other["account"] = json!(id(person));
    let for_org = as_org(reports, &org);
    for (by, path, body, status, code) in [
        (&admin, reports, &report, 404, "request_not_found"),
        (&editor, &for_org, &report, 404, "organisation_not_found"),
        (&admin, &for_org, &other, 400, "malformed"),
    ] {
        refused(&tell(setup, by, "POST", path, body).await, status, code);
    }
    worked(&tell(setup, &admin, "POST", &for_org, &report).await);
    let read = async |by: &Device, path: &str| site.own(by, path).await["request_reports"].clone();
    let read_by_owner = read(owner, &for_org).await;
    assert_eq!(read_by_owner[0]["collaboration_request_id"], sent);
    assert_eq!(read(&admin, reports).await, json!([]));
}

/// An accepted request of `person` to `org`, whose `admin` accepted it.
pub(crate) async fn working_together(
    setup: &Setup,
    person: &Device,
    org: &Device,
    admin: &Device,
) -> String {
    let setting = as_org("/collaborations/requests-from", org);
    let everyone = json!({"requests_from": "everyone"});
    worked(&tell(setup, admin, "PUT", &setting, &everyone).await);
    let words = json!({"account": id(org), "title": "A walk", "brief": "Ten photos.",
                       "creation_key": "0a".repeat(16)});
    let sent = tell(setup, person, "POST", "/collaborations/requests", &words).await;
    worked(&sent);
    let request = sent.json()["id"].as_str().unwrap().to_owned();
    let accept = as_org(&format!("/collaborations/requests/{request}/accept"), org);
    worked(&setup.call(admin, "POST", &accept).await);
    request
}

/// Puts each of `people` with one device into a group that carries the thread of
/// `request`, as the messaging module does when a device creates it.
async fn gather(setup: &Setup, request: &str, people: &[&Device]) {
    let pool = setup.state.pool();
    let request: [u8; 16] = parse_hex(request.as_bytes()).unwrap();
    sqlx::query(
        "INSERT INTO messaging.groups (group_id, epoch, thread, state)
         VALUES (decode(repeat('77', 32), 'hex'), 1, $1, '') ON CONFLICT DO NOTHING",
    )
    .bind(&request[..])
    .execute(pool)
    .await
    .unwrap();
    for one in people {
        sqlx::query(
            "INSERT INTO messaging.members (group_id, device_key_id, account)
             VALUES (decode(repeat('77', 32), 'hex'), $1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(&key_id(one).as_bytes()[..])
        .bind(&one.account.as_bytes()[..])
        .execute(pool)
        .await
        .unwrap();
    }
}

/// Whether each of `people` has a device in the group of [`gather`], once every
/// event was handled.
async fn gathered(site: &Site, people: &[&Device]) -> Vec<bool> {
    site.run_outbox().await;
    let there: Vec<Vec<u8>> = sqlx::query_scalar("SELECT account FROM messaging.members")
        .fetch_all(site.setup.state.pool())
        .await
        .unwrap();
    let there = |one: &&Device| there.iter().any(|id| id[..] == one.account.as_bytes()[..]);
    people.iter().map(there).collect()
}

/// The accounts of a thread, as `by` reads it, and whether it is open.
async fn thread(setup: &Setup, by: &Device, request: &str) -> (Vec<String>, Value) {
    let path = format!("/collaborations/requests/{request}/thread");
    let read = setup.call(by, "GET", &path).await;
    worked(&read);
    let thread = read.json();
    let people = thread["people"].as_array().unwrap().iter();
    let mut people: Vec<_> = people
        .map(|one| one["account"].as_str().unwrap().to_owned())
        .collect();
    people.sort();
    (people, thread["open"].clone())
}

fn ids(people: &[&Device]) -> Vec<String> {
    let mut ids: Vec<_> = people.iter().map(|one| id(one)).collect();
    ids.sort();
    ids
}

#[sqlx::test(migrations = false)]
async fn a_thread_is_for_the_admins_and_for_whom_they_name_until_that_ends(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, person) = (&site.setup, &site.owner, &site.reporter);
    let (admin, editor) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    let as_admin = join(setup, owner, &admin, &path(&org), "admin").await;
    let as_editor = join(setup, owner, &editor, &path(&org), "editor").await;
    let request = working_together(setup, person, &org, &admin).await;
    let at = format!("/collaborations/requests/{request}/thread");
    let all = [person, owner, &admin, &editor];
    assert_eq!(
        thread(setup, person, &request).await,
        (ids(&all[..3]), json!(true))
    );
    refused(
        &setup.call(&editor, "GET", &at).await,
        404,
        "request_not_found",
    );

    let name = |who: &Device| as_org(&format!("{at}/people/{}", id(who)), &org);
    for _ in 0..2 {
        worked(&setup.call(&admin, "PUT", &name(&editor)).await);
    }
    let stranger = setup.call(&admin, "PUT", &name(person)).await;
    refused(&stranger, 422, "not_a_member");
    let own = format!("{at}/people/{}", id(&editor));
    refused(&setup.call(person, "PUT", &own).await, 422, "not_a_member");
    gather(setup, &request, &all).await;
    // The other side reads who is there, and not who was named.
    let named = async |by: &Device| {
        let thread = setup.call(by, "GET", &at).await.json();
        assert_eq!(thread["group"], "77".repeat(32));
        let mut people = thread["people"].as_array().unwrap().iter();
        let editor = people.find(|one| one["account"] == id(&editor)).unwrap();
        (editor["side"].clone(), editor["named"].clone())
    };
    assert_eq!(named(&admin).await, (json!("second"), json!(true)));
    assert_eq!(named(person).await, (json!("second"), Value::Null));

    // Each of these ends it, and the group hears of it.
    worked(&setup.call(&admin, "DELETE", &name(&editor)).await);
    assert_eq!(gathered(&site, &all).await, [true, true, true, false]);
    let lower = json!({"role": "editor"});
    worked(&tell(setup, owner, "PUT", &as_admin, &lower).await);
    assert_eq!(gathered(&site, &all).await, [true, true, false, false]);

    // Whoever leaves and comes back is not in it again by an old name.
    worked(&setup.call(owner, "PUT", &name(&editor)).await);
    let export = setup.export_for(&editor, None).await.1.unwrap();
    let record = json!({"request": request, "organisation": id(&org), "account": id(&editor),
                        "named": true, "agreed": false});
    assert!(
        String::from_utf8(export)
            .unwrap()
            .contains(&record.to_string())
    );
    gather(setup, &request, &all[3..]).await;
    worked(&setup.call(owner, "DELETE", &as_editor).await);
    join(setup, owner, &editor, &path(&org), "editor").await;
    // Before the event of the removal was handled, and after it.
    assert_eq!(
        thread(setup, person, &request).await,
        (ids(&all[..2]), json!(true))
    );
    assert_eq!(gathered(&site, &all).await, [true, true, false, false]);

    // Without the organisation there is nobody to work with.
    worked(&setup.call(owner, "DELETE", &path(&org)).await);
    assert_eq!(gathered(&site, &all).await, [false; 4]);
}

#[sqlx::test(migrations = false)]
async fn a_block_or_a_removal_closes_a_thread_and_takes_nobody_out(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, person) = (&site.setup, &site.owner, &site.reporter);
    let admin = setup.device().await;
    let org = with_account(&site).await;
    join(setup, owner, &admin, &path(&org), "admin").await;
    let request = working_together(setup, person, &org, &admin).await;
    let all = [person, owner, &admin];
    gather(setup, &request, &all).await;
    let block = |who: &Device| format!("/social/blocks/{}", id(who));
    let whole = ids(&all);

    // One between two people of the thread changes nothing in it, so nobody
    // learns of it here.
    worked(&setup.call(&admin, "PUT", &block(person)).await);
    let now = thread(setup, person, &request).await;
    assert_eq!(now, (whole.clone(), json!(true)));

    let blocked = as_org(&block(person), &org);
    for (method, open) in [("PUT", false), ("DELETE", true)] {
        worked(&setup.call(&admin, method, &blocked).await);
        let now = thread(setup, person, &request).await;
        assert_eq!(now, (whole.clone(), json!(open)));
        assert_eq!(gathered(&site, &all).await, [true; 3]);
    }
    let report = as_org("/moderation/reports", &org);
    let words = json!({"collaboration_request_id": request, "category": "harassment",
                       "ground": "guideline", "explanation": "The brief insults us."});
    worked(&tell(setup, &admin, "POST", &report, &words).await);
    let cases = site.staff("GET", "/moderation/cases", None).await["cases"].clone();
    site.decide(cases[0]["case_id"].as_str().unwrap(), removed())
        .await;
    assert_eq!(thread(setup, person, &request).await, (whole, json!(false)));
    assert_eq!(gathered(&site, &all).await, [true; 3]);
}

/// The accounts that `by` reads in the thread at `at`: who belongs to it, who
/// would without hiding, and whether it is open.
async fn takes_part(setup: &Setup, by: &Device, at: &str) -> Value {
    let read = setup.call(by, "GET", at).await;
    worked(&read);
    let thread = read.json();
    let people = thread["people"].as_array().unwrap().iter();
    let people: Vec<_> = people.map(|one| one["account"].clone()).collect();
    json!([people, thread["waiting"], thread["open"]])
}

#[sqlx::test(migrations = false)]
async fn whoever_hides_the_membership_is_in_a_thread_by_their_own_word_alone(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, person) = (&site.setup, &site.owner, &site.reporter);
    let (editor, stranger) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    let hide = async |who: &Device, hidden: bool| {
        let path = format!("{}/membership", path(&org));
        worked(&tell(setup, who, "PUT", &path, &json!({"hidden": hidden})).await);
    };
    for one in [&editor, &stranger] {
        join(setup, owner, one, &path(&org), "editor").await;
        hide(one, true).await;
    }
    hide(owner, true).await;
    let request = working_together(setup, person, &org, owner).await;
    let at = format!("/collaborations/requests/{request}/thread");
    let name = |who: &Device| as_org(&format!("{at}/people/{}", id(who)), &org);
    let two = |one: &Device, other: &Device| json!(ids(&[one, other]));

    // Nobody is visible, and the other side is told of nobody.
    let alone = json!([[id(person)], [], false]);
    assert_eq!(takes_part(setup, person, &at).await, alone);
    let own = json!([[id(person)], [id(owner)], false]);
    assert_eq!(takes_part(setup, owner, &at).await, own);

    // An owner adds the editor, who is not in it by that. Nobody brings
    // themselves in whom no owner or admin added.
    // They are told, and nobody else.
    let offer = json!({"kind": "thread_offered", "request": request, "organisation": id(&org)});
    let offered = async |who: &Device, path: &str| {
        site.run_outbox().await;
        let told = told(&site, who, path).await;
        told.contains(&offer.to_string())
    };
    worked(&setup.call(owner, "PUT", &name(&editor)).await);
    assert!(offered(&editor, NOTIFICATIONS).await);
    let of_org = as_org(NOTIFICATIONS, &org);
    for (who, path) in [
        (person, NOTIFICATIONS),
        (owner, NOTIFICATIONS),
        (owner, &of_org),
    ] {
        assert!(
            !told(&site, who, path)
                .await
                .concat()
                .contains("thread_offered")
        );
    }
    assert_eq!(takes_part(setup, person, &at).await, alone);
    let own = json!([[id(person)], two(owner, &editor), false]);
    assert_eq!(takes_part(setup, owner, &at).await, own);
    let only = json!([[id(person)], [id(&editor)], false]);
    assert_eq!(takes_part(setup, &editor, &at).await, only);
    for method in ["GET", "PUT"] {
        let path = if method == "GET" {
            at.clone()
        } else {
            name(&stranger)
        };
        let answer = setup.call(&stranger, method, &path).await;
        refused(&answer, 404, "request_not_found");
    }

    worked(&setup.call(&editor, "PUT", &name(&editor)).await);
    let both = json!([two(person, &editor), [], true]);
    assert_eq!(takes_part(setup, person, &at).await, both);
    assert!(!offered(&editor, NOTIFICATIONS).await);

    // Whoever begins to hide goes, unless they said it themselves.
    hide(owner, false).await;
    let shown = [person, owner, &editor];
    gather(setup, &request, &shown).await;
    assert_eq!(gathered(&site, &shown).await, [true; 3]);
    hide(owner, true).await;
    hide(&editor, false).await;
    hide(&editor, true).await;
    assert_eq!(gathered(&site, &shown).await, [true, false, true]);

    // A suspended one takes back their own word, and nothing else.
    suspend(setup, &editor).await;
    suspend(setup, owner).await;
    for (who, method) in [(owner, "DELETE"), (&editor, "PUT")] {
        let answer = setup.call(who, method, &name(&editor)).await;
        refused(&answer, 403, "account_suspended");
    }
    worked(&setup.call(&editor, "DELETE", &name(&editor)).await);
    assert_eq!(takes_part(setup, person, &at).await, alone);
    run(setup.state.pool(), "DELETE FROM identity.suspensions").await;
    worked(&setup.call(&editor, "PUT", &name(&editor)).await);
    assert_eq!(takes_part(setup, person, &at).await, both);

    // Taken out and added again, they are told again and say it again.
    worked(&setup.call(owner, "DELETE", &name(&editor)).await);
    assert!(!offered(&editor, NOTIFICATIONS).await);
    worked(&setup.call(owner, "PUT", &name(&editor)).await);
    assert!(offered(&editor, NOTIFICATIONS).await);
    assert_eq!(takes_part(setup, person, &at).await, alone);
    worked(&setup.call(owner, "PUT", &name(owner)).await);
    worked(&setup.call(owner, "DELETE", &name(owner)).await);
    assert_eq!(takes_part(setup, person, &at).await, alone);
}

/// An editor of it would learn that a private project exists.
#[sqlx::test(migrations = false)]
async fn what_becomes_of_a_project_is_told_to_whoever_leads_an_organisation_in_it(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, creator) = (&site.setup, &site.owner, &site.reporter);
    let (editor, next) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    let new = json!({"name": "Moss Film", "creation_key": "02".repeat(16)});
    let made = tell(setup, creator, "POST", "/projects", &new).await.json();
    let project = format!("/projects/{}", made["id"].as_str().unwrap());
    let place = invited(setup, creator, &org, &project, "admin").await;
    let accept = as_org(&format!("{place}/accept"), &org);
    worked(&setup.call(owner, "POST", &accept).await);
    join(setup, creator, &next, &project, "admin").await;
    for (who, role) in [(&org, "contributor"), (&next, "owner")] {
        let member = format!("{project}/members/{}", id(who));
        worked(&tell(setup, creator, "PUT", &member, &json!({"role": role})).await);
    }
    worked(
        &setup
            .call(&next, "POST", &format!("{project}/archive"))
            .await,
    );
    site.run_outbox().await;
    let list = as_org(NOTIFICATIONS, &org);
    let kinds = async |who: &Device| {
        let list = setup.call(who, "GET", &list).await.json();
        let list = list["notifications"].as_array().unwrap().iter();
        let kinds = list.map(|one| one["about"]["kind"].as_str().unwrap().to_owned());
        let mut kinds: Vec<_> = kinds.collect();
        kinds.sort();
        kinds
    };
    let of_project = [
        "project_archived",
        "project_passed_on",
        "project_role_changed",
    ];
    assert_eq!(kinds(owner).await, of_project);
    assert_eq!(kinds(&editor).await, [] as [&str; 0]);
    let leave = as_org(&format!("{project}/leave"), &org);
    worked(&setup.call(owner, "POST", &leave).await);
    assert_eq!(kinds(owner).await, [] as [&str; 0]);
}

#[sqlx::test(migrations = false)]
async fn the_project_of_an_organisation_is_run_by_whoever_acts_for_it(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, creator) = (&site.setup, &site.owner, &site.reporter);
    let (admin, author) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    join(setup, owner, &admin, &path(&org), "admin").await;
    let editor = setup.device().await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    let new = json!({"name": "Moss Film", "creation_key": "02".repeat(16)});
    let made = tell(setup, creator, "POST", "/projects", &new).await.json();
    let project_id = made["id"].as_str().unwrap();
    let project = format!("/projects/{project_id}");
    let place = invited(setup, creator, &org, &project, "admin").await;
    worked(
        &setup
            .call(&admin, "POST", &as_org(&format!("{place}/accept"), &org))
            .await,
    );

    // The owner hands the project to it while its page is public.
    let member = format!("{project}/members/{}", id(&org));
    let hand = async || tell(setup, creator, "PUT", &member, &json!({"role": "owner"})).await;
    run(site.setup.state.pool(), PAGES_DOWN).await;
    refused(&hand().await, 409, "page_not_public");
    run(site.setup.state.pool(), PAGES_UP).await;
    assert_eq!(hand().await.json()["kind"], "organisation");
    // It invites nobody under a name that a moderator took down.
    run(site.setup.state.pool(), PAGES_DOWN).await;
    let invitation = json!({"account": id(&author), "role": "contributor"});
    let invitations = as_org(&format!("{project}/invitations"), &org);
    let nobody = tell(setup, &admin, "POST", &invitations, &invitation).await;
    refused(&nobody, 409, "page_not_public");
    run(site.setup.state.pool(), PAGES_UP).await;

    // What nobody can take back needs a device of the admin that is not new.
    let publication = as_org(&format!("{project}/publication"), &org);
    let new = setup.second_device(&admin).await;
    let announced = setup.call(&new, "PUT", &publication).await;
    refused(&announced, 403, "device_too_new");
    worked(&setup.call(&admin, "PUT", &publication).await);
    site.run_outbox().await;
    let told = told(&site, owner, &as_org(NOTIFICATIONS, &org)).await;
    for kind in ["project_owned", "project_announced"] {
        assert!(told.iter().any(|about| about.contains(kind)), "{told:?}");
    }

    // It takes a post off, and learns how many follow the project.
    run(site.setup.state.pool(), PUBLIC).await;
    join_project(setup, &admin, &org, &author, &project).await;
    let post = post_of(setup, &author, &author).await;
    let shown = attach(setup, &author, &post, [None, Some(project_id)], true).await;
    worked(&shown);
    let off = format!("/posts/{post}/pages/{project_id}");
    refused(
        &setup.call(&admin, "DELETE", &off).await,
        404,
        "page_not_found",
    );
    let count = format!("/social/pages/{project_id}");
    for (method, at) in [("DELETE", &off), ("GET", &count)] {
        not_acting(&setup.call(&editor, method, &as_org(at, &org)).await);
    }
    worked(&setup.call(&admin, "DELETE", &as_org(&off, &org)).await);
    let own = site.own(&author, "/posts/own").await;
    assert_eq!(own["posts"][0]["project"], Value::Null);
    refused(
        &setup.call(&admin, "GET", &count).await,
        404,
        "page_not_found",
    );
    assert_eq!(
        site.own(&admin, &as_org(&count, &org)).await["follower_count"],
        0
    );

    // It is told that a moderator removed the page, and contests that.
    let content = json!({"kind": "project", "author": null, "project_id": project_id});
    let removal = site
        .case_of(json!({"project_id": project_id}), content)
        .await;
    site.decide(&removal, removed()).await;
    site.run_outbox().await;
    let statements = site.own(&admin, &as_org(STATEMENTS, &org)).await;
    assert_eq!(
        statements["project_statements"][0]["case_id"],
        json!(removal)
    );
    assert_eq!(
        site.own(&admin, STATEMENTS).await["project_statements"],
        json!([])
    );
    let complaint = json!({"case_id": removal, "explanation": "It mocks nobody."});
    worked(
        &site
            .send(&admin, "POST", &as_org(COMPLAINTS, &org), &complaint)
            .await,
    );
}

/// `who` joins the project at `path` as contributor, invited by `by` for `org`.
async fn join_project(setup: &Setup, by: &Device, org: &Device, who: &Device, path: &str) {
    let body = json!({"account": id(who), "role": "contributor"});
    let to = as_org(&format!("{path}/invitations"), org);
    let reply = tell(setup, by, "POST", &to, &body).await;
    worked(&reply);
    assert_eq!(reply.json()["invited_by"], json!(id(org)));
    let accept = format!("{}/accept", reply.header("location"));
    worked(&setup.call(who, "POST", &accept).await);
}

/// `post`, a path and a body that publish it, to show on `pages` alone.
fn at(post: &(String, String), pages: [Option<&str>; 2]) -> (String, String) {
    let mut body: Value = serde_json::from_str(&post.1).unwrap();
    let [organisation, project] = pages;
    body["pages"] = json!({"organisation": organisation, "project": project,
                           "on_timeline": false});
    (post.0.clone(), body.to_string())
}

#[sqlx::test(migrations = false)]
async fn a_post_shows_where_its_publication_says_and_nowhere_before(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let (org, project) = (with_account(&site).await, project(&site, "02").await);
    let org_id = id(&org);
    let both = [Some(&*org_id), Some(&*project)];
    for pages in [[Some(&*org_id), None], [None, Some(&*project)]] {
        let post = post_by(setup, stranger, stranger, "Moss.");
        let reply = put(setup, stranger, &at(&post, pages)).await;
        refused(&reply, 404, "page_not_found");
    }
    let post = post_by(setup, owner, owner, "Moss.");
    let created = put(setup, owner, &at(&post, both)).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    // A retry moves nothing.
    let again = put(setup, owner, &at(&post, [None, None])).await;
    assert_eq!(again.status, StatusCode::OK, "{:?}", again.body);
    let shows = [json!(org_id), json!(project), json!(false)];
    let own = placed(&site, owner, "/posts/own?").await;
    assert_eq!(own, [(post.0.replace("/posts/", ""), shows)]);
    let read = setup.send(get(&post.0)).await;
    refused(&read, 404, "post_not_found");
    let bundle = site.export(owner).await;
    let mut entries = bundle.lines().filter(|line| line.contains("\"places\""));
    let entry: Value = serde_json::from_str(entries.next().unwrap()).unwrap();
    assert_eq!(entry["data"]["places"]["project"], json!(project));
}

#[sqlx::test(migrations = false)]
async fn only_the_posts_of_its_members_go_public_with_a_project(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let project = project(&site, "02").await;
    let path = format!("/projects/{project}");
    let mut people = Vec::new();
    let mut posts = Vec::new();
    for _ in 0..6 {
        let person = setup.device().await;
        join(setup, owner, &person, &path, "contributor").await;
        let post = post_by(setup, &person, &person, "Moss.");
        let created = put(setup, &person, &at(&post, [None, Some(&project)])).await;
        assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
        let post = post.0.replace("/posts/", "");
        place(setup, &person, &post, [None, Some(&project)], true).await;
        posts.push(post);
        people.push(person);
    }
    let [stays, leaves, removed, returns, later, silent] = &people[..] else {
        unreachable!("six joined")
    };
    let leave = format!("{path}/leave");
    for by in [leaves, returns, silent] {
        worked(&setup.call(by, "POST", &leave).await);
    }
    let member = format!("{path}/members/{}", id(removed));
    worked(&setup.call(owner, "DELETE", &member).await);
    join(setup, owner, returns, &path, "contributor").await;
    // Said while the project is private, it does not count.
    let there = [None, Some(&*project)];
    place(setup, leaves, &posts[1], there, true).await;

    let list = format!("/posts/by-project/{project}?");
    let public = format!("/posts/by-account/{project}?");
    let shown = async |by: &Device, path: &str| -> Vec<usize> {
        let found = placed(&site, by, path).await.into_iter();
        let place = |(id, _)| posts.iter().position(|post| *post == id).unwrap();
        found.map(place).collect()
    };
    assert_eq!(shown(stays, &list).await, [5, 4, 3, 2, 1, 0]);
    run(site.setup.state.pool(), PUBLIC).await;
    worked(&setup.call(later, "POST", &leave).await);
    for path in [&list, &public] {
        assert_eq!(shown(stays, path).await, [4, 3, 0], "{path}");
    }
    let timeline = |of: &Device| format!("/posts/by-account/{}?", id(of));
    assert_eq!(shown(stays, &timeline(leaves)).await, [0; 0]);
    assert_eq!(readers(&site, leaves, "/posts/own").await, ["author"]);
    place(setup, leaves, &posts[1], there, true).await;
    assert_eq!(shown(stays, &public).await, [4, 3, 1, 0]);
    assert_eq!(shown(stays, &timeline(leaves)).await, [1]);

    // Nor does it show elsewhere once it is off the project, or that ends.
    let off = format!("/posts/{}/pages/{project}", posts[2]);
    worked(&setup.call(owner, "DELETE", &off).await);
    worked(&setup.call(owner, "POST", &format!("{path}/archive")).await);
    for by in [stays, returns, owner] {
        worked(&setup.call(by, "POST", &leave).await);
    }
    site.run_outbox().await;
    for (of, posts) in [(removed, &[][..]), (silent, &[]), (stays, &[0])] {
        assert_eq!(shown(stays, &timeline(of)).await, posts);
    }
}

#[sqlx::test(migrations = false)]
async fn what_was_commented_in_a_private_project_stays_with_its_members(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let (org, admin) = (with_account(&site).await, setup.device().await);
    join(setup, owner, &admin, &path(&org), "admin").await;
    let [first, second] = [project(&site, "02").await, project(&site, "03").await];
    let [of_first, of_second] = [&first, &second].map(|id| format!("/projects/{id}"));
    let to_org = invited(setup, owner, &org, &of_first, "contributor").await;
    let accept = as_org(&format!("{to_org}/accept"), &org);
    worked(&setup.call(&admin, "POST", &accept).await);
    let mut people = Vec::new();
    for _ in 0..5 {
        let person = setup.device().await;
        join(setup, owner, &person, &of_first, "contributor").await;
        people.push(person);
    }
    let [author, moves, leaves, removed, returns] = &people[..] else {
        unreachable!("five joined")
    };
    let mut posts = Vec::new();
    for by in [author, moves] {
        let post = post_by(setup, by, by, "Moss.");
        let created = put(setup, by, &at(&post, [None, Some(&first)])).await;
        assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
        posts.push(post.0.replace("/posts/", ""));
    }
    let [post, moved] = &posts[..] else {
        unreachable!("two posted")
    };
    let mut written = Vec::new();
    for by in [leaves, removed, returns] {
        written.push(commented(setup, by, post).await);
    }
    let pin = format!("/comments/{}/pinned", written[0]);
    worked(&setup.call(author, "PUT", &pin).await);
    commented(setup, leaves, moved).await;
    site.run_outbox().await;
    let about = json!({"kind": "post_commented", "post_id": moved}).to_string();
    assert!(told(&site, moves, NOTIFICATIONS).await.contains(&about));

    let leave = format!("{of_first}/leave");
    for by in [moves, leaves, returns] {
        worked(&setup.call(by, "POST", &leave).await);
    }
    let member = format!("{of_first}/members/{}", id(removed));
    worked(&setup.call(owner, "DELETE", &member).await);
    join(setup, owner, returns, &of_first, "contributor").await;
    // Another project learns nothing of it, and neither does who left.
    join(setup, owner, moves, &of_second, "contributor").await;
    join(setup, owner, stranger, &of_second, "contributor").await;
    place(setup, moves, moved, [None, Some(&second)], false).await;
    let there = format!("/comments/by-post/{moved}/in-project");
    for by in [moves, stranger] {
        assert_eq!(comments_of(&site, by, &there).await, [""; 0]);
    }
    assert!(!told(&site, moves, NOTIFICATIONS).await.contains(&about));

    run(site.setup.state.pool(), PUBLIC).await;
    let all = [&written[..], &[commented(setup, stranger, post).await]].concat();
    let public = format!("/comments/by-post/{post}");
    let there = format!("{public}/in-project");
    // Neither the project's page nor the timeline shows them to others.
    for pages in [[None, Some(&*first)], [None, None]] {
        place(setup, author, post, pages, true).await;
        for by in [owner, author, returns, &admin] {
            assert_eq!(comments_of(&site, by, &there).await, all);
        }
        for by in [leaves, removed, stranger] {
            assert_eq!(comments_of(&site, by, &there).await, all[3..]);
        }
        let read = setup.send(common::get(&public)).await.json();
        assert_eq!(read["comments"].as_array().unwrap().len(), 1);
        assert_eq!(read["pinned"], Value::Null);
        assert_eq!(read["comments"][0]["members_only"], Value::Null);
        let page = site.own(owner, &there).await;
        assert_eq!(page["pinned"]["comment_id"], json!(written[0]));
        let marks = page["comments"].as_array().unwrap().iter();
        let marks: Vec<_> = marks
            .map(|one| one["members_only"] == json!(true))
            .collect();
        assert_eq!(marks, [true, true, true, false]);
    }
    let named = json!({"post_id": post, "comment_id": written[0]});
    let unseen = site.report_of(stranger, named.clone()).await;
    refused(&unseen, 404, "comment_not_found");
    let seen = site.report_of(returns, named).await;
    assert_eq!(seen.status, StatusCode::CREATED, "{:?}", seen.body);
    let own = format!("/comments/{}", written[0]);
    assert_eq!(site.own(leaves, &own).await["state"], "published");
    worked(&setup.call(leaves, "DELETE", &own).await);
    assert_eq!(comments_of(&site, owner, &there).await, all[1..]);
}

/// The operations that name a story and show nobody one of somebody else, as
/// [`NO_READ_OF_ANOTHERS_POST`].
const NO_READ_OF_ANOTHERS_STORY: &[&str] = &[
    // A photo on a node: `a_photo_on_a_node_is_for_who_reads_what_shows_it`.
    "GET /media/previews-for-members/{post_or_story_id}/{object_id}",
    "GET /media/previews/{post_or_story_id}/{object_id}",
    "GET /media/relay-for-members/{post_or_story_id}/v1/objects/{object_id}",
    "GET /media/relay/{post_or_story_id}/v1/objects/{object_id}",
    // For its author, the members of the organisation that is, or the owner and
    // the admins of its project.
    "GET /social/story-likes/{story_id}/likers",
    "DELETE /stories/{story_id}",
    "DELETE /stories/{story_id}/pages/{project}",
    "GET /stories/{story_id}/publisher",
    "PUT /stories/{story_id}",
    // Take back a like and the caller's own name, with the same answer for
    // every story.
    "DELETE /social/story-likes/{story_id}",
    "DELETE /stories/{story_id}/mention",
    // The caller's own stories, also those in a project.
    "GET /stories/by-device/{device}",
    // Names a story that mentions the caller, and only while they read it.
    "GET /notifications/mine",
    // A draft that nobody published, for the two sides of its request.
    "GET /collaborations/requests/{id}/drafts/{draft}",
    "POST /collaborations/requests/{id}/drafts",
    // The drafts of a part, or what counts for a month, for staff who decide about
    // an objection to it.
    "GET /collaborations/objections/{id}",
    // The ids of what its author counted for a partnership, for the two sides.
    "GET /collaborations/requests/{id}/partnership",
    "POST /collaborations/requests/{id}/partnership/confirm",
    "POST /collaborations/requests/{id}/partnership/end",
    "PUT /collaborations/requests/{id}/partnership/page",
    // What the caller reported, or a decision about it.
    "GET /moderation/reports",
    "GET /moderation/held",
    "GET /moderation/statements",
    "POST /moderation/open-reports/state",
    // For moderators, about a case or an order.
    "GET /moderation/cases",
    "GET /moderation/cases/{case_id}",
    "GET /moderation/cases/{case_id}/story",
    "GET /moderation/complaints",
    "GET /moderation/orders",
    "POST /moderation/orders",
    "POST /moderation/orders/{order_id}/answer",
    "POST /moderation/orders/{order_id}/end",
    "POST /moderation/orders/{order_id}/silence",
];

/// What the hub answers `by`, who publishes a story of `author` in `project`,
/// and the story's id.
async fn story_in(
    setup: &Setup,
    (by, author): (&Device, &Device),
    project: &str,
    text: &str,
) -> (Reply, String) {
    let story = story_by(setup, author, author, text);
    let body = json!({"story": b64(&story), "project": project});
    let story = stories::id(&story);
    let path = format!("/stories/{story}");
    (tell(setup, by, "PUT", &path, &body).await, story)
}

/// A mention would tell a stranger of a project that they cannot read, and its
/// refusal the members who acts there for an organisation. For an organisation
/// the blocks of the member who asks count too.
#[sqlx::test(migrations = false)]
async fn a_story_mentions_who_is_in_its_project_and_nobody_the_member_blocked(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let (author, member) = (setup.device().await, setup.device().await);
    let (org, project) = (with_account(&site).await, project(&site, "02").await);
    let at_project = format!("/projects/{project}");
    join(setup, owner, &author, &at_project, "contributor").await;
    join(setup, owner, &member, &at_project, "contributor").await;
    let guest = with_account(&site).await;
    let (admin, named) = (setup.device().await, setup.device().await);
    join(setup, owner, &admin, &path(&guest), "admin").await;
    join(setup, owner, &named, &path(&guest), "member").await;
    let place = invited(setup, owner, &guest, &at_project, "contributor").await;
    let accept = as_org(&format!("{place}/accept"), &guest);
    worked(&setup.call(&admin, "POST", &accept).await);
    let name = name_in(&project, &named, &guest);
    worked(&setup.call(&admin, "PUT", &name).await);
    let block = format!("/social/blocks/{}", id(&member));
    worked(&setup.call(owner, "PUT", &block).await);
    let against = setup.device().await;
    let of_org = format!("/social/blocks/{}", id(&org));
    worked(&setup.call(&against, "PUT", &of_org).await);
    let inside = json!({ "project": project });
    for (by, account, mentioned, mut sent, may) in [
        (&author, &author, &member, inside.clone(), true),
        (&author, &author, stranger, inside.clone(), false),
        (&author, &author, &admin, inside.clone(), false),
        (&author, &author, &named, inside, false),
        (&author, &author, stranger, json!({}), true),
        (owner, &org, stranger, json!({}), true),
        (owner, &org, &member, json!({}), false),
        (owner, &org, &against, json!({}), false),
    ] {
        let at = setup.now().as_secs();
        let (story, opening) = stories::naming(account, at, mentioned.account);
        sent["mention"] = json!(opening);
        let reply = stories::put_with(setup, by, &story, sent).await;
        if may {
            assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        } else {
            refused(&reply, 409, "mention_refused");
        }
    }

    // The member is told, and not after they left or the story was taken off.
    let told = async |by: &Device| {
        let list = site.own(by, "/notifications/mine").await["notifications"].clone();
        let list = list.as_array().cloned().unwrap_or_default();
        let about = list.into_iter().map(|entry| entry["about"].clone());
        let mentions = about.filter(|about| about["kind"] == "story_mentioned");
        mentions.collect::<Vec<_>>()
    };
    run_outbox(setup.state.pool()).await;
    let told_of = told(&member).await;
    let [mention] = &told_of[..] else {
        panic!("{told_of:?}");
    };
    assert_eq!(mention["project"], json!(project));
    assert_eq!(mention["account"], json!(id(&author)));
    let leave = format!("{at_project}/leave");
    worked(&setup.call(&member, "POST", &leave).await);
    assert_eq!(told(&member).await, [""; 0]);
    worked(&setup.call(owner, "DELETE", &block).await);
    join(setup, owner, &member, &at_project, "contributor").await;
    assert_eq!(told(&member).await, told_of);
    let story = mention["story_id"].as_str().unwrap_or_default();
    let off = format!("/stories/{story}/pages/{project}");
    worked(&setup.call(owner, "DELETE", &off).await);
    assert_eq!(told(&member).await, [""; 0]);

    // Nobody reads the stories of an organisation without a public page.
    let of_page = async || {
        let mentions = told(stranger).await;
        mentions.iter().any(|about| about["account"] == id(&org))
    };
    assert!(of_page().await);
    run(setup.state.pool(), PAGES_DOWN).await;
    assert!(!of_page().await);
    run(setup.state.pool(), PAGES_UP).await;
    assert!(of_page().await);
}

/// Fails also for a new operation that names a story and is neither asked here
/// nor in the list above.
#[sqlx::test(migrations = false)]
async fn a_story_in_a_project_is_for_who_reads_the_project(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, stranger) = (&site.setup, &site.owner, &site.reporter);
    let (author, member) = (setup.device().await, setup.device().await);
    let (admin, editor) = (setup.device().await, setup.device().await);
    let (org, project) = (with_account(&site).await, project(&site, "02").await);
    join(setup, owner, &admin, &path(&org), "admin").await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    let project_path = format!("/projects/{project}");
    for who in [&author, &member] {
        join(setup, owner, who, &project_path, "contributor").await;
    }
    let place_of_org = invited(setup, owner, &org, &project_path, "contributor").await;
    let accept = as_org(&format!("{place_of_org}/accept"), &org);
    worked(&setup.call(&admin, "POST", &accept).await);

    let mut early = Vec::new();
    for (who, may) in [
        ((stranger, stranger), false),
        ((&editor, &org), false),
        ((&author, &author), true),
        ((&admin, &org), true),
    ] {
        let (reply, story) = story_in(setup, who, &project, "Early moss.").await;
        if may {
            assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
            early.push(story);
        } else {
            refused(&reply, 404, "page_not_found");
        }
    }
    let list = format!("/stories/by-project/{project}");
    let public = |page: &str| get(&format!("/stories/by-account/{page}"));
    let shown = async |request| {
        let mut ids = stories::ids(&setup.send(request).await.json());
        ids.sort();
        ids
    };
    let ids = |stories: &[&String]| {
        let mut ids: Vec<String> = stories.iter().map(|&id| id.clone()).collect();
        ids.sort();
        ids
    };
    let row = "/stories/following";
    let naming = named_by(&[
        "story",
        "story_id",
        "story_ids",
        "newest_story_id",
        "post_or_story_id",
    ]);
    for (by, reads) in [
        (&member, true),
        (&admin, true),
        (&editor, false),
        (stranger, false),
    ] {
        let reported = json!({"category": "hate", "ground": "guideline", "story_id": early[0],
                              "explanation": "It mocks.", "request_id": id(by).repeat(2)});
        let mut signed = reported.clone();
        signed.as_object_mut().unwrap().remove("request_id");
        let opened = "/moderation/open-reports";
        let likes = "/social/story-likes";
        let like = format!("{likes}/{}", early[0]);
        let asked = [
            (
                "PUT /social/story-likes/{story_id}",
                setup.signed(by, "PUT", &like, ""),
            ),
            (
                "GET /social/story-likes",
                setup.signed(by, "GET", likes, ""),
            ),
            ("GET /stories/by-account/{account}", public(&project)),
            ("GET /stories/by-account/{account}", public(&id(&author))),
            ("GET /stories/by-account/{account}", public(&id(&org))),
            (
                "GET /stories/by-project/{project}",
                setup.signed(by, "GET", &list, ""),
            ),
            ("GET /stories/following", setup.signed(by, "GET", row, "")),
            (
                "POST /moderation/reports",
                setup.signed(by, "POST", "/moderation/reports", &signed.to_string()),
            ),
            (
                "POST /moderation/open-reports",
                devices::request("POST", opened, reported.to_string(), None),
            ),
        ];
        let mut known: BTreeSet<String> = asked.iter().map(|asked| asked.0.to_owned()).collect();
        known.extend(NO_READ_OF_ANOTHERS_STORY.iter().map(|&o| o.to_owned()));
        assert_eq!(naming, known);
        for (operation, request) in asked {
            let signed = request.headers().contains_key("whitespace-signature");
            let reply = setup.send(request).await;
            let body = String::from_utf8_lossy(&reply.body);
            let writes = !operation.starts_with("GET");
            let found = reply.status.is_success() && (writes || body.contains(&early[0]));
            let expected = reads && signed && !operation.ends_with("/following");
            assert_eq!(found, expected, "{operation} {}: {body}", reply.status);
        }
    }

    // Its author finds it by the device that signed it, wherever it stands.
    let device = hex(key_id(&author).as_bytes());
    let own = setup.signed(&author, "GET", &format!("/stories/by-device/{device}"), "");
    assert_eq!(shown(own).await, ids(&[&early[0]]));

    // What was sent while it was private stays with the members.
    run(site.setup.state.pool(), PUBLIC).await;
    assert_eq!(shown(public(&project)).await, [""; 0]);
    let (_, by_author) = story_in(setup, (&author, &author), &project, "Moss.").await;
    run(
        site.setup.state.pool(),
        "UPDATE stories.stories SET published_at = published_at - 9",
    )
    .await;
    let (_, by_member) = story_in(setup, (&member, &member), &project, "More moss.").await;
    let late = [&by_author, &by_member];
    let all = [&early[0], &early[1], &by_author, &by_member];
    assert_eq!(shown(public(&project)).await, ids(&late));
    assert_eq!(shown(public(&id(&author))).await, [""; 0]);
    let read = async |by: &Device| shown(setup.signed(by, "GET", &list, "")).await;
    assert_eq!(read(&member).await, ids(&all));
    assert_eq!(read(stranger).await, ids(&late));

    // The row names the newest that counts for its reader.
    let newest = async |by: &Device| {
        let found = site.own(by, row).await["accounts"].clone();
        let one = |found: &Value| [found["account"].clone(), found["newest_story_id"].clone()];
        let entries = found.as_array().unwrap().iter();
        assert!(entries.clone().all(|entry| entry["kind"] == "project"));
        entries.map(one).collect::<Vec<_>>()
    };
    for by in [stranger, &member] {
        let followed = follow_page(setup, by, &project).await.0;
        assert_eq!(followed, StatusCode::CREATED);
    }
    assert_eq!(newest(stranger).await, [[json!(project), json!(by_member)]]);
    assert_eq!(newest(&member).await, [[json!(project), json!(by_author)]]);
    let block = format!("/social/blocks/{}", id(stranger));
    let blocked = setup.call(&member, "PUT", &block).await;
    assert_eq!(blocked.status, StatusCode::CREATED, "{:?}", blocked.body);
    assert_eq!(newest(stranger).await, [[json!(project), json!(by_author)]]);

    // An author who shows their stories to signed-in people does so here too.
    let of_signed_in = json!({"readers": "signed_in"});
    let set = tell(setup, &author, "PUT", "/identity/readers", &of_signed_in).await;
    worked(&set);
    assert_eq!(shown(public(&project)).await, ids(&[&by_member]));

    // Once off the project it is its author's alone.
    let off = format!("/stories/{by_author}/pages/{project}");
    refused(
        &setup.call(&member, "DELETE", &off).await,
        404,
        "page_not_found",
    );
    worked(&setup.call(owner, "DELETE", &off).await);
    assert_eq!(
        read(&member).await,
        ids(&[&early[0], &early[1], &by_member])
    );
    assert_eq!(newest(stranger).await, [[""; 2]; 0]);
    let reported = site
        .report_of(stranger, json!({"story_id": by_author}))
        .await;
    refused(&reported, 404, "story_not_found");
    assert_eq!(read(&author).await, ids(&all));
    let own = site.own(&author, &list).await["stories"].clone();
    let marked = own
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["taken_off"] == true);
    let marked: Vec<_> = marked.map(|story| story["story_id"].clone()).collect();
    assert_eq!(marked, [json!(by_author)]);

    worked(
        &setup
            .call(&author, "POST", &format!("{project_path}/leave"))
            .await,
    );
    assert!(!read(&author).await.contains(&early[0]));
    let bundle = site.export(&author).await;
    let mut lines = bundle.lines();
    let entry = lines.find(|line| line.contains(&early[0])).unwrap();
    assert!(entry.contains("\"for_members\":true"), "{entry}");
    let mut off = bundle.lines().filter(|line| line.contains(&by_author));
    assert!(off.any(|entry| entry.contains("\"taken_off\":true")));

    // The project's end takes them away at once, also from a page that a
    // moderator had removed.
    assert_eq!(shown(public(&project)).await, ids(&[&by_member]));
    for end in [
        "UPDATE projects.projects SET removed_by = ARRAY['\\x01'::bytea]",
        "DELETE FROM projects.projects",
    ] {
        run(site.setup.state.pool(), end).await;
        assert_eq!(shown(public(&project)).await, [""; 0], "{end}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_deleted_project_takes_the_likes_of_its_stories(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let project = project(&site, "02").await;
    let (sent, story) = story_in(setup, (owner, owner), &project, "Moss.").await;
    assert_eq!(sent.status, StatusCode::CREATED, "{:?}", sent.body);
    let like = format!("/social/story-likes/{story}");
    let liked = setup.call(owner, "PUT", &like).await;
    assert_eq!(liked.status, StatusCode::OK, "{:?}", liked.body);
    let kept = "SELECT (SELECT count(*) FROM social.post_likes),
                       (SELECT count(*) FROM social.liked_posts)";
    let kept = async || -> (i64, i64) { sqlx::query_as(kept).fetch_one(&pool).await.unwrap() };
    assert_eq!(kept().await, (1, 1));
    for route in ["archive", "leave"] {
        let path = format!("/projects/{project}/{route}");
        worked(&setup.call(owner, "POST", &path).await);
    }
    site.run_outbox().await;
    assert_eq!(kept().await, (0, 0));
}

#[sqlx::test(migrations = false)]
async fn an_organisation_posts_in_the_projects_it_is_in(pool: PgPool) {
    let site = moderated(pool.clone()).await;
    let (setup, creator, owner) = (&site.setup, &site.reporter, &site.owner);
    let (admin, editor) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    join(setup, owner, &admin, &path(&org), "admin").await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    let new = json!({"name": "Moss Film", "creation_key": "02".repeat(16)});
    let made = tell(setup, creator, "POST", "/projects", &new).await.json();
    let project = made["id"].as_str().unwrap();
    let project_path = format!("/projects/{project}");
    let (org_id, there) = (id(&org), [None, Some(project)]);
    let post = post_by(setup, &org, &org, "Moss.");
    refused(
        &put(setup, &admin, &at(&post, there)).await,
        404,
        "page_not_found",
    );
    let place_of_org = invited(setup, creator, &org, &project_path, "contributor").await;
    let accept = as_org(&format!("{place_of_org}/accept"), &org);
    worked(&setup.call(&admin, "POST", &accept).await);

    // Its owners and admins act for it there, and its editors do not.
    refused(
        &put(setup, &editor, &at(&post, there)).await,
        404,
        "page_not_found",
    );
    let created = put(setup, &admin, &at(&post, there)).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    let later = post_of(setup, &editor, &org).await;
    let topic = as_org(&format!("/posts/{later}/topic"), &org);
    let nature = json!({"topic": "nature"});
    let area = as_org(&format!("/posts/{later}/area"), &org);
    let saxony = json!({"area": "de-sn"});
    for (path, body) in [(&topic, &nature), (&area, &saxony)] {
        worked(&tell(setup, &editor, "PUT", path, body).await);
        not_acting(&tell(setup, creator, "PUT", path, body).await);
    }
    let moves = as_org(&format!("/posts/{later}/pages"), &org);
    let to = |page: Option<&str>| json!({"organisation": page, "project": project, "on_timeline": false});
    not_acting(&tell(setup, &editor, "PUT", &moves, &to(None)).await);
    let own_page = tell(setup, &admin, "PUT", &moves, &to(Some(&org_id))).await;
    refused(&own_page, 404, "page_not_found");
    worked(&tell(setup, &admin, "PUT", &moves, &to(None)).await);
    // The hub keeps nothing of the person who moved it.
    let kept = "SELECT count(*) FROM posts.posts WHERE placed_with IS NOT NULL";
    let kept: i64 = sqlx::query_scalar(kept).fetch_one(&pool).await.unwrap();
    assert_eq!(kept, 0);

    let post = post.0.replace("/posts/", "");
    let list = format!("/posts/by-project/{project}?");
    let ids = async |by: &Device, path: &str| -> Vec<String> {
        let posts = placed(&site, by, path).await.into_iter();
        posts.map(|(post, _)| post).collect()
    };
    let both = [later.clone(), post.clone()];
    assert_eq!(ids(creator, &list).await, both);
    assert_eq!(ids(&admin, &list).await, both);

    // An editor who is not in the project learns of it nowhere, also not from a
    // decision about the post they published.
    let removed = as_org(&format!("/posts/withheld/{later}"), &org);
    run(
        site.setup.state.pool(),
        "UPDATE posts.posts SET withheld_by = account",
    )
    .await;
    for (by, named) in [(&admin, json!(project)), (&editor, Value::Null)] {
        let found = site.own(by, &removed).await;
        assert_eq!(
            [&found["post_id"], &found["project"]],
            [&json!(later), &named]
        );
    }
    run(
        site.setup.state.pool(),
        "UPDATE posts.posts SET withheld_by = NULL",
    )
    .await;
    commented(setup, creator, &post).await;
    site.run_outbox().await;
    let own = format!("/posts/own?organisation={org_id}&");
    let about = json!({"kind": "post_commented", "post_id": post}).to_string();
    let likers = as_org(&format!("/social/post-likes/{post}/likers"), &org);
    let finds = async |by: &Device| {
        let told = told(&site, by, &as_org(NOTIFICATIONS, &org)).await;
        let total = setup.call(by, "GET", &likers).await.status;
        let posts = ids(by, &own).await;
        [
            posts == both,
            told.contains(&about),
            total == StatusCode::OK,
        ]
    };
    assert_eq!(finds(&admin).await, [true; 3]);
    assert_eq!(finds(&editor).await, [false; 3]);
    assert_eq!(ids(&editor, &own).await, [""; 0]);
    join(setup, creator, &editor, &project_path, "contributor").await;
    assert_eq!(finds(&editor).await, [true; 3]);

    let own = own.trim_end_matches('&');
    assert_eq!(readers(&site, &admin, own).await, ["project"; 2]);
    run(
        site.setup.state.pool(),
        "DELETE FROM organisations.verified_websites",
    )
    .await;
    assert_eq!(readers(&site, &admin, own).await, ["author"; 2]);
    assert_eq!(ids(creator, &list).await, [""; 0]);
}

#[sqlx::test(migrations = false)]
async fn an_organisation_is_told_of_a_collection_and_leaves_it(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner) = (&site.setup, &site.owner);
    let (admin, editor) = (setup.device().await, setup.device().await);
    let (member, org) = (setup.device().await, with_account(&site).await);
    for (who, role) in [(&admin, "admin"), (&editor, "editor"), (&member, "member")] {
        join(setup, owner, who, &path(&org), role).await;
    }
    let mut chosen = vec![post_of(setup, &editor, &org).await];
    for _ in 0..3 {
        let other = setup.device().await;
        chosen.push(post_of(setup, &other, &other).await);
    }
    let words = json!({"de": "Moos", "en": "Moss"});
    let wanted = async |number: &str| {
        let ends_at = setup.now().as_secs() + 60;
        let body = json!({"version": 0, "title": words, "sentence": words,
                          "ends_at": ends_at, "posts": chosen});
        let path = format!("/posts/staff/collections/{}", number.repeat(16));
        site.try_staff("PUT", &path, Some(body)).await
    };
    assert_eq!(wanted("01").await.0, StatusCode::OK);
    site.run_outbox().await;

    let mine = as_org("/posts/collections/mine", &org);
    let one = as_org(&format!("/posts/{}/collections", chosen[0]), &org);
    let about = json!({"kind": "post_collected", "post_id": chosen[0]}).to_string();
    for by in [&admin, &editor] {
        let list = told(&site, by, &as_org(NOTIFICATIONS, &org)).await;
        assert!(list.contains(&about), "{list:?}");
        let found = site.own(by, &mine).await;
        assert_eq!(found["collections"][0]["title"], words);
        assert_eq!(found["collections"][0]["post_id"], json!(chosen[0]));
    }
    // It is not a post of the person who published it.
    let own = site.own(&editor, "/posts/collections/mine").await;
    assert_eq!(own, json!({"kept_out": false, "collections": []}));

    let out = json!({"kept_out": true});
    not_acting(&tell(setup, &member, "PUT", &one, &out).await);
    // For all of its posts an editor cannot say it.
    not_acting(&tell(setup, &editor, "PUT", &mine, &out).await);
    let own = format!("/posts/{}/collections", chosen[0]);
    let refusal = tell(setup, &editor, "PUT", &own, &out).await;
    refused(&refusal, 404, "post_not_found");
    worked(&tell(setup, &editor, "PUT", &one, &out).await);
    assert_eq!(site.own(&admin, &one).await, out);
    worked(&tell(setup, &editor, "PUT", &one, &json!({"kept_out": false})).await);
    assert_eq!(wanted("02").await.0, StatusCode::OK);
    worked(&tell(setup, &admin, "PUT", &mine, &out).await);
    let found = site.own(&editor, &mine).await;
    assert_eq!(found, json!({"kept_out": true, "collections": []}));
    assert_eq!(wanted("03").await.1["code"], "post_unfit");
}

/// The projects an organisation owned pass to an admin who can act, and it
/// leaves the others.
#[sqlx::test(migrations = false)]
async fn a_closed_organisation_passes_its_projects_on(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, creator) = (&site.setup, &site.owner, &site.reporter);
    let person = setup.device().await;
    let (org, down) = (with_account(&site).await, with_account(&site).await);
    let new = |key: &str| json!({"name": "Moss Film", "creation_key": key.repeat(16)});
    let made = tell(setup, owner, "POST", &as_org("/projects", &org), &new("02")).await;
    let owned = format!("/projects/{}", made.json()["id"].as_str().unwrap());
    let made = tell(setup, creator, "POST", "/projects", &new("03")).await;
    let joined = format!("/projects/{}", made.json()["id"].as_str().unwrap());
    let place = invited(setup, creator, &org, &joined, "admin").await;
    worked(
        &setup
            .call(owner, "POST", &as_org(&format!("{place}/accept"), &org))
            .await,
    );
    // The organisation whose page is down is the older admin.
    for who in [&down, &person] {
        let body = json!({"account": id(who), "role": "admin"});
        let to = as_org(&format!("{owned}/invitations"), &org);
        let reply = tell(setup, owner, "POST", &to, &body).await;
        let accept = format!("{}/accept", reply.header("location"));
        let (by, accept) = if who.account == down.account {
            (owner, as_org(&accept, &down))
        } else {
            (who, accept)
        };
        worked(&setup.call(by, "POST", &accept).await);
    }
    sqlx::query("DELETE FROM organisations.verified_websites WHERE organisation = $1")
        .bind(&down.account.as_bytes()[..])
        .execute(setup.state.pool())
        .await
        .unwrap();

    worked(&setup.call(owner, "DELETE", &path(&org)).await);
    site.run_outbox().await;
    let members = async |by: &Device, project: &str| -> Vec<String> {
        let list = site.own(by, &format!("{project}/members")).await["members"].clone();
        let row = |m: &Value| format!("{} {}", text(&m["account"]), text(&m["role"]));
        list.as_array().unwrap().iter().map(row).collect()
    };
    let passed = [
        format!("{} owner", id(&person)),
        format!("{} admin", id(&down)),
    ];
    assert_eq!(members(&person, &owned).await, passed);
    assert_eq!(
        members(creator, &joined).await,
        [format!("{} owner", id(creator))]
    );

    // An admin who cannot act is better than nobody.
    site.delete_account(&person).await;
    site.run_outbox().await;
    let page = site.own(owner, &as_org(&owned, &down)).await;
    assert_eq!(page["role"], "owner");
}

const ONBOARDING: &str = "/payments/onboarding";
const RECEIVED: &str = "/payments/received";
const PAYOUTS: &str = "/payments/payouts";
const ONE_DAY: i64 = 24 * 60 * 60;
/// How long the double's month is.
const MONTH: i64 = 30 * ONE_DAY;

/// A hub that takes payments, with an organisation whose page is public.
pub(crate) struct Till {
    pub(crate) site: Site,
    provider: Arc<InMemoryProvider>,
    pub(crate) service: PaymentService,
    /// What ws-api runs with, but for the service.
    pub(crate) state: AppState,
    /// What the worker runs with.
    pub(crate) worker: AppState,
    /// The version of the terms the app shows, as the app computes it.
    terms: String,
    pub(crate) org: Device,
    /// Who gets what somebody gives, and which member of the request says so.
    pub(crate) to: (&'static str, String),
    now: i64,
}

fn with_payments(state: &AppState, service: &PaymentService) -> axum::Router {
    with_modules(&ws_app::registry().unwrap(), state, service)
}

/// A hub of the modules in `registry` that takes payments.
pub(crate) fn with_modules(
    registry: &ws_core::ModuleRegistry,
    state: &AppState,
    service: &PaymentService,
) -> axum::Router {
    let limits = Limits {
        rate: RateLimits::off(),
        ..Limits::default()
    };
    let shares = ShareOffers(Arc::new(service.clone()));
    let state = state.clone().with_extension(service.clone());
    let state = state.with_extension(shares);
    ws_api::app(registry, state, limits).unwrap()
}

impl Till {
    async fn start(pool: PgPool) -> Self {
        Self::on(Site::start(pool.clone()).await, pool).await
    }

    /// The same for the people of `site`.
    async fn on(mut site: Site, pool: PgPool) -> Self {
        let now = "SELECT floor(extract(epoch FROM now()))::bigint";
        let now: i64 = sqlx::query_scalar(now).fetch_one(&pool).await.unwrap();
        let provider = Arc::new(InMemoryProvider::new(b"secret"));
        provider.set_time(now);
        provider.move_balance(BalanceTransactionKind::TopUp, 100_000, Currency::Eur);
        let service = PaymentService {
            provider: provider.clone(),
            rates: Arc::new(FixedRate::new(BasisPoints::ZERO)),
            projects: Arc::new(ws_projects::MemberRecords),
            goal_words: ws_app::payments::goal_words(),
            onboarding_page: String::new(),
            support_page: String::new(),
            giver_cap: 100_000,
            recipient_cap: 100_000,
            platform_reserve: 0,
            payout_from: 2500,
            also: SupportKind::ALL.to_vec(),
        };
        let vars = Vars::new(|name| (name == LEGAL_TEXTS_DIR).then(|| LEGAL_TEXTS.to_owned()));
        let texts = LegalTexts::from_vars(&vars).unwrap().unwrap();
        let state = site.setup.state.clone().with_extension(VoicesOpen);
        let state = texts.clone().publish(state);
        site.setup.app = with_payments(&state, &service);
        let worker = ws_app::worker_state(pool.clone(), Some(texts));
        let worker = worker.with_extension(service.clone());
        let worker = worker.with_extension(VoicesOpen);
        let mut versions = Vec::new();
        for document in ["/legal/terms/en", "/legal/support/en"] {
            let shown = site.setup.send(get(document)).await;
            let version = sqlx::query_scalar("SELECT encode(sha256($1), 'hex')");
            let version = version.bind(&shown.body[..]).fetch_one(&pool).await;
            versions.push(version.unwrap());
        }
        let [account, terms]: [String; 2] = versions.try_into().unwrap();
        site.setup.terms = Some(json!({"version": account, "minimum_age": 16}));
        let org = with_account(&site).await;
        let to = ("recipient", id(&org));
        Self {
            site,
            provider,
            service,
            state,
            worker,
            terms,
            org,
            to,
            now,
        }
    }

    /// The operator opens support for `kinds` and nothing else.
    fn opens(&mut self, kinds: &[SupportKind]) {
        self.service.also = kinds.to_vec();
        self.site.setup.app = with_payments(&self.state, &self.service);
    }

    /// The same once the organisation can receive money.
    pub(crate) async fn open(pool: PgPool) -> (Self, ConnectedAccountId) {
        let till = Self::start(pool).await;
        let path = till.of_org(ONBOARDING);
        let set_up = till.set_up(&till.site.owner, &path, true).await;
        assert_eq!(set_up.status, StatusCode::OK);
        let account = till.enable().await.remove(0);
        (till, account)
    }

    /// Everybody who set up can receive money now.
    pub(crate) async fn enable(&self) -> Vec<ConnectedAccountId> {
        let accounts = self.provider.list_connected_accounts(0).await.unwrap();
        let accounts: Vec<_> = accounts.into_iter().map(|account| account.id).collect();
        for account in &accounts {
            let enabled = AccountStatus::Enabled;
            self.provider.set_account_status(account, enabled).unwrap();
            self.hear(WebhookEvent::AccountChanged(account.clone()))
                .await;
        }
        accounts
    }

    /// A public project of the owner: 50 shares for its fund, 30 for a member
    /// who accepted them, and 20 for one who has not. Then both members, and
    /// the project's id.
    async fn film(pool: PgPool) -> (Self, [Device; 2], String) {
        let mut till = Self::start(pool.clone()).await;
        let (setup, owner) = (&till.site.setup, &till.site.owner);
        let members = [setup.device().await, setup.device().await];
        let body = json!({"name": "Moss Film", "creation_key": "02".repeat(16)});
        let project = tell(setup, owner, "POST", "/projects", &body).await;
        let project = project.json()["id"].as_str().unwrap().to_owned();
        for member in &members {
            let path = format!("/projects/{project}");
            join(setup, owner, member, &path, "contributor").await;
        }
        for person in [owner, &members[0]] {
            let set_up = till.set_up(person, ONBOARDING, false).await;
            assert_eq!(set_up.status, StatusCode::OK, "{:?}", set_up.body);
        }
        till.enable().await;
        let share = |member: &Device, share: u8| json!({"member": id(member), "share": share});
        let shares = [share(&members[0], 30), share(&members[1], 20)];
        let split = format!("/payments/projects/{project}/split");
        let body = json!({"fund": 50, "shares": shares, "hidden": false});
        let declared = tell(setup, owner, "PUT", &split, &body).await;
        assert_eq!(declared.status, StatusCode::OK, "{:?}", declared.body);
        let (accept, body) = (
            format!("{split}/acceptance"),
            json!({"share": 30, "of": 100}),
        );
        let accepted = tell(setup, &members[0], "POST", &accept, &body).await;
        assert_eq!(accepted.status, StatusCode::OK, "{:?}", accepted.body);
        let fund = json!({"purpose": "Paint and brushes.", "replaces": ""});
        let said = tell(
            setup,
            owner,
            "PUT",
            &format!("/projects/{project}/fund"),
            &fund,
        )
        .await;
        assert_eq!(said.status, StatusCode::OK, "{:?}", said.body);
        run(&pool, "UPDATE projects.projects SET public_at = now()").await;
        // What is paid from here on comes after the split.
        till.now += 60;
        till.provider.set_time(till.now);
        till.to = ("project", project.clone());
        (till, members, project)
    }

    fn of_org(&self, path: &str) -> String {
        format!("{path}?organisation={}", id(&self.org))
    }

    pub(crate) async fn set_up(&self, by: &Device, path: &str, may_act: bool) -> Reply {
        let body = json!({"adult": true, "legal_notice_read": true, "words": 1,
                          "country": "DE", "may_act": may_act});
        self.site.send(by, "POST", path, &body).await
    }

    /// `by` gives the organisation 30.00 euros in the payment `payment`.
    pub(crate) async fn give(&self, by: &Device, payment: &str, monthly: bool) -> Reply {
        self.give_towards(by, payment, monthly, None).await
    }

    async fn give_towards(
        &self,
        by: &Device,
        payment: &str,
        monthly: bool,
        goal: Option<&str>,
    ) -> Reply {
        let (to, who) = &self.to;
        let body = json!({
            "id": payment.repeat(16), *to: who, "amount": 3000,
            "visibility": "recipient", "adult": true, "words": 1, "terms": self.terms,
            "monthly": monthly, "goal": goal,
        });
        self.site.send(by, "POST", "/payments/support", &body).await
    }

    /// What the reporter gives towards `goal` reached who gets it two days ago,
    /// so others read of it.
    async fn arrives(&self, payment: &str, goal: Option<&str>) -> ChargeId {
        let page = self.give_towards(&self.site.reporter, payment, false, goal);
        let page = page.await;
        assert_eq!(page.status, StatusCode::OK, "{:?}", page.body);
        let url = text(&page.json()["url"]);
        let session = CheckoutId::new(url.rsplit('/').next().unwrap().to_owned());
        let charge = self.pay(&session).await;
        // Ten days earlier, and not longer: after 60 a part goes to the fund.
        let due = "UPDATE payments.transfer_intents SET due_at = due_at - 864000, next_try = 0";
        run(self.site.setup.state.pool(), due).await;
        self.work(-2 * ONE_DAY).await;
        self.provider.set_time(self.now);
        charge
    }

    /// What everybody reads of the goal of `who`.
    async fn raised(&self, who: &str) -> Reply {
        let path = format!("/payments/goals/{who}");
        self.site.setup.send(get(&path)).await
    }

    /// The owner has a goal of their own, which no gift to a page counts for.
    async fn owner_raises(&self) -> String {
        let site = &self.site;
        let profile = json!({"handle": "moss.maker", "display_name": "Moss"});
        let saved = site.send(&site.owner, "PUT", "/profiles/me", &profile);
        assert_eq!(saved.await.status, StatusCode::CREATED);
        let goal = "0c".repeat(16);
        let own = raise(&goal, "Moss.");
        let set = site.send(&site.owner, "PUT", "/payments/goal", &own);
        worked(&set.await);
        let towards = self.give_towards(&site.reporter, "0d", false, Some(&goal));
        let problem = towards.await.assert_problem(StatusCode::CONFLICT);
        assert_eq!(problem["code"], "goal_ended");
        goal
    }

    /// Nothing counted for that goal.
    async fn owner_raised_nothing(&self) {
        let raised = self.site.own(&self.site.owner, "/payments/goal").await;
        assert_eq!(
            (&raised["total"], &raised["goal"]["raised"]),
            (&json!(0), &json!(0))
        );
    }

    /// The session in which the reporter can pay what they give.
    async fn session(&self, payment: &str) -> CheckoutId {
        self.page(payment, false).await
    }

    async fn page(&self, payment: &str, monthly: bool) -> CheckoutId {
        let reply = self.give(&self.site.reporter, payment, monthly).await;
        assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
        let url = reply.json()["url"].as_str().unwrap().to_owned();
        CheckoutId::new(url.rsplit('/').next().unwrap().to_owned())
    }

    /// They pay the first month of what they give each month.
    async fn begin(&self, payment: &str) -> SubscriptionId {
        self.provider.set_time(self.now);
        let session = self.page(payment, true).await;
        self.pay(&session).await;
        self.renew(0).await;
        self.subscription(&session).await
    }

    /// What repeats since they paid in `session`.
    async fn subscription(&self, session: &CheckoutId) -> SubscriptionId {
        let read = self.provider.read_checkout(session).await.unwrap();
        let CheckoutState::Paid { subscription, .. } = read.state else {
            panic!("{read:?}");
        };
        subscription.unwrap()
    }

    /// What the worker does for monthly support `after` seconds after the start.
    pub(crate) async fn renew(&self, after: i64) {
        self.provider.set_time(self.now + after);
        let now = UnixTime::from_secs((self.now + after).unsigned_abs());
        while monthly_step(&self.worker, &self.service, now)
            .await
            .unwrap()
        {}
    }

    /// The support they began last ends before its next charge, for `cause`.
    async fn is_over(&self, id: &SubscriptionId, after: i64, cause: &str) {
        self.renew(after).await;
        let read = self.monthly().await;
        assert_eq!(
            (&read["state"], &read["end_reason"]),
            (&json!("ended"), &json!("cannot_receive")),
            "{cause}"
        );
        let subscription = self.provider.read_subscription(id).await.unwrap();
        assert_eq!(subscription.state, SubscriptionState::Ended, "{cause}");
    }

    /// The support they began last, as they read it.
    async fn monthly(&self) -> Value {
        let list = self.site.own(&self.site.reporter, "/payments/monthly");
        list.await["supports"][0].clone()
    }

    /// They pay in it, and the hub hears of it.
    pub(crate) async fn pay(&self, session: &CheckoutId) -> ChargeId {
        let charge = self.provider.complete_checkout(session).unwrap();
        let fee = Money::new(50, Currency::Eur);
        self.provider.settle_charge(&charge, fee).unwrap();
        self.hear(WebhookEvent::CheckoutChanged(session.clone()))
            .await;
        charge
    }

    async fn hear(&self, event: WebhookEvent) {
        assert_eq!(self.tell(&event).await, StatusCode::NO_CONTENT);
    }

    async fn tell(&self, event: &WebhookEvent) -> StatusCode {
        let (payload, signature) = self.provider.webhook_payload(event);
        let request = Request::post("/payments/webhook")
            .header("stripe-signature", signature)
            .body(Body::from(payload));
        self.site.setup.send(request.unwrap()).await.status
    }

    /// What the worker does `after` seconds after the start.
    pub(crate) async fn work(&self, after: i64) {
        let (pool, service) = (self.site.setup.state.pool(), &self.service);
        self.provider.set_time(self.now + after);
        let now = UnixTime::from_secs((self.now + after).unsigned_abs());
        while closing_step(&self.state, service, now).await.unwrap() {}
        while part_step(pool, now).await.unwrap() {}
        while transfer_step(pool, service, now).await.unwrap() {}
        while refund_step(pool, service, now).await.unwrap() {}
        while payout_step(pool, service, now).await.unwrap() {}
    }

    /// The ids of the payments in a list of what somebody got.
    async fn received(&self, by: &Device, path: &str) -> Vec<Value> {
        let list = self.site.own(by, path).await["payments"].clone();
        let list = list.as_array().unwrap().iter();
        list.map(|payment| payment["id"].clone()).collect()
    }
}

#[sqlx::test(migrations = false)]
async fn a_kind_of_support_that_the_operator_did_not_open_does_not_begin(pool: PgPool) {
    let (mut till, _, project) = Till::film(pool).await;
    let person = ("recipient", id(&till.site.owner));
    let (to_project, to_org) = (till.to.clone(), ("recipient", id(&till.org)));
    let org = till.of_org(ONBOARDING);
    till.to = person.clone();
    let running = till.begin("01").await;

    till.opens(&[]);
    let (owner, reporter) = (&till.site.owner, &till.site.reporter);
    let split = format!("/payments/projects/{project}/split");
    let read = async |path: &str| till.site.setup.call(owner, "GET", path).await;
    for refused in [
        till.give(reporter, "02", true).await,
        till.set_up(owner, &org, true).await,
        read(&org).await,
        read(&split).await,
    ] {
        let problem = refused.assert_problem(StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(problem["code"], "payments_off");
    }
    let terms = format!("/payments/recipients/{}", person.1);
    let terms = till.site.own(reporter, &terms).await;
    assert_eq!(
        (&terms["can_receive"], &terms["monthly"]),
        (&json!(true), &json!(false))
    );
    till.session("03").await;
    till.renew(MONTH - ONE_DAY).await;
    let last = till.monthly().await;
    assert_eq!(
        last["end_reason"], "not_renewed",
        "the worker asks for no month"
    );
    till.renew(MONTH + ONE_DAY).await;
    let charged = till.provider.charge_month(&running, true);
    assert!(charged.is_err(), "{charged:?}");
    till.site.run_outbox().await;
    let heard = told(&till.site, reporter, NOTIFICATIONS).await;
    let ended = json!({"kind": "monthly_ended", "support": last["id"]});
    assert_eq!(heard, [ended.to_string()], "the giver, and nothing else");

    // One that is set up already gets nothing new, and still reads its state.
    till.opens(&SupportKind::ALL);
    let begun = till.set_up(&till.site.owner, &org, true).await;
    assert_eq!(begun.status, StatusCode::OK);
    till.enable().await;
    till.opens(&[SupportKind::Monthly]);
    for to in [to_project, to_org] {
        till.to = to;
        let refused = till.give(&till.site.reporter, "04", false).await;
        let problem = refused.assert_problem(StatusCode::CONFLICT);
        assert_eq!(problem["code"], "cannot_receive", "{:?}", till.to);
    }
    let read = till.site.own(&till.site.owner, &org).await;
    assert_eq!(read["state"], "enabled");
}

#[sqlx::test(migrations = false)]
async fn only_an_owner_on_a_device_that_is_not_new_sets_an_organisation_up_for_money(pool: PgPool) {
    let till = Till::start(pool).await;
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let onboarding = till.of_org(ONBOARDING);
    let link = till.of_org("/payments/onboarding/link");
    let hide = "DELETE FROM organisations.verified_websites";
    let hidden = sqlx::query(hide).execute(setup.state.pool()).await;
    assert_eq!(hidden.unwrap().rows_affected(), 1);
    let private = till.set_up(owner, &onboarding, true).await;
    let problem = private.assert_problem(StatusCode::CONFLICT);
    assert_eq!(problem["code"], "cannot_receive", "its page is not public");
    verify(setup, &till.org).await;

    // Nobody hears of a login while there is none.
    let login = json!({"kind": "organisation_login_open", "organisation": id(&till.org)});
    let login = [login.to_string()];
    let admin = setup.device().await;
    let member = join(setup, owner, &admin, &path(&till.org), "owner").await;
    let role = async |role| tell(setup, owner, "PUT", &member, &json!({"role": role})).await;
    assert_eq!(role("admin").await.status, StatusCode::OK);
    site.run_outbox().await;
    assert_eq!(told(site, owner, NOTIFICATIONS).await, [""; 0]);
    let [received, payouts] = [RECEIVED, PAYOUTS].map(|list| till.of_org(list));
    for other in [&admin, &site.reporter] {
        not_acting(&till.set_up(other, &onboarding, true).await);
        not_acting(&setup.call(other, "POST", &link).await);
        for path in [&onboarding, &received, &payouts] {
            not_acting(&setup.call(other, "GET", path).await);
        }
    }
    let new = setup.second_device(owner).await;
    for reply in [
        till.set_up(&new, &onboarding, true).await,
        setup.call(&new, "POST", &link).await,
    ] {
        let problem = reply.assert_problem(StatusCode::FORBIDDEN);
        assert_eq!(problem["code"], "device_too_new");
    }
    // Whoever sets up says for whom.
    for (path, may_act) in [(&*onboarding, false), (ONBOARDING, true)] {
        let reply = till.set_up(owner, path, may_act).await;
        reply.assert_problem(StatusCode::BAD_REQUEST);
    }
    assert_eq!(till.provider.list_connected_accounts(0).await.unwrap(), []);

    let done = till.set_up(owner, &onboarding, true).await;
    assert_eq!(done.status, StatusCode::OK, "{:?}", done.body);
    let accounts = till.provider.list_connected_accounts(0).await.unwrap();
    assert!(till.provider.is_organisation(&accounts[0].id));
    let state = async |path: &str| site.own(owner, path).await["state"].clone();
    assert_eq!(state(&onboarding).await, "pending");
    assert_eq!(state(ONBOARDING).await, Value::Null, "their own");
    let again = setup.call(owner, "POST", &link).await;
    assert_eq!(again.status, StatusCode::OK, "{:?}", again.body);

    // They do once an owner is removed or deletes their account.
    assert_eq!(role("owner").await.status, StatusCode::OK);
    let removed = setup.call(owner, "DELETE", &member).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);
    site.run_outbox().await;
    assert_eq!(told(site, owner, NOTIFICATIONS).await, login);
    let statement = "\"kind\":\"organisation_statement\"";
    assert!(site.export(owner).await.contains(statement));
    let partner = setup.device().await;
    join(setup, owner, &partner, &path(&till.org), "owner").await;
    site.delete_account(owner).await;
    site.run_outbox().await;
    let named = "SELECT count(*) FROM payments.payees WHERE stated_by IS NOT NULL";
    let named: i64 = sqlx::query_scalar(named)
        .fetch_one(setup.state.pool())
        .await
        .unwrap();
    assert_eq!(named, 0);
    assert_eq!(site.own(&partner, &onboarding).await["state"], "pending");
    assert_eq!(told(site, &partner, NOTIFICATIONS).await, login);
}

#[sqlx::test(migrations = false)]
async fn whoever_owns_an_organisation_now_reads_its_money_and_hears_of_its_bank(pool: PgPool) {
    let (till, account) = Till::open(pool).await;
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let reads = till.of_org(RECEIVED);
    for monthly in [false, true] {
        let refused = till.give(owner, "0a", monthly).await;
        let problem = refused.assert_problem(StatusCode::CONFLICT);
        assert_eq!(problem["code"], "cannot_receive", "monthly: {monthly}");
    }
    let recipient = format!("/payments/recipients/{}", id(&till.org));
    for (by, can_receive) in [(owner, false), (&site.reporter, true)] {
        assert_eq!(site.own(by, &recipient).await["can_receive"], can_receive);
    }
    till.pay(&till.session("01").await).await;
    let paid = [json!("01".repeat(16))];
    assert_eq!(till.received(owner, &reads).await, paid);
    assert_eq!(till.received(owner, RECEIVED).await, [Value::Null; 0]);
    let years = till.of_org("/payments/received/years");
    let year = &site.own(owner, &years).await["years"][0];
    assert_eq!(year["total"]["received"], 3000, "{year}");

    // They hand the organisation over, which keeps its money.
    let next = setup.device().await;
    let members = join(setup, owner, &next, &path(&till.org), "owner").await;
    let own = members.replace(&id(&next), &id(owner));
    let lowered = tell(setup, owner, "PUT", &own, &json!({"role": "admin"})).await;
    assert_eq!(lowered.status, StatusCode::OK, "{:?}", lowered.body);
    site.run_outbox().await;
    not_acting(&setup.call(owner, "GET", &reads).await);
    assert_eq!(till.received(&next, &reads).await, paid);
    let login = json!({"kind": "organisation_login_open", "organisation": id(&till.org)});
    assert!(
        told(site, &next, NOTIFICATIONS)
            .await
            .contains(&login.to_string())
    );

    // The hub finds the bank with its first look, and then 14 days pass.
    till.work(8 * ONE_DAY).await;
    let waits = site.own(&next, &till.of_org(PAYOUTS)).await;
    assert_eq!(waits["next"]["wait"], "new_bank", "{waits}");
    till.work(22 * ONE_DAY).await;
    let payouts = site.own(&next, &till.of_org(PAYOUTS)).await["payouts"].clone();
    assert_eq!(payouts[0]["amount"], 2950, "{payouts}");
    let bank = BalanceOwner::Connected(account);
    let payout = till
        .provider
        .list_payouts(&bank, 0)
        .await
        .unwrap()
        .remove(0);
    let failed = till.provider.move_payout(&payout.id, PayoutStatus::Failed);
    failed.unwrap();
    till.work(23 * ONE_DAY).await;
    site.run_outbox().await;
    let money = [
        "organisation_payout_bank_changed",
        "organisation_payout_failed",
    ];
    let money = money.map(|kind| json!({"kind": kind, "organisation": id(&till.org)}).to_string());
    let reads = told(site, &next, NOTIFICATIONS).await;
    assert!(money.iter().all(|about| reads.contains(about)), "{reads:?}");
    let editors = till.of_org(NOTIFICATIONS);
    for list in [NOTIFICATIONS, &editors] {
        let told = told(site, owner, list).await;
        assert!(
            told.iter().all(|about| !about.contains("payout_")),
            "{told:?}"
        );
    }
    // Who hands it over later reads of it no more.
    tell(setup, &next, "PUT", &own, &json!({"role": "owner"})).await;
    tell(setup, &next, "PUT", &members, &json!({"role": "editor"})).await;
    let reads = told(site, &next, NOTIFICATIONS).await;
    assert!(
        money.iter().all(|about| !reads.contains(about)),
        "{reads:?}"
    );
    not_acting(&setup.call(&next, "GET", &years).await);
}

/// A goal over 100.00 euros that others see, as the body that sets it.
fn raise(id: &str, words: &str) -> Value {
    json!({"total_public": true, "goal": {
        "id": id, "amount": 10_000, "words": words, "public": true,
    }})
}

#[sqlx::test(migrations = false)]
async fn the_owners_of_an_organisation_raise_money_for_it_and_read_it_to_the_cent(pool: PgPool) {
    let (till, _) = Till::open(pool.clone()).await;
    worked(&till.set_up(&till.site.owner, ONBOARDING, false).await);
    till.enable().await;
    till.owner_raises().await;
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let (path_of, org) = (till.of_org("/payments/goal"), id(&till.org));
    let admin = setup.device().await;
    let member = join(setup, owner, &admin, &path(&till.org), "admin").await;
    let goal = "0e".repeat(16);
    let studio = raise(&goal, "A new studio.");
    for other in [&admin, &site.reporter] {
        not_acting(&tell(setup, other, "PUT", &path_of, &studio).await);
        not_acting(&setup.call(other, "GET", &path_of).await);
    }
    let empty = raise(&goal, " ");
    let refused = tell(setup, owner, "PUT", &path_of, &empty).await;
    let problem = refused.assert_problem(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(problem["code"], "goal_words_invalid");
    // Two owners, or one on two devices, save at the same moment.
    let save = || tell(setup, owner, "PUT", &path_of, &studio);
    let (one, two, three, four) = tokio::join!(save(), save(), save(), save());
    for saved in [one, two, three, four] {
        worked(&saved);
    }
    // Who publishes for the organisation shares its row. The end of a role
    // waits for that, and a save that shared the row too would wait for both.
    // Whoever stopped owning it meanwhile saves nothing.
    let role = async |role| tell(setup, owner, "PUT", &member, &json!({"role": role})).await;
    worked(&role("owner").await);
    let mut publishes = pool.begin().await.unwrap();
    let share = "SELECT 1 FROM organisations.organisations FOR SHARE";
    sqlx::query(share).execute(&mut *publishes).await.unwrap();
    let saves = async {
        lock_waiters(&pool, 1).await;
        tell(setup, &admin, "PUT", &path_of, &raise(&goal, "Mine.")).await
    };
    let ends = async {
        lock_waiters(&pool, 2).await;
        publishes.commit().await.unwrap();
    };
    let (ended, saved, ()) = tokio::join!(role("editor"), saves, ends);
    worked(&ended);
    not_acting(&saved);

    till.arrives("01", Some(&goal)).await;
    till.arrives("02", None).await;
    let shown = json!({"total_at_least": 5000, "goal": {
        "id": goal, "amount": 10_000, "words": "A new studio.", "percent": 30,
    }});
    assert_eq!(till.raised(&org).await.json(), shown);
    let own = site.own(owner, &path_of).await;
    assert_eq!(
        (&own["goal"]["raised"], &own["total"], &own["shown"]),
        (&json!(3000), &json!(6000), &shown)
    );
    till.owner_raised_nothing().await;
    let export = setup.export_for(owner, Some(till.org.account)).await.1;
    let export = String::from_utf8(export.unwrap()).unwrap();
    for part in [r#""goal":"A new studio.""#, r#""goals":[{"amount":10000,"#] {
        assert!(export.contains(part), "{export}");
    }
    let mine = site.export(owner).await;
    assert!(mine.contains(r#""goal":"A new studio.""#), "{mine}");

    // A report of the page is about the goal too, and with the page it is gone.
    let named = json!({"organisation_id": org});
    let content = json!({"kind": "organisation", "author": null, "organisation_id": org});
    let page = site.case_of(named.clone(), content.clone()).await;
    let read = format!("/moderation/cases/{page}/organisation");
    let read = site.staff("GET", &read, None).await;
    assert_eq!(read["reported"]["goal"], "A new studio.");
    let nothing = till.raised(&"0f".repeat(16)).await;
    let nothing = nothing.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(nothing["code"], "nothing_shown");
    assert_eq!(site.decide(&page, removed()).await["withheld"], true);
    let gone = till.raised(&org).await;
    assert_eq!(gone.assert_problem(StatusCode::NOT_FOUND), nothing);
    run(
        &pool,
        "UPDATE organisations.organisations SET removed_by = '{}'",
    )
    .await;
    run(&pool, "DELETE FROM organisations.verified_websites").await;
    let hidden = till.raised(&org).await;
    assert_eq!(hidden.assert_problem(StatusCode::NOT_FOUND), nothing);
    verify(setup, &till.org).await;
    assert_eq!(till.raised(&org).await.json(), shown);

    // Nobody else knows of a goal that its owners hide, and neither do staff.
    let hide = json!({"total_public": false,
                      "goal": {"id": goal, "amount": 10_000, "public": false}});
    worked(&tell(setup, owner, "PUT", &path_of, &hide).await);
    let page = site.case_of(named, content).await;
    let read = format!("/moderation/cases/{page}/organisation");
    let read = site.staff("GET", &read, None).await;
    assert_eq!(read["reported"]["name"], read["now"]["name"]);
    assert_eq!(read["reported"]["goal"], Value::Null);
}

/// The bar moves once for a gift, whoever of the project gets a part of it, and
/// the goal goes on with the project whoever owns it.
#[sqlx::test(migrations = false)]
async fn a_goal_of_a_project_counts_each_gift_whole_and_stays_with_the_project(pool: PgPool) {
    let (till, [heir, late], project) = Till::film(pool.clone()).await;
    till.owner_raises().await;
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let path_of = format!("/payments/projects/{project}/goal");
    let goal = "0e".repeat(16);
    let mural = raise(&goal, "A mural.");
    let set = async |by: &Device, body: &Value| tell(setup, by, "PUT", &path_of, body).await;
    let refused = set(&heir, &mural).await;
    let problem = refused.assert_problem(StatusCode::FORBIDDEN);
    assert_eq!(problem["code"], "not_the_owner");
    for reply in [
        set(&site.reporter, &mural).await,
        setup.call(&site.reporter, "GET", &path_of).await,
    ] {
        let problem = reply.assert_problem(StatusCode::NOT_FOUND);
        assert_eq!(problem["code"], "project_not_found");
    }
    let silent = json!({"goal": null, "total_public": false});
    assert_eq!(set(owner, &silent).await.json()["total_public"], false);
    worked(&set(owner, &mural).await);

    // One member can receive nothing, so their part waits.
    let account = "SELECT connected_account FROM payments.payees WHERE account = $1";
    let account = sqlx::query_scalar(account).bind(&heir.account.as_bytes()[..]);
    let account = ConnectedAccountId::new(account.fetch_one(&pool).await.unwrap());
    let becomes = async |status: AccountStatus| {
        till.provider.set_account_status(&account, status).unwrap();
        till.hear(WebhookEvent::AccountChanged(account.clone()))
            .await;
    };
    becomes(AccountStatus::Disabled).await;
    let first = till.arrives("01", Some(&goal)).await;
    let waiting = "SELECT count(*) FROM payments.transfer_intents WHERE state = 'scheduled'";
    let waiting: i64 = sqlx::query_scalar(waiting).fetch_one(&pool).await.unwrap();
    assert_eq!(waiting, 1, "the member's part did not leave");
    let bar = async || {
        let shown = till.raised(&project).await.json();
        json!([shown["goal"]["percent"], shown["total_at_least"]])
    };
    let sums = async |by: &Device| {
        let own = site.own(by, &path_of).await;
        json!([own["goal"]["raised"], own["total"]])
    };
    assert_eq!(bar().await, json!([30, 2000]));
    for member in [owner, &heir, &late] {
        assert_eq!(sums(member).await, json!([3000, 3000]));
    }
    till.owner_raised_nothing().await;

    // What went back comes off once, also when that part never left.
    let dispute = till.provider.open_dispute(&first, 1000, 1500).unwrap();
    let lost = DisputeStatus::Lost;
    till.provider.end_dispute(&dispute, lost).unwrap();
    till.hear(WebhookEvent::DisputeChanged(dispute)).await;
    let second = till.arrives("02", Some(&goal)).await;
    assert_eq!(sums(&late).await, json!([5000, 5000]));
    let refund = till.provider.create_refund(&second, "refund").await;
    till.hear(WebhookEvent::RefundChanged(refund.unwrap().id))
        .await;
    assert_eq!(sums(&late).await, json!([2000, 2000]));
    assert_eq!(bar().await, json!([60, 5000]), "as of the last midnight");

    // Another split changes nothing, and neither does another owner, who sets
    // it from now on. Whoever leaves reads no sum any more.
    becomes(AccountStatus::Enabled).await;
    let split = format!("/payments/projects/{project}/split");
    let all = json!({"fund": 1, "shares": [], "hidden": true});
    worked(&tell(setup, owner, "PUT", &split, &all).await);
    let member = format!("/projects/{project}/members/{}", id(&heir));
    worked(&tell(setup, owner, "PUT", &member, &json!({"role": "owner"})).await);
    assert_eq!(bar().await, json!([60, 5000]));
    let refused = set(owner, &mural).await;
    let problem = refused.assert_problem(StatusCode::FORBIDDEN);
    assert_eq!(problem["code"], "not_the_owner");
    assert_eq!(sums(owner).await, json!([2000, 2000]));
    worked(
        &setup
            .call(owner, "POST", &format!("/projects/{project}/leave"))
            .await,
    );
    let left = setup.call(owner, "GET", &path_of).await;
    let problem = left.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(problem["code"], "project_not_found");
    let export = site.export(owner).await;
    assert!(export.contains(r#""kind":"project_goal""#), "{export}");
    assert!(!export.contains("A mural."), "{export}");
    let export = site.export(&heir).await;
    assert!(export.contains(r#""goal":"A mural.""#), "{export}");
    let export = site.export(&late).await;
    assert!(!export.contains("A mural."), "{export}");
    worked(&set(&heir, &raise(&goal, "A larger mural.")).await);

    // An archived project shows no goal and gets no new one. Its members read on.
    worked(
        &setup
            .call(&heir, "POST", &format!("/projects/{project}/archive"))
            .await,
    );
    let gone = till.raised(&project).await;
    let problem = gone.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(problem["code"], "nothing_shown");
    assert_eq!(sums(&late).await, json!([2000, 2000]));
    worked(&set(&heir, &json!({"goal": null, "total_public": true})).await);
    for (new, code) in [
        (&goal, "cannot_receive"),
        (&"0f".repeat(16), "cannot_receive"),
    ] {
        let refused = set(&heir, &raise(new, "A mural.")).await;
        let problem = refused.assert_problem(StatusCode::CONFLICT);
        assert_eq!(problem["code"], code);
    }

    // The goal forgets who set it together with their account.
    worked(&setup.send(setup.deletion(owner)).await);
    site.run_outbox().await;
    let named = "SELECT count(*) FROM payments.goals WHERE set_by IS NOT NULL";
    let named: i64 = sqlx::query_scalar(named).fetch_one(&pool).await.unwrap();
    assert_eq!(named, 0);
}

/// An organisation in a project reads what it gets of the money. What all of it
/// comes to is for the persons in it, and for the organisation once it owns it.
#[sqlx::test(migrations = false)]
async fn an_organisation_reads_the_sums_of_a_project_only_while_it_owns_it(pool: PgPool) {
    let (till, _, project) = Till::film(pool.clone()).await;
    takes_a_share(&till, &project).await;
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let mine = format!("/payments/projects/{project}/goal");
    let theirs = till.of_org(&mine);
    let goal = "0e".repeat(16);
    worked(&tell(setup, owner, "PUT", &mine, &raise(&goal, "A mural.")).await);
    let read = setup.call(owner, "GET", &theirs).await;
    let problem = read.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(problem["code"], "project_not_found");
    let member = |who: &Device| format!("/projects/{project}/members/{}", id(who));
    let as_owner = json!({"role": "owner"});
    worked(&tell(setup, owner, "PUT", &member(&till.org), &as_owner).await);
    assert_eq!(site.own(owner, &theirs).await["goal"]["id"], goal);
    let shown = till.raised(&project).await.json();
    assert_eq!(shown["goal"]["words"], "A mural.");
    worked(&tell(setup, owner, "PUT", &theirs, &raise(&goal, "Two murals.")).await);

    // The last member takes the project with them, and its goal ends.
    run(&pool, "DELETE FROM projects.members WHERE member_kind = 0").await;
    for route in ["archive", "leave"] {
        let path = till.of_org(&format!("/projects/{project}/{route}"));
        worked(&setup.call(owner, "POST", &path).await);
    }
    site.run_outbox().await;
    let kept = "SELECT (SELECT count(*) FROM payments.goals WHERE ended_at IS NULL), \
                       (SELECT count(*) FROM payments.project_totals)";
    let kept: (i64, i64) = sqlx::query_as(kept).fetch_one(&pool).await.unwrap();
    assert_eq!(kept, (0, 0));
}

#[sqlx::test(migrations = false)]
async fn an_organisation_without_a_public_page_gets_only_what_was_paid(pool: PgPool) {
    let (till, _) = Till::open(pool.clone()).await;
    let site = &till.site;
    let paid = till.pay(&till.session("01").await).await;
    let open = till.session("02").await;
    let refused = async |payment: &str| {
        let refused = till.give(&site.reporter, payment, false).await;
        let problem = refused.assert_problem(StatusCode::CONFLICT);
        assert_eq!(problem["code"], "cannot_receive");
        let recipient = format!("/payments/recipients/{}", id(&till.org));
        let read = site.own(&site.reporter, &recipient).await;
        assert_eq!(read["can_receive"], false);
    };
    let run = async |sql: &'static str| run(&pool, sql).await;
    run("DELETE FROM organisations.verified_websites").await;
    refused("03").await;
    verify(&site.setup, &till.org).await;
    // Nor does it once a moderator closed the account of each owner.
    run(
        "INSERT INTO identity.suspensions SELECT account, account, NULL FROM organisations.members",
    )
    .await;
    refused("03").await;
    run("DELETE FROM identity.suspensions").await;

    let named = json!({"organisation_id": id(&till.org)});
    let content = json!({"kind": "organisation", "author": null, "organisation_id": id(&till.org)});
    let page = site.case_of(named, content).await;
    assert_eq!(site.decide(&page, removed()).await["withheld"], true);
    refused("03").await;
    site.run_outbox().await;
    till.work(0).await;
    let session = till.provider.read_checkout(&open).await.unwrap();
    assert_eq!(session.state, CheckoutState::Expired);
    till.work(8 * ONE_DAY).await;
    let list = till.of_org(RECEIVED);
    let list = site.own(&site.owner, &list).await["payments"].clone();
    assert_eq!(list[0]["state"], "transferred", "{list}");
    assert_eq!(till.provider.list_refunds(0).await.unwrap(), []);

    // Its end gives back what is not due.
    till.provider.set_time(till.now);
    run("UPDATE organisations.organisations SET removed_by = '{}'").await;
    let late = till.pay(&till.session("04").await).await;
    let closed = site
        .setup
        .call(&site.owner, "DELETE", &path(&till.org))
        .await;
    assert_eq!(closed.status, StatusCode::NO_CONTENT, "{:?}", closed.body);
    site.run_outbox().await;
    till.work(9 * ONE_DAY).await;
    let refunds = till.provider.list_refunds(0).await.unwrap();
    let refunds: Vec<_> = refunds.into_iter().map(|refund| refund.charge_id).collect();
    assert_eq!(refunds, [late]);
    assert_ne!(paid, refunds[0]);
}

/// Whoever reads how the money is divided reads what the owner says of the
/// fund. Without a purpose nobody begins to give while the fund gets a share,
/// and the month that somebody gives already goes on.
#[sqlx::test(migrations = false)]
async fn a_project_says_what_its_fund_is_for_before_somebody_gives(pool: PgPool) {
    let (till, [member, _], project) = Till::film(pool).await;
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let fund = format!("/projects/{project}/fund");
    let split = format!("/payments/projects/{project}/split");
    let terms = format!("/payments/projects/{project}/terms");
    let entry = json!({"spent_on": "2026-05-31", "amount": 4200, "words": "Two brushes"});
    let path = format!("{fund}/entries/{}", "0b".repeat(16));
    let added = tell(setup, owner, "PUT", &path, &entry).await;
    let record = json!({"purpose": "Paint and brushes.", "entries": [
        {"id": "0b".repeat(16), "spent_on": "2026-05-31", "amount": 4200, "words": "Two brushes"},
    ]});
    assert_eq!(added.json(), record);
    let read = site.own(&site.reporter, &terms).await;
    assert_eq!(read["split"]["fund_record"], record);
    assert_eq!(site.own(&member, &split).await["fund_record"], record);

    let monthly = till.begin("01").await;
    // As it is for a project that is older than the question.
    let unsaid = "UPDATE projects.projects SET fund_purpose = ''";
    run(setup.state.pool(), unsaid).await;
    assert_eq!(site.own(&member, &split).await["purpose_missing"], true);
    assert_eq!(site.own(&site.reporter, &terms).await["can_receive"], false);
    let refused = till.give(&site.reporter, "02", false).await;
    let problem = refused.assert_problem(StatusCode::CONFLICT);
    assert_eq!(problem["code"], "cannot_receive");
    till.renew(MONTH - ONE_DAY).await;
    let subscription = till.provider.read_subscription(&monthly).await.unwrap();
    assert_eq!(subscription.state, SubscriptionState::Active);

    // A split that leaves the fund only the cents of rounding needs no purpose.
    let all = json!({"fund": 0, "shares": [{"member": id(&member), "share": 30}], "hidden": false});
    let waits = tell(setup, owner, "PUT", &split, &all).await;
    assert_eq!(waits.json()["purpose_missing"], true, "not accepted yet");
    let share = json!({"share": 30, "of": 30});
    let accepted = tell(
        setup,
        &member,
        "POST",
        &format!("{split}/acceptance"),
        &share,
    )
    .await;
    assert_eq!(accepted.json()["purpose_missing"], false);
    till.provider.set_time(till.now);
    till.session("03").await;

    let hidden = json!({"fund": 50, "shares": [], "hidden": true});
    tell(setup, owner, "PUT", &split, &hidden).await;
    let said = json!({"purpose": "Paint.", "replaces": ""});
    tell(setup, owner, "PUT", &fund, &said).await;
    let read = site.own(&site.reporter, &terms).await;
    assert_eq!(
        (&read["can_receive"], &read["split"]),
        (&json!(true), &Value::Null)
    );
}

#[sqlx::test(migrations = false)]
async fn the_owners_of_an_organisation_divide_the_money_of_its_project(pool: PgPool) {
    let (mut till, _) = Till::open(pool.clone()).await;
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let (admin, member) = (setup.device().await, setup.device().await);
    join(setup, owner, &admin, &path(&till.org), "admin").await;
    let editor = setup.device().await;
    join(setup, owner, &editor, &path(&till.org), "editor").await;
    let new = json!({"name": "Moss Film", "creation_key": "02".repeat(16)});
    let made = tell(setup, owner, "POST", &till.of_org("/projects"), &new).await;
    let project = made.json()["id"].as_str().unwrap().to_owned();
    join_project(
        setup,
        owner,
        &till.org,
        &member,
        &format!("/projects/{project}"),
    )
    .await;

    let split = format!("/payments/projects/{project}/split");
    let (theirs, accept) = (
        till.of_org(&split),
        till.of_org(&format!("{split}/acceptance")),
    );
    let declared = json!({"fund": 10, "hidden": false, "shares": [
        {"member": id(&till.org), "share": 20}, {"member": id(&member), "share": 10},
    ]});
    let share = json!({"share": 20, "of": 40});
    let new = setup.second_device(owner).await;
    for (method, at, body) in [("PUT", &theirs, &declared), ("POST", &accept, &share)] {
        for other in [&admin, &editor, &member] {
            not_acting(&tell(setup, other, method, at, body).await);
        }
        refused(
            &tell(setup, &new, method, at, body).await,
            403,
            "device_too_new",
        );
    }
    for other in [&admin, &editor] {
        not_acting(&setup.call(other, "GET", &theirs).await);
    }
    // In their own name the owner is in no such project.
    let own = tell(setup, owner, "PUT", &split, &declared).await;
    refused(&own, 404, "project_not_found");

    worked(&tell(setup, owner, "PUT", &theirs, &declared).await);
    let accepted = tell(setup, owner, "POST", &accept, &share).await;
    let shares = json!([
        {"member": id(&till.org), "share": 20, "accepted": true},
        {"member": id(&member), "share": 10, "accepted": false},
    ]);
    assert_eq!(accepted.json()["shares"], shares);
    for (by, at) in [(owner, &theirs), (&member, &split)] {
        assert_eq!(site.own(by, at).await["shares"], shares);
    }

    // It takes money while it could take a gift to the organisation.
    let said = json!({"purpose": "Paint.", "replaces": ""});
    let fund = till.of_org(&format!("/projects/{project}/fund"));
    worked(&tell(setup, owner, "PUT", &fund, &said).await);
    run(&pool, "UPDATE projects.projects SET public_at = now()").await;
    till.to = ("project", project.clone());
    till.now += 60;
    let terms = format!("/payments/projects/{project}/terms");
    let site = &till.site;
    let read = site.own(&site.reporter, &terms).await;
    assert_eq!(read["split"]["shares"][0]["member"], json!(id(&till.org)));
    let own = site.own(&site.owner, &terms).await;
    assert_eq!(own["can_receive"], false, "a gift to themself");
    refused(
        &till.give(&site.owner, "0a", false).await,
        409,
        "cannot_receive",
    );
    // Who works for it without owning it gets nothing of the money.
    let theirs = site.own(&admin, &terms).await;
    assert_eq!(theirs["can_receive"], true);
    run(&pool, PAGES_DOWN).await;
    refused(
        &till.give(&site.reporter, "0a", false).await,
        409,
        "cannot_receive",
    );
    run(&pool, PAGES_UP).await;

    // Its share and the fund with what nobody accepted are the organisation's.
    till.provider.set_time(till.now);
    let charge = till.pay(&till.session("01").await).await;
    till.work(8 * ONE_DAY).await;
    let received = site.own(&site.owner, &till.of_org(RECEIVED)).await;
    let payment = &received["payments"][0];
    assert_eq!(
        (&payment["share"], &payment["fund"]),
        (&json!(1475), &json!(1475)),
        "{received}"
    );
    // The transfer can fall into the year after the charge.
    let years = till.of_org("/payments/received/years");
    let years = site.own(&site.owner, &years).await["years"].clone();
    let years = years.as_array().unwrap();
    for sum in ["received", "transferred"] {
        let of = |year: &Value| year["total"][sum].as_i64().unwrap();
        assert_eq!(years.iter().map(of).sum::<i64>(), 2950, "{years:?}");
    }
    let (_, export) = site
        .setup
        .export_for(&site.owner, Some(till.org.account))
        .await;
    let export = String::from_utf8(export.unwrap()).unwrap();
    for part in years.iter().chain([payment]) {
        assert!(export.contains(&part.to_string()), "{export}");
    }
    // Its editors read none of it, also not when it goes back.
    let refund = till.provider.create_refund(&charge, "key").await;
    let refund = WebhookEvent::RefundChanged(refund.unwrap().id);
    till.hear(refund).await;
    site.run_outbox().await;
    let news = told(site, &editor, &till.of_org(NOTIFICATIONS)).await;
    assert!(
        !news.iter().any(|about| about.contains("support")),
        "{news:?}"
    );
    let list = format!("/payments/supporters/{project}");
    let shown = json!({"shown": true});
    refused(
        &site.send(&admin, "PUT", &list, &shown).await,
        403,
        "not_the_owner",
    );
    worked(&site.send(&site.owner, "PUT", &list, &shown).await);

    till.opens(&[SupportKind::Projects]);
    let closed = till.site.own(&till.site.reporter, &terms).await;
    assert_eq!(closed["can_receive"], false, "not open for organisations");
}

/// [`Till::film`] sets up, divides and accepts on the devices that created the
/// accounts, which are never new.
#[sqlx::test(migrations = false)]
async fn a_new_device_of_a_person_does_not_decide_where_money_goes(pool: PgPool) {
    let (till, [member, _], project) = Till::film(pool).await;
    let (setup, owner) = (&till.site.setup, &till.site.owner);
    let owners = setup.second_device(owner).await;
    let members = setup.second_device(&member).await;
    let split = format!("/payments/projects/{project}/split");
    let accept = format!("{split}/acceptance");
    let share = json!({"share": 30, "of": 100});
    let all = json!({"fund": 0, "shares": [{"member": id(owner), "share": 1}], "hidden": false});
    let link = "/payments/onboarding/link";
    let replies = [
        till.set_up(&owners, ONBOARDING, false).await,
        setup.call(&owners, "POST", link).await,
        tell(setup, &members, "POST", &accept, &share).await,
        tell(setup, &owners, "PUT", &split, &all).await,
    ];
    let codes = replies.map(|reply| reply.json()["code"].clone());
    assert_eq!(codes, ["device_too_new"; 4].map(Value::from));
}

/// The share of whoever is removed goes to the fund, which is the owner's.
#[sqlx::test(migrations = false)]
async fn a_new_device_removes_only_a_member_who_accepted_no_share(pool: PgPool) {
    let (till, [accepted, offered], project) = Till::film(pool).await;
    let (setup, owner) = (&till.site.setup, &till.site.owner);
    let new = setup.second_device(owner).await;
    let remove = async |by, member| {
        let path = format!("/projects/{project}/members/{}", id(member));
        setup.call(by, "DELETE", &path).await
    };
    refused(&remove(&new, &accepted).await, 403, "device_too_new");
    worked(&remove(&new, &offered).await);
    worked(&remove(owner, &accepted).await);
}

/// Whom an organisation names for a project acts for it there, but not for its
/// money, of which nothing is theirs.
#[sqlx::test(migrations = false)]
async fn who_is_named_for_a_project_reads_none_of_its_money_and_can_give(pool: PgPool) {
    let (till, _, project) = Till::film(pool).await;
    takes_a_share(&till, &project).await;
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let named = setup.device().await;
    join(setup, owner, &named, &path(&till.org), "editor").await;
    let at = till.of_org(&format!("/projects/{project}/named/{}", id(&named)));
    worked(&setup.call(owner, "PUT", &at).await);
    let page = till.of_org(&format!("/projects/{project}"));
    assert_eq!(site.own(&named, &page).await["name"], "Moss Film");
    till.pay(&till.session("01").await).await;

    let split = format!("/payments/projects/{project}/split");
    let share = json!({"share": 20, "of": 100});
    let accept = till.of_org(&format!("{split}/acceptance"));
    not_acting(&tell(setup, &named, "POST", &accept, &share).await);
    let said = json!({"purpose": "Tea.", "replaces": "Paint and brushes."});
    let fund = till.of_org(&format!("/projects/{project}/fund"));
    not_acting(&tell(setup, &named, "PUT", &fund, &said).await);
    for money in [&split, RECEIVED] {
        not_acting(&setup.call(&named, "GET", &till.of_org(money)).await);
    }
    // In their own name they are in no such project.
    for money in [&split, &format!("/payments/projects/{project}/received")] {
        let read = setup.call(&named, "GET", money).await;
        refused(&read, 404, "project_not_found");
    }
    worked(&till.give(&named, "02", false).await);
}

#[sqlx::test(migrations = false)]
async fn a_supporter_reads_no_name_of_a_member_without_a_public_page(pool: PgPool) {
    let (till, _, project) = Till::film(pool.clone()).await;
    takes_a_share(&till, &project).await;
    let site = &till.site;
    let terms = format!("/payments/projects/{project}/terms");
    for (pages, member) in [(PAGES_DOWN, Value::Null), (PAGES_UP, json!(id(&till.org)))] {
        run(&pool, pages).await;
        let read = site.own(&site.reporter, &terms).await;
        assert_eq!(
            read["split"]["shares"],
            json!([{"member": member, "share": 20}])
        );
    }

    // Nor does what they or staff read of the payment name it.
    till.pay(&till.session("01").await).await;
    till.work(8 * ONE_DAY).await;
    let gave = site.own(&site.reporter, "/payments/support").await;
    assert_eq!(gave["payments"][0]["project"], json!(project));
    let case = format!("/payments/cases/{}", "01".repeat(16));
    let case = site.staff("GET", &case, None).await;
    let export = site.export(&site.reporter).await;
    for read in [gave.to_string(), case.to_string(), export] {
        assert!(!read.contains(&id(&till.org)), "{read}");
    }
}

/// `org` takes part in the project of [`Till::film`] as an admin, can receive
/// money, and accepts 20 of 100 shares beside a fund with 80.
async fn takes_a_share(till: &Till, project: &str) {
    let (setup, owner) = (&till.site.setup, &till.site.owner);
    worked(&till.set_up(owner, &till.of_org(ONBOARDING), true).await);
    till.enable().await;
    let at = format!("/projects/{project}");
    let place = invited(setup, owner, &till.org, &at, "admin").await;
    let accept = till.of_org(&format!("{place}/accept"));
    worked(&setup.call(owner, "POST", &accept).await);
    let split = format!("/payments/projects/{project}/split");
    let shares = json!([{"member": id(&till.org), "share": 20}]);
    let body = json!({"fund": 80, "shares": shares, "hidden": false});
    worked(&tell(setup, owner, "PUT", &split, &body).await);
    let accept = till.of_org(&format!("{split}/acceptance"));
    let share = json!({"share": 20, "of": 100});
    worked(&tell(setup, owner, "POST", &accept, &share).await);
}

#[sqlx::test(migrations = false)]
async fn a_member_is_told_of_a_share_that_waits_until_they_answer_or_leave(pool: PgPool) {
    let (till, members, project) = Till::film(pool).await;
    let [first, second] = &members;
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let about = json!({"kind": "share_offered", "project": project});
    let hear = async |by: &Device| {
        site.run_outbox().await;
        let told = told(site, by, NOTIFICATIONS).await;
        told.contains(&about.to_string())
    };
    let split = format!("/payments/projects/{project}/split");
    let declare = async |shares: Value| {
        let body = json!({"fund": 50, "shares": shares, "hidden": false});
        worked(&tell(setup, owner, "PUT", &split, &body).await);
    };
    let share = |member: &Device, share: u8| json!({"member": id(member), "share": share});
    // The first accepted theirs, and the owner has none.
    let heard = [hear(first).await, hear(second).await, hear(owner).await];
    assert_eq!(heard, [false, true, false]);
    let newest = async |by: &Device| site.own(by, NOTIFICATIONS).await["notifications"][0].clone();
    // The outbox has whole seconds of the system, in which nothing may move.
    let age = async || {
        let earlier = "UPDATE notifications.notifications SET made_at = 0";
        sqlx::query(earlier)
            .execute(setup.state.pool())
            .await
            .unwrap();
    };
    let of_second = newest(second).await;

    // Another part of the whole needs another yes. The owner knows of their own.
    declare(json!([share(first, 10), share(owner, 40)])).await;
    let heard = [hear(first).await, hear(second).await, hear(owner).await];
    assert_eq!(heard, [true, false, false]);
    let of_first = newest(first).await;
    age().await;
    declare(json!([share(first, 20), share(owner, 30)])).await;
    assert!(hear(first).await);
    assert_eq!(newest(first).await["id"], of_first["id"]);
    let accept = json!({"share": 20, "of": 100});
    let acceptance = format!("{split}/acceptance");
    worked(&tell(setup, first, "POST", &acceptance, &accept).await);
    assert!(!hear(first).await);
    // Whoever left and came back is asked again, and once.
    let leave = format!("/projects/{project}/leave");
    worked(&setup.call(first, "POST", &leave).await);
    join(
        setup,
        owner,
        first,
        &format!("/projects/{project}"),
        "admin",
    )
    .await;
    let later =
        "UPDATE projects.members SET joined_at = now() + interval '1 minute' WHERE member = $1";
    let first_id = &first.account.as_bytes()[..];
    let moved = sqlx::query(later).bind(first_id);
    let moved = moved.execute(setup.state.pool()).await.unwrap();
    assert_eq!(moved.rows_affected(), 1);
    assert!(hear(first).await);
    let again = newest(first).await;
    declare(json!([share(first, 20), share(owner, 30)])).await;
    assert!(hear(first).await);
    assert_eq!(newest(first).await["id"], again["id"]);

    declare(json!([share(second, 50)])).await;
    assert!(hear(second).await);
    assert_ne!(newest(second).await["id"], of_second["id"]);
    worked(&setup.call(second, "POST", &leave).await);
    assert!(!hear(second).await);

    // Of an organisation only the owners read it, whose money it is.
    let (partner, admin) = (setup.device().await, setup.device().await);
    join(setup, owner, &partner, &path(&till.org), "owner").await;
    join(setup, owner, &admin, &path(&till.org), "admin").await;
    let place = invited(
        setup,
        owner,
        &till.org,
        &format!("/projects/{project}"),
        "admin",
    )
    .await;
    worked(
        &setup
            .call(owner, "POST", &till.of_org(&format!("{place}/accept")))
            .await,
    );
    declare(json!([share(&till.org, 50)])).await;
    site.run_outbox().await;
    assert!(hears(site, &partner, &till.org, &about).await);
    assert!(!hears(site, &admin, &till.org, &about).await);
    assert!(!hear(&partner).await);
}

/// Each month is charged on, and what is on its way at a hand-over goes once,
/// to whoever owns the project then.
#[sqlx::test(migrations = false)]
async fn the_fund_follows_a_project_to_an_organisation_and_back(pool: PgPool) {
    let (mut till, _, project) = Till::film(pool).await;
    takes_a_share(&till, &project).await;
    till.now += 60;
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let hand = async |path: String| {
        worked(&tell(setup, owner, "PUT", &path, &json!({"role": "owner"})).await);
    };
    let member = |who: &Device| format!("/projects/{project}/members/{}", id(who));
    let theirs = till.of_org(RECEIVED);
    // What each of the two got of each payment, the newest first.
    let parts = async || {
        let mut both: Vec<Value> = Vec::new();
        for list in [RECEIVED, &theirs] {
            let read = site.own(owner, list).await["payments"].clone();
            let read = read.as_array().unwrap().iter();
            both.push(
                read.map(|p| json!([p["share"], p["fund"], p["state"]]))
                    .collect(),
            );
        }
        both
    };
    let sent = |share: Value, fund: Value| json!([share, fund, "transferred"]);

    let support = till.begin("01").await;
    hand(member(&till.org)).await;
    till.work(8 * ONE_DAY).await;
    let first = sent(json!(590), json!(2360));
    assert_eq!(parts().await, [json!([]), json!([first])]);

    till.renew(MONTH - ONE_DAY).await;
    till.provider.set_time(till.now + MONTH);
    let charge = till.provider.charge_month(&support, true).unwrap();
    let fee = Money::new(50, Currency::Eur);
    till.provider.settle_charge(&charge.unwrap(), fee).unwrap();
    till.renew(MONTH).await;
    assert_eq!(till.monthly().await["state"], "active");
    hand(till.of_org(&member(owner))).await;
    till.work(MONTH + 8 * ONE_DAY).await;
    let own = sent(json!(0), json!(2360));
    let share = sent(json!(590), Value::Null);
    assert_eq!(parts().await, [json!([own]), json!([share, first])]);
    assert_eq!(till.provider.list_refunds(0).await.unwrap(), []);
}

/// What an organisation was to get when it closes goes to the fund, and that to
/// whoever owns the project next, as for a person whose account is deleted.
#[sqlx::test(migrations = false)]
async fn the_money_of_a_closed_organisation_stays_in_its_project(pool: PgPool) {
    let (mut till, _, project) = Till::film(pool).await;
    takes_a_share(&till, &project).await;
    till.now += 60;
    till.provider.set_time(till.now);
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    till.pay(&till.session("01").await).await;
    let member = format!("/projects/{project}/members/{}", id(&till.org));
    worked(&tell(setup, owner, "PUT", &member, &json!({"role": "owner"})).await);
    till.pay(&till.session("02").await).await;

    worked(&setup.call(owner, "DELETE", &path(&till.org)).await);
    site.run_outbox().await;
    till.work(8 * ONE_DAY).await;
    let read = site.own(owner, RECEIVED).await["payments"].clone();
    for payment in [&read[0], &read[1]] {
        assert_eq!(
            (&payment["fund"], &payment["state"]),
            (&json!(2950), &json!("transferred")),
            "{read}"
        );
    }
    assert_eq!(till.provider.list_refunds(0).await.unwrap(), []);
}

#[sqlx::test(migrations = false)]
async fn each_member_of_a_project_reads_what_came_in_and_their_own_part(pool: PgPool) {
    let (till, members, project) = Till::film(pool.clone()).await;
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let [member, late] = &members;
    let reporter = &site.reporter;
    let terms = format!("/payments/projects/{project}/terms");
    let split = |member: Value| {
        json!({"of": 100, "fund": 70, "not_accepted": 20,
               "shares": [{"member": member, "share": 30}],
               "fund_record": {"purpose": "Paint and brushes.", "entries": []}})
    };
    let read = site.own(reporter, &terms).await;
    assert_eq!(
        (&read["can_receive"], &read["split"]),
        (&json!(true), &split(json!(id(member))))
    );
    for by in [owner, member, late] {
        let read = site.own(by, &terms).await;
        assert_eq!(
            (&read["can_receive"], &read["split"]),
            (&json!(false), &Value::Null)
        );
    }
    for (by, monthly) in [(owner, false), (late, false), (member, true)] {
        let refused = till.give(by, "0a", monthly).await;
        let problem = refused.assert_problem(StatusCode::CONFLICT);
        assert_eq!(problem["code"], "cannot_receive", "monthly: {monthly}");
    }

    till.pay(&till.session("01").await).await;
    site.run_outbox().await;
    let came = json!({"kind": "support_received", "payment": "01".repeat(16)}).to_string();
    for (by, is_told) in [(owner, true), (member, true), (late, false)] {
        let told = told(site, by, NOTIFICATIONS).await;
        assert_eq!(told.contains(&came), is_told, "{told:?}");
    }
    let list = format!("/payments/projects/{project}/received");
    let part = async |by: &Device, path: &str| {
        let read = site.own(by, path).await["payments"].clone();
        for other in [owner, member, late] {
            assert!(!read.to_string().contains(&id(other)), "{read}");
        }
        assert!(read.as_array().unwrap().len() < 2);
        let read = &read[0];
        json!([
            read["giver"],
            read["amount"],
            read["share"],
            read["fund"],
            read["state"]
        ])
    };
    let of =
        |share: Value, fund: Value, state: &str| json!([id(reporter), 3000, share, fund, state]);
    let (none, nothing) = (Value::Null, json!([null, null, null, null, null]));
    assert_eq!(
        part(owner, &list).await,
        of(json!(0), json!(2065), "arriving")
    );
    assert_eq!(
        part(member, &list).await,
        of(json!(885), none.clone(), "arriving")
    );
    assert_eq!(
        part(late, &list).await,
        of(json!(0), none.clone(), "no_part")
    );
    let unknown = setup.call(reporter, "GET", &list).await;
    let unknown = unknown.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(unknown["code"], "project_not_found");

    // Who gets a part of it finds it among what they got.
    assert_eq!(
        part(owner, RECEIVED).await,
        of(json!(0), json!(2065), "arriving")
    );
    till.work(8 * ONE_DAY).await;
    assert_eq!(
        part(owner, RECEIVED).await,
        of(json!(0), json!(2065), "transferred")
    );
    assert_eq!(part(late, RECEIVED).await, nothing);
    let leave = format!("/projects/{project}/leave");
    assert_eq!(
        setup.call(member, "POST", &leave).await.status,
        StatusCode::NO_CONTENT
    );
    let left = setup.call(member, "GET", &list).await;
    assert_eq!(left.assert_problem(StatusCode::NOT_FOUND), unknown);
    assert_eq!(
        part(member, RECEIVED).await,
        of(json!(885), none, "transferred")
    );
    // Whoever was paid the fund still reads that once the project is another's.
    run(&pool, "DELETE FROM projects.members WHERE role = 2").await;
    assert_eq!(
        part(owner, RECEIVED).await,
        of(json!(0), json!(2065), "transferred")
    );
    let export = site.export(member).await;
    for kind in ["project_share", "support_received"] {
        assert!(export.contains(&format!("\"kind\":\"{kind}\"")), "{export}");
    }
    let gave = site.own(reporter, "/payments/support").await["payments"][0].clone();
    assert_eq!(
        (&gave["project"], &gave["recipient"]),
        (&json!(project), &Value::Null)
    );
}

#[sqlx::test(migrations = false)]
async fn a_project_takes_new_money_only_while_it_is_public_and_goes_on(pool: PgPool) {
    let (till, members, project) = Till::film(pool.clone()).await;
    let (site, setup, reporter) = (&till.site, &till.site.setup, &till.site.reporter);
    let terms = format!("/payments/projects/{project}/terms");
    let paid = till.pay(&till.session("01").await).await;
    let open = till.session("02").await;
    let refused = async |why: &str| {
        let refused = till.give(reporter, "03", false).await;
        let problem = refused.assert_problem(StatusCode::CONFLICT);
        assert_eq!(problem["code"], "cannot_receive", "{why}");
        let read = site.own(reporter, &terms).await;
        assert_eq!(
            (&read["can_receive"], &read["split"]),
            (&json!(false), &Value::Null),
            "{why}"
        );
    };
    for (change, back) in [
        (
            "UPDATE projects.projects SET public_at = NULL",
            "UPDATE projects.projects SET public_at = now()",
        ),
        (
            "UPDATE projects.projects SET archived_at = now()",
            "UPDATE projects.projects SET archived_at = NULL",
        ),
        (
            "INSERT INTO identity.suspensions SELECT member, member, NULL FROM projects.members WHERE role = 2",
            "DELETE FROM identity.suspensions",
        ),
        (
            "UPDATE payments.payees SET suspended = true",
            "UPDATE payments.payees SET suspended = false",
        ),
    ] {
        run(&pool, change).await;
        refused(change).await;
        run(&pool, back).await;
    }
    let block = format!("/social/blocks/{}", id(reporter));
    assert!(
        setup
            .call(&members[1], "PUT", &block)
            .await
            .status
            .is_success()
    );
    refused("a block of one member").await;
    setup.call(&members[1], "DELETE", &block).await;

    // The project's page does not show a member whose account is closed.
    run(&pool, "INSERT INTO identity.suspensions SELECT member, member, NULL FROM projects.members WHERE role < 2").await;
    let shares = site.own(reporter, &terms).await["split"]["shares"].clone();
    assert_eq!(shares, json!([{"member": null, "share": 30}]));
    run(&pool, "DELETE FROM identity.suspensions").await;
    let split = format!("/payments/projects/{project}/split");
    let hidden = json!({"fund": 1, "shares": [], "hidden": true});
    let hidden = tell(setup, &site.owner, "PUT", &split, &hidden).await;
    assert_eq!(hidden.json()["hidden"], true);
    let read = site.own(reporter, &terms).await;
    assert_eq!(
        (&read["can_receive"], &read["split"]),
        (&json!(true), &Value::Null)
    );

    // A gift waits for a decision about the page that is not over.
    let mut decision = begin_write(&pool).await.unwrap();
    let remove = "UPDATE projects.projects SET removed_by = ARRAY['\\x00'::bytea]";
    sqlx::query(remove).execute(&mut *decision).await.unwrap();
    let ((), ()) = tokio::join!(refused("a decision that is not over"), async {
        lock_waiters(&pool, 1).await;
        decision.commit().await.unwrap();
    });
    run(&pool, "UPDATE projects.projects SET removed_by = '{}'").await;

    let named = json!({"project_id": project});
    let content = json!({"kind": "project", "author": null, "project_id": project});
    let page = site.case_of(named, content).await;
    assert_eq!(site.decide(&page, removed()).await["withheld"], true);
    refused("a removal").await;
    site.run_outbox().await;
    till.work(0).await;
    let session = till.provider.read_checkout(&open).await.unwrap();
    assert_eq!(session.state, CheckoutState::Expired);
    till.work(8 * ONE_DAY).await;
    let got = site.own(&members[0], RECEIVED).await["payments"][0].clone();
    assert_eq!(
        (&got["share"], &got["state"]),
        (&json!(885), &json!("transferred"))
    );

    // A day has a limit for a project too.
    run(&pool, "UPDATE projects.projects SET removed_by = '{}'").await;
    till.provider.set_time(till.now);
    let last = till.session("04").await;
    run(&pool, "UPDATE payments.payments SET amount = 97001 WHERE charge_id IS NULL AND id::text LIKE '04%'").await;
    let more = till.give(&setup.device().await, "05", false).await;
    assert_eq!(
        more.assert_problem(StatusCode::CONFLICT)["code"],
        "cannot_receive"
    );
    run(
        &pool,
        "UPDATE payments.payments SET amount = 3000 WHERE charge_id IS NULL",
    )
    .await;

    // What comes when nobody owns it any more goes back.
    run(&pool, "DELETE FROM projects.members WHERE role = 2").await;
    let late = till.pay(&last).await;
    till.work(9 * ONE_DAY).await;
    let refunds = till.provider.list_refunds(0).await.unwrap();
    let refunds: Vec<_> = refunds.into_iter().map(|refund| refund.charge_id).collect();
    assert_eq!(refunds, [late]);
    assert_ne!(paid, refunds[0]);
    let gave = site.own(reporter, "/payments/support").await["payments"][0].clone();
    assert_eq!(gave["gone_back"], "no_owner");
}

#[sqlx::test(migrations = false)]
async fn staff_hold_back_a_project_and_its_members_read_that_until_it_ends(pool: PgPool) {
    let (till, members, project) = Till::film(pool.clone()).await;
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let [member, late] = &members;
    let paths = ["split", "received", "terms"].map(|p| format!("/payments/projects/{project}/{p}"));
    let [split, received, terms] = &paths;
    let case = |payment: &str| format!("/payments/cases/{}", payment.repeat(16));
    let act = async |payment: &str, action: &str| {
        let body =
            json!({"id": id(&setup.device().await), "action": action, "reason": "A report."});
        let path = format!("{}/actions", case(payment));
        site.staff("POST", &path, Some(body)).await["suspended"].clone()
    };
    // What a member reads of the project: whether it is held, and where the
    // money of each payment is for them.
    let reads = async |by: &Device| {
        let held = site.own(by, split).await["held"].clone();
        let list = site.own(by, received).await["payments"].clone();
        let list = list.as_array().unwrap().iter();
        json!([held, list.map(|p| p["state"].clone()).collect::<Value>()])
    };
    for payment in ["01", "02"] {
        till.pay(&till.session(payment).await).await;
    }
    assert_eq!(act("01", "suspend_transfers").await, true);
    let other = site.staff("GET", &case("02"), None).await;
    assert_eq!(
        (&other["suspended"], &other["actions"][0]["reason"]),
        (&json!(true), &json!("A report."))
    );
    let refused = till.give(&site.reporter, "03", false).await;
    let problem = refused.assert_problem(StatusCode::CONFLICT);
    assert_eq!(problem["code"], "cannot_receive");
    let can = async || site.own(&site.reporter, terms).await["can_receive"].clone();
    assert_eq!(can().await, false);
    till.work(8 * ONE_DAY).await;
    for (by, state) in [(owner, "held"), (member, "held"), (late, "no_part")] {
        assert_eq!(reads(by).await, json!([true, [state, state]]));
    }

    // It ends by any payment to the project.
    assert_eq!(act("02", "resume_transfers").await, false);
    assert_eq!(can().await, true);
    till.work(9 * ONE_DAY).await;
    for by in [owner, member] {
        let sent = json!([false, ["transferred", "transferred"]]);
        assert_eq!(reads(by).await, sent);
    }
    let log = site.staff("GET", "/staff/log", None).await.to_string();
    for action in ["transfers_suspend", "transfers_resume"] {
        assert_eq!(log.matches(action).count(), 1, "{log}");
    }
}

#[sqlx::test(migrations = false)]
async fn each_month_for_a_project_is_divided_by_the_split_of_that_month(pool: PgPool) {
    let (till, [member, _], project) = Till::film(pool).await;
    let (site, owner) = (&till.site, &till.site.owner);
    let id = till.begin("01").await;
    let split = format!("/payments/projects/{project}/split");
    let all_to_fund = json!({"fund": 1, "shares": [], "hidden": true});
    let declared = tell(&site.setup, owner, "PUT", &split, &all_to_fund).await;
    assert_eq!(declared.status, StatusCode::OK, "{:?}", declared.body);
    till.renew(MONTH - ONE_DAY).await;
    till.provider.set_time(till.now + MONTH);
    let charge = till.provider.charge_month(&id, true).unwrap().unwrap();
    let fee = Money::new(50, Currency::Eur);
    till.provider.settle_charge(&charge, fee).unwrap();
    till.renew(MONTH).await;
    let read = till.monthly().await;
    assert_eq!(
        (&read["project"], &read["recipient"], &read["state"]),
        (&json!(project), &Value::Null, &json!("active"))
    );
    assert_eq!(read["next_charge_at"], json!(till.now + 2 * MONTH));

    till.work(MONTH + 8 * ONE_DAY).await;
    let list = format!("/payments/projects/{project}/received");
    for (by, part, parts) in [(owner, "fund", [2950, 2065]), (&member, "share", [0, 885])] {
        let read = site.own(by, &list).await["payments"].clone();
        assert_eq!(
            [&read[0][part], &read[1][part]],
            parts.map(|p| json!(p)).each_ref()
        );
        assert_eq!(read[1]["state"], "transferred");
        // Nothing says that these repeat.
        assert!(!read.to_string().contains("month"), "{read}");
    }
}

/// Each cause comes after the first month, and is gone before the next one.
#[sqlx::test(migrations = false)]
async fn a_project_that_takes_no_new_money_is_charged_for_no_further_month(pool: PgPool) {
    let (till, _, project) = Till::film(pool.clone()).await;
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let causes = [
        (
            "UPDATE projects.projects SET archived_at = now()",
            "UPDATE projects.projects SET archived_at = NULL",
        ),
        (
            "UPDATE projects.projects SET removed_by = ARRAY['\\x00'::bytea]",
            "UPDATE projects.projects SET removed_by = '{}'",
        ),
        (
            "UPDATE projects.members SET role = 1 WHERE role = 2",
            "UPDATE projects.members SET role = 2 WHERE role = 1",
        ),
        (
            "INSERT INTO identity.suspensions SELECT member, member, NULL FROM projects.members WHERE role = 2",
            "DELETE FROM identity.suspensions",
        ),
        (
            "UPDATE payments.payees SET state = 'disabled'",
            "UPDATE payments.payees SET state = 'enabled'",
        ),
        (
            "INSERT INTO payments.held_projects SELECT project FROM payments.payments LIMIT 1",
            "DELETE FROM payments.held_projects",
        ),
    ];
    for (n, (cause, back)) in (1..).zip(causes) {
        let id = till.begin(&format!("{n:02x}")).await;
        run(&pool, cause).await;
        till.is_over(&id, MONTH - ONE_DAY, cause).await;
        run(&pool, back).await;
    }

    // Who joins later reads who gives, also if they blocked the giver before.
    let page = format!("/projects/{project}");
    let id = till.begin("0a").await;
    let blocks = setup.device().await;
    let block = format!("/social/blocks/{}", self::id(&site.reporter));
    assert!(setup.call(&blocks, "PUT", &block).await.status.is_success());
    till.renew(MONTH - 2 * ONE_DAY).await;
    assert_eq!(till.monthly().await["state"], "active");
    let joined = join(setup, owner, &blocks, &page, "contributor").await;
    till.is_over(&id, MONTH - ONE_DAY, "a block of a later member")
        .await;
    let removed = setup.call(owner, "DELETE", &joined).await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);

    let id = till.begin("0b").await;
    join(setup, owner, &site.reporter, &page, "contributor").await;
    till.is_over(&id, MONTH - ONE_DAY, "the giver joined").await;
}

#[sqlx::test(migrations = false)]
async fn an_organisation_that_takes_no_new_money_is_charged_for_no_further_month(pool: PgPool) {
    let (till, _) = Till::open(pool.clone()).await;
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let causes = [
        (
            "DELETE FROM organisations.verified_websites",
            "INSERT INTO organisations.verified_websites \
                 SELECT 'https://x.example.org', id FROM organisations.organisations",
        ),
        (
            "UPDATE organisations.organisations SET removed_by = ARRAY['\\x00'::bytea]",
            "UPDATE organisations.organisations SET removed_by = '{}'",
        ),
        (
            "INSERT INTO identity.suspensions SELECT account, account, NULL FROM organisations.members",
            "DELETE FROM identity.suspensions",
        ),
        (
            "UPDATE payments.payees SET suspended = true",
            "UPDATE payments.payees SET suspended = false",
        ),
    ];
    for (n, (cause, back)) in (1..).zip(causes) {
        let id = till.begin(&format!("{n:02x}")).await;
        run(&pool, cause).await;
        till.is_over(&id, MONTH - ONE_DAY, cause).await;
        run(&pool, back).await;
    }
    let id = till.begin("0a").await;
    let membership = join(setup, owner, &site.reporter, &path(&till.org), "owner").await;
    till.is_over(&id, MONTH - ONE_DAY, "the giver owns it")
        .await;
    let left = setup.call(owner, "DELETE", &membership).await;
    assert_eq!(left.status, StatusCode::NO_CONTENT);

    // Its end is a deletion, which ends the support at once.
    let id = till.begin("0b").await;
    let closed = setup.call(owner, "DELETE", &path(&till.org)).await;
    assert_eq!(closed.status, StatusCode::NO_CONTENT, "{:?}", closed.body);
    site.run_outbox().await;
    till.is_over(&id, 60, "the organisation closed").await;
    assert_eq!(till.monthly().await["recipient"], Value::Null);
}

#[sqlx::test(migrations = false)]
async fn an_owner_takes_an_organisation_along_without_the_names_of_its_readers(pool: PgPool) {
    let site = moderated(pool).await;
    let (setup, owner, reader) = (&site.setup, &site.owner, &site.reporter);
    let (admin, editor) = (setup.device().await, setup.device().await);
    let (guest, blocked) = (setup.device().await, setup.device().await);
    let org = with_account(&site).await;
    join(setup, owner, &admin, &path(&org), "admin").await;
    join(setup, owner, &editor, &path(&org), "editor").await;
    invited(setup, owner, &guest, &path(&org), "member").await;
    let post = post_of(setup, &editor, &org).await;
    let story = story_of(setup, &editor, &org, "Rain.").await;
    assert_eq!(follow(setup, reader, &org).await.0, StatusCode::CREATED);
    for liked in [format!("post-likes/{post}"), format!("story-likes/{story}")] {
        let like = format!("/social/{liked}");
        worked(&setup.call(reader, "PUT", &like).await);
    }
    let block = format!("/social/blocks/{}?organisation={}", id(&blocked), id(&org));
    let block = setup.call(&admin, "PUT", &block).await;
    assert_eq!(block.status, StatusCode::CREATED, "{:?}", block.body);
    let gone = setup.device().await;
    join(setup, owner, &gone, &path(&org), "member").await;
    site.delete_account(&gone).await;
    // Likes in a private project that the organisation left are not its to read.
    let project = project(&site, "02").await;
    let project_path = format!("/projects/{project}");
    let place = invited(setup, owner, &org, &project_path, "contributor").await;
    let accept = as_org(&format!("{place}/accept"), &org);
    worked(&setup.call(&admin, "POST", &accept).await);
    let hidden = post_by(setup, &org, &org, "Ferns.");
    let there = at(&hidden, [None, Some(&*project)]);
    assert_eq!(put(setup, &admin, &there).await.status, StatusCode::CREATED);
    let like = hidden.0.replace("/posts/", "/social/post-likes/");
    worked(&setup.call(owner, "PUT", &like).await);
    let leave = as_org(&format!("{project_path}/leave"), &org);
    worked(&setup.call(&admin, "POST", &leave).await);

    for by in [&admin, &editor, reader] {
        not_acting(&setup.export_for(by, Some(org.account)).await.0);
    }
    let (reply, bundle) = setup.export_for(owner, Some(org.account)).await;
    let bundle = bundle.unwrap_or_else(|| panic!("{:?}", reply.body));
    let lines = String::from_utf8(bundle).unwrap();
    let lines: Vec<Value> = lines
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let of = |section: &str, kind: &str| -> Vec<&Value> {
        let kinds = lines.iter().filter(|line| line["section"] == section);
        kinds
            .filter(|line| line["kind"] == kind)
            .map(|line| &line["data"])
            .collect()
    };
    assert_eq!(lines[0]["account"], id(&org));
    assert_eq!(of("social", "followers"), [&json!({"total": 1})]);
    assert_eq!(
        of("social", "likes_received"),
        [&json!({"post_id": post, "total": 1})]
    );
    assert_eq!(
        of("social", "story_likes_received"),
        [&json!({"story_id": story, "total": 1})]
    );
    assert_eq!(of("social", "block"), [&json!({"account": id(&blocked)})]);
    assert_eq!(of("organisations", "organisation")[0]["name"], "Moss Works");
    let mut roles: Vec<_> = of("organisations", "member")
        .iter()
        .map(|member| (text(&member["account"]), text(&member["role"])))
        .collect();
    roles.sort_by(|a, b| a.1.cmp(&b.1));
    let expected = [(&admin, "admin"), (&editor, "editor"), (owner, "owner")];
    assert_eq!(
        roles,
        expected.map(|(who, role)| (id(who), role.to_owned()))
    );
    assert_eq!(
        of("organisations", "sent_invitation")[0]["account"],
        id(&guest)
    );
    let posts = of("posts", "post");
    for (published, published_id) in [
        (posts[0], ("post_id", &post)),
        (of("stories", "story")[0], ("story_id", &story)),
    ] {
        assert_eq!(&text(&published[published_id.0]), published_id.1);
        assert_eq!(published["published_by"], id(&editor));
    }
    for line in &lines {
        for other in [reader, &gone] {
            assert!(!names(line, other.account.as_bytes()), "{line}");
        }
        // The request of a publication is the member's own.
        assert!(!names(line, key_id(&editor).as_bytes()), "{line}");
    }
}

#[sqlx::test(migrations = false)]
async fn an_organisation_and_a_project_show_who_supports_them_by_their_owners_word(pool: PgPool) {
    let (mut till, members, project) = Till::film(pool.clone()).await;
    let set_up = till
        .set_up(&till.site.owner, &till.of_org(ONBOARDING), true)
        .await;
    assert_eq!(set_up.status, StatusCode::OK, "{:?}", set_up.body);
    till.enable().await;
    let (month, now) = (40 * ONE_DAY, till.now);
    let of_org = ("recipient", id(&till.org));
    for (to, payment) in [(till.to.clone(), "0a"), (of_org, "0b")] {
        till.to = to;
        till.provider.set_time(now);
        let of = till.to.1.clone();
        let list = format!("/payments/supporters/{of}");
        let (owner, reporter) = (&till.site.owner, &till.site.reporter);
        let session = till.session(payment).await;
        run(&pool, "UPDATE payments.support SET visibility = 'public'").await;
        let charge = till.provider.complete_checkout(&session).unwrap();
        let fee = Money::new(50, Currency::Eur);
        till.provider.settle_charge(&charge, fee).unwrap();
        let charge = till.provider.read_charge(&charge).await.unwrap();
        let paid_at = UnixTime::from_secs((now - month - 10 * ONE_DAY).unsigned_abs());
        let seen = Seen::Charge(charge);
        apply(&pool, &till.service, None, &seen, paid_at)
            .await
            .unwrap();
        till.work(-month).await;

        let shown = json!({"shown": true});
        for (by, status) in [
            (&members[0], StatusCode::FORBIDDEN),
            (reporter, StatusCode::FORBIDDEN),
            (owner, StatusCode::OK),
        ] {
            let set = till.site.send(by, "PUT", &list, &shown).await;
            assert_eq!(set.status, status, "{of}: {:?}", set.body);
        }
        let read = async || till.site.setup.send(get(&list)).await.json();
        let expected = json!({"accounts": [id(reporter)], "next_cursor": null});
        assert_eq!(read().await, expected);
        let left = till.site.setup.call(reporter, "DELETE", &list).await;
        assert_eq!(left.status, StatusCode::NO_CONTENT);
        assert_eq!(read().await["accounts"], json!([]));
        run(&pool, "UPDATE payments.support SET visibility = 'public'").await;
    }

    // Each member of the project reads who gave, so a block with any counts.
    let list = format!("/payments/supporters/{project}");
    let read = async || till.site.setup.send(get(&list)).await.json();
    assert_eq!(read().await["accounts"], json!([id(&till.site.reporter)]));
    let block = format!("/social/blocks/{}", id(&till.site.reporter));
    let blocked = till.site.setup.call(&members[1], "PUT", &block).await;
    assert!(blocked.status.is_success(), "{:?}", blocked.body);
    assert_eq!(read().await["accounts"], json!([]));
    run(&pool, "UPDATE projects.projects SET public_at = NULL").await;
    assert_eq!(read().await["code"], "nothing_shown");
}

/// A stand-in for the terms of one request, whose parts the organisation pays
/// and the reporter delivers.
struct Terms {
    payer: AccountId,
    delivers: Mutex<AccountId>,
    /// The version that holds, with the price of each part and the commission.
    /// None holds while it is 0, and nobody can ask while it is below.
    holds: Mutex<(i32, u32, u16)>,
}

const REQUEST: [u8; 16] = [0x0e; 16];

impl AgreedParts for Terms {
    fn delivered_by<'a>(
        &'a self,
        _: &'a mut PgConnection,
        part: &'a PartName,
    ) -> LookupFuture<'a, Option<AccountId>> {
        let known = part.request == REQUEST && part.index.is_none_or(|index| index < 9);
        Box::pin(async move { Ok(known.then_some(*self.delivers.lock().unwrap())) })
    }

    fn to_pay<'a>(
        &'a self,
        _: &'a mut PgConnection,
        payer: &'a AccountId,
        part: &'a PartName,
    ) -> LookupFuture<'a, Option<PartToPay>> {
        let (version, price, commission) = *self.holds.lock().unwrap();
        let to_pay = PartToPay {
            key: (part.index).map(|index| [u8::try_from(index).unwrap(); 32]),
            price,
            commission: BasisPoints::new(commission).unwrap(),
        };
        let holds = part.version == version && *payer == self.payer;
        Box::pin(async move { Ok(holds.then_some(to_pay)) })
    }

    fn still_to_pay<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        payer: &'a AccountId,
        request: &'a [u8; 16],
        key: &'a [u8; 32],
    ) -> LookupFuture<'a, Option<(AccountId, PartToPay)>> {
        let (version, ..) = *self.holds.lock().unwrap();
        let (request, index) = (*request, Some(key[0].into()));
        Box::pin(async move {
            if version < 0 {
                return Err(LookupError::Busy);
            }
            let part = PartName {
                request,
                version,
                index,
            };
            let to_pay = self.to_pay(conn, payer, &part).await?;
            let to_pay = to_pay.filter(|_| version > 0);
            Ok(to_pay.map(|part| (*self.delivers.lock().unwrap(), part)))
        })
    }

    fn month<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        payer: &'a AccountId,
        request: &'a [u8; 16],
        _: UnixTime,
    ) -> LookupFuture<'a, Option<(AccountId, PartToPay)>> {
        let (version, ..) = *self.holds.lock().unwrap();
        Box::pin(async move {
            let part = PartName {
                request: *request,
                version,
                index: None,
            };
            let to_pay = self.to_pay(conn, payer, &part).await?;
            Ok(to_pay.map(|part| (*self.delivers.lock().unwrap(), part)))
        })
    }

    fn work<'a>(
        &'a self,
        _: &'a mut PgConnection,
        parts: &'a [([u8; 16], Option<[u8; 32]>)],
    ) -> LookupFuture<'a, Vec<Option<AgreedWork>>> {
        let work = |(_, key): &(_, Option<[u8; 32]>)| AgreedWork {
            title: "A walk".to_owned(),
            shows: key.map(|key| format!("Photo {}", key[0])),
        };
        Box::pin(async move { Ok(parts.iter().map(|part| Some(work(part))).collect()) })
    }
}

const PARTS: &str = "/payments/parts";

impl Till {
    /// The same on a hub that is open for paid work: the organisation pays the
    /// reporter 100.00 euros for each part, with 10 percent commission.
    async fn paid_work(pool: PgPool) -> (Self, Arc<Terms>) {
        let mut till = Self::start(pool).await;
        let terms = Arc::new(Terms {
            payer: till.org.account,
            delivers: Mutex::new(till.site.reporter.account),
            holds: Mutex::new((1, 10_000, 1000)),
        });
        till.state = (till.state.clone()).with_extension(Agreements(terms.clone()));
        till.worker = (till.worker.clone()).with_extension(Agreements(terms.clone()));
        till.open_paid_work().await;
        (till, terms)
    }

    /// The hub is open for public projects and for paid work with 10 percent commission, and for
    /// no support. The reporter can be paid, and the organisation can pay.
    async fn open_paid_work(&mut self) {
        let rate = BasisPoints::new(1000).unwrap();
        let open = PaidWorkOpen(Arc::new(FixedRate::new(rate)));
        for state in [&mut self.state, &mut self.worker] {
            let opened = state.clone().with_extension(open.clone());
            *state = opened.with_extension(ProjectsOpen);
        }
        let till = self;
        till.opens(&[]);
        worked(&till.set_up(&till.site.reporter, ONBOARDING, false).await);
        let path = till.of_org(ONBOARDING);
        worked(&till.set_up(&till.site.owner, &path, true).await);
        till.enable().await;
    }

    /// The provider says how the account of the organisation is.
    async fn payer_is(&self, status: AccountStatus) {
        for account in self.provider.list_connected_accounts(0).await.unwrap() {
            if self.provider.is_organisation(&account.id) {
                self.provider
                    .set_account_status(&account.id, status)
                    .unwrap();
                self.hear(WebhookEvent::AccountChanged(account.id)).await;
            }
        }
    }

    /// `by` pays for the part `index` of the terms `version`.
    async fn pay_part(&self, by: &Device, version: i32, index: u16) -> Reply {
        let part = json!({"request": hex(&REQUEST), "version": version, "index": index});
        self.site.send(by, "POST", &self.of_org(PARTS), &part).await
    }

    /// The session in which the owner can pay for the part.
    async fn part(&self, version: i32, index: u16) -> CheckoutId {
        let reply = self.pay_part(&self.site.owner, version, index).await;
        assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
        let url = reply.json()["url"].as_str().unwrap().to_owned();
        CheckoutId::new(url.rsplit('/').next().unwrap().to_owned())
    }

    /// The owner pays for the first month of the partnership `version`.
    async fn pay_month(&self, version: i32) -> Reply {
        let month = json!({"request": hex(&REQUEST), "version": version});
        let (owner, path) = (&self.site.owner, self.of_org(PARTS));
        self.site.send(owner, "POST", &path, &month).await
    }

    /// The session in which the owner can pay for it.
    async fn month(&self, version: i32) -> CheckoutId {
        let reply = self.pay_month(version).await;
        assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
        let url = reply.json()["url"].as_str().unwrap().to_owned();
        CheckoutId::new(url.rsplit('/').next().unwrap().to_owned())
    }

    /// The same once they paid at the start.
    async fn begin_partnership(&self, version: i32) -> (SubscriptionId, ChargeId) {
        self.provider.set_time(self.now);
        let session = self.month(version).await;
        let charge = self.pay(&session).await;
        self.renew(0).await;
        (self.subscription(&session).await, charge)
    }

    async fn is_running(&self, id: &SubscriptionId) -> bool {
        let read = self.provider.read_subscription(id).await.unwrap();
        read.state != SubscriptionState::Ended
    }

    /// Where the money of each month is, the first one first.
    async fn months(&self) -> Vec<PartStage> {
        let mut conn = self.site.setup.state.pool().acquire().await.unwrap();
        let mut months = PartPayments.paid(&mut conn, &REQUEST).await.unwrap();
        months.sort_by_key(|month| month.key);
        months.into_iter().map(|month| month.stage).collect()
    }

    async fn is_open(&self, session: &CheckoutId) -> bool {
        let read = self.provider.read_checkout(session).await.unwrap();
        matches!(read.state, CheckoutState::Open { .. })
    }

    /// Has the part `index` moved to `stage`, as the collaborations module does.
    async fn move_part(&self, index: u8, stage: PartStage) -> bool {
        let (part, now) = ([index; 32], UnixTime::from_secs(self.now.unsigned_abs()));
        let mut tx = begin_write(self.site.setup.state.pool()).await.unwrap();
        let moved = move_part(&mut tx, (&REQUEST, &part), (stage, None), now).await;
        tx.commit().await.unwrap();
        moved.unwrap()
    }

    /// What the provider gave back, by the charge.
    async fn given_back(&self) -> Vec<ChargeId> {
        let refunds = self.provider.list_refunds(0).await.unwrap().into_iter();
        refunds.map(|refund| refund.charge_id).collect()
    }
}

#[sqlx::test(migrations = false)]
async fn an_owner_pays_for_a_part_once_and_the_money_waits(pool: PgPool) {
    let (mut till, terms) = Till::paid_work(pool).await;
    let closed = (till.site.setup.state.clone()).with_extension(Agreements(terms));
    let open = std::mem::replace(&mut till.state, closed);
    till.opens(&[]);
    let closed = till.pay_part(&till.site.owner, 1, 0).await;
    refused(&closed, 403, "paid_work_closed");
    till.state = open;
    till.opens(&[]);

    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let (admin, partner) = (setup.device().await, setup.device().await);
    join(setup, owner, &admin, &path(&till.org), "admin").await;
    join(setup, owner, &partner, &path(&till.org), "owner").await;
    for other in [&admin, &site.reporter] {
        not_acting(&till.pay_part(other, 1, 0).await);
    }
    let new = setup.second_device(owner).await;
    refused(&till.pay_part(&new, 1, 0).await, 403, "device_too_new");
    let part = json!({"request": hex(&REQUEST), "version": 1, "index": 0});
    let as_person = site.send(owner, "POST", PARTS, &part).await;
    refused(&as_person, 400, "malformed");
    for (version, index) in [(2, 0), (1, 9)] {
        let unknown = till.pay_part(owner, version, index).await;
        refused(&unknown, 404, "part_not_found");
    }

    // Both owners get the same page, also at once.
    let (one, two) = tokio::join!(till.pay_part(owner, 1, 0), till.pay_part(&partner, 1, 0));
    assert_eq!(one.status, StatusCode::OK, "{:?}", one.body);
    assert_eq!(one.json(), two.json());
    till.pay(&till.part(1, 0).await).await;
    refused(&till.pay_part(&partner, 1, 0).await, 409, "part_paid");

    // It is no support, and stays on the platform's balance.
    till.work(60 * ONE_DAY).await;
    let payment = uuid::Uuid::parse_str(one.json()["id"].as_str().unwrap());
    let group = payment.unwrap().to_string();
    let sent = till.provider.list_transfers(&group).await;
    assert_eq!(sent.unwrap(), []);
    assert_eq!(till.given_back().await, []);
    assert_eq!(
        till.received(&site.reporter, RECEIVED).await,
        [Value::Null; 0]
    );
    site.run_outbox().await;
    assert_eq!(
        told(site, &site.reporter, NOTIFICATIONS).await,
        [r#"{"kind":"payout_bank_changed"}"#]
    );
}

#[sqlx::test(migrations = false)]
async fn an_organisation_pays_only_while_the_provider_lets_it(pool: PgPool) {
    let (till, _) = Till::paid_work(pool.clone()).await;
    let (site, owner) = (&till.site, &till.site.owner);
    let taken = till.pay(&till.part(1, 0).await).await;
    let runs = till.pay(&till.part(1, 1).await).await;
    let page = till.part(1, 2).await;
    for status in [AccountStatus::Disabled, AccountStatus::Pending] {
        till.payer_is(status).await;
        for reply in [till.pay_part(owner, 1, 2).await, till.pay_month(1).await] {
            refused(&reply, 409, "payer_not_set_up");
        }
    }
    // The answer is about the payer alone, so it is the same beside a block.
    let block = format!("/social/blocks/{}", id(&till.org));
    worked(&site.setup.call(&site.reporter, "PUT", &block).await);
    refused(&till.pay_part(owner, 1, 3).await, 409, "payer_not_set_up");
    worked(&site.setup.call(&site.reporter, "DELETE", &block).await);

    // A charge in a page from before goes back. What was paid runs on, and
    // money that goes back needs no account of the payer.
    let late = till.pay(&page).await;
    assert!(till.move_part(1, PartStage::Live).await);
    assert!(till.move_part(0, PartStage::Back).await);
    till.work(ONE_DAY).await;
    let back = till.given_back().await;
    assert!(back.contains(&late) && back.contains(&taken) && !back.contains(&runs));

    till.payer_is(AccountStatus::Enabled).await;
    till.provider.set_time(till.now);
    let hold = "UPDATE payments.payees SET suspended = true WHERE stated_by IS NOT NULL";
    run(&pool, hold).await;
    till.part(1, 2).await;
}

/// Setting up is open for paid work alone too, and brings no support with it.
#[sqlx::test(migrations = false)]
async fn an_organisation_that_is_set_up_to_pay_gets_no_support(pool: PgPool) {
    let (mut till, _, project) = Till::film(pool).await;
    takes_a_share(&till, &project).await;
    let rate = FixedRate::new(BasisPoints::ZERO);
    till.state = (till.state.clone()).with_extension(PaidWorkOpen(Arc::new(rate)));
    let others = [
        SupportKind::Projects,
        SupportKind::Goals,
        SupportKind::Supporters,
    ];
    till.opens(&others);
    let (setup, owner) = (&till.site.setup, &till.site.owner);
    let read = till.site.own(owner, &till.of_org(ONBOARDING)).await;
    assert_eq!(
        (&read["state"], &read["takes_support"]),
        (&json!("enabled"), &json!(false))
    );
    let own = till.site.own(owner, ONBOARDING).await;
    assert_eq!(own["takes_support"], true);

    let accept = till.of_org(&format!("/payments/projects/{project}/split/acceptance"));
    let share = json!({"share": 20, "of": 100});
    let accepted = tell(setup, owner, "POST", &accept, &share).await;
    refused(&accepted, 503, "payments_off");
    let goal = raise(&"0e".repeat(16), "A roof.");
    let set = tell(setup, owner, "PUT", &till.of_org("/payments/goal"), &goal).await;
    refused(&set, 409, "cannot_receive");
    let list = format!("/payments/supporters/{}", id(&till.org));
    let show = tell(setup, owner, "PUT", &list, &json!({"shown": true})).await;
    refused(&show, 503, "payments_off");
    worked(&tell(setup, owner, "PUT", &list, &json!({"shown": false})).await);

    // A share waits in the inbox only while the organisation can accept it.
    let split = format!("/payments/projects/{project}/split");
    let shares = json!([{"member": id(&till.org), "share": 30}]);
    let body = json!({"fund": 70, "shares": shares, "hidden": false});
    worked(&tell(setup, owner, "PUT", &split, &body).await);
    till.site.run_outbox().await;
    let offered = json!({"kind": "share_offered", "project": project});
    assert!(!hears(&till.site, owner, &till.org, &offered).await);
    till.opens(&[SupportKind::Projects, SupportKind::Organisations]);
    assert!(hears(&till.site, &till.site.owner, &till.org, &offered).await);

    till.opens(&others);
    till.to = ("recipient", id(&till.org));
    let given = till.give(&till.site.reporter, "01", false).await;
    refused(&given, 409, "cannot_receive");
}

#[sqlx::test(migrations = false)]
async fn a_part_that_cannot_be_paid_does_not_say_why(pool: PgPool) {
    let (till, terms) = Till::paid_work(pool.clone()).await;
    let (site, owner) = (&till.site, &till.site.owner);
    let cannot = async |cause: &str| {
        let reply = till.pay_part(owner, 1, 0).await;
        let problem = reply.assert_problem(StatusCode::CONFLICT);
        assert_eq!(problem["code"], "cannot_receive", "{cause}");
        problem["detail"].clone()
    };
    let mut answers = Vec::new();
    for (cause, undo) in [
        ("DELETE FROM organisations.verified_websites", None),
        (
            "UPDATE payments.payees SET suspended = true",
            Some("UPDATE payments.payees SET suspended = false"),
        ),
        (
            "UPDATE payments.payees SET state = 'disabled' WHERE stated_by IS NULL",
            Some("UPDATE payments.payees SET state = 'enabled' WHERE stated_at IS NOT NULL"),
        ),
        (
            "INSERT INTO identity.suspensions SELECT account, account, NULL FROM payments.payees \
                 WHERE stated_at IS NOT NULL AND stated_by IS NULL",
            Some("DELETE FROM identity.suspensions"),
        ),
    ] {
        run(&pool, cause).await;
        answers.push(cannot(cause).await);
        match undo {
            Some(undo) => run(&pool, undo).await,
            None => verify(&site.setup, &till.org).await,
        }
    }
    let session = till.part(1, 1).await;
    till.pay(&session).await;
    let block = format!("/social/blocks/{}", id(&till.org));
    let blocked = site.setup.call(&site.reporter, "PUT", &block).await;
    assert!(blocked.status.is_success(), "{:?}", blocked.body);
    answers.push(cannot("a block").await);
    let again = till.pay_part(owner, 1, 1).await;
    refused(&again, 409, "part_paid");
    answers.dedup();
    assert_eq!(answers.len(), 1, "{answers:?}");
    till.work(ONE_DAY).await;
    assert_eq!(till.given_back().await, [], "a block takes no money back");
    till.provider.set_time(till.now);
    let blocked = site.setup.call(&site.reporter, "DELETE", &block).await;
    assert!(blocked.status.is_success(), "{:?}", blocked.body);

    // 100.00 euros are paid. Four parts of 2000.00 euros fit below 10,000.00,
    // and one that never got a page takes no room.
    *terms.holds.lock().unwrap() = (1, 200_000, 1000);
    till.provider.fail_next(Fault::NotBegun);
    let none = till.pay_part(owner, 1, 8).await;
    refused(&none, 503, "provider_unavailable");
    run(
        &pool,
        "UPDATE payments.parts SET expires_at = 0 WHERE checkout_id IS NULL",
    )
    .await;
    let mut last = session;
    for index in 2..6 {
        last = till.part(1, index).await;
    }
    for index in [6, 8] {
        let full = till.pay_part(owner, 1, index).await;
        refused(&full, 409, "parts_limit_reached");
    }
    till.provider.expire_checkout(&last).await.unwrap();
    till.hear(WebhookEvent::CheckoutChanged(last)).await;
    let paid = till.pay(&till.part(1, 6).await).await;
    refused(
        &till.pay_part(owner, 1, 7).await,
        409,
        "parts_limit_reached",
    );
    let refund = till.provider.create_refund(&paid, "key").await.unwrap();
    till.hear(WebhookEvent::RefundChanged(refund.id)).await;
    let paid = till.part(1, 7).await;
    refused(
        &till.pay_part(owner, 1, 8).await,
        409,
        "parts_limit_reached",
    );
    till.pay(&paid).await;
    assert!(till.move_part(7, PartStage::Live).await && till.move_part(7, PartStage::Done).await);
    till.part(1, 8).await;
}

#[sqlx::test(migrations = false)]
async fn a_part_that_ends_or_loses_who_delivers_gives_its_money_back_at_once(pool: PgPool) {
    let (till, _) = Till::paid_work(pool).await;
    let paid = till.pay(&till.part(1, 0).await).await;
    let ends = till.pay(&till.part(1, 3).await).await;
    // Of the two that nobody paid yet one was paid before its page ended.
    let (open, late) = (till.part(1, 1).await, till.part(1, 2).await);
    let charge = till.provider.complete_checkout(&late).unwrap();
    let fee = Money::new(50, Currency::Eur);
    till.provider.settle_charge(&charge, fee).unwrap();
    assert!(!till.move_part(1, PartStage::Live).await, "nobody paid");
    // The worker has just looked at the paid ones.
    till.work(0).await;
    for index in [1, 2, 3] {
        assert!(till.move_part(index, PartStage::Back).await);
    }
    till.work(0).await;
    assert!(!till.is_open(&open).await);
    assert_eq!(till.given_back().await, [ends.clone(), charge.clone()]);

    till.site.delete_account(&till.site.reporter).await;
    till.site.run_outbox().await;
    till.work(0).await;
    assert_eq!(till.given_back().await, [ends, charge, paid]);
}

#[sqlx::test(migrations = false)]
async fn a_part_has_one_page_at_a_time_with_the_price_that_holds(pool: PgPool) {
    let (till, terms) = Till::paid_work(pool.clone()).await;
    let first = till.part(1, 0).await;
    // The hub has not heard that it ran out.
    till.provider.expire_checkout(&first).await.unwrap();
    let second = till.part(1, 0).await;
    assert_ne!(first, second);

    *terms.holds.lock().unwrap() = (2, 20_000, 500);
    let third = till.part(2, 0).await;
    assert!(!till.is_open(&second).await, "it asks for the old price");
    let charged = async |session: &CheckoutId| {
        let charge = till.pay(session).await;
        till.provider.read_charge(&charge).await.unwrap().amount
    };
    assert_eq!(charged(&third).await, Money::new(20_000, Currency::Eur));

    // The provider answered no page, and the terms changed meanwhile.
    till.provider.fail_next(Fault::NotBegun);
    let none = till.pay_part(&till.site.owner, 2, 1).await;
    refused(&none, 503, "provider_unavailable");
    *terms.holds.lock().unwrap() = (3, 30_000, 500);
    let fourth = till.part(3, 1).await;
    assert_eq!(charged(&fourth).await, Money::new(30_000, Currency::Eur));
}

#[sqlx::test(migrations = false)]
async fn a_charge_in_a_page_that_is_out_of_date_goes_back_and_the_part_can_be_paid(pool: PgPool) {
    let (till, terms) = Till::paid_work(pool.clone()).await;
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let holds = |now| *terms.holds.lock().unwrap() = now;
    let block = format!("/social/blocks/{}", id(&till.org));

    // Another price, while the provider does not end the page.
    let page = till.part(1, 0).await;
    holds((2, 20_000, 1000));
    till.provider.fail_next(Fault::Refused);
    let not_old = till.pay_part(owner, 2, 0).await;
    refused(&not_old, 503, "provider_unavailable");
    let mut back = vec![till.pay(&page).await];
    // The part is in the terms no more.
    let page = till.part(2, 1).await;
    holds((0, 0, 0));
    back.push(till.pay(&page).await);
    holds((3, 30_000, 1000));
    let page = till.part(3, 2).await;
    let blocked = setup.call(&site.reporter, "PUT", &block).await;
    assert!(blocked.status.is_success(), "{:?}", blocked.body);
    back.push(till.pay(&page).await);
    let blocked = setup.call(&site.reporter, "DELETE", &block).await;
    assert!(blocked.status.is_success(), "{:?}", blocked.body);
    let page = till.part(3, 4).await;
    *terms.delivers.lock().unwrap() = owner.account;
    back.push(till.pay(&page).await);
    *terms.delivers.lock().unwrap() = site.reporter.account;
    let page = till.part(3, 3).await;
    run(&pool, "DELETE FROM organisations.verified_websites").await;
    back.push(till.pay(&page).await);
    verify(setup, &till.org).await;
    till.work(0).await;
    let given_back = async || {
        let given = till.given_back().await;
        assert!(back.iter().all(|charge| given.contains(charge)));
        given.len()
    };
    assert_eq!(given_back().await, back.len());

    // Another version with the same price is no reason.
    let page = till.part(3, 5).await;
    holds((4, 30_000, 1000));
    till.pay(&page).await;
    for index in 0..5 {
        till.pay(&till.part(4, index).await).await;
    }
    till.work(ONE_DAY).await;
    assert_eq!(given_back().await, back.len());
    let read = site.own(&site.reporter, PARTS).await;
    let read = read["payments"].as_array().unwrap().iter();
    let states: Vec<_> = read.map(|part| part["state"].clone()).collect();
    assert_eq!(states, ["paid"; 6], "no charge that went straight back");
}

#[sqlx::test(migrations = false)]
async fn a_hub_that_cannot_ask_the_terms_takes_no_charge_for_a_part(pool: PgPool) {
    let (till, terms) = Till::paid_work(pool).await;
    let page = till.part(1, 0).await;
    let charge = till.provider.complete_checkout(&page).unwrap();
    let fee = Money::new(50, Currency::Eur);
    till.provider.settle_charge(&charge, fee).unwrap();
    let holds = std::mem::replace(&mut *terms.holds.lock().unwrap(), (-1, 0, 0));
    let paid = WebhookEvent::CheckoutChanged(page);
    let told = till.tell(&paid).await;
    assert_eq!(told, StatusCode::SERVICE_UNAVAILABLE);
    *terms.holds.lock().unwrap() = holds;
    till.hear(paid).await;
    till.work(ONE_DAY).await;
    assert_eq!(till.given_back().await, []);
    let again = till.pay_part(&till.site.owner, 1, 0).await;
    refused(&again, 409, "part_paid");
}

#[sqlx::test(migrations = false)]
async fn a_partnership_is_paid_each_month_and_its_money_waits_until_the_month_is_over(
    pool: PgPool,
) {
    let (till, _) = Till::paid_work(pool).await;
    let (one, two) = tokio::join!(till.pay_month(1), till.pay_month(1));
    assert_eq!(one.status, StatusCode::OK, "{:?}", one.body);
    assert_eq!(one.json(), two.json(), "nobody pays twice");
    let (running, _) = till.begin_partnership(1).await;
    refused(&till.pay_month(1).await, 409, "part_paid");
    till.work(MONTH - 1).await;
    assert_eq!(till.months().await, [PartStage::Waits]);

    till.renew(MONTH - ONE_DAY).await;
    till.provider.set_time(till.now + MONTH);
    let charge = till.provider.charge_month(&running, true).unwrap().unwrap();
    let fee = Money::new(50, Currency::Eur);
    till.provider.settle_charge(&charge, fee).unwrap();
    till.renew(MONTH + ONE_DAY).await;
    till.work(MONTH + ONE_DAY).await;
    assert_eq!(till.months().await, [PartStage::Live, PartStage::Waits]);
    refused(&till.pay_month(1).await, 409, "part_paid");
    for day in [9, 10] {
        till.work(MONTH + day * ONE_DAY).await;
    }
    assert_eq!(till.months().await, [PartStage::Done, PartStage::Waits]);

    // Whoever delivers reads two payments of the same amount, the newest first,
    // and has the money of the month that is over.
    let read = till.site.own(&till.site.reporter, PARTS).await["payments"].clone();
    let mut sent = Vec::new();
    for month in read.as_array().unwrap() {
        assert_eq!(
            (&month["is_month"], &month["amount"], &month["request"]),
            (&json!(true), &json!(10_000), &json!(hex(&REQUEST)))
        );
        let group = uuid::Uuid::parse_str(month["id"].as_str().unwrap()).unwrap();
        let transfers = till.provider.list_transfers(&group.to_string()).await;
        sent.push(transfers.unwrap().len());
    }
    assert_eq!(sent, [0, 1]);
    assert_ne!(read[0]["part"], read[1]["part"]);
    assert_eq!(till.given_back().await, []);
}

#[sqlx::test(migrations = false)]
async fn no_month_follows_one_that_the_terms_the_sides_or_the_hub_do_not_ask_for(pool: PgPool) {
    let (mut till, terms) = Till::paid_work(pool.clone()).await;
    for (version, cause) in [
        (1, "the fee is another"),
        (2, "the page of the payer is not public"),
        (2, "the provider stopped the payer"),
        (2, "the hub is closed for paid work"),
        (2, "the money of a month went back"),
    ] {
        let (running, charge) = till.begin_partnership(version).await;
        let worker = till.worker.clone();
        match version {
            1 => *terms.holds.lock().unwrap() = (2, 20_000, 1000),
            _ if cause.contains("page") => {
                run(&pool, "DELETE FROM organisations.verified_websites").await;
            }
            _ if cause.contains("provider") => till.payer_is(AccountStatus::Disabled).await,
            _ if cause.contains("hub") => {
                let closed = ws_app::worker_state(pool.clone(), None);
                till.worker = closed.with_extension(Agreements(terms.clone()));
            }
            _ => {
                let refund = till.provider.create_refund(&charge, "key").await;
                till.hear(WebhookEvent::RefundChanged(refund.unwrap().id))
                    .await;
            }
        }
        till.renew(MONTH - 4 * ONE_DAY).await;
        assert!(till.is_running(&running).await, "{cause}: it is early");
        till.renew(MONTH - ONE_DAY).await;
        assert!(!till.is_running(&running).await, "{cause}");
        till.worker = worker;
        if cause.contains("page") {
            verify(&till.site.setup, &till.org).await;
        }
        till.payer_is(AccountStatus::Enabled).await;

        // The month that was paid runs on. After it the organisation can begin
        // anew.
        refused(&till.pay_month(2).await, 409, "part_paid");
        run(&pool, "UPDATE payments.parts SET ends_at = 1").await;
    }
    let (running, _) = till.begin_partnership(2).await;
    till.renew(MONTH - ONE_DAY).await;
    till.provider.set_time(till.now + MONTH);
    till.provider.charge_month(&running, false).unwrap();
    till.renew(MONTH).await;

    // Both sides hear that the hub asked for no further month, and the payer
    // that a charge failed. A partnership is no support.
    let told = "SELECT count(*), payload ->> 'account', payload ->> 'change' \
                FROM ws_core.events WHERE topic = 'payments.monthly_support_changed' \
                    OR payload ->> 'change' IN ('month_not_charged', 'partnership_ended') \
                GROUP BY 2, 3 ORDER BY 3, 2";
    let told: Vec<(i64, String, String)> = sqlx::query_as(told).fetch_all(&pool).await.unwrap();
    let ended = |by: &Device| (5, id(by), "partnership_ended".to_owned());
    let mut heard = vec![ended(&till.org), ended(&till.site.reporter)];
    heard.sort();
    heard.insert(0, (1, id(&till.org), "month_not_charged".to_owned()));
    assert_eq!(told, heard);
}

#[sqlx::test(migrations = false)]
async fn a_first_month_whose_terms_changed_goes_back_and_none_follows(pool: PgPool) {
    let (till, terms) = Till::paid_work(pool).await;
    let fee = Money::new(50, Currency::Eur);
    let mut back = Vec::new();
    // The hub hears of the charge from the provider or, if no event comes, the
    // worker finds it. The second time only the commission is another.
    for (version, is_told) in [(1, true), (2, false)] {
        till.provider.set_time(till.now);
        let session = till.month(version).await;
        *terms.holds.lock().unwrap() = (version + 1, 20_000, 1000 - 100 * u16::from(is_told));
        back.push(if is_told {
            till.pay(&session).await
        } else {
            let charge = till.provider.complete_checkout(&session).unwrap();
            till.provider.settle_charge(&charge, fee).unwrap();
            charge
        });
        till.renew(60 * 60).await;
        assert!(!till.is_running(&till.subscription(&session).await).await);
        till.work(60 * 60).await;
        assert_eq!(till.given_back().await, back);
    }
    let (running, _) = till.begin_partnership(3).await;
    till.renew(MONTH - ONE_DAY).await;
    assert!(till.is_running(&running).await);
}

#[sqlx::test(migrations = false)]
async fn a_page_from_before_an_end_is_not_the_one_for_the_same_terms_after_it(pool: PgPool) {
    let (till, _) = Till::paid_work(pool.clone()).await;
    till.provider.set_time(till.now);
    let before = till.month(1).await;
    let mut conn = pool.acquire().await.unwrap();
    MonthMoney::end(&PartPayments, &mut conn, &REQUEST)
        .await
        .unwrap();
    let after = till.month(1).await;
    assert!(!till.is_open(&before).await);
    till.pay(&after).await;
    till.renew(0).await;
    let running = till.subscription(&after).await;
    till.renew(MONTH - ONE_DAY).await;
    assert!(till.is_running(&running).await);
}

#[sqlx::test(migrations = false)]
async fn a_side_that_goes_before_a_part_is_paid_ends_its_page(pool: PgPool) {
    let (till, _) = Till::paid_work(pool.clone()).await;
    let (site, reporter) = (&till.site, &till.site.reporter);
    let (open, paid) = (till.part(1, 0).await, till.part(1, 2).await);
    let fee = Money::new(50, Currency::Eur);
    let early = till.provider.complete_checkout(&paid).unwrap();
    till.provider.settle_charge(&early, fee).unwrap();
    let close = "INSERT INTO identity.suspensions SELECT account, account, NULL \
                 FROM payments.payees WHERE stated_at IS NOT NULL AND stated_by IS NULL";
    run(&pool, close).await;
    let event = AccountSuspended {
        case_id: id(reporter),
        account: id(reporter),
        closed: true,
    };
    let mut tx = pool.begin().await.unwrap();
    ws_core::publish(&mut tx, &event).await.unwrap();
    tx.commit().await.unwrap();
    site.run_outbox().await;
    till.work(0).await;
    assert!(!till.is_open(&open).await);
    run(&pool, "DELETE FROM identity.suspensions").await;

    // The closing found that one page was paid. The part can be paid again.
    assert_eq!(till.given_back().await, std::slice::from_ref(&early));
    till.part(1, 2).await;

    // Whoever delivers leaves: one page ends, and one was just paid in.
    let (open, late) = (till.part(1, 0).await, till.part(1, 1).await);
    let charge = till.provider.complete_checkout(&late).unwrap();
    site.delete_account(reporter).await;
    site.run_outbox().await;
    till.provider.settle_charge(&charge, fee).unwrap();
    till.hear(WebhookEvent::CheckoutChanged(late)).await;
    till.work(0).await;
    assert!(!till.is_open(&open).await);
    assert_eq!(till.given_back().await, [early, charge]);
}

#[sqlx::test(migrations = false)]
async fn a_payer_that_ends_leaves_a_paid_part_and_no_open_page(pool: PgPool) {
    let (till, _) = Till::paid_work(pool.clone()).await;
    let (site, setup) = (&till.site, &till.site.setup);
    till.pay(&till.part(1, 0).await).await;
    let (open, late) = (till.part(1, 1).await, till.part(1, 2).await);
    let charge = till.provider.complete_checkout(&late).unwrap();
    let ended = setup.call(&site.owner, "DELETE", &path(&till.org)).await;
    assert_eq!(ended.status, StatusCode::NO_CONTENT, "{:?}", ended.body);
    site.run_outbox().await;
    let fee = Money::new(50, Currency::Eur);
    till.provider.settle_charge(&charge, fee).unwrap();
    till.hear(WebhookEvent::CheckoutChanged(late)).await;
    till.work(ONE_DAY).await;
    assert!(!till.is_open(&open).await);
    assert_eq!(till.given_back().await, [charge], "not the first one");
}

#[sqlx::test(migrations = false)]
async fn a_payment_for_a_part_is_read_by_who_delivers_and_the_owners_who_pay(pool: PgPool) {
    let (till, _) = Till::paid_work(pool).await;
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let (admin, partner) = (setup.device().await, setup.device().await);
    join(setup, owner, &admin, &path(&till.org), "admin").await;
    join(setup, owner, &partner, &path(&till.org), "owner").await;
    let mine = till.of_org(PARTS);
    for other in [&admin, &site.reporter] {
        not_acting(&setup.call(other, "GET", &mine).await);
    }
    let parts = async |by: &Device, list: &str| site.own(by, list).await["payments"].clone();
    let session = till.part(1, 0).await;
    assert_eq!(
        parts(&site.reporter, PARTS).await,
        json!([]),
        "not yet paid"
    );
    let open = parts(&partner, &mine).await[0].clone();
    assert_eq!(
        (&open["state"], &open["given_back"]),
        (&json!("open"), &Value::Null)
    );
    let charge = till.pay(&session).await;

    let mut read = parts(&site.reporter, PARTS).await[0].clone();
    let paid = json!({"pays": false, "other": id(&till.org), "amount": 10_000, "fee": 50,
                      "commission": 1000, "state": "paid", "request": hex(&REQUEST),
                      "given_back": 0, "work": {"title": "A walk", "shows": "Photo 0"}});
    for (member, value) in paid.as_object().unwrap() {
        assert_eq!(&read[member], value, "{read}");
    }
    // The export has the words with the terms.
    let in_export = |read: &Value| {
        let mut read = read.clone();
        read.as_object_mut().unwrap().remove("work");
        read.to_string()
    };
    let export = site.export(&site.reporter).await;
    assert!(export.contains(&in_export(&read)));
    let year = site.own(&site.reporter, "/payments/received/years").await;
    let total = &year["years"][0]["total"];
    let came = (&total["received"], &total["work"], &total["given_back"]);
    assert_eq!(came, (&json!(0), &json!(10_000), &json!(0)));
    (read["pays"], read["other"], read["fee"]) =
        (json!(true), json!(id(&site.reporter)), Value::Null);
    assert_eq!(parts(&partner, &mine).await, json!([read]));
    let (_, export) = setup.export_for(owner, Some(till.org.account)).await;
    let export = String::from_utf8(export.unwrap()).unwrap();
    assert!(export.contains(&in_export(&read)));

    // They read that the money went back, and no reason.
    let refund = till.provider.create_refund(&charge, "key").await;
    let refund = WebhookEvent::RefundChanged(refund.unwrap().id);
    till.hear(refund).await;
    (read["pays"], read["other"], read["fee"]) = (json!(false), json!(id(&till.org)), json!(50));
    (read["state"], read["given_back"]) = (json!("given_back"), json!(10_000));
    assert_eq!(parts(&site.reporter, PARTS).await, json!([read]));
    site.delete_account(&site.reporter).await;
    assert_eq!(parts(owner, &mine).await[0]["other"], Value::Null);
}

#[sqlx::test(migrations = false)]
async fn nobody_but_an_owner_reads_what_a_payment_between_organisations_was_for(pool: PgPool) {
    let (mut till, terms) = Till::paid_work(pool).await;
    till.opens(&SupportKind::ALL);
    let (site, setup, owner) = (&till.site, &till.site.setup, &till.site.owner);
    let maker = setup.device().await;
    let studio = voiced(setup, &maker).await;
    verify(setup, &studio).await;
    let onboarding = as_org(ONBOARDING, &studio);
    worked(&till.set_up(&maker, &onboarding, true).await);
    till.enable().await;
    *terms.delivers.lock().unwrap() = studio.account;
    till.pay(&till.part(1, 0).await).await;

    let (paid, got) = (till.of_org(PARTS), as_org(PARTS, &studio));
    for (by, list) in [(owner, &paid), (&maker, &got)] {
        let read = site.own(by, list).await["payments"][0].clone();
        assert_eq!(
            (&read["work"]["shows"], &read["given_back"]),
            (&json!("Photo 0"), &json!(0))
        );
    }
    for (org, by, list) in [(&till.org, owner, &paid), (&studio, &maker, &got)] {
        for role in ["admin", "editor", "owner"] {
            let member = setup.device().await;
            let membership = join(setup, by, &member, &path(org), role).await;
            if role == "owner" {
                assert!(site.own(&member, list).await["payments"][0]["work"].is_object());
                worked(&setup.call(&member, "DELETE", &membership).await);
            }
            not_acting(&setup.call(&member, "GET", list).await);
            assert_eq!(site.own(&member, PARTS).await["payments"], json!([]));
        }
    }
    not_acting(&setup.call(owner, "GET", &got).await);
    not_acting(&setup.call(&maker, "GET", &paid).await);
}

/// Terms of the reporter and the organisation, whose two parts the reporter
/// delivers for 100.00 euros each, as the collaborations module holds them.
struct Work {
    path: String,
    request: String,
    last_day: u64,
    /// What each part is, a post or a story.
    kind: &'static str,
}

impl Work {
    async fn without_terms(till: &mut Till) -> Self {
        let (setup, person, owner) = (&till.site.setup, &till.site.reporter, &till.site.owner);
        let request = working_together(setup, person, &till.org, owner).await;
        let work = Self {
            path: format!("/collaborations/requests/{request}"),
            request,
            last_day: setup.now().as_secs() / 86_400 + 1,
            kind: "post",
        };
        till.open_paid_work().await;
        work
    }

    /// Under the terms of two parts for 100.00 euros each.
    async fn start(till: &mut Till) -> Self {
        let work = Self::without_terms(till).await;
        work.agree(till, 1, Some(10_000)).await;
        work
    }

    /// Both sides sign the version `number` with two parts for `price` each.
    async fn agree(&self, till: &Till, number: u32, price: Option<u32>) {
        for signature in self.signed(till, number, &["A", "B"], price).await {
            worked(&till.site.setup.send(signature).await);
        }
    }

    /// The reporter writes the version `number` with the posts `shown` for
    /// `price` each.
    async fn write(&self, till: &Till, number: u32, shown: &[&str], price: Option<u32>) -> Reply {
        let part = |shows: &&str| {
            json!({"kind": self.kind, "by": "first", "shows": shows, "last_day": self.last_day,
                   "price": price})
        };
        let parts: Vec<_> = shown.iter().map(part).collect();
        let body = json!({"number": number, "owner": "first", "answer_days": 7,
            "change_rounds": 2, "public_days": 90, "shares_figures": false, "title": "A walk",
            "agreed": "", "note": "", "payer": price.map(|_| "second"), "parts": parts});
        let (setup, terms) = (&till.site.setup, format!("{}/terms", self.path));
        tell(setup, &till.site.reporter, "POST", &terms, &body).await
    }

    /// The same for 100.00 euros each. Returns the signatures of both sides.
    async fn version(&self, till: &Till, number: u32, shown: &[&str]) -> [Request<Body>; 2] {
        self.signed(till, number, shown, Some(10_000)).await
    }

    /// The same for `price` each.
    async fn signed(
        &self,
        till: &Till,
        number: u32,
        shown: &[&str],
        price: Option<u32>,
    ) -> [Request<Body>; 2] {
        let written = self.write(till, number, shown, price).await;
        self.signatures(till, number, &written)
    }

    /// The signatures of both sides under the version `number`, as `written`.
    fn signatures(&self, till: &Till, number: u32, written: &Reply) -> [Request<Body>; 2] {
        let (setup, person, owner) = (&till.site.setup, &till.site.reporter, &till.site.owner);
        assert_eq!(written.status, StatusCode::CREATED, "{:?}", written.body);
        let bytes = written.json()["versions"][0]["terms"].clone();
        let bytes = URL_SAFE_NO_PAD.decode(bytes.as_str().unwrap()).unwrap();
        let signature = |by: &Device, side: Side, path: &str| {
            let terms = SignedWords::from_bytes(&bytes).unwrap();
            let signature = TermsSignature::new(by.account, side, setup.now(), terms);
            let signature = b64(signature.sign(&by.key).unwrap().as_bytes());
            let body = json!({"number": number, "signature": signature});
            setup.signed(by, "POST", path, &body.to_string())
        };
        let path = format!("{}/signatures", self.path);
        [
            signature(person, Side::First, &path),
            signature(owner, Side::Second, &as_org(&path, &till.org)),
        ]
    }

    /// The session in which the owner can pay for a part.
    async fn page(&self, till: &Till, version: i32, index: u16) -> CheckoutId {
        let part = json!({"request": self.request, "version": version, "index": index});
        self.session(till, &part).await
    }

    /// The same for what `part` names.
    async fn session(&self, till: &Till, part: &Value) -> CheckoutId {
        let (owner, parts) = (&till.site.owner, till.of_org(PARTS));
        let reply = till.site.send(owner, "POST", &parts, part).await;
        assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
        let url = reply.json()["url"].as_str().unwrap().to_owned();
        CheckoutId::new(url.rsplit('/').next().unwrap().to_owned())
    }

    /// The reporter writes the version `number` as a partnership for 100.00 euros
    /// a month. Returns the signatures of both sides.
    async fn partnership(&self, till: &Till, number: u32) -> [Request<Body>; 2] {
        let part = json!({"kind": "post", "by": "first", "shows": "A lake.", "last_day": 0});
        let body = json!({"number": number, "owner": "second", "answer_days": 0,
            "change_rounds": 0, "public_days": 90, "shares_figures": false, "title": "Walks",
            "agreed": "", "note": "", "payer": "second", "monthly": {"fee": 10_000},
            "parts": [part]});
        let (setup, terms) = (&till.site.setup, format!("{}/terms", self.path));
        let written = tell(setup, &till.site.reporter, "POST", &terms, &body).await;
        self.signatures(till, number, &written)
    }

    /// The owner pays the first month of the version 1 at the start.
    async fn first_month(&self, till: &Till) -> SubscriptionId {
        till.provider.set_time(till.now);
        let month = json!({"request": self.request, "version": 1});
        let session = self.session(till, &month).await;
        till.pay(&session).await;
        till.renew(0).await;
        till.subscription(&session).await
    }

    /// The owner pays for the part `index` of the version `version`.
    async fn pay(&self, till: &Till, version: i32, index: u16) -> ChargeId {
        till.pay(&self.page(till, version, index).await).await
    }

    /// The reporter submits `content`, a post or story, for the part `index` of
    /// the version `number`. Returns its id.
    async fn submit(&self, till: &Till, (number, index): (u32, u16), content: &[u8]) -> String {
        let body = json!({"number": number, "part": index, self.kind: b64(content)});
        let (site, drafts) = (&till.site, format!("{}/drafts", self.path));
        worked(&tell(&site.setup, &site.reporter, "POST", &drafts, &body).await);
        ContentId::of(content).to_text()
    }

    /// The same, and the owner approves it.
    async fn approve(&self, till: &Till, part: (u32, u16), content: &[u8]) -> String {
        let (setup, owner) = (&till.site.setup, &till.site.owner);
        let id = self.submit(till, part, content).await;
        let approval = format!("{}/drafts/{id}/approval", self.path);
        worked(
            &setup
                .call(owner, "POST", &as_org(&approval, &till.org))
                .await,
        );
        id
    }

    /// The id of the project that the terms made.
    async fn project(&self, pool: &PgPool) -> String {
        let project = "SELECT encode(project, 'hex') FROM collaborations.requests";
        sqlx::query_scalar(project).fetch_one(pool).await.unwrap()
    }

    /// The id of a private project of the reporter alone.
    async fn own_project(&self, site: &Site) -> String {
        let body = json!({"name": "Notes", "creation_key": "0d".repeat(16)});
        let made = tell(&site.setup, &site.reporter, "POST", "/projects", &body).await;
        made.json()["id"].as_str().unwrap().to_owned()
    }

    /// The part `index` as the owner reads it, after the worker looked twice
    /// whether everybody can read what is live.
    async fn part(&self, till: &Till, index: usize) -> Value {
        for _ in 0..2 {
            let looked = ws_collaborations::watch_live_parts(&till.worker).await;
            assert_eq!(looked, Ok(()));
        }
        let parts = as_org(&format!("{}/parts", self.path), &till.org);
        till.site.own(&till.site.owner, &parts).await["parts"][index].clone()
    }

    /// Where the money of each part is, as the owner reads it.
    async fn money(&self, till: &Till) -> Vec<Value> {
        let parts = as_org(&format!("{}/parts", self.path), &till.org);
        let read = till.site.own(&till.site.owner, &parts).await;
        let parts = read["parts"].as_array().unwrap().iter();
        parts.map(|part| part["money"].clone()).collect()
    }
}

/// Puts the clock of the hub `days` ahead. The hub that goes on takes no new
/// prices.
async fn later(till: &mut Till, days: u64) {
    let later = till.site.setup.now().as_secs() + days * 86_400;
    sqlx::query("UPDATE identity.clock SET value = $1")
        .bind(i64::try_from(later).unwrap())
        .execute(till.site.setup.state.pool())
        .await
        .unwrap();
    let clock = Arc::new(ManualClock::new(later));
    let verifier = IdentityVerifier::with_clock(till.site.setup.audience, clock.clone());
    let state = till.site.setup.state.clone().with_extension(VoicesOpen);
    let state = state.with_request_verifier(verifier);
    till.site.setup.app = with_payments(&state, &till.service);
    till.site.setup.clock = Some(clock);
}

/// With what both modules hold.
#[sqlx::test(migrations = false)]
async fn a_side_ends_a_partnership_and_the_payer_confirms_the_paid_month(pool: PgPool) {
    let mut till = Till::start(pool).await;
    let work = Work::without_terms(&mut till).await;
    for signature in work.partnership(&till, 1).await {
        worked(&till.site.setup.send(signature).await);
    }
    let (setup, person) = (&till.site.setup, &till.site.reporter);
    let at = format!("{}/partnership", work.path);
    let of_org = as_org(&at, &till.org);
    let read = async |till: &Till| till.site.own(&till.site.owner, &of_org).await;
    let before = read(&till).await;
    assert_eq!(
        (&before["state"], &before["payable"], &before["months"]),
        (&json!("not_paid"), &json!(true), &json!([]))
    );

    let running = work.first_month(&till).await;
    let paid = (till.site.own(&till.site.owner, &till.of_org(PARTS))).await;
    let work_of_month = json!({"title": "Walks", "shows": null});
    assert_eq!(paid["payments"][0]["work"], work_of_month);
    let paid = read(&till).await;
    assert_eq!(
        (&paid["state"], &paid["payable"]),
        (&json!("running"), &json!(false))
    );
    let paid = &paid["months"][0];
    assert_eq!(
        (&paid["money"], &paid["ends_at"], &paid["confirm_by"]),
        (&json!("paid"), &json!(till.now + MONTH), &Value::Null)
    );

    // The person publishes for it. The label and the partnership are asked for a
    // post and for a story alike.
    let partnership = json!(work.request);
    let post = |has_label| {
        let blocks = vec![Block::Text(TextBlock::new("A lake.").unwrap())];
        let post = Post::new(person.account, setup.now(), None, blocks).unwrap();
        published(&post.with_paid_partnership(has_label), person)
    };
    let story = |has_label| {
        let text = StoryContent::Text(TextBlock::new("At the lake.").unwrap());
        let story = Story::new(person.account, setup.now(), text).unwrap();
        let story = story.with_paid_partnership(has_label).sign(&person.key);
        story.unwrap().as_bytes().to_vec()
    };
    let put_both = async |has_label, partnership: &Value| {
        let (path, body) = post(has_label);
        let mut body: Value = serde_json::from_str(&body).unwrap();
        body["partnership"] = partnership.clone();
        let post = put(setup, person, &(path, body.to_string())).await;
        let beside = json!({"partnership": partnership});
        let story = stories::put_with(setup, person, &story(has_label), beside).await;
        [post, story]
    };
    for reply in put_both(false, &partnership).await {
        refused(&reply, 422, "missing_partnership_label");
    }
    for reply in put_both(true, &json!("0b".repeat(16))).await {
        refused(&reply, 409, "partnership_not_running");
    }
    let mut ids = Vec::new();
    for (reply, name) in (put_both(true, &partnership).await.iter()).zip(["post_id", "story_id"]) {
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        ids.push(json!([name, reply.json()[name]]));
    }
    let payer = json!(id(&till.org));
    let one = format!("/posts/{}", ids[0][1].as_str().unwrap());
    let read_post = till.site.own(person, &one).await;
    assert_eq!(read_post["paid_by"], payer);
    assert_eq!(
        stories::live(setup, person).await["stories"][0]["paid_by"],
        payer
    );
    let counted = read(&till).await["months"][0]["posts"].clone();
    let mut counted: Vec<_> = (counted.as_array().unwrap().iter())
        .map(|post| match &post["post_id"] {
            Value::Null => json!(["story_id", post["story_id"]]),
            id => json!(["post_id", id]),
        })
        .collect();
    counted.sort_by_key(Value::to_string);
    assert_eq!(counted, ids);

    let confirm = as_org(&format!("{at}/confirm"), &till.org);
    let month = json!({"month": paid["id"]});
    let early = tell(setup, &till.site.owner, "POST", &confirm, &month).await;
    refused(&early, 409, "month_open");

    let ended = setup.call(person, "POST", &format!("{at}/end")).await;
    worked(&ended);
    assert_eq!(ended.json()["state"], "ending");
    till.renew(ONE_DAY).await;
    assert!(!till.is_running(&running).await);
    let over = MONTH + ONE_DAY;
    till.work(over).await;
    let read_now = read(&till).await["months"][0].clone();
    assert_eq!(
        (&read_now["money"], &read_now["confirm_by"]),
        (&json!("paid"), &json!(till.now + over + 7 * ONE_DAY))
    );
    let site = &till.site;
    site.run_outbox().await;
    let heard = told(site, &site.owner, &as_org(NOTIFICATIONS, &till.org)).await;
    for kind in ["month_over", "partnership_ended"] {
        let about = json!({"kind": kind, "request": work.request}).to_string();
        assert!(heard.contains(&about), "{heard:?}");
    }

    let export = site.export(&site.reporter).await;
    assert!(export.contains("partnership_end"), "{export}");

    later(&mut till, 32).await;
    let (setup, owner) = (&till.site.setup, &till.site.owner);
    let confirmed = tell(setup, owner, "POST", &confirm, &month).await;
    worked(&confirmed);
    let confirmed = confirmed.json();
    assert_eq!(
        (&confirmed["state"], &confirmed["months"][0]["money"]),
        (&json!("over"), &json!("released"))
    );
    till.work(over).await;
    assert_eq!(till.given_back().await, []);
}

/// A publication holds the hub clock when it counts for the partnership, and a
/// signature under new terms holds the request when it moves the clock.
#[sqlx::test(migrations = false)]
async fn a_publication_for_a_partnership_and_a_signature_do_not_block_each_other(pool: PgPool) {
    let mut till = Till::start(pool.clone()).await;
    let work = Work::without_terms(&mut till).await;
    for signature in work.partnership(&till, 1).await {
        worked(&till.site.setup.send(signature).await);
    }
    work.first_month(&till).await;
    let [signature, _] = work.partnership(&till, 2).await;
    let mut before = pool.begin().await.unwrap();
    let request = "SELECT 1 FROM collaborations.requests FOR UPDATE";
    sqlx::query(request).execute(&mut *before).await.unwrap();
    let publishes = async {
        // The check of who signs moves the clock too. It is over once the signature
        // waits for the request.
        lock_waiters(&pool, 1).await;
        run(&pool, "UPDATE identity.clock SET value = value - 60").await;
        let mut publication = pool.begin().await.unwrap();
        let clock = "SELECT 1 FROM identity.clock FOR NO KEY UPDATE";
        sqlx::query(clock).execute(&mut *publication).await.unwrap();
        before.rollback().await.unwrap();
        lock_waiters(&pool, 1).await;
        let post = ForPartnership {
            request: &parse_hex(work.request.as_bytes()).unwrap(),
            author: &till.site.reporter.account,
            content: &ContentId::of(b"A lake."),
            kind: PartKind::Post,
            at: till.site.setup.now(),
        };
        let drafts = till.state.collaboration_drafts().unwrap();
        let payer = drafts.counts_for_partnership(&till.state, &mut publication, post);
        assert_eq!(payer.await.unwrap(), Some(till.org.account));
        publication.commit().await.unwrap();
    };
    let (signed, ()) = tokio::join!(till.site.setup.send(signature), publishes);
    worked(&signed);
}

/// With what both modules hold.
#[sqlx::test(migrations = false)]
async fn a_partnership_waits_while_the_charge_for_the_next_month_fails(pool: PgPool) {
    let mut till = Till::start(pool).await;
    let work = Work::without_terms(&mut till).await;
    for signature in work.partnership(&till, 1).await {
        worked(&till.site.setup.send(signature).await);
    }
    let running = work.first_month(&till).await;
    till.renew(MONTH - ONE_DAY).await;
    till.provider.set_time(till.now + MONTH);
    till.provider.charge_month(&running, false).unwrap();
    till.renew(MONTH).await;
    later(&mut till, 31).await;
    let at = format!("{}/partnership", work.path);
    let stands = async |till: &Till| {
        let person = till.site.own(&till.site.reporter, &at).await;
        let of_org = as_org(&at, &till.org);
        assert_eq!(till.site.own(&till.site.owner, &of_org).await, person);
        let months = person["months"].as_array().unwrap().len();
        json!([person["state"], person["payable"], months])
    };
    assert_eq!(stands(&till).await, json!(["waiting", false, 1]));

    let charge = till.provider.charge_month(&running, true).unwrap().unwrap();
    let fee = Money::new(50, Currency::Eur);
    till.provider.settle_charge(&charge, fee).unwrap();
    till.renew(MONTH + ONE_DAY).await;
    assert_eq!(stands(&till).await, json!(["running", false, 2]));
}

/// The reporter publishes an approved part and the organisation takes its money
/// back at the same time, in either order. The first of the two counts.
#[sqlx::test(migrations = false)]
async fn a_paid_part_goes_live_or_its_money_goes_back(pool: PgPool) {
    let mut till = Till::start(pool.clone()).await;
    let work = Work::start(&mut till).await;
    let mut parts = Vec::new();
    for index in 0..2 {
        let charge = work.pay(&till, 1, index).await;
        let (setup, person) = (&till.site.setup, &till.site.reporter);
        let blocks = vec![Block::Text(
            TextBlock::new(&format!("Harbour {index}.")).unwrap(),
        )];
        let post = Post::new(person.account, setup.now(), None, blocks).unwrap();
        let post = post.with_paid_partnership(true).sign(&person.key).unwrap();
        work.approve(&till, (1, index), post.as_bytes()).await;
        parts.push((index, charge, post));
    }
    // The days to publish what was approved are over, and the hub takes no new
    // prices any more.
    later(&mut till, 4).await;
    let (setup, person, owner) = (&till.site.setup, &till.site.reporter, &till.site.owner);
    let mut refunded = Vec::new();
    let ran = parts[0].1.clone();
    let public = ContentId::of(parts[0].2.as_bytes()).to_text();
    for (index, charge, post) in parts {
        let live_first = index == 0;
        let mut other = pool.begin().await.unwrap();
        let lock = "SELECT 1 FROM collaborations.requests FOR UPDATE";
        sqlx::query(lock).execute(&mut *other).await.unwrap();
        let goes_live = async {
            if !live_first {
                lock_waiters(&pool, 1).await;
            }
            let id = ContentId::of(post.as_bytes()).to_text();
            let body = json!({"post": b64(post.as_bytes())}).to_string();
            put(setup, person, &(format!("/posts/{id}"), body)).await
        };
        let goes_back = async {
            if live_first {
                lock_waiters(&pool, 1).await;
            }
            let back = as_org(&format!("{}/parts/return", work.path), &till.org);
            tell(
                setup,
                owner,
                "POST",
                &back,
                &json!({"number": 1, "part": index}),
            )
            .await
        };
        let release = async {
            lock_waiters(&pool, 2).await;
            other.commit().await.unwrap();
        };
        let (live, back, ()) = tokio::join!(goes_live, goes_back, release);
        if live_first {
            assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);
            refused(&back, 409, "part_live");
        } else {
            assert_eq!(back.status, StatusCode::OK, "{:?}", back.body);
            refused(&live, 409, "draft_not_approved");
            refunded.push(charge);
        }
        till.work(0).await;
        assert_eq!(till.given_back().await, refunded);
    }
    // The seven days begin with the publication, by the clock of the hub.
    till.work(8 * ONE_DAY).await;
    assert_eq!(work.money(&till).await, ["paid", "returned"]);
    till.work(12 * ONE_DAY).await;
    assert_eq!(work.money(&till).await, ["released", "returned"]);
    assert_eq!(till.given_back().await, refunded);

    // Every read says who paid, also after their bank took the money back.
    let dispute = till.provider.open_dispute(&ran, 10_000, 1500).unwrap();
    let lost = DisputeStatus::Lost;
    till.provider.end_dispute(&dispute, lost).unwrap();
    till.hear(WebhookEvent::DisputeChanged(dispute)).await;
    let payer = json!(id(&till.org));
    let (site, own) = (&till.site, post_of(setup, person, person).await);
    let one = format!("/posts/{public}");
    let lists = [
        one.clone(),
        format!("/posts/by-account/{}", id(person)),
        "/posts/search?q=harbour".to_owned(),
    ];
    let named = async || {
        let mut named = Vec::new();
        for path in &lists {
            let read = site.own(person, path).await;
            let posts = read["posts"].as_array().cloned();
            let posts = posts.unwrap_or_else(|| vec![read.clone()]);
            let post = posts.iter().find(|post| post["post_id"] == json!(public));
            named.push(post.unwrap()["paid_by"].clone());
        }
        named
    };
    assert_eq!(named().await, vec![payer.clone(); 3]);
    let unpaid = site.own(person, &format!("/posts/{own}")).await;
    assert_eq!(unpaid["paid_by"], Value::Null);

    // While the page is not public only staff, who judge the label, read it.
    let words = json!({"post_id": public, "category": "unlabelled_ad"});
    worked(&site.report_of(owner, words).await);
    let cases = site.staff("GET", "/moderation/cases", None).await;
    let case_id = cases["cases"][0]["case_id"].as_str().unwrap();
    run(&pool, HIDDEN_PAGE).await;
    assert_eq!(named().await, vec![Value::Null; 3]);
    let case = format!("/moderation/cases/{case_id}/post");
    assert_eq!(site.staff("GET", &case, None).await["paid_by"], payer);
    let paid_by = format!(r#""paid_by":{payer}"#);
    assert_eq!(site.export(person).await.matches(&paid_by).count(), 1);

    let ended = setup.call(owner, "DELETE", &path(&till.org)).await;
    assert_eq!(ended.status, StatusCode::NO_CONTENT, "{:?}", ended.body);
    site.run_outbox().await;
    assert!(!site.export(person).await.contains(r#""paid_by""#));
}

/// A new member of staff with `role`: their key and their id.
async fn member(site: &Site, role: &str) -> (SigningKey, String) {
    let key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let member = json!({"key": b64(key.verifying_key().as_bytes()), "roles": [role]});
    let enrolled = site.staff("POST", "/staff/members", Some(member)).await;
    (key, text(&enrolled["staff"]))
}

/// The organisation objects to the only month of a partnership. Staff read what
/// counts for it, and give the money back.
#[sqlx::test(migrations = false)]
async fn staff_decide_where_the_money_of_a_month_goes_after_an_objection(pool: PgPool) {
    let mut till = Till::start(pool).await;
    let work = Work::without_terms(&mut till).await;
    for signature in work.partnership(&till, 1).await {
        worked(&till.site.setup.send(signature).await);
    }
    let running = work.first_month(&till).await;
    let (site, org) = (&till.site, &till.org);
    let (setup, person, owner) = (&site.setup, &site.reporter, &site.owner);
    let words = vec![Block::Text(TextBlock::new("A lake.").unwrap())];
    let post = Post::new(person.account, setup.now(), None, words).unwrap();
    let (path, body) = published(&post.with_paid_partnership(true), person);
    let mut body: Value = serde_json::from_str(&body).unwrap();
    body["partnership"] = json!(work.request);
    let live = put(setup, person, &(path, body.to_string())).await;
    assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);
    let at = format!("{}/partnership", work.path);
    till.renew(MONTH - ONE_DAY).await;
    till.provider.set_time(till.now + MONTH);
    let charge = till.provider.charge_month(&running, true).unwrap().unwrap();
    let fee = Money::new(50, Currency::Eur);
    till.provider.settle_charge(&charge, fee).unwrap();
    till.renew(MONTH + ONE_DAY).await;
    till.work(MONTH + ONE_DAY).await;

    // The first of the two that are paid.
    let of_org = as_org(&at, org);
    let month = async || site.own(owner, &of_org).await["months"][1].clone();
    let over = month().await;
    assert_eq!(over["posts"][0]["post_id"], live.json()["post_id"]);
    let said = |text: &str| json!({"part": over["id"], "text": text});
    let objections = as_org(&format!("{}/objections", work.path), org);
    let objected = tell(setup, owner, "POST", &objections, &said("One is too few.")).await;
    worked(&objected);
    let answer = format!("{}/objections/answer", work.path);
    worked(&tell(setup, person, "POST", &answer, &said("It says one.")).await);

    let finance = member(site, "finance").await;
    let staff = async |method, path: &str, body| {
        let path = format!("/collaborations/objections{path}");
        staff_call(setup, (&finance.0, &finance.1), method, &path, body).await
    };
    let open = staff("GET", "", None).await.1["objections"][0].clone();
    let path = format!("/{}", text(&open["id"]));
    let case = staff("GET", &path, None).await.1;
    let counts = json!({"begins_at": over["begins_at"], "ends_at": over["ends_at"],
                        "posts": over["posts"]});
    assert_eq!((&case["index"], &case["month"]), (&Value::Null, &counts));
    let back = json!({"outcome": "returned", "reason": "The terms owe two."});
    let (status, refusal) = staff("POST", &format!("{path}/decision"), Some(back)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{refusal}");
    till.work(MONTH + ONE_DAY).await;
    assert_eq!(till.given_back().await.len(), 1);
    let now = month().await;
    let decision = &now["objection"]["decision"];
    assert_eq!(
        (&now["money"], &decision["outcome"]),
        (&json!("returned"), &json!("returned"))
    );
}

/// The clock of the hub is ahead of the one of the database, by which the payments
/// module works. An earlier hub let that module count from its own.
#[sqlx::test(migrations = false)]
async fn the_money_of_a_part_goes_at_the_second_that_whoever_paid_reads(pool: PgPool) {
    let mut till = Till::start(pool.clone()).await;
    let work = Work::start(&mut till).await;
    let (setup, person) = (&till.site.setup, &till.site.reporter);
    let mut read = Vec::new();
    for index in 0..2 {
        work.pay(&till, 1, index).await;
        run(&pool, "UPDATE identity.clock SET value = value + 30").await;
        let words = vec![Block::Text(TextBlock::new("At the harbour.").unwrap())];
        let post = Post::new(person.account, setup.now(), None, words).unwrap();
        let post = post.with_paid_partnership(true).sign(&person.key).unwrap();
        let post_id = work.approve(&till, (1, index), post.as_bytes()).await;
        let body = json!({"post": b64(post.as_bytes())}).to_string();
        let live = put(setup, person, &(format!("/posts/{post_id}"), body)).await;
        assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);
        if index == 0 {
            let earlier = "UPDATE payments.parts SET live_at = live_at - 40 WHERE live_at > 0";
            run(&pool, earlier).await;
        }
        let part = work.part(&till, index.into()).await;
        let until = part["object_until"].as_i64().unwrap();
        // A part that the hub withholds reads exactly these days too.
        assert_eq!(part["drafts"][0]["live_at"], until - 7 * 86_400, "{part}");
        read.push(until);
    }
    let told = "SELECT (payload ->> 'object_until')::bigint FROM ws_core.events \
                WHERE topic = 'collaborations.part_live' ORDER BY 1";
    let told: Vec<i64> = sqlx::query_scalar(told).fetch_all(&pool).await.unwrap();
    assert_eq!(
        told[1], read[1],
        "the notice names the end that the page names"
    );
    for (until, before, after) in [
        (read[0], ["paid", "paid"], ["released", "paid"]),
        (read[1], ["released", "paid"], ["released", "released"]),
    ] {
        till.work(until - 1 - till.now).await;
        assert_eq!(work.money(&till).await, before);
        // The worker looks at each once an hour.
        run(&pool, "UPDATE payments.transfer_intents SET next_try = 0").await;
        till.work(until - till.now).await;
        assert_eq!(work.money(&till).await, after);
    }
}

/// Of three live parts one is a story whose day is over, and of one the hub said
/// before that it is gone. Nobody paid for the fourth.
#[sqlx::test(migrations = false)]
async fn whoever_paid_hears_that_a_live_part_went_with_its_author_and_can_object(pool: PgPool) {
    let mut till = Till::start(pool.clone()).await;
    let work = Work::start(&mut till).await;
    for signature in work.version(&till, 2, &["A", "B", "C", "D"]).await {
        worked(&till.site.setup.send(signature).await);
    }
    let (site, org) = (&till.site, &till.org);
    let (setup, person, owner) = (&site.setup, &site.reporter, &site.owner);
    let (mut charges, mut posts) = (Vec::new(), Vec::new());
    for index in 0..3 {
        charges.push(work.pay(&till, 2, index).await);
        let words = vec![Block::Text(TextBlock::new("At the harbour.").unwrap())];
        let post = Post::new(person.account, setup.now(), None, words).unwrap();
        let post = post.with_paid_partnership(true).sign(&person.key).unwrap();
        let post_id = work.approve(&till, (2, index), post.as_bytes()).await;
        let body = json!({"post": b64(post.as_bytes())}).to_string();
        let live = put(setup, person, &(format!("/posts/{post_id}"), body)).await;
        assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);
        posts.push(ContentId::of(post.as_bytes()).to_bytes().to_vec());
    }
    let live = work.part(&till, 0).await;
    for (change, post) in [
        ("kind = 2, live_at = live_at - 86400", &posts[1]),
        ("gone_at = live_at + 1", &posts[2]),
    ] {
        let change = format!("UPDATE collaborations.drafts SET {change} WHERE content_id = $1");
        let change = sqlx::query(sqlx::AssertSqlSafe(change)).bind(post);
        assert_eq!(change.execute(&pool).await.unwrap().rows_affected(), 1);
    }

    site.delete_account(person).await;
    site.run_outbox().await;
    let gone = json!({"kind": "part_gone", "request": work.request}).to_string();
    let heard = told(site, owner, &as_org(NOTIFICATIONS, org)).await;
    assert!(heard.contains(&gone), "{heard:?}");
    let part = work.part(&till, 0).await;
    assert_eq!(part["drafts"], json!([]));
    for same in ["money", "object_until"] {
        assert_eq!(part[same], live[same], "{part}");
    }
    let told = "SELECT count(*) FROM ws_core.events WHERE payload ->> 'change' = 'part_gone'";
    let told: i64 = sqlx::query_scalar(told).fetch_one(&pool).await.unwrap();
    assert_eq!(told, 1);
    let unpaid = json!({"request": work.request, "version": 2, "index": 3});
    let refusal = tell(setup, owner, "POST", &till.of_org(PARTS), &unpaid).await;
    refused(&refusal, 409, "cannot_receive");

    let objection = json!({"part": part["key"], "text": "The post is gone."});
    let objections = as_org(&format!("{}/objections", work.path), org);
    worked(&tell(setup, owner, "POST", &objections, &objection).await);
    let later = "UPDATE collaborations.objections SET objected_at = objected_at - 8 * 86400";
    run(&pool, later).await;
    let finance = member(site, "finance").await;
    let staff = async |method, path: &str, body| {
        let path = format!("/collaborations/objections{path}");
        staff_call(setup, (&finance.0, &finance.1), method, &path, body).await
    };
    let open = staff("GET", "", None).await.1["objections"][0].clone();
    let back = json!({"outcome": "returned", "reason": "Nobody can read it."});
    let decision = format!("/{}/decision", text(&open["id"]));
    let (status, refusal) = staff("POST", &decision, Some(back)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{refusal}");
    till.work(9 * ONE_DAY).await;
    assert_eq!(
        work.money(&till).await,
        ["returned", "released", "released", "not_paid"]
    );
    assert_eq!(till.given_back().await, charges[..1]);
}

/// The organisation objects to a live part and to the third draft of another. The
/// reporter answers the first objection, and not the second. Staff who are there
/// for money decide.
#[sqlx::test(migrations = false)]
async fn staff_decide_where_the_money_of_a_part_goes_after_an_objection(pool: PgPool) {
    let mut till = Till::start(pool.clone()).await;
    let work = Work::start(&mut till).await;
    let (site, org) = (&till.site, &till.org);
    let (setup, person, owner) = (&site.setup, &site.reporter, &site.owner);
    let finance = &member(site, "finance").await;
    let moderator = &member(site, "moderator").await;
    let staff = async |by: &(SigningKey, String), method, path: &str, body| {
        let path = format!("/collaborations/objections{path}");
        staff_call(setup, (&by.0, by.1.as_str()), method, &path, body).await
    };
    let of_org = |path: &str| as_org(&format!("{}/{path}", work.path), org);
    let mut charges = Vec::new();
    for index in 0..2 {
        charges.push(work.pay(&till, 1, index).await);
        let post = |words: &str| {
            let words = vec![Block::Text(TextBlock::new(words).unwrap())];
            let post = Post::new(person.account, setup.now(), None, words).unwrap();
            post.with_paid_partnership(true).sign(&person.key).unwrap()
        };
        if index == 0 {
            let post = post("At the harbour.");
            let post_id = work.approve(&till, (1, index), post.as_bytes()).await;
            let body = json!({"post": b64(post.as_bytes())}).to_string();
            let live = put(setup, person, &(format!("/posts/{post_id}"), body)).await;
            assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);
        } else {
            for words in ["Moss.", "More moss."] {
                let draft = work.submit(&till, (1, index), post(words).as_bytes()).await;
                let changes = of_org(&format!("drafts/{draft}/changes"));
                let note = json!({"note": "Less moss."});
                worked(&tell(setup, owner, "POST", &changes, &note).await);
            }
            work.submit(&till, (1, index), post("Only moss.").as_bytes())
                .await;
        }
        let part = site.own(owner, &of_org("parts")).await["parts"][usize::from(index)].clone();
        if index == 0 {
            // As of one that is withheld: to the second since the publication.
            let first_day = part["drafts"][0]["live_at"].as_i64().unwrap();
            assert_eq!(part["object_until"], first_day + 7 * 86_400, "{part}");
        } else {
            assert_eq!(part["object_until"], Value::Null, "{part}");
        }
        let body = json!({"part": part["key"], "text": "It names no studio."});
        worked(&tell(setup, owner, "POST", &of_org("objections"), &body).await);
        if index == 0 {
            let open = staff(finance, "GET", "", None).await.1["objections"].clone();
            let early = json!({"outcome": "returned", "reason": "Nobody answered."});
            let path = format!("/{}/decision", text(&open[0]["id"]));
            let (status, waits) = staff(finance, "POST", &path, Some(early)).await;
            assert_eq!(
                (status.as_u16(), &waits["code"]),
                (409, &json!("objection_waits"))
            );
            let body = json!({"part": part["key"], "text": "The last line names it."});
            let answer = format!("{}/objections/answer", work.path);
            suspend(setup, person).await;
            worked(&tell(setup, person, "POST", &answer, &body).await);
            run(&pool, "DELETE FROM identity.suspensions").await;
        }
    }
    site.run_outbox().await;
    let about = |kind: &str| json!({"kind": kind, "request": work.request}).to_string();
    let heard = told(site, person, NOTIFICATIONS).await;
    assert!(heard.contains(&about("part_objected")), "{heard:?}");
    // Nobody waits for ever.
    let later = "UPDATE collaborations.objections SET objected_at = objected_at - 8 * 86400";
    run(&pool, later).await;
    till.work(8 * ONE_DAY).await;
    assert_eq!(work.money(&till).await, ["objected", "objected"]);
    assert_eq!(till.given_back().await, []);

    let (status, refusal) = staff(moderator, "GET", "", None).await;
    assert_eq!(
        (status.as_u16(), &refusal["code"]),
        (403, &json!("missing_permission"))
    );
    // The bank asked for two days, and asks again since both objections.
    let asked = "UPDATE payments.parts SET asked_days = 2, asks_since = 1";
    run(&pool, asked).await;
    let open = staff(finance, "GET", "", None).await.1["objections"].clone();
    let open = open.as_array().unwrap();
    assert_eq!(open.len(), 2);
    for one in open {
        let path = format!("/{}", text(&one["id"]));
        let (_, case) = staff(finance, "GET", &path, None).await;
        assert_eq!(
            [&case["first"], &case["second"]],
            [&json!(id(person)), &json!(id(org))]
        );
        assert_eq!(
            [&case["payer"], &case["can_decide"]],
            [&json!("second"), &json!(true)]
        );
        let is_answered = one["answered"] == true;
        let said = &case["objection"]["statement"];
        assert_eq!(*said == "The last line names it.", is_answered);
        assert_eq!(case["index"], u8::from(!is_answered));
        assert_eq!(case["last_day"], work.last_day + 2);
        let drafts = case["drafts"].as_array().unwrap();
        let words: Vec<_> = drafts.iter().map(|draft| &draft["words"]).collect();
        let is_live = drafts[0]["draft"]["live_at"].is_i64();
        assert_eq!(is_live, is_answered, "{case}");
        if is_live {
            assert_eq!(words, [&Value::Null]);
        } else {
            assert_eq!(words, [&json!("Only moss."), &Value::Null, &Value::Null]);
        }
        let outcome = if is_answered { "released" } else { "returned" };
        let body = |reason: &str| Some(json!({"outcome": outcome, "reason": reason}));
        let decision = format!("{path}/decision");
        for _ in 0..2 {
            let (status, _) = staff(finance, "POST", &decision, body("As agreed.")).await;
            assert_eq!(status, StatusCode::NO_CONTENT);
        }
        let (status, other) = staff(finance, "POST", &decision, body("Moss.")).await;
        assert_eq!(
            (status.as_u16(), &other["code"]),
            (409, &json!("objection_closed"))
        );
    }
    let left = staff(finance, "GET", "", None).await.1;
    assert_eq!(left, json!({"objections": []}));
    till.work(9 * ONE_DAY).await;
    assert_eq!(work.money(&till).await, ["released", "returned"]);
    assert_eq!(till.given_back().await, charges[1..]);
    let decided = site.own(person, &format!("{}/parts", work.path)).await;
    let decided = decided["parts"][1]["objection"]["decision"].clone();
    let read = [&decided["outcome"], &decided["reason"]];
    assert_eq!(read, [&json!("returned"), &json!("As agreed.")]);
    let log = "SELECT action FROM staff.log WHERE action LIKE 'objection_%' ORDER BY seq";
    let log: Vec<String> = sqlx::query_scalar(log).fetch_all(&pool).await.unwrap();
    assert_eq!(log, ["objection_read", "objection_decide"].repeat(2));
    site.run_outbox().await;
    for (by, list) in [
        (person, NOTIFICATIONS.to_owned()),
        (owner, as_org(NOTIFICATIONS, org)),
    ] {
        let heard = told(site, by, &list).await;
        assert!(heard.contains(&about("objection_decided")), "{heard:?}");
    }
}

/// Two parts go live and the project's owner archives it, all at once, while
/// each waits for the collaboration.
#[sqlx::test(migrations = false)]
async fn the_first_paid_part_takes_its_project_public(pool: PgPool) {
    let mut till = Till::start(pool.clone()).await;
    let work = Work::start(&mut till).await;
    let (site, project) = (&till.site, work.project(&pool).await);
    let (setup, person) = (&site.setup, &site.reporter);
    let path = format!("/projects/{project}");
    let member = setup.device().await;
    let place = invited(setup, person, &member, &path, "contributor").await;
    let read = site.own(&member, "/projects/invitations").await["invitations"][0].clone();
    let promise = [&read["public_at"], &read["public_with_part"]];
    assert_eq!(promise, [&Value::Null, &json!(true)]);
    worked(
        &setup
            .call(&member, "POST", &format!("{place}/accept"))
            .await,
    );
    let other = post_by(setup, &member, &member, "Moss.");
    let created = put(setup, &member, &at(&other, [None, Some(&project)])).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
    refused(&setup.send(get(&other.0)).await, 404, "post_not_found");

    let mut parts = Vec::new();
    for index in 0..2 {
        work.pay(&till, 1, index).await;
        let words = TextBlock::new(&format!("At {index}.")).unwrap();
        let post = Post::new(person.account, setup.now(), None, vec![Block::Text(words)]);
        let post = post.unwrap().with_paid_partnership(true).sign(&person.key);
        let post = post.unwrap();
        let id = work.approve(&till, (1, index), post.as_bytes()).await;
        let body = json!({"post": b64(post.as_bytes())}).to_string();
        parts.push((format!("/posts/{id}"), body));
    }
    let inside = at(&parts[0], [None, Some(&project)]);
    let mut held = pool.begin().await.unwrap();
    let lock = "SELECT 1 FROM collaborations.requests FOR UPDATE";
    sqlx::query(lock).execute(&mut *held).await.unwrap();
    let archive = format!("{path}/archive");
    let (first, second, archived, ()) = tokio::join!(
        put(setup, person, &inside),
        async {
            lock_waiters(&pool, 1).await;
            put(setup, person, &parts[1]).await
        },
        async {
            lock_waiters(&pool, 2).await;
            setup.call(person, "POST", &archive).await
        },
        async {
            lock_waiters(&pool, 3).await;
            held.commit().await.unwrap();
        }
    );
    for live in [first, second] {
        assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);
    }
    // Before the second part it finds an open one, and after it none.
    assert!(
        [204, 409].contains(&archived.status.as_u16()),
        "{:?}",
        archived.body
    );

    for post in [&other.0, &parts[0].0] {
        assert_eq!(setup.send(get(post)).await.status, StatusCode::OK);
    }
    let read = site.own(&member, &path).await;
    assert_eq!(
        [&read["is_private"], &read["public_with_part"]],
        [false, false]
    );
    site.run_outbox().await;
    let told = told(site, &member, NOTIFICATIONS).await;
    let announced = json!({"kind": "project_announced", "project": project,
                           "public_at": read["public_at"]});
    assert!(told.contains(&announced.to_string()), "{told:?}");
}

/// Takes every organisation's page down.
const HIDDEN_PAGE: &str = "UPDATE organisations.organisations SET removed_by = ARRAY[id]";

#[sqlx::test(migrations = false)]
async fn a_paid_part_shows_where_everybody_reads_it_until_it_is_paid_out(pool: PgPool) {
    let mut till = Till::start(pool.clone()).await;
    let work = Work::start(&mut till).await;
    work.pay(&till, 1, 0).await;
    let (setup, person) = (&till.site.setup, &till.site.reporter);
    let words = Block::Text(TextBlock::new("At the lake.").unwrap());
    let post = Post::new(person.account, setup.now(), None, vec![words]).unwrap();
    let post = post.with_paid_partnership(true).sign(&person.key).unwrap();
    let id = work.approve(&till, (1, 0), post.as_bytes()).await;
    let body = json!({"post": b64(post.as_bytes())}).to_string();
    let part = (format!("/posts/{id}"), body);
    let (own, other) = (
        work.project(&pool).await,
        work.own_project(&till.site).await,
    );
    let there = at(&part, [None, Some(&other)]);
    refused(&put(setup, person, &there).await, 409, "page_not_public");
    let public = async |project: &str, is: bool| {
        let set = "UPDATE projects.projects SET public_at = CASE WHEN $2 THEN now() END
                   WHERE id = decode($1, 'hex')";
        let set = sqlx::query(set).bind(project).bind(is).execute(&pool).await;
        set.unwrap();
    };
    public(&other, true).await;
    let live = put(setup, person, &there).await;
    assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);

    // From there to its own project and back.
    place(setup, person, &id, [None, Some(&own)], true).await;
    public(&other, false).await;
    let hide = async || attach(setup, person, &id, [None, Some(&other)], true).await;
    refused(&hide().await, 409, "page_not_public");
    till.work(8 * ONE_DAY).await;
    assert_eq!(work.money(&till).await, ["released", "not_paid"]);
    assert_eq!(hide().await.status, StatusCode::NO_CONTENT);
}

#[sqlx::test(migrations = false)]
async fn a_project_waits_seven_days_for_who_was_in_it_before_the_price(pool: PgPool) {
    let mut till = Till::start(pool.clone()).await;
    let work = Work::without_terms(&mut till).await;
    work.agree(&till, 1, None).await;
    let (site, project) = (&till.site, work.project(&pool).await);
    let (setup, person) = (&site.setup, &site.reporter);
    let path = format!("/projects/{project}");
    let member = setup.device().await;
    let place = invited(setup, person, &member, &path, "contributor").await;
    let accept = format!("{place}/accept");
    worked(&setup.call(&member, "POST", &accept).await);
    work.agree(&till, 2, Some(10_000)).await;

    let page = site.own(&member, &path).await;
    let from = page["part_from"].clone();
    assert!(from.is_i64(), "{page}");
    site.run_outbox().await;
    let expected = json!({"kind": "project_part_expected", "project": project, "part_from": from});
    for (by, hears) in [(&member, true), (person, false)] {
        let told = told(site, by, NOTIFICATIONS).await;
        assert_eq!(told.contains(&expected.to_string()), hears, "{told:?}");
    }
    // An earlier day that the owner announced counts for the members too.
    let earlier = "UPDATE projects.projects SET public_at = part_from - interval '3 days'";
    run(&pool, earlier).await;
    let page = site.own(&member, &path).await;
    assert_eq!(
        page["part_from"],
        json!(from.as_i64().unwrap() - 3 * ONE_DAY)
    );
    run(&pool, PRIVATE).await;

    let mut parts = Vec::new();
    for index in 0..2 {
        work.pay(&till, 2, index).await;
        let words = TextBlock::new(&format!("At {index}.")).unwrap();
        let post = Post::new(person.account, setup.now(), None, vec![Block::Text(words)]);
        let post = post.unwrap().with_paid_partnership(true).sign(&person.key);
        let post = post.unwrap();
        let id = work.approve(&till, (2, index), post.as_bytes()).await;
        let body = json!({"post": b64(post.as_bytes())}).to_string();
        parts.push((format!("/posts/{id}"), body));
    }
    let inside = at(&parts[1], [None, Some(&project)]);
    let early = put(setup, person, &inside).await;
    refused(&early, 409, "project_opens_later");
    assert_eq!(early.json()["until"], from);
    // Elsewhere it goes live at once, and the project keeps its day.
    let live = put(setup, person, &parts[0]).await;
    assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);
    let page = site.own(&member, &path).await;
    assert_eq!(
        [&page["is_private"], &page["public_at"], &page["part_from"]],
        [&json!(true), &from, &Value::Null]
    );
    // The day holds now, so nothing of it is still to be promised.
    assert_eq!(page["public_with_part"], false);
    let early = put(setup, person, &inside).await;
    refused(&early, 409, "project_opens_later");
    let (_, id) = parts[0].0.rsplit_once('/').unwrap();
    let moved = attach(setup, person, id, [None, Some(&project)], true).await;
    refused(&moved, 409, "project_opens_later");

    let later = "UPDATE projects.projects SET public_at = public_at - interval '8 days',
                     part_from = part_from - interval '8 days'";
    sqlx::query(later).execute(&pool).await.unwrap();
    let live = put(setup, person, &inside).await;
    assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);
    assert_eq!(site.own(&member, &path).await["is_private"], false);
}

/// The hub stores nothing of a story whose money is not there, although a refused
/// story commits.
#[sqlx::test(migrations = false)]
async fn a_story_runs_as_a_paid_part_while_its_money_is_there(pool: PgPool) {
    let mut till = Till::start(pool.clone()).await;
    let mut work = Work::start(&mut till).await;
    work.kind = "story";
    for signature in work.version(&till, 2, &["A"]).await {
        worked(&till.site.setup.send(signature).await);
    }
    let charge = work.pay(&till, 2, 0).await;
    let (setup, person) = (&till.site.setup, &till.site.reporter);
    let story = |at: UnixTime| {
        let text = StoryContent::Text(TextBlock::new("At the lake.").unwrap());
        let story = Story::new(person.account, at, text).unwrap();
        let story = story.with_paid_partnership(true).sign(&person.key);
        story.unwrap().as_bytes().to_vec()
    };
    let earlier = UnixTime::from_secs(setup.now().as_secs() - 60);
    let draft = work.approve(&till, (2, 0), &story(earlier)).await;
    let runs = story(setup.now());
    let project = work.project(&pool).await;
    let publish = async |till: &Till| {
        let beside = json!({"draft": draft, "project": project});
        let site = &till.site;
        stories::put_with(&site.setup, &site.reporter, &runs, beside).await
    };
    let waits = async |days: Option<i32>| {
        let from = "UPDATE projects.projects SET part_from = now() + make_interval(days => $1)";
        let changed = sqlx::query(from).bind(days).execute(&pool).await;
        changed.unwrap();
    };
    let elsewhere = work.own_project(&till.site).await;
    let beside = json!({"draft": draft, "project": elsewhere});
    let run_there = stories::put_with(setup, person, &runs, beside).await;
    refused(&run_there, 409, "page_not_public");
    waits(Some(1)).await;
    refused(&publish(&till).await, 409, "project_opens_later");
    waits(None).await;
    let dispute = till.provider.open_dispute(&charge, 10_000, 1500).unwrap();
    let changed = || WebhookEvent::DisputeChanged(dispute.clone());
    till.hear(changed()).await;
    refused(&publish(&till).await, 409, "draft_not_approved");
    assert_eq!(work.money(&till).await, ["disputed"]);
    assert_eq!(stories::live(setup, person).await["stories"], json!([]));
    let won = DisputeStatus::Won;
    till.provider.end_dispute(&dispute, won).unwrap();
    till.hear(changed()).await;

    // The hub cannot sign at this time. The money stays where it is.
    let ran_out = till.site.setup.media_key.clone();
    let ran_out = ran_out.with_signing_window(UnixTime::from_secs(0), UnixTime::from_secs(1));
    let state = till.state.clone().with_record_signer(ran_out);
    let open = std::mem::replace(
        &mut till.site.setup.app,
        with_payments(&state, &till.service),
    );
    refused(&publish(&till).await, 503, "hub_key_unusable");
    till.site.setup.app = open;
    let page = format!("/stories/by-account/{project}");
    assert_eq!(
        stories::ids(&till.site.setup.send(get(&page)).await.json()),
        [""; 0]
    );
    // This part takes the project public itself.
    let promised = json!({"draft": draft, "project": project, "members_only": true});
    let promised = stories::put_with(&till.site.setup, &till.site.reporter, &runs, promised).await;
    refused(&promised, 409, "project_public");
    let live = publish(&till).await;
    assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);
    let everyone = stories::ids(&till.site.setup.send(get(&page)).await.json());
    assert_eq!(
        everyone,
        [stories::id(&runs)],
        "it is not for the members alone"
    );
    let gone = async || work.part(&till, 0).await["drafts"][0]["gone_at"].is_i64();
    // An organisation can deliver a story too. It goes with the page.
    let by_org = "WITH org AS (SELECT id FROM organisations.organisations) \
                  UPDATE stories.stories SET account = org.id FROM org";
    run(&pool, by_org).await;
    assert!(!gone().await);
    run(&pool, PAGES_DOWN).await;
    assert!(gone().await);
    run(&pool, PAGES_UP).await;
    assert!(!gone().await);
    let by_person = "UPDATE stories.stories SET account = $1";
    let by_person = sqlx::query(by_person).bind(&person.account.as_bytes()[..]);
    by_person.execute(&pool).await.unwrap();
    // Its end after a day is none that the side that paid has to hear of.
    let over = "UPDATE stories.stories SET published_at = published_at - 86400";
    sqlx::query(over).execute(&pool).await.unwrap();
    for (sql, is_gone) in [
        (
            "UPDATE collaborations.drafts SET live_at = live_at - 86400",
            false,
        ),
        (
            "UPDATE collaborations.drafts SET live_at = live_at + 86400",
            true,
        ),
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
        assert_eq!(gone().await, is_gone, "{sql}");
    }
    till.work(8 * ONE_DAY).await;
    assert_eq!(work.money(&till).await, ["released"]);
    let runs_on = "UPDATE stories.stories SET published_at = published_at + 86400";
    sqlx::query(runs_on).execute(&pool).await.unwrap();

    let (site, person, owner) = (&till.site, &till.site.reporter, &till.site.owner);
    // The story is on the page of the project, and not on the author's own.
    let named = async || {
        let read = site.setup.send(get(&page)).await.json();
        read["stories"][0]["paid_by"].clone()
    };
    let payer = json!(id(&till.org));
    assert_eq!(named().await, payer);
    let words = json!({"story_id": ContentId::of(&runs).to_text(), "category": "unlabelled_ad"});
    worked(&site.report_of(owner, words).await);
    let cases = site.staff("GET", "/moderation/cases", None).await;
    let case_id = cases["cases"][0]["case_id"].as_str().unwrap();
    run(&pool, HIDDEN_PAGE).await;
    assert_eq!(named().await, Value::Null);
    let case = format!("/moderation/cases/{case_id}/story");
    assert_eq!(site.staff("GET", &case, None).await["paid_by"], payer);
    let paid_by = format!(r#""paid_by":{payer}"#);
    assert_eq!(site.export(person).await.matches(&paid_by).count(), 1);
    let ended = site.setup.call(owner, "DELETE", &path(&till.org)).await;
    assert_eq!(ended.status, StatusCode::NO_CONTENT, "{:?}", ended.body);
    site.run_outbox().await;
    assert!(!site.export(person).await.contains(r#""paid_by""#));
}

/// A moderator removes whatever waits for a check because it shows the known
/// `photo`, and the reporter contests each removal once they may read it. Returns
/// the paths that decide the complaints.
async fn contested(site: &Site, photo: &[u8]) -> Vec<String> {
    let cases = site.staff("GET", "/moderation/cases", None).await;
    let mut complaints = Vec::new();
    for case in cases["cases"].as_array().unwrap() {
        let case = text(&case["case_id"]);
        let removal = json!({"outcome": "removed", "ground": "illegal", "matched": true,
                             "law": "Section 184b of the Criminal Code",
                             "explanation": "It shows abuse.",
                             "known_images": [ContentId::of(photo).to_text()]});
        site.decide(&case, removal).await;
        let notice = format!("/moderation/cases/{case}/notice");
        let told = site.try_staff("POST", &notice, None).await;
        assert_eq!(told.0, StatusCode::NO_CONTENT);
        complaints.push(
            site.contest(&site.reporter, json!({ "case_id": case }))
                .await,
        );
    }
    complaints
}

/// The moderator lets the removal stand that the complaint is about.
async fn uphold(site: &Site, complaint: &str) {
    let upheld = json!({"outcome": "upheld", "reasons": "It does."});
    site.staff("POST", complaint, Some(upheld)).await;
}

/// It shows a photo that a list knows. Once its removal is final, the money goes
/// back.
#[sqlx::test(migrations = false)]
async fn the_author_of_a_paid_story_reads_that_the_hub_withholds_it(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let photo = common::images::png(22_090, 1);
    let (grant, _) = common::storage::grant(&site.setup, &site.reporter, &photo).await;
    upload(&site.setup, &grant, &photo).await;
    let mut till = Till::on(site, pool.clone()).await;
    let mut work = Work::start(&mut till).await;
    work.kind = "story";
    for signature in work.version(&till, 2, &["A"]).await {
        worked(&till.site.setup.send(signature).await);
    }
    work.pay(&till, 2, 0).await;
    let (site, person) = (&till.site, &till.site.reporter);
    let at = site.setup.now();
    let story = async |expiry| {
        let manifest = common::storage::register(&site.setup, person, &[&photo], at, expiry).await;
        let shape = AspectRatio::Portrait9x16;
        let image = ImageBlock::new(ContentId::of(&photo), shape, "A lake.").unwrap();
        let story = Story::new(person.account, at, StoryContent::Image { manifest, image });
        let story = story.unwrap().with_paid_partnership(true).sign(&person.key);
        story.unwrap().as_bytes().to_vec()
    };
    let draft = work.approve(&till, (2, 0), &story(None).await).await;
    list_as_known(&pool, &photo).await;
    let beside = json!({"draft": draft, "project": work.project(&pool).await});
    let runs = story(Some(at.saturating_add(stories::DAY))).await;
    let live = stories::put_with(&site.setup, person, &runs, beside).await;
    assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);
    let read = site.own(person, &format!("{}/parts", work.path)).await;
    let draft = &read["parts"][0]["drafts"][0];
    assert!(draft["live_at"].is_i64(), "{draft}");
    assert_eq!(draft["gone_at"], draft["live_at"]);

    for complaint in contested(site, &photo).await {
        uphold(site, &complaint).await;
    }
    work.part(&till, 0).await;
    assert_eq!(work.money(&till).await, ["returned"]);
}

/// Work whose reporter published a post for each of the `parts`, which are paid.
/// Each shows the `photo`, which a list knows, so the hub withholds it. Returns the
/// paths of the posts too.
async fn withheld(
    site: Site,
    pool: &PgPool,
    photo: &[u8],
    parts: &[&str],
) -> (Till, Work, Vec<String>) {
    let (grant, _) = common::storage::grant(&site.setup, &site.reporter, photo).await;
    upload(&site.setup, &grant, photo).await;
    let mut till = Till::on(site, pool.clone()).await;
    let work = Work::start(&mut till).await;
    for signature in work.version(&till, 2, parts).await {
        worked(&till.site.setup.send(signature).await);
    }
    let (site, person) = (&till.site, &till.site.reporter);
    let mut posts = Vec::new();
    for (index, words) in (0u16..).zip(parts) {
        work.pay(&till, 2, index).await;
        let image = ImageBlock::new(ContentId::of(photo), AspectRatio::Square, words).unwrap();
        let at = site.setup.now().saturating_add(index.into());
        let manifest = common::storage::register(&site.setup, person, &[photo], at, None).await;
        let blocks = vec![Block::Image(image)];
        let post = Post::new(person.account, site.setup.now(), Some(manifest), blocks).unwrap();
        let post = post.with_paid_partnership(true).sign(&person.key).unwrap();
        let id = work.approve(&till, (2, index), post.as_bytes()).await;
        let body = json!({"post": b64(post.as_bytes())}).to_string();
        posts.push((format!("/posts/{id}"), body));
    }
    list_as_known(pool, photo).await;
    for post in &posts {
        let live = put(&site.setup, person, post).await;
        assert_eq!(live.status, StatusCode::CREATED, "{:?}", live.body);
        refused(&site.setup.send(get(&post.0)).await, 404, "post_not_found");
    }
    let posts = posts.into_iter().map(|(path, _)| path).collect();
    (till, work, posts)
}

/// The side that paid objected to one of the two before. The author contests both
/// removals once they read them.
#[sqlx::test(migrations = false)]
async fn the_money_of_a_part_that_is_removed_for_good_goes_back_at_once(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let photo = common::images::png(12_440, 1);
    let (till, work, _) = withheld(site, &pool, &photo, &["A", "B"]).await;
    let (site, org) = (&till.site, &till.org);
    let part = work.part(&till, 1).await;
    let objection = json!({"part": part["key"], "text": "It shows a pond."});
    let objections = as_org(&format!("{}/objections", work.path), org);
    worked(&tell(&site.setup, &site.owner, "POST", &objections, &objection).await);

    let complaints = contested(site, &photo).await;
    work.part(&till, 0).await;
    assert_eq!(work.money(&till).await, ["paid", "objected"]);

    for complaint in &complaints {
        uphold(site, complaint).await;
    }
    let part = work.part(&till, 0).await;
    assert_eq!(part["drafts"][0]["gone_at"], Value::Null, "{part}");
    assert_eq!(work.money(&till).await, ["returned", "returned"]);
    till.work(ONE_DAY).await;
    assert_eq!(till.given_back().await.len(), 2);
    site.run_outbox().await;
    let heard = told(site, &site.owner, &as_org(NOTIFICATIONS, org)).await;
    let about = |kind: &str| json!({"kind": kind, "request": work.request}).to_string();
    assert!(heard.contains(&about("part_returned")), "{heard:?}");
    assert!(!heard.contains(&about("part_gone")), "{heard:?}");
}

/// Its author publishes a photo that a list knows. A moderator says that it is
/// none of them, and later removes the post for good for another reason.
#[sqlx::test(migrations = false)]
async fn the_money_of_a_part_waits_until_everybody_can_read_it(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let photo = common::images::png(12_440, 1);
    let (till, work, posts) = withheld(site, &pool, &photo, &["A"]).await;
    let (site, person, path) = (&till.site, &till.site.reporter, &posts[0]);

    till.work(8 * ONE_DAY).await;
    let waits = work.part(&till, 0).await;
    let first_day = waits["drafts"][0]["live_at"].as_i64().unwrap();
    assert_eq!(waits["object_until"], first_day + 7 * 86_400, "{waits}");
    let heard = async || {
        site.run_outbox().await;
        told(site, &site.owner, &as_org(NOTIFICATIONS, &till.org)).await
    };
    let live = json!({"kind": "part_live", "request": work.request,
                      "object_until": first_day + 7 * 86_400})
    .to_string();
    let of_live = async || heard().await.into_iter().filter(|one| one == &live).count();
    assert_eq!(of_live().await, 1);
    let at_author = told(site, person, NOTIFICATIONS).await;
    assert!(!at_author.contains(&live), "{at_author:?}");

    let cases = site.staff("GET", "/moderation/cases", None).await;
    let decision = json!({"outcome": "no_action", "explanation": "It shows a lake.",
                          "known_images": [ContentId::of(&photo).to_text()]});
    let case = text(&cases["cases"][0]["case_id"]);
    site.decide(&case, decision).await;
    // The clock of the hub is ahead of the one of the database, and the days count by it.
    let ahead = "UPDATE identity.clock SET value = value + 30 RETURNING value";
    let ahead: i64 = sqlx::query_scalar(ahead).fetch_one(&pool).await.unwrap();
    let mut part = work.part(&till, 0).await;
    let until = std::mem::replace(&mut part["object_until"], waits["object_until"].clone());
    assert!(until.as_i64() >= Some(ahead + 7 * 86_400), "{until}");
    assert_eq!(part, waits, "the side that paid reads no difference");
    let gone = json!({"kind": "part_gone", "request": work.request}).to_string();
    assert!(!heard().await.contains(&gone));

    // A moderator closes the account of the author, and opens it again.
    let suspension = site.setup.state.account_suspension().unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let closed = suspension.suspend(&mut conn, &person.account, [7; 16], None);
    assert!(closed.await.unwrap());
    let part = work.part(&till, 0).await;
    assert!(part["drafts"][0]["gone_at"].is_i64(), "{part}");
    suspension.lift(&mut conn, [7; 16]).await.unwrap();
    let part = work.part(&till, 0).await;
    assert_eq!(part["drafts"][0]["gone_at"], Value::Null);

    let post = json!({"post_id": path.trim_start_matches("/posts/")});
    let reported = site.report_of(&site.owner, post).await;
    assert_eq!(reported.status, StatusCode::CREATED, "{:?}", reported.body);
    let cases = site.staff("GET", "/moderation/cases", None).await;
    let case = text(&cases["cases"][0]["case_id"]);
    site.decide(&case, removed()).await;
    let complaint = site.contest(person, json!({ "case_id": case })).await;
    uphold(site, &complaint).await;
    let part = work.part(&till, 0).await;
    assert!(part["drafts"][0]["gone_at"].is_i64(), "{part}");
    assert!(heard().await.contains(&gone));
    let told = "SELECT count(*) FROM ws_core.events WHERE payload ->> 'change' = 'part_gone'";
    let told: i64 = sqlx::query_scalar(told).fetch_one(&pool).await.unwrap();
    assert_eq!(told, 2);
    let live_again = "SELECT count(*) FROM ws_core.events WHERE topic = 'collaborations.part_live'";
    let live_again: i64 = sqlx::query_scalar(live_again)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!((of_live().await, live_again), (1, 1), "once for each part");
    // Nobody objected in the seven days since the check.
    till.work(9 * ONE_DAY).await;
    assert_eq!(work.money(&till).await, ["released"]);
}

/// With what both modules hold.
#[sqlx::test(migrations = false)]
async fn a_payment_says_what_it_was_for_and_how_much_went_back(pool: PgPool) {
    let mut till = Till::start(pool.clone()).await;
    let work = Work::start(&mut till).await;
    let (first, second) = (work.pay(&till, 1, 0).await, work.pay(&till, 1, 1).await);
    // What each payment was for, how much went back and where it is, by the part.
    let read = async || {
        let list = till.site.own(&till.site.owner, &till.of_org(PARTS)).await;
        let of = |payment: &Value| {
            let work = &payment["work"];
            json!([
                work["title"],
                work["shows"],
                payment["given_back"],
                payment["state"]
            ])
        };
        let list = list["payments"].as_array().unwrap().iter();
        let mut read: Vec<Value> = list.map(of).collect();
        read.sort_by_key(Value::to_string);
        json!(read)
    };
    assert_eq!(
        read().await,
        json!([["A walk", "A", 0, "paid"], ["A walk", "B", 0, "paid"]])
    );

    // Both sign the second part away twice over: the words stay.
    for number in [2, 3] {
        for signature in work.version(&till, number, &["A"]).await {
            worked(&till.site.setup.send(signature).await);
        }
    }
    till.work(0).await;
    assert_eq!(till.given_back().await, [second]);
    let gone = json!(["A walk", "B", 10_000, "given_back"]);
    let dispute = till.provider.open_dispute(&first, 400, 0).unwrap();
    till.hear(WebhookEvent::DisputeChanged(dispute.clone()))
        .await;
    assert_eq!(
        read().await,
        json!([["A walk", "A", null, "disputed"], gone]),
        "nobody knows yet"
    );
    till.provider
        .end_dispute(&dispute, DisputeStatus::Lost)
        .unwrap();
    till.hear(WebhookEvent::DisputeChanged(dispute)).await;
    assert_eq!(
        read().await,
        json!([["A walk", "A", 400, "partly_given_back"], gone])
    );

    // What both signed outlives the account of one of them.
    till.site.delete_account(&till.site.reporter).await;
    till.site.run_outbox().await;
    assert_eq!(
        read().await,
        json!([["A walk", "A", 400, "partly_given_back"], gone])
    );
    run(&pool, "DELETE FROM collaborations.signatures").await;
    let list = till.site.own(&till.site.owner, &till.of_org(PARTS)).await;
    let list = list["payments"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert!(
        list.iter()
            .all(|payment| payment.get("work") == Some(&Value::Null))
    );
}

/// With what both modules hold: the charge comes and the last signature under
/// terms without the part at the same time, in either order.
#[sqlx::test(migrations = false)]
async fn a_part_that_both_sign_away_gives_its_money_back(pool: PgPool) {
    let mut till = Till::start(pool.clone()).await;
    let work = Work::start(&mut till).await;
    let stays = work.pay(&till, 1, 0).await;
    let dearer = work.write(&till, 2, &["A", "B"], Some(20_000)).await;
    refused(&dearer, 409, "price_fixed");
    let fee = Money::new(50, Currency::Eur);
    let mut back = Vec::new();
    for (number, charge_first) in [(2, true), (4, false)] {
        let page = work.page(&till, number - 1, 1).await;
        let charge = till.provider.complete_checkout(&page).unwrap();
        till.provider.settle_charge(&charge, fee).unwrap();
        back.push(charge);
        let version = u32::try_from(number).unwrap();
        let [first, last] = work.version(&till, version, &["A"]).await;
        worked(&till.site.setup.send(first).await);

        let mut other = pool.begin().await.unwrap();
        let lock = "SELECT 1 FROM collaborations.requests FOR UPDATE";
        sqlx::query(lock).execute(&mut *other).await.unwrap();
        let hears = async {
            if !charge_first {
                lock_waiters(&pool, 1).await;
            }
            till.hear(WebhookEvent::CheckoutChanged(page)).await;
        };
        let signs = async {
            if charge_first {
                lock_waiters(&pool, 1).await;
            }
            worked(&till.site.setup.send(last).await);
        };
        let release = async {
            lock_waiters(&pool, 2).await;
            other.commit().await.unwrap();
        };
        tokio::join!(hears, signs, release);
        till.work(0).await;
        let mut given = till.given_back().await;
        for charges in [&mut given, &mut back] {
            charges.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        }
        assert_eq!(given, back, "the charge first: {charge_first}");
        for signature in work.version(&till, version + 1, &["A", "C"]).await {
            worked(&till.site.setup.send(signature).await);
        }
    }
    assert!(!back.contains(&stays));

    // The last charge came for a part that was signed away, so it was never
    // paid for the person.
    let (site, person, org) = (&till.site, &till.site.reporter, &till.org);
    let told_of = "SELECT (payload ->> 'change') || ' ' || (payload ->> 'account') \
                   FROM ws_core.events WHERE payload ->> 'change' LIKE 'part_%' ORDER BY 1";
    let told_of: Vec<String> = sqlx::query_scalar(told_of).fetch_all(&pool).await.unwrap();
    let paid = format!("part_paid {}", id(person));
    let mut returned = [person, org, org].map(|side| format!("part_returned {}", id(side)));
    returned.sort();
    assert_eq!(told_of, [&[paid.clone(), paid][..], &returned].concat());
    site.run_outbox().await;
    let about = |kind: &str| json!({"kind": kind, "request": work.request}).to_string();
    let own = told(site, person, NOTIFICATIONS).await;
    assert!(own.contains(&about("part_paid")) && own.contains(&about("part_returned")));
    let of_org = told(site, &site.owner, &as_org(NOTIFICATIONS, org)).await;
    assert!(of_org.contains(&about("part_returned")));
}
