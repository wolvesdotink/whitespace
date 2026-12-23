//! Publishing, fetching, counting and deleting key packages, through the
//! routes.

mod common;

use std::collections::BTreeSet;

use axum::http::StatusCode;
use common::{Device, Site, account, hex};
use serde_json::json;
use sqlx::PgPool;
use ws_messaging::{MAX_KEY_PACKAGE_SIZE, MAX_PACKAGES_PER_REQUEST};
use ws_protocol::UnixTime;

const ROWS: &str = "SELECT count(*) FROM messaging.key_packages";

#[sqlx::test(migrations = false)]
async fn a_fetch_hands_out_each_regular_package_once(pool: PgPool) {
    let site = Site::start(pool).await;
    let (phone, laptop) = (site.device(account(1)), site.device(account(1)));
    let friend = site.device(account(2));
    let (a, b, c) = (phone.package(), laptop.package(), laptop.package());
    let first = site.publish(&phone, &[(&a, false)]).await;
    site.publish(&laptop, &[(&c, false)]).await;

    let reply = site.fetch(&friend, account(1)).await;
    let handed_out: BTreeSet<&str> = reply.packages().into_iter().collect();
    assert_eq!(handed_out, BTreeSet::from([&*a, &*c]));

    // A repeat of the publish does not bring a used package back, also
    // after the other device published.
    site.publish(&laptop, &[(&b, false)]).await;
    let again = site.publish(&phone, &[(&a, false)]).await;
    assert_eq!(again, first);
    assert_eq!(site.fetch(&friend, account(1)).await.packages(), [&b]);
    let used = "SELECT sum(length(key_package)) FROM messaging.key_packages";
    assert_eq!(site.number(used).await, 0);

    // Fetches at once share no package. The own account has no limit.
    let packages: Vec<String> = (0..8).map(|_| phone.package()).collect();
    let batch: Vec<(&str, bool)> = packages.iter().map(|data| (&**data, false)).collect();
    site.publish(&phone, &batch).await;
    let fetch = || site.fetch(&laptop, account(1));
    let two = || async { tokio::join!(fetch(), fetch()) };
    let four = || async { tokio::join!(two(), two()) };
    let (((s, t), (u, v)), ((w, x), (y, z))) = tokio::join!(four(), four());
    let replies = [s, t, u, v, w, x, y, z];
    let handed_out: BTreeSet<&str> = replies.iter().flat_map(|reply| reply.packages()).collect();
    assert_eq!(handed_out, batch.iter().map(|(data, _)| *data).collect());
}

#[sqlx::test(migrations = false)]
async fn the_last_resort_package_comes_last_and_stays(pool: PgPool) {
    let site = Site::start(pool).await;
    let (phone, laptop) = (site.device(account(1)), site.device(account(1)));
    let (regular, last, newer) = (phone.package(), phone.package(), phone.package());
    let batch = [(&*last, true), (&*regular, false)];
    let first = site.publish(&phone, &batch).await;
    assert_eq!(first.status, StatusCode::OK, "{:#}", first.body);
    assert_eq!(site.publish(&phone, &batch).await, first);
    // The leaf's 84 days end before the hub's year does.
    let window = "SELECT max(expires_at - published_at) FROM messaging.key_packages";
    assert!(site.number(window).await <= 84 * 24 * 3600);

    for expected in [&regular, &last, &last] {
        let reply = site.fetch(&laptop, account(1)).await;
        assert_eq!(reply.packages(), [expected]);
    }
    // A new one takes its place, and a late repeat of the old one does not.
    site.publish(&phone, &[(&newer, true)]).await;
    site.publish(&phone, &batch[..1]).await;
    let reply = site.fetch(&laptop, account(1)).await;
    assert_eq!(reply.packages(), [&newer]);
}

#[sqlx::test(migrations = false)]
async fn another_account_gets_two_packages_of_a_device_a_day(pool: PgPool) {
    const DAY: u64 = 24 * 3600;
    let site = Site::start(pool).await;
    site.others.world().clock = 20_000 * DAY + 100;
    let (phone, laptop) = (site.device(account(1)), site.device(account(1)));
    let [friend, second, other] = [2, 2, 3].map(|n| site.device(account(n)));
    site.stock(account(1), phone.id, 10, false).await;

    // Of four fetches at once from two devices of an account, two count.
    let fetch = |device| site.fetch(device, account(1));
    let (a, b, c, d) = tokio::join!(
        fetch(&friend),
        fetch(&second),
        fetch(&friend),
        fetch(&second)
    );
    let mut replies = [a, b, c, d];
    replies.sort_by_key(|reply| reply.status);
    for reply in &replies[..2] {
        assert_eq!(reply.packages().len(), 1);
    }
    for reply in &replies[2..] {
        reply.assert_refused(429, "rate_limited");
        assert_eq!(reply.headers["retry-after"], "86300");
    }
    // A refusal takes no package, and each account and device counts alone.
    assert_eq!(site.count(&phone).await, Some((8, false)));
    assert_eq!(fetch(&other).await.packages().len(), 1);
    let new = laptop.package();
    site.publish(&laptop, &[(&new, true)]).await;
    assert_eq!(fetch(&friend).await.packages(), [&new]);
    assert_eq!(site.count(&phone).await, Some((7, false)));

    // A block answers as nothing there, also above the limit.
    let block = (account(1), account(2));
    site.others.world().blocks.insert(block);
    let blocked = fetch(&friend).await;
    assert_eq!(blocked.assert(StatusCode::OK).packages().len(), 0);
    site.others.world().blocks.clear();

    // The task keeps the counts of this day and forgets them on the next.
    let counts = "SELECT count(*) FROM messaging.fetches";
    for (clock, left) in [(20_001 * DAY - 1, 3), (20_001 * DAY, 0)] {
        site.others.world().clock = clock;
        let expired = ws_messaging::expire_entries_now(&site.state).await;
        expired.expect("expire");
        assert_eq!(site.number(counts).await, left);
    }
}

#[sqlx::test(migrations = false)]
async fn the_limit_starts_again_with_the_day_of_the_hub_clock(pool: PgPool) {
    let site = Site::start(pool).await;
    let (phone, friend) = (site.device(account(1)), site.device(account(2)));
    site.stock(account(1), phone.id, 10, false).await;
    for (clock, status) in [
        (0, StatusCode::OK),
        (1, StatusCode::OK),
        (86_399, StatusCode::TOO_MANY_REQUESTS),
        (86_400, StatusCode::OK),
    ] {
        site.others.world().clock = clock;
        site.fetch(&friend, account(1)).await.assert(status);
    }
}

#[sqlx::test(migrations = false)]
async fn a_revoked_device_is_neither_handed_out_nor_counted(pool: PgPool) {
    let site = Site::start(pool).await;
    let (phone, laptop) = (site.device(account(1)), site.device(account(1)));
    let friend = site.device(account(2));
    let (regular, last, other) = (phone.package(), phone.package(), laptop.package());
    let batch = [(&*regular, false), (&*last, true)];
    site.publish(&phone, &batch).await;
    site.publish(&laptop, &[(&other, true)]).await;
    let set_revoked = |at: Option<UnixTime>| {
        let mut world = site.others.world();
        world.devices.get_mut(&phone.id).expect("known").revoked_at = at;
    };

    set_revoked(Some(UnixTime::from_secs(1_700_000_000)));
    let reply = site.fetch(&friend, account(1)).await;
    assert_eq!(reply.packages(), [&other]);
    assert_eq!(site.count(&phone).await, None);
    assert_eq!(site.count(&laptop).await, Some((0, true)));
    let refused = site.publish(&phone, &batch).await;
    refused.assert_refused(422, "invalid_key_package");
    // The fetch used up nothing of the revoked device.
    set_revoked(None);
    assert_eq!(site.count(&phone).await, Some((1, true)));
}

#[sqlx::test(migrations = false)]
async fn every_kind_of_nothing_there_answers_alike(pool: PgPool) {
    let site = Site::start(pool).await;
    let friend = site.device(account(1));
    for seed in [2, 3, 4, 7] {
        let target = site.device(account(seed));
        let reply = site.publish(&target, &[(&target.package(), true)]).await;
        assert_eq!(reply.status, StatusCode::OK, "{:#}", reply.body);
    }
    // 2 blocks the caller, the caller blocks 3, 4 is deleted, 5 has no
    // packages, 6 never existed, and 7 is closed.
    let blocks = [(account(2), account(1)), (account(1), account(3))];
    site.others.world().blocks.extend(blocks);
    site.others.world().deleted.insert(account(4));
    site.others.world().closed.insert(account(7));
    site.device(account(5));
    let empty = site.fetch(&friend, account(6)).await;
    assert_eq!(empty.status, StatusCode::OK);
    assert_eq!(empty.body, json!({"key_packages": []}));
    assert_eq!(empty.headers["cache-control"], "no-store");
    for seed in [2, 3, 4, 5, 7] {
        assert_eq!(site.fetch(&friend, account(seed)).await, empty, "{seed}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_deleted_caller_is_refused_on_every_route(pool: PgPool) {
    let site = Site::start(pool).await;
    let gone = site.device(account(1));
    site.others.world().deleted.insert(account(1));
    site.others.world().blocks.insert((account(2), account(1)));
    let target = |seed| format!("/{}", hex(account(seed).as_bytes()));
    // A body the publish route would refuse for its content.
    let publish = json!({"key_packages": [{"data": "AAAA"}]}).to_string();
    for (method, path, body) in [
        ("POST", String::new(), publish),
        ("GET", target(2), String::new()),
        ("GET", target(3), String::new()),
        ("GET", String::new(), String::new()),
        ("DELETE", String::new(), String::new()),
    ] {
        let reply = site.call(method, &path, &gone, body).await;
        reply.assert_refused(410, "account_deleted");
    }
}

#[sqlx::test(migrations = false)]
async fn the_limits_count_usable_packages_and_new_ones(pool: PgPool) {
    let site = Site::start(pool).await;
    let own = account(1);
    let (phone, tablet) = (site.device(own), site.device(own));
    let (a, b, c) = (phone.package(), phone.package(), tablet.package());
    // Expired stock at both limits neither blocks a publish nor stays.
    site.stock(own, phone.id, 100, true).await;
    site.stocked_devices(own, 10, true).await;
    let first = site.publish(&phone, &[(&a, false)]).await;
    assert_eq!(first.status, StatusCode::OK, "{:#}", first.body);
    assert_eq!(site.count(&phone).await, Some((1, false)));
    assert_eq!(site.number(ROWS).await, 1);

    // Usable stock up to both limits: a repeat answers as the first time.
    site.stock(own, phone.id, 99, false).await;
    site.stocked_devices(own, 9, false).await;
    assert_eq!(site.publish(&phone, &[(&a, false)]).await, first);
    let refused = site.publish(&phone, &[(&b, false)]).await;
    refused.assert_refused(409, "device_package_limit_reached");
    let refused = site.publish(&tablet, &[(&c, false)]).await;
    refused.assert_refused(409, "too_many_devices");
}

/// Publishes one package of each device at the same moment. Returns the
/// two statuses, the lower first.
async fn at_once(site: &Site, x: &Device, y: &Device, last_resort: bool) -> [u16; 2] {
    let packages = [x.package(), y.package()];
    let batches = packages.each_ref().map(|data| [(&**data, last_resort)]);
    let (x, y) = tokio::join!(site.publish(x, &batches[0]), site.publish(y, &batches[1]));
    let (x, y) = (x.status.as_u16(), y.status.as_u16());
    [x.min(y), x.max(y)]
}

#[sqlx::test(migrations = false)]
async fn two_publishes_at_once_keep_the_limits(pool: PgPool) {
    let site = Site::start(pool).await;
    let own = account(1);
    let (phone, laptop, tablet) = (site.device(own), site.device(own), site.device(own));
    // One last-resort package replaces the other.
    assert_eq!(at_once(&site, &phone, &phone, true).await, [200, 200]);
    assert_eq!(site.count(&phone).await, Some((0, true)));
    // The hundredth package of a device.
    site.stock(own, phone.id, 99, false).await;
    assert_eq!(at_once(&site, &phone, &phone, false).await, [200, 409]);
    assert_eq!(site.count(&phone).await, Some((100, true)));
    // The tenth device of an account.
    site.stocked_devices(own, 8, false).await;
    assert_eq!(at_once(&site, &laptop, &tablet, false).await, [200, 409]);
}

#[sqlx::test(migrations = false)]
async fn a_bad_package_is_named_and_stores_nothing(pool: PgPool) {
    let site = Site::start(pool).await;
    let phone = site.device(account(1));
    let (good, other) = (phone.package(), phone.package());
    // Base64url of zeros: the largest size the hub reads, and one more.
    let digits = |bytes: usize| "A".repeat((bytes * 4).div_ceil(3));
    let largest = digits(MAX_KEY_PACKAGE_SIZE);
    let too_large = digits(MAX_KEY_PACKAGE_SIZE + 1);
    let full = vec![(&*largest, false); MAX_PACKAGES_PER_REQUEST];
    // The sizes are checked before the first package is verified.
    let mut one_too_large = full.clone();
    one_too_large[19] = (&too_large, false);
    let cases = [
        (vec![(&*good, false), ("AAAA", false)], 1, "well-formed"),
        (vec![(&*good, false), ("A=", false)], 1, "base64url"),
        (vec![(&*good, true), (&*other, true)], 1, "last-resort"),
        (full, 0, "well-formed"),
        (one_too_large, 19, "larger"),
    ];
    for (batch, index, why) in cases {
        let reply = site.publish(&phone, &batch).await;
        reply.assert_refused(422, "invalid_key_package");
        assert_eq!(reply.body["pointer"], format!("/key_packages/{index}"));
        let detail = reply.body["detail"].as_str().expect("a detail");
        assert!(detail.contains(why), "{detail}");
        assert_eq!(site.number(ROWS).await, 0, "{why}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_device_deletes_only_its_own_packages(pool: PgPool) {
    let site = Site::start(pool).await;
    let (phone, laptop) = (site.device(account(1)), site.device(account(1)));
    let (a, b, c) = (phone.package(), phone.package(), laptop.package());
    let batch = [(&*a, false), (&*b, true)];
    let phones = site.publish(&phone, &batch).await;
    let laptops = site.publish(&laptop, &[(&c, false)]).await;
    let id = |reply: &common::Reply| reply.body["published"][0]["id"].clone();

    let ids = json!({"ids": [id(&phones), id(&laptops)]}).to_string();
    for (body, left) in [(ids, Some((0, true))), (String::new(), None)] {
        let reply = site.call("DELETE", "", &phone, body).await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:#}", reply.body);
        assert_eq!(site.count(&phone).await, left);
    }
    assert_eq!(site.count(&laptop).await, Some((1, false)));

    let many = json!({"ids": vec![id(&phones); 101]}).to_string();
    let reply = site.call("DELETE", "", &phone, many).await;
    reply.assert_refused(400, "malformed");
}
