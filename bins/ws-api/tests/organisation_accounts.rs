//! The account of an organisation with the real identity and organisations
//! modules: how owners decide about its voice key, how it ends, and who reads
//! and contests what a moderator decides about it.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::comments::{comment, comment_id, review, send};
use common::devices::{Device, Setup, hex, manual_registry};
use common::reports::{Site, id, removal, removed, reversed};
use common::storage::{PROVIDER, TempDir, grant_body, manifest, upload};
use common::{Reply, get, hub, lock_waiters, run_outbox, stories};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_api::config::{ClassLimits, Limits, Quota, RateLimits};
use ws_api::hosted::Hosted;
use ws_api::metering::OutboxSink;
use ws_core::{
    LimitClass, OrganisationAccounts, ProjectsOpen, UsageKind, VoicesOpen, begin_write, parse_hex,
};
use ws_crypto::{DecapsulationKey, KemAlgorithm, SignatureAlgorithm, SigningKey};
use ws_fetch::{CheckedAddress, NodeObject, Trial};
use ws_identity::{IdentityDirectory, ManualClock};
use ws_media::{NodeAccess, NodeFuture, Nodes};
use ws_protocol::http::LeaseResult;
use ws_protocol::identity::{DeviceRevocation, ReceivingKey};
use ws_protocol::limits::NEW_DEVICE_SECS;
use ws_protocol::post::{AspectRatio, Block, ImageBlock, Post, TextBlock};
use ws_protocol::story::{Story, StoryContent};
use ws_protocol::{
    AccountId, ConnectionStatement, ContentId, KeyId, MediaType, ProviderId, UnixTime,
    encode_connect_code,
};
use ws_storage::{UsageReport, UsageSink};

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn key_id(device: &Device) -> KeyId {
    KeyId::of(device.key.verifying_key())
}

/// A new organisation of `owner`, as the account it will have: its root key
/// and a first voice key, with the request that enrols the latter.
async fn organisation(setup: &Setup, owner: &Device) -> (Device, Request<Body>) {
    let key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let creation_key = hex(&KeyId::of(key.verifying_key()).as_bytes()[..16]);
    let body = json!({"name": "Moss Works", "creation_key": creation_key});
    let reply = tell(setup, owner, "POST", "/organisations", &body).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    let id = parse_hex(reply.json()["id"].as_str().unwrap().as_bytes()).unwrap();
    let root = Arc::new(SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap());
    setup.enrolment(&Device {
        account: AccountId::from_bytes(id),
        key,
        root,
    })
}

async fn tell(setup: &Setup, by: &Device, method: &str, path: &str, body: &Value) -> Reply {
    let request = setup.signed(by, method, path, &body.to_string());
    setup.send(request).await
}

/// `by` approves the first voice key of `org`.
async fn reserve(setup: &Setup, by: &Device, org: &Device) -> Reply {
    let body = json!({"key_id": hex(key_id(org).as_bytes()),
                      "root_key": b64(org.root.verifying_key().as_bytes())});
    let path = format!("{}/voice-key/approval", path(org));
    tell(setup, by, "PUT", &path, &body).await
}

/// `by` revokes the voice key `org.key`.
async fn revoke(setup: &Setup, by: &Device, org: &Device) -> Reply {
    let revocation = DeviceRevocation::new(org.account, key_id(org), setup.now());
    let envelope = revocation.sign(&org.root).unwrap();
    let body = json!({"revocation": b64(envelope.as_bytes())});
    let path = format!("{}/voice-key/revocations", path(org));
    tell(setup, by, "POST", &path, &body).await
}

fn path(org: &Device) -> String {
    format!("/organisations/{}", hex(org.account.as_bytes()))
}

/// `by` invites `who` with `role` to the organisation or project at `path`,
/// and they accept. Returns the path of their membership.
async fn join(setup: &Setup, by: &Device, who: &Device, path: &str, role: &str) -> String {
    let who_id = hex(who.account.as_bytes());
    let body = json!({"account": who_id, "role": role});
    let invited = tell(setup, by, "POST", &format!("{path}/invitations"), &body).await;
    assert_eq!(invited.status, StatusCode::CREATED, "{:?}", invited.body);
    let accept = format!("{}/accept", invited.header("location"));
    let accepted = setup.call(who, "POST", &accept).await;
    assert_eq!(accepted.status, StatusCode::OK, "{:?}", accepted.body);
    format!("{path}/members/{who_id}")
}

/// Verifies the website of `org`, which opens its page.
async fn verify(setup: &Setup, org: &Device) {
    sqlx::query("INSERT INTO organisations.verified_websites VALUES ($1, $2)")
        .bind(format!("https://{}.example.org", id(org)))
        .bind(&org.account.as_bytes()[..])
        .execute(setup.state.pool())
        .await
        .unwrap();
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
async fn with_voices(pool: PgPool) -> Setup {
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
async fn replaced(setup: &Setup, owner: &Device, org: &Device) -> Device {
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

fn of_org(path: &str, org: &Device) -> String {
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
async fn voiced(setup: &Setup, owner: &Device) -> Device {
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
    for path in ["/identity/receiving-keys", "/identity/voice-key"] {
        not_acting(&setup.call(&owner, "GET", &of_org(path, &org)).await);
    }
    not_acting(&name_key(&setup, &owner, &receiving_key(&setup, &owner)).await);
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
    for by in [&editor, &member] {
        let list = of_org("/identity/receiving-keys", &org);
        not_acting(&setup.call(by, "GET", &list).await);
    }
    // The new phone asks to end the editor's first device, which pauses it.
    let revocation = DeviceRevocation::new(editor.account, key_id(&editor), setup.now());
    let revocation = revocation.sign(&editor.root).unwrap();
    let body = json!({"revocation": b64(revocation.as_bytes())});
    let revocations = format!("/identity/accounts/{}/revocations", id(&editor));
    let paused = tell(&setup, &phone, "POST", &revocations, &body).await;
    assert_eq!(paused.status, StatusCode::ACCEPTED, "{:?}", paused.body);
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
    // Everything below the role of owner is open to it.
    let partner = join(&setup, &owner, &partner, &path(&org), "owner").await;
    let member = join(&setup, &new, &thief, &path(&org), "admin").await;
    let contributor = join(&setup, &new, &thief, &project, "contributor").await;
    let invited = json!({"account": "ab".repeat(16), "role": "owner"});
    let invitations = format!("{}/invitations", path(&org));
    let publication = format!("{project}/publication");
    let archive = format!("{project}/archive");
    let (to_owner, to_admin) = (json!({"role": "owner"}), json!({"role": "admin"}));
    for reply in [
        reserve(&setup, &new, &org).await,
        revoke(&setup, &new, &org).await,
        tell(&setup, &new, "POST", &invitations, &invited).await,
        tell(&setup, &new, "PUT", &member, &to_owner).await,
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

const NOTIFICATIONS: &str = "/notifications/mine";
const STATEMENTS: &str = "/moderation/statements";
const COMPLAINTS: &str = "/moderation/complaints";

#[track_caller]
fn refused(reply: &Reply, status: u16, code: &str) {
    let problem = reply.assert_problem(StatusCode::from_u16(status).unwrap());
    assert_eq!(problem["code"], code);
}

#[track_caller]
fn not_acting(reply: &Reply) {
    refused(reply, 404, "organisation_not_found");
}

/// A hub with a moderator whose organisations have a voice.
async fn moderated(pool: PgPool) -> Site {
    limited(pool, RateLimits::off()).await
}

async fn limited(pool: PgPool, rate: RateLimits) -> Site {
    let mut site = Site::start(pool).await;
    let limits = Limits {
        rate,
        ..Limits::default()
    };
    let state = site.setup.state.clone().with_extension(VoicesOpen);
    site.setup.app = ws_api::app(&ws_app::registry().unwrap(), state, limits).unwrap();
    site
}

/// A new organisation of the owner with an account of its own and a public page.
async fn with_account(site: &Site) -> Device {
    let (org, enrolment) = organisation(&site.setup, &site.owner).await;
    let reserved = reserve(&site.setup, &site.owner, &org).await;
    assert_eq!(reserved.status, StatusCode::OK, "{:?}", reserved.body);
    let enrolled = site.setup.send(enrolment).await;
    assert_eq!(enrolled.status, StatusCode::CREATED, "{:?}", enrolled.body);
    verify(&site.setup, &org).await;
    org
}

/// The path and the body that publish the text `text` in the name of `author`,
/// signed with the key of `signer`.
fn post_by(setup: &Setup, author: &Device, signer: &Device, text: &str) -> (String, String) {
    let blocks = vec![Block::Text(TextBlock::new(text).unwrap())];
    let post = Post::new(author.account, setup.now(), None, blocks).unwrap();
    published(&post, signer)
}

fn published(post: &Post, signer: &Device) -> (String, String) {
    let post = post.sign(&signer.key).unwrap();
    let id = ContentId::of(post.as_bytes()).to_text();
    let body = json!({"post": b64(post.as_bytes())}).to_string();
    (format!("/posts/{id}"), body)
}

/// What the hub answers `by`, who asks it to publish `post`.
async fn put(setup: &Setup, by: &Device, post: &(String, String)) -> Reply {
    setup.send(setup.signed(by, "PUT", &post.0, &post.1)).await
}

/// A post that `by` published for `author`, an organisation or themself.
async fn post_of(setup: &Setup, by: &Device, author: &Device) -> String {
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
async fn told(site: &Site, by: &Device, path: &str) -> Vec<String> {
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
    let removal = site.case_of(named(), content).await;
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
                       "legal_notice": null});
    assert_eq!(
        site.staff("GET", &staff_read, None).await,
        json!({"project_id": project, "state": "withheld", "reported": words, "now": words})
    );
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
async fn storing(pool: &PgPool, node: Arc<AnyNode>) -> (Site, Hosted, TempDir) {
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
struct AnyNode(Mutex<Option<(PgPool, &'static str)>>);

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

    fn lease<'a>(&'a self, _: &'a CheckedAddress, _: Vec<u8>) -> NodeFuture<'a, LeaseResult> {
        panic!("nothing is at a node here")
    }
}

/// `by` asks for a grant for `photo`, for `org` or for themself.
async fn granted(setup: &Setup, by: &Device, org: Option<&Device>, photo: &[u8]) -> Reply {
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
async fn suspend(setup: &Setup, who: &Device) {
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
async fn comments(site: &Site, by: &Device, path: &str) -> Vec<String> {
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
    let all = [("PUT", &hidden), ("DELETE", &hidden), ("GET", &list)];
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
    assert_eq!(comments(&site, owner, &of_org(&list)).await, [&written[..]]);
    let read = setup.send(common::get(&public)).await.json();
    assert_eq!(read["comments"], json!([]));
    let show = setup.call(owner, "DELETE", &of_org(&hidden)).await;
    assert_eq!(show.status, StatusCode::NO_CONTENT, "{:?}", show.body);
    let read = setup.send(common::get(&public)).await.json();
    assert_eq!(read["comments"][0]["comment_id"], json!(written));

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

    let left = setup.call(owner, "DELETE", &membership).await;
    assert_eq!(left.status, StatusCode::NO_CONTENT, "{:?}", left.body);
    for (method, path) in &all {
        not_acting(&setup.call(&editor, method, &of_org(path)).await);
    }
}

#[sqlx::test(migrations = false)]
async fn members_read_how_many_like_a_post_of_the_organisation_and_nobody_who(pool: PgPool) {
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
    assert_eq!(comments(&site, &editor, &hidden).await, [written]);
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
