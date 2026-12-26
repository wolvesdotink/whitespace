//! The delist list of a storage provider the hub does not run (section 7.1
//! of `docs/protocol/storage-http.md`). The provider is the one the test
//! hub grants to, with a list opened for it as for a connected node.

use crate::common;

use axum::body::{Body, to_bytes};
use axum::http::StatusCode;
use sqlx::PgPool;
use tower::ServiceExt;
use ws_core::MediaDelisting;
use ws_media::{Delister, GrantKey, NO_STORE};
use ws_protocol::{ContentId, DelistPage, SignedDelistPage, UnixTime};

use common::*;

async fn open_list(site: &Site) {
    let open = sqlx::query("INSERT INTO media.delist_feeds VALUES ($1)");
    let open = open.bind(&PROVIDER.as_bytes()[..]);
    open.execute(&site.pool).await.unwrap();
}

/// A list with `count` delisted objects without a number yet.
async fn open_list_of(site: &Site, count: i32) {
    open_list(site).await;
    let granted = "INSERT INTO media.provider_objects (provider_id, content_id)
                   SELECT provider_id, '\\x01'::bytea || sha256(int4send(n))
                   FROM media.delist_feeds, generate_series(1, $1) AS n";
    let granted = sqlx::query(granted).bind(count);
    granted.execute(&site.pool).await.unwrap();
    let delisted = "INSERT INTO media.delisted SELECT content_id FROM media.provider_objects";
    sqlx::query(delisted).execute(&site.pool).await.unwrap();
}

fn path(provider: &str, query: &str) -> String {
    format!("/storage/v1/providers/{provider}/delistings?{query}")
}

/// The page after `after` once the hub put on the list what is due,
/// verified as the provider verifies it.
async fn page(site: &Site, after: u64) -> DelistPage {
    site.renew().await;
    let path = path(&hex(PROVIDER.as_bytes()), &format!("after={after}"));
    let request = request("GET", &path, None, Body::empty());
    let response = site.router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], NO_STORE);
    let media_type = &response.headers()["content-type"];
    assert_eq!(media_type, "application/vnd.whitespace.delist-page");
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let key = GrantKey::from_seed(&GRANT_SEED);
    let now = UnixTime::from_secs(START);
    let page = SignedDelistPage::from_bytes(&bytes).unwrap();
    let page = page.verify(key.verifying_key(), &PROVIDER, after, now);
    page.unwrap().contents().clone()
}

/// An object at the provider for which the hub gave a grant.
async fn granted(site: &Site, creator: &Creator, seed: u8) -> ContentId {
    let id = site.storage.put(&object(seed, 100));
    site.grant(creator.account, id, 100, 1, 1)
        .await
        .assert_status(StatusCode::OK);
    id
}

/// A post of one image, `seed`, which the provider holds without a grant:
/// the hub only leased it there.
async fn post(site: &Site, creator: &Creator, seed: u8) -> (ContentId, ContentId) {
    let bytes = object(seed, 100);
    let id = site.storage.put(&bytes);
    let envelope = creator.manifest(&[&bytes]);
    site.register(creator, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let post = site.post_naming(&[seed], &ContentId::of(&envelope)).await;
    (post, id)
}

/// The decision that began first commits last, after the provider read
/// past the other's entry.
#[sqlx::test(migrations = false)]
async fn a_decision_that_commits_late_still_reaches_the_provider(pool: PgPool) {
    let site = Site::start(pool).await;
    open_list(&site).await;
    let creator = site.creator(account(1), 1).await;
    let (first_post, first) = post(&site, &creator, 1).await;
    let (second_post, second) = post(&site, &creator, 2).await;
    post(&site, &creator, 3).await;
    let third = granted(&site, &creator, 4).await;
    // One object the provider has, and one it never had.
    let others = "INSERT INTO media.delisted VALUES ($1), ('\\x01'::bytea || sha256('other'))";
    let others = sqlx::query(others).bind(&third.to_bytes()[..]);
    others.execute(&site.pool).await.unwrap();

    let mut late = site.pool.begin().await.unwrap();
    let mut early = site.pool.begin().await.unwrap();
    let delister = Delister(TestPosts);
    let listed = delister.delist_media(&mut late, &first_post);
    listed.await.unwrap();
    assert_eq!(page(&site, 0).await.content_ids(), [third]);
    let listed = delister.delist_media(&mut early, &second_post);
    listed.await.unwrap();
    early.commit().await.unwrap();
    let read = page(&site, 0).await;
    assert_eq!(read.content_ids(), [third, second]);

    late.commit().await.unwrap();
    let next = page(&site, read.next()).await;
    assert_eq!(next.content_ids(), [first]);
    assert_eq!(page(&site, 0).await.content_ids(), [third, second, first]);
    assert_eq!(page(&site, next.next()).await.next(), next.next());
}

/// Two processes at once: the other one has numbered an entry and not
/// committed yet.
#[sqlx::test(migrations = false)]
async fn two_processes_never_number_one_entry_twice(pool: PgPool) {
    let site = Site::start(pool).await;
    open_list_of(&site, 2).await;
    let mut other = site.pool.begin().await.unwrap();
    let number = "SELECT FROM media.delist_feeds FOR NO KEY UPDATE;
                  UPDATE media.provider_objects SET delist_seq = 1
                  WHERE content_id = (SELECT max(content_id) FROM media.delisted)";
    sqlx::raw_sql(number).execute(&mut *other).await.unwrap();
    let (read, ()) = tokio::join!(page(&site, 0), async {
        site.wait_for_lock_waiters(1).await;
        other.commit().await.unwrap();
    });
    let ids = read.content_ids();
    assert!(ids[0] > ids[1], "the entry numbered first stays first");
    assert_eq!((ids.len(), read.next()), (2, 2));
}

#[sqlx::test(migrations = false)]
async fn a_long_list_comes_in_pages(pool: PgPool) {
    let site = Site::start(pool).await;
    open_list_of(&site, 1025).await;
    let full = page(&site, 0).await;
    assert_eq!((full.content_ids().len(), full.more()), (1024, true));
    let rest = page(&site, full.next()).await;
    assert_eq!((rest.content_ids().len(), rest.more()), (1, false));
}

/// The hub signs only for a provider with a list, and only from cursors
/// that list has.
#[sqlx::test(migrations = false)]
async fn a_page_nobody_can_continue_from_is_refused(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let known = hex(PROVIDER.as_bytes());
    let not_found = (StatusCode::NOT_FOUND, "not_found");
    let malformed = (StatusCode::BAD_REQUEST, "malformed");
    let ask = async |provider: &str, query: &str, (status, code)| {
        let reply = site.call("GET", &path(provider, query), None).await;
        reply.assert_refused(status, code);
    };
    // The hosted provider has no list, and gets an empty one here.
    ask(&known, "after=0", not_found).await;
    open_list(&site).await;
    ask(&"ab".repeat(32), "after=0", not_found).await;
    ask(&known, "after=1", not_found).await;
    ask(&known, "after=18446744073709551615", not_found).await;
    ask(&"AB".repeat(32), "after=0", malformed).await;
    for query in ["", "after=", "after=00", "after=%30", "after=0&after=0"] {
        ask(&known, query, malformed).await;
    }
    ask(&known, "after=18446744073709551616", malformed).await;

    let off = Site::without_storage(pool).await;
    let reply = off.call("GET", &path(&known, "after=0"), None).await;
    reply.assert_refused(StatusCode::SERVICE_UNAVAILABLE, "hosted_storage_off");
}
