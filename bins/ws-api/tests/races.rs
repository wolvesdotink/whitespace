//! Reads that cross a module boundary while the identity module records
//! something, with the real identity module. Each test puts a stand-in
//! in front of the interface the read crosses: it lets the read reach the
//! boundary, then records an enrollment or a revocation through a second
//! app on the same database, then lets the read go on. So the change
//! commits exactly between the two sides of the read, with no sleep. Two
//! tests run a start there instead, which stores a hub key certificate
//! naming the post's device key. One test holds a key standing lookup at
//! its locks while an account deletion of the same account waits for
//! them.

mod common;

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex, now};
use common::{Reply, get, send};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use ws_core::{
    AppState, HubDirectory, KeyRecords, LookupFuture, RecordedDevice, RecordedRootKey,
    SignedAnswers,
};
use ws_directory::SignedDirectory;
use ws_identity::{IdentityDirectory, ManualClock};
use ws_protocol::post::{Block, Post, TextBlock};
use ws_protocol::{AccountId, ContentId, KeyId};

/// Something to do the first time a read reaches the boundary, and
/// nothing after: a request to send through another app, or a start.
#[derive(Clone, Default)]
struct Interjection(Arc<Mutex<Option<Pending>>>);

/// What to run.
type Pending = Box<dyn FnOnce() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send>;

impl Interjection {
    /// Sends `request` through `app`, which must answer 201.
    fn set(&self, app: &Router, request: Request<Body>) {
        let app = app.clone();
        self.set_action(move || async move {
            let reply = send(&app, request).await;
            assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        });
    }

    /// Runs `action`.
    fn set_action<F, Fut>(&self, action: F)
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let pending: Pending = Box::new(move || Box::pin(action()));
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(pending);
    }

    async fn run(&self) {
        let next = self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(action) = next {
            action().await;
        }
    }

    fn is_spent(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).is_none()
    }
}

/// The hub directory, which first runs the interjection: after the posts
/// module read the posts, before the directory reads the standings.
struct InterjectingHub {
    inner: SignedDirectory,
    interjection: Interjection,
}

impl HubDirectory for InterjectingHub {
    fn answers<'a>(
        &'a self,
        state: &'a AppState,
        device_keys: &'a [KeyId],
        hub_keys: &'a [KeyId],
    ) -> LookupFuture<'a, SignedAnswers> {
        Box::pin(async move {
            self.interjection.run().await;
            self.inner.answers(state, device_keys, hub_keys).await
        })
    }

    fn check_configuration<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, ()> {
        self.inner.check_configuration(conn)
    }

    fn check_hub_keys(
        &self,
        hub_keys: &[KeyId],
        now: ws_protocol::UnixTime,
    ) -> Result<(), ws_core::LookupError> {
        self.inner.check_hub_keys(hub_keys, now)
    }

    fn certified_hub_keys(&self, ids: &[KeyId]) -> Vec<KeyId> {
        self.inner.certified_hub_keys(ids)
    }
}

/// The identity module's records, which run the interjection after the
/// first enumeration of an account's keys, before the directory locks
/// them.
struct InterjectingRecords {
    inner: IdentityDirectory,
    interjection: Interjection,
}

impl KeyRecords for InterjectingRecords {
    fn lock_recorded_device<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        key_id: &'a KeyId,
    ) -> LookupFuture<'a, Option<RecordedDevice>> {
        self.inner.lock_recorded_device(conn, key_id)
    }

    fn account_device_keys<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<Vec<KeyId>>> {
        Box::pin(async move {
            let keys = self.inner.account_device_keys(conn, account).await?;
            self.interjection.run().await;
            Ok(keys)
        })
    }

    fn root_key<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<RecordedRootKey>> {
        self.inner.root_key(conn, account)
    }

    fn lock_root_key<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<RecordedRootKey>> {
        self.inner.lock_root_key(conn, account)
    }
}

/// The identity module's records, which run the interjection once the
/// directory locked the first device key, while its transaction holds the
/// configuration row and that key's row shared.
struct LockedRecords {
    inner: IdentityDirectory,
    interjection: Interjection,
}

impl KeyRecords for LockedRecords {
    fn lock_recorded_device<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        key_id: &'a KeyId,
    ) -> LookupFuture<'a, Option<RecordedDevice>> {
        Box::pin(async move {
            let device = self.inner.lock_recorded_device(conn, key_id).await?;
            self.interjection.run().await;
            Ok(device)
        })
    }

    fn account_device_keys<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<Vec<KeyId>>> {
        self.inner.account_device_keys(conn, account)
    }

    fn root_key<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<RecordedRootKey>> {
        self.inner.root_key(conn, account)
    }

    fn lock_root_key<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<RecordedRootKey>> {
        self.inner.lock_root_key(conn, account)
    }
}

fn ahead() -> u64 {
    now().as_secs() + 100_000
}

/// The settings of a hub with the test keys and `certificates`. Two apps
/// with the same certificate bytes share one hub key configuration and
/// both serve: signatures are randomized, so each test makes its
/// certificates once.
fn settings(certificates: &[ws_directory::CertificateFile]) -> ws_api::HubKeySettings {
    common::hub::settings(certificates.to_vec())
}

/// Two apps on one database and one clock: `plain`, and `gated`, whose
/// hub directory runs the interjection first.
async fn hubs(pool: PgPool, clock: &Arc<ManualClock>) -> (Setup, Setup, Interjection) {
    let at = ahead();
    clock.set(at);
    hubs_with(pool, clock, &common::hub::certificates(at)).await
}

/// As [`hubs`], with the certificate files `certificates`.
async fn hubs_with(
    pool: PgPool,
    clock: &Arc<ManualClock>,
    certificates: &[ws_directory::CertificateFile],
) -> (Setup, Setup, Interjection) {
    let certificates = certificates.to_vec();
    let plain = Setup::start_manual(pool.clone(), clock.clone(), settings(&certificates))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let interjection = Interjection::default();
    let gated = Setup::start_manual_with(
        pool,
        clock.clone(),
        settings(&certificates),
        {
            let interjection = interjection.clone();
            move |inner| InterjectingHub {
                inner,
                interjection,
            }
        },
        IdentityDirectory::with_clock(clock.clone()),
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    (plain, gated, interjection)
}

fn post(setup: &Setup, device: &Device, text: &str) -> Vec<u8> {
    let block = Block::Text(TextBlock::new(text).unwrap_or_else(|err| panic!("{err}")));
    Post::new(device.account, setup.now(), None, vec![block])
        .and_then(|post| post.sign(&device.key))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec()
}

async fn publish(setup: &Setup, signer: &Device, envelope: &[u8]) {
    let id = ContentId::of(envelope).to_text();
    let body = json!({ "post": URL_SAFE_NO_PAD.encode(envelope) }).to_string();
    let reply = setup
        .send(setup.signed(signer, "PUT", &format!("/posts/{id}"), &body))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
}

/// The revocation of `device` by its account's root key, at the hub's
/// time, as a request to the identity routes.
fn revocation(setup: &Setup, device: &Device) -> Request<Body> {
    let envelope = ws_protocol::identity::DeviceRevocation::new(
        device.account,
        KeyId::of(device.key.verifying_key()),
        setup.now(),
    )
    .sign(&device.root)
    .unwrap_or_else(|err| panic!("{err}"));
    let body = json!({"revocation": URL_SAFE_NO_PAD.encode(envelope.as_bytes())}).to_string();
    common::devices::request(
        "POST",
        &format!(
            "/identity/accounts/{}/revocations",
            hex(device.account.as_bytes())
        ),
        body,
        None,
    )
}

fn ids(body: &Value) -> Vec<String> {
    body["posts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|post| post["post_id"].as_str().map(str::to_owned))
        .collect()
}

/// A post by device A ten seconds ago and one by device B of the same
/// account now, so B's revocation now is at the receipt of the new post,
/// and withholds it, and not the old one.
struct Posts {
    old: Vec<u8>,
    new: Vec<u8>,
    newer_device: Device,
    author: AccountId,
}

async fn two_posts(plain: &Setup, clock: &ManualClock) -> Posts {
    let a = plain.device().await;
    let b = plain.second_device(&a).await;
    let old = post(plain, &a, "Ten seconds ago.");
    publish(plain, &a, &old).await;
    clock.advance(10);
    let new = post(plain, &b, "Now.");
    publish(plain, &b, &new).await;
    Posts {
        old,
        new,
        author: a.account,
        newer_device: b,
    }
}

#[sqlx::test(migrations = false)]
async fn a_post_revoked_between_its_read_and_the_directory_is_not_served(pool: PgPool) {
    let clock = Arc::new(ManualClock::default());
    let (plain, gated, interjection) = hubs(pool, &clock).await;
    let posts = two_posts(&plain, &clock).await;

    interjection.set(&plain.app, revocation(&plain, &posts.newer_device));
    let reply = gated
        .send(get(&format!(
            "/posts/{}",
            ContentId::of(&posts.new).to_text()
        )))
        .await;
    assert!(interjection.is_spent());
    let problem = reply.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(problem["code"], "post_not_found", "{problem}");
}

#[sqlx::test(migrations = false)]
async fn an_account_list_reads_again_when_the_directory_withholds_a_post(pool: PgPool) {
    let clock = Arc::new(ManualClock::default());
    let (plain, gated, interjection) = hubs(pool, &clock).await;
    let posts = two_posts(&plain, &clock).await;

    interjection.set(&plain.app, revocation(&plain, &posts.newer_device));
    let path = format!("/posts/by-account/{}?limit=1", hex(posts.author.as_bytes()));
    let reply: Reply = gated.send(get(&path)).await;
    assert!(interjection.is_spent());
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    let body = reply.json();
    // The page holds the old post, the list ends there, and the standing
    // sent is the old post's signer's only.
    assert_eq!(ids(&body), [ContentId::of(&posts.old).to_text()]);
    assert!(body["next_cursor"].is_null(), "{body}");
    assert_eq!(
        body["directory"]["key_standings"].as_array().map(Vec::len),
        Some(1)
    );
}

#[sqlx::test(migrations = false)]
async fn the_feed_reads_again_when_the_directory_withholds_a_post(pool: PgPool) {
    let clock = Arc::new(ManualClock::default());
    let (plain, gated, interjection) = hubs(pool, &clock).await;
    let reader = plain.device().await;
    let mark = plain.call(&reader, "GET", "/posts/feed").await.json()["mark"].clone();
    let posts = two_posts(&plain, &clock).await;
    let follow = format!("/social/following/{}", hex(posts.author.as_bytes()));
    let reply = plain.call(&reader, "PUT", &follow).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);

    interjection.set(&plain.app, revocation(&plain, &posts.newer_device));
    let mark = mark.as_str().unwrap_or_else(|| panic!("no mark"));
    let reply = gated
        .call(&reader, "GET", &format!("/posts/feed?limit=1&since={mark}"))
        .await;
    assert!(interjection.is_spent());
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    let body = reply.json();
    // The old post, as the one new post of the page, and nothing follows.
    assert_eq!(ids(&body), [ContentId::of(&posts.old).to_text()]);
    assert!(body["next_cursor"].is_null(), "{body}");
    assert_eq!(body["new_posts"], 1, "{body}");
    assert_eq!(body["caught_up"], true, "{body}");
    assert_eq!(
        body["directory"]["key_standings"].as_array().map(Vec::len),
        Some(1)
    );
}

#[sqlx::test(migrations = false)]
async fn an_account_list_sees_an_enrollment_and_a_revocation_made_during_it(pool: PgPool) {
    let at = ahead();
    let clock = Arc::new(ManualClock::new(at));
    let certificates = common::hub::certificates(at);
    let plain = Setup::start_manual(pool.clone(), clock.clone(), settings(&certificates))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let interjection = Interjection::default();
    let gated = Setup::start_manual_with(
        pool,
        clock.clone(),
        settings(&certificates),
        |d| d,
        InterjectingRecords {
            inner: IdentityDirectory::with_clock(clock.clone()),
            interjection: interjection.clone(),
        },
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let quill = plain.device().await;
    let path = format!(
        "/directory/accounts/{}/key-standings",
        hex(quill.account.as_bytes())
    );

    // The answer for the first key is stored, so a lookup of the list as
    // it was enumerated would sign nothing and end at once.
    let reply = gated.send(get(&path)).await;
    assert_eq!(common::hub::list(&reply.json()["answers"]).len(), 1);

    // The list is enumerated with one key. Before the directory locks it,
    // the account enrolls a second key.
    let second = ws_crypto::SigningKey::generate(ws_crypto::SignatureAlgorithm::MlDsa65)
        .unwrap_or_else(|e| panic!("{e}"));
    let certificate = ws_protocol::identity::DeviceCertificate::new(
        quill.account,
        second.verifying_key(),
        plain.now(),
    )
    .and_then(|c| c.sign(&quill.root))
    .unwrap_or_else(|err| panic!("{err}"));
    let device = Device {
        account: quill.account,
        key: second,
        root: Arc::clone(&quill.root),
    };
    let body = json!({"certificate": URL_SAFE_NO_PAD.encode(certificate.as_bytes())}).to_string();
    let enrollment = plain.signed(
        &device,
        "POST",
        &format!(
            "/identity/accounts/{}/certificates",
            hex(quill.account.as_bytes())
        ),
        &body,
    );
    interjection.set(&plain.app, enrollment);
    let reply = gated.send(get(&path)).await;
    assert!(interjection.is_spent());
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    // The list starts again and answers for both keys.
    assert_eq!(common::hub::list(&reply.json()["answers"]).len(), 2);

    // Now a revocation during the list.
    interjection.set(&plain.app, revocation(&plain, &quill));
    let reply = gated.send(get(&path)).await;
    assert!(interjection.is_spent());
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    let answers = common::hub::list(&reply.json()["answers"]);
    assert_eq!(answers.len(), 2);
    // A viewer resolves the revocation of the first key and the second
    // key active.
    let mut viewer = common::hub::Viewer::of_test_root();
    viewer
        .learn(
            &gated.send(get("/directory/hub-keys")).await.json(),
            plain.now(),
        )
        .unwrap_or_else(|err| panic!("{err}"));
    let statement = gated
        .send(get(&format!(
            "/directory/accounts/{}/root-key",
            hex(quill.account.as_bytes())
        )))
        .await;
    viewer
        .pin(&quill.account, &statement.json(), plain.now())
        .unwrap_or_else(|err| panic!("{err}"));
    let resolved = viewer
        .state
        .resolve(answers.iter().map(Vec::as_slice), plain.now())
        .unwrap_or_else(|err| panic!("{err}"));
    let status = |key: &KeyId| resolved.device_key(key).map(|(_, status)| status);
    assert_eq!(
        status(&KeyId::of(quill.key.verifying_key())),
        Some(ws_protocol::post::KeyStatus::RevokedAt(plain.now()))
    );
    assert_eq!(
        status(&KeyId::of(device.key.verifying_key())),
        Some(ws_protocol::post::KeyStatus::Active)
    );
}

/// A hub key certificate for the verifying key of `device` as a grant key,
/// signed by the test root.
fn grant_certificate(device: &Device, from: u64, until: u64) -> Vec<u8> {
    ws_protocol::directory::HubKeyCertificate::new(
        ws_protocol::directory::HubKeyRole::Grant,
        device.key.verifying_key(),
        ws_protocol::UnixTime::from_secs(from),
        ws_protocol::UnixTime::from_secs(until),
        ws_protocol::directory::HubKeyState::Active,
    )
    .and_then(|c| c.sign(&common::hub::root()))
    .unwrap_or_else(|err| panic!("{err}"))
    .as_bytes()
    .to_vec()
}

/// What a start inside the interjection ended with: the app, or why it
/// refused.
type Started = Arc<Mutex<Option<Result<Setup, String>>>>;

/// Quill publishes. A read of the post through `gated` reads it from the
/// snapshot, where no hub key certificate names quill's device key. Then,
/// between the post snapshot and the directory's transaction, a start
/// stores a certificate that names that key as a grant key. With
/// `grant_key` set, that start configures a grant key without a
/// certificate and refuses; without it, it activates. Returns the read's
/// answer, the start's outcome and the post's path.
async fn a_hub_certificate_during_a_read(
    pool: PgPool,
    grant_key: bool,
) -> (Reply, Result<Setup, String>, String) {
    let at = ahead();
    let clock = Arc::new(ManualClock::new(at));
    let certificates = common::hub::certificates(at);
    let (plain, gated, interjection) = hubs_with(pool.clone(), &clock, &certificates).await;
    let quill = plain.device().await;
    let envelope = post(&plain, &quill, "Before the hub certificate.");
    publish(&plain, &quill, &envelope).await;
    let path = format!("/posts/{}", ContentId::of(&envelope).to_text());
    let reply = gated.send(get(&path)).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);

    let mut next = settings(&certificates);
    next.certificates.push(ws_directory::CertificateFile {
        name: "grant.cert".to_owned(),
        bytes: grant_certificate(&quill, at - 60, at + 86_400),
    });
    if grant_key {
        next.grant_key = Some(
            common::hub::working(&common::hub::GRANT_SEED)
                .verifying_key()
                .clone(),
        );
    }
    let started: Started = Arc::default();
    {
        let (pool, clock, started) = (pool, clock.clone(), started.clone());
        interjection.set_action(move || async move {
            let outcome = Setup::start_manual(pool, clock, next)
                .await
                .map_err(|err| err.to_string());
            *started.lock().unwrap_or_else(|e| e.into_inner()) = Some(outcome);
        });
    }
    let reply = gated.send(get(&path)).await;
    assert!(interjection.is_spent());
    let outcome = started
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .unwrap_or_else(|| panic!("the start did not run"));
    (reply, outcome, path)
}

/// A refused start commits the certificate between the read's two
/// transactions. It stored a certificate `gated` has not loaded, so it
/// marked the configuration unusable, and the directory's transaction
/// fails the configuration check: 503 `hub_key_unusable` is the expected
/// answer. The read never returns the post next to answers a verifier
/// refuses (section 10.3, step 5).
#[sqlx::test(migrations = false)]
async fn a_read_never_serves_a_post_whose_signer_a_refused_start_certified_during_it(pool: PgPool) {
    let (reply, outcome, _) = a_hub_certificate_during_a_read(pool, true).await;
    assert!(
        outcome
            .as_ref()
            .err()
            .is_some_and(|err| err.contains("grant")),
        "{:?}",
        outcome.err()
    );
    let problem = reply.assert_problem(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(problem["code"], "hub_key_unusable", "{problem}");
}

/// The same with a start that activates: `gated` no longer has the active
/// configuration and answers 503 `hub_key_unusable`, and the new
/// deployment withholds the post.
#[sqlx::test(migrations = false)]
async fn a_read_never_serves_a_post_whose_signer_an_accepted_start_certified_during_it(
    pool: PgPool,
) {
    let (reply, outcome, path) = a_hub_certificate_during_a_read(pool, false).await;
    let problem = reply.assert_problem(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(problem["code"], "hub_key_unusable", "{problem}");
    let next = outcome.unwrap_or_else(|err| panic!("{err}"));
    let problem = next
        .send(get(&path))
        .await
        .assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(problem["code"], "post_not_found", "{problem}");
}

/// How many sessions of the test database wait for a lock.
async fn lock_waiters(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM pg_stat_activity
         WHERE datname = current_database() AND wait_event_type = 'Lock'",
    )
    .fetch_one(pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"))
}

/// A key standing lookup of an account holds the configuration row and
/// the account's device key row shared. A deletion of the account takes
/// the account row and then waits for the device key row. The lookup
/// goes on, takes the clock row, which the deletion takes only after the
/// device key rows, and commits; then the deletion commits. Neither waits
/// for the other in a cycle, and the deletion needs no retry.
#[sqlx::test(migrations = false)]
async fn a_deletion_waits_for_a_key_standing_lookup_and_neither_deadlocks(pool: PgPool) {
    let at = ahead();
    let clock = Arc::new(ManualClock::new(at));
    let certificates = common::hub::certificates(at);
    let plain = Setup::start_manual(pool.clone(), clock.clone(), settings(&certificates))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let interjection = Interjection::default();
    let gated = Setup::start_manual_with(
        pool.clone(),
        clock.clone(),
        settings(&certificates),
        |d| d,
        LockedRecords {
            inner: IdentityDirectory::with_clock(clock.clone()),
            interjection: interjection.clone(),
        },
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let quill = plain.device().await;
    let account = hex(quill.account.as_bytes());
    let path = format!("/directory/accounts/{account}/key-standings");
    // The key's answer is stored, so the lookup below signs nothing and
    // ends in the transaction that holds the locks.
    let reply = gated.send(get(&path)).await;
    assert_eq!(common::hub::list(&reply.json()["answers"]).len(), 1);

    let envelope =
        ws_protocol::identity::AccountDeletion::new(quill.account, plain.audience, plain.now())
            .sign(&quill.root)
            .unwrap_or_else(|err| panic!("{err}"));
    let body = json!({"deletion": URL_SAFE_NO_PAD.encode(envelope.as_bytes())}).to_string();
    let deletion_path = format!("/identity/accounts/{account}/deletion");
    let deletion = common::devices::request("POST", &deletion_path, body, None);
    let started: Arc<Mutex<Option<tokio::task::JoinHandle<Reply>>>> = Arc::default();
    {
        let app = plain.app.clone();
        let started = Arc::clone(&started);
        let pool = pool.clone();
        let clock = clock.clone();
        interjection.set_action(move || async move {
            // A second later, so the lookup moves the stored clock forward
            // and takes the clock row after the deletion started waiting.
            clock.advance(1);
            let task = tokio::spawn(async move { send(&app, deletion).await });
            // The deletion holds the account row and waits for the device
            // key row the lookup holds.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while lock_waiters(&pool).await < 1 {
                assert!(!task.is_finished(), "the deletion ended without waiting");
                assert!(
                    std::time::Instant::now() < deadline,
                    "the deletion never waited"
                );
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            *started.lock().unwrap_or_else(|e| e.into_inner()) = Some(task);
        });
    }
    let reply = gated.send(get(&path)).await;
    assert!(interjection.is_spent());
    // The lookup committed first: it answers for the key, which was still
    // recorded when it locked it.
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(common::hub::list(&reply.json()["answers"]).len(), 1);
    let task = started
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .unwrap_or_else(|| panic!("the deletion did not start"));
    let deleted = task.await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(deleted.status, StatusCode::ACCEPTED, "{:?}", deleted.body);
    // From then on the directory answers nothing about the account.
    assert_eq!(gated.send(get(&path)).await.status, StatusCode::NOT_FOUND);
}
