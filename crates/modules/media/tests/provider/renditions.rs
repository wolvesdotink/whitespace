//! The smaller versions of a video, with a stand-in on 127.0.0.1 for the
//! service that makes them. Its answers come from the files in `fixtures`.

use std::collections::BTreeMap;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use ws_core::AppState;
use ws_media::{Transcoders, convert_next_video};
use ws_transcode_http::{Frame, Job};

use super::*;

/// The videos of `fixtures`, the largest first.
const POSTED: [&str; 4] = ["posted", "large", "middle", "small"];

/// Long enough for every lease and hold to end.
const LATER: u64 = TERM + UPLOAD_HOLD_SECS;

pub(super) fn video(name: &str) -> Vec<u8> {
    clean_copy(&format!("../../../modules/media/tests/fixtures/{name}.mp4"))
}

/// What the service should make of the video `name`.
pub(super) fn smaller(name: &str) -> Vec<Vec<u8>> {
    let rest = POSTED.iter().skip_while(|other| **other != name).skip(1);
    rest.map(|name| video(name)).collect()
}

/// The pictures of `file` under the size and the decoder settings of `other`,
/// which has the same boxes.
fn disguised(file: &[u8], other: &[u8]) -> Vec<u8> {
    let mut file = file.to_vec();
    for kind in [b"tkhd", b"avc1"] {
        let boxed = |file: &[u8]| {
            // After the brands of the file, one of which is avc1 as well.
            let mut at = 40..file.len() - 4;
            let at = at.find(|at| file[*at..].starts_with(kind)).unwrap();
            let size = u32::from_be_bytes(file[at - 4..at].try_into().unwrap());
            at..at - 4 + size as usize
        };
        let (to, from) = (boxed(&file), boxed(other));
        file[to].copy_from_slice(&other[from]);
    }
    file
}

pub(super) struct Service {
    listener: TcpListener,
    pub(super) servers: Transcoders,
    /// The app of the world that knows this service.
    pub(super) state: AppState,
}

/// A task of the hub that has a video converted. It answers whether a server
/// worked.
type Worked = JoinHandle<bool>;

impl Service {
    pub(super) async fn new(world: &World) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let servers = Transcoders::new([address.as_str()]).unwrap();
        let state = world.site.state.clone().with_extension(servers.clone());
        Self {
            listener,
            servers,
            state,
        }
    }

    /// Starts the next job, which the service hears of and has not taken.
    async fn asked(&self) -> (Worked, Job, TcpStream) {
        let state = self.state.clone();
        let worked = tokio::spawn(async move { convert_next_video(&state).await.unwrap() });
        let connection = tokio::time::timeout(WAIT_LIMIT, self.listener.accept()).await;
        let mut connection = connection.expect("no job came").unwrap().0;
        let [mut head, mut line] = [Vec::new(), Vec::new()];
        for (part, end) in [(&mut head, "\r\n\r\n"), (&mut line, "\n")] {
            while !part.ends_with(end.as_bytes()) {
                part.push(connection.read_u8().await.unwrap());
            }
        }
        (worked, Job::from_line(&line).unwrap(), connection)
    }

    /// Starts the next job and takes it, with its video.
    async fn take(&self) -> (Worked, Job, Vec<u8>, TcpStream) {
        let (worked, job, mut connection) = self.asked().await;
        let yes = b"HTTP/1.1 200 OK\r\n\r\n";
        connection.write_all(yes).await.unwrap();
        let mut video = vec![0; job.size as usize];
        connection.read_exact(&mut video).await.unwrap();
        (worked, job, video, connection)
    }

    /// Does the whole next job.
    pub(super) async fn convert(&self, files: &[Vec<u8>]) {
        let (worked, .., connection) = self.take().await;
        answer(connection, files).await;
        assert!(worked.await.unwrap());
    }
}

async fn answer(mut connection: TcpStream, files: &[Vec<u8>]) {
    for (number, file) in (0..).zip(files) {
        let size = file.len() as u32;
        let head = Frame::Rendition { number, size }.head();
        connection.write_all(&head).await.unwrap();
        connection.write_all(file).await.unwrap();
    }
    connection.write_all(&Frame::Done.head()).await.unwrap();
}

/// A world with its service, and an account.
pub(super) async fn start(pool: PgPool, max_stored_bytes: u64) -> (World, Service, Creator) {
    let limits = Limits {
        max_stored_bytes,
        ..WORLD_LIMITS
    };
    let world = World::open(pool, limits, true).await;
    let service = Service::new(&world).await;
    let quill = world.site.creator(account(1), 1).await;
    (world, service, quill)
}

pub(super) const ROOM: u64 = WORLD_LIMITS.max_stored_bytes;

impl World {
    /// Registers a manifest of `bytes` at the time `at`, and a post names it.
    pub(super) async fn post(&self, creator: &Creator, bytes: &[u8], at: u64) -> Vec<u8> {
        self.upload(creator, bytes).await;
        let envelope = creator.manifest_with(&[original(bytes, MediaType::Mp4)], at, None);
        let id = ContentId::of(&envelope);
        self.site.post_naming(&envelope, &id).await;
        if self.site.register(creator, &envelope).await.status == StatusCode::CONFLICT {
            assert!(self.scan().await);
            let registered = self.site.register(creator, &envelope).await;
            assert!(registered.status.is_success(), "{}", registered.body);
        }
        envelope
    }

    /// Deletes that post, and so its manifest.
    async fn unpost(&self, creator: &Creator, envelope: &[u8]) {
        let id = ContentId::of(envelope);
        self.site.name_manifest(&id, false).await;
        self.site.release(creator.account, &id).await;
    }

    /// The sizes a player can choose from in the derivation of `envelope`.
    pub(super) async fn sizes(&self, creator: &Creator, envelope: &[u8]) -> Vec<String> {
        let objects = self.derived(creator, envelope).await;
        let start = bytes_of(&self.provider, objects.last().unwrap().id()).await;
        let start = String::from_utf8(start).unwrap();
        let sizes = start.split("RESOLUTION=").skip(1);
        sizes
            .map(|rest| rest.split(',').next().unwrap().to_owned())
            .collect()
    }

    /// The state of each job, and how many tries it had.
    pub(super) async fn jobs(&self) -> Vec<(String, i32)> {
        let jobs = "SELECT state, tries FROM media.renditions ORDER BY state";
        sqlx::query_as(jobs).fetch_all(&self.pool).await.unwrap()
    }
}

const ALL: [&str; 4] = ["1280x720", "854x480", "640x360", "1920x1080"];
const ALONE: [&str; 1] = ["1920x1080"];

/// The whole way: the service hears what to make and nothing about whose it
/// is, a player finds every version, the account pays
/// for them, and whoever posts the same video later gets them at once.
#[sqlx::test(migrations = false)]
async fn a_posted_video_gets_its_smaller_versions(pool: PgPool) {
    let (world, service, quill) = start(pool, ROOM).await;
    let bytes = video("posted");
    let envelope = world.post(&quill, &bytes, START).await;
    assert_eq!(world.sizes(&quill, &envelope).await, ALONE);
    let before = world.derived(&quill, &envelope).await;

    let (worked, job, sent, connection) = service.take().await;
    let asked = job.renditions.iter();
    let asked: Vec<_> = asked.map(|a| format!("{}x{}", a.width, a.height)).collect();
    assert_eq!(
        (&asked[..], &job.cuts[..]),
        (&ALL.map(String::from)[..3], &[6_000_000][..])
    );
    assert!(sent == bytes);
    answer(connection, &smaller("posted")).await;
    assert!(worked.await.unwrap());

    assert_eq!(world.sizes(&quill, &envelope).await, ALL);
    let objects = world.derived(&quill, &envelope).await;
    let stored = before.iter().chain(&objects);
    let stored: BTreeMap<_, _> = stored.map(|o| (o.id().to_text(), o.size())).collect();
    let paid = stored.values().sum::<u64>() + bytes.len() as u64;
    assert_eq!(world.usage(quill.account).await.stored_bytes, paid);
    let mut events = world.site.all_events().await.into_iter();
    let (_, event) = events.find(|(topic, _)| topic == "usage.recorded").unwrap();
    assert_eq!(event["entries"][0]["account"], id(quill.account));
    for whose in ["entries", "platform"] {
        assert_eq!(event[whose][0]["kind"], "transcode_milliseconds");
    }

    // What an older recipe made is as good.
    let older = "UPDATE media.renditions SET recipe = 'h264 r1'";
    world.sql(older).await;
    // After a recipe was taken back and came again, two of them are finished.
    let second = "INSERT INTO media.renditions (original, recipe, state, tries, free_at,
                  object_ids, object_sizes, object_roles)
                  SELECT original, 'h264 r0', state, tries, free_at,
                  object_ids, object_sizes, object_roles FROM media.renditions";
    world.sql(second).await;
    let wren = world.site.creator(account(2), 2).await;
    let theirs = world.post(&wren, &bytes, START).await;
    assert_eq!(world.derived(&wren, &theirs).await, objects);
    let more = convert_next_video(&service.state).await.unwrap();
    assert!(!more, "nothing is left to do");
    // The provider lost one of them: the original plays, and the job runs again.
    world
        .sql("UPDATE media.renditions SET object_ids[1] = set_byte(object_ids[1], 9, 0)")
        .await;
    let ivy = world.site.creator(account(3), 3).await;
    let third = world.post(&ivy, &bytes, START).await;
    assert_eq!(world.sizes(&ivy, &third).await, ALONE);
    service.convert(&smaller("posted")).await;
    assert_eq!(world.sizes(&ivy, &third).await, ALL);
}

/// With no service, with one that is away or refuses, and with one that sends
/// anything but what was asked for, the post keeps what it was published with.
/// What no server worked on is no try.
#[sqlx::test(migrations = false)]
async fn a_video_stays_as_it_is_until_a_whole_answer_passed(pool: PgPool) {
    let (world, service, quill) = start(pool, ROOM).await;
    let envelope = world.post(&quill, &video("posted"), START).await;
    let (first, files) = (world.derivation(&envelope).await, world.stored_files());

    assert!(!convert_next_video(&world.site.state).await.unwrap());
    assert_eq!(world.jobs().await, [], "without a service nothing waits");
    let mut away = Service::new(&world).await;
    away.listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    assert!(!convert_next_video(&away.state).await.unwrap());
    let retry = "UPDATE media.renditions SET free_at = now(), tries = 0";
    world.sql(retry).await;
    let (worked, _, mut busy) = service.asked().await;
    let no = b"HTTP/1.1 400 Bad Request\r\n\r\n";
    busy.write_all(no).await.unwrap();
    drop(busy);
    assert!(!worked.await.unwrap());
    assert_eq!(world.jobs().await, [("working".to_owned(), 0)]);

    let good = smaller("posted");
    let with = |n: usize, file: Vec<u8>| {
        let mut files = good.clone();
        files[n] = file;
        files
    };
    let cases = [
        ("nothing", vec![]),
        ("one is missing", good[..2].to_vec()),
        ("in another order", good.iter().rev().cloned().collect()),
        ("no video", vec![b"<html>".to_vec(), vec![0; 5000], vec![]]),
        ("another video", with(2, clean_copy("good.mp4"))),
        ("cut off", with(0, good[0][..good[0].len() - 100].to_vec())),
        ("more than pictures", with(1, recording("with_udta.mp4"))),
    ];
    for (label, answer) in cases {
        world.sql(retry).await;
        service.convert(&answer).await;
        assert_eq!(world.jobs().await, [("working".to_owned(), 1)], "{label}");
        assert_eq!(world.derivation(&envelope).await, first, "{label}");
    }
    // Nothing is stored before all of it passed.
    assert_eq!(world.stored_files(), files);
}

/// Two versions with the same pictures: the later one goes, and before the
/// original any other. A derivation names an object once.
#[sqlx::test(migrations = false)]
async fn a_version_that_repeats_a_segment_is_left_out(pool: PgPool) {
    let (world, service, quill) = start(pool, ROOM).await;
    let [large, middle, small] = ["large", "middle", "small"].map(video);
    let envelope = world.post(&quill, &large, START).await;
    let repeated = [
        (
            [middle.clone(), disguised(&middle, &small)],
            ["854x480", "1280x720"],
        ),
        ([disguised(&large, &middle), small], ["640x360", "1280x720"]),
    ];
    for (answer, left) in repeated {
        service.convert(&answer).await;
        assert_eq!(world.sizes(&quill, &envelope).await, left);
        world.sql("DELETE FROM media.renditions").await;
        world
            .sql("UPDATE media.manifest_objects SET derivation = NULL")
            .await;
    }
}

/// A video ends while the service works on it, between the storing of two
/// objects, or while the hub signs. From then on nothing more is stored but the
/// object under way, and nothing of it is left: no job, no signature, and no
/// object once the leases and holds ended.
#[sqlx::test(migrations = false)]
async fn nothing_is_left_of_a_video_that_ends_during_its_job(pool: PgPool) {
    let (world, service, _) = start(pool, ROOM).await;
    let (mut at, mut seed) = (START, 1);
    // The delisted ones come last: nobody can post them again.
    for how in ["deleted", "erased", "delisted"] {
        for (point, name) in ["converted", "stored", "signed"].into_iter().zip(POSTED) {
            (at, seed) = (at + LATER, seed + 1);
            world.set_clock(at).await;
            let quill = world.site.creator(account(seed), seed).await;
            let envelope = world.post(&quill, &video(name), at).await;
            let id = ContentId::of(&envelope);
            let end = async {
                match how {
                    "deleted" => world.unpost(&quill, &envelope).await,
                    "erased" => world.site.delete_account(quill.account).await,
                    _ => {
                        removal(&world, id, true).await;
                        world.site.run_outbox().await;
                    }
                }
            };
            let (worked, .., connection) = service.take().await;
            let files = smaller(name);
            let mut most = world.stored_files();
            if point == "converted" {
                end.await;
                answer(connection, &files).await;
            } else if point == "stored" {
                world.gate.stop_upload(2);
                answer(connection, &files).await;
                world.gate.reached().await;
                most = world.stored_files() + 1;
                end.await;
                world.gate.release.notify_one();
            } else {
                world.gate.arm();
                answer(connection, &files).await;
                world.gate.reached().await;
                most = world.stored_files();
                // A delisting waits for nobody, the others for the signature.
                if how == "delisted" {
                    end.await;
                    world.gate.release().await.unwrap();
                } else {
                    tokio::join!(end, async {
                        world.site.wait_for_lock_waiters(1).await;
                        world.gate.release().await.unwrap();
                    });
                }
            }
            worked.await.unwrap();
            assert!(world.stored_files() <= most, "{how} while {point}");
            world.site.run_outbox().await;
            assert_eq!(world.jobs().await, [], "{how} while {point}");
            world.pass(at + LATER - 1).await;
            world.pass(at + LATER).await;
            assert_eq!(world.stored_files(), 0, "{how} while {point}");
        }
    }
}

/// While the hub signs for one manifest, another account registers the video
/// and gets the versions too, and a moderator takes away the post of a third,
/// who gets none.
#[sqlx::test(migrations = false)]
async fn a_manifest_that_comes_or_goes_while_the_hub_signs(pool: PgPool) {
    let (world, service, quill) = start(pool, ROOM).await;
    let bytes = video("posted");
    let wren = world.site.creator(account(2), 2).await;
    let ivy = world.site.creator(account(3), 3).await;
    let first = world.post(&quill, &bytes, START).await;
    // The hub signs for them in the order in which they came.
    world.set_clock(START + 1).await;
    let taken_away = world.post(&wren, &bytes, START).await;
    world.gate.arm();
    let (worked, .., connection) = service.take().await;
    answer(connection, &smaller("posted")).await;
    world.gate.reached().await;
    let id = ContentId::of(&taken_away);
    world.site.need_manifest(&id, ManifestUse::Withheld).await;
    let late = world.post(&ivy, &bytes, START).await;
    world.gate.release().await.unwrap();
    assert!(worked.await.unwrap());
    assert_eq!(world.sizes(&quill, &first).await, ALL);
    assert_eq!(world.sizes(&wren, &taken_away).await, ALONE);
    assert_eq!(world.sizes(&ivy, &late).await, ALL);

    // A registration that looked for the versions too early to find any takes
    // away none that a job attached before it goes on.
    let objects = world.derived(&quill, &first).await;
    world.sql("DELETE FROM media.renditions").await;
    let again = [original(&bytes, MediaType::Mp4)];
    let again = quill.manifest_with(&again, START - 1, None);
    let mut hold = world.pool.begin().await.unwrap();
    let lock = "LOCK TABLE media.renditions IN ACCESS EXCLUSIVE MODE";
    sqlx::query(lock).execute(&mut *hold).await.unwrap();
    let job = async {
        world.site.wait_for_lock_waiters(1).await;
        let (id, source) = (ContentId::of(&again), ContentId::of(&bytes));
        let attached = attach_derivation(&world.site.state, &id, &source, objects);
        attached.await.unwrap();
        hold.commit().await.unwrap();
    };
    tokio::join!(world.site.register(&quill, &again), job);
    assert_eq!(world.sizes(&quill, &again).await, ALL);
}

/// The storage fails for longer than a video has tries, after the service did
/// its work. The video waits after each job, and has its versions once the
/// storage is back.
#[sqlx::test(migrations = false)]
async fn a_failure_of_the_storage_is_no_try(pool: PgPool) {
    let (world, service, quill) = start(pool, ROOM).await;
    let envelope = world.post(&quill, &video("middle"), START).await;
    world.gate.away.store(true, Ordering::SeqCst);
    for _ in 0..4 {
        let (worked, .., connection) = service.take().await;
        answer(connection, &smaller("middle")).await;
        assert!(!worked.await.unwrap());
        assert_eq!(world.jobs().await, [("working".to_owned(), 0)]);
        let too_soon = convert_next_video(&service.state);
        let too_soon = tokio::time::timeout(WAIT_LIMIT, too_soon).await;
        assert!(!too_soon.expect("a job began at once").unwrap());
        let pause_over = "UPDATE media.renditions SET free_at = now()";
        world.sql(pause_over).await;
    }
    world.gate.away.store(false, Ordering::SeqCst);
    service.convert(&smaller("middle")).await;
    assert_eq!(world.sizes(&quill, &envelope).await.len(), 2);
}

/// The versions count to the storage of the account. One without room for all
/// of them keeps the original alone and the room it has, its job does not come
/// back, and its posts still come out, also with a video that has its versions.
#[sqlx::test(migrations = false)]
async fn a_full_account_keeps_the_original_alone(pool: PgPool) {
    let (world, service, quill) = start(pool, 60_000).await;
    let wren = world.site.creator(account(2), 2).await;
    let full = world.post(&wren, &video("posted"), START).await;
    let room = 60_000 - world.usage(wren.account).await.stored_bytes;
    world.upload(&wren, &object(1, room as usize - 3000)).await;
    let files = world.stored_files();
    service.convert(&smaller("posted")).await;
    assert_eq!(world.jobs().await, [("stopped".to_owned(), 1)]);
    assert_eq!(world.sizes(&wren, &full).await, ALONE);
    assert_eq!(world.stored_files(), files);
    world.upload(&wren, &object(2, 3000)).await;

    world.unpost(&wren, &full).await;
    let with_room = world.post(&quill, &video("posted"), START).await;
    service.convert(&smaller("posted")).await;
    assert_eq!(world.sizes(&quill, &with_room).await, ALL);
    let again = world.post(&wren, &video("posted"), START + 1).await;
    assert_eq!(world.sizes(&wren, &again).await, ALONE);
}
