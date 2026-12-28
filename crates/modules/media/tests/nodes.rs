//! Connecting a person's own storage node, on a fake node: the routes of
//! `/media/nodes`, the daily check, deletion and export. `ws-fetch` tests
//! what the check asks a node.

use crate::common;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::sync::Notify;
use ws_core::ConnectedNodes;
use ws_fetch::{
    CheckedAddress, FetchError, NodeCheckError, NodeObject, Pieces, Step, Trial, Upload,
};
use ws_media::{NodeAccess, NodeFuture, Nodes};
use ws_protocol::http::LeaseResult;
use ws_protocol::{AccountId, ContentId, ProviderId};

use common::*;

const URL: &str = NODE_URL;
const DAY: u64 = 86_400;

/// What the hub meets at every address: it passes every check unless
/// `error` is set.
#[derive(Default)]
struct FakeNode {
    error: Mutex<Option<NodeCheckError>>,
    asked: AtomicUsize,
    /// Whether the next check waits, and then says so, until it may end.
    hold: AtomicBool,
    waiting: Notify,
    may_end: Notify,
}

impl FakeNode {
    fn answer(&self) -> NodeFuture<'_> {
        Box::pin(async {
            self.asked.fetch_add(1, Ordering::SeqCst);
            if self.hold.swap(false, Ordering::SeqCst) {
                self.waiting.notify_one();
                self.may_end.notified().await;
            }
            self.error.lock().unwrap().clone().map_or(Ok(()), Err)
        })
    }
}

impl NodeAccess for FakeNode {
    fn check<'a>(&'a self, _: &'a CheckedAddress, _: Trial<'a>) -> NodeFuture<'a> {
        self.answer()
    }

    fn confirm<'a>(&'a self, _: &'a CheckedAddress, _: ProviderId) -> NodeFuture<'a> {
        self.answer()
    }

    fn fetch<'a>(
        &'a self,
        _: &'a CheckedAddress,
        _: ContentId,
        _: u64,
    ) -> NodeFuture<'a, NodeObject> {
        panic!("no upload goes to a node here")
    }

    fn upload<'a>(&'a self, _: &'a CheckedAddress, _: String, _: Pieces) -> NodeFuture<'a, Upload> {
        panic!("no upload goes to a node here")
    }

    fn lease<'a>(&'a self, _: &'a CheckedAddress, _: Vec<u8>) -> NodeFuture<'a, LeaseResult> {
        panic!("no lease goes to a node here")
    }
}

/// The code that the node of `seed` prints for `account` at `at`.
fn code(seed: u8, account: AccountId, url: &str, at: u64) -> String {
    connect_code(&hub_root(), seed, account, url, at)
}

/// A site whose hub reaches `node`. Accounts 1 and 2 exist.
struct World {
    site: Site,
    node: Arc<FakeNode>,
}

impl World {
    async fn start(pool: PgPool) -> Self {
        let node = Arc::new(FakeNode::default());
        let nodes = Nodes::with_access(hub_root().verifying_key(), node.clone());
        let site = Site::start(pool).await.with_nodes(nodes.with_uploads());
        for seed in [1, 2] {
            site.creator(account(seed), seed).await;
        }
        Self { site, node }
    }

    fn fails(&self, error: Option<NodeCheckError>) {
        *self.node.error.lock().unwrap() = error;
    }

    /// How often the hub asked the node since the last call.
    fn asked(&self) -> usize {
        self.node.asked.swap(0, Ordering::SeqCst)
    }

    async fn connect(&self, account: AccountId, code: &str) -> Reply {
        let body = json!({ "code": code }).to_string().into_bytes();
        self.site
            .call_with("POST", "/media/nodes", Some(account), body)
            .await
    }

    async fn connected(&self, account: AccountId, code: &str) -> Value {
        let reply = self.connect(account, code).await;
        reply.assert_status(StatusCode::OK).clone()
    }

    /// Starts a connect of account 1 and runs `meanwhile` while the hub
    /// waits for the node.
    async fn connect_while(&self, code: &str, meanwhile: impl Future<Output = ()>) -> Reply {
        self.node.hold.store(true, Ordering::SeqCst);
        let (reply, ()) = tokio::join!(self.connect(account(1), code), async {
            let waits = tokio::time::timeout(WAIT_LIMIT, self.node.waiting.notified());
            waits.await.unwrap();
            meanwhile.await;
            self.node.may_end.notify_one();
        });
        reply
    }

    async fn own(&self, account: AccountId) -> Value {
        let reply = self.site.call("GET", "/media/nodes", Some(account)).await;
        reply.assert_status(StatusCode::OK)["node"].clone()
    }

    /// The address the directory gets for the node of `seed`.
    async fn address(&self, seed: u8) -> Option<String> {
        let id = node_id(seed);
        let mut conn = self.site.pool.acquire().await.unwrap();
        let node = ws_media::MediaRecords.node_address(&mut conn, &id).await;
        node.unwrap().map(|node| node.base_url)
    }

    async fn uploading_accounts(&self) -> Vec<AccountId> {
        let mut conn = self.site.pool.acquire().await.unwrap();
        let accounts = ws_media::MediaRecords.uploading_accounts(&mut conn).await;
        accounts.unwrap()
    }

    async fn disconnect(&self) {
        let reply = self.site.call("DELETE", "/media/nodes", Some(account(1)));
        reply.await.assert_status(StatusCode::NO_CONTENT);
    }

    async fn delete_account(&self, account: AccountId) {
        self.site.delete_account(account).await;
        self.site.run_outbox().await;
    }

    async fn check_nodes(&self) {
        ws_media::check_nodes(&self.site.state).await.unwrap();
    }

    async fn count(&self, rows: &'static str) -> i64 {
        let count = sqlx::query_scalar(rows);
        count.fetch_one(&self.site.pool).await.unwrap()
    }
}

#[track_caller]
fn refused(reply: &Reply, code: &str) {
    let refusal = reply.text("code");
    assert_eq!(refusal.as_deref(), Some(code), "{:?}", reply.body);
}

/// Seconds until the next attempt, of a refusal for a limit.
#[track_caller]
fn wait(reply: &Reply) -> u64 {
    refused(reply, "rate_limited");
    reply.header("retry-after").unwrap().parse().unwrap()
}

#[sqlx::test(migrations = false)]
async fn a_person_connects_a_node_and_only_they_see_it(pool: PgPool) {
    let world = World::start(pool).await;
    let id = hex(node_id(1).as_bytes());
    let list = format!("/storage/v1/providers/{id}/delistings?after=0");
    let read = world.site.call("GET", &list, None).await;
    read.assert_refused(StatusCode::NOT_FOUND, "not_found");

    let code = code(1, account(1), URL, START);
    let node = world.connected(account(1), &code).await;
    let expected = json!({
        "provider_id": id, "base_url": URL,
        "connected_at": START, "answered_at": START, "answering": true,
        "refused_until": null,
    });
    assert_eq!(node, expected);
    assert_eq!(world.own(account(1)).await, expected);
    assert_eq!(world.own(account(2)).await, Value::Null);
    let read = world.site.call("GET", &list, None).await;
    read.assert_status(StatusCode::OK);

    // The first answer was lost: the same code again asks nobody.
    assert_eq!(world.asked(), 1);
    assert_eq!(world.connected(account(1), &code).await, node);
    assert_eq!(world.asked(), 0);

    assert_eq!(world.uploading_accounts().await, [account(1)]);
    world.disconnect().await;
    assert!(world.uploading_accounts().await.is_empty());
}

#[sqlx::test(migrations = false)]
async fn a_code_that_does_not_hold_contacts_nobody(pool: PgPool) {
    let world = World::start(pool).await;
    let me = account(1);
    let good = code(1, me, URL, START);
    let other_hub = connect_code(&node_identity(1), 1, me, URL, START);
    let private = code(1, me, "https://10.0.0.1", START);
    for (code, expected) in [
        (code(1, account(2), URL, START), "wrong_account"),
        (other_hub, "wrong_audience"),
        (code(1, me, URL, START - 3601), "expired"),
        (good[..90].to_owned(), "malformed"),
        (private, "address_not_allowed"),
    ] {
        refused(&world.connect(me, &code).await, expected);
    }
    assert_eq!((world.asked(), world.own(me).await), (0, Value::Null));
    // None of them counted as an attempt.
    world.connected(me, &good).await;
}

#[sqlx::test(migrations = false)]
async fn an_old_code_moves_nothing_back(pool: PgPool) {
    let world = World::start(pool).await;
    let codes = [(0, URL), (1, "https://new.example.org")]
        .map(|(later, url)| code(1, account(1), url, START + later));
    for code in &codes {
        world.connected(account(1), code).await;
    }
    refused(&world.connect(account(1), &codes[0]).await, "expired");
    let node = world.own(account(1)).await;
    assert_eq!(node["base_url"], "https://new.example.org");

    world.disconnect().await;
    world.disconnect().await;
    assert_eq!(world.own(account(1)).await, Value::Null);
    // Nothing needs the record but the codes that could come back.
    world.check_nodes().await;
    refused(&world.connect(account(1), &codes[1]).await, "expired");
}

/// Whose node moves must not lose the photos there because the operator closed
/// the hub meanwhile.
#[sqlx::test(migrations = false)]
async fn a_closed_hub_takes_a_new_address_of_a_connected_node_and_no_new_node(pool: PgPool) {
    let mut world = World::start(pool).await;
    let me = account(1);
    world.connected(me, &code(1, me, URL, START)).await;
    let closed = Nodes::with_access(hub_root().verifying_key(), world.node.clone());
    world.site = world.site.with_nodes(closed);
    world.asked();

    let new = code(2, account(2), URL, START);
    refused(&world.connect(account(2), &new).await, "nodes_closed");
    assert_eq!(world.asked(), 0);
    let moved = "https://new.example.org";
    let node = world.connected(me, &code(1, me, moved, START + 1)).await;
    assert_eq!(node["base_url"], moved);
    world.disconnect().await;
    let again = code(1, me, URL, START + 2);
    refused(&world.connect(me, &again).await, "nodes_closed");
}

#[sqlx::test(migrations = false)]
async fn a_person_changes_nodes_once_an_hour(pool: PgPool) {
    let world = World::start(pool).await;
    let me = account(1);
    world.connected(me, &code(1, me, URL, START)).await;
    world.site.set_clock(START + 1000).await;
    let other = code(2, me, URL, START + 1000);
    refused(&world.connect(me, &other).await, "node_conflict");
    world.disconnect().await;
    assert_eq!(wait(&world.connect(me, &other).await), 2600);
    world.site.set_clock(START + 3600).await;
    let node = world.connected(me, &other).await;
    assert_eq!(node["connected_at"], START + 3600);
}

/// Every failure of the node has a code, the third one ends the day, and
/// what a name says about the hub's own network is in no answer.
#[sqlx::test(migrations = false)]
async fn failed_attempts_are_counted_and_tell_nothing_of_the_network(pool: PgPool) {
    use NodeCheckError as E;
    let world = World::start(pool).await;
    let attempt = async |who: AccountId, error| {
        world.fails(Some(error));
        world.connect(who, &code(1, who, URL, START)).await
    };
    // The hub's own failures cost the person nothing.
    for error in [E::Busy, E::Hub("signing"), E::Busy] {
        refused(&attempt(account(1), error).await, "unavailable");
    }
    world.site.set_clock(START + 10).await;
    let [private, unknown] = [FetchError::AddressNotGlobal, FetchError::NameNotResolved]
        .map(|error| attempt(account(1), E::Unreachable(error)));
    let (private, unknown) = (private.await, unknown.await);
    refused(&private, "node_unreachable");
    assert_eq!(private.body, unknown.body);
    let other = attempt(account(1), E::WrongProvider).await;
    refused(&other, "node_mismatch");
    world.asked();
    assert_eq!(wait(&attempt(account(1), E::Busy).await), DAY);
    assert_eq!(world.asked(), 0);

    refused(&attempt(account(2), E::NotTrusted).await, "node_refused");
    let failed = attempt(account(2), E::Failed(Step::Lease)).await;
    refused(&failed, "node_check_failed");
    world.fails(None);
    let later = START + 10 + DAY;
    world.site.set_clock(later).await;
    let next_day = code(1, account(1), URL, later);
    world.connected(account(1), &next_day).await;
}

/// While the hub waits for a node it holds no lock, refuses the account's
/// second attempt, and keeps count of one that never ended.
#[sqlx::test(migrations = false)]
async fn one_attempt_runs_at_a_time(pool: PgPool) {
    let world = World::start(pool.clone()).await;
    let code = code(1, account(1), URL, START);
    let meanwhile = async {
        let locks = "SELECT FROM media.node_accounts, test_identity.accounts FOR UPDATE NOWAIT";
        sqlx::query(locks).execute(&pool).await.unwrap();
        assert_eq!(wait(&world.connect(account(1), &code).await), 20);
    };
    let first = world.connect_while(&code, meanwhile).await;
    first.assert_status(StatusCode::OK);

    // Three attempts of account 2 that the client gave up.
    let code = self::code(1, account(2), URL, START + 1);
    for begins in [0, 20, 40] {
        world.site.set_clock(START + begins).await;
        world.node.hold.store(true, Ordering::SeqCst);
        tokio::select! {
            reply = world.connect(account(2), &code) => panic!("{:?}", reply.body),
            () = world.node.waiting.notified() => {}
        }
    }
    world.site.set_clock(START + 60).await;
    assert_eq!(wait(&world.connect(account(2), &code).await), DAY - 60);
}

/// What changed while the hub asked the node decides, not what it found
/// before.
#[sqlx::test(migrations = false)]
async fn a_connect_checks_again_before_it_writes(pool: PgPool) {
    let world = World::start(pool).await;
    let me = account(1);
    // Account 2 used a newer code of the same node.
    let newer = code(1, account(2), URL, START + 1);
    let newer = async { drop(world.connected(account(2), &newer).await) };
    let older = code(1, me, URL, START);
    refused(&world.connect_while(&older, newer).await, "expired");

    // The person disconnected while a new address was checked.
    world.connected(me, &code(1, me, URL, START + 2)).await;
    let moved = code(1, me, "https://new.example.org", START + 3);
    let moved = world.connect_while(&moved, world.disconnect()).await;
    refused(&moved, "node_conflict");
    assert_eq!(world.own(me).await, Value::Null);

    // The account was deleted.
    world.site.set_clock(START + 3600).await;
    let last = code(1, me, URL, START + 3600);
    let reply = world.connect_while(&last, world.delete_account(me)).await;
    reply.assert_refused(StatusCode::GONE, "account_deleted");
    // Account 2 has the one row.
    let rows = "SELECT count(*) FROM media.node_accounts";
    assert_eq!(world.count(rows).await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_node_that_fails_its_daily_check_stays_connected(pool: PgPool) {
    let world = World::start(pool).await;
    let me = account(1);
    let node = world.connected(me, &code(1, me, URL, START)).await;
    world.asked();
    let check_at = async |at: u64| {
        world.site.set_clock(at).await;
        world.check_nodes().await;
        world.asked()
    };
    assert_eq!(check_at(START + DAY - 3600).await, 0);

    let mut silent = node;
    silent["answering"] = json!(false);
    world.fails(Some(NodeCheckError::Unreachable(FetchError::Tls)));
    let first = START + DAY;
    assert_eq!(check_at(first).await, 1);
    assert_eq!(world.own(me).await, silent);
    // 10 minutes later, then 20.
    assert_eq!(check_at(first + 599).await, 0);
    let private = NodeCheckError::Unreachable(FetchError::AddressNotGlobal);
    world.fails(Some(private));
    assert_eq!(check_at(first + 600).await, 1);
    assert_eq!(check_at(first + 1799).await, 0);
    // The owner sees the same for a name that leads into the hub's network.
    assert_eq!(world.own(me).await, silent);
    assert_eq!(world.address(1).await, None);

    world.fails(None);
    assert_eq!(check_at(first + 1800).await, 1);
    let back = world.own(me).await;
    assert_eq!(back["answered_at"], first + 1800);
    assert_eq!(world.address(1).await.as_deref(), Some(URL));
}

/// The record of a node, with its address, goes when nothing needs it: no
/// account, no live manifest and no code that could come back.
#[sqlx::test(migrations = false)]
async fn a_deleted_account_leaves_no_record_of_its_node(pool: PgPool) {
    let world = World::start(pool).await;
    let creator = world.site.creator(account(3), 3).await;
    for (seed, later) in [(1, 0), (2, 1)] {
        let code = code(1, account(seed), URL, START + later);
        world.connected(account(seed), &code).await;
    }
    let export = world.site.export(account(1)).await;
    let node = json!({"kind": "node", "data": {
        "provider_id": hex(node_id(1).as_bytes()),
        "base_url": URL, "last_connected_at": START,
        "attempts": 0, "attempts_since": START,
    }});
    assert_eq!(export, [node]);

    // A manifest whose object is at the node, as registrations will record.
    let bytes = object(1, 100);
    world.site.storage.put(&bytes);
    let envelope = creator.manifest(&[&bytes]);
    let registered = world.site.register(&creator, &envelope).await;
    registered.assert_status(StatusCode::CREATED);
    let moved = "UPDATE media.leases SET provider_id = (SELECT provider_id FROM media.nodes)";
    sqlx::query(moved).execute(&world.site.pool).await.unwrap();

    world.delete_account(account(1)).await;
    assert_eq!(world.site.export(account(1)).await, Vec::<Value>::new());
    let left = async |at: u64| {
        world.site.set_clock(at).await;
        world.check_nodes().await;
        world.count("SELECT count(*) FROM media.nodes").await
    };
    let window = START + 1 + 3900;
    assert_eq!(left(window + 1).await, 1, "account 2 uses the node");
    world.delete_account(account(2)).await;
    assert_eq!(left(window + 1).await, 1, "a live manifest names it");
    let deleted = world.site.delete(account(3), &manifest_id(&envelope)).await;
    deleted.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(left(window + 1).await, 0);
}
