//! Fills a hub that nobody uses with people.

use std::sync::Arc;

use sqlx::PgPool;
use ws_crypto::SignatureAlgorithm;
use ws_protocol::KeyId;
use ws_protocol::identity::DeviceCertificate;

use crate::Fault;
use crate::hub::{Hub, now};
use crate::person::{Person, World};

const PEOPLE_SQL: &str = "WITH new AS (
        SELECT * FROM unnest($1::int[], $2::bytea[], $3::bytea[], $4::bytea[], $5::bytea[],
            $6::bytea[]) AS t (n, account, root_key, key_id, device_key, certificate)
    ), ids AS (
        INSERT INTO identity.account_ids (account, issued_at) SELECT account, $7 FROM new
    ), accounts AS (
        INSERT INTO identity.accounts (account, root_key, recorded_at, creation_key_id)
        SELECT account, root_key, $7, key_id FROM new
    ), keys AS (
        INSERT INTO identity.device_keys (key_id, account, device_key, certificate, recorded_at)
        SELECT key_id, account, device_key, certificate, $7 FROM new
    ) INSERT INTO ws_load.people SELECT n, account, key_id FROM new";

/// Fills `hub`, whose database is `pool`, with `accounts` people, at least ten,
/// and what they did in the last 100 days; `video` stands in for each of their
/// videos.
///
/// A `thin` fill holds zeros in place of the signatures of posts, comments
/// and stories, which the hub does not check again. It takes a fifth of the
/// space and has the same plans, but reads less than a real one.
///
/// # Errors
///
/// If the database holds an account already or is not the one of `hub`, so
/// no hub that people use is filled, or if the hub refuses what the template
/// account publishes.
pub async fn fill(
    pool: &PgPool,
    hub: &Arc<Hub>,
    accounts: u32,
    thin: bool,
    video: &[u8],
) -> Result<(), Fault> {
    let used = sqlx::query_scalar("SELECT EXISTS (SELECT FROM identity.accounts)");
    if used.fetch_one(pool).await? {
        return Err("this hub has accounts: fill only a new one".into());
    }
    // Nothing is published yet, and an id that nobody signs up with lapses.
    let (template, root) = Person::reserve(hub, 0).await?;
    let here = "SELECT EXISTS (SELECT FROM identity.account_ids WHERE account = $1)";
    let here = sqlx::query_scalar(here).bind(&template.account.as_bytes()[..]);
    if !here.fetch_one(pool).await? {
        return Err("DATABASE_URL is not the database of the hub at WS_LOAD_HUB".into());
    }
    // `fill.sql` counts on this order.
    let mut template = template.enrol(&root).await?;
    let text = template.post_text(1).await?;
    template.post_text(6).await?;
    template.post_text(30).await?;
    for _ in 0..8 {
        template.post_photo().await?;
    }
    template.post_video(video).await?;
    template.comment(&text).await?;
    template.story().await?;

    let seed = ws_crypto::random_bytes::<32>()?.to_vec();
    let world = World {
        accounts,
        seed,
        video: Default::default(),
    };
    let mut tx = pool.begin().await?;
    sqlx::raw_sql(
        "CREATE SCHEMA ws_load;
         CREATE TABLE ws_load.world (accounts integer, seed bytea, video text, thin boolean);
         CREATE TABLE ws_load.people (n integer PRIMARY KEY, account bytea, key_id bytea)",
    )
    .execute(&mut *tx)
    .await?;
    let row = sqlx::query("INSERT INTO ws_load.world VALUES ($1, $2, '', $3)");
    let row = row.bind(accounts.cast_signed()).bind(&world.seed);
    row.bind(thin).execute(&mut *tx).await?;
    let at = now();
    for some in (0..accounts).collect::<Vec<_>>().chunks(1000) {
        let mut columns: [Vec<Vec<u8>>; 5] = Default::default();
        for &index in some {
            let root = world.key(SignatureAlgorithm::MlDsa87, index);
            let device = world.key(SignatureAlgorithm::MlDsa65, index);
            let (account, key) = (world.account(index), device.verifying_key());
            let certificate = DeviceCertificate::new(account, key, at)?.sign(&root)?;
            let row = [
                account.as_bytes().to_vec(),
                root.verifying_key().as_bytes().to_vec(),
                KeyId::of(key).as_bytes().to_vec(),
                key.as_bytes().to_vec(),
                certificate.as_bytes().to_vec(),
            ];
            columns
                .iter_mut()
                .zip(row)
                .for_each(|(column, value)| column.push(value));
        }
        let indexes: Vec<i32> = some.iter().map(|index| index.cast_signed()).collect();
        let people = sqlx::query(PEOPLE_SQL).bind(indexes);
        let people = columns
            .into_iter()
            .fold(people, |people, column| people.bind(column));
        people
            .bind(at.as_secs().cast_signed())
            .execute(&mut *tx)
            .await?;
    }
    sqlx::raw_sql(include_str!("fill.sql"))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    // As on a server that ran for long: the planner knows the tables.
    sqlx::raw_sql("VACUUM ANALYZE").execute(pool).await?;
    Ok(())
}

impl World {
    /// What `fill` wrote into `pool`.
    pub(crate) async fn load(pool: &PgPool) -> Result<Self, Fault> {
        let world = sqlx::query_as("SELECT accounts, seed, video FROM ws_load.world");
        let world: Result<(i32, _, String), _> = world.fetch_one(pool).await;
        let (accounts, seed, video) = world.map_err(|fault| format!("fill first: {fault}"))?;
        let pieces: Vec<String> = sqlx::query_scalar(
            "SELECT encode(content_id, 'hex') FROM posts.posts JOIN media.manifest_objects
                 USING (manifest_id) WHERE post_id = decode($1, 'hex') AND source IS NOT NULL
             ORDER BY position",
        )
        .bind(&video)
        .fetch_all(pool)
        .await?;
        Ok(Self {
            accounts: accounts.cast_unsigned(),
            seed,
            video: (video, pieces),
        })
    }
}
