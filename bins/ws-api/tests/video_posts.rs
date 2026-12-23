//! Posts with video and sound, as the client core makes them, on a hub with
//! every module and hosted storage: what holds for a photo holds for the file
//! and for everything the hub derived from it.

mod common;

use std::cell::RefCell;
use std::num::{NonZeroU16, NonZeroU32};

use axum::http::StatusCode;
use common::devices::{hex, now, request};
use common::reports::{Site, id, removed, text};
use common::staff::staff_reply;
use common::storage::{grant_of, publish_blocks, register_files, upload};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_ffi::{CleanFile, CopyHost, clean_sound, clean_video};
use ws_protocol::post::{AudioBlock, Block, VideoBlock};
use ws_protocol::{ContentId, MediaType};

/// The length at which [`common::images::png`] gives a photo of 4:3.
const FOUR_BY_THREE: usize = 83 + 48 * 193 + 5;

/// The files of a phone: the recording, and its clean copy.
struct Files(&'static [u8], RefCell<Vec<u8>>);

impl CopyHost for Files {
    fn source_len(&self) -> u64 {
        u64::try_from(self.0.len()).unwrap_or(0)
    }

    fn read_source(&self, offset: u64, length: u32) -> Option<Vec<u8>> {
        let start = usize::try_from(offset).ok()?;
        let end = start.checked_add(usize::try_from(length).ok()?)?;
        self.0.get(start..end).map(<[u8]>::to_vec)
    }

    fn write_copy(&self, piece: &[u8]) -> bool {
        self.1.borrow_mut().extend_from_slice(piece);
        true
    }
}

fn millis(file: &CleanFile) -> NonZeroU32 {
    let millis = u32::try_from(file.duration_millis).unwrap_or(0);
    NonZeroU32::new(millis).unwrap_or(NonZeroU32::MIN)
}

/// The clean copy of a video and its block, with `poster`.
fn video(recording: &'static [u8], poster: &[u8]) -> (Vec<u8>, Block) {
    let files = Files(recording, RefCell::default());
    let made = clean_video(&files, 600).unwrap_or_else(|err| panic!("{err:?}"));
    let size = [made.width, made.height].map(|side| {
        let side = u16::try_from(side).unwrap_or(0);
        NonZeroU16::new(side).unwrap_or(NonZeroU16::MIN)
    });
    let copy = files.1.into_inner();
    let (original, poster) = (ContentId::of(&copy), ContentId::of(poster));
    let block = VideoBlock::new(original, size, millis(&made.file), Some(poster), "Rain.");
    let block = block.unwrap_or_else(|err| panic!("{err}"));
    (copy, Block::Video(block))
}

/// The clean copy of a file of sound and its block.
fn sound(recording: &'static [u8]) -> (Vec<u8>, Block) {
    let files = Files(recording, RefCell::default());
    let made = clean_sound(&files).unwrap_or_else(|err| panic!("{err:?}"));
    let copy = files.1.into_inner();
    let block = AudioBlock::new(ContentId::of(&copy), millis(&made), "Rain");
    let block = block.unwrap_or_else(|err| panic!("{err}"));
    (copy, Block::Audio(block))
}

const ROTATED: &[u8] = include_bytes!("../../../crates/ws-video/tests/fixtures/rotated.mp4");
const GOOD: &[u8] = include_bytes!("../../../crates/ws-video/tests/fixtures/good.mp4");
const SOUND: &[u8] = include_bytes!("../../../crates/ws-video/tests/fixtures/sound.m4a");

/// A post with a video, its poster and a file of sound.
struct Published {
    post: String,
    /// The video, then the sound.
    playable: [String; 2],
    /// Every object of the manifest: the originals and all that the hub
    /// derived from them.
    objects: Vec<String>,
}

/// Publishes as the owner of `site`, with another poster for each `seed`.
async fn publish(site: &Site, recording: &'static [u8], seed: u8) -> Published {
    let (setup, author) = (&site.setup, &site.owner);
    let poster = common::images::png(FOUR_BY_THREE, seed);
    let ((film, shows), (song, plays)) = (video(recording, &poster), sound(SOUND));
    let files: [(&[u8], MediaType); 3] = [
        (&film, MediaType::Mp4),
        (&song, MediaType::AudioMp4),
        (&poster, MediaType::Png),
    ];
    for file in files {
        let (grant, _) = grant_of(setup, author, file).await;
        upload(setup, &grant, file.0).await;
    }
    let playable = [&film, &song].map(|file| ContentId::of(file).to_text());
    for (code, file) in [16, 20].iter().zip(&playable) {
        let scan = format!("/media/scans/{code}/{file}");
        assert!(setup.call(author, "PUT", &scan).await.status.is_success());
    }
    while matches!(ws_media::scan_next_video(&setup.state).await, Ok(true)) {}
    let manifest = register_files(setup, author, &files, now(), None).await;
    let post = publish_blocks(setup, author, &manifest.to_text(), vec![shows, plays]).await;
    let objects: Result<Vec<Vec<u8>>, _> = sqlx::query_scalar(
        "SELECT DISTINCT content_id FROM media.manifest_objects WHERE manifest_id = $1",
    )
    .bind(&manifest.to_bytes()[..])
    .fetch_all(setup.state.pool())
    .await;
    let objects = objects.unwrap_or_else(|err| panic!("{err}"));
    // Each of the two files has two more and two playlists at least.
    assert!(objects.len() >= 9, "{}", objects.len());
    Published {
        post,
        playable,
        objects: objects.iter().map(|id| hex(id)).collect(),
    }
}

/// How many of the objects of `post` everybody gets, or a moderator for
/// `case`.
async fn served(site: &Site, post: &Published, case: Option<&str>) -> usize {
    let by = (&site.moderator, site.moderator_id.as_str());
    let mut served = 0;
    for object in &post.objects {
        let reply = if let Some(case) = case {
            let path = format!("/moderation/cases/{case}/images/{object}");
            staff_reply(&site.setup, by, "GET", &path, None).await
        } else {
            let path = format!("/hosted-storage/v1/objects/{object}");
            site.setup.send(common::get(&path)).await
        };
        served += usize::from(reply.status == StatusCode::OK);
    }
    served
}

/// The originals that `answer` has a derivation of.
fn played(answer: &Value) -> Vec<String> {
    let derivations = answer["derivations"].as_array().into_iter().flatten();
    derivations.map(|of| text(&of["source"])).collect()
}

/// Reads `/posts/{post}` without a signature, with `pass` if given. Answers
/// the status and what the answer plays.
async fn read(site: &Site, post: &str, pass: Option<&str>) -> (u16, Vec<String>) {
    let mut asked = request("GET", &format!("/posts/{post}"), String::new(), None);
    if let Some(pass) = pass.and_then(|pass| pass.parse().ok()) {
        let headers = asked.headers_mut();
        headers.insert(ws_core::READING_PASS_HEADER, pass);
    }
    let reply = site.setup.send(asked).await;
    (reply.status.as_u16(), played(&reply.json()))
}

/// Whoever may read the post gets what plays it with it, and nobody else, and
/// it goes with the account. No list of posts carries it.
#[sqlx::test(migrations = false)]
async fn what_plays_a_post_goes_to_those_who_may_read_it(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let (setup, author, reader) = (&site.setup, &site.owner, &site.reporter);
    let made = publish(&site, ROTATED, 1).await;
    let all = (200, made.playable.to_vec());
    assert_eq!(read(&site, &made.post, None).await, all);

    let follow = format!("/social/following/{}", id(author));
    let followed = setup.call(reader, "PUT", &follow).await;
    assert_eq!(followed.status, StatusCode::CREATED);
    let of_author = format!("/posts/by-account/{}", id(author));
    for path in [&of_author, "/posts/explore", "/posts/feed"] {
        let post = site.own(reader, path).await["posts"][0].clone();
        assert_eq!(post["post_id"], json!(made.post), "{path}");
        assert!(post.get("derivations").is_none(), "{path}");
    }

    let body = json!({"readers": "signed_in"});
    let set = site.send(author, "PUT", "/identity/readers", &body);
    assert_eq!(set.await.status, StatusCode::OK);
    assert_eq!(read(&site, &made.post, None).await, (401, Vec::new()));
    let pass = text(&site.own(reader, "/identity/reading-pass").await["pass"]);
    assert_eq!(read(&site, &made.post, Some(&pass)).await, all);

    let block = format!("/social/blocks/{}", id(reader));
    assert!(setup.call(author, "PUT", &block).await.status.is_success());
    assert_eq!(site.own(reader, "/posts/feed").await["posts"], json!([]));

    site.delete_account(author).await;
    assert_eq!(read(&site, &made.post, Some(&pass)).await.0, 404);
    site.run_outbox().await;
    assert_eq!(served(&site, &made, None).await, 0);
}

/// A removal and a deletion take the video, the sound and all that the hub
/// derived from them from everybody. Moderators keep them for the case, unless
/// a removal delisted them.
#[sqlx::test(migrations = false)]
async fn a_removal_and_a_deletion_reach_all_that_plays_a_post(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let export = async || site.export(&site.owner).await;
    let case_post = async |case: &str| {
        let path = format!("/moderation/cases/{case}/post");
        site.staff("GET", &path, None).await
    };
    let (mut made, mut cases) = (Vec::new(), Vec::new());
    for (recording, seed) in [(ROTATED, 1), (GOOD, 2)] {
        let post = publish(&site, recording, seed).await;
        let named = json!({"post_id": post.post});
        let content = json!({"kind": "post", "post_id": post.post, "author": id(&site.owner)});
        let case = site.case_of(named, content).await;
        let manifest = text(&case_post(&case).await["manifest"]);
        assert!(!manifest.is_empty() && export().await.contains(&manifest));
        made.push(post);
        cases.push(case);
    }
    let all = made[0].objects.len();
    assert_eq!(served(&site, &made[0], None).await, all);

    // The sound is in both posts. The second one keeps it served.
    site.decide(&cases[0], removed()).await;
    site.run_outbox().await;
    assert!(served(&site, &made[0], None).await < all);
    assert_eq!(read(&site, &made[0].post, None).await.0, 404);
    let path = format!("/posts/{}", made[1].post);
    let deletion = site.setup.call(&site.owner, "DELETE", &path).await;
    assert_eq!(deletion.status, StatusCode::NO_CONTENT);
    site.run_outbox().await;
    for (case, made) in cases.iter().zip(&made) {
        assert_eq!(served(&site, made, None).await, 0);
        let kept = served(&site, made, Some(case)).await;
        assert_eq!(kept, made.objects.len());
        assert_eq!(played(&case_post(case).await), made.playable);
    }

    let delisting = json!({"outcome": "removed", "ground": "illegal", "delist_media": true,
                           "law": "Section 130 of the Criminal Code",
                           "explanation": "The video calls for violence."});
    site.decide(&cases[1], delisting).await;
    site.run_outbox().await;
    assert_eq!(served(&site, &made[1], Some(&cases[1])).await, 0);
    let post = case_post(&cases[1]).await;
    let gone = |at: usize| post["derivations"][at]["delisted"].as_array().map(Vec::len);
    let derived = made[1].objects.len() - 3;
    assert_eq!(gone(0).zip(gone(1)).map(|(a, b)| a + b), Some(derived));
}
