//! An accepted request between two accounts, and the modules it asks.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use super::{Reply, Site, TestBlockCheck, TestGraph, TestStanding, account, hex};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use ws_core::{
    AccountStanding, ActingRole, ActsFor, AppState, DeviceKeyRecord, HubDirectory, KeyDirectory,
    LookupError, LookupFuture, OrganisationMember, PageKind, PageStanding, Pages, PostDrafts,
    Problem, ProjectFounder, ProjectFounding, SignedAnswers, SignedRequest, Standing, StoryDrafts,
    VoicesOpen,
};
use ws_crypto::{SignatureAlgorithm, SigningKey, SymmetricKey};
use ws_protocol::post::{Block, Post, SignedPost, TextBlock};
use ws_protocol::story::{MentionOpening, SignedStory, Story, StoryContent};
use ws_protocol::terms::{Payment, Side, Terms, TermsSignature};
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime};

/// The hub clock when a test starts, and its day.
pub const START: u64 = 1_800_000_000;
pub const TODAY: u32 = 20_833;
pub const DAY: u64 = 86_400;
/// The seed of an organisation, of which the account of seed 3 is an admin.
pub const ORGANISATION: u8 = 8;

/// The device key of the account of `seed`.
pub fn device(seed: u8) -> SigningKey {
    SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[seed; 32])
}

/// A stand-in for the records of the device keys of the seeds 1 to 4, which
/// are all revoked at one time or not at all, and for the hub clock.
#[derive(Clone)]
pub struct TestKeys {
    pub clock: Arc<AtomicU64>,
    pub revoked_at: Arc<AtomicU64>,
    /// Whether every person was suspended after the check of their request.
    pub is_suspended: Arc<AtomicBool>,
}

impl TestKeys {
    fn now(&self) -> UnixTime {
        UnixTime::from_secs(self.clock.load(SeqCst))
    }
}

impl KeyDirectory for TestKeys {
    fn lock_device_key<'a>(
        &'a self,
        _: &'a mut PgConnection,
        key_id: &'a KeyId,
    ) -> LookupFuture<'a, Option<DeviceKeyRecord>> {
        let keys = (1..=4).map(|seed| (seed, device(seed)));
        let mut known = keys.filter(|(_, key)| KeyId::of(key.verifying_key()) == *key_id);
        let revoked_at = self.revoked_at.load(SeqCst);
        let record = known.next().map(|(seed, key)| DeviceKeyRecord {
            account: account(seed),
            key: key.verifying_key().as_bytes().to_vec(),
            revoked_at: (revoked_at != u64::MAX).then(|| UnixTime::from_secs(revoked_at)),
        });
        Box::pin(async move { Ok(record) })
    }

    fn lock_publishing_key<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        _: &'a AccountId,
        key_id: &'a KeyId,
    ) -> LookupFuture<'a, Option<DeviceKeyRecord>> {
        if self.is_suspended.load(SeqCst) {
            return Box::pin(async { Err(LookupError::Busy) });
        }
        self.lock_device_key(conn, key_id)
    }

    fn device_keys<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [KeyId],
    ) -> LookupFuture<'a, Vec<(KeyId, DeviceKeyRecord)>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn hub_clock<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, UnixTime> {
        self.peek_hub_clock(conn)
    }

    fn peek_hub_clock<'a>(&'a self, _: &'a mut PgConnection) -> LookupFuture<'a, UnixTime> {
        Box::pin(async { Ok(self.now()) })
    }

    fn hub_clock_at_least<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        _: UnixTime,
    ) -> LookupFuture<'a, UnixTime> {
        self.peek_hub_clock(conn)
    }
}

/// A stand-in for the keys of the hub, of which no device key is one.
pub struct NoHubKeys;

impl HubDirectory for NoHubKeys {
    fn answers<'a>(
        &'a self,
        _: &'a AppState,
        _: &'a [KeyId],
        _: &'a [KeyId],
    ) -> LookupFuture<'a, SignedAnswers> {
        Box::pin(async { Ok(SignedAnswers::default()) })
    }

    fn check_configuration<'a>(&'a self, _: &'a mut PgConnection) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    fn check_hub_keys(&self, _: &[KeyId], _: UnixTime) -> Result<(), LookupError> {
        Ok(())
    }

    fn certified_hub_keys(&self, _: &[KeyId]) -> Vec<KeyId> {
        Vec::new()
    }
}

/// [`TestStanding`], with [`ORGANISATION`] as an organisation.
pub struct WithOrganisation;

impl AccountStanding for WithOrganisation {
    fn lock_standing<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<Standing>> {
        Box::pin(async move {
            let standings = TestStanding.lock_standing(conn, accounts).await?;
            let standing = |(account_id, standing): (&AccountId, Standing)| {
                let is_page = *account_id == account(ORGANISATION) && standing == Standing::Active;
                if is_page {
                    Standing::Organisation
                } else {
                    standing
                }
            };
            Ok(accounts.iter().zip(standings).map(standing).collect())
        })
    }

    fn deleted<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        TestStanding.deleted(conn, accounts)
    }

    fn hidden<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        TestStanding.hidden(conn, accounts)
    }

    fn barred<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        TestStanding.barred(conn, accounts)
    }
}

/// The account of seed 3 is an admin of [`ORGANISATION`], and nobody else
/// has a role.
pub struct OneAdmin;

impl ActsFor for OneAdmin {
    fn holds_role<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        person: &'a AccountId,
        organisation: &'a AccountId,
        role: ActingRole,
    ) -> LookupFuture<'a, bool> {
        self.acts_for(conn, person, organisation, role)
    }

    fn acts_for<'a>(
        &'a self,
        _: &'a mut PgConnection,
        person: &'a AccountId,
        organisation: &'a AccountId,
        role: ActingRole,
    ) -> LookupFuture<'a, bool> {
        let named = (*person, *organisation) == (account(3), account(ORGANISATION));
        Box::pin(async move { Ok(named && role == ActingRole::Admin) })
    }

    fn holders<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a AccountId,
        _: ActingRole,
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async { Ok(vec![account(3)]) })
    }

    fn members<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a AccountId,
    ) -> LookupFuture<'a, Vec<OrganisationMember>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// A stand-in for the page of [`ORGANISATION`], public or not.
#[derive(Clone, Default)]
pub struct OnePage(pub Arc<AtomicBool>);

impl Pages for OnePage {
    fn kind(&self) -> PageKind {
        PageKind::Organisation
    }

    fn lock_public<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a AccountId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move { Ok(self.0.load(SeqCst)) })
    }

    fn known<'a>(
        &'a self,
        _: &'a mut PgConnection,
        ids: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<(AccountId, PageStanding)>> {
        let standing = if self.0.load(SeqCst) {
            PageStanding::Shown
        } else {
            PageStanding::Unverified
        };
        let known = ids.iter().filter(|id| **id == account(ORGANISATION));
        let known = known.map(|id| (*id, standing)).collect();
        Box::pin(async move { Ok(known) })
    }

    fn has_member<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a AccountId,
        person: &'a AccountId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move { Ok(*person == account(3)) })
    }
}

/// A stand-in for the projects module: the projects it was asked for, each
/// with its name, its owner and its admin. The first has the id of 32 ones.
#[derive(Clone, Default)]
pub struct TestProjects(Arc<Mutex<Vec<(String, ProjectFounder, ProjectFounder)>>>);

impl TestProjects {
    pub fn made(&self) -> Vec<(String, ProjectFounder, ProjectFounder)> {
        self.0.lock().unwrap().clone()
    }
}

impl ProjectFounding for TestProjects {
    fn found<'a>(
        &'a self,
        _: &'a mut PgConnection,
        name: &'a str,
        owner: ProjectFounder,
        other: ProjectFounder,
    ) -> LookupFuture<'a, [u8; 16]> {
        let mut made = self.0.lock().unwrap();
        made.push((name.to_owned(), owner, other));
        let id = [u8::try_from(made.len()).unwrap() * 0x11; 16];
        Box::pin(async move { Ok(id) })
    }
}

/// A stand-in for the check of a draft by the posts and the stories module: it
/// refuses none, and knows none that somebody published before.
pub struct NoChecks(pub TestKeys);

impl PostDrafts for NoChecks {
    fn check_draft<'a>(
        &'a self,
        _: &'a AppState,
        _: &'a SignedRequest,
        _: &'a SignedPost,
    ) -> LookupFuture<'a, Result<Option<UnixTime>, Box<Problem>>> {
        Box::pin(async { Ok(Ok(Some(self.0.now()))) })
    }
}

impl StoryDrafts for NoChecks {
    fn check_draft<'a>(
        &'a self,
        _: &'a AppState,
        _: &'a SignedRequest,
        _: &'a SignedStory,
        _: Option<&'a MentionOpening>,
    ) -> LookupFuture<'a, Result<Option<UnixTime>, Box<Problem>>> {
        Box::pin(async { Ok(Ok(Some(self.0.now()))) })
    }
}

/// The body of a version, whose title and texts carry `number`.
pub fn version(number: u32) -> Value {
    json!({
        "number": number,
        "owner": "second",
        "answer_days": 7,
        "change_rounds": 2,
        "public_days": 90,
        "shares_figures": true,
        "title": format!(" Spring {number} "),
        "agreed": "Name the studio.",
        "parts": [{ "kind": "story", "by": "first", "last_day": TODAY, "shows": "The door." }],
        "note": format!("Note {number}"),
    })
}

/// The version `number`, whose parts are posts of the first side that show
/// `shows`, each with the same last day.
pub fn posts(number: u32, shows: &[&str]) -> Value {
    let part = |shows: &&str| json!({ "kind": "post", "by": "first", "last_day": TODAY + 1, "shows": shows });
    let mut version = version(number);
    version["parts"] = shows.iter().map(part).collect();
    version
}

/// The signed post of the account of `seed` with `text`.
pub fn post(seed: u8, text: &str) -> Vec<u8> {
    labelled_post(seed, text, false)
}

/// The same, with the paid-partnership label or without it.
pub fn labelled_post(seed: u8, text: &str, label: bool) -> Vec<u8> {
    let block = Block::Text(TextBlock::new(text).unwrap());
    let post = Post::new(account(seed), UnixTime::from_secs(START), None, vec![block]);
    let post = post.unwrap().with_paid_partnership(label);
    post.sign(&device(seed)).unwrap().as_bytes().to_vec()
}

/// A text story of the account of `seed`, signed at `at`, that mentions the
/// account of seed 3 with a key of its own. Returns it and the opening.
pub fn story(seed: u8, at: u64, text: &str) -> (SignedStory, MentionOpening) {
    let opening = MentionOpening::new(account(3), SymmetricKey::generate().unwrap());
    let text = StoryContent::Text(TextBlock::new(text).unwrap());
    let story = Story::new(account(seed), UnixTime::from_secs(at), text).unwrap();
    let story = story.with_mention(Some(&opening));
    (story.sign(&device(seed)).unwrap(), opening)
}

/// The envelope of a signature of the person `who`, made with the device key
/// of `key`, for `side` under `terms`.
pub fn envelope((who, key): (u8, u8), side: Side, signed_at: u64, terms: Terms) -> String {
    let at = UnixTime::from_secs(signed_at);
    let signature = TermsSignature::new(account(who), side, at, terms);
    URL_SAFE_NO_PAD.encode(signature.sign(&device(key)).unwrap().as_bytes())
}

/// The numbers of the versions in a reply.
pub fn numbers(terms: &Value) -> Vec<u64> {
    let versions = terms["versions"].as_array().unwrap();
    let number = |version: &Value| version["number"].as_u64().unwrap();
    versions.iter().map(number).collect()
}

/// The terms of the version `number` in a reply.
pub fn terms_of(terms: &Value, number: u32) -> Terms {
    let versions = terms["versions"].as_array().unwrap();
    let version = versions.iter().find(|v| v["number"] == number).unwrap();
    let bytes = URL_SAFE_NO_PAD.decode(version["terms"].as_str().unwrap());
    Terms::from_bytes(&bytes.unwrap()).unwrap()
}

/// An accepted request of the account of seed 1 to that of seed 2.
pub struct Table {
    pub site: Site,
    pub keys: TestKeys,
    pub page: OnePage,
    pub projects: TestProjects,
    pub id: String,
}

impl Table {
    pub async fn start(pool: PgPool) -> Self {
        Self::start_with(pool, |state| state).await
    }

    /// The same with what else the module takes from the state.
    pub async fn start_with(pool: PgPool, add: impl FnOnce(AppState) -> AppState) -> Self {
        let keys = TestKeys {
            clock: Arc::new(AtomicU64::new(START)),
            revoked_at: Arc::new(AtomicU64::new(u64::MAX)),
            is_suspended: Arc::default(),
        };
        let (page, projects) = (OnePage::default(), TestProjects::default());
        let (directory, pages, founding) = (keys.clone(), page.clone(), projects.clone());
        let checks = keys.clone();
        let site = Site::start_with(pool, 4, |state| {
            add(state)
                .with_key_directory(directory)
                .with_hub_directory(NoHubKeys)
                .with_account_standing(WithOrganisation)
                .with_acts_for(OneAdmin)
                .with_pages(pages)
                .with_extension(VoicesOpen)
                .with_project_founding(founding)
                .with_post_drafts(NoChecks(checks.clone()))
                .with_story_drafts(NoChecks(checks))
        })
        .await;
        let id = site.requested(1, 2, 1).await;
        let accepted = site.answer(2, &id, "accept").await;
        accepted.assert_status(StatusCode::NO_CONTENT);
        Self {
            site,
            keys,
            page,
            projects,
            id,
        }
    }

    /// From now on it is the request of the account of seed 1 to
    /// [`ORGANISATION`], which the account of seed 3 accepted. Its page is
    /// public. Returns the query with which that account acts for it.
    pub async fn ask_organisation(&mut self) -> String {
        self.site.person(ORGANISATION).await;
        let organisation = format!("?organisation={}", hex(account(ORGANISATION).as_bytes()));
        let everyone = json!({"requests_from": "everyone"});
        let setting = format!("/requests-from{organisation}");
        let set = self.site.tell("PUT", account(3), &setting, everyone).await;
        set.assert_status(StatusCode::NO_CONTENT);
        self.page.0.store(true, SeqCst);
        self.id = self.site.requested(1, ORGANISATION, 2).await;
        let accept = format!("/requests/{}/accept{organisation}", self.id);
        let accepted = self.site.ask("POST", account(3), &accept).await;
        accepted.assert_status(StatusCode::NO_CONTENT);
        organisation
    }

    /// `who` signs the version `number` for [`ORGANISATION`] with `query`, with
    /// the key of the account of seed 3.
    pub async fn sign_for(&self, who: u8, query: &str, number: u32) -> Reply {
        let terms = terms_of(&self.read(1).await.body, number);
        let signature = envelope((3, 3), Side::Second, START, terms);
        let path = format!("/requests/{}/signatures{query}", self.id);
        let body = json!({ "number": number, "signature": signature });
        self.site.tell("POST", account(who), &path, body).await
    }

    pub async fn write(&self, who: u8, body: Value) -> Reply {
        let path = format!("/requests/{}/terms", self.id);
        self.site.tell("POST", account(who), &path, body).await
    }

    pub async fn read(&self, who: u8) -> Reply {
        let path = format!("/requests/{}/terms", self.id);
        self.site.ask("GET", account(who), &path).await
    }

    pub async fn send(&self, who: u8, number: u32, envelope: &str) -> Reply {
        let path = format!("/requests/{}/signatures", self.id);
        let body = json!({ "number": number, "signature": envelope });
        self.site.tell("POST", account(who), &path, body).await
    }

    /// One of the two sides signs the version `number`, which it reads.
    pub async fn sign(&self, who: u8, number: u32) -> Reply {
        let terms = terms_of(&self.read(who).await.body, number);
        let side = Side::from_code(who).unwrap();
        let envelope = envelope((who, who), side, START, terms);
        self.send(who, number, &envelope).await
    }

    /// The account of seed 1 writes the version `number`, and both sign it.
    pub async fn agree(&self, number: u32) {
        self.agree_on(version(number)).await;
    }

    /// The same with the version `body`.
    pub async fn agree_on(&self, body: Value) {
        let number = u32::try_from(body["number"].as_u64().unwrap()).unwrap();
        let written = self.write(1, body).await;
        written.assert_status(StatusCode::CREATED);
        for who in [1, 2] {
            self.sign(who, number).await.assert_status(StatusCode::OK);
        }
    }

    /// The same with a price for each part, which the second side pays. The hub
    /// takes prices only where an organisation pays, so they go into the stored
    /// version once both signed it.
    pub async fn agree_on_prices(&self, body: Value) {
        let number = u32::try_from(body["number"].as_u64().unwrap()).unwrap();
        self.agree_on(body).await;
        let mut fields = terms_of(&self.read(1).await.body, number).fields().clone();
        for part in &mut fields.parts {
            part.price = Some(50_000);
        }
        fields.payment = Some(Payment {
            payer: Side::Second,
            commission_rate: 500,
        });
        let terms = Terms::new(fields).unwrap();
        sqlx::query("UPDATE collaborations.terms SET terms = $1 WHERE number = $2")
            .bind(terms.as_bytes())
            .bind(i32::try_from(number).unwrap())
            .execute(&self.site.pool)
            .await
            .unwrap();
    }

    pub async fn submit(&self, who: u8, (number, part): (u32, u32), post: &[u8]) -> Reply {
        let path = format!("/requests/{}/drafts", self.id);
        let post = URL_SAFE_NO_PAD.encode(post);
        let body = json!({ "number": number, "part": part, "post": post });
        self.site.tell("POST", account(who), &path, body).await
    }

    /// `who` submits what `content` holds for the first part of the first version.
    pub async fn submit_content(&self, who: u8, mut content: Value) -> Reply {
        content["number"] = json!(1);
        content["part"] = json!(0);
        let path = format!("/requests/{}/drafts", self.id);
        self.site.tell("POST", account(who), &path, content).await
    }

    /// The first side submits a post with `text` for the part `part` of the
    /// first version. Returns its id.
    pub async fn submitted(&self, part: u32, text: &str) -> String {
        let post = post(1, text);
        let submitted = self.submit(1, (1, part), &post).await;
        submitted.assert_status(StatusCode::CREATED);
        ContentId::of(&post).to_text()
    }

    pub async fn approve(&self, who: u8, draft: &str) -> Reply {
        let path = format!("/requests/{}/drafts/{draft}/approval", self.id);
        self.site.ask("POST", account(who), &path).await
    }

    pub async fn parts(&self, who: u8) -> Reply {
        let path = format!("/requests/{}/parts", self.id);
        self.site.ask("GET", account(who), &path).await
    }

    /// The drafts of the part `part` as `who` reads them.
    pub async fn drafts(&self, who: u8, part: usize) -> Value {
        self.parts(who).await.body["parts"][part]["drafts"].clone()
    }

    /// What the tasks of the worker take from the app.
    pub fn state(&self) -> AppState {
        AppState::new(self.site.pool.clone())
            .with_account_standing(WithOrganisation)
            .with_acts_for(OneAdmin)
            .with_block_check(TestBlockCheck)
            .with_follow_graph(TestGraph)
            .with_key_directory(self.keys.clone())
    }
}
