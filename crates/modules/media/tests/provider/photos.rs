//! The smaller versions of a photo, which the hub makes itself.

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use ws_imaging::{ImageType, MediaProcessor, RustProcessor};
use ws_media::{AvifDecoder, AvifEncoder, HostedMedia, make_next_photo_versions};

use super::*;

/// A photo of 800 by 120 pixels, which gets one smaller version.
fn photo(seed: u8) -> Vec<u8> {
    jpeg(seed, 90, true)
}

/// Grain at a quality of 1 to 100, in shades of grey or in colour.
fn jpeg(seed: u8, quality: u8, grey: bool) -> Vec<u8> {
    let grain = |at: u32| (at.wrapping_mul(2_654_435_761) >> 27) as u8;
    let channels = if grey { 1 } else { 3 };
    let colour = match grey {
        true => jpeg_encoder::ColorType::Luma,
        false => jpeg_encoder::ColorType::Rgb,
    };
    let pixels: Vec<u8> = (0..800 * 120 * channels)
        .map(|at| grain(at) + seed)
        .collect();
    let mut bytes = Vec::new();
    jpeg_encoder::Encoder::new(&mut bytes, quality)
        .encode(&pixels, 800, 120, colour)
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
    assert_eq!(sizes.collect::<Vec<_>>(), [[720, 108]]);
    let version = bytes_of(&world.provider, objects[0].id()).await;
    assert_eq!(ContentId::of(&version), objects[0].id());
    let paid = (bytes.len() + version.len()) as u64;
    assert_eq!(world.usage(quill.account).await.stored_bytes, paid);
}

/// The versions are AVIF where a process encodes them and another one shows the
/// same picture. What either breaks off, what shows another picture, and a
/// photo in shades of grey, becomes a JPEG at once.
#[sqlx::test(migrations = false)]
async fn a_version_is_an_avif_and_a_jpeg_if_that_fails(pool: PgPool) {
    const STREAM: &[u8] = include_bytes!("../../../../ws-imaging/tests/fixtures/still-720x108.obu");
    let (mut world, quill) = start(pool, 10_000_000).await;
    let folder = TempDir::new();
    let sockets = ["avif.sock", "decoder.sock"].map(|name| folder.0.join(name));
    let [encoder, decoder] = sockets
        .each_ref()
        .map(|path| tokio::net::UnixListener::bind(path).unwrap());
    let [to_encoder, to_decoder] = sockets;
    let encoding_at = AvifEncoder::new(to_encoder, AvifDecoder::new(to_decoder));
    world.site.state = world.site.state.clone().with_extension(encoding_at);
    let encoding = tokio::spawn(async move {
        for (stream, shown) in [
            (STREAM, Some((0, 0))),
            (STREAM, Some((60, 0))),
            (STREAM, Some((0, 1))),
            (&STREAM[..200], None),
        ] {
            let (mut asked, _) = encoder.accept().await.unwrap();
            let mut picture = Vec::new();
            asked.read_to_end(&mut picture).await.unwrap();
            assert!(picture.starts_with(b"YUV4MPEG2 W720 H108 "));
            asked.write_all(stream).await.unwrap();
            drop(asked);
            let Some((swapped, missing)) = shown else {
                continue;
            };
            let (mut asked, _) = decoder.accept().await.unwrap();
            let mut came = Vec::new();
            asked.read_to_end(&mut came).await.unwrap();
            assert_eq!(came, STREAM);
            // The picture that the encoder got, with one corner in another shade.
            let mut planes = picture.split_off(picture.len() - 720 * 108 * 3 / 2);
            for row in planes.chunks_mut(720).take(12) {
                row[..12].iter_mut().for_each(|pixel| *pixel ^= swapped);
            }
            let end = planes.len() - missing;
            asked.write_all(&planes[..end]).await.unwrap();
        }
    });
    let colour = |seed| jpeg(seed, 90, false);
    for (case, bytes, expected) in [
        ("encoded", colour(0), MediaType::Avif),
        ("another picture", colour(1), MediaType::Jpeg),
        ("shown in part", colour(2), MediaType::Jpeg),
        ("broken off", colour(3), MediaType::Jpeg),
        ("grey", photo(4), MediaType::Jpeg),
    ] {
        let envelope = world.photo(&quill, &bytes, None).await;
        world.show(&envelope).await;
        assert_eq!(world.make_versions().await, 0, "{case}");
        let objects = world.derived(&quill, &envelope).await;
        assert_eq!(objects[0].media_type(), expected, "{case}");
        let version = bytes_of(&world.provider, objects[0].id()).await;
        let is_avif = version.ends_with(&STREAM[2..]) && &version[4..12] == b"ftypavif";
        assert_eq!(is_avif, expected == MediaType::Avif, "{case}");
    }
    encoding.await.unwrap();
}

/// A photo may come as AVIF where a process decodes it, which gets the stream
/// alone. It is scanned and gets smaller versions as any other. Without an
/// answer the hub takes no photo and keeps no verdict, so that the same one may
/// come again.
#[sqlx::test(migrations = false)]
async fn a_photo_that_comes_as_avif_is_decoded_elsewhere_and_scanned(pool: PgPool) {
    // What aomenc 3.13.1 says of 1440 by 180 pixels, and a picture that only
    // the stand-in can read.
    const HEADER: [u8; 9] = [0x0a, 7, 0x18, 0x69, 0xec, 0xfd, 0x9b, 0x42, 0x10];
    let unread = [7; 20_000];
    let stream = [&HEADER[..], &[0x32, 0xa0, 0x9c, 1], &unread].concat();
    let bytes = ws_avif::file(&stream, 1440, 180, &[]).unwrap();

    let (mut world, quill) = start(pool, 10_000_000).await;
    let folder = TempDir::new();
    let socket = folder.0.join("decoder.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let hosted = world.site.state.extension::<HostedMedia>().unwrap();
    let hosted = hosted.clone().with_avif_decoder(AvifDecoder::new(socket));
    world.site = world.site.with(hosted);
    let decoding = tokio::spawn(async move {
        let whole = 1440 * 180 * 3 / 2;
        for answered in [whole - 1, whole, whole] {
            let (mut asked, _) = listener.accept().await.unwrap();
            let mut came = Vec::new();
            asked.read_to_end(&mut came).await.unwrap();
            assert_eq!(came, [&[0x12, 0], &stream[..]].concat());
            asked.write_all(&vec![90; answered]).await.unwrap();
        }
    });

    world.upload(&quill, &bytes).await;
    let envelope = quill.manifest_with(&[original(&bytes, MediaType::Avif)], START, None);
    let refused = world.site.register(&quill, &envelope).await;
    let objects = [ContentId::of(&bytes)];
    refused.assert_refused_objects(StatusCode::SERVICE_UNAVAILABLE, "scan_failed", &objects);
    assert_eq!(verdicts(&world.pool).await, (0, 0));
    let taken = world.site.register(&quill, &envelope).await;
    assert!(taken.status.is_success(), "{}", taken.body);

    world.show(&envelope).await;
    assert_eq!(world.make_versions().await, 0);
    let objects = world.derived(&quill, &envelope).await;
    let sizes = objects
        .iter()
        .map(|o| o.pixel_size().unwrap().map(u16::from));
    assert_eq!(sizes.collect::<Vec<_>>(), [[720, 90]]);
    // The lists of the posts module get them, and not what plays.
    assert_eq!(
        world.image_versions(ContentId::of(&envelope)).await.len(),
        1
    );
    decoding.await.unwrap();
}

/// An original already packed more tightly than a version would be gets none.
#[sqlx::test(migrations = false)]
async fn a_version_with_more_bytes_than_the_photo_is_not_made(pool: PgPool) {
    let (world, quill) = start(pool, 10_000_000).await;
    let tight = jpeg(0, 1, true);
    let envelope = world.photo(&quill, &tight, None).await;
    world.show(&envelope).await;
    assert_eq!(world.make_versions().await, 0);
    assert!(!world.has_versions(&envelope).await);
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
    let versions = RustProcessor::default()
        .renditions(&bytes, ImageType::Jpeg)
        .unwrap();
    let fits = bytes.len() + versions[0].jpeg().unwrap().bytes.len();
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
