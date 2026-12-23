//! The account of an organisation with the real identity and organisations
//! modules: how owners decide about its voice key, and how it ends.

mod common;

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex, manual_registry};
use common::{Reply, hub, lock_waiters, run_outbox};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::{OrganisationAccounts, ProjectsOpen, VoicesOpen, begin_write, parse_hex};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_identity::{IdentityDirectory, ManualClock};
use ws_protocol::identity::DeviceRevocation;
use ws_protocol::limits::NEW_DEVICE_SECS;
use ws_protocol::{AccountId, KeyId};

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn key_id(device: &Device) -> KeyId {
    KeyId::of(device.key.verifying_key())
}

/// A new organisation of `owner`, as the account it will have: its root key
/// and a first voice key, with the request that enrols the latter.
async fn organisation(setup: &Setup, owner: &Device) -> (Device, Request<Body>) {
    let body = json!({"name": "Moss Works", "creation_key": "01".repeat(16)});
    let reply = tell(setup, owner, "POST", "/organisations", &body).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    let id = parse_hex(reply.json()["id"].as_str().unwrap().as_bytes()).unwrap();
    let root = Arc::new(SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap());
    setup.enrolment(&Device {
        account: AccountId::from_bytes(id),
        key: SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap(),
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
    sqlx::query("INSERT INTO organisations.verified_websites VALUES ('https://example.org', $1)")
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
    verify(&setup, &org).await;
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

#[sqlx::test(migrations = false)]
async fn an_owner_gives_an_organisation_a_voice_key_and_replaces_it(pool: PgPool) {
    let setup = with_voices(pool).await;
    let owner = setup.device().await;
    let (org, enrolment) = organisation(&setup, &owner).await;
    let ok = |reply: Reply| assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    ok(reserve(&setup, &owner, &org).await);
    let enrolled = setup.send(enrolment).await;
    assert_eq!(enrolled.status, StatusCode::CREATED, "{:?}", enrolled.body);

    let (next, enrolment) = setup.enrolment(&org);
    let body = json!({"key_id": hex(key_id(&next).as_bytes()),
                      "replaces": hex(key_id(&org).as_bytes())});
    let approval = format!("{}/voice-key/approval", path(&org));
    ok(tell(&setup, &owner, "PUT", &approval, &body).await);
    let enrolled = setup.send(enrolment).await;
    assert_eq!(enrolled.status, StatusCode::CREATED, "{:?}", enrolled.body);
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
