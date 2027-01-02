//! What an account keeps for people who are signed in, on a hub with every
//! module: each unsigned read of an account's content refuses it or leaves
//! it out without a reading pass, and returns it with one.

use crate::common;

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::http::StatusCode;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::comments::{comment, comment_id, publish, review, send};
use common::devices::{Device, Setup, hex, request};
use common::payments::take_payments;
use common::relay::PhotoNode;
use common::scan::base64_forms;
use common::staff::{enrolled_owner, staff_call};
use common::storage::{TempDir, photo_post, set_picture, start_hosted};
use common::{Reply, images, relay, stories};
use serde_json::{Value, json};
use sqlx::PgPool;
use utoipa::openapi::security::SecurityRequirement;
use ws_api::hosted::Hosted;
use ws_core::AccountSuspension;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::ContentId;
use ws_protocol::post::TextBlock;
use ws_protocol::story::StoryContent;

/// The unsigned operations that return nothing an account published. A new
/// unsigned operation belongs here only if that holds for it. Otherwise it
/// takes a `ws_core::Reader`, and [`Site::direct`] or [`Site::lists`] names it.
const NO_CONTENT_OF_AN_ACCOUNT: &[&str] = &[
    "GET /costs/months",
    // Keys, and whether the account was deleted: what a verifier needs.
    "GET /directory/accounts/{account}/key-standings",
    "GET /directory/accounts/{account}/root-key",
    "GET /directory/hub-keys",
    "GET /directory/hub-root-key",
    "GET /directory/key-standings/{key_id}",
    "GET /directory/providers/{provider_id}",
    "GET /directory/root-keys",
    // Sealed messages between two devices, whose accounts nobody names.
    "DELETE /identity/approval-boxes/{name}",
    "GET /identity/approval-boxes/{name}",
    "PUT /identity/approval-boxes/{name}/messages/{number}",
    "GET /identity/accounts/{account}/deletion",
    "GET /identity/sign-up",
    "GET /healthz",
    "GET /legal/{document}/{language}",
    "GET /readyz",
    // The countries, regions and towns of the list.
    "GET /posts/areas",
    // The account id alone, for a sign-in with the recovery phrase.
    "POST /identity/account-lookups",
    // The same with an opener: the account id, the root key that only the opener
    // opens, and the list of openers, which anybody with the hash can read.
    "POST /identity/opener-lookups",
    "POST /identity/accounts/{account}/sign-outs",
    // The same answer whether or not an account has the address.
    "POST /identity/email-requests",
    // Account ids and handles, for whoever has the code that went to their
    // address or the link from a mail there.
    "POST /identity/recovery-accounts",
    "POST /identity/recovery-links",
    "POST /identity/recovery-links/stop",
    "POST /identity/reservations",
    // A report without an account, a complaint with its code, and what became
    // of the one a code names.
    "POST /moderation/open-reports",
    "POST /moderation/open-reports/complaint",
    "POST /moderation/open-reports/state",
    // Counts of a published year, without any person or content.
    "GET /moderation/transparency",
    // Whether the platform itself takes support, and its limits.
    "GET /payments/platform",
    "POST /payments/webhook",
    "GET /storage/v1/providers/{provider_id}/delistings",
];

/// The unsigned operations that nobody reads without a pass, with what follows
/// their path up to its parameter and what they answer a reader with a pass.
/// No organisation has the id.
const ONLY_WITH_A_PASS: &[(&str, &str, StatusCode)] = &[
    ("GET /organisations/search", "?q=fern", StatusCode::OK),
    ("GET /projects/search", "?q=fern", StatusCode::OK),
    (
        "GET /organisations/{id}/page",
        "00000000000000000000000000000000/page",
        StatusCode::NOT_FOUND,
    ),
];

/// The unsigned operation that names several accounts, which
/// [`Site::read_together`] reads.
const TOGETHER: &str = "GET /profiles/by-account";

/// The unsigned operations that read a collection, for the test
/// `a_collection_shows_what_its_reader_may_read`: it takes staff to make one.
const COLLECTIONS: [&str; 2] = ["GET /posts/collections", "GET /posts/collections/{id}"];

/// The unsigned operations that the test
/// `a_photo_on_a_node_asks_each_viewer_of_its_post` reads: they need hosted
/// storage and a node.
const RELAYED: [&str; 2] = [
    "GET /media/relay/{post_or_story_id}/v1/objects/{object_id}",
    "GET /media/previews/{post_or_story_id}/{object_id}",
];

/// Three accounts, oldest first, each with a profile, a picture, a post, a
/// story, a goal and a comment under the first one's post. The second one
/// closes its content.
struct Site {
    setup: Setup,
    _storage: (Hosted, TempDir),
    people: Vec<Device>,
    posts: Vec<String>,
}

impl Site {
    async fn start(pool: &PgPool) -> Self {
        let (mut setup, hosted, dir) = start_hosted(pool, None).await;
        take_payments(&mut setup);
        let (mut people, mut posts) = (Vec::new(), Vec::new());
        for handle in ["fern.a", "fern.b", "fern.c"] {
            let device = setup.device().await;
            let profile = json!({"handle": handle, "display_name": "Fern"}).to_string();
            let saved = setup.signed(&device, "PUT", "/profiles/me", &profile);
            assert_eq!(setup.send(saved).await.status, StatusCode::CREATED);
            posts.push(publish(&setup, &device, handle).await);
            let topic = format!("/posts/{}/topic", posts[posts.len() - 1]);
            let set = setup.signed(&device, "PUT", &topic, r#"{"topic": "nature"}"#);
            assert_eq!(setup.send(set).await.status, StatusCode::NO_CONTENT);
            let area = format!("/posts/{}/area", posts[posts.len() - 1]);
            let set = setup.signed(&device, "PUT", &area, r#"{"area": "de-sn"}"#);
            assert_eq!(setup.send(set).await.status, StatusCode::NO_CONTENT);
            let kept = publish(&setup, &device, "Kept.").await;
            let highlight = format!(
                "UPDATE posts.posts SET on_timeline = false, highlight = true \
                 WHERE post_id = '\\x{kept}'"
            );
            run(pool, &highlight).await;
            send(&setup, &device, &comment(&device, &posts[0], handle)).await;
            assert_eq!(review(&setup).await.decided, 1);
            let text = TextBlock::new(handle).unwrap_or_else(|err| panic!("{err}"));
            let story = stories::signed(&device, setup.now().as_secs(), StoryContent::Text(text));
            let put = stories::put(&setup, &device, &story).await;
            assert_eq!(put.status, StatusCode::CREATED, "{:?}", put.body);
            let account = hex(device.account.as_bytes());
            let receives = format!(
                "INSERT INTO payments.payees (account, stated_at, words, country, state) \
                 VALUES ('\\x{account}', 1, 1, 'DE', 'enabled')"
            );
            run(pool, &receives).await;
            let goal = json!({"id": account, "amount": 10_000, "words": handle, "public": true});
            let goal = json!({"goal": goal, "total_public": true}).to_string();
            let set = setup.signed(&device, "PUT", "/payments/goal", &goal);
            assert_eq!(setup.send(set).await.status, StatusCode::OK);
            let list = format!("/payments/supporters/{account}");
            let shown = setup.signed(&device, "PUT", &list, r#"{"shown":true}"#);
            assert_eq!(setup.send(shown).await.status, StatusCode::OK);
            let set = set_picture(&setup, &device, &account, &images::jpeg(64, 64, 0)).await;
            assert_eq!(set.status, StatusCode::OK, "{:?}", set.body);
            people.push(device);
            // Everybody supports the first one publicly, who is on the list
            // for once themself: the hub would take no such gift.
            let first = hex(people[0].account.as_bytes());
            let gives = format!(
                "WITH paid AS (INSERT INTO payments.payments (id, payee, amount, currency, opened_at) \
                     SELECT gen_random_uuid(), payee, 1000, 'EUR', 1 FROM payments.payees \
                     WHERE account = '\\x{first}' RETURNING id), \
                 text AS (INSERT INTO payments.terms_texts VALUES ('none', '') ON CONFLICT DO NOTHING), \
                 sent AS (INSERT INTO payments.entries (id, kind, object_id, debit_account, \
                         credit_account, amount, currency, payment_id, entered_at) \
                     SELECT gen_random_uuid(), 'transfer', id::text, 'payable', \
                         'provider_balance', 1000, 'EUR', id, 1 FROM paid) \
                 INSERT INTO payments.support (payment, giver, visibility, words, expires_at, terms) \
                 SELECT id, payee, 'public', 1, 1, 'none' FROM paid, payments.payees \
                 WHERE account = '\\x{account}'"
            );
            run(pool, &gives).await;
        }
        Self {
            setup,
            _storage: (hosted, dir),
            people,
            posts,
        }
    }

    /// Who the second account shows what it publishes to.
    async fn set(&self, readers: &str) {
        let (device, path) = (&self.people[1], "/identity/readers");
        let body = json!({ "readers": readers });
        let put = self.setup.signed(device, "PUT", path, &body.to_string());
        assert_eq!(self.setup.send(put).await.json(), body);
        assert_eq!(self.setup.call(device, "GET", path).await.json(), body);
    }

    async fn pass(&self, setup: &Setup, reader: usize) -> String {
        let path = "/identity/reading-pass";
        let answer = setup.call(&self.people[reader], "GET", path).await;
        assert_eq!(answer.status, StatusCode::OK, "{:?}", answer.body);
        text(&answer.json()["pass"])
    }

    /// Reads `target`. A cache keeps nothing that a pass opened or that was
    /// refused, and does not answer a read with a pass from one without. Only
    /// the reader's own keeps a picture, for five minutes.
    async fn read(&self, target: &str, pass: Option<&str>) -> Reply {
        let mut request = request("GET", target, String::new(), None);
        if let Some(pass) = pass.and_then(|pass| pass.parse().ok()) {
            let headers = request.headers_mut();
            headers.insert(ws_core::READING_PASS_HEADER, pass);
        }
        let answer = self.setup.send(request).await;
        if target.contains("/pictures/") && answer.status == StatusCode::OK {
            assert_eq!(answer.header("cache-control"), "private, max-age=300");
            assert_eq!(answer.header("vary"), ws_core::READING_PASS_HEADER);
        } else if pass.is_some() || answer.status == StatusCode::UNAUTHORIZED {
            assert_eq!(answer.header("cache-control"), "no-store", "{target}");
        } else if target.starts_with("/profiles/") {
            assert_eq!(answer.header("vary"), ws_core::READING_PASS_HEADER);
        }
        answer
    }

    /// Each unsigned read of what one account published, as its route and
    /// what its parameter names, here for the account of `person`.
    fn direct(&self, person: usize) -> [(&'static str, String); 10] {
        let account = hex(self.people[person].account.as_bytes());
        let post = &self.posts[person];
        let handle = ["fern.a", "fern.b", "fern.c"][person];
        let picture = ContentId::of(&images::jpeg(64, 64, 0)).to_text();
        [
            (
                "GET /media/pictures/{page}/{content_id}",
                format!("{account}/{picture}"),
            ),
            ("GET /posts/{post_id}", post.clone()),
            ("GET /posts/by-account/{account}", account.clone()),
            ("GET /posts/highlights/{account}", account.clone()),
            ("GET /comments/by-post/{post_id}", post.clone()),
            ("GET /stories/by-account/{account}", account.clone()),
            ("GET /profiles/{handle}", handle.to_owned()),
            ("GET /profiles/by-account/{account}", account.clone()),
            ("GET /payments/goals/{recipient}", account.clone()),
            ("GET /payments/supporters/{recipient}", account),
        ]
    }

    /// Each unsigned list of what several accounts published, as its route,
    /// what its parameter names and the member with the items.
    fn lists(&self) -> [(&'static str, String, &'static str); 7] {
        let post = self.posts[0].clone();
        let account = hex(self.people[0].account.as_bytes());
        [
            ("GET /comments/by-post/{post_id}", post, "comments"),
            ("GET /posts/explore", String::new(), "posts"),
            ("GET /posts/by-topic/{topic}", "nature".to_owned(), "posts"),
            ("GET /posts/by-area/{area}", "de".to_owned(), "posts"),
            ("GET /posts/search", String::new(), "posts"),
            ("GET /profiles/search", String::new(), "profiles"),
            ("GET /payments/supporters/{recipient}", account, "accounts"),
        ]
    }

    /// Reads the profiles of everybody here and of an account that nobody has in
    /// one request, and checks that each gets what its own route answers.
    async fn read_together(&self, pass: Option<&str>) {
        let accounts = self.people.iter().map(|one| hex(one.account.as_bytes()));
        let accounts: Vec<_> = accounts.chain(["0".repeat(32)]).collect();
        let (mut profiles, mut not_found, mut closed) = (Vec::new(), Vec::new(), Vec::new());
        for account in &accounts {
            let alone = format!("/profiles/by-account/{account}");
            let one = self.read(&alone, pass).await.json();
            match one["code"].as_str() {
                None => profiles.push(one),
                Some("profile_not_found") => not_found.push(json!(account)),
                code => {
                    assert_eq!(code, Some("sign_in_required"));
                    closed.push(json!(account));
                }
            }
        }
        let list = accounts.join("&account=");
        let list = format!("/profiles/by-account?account={list}");
        let list = self.read(&list, pass).await.json();
        for (member, mut alone) in [
            ("profiles", profiles),
            ("not_found", not_found),
            ("sign_in_required", closed),
        ] {
            let mut together = list[member].as_array().cloned().unwrap_or_default();
            together.sort_by_key(Value::to_string);
            alone.sort_by_key(Value::to_string);
            assert_eq!(together, alone, "{member} {pass:?}");
        }
    }

    /// The items of the list at `target`, read one by one: how many there
    /// are, and how many of them are the second account's.
    async fn walk(&self, target: &str, member: &str, pass: Option<&str>) -> (usize, usize) {
        let account = self.people[1].account.as_bytes();
        // An item names its account in hex or in a signed envelope.
        let mut forms = base64_forms(account);
        forms.push(hex(account));
        let query = if target.ends_with("/search") {
            "q=fern&"
        } else {
            ""
        };
        let mut items = BTreeSet::new();
        let mut cursor = String::new();
        loop {
            let page = format!("{target}?{query}limit=1{cursor}");
            let page = self.read(&page, pass).await.json();
            assert_eq!(page[member].as_array().map(Vec::len), Some(1), "{page:#}");
            assert!(items.insert(page[member][0].to_string()), "{page:#}");
            if page["next_cursor"].is_null() {
                let names = |item: &&String| forms.iter().any(|form| item.contains(form));
                return (items.len(), items.iter().filter(names).count());
            }
            cursor = format!("&cursor={}", text(&page["next_cursor"]));
        }
    }
}

/// The path of `route` with what its parameter names.
fn target(route: &str, names: &str) -> String {
    let path = route.trim_start_matches("GET ");
    path.split('{').next().unwrap_or_default().to_owned() + names
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

async fn run(pool: &PgPool, sql: &str) {
    let done = sqlx::query(sqlx::AssertSqlSafe(sql)).execute(pool).await;
    done.unwrap_or_else(|err| panic!("{err}: {sql}"));
}

/// Fails also when an unsigned operation is neither read here nor listed
/// as one without an account's content.
#[sqlx::test(migrations = false)]
async fn every_unsigned_read_of_content_asks_who_may_read_it(pool: PgPool) {
    let site = Site::start(&pool).await;
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let doc = ws_api::openapi(&registry).unwrap_or_else(|err| panic!("{err}"));
    let mut unsigned = BTreeSet::new();
    for (path, item) in &doc.paths.paths {
        for (method, operation) in ws_core::operations(item) {
            // A route that also answers without its signature is unsigned.
            let security = operation.security.as_ref();
            if security.is_none_or(|all| all.contains(&SecurityRequirement::default())) {
                unsigned.insert(format!("{method} {path}"));
            }
        }
    }
    let mut known: BTreeSet<String> = NO_CONTENT_OF_AN_ACCOUNT.iter().map(|&r| r.into()).collect();
    known.extend(ONLY_WITH_A_PASS.iter().map(|read| read.0.to_owned()));
    known.extend(site.direct(1).map(|read| read.0.to_owned()));
    known.extend(site.lists().map(|read| read.0.to_owned()));
    known.extend(RELAYED.map(str::to_owned));
    known.extend(COLLECTIONS.map(str::to_owned));
    known.insert(TOGETHER.to_owned());
    assert_eq!(unsigned, known);

    let pass = site.pass(&site.setup, 0).await;
    for (route, names, answer) in ONLY_WITH_A_PASS {
        let target = target(route, names);
        let refused = site.read(&target, None).await;
        assert_eq!(refused.json()["code"], "sign_in_required", "{route}");
        let opened = site.read(&target, Some(&pass)).await;
        assert_eq!(opened.status, *answer, "{route}");
    }
    for readers in ["signed_in", "everybody"] {
        site.set(readers).await;
        for pass in [None, Some(pass.as_str())] {
            let open = readers == "everybody" || pass.is_some();
            site.read_together(pass).await;
            for (route, names, member) in site.lists() {
                let target = target(route, &names);
                let items = site.walk(&target, member, pass).await;
                let expected = if open { (3, 1) } else { (2, 0) };
                assert_eq!(items, expected, "{target} {readers} {pass:?}");
            }
            // The first account shows what it publishes to everybody.
            for (person, open) in [(0, true), (1, open)] {
                for (route, names) in site.direct(person) {
                    let what = format!("{route} {person} {readers} {pass:?}");
                    let answer = site.read(&target(route, &names), pass).await;
                    if open {
                        assert_eq!(answer.status, StatusCode::OK, "{what}");
                    } else {
                        assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{what}");
                        assert_eq!(answer.json()["code"], "sign_in_required", "{what}");
                    }
                }
            }
        }
    }
}

/// The second account closes its content, so a reader without a pass finds two
/// posts of the three, which are too few.
#[sqlx::test(migrations = false)]
async fn a_collection_shows_what_its_reader_may_read(pool: PgPool) {
    let site = Site::start(&pool).await;
    let owner = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
    let staff = enrolled_owner(&site.setup, &owner).await;
    let words = json!({"de": "Farn", "en": "Fern"});
    let body = json!({"version": 0, "title": words, "sentence": words,
                      "ends_at": site.setup.now().as_secs() + 86_400, "posts": site.posts});
    let id = "07".repeat(16);
    let put = format!("/posts/staff/collections/{id}");
    let by = (&owner, staff.as_str());
    let (status, answer) = staff_call(&site.setup, by, "PUT", &put, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let pass = site.pass(&site.setup, 0).await;
    let one = format!("/posts/collections/{id}");
    for readers in ["signed_in", "everybody"] {
        site.set(readers).await;
        for pass in [None, Some(pass.as_str())] {
            let open = readers == "everybody" || pass.is_some();
            let list = site.read("/posts/collections", pass).await.json();
            let found = list["collections"].as_array().map(Vec::len);
            assert_eq!(found, Some(open.into()), "{readers} {pass:?}");
            let read = site.read(&one, pass).await;
            if open {
                let posts = read.json()["posts"].as_array().map(Vec::len);
                assert_eq!(posts, Some(3), "{readers} {pass:?}");
            } else {
                assert_eq!(read.json()["code"], "collection_not_found");
            }
        }
    }
}

/// Also of one whose copy is on its way for somebody else, and of the hub's
/// preview.
#[sqlx::test(migrations = false)]
async fn a_photo_on_a_node_asks_each_viewer_of_its_post(pool: PgPool) {
    let (mut setup, hosted, dir) = start_hosted(&pool, None).await;
    let node = Arc::new(PhotoNode::default());
    relay::relay_from(&mut setup, &hosted, node.clone());
    let author = setup.device().await;
    let photo = images::png(12_600, 0x5a);
    let post = photo_post(&setup, &author, &photo).await;
    node.hold(&photo);
    relay::move_photos(&pool).await;
    // The photo stands in for a preview of itself.
    relay::give_preview(&pool, &photo, &photo).await;
    let body = json!({"readers": "signed_in"}).to_string();
    let put = setup.signed(&author, "PUT", "/identity/readers", &body);
    assert_eq!(setup.send(put).await.status, StatusCode::OK);
    let pass = setup.call(&author, "GET", "/identity/reading-pass").await;
    let site = Site {
        setup,
        people: vec![author],
        posts: Vec::new(),
        _storage: (hosted, dir),
    };
    let (path, pass) = (relay::path(&post, &photo), text(&pass.json()["pass"]));
    let preview = relay::preview_path(&post, &photo);
    let (opened, ()) = tokio::join!(
        site.read(&path, Some(&pass)),
        node.during(async {
            for path in [&path, &preview] {
                let refused = site.read(path, None).await;
                let problem = refused.assert_problem(StatusCode::UNAUTHORIZED);
                assert_eq!(problem["code"], "sign_in_required");
            }
        })
    );
    assert_eq!(opened.body, photo);
    assert_eq!(site.read(&preview, Some(&pass)).await.body, photo);

    let identity = ws_identity::IdentityDirectory::new();
    let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    let closing = identity.suspend(&mut tx, &site.people[0].account, [7; 16], None);
    assert!(matches!(closing.await, Ok(true)));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    for path in [&path, &preview] {
        let closed = site.read(path, Some(&pass)).await;
        assert_eq!(closed.status, StatusCode::NOT_FOUND, "{:?}", closed.body);
    }
    assert_eq!(node.asked(), 1);
}

#[sqlx::test(migrations = false)]
async fn the_pass_is_the_same_for_everybody_and_ends(pool: PgPool) {
    let site = Site::start(&pool).await;
    site.set("signed_in").await;
    // Another process of the hub, on the same database.
    let other = Setup::start(pool.clone()).await;
    let (first, second) = tokio::join!(site.pass(&site.setup, 0), site.pass(&other, 2));
    assert_eq!(first, second);
    let owner = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
    let staff = enrolled_owner(&site.setup, &owner).await;
    let by = (&owner, staff.as_str());
    let (_, answer) = staff_call(&other, by, "GET", "/staff/reading-pass", None).await;
    assert_eq!(text(&answer["pass"]), first);

    let hour_passes = "UPDATE identity.reading_passes SET hour = hour - 1";
    run(&pool, hour_passes).await;
    let still = site.read("/profiles/fern.b", Some(&first)).await;
    assert_eq!(still.status, StatusCode::OK, "{:?}", still.body);
    assert_ne!(site.pass(&site.setup, 0).await, first);
    run(&pool, hour_passes).await;
    // An ended pass is refused also where a read without one is not.
    let refused = async || {
        let refused = site.read("/posts/explore", Some(&first)).await;
        let problem = refused.assert_problem(StatusCode::UNAUTHORIZED);
        assert_eq!(problem["code"], "reading_pass_refused");
    };
    refused().await;
    // So is one of an hour to come, which a clock that went back leaves.
    run(&pool, "UPDATE identity.reading_passes SET hour = hour + 4").await;
    refused().await;
}

/// Also to people who are signed in, and with everything back after a
/// reversal. The account shows its content only to them, which the hub says
/// of an open account and not of a closed one.
#[sqlx::test(migrations = false)]
async fn what_a_closed_account_published_is_shown_to_nobody(pool: PgPool) {
    let site = Site::start(&pool).await;
    site.set("signed_in").await;
    let pass = site.pass(&site.setup, 0).await;
    let closed = hex(site.people[1].account.as_bytes());
    let answer = comment(&site.people[0], &site.posts[1], "An answer.");
    send(&site.setup, &site.people[0], &answer).await;
    assert_eq!(review(&site.setup).await.decided, 1);
    let follow = format!("/social/following/{closed}");
    let followed = site.setup.call(&site.people[0], "PUT", &follow).await;
    assert!(followed.status.is_success(), "{:?}", followed.body);
    let (naming, opening) = {
        let at = site.setup.now().as_secs();
        stories::naming(&site.people[2], at, site.people[1].account)
    };
    let opening = json!(opening);
    let sent = json!({ "mention": opening });
    let named = stories::put_with(&site.setup, &site.people[2], &naming, sent).await;
    assert_eq!(named.status, StatusCode::CREATED, "{:?}", named.body);
    let identity = ws_identity::IdentityDirectory::new();
    let case_id = [7; 16];
    for shown in [false, true] {
        let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
        if shown {
            assert!(identity.lift(&mut tx, case_id).await.is_ok());
        } else {
            let closing = identity.suspend(&mut tx, &site.people[1].account, case_id, None);
            assert!(matches!(closing.await, Ok(true)));
        }
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
        for pass in [None, Some(pass.as_str())] {
            let open = shown && pass.is_some();
            site.read_together(pass).await;
            for (route, names, member) in site.lists() {
                let items = site.walk(&target(route, &names), member, pass).await;
                assert_eq!(
                    items,
                    if open { (3, 1) } else { (2, 0) },
                    "{route} {pass:?}"
                );
            }
            for (route, names) in site.direct(1) {
                let answer = site.read(&target(route, &names), pass).await;
                let member = route.split('/').nth(1).unwrap_or_default();
                let list = serde_json::from_slice::<Value>(&answer.body).unwrap_or_default();
                let empty = list[member] == json!([]);
                let found = answer.status == StatusCode::OK && !empty;
                assert!(shown || empty || answer.status == StatusCode::NOT_FOUND);
                assert_eq!(found, open, "{route} {pass:?}: {:?}", answer.body);
            }
        }
        for (path, member) in [("/posts/feed", "posts"), ("/stories/following", "accounts")] {
            let list = site.setup.call(&site.people[0], "GET", path).await.json();
            let items = list[member].as_array().map(Vec::len);
            assert_eq!(items, Some(usize::from(shown)), "{path}: {list}");
        }
        let others = stories::live(&site.setup, &site.people[2]).await;
        assert_eq!(stories::mentions(&others).contains(&opening), shown);
        // The root key still finds the account, for a sign-in on a new device.
        let key = URL_SAFE_NO_PAD.encode(site.people[1].root.verifying_key().as_bytes());
        let body = json!({"root_key": key}).to_string();
        let lookup = request("POST", "/identity/account-lookups", body, None);
        assert_eq!(site.setup.send(lookup).await.json()["account"], closed);
    }
}

/// A report without an account goes the same way, so one of a post shows it.
/// A block between the two changes no answer.
#[sqlx::test(migrations = false)]
async fn nobody_acts_anew_on_what_a_closed_account_published(pool: PgPool) {
    let site = Site::start(&pool).await;
    let (setup, [first, closed, third]) = (&site.setup, &site.people[..]) else {
        panic!("not three people");
    };
    let [other, post, _] = &site.posts[..] else {
        panic!("not three posts");
    };
    let account = hex(closed.account.as_bytes());
    let stories = stories::ids(&stories::live(setup, closed).await);
    let theirs = comment(closed, other, "By them.");
    let under = comment(third, post, "Under theirs.");
    for (by, comment) in [(closed, &theirs), (third, &under)] {
        assert_eq!(send(setup, by, comment).await.status, StatusCode::ACCEPTED);
    }
    assert_eq!(review(setup).await.decided, 2);
    let (follow, like) = (
        format!("/social/following/{account}"),
        format!("/social/post-likes/{post}"),
    );
    for path in [&follow, &like] {
        let done = setup.call(first, "PUT", path).await;
        assert!(done.status.is_success(), "{path}: {:?}", done.body);
    }
    let reports = [
        ("post_not_found", json!({"post_id": post})),
        ("story_not_found", json!({"story_id": stories.first()})),
        ("profile_not_found", json!({"account": account})),
        (
            "comment_not_found",
            json!({"post_id": other, "comment_id": comment_id(&theirs)}),
        ),
        (
            "comment_not_found",
            json!({"post_id": post, "comment_id": comment_id(&under)}),
        ),
    ];
    let identity = ws_identity::IdentityDirectory::new();
    let case_id = [7; 16];
    for open in [false, true] {
        let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
        if open {
            assert!(identity.lift(&mut tx, case_id).await.is_ok());
        } else {
            let closing = identity.suspend(&mut tx, &closed.account, case_id, None);
            assert!(matches!(closing.await, Ok(true)));
        }
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
        let mut answers = Vec::new();
        for (code, body) in &reports {
            let mut body = body.clone();
            body["category"] = json!("hate");
            body["ground"] = json!("guideline");
            body["explanation"] = json!("It calls for violence.");
            let path = "/moderation/reports";
            let report = setup.signed(third, "POST", path, &body.to_string());
            answers.push((*code, setup.send(report).await));
            if *code == "post_not_found" {
                body["request_id"] = json!("01".repeat(32));
                let path = "/moderation/open-reports";
                answers.push((
                    *code,
                    setup
                        .send(request("POST", path, body.to_string(), None))
                        .await,
                ));
            }
        }
        let new = comment(third, post, "A new one.");
        let block = format!("/social/blocks/{account}");
        for blocked in if open { &[false][..] } else { &[true, false] } {
            let method = if *blocked { "PUT" } else { "DELETE" };
            let done = setup.call(third, method, &block).await;
            assert!(done.status.is_success(), "{method}: {:?}", done.body);
            answers.push(("post_not_found", send(setup, third, &new).await));
            answers.push(("post_not_found", setup.call(third, "PUT", &like).await));
            answers.push(("account_deleted", setup.call(third, "PUT", &follow).await));
        }
        for (code, answer) in answers {
            if open {
                assert!(answer.status.is_success(), "{code}: {:?}", answer.body);
            } else {
                assert_eq!(answer.json()["code"], code, "{:?}", answer.body);
            }
        }
        // What stands is still taken back.
        for path in [&follow, &like] {
            let done = setup.call(first, "DELETE", path).await;
            assert_eq!(done.status, StatusCode::NO_CONTENT, "{path}");
        }
        let numbers = setup.call(first, "GET", "/social/me").await.json();
        assert_eq!(numbers["following_count"], 0, "{numbers}");
    }
}

/// Both bounds are 1000. The open items come after more than that. In a search
/// closed accounts count for a reader with a pass too. The list of comments
/// goes on from where a page ended.
#[sqlx::test(migrations = false)]
async fn nobody_can_make_one_read_go_through_everything(pool: PgPool) {
    let site = Site::start(&pool).await;
    for sql in [
        "ALTER TABLE identity.accounts DROP CONSTRAINT accounts_creation_key_id_fkey",
        "CREATE TABLE crowd AS SELECT substr(sha256(n::text::bytea), 1, 16) AS account,
             'aa' || lpad(n::text, 6, '0') AS handle, n FROM generate_series(1, 2000) n",
        "INSERT INTO identity.account_ids SELECT account, 0 FROM crowd",
        "INSERT INTO identity.accounts SELECT account, account, 0, sha256(account), true FROM crowd",
        "INSERT INTO profiles.accounts SELECT account FROM crowd",
        "INSERT INTO profiles.handles SELECT handle, account FROM crowd",
        "INSERT INTO profiles.profiles SELECT account, handle, 'Fern', NULL, 0, 0 FROM crowd",
        "UPDATE comments.comments SET position = position + 2000",
        r"INSERT INTO comments.comments (comment_id, account, position, post_id, post_account,
              state, received_at, envelope, signer_key_id, record, media_key_id, published_at)
          SELECT '\x01' || sha256(crowd.account), crowd.account, n, post_id, post_account,
              state, received_at, '', signer_key_id, '', media_key_id, published_at
          FROM crowd, (SELECT * FROM comments.comments ORDER BY position LIMIT 1) AS one",
    ] {
        run(&pool, sql).await;
    }
    let comments = format!("/comments/by-post/{}?limit=1", site.posts[0]);
    let search = "/profiles/search?q=fern&sort=handle&limit=1";
    let page = site.read(search, None).await.json();
    assert_eq!(page["profiles"], json!([]));
    assert!(page["next_cursor"].is_null(), "{page:#}");
    let pass = site.pass(&site.setup, 0).await;
    let page = site.read(search, Some(&pass)).await.json();
    assert!(!page["next_cursor"].is_null(), "{page:#}");
    let close = "INSERT INTO identity.suspensions SELECT account, account, NULL FROM crowd";
    run(&pool, close).await;
    let page = site.read(search, Some(&pass)).await.json();
    assert_eq!(page["profiles"], json!([]));
    assert!(page["next_cursor"].is_null(), "{page:#}");
    for pass in [None, Some(&*pass)] {
        let (mut target, mut empty) = (comments.clone(), 0);
        loop {
            let page = site.read(&target, pass).await.json();
            if page["comments"] != json!([]) {
                break;
            }
            empty += 1;
            let cursor = page["next_cursor"].as_str().unwrap();
            target = format!("{comments}&cursor={cursor}");
        }
        assert_eq!(empty, 1);
    }
}
