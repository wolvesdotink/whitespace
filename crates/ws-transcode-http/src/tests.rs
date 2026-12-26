//! The client against a double of the service on 127.0.0.1, over real TCP.

use std::io;
use std::time::Duration;

use bytes::Bytes;
use futures_util::{StreamExt, stream};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::{Asked, Failure, Frame, GivenUp, InvalidAddress, Job, MAX_LINE_BYTES, Transcoders};

const VIDEO: &[u8] = b"the bytes of the original";
const LASTS: Duration = Duration::from_millis(100);
const SHORT: Duration = Duration::from_millis(300);
/// Reached only if a limit is missing.
const LONG: Duration = Duration::from_secs(20);

fn job(size: usize) -> Job {
    let asked = |height: u32| Asked {
        width: height * 16 / 9,
        height,
        average_bps: 1_100_000,
        max_bps: 1_650_000,
    };
    Job {
        size: size as u64,
        renditions: vec![asked(720), asked(360)],
        cuts: vec![6_000_000],
    }
}

/// A server that does `script` with its one connection. Returns its address
/// and what the script gives.
async fn server<T: Send + 'static, F: Future<Output = T> + Send + 'static>(
    script: impl FnOnce(TcpStream) -> F + Send + 'static,
) -> (String, JoinHandle<T>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let served = tokio::spawn(async move { script(listener.accept().await.unwrap().0).await });
    (address, served)
}

/// The head of the request and the line of the job. What follows stays unread.
async fn line(connection: &mut TcpStream) -> (String, Vec<u8>) {
    let [mut head, mut line] = [Vec::new(), Vec::new()];
    for (part, end) in [(&mut head, "\r\n\r\n"), (&mut line, "\n")] {
        while !part.ends_with(end.as_bytes()) {
            part.push(connection.read_u8().await.unwrap());
        }
    }
    (String::from_utf8(head).unwrap(), line)
}

/// Takes the job. The original stays unread.
async fn yes(connection: &mut TcpStream) -> (String, Vec<u8>) {
    let request = line(connection).await;
    connection
        .write_all(b"HTTP/1.1 200 OK\r\n\r\n")
        .await
        .unwrap();
    request
}

/// Takes the job, reads the original, and answers `answer`.
async fn answering(mut connection: TcpStream, answer: Vec<u8>) -> TcpStream {
    yes(&mut connection).await;
    let mut video = vec![0; VIDEO.len()];
    connection.read_exact(&mut video).await.unwrap();
    // The client may close before the end of an answer it refuses.
    let _ = connection.write_all(&answer).await;
    connection
}

fn rendition(number: u8, bytes: &[u8]) -> Vec<u8> {
    let size = bytes.len() as u32;
    [&Frame::Rendition { number, size }.head(), bytes].concat()
}

/// A whole and good answer.
fn good() -> Vec<u8> {
    let [working, end] = [Frame::Working, Frame::Done].map(|frame| frame.head().to_vec());
    let [large, small] = [rendition(0, b"large"), rendition(1, b"small")];
    [working.clone(), large, working, small, end].concat()
}

fn servers(addresses: &[&str]) -> Transcoders {
    Transcoders::new(addresses.iter().copied()).unwrap()
}

async fn convert(servers: Transcoders) -> Result<Vec<Vec<u8>>, Failure> {
    let (job, video) = (job(VIDEO.len()), stream::iter([Ok(VIDEO.into())]));
    let files = servers.convert(&job, LASTS, video, || Ok(Vec::new()));
    timeout(LONG, files).await.unwrap()
}

/// Reads until the client closes.
async fn read_on(mut connection: TcpStream) {
    // A client that left bytes unread closes with an error.
    let _ = connection.read_to_end(&mut Vec::new()).await;
}

#[tokio::test]
async fn a_server_gets_the_line_then_the_video_and_answers_while_it_reads() {
    // More than a connection buffers, both ways: neither can wait for the other.
    const PIECE: usize = 1024 * 1024;
    let (address, served) = server(|mut connection| async move {
        let request = yes(&mut connection).await;
        for number in 0..2 {
            let bytes = rendition(number, &vec![number; 5 * PIECE]);
            connection.write_all(&bytes).await.unwrap();
        }
        let mut video = vec![0; 16 * PIECE];
        connection.read_exact(&mut video).await.unwrap();
        connection.write_all(&Frame::Done.head()).await.unwrap();
        (request, video)
    })
    .await;
    let video = stream::iter((0..16).map(|n| Ok(Bytes::from(vec![n; PIECE]))));
    let mut job = job(16 * PIECE);
    job.renditions[0].max_bps = 6_000_000;
    job.renditions[1].max_bps = 6_000_000;
    let servers = servers(&[&address]);
    let files = servers.convert(&job, LASTS, video, || Ok(Vec::new()));
    assert!(files.await.unwrap() == [vec![0; 5 * PIECE], vec![1; 5 * PIECE]]);

    let ((head, line), video) = served.await.unwrap();
    let length = format!("\r\ncontent-length: {}\r\n", line.len() + 16 * PIECE);
    assert!(head.starts_with("POST /jobs HTTP/1.1\r\n") && head.contains(&length));
    assert_eq!(Job::from_line(&line), Some(job));
    assert!(video.chunks(PIECE).zip(0u8..).all(|(p, n)| p == [n; PIECE]));
}

#[tokio::test]
async fn a_server_that_does_not_take_the_job_sees_no_video_and_the_next_is_asked() {
    // Closed without an answer, after a look at all that came.
    let (busy, seen) = server(|mut connection| async move {
        let (_, line) = line(&mut connection).await;
        connection.shutdown().await.unwrap();
        let mut rest = Vec::new();
        connection.read_to_end(&mut rest).await.unwrap();
        (line, rest)
    })
    .await;
    let (older, _) = server(|mut connection| async move {
        line(&mut connection).await;
        let no = b"HTTP/1.1 400 Bad Request\r\ncontent-length: 7\r\n\r\nx-words";
        connection.write_all(no).await.unwrap();
    })
    .await;
    let (stuck, _) = server(read_on).await;
    // Nobody listens there once the listener is gone.
    let (away, listening) = server(read_on).await;
    listening.abort();
    assert!(listening.await.unwrap_err().is_cancelled());
    let (free, _) = server(|connection| answering(connection, good())).await;

    let mut all = servers(&[&busy, &older, &stuck, &away, &free]);
    all.limits.take = Duration::from_secs(2);
    assert_eq!(convert(all).await.unwrap(), [b"large", b"small"]);
    let (line, rest) = seen.await.unwrap();
    assert_eq!(Job::from_line(&line), Some(job(VIDEO.len())));
    assert_eq!(rest, b"");
    let nobody = convert(servers(&[&away])).await;
    assert!(matches!(nobody, Err(Failure::NoServer(_))));
}

#[tokio::test]
async fn an_answer_that_is_not_whole_and_right_fails_the_job() {
    let end = Frame::Done.head().to_vec();
    let first = rendition(0, b"large");
    let cut = |bytes: Vec<u8>, by: usize| bytes[..bytes.len() - by].to_vec();
    // Three seconds at 1.65 Mbit/s, two of them the buffer, and 4 MiB of boxes.
    let most = 206_250 * 3 + 4 * 1024 * 1024;
    let sized = |size| Frame::Rendition { number: 0, size }.head().to_vec();
    let (broken, unknown) = ("the answer broke off", "a frame of no known kind");
    let unasked = "a rendition nobody asked for";
    #[rustfmt::skip]
    let cases = [
        ("cut in a head", cut(good(), 1), broken),
        ("cut in a file", cut(first.clone(), 1), broken),
        ("no end", cut(good(), 6), broken),
        ("the largest there can be", sized(most), broken),
        ("one byte more", sized(most + 1), "a rendition is too large"),
        ("one is missing", [first, end].concat(), "a rendition is missing"),
        ("the second first", rendition(1, b"small"), unasked),
        ("one more", [cut(good(), 6), rendition(2, b"")].concat(), unasked),
        ("another kind", vec![4, 0, 0, 0, 0, 0], unknown),
        ("bytes after a word", vec![0, 0, 0, 0, 0, 1], unknown),
        ("a reason without a name", vec![2, 9, 0, 0, 0, 0], unknown),
        ("given up", vec![2, 1, 0, 0, 0, 0], "the service cannot read the original"),
    ];
    for (label, answer, expected) in cases {
        let (address, _) = server(|connection| answering(connection, answer)).await;
        let result = convert(servers(&[&address])).await;
        let as_expected = matches!(result, Err(Failure::Failed(why)) if why == expected);
        assert!(as_expected, "{label}");
    }
}

#[tokio::test]
async fn a_silent_and_an_endless_answer_end() {
    // Silent, and it neither reads nor closes. The original is more than the
    // buffers of a connection hold.
    let (silent, served) = server(|mut connection| async move {
        yes(&mut connection).await;
        connection
    })
    .await;
    let mut silent = servers(&[&silent]);
    silent.limits.silence = SHORT;
    let (held, freed) = oneshot::channel::<()>();
    let video = stream::iter(0..256).map(move |_| {
        let _held = &held;
        Ok(Bytes::from_static(&[0; 1024 * 1024]))
    });
    let job = job(256 * 1024 * 1024);
    let files = silent.convert(&job, LASTS, video, || Ok(Vec::new()));
    let failed = timeout(LONG, files).await.unwrap().unwrap_err();
    assert!(matches!(failed, Failure::Failed("the service fell silent")));
    // Nobody holds the original, while the server still holds the connection.
    assert!(timeout(LONG, freed).await.unwrap().is_err());
    let _connection = served.await.unwrap();

    let (endless, served) = server(|connection| async move {
        let mut connection = answering(connection, Vec::new()).await;
        while connection.write_all(&Frame::Working.head()).await.is_ok() {}
    })
    .await;
    let mut endless = servers(&[&endless]);
    endless.limits.job = SHORT;
    let end = convert(endless).await;
    assert!(matches!(end, Err(Failure::Failed("the job took too long"))));
    served.await.unwrap();
}

#[tokio::test]
async fn a_fault_of_the_hub_is_not_the_servers() {
    let full = || Ok(io::Cursor::new([0; 1])); // has room for one byte
    let lost = Err(io::Error::other("the storage is away"));
    let cases = [
        (Ok(VIDEO.into()), "failed to write whole buffer"),
        (lost, "the storage is away"),
        (Ok(VIDEO[1..].into()), "the original is too short"),
    ];
    for (video, expected) in cases {
        let (address, _) = server(|mut connection| async move {
            yes(&mut connection).await;
            if connection.read_exact(&mut [0; VIDEO.len()]).await.is_ok() {
                let _ = connection.write_all(&good()).await;
            }
        })
        .await;
        let job = job(VIDEO.len());
        let (servers, video) = (servers(&[&address]), stream::iter([video]));
        let result = servers.convert(&job, LASTS, video, full).await;
        assert!(matches!(result, Err(Failure::Own(why)) if why == expected));
    }
}

#[test]
fn an_address_is_http_with_a_host_and_a_port() {
    for good in [
        "http://10.0.0.5:8090",
        "http://[::1]:8090/",
        "http://t1.lan:1",
    ] {
        assert!(Transcoders::new([good]).is_ok(), "{good}");
    }
    let bad = "10.0.0.5:8090 https://t:1 http://t http://t:99999 http://t:1/jobs http://t:1?a \
        http://t:1#a http://name@t:1 http://t:0 http://010.0.0.5:1 http://0x8.0.0.5:1";
    for bad in bad.split(' ') {
        let refused = Transcoders::new(["http://10.0.0.5:8090", bad]).err();
        assert_eq!(refused, Some(InvalidAddress), "{bad}");
    }
}

/// The hub and the service are updated one after the other.
#[test]
fn the_bytes_on_the_wire_stay_the_same() {
    let mut job = job(25);
    job.renditions.pop();
    let line = r#"{"size":25,"renditions":[{"width":1280,"height":720,"average_bps":1100000,"max_bps":1650000}],"cuts":[6000000]}"#;
    assert_eq!(job.to_line().unwrap(), format!("{line}\n").as_bytes());
    let newer = line.replace("\"size\"", "\"codec\":\"av1\",\"size\"");
    assert_eq!(Job::from_line(newer.as_bytes()), None);
    // Ten minutes with as many cuts as a video can have.
    for (cuts, fits) in [(2044, true), (MAX_LINE_BYTES / 10, false)] {
        job.cuts = vec![600_000_000; cuts];
        assert_eq!(job.to_line().is_some(), fits);
    }
    let size = 0x0102_0304;
    let heads = [
        (Frame::Working, [0, 0, 0, 0, 0, 0]),
        (Frame::Rendition { number: 2, size }, [1, 2, 1, 2, 3, 4]),
        (Frame::GivenUp(GivenUp::Unreadable), [2, 1, 0, 0, 0, 0]),
        (Frame::GivenUp(GivenUp::Unclean), [2, 2, 0, 0, 0, 0]),
        (Frame::GivenUp(GivenUp::OverLimit), [2, 3, 0, 0, 0, 0]),
        (Frame::GivenUp(GivenUp::Fault), [2, 4, 0, 0, 0, 0]),
        (Frame::Done, [3, 0, 0, 0, 0, 0]),
    ];
    for (frame, head) in heads {
        assert_eq!(frame.head(), head);
        assert_eq!(Frame::read(&head), Some(frame));
    }
}
