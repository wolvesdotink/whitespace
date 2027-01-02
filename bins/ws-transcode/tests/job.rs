#![allow(missing_docs, reason = "test binary, not a public API")]

use std::fs;
use std::io::{self, Cursor};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use futures_util::stream;
use ws_transcode::{End, Service};
use ws_transcode_http::{Asked, Frame, GivenUp, Job, Transcoders};
use ws_video::{Rendition, clean_copy, cuts, repackage_with};

/// Reached only if a job does not end by itself.
const LONG: Duration = Duration::from_secs(20);
const YES: &[u8] = b"HTTP/1.1 200 OK\r\n\r\n";

/// A folder for the files of a job, and one for what the script notes.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let place =
            std::env::temp_dir().join(format!("ws-transcode-{}-{name}", std::process::id()));
        fs::create_dir_all(place.join("files")).unwrap();
        fs::create_dir(place.join("notes")).unwrap();
        Self(place)
    }

    fn service(&self) -> Service {
        Service {
            folder: self.0.join("files"),
            limit: LONG,
            working: Duration::from_millis(50),
            ..Service::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/ffmpeg.sh"))
        }
    }

    fn note(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.0.join("notes").join(name)).ok()
    }

    /// Whether nothing is left of a job whose script noted a process.
    fn is_empty(&self) -> bool {
        let process = PathBuf::from("/proc").join(self.note("process").unwrap().trim());
        let started = Instant::now();
        // The kernel ends it a moment after the signal.
        while process.exists() {
            if started.elapsed() > LONG {
                return false;
            }
            thread::sleep(Duration::from_millis(5));
        }
        fs::read_dir(self.0.join("files")).unwrap().next().is_none()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

type Change = fn(&mut Job);

fn job(size: usize) -> Job {
    let asked = |height: u32| Asked {
        width: height * 2,
        height,
        crf: 23,
        max_bps: 750_000,
    };
    Job {
        size: size as u64,
        renditions: vec![asked(720), asked(360)],
        cuts: vec![6_000_000, 11_933_333],
    }
}

fn line(job: &Job) -> String {
    String::from_utf8(job.to_line().unwrap()).unwrap()
}

/// What the hub sends for this line.
fn posted(line: &str, video: &str) -> String {
    let length = line.len() + video.len();
    format!("POST /jobs HTTP/1.1\r\nhost: t\r\ncontent-length: {length}\r\n\r\n{line}{video}")
}

/// What it sends for a video as every other.
fn request(video: &str) -> String {
    posted(&line(&job(video.len())), video)
}

/// What the hub gets for a job that `service` does to its end.
async fn converted(service: Service, job: &Job, video: Vec<u8>) -> Vec<Vec<u8>> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let served = thread::spawn(move || {
        let (connection, _) = listener.accept().unwrap();
        service.run(connection.try_clone().unwrap(), connection)
    });
    let video = stream::iter([Ok(video.into())]);
    let hub = Transcoders::new([address.as_str()]).unwrap();
    let files = hub.convert(job, Duration::from_secs(20), video, || Ok(Vec::new()));
    let files = files.await.unwrap();
    assert_eq!(served.join().unwrap(), Ok(()));
    files
}

/// A script that starts a process which outlasts every test, and then goes on.
fn with_a_process(place: &Place, then: &str) -> String {
    let notes = place.0.join("notes");
    format!("sleep 60 & echo $! > {}/process; {then}", notes.display())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_hub_gets_a_clean_copy_of_each_file_ffmpeg_writes() {
    let place = Place::new("whole");
    let fixtures =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/ws-video/tests/fixtures");
    let made = ["rendition.mp4", "no_audio.mp4"].map(|name| fixtures.join(name));
    let video = format!(
        "echo \"$given\" > {}/given; cat {} > $1; cat {} > $2",
        place.0.join("notes").display(),
        made[0].display(),
        made[1].display()
    );
    let files = converted(place.service(), &job(video.len()), video.into()).await;
    let clean = made.map(|path| {
        let mut copy = Vec::new();
        clean_copy(&fs::read(path).unwrap(), 60, &mut copy).unwrap();
        copy
    });
    assert!(files == clean);

    // Nothing of the video stands in it, and nothing of the environment.
    let one = |size: &str| {
        format!(
            "-map 0:v:0 -map_metadata -1 -map_chapters -1 -c:v libx264 -preset veryfast \
             -profile:v main -pix_fmt yuv420p -threads 2 -sc_threshold 0 -g 9999 \
             -force_key_frames 0,6.000000,11.933333 \
             -vf setpts=PTS-STARTPTS,fps='min(30,source_fps)',scale={size}:reset_sar=1 \
             -crf 23 -maxrate 750000 -bufsize 1500000 -f mp4 -fd N fd:"
        )
    };
    let input = "-nostdin -v quiet -protocol_whitelist fd -ignore_editlist 1 -f mov -threads 2 \
        -c:v h264 -i fd:";
    let expected = format!("{input} {} {}\nPWD=/\n", one("1440:720"), one("720:360"));
    assert_eq!(place.note("given").unwrap(), expected);
}

#[test]
fn a_job_that_goes_wrong_ends_with_its_reason_and_leaves_nothing() {
    #[rustfmt::skip]
    let cases = [
        ("an error", "exit 1", GivenUp::Unreadable),
        ("a crash", "kill -SEGV $$", GivenUp::Unreadable),
        ("out of memory", "kill -KILL $$", GivenUp::OverLimit),
        ("a full disk", "exit 228", GivenUp::OverLimit),
        ("too large a file", "exec dd if=/dev/zero of=$1 bs=1 count=1 seek=1073741824", GivenUp::OverLimit),
        ("no end", "wait", GivenUp::OverLimit),
        ("no video", "echo words > $1", GivenUp::Unclean),
    ];
    for (label, then, why) in cases {
        let place = Place::new(&label.replace(' ', "-"));
        let video = with_a_process(&place, then);
        let mut service = place.service();
        if label == "no end" {
            service.limit = Duration::from_millis(500);
        }
        let mut answer = Vec::new();
        let ended = service.run(Cursor::new(request(&video)), &mut answer);
        assert_eq!(ended, Err(End::GivenUp(why)), "{label}");
        let frames = answer.strip_prefix(YES).unwrap();
        assert!(frames.ends_with(&Frame::GivenUp(why).head()), "{label}");
        // The hub hears in between that the job goes on.
        let works = frames.starts_with(&Frame::Working.head());
        assert!(works || label != "no end", "{label}");
        assert!(place.is_empty(), "{label}");
    }

    let place = Place::new("no-ffmpeg");
    let ffmpeg = "/no/ffmpeg".into();
    let service = Service {
        ffmpeg,
        ..place.service()
    };
    let ended = service.run(Cursor::new(request("x")), io::sink());
    assert_eq!(ended, Err(End::GivenUp(GivenUp::Fault)));
}

#[test]
fn a_job_ends_with_its_connection() {
    let place = Place::new("gone");
    let video = with_a_process(&place, "wait");
    let whole = request(&video);
    let cut = whole.strip_suffix('t').unwrap().to_owned();
    let ended = place.service().run(Cursor::new(cut), io::sink());
    assert_eq!(ended, Err(End::Gone));
    assert_eq!(place.note("process"), None);

    // It takes the `200` and what says for half a second that the job goes on.
    let mut connection = [0; YES.len() + 10 * Frame::HEAD_BYTES];
    let ended = place.service().run(Cursor::new(whole), &mut connection[..]);
    assert_eq!(ended, Err(End::Gone));
    assert!(place.is_empty());
}

#[test]
fn a_request_with_a_value_this_version_does_not_know_gets_no_yes() {
    let place = Place::new("refused");
    let is_taken = |request: String| {
        let mut answer = Vec::new();
        let ended = place.service().run(Cursor::new(request), &mut answer);
        assert_eq!(
            ended == Err(End::NoJob),
            answer.starts_with(b"HTTP/1.1 400 ")
        );
        answer.starts_with(YES)
    };
    #[rustfmt::skip]
    let cases: [(&str, Change, bool); 12] = [
        ("the most of everything", |j| {
            j.renditions = vec![Asked { width: 1920, height: 1920, crf: 51, max_bps: 25_000_000 }; 4];
            j.cuts = vec![u64::MAX; 2047];
        }, true),
        ("cuts that run backwards", |j| j.cuts.reverse(), true),
        ("the least", |j| {
            j.renditions = vec![Asked { width: 16, height: 16, crf: 1, max_bps: 1 }];
            j.cuts.clear();
        }, true),
        ("nothing to convert", |j| j.size = 0, false),
        ("a byte too many", |j| j.size = (1 << 30) + 1, false),
        ("no rendition", |j| j.renditions.clear(), false),
        ("five renditions", |j| j.renditions = vec![j.renditions[0]; 5], false),
        ("no loss", |j| j.renditions[1].crf = 0, false),
        ("a quality below the lowest", |j| j.renditions[1].crf = 52, false),
        ("no rate", |j| j.renditions[1].max_bps = 0, false),
        ("too high a rate", |j| j.renditions[1].max_bps = 25_000_001, false),
        ("too many cuts", |j| j.cuts = (1..=2048).collect(), false),
    ];
    for (label, change, expected) in cases {
        let mut job = job(1);
        change(&mut job);
        // Of the video only the length counts here.
        let line = line(&job);
        let length = line.len() as u64 + job.size;
        let request = format!("POST /jobs HTTP/1.1\r\ncontent-length: {length}\r\n\r\n{line}");
        assert_eq!(is_taken(request), expected, "{label}");
    }

    let (good, line) = (request("x"), line(&job(1)));
    #[rustfmt::skip]
    let cases = [
        ("another path", good.replace("/jobs", "/job")),
        ("another method", good.replace("POST", "GET")),
        ("another length", good.replace("content-length: ", "content-length: 1")),
        ("no length", good.replace("content-length", "length")),
        ("a head without an end", good.replace("host: t", &"x".repeat(5000))),
        ("a field nobody knows", posted(&line.replacen('{', "{\"codec\":1,", 1), "x")),
        ("a line that is too long", posted(&(" ".repeat(65_536) + &line), "x")),
    ];
    for (label, request) in cases {
        assert!(!is_taken(request), "{label}");
    }
}

/// The shape of the pixels in a stranger's file can ask for any size. Such a
/// job is a try, so it ends, and ffmpeg does not see it.
#[test]
fn a_size_nobody_can_make_gives_the_job_up() {
    let place = Place::new("sizes");
    for (width, height) in [(1922, 720), (641, 360), (640, 0)] {
        let video = with_a_process(&place, "kill $!");
        let mut job = job(video.len());
        (job.renditions[1].width, job.renditions[1].height) = (width, height);
        let request = Cursor::new(posted(&line(&job), &video));
        let ended = place.service().run(request, io::sink());
        assert_eq!(ended, Err(End::GivenUp(GivenUp::OverLimit)), "{width}");
        assert_eq!(place.note("process"), None, "{width}");
    }
}

/// That the program works behind both walls shows only behind its unit.
#[test]
fn where_a_network_or_another_job_is_in_reach_no_job_is_taken() {
    let place = Place::new("network");
    let video = with_a_process(&place, "kill $!");
    let sent = place.0.join("request");
    fs::write(&sent, request(&video)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ws-transcode"))
        .arg(place.service().ffmpeg)
        .stdin(fs::File::open(sent).unwrap())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(output.stdout, b"HTTP/1.1 503 Service Unavailable\r\n\r\n");
    assert_eq!(place.note("process"), None);
}

/// The ffmpeg that ships makes what the hub accepts, also of a turned video
/// and where the quality asked for would take more than the highest rate. It
/// holds no other way to read a file and no other decoder.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs WS_FFMPEG: the whole path of what deploy/ffmpeg.sh built"]
async fn the_hub_accepts_what_the_ffmpeg_that_ships_makes() {
    let ffmpeg = PathBuf::from(std::env::var_os("WS_FFMPEG").unwrap());
    for (list, only) in [
        ("-decoders", &["h264"][..]),
        ("-encoders", &["libx264"]),
        ("-demuxers", &["mov,mp4,m4a,3gp,3g2,mj2"]),
        ("-muxers", &["mov", "mp4"]),
        ("-protocols", &["fd"]),
    ] {
        let told = Command::new(&ffmpeg).args(["-v", "quiet", list]).output();
        let told = String::from_utf8(told.unwrap().stdout).unwrap();
        // The entries follow a line of dashes, or the words "Input:" and
        // "Output:". A flag stands before each name but those of protocols.
        let entries = told
            .lines()
            .skip_while(|line| !line.contains("--") && *line != "Input:");
        let names = entries.skip(1).filter(|line| *line != "Output:");
        let names = names.map(|line| line.split_whitespace().take(2).last().unwrap());
        let mut names: Vec<_> = names.collect();
        names.dedup();
        assert_eq!(names, only, "{told}");
    }

    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates");
    let usual = [(1280, 720), (854, 480), (640, 360)];
    let usual = usual.map(|(width, height)| (width, height, 23, 750_000));
    // At its highest quality the second would take ten times its rate.
    let turned = [(160, 120, 23, 750_000), (640, 480, 1, 100_000)];
    let mut made_sizes = Vec::new();
    for (name, asked) in [
        ("modules/media/tests/fixtures/posted.mp4", &usual[..]),
        ("ws-video/tests/fixtures/rotated.mp4", &turned),
    ] {
        let mut video = Vec::new();
        clean_copy(&fs::read(crates.join(name)).unwrap(), 60, &mut video).unwrap();
        let asked = asked.iter().map(|&(width, height, crf, max_bps)| Asked {
            width,
            height,
            crf,
            max_bps,
        });
        let job = Job {
            size: video.len() as u64,
            renditions: asked.collect(),
            cuts: cuts(&video, 60).unwrap(),
        };
        let files = converted(Service::new(ffmpeg.clone()), &job, video.clone()).await;
        let made: Vec<_> = job.renditions.iter().zip(&files).collect();
        let made = made.iter().map(|(asked, file)| Rendition {
            pictures: *file,
            width: asked.width,
            height: asked.height,
            max_bitrate_bps: asked.max_bps,
        });
        let checked = repackage_with(&video, &[1; 33], 60, &made.collect::<Vec<_>>(), |_| {
            Ok([1; 33])
        });
        checked.unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
        made_sizes.push(files[0].len());
    }
    // A second of a calm picture takes what it needs, and not what it may.
    assert!(made_sizes[1] < 750_000 / 8 / 10, "{made_sizes:?}");
}
