//! The backups of messages, with a stand-in for the hosted provider. The index
//! is one that no phrase opens: the hub reads its open part alone.

use crate::common;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_crypto::{DecapsulationKey, KemAlgorithm};
use ws_media::RENEW_MARGIN_SECS;
use ws_protocol::limits::{ATTACHMENT_LEASE_SECS, MAX_BACKUP_PART_SIZE};
use ws_protocol::{ContentId, KeyId, UnixTime};

use common::*;

/// Two devices of account 1, by the byte of their key ids.
const PHONE: &str = "5a";
const TABLET: &str = "5b";

/// When the hub renews a lease that it signed at `at`.
fn due(at: u64) -> u64 {
    at + ATTACHMENT_LEASE_SECS / 2 - RENEW_MARGIN_SECS
}

/// A sealed index by the table of section 11.3, but for the sealed bytes.
fn index(seed: u8) -> Vec<u8> {
    let key = DecapsulationKey::from_random_seed(KemAlgorithm::MlKem1024, &[seed; 64]);
    let (ciphertext, _) = key.encapsulation_key().encapsulate().expect("randomness");
    [
        &b"wsbi\x01"[..],
        &[seed; 32],
        ciphertext.as_bytes(),
        &[seed; 50],
    ]
    .concat()
}

#[derive(Clone)]
struct World {
    site: Site,
}

impl World {
    async fn start(pool: PgPool) -> Self {
        let site = Site::start(pool).await;
        site.creator(account(1), 1).await;
        site.creator(account(2), 2).await;
        for device in [0x5a_u8, 0x5b] {
            let row = "INSERT INTO test_directory.devices (key_id, account, device_key)
                       VALUES ($1, $2, '')";
            sqlx::query(row)
                .bind(&[device; 32][..])
                .bind(&account(1).as_bytes()[..])
                .execute(&site.pool)
                .await
                .expect("a device");
        }
        Self { site }
    }

    /// A request of a device of account 1.
    async fn send(&self, device: &str, method: &str, path: &str, body: &Value) -> Reply {
        let body = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        let mut request = request(method, path, Some(account(1)), body.into());
        let signature = format!("{}/{device}", signature(account(1)));
        let signature = signature.parse().expect("a header");
        request
            .headers_mut()
            .insert("whitespace-signature", signature);
        self.site.send(request).await
    }

    async fn ask(&self, part: ContentId, size: u64) -> Reply {
        let body = json!({"content_id": part.to_text(), "size": size});
        self.send(PHONE, "POST", "/media/attachments", &body).await
    }

    /// A part that was granted and uploaded.
    async fn part(&self, seed: u8) -> ContentId {
        let part = self.site.storage.put(&object(seed, 100));
        self.ask(part, 100).await.assert_status(StatusCode::OK);
        part
    }

    async fn put(&self, device: &str, seed: u8, parts: &[ContentId]) -> Reply {
        let body = json!({
            "index": b64(&index(seed)),
            "parts": parts.iter().map(ContentId::to_text).collect::<Vec<_>>(),
        });
        self.send(device, "PUT", "/media/backups", &body).await
    }

    /// The device deletes its own backup.
    async fn delete(&self, device: &str) {
        let path = format!("/media/backups/{}", device.repeat(32));
        let reply = self.send(device, "DELETE", &path, &Value::Null).await;
        reply.assert_status(StatusCode::NO_CONTENT);
    }

    /// The device, the time and the first byte of the recipient of each backup.
    async fn list(&self) -> Vec<(String, u64, String)> {
        let reply = self
            .send(PHONE, "GET", "/media/backups", &Value::Null)
            .await;
        let list = reply.assert_status(StatusCode::OK)["backups"].clone();
        let list = list.as_array().expect("a list").iter().map(|backup| {
            assert_eq!(backup["size"], index(1).len());
            let text = |name: &str| backup[name].as_str().expect("a text")[..2].to_owned();
            let at = backup["written_at"].as_u64().expect("a time");
            (text("device_key_id"), at, text("recipient"))
        });
        list.collect()
    }

    /// Which of `parts` the hub keeps, by what it tells the provider.
    async fn kept(&self, parts: &[ContentId]) -> Vec<ContentId> {
        let mut conn = self.site.pool.acquire().await.expect("a connection");
        let clock = UnixTime::from_secs(START);
        let kept = ws_media::renewed_objects(&mut conn, PROVIDER, clock, parts);
        kept.await.expect("an answer")
    }
}

#[sqlx::test(migrations = false)]
async fn the_hub_keeps_the_last_backup_of_a_device_and_the_parts_it_names(pool: PgPool) {
    let world = World::start(pool).await;
    let [first, second, never] = [
        world.part(1).await,
        world.part(2).await,
        world.part(3).await,
    ];
    let put = world.put(PHONE, 7, &[first, second]).await;
    assert_eq!(put.assert_status(StatusCode::OK)["written_at"], START);

    // Sealed to another key, it is the same backup.
    let path = format!("/media/backups/{}", PHONE.repeat(32));
    let body = |at: u64| json!({"index": b64(&index(6)), "written_at": at});
    let sealed = world.send(PHONE, "PUT", &path, &body(START)).await;
    sealed.assert_status(StatusCode::NO_CONTENT);
    assert_eq!(world.list().await, [(PHONE.into(), START, "06".into())]);
    // An index from before the last one does not take its place.
    let stale = world.send(PHONE, "PUT", &path, &body(START - 1)).await;
    stale.assert_refused(StatusCode::NOT_FOUND, "backup_not_found");

    // Nobody named the third, and the lease of the others goes on.
    let at = due(START);
    world.site.set_clock(at).await;
    let report = world.site.renew().await;
    assert_eq!((report.renewed, report.stopped), (2, 1));
    assert_eq!(world.kept(&[first, second, never]).await, [first, second]);
    let until = Some(at + ATTACHMENT_LEASE_SECS);
    assert_eq!(world.site.storage.retain_until(first), until);

    // A backup that names a part the hub does not keep changes nothing.
    let refused = world.put(PHONE, 8, &[second, never]).await;
    refused.assert_refused_objects(StatusCode::CONFLICT, "objects_missing", &[never]);
    assert_eq!(world.list().await, [(PHONE.into(), START, "06".into())]);

    let put = world.put(PHONE, 8, &[second]).await;
    put.assert_status(StatusCode::OK);
    assert_eq!(world.list().await, [(PHONE.into(), at, "08".into())]);
    assert_eq!(world.kept(&[first, second]).await, [second]);
}

#[sqlx::test(migrations = false)]
async fn only_the_account_reads_a_backup(pool: PgPool) {
    let world = World::start(pool).await;
    let sealed = index(7);
    let body = json!({"index": b64(&sealed), "parts": []});
    let put = world.send(PHONE, "PUT", "/media/backups", &body).await;
    put.assert_status(StatusCode::OK);
    let path = format!("/media/backups/{}", PHONE.repeat(32));
    let read = world.send(TABLET, "GET", &path, &Value::Null).await;
    let read = read.assert_status(StatusCode::OK);
    let provider = hex(PROVIDER.as_bytes());
    let index = json!({"index": b64(&sealed), "written_at": START, "provider_id": provider});
    assert_eq!(read, &index);
    let stranger = world.site.call("GET", &path, Some(account(2))).await;
    stranger.assert_refused(StatusCode::NOT_FOUND, "backup_not_found");
    let list = world
        .site
        .call("GET", "/media/backups", Some(account(2)))
        .await;
    assert_eq!(list.assert_status(StatusCode::OK), &json!({"backups": []}));

    let version_2 = [&sealed[..4], &[2], &sealed[5..]].concat();
    let body = json!({"index": b64(&version_2), "parts": []});
    let refused = world.send(PHONE, "PUT", "/media/backups", &body).await;
    refused.assert_refused(StatusCode::BAD_REQUEST, "unknown_version");
}

#[sqlx::test(migrations = false)]
async fn a_part_stays_while_the_backup_of_any_device_names_it(pool: PgPool) {
    let world = World::start(pool).await;
    let [shared, old, new] = [
        world.part(1).await,
        world.part(2).await,
        world.part(3).await,
    ];
    let put = world.put(PHONE, 7, &[shared, old]).await;
    put.assert_status(StatusCode::OK);
    let put = world.put(TABLET, 8, &[shared, new]).await;
    put.assert_status(StatusCode::OK);
    assert_eq!(world.list().await.len(), 2);
    // Again, it changes nothing.
    for _ in 0..2 {
        world.delete(PHONE).await;
        assert_eq!(world.list().await, [(TABLET.into(), START, "08".into())]);
        assert_eq!(world.kept(&[shared, old, new]).await, [shared, new]);
    }
    world.delete(TABLET).await;
    assert_eq!(world.kept(&[shared, old, new]).await, []);
    // The part is granted again, and the next backup can name it.
    world.part(1).await;
    let put = world.put(PHONE, 7, &[shared]).await;
    put.assert_status(StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn the_export_has_the_backups_and_the_deletion_of_the_account_ends_them(pool: PgPool) {
    let world = World::start(pool.clone()).await;
    let part = world.part(1).await;
    for device in [PHONE, TABLET] {
        let put = world.put(device, 7, &[part]).await;
        put.assert_status(StatusCode::OK);
    }
    let exported = world.site.export(account(1)).await;
    let [first, .., record] = &exported[..] else {
        panic!("three records")
    };
    assert_eq!((&first["kind"], exported.len()), (&json!("backup"), 3));
    assert_eq!(first["data"]["device_key_id"], json!(PHONE.repeat(32)));
    assert_eq!(first["data"]["written_at"], START);
    assert_eq!(record["kind"], "backup_part");
    assert_eq!(record["data"]["content_id"], part.to_text());

    world.site.delete_account(account(1)).await;
    world.site.run_outbox().await;
    for table in ["backups", "backup_parts", "attachments"] {
        let left = format!("SELECT count(*) FROM media.{table}");
        let left: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(left))
            .fetch_one(&pool)
            .await
            .expect("a count");
        assert_eq!(left, 0, "{table}");
    }
}

#[sqlx::test(migrations = false)]
async fn parts_and_backups_have_limits_of_their_own(pool: PgPool) {
    let world = World::start(pool.clone()).await;
    let part = ContentId::of(b"one");
    let most = u64::try_from(MAX_BACKUP_PART_SIZE).expect("a size");
    let too_large = world.ask(part, most + 1).await;
    too_large.assert_refused(StatusCode::BAD_REQUEST, "over_limit");
    world.ask(part, most).await.assert_status(StatusCode::OK);

    let fill = "INSERT INTO media.attachments (account, content_id, size, granted_at,
                    retain_until, next_attempt_at)
                SELECT account, '\\x01' || sha256(n::text::bytea), 100, $1, $1 + 9, $1 + 9
                FROM media.attachments, generate_series(1, $2) AS n";
    let start = i64::try_from(START).expect("a time");
    // More than the attachments a day, which these are not.
    let fill = sqlx::query(fill).bind(start).bind(498);
    fill.execute(&pool).await.expect("498 more");
    let last = world.ask(ContentId::of(b"two"), 100).await;
    last.assert_status(StatusCode::OK);
    let refused = world.ask(ContentId::of(b"three"), 100).await;
    refused.assert_refused(StatusCode::TOO_MANY_REQUESTS, "rate_limited");

    let fill = "INSERT INTO media.backups SELECT $1, sha256(n::text::bytea), '\\x00', $2
                FROM generate_series(1, 20) AS n";
    let fill = sqlx::query(fill)
        .bind(&account(1).as_bytes()[..])
        .bind(start);
    fill.execute(&pool).await.expect("20 devices");
    let refused = world.put(PHONE, 7, &[]).await;
    refused.assert_refused(StatusCode::BAD_REQUEST, "over_limit");
}

/// The hub deletes the backups of the devices that a way back ended. One that is
/// still on its way must not come after that.
#[sqlx::test(migrations = false)]
async fn a_device_that_ended_meanwhile_brings_no_backup(pool: PgPool) {
    let world = World::start(pool).await;
    let phone = KeyId::from_bytes([0x5a; 32]);
    world.site.revoke(phone).await;
    let late = world.put(PHONE, 7, &[]).await;
    late.assert_refused(StatusCode::FORBIDDEN, "wrong_signer");
    assert_eq!(world.list().await, []);
}

/// The renewal saw no backup that names the part, and one names it before the
/// renewal ends the part.
#[sqlx::test(migrations = false)]
async fn a_renewal_does_not_end_a_part_that_a_backup_under_way_names(pool: PgPool) {
    let world = World::start(pool.clone()).await;
    let part = world.part(1).await;
    world.site.set_clock(due(START)).await;
    // The hub clock is stored, so neither waits for the other's reading.
    let put = world.put(TABLET, 8, &[]).await;
    put.assert_status(StatusCode::OK);
    // Keeps the backup from ending: another one of the same device.
    let mut other = pool.begin().await.expect("a transaction");
    sqlx::query("INSERT INTO media.backups VALUES ($1, $2, '\\x00', 1)")
        .bind(&account(1).as_bytes()[..])
        .bind(&REQUEST_KEY_ID[..])
        .execute(&mut *other)
        .await
        .expect("a row");
    let backup = tokio::spawn({
        let world = world.clone();
        async move { world.put(PHONE, 7, &[part]).await }
    });
    world.site.wait_for_lock_waiters(1).await;
    let renewal = tokio::spawn({
        let site = world.site.clone();
        async move { site.renew().await }
    });
    world.site.wait_for_lock_waiters(2).await;
    other.rollback().await.expect("a rollback");
    let backup = backup.await.expect("a backup");
    backup.assert_status(StatusCode::OK);
    assert_eq!(renewal.await.expect("a renewal").stopped, 0);
    assert_eq!(world.kept(&[part]).await, [part]);
}
