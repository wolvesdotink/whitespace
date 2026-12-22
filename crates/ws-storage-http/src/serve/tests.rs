//! The accept loop, the graceful shutdown and the drain.

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Notify;
use tokio::time::Instant;

use super::*;

/// A graceful shutdown lets the request in progress answer, then
/// closes the connection instead of reading another request.
#[tokio::test]
async fn a_graceful_shutdown_answers_the_request_in_progress_then_closes() {
    let entered = Arc::new(Notify::new());
    let answer = Arc::new(Notify::new());
    let router = {
        let (entered, answer) = (Arc::clone(&entered), Arc::clone(&answer));
        Router::new().route(
            "/slow",
            axum::routing::get(move || {
                let (entered, answer) = (Arc::clone(&entered), Arc::clone(&answer));
                async move {
                    entered.notify_one();
                    answer.notified().await;
                    "done"
                }
            }),
        )
    };
    let (mut peer, io) = tokio::io::duplex(64 * 1024);
    let stop = Arc::new(Notify::new());
    let server = tokio::spawn({
        let stop = Arc::clone(&stop);
        async move {
            serve_connection_until(io, router, Duration::from_secs(30), async move {
                stop.notified().await;
            })
            .await;
        }
    });
    peer.write_all(b"GET /slow HTTP/1.1\r\nhost: x\r\n\r\n")
        .await
        .unwrap();
    entered.notified().await;
    stop.notify_one();
    answer.notify_one();
    let mut got = Vec::new();
    // Without the shutdown the connection would wait for the next
    // request and never end.
    tokio::time::timeout(Duration::from_secs(30), peer.read_to_end(&mut got))
        .await
        .expect("the connection did not close")
        .unwrap();
    let text = String::from_utf8_lossy(&got);
    assert!(text.starts_with("HTTP/1.1 200 OK"), "{text}");
    assert!(text.ends_with("done"), "{text}");
    server.await.unwrap();
}

/// While the process is out of file descriptors every accept fails at
/// once. The loop tries ten times a second then, not as fast as it can.
#[tokio::test(start_paused = true)]
async fn a_failing_accept_does_not_spin() {
    let start = Instant::now();
    let mut failures = 10;
    accept(|| {
        failures -= 1;
        std::future::ready(if failures >= 0 {
            Err(std::io::Error::other("too many open files"))
        } else {
            Ok(())
        })
    })
    .await;
    assert_eq!(start.elapsed(), 10 * ACCEPT_ERROR_PAUSE);
}

/// A drain closes a connection that waits for its next request, so the
/// loop returns long before its timeout.
#[tokio::test]
async fn a_drain_closes_a_connection_that_waits_for_its_next_request() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = Router::new().route("/ok", axum::routing::get(|| async { "ok" }));
    let stop = Arc::new(Notify::new());
    // Only the drain may close the connection: the time a connection
    // gets for its next request's headers is as long as the drain's.
    let limits = Limits {
        header_read_timeout: Duration::from_secs(3600),
        ..Limits::default()
    };
    let server = tokio::spawn({
        let stop = Arc::clone(&stop);
        let shutdown = async move { stop.notified().await };
        serve_draining(
            listener,
            router,
            limits,
            shutdown,
            Duration::from_secs(3600),
        )
    });
    let client = tokio::net::TcpStream::connect(address).await.unwrap();
    let mut client = tokio::io::BufReader::new(client);
    client
        .write_all(b"GET /ok HTTP/1.1\r\nhost: x\r\n\r\n")
        .await
        .unwrap();
    let (status, body) = read_answer(&mut client, false).await;
    assert_eq!(
        (status.as_str(), body.as_slice()),
        ("HTTP/1.1 200 OK", &b"ok"[..])
    );
    stop.notify_one();
    // Without the signal to each connection, this one would stay open
    // for the whole drain timeout and take further requests.
    tokio::time::timeout(Duration::from_secs(30), server)
        .await
        .expect("the drain waited for an idle connection")
        .unwrap();
    assert_eq!(client.read(&mut [0u8; 1]).await.unwrap(), 0);
}

/// The host's layers see the peer of the connection in every request.
#[tokio::test]
async fn serve_connection_from_puts_the_peer_into_each_request() {
    let router = Router::new().route(
        "/peer",
        axum::routing::get(
            |axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<SocketAddr>| async move {
                peer.to_string()
            },
        ),
    );
    let (mut client, io) = tokio::io::duplex(64 * 1024);
    let peer: SocketAddr = "198.51.100.7:40000".parse().unwrap();
    let server = tokio::spawn(serve_connection_from(
        io,
        peer,
        router,
        Duration::from_secs(30),
        std::future::pending(),
    ));
    client
        .write_all(b"GET /peer HTTP/1.1\r\nhost: x\r\n\r\nGET /peer HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut got = Vec::new();
    tokio::time::timeout(Duration::from_secs(30), client.read_to_end(&mut got))
        .await
        .expect("the connection did not close")
        .unwrap();
    let text = String::from_utf8_lossy(&got);
    // Both requests of the connection carry it.
    assert_eq!(text.matches("HTTP/1.1 200 OK").count(), 2, "{text}");
    assert_eq!(text.matches("198.51.100.7:40000").count(), 2, "{text}");
    server.await.unwrap();
}

/// Reads one answer from `client`, with its body unless it answers a
/// `HEAD`. Returns the status line and the body.
pub(super) async fn read_answer<R: tokio::io::AsyncBufRead + Unpin>(
    client: &mut R,
    head: bool,
) -> (String, Vec<u8>) {
    use tokio::io::AsyncBufReadExt;
    let mut status = String::new();
    assert!(
        client.read_line(&mut status).await.unwrap() > 0,
        "the connection closed"
    );
    let mut len = 0;
    loop {
        let mut line = String::new();
        assert!(client.read_line(&mut line).await.unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            len = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0u8; if head { 0 } else { len }];
    client.read_exact(&mut body).await.unwrap();
    (status.trim_end().to_owned(), body)
}
