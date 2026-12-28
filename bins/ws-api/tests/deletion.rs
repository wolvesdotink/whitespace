//! Account deletion and the account export across every module, with the
//! real identity module, signatures and outbox.
//!
//! The scan test fills every module with data of one account, deletes the
//! account, works off the outbox, and then searches every column of every
//! table in the database for the account's id, key ids, keys, handle and
//! post ids. It takes the tables and columns from `information_schema`, so
//! a column a module adds later is searched too, without a list kept by
//! hand. The only places it accepts are the ones the account deletion
//! keeps on purpose, which `crates/modules/identity/README.md` lists. It
//! runs with hosted storage on, so it searches the provider's state in
//! the schema `storage` too.

use crate::common;

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt;
use std::process::{Child, Command, Output, Stdio};

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::comments;
use common::devices::{Device, Setup, hex, now};
use common::hub::{TempDir, root};
use common::scan::{every_column, places, scan};
use common::staff::{enrolled_owner, staff_call};
use common::storage::{grant, start_hosted, upload_and_register};
use common::{Reply, database_url, get, lock_waiters, run_outbox, stories, while_under_way};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_api::config::STORAGE_PATH;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_identity::IdentityDirectory;
use ws_protocol::post::{Block, Post, TextBlock};
use ws_protocol::story::{Story, StoryContent};
use ws_protocol::{ContentId, KeyId};

/// The handle of the deleted account. No other account's data contains it.
const HANDLE: &str = "gone.account";

fn post(device: &Device, text: &str) -> Vec<u8> {
    let block = Block::Text(TextBlock::new(text).unwrap_or_else(|err| panic!("{err}")));
    Post::new(device.account, now(), None, vec![block])
        .and_then(|post| post.sign(&device.key))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec()
}

/// Publishes a text story of `device`, and returns its id.
async fn story(setup: &Setup, device: &Device, text: &str) -> String {
    let block = TextBlock::new(text).unwrap_or_else(|err| panic!("{err}"));
    let envelope = Story::new(device.account, now(), StoryContent::Text(block))
        .and_then(|story| story.sign(&device.key))
        .unwrap_or_else(|err| panic!("{err}"));
    let id = envelope.content_id().to_text();
    let body = json!({ "story": URL_SAFE_NO_PAD.encode(envelope.as_bytes()) }).to_string();
    let reply = setup
        .send(setup.signed(device, "PUT", &format!("/stories/{id}"), &body))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    id
}

async fn publish(setup: &Setup, device: &Device, envelope: &[u8]) -> String {
    let id = ContentId::of(envelope).to_text();
    let body = json!({ "post": URL_SAFE_NO_PAD.encode(envelope) }).to_string();
    let reply = setup
        .send(setup.signed(device, "PUT", &format!("/posts/{id}"), &body))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    id
}

#[track_caller]
fn assert_status(reply: &Reply, status: StatusCode) {
    assert_eq!(reply.status, status, "{:?}", reply.body);
}

/// The object the deleted account stores at the hub's provider.
fn photo_bytes() -> Vec<u8> {
    common::images::png(1000, 5)
}

/// The rows of served bytes in the costs module: for any account, and for
/// the platform.
async fn costs_rows(pool: &PgPool) -> (i64, i64) {
    let accounts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM costs.account_days WHERE kind = 'served_bytes'")
            .fetch_one(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    let platform: i64 =
        sqlx::query_scalar("SELECT count(*) FROM costs.platform_days WHERE kind = 'served_bytes'")
            .fetch_one(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    (accounts, platform)
}

/// How many usage events in the outbox name `device`'s account.
async fn usage_events_naming(pool: &PgPool, device: &Device) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM ws_core.events \
         WHERE topic = 'usage.recorded' AND payload::text LIKE '%' || $1 || '%'",
    )
    .bind(hex(device.account.as_bytes()))
    .fetch_one(pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"))
}

/// What the deleted account leaves in every module before the deletion.
struct Filled {
    gone: Device,
    other: Device,
    /// Every needle the scan searches for, by what it is.
    needles: BTreeMap<String, String>,
    post_ids: Vec<String>,
    /// The other account's story that mentions the deleted one.
    mentioning: String,
}

/// The rows of a direct chat of two devices of `gone` with `other`. They
/// stand in for a real one, which only an MLS client can make. The state
/// stands for a tree, which names the account.
async fn direct_chat(pool: &PgPool, gone: &Device, second: &Device, other: &Device) {
    sqlx::query(
        "INSERT INTO messaging.groups (group_id, epoch, direct, state) \
         VALUES (sha256($1), 1, ARRAY[$1, $2], $1)",
    )
    .bind(&gone.account.as_bytes()[..])
    .bind(&other.account.as_bytes()[..])
    .execute(pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    for device in [gone, second, other] {
        for rows in [
            "INSERT INTO messaging.members (group_id, account, device_key_id) \
             SELECT group_id, $1, $2 FROM messaging.groups",
            "INSERT INTO messaging.queues (account, device_key_id) VALUES ($1, $2)",
        ] {
            sqlx::query(rows)
                .bind(&device.account.as_bytes()[..])
                .bind(&KeyId::of(device.key.verifying_key()).as_bytes()[..])
                .execute(pool)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
    }
}

/// Fills every module with data of one account, and some of another
/// account that refers to it.
async fn fill(setup: &Setup) -> Filled {
    let gone = setup.device().await;
    let other = setup.device().await;
    let second = setup.second_device(&gone).await;
    direct_chat(setup.state.pool(), &gone, &second, &other).await;
    // Stands in for the route, which is closed while organisations have no voice.
    sqlx::query("INSERT INTO identity.receiving_keys (key_id, envelope) VALUES ($1, $1)")
        .bind(&KeyId::of(gone.key.verifying_key()).as_bytes()[..])
        .execute(setup.state.pool())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    // The other account stands in for an organisation.
    sqlx::query(
        "INSERT INTO identity.key_shares VALUES ($1, $2, 1, convert_to(repeat('s', 1727), 'UTF8'))",
    )
    .bind(&KeyId::of(gone.key.verifying_key()).as_bytes()[..])
    .bind(&other.account.as_bytes()[..])
    .execute(setup.state.pool())
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    setup.revoke(&second).await;
    let path = format!("/social/following/{}", hex(other.account.as_bytes()));
    assert_status(&setup.call(&gone, "PUT", &path).await, StatusCode::CREATED);
    let path = format!("/social/following/{}", hex(gone.account.as_bytes()));
    assert_status(&setup.call(&other, "PUT", &path).await, StatusCode::CREATED);
    let profile = json!({"handle": HANDLE, "display_name": "Gone", "bio": "Here a while."});
    let reply = setup
        .send(setup.signed(&gone, "PUT", "/profiles/me", &profile.to_string()))
        .await;
    assert_status(&reply, StatusCode::CREATED);
    let profile = json!({"handle": "stays.here", "display_name": "Stays"});
    let reply = setup
        .send(setup.signed(&other, "PUT", "/profiles/me", &profile.to_string()))
        .await;
    assert_status(&reply, StatusCode::CREATED);
    let kept = publish(setup, &gone, &post(&gone, "Kept until the end.")).await;
    let deleted = publish(setup, &gone, &post(&gone, "Deleted before.")).await;
    // The other account likes both posts of the deleted account, the
    // first before it is deleted.
    for id in [&kept, &deleted] {
        let path = format!("/social/post-likes/{id}");
        assert_status(&setup.call(&other, "PUT", &path).await, StatusCode::OK);
    }
    let reply = setup
        .call(&gone, "DELETE", &format!("/posts/{deleted}"))
        .await;
    assert_status(&reply, StatusCode::NO_CONTENT);
    let others = publish(setup, &other, &post(&other, "Not the deleted account's.")).await;
    // The deleted account likes the other account's post.
    let path = format!("/social/post-likes/{others}");
    assert_status(&setup.call(&gone, "PUT", &path).await, StatusCode::OK);
    // The deleted account comments on the other account's post, and the
    // other account on the deleted account's: one of each is published,
    // one of the deleted account's waits, and one it deleted.
    let gones_comment = comments::comment(&gone, &others, "Published, then gone.");
    let others_comment = comments::comment(&other, &kept, "On the kept post.");
    for (device, envelope) in [(&gone, &gones_comment), (&other, &others_comment)] {
        assert_status(
            &comments::send(setup, device, envelope).await,
            StatusCode::ACCEPTED,
        );
    }
    assert_eq!(comments::review(setup).await.decided, 2);
    let waiting = comments::comment(&gone, &others, "Still waiting.");
    assert_status(
        &comments::send(setup, &gone, &waiting).await,
        StatusCode::ACCEPTED,
    );
    let withdrawn = comments::comment(&gone, &others, "Taken back.");
    assert_status(
        &comments::send(setup, &gone, &withdrawn).await,
        StatusCode::ACCEPTED,
    );
    let path = format!("/comments/{}", comments::comment_id(&withdrawn));
    assert_status(
        &setup.call(&gone, "DELETE", &path).await,
        StatusCode::NO_CONTENT,
    );
    // The deleted account reports the other account's post.
    let report = json!({"post_id": others, "category": "spam", "ground": "guideline",
                        "explanation": "The same link again."});
    let reply = setup
        .send(setup.signed(&gone, "POST", "/moderation/reports", &report.to_string()))
        .await;
    assert_status(&reply, StatusCode::CREATED);
    // The other account reports the kept post, which opens a case.
    let report = json!({"post_id": kept, "category": "spam", "ground": "guideline",
                        "explanation": "Said before."});
    let reply = setup
        .send(setup.signed(&other, "POST", "/moderation/reports", &report.to_string()))
        .await;
    assert_status(&reply, StatusCode::CREATED);
    // An order of an authority names its profile.
    sqlx::query(
        "WITH entered AS (
             INSERT INTO moderation.orders
                 (order_id, kind, authority, country, cross_border, reference, legal_basis,
                  received_at, category, territory, redress, staff, entered_at)
             SELECT id, 'content', 'Office', 'DE', false, 'AO-1', 'Law', 1, 'hate', 'DE', 'Court',
                    id, 1 FROM (VALUES (decode(repeat('0a', 16), 'hex'))) AS v (id)
             RETURNING order_id)
         INSERT INTO moderation.ordered
         SELECT order_id, jsonb_build_object('account', $1::text) FROM entered",
    )
    .bind(hex(gone.account.as_bytes()))
    .execute(setup.state.pool())
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    // A live story, and one the account deleted.
    let live_story = story(setup, &gone, "Out today.").await;
    let path = format!("/social/story-likes/{live_story}");
    assert_status(&setup.call(&other, "PUT", &path).await, StatusCode::OK);
    let deleted_story = story(setup, &gone, "Taken down.").await;
    let path = format!("/stories/{deleted_story}");
    assert_status(
        &setup.call(&gone, "DELETE", &path).await,
        StatusCode::NO_CONTENT,
    );
    // A live story of the other account that mentions the deleted one.
    let (naming, opening) = stories::naming(&other, now().as_secs(), gone.account);
    let sent = json!({ "mention": opening });
    let reply = stories::put_with(setup, &other, &naming, sent).await;
    assert_status(&reply, StatusCode::CREATED);
    // A key package of its device. The row stands in for a real one, which
    // only an MLS client can make.
    sqlx::query(
        "INSERT INTO messaging.key_packages \
         (id, account, device_key_id, key_package, published_at, expires_at) \
         VALUES (substr($2, 1, 16), $1, $2, '', 0, 1)",
    )
    .bind(&gone.account.as_bytes()[..])
    .bind(&KeyId::of(gone.key.verifying_key()).as_bytes()[..])
    .execute(setup.state.pool())
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    // It asks the other account to work together, and lets nobody ask it. No
    // hub lets an account choose everyone yet, so that row stands in for it.
    let nobody = json!({"requests_from": "nobody"});
    let request = setup.signed(
        &gone,
        "PUT",
        "/collaborations/requests-from",
        &nobody.to_string(),
    );
    assert_status(&setup.send(request).await, StatusCode::NO_CONTENT);
    sqlx::query("INSERT INTO collaborations.sides VALUES ($1, 0)")
        .bind(&other.account.as_bytes()[..])
        .execute(setup.state.pool())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let request = json!({
        "account": hex(other.account.as_bytes()),
        "title": "A walk",
        "brief": "Ten photos of the harbour.",
        "creation_key": "0a".repeat(16),
    });
    let path = "/collaborations/requests";
    let request = setup.signed(&gone, "POST", path, &request.to_string());
    assert_status(&setup.send(request).await, StatusCode::CREATED);
    // It set up to receive money. This hub has no payment provider.
    sqlx::query(
        "INSERT INTO payments.payees (account, stated_at, words, country, connected_account) \
         VALUES ($1, 0, 1, 'DE', 'acct_1')",
    )
    .bind(&gone.account.as_bytes()[..])
    .execute(setup.state.pool())
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    // The directory signs and stores answers about the account: its root
    // key statement and the key standing of each of its device keys.
    for what in ["root-key", "key-standings"] {
        let path = format!(
            "/directory/accounts/{}/{what}",
            hex(gone.account.as_bytes())
        );
        assert_status(&setup.send(get(&path)).await, StatusCode::OK);
    }

    let mut needles = BTreeMap::new();
    needles.insert("account id".to_owned(), hex(gone.account.as_bytes()));
    needles.insert(
        "root key id".to_owned(),
        hex(KeyId::of(gone.root.verifying_key()).as_bytes()),
    );
    // The first 32 bytes of a key are enough to find it anywhere.
    needles.insert(
        "root key".to_owned(),
        hex(&gone.root.verifying_key().as_bytes()[..32]),
    );
    for (name, device) in [("first device", &gone), ("second device", &second)] {
        let key = device.key.verifying_key();
        needles.insert(format!("{name} key id"), hex(KeyId::of(key).as_bytes()));
        needles.insert(format!("{name} key"), hex(&key.as_bytes()[..32]));
    }
    needles.insert("handle".to_owned(), HANDLE.to_owned());
    needles.insert("kept post id".to_owned(), kept.clone());
    needles.insert("deleted post id".to_owned(), deleted.clone());
    needles.insert("live story id".to_owned(), live_story);
    needles.insert("deleted story id".to_owned(), deleted_story);
    for (name, envelope) in [
        ("published comment id", &gones_comment),
        ("waiting comment id", &waiting),
        ("deleted comment id", &withdrawn),
        ("comment id on its post", &others_comment),
    ] {
        needles.insert(name.to_owned(), comments::comment_id(envelope));
    }
    if setup.state.extension::<ws_media::HostedMedia>().is_some() {
        // A registered manifest with its object stored at the provider,
        // and a grant the account has not used yet.
        let bytes = photo_bytes();
        let (used, used_id) = grant(setup, &gone, &bytes).await;
        let manifest = upload_and_register(setup, &gone, &used, &bytes).await;
        let (_, unused_id) = grant(setup, &gone, b"a photo never uploaded").await;
        needles.insert("manifest id".to_owned(), manifest);
        needles.insert("used grant id".to_owned(), used_id);
        needles.insert("unused grant id".to_owned(), unused_id);
    }
    Filled {
        gone,
        other,
        needles,
        post_ids: vec![kept, deleted],
        mentioning: stories::id(&naming),
    }
}

/// Takes the operator's file `text` into the cost ledger.
async fn take_in(pool: &PgPool, text: &str) -> (usize, usize) {
    let file = ws_costs::ManualFile::new(text.as_bytes().to_vec());
    let taken = ws_costs::take_in(pool, &file)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    (taken.added, taken.already)
}

/// Closes the cost month before the one of `at`, counting the accounts
/// through the identity module.
async fn close_month(pool: &PgPool, at: u64) -> ws_costs::Closing {
    ws_costs::close_month(
        pool,
        &ws_identity::IdentityDirectory::new(),
        &ws_media::MediaRecords,
        ws_protocol::UnixTime::from_secs(at),
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"))
}

/// Every row of the ledger's tables, as text.
async fn ledger_rows(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT t::text FROM costs.ledger_entries t \
         UNION ALL SELECT t::text FROM costs.month_accounts t \
         UNION ALL SELECT t::text FROM costs.ledger_currency t ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"))
}

/// 2020-02-10T00:00:00Z: a time in February 2020, whose month before is
/// January.
const FEB_2020: u64 = 1_581_292_800;
/// 2020-03-05T00:00:00Z.
const MAR_2020: u64 = 1_583_366_400;

/// The number of accounts of a closed month stays when an account is
/// created or deleted afterwards, with the identity module's own count,
/// and the public read serves it to a stranger through the production
/// middleware.
#[sqlx::test(migrations = false)]
async fn a_closed_month_keeps_its_number_of_accounts_after_a_deletion(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let first = setup.device().await;
    let _second = setup.device().await;
    let lines = [
        r#"{"id": "jan", "month": "2020-01", "category": "infrastructure", "amount": "10.01", "currency": "EUR"}"#,
        r#"{"id": "feb", "month": "2020-02", "category": "salaries", "amount": "9.00", "currency": "EUR"}"#,
    ];
    assert_eq!(take_in(&pool, &lines.join("\n")).await, (2, 0));
    assert!(matches!(
        close_month(&pool, FEB_2020).await,
        ws_costs::Closing::Closed { accounts: 2, .. }
    ));

    // Two accounts more, and the first one deleted: three now.
    let _third = setup.device().await;
    let _fourth = setup.device().await;
    let reply = setup.send(setup.deletion(&first)).await;
    assert_status(&reply, StatusCode::ACCEPTED);
    run_outbox(&pool).await;
    assert_eq!(
        close_month(&pool, FEB_2020).await,
        ws_costs::Closing::Already
    );
    assert!(matches!(
        close_month(&pool, MAR_2020).await,
        ws_costs::Closing::Closed { accounts: 3, .. }
    ));

    let reply = setup.send(get("/costs/months?before=2020-03")).await;
    assert_status(&reply, StatusCode::OK);
    assert_eq!(reply.header("cache-control"), "public, max-age=3600");
    let picked: Vec<Value> = reply.json()["months"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| {
            json!([
                m["month"],
                m["accounts_at_close"],
                m["cost_per_account_minor"]
            ])
        })
        .collect();
    // 900 / 3 = 300; 1001 / 2 = 500.5, rounded to 501.
    assert_eq!(
        picked,
        [json!(["2020-02", 3, "300"]), json!(["2020-01", 2, "501"])]
    );
    // A refusal is not kept by any cache.
    let refused = setup.send(get("/costs/months?before=2020")).await;
    assert_status(&refused, StatusCode::BAD_REQUEST);
    assert_eq!(refused.header("cache-control"), "no-store");
}

fn deletion_path(device: &Device) -> String {
    format!(
        "/identity/accounts/{}/deletion",
        hex(device.account.as_bytes())
    )
}

/// The operator on the hub's server.
struct Operator {
    url: String,
    /// The staff id of a current owner.
    staff: String,
    /// The staff ids of a moderator and of a revoked owner.
    others: [String; 2],
    dir: TempDir,
}

impl Operator {
    async fn of(setup: &Setup) -> Self {
        let owner = SigningKey::generate(SignatureAlgorithm::MlDsa65);
        Self::with(setup, &owner.unwrap_or_else(|e| panic!("{e}"))).await
    }

    /// With the staff key `owner`.
    async fn with(setup: &Setup, owner: &SigningKey) -> Self {
        let key =
            || SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
        let staff = enrolled_owner(setup, owner).await;
        let by = (owner, staff.as_str());
        let mut others = [String::new(), String::new()];
        for (other, role) in others.iter_mut().zip(["moderator", "owner"]) {
            let public = URL_SAFE_NO_PAD.encode(key().verifying_key().as_bytes());
            let body = json!({"key": public, "roles": [role]});
            let (_, member) = staff_call(setup, by, "POST", "/staff/members", Some(body)).await;
            *other = member["staff"].as_str().unwrap_or_default().to_owned();
        }
        let path = format!("/staff/members/{}", others[1]);
        let (status, _) = staff_call(setup, by, "DELETE", &path, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let dir = TempDir::new();
        dir.write("root.public", root().verifying_key().as_bytes());
        Self {
            url: database_url(setup.state.pool()),
            staff,
            others,
            dir,
        }
    }

    /// Runs `ws-api` with `command` on the account `named`, without a
    /// terminal.
    fn run(&self, command: &[&str], owner: &str, reason: &str, rest: &[&str]) -> Output {
        self.command(&[command, &["--by", owner, "--reason", reason], rest].concat())
    }

    fn command(&self, arguments: &[&str]) -> Output {
        let output = self.start(arguments).wait_with_output();
        output.unwrap_or_else(|err| panic!("cannot run ws-api: {err}"))
    }

    fn start(&self, arguments: &[&str]) -> Child {
        Command::new(env!("CARGO_BIN_EXE_ws-api"))
            .args(arguments)
            .env_clear()
            .env("DATABASE_URL", &self.url)
            .env("WS_HUB_ROOT_KEY_FILE", self.dir.path().join("root.public"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|err| panic!("cannot run ws-api: {err}"))
    }
}

/// The operator's entries of the staff log: "action actor account: reason".
async fn operator_entries(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT format('%s %s %s: %s', action, encode(actor, 'hex'), encode(resource, 'hex'), reason)
         FROM staff.log JOIN identity.operator_reasons ON entry = seq ORDER BY seq",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"))
}

/// How many key standing answers and root key statements the directory
/// stores about the account.
async fn directory_answers(pool: &PgPool, gone: &Device) -> (i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM directory.key_standings WHERE account = $1),
                (SELECT count(*) FROM directory.root_key_statements WHERE account = $1)",
    )
    .bind(&gone.account.as_bytes()[..])
    .fetch_one(pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"))
}

/// What the deletion keeps, row by row: the account id with no issue time,
/// the deletion time, the device key ids with no account, and the handle
/// held for nobody for 30 days from the profile cleanup.
async fn assert_retained(pool: &PgPool, gone: &Device, deleted_at: i64) {
    let id = &gone.account.as_bytes()[..];
    let issued: Option<Option<i64>> =
        sqlx::query_scalar("SELECT issued_at FROM identity.account_ids WHERE account = $1")
            .bind(id)
            .fetch_optional(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(issued, Some(None), "the id stays, with no issue time");
    let recorded: i64 =
        sqlx::query_scalar("SELECT deleted_at FROM identity.deleted_accounts WHERE account = $1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(recorded, deleted_at);
    // An organisation whose key it had keeps the day, not the time.
    let lost: i64 = sqlx::query_scalar("SELECT since FROM identity.voice_losses")
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(lost, deleted_at - deleted_at % 86_400);
    let retired: i64 = sqlx::query_scalar("SELECT count(*) FROM identity.retired_keys")
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(retired, 2, "the two device key ids, and no other key");
    let (account, held_until): (Option<Vec<u8>>, Option<i64>) =
        sqlx::query_as("SELECT account, held_until FROM profiles.handles WHERE handle = $1")
            .bind(HANDLE)
            .fetch_one(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(account, None);
    let held_until = held_until.unwrap_or(-1);
    let later = i64::try_from(now().as_secs()).unwrap_or(i64::MAX);
    // The hold runs 30 days from the profile cleanup, which ran after the
    // deletion and before now.
    assert!(
        (deleted_at + 30 * 86_400..=later + 30 * 86_400).contains(&held_until),
        "held until {held_until}, deleted at {deleted_at}"
    );
}

/// The command ends the account as the person's own deletion does, and adds
/// the operator's entry in the staff log.
#[sqlx::test(migrations = false)]
async fn a_deletion_by_the_operator_ends_as_the_persons_own(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let gone = setup.device().await;
    let profile = json!({"handle": HANDLE, "display_name": "Gone"});
    let reply = setup
        .send(setup.signed(&gone, "PUT", "/profiles/me", &profile.to_string()))
        .await;
    assert_status(&reply, StatusCode::CREATED);

    delete_as_operator(&setup, &gone).await;
    assert_status(
        &setup.call(&gone, "GET", "/profiles/me").await,
        StatusCode::UNAUTHORIZED,
    );
    run_outbox(&pool).await;
    let status = setup.send(get(&deletion_path(&gone))).await;
    assert_eq!(status.json()["complete"], true, "{:?}", status.body);
    let needles = BTreeMap::from([
        ("account id".to_owned(), hex(gone.account.as_bytes())),
        (
            "device key id".to_owned(),
            hex(KeyId::of(gone.key.verifying_key()).as_bytes()),
        ),
        ("handle".to_owned(), HANDLE.to_owned()),
    ]);
    let kept = places(&[
        ("identity.account_ids.account", &["account id"]),
        ("identity.deleted_accounts.account", &["account id"]),
        ("identity.retired_keys.key_id", &["device key id"]),
        ("profiles.handles.handle", &["handle"]),
        ("staff.log.resource", &["account id"]),
    ]);
    assert_eq!(scan(&pool, &needles).await, kept);
}

/// Refused with a wrong handle, without a terminal to ask at, for staff who
/// are no current owner and without a reason, the command changes nothing.
/// Then it deletes.
async fn delete_as_operator(setup: &Setup, gone: &Device) {
    let operator = Operator::of(setup).await;
    let staff = operator.staff.as_str();
    let delete = |owner: &str, reason: &str, confirm: &[&str]| {
        operator.run(&["--delete-account", HANDLE], owner, reason, confirm)
    };
    let [moderator, revoked] = &operator.others;
    let right = &["--confirm", HANDLE][..];
    let wrong = &["--confirm", "stays.here"][..];
    for (owner, reason, confirm, why) in [
        (staff, "File 14", wrong, "that is not gone.account"),
        (staff, "File 14", &[], "no terminal to ask at"),
        (moderator, "File 14", right, "no current owner"),
        (revoked, "File 14", right, "no current owner"),
        (staff, " ", right, "--reason takes"),
    ] {
        let refused = delete(owner, reason, confirm);
        assert_eq!(refused.status.code(), Some(1), "{refused:?}");
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(stderr.contains(why), "{stderr}");
        let mine = setup.call(gone, "GET", "/profiles/me").await;
        assert_status(&mine, StatusCode::OK);
        assert!(operator_entries(setup.state.pool()).await.is_empty());
    }
    let deleted = delete(staff, "File 14", right);
    assert!(deleted.status.success(), "{deleted:?}");
    let entry = format!(
        "account_delete {staff} {}: File 14",
        hex(gone.account.as_bytes())
    );
    assert_eq!(operator_entries(setup.state.pool()).await, [entry]);
}

#[sqlx::test(migrations = false)]
async fn a_deleted_account_leaves_only_what_the_deletion_keeps(pool: PgPool) {
    let (setup, hosted, _dir) = start_hosted(&pool, None).await;
    let filled = fill(&setup).await;
    let Filled {
        gone,
        other,
        needles,
        post_ids,
        ..
    } = &filled;
    // The other account reads the deleted account's photo, and a metering
    // step charges the bytes to the deleted account, its only holder.
    let photo = ContentId::of(&photo_bytes()).to_text();
    let read = setup
        .send(get(&format!("{STORAGE_PATH}/v1/objects/{photo}")))
        .await;
    assert_status(&read, StatusCode::OK);
    let metered = hosted
        .meter_now()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(metered.served_bytes, photo_bytes().len() as u128);
    // A moderator's removal of a post, which notifies its author. The post
    // id names no post, so no other module changes.
    let removal = ws_core::PostRemoved {
        case_id: "0c".repeat(16),
        post_id: ContentId::of(b"no post").to_text(),
        account: Some(hex(gone.account.as_bytes())),
        delist_media: false,
    };
    let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    ws_core::publish(&mut tx, &removal)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    run_outbox(&pool).await;
    assert_eq!(costs_rows(&pool).await, (1, 1));
    // The cost ledger and a closed month hold rows, so the scan below
    // searches them too.
    let entry = r#"{"id": "servers", "month": "2020-01", "category": "infrastructure", "amount": "10.00", "currency": "EUR", "note": "invoice"}"#;
    assert_eq!(take_in(&pool, entry).await, (1, 0));
    assert!(matches!(
        close_month(&pool, FEB_2020).await,
        ws_costs::Closing::Closed { accounts: 2, .. }
    ));
    let ledger_before = ledger_rows(&pool).await;
    assert_eq!(ledger_before.len(), 3, "{ledger_before:?}");
    let columns = every_column(&pool).await;
    for table in [
        "costs.ledger_currency",
        "costs.ledger_entries",
        "costs.month_accounts",
    ] {
        assert!(
            columns.iter().any(|(name, _, _)| name == table),
            "the scan does not search {table}"
        );
    }
    // The scan finds the data before the deletion: it is not blind.
    let before = scan(&pool, needles).await;
    assert!(
        before.contains_key("costs.account_days.account"),
        "{before:#?}"
    );
    // The likes the account gave and the likes of its post, its comments
    // and the comments on its post, and its notification.
    for place in [
        "notifications.notifications.account",
        "social.post_likes.liker",
        "social.post_likes.post_id",
        "social.liked_posts.post_id",
        "social.liked_posts.author",
        "comments.comments.comment_id",
        "comments.comments.account",
        "comments.comments.post_account",
        "comments.comments.post_id",
        "comments.comments.signer_key_id",
        "comments.commented_posts.post_id",
        "comments.commented_posts.post_account",
        "moderation.cases.author",
        "moderation.ordered.named",
    ] {
        assert!(before.contains_key(place), "{place}: {before:#?}");
    }
    for needle in needles.keys() {
        assert!(
            before.values().any(|names| names.contains(needle)),
            "the scan does not find the {needle} before the deletion: {before:#?}"
        );
    }

    // Both device keys, the revoked one included, and the root key.
    assert_eq!(directory_answers(&pool, gone).await, (2, 1));

    // Through the production middleware, a found profile may be stored by
    // a cache only if the cache asks the hub again before each use, so the
    // deletion below ends what any cache serves.
    let profile = setup.send(get(&format!("/profiles/{HANDLE}"))).await;
    assert_status(&profile, StatusCode::OK);
    assert_eq!(profile.header("cache-control"), "public, no-cache");

    // The unsigned status route answers no-store through the production
    // middleware, before the deletion and after it, so no cache keeps an
    // answer that the deletion or the cleanup changes.
    let status = setup.send(get(&deletion_path(gone))).await;
    assert_status(&status, StatusCode::NOT_FOUND);
    assert_eq!(status.header("cache-control"), "no-store");
    let row = setup.call(other, "GET", "/stories/following").await;
    assert_eq!(
        row.json()["accounts"][0]["account"],
        hex(gone.account.as_bytes())
    );

    let reply = setup.send(setup.deletion(gone)).await;
    assert_status(&reply, StatusCode::ACCEPTED);

    // From the moment the hub accepted it, before any handler ran.
    let status = setup.send(get(&deletion_path(gone))).await;
    assert_status(&status, StatusCode::OK);
    assert_eq!(status.header("cache-control"), "no-store");
    assert_eq!(status.json()["complete"], false);
    assert_status(
        &setup.send(get(&format!("/profiles/{HANDLE}"))).await,
        StatusCode::NOT_FOUND,
    );
    for id in post_ids {
        assert_status(
            &setup.send(get(&format!("/posts/{id}"))).await,
            StatusCode::NOT_FOUND,
        );
    }
    let path = format!("/stories/by-account/{}", hex(gone.account.as_bytes()));
    let stories = setup.send(get(&path)).await;
    assert_eq!(stories.json()["stories"], json!([]));
    let row = setup.call(other, "GET", "/stories/following").await;
    assert_eq!(row.json()["accounts"], json!([]));
    let followers = setup.call(other, "GET", "/social/followers").await;
    assert_status(&followers, StatusCode::OK);
    assert_eq!(followers.json()["accounts"], json!([]));
    let following = setup.call(other, "GET", "/social/following").await;
    assert_eq!(following.json()["accounts"], json!([]));
    assert_status(
        &setup.call(gone, "GET", "/profiles/me").await,
        StatusCode::UNAUTHORIZED,
    );
    assert_status(&setup.export(gone).await.0, StatusCode::UNAUTHORIZED);
    // The directory serves no answer about the account from the deletion
    // on (section 9.5), before its handler removed the stored ones.
    for what in ["root-key", "key-standings"] {
        let path = format!(
            "/directory/accounts/{}/{what}",
            hex(gone.account.as_bytes())
        );
        assert_status(&setup.send(get(&path)).await, StatusCode::NOT_FOUND);
    }

    // A metering step after the hub accepted the deletion and before the
    // provider ended the account: its report still charges the account,
    // for the bytes read now, and the sink must leave it out. An event
    // that named it could outlive the erasure in the outbox.
    let before_step = usage_events_naming(&pool, gone).await;
    let read = setup
        .send(get(&format!("{STORAGE_PATH}/v1/objects/{photo}")))
        .await;
    assert_status(&read, StatusCode::OK);
    let metered = hosted
        .meter_now()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(metered.served_bytes, photo_bytes().len() as u128);
    assert_eq!(
        usage_events_naming(&pool, gone).await,
        before_step,
        "a usage event after the deletion names the deleted account"
    );

    run_outbox(&pool).await;
    assert_eq!(directory_answers(&pool, gone).await, (0, 0));
    let status = setup.send(get(&deletion_path(gone))).await;
    assert_eq!(status.json()["complete"], true, "{:?}", status.body);
    let deleted_at = status.json()["deleted_at"].as_i64().unwrap_or(-1);
    assert_retained(&pool, gone, deleted_at).await;
    let queue = setup.call(other, "GET", "/messaging/queue").await.json();
    let entries = queue["entries"].as_array().cloned().unwrap_or_default();
    let kinds: Vec<&Value> = entries.iter().map(|entry| &entry["kind"]).collect();
    assert_eq!(kinds, ["device_revoked", "account_deleted"]);

    // The provider keeps the ids of the account's grants, without the
    // account, until each grant's expiry plus the clock skew: the
    // revocations, so no upload under them completes, and the record of
    // the used grant, as for any grant. It also keeps the account id on
    // its list of ended accounts until its sweep removes the entry, 4200
    // seconds after the reading of the first sweep that found it.
    let grants: &[&str] = &["unused grant id", "used grant id"];
    let kept = places(&[
        ("identity.account_ids.account", &["account id"]),
        ("identity.deleted_accounts.account", &["account id"]),
        (
            "identity.retired_keys.key_id",
            &["first device key id", "second device key id"],
        ),
        ("messaging.groups.state", &["account id"]),
        (
            "messaging.messages.data",
            &["account id", "second device key id"],
        ),
        ("moderation.cases.content_id", &["kept post id"]),
        ("profiles.handles.handle", &["handle"]),
        ("storage.ended_accounts.account", &["account id"]),
        ("storage.grant_records.grant_id", &["used grant id"]),
        ("storage.revoked_grants.grant_id", grants),
    ]);
    assert_eq!(scan(&pool, needles).await, kept);
    // The costs module keeps the platform's total, which names nobody, and
    // the ledger and the closed month as they were.
    assert_eq!(costs_rows(&pool).await, (0, 1));
    assert_eq!(ledger_rows(&pool).await, ledger_before);
    let usage = hosted
        .media
        .storage()
        .account_usage(gone.account)
        .await
        .unwrap_or_else(|err| panic!("{err:?}"));
    assert_eq!(
        (usage.stored_bytes, usage.pending_bytes, usage.uploads),
        (0, 0, 0)
    );
    let account: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT account FROM profiles.handles WHERE handle = $1")
            .bind(HANDLE)
            .fetch_one(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(account, None, "the held handle names no account");

    // A case as an earlier version left it: the operator's statement of
    // docs/data-export-and-deletion.md takes the account off it.
    sqlx::query("UPDATE moderation.cases SET author = $1 WHERE author IS NULL")
        .bind(&gone.account.as_bytes()[..])
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let statement = include_str!("../../../docs/data-export-and-deletion.md")
        .split("```sql\n")
        .filter_map(|block| block.split("```").next())
        .find(|block| block.starts_with("-- Take accounts deleted earlier off their cases"))
        .unwrap_or_else(|| panic!("the page holds no such statement"));
    let changed = sqlx::query(statement)
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .rows_affected();
    assert_eq!(changed, 1);

    // At the end of the hold, the next profile change removes the handle.
    // The profiles module's clock never goes back, so moving its stored
    // value forward is what a later system time would do.
    sqlx::query(
        "UPDATE profiles.clock
         SET value = (SELECT held_until FROM profiles.handles WHERE handle = $1)",
    )
    .bind(HANDLE)
    .execute(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let profile = json!({"handle": "stays.here", "display_name": "Stays on"});
    let reply = setup
        .send(setup.signed(other, "PUT", "/profiles/me", &profile.to_string()))
        .await;
    assert_status(&reply, StatusCode::OK);
    let kept = places(&[
        ("identity.account_ids.account", &["account id"]),
        ("identity.deleted_accounts.account", &["account id"]),
        (
            "identity.retired_keys.key_id",
            &["first device key id", "second device key id"],
        ),
        ("messaging.groups.state", &["account id"]),
        (
            "messaging.messages.data",
            &["account id", "second device key id"],
        ),
        ("moderation.cases.content_id", &["kept post id"]),
        ("storage.ended_accounts.account", &["account id"]),
        ("storage.grant_records.grant_id", &["used grant id"]),
        ("storage.revoked_grants.grant_id", grants),
    ]);
    assert_eq!(scan(&pool, needles).await, kept);
    assert!(!hosted.stopped());
}

/// The operator's file holds what the person's own export holds, for its
/// owner only. A refused export writes nothing, and one that fails leaves no
/// file, only its entry in the staff log.
#[sqlx::test(migrations = false)]
async fn the_operators_export_is_the_persons_own(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let filled = fill(&setup).await;
    let operator = Operator::of(&setup).await;
    let account = hex(filled.gone.account.as_bytes());
    let file = operator.dir.path().join("export.jsonl");
    let export = |named: &str, owner: &str, reason: &str, confirm: &[&str]| {
        let to = ["--to", file.to_str().unwrap_or_default()];
        let rest = [&to[..], confirm].concat();
        let named = ["--export-account", named, "--for-the-person"];
        operator.run(&named, owner, reason, &rest)
    };
    let right = &["--confirm", HANDLE][..];
    let staff = operator.staff.as_str();
    let wrong = &["--confirm", "stays.here"][..];
    for (named, owner, reason, confirm) in [
        (HANDLE, operator.others[0].as_str(), "File 14", right),
        (HANDLE, staff, "", right),
        ("nobody.here", staff, "File 14", right),
        (HANDLE, staff, "File 14", wrong),
        (HANDLE, staff, "File 14", &[]),
    ] {
        let refused = export(named, owner, reason, confirm);
        assert_eq!(refused.status.code(), Some(1), "{refused:?}");
        assert!(!file.exists(), "{refused:?}");
    }
    assert!(operator_entries(&pool).await.is_empty());

    let (_, own) = setup.export(&filled.gone).await;
    let exported = export(HANDLE, staff, "File 14", right);
    assert!(exported.status.success(), "{exported:?}");
    let stdout = String::from_utf8_lossy(&exported.stdout);
    assert!(
        stdout.contains(&account) && stdout.contains(HANDLE),
        "{stdout}"
    );
    let mode = std::fs::metadata(&file).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(mode.permissions().mode() & 0o777, 0o600);
    let written = std::fs::read(&file).unwrap_or_else(|err| panic!("{err}"));
    let lines = |bundle: &[u8]| -> Vec<Value> {
        let mut lines: Vec<Value> = String::from_utf8_lossy(bundle)
            .lines()
            .map(|line| serde_json::from_str(line).unwrap_or_else(|err| panic!("{err}")))
            .collect();
        lines[0]["exported_at"] = Value::Null;
        lines
    };
    assert_eq!(lines(&written), lines(&own.unwrap_or_default()));

    let again = export(&account, staff, "File 14", right);
    assert_eq!(again.status.code(), Some(1), "{again:?}");
    assert_eq!(std::fs::read(&file).ok(), Some(written));
    assert_eq!(operator_entries(&pool).await.len(), 1);

    // The file is there when a timer of the server ends the preparation,
    // which reads as busy.
    std::fs::remove_file(&file).unwrap_or_else(|err| panic!("{err}"));
    let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("LOCK TABLE identity.clock IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    // The command's session takes this shorter limit over its own of 5 s.
    sqlx::query(
        "DO $$ BEGIN EXECUTE format('ALTER DATABASE %I SET lock_timeout = ''300ms''',
                                    current_database()); END $$",
    )
    .execute(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let failed = export(&account, staff, "File 14", right);
    assert_eq!(failed.status.code(), Some(1), "{failed:?}");
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(stderr.contains("Retry later"), "{stderr}");
    assert!(!file.exists(), "{failed:?}");
    assert_eq!(operator_entries(&pool).await.len(), 2);
}

#[sqlx::test(migrations = false)]
async fn an_export_for_an_authority_holds_what_its_order_asks_for_and_nobody_is_told(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let filled = fill(&setup).await;
    let key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
    let operator = Operator::with(&setup, &key).await;
    let staff = operator.staff.as_str();
    let by = (&key, staff);
    let orders = "/moderation/information-orders";
    let body = json!({"order": {
        "authority": "Public prosecutor of Example", "country": "DE", "reference": "StA-1",
        "legal_basis": "Section 22 of the TDDDG", "received_at": 1_767_225_600,
        "redress": "A complaint to the court of Example"}});
    let (status, entered) = staff_call(&setup, by, "POST", orders, Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{entered}");
    let order = entered["order_id"].as_str().unwrap_or_default();
    let file = operator.dir.path().join("order.jsonl");
    let to = file.to_str().unwrap_or_default();
    let by_owner = ["--by", staff, "--to", to, "--confirm", HANDLE];
    let export =
        |of: &[&str]| operator.command(&[&["--export-account", HANDLE], of, &by_owner].concat());
    let none = "0".repeat(32);
    for of in [
        &[][..],
        &["--reason", "An order"],
        &["--order", order, "--records", ""],
        &["--order", order, "--records", "identity,everything"],
        &["--order", &none, "--records", "identity"],
    ] {
        let refused = export(of);
        assert_eq!(refused.status.code(), Some(1), "{refused:?}");
        assert!(!file.exists(), "{refused:?}");
    }
    assert!(operator_entries(&pool).await.is_empty());

    let asked = ["--order", order, "--records", "profiles,identity"];
    // While it reads the profile, the person's own export runs as always.
    let hold = async |sql: &'static str| {
        let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
        let held = sqlx::raw_sql(sql).execute(&mut *tx).await;
        held.unwrap_or_else(|err| panic!("{err}"));
        tx
    };
    let reading = hold("LOCK TABLE profiles.removed_values IN ACCESS EXCLUSIVE MODE").await;
    let noting = hold("SELECT FROM moderation.information_orders FOR UPDATE").await;
    let running = operator.start(&[&["--export-account", HANDLE], &asked[..], &by_owner].concat());
    lock_waiters(&pool, 1).await;
    let both_read = async {
        lock_waiters(&pool, 2).await;
        reading
            .rollback()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    };
    let ((own, _), ()) = tokio::join!(setup.export(&filled.gone), both_read);
    assert_status(&own, StatusCode::OK);
    // The file is not there before the order says that it went out.
    lock_waiters(&pool, 1).await;
    let read = |name: &str| std::fs::read_to_string(operator.dir.path().join(name));
    let beside = read("order.jsonl.unfinished").unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(read("order.jsonl").ok().as_deref(), Some(""));
    noting
        .rollback()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let exported = running
        .wait_with_output()
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(exported.status.success(), "{exported:?}");
    let written = read("order.jsonl").unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(written, beside);
    assert!(read("order.jsonl.unfinished").is_err());
    let lines: Vec<Value> = written
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    assert_eq!(lines[0]["sections"], json!(["identity", "profiles"]));
    let sections = lines.iter().filter(|line| line["type"] == "record");
    let sections: BTreeSet<_> = sections
        .filter_map(|line| line["section"].as_str())
        .collect();
    assert_eq!(sections, BTreeSet::from(["identity", "profiles"]));
    let account = hex(filled.gone.account.as_bytes());
    let log = [format!("account_export {staff} {account}: order {order}")];
    assert_eq!(operator_entries(&pool).await, log);
    let (_, list) = staff_call(&setup, by, "GET", orders, None).await;
    let given = &list["orders"][0]["given"];
    assert_eq!(given[0]["account"], json!(account));
    assert_eq!(given[0]["sections"], json!(["identity", "profiles"]));

    let path = "/moderation/disclosures";
    let read = async || setup.call(&filled.gone, "GET", path).await.json();
    assert_eq!(read().await, json!({"disclosures": []}));
    let act = |act: &str| format!("{orders}/{order}/{act}");
    let real = Some(json!({"not_an_order": false}));
    staff_call(&setup, by, "POST", &act("answer"), real).await;
    std::fs::remove_file(&file).unwrap_or_else(|err| panic!("{err}"));
    let late = export(&asked);
    assert!(!late.status.success() && !file.exists(), "{late:?}");
    let (status, told) = staff_call(&setup, by, "POST", &act("tell"), None).await;
    assert_eq!(status, StatusCode::OK, "{told}");
    assert_eq!(read().await["disclosures"][0]["order_id"], json!(order));

    // The deletion takes the account off the order.
    assert_status(
        &setup.send(setup.deletion(&filled.gone)).await,
        StatusCode::ACCEPTED,
    );
    run_outbox(&pool).await;
    let (_, list) = staff_call(&setup, by, "GET", orders, None).await;
    assert_eq!(list["orders"][0]["given"][0]["account"], Value::Null);
}

/// The export for an authority notes the account while it is deleted. The
/// deletion waits for the note, so it finds it and takes the account off it.
#[sqlx::test(migrations = false)]
async fn no_order_keeps_an_account_deleted_while_its_export_was_noted(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let gone = setup.device().await;
    let order = [7; 16];
    let entered = sqlx::query(
        "INSERT INTO moderation.information_orders (order_id, authority, country, reference,
             legal_basis, received_at, redress, staff, entered_at)
         VALUES ($1, 'Office', 'DE', 'StA-1', 'A law', 1, 'A court', $1, 2)",
    );
    let entered = entered.bind(&order[..]).execute(&pool).await;
    entered.unwrap_or_else(|err| panic!("{err}"));
    let noted = async {
        let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
        let standing = IdentityDirectory::new();
        let sections = ["identity"];
        let gave =
            ws_moderation::information::gave(&mut tx, &standing, order, &gone.account, &sections);
        let gave = gave.await.unwrap_or_else(|err| panic!("{err}"));
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
        gave
    };
    let deletion = setup.send(setup.deletion(&gone));
    let given = "moderation.information_given";
    let (noted, deleted) = while_under_way(&pool, given, noted, deletion).await;
    assert!(noted);
    assert_status(&deleted, StatusCode::ACCEPTED);
    run_outbox(&pool).await;
    let left: Vec<Option<Vec<u8>>> =
        sqlx::query_scalar("SELECT account FROM moderation.information_given")
            .fetch_all(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(left, [None]);
}

/// The bundle of one account: a header naming every module, records of
/// each, and an end line that counts them.
#[sqlx::test(migrations = false)]
async fn the_export_bundles_every_module(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let filled = fill(&setup).await;
    let gone = &filled.gone;
    // A day of usage, as hosted storage would report it. Yesterday's: the
    // export leaves out the current day until it is over.
    let usage = ws_core::UsageRecorded {
        source: "test".to_owned(),
        entries: vec![ws_core::UsageEntry::new(
            &gone.account,
            ws_core::day_of(ws_protocol::UnixTime::from_secs(now().as_secs() - 86_400)),
            ws_core::UsageKind::ServedBytes,
            1_000,
        )],
        platform: Vec::new(),
    };
    // A moderator's removal of a post, which notifies its author, and the
    // decision of a report of the account, which notifies it as the
    // reporter. The ids name nothing, so no other module changes.
    let removal = ws_core::PostRemoved {
        case_id: "0c".repeat(16),
        post_id: ContentId::of(b"no post").to_text(),
        account: Some(hex(gone.account.as_bytes())),
        delist_media: false,
    };
    let decided = ws_core::ReportDecided {
        report_id: "0d".repeat(16),
        reporter: hex(gone.account.as_bytes()),
    };
    let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    ws_core::publish(&mut tx, &usage)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    ws_core::publish(&mut tx, &removal)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    ws_core::publish(&mut tx, &decided)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    run_outbox(&pool).await;
    let readers = r#"{"readers":"signed_in"}"#;
    let put = setup.signed(gone, "PUT", "/identity/readers", readers);
    assert_status(&setup.send(put).await, StatusCode::OK);
    let (reply, bundle) = setup.export(gone).await;
    assert_status(&reply, StatusCode::OK);
    assert_eq!(
        reply.header("content-type"),
        "application/vnd.whitespace.sealed-export"
    );
    assert_eq!(reply.header("cache-control"), "no-store");
    // What crossed the connection is sealed: no line of the bundle and no
    // identifier of the account appears in it.
    let account_hex = hex(gone.account.as_bytes());
    assert!(!String::from_utf8_lossy(&reply.body).contains(&account_hex));
    let bundle = bundle.unwrap_or_default();
    assert_eq!(bundle.last(), Some(&b'\n'));
    let lines: Vec<Value> = bundle[..bundle.len() - 1]
        .split(|&b| b == b'\n')
        .map(|line| serde_json::from_slice(line).unwrap_or_else(|err| panic!("{err}")))
        .collect();
    let header = &lines[0];
    assert_eq!(header["type"], "header");
    assert_eq!(header["format"], "whitespace-account-export");
    assert_eq!(header["version"], 1);
    assert_eq!(header["account"], json!(hex(gone.account.as_bytes())));
    assert_eq!(header["hub"], json!(hex(setup.audience.as_bytes())));
    assert_eq!(
        header["sections"],
        json!([
            "identity",
            "profiles",
            "social",
            "posts",
            "media",
            "costs",
            "comments",
            "stories",
            "moderation",
            "notifications",
            "organisations",
            "projects",
            "messaging",
            "payments",
            "collaborations"
        ])
    );
    let end = &lines[lines.len() - 1];
    assert_eq!(end["type"], "end");
    let records = &lines[1..lines.len() - 1];
    assert_eq!(end["records"], json!(records.len()));
    let kinds: BTreeSet<(String, String)> = records
        .iter()
        .map(|record| {
            assert_eq!(record["type"], "record");
            (
                record["section"].as_str().unwrap_or_default().to_owned(),
                record["kind"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    let expected: BTreeSet<(String, String)> = [
        ("identity", "account"),
        ("identity", "device"),
        ("identity", "receiving_key"),
        ("identity", "key_share"),
        ("identity", "replay_record"),
        ("profiles", "account"),
        ("profiles", "profile"),
        ("social", "following"),
        ("social", "follower"),
        ("social", "post_like"),
        ("social", "like_received"),
        ("social", "story_like_received"),
        ("posts", "post"),
        ("posts", "deleted_post"),
        ("costs", "usage"),
        ("comments", "comment"),
        ("comments", "deleted_comment"),
        ("stories", "story"),
        ("stories", "deleted_story"),
        ("stories", "story_mention"),
        ("moderation", "report"),
        ("notifications", "notification"),
        ("payments", "recipient"),
        ("messaging", "group"),
        ("collaborations", "setting"),
        ("collaborations", "request_sent"),
    ]
    .into_iter()
    .map(|(section, kind)| (section.to_owned(), kind.to_owned()))
    .collect();
    assert_eq!(kinds, expected);
    let account = records.iter().find(|r| r["kind"] == "account");
    assert_eq!(
        account.unwrap_or(&Value::Null)["data"]["signed_in_only"],
        json!(true)
    );
    // Each handler delivers on its own, so in either order.
    let notifications: BTreeSet<String> = records
        .iter()
        .filter(|record| record["section"] == "notifications")
        .map(|record| record["data"]["about"].to_string())
        .collect();
    let about = [
        json!({"kind": "post_removed", "case_id": "0c".repeat(16)}),
        json!({"kind": "report_decided", "report_id": "0d".repeat(16)}),
        json!({"kind": "followed", "account": hex(filled.other.account.as_bytes())}),
        json!({"kind": "post_commented", "post_id": filled.post_ids[0]}),
        json!({"kind": "story_mentioned", "story_id": filled.mentioning}),
    ];
    assert_eq!(notifications, about.iter().map(Value::to_string).collect());
    // The direct chat, with whom, and both devices that have a leaf in it.
    let group = records.iter().find(|r| r["section"] == "messaging");
    let group = &group.unwrap_or(&Value::Null)["data"];
    assert_eq!(
        group["other_accounts"],
        json!([hex(filled.other.account.as_bytes())])
    );
    assert_eq!(group["device_key_ids"].as_array().map(Vec::len), Some(2));
    // The sections come in the header's order.
    let order: Vec<&str> = records
        .iter()
        .map(|record| record["section"].as_str().unwrap_or_default())
        .collect();
    let mut sorted = order.clone();
    let rank = |section: &str| {
        [
            "identity",
            "profiles",
            "social",
            "posts",
            "media",
            "costs",
            "comments",
            "stories",
            "moderation",
            "notifications",
            "messaging",
            "payments",
            "collaborations",
        ]
        .iter()
        .position(|s| *s == section)
    };
    sorted.sort_by_key(|section| rank(section));
    assert_eq!(order, sorted);
    // Another account appears only as the other end of a follow, also in a
    // notification, or of a like of the account's post, beside the account in
    // a group, as the organisation whose key it was given, and as the one it
    // asked to work together.
    let other = hex(filled.other.account.as_bytes());
    for record in records {
        if record["data"].to_string().contains(&other) {
            let section = record["section"].as_str().unwrap_or_default();
            let allowed = ["social", "notifications", "messaging", "collaborations"];
            let given = record["kind"] == "key_share";
            assert!(given || allowed.contains(&section), "{record}");
        }
    }

    // Nobody is named in a group that no device of the account follows.
    sqlx::query("UPDATE messaging.members SET fell_behind = TRUE WHERE account = $1")
        .bind(&gone.account.as_bytes()[..])
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let (_, bundle) = setup.export(gone).await;
    let bundle = String::from_utf8(bundle.unwrap_or_default()).unwrap_or_default();
    assert!(bundle.contains("\"other_accounts\":[]"), "{bundle}");

    // The other account's export names it no more once it is deleted, also
    // before the event of the deletion arrives.
    assert_status(
        &setup.send(setup.deletion(gone)).await,
        StatusCode::ACCEPTED,
    );
    let (_, bundle) = setup.export(&filled.other).await;
    let bundle = String::from_utf8(bundle.unwrap_or_default()).unwrap_or_default();
    assert!(!bundle.contains(&account_hex), "{bundle}");
    let group = bundle
        .lines()
        .find(|line| line.contains("\"section\":\"messaging\""));
    let group = group.unwrap_or_default();
    assert!(group.contains("\"other_accounts\":[]"), "{group}");
}

/// Another account's own text stays when it quotes the deleted account,
/// and so do the ordering positions of its lists: the deletion removes the
/// deleted account's records, not what others wrote about it.
#[sqlx::test(migrations = false)]
async fn another_accounts_quote_of_the_deleted_account_stays(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let gone = setup.device().await;
    let other = setup.device().await;
    let gone_hex = hex(gone.account.as_bytes());
    let profile = json!({"handle": HANDLE, "display_name": "Gone"});
    let reply = setup
        .send(setup.signed(&gone, "PUT", "/profiles/me", &profile.to_string()))
        .await;
    assert_status(&reply, StatusCode::CREATED);
    let original = publish(&setup, &gone, &post(&gone, "Words of the deleted account.")).await;
    let path = format!("/social/following/{gone_hex}");
    assert_status(&setup.call(&other, "PUT", &path).await, StatusCode::CREATED);
    let quote =
        format!("{HANDLE} ({gone_hex}) wrote: Words of the deleted account. See {original}.");
    let quoting = publish(&setup, &other, &post(&other, &quote)).await;

    let reply = setup.send(setup.deletion(&gone)).await;
    assert_status(&reply, StatusCode::ACCEPTED);
    run_outbox(&pool).await;

    // The deleted account's post is gone, the quoting post is served whole.
    assert_status(
        &setup.send(get(&format!("/posts/{original}"))).await,
        StatusCode::NOT_FOUND,
    );
    let served = setup.send(get(&format!("/posts/{quoting}"))).await;
    assert_status(&served, StatusCode::OK);
    let needles = BTreeMap::from([
        ("account id".to_owned(), gone_hex.clone()),
        ("handle".to_owned(), HANDLE.to_owned()),
        ("post id".to_owned(), original.clone()),
    ]);
    let found = scan(&pool, &needles).await;
    // Only in the quoting post's envelope and publication request, which
    // are the other account's, besides what the deletion keeps.
    let quoted_in = |place: &str| found.get(place).cloned().unwrap_or_default();
    let all: BTreeSet<String> = needles.keys().cloned().collect();
    assert_eq!(quoted_in("posts.posts.envelope"), all, "{found:#?}");
    for (place, names) in &found {
        let allowed = place.starts_with("posts.posts.")
            || place == "identity.account_ids.account"
            || place == "identity.deleted_accounts.account"
            || place == "profiles.handles.handle";
        assert!(allowed, "{place}: {names:?}");
    }
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM posts.posts WHERE account = $1")
        .bind(&other.account.as_bytes()[..])
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(rows, 1);

    // The other account's list lost the follow, and its ordering position
    // stays issued: the next follow gets a higher position.
    let (count, issued): (i32, i64) = sqlx::query_as(
        "SELECT following_count, following_issued FROM social.accounts WHERE account = $1",
    )
    .bind(&other.account.as_bytes()[..])
    .fetch_one(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!((count, issued), (0, 1));
}
