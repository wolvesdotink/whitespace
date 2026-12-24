//! The smaller versions of a photo, which the hub makes itself.

use ws_imaging::{MediaProcessor, RustProcessor};
use ws_media::make_next_photo_versions;

use super::*;

/// A photo of 800 by 600 pixels, which gets one smaller version.
fn photo(seed: u8) -> Vec<u8> {
    let grain = |at: u32| (at.wrapping_mul(2_654_435_761) >> 27) as u8;
    let pixels: Vec<u8> = (0..800 * 600).map(|at| grain(at) + seed).collect();
    let mut bytes = Vec::new();
    jpeg_encoder::Encoder::new(&mut bytes, 90)
        .encode(&pixels, 800, 600, jpeg_encoder::ColorType::Luma)
        .unwrap();
    bytes
}

async fn start(pool: PgPool, max_stored_bytes: u64) -> (World, Creator) {
    let limits = Limits {
        max_stored_bytes,
        ..WORLD_LIMITS
    };
    let world = World::open(pool, limits, true).await;
    let quill = world.site.creator(account(1), 1).await;
    (world, quill)
}

impl World {
    /// Registers a manifest of the photo `bytes`, for a story if it `ends`.
    async fn photo(&self, creator: &Creator, bytes: &[u8], ends: Option<u64>) -> Vec<u8> {
        self.upload(creator, bytes).await;
        let photo = original(bytes, MediaType::Jpeg);
        let envelope = creator.manifest_with(&[photo], START, ends);
        let registered = self.site.register(creator, &envelope).await;
        assert!(registered.status.is_success(), "{}", registered.body);
        envelope
    }

    /// Has a post show the photos of `envelope`, and asks for them at once.
    async fn show(&self, envelope: &[u8]) {
        let id = ContentId::of(envelope);
        self.site.name_manifest(&id, true).await;
        self.sql("UPDATE media.photo_jobs SET free_at = now()")
            .await;
    }

    /// Runs the jobs of all photos that are due, and says how many wait.
    async fn make_versions(&self) -> i64 {
        while make_next_photo_versions(&self.site.state).await.unwrap() {}
        self.count("SELECT count(*) FROM media.photo_jobs").await
    }

    /// What the posts module gets of the manifest `id`.
    async fn image_versions(&self, id: ContentId) -> Vec<(ContentId, Vec<u8>)> {
        let mut conn = self.pool.acquire().await.unwrap();
        MediaRecords.image_versions(&mut conn, &[id]).await.unwrap()
    }

    async fn has_versions(&self, envelope: &[u8]) -> bool {
        let read = self.site.read(&manifest_id(envelope)).await;
        let read = read.assert_status(StatusCode::OK);
        read.get("derivations").is_some()
    }
}

/// The versions come once a post shows the photo, state their pixels under the
/// hub's signature, and count for the account.
#[sqlx::test(migrations = false)]
async fn a_posted_photo_gets_its_smaller_versions(pool: PgPool) {
    let (world, quill) = start(pool, 10_000_000).await;
    let bytes = photo(0);
    let envelope = world.photo(&quill, &bytes, None).await;
    assert_eq!(world.make_versions().await, 1, "no post shows it yet");
    assert!(!world.has_versions(&envelope).await);

    world.show(&envelope).await;
    assert_eq!(world.make_versions().await, 0);
    let objects = world.derived(&quill, &envelope).await;
    let sizes = objects
        .iter()
        .map(|o| o.pixel_size().unwrap().map(u16::from));
    assert_eq!(sizes.collect::<Vec<_>>(), [[720, 540]]);
    let version = bytes_of(&world.provider, objects[0].id()).await;
    assert_eq!(ContentId::of(&version), objects[0].id());
    let paid = (bytes.len() + version.len()) as u64;
    assert_eq!(world.usage(quill.account).await.stored_bytes, paid);
}

/// The posts module gets the versions for its lists, and not among what plays.
/// One that nobody can fetch takes the derivation with it.
#[sqlx::test(migrations = false)]
async fn versions_are_served_while_every_one_is_there(pool: PgPool) {
    let (world, quill) = start(pool, 10_000_000).await;
    let envelope = world.photo(&quill, &photo(0), None).await;
    world.show(&envelope).await;
    assert_eq!(world.make_versions().await, 0);
    let id = ContentId::of(&envelope);
    let derivation = world.derivation(&envelope).await;
    let signed = unb64(derivation["derivation"].as_str().unwrap());
    assert_eq!(world.image_versions(id).await, [(id, signed.clone())]);
    let plays = MediaRecords.derivations(&world.site.state, id).await;
    assert!(plays.unwrap().is_empty());

    world
        .sql("UPDATE media.manifest_objects SET lost_at = 1 WHERE source IS NOT NULL")
        .await;
    assert_eq!(world.image_versions(id).await, []);
    world
        .sql("UPDATE media.manifest_objects SET lost_at = NULL")
        .await;
    assert_eq!(world.image_versions(id).await, [(id, signed)]);
    let original = "INSERT INTO media.delisted (content_id)
                    SELECT content_id FROM media.manifest_objects WHERE source IS NULL";
    world.sql(original).await;
    assert_eq!(world.image_versions(id).await, []);
}

/// The versions would fit, but not leave a tenth of the account's room free.
#[sqlx::test(migrations = false)]
async fn versions_never_take_the_last_room_of_an_account(pool: PgPool) {
    let bytes = photo(0);
    let versions = RustProcessor::default().renditions(&bytes).unwrap();
    let fits = bytes.len() + versions[0].bytes.len();
    let (world, quill) = start(pool, fits as u64).await;
    let envelope = world.photo(&quill, &bytes, None).await;
    world.show(&envelope).await;
    assert_eq!(world.make_versions().await, 0);
    assert!(!world.has_versions(&envelope).await);
}

/// The migration finds the photos of posts that were out before it, and leaves
/// out stories, which show the original for their one day.
#[sqlx::test(migrations = false)]
async fn a_photo_posted_before_gets_its_versions_too(pool: PgPool) {
    const MIGRATION: &str = include_str!("../../migrations/0019_photo_jobs.sql");
    let (world, quill) = start(pool, 10_000_000).await;
    let post = world.photo(&quill, &photo(0), None).await;
    world.photo(&quill, &photo(1), Some(START + 3600)).await;
    let queued = "SELECT count(*) FROM media.photo_jobs";
    assert_eq!(world.count(queued).await, 1, "a story waits for none");
    // As after a removal of the story that was taken back.
    world.sql("UPDATE media.leases SET renew = true").await;
    let again = format!("SET LOCAL search_path TO media; DROP TABLE photo_jobs; {MIGRATION}");
    let mut tx = world.pool.begin().await.unwrap();
    let again = sqlx::raw_sql(sqlx::AssertSqlSafe(again));
    again.execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(world.count(queued).await, 1, "nor does an old one");
    world.show(&post).await;

    // A new photo goes before those that wait since long.
    world
        .sql("UPDATE media.photo_jobs SET free_at = now() - interval '1 day'")
        .await;
    let new = world.photo(&quill, &photo(2), None).await;
    let id = ContentId::of(&new);
    world.site.name_manifest(&id, true).await;
    assert!(make_next_photo_versions(&world.site.state).await.unwrap());
    assert!(world.has_versions(&new).await && !world.has_versions(&post).await);

    assert_eq!(world.make_versions().await, 0);
    assert!(world.has_versions(&post).await);
}

/// Bytes that end the process each time do not end the hub again and again.
#[sqlx::test(migrations = false)]
async fn a_photo_that_took_three_jobs_with_it_is_given_up(pool: PgPool) {
    let (world, quill) = start(pool, 10_000_000).await;
    let envelope = world.photo(&quill, &photo(0), None).await;
    world.show(&envelope).await;
    world.sql("UPDATE media.photo_jobs SET tries = 3").await;
    assert_eq!(world.make_versions().await, 0);
    assert!(!world.has_versions(&envelope).await);
}
