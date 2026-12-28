//! Groups and queues through the routes, with real MLS messages.

mod common;

use axum::http::StatusCode;
use common::mls::hub;
use common::{Device, Reply, Site, account, base64, franking_key, hex};
use openmls::prelude::{Extensions, GroupId, LeafNodeIndex, MlsGroup};
use openmls_traits::OpenMlsProvider as _;
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction};
use ws_core::{
    AccountDeleted, Conversations, DeviceRevoked, MemberChanged, ThreadGroup, ThreadPeople,
    ThreadPeopleChanged,
};
use ws_protocol::{TaggedFields, UnixTime};

/// The hub clock of the tests, and the 30 days an entry waits.
const START: u64 = 1_800_000_000;
const RETENTION: u64 = 30 * 24 * 3600;

async fn site(pool: PgPool) -> Site {
    let site = Site::start(pool).await;
    site.others.world().clock = START;
    site
}

fn merge(device: &mut Device) {
    let client = &mut device.client;
    let group = client.group.as_mut().expect("in a group");
    group.merge_pending_commit(&client.provider).expect("merge");
}

fn change(device: &mut Device, add: &[&Device], remove: &[&Device]) -> Value {
    let packages = add
        .iter()
        .map(|d| hub::package(&d.client, ws_mls::capabilities()));
    let packages: Vec<_> = packages.collect();
    let remove: Vec<_> = remove.iter().map(|d| &d.client).collect();
    let (commit, welcome) = hub::commit(&mut device.client, &packages, &remove);
    json!({"commit": base64(&commit), "welcome": welcome.map(|w| base64(&w))})
}

/// The body that creates the group `id` of `creator` and `others`.
fn creation(creator: &mut Device, id: u8, others: &[&Device]) -> Value {
    hub::start(&mut creator.client, &[id; 32], Extensions::empty());
    let epoch_0 = (hub::group_info(&creator.client), hub::tree(&creator.client));
    let mut body = change(creator, others, &[]);
    body["group_info"] = base64(&epoch_0.0).into();
    body["tree"] = base64(&epoch_0.1).into();
    body
}

async fn post(site: &Site, device: &Device, path: &str, body: &Value) -> Reply {
    site.request("POST", path, device.id, body.to_string())
        .await
}

async fn commit(site: &Site, device: &Device, id: u8, body: &Value) -> Reply {
    let path = format!("/groups/{}/commits", hex(&[id; 32]));
    post(site, device, &path, body).await
}

/// A message that `device` encrypts in the group its client is in.
fn hello(device: &mut Device) -> Vec<u8> {
    hub::message(&mut device.client, &[5; 32])
}

async fn send(site: &Site, device: &Device, id: u8, message: &[u8]) -> Reply {
    let path = format!("/groups/{}/messages", hex(&[id; 32]));
    let body = json!({"message": base64(message)});
    post(site, device, &path, &body).await
}

/// Encrypts a message in the group `id`, which the client is in, and sends it.
async fn say(site: &Site, device: &mut Device, id: u8) -> Reply {
    let message = hello(device);
    send(site, device, id, &message).await
}

/// The body that leaves with a proposal for each of `leaves`.
fn leaving(device: &mut Device, leaves: &[u32]) -> Value {
    let leaves = leaves.iter().map(|leaf| LeafNodeIndex::new(*leaf));
    let proposal = |leaf| base64(&hub::removal(&mut device.client, leaf));
    json!({"proposals": leaves.map(proposal).collect::<Vec<_>>()})
}

async fn leave(site: &Site, device: &Device, id: u8, body: &Value) -> Reply {
    let path = format!("/groups/{}/leave", hex(&[id; 32]));
    post(site, device, &path, body).await
}

/// Makes the group `id` the one `device` acts in: its client holds one at a
/// time.
fn open(device: &mut Device, id: u8) {
    let (storage, id) = (
        device.client.provider.storage(),
        GroupId::from_slice(&[id; 32]),
    );
    device.client.group = MlsGroup::load(storage, &id).expect("storage");
}

async fn queue(site: &Site, device: &Device) -> Value {
    let reply = site
        .request("GET", "/queue", device.id, String::new())
        .await;
    reply.assert(StatusCode::OK);
    reply.body
}

/// The number and the kind of each entry of the queue.
async fn waiting(site: &Site, device: &Device) -> Vec<(i64, String)> {
    let page = queue(site, device).await;
    let entries = page["entries"].as_array().expect("a list").iter();
    let entry = |e: &Value| Some((e["number"].as_i64()?, e["kind"].as_str()?.to_owned()));
    entries.map(|e| entry(e).expect("an entry")).collect()
}

fn entries(list: &[(i64, &str)]) -> Vec<(i64, String)> {
    list.iter()
        .map(|(n, kind)| (*n, (*kind).to_owned()))
        .collect()
}

async fn acknowledge(site: &Site, device: &Device, number: i64) {
    let path = format!("/queue/{number}");
    let reply = site
        .request("DELETE", &path, device.id, String::new())
        .await;
    reply.assert(StatusCode::NO_CONTENT);
}

async fn tree(site: &Site, device: &Device, number: i64) -> Reply {
    let path = format!("/queue/{number}/tree");
    site.request("GET", &path, device.id, String::new()).await
}

fn bytes(value: &Value) -> Vec<u8> {
    use base64::Engine as _;
    let text = value.as_str().expect("a text");
    let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    engine.decode(text).expect("base64url")
}

/// Joins with the welcome that ends the queue of `device`, and with the tree
/// the hub has for it.
async fn join(site: &Site, device: &mut Device) {
    let page = queue(site, device).await;
    let welcome = page["entries"].as_array().and_then(|e| e.last());
    let welcome = welcome.expect("an entry");
    assert_eq!(welcome["kind"], "welcome");
    let number = welcome["number"].as_i64().expect("a number");
    let tree = tree(site, device, number).await;
    let tree = bytes(&tree.assert(StatusCode::OK).body["tree"]);
    hub::join(&mut device.client, &bytes(&welcome["data"]), &tree);
    acknowledge(site, device, number).await;
}

/// A group of `creator` and `others`, who all joined it with empty queues.
async fn group(site: &Site, creator: &mut Device, id: u8, others: &mut [&mut Device]) {
    let guests: Vec<&Device> = others.iter().map(|d| &**d).collect();
    let body = creation(creator, id, &guests);
    post(site, creator, "/groups", &body)
        .await
        .assert(StatusCode::CREATED);
    merge(creator);
    let own = waiting(site, creator).await;
    acknowledge(site, creator, own.last().expect("the commit").0).await;
    for device in others {
        join(site, device).await;
    }
}

/// Holds the row of every group, so that requests wait after they loaded it.
async fn hold_groups(site: &Site) -> Transaction<'_, Postgres> {
    let mut held = site.pool.begin().await.expect("begin");
    let hold = sqlx::query("SELECT 1 FROM messaging.groups FOR UPDATE");
    hold.execute(&mut *held).await.expect("lock");
    held
}

/// Two requests that both load the group before either changes it, and get
/// its lock in this order.
async fn in_turn(
    site: &Site,
    first: impl Future<Output = Reply>,
    second: impl Future<Output = Reply>,
) -> (Reply, Reply) {
    let held = hold_groups(site).await;
    let second = async {
        site.lock_waiters(1).await;
        second.await
    };
    let release = async {
        site.lock_waiters(2).await;
        held.rollback().await.expect("rollback");
    };
    let (first, second, ()) = tokio::join!(first, second, release);
    (first, second)
}

fn revoke(site: &Site, device: &Device) {
    let mut world = site.others.world();
    let record = world.devices.get_mut(&device.id).expect("known");
    record.revoked_at = Some(UnixTime::from_secs(START));
}

/// The kind of each entry of the queue, and what it holds if it is a notice.
async fn notices(site: &Site, device: &Device) -> Vec<(String, Option<String>)> {
    let page = queue(site, device).await;
    let entries = page["entries"].as_array().expect("a list").iter();
    let entry = |e: &Value| {
        let kind = e["kind"].as_str().expect("a kind").to_owned();
        let about = !["commit", "welcome"].contains(&&*kind);
        (kind, about.then(|| hex(&bytes(&e["data"]))))
    };
    entries.map(entry).collect()
}

/// The rows that name account 2, apart from the states of its groups.
const TRACES: &str = "SELECT (SELECT count(*) FROM messaging.members WHERE account = b)
        + (SELECT count(*) FROM messaging.queues WHERE account = b)
        + (SELECT count(*) FROM messaging.groups WHERE direct @> ARRAY[b] OR founder = b
               OR left_out = b)
        + (SELECT count(*) FROM messaging.former WHERE account = b)
    FROM decode(repeat('02', 16), 'hex') b";
/// The groups whose state names it.
const TREES: &str = "SELECT count(*) FROM messaging.groups \
    WHERE position(decode(repeat('02', 16), 'hex') IN state) > 0";
const GROUPS: &str = "SELECT count(*) FROM messaging.groups";

/// The messages the hub holds, in whatever queues.
const BODIES: &str = "SELECT count(*) FROM messaging.messages";

/// What other modules hear: whether each device can send into the group, and
/// whether the group goes on.
async fn conversation(site: &Site, id: u8, devices: &[&Device]) -> (Vec<bool>, bool) {
    let records = ws_messaging::ConversationRecords;
    let mut conn = site.pool.acquire().await.expect("a connection");
    let mut can_send = Vec::new();
    for device in devices {
        let answer = records.can_send(&mut conn, &[id; 32], &device.id).await;
        can_send.push(answer.expect("an answer"));
    }
    let goes_on = records.goes_on(&mut conn, &[id; 32]).await;
    (can_send, goes_on.expect("an answer"))
}

#[sqlx::test(migrations = false)]
async fn a_commit_and_its_welcome_wait_until_each_device_acknowledged_them(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, tablet] = [1, 2, 2].map(|n| site.device(account(n)));
    let body = creation(&mut alice, 7, &[&bob, &tablet]);
    let created = post(&site, &alice, "/groups", &body).await;
    created.assert(StatusCode::CREATED);
    assert_eq!(created.body, json!({"group_id": hex(&[7; 32]), "epoch": 1}));
    // The answer was lost. The second try does nothing, also when the hub
    // would not take the creation any more, and the queue holds the commit
    // that counted.
    revoke(&site, &tablet);
    let again = post(&site, &alice, "/groups", &body).await;
    again.assert_refused(409, "epoch_conflict");
    let set_active = |site: &Site| {
        let mut world = site.others.world();
        world.devices.get_mut(&tablet.id).expect("known").revoked_at = None;
    };
    set_active(&site);
    assert_eq!(waiting(&site, &alice).await, entries(&[(1, "commit")]));
    let page = queue(&site, &alice).await;
    assert_eq!(page["entries"][0]["data"], body["commit"]);
    assert_eq!(page["entries"][0]["received_at"], START);
    assert_eq!(page["entries"][0]["tag"], Value::Null);
    merge(&mut alice);
    // The tree is for the device whose welcome waits.
    let refused = tree(&site, &alice, 1).await;
    refused.assert_refused(404, "welcome_not_found");
    join(&site, &mut bob).await;
    let refused = tree(&site, &bob, 1).await;
    refused.assert_refused(404, "welcome_not_found");
    assert_eq!(waiting(&site, &tablet).await, entries(&[(1, "welcome")]));

    // The next commit goes to every member, in order, and Bob can apply it.
    site.others.world().clock = START + 60;
    let update = change(&mut alice, &[], &[]);
    commit(&site, &alice, 7, &update)
        .await
        .assert(StatusCode::OK);
    let page = queue(&site, &bob).await;
    assert_eq!(page["entries"][0]["received_at"], START + 60);
    bob.client
        .receive(&bytes(&page["entries"][0]["data"]))
        .expect("a commit");
    let both = entries(&[(1, "welcome"), (2, "commit")]);
    assert_eq!(waiting(&site, &tablet).await, both);
    // The group went on, and the welcome still has the tree of its epoch.
    let kept = tree(&site, &tablet, 1).await;
    assert_eq!(bytes(&kept.body["tree"]), hub::tree(&alice.client));

    // An acknowledgement ends the entries of its own device, up to it, and
    // its numbers go on.
    acknowledge(&site, &alice, 1).await;
    acknowledge(&site, &alice, 1).await;
    assert_eq!(waiting(&site, &alice).await, entries(&[(2, "commit")]));
    assert_eq!(waiting(&site, &tablet).await, both);
    // The last two devices acknowledge at once, and the hub has no copy left,
    // whichever of them comes first.
    for number in 2..12 {
        acknowledge(&site, &bob, number).await;
        tokio::join!(
            acknowledge(&site, &alice, number),
            acknowledge(&site, &tablet, number)
        );
        assert_eq!(site.number(BODIES).await, 0);
        merge(&mut alice);
        let update = change(&mut alice, &[], &[]);
        commit(&site, &alice, 7, &update)
            .await
            .assert(StatusCode::OK);
    }

    // One answer holds about 2 MiB, and the rest comes with the next.
    merge(&mut alice);
    let update = change(&mut alice, &[], &[]);
    commit(&site, &alice, 7, &update)
        .await
        .assert(StatusCode::OK);
    let large = "UPDATE messaging.messages SET data = convert_to(repeat('x', 2097152), 'UTF8')";
    sqlx::query(large)
        .execute(&site.pool)
        .await
        .expect("update");
    assert_eq!(waiting(&site, &alice).await, entries(&[(12, "commit")]));
}

#[sqlx::test(migrations = false)]
async fn a_group_takes_one_commit_per_epoch(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, carol] = [1, 2, 3].map(|n| site.device(account(n)));
    group(&site, &mut alice, 7, &mut [&mut bob]).await;
    let (a, b) = (change(&mut alice, &[], &[]), change(&mut bob, &[], &[]));
    let stranger = commit(&site, &carol, 7, &a).await;
    stranger.assert_refused(403, "not_a_member");
    assert_eq!(commit(&site, &alice, 8, &a).await, stranger);

    // Both load epoch 1 before one of them stores epoch 2.
    let (first, second) = tokio::join!(commit(&site, &alice, 7, &a), commit(&site, &bob, 7, &b));
    let (won, lost, body) = match first.status {
        StatusCode::OK => (first, second, &a),
        _ => (second, first, &b),
    };
    won.assert(StatusCode::OK);
    assert_eq!(won.body["epoch"], 2);
    lost.assert_refused(409, "epoch_conflict");
    for device in [&alice, &bob] {
        let page = queue(&site, device).await;
        assert_eq!(page["entries"].as_array().map(Vec::len), Some(1));
        assert_eq!(page["entries"][0]["data"], body["commit"]);
    }
}

#[sqlx::test(migrations = false)]
async fn blocks_and_the_two_of_a_direct_chat_bound_who_joins(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, carol, mut dave] = [1, 2, 3, 4].map(|n| site.device(account(n)));
    let phone = site.device(account(2));
    let block = |a, b| site.others.world().blocks.insert((account(a), account(b)));

    // A block between any two of the group counts, and nothing is kept.
    block(3, 2);
    let body = creation(&mut alice, 6, &[&bob, &carol]);
    let refused = post(&site, &alice, "/groups", &body).await;
    refused.assert_refused(403, "not_reachable");
    assert_eq!(site.number(GROUPS).await, 0);

    group(&site, &mut alice, 7, &mut [&mut bob]).await;
    group(&site, &mut dave, 8, &mut [&mut alice, &mut bob]).await;
    open(&mut alice, 7);
    let third = change(&mut alice, &[&dave], &[]);
    let refused = commit(&site, &alice, 7, &third).await;
    refused.assert_refused(409, "direct_chat_full");
    let blocked = change(&mut dave, &[&carol], &[]);
    let refused = commit(&site, &dave, 8, &blocked).await;
    refused.assert_refused(403, "not_reachable");
    assert_eq!(refused.body["accounts"], json!([hex(&[3; 16])]));

    // A later block between members keeps no new device of theirs out.
    block(2, 1);
    hub::drop_pending(&mut alice.client);
    let new_device = change(&mut alice, &[&phone], &[]);
    commit(&site, &alice, 7, &new_device)
        .await
        .assert(StatusCode::OK);
}

/// Processes every commit and leave that waits for `device` in the group it is
/// in, and acknowledges them.
async fn follow(site: &Site, device: &mut Device) {
    let page = queue(site, device).await;
    for entry in page["entries"].as_array().expect("a list") {
        if entry["kind"] == "commit" || entry["kind"] == "leave" {
            let data = bytes(&entry["data"]);
            device
                .client
                .receive(&data)
                .expect("a commit or a proposal");
        }
        let number = entry["number"].as_i64().expect("a number");
        acknowledge(site, device, number).await;
    }
}

/// `sender` changes the group 7, and the others in it follow.
async fn takes(
    site: &Site,
    sender: &mut Device,
    add: &[&Device],
    remove: &[&Device],
    others: &mut [&mut Device],
) {
    let body = change(sender, add, remove);
    commit(site, sender, 7, &body).await.assert(StatusCode::OK);
    merge(sender);
    let own = waiting(site, sender).await;
    acknowledge(site, sender, own.last().expect("the commit").0).await;
    for device in others {
        follow(site, device).await;
    }
}

async fn refuses(site: &Site, sender: &mut Device, add: &[&Device], remove: &[&Device]) -> Reply {
    let body = change(sender, add, remove);
    let refused = commit(site, sender, 7, &body).await;
    hub::drop_pending(&mut sender.client);
    refused
}

#[sqlx::test(migrations = false)]
async fn only_the_founder_brings_people_in_and_takes_them_out(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, mut carol, mut dave] = [1, 2, 3, 4].map(|n| site.device(account(n)));
    group(&site, &mut alice, 7, &mut [&mut bob, &mut carol]).await;

    let refused = refuses(&site, &mut bob, &[&dave], &[]).await;
    refused.assert_refused(403, "not_founder");
    let refused = refuses(&site, &mut bob, &[], &[&carol]).await;
    refused.assert_refused(403, "not_founder");

    takes(
        &site,
        &mut alice,
        &[&dave],
        &[],
        &mut [&mut bob, &mut carol],
    )
    .await;
    let welcome = &queue(&site, &dave).await["entries"][0];
    assert_eq!(
        welcome["group"],
        json!({"founder": hex(&[1; 16]), "invited": true})
    );
    join(&site, &mut dave).await;
    takes(
        &site,
        &mut alice,
        &[],
        &[&dave],
        &mut [&mut bob, &mut carol],
    )
    .await;
    // The founder can bring back whom they took out, and nobody can who left.
    let refused = refuses(&site, &mut bob, &[&dave], &[]).await;
    refused.assert_refused(403, "not_founder");
    takes(
        &site,
        &mut alice,
        &[&dave],
        &[],
        &mut [&mut bob, &mut carol],
    )
    .await;

    let left = leaving(&mut carol, &[2]);
    let left = leave(&site, &carol, 7, &left).await;
    left.assert(StatusCode::NO_CONTENT);
    follow(&site, &mut alice).await;
    let tablet = site.device(account(3));
    let refused = refuses(&site, &mut alice, &[&tablet], &[]).await;
    refused.assert_refused(409, "account_left");
    takes(&site, &mut alice, &[], &[&carol], &mut []).await;
    let refused = refuses(&site, &mut alice, &[&tablet], &[]).await;
    refused.assert_refused(409, "account_left");
    let left = json!({
        "group_id": hex(&[7; 32]), "device_key_ids": [], "founder": false, "thread": null,
        "other_accounts": [],
    });
    assert_eq!(site.exported_groups(account(3)).await, [left]);
    let founded = &site.exported_groups(account(1)).await[0];
    assert_eq!(founded["founder"], true);
    // Nor does the export of a member name who left.
    assert_eq!(
        founded["other_accounts"],
        json!([hex(&[2; 16]), hex(&[4; 16])])
    );

    // The two of a direct chat have no founder.
    let page = site.device(account(9));
    let body = creation(&mut alice, 9, &[&page]);
    post(&site, &alice, "/groups", &body)
        .await
        .assert(StatusCode::CREATED);
    let entry = &queue(&site, &page).await["entries"][0];
    assert_eq!(entry["kind"], "welcome");
    assert!(entry.get("group").is_none());
}

/// The request whose thread the group 7 carries.
const REQUEST: [u8; 16] = [0x0c; 16];

/// Says who belongs to the thread of [`REQUEST`].
fn belong(site: &Site, people: &[u8], open: bool) {
    let accounts = people.iter().map(|n| account(*n)).collect();
    let people = ThreadPeople { accounts, open };
    site.others.world().threads.insert(REQUEST, people);
}

/// The body that creates the group `id` for the thread of [`REQUEST`].
fn thread(creator: &mut Device, id: u8, others: &[&Device]) -> Value {
    let mut body = creation(creator, id, others);
    body["thread"] = hex(&REQUEST).into();
    body
}

/// The group 7 as the thread of [`REQUEST`], which `others` joined.
async fn threaded(site: &Site, creator: &mut Device, others: &mut [&mut Device]) {
    let guests: Vec<&Device> = others.iter().map(|d| &**d).collect();
    let body = thread(creator, 7, &guests);
    let created = post(site, creator, "/groups", &body).await;
    created.assert(StatusCode::CREATED);
    merge(creator);
    acknowledge(site, creator, 1).await;
    for device in others {
        join(site, device).await;
    }
}

async fn group_of_thread(site: &Site) -> Option<ThreadGroup> {
    let mut conn = site.pool.acquire().await.expect("a connection");
    let found = ws_messaging::ConversationRecords.thread(&mut conn, &REQUEST);
    found.await.expect("an answer")
}

#[sqlx::test(migrations = false)]
async fn a_thread_has_one_group_to_which_every_member_adds_who_belongs(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, mut carol, mut dave] = [1, 2, 3, 4].map(|n| site.device(account(n)));
    let create = async |by: &Device, body: &Value| post(&site, by, "/groups", body).await;
    belong(&site, &[1, 2, 3], true);
    let phone = site.device(account(1));
    let alone = thread(&mut alice, 6, &[&phone]);
    let alone = create(&alice, &alone).await;
    alone.assert_refused(400, "malformed");
    belong(&site, &[1, 2, 3], false);
    let body = thread(&mut alice, 7, &[&bob]);
    let closed = create(&alice, &body).await;
    closed.assert_refused(403, "thread_closed");
    belong(&site, &[1, 2, 3], true);
    let stranger = thread(&mut dave, 6, &[&bob]);
    let stranger = create(&dave, &stranger).await;
    stranger.assert_refused(403, "not_a_member");
    let guest = thread(&mut bob, 6, &[&carol, &dave]);
    let guest = create(&bob, &guest).await;
    guest.assert_refused(403, "not_reachable");
    assert_eq!(group_of_thread(&site).await, None);

    // Of two at once one wins, and only that one's group brought a welcome.
    let other = thread(&mut carol, 8, &[&bob]);
    create(&alice, &body).await.assert(StatusCode::CREATED);
    merge(&mut alice);
    acknowledge(&site, &alice, 1).await;
    let second = create(&carol, &other).await;
    second.assert_refused(409, "thread_exists");
    let again = create(&alice, &body).await;
    again.assert_refused(409, "epoch_conflict");
    let page = queue(&site, &bob).await;
    let welcome = &page["entries"][0]["group"];
    assert_eq!(*welcome, json!({"invited": false, "thread": hex(&REQUEST)}));
    assert_eq!(page["entries"].as_array().expect("a list").len(), 1);
    join(&site, &mut bob).await;

    // It has no founder, and a block between two of its people counts for
    // nothing here.
    let blocks = [(account(2), account(3))];
    site.others.world().blocks.extend(blocks);
    takes(&site, &mut bob, &[&carol], &[], &mut [&mut alice]).await;
    join(&site, &mut carol).await;
    let refused = refuses(&site, &mut alice, &[&dave], &[]).await;
    refused.assert_refused(403, "not_reachable");
    let refused = refuses(&site, &mut alice, &[], &[&carol]).await;
    refused.assert_refused(403, "not_founder");

    let left = leaving(&mut carol, &[2]);
    let left = leave(&site, &carol, 7, &left).await;
    left.assert(StatusCode::NO_CONTENT);
    let there = |left: &[u8]| ThreadGroup {
        group_id: [7; 32],
        left: left.iter().map(|n| account(*n)).collect(),
    };
    assert_eq!(group_of_thread(&site).await, Some(there(&[3])));
    follow(&site, &mut alice).await;
    takes(&site, &mut alice, &[], &[&carol], &mut []).await;
    assert_eq!(group_of_thread(&site).await, Some(there(&[3])));
}

#[sqlx::test(migrations = false)]
async fn who_belongs_to_a_thread_no_more_gets_nothing_and_everybody_is_told(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, mut carol] = [1, 2, 3].map(|n| site.device(account(n)));
    belong(&site, &[1, 2, 3], true);
    threaded(&site, &mut alice, &mut [&mut bob, &mut carol]).await;
    let said = async |by: &mut Device| say(&site, by, 7).await;
    said(&mut alice).await.assert(StatusCode::NO_CONTENT);

    // Nobody told the module yet.
    belong(&site, &[1, 2], true);
    said(&mut alice).await.assert(StatusCode::NO_CONTENT);
    assert_eq!(waiting(&site, &bob).await.len(), 2);
    assert_eq!(waiting(&site, &carol).await.len(), 1);
    said(&mut carol).await.assert_refused(403, "not_a_member");

    // What waited there goes, and the notice comes once.
    let out = |n| ("account_deleted".to_owned(), Some(hex(&[n; 16])));
    let event = MemberChanged {
        organisation: hex(&[9; 16]),
        account: hex(&[3; 16]),
    };
    for _ in 0..2 {
        site.deliver(&event).await;
        assert_eq!(notices(&site, &carol).await, [out(3)]);
        assert_eq!(notices(&site, &bob).await[2..], [out(3)]);
        assert_eq!(notices(&site, &alice).await, [out(3)]);
    }

    // Whoever comes back before a commit took them out can still be taken out,
    // and comes back with the same one.
    belong(&site, &[1, 2, 3], true);
    let phone = site.device(account(3));
    for device in [&alice, &bob] {
        let last = waiting(&site, device).await.last().expect("a notice").0;
        acknowledge(&site, device, last).await;
    }
    takes(&site, &mut alice, &[&phone], &[&carol], &mut [&mut bob]).await;
    let senders = conversation(&site, 7, &[&alice, &bob, &carol, &phone]).await;
    assert_eq!(senders, (vec![true, true, false, true], true));

    // Nobody writes while the thread is closed, and nobody goes for it.
    belong(&site, &[1, 2, 3], false);
    said(&mut alice).await.assert_refused(403, "thread_closed");
    let settle = async || ws_messaging::settle_threads_now(&site.state).await;
    settle().await.expect("a round");
    assert_eq!(group_of_thread(&site).await.expect("it is there").left, []);

    // The hourly round finds what no event told, and an empty group goes.
    belong(&site, &[], false);
    settle().await.expect("a round");
    assert_eq!(notices(&site, &alice).await, [out(1), out(2), out(3)]);
    assert_eq!(site.number(GROUPS).await, 0);
}

#[sqlx::test(migrations = false)]
async fn a_second_device_is_invited_only_until_the_first_took_its_welcome(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, mut carol, mut phone, laptop] =
        [1, 2, 3, 4, 4].map(|n| site.device(account(n)));
    let others = &mut [&mut bob, &mut carol];
    group(&site, &mut alice, 7, others).await;
    let both = [&phone, &laptop];
    takes(&site, &mut alice, &both, &[], others).await;
    let mut invited = Vec::new();
    for device in both {
        invited.push(queue(&site, device).await["entries"][0]["group"]["invited"].clone());
    }
    join(&site, &mut phone).await;
    invited.push(queue(&site, &laptop).await["entries"][0]["group"]["invited"].clone());
    assert_eq!(invited, [true, true, false]);
}

#[sqlx::test(migrations = false)]
async fn a_member_does_what_has_to_be_done_after_the_founder_left(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, mut carol, mut erin, mut finn] =
        [2, 1, 3, 5, 6].map(|n| site.device(account(n)));
    let members = &mut [&mut bob, &mut carol, &mut erin, &mut finn];
    group(&site, &mut alice, 7, members).await;
    let left = leaving(&mut alice, &[0]);
    let left = leave(&site, &alice, 7, &left).await;
    left.assert(StatusCode::NO_CONTENT);
    follow(&site, &mut bob).await;

    // The founder goes, who asked for it, and a device of bob comes and goes.
    let mut tablet = site.device(account(1));
    takes(&site, &mut bob, &[&tablet], &[], &mut []).await;
    let welcome = &queue(&site, &tablet).await["entries"][0];
    let origin = json!({"founder": hex(&[2; 16]), "invited": false});
    assert_eq!(welcome["group"], origin);
    join(&site, &mut tablet).await;
    takes(&site, &mut bob, &[], &[&tablet], &mut []).await;
    // A revoked device, whose person comes back with the next one, also after a
    // block.
    revoke(&site, &carol);
    let block = (account(3), account(5));
    site.others.world().blocks.insert(block);
    takes(&site, &mut bob, &[], &[&carol], &mut []).await;
    let next = site.device(account(3));
    takes(&site, &mut bob, &[&next], &[], &mut []).await;
    // A closed account and a deleted one.
    site.others.world().closed.insert(account(5));
    let tx = site.lock_for_deletion(account(6)).await;
    site.delete(tx, account(6)).await;
    site.deliver(&AccountDeleted::new(&account(6))).await;
    takes(&site, &mut bob, &[], &[&erin, &finn], &mut []).await;
    // And nobody else. Bob learns of no block.
    let dave = site.device(account(4));
    let block = (account(4), account(3));
    site.others.world().blocks.insert(block);
    let refused = refuses(&site, &mut bob, &[&dave], &[]).await;
    refused.assert_refused(403, "not_founder");
    let refused = refuses(&site, &mut bob, &[&alice], &[]).await;
    refused.assert_refused(409, "account_left");

    // Nothing names the founder once the account is deleted.
    let tx = site.lock_for_deletion(account(2)).await;
    site.delete(tx, account(2)).await;
    assert_eq!(site.number(TRACES).await, 3);
    site.deliver(&AccountDeleted::new(&account(2))).await;
    assert_eq!(site.number(TRACES).await, 0);
}

#[sqlx::test(migrations = false)]
async fn a_suspended_account_goes_on_with_its_chats_and_reaches_nobody_new(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, carol, phone] = [1, 2, 3, 1].map(|n| site.device(account(n)));
    group(&site, &mut alice, 7, &mut [&mut bob]).await;
    open(&mut alice, 7);
    let until = UnixTime::from_secs(START + 1);
    site.others.world().suspended.insert(account(1), until);
    let stranger = change(&mut alice, &[&carol], &[]);
    let refused = commit(&site, &alice, 7, &stranger).await;
    refused.assert_refused(403, "account_suspended");
    let refused = site.fetch(&alice, account(3)).await;
    refused.assert_refused(403, "account_suspended");
    site.fetch(&alice, account(1)).await.assert(StatusCode::OK);
    hub::drop_pending(&mut alice.client);
    let own = change(&mut alice, &[&phone], &[]);
    let added = commit(&site, &alice, 7, &own).await;
    added.assert(StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn a_revoked_device_and_a_deleted_or_closed_account_neither_commit_nor_join(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, tablet, erin, closed] =
        [1, 2, 2, 5, 6].map(|n| site.device(account(n)));
    group(&site, &mut alice, 7, &mut [&mut bob]).await;

    revoke(&site, &tablet);
    let revoked = change(&mut alice, &[&tablet], &[]);
    let refused = commit(&site, &alice, 7, &revoked).await;
    refused.assert_refused(422, "wrong_signer");

    site.others.world().deleted.insert(account(5));
    site.others.world().closed.insert(account(6));
    hub::drop_pending(&mut alice.client);
    let gone = creation(&mut alice, 9, &[&erin, &closed]);
    let refused = post(&site, &alice, "/groups", &gone).await;
    refused.assert_refused(403, "not_reachable");
    let away = [5, 6].map(|n| hex(&[n; 16]));
    assert_eq!(refused.body["accounts"], json!(away));

    revoke(&site, &bob);
    let update = change(&mut bob, &[], &[]);
    let refused = commit(&site, &bob, 7, &update).await;
    refused.assert_refused(403, "not_a_member");
}

#[sqlx::test(migrations = false)]
async fn a_device_away_for_30_days_falls_behind_until_it_is_added_again(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob] = [1, 2].map(|n| site.device(account(n)));
    group(&site, &mut alice, 7, &mut [&mut bob]).await;
    let expire = async |at: u64| {
        site.others.world().clock = at;
        let expired = ws_messaging::expire_entries_now(&site.state).await;
        expired.expect("expire");
    };
    let update = change(&mut alice, &[], &[]);
    commit(&site, &alice, 7, &update)
        .await
        .assert(StatusCode::OK);
    merge(&mut alice);
    expire(START + RETENTION - 1).await;
    assert_eq!(waiting(&site, &bob).await, entries(&[(2, "commit")]));
    expire(START + RETENTION).await;
    assert_eq!(site.number(BODIES).await, 0);
    let behind = json!({"entries": [], "fell_behind": [hex(&[7; 32])], "waiting": []});
    assert_eq!(queue(&site, &bob).await, behind);
    // Nobody is asked to add a device that is not back.
    assert_eq!(queue(&site, &alice).await["waiting"], json!([]));

    // Nothing more comes, until a commit that adds the device again brings a
    // welcome alone. A second one overtakes the first.
    let update = change(&mut alice, &[], &[]);
    commit(&site, &alice, 7, &update)
        .await
        .assert(StatusCode::OK);
    merge(&mut alice);
    assert_eq!(queue(&site, &bob).await, behind);
    for _ in 0..2 {
        let returning = change(&mut alice, &[&bob], &[&bob]);
        commit(&site, &alice, 7, &returning)
            .await
            .assert(StatusCode::OK);
        merge(&mut alice);
    }
    assert_eq!(queue(&site, &bob).await["fell_behind"], json!([]));
    assert_eq!(waiting(&site, &bob).await, entries(&[(4, "welcome")]));

    // A welcome that waits brings the device back, so the older entries that
    // expire do not count.
    let update = change(&mut alice, &[], &[]);
    commit(&site, &alice, 7, &update)
        .await
        .assert(StatusCode::OK);
    merge(&mut alice);
    site.others.world().clock = START + 2 * RETENTION - 1;
    let returning = change(&mut alice, &[&bob], &[&bob]);
    commit(&site, &alice, 7, &returning)
        .await
        .assert(StatusCode::OK);
    expire(START + 2 * RETENTION).await;
    assert_eq!(queue(&site, &bob).await["fell_behind"], json!([]));
    assert_eq!(waiting(&site, &bob).await, entries(&[(6, "welcome")]));
}

async fn lost(site: &Site, device: &Device) -> Reply {
    let path = format!("/groups/{}/lost", hex(&[7; 32]));
    site.request("POST", &path, device.id, String::new()).await
}

/// The device keys that `device` reads as waiting in group 7, in order.
async fn lost_ones(site: &Site, device: &Device) -> Vec<String> {
    let page = queue(site, device).await;
    let named = page["waiting"].as_array().expect("a list").iter();
    let mut named: Vec<_> = named
        .map(|one| {
            assert_eq!(one["group_id"], json!(hex(&[7; 32])));
            one["device_key_id"].as_str().expect("an id").to_owned()
        })
        .collect();
    named.sort();
    named
}

#[sqlx::test(migrations = false)]
async fn a_lost_device_waits_until_a_member_adds_it_again_and_once_a_day(pool: PgPool) {
    let site = site(pool).await;
    site.others.world().clock = START;
    let [mut alice, mut bob, mut carol, dora] = [1, 2, 3, 4].map(|n| site.device(account(n)));
    group(&site, &mut alice, 7, &mut [&mut bob, &mut carol]).await;
    let sent = say(&site, &mut alice, 7).await;
    sent.assert(StatusCode::NO_CONTENT);

    lost(&site, &dora).await.assert_refused(403, "not_a_member");
    for _ in 0..2 {
        lost(&site, &bob).await.assert(StatusCode::NO_CONTENT);
    }
    let behind = json!({"entries": [], "fell_behind": [hex(&[7; 32])], "waiting": []});
    assert_eq!(queue(&site, &bob).await, behind);
    let waits = json!([{
        "group_id": hex(&[7; 32]),
        "account": hex(account(2).as_bytes()),
        "device_key_id": hex(bob.id.as_bytes()),
    }]);
    assert_eq!(queue(&site, &alice).await["waiting"], waits);
    assert_eq!(queue(&site, &dora).await["waiting"], json!([]));

    let returning = change(&mut alice, &[&bob], &[&bob]);
    let returned = commit(&site, &alice, 7, &returning).await;
    returned.assert(StatusCode::OK);
    merge(&mut alice);
    assert_eq!(lost_ones(&site, &alice).await, [""; 0]);
    // A repeat that arrives late does not cost the welcome.
    lost(&site, &bob).await.assert(StatusCode::NO_CONTENT);
    let storage = bob.client.provider.storage();
    let mut broken = bob.client.group.take().expect("a group");
    broken.delete(storage).expect("storage");
    join(&site, &mut bob).await;

    lost(&site, &bob).await.assert_refused(429, "rate_limited");
    let sent = say(&site, &mut bob, 7).await;
    sent.assert(StatusCode::NO_CONTENT);
    site.others.world().clock = START + 24 * 3600;
    lost(&site, &bob).await.assert(StatusCode::NO_CONTENT);
    assert_eq!(lost_ones(&site, &alice).await, [hex(bob.id.as_bytes())]);
}

#[sqlx::test(migrations = false)]
async fn only_who_can_be_added_is_named_and_only_to_who_can_add(pool: PgPool) {
    let site = site(pool).await;
    let mut devices = [1, 2, 3, 4, 5].map(|n| site.device(account(n)));
    let [alice, bob, carol, dora, emil] = &mut devices;
    group(&site, alice, 7, &mut [bob, carol, dora, emil]).await;
    let mut ids = [&*bob, &*carol, &*dora].map(|device| hex(device.id.as_bytes()));
    for device in [&*bob, &*carol, &*dora] {
        lost(&site, device).await.assert(StatusCode::NO_CONTENT);
    }
    ids.sort();
    assert_eq!(lost_ones(&site, emil).await, ids);
    assert_eq!(lost_ones(&site, bob).await, [""; 0]);

    site.others.world().closed.insert(account(2));
    revoke(&site, carol);
    let event = DeviceRevoked::new(&account(3), &carol.id);
    site.deliver(&event).await;
    assert_eq!(lost_ones(&site, emil).await, [hex(dora.id.as_bytes())]);
}

/// The body that creates the group `id` in place of the group `old`.
fn instead(creator: &mut Device, id: u8, others: &[&Device], old: u8, out: Option<u8>) -> Value {
    let mut body = creation(creator, id, others);
    let out = out.map(|n| hex(&[n; 16]));
    body["replaces"] = json!({"group_id": hex(&[old; 32]), "without": out});
    body
}

async fn create(site: &Site, by: &Device, body: &Value) -> Reply {
    post(site, by, "/groups", body).await
}

/// The first welcome in the queue: what it says of its group, and of the one
/// that this replaces.
async fn origin(site: &Site, device: &Device) -> (Value, Value) {
    let page = queue(site, device).await;
    let entries = page["entries"].as_array().expect("a list");
    let welcome = entries.iter().find(|entry| entry["kind"] == "welcome");
    let welcome = welcome.expect("a welcome");
    (welcome["group"].clone(), welcome["replaces"].clone())
}

#[sqlx::test(migrations = false)]
async fn a_replacement_keeps_the_founder_who_left_and_who_may_come_back(pool: PgPool) {
    let site = site(pool).await;
    let mut devices = [1, 2, 3, 4, 5].map(|n| site.device(account(n)));
    let [alice, bob, carol, dave, erin] = &mut devices;
    group(&site, alice, 7, &mut [bob, carol, dave, erin]).await;
    let left = leaving(erin, &[4]);
    let left = leave(&site, erin, 7, &left).await;
    left.assert(StatusCode::NO_CONTENT);
    for device in [&*alice, &*dave] {
        acknowledge(&site, device, i64::MAX).await;
    }

    // Bob is not the founder, and does not become it.
    let body = instead(bob, 8, &[alice], 7, Some(4));
    create(&site, bob, &body).await.assert(StatusCode::CREATED);
    merge(bob);
    let replaces = json!({"group_id": hex(&[7; 32]), "without": hex(&[4; 16])});
    let founded = json!({"founder": hex(&[1; 16]), "invited": false});
    assert_eq!(origin(&site, alice).await, (founded, replaces.clone()));
    join(&site, alice).await;
    // Dave hears that it exists, and neither from whom nor its id.
    let page = queue(&site, dave).await;
    let notice = &page["entries"][0];
    assert_eq!(notice["kind"], "replaced");
    assert_eq!(notice["group_id"], json!(hex(&[7; 32])));
    assert_eq!(bytes(&notice["data"]), [4; 16]);
    assert_eq!(page["entries"].as_array().map(Vec::len), Some(1));
    // It waits for him also if he cannot go on in the old group.
    lost(&site, dave).await.assert(StatusCode::NO_CONTENT);
    let notice = ("replaced".to_owned(), Some(hex(&[4; 16])));
    assert_eq!(notices(&site, dave).await, [notice]);

    // Any member brings in who is missing, also across a block. Only the
    // founder brings in who was left out, and nobody who left.
    let block = (account(3), account(1));
    site.others.world().blocks.insert(block);
    let missing = change(bob, &[carol], &[]);
    let added = commit(&site, bob, 8, &missing).await;
    added.assert(StatusCode::OK);
    merge(bob);
    let (_, told) = origin(&site, carol).await;
    assert_eq!(told, replaces);
    let refused = change(bob, &[dave], &[]);
    let refused = commit(&site, bob, 8, &refused).await;
    refused.assert_refused(403, "not_founder");
    hub::drop_pending(&mut bob.client);
    follow(&site, alice).await;
    let refused = change(alice, &[erin], &[]);
    let refused = commit(&site, alice, 8, &refused).await;
    refused.assert_refused(409, "account_left");
    hub::drop_pending(&mut alice.client);
    let back = change(alice, &[dave], &[]);
    let back = commit(&site, alice, 8, &back).await;
    back.assert(StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn only_who_belongs_to_a_group_replaces_it_with_its_people_and_once(pool: PgPool) {
    let site = site(pool).await;
    let mut devices = [1, 2, 3, 4, 5].map(|n| site.device(account(n)));
    let [alice, bob, carol, dave, erin] = &mut devices;
    group(&site, alice, 7, &mut [bob, carol, dave]).await;
    let left = leaving(dave, &[3]);
    let left = leave(&site, dave, 7, &left).await;
    left.assert(StatusCode::NO_CONTENT);
    let phone = site.device(account(2));
    let guests = [5, 6].map(|n| hex(account(n).as_bytes()));
    let frank = site.device(account(6));

    let stranger = instead(erin, 8, &[bob], 7, None);
    let stranger = create(&site, erin, &stranger).await;
    stranger.assert_refused(403, "not_a_member");
    let unknown = instead(bob, 9, &[alice], 6, None);
    assert_eq!(create(&site, bob, &unknown).await, stranger);
    let who_left = instead(dave, 8, &[bob], 7, None);
    assert_eq!(create(&site, dave, &who_left).await, stranger);

    let mut both = instead(bob, 10, &[alice], 7, None);
    both["thread"] = hex(&REQUEST).into();
    let malformed = [
        both,
        instead(bob, 11, &[&phone], 7, None),
        instead(bob, 12, &[alice], 7, Some(2)),
        instead(bob, 13, &[alice], 7, Some(1)),
        instead(bob, 14, &[alice], 7, Some(5)),
    ];
    for body in &malformed {
        let refused = create(&site, bob, body).await;
        refused.assert_refused(400, "malformed");
    }
    // The refusal names everybody whom the next try has to do without.
    let guest = instead(bob, 15, &[alice, erin, &frank], 7, None);
    let guest = create(&site, bob, &guest).await;
    guest.assert_refused(403, "not_reachable");
    assert_eq!(guest.body["accounts"], json!(guests));
    let back = instead(bob, 16, &[alice, dave], 7, None);
    let back = create(&site, bob, &back).await;
    back.assert_refused(409, "account_left");
    assert_eq!(back.body["accounts"], json!([hex(account(4).as_bytes())]));

    // One for each account left out, and one for nobody. The founder is left
    // out like everybody else, and nobody takes the place.
    let first = instead(bob, 17, &[carol], 7, Some(1));
    create(&site, bob, &first).await.assert(StatusCode::CREATED);
    let again = create(&site, bob, &first).await;
    again.assert_refused(409, "epoch_conflict");
    assert_eq!(origin(&site, carol).await.0, json!({"invited": false}));
    let second = instead(carol, 9, &[bob], 7, Some(1));
    let second = create(&site, carol, &second).await;
    second.assert_refused(409, "already_replaced");
    let nobody = instead(carol, 10, &[bob], 7, None);
    let nobody = create(&site, carol, &nobody).await;
    nobody.assert(StatusCode::CREATED);
    // Dave is left out though he had left. His export names no such group.
    let without = instead(bob, 19, &[carol], 7, Some(4));
    let without = create(&site, bob, &without).await;
    without.assert(StatusCode::CREATED);
    let exported = site.exported_groups(account(4)).await;
    let named = exported.iter().any(|one| one["group_id"] == hex(&[19; 32]));
    assert!(!named);

    // A repeat beside the first try hears what one after it hears.
    let twice = instead(alice, 18, &[bob], 7, Some(3));
    let tried = || create(&site, alice, &twice);
    let (first, second) = in_turn(&site, tried(), tried()).await;
    first.assert(StatusCode::CREATED);
    second.assert_refused(409, "epoch_conflict");
}

#[sqlx::test(migrations = false)]
async fn a_direct_chat_is_replaced_by_one_of_the_same_two(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, carol] = [1, 2, 3].map(|n| site.device(account(n)));
    group(&site, &mut alice, 7, &mut [&mut bob]).await;
    // No device is left that could add the other again.
    for device in [&alice, &bob] {
        lost(&site, device).await.assert(StatusCode::NO_CONTENT);
    }

    let third = instead(&mut alice, 10, &[&bob, &carol], 7, None);
    let without = instead(&mut alice, 11, &[&bob], 7, Some(2));
    for body in [&third, &without] {
        let refused = create(&site, &alice, body).await;
        refused.assert_refused(400, "malformed");
    }
    let block = (account(2), account(1));
    site.others.world().blocks.insert(block);
    let body = instead(&mut alice, 8, &[&bob], 7, None);
    let refused = create(&site, &alice, &body).await;
    refused.assert_refused(403, "not_reachable");
    site.others.world().blocks.clear();
    // As if a hundred groups came before.
    sqlx::query(
        "UPDATE messaging.groups \
         SET replaces = array_fill(decode(repeat('ff', 32), 'hex'), ARRAY[100])",
    )
    .execute(&site.pool)
    .await
    .expect("a chain");
    let created = create(&site, &alice, &body).await;
    created.assert(StatusCode::CREATED);
    let named = "SELECT count(*) FROM messaging.groups, unnest(replaces) \
        WHERE group_id = decode(repeat('08', 32), 'hex')";
    assert_eq!(site.number(named).await, 100);
    merge(&mut alice);
    let replaces = json!({"group_id": hex(&[7; 32]), "without": null});
    assert_eq!(origin(&site, &bob).await, (Value::Null, replaces));
    join(&site, &mut bob).await;
    let third = change(&mut alice, &[&carol], &[]);
    let refused = commit(&site, &alice, 8, &third).await;
    refused.assert_refused(409, "direct_chat_full");

    let left = leaving(&mut bob, &[1]);
    let left = leave(&site, &bob, 8, &left).await;
    left.assert(StatusCode::NO_CONTENT);
    let body = instead(&mut alice, 9, &[&bob], 8, None);
    let refused = create(&site, &alice, &body).await;
    refused.assert_refused(409, "account_left");
}

#[sqlx::test(migrations = false)]
async fn the_replacement_of_a_thread_carries_it_on_for_who_belongs(pool: PgPool) {
    let site = site(pool).await;
    let mut devices = [1, 2, 3, 4].map(|n| site.device(account(n)));
    let [alice, bob, carol, dave] = &mut devices;
    belong(&site, &[1, 2], true);
    threaded(&site, alice, &mut [bob]).await;

    // Carol belongs to it by now, and was never in the group.
    belong(&site, &[1, 2, 3], false);
    let body = instead(carol, 8, &[bob], 7, None);
    let closed = create(&site, carol, &body).await;
    closed.assert_refused(403, "thread_closed");
    belong(&site, &[1, 2, 3], true);
    let refused = instead(bob, 10, &[alice, dave], 7, None);
    let refused = create(&site, bob, &refused).await;
    refused.assert_refused(403, "not_reachable");
    let refused = instead(carol, 11, &[bob], 7, Some(1));
    let refused = create(&site, carol, &refused).await;
    refused.assert_refused(400, "malformed");
    let created = create(&site, carol, &body).await;
    created.assert(StatusCode::CREATED);
    let carries = json!({"invited": false, "thread": hex(&REQUEST)});
    assert_eq!(origin(&site, bob).await.0, carries);
    let now = async || group_of_thread(&site).await.map(|there| there.group_id);
    assert_eq!(now().await, Some([8; 32]));

    // Once the second is gone, nobody starts again from the first.
    let next = instead(bob, 12, &[carol], 8, None);
    create(&site, bob, &next).await.assert(StatusCode::CREATED);
    merge(bob);
    let gone = followed(&site, carol, 8).await;
    gone.assert(StatusCode::NO_CONTENT);
    assert_eq!(site.number(GROUPS).await, 2);
    let again = instead(alice, 13, &[bob], 7, None);
    let again = create(&site, alice, &again).await;
    again.assert_refused(409, "already_replaced");
    assert_eq!(now().await, Some([12; 32]));

    // Carol leaves the thread, and nobody brings her into the group in which she
    // never was.
    join(&site, carol).await;
    let left = leaving(carol, &[1]);
    let left = leave(&site, carol, 12, &left).await;
    left.assert(StatusCode::NO_CONTENT);
    open(alice, 7);
    let back = change(alice, &[carol], &[]);
    let back = commit(&site, alice, 7, &back).await;
    back.assert_refused(409, "account_left");
    hub::drop_pending(&mut alice.client);

    // The first group goes, and the thread still has its one, in which Bob
    // stays and into which nobody brings Alice.
    for (device, leaf) in [(&mut *alice, 0), (&mut *bob, 1)] {
        open(device, 7);
        let mut left = leaving(device, &[leaf]);
        left["only_this_group"] = (leaf == 1).into();
        let left = leave(&site, device, 7, &left).await;
        left.assert(StatusCode::NO_CONTENT);
    }
    assert_eq!(site.number(GROUPS).await, 1);
    open(bob, 12);
    let back = change(bob, &[alice], &[carol]);
    let back = commit(&site, bob, 12, &back).await;
    back.assert_refused(409, "account_left");
    let another = thread(alice, 9, &[bob]);
    let another = create(&site, alice, &another).await;
    another.assert_refused(409, "thread_exists");
    assert_eq!(now().await, Some([12; 32]));

    belong(&site, &[1, 3], true);
    let event = ThreadPeopleChanged {
        request: hex(&REQUEST),
    };
    site.deliver(&event).await;
    let there = conversation(&site, 12, &[bob, carol]).await;
    assert_eq!(there, (vec![false, false], false));
}

async fn followed(site: &Site, device: &Device, id: u8) -> Reply {
    let path = format!("/groups/{}/followed", hex(&[id; 32]));
    site.request("POST", &path, device.id, String::new()).await
}

/// Which of the accounts `among` can report what was said in the group.
async fn reporters(site: &Site, id: u8, among: &[u8]) -> Vec<u8> {
    let mut conn = site.pool.acquire().await.expect("a connection");
    let mut found = Vec::new();
    for n in among {
        let (group, account) = ([id; 32], account(*n));
        let member = ws_messaging::ConversationRecords.is_member(&mut conn, &group, &account);
        if member.await.expect("an answer") {
            found.push(*n);
        }
    }
    found
}

#[sqlx::test(migrations = false)]
async fn a_group_ends_for_who_goes_on_in_a_replacement_and_with_the_last_of_them(pool: PgPool) {
    let site = site(pool).await;
    let mut devices = [1, 2, 3, 4].map(|n| site.device(account(n)));
    let [alice, bob, carol, dave] = &mut devices;
    group(&site, alice, 7, &mut [bob, carol, dave]).await;
    let refused = followed(&site, bob, 7).await;
    refused.assert_refused(403, "not_a_member");
    lost(&site, alice).await.assert(StatusCode::NO_CONTENT);

    // Whoever starts it goes on there without a word. Dave stays, and what he
    // says reaches who did not go on yet.
    let body = instead(bob, 8, &[alice, carol], 7, Some(4));
    create(&site, bob, &body).await.assert(StatusCode::CREATED);
    let there = conversation(&site, 7, &[bob, carol, dave]).await;
    assert_eq!(there, (vec![false, true, true], true));
    let sent = say(&site, dave, 7).await;
    sent.assert(StatusCode::NO_CONTENT);
    assert_eq!(waiting(&site, bob).await, entries(&[(2, "commit")]));
    let both = entries(&[(2, "welcome"), (3, "message")]);
    assert_eq!(waiting(&site, carol).await, both);
    let refused = followed(&site, dave, 7).await;
    refused.assert_refused(403, "not_a_member");

    let new_alone = entries(&[(2, "welcome")]);
    for _ in 0..2 {
        let gone = followed(&site, carol, 7).await;
        gone.assert(StatusCode::NO_CONTENT);
        assert_eq!(waiting(&site, carol).await, new_alone);
    }
    let refused = say(&site, carol, 7).await;
    refused.assert_refused(403, "not_a_member");
    let late = change(carol, &[], &[]);
    let refused = commit(&site, carol, 7, &late).await;
    refused.assert_refused(403, "not_a_member");
    // She cannot add Alice there, and nobody has to once Alice goes on too.
    assert_eq!(lost_ones(&site, carol).await, [""; 0]);
    assert_eq!(lost_ones(&site, dave).await, [hex(alice.id.as_bytes())]);
    let gone = followed(&site, alice, 7).await;
    gone.assert(StatusCode::NO_CONTENT);
    assert_eq!(lost_ones(&site, dave).await, [""; 0]);
    assert_eq!(queue(&site, alice).await["fell_behind"], json!([]));
    let refused = lost(&site, alice).await;
    refused.assert_refused(403, "not_a_member");

    // Unless a member does so anyway.
    let back = change(dave, &[carol], &[carol]);
    let back = commit(&site, dave, 7, &back).await;
    back.assert(StatusCode::OK);
    let there = conversation(&site, 7, &[carol]).await;
    assert_eq!(there, (vec![true], true));
    let gone = followed(&site, carol, 7).await;
    gone.assert(StatusCode::NO_CONTENT);

    // Dave reads that it was started again without him, and Carol not who comes
    // into the old one.
    let told = json!({"group_id": hex(&[7; 32]), "day": "2027-01-15"});
    assert_eq!(site.exported_groups(account(4)).await.last(), Some(&told));
    let exported = site.exported_groups(account(3)).await;
    assert_eq!(exported[0]["other_accounts"], json!([]));

    // Carol leaves the new one, and Dave cannot bring her back from the old.
    join(&site, alice).await;
    join(&site, carol).await;
    let left = leaving(carol, &[2]);
    let left = leave(&site, carol, 8, &left).await;
    left.assert(StatusCode::NO_CONTENT);
    let back = instead(dave, 10, &[carol], 7, None);
    let back = create(&site, dave, &back).await;
    back.assert_refused(409, "account_left");

    revoke(&site, dave);
    site.deliver(&DeviceRevoked::new(&account(4), &dave.id))
        .await;
    assert_eq!(site.number(GROUPS).await, 1);
    let again = followed(&site, alice, 7).await;
    again.assert(StatusCode::NO_CONTENT);

    // What was said there goes on in every group that came after it.
    let body = instead(alice, 9, &[bob], 8, None);
    create(&site, alice, &body)
        .await
        .assert(StatusCode::CREATED);
    merge(alice);
    let gone = followed(&site, bob, 8).await;
    gone.assert(StatusCode::NO_CONTENT);
    assert_eq!(site.number(GROUPS).await, 1);
    assert_eq!(reporters(&site, 7, &[1, 2, 3, 4]).await, [1, 2]);
    assert_eq!(conversation(&site, 7, &[alice]).await, (vec![false], true));
    let left = leaving(alice, &[0]);
    let left = leave(&site, alice, 9, &left).await;
    left.assert(StatusCode::NO_CONTENT);
    revoke(&site, bob);
    site.deliver(&DeviceRevoked::new(&account(2), &bob.id))
        .await;
    assert_eq!(conversation(&site, 7, &[]).await, (vec![], false));
}

#[sqlx::test(migrations = false)]
async fn a_leave_is_for_the_whole_conversation_or_for_one_group_of_it(pool: PgPool) {
    let site = site(pool).await;
    let mut devices = [1, 2, 3, 4, 5].map(|n| site.device(account(n)));
    let [alice, bob, carol, dave, erin] = &mut devices;
    group(&site, alice, 7, &mut [bob, carol, dave, erin]).await;
    // Erin comes into the first replacement with another phone, and Carol never
    // goes on there. Alice is missing in it, and gets into the second.
    revoke(&site, erin);
    site.deliver(&DeviceRevoked::new(&account(5), &erin.id))
        .await;
    let mut phone = site.device(account(5));
    let first = instead(bob, 8, &[carol, &phone], 7, Some(4));
    create(&site, bob, &first).await.assert(StatusCode::CREATED);
    merge(bob);
    join(&site, carol).await;
    join(&site, &mut phone).await;
    let second = instead(dave, 10, &[alice], 7, None);
    let second = create(&site, dave, &second).await;
    second.assert(StatusCode::CREATED);
    merge(dave);

    // She declines the second, and still comes into the first.
    join(&site, alice).await;
    let mut only = leaving(alice, &[1]);
    only["only_this_group"] = true.into();
    let declined = leave(&site, alice, 10, &only).await;
    declined.assert(StatusCode::NO_CONTENT);
    let missing = change(bob, &[alice], &[]);
    let missing = commit(&site, bob, 8, &missing).await;
    missing.assert(StatusCode::OK);

    // The others leave it all, and nobody brings them into any group of it.
    for (device, leaf) in [(&mut *carol, 1), (&mut phone, 2)] {
        follow(&site, device).await;
        let left = leaving(device, &[leaf]);
        let left = leave(&site, device, 8, &left).await;
        left.assert(StatusCode::NO_CONTENT);
    }
    for (id, device) in [(11, &*carol), (12, &phone)] {
        let back = instead(dave, id, &[device], 7, Some(1));
        let back = create(&site, dave, &back).await;
        back.assert_refused(409, "account_left");
        open(dave, 10);
        let back = change(dave, &[device], &[alice]);
        let back = commit(&site, dave, 10, &back).await;
        back.assert_refused(409, "account_left");
        hub::drop_pending(&mut dave.client);
    }
    // Both, as a commit finds the leaf of who goes in the group that is open.
    open(alice, 7);
    open(carol, 7);
    let back = change(alice, &[carol], &[carol]);
    let back = commit(&site, alice, 7, &back).await;
    back.assert_refused(409, "account_left");
    let late = change(carol, &[], &[]);
    let late = commit(&site, carol, 7, &late).await;
    late.assert_refused(403, "not_a_member");
}

#[sqlx::test(migrations = false)]
async fn a_deletion_beside_a_replacement_leaves_nothing_of_the_account(pool: PgPool) {
    let site = site(pool).await;
    let mut devices = [1, 2, 3].map(|n| site.device(account(n)));
    let [alice, bob, carol] = &mut devices;
    group(&site, alice, 7, &mut [bob, carol]).await;

    let left_out = instead(alice, 8, &[carol], 7, Some(2));
    let created = create(&site, alice, &left_out).await;
    created.assert(StatusCode::CREATED);

    // The deletion looks for groups while the next one is under way.
    let missing = instead(alice, 9, &[carol], 7, None);
    let held = hold_groups(&site).await;
    let deletion = async {
        site.lock_waiters(1).await;
        let tx = site.lock_for_deletion(account(2)).await;
        site.delete(tx, account(2)).await;
        site.deliver(&AccountDeleted::new(&account(2))).await;
    };
    let release = async {
        site.lock_waiters(2).await;
        held.rollback().await.expect("rollback");
    };
    let (created, (), ()) = tokio::join!(create(&site, alice, &missing), deletion, release);
    created.assert(StatusCode::CREATED);
    assert_eq!(site.number(TRACES).await, 0);
}

#[sqlx::test(migrations = false)]
async fn a_group_hears_of_a_revoked_device_and_a_deleted_account(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, mut tablet, mut carol, mut dave] =
        [1, 2, 2, 3, 4].map(|n| site.device(account(n)));
    let members = &mut [&mut bob, &mut tablet, &mut carol];
    group(&site, &mut alice, 7, members).await;
    group(&site, &mut bob, 8, &mut [&mut alice]).await;
    group(&site, &mut carol, 9, &mut [&mut dave]).await;
    let revoked = |device: &Device| {
        let id = hex(device.id.as_bytes());
        ("device_revoked".to_owned(), Some(id))
    };
    let deleted = |n| ("account_deleted".to_owned(), Some(hex(&[n; 16])));

    // The members of its groups hear of it once, and the queue ends.
    revoke(&site, &tablet);
    let event = DeviceRevoked::new(&account(2), &tablet.id);
    for _ in 0..2 {
        site.deliver(&event).await;
        for device in [&alice, &bob, &carol] {
            assert_eq!(notices(&site, device).await, [revoked(&tablet)]);
        }
    }
    let queues = "SELECT count(*) FROM messaging.queues";
    assert_eq!(site.number(queues).await, 4);
    let senders = conversation(&site, 7, &[&bob, &tablet, &dave]).await;
    assert_eq!(senders, (vec![true, false, false], true));

    // The directory says no more about the key of a deleted account, so the
    // groups hear of the deletion too, also with every device revoked.
    revoke(&site, &carol);
    site.deliver(&DeviceRevoked::new(&account(3), &carol.id))
        .await;
    for n in [3, 2] {
        let tx = site.lock_for_deletion(account(n)).await;
        site.delete(tx, account(n)).await;
        for _ in 0..2 {
            site.deliver(&AccountDeleted::new(&account(n))).await;
        }
    }
    site.deliver(&event).await;
    let mut heard = vec![revoked(&tablet), revoked(&carol), deleted(3), deleted(2)];
    // One for each of the two groups she shared with him.
    heard.push(deleted(2));
    assert_eq!(notices(&site, &alice).await, heard);
    assert_eq!(
        notices(&site, &dave).await,
        [revoked(&carol), deleted(3)],
        "nothing about a group he is not in"
    );
    assert_eq!(site.number(TRACES).await, 0);

    // The tree names the account until a member removes its leaves.
    assert_eq!(site.number(TREES).await, 2);
    for device in [&mut alice, &mut bob, &mut carol] {
        open(device, 7);
    }
    let removal = change(&mut alice, &[], &[&bob, &tablet, &carol]);
    commit(&site, &alice, 7, &removal)
        .await
        .assert(StatusCode::OK);
    assert_eq!(site.number(TREES).await, 1);
    // Nobody takes the place in a direct chat.
    open(&mut alice, 8);
    let third = change(&mut alice, &[&dave], &[]);
    let refused = commit(&site, &alice, 8, &third).await;
    refused.assert_refused(409, "direct_chat_full");

    // A group goes with its last device.
    revoke(&site, &alice);
    site.deliver(&DeviceRevoked::new(&account(1), &alice.id))
        .await;
    assert_eq!(site.number(GROUPS).await, 1);
    let tx = site.lock_for_deletion(account(4)).await;
    site.delete(tx, account(4)).await;
    site.deliver(&AccountDeleted::new(&account(4))).await;
    assert_eq!(site.number(GROUPS).await, 0);
    assert_eq!(site.number(BODIES).await, 0);
}

#[sqlx::test(migrations = false)]
async fn a_deletion_beside_a_commit_that_adds_the_account_leaves_nothing_of_it(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, bob, mut carol, mut dave] = [1, 2, 3, 4].map(|n| site.device(account(n)));
    group(&site, &mut alice, 7, &mut [&mut carol, &mut dave]).await;

    // The commit has the account, so the deletion waits for it.
    let add = change(&mut alice, &[&bob], &[]);
    let held = hold_groups(&site).await;
    let deletion = async {
        site.lock_waiters(1).await;
        let tx = site.lock_for_deletion(account(2)).await;
        site.delete(tx, account(2)).await;
    };
    let release = async {
        site.lock_waiters(2).await;
        held.rollback().await.expect("rollback");
    };
    let (added, (), ()) = tokio::join!(commit(&site, &alice, 7, &add), deletion, release);
    added.assert(StatusCode::OK);
    merge(&mut alice);
    site.deliver(&AccountDeleted::new(&account(2))).await;
    let kinds = entries(&[(2, "commit"), (3, "account_deleted")]);
    assert_eq!(waiting(&site, &alice).await, kinds);
    assert_eq!(site.number(TRACES).await, 0);

    // The deletion has the account, so the commit waits and is refused.
    let add = change(&mut alice, &[&dave], &[&dave]);
    let tx = site.lock_for_deletion(account(4)).await;
    let deletion = async {
        site.lock_waiters(1).await;
        site.delete(tx, account(4)).await;
    };
    let (refused, ()) = tokio::join!(commit(&site, &alice, 7, &add), deletion);
    refused.assert_refused(403, "not_reachable");
}

#[sqlx::test(migrations = false)]
async fn an_account_leaves_with_all_its_devices(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, mut tablet] = [1, 2, 2].map(|n| site.device(account(n)));
    group(&site, &mut alice, 7, &mut [&mut bob, &mut tablet]).await;

    // A leave and a commit that both loaded the group: the first counts, or
    // the commit would leave him in the group.
    let update = change(&mut alice, &[], &[]);
    let left = leaving(&mut bob, &[1, 2]);
    let committing = commit(&site, &alice, 7, &update);
    let (committed, late) = in_turn(&site, committing, leave(&site, &bob, 7, &left)).await;
    committed.assert(StatusCode::OK);
    late.assert_refused(409, "epoch_conflict");
    merge(&mut alice);
    hub::drop_pending(&mut bob.client);
    for device in [&mut bob, &mut tablet] {
        let page = queue(&site, device).await;
        let update = bytes(&page["entries"][0]["data"]);
        device.client.receive(&update).expect("a commit");
    }
    let update = change(&mut alice, &[], &[]);
    let left = leaving(&mut bob, &[1, 2]);
    let committing = commit(&site, &alice, 7, &update);
    let (first, late) = in_turn(&site, leave(&site, &bob, 7, &left), committing).await;
    first.assert(StatusCode::NO_CONTENT);
    late.assert_refused(409, "epoch_conflict");
    hub::drop_pending_commit(&mut alice.client);
    let senders = conversation(&site, 7, &[&alice, &bob]).await;
    assert_eq!(senders, (vec![true, false], true));

    // The others have the proposals, and nothing more of his counts.
    let leaves = async |device: &Device| {
        let page = queue(&site, device).await;
        let entries = page["entries"].as_array().expect("a list").iter();
        let leaves = entries.filter(|entry| entry["kind"] == "leave");
        leaves.map(|e| bytes(&e["data"])).collect::<Vec<_>>()
    };
    assert_eq!(leaves(&bob).await, [[0_u8; 0]; 0]);
    let proposals = leaves(&alice).await;
    assert_eq!(proposals.len(), 2);
    assert_eq!(leaves(&tablet).await, proposals);
    let late = change(&mut tablet, &[], &[]);
    let refused = commit(&site, &tablet, 7, &late).await;
    refused.assert_refused(403, "not_a_member");

    // The commit that takes him out reaches him too.
    for proposal in &proposals {
        alice.client.receive(proposal).expect("a proposal");
    }
    let removal = change(&mut alice, &[], &[]);
    let removed = commit(&site, &alice, 7, &removal).await;
    removed.assert(StatusCode::OK);
    merge(&mut alice);
    let page = queue(&site, &bob).await;
    let last = page["entries"].as_array().and_then(|e| e.last());
    assert_eq!(last.expect("an entry")["data"], removal["commit"]);

    // The direct chat still names him, until his account is deleted.
    let direct = "SELECT count(*) FROM messaging.groups WHERE cardinality(direct) = 2";
    assert_eq!(site.number(direct).await, 1);
    site.others.world().deleted.insert(account(2));
    site.deliver(&AccountDeleted::new(&account(2))).await;
    assert_eq!(site.number(TRACES).await, 0);

    // The group goes with the last account that leaves.
    let left = leaving(&mut alice, &[0]);
    let last = leave(&site, &alice, 7, &left).await;
    last.assert(StatusCode::NO_CONTENT);
    assert_eq!(site.number(GROUPS).await, 0);
    let senders = conversation(&site, 7, &[&alice]).await;
    assert_eq!(senders, (vec![false], false));

    // It also goes with the last account that is deleted, and then one that
    // left before hears no more of it.
    let [mut carol, mut dave] = [3, 4].map(|n| site.device(account(n)));
    group(&site, &mut carol, 8, &mut [&mut dave]).await;
    let left = leaving(&mut dave, &[1]);
    let left = leave(&site, &dave, 8, &left).await;
    left.assert(StatusCode::NO_CONTENT);
    site.others.world().deleted.insert(account(3));
    site.deliver(&AccountDeleted::new(&account(3))).await;
    assert_eq!(site.number(GROUPS).await, 0);
    assert_eq!(notices(&site, &dave).await, []);
}

#[sqlx::test(migrations = false)]
async fn a_message_reaches_every_other_device_with_its_sender_and_the_hubs_tag(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut tablet, mut bob, carol] = [1, 1, 2, 3].map(|n| site.device(account(n)));
    group(&site, &mut alice, 7, &mut [&mut tablet, &mut bob]).await;
    site.others.world().clock = START + 60;
    let message = hello(&mut alice);
    let sent = send(&site, &alice, 7, &message).await;
    sent.assert(StatusCode::NO_CONTENT);
    // The tag covers the fields as the device gets them, and the epoch and
    // the commitment of the message.
    let tagged = TaggedFields {
        sender: account(1),
        sender_device: alice.id,
        group_id: [7; 32],
        epoch: 1,
        received_at: UnixTime::from_secs(START + 60),
    };
    let entry = json!({
        "number": 2,
        "kind": "message",
        "group_id": hex(&[7; 32]),
        "received_at": START + 60,
        "sender": {"account": hex(&[1; 16]), "device_key_id": hex(alice.id.as_bytes())},
        "tag": hex(&tagged.tag(&franking_key(), &[5; 32])),
        "data": base64(&message),
    });
    let page = json!({"entries": [entry], "fell_behind": [], "waiting": []});
    assert_eq!(queue(&site, &tablet).await, page);
    assert_eq!(queue(&site, &bob).await, page);
    assert_eq!(waiting(&site, &alice).await, []);
    assert_eq!(bob.client.receive(&message), Ok(Some(b"hello".to_vec())));

    // The answer was lost. The hub cannot tell the second one from a new
    // message, and the receiver can.
    let again = say(&site, &mut alice, 7).await;
    again.assert(StatusCode::NO_CONTENT);
    let both = entries(&[(2, "message"), (3, "message")]);
    assert_eq!(waiting(&site, &bob).await, both);

    let stranger = send(&site, &carol, 7, &message).await;
    stranger.assert_refused(403, "not_a_member");
    assert_eq!(send(&site, &alice, 8, &message).await, stranger);
    let large = send(&site, &alice, 7, &vec![0; 256 * 1024 + 1]).await;
    large.assert_refused(400, "over_limit");
    let late = hello(&mut alice);
    let update = change(&mut alice, &[], &[]);
    let updated = commit(&site, &alice, 7, &update).await;
    updated.assert(StatusCode::OK);
    let refused = send(&site, &alice, 7, &late).await;
    refused.assert_refused(409, "stale_epoch");
}

#[sqlx::test(migrations = false)]
async fn who_left_or_is_blocked_neither_sends_nor_receives(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, mut tablet, mut carol] = [1, 2, 2, 3].map(|n| site.device(account(n)));
    let members = &mut [&mut bob, &mut tablet, &mut carol];
    group(&site, &mut alice, 7, members).await;
    group(&site, &mut alice, 8, &mut [&mut carol]).await;
    site.others.world().blocks.insert((account(3), account(1)));

    // In a direct chat the block holds in both directions, in a group not.
    for (device, other) in [(&mut alice, 3), (&mut carol, 1)] {
        let refused = say(&site, device, 8).await;
        refused.assert_refused(403, "not_reachable");
        assert_eq!(refused.body["accounts"], json!([hex(&[other; 16])]));
    }
    let blocked = say(&site, &mut alice, 8).await;
    site.others.world().blocks.clear();
    site.others.world().closed.insert(account(3));
    assert_eq!(say(&site, &mut alice, 8).await, blocked);
    site.others.world().closed.clear();
    site.others.world().blocks.insert((account(3), account(1)));
    for device in [&mut alice, &mut bob, &mut carol] {
        open(device, 7);
    }
    let sent = say(&site, &mut alice, 7).await;
    sent.assert(StatusCode::NO_CONTENT);
    assert_eq!(waiting(&site, &carol).await, entries(&[(3, "message")]));
    acknowledge(&site, &tablet, 2).await;

    let (from_bob, from_tablet) = (hello(&mut bob), hello(&mut tablet));
    let leaving = leaving(&mut bob, &[1, 2]);
    let left = leave(&site, &bob, 7, &leaving).await;
    left.assert(StatusCode::NO_CONTENT);
    for (device, message) in [(&bob, from_bob), (&tablet, from_tablet)] {
        let refused = send(&site, device, 7, &message).await;
        refused.assert_refused(403, "not_a_member");
    }
    let sent = say(&site, &mut alice, 7).await;
    sent.assert(StatusCode::NO_CONTENT);
    let last = waiting(&site, &carol).await.pop();
    assert_eq!(last, Some((6, "message".to_owned())));
    let leaves = entries(&[(3, "leave"), (4, "leave")]);
    assert_eq!(waiting(&site, &tablet).await, leaves);
}

#[sqlx::test(migrations = false)]
async fn only_a_message_asks_for_pushes_and_only_for_the_devices_that_get_it(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, mut carol] = [1, 2, 3].map(|n| site.device(account(n)));
    group(&site, &mut alice, 7, &mut [&mut bob, &mut carol]).await;
    let left = leaving(&mut carol, &[2]);
    leave(&site, &carol, 7, &left)
        .await
        .assert(StatusCode::NO_CONTENT);
    assert_eq!(site.others.world().arrived, []);

    say(&site, &mut alice, 7)
        .await
        .assert(StatusCode::NO_CONTENT);
    let one = vec![(account(1), vec![bob.id])];
    assert_eq!(site.others.world().arrived, one);
    let refused = send(&site, &alice, 7, b"no message").await;
    refused.assert_refused(400, "malformed");
    assert_eq!(site.others.world().arrived, one);

    site.others.world().read.clear();
    queue(&site, &bob).await;
    assert_eq!(site.others.world().read, [bob.id]);
}

#[sqlx::test(migrations = false)]
async fn a_message_beside_a_commit_counts_before_it_or_not_at_all(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, mut carol] = [1, 2, 3].map(|n| site.device(account(n)));
    group(&site, &mut alice, 7, &mut [&mut bob, &mut carol]).await;
    let message = hello(&mut bob);
    let update = change(&mut alice, &[], &[]);
    let sending = send(&site, &bob, 7, &message);
    let (sent, updated) = in_turn(&site, sending, commit(&site, &alice, 7, &update)).await;
    sent.assert(StatusCode::NO_CONTENT);
    updated.assert(StatusCode::OK);
    let order = entries(&[(2, "message"), (3, "commit")]);
    assert_eq!(waiting(&site, &carol).await, order);

    // Carol waits with a message of the epoch that ends, and Bob with one
    // after a commit that takes him out.
    merge(&mut alice);
    for device in [&mut bob, &mut carol] {
        let update = bytes(&update["commit"]);
        device.client.receive(&update).expect("a commit");
    }
    let late = hello(&mut carol);
    let removal = change(&mut alice, &[], &[&bob]);
    let committing = commit(&site, &alice, 7, &removal);
    let (removed, refused) = in_turn(&site, committing, send(&site, &carol, 7, &late)).await;
    removed.assert(StatusCode::OK);
    refused.assert_refused(409, "stale_epoch");
    merge(&mut alice);
    let returning = change(&mut alice, &[&bob], &[]);
    let returned = commit(&site, &alice, 7, &returning).await;
    returned.assert(StatusCode::OK);
    merge(&mut alice);
    let message = hello(&mut bob);
    let removal = change(&mut alice, &[], &[&bob]);
    let committing = commit(&site, &alice, 7, &removal);
    let (removed, refused) = in_turn(&site, committing, send(&site, &bob, 7, &message)).await;
    removed.assert(StatusCode::OK);
    refused.assert_refused(403, "not_a_member");
}

/// The pool of a test has five connections, that of a hub ten.
#[sqlx::test(migrations = false)]
async fn a_flood_into_one_group_leaves_the_others_a_connection(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob] = [1, 2].map(|n| site.device(account(n)));
    group(&site, &mut alice, 7, &mut [&mut bob]).await;
    let [a, b, c, d] = [(); 4].map(|()| hello(&mut alice));
    let flood = |message| send(&site, &alice, 7, message);
    let held = hold_groups(&site).await;
    let meanwhile = async {
        site.lock_waiters(3).await;
        assert_eq!(waiting(&site, &bob).await, []);
        held.rollback().await.expect("rollback");
    };
    let sent = tokio::join!(flood(&a), flood(&b), flood(&c), flood(&d), meanwhile);
    for reply in [sent.0, sent.1, sent.2, sent.3] {
        reply.assert(StatusCode::NO_CONTENT);
    }
    assert_eq!(waiting(&site, &bob).await.len(), 4);
}

#[sqlx::test(migrations = false)]
async fn a_group_that_fills_a_queue_costs_the_device_that_group_and_no_other(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, mut carol] = [1, 2, 3].map(|n| site.device(account(n)));
    group(&site, &mut alice, 8, &mut [&mut bob, &mut carol]).await;
    group(&site, &mut alice, 7, &mut [&mut bob, &mut carol]).await;
    // As if 9,999 entries of one group waited, with room for two messages by
    // their size.
    let room = i64::try_from(hello(&mut alice).len() * 2).expect("a length");
    sqlx::query(
        "UPDATE messaging.members SET waiting = 9999, waiting_bytes = 50 * 1024 * 1024 - $1 \
         WHERE device_key_id = $2 AND group_id = $3",
    )
    .bind(room)
    .bind(&bob.id.as_bytes()[..])
    .bind(&[7_u8; 32][..])
    .execute(&site.pool)
    .await
    .expect("fill");
    let kinds = async |device: &Device| {
        let waiting = waiting(&site, device).await.into_iter();
        waiting.map(|(_, kind)| kind).collect::<Vec<_>>()
    };
    let first = say(&site, &mut alice, 7).await;
    first.assert(StatusCode::NO_CONTENT);
    let second = say(&site, &mut alice, 7).await;
    assert_eq!(second, first);
    assert_eq!(kinds(&carol).await, ["message", "message"]);
    assert_eq!(kinds(&bob).await, ["message"]);
    let behind = queue(&site, &bob).await["fell_behind"].clone();
    assert_eq!(behind, json!([hex(&[7; 32])]));
    // He may have missed that a device was revoked.
    let refused = say(&site, &mut bob, 7).await;
    refused.assert_refused(409, "fell_behind");
    // The other group still reaches him.
    open(&mut alice, 8);
    let sent = say(&site, &mut alice, 8).await;
    sent.assert(StatusCode::NO_CONTENT);
    assert_eq!(kinds(&bob).await, ["message", "message"]);

    // The welcome that brings him back gets in, and so do a notice and the
    // commit that takes him out of the other group.
    open(&mut alice, 7);
    let returning = change(&mut alice, &[&bob], &[&bob]);
    let returned = commit(&site, &alice, 7, &returning).await;
    returned.assert(StatusCode::OK);
    merge(&mut alice);
    revoke(&site, &carol);
    let event = DeviceRevoked::new(&account(3), &carol.id);
    site.deliver(&event).await;
    open(&mut alice, 8);
    open(&mut bob, 8);
    let removal = change(&mut alice, &[], &[&bob]);
    let removed = commit(&site, &alice, 8, &removal).await;
    removed.assert(StatusCode::OK);
    let all = [
        "message",
        "message",
        "welcome",
        "device_revoked",
        "device_revoked",
        "commit",
    ];
    assert_eq!(kinds(&bob).await, all);
    assert_eq!(queue(&site, &bob).await["fell_behind"], json!([]));

    // What he acknowledges makes room.
    acknowledge(&site, &bob, i64::MAX).await;
    open(&mut alice, 7);
    let sent = say(&site, &mut alice, 7).await;
    sent.assert(StatusCode::NO_CONTENT);
    assert_eq!(kinds(&bob).await, ["message"]);

    // The bytes count too, up to the last one.
    sqlx::query("UPDATE messaging.members SET waiting = 0")
        .execute(&site.pool)
        .await
        .expect("fewer entries");
    for _ in 0..2 {
        let sent = say(&site, &mut alice, 7).await;
        sent.assert(StatusCode::NO_CONTENT);
    }
    assert_eq!(kinds(&bob).await, ["message", "message"]);
    assert_eq!(queue(&site, &bob).await["fell_behind"], behind);
}

#[sqlx::test(migrations = false)]
async fn a_device_that_is_added_again_finds_no_more_room_than_before(pool: PgPool) {
    let site = site(pool).await;
    let [mut alice, mut bob, mut carol] = [1, 2, 3].map(|n| site.device(account(n)));
    group(&site, &mut alice, 7, &mut [&mut bob, &mut carol]).await;
    let sent = say(&site, &mut alice, 7).await;
    sent.assert(StatusCode::NO_CONTENT);
    let removal = change(&mut alice, &[], &[&bob]);
    let removed = commit(&site, &alice, 7, &removal).await;
    removed.assert(StatusCode::OK);
    merge(&mut alice);
    let returning = change(&mut alice, &[&bob], &[]);
    let returned = commit(&site, &alice, 7, &returning).await;
    returned.assert(StatusCode::OK);
    merge(&mut alice);
    let room = async |entries: i64| {
        let used = "UPDATE messaging.members SET waiting = waiting + $1 WHERE device_key_id = $2";
        let used = sqlx::query(used).bind(10_000 - entries);
        let used = used.bind(&bob.id.as_bytes()[..]).execute(&site.pool);
        used.await.expect("fill");
    };
    // The message, the commit and the welcome wait: room for one more.
    room(4).await;
    for _ in 0..2 {
        let sent = say(&site, &mut alice, 7).await;
        sent.assert(StatusCode::NO_CONTENT);
    }
    assert_eq!(waiting(&site, &bob).await.len(), 4);
    let behind = queue(&site, &bob).await["fell_behind"].clone();
    assert_eq!(behind, json!([hex(&[7; 32])]));
}
