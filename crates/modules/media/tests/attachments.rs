//! The sealed attachments of private messages, with a stand-in for the
//! conversations and the hosted provider.

use crate::common;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_media::{Limits, MAX_OPEN_GRANTS, RENEW_MARGIN_SECS, RENEW_RETRY_MIN_SECS, RenewReport};
use ws_protocol::limits::{ATTACHMENT_LEASE_SECS, MAX_ATTACHMENT_SIZE};
use ws_protocol::{ContentId, MediaType, SignedGrant, UnixTime};

use common::*;

const GROUP: [u8; 32] = [0x77; 32];
const OTHER_GROUP: [u8; 32] = [0x78; 32];

/// When the hub renews a lease that it signed at `at`.
fn due(at: u64) -> u64 {
    at + ATTACHMENT_LEASE_SECS / 2 - RENEW_MARGIN_SECS
}

struct World {
    site: Site,
    creator: Creator,
}

impl World {
    /// An account whose device is in both groups.
    async fn start(pool: PgPool) -> Self {
        let site = Site::start(pool).await;
        let creator = site.creator(account(1), 1).await;
        for group in [GROUP, OTHER_GROUP] {
            sqlx::query("INSERT INTO test_posts.members VALUES ($1, $2)")
                .bind(&group[..])
                .bind(&REQUEST_KEY_ID[..])
                .execute(&site.pool)
                .await
                .expect("a member");
        }
        Self { site, creator }
    }

    async fn ask(&self, group: [u8; 32], object: ContentId, size: u64) -> Reply {
        let body = json!({"group_id": hex(&group), "content_id": object.to_text(), "size": size});
        let body = body.to_string().into_bytes();
        let caller = Some(self.creator.account);
        self.site
            .call_with("POST", "/media/attachments", caller, body)
            .await
    }

    /// An attachment that was granted and uploaded.
    async fn attached(&self, seed: u8) -> ContentId {
        let object = self.site.storage.put(&common::object(seed, 100));
        self.ask(GROUP, object, 100)
            .await
            .assert_status(StatusCode::OK);
        object
    }

    async fn end(&self, caller: u8, object: ContentId) -> Reply {
        let path = format!("/media/attachments/{}", object.to_text());
        self.site.call("DELETE", &path, Some(account(caller))).await
    }

    /// Runs one renewal pass at `at`: how many leases it renewed, ended and
    /// failed to renew.
    async fn renew_at(&self, at: u64) -> (u32, u32, u32) {
        self.site.set_clock(at).await;
        let RenewReport {
            renewed,
            stopped,
            failed,
            ..
        } = self.site.renew().await;
        (renewed, stopped, failed)
    }

    /// Whether the hub still keeps `object`, by what it tells the provider.
    async fn is_kept(&self, object: ContentId) -> bool {
        let mut conn = self.site.pool.acquire().await.expect("a connection");
        let clock = UnixTime::from_secs(START);
        let ids = [object];
        let kept = ws_media::renewed_objects(&mut conn, PROVIDER, clock, &ids);
        !kept.await.expect("an answer").is_empty()
    }
}

#[sqlx::test(migrations = false)]
async fn a_device_in_the_conversation_gets_a_grant_and_a_lease_comes_before_the_upload(
    pool: PgPool,
) {
    let world = World::start(pool).await;
    let object = ContentId::of(&common::object(1, 100));
    let reply = world.ask(GROUP, object, 100).await;
    let view = reply.assert_status(StatusCode::OK).clone();
    assert_eq!(view["own_node"], false);
    assert_eq!(view["base_url"], BASE_URL);

    let grant = SignedGrant::from_bytes(&unb64(view["grant"].as_str().expect("a grant")));
    let key = ws_media::GrantKey::from_seed(&GRANT_SEED);
    let now = UnixTime::from_secs(START);
    let grant = grant.and_then(|grant| grant.verify(key.verifying_key(), &PROVIDER, now));
    let grant = *grant.expect("a grant").contents().fields();
    assert_eq!(grant.media_type, MediaType::Sealed);
    assert_eq!((grant.object, grant.size), (object, 100));
    assert_eq!(grant.account, world.creator.account);
    assert_eq!(grant.device_key.as_bytes(), &REQUEST_KEY_ID);
    assert_eq!(
        world.site.storage.leases_for(object),
        [(START, START + ATTACHMENT_LEASE_SECS)]
    );

    // No other conversation, and no other way to such a grant.
    let stranger = ContentId::of(b"another");
    let refused = world.ask([0x79; 32], stranger, 100).await;
    refused.assert_refused(StatusCode::FORBIDDEN, "not_a_member");
    let code = MediaType::Sealed.code();
    let plain = world
        .site
        .grant(world.creator.account, stranger, 100, code, 1);
    plain
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "unknown_media_type");
    assert_eq!(world.site.storage.leases_for(stranger), []);
}

#[sqlx::test(migrations = false)]
async fn the_hub_renews_until_the_uploader_ends_it(pool: PgPool) {
    let world = World::start(pool).await;
    let object = world.attached(1).await;
    assert_eq!(world.renew_at(due(START) - 1).await, (0, 0, 0));

    // A failure is tried again after a while.
    let at = due(START);
    world.site.storage.state().failing.push(object);
    assert_eq!(world.renew_at(at).await, (0, 0, 1));
    world.site.storage.state().failing.clear();
    assert_eq!(
        world.renew_at(at + RENEW_RETRY_MIN_SECS - 1).await,
        (0, 0, 0)
    );
    let at = at + RENEW_RETRY_MIN_SECS;
    assert_eq!(world.renew_at(at).await, (1, 0, 0));
    let until = at + ATTACHMENT_LEASE_SECS;
    assert_eq!(world.site.storage.retain_until(object), Some(until));
    assert!(world.is_kept(object).await);

    // Another account can neither end it nor learn of it.
    for (caller, id) in [(2, object), (1, ContentId::of(b"unknown"))] {
        let refused = world.end(caller, id).await;
        refused.assert_refused(StatusCode::NOT_FOUND, "attachment_not_found");
    }
    let ended = world.end(1, object).await;
    ended.assert_status(StatusCode::NO_CONTENT);
    assert!(!world.is_kept(object).await);
    assert_eq!(world.renew_at(due(at)).await, (0, 0, 0));
    assert_eq!(world.site.storage.retain_until(object), Some(until));
    assert_eq!(world.site.export(account(1)).await.len(), 1);

    // The hub forgets it once the provider may have.
    world.renew_at(until + 600).await;
    assert_eq!(world.site.export(account(1)).await, Vec::<Value>::new());
}

#[sqlx::test(migrations = false)]
async fn an_attachment_ends_with_its_conversation_or_without_an_upload(pool: PgPool) {
    let world = World::start(pool).await;
    let kept = world.attached(1).await;
    let never = ContentId::of(b"never uploaded");
    let elsewhere = world.site.storage.put(b"in the other conversation");
    for (group, object) in [(GROUP, never), (OTHER_GROUP, elsewhere)] {
        let reply = world.ask(group, object, 100).await;
        reply.assert_status(StatusCode::OK);
    }
    sqlx::query("DELETE FROM test_posts.members WHERE group_id = $1")
        .bind(&OTHER_GROUP[..])
        .execute(&world.site.pool)
        .await
        .expect("a group that ends");
    assert_eq!(world.renew_at(due(START)).await, (1, 2, 0));
    assert!(world.is_kept(kept).await);
    assert!(!world.is_kept(never).await);
    assert!(!world.is_kept(elsewhere).await);
}

#[sqlx::test(migrations = false)]
async fn a_grant_has_limits(pool: PgPool) {
    let world = World::start(pool.clone()).await;
    let object = ContentId::of(b"one");
    let too_small = world.ask(GROUP, object, 40).await;
    too_small.assert_refused(StatusCode::BAD_REQUEST, "malformed");
    let too_large = world.ask(GROUP, object, MAX_ATTACHMENT_SIZE + 1).await;
    too_large.assert_refused(StatusCode::BAD_REQUEST, "over_limit");
    let largest = world.ask(GROUP, object, MAX_ATTACHMENT_SIZE).await;
    largest.assert_status(StatusCode::OK);
    // One conversation would keep the bytes of the other.
    let again = world.ask(OTHER_GROUP, object, MAX_ATTACHMENT_SIZE).await;
    again.assert_refused(StatusCode::BAD_REQUEST, "malformed");

    let fill = "INSERT INTO media.attachments (account, content_id, group_id, size, granted_at,
                    retain_until, next_attempt_at)
                SELECT account, '\\x01' || sha256(n::text::bytea), group_id, 100, $1, $1 + 9, $1 + 9
                FROM media.attachments, generate_series(1, 199) AS n";
    let fill = sqlx::query(fill).bind(i64::try_from(START).expect("a time"));
    fill.execute(&pool).await.expect("199 more");
    let second = ContentId::of(b"two");
    let refused = world.ask(GROUP, second, 100).await;
    refused.assert_refused(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
    // An answer that got lost costs nothing, and a day later there is room.
    let retry = world.ask(GROUP, object, MAX_ATTACHMENT_SIZE).await;
    retry.assert_status(StatusCode::OK);
    world.site.set_clock(START + 86_400).await;
    // All but one of the grants the account may hold open.
    let open = "INSERT INTO media.grants (grant_id, account, device_key_id, provider_id,
                    content_id, size, media_type, issued_at, expires_at)
                SELECT substring(sha256(n::text::bytea) for 16), account, device_key_id,
                    provider_id, content_id, size, media_type, $1, $1 + 9
                FROM (SELECT * FROM media.grants LIMIT 1) g, generate_series(1, $2) AS n";
    let open = sqlx::query(open)
        .bind(i64::try_from(START + 86_400).expect("a time"))
        .bind(MAX_OPEN_GRANTS - 1);
    open.execute(&pool).await.expect("open grants");
    let reply = world.ask(GROUP, second, 100).await;
    reply.assert_status(StatusCode::OK);
    let refused = world.ask(GROUP, second, 100).await;
    refused.assert_refused(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
}

#[sqlx::test(migrations = false)]
async fn the_byte_limit_counts_what_is_stored_and_not_what_the_request_says(pool: PgPool) {
    let world = World::start(pool).await;
    world.site.storage.state().usage.stored_bytes = Limits::default().max_stored_bytes - 200;
    let stored = world.site.storage.put(&common::object(1, 300));
    let refused = world.ask(GROUP, stored, 41).await;
    refused.assert_refused(StatusCode::CONFLICT, "storage_full");
    let not_stored = world.ask(GROUP, ContentId::of(b"new"), 41).await;
    not_stored.assert_status(StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn the_export_names_each_attachment_and_a_deletion_leaves_none(pool: PgPool) {
    let world = World::start(pool.clone()).await;
    let object = world.attached(1).await;
    // Again, an ending changes nothing.
    for at in [START + 7, START + 9] {
        world.site.set_clock(at).await;
        let ended = world.end(1, object).await;
        ended.assert_status(StatusCode::NO_CONTENT);
    }
    assert_eq!(
        world.site.export(account(1)).await,
        [json!({"kind": "attachment", "data": {
            "content_id": object.to_text(),
            "group_id": hex(&GROUP),
            "size": 100,
            "granted_at": START,
            "kept_until": START + ATTACHMENT_LEASE_SECS,
            "ended_at": START + 7,
        }})]
    );
    world.site.delete_account(account(1)).await;
    world.site.run_outbox().await;
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM media.attachments")
        .fetch_one(&pool)
        .await
        .expect("a count");
    assert_eq!(left, 0);
}
