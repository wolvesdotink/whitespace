//! The composition through a fake network, and the request over an
//! in-memory stream.

use std::sync::atomic::{AtomicU32, Ordering::SeqCst};

use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

use super::*;
use crate::check_address;

/// A name that resolves to `addrs`, or does not resolve. No address takes a
/// connection: those counted in `silent` never answer, the others refuse.
#[derive(Default)]
struct Fake {
    addrs: Option<Vec<IpAddr>>,
    silent: u32,
    tried: AtomicU32,
}

impl Network for Arc<Fake> {
    fn resolve<'a>(&'a self, _name: &'a str) -> IoFuture<'a, Vec<IpAddr>> {
        let found = self.addrs.clone();
        Box::pin(async { found.ok_or_else(|| std::io::Error::other("no such name")) })
    }

    fn connect(&self, _addr: SocketAddr) -> IoFuture<'_, Box<dyn Connection>> {
        if self.tried.fetch_add(1, SeqCst) < self.silent {
            Box::pin(std::future::pending())
        } else {
            Box::pin(async { Err(std::io::ErrorKind::ConnectionRefused.into()) })
        }
    }
}

fn node() -> CheckedAddress {
    check_address("https://node.example.com/base").unwrap()
}

fn get(address: &CheckedAddress) -> FetchRequest<'_> {
    FetchRequest {
        address,
        method: Method::GET,
        path: "/provider",
        headers: &[],
        body: Bytes::new(),
        max_body: 8,
        total_deadline: after(Duration::from_secs(120)),
    }
}

fn fetcher(fake: &Arc<Fake>) -> Fetcher {
    let direct = Direct::on(Box::new(Arc::clone(fake)), build_tls_connector().unwrap());
    let one = std::num::NonZeroU32::MIN;
    Fetcher::with_direct(direct, Slots::new(one, one))
}

/// How a fetch through `fake` fails, and how many addresses it tried.
async fn fails(fake: Fake, req: &FetchRequest<'_>) -> (FetchError, u32) {
    let fake = Arc::new(fake);
    let fetcher = fetcher(&fake);
    let error = fetcher.fetch(req).await.unwrap_err();
    (error, fake.tried.load(SeqCst))
}

#[tokio::test(start_paused = true)]
async fn no_connection_is_tried_unless_every_address_is_global() {
    let many: Vec<String> = (1..=33).map(|i| format!("93.184.216.{i}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    for (addrs, expected) in [
        (None, FetchError::NameNotResolved),
        (Some(vec![]), FetchError::NameNotResolved),
        (Some(vec!["10.0.0.1"]), FetchError::AddressNotGlobal),
        (
            Some(vec!["93.184.216.34", "::ffff:127.0.0.1"]),
            FetchError::AddressNotGlobal,
        ),
        (Some(many), FetchError::TooManyAddresses),
    ] {
        let label = format!("{addrs:?}");
        let fake = Fake {
            addrs: addrs.map(|addrs| addrs.iter().map(|a| a.parse().unwrap()).collect()),
            ..Fake::default()
        };
        assert_eq!(fails(fake, &get(&node())).await, (expected, 0), "{label}");
    }
}

#[tokio::test(start_paused = true)]
async fn every_address_is_tried_within_the_connect_time() {
    for (silent, expected) in [
        (0, FetchError::Unavailable),
        (1, FetchError::Unavailable),
        (2, FetchError::ConnectTimeout),
    ] {
        let start = Instant::now();
        let fake = Fake {
            addrs: Some(vec!["93.184.216.34".parse().unwrap(); 2]),
            silent,
            ..Fake::default()
        };
        assert_eq!(
            fails(fake, &get(&node())).await,
            (expected, 2),
            "{silent} silent"
        );
        assert_eq!(start.elapsed(), CONNECT_TIMEOUT / 2 * silent);
    }
}

#[tokio::test(start_paused = true)]
async fn a_request_the_hub_never_sends_is_refused() {
    let address = node();
    let header = |name: &str, value: &str| vec![(name.to_owned(), value.to_owned())];
    let line_break = header("Content-Type", "a\r\nEvil: 1");
    let not_allowed = header("Content-Length", "0");
    let mut cases: Vec<FetchRequest<'_>> = ["", "/../secret", "/provider?x=1", "/%2E%2E/secret"]
        .into_iter()
        .map(|path| FetchRequest {
            path,
            ..get(&address)
        })
        .collect();
    cases.extend([&line_break, &not_allowed].map(|headers| FetchRequest {
        headers,
        ..get(&address)
    }));
    cases.push(FetchRequest {
        body: Bytes::from_static(b"x"),
        ..get(&address)
    });
    cases.push(FetchRequest {
        method: Method::DELETE,
        ..get(&address)
    });
    cases.push(FetchRequest {
        method: Method::POST,
        body: Bytes::from(vec![0; MAX_REQUEST_BODY + 1]),
        ..get(&address)
    });
    for (i, req) in cases.iter().enumerate() {
        let failed = fails(Fake::default(), req).await;
        assert_eq!(failed, (FetchError::InvalidRequest, 0), "case {i}");
    }
}

/// Sends `req` to a node that reads its head and writes `response`. Returns
/// the answer, the request head, and the node's end of the connection.
async fn exchange(
    req: FetchRequest<'_>,
    response: &str,
) -> (
    tokio::task::JoinHandle<Result<Answer, FetchError>>,
    String,
    DuplexStream,
) {
    let request = req.build().unwrap();
    exchange_of(request, req.max_body, req.total_deadline, response).await
}

async fn exchange_of(
    request: Request<Pieces>,
    max_body: usize,
    deadline: Instant,
    response: &str,
) -> (
    tokio::task::JoinHandle<Result<Answer, FetchError>>,
    String,
    DuplexStream,
) {
    let (client, mut node) = tokio::io::duplex(1 << 16);
    let answer = tokio::spawn(send_pieces(client, request, max_body, deadline));
    let mut asked = Vec::new();
    while !asked.ends_with(b"\r\n\r\n") {
        asked.push(node.read_u8().await.unwrap());
    }
    node.write_all(response.as_bytes()).await.unwrap();
    (answer, String::from_utf8(asked).unwrap(), node)
}

#[tokio::test(start_paused = true)]
async fn a_node_gets_one_plain_request_and_its_answer_comes_back() {
    let address = node();
    let headers = [("Content-Type".to_owned(), "a/b".to_owned())];
    let req = FetchRequest {
        headers: &headers,
        ..get(&address)
    };
    let response = "HTTP/1.1 200 OK\r\nContent-Type: c/d\r\n\
                    Content-Encoding: identity\r\nContent-Length: 2\r\n\r\nok";
    let (answer, asked, _node) = exchange(req, response).await;
    assert_eq!(
        asked,
        "GET /base/provider HTTP/1.1\r\nhost: node.example.com\r\naccept-encoding: identity\r\n\
         connection: close\r\ncontent-type: a/b\r\n\r\n"
    );
    let answer = answer.await.unwrap().unwrap();
    assert_eq!((answer.status, &answer.body[..]), (200, &b"ok"[..]));
    assert_eq!(answer.content_type.unwrap(), "c/d");
}

/// The endpoint goes out as the service gave it, and the request states how
/// long its body is, also if it has none.
#[tokio::test(start_paused = true)]
async fn a_push_is_a_post_to_a_global_address() {
    let service = check_address("https://push.example.com").unwrap();
    let headers = [("TTL", "60")];
    let request = build_push(&service, "/w/?token=a%2bb", &headers, Bytes::new()).unwrap();
    let response = "HTTP/1.1 201 Created\r\nContent-Length: 0\r\n\r\n";
    let deadline = after(Duration::from_secs(20));
    let (answer, asked, _service) = exchange_of(request, 0, deadline, response).await;
    assert_eq!(
        asked,
        "POST /w/?token=a%2bb HTTP/1.1\r\nhost: push.example.com\r\n\
         accept-encoding: identity\r\nconnection: close\r\ncontent-length: 0\r\nttl: 60\r\n\r\n"
    );
    assert_eq!(answer.await.unwrap().unwrap().status, 201);

    let inside = Arc::new(Fake {
        addrs: Some(vec!["10.0.0.1".parse().unwrap()]),
        ..Fake::default()
    });
    let body = Bytes::from_static(b"body");
    let request = build_push(&service, "/w", &[], body).unwrap();
    assert_eq!(request.headers()["content-length"], "4");
    assert_eq!(request.into_body().left(), 4);

    let fetcher = fetcher(&inside);
    let refused = fetcher
        .push(&service, "/w", &[], Bytes::new(), 0, deadline)
        .await;
    assert_eq!(refused.unwrap_err(), FetchError::AddressNotGlobal);
    assert_eq!(inside.tried.load(SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn a_node_cannot_redirect_compress_overrun_or_cut_an_answer() {
    let address = node();
    for (response, expected) in [
        (
            "302 Found\r\nLocation: https://example.org\r\nContent-Length: 0\r\n\r\n",
            Ok(302),
        ),
        (
            "200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 2\r\n\r\nab",
            Err(FetchError::Encoded(200)),
        ),
        (
            "200 OK\r\nContent-Encoding: identity\r\nContent-Encoding: gzip\r\n\
             Content-Length: 2\r\n\r\nab",
            Err(FetchError::Encoded(200)),
        ),
        (
            "200 OK\r\nTransfer-Encoding: gzip, chunked\r\n\r\n2\r\nab\r\n0\r\n\r\n",
            Err(FetchError::Encoded(200)),
        ),
        // The cap is 8. The first is refused by its declared length: the
        // body never comes.
        (
            "404 Not Found\r\nContent-Length: 9\r\n\r\n",
            Err(FetchError::TooLarge(404)),
        ),
        (
            "200 OK\r\nTransfer-Encoding: chunked\r\n\r\n9\r\n123456789\r\n0\r\n\r\n",
            Err(FetchError::TooLarge(200)),
        ),
        (
            "200 OK\r\nContent-Length: 8\r\n\r\ncut",
            Err(FetchError::Unavailable),
        ),
    ] {
        let (answer, _, node) = exchange(get(&address), &format!("HTTP/1.1 {response}")).await;
        drop(node);
        let status = answer.await.unwrap().map(|answer| answer.status);
        assert_eq!(status, expected, "{response}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_node_that_stalls_is_given_up() {
    let address = node();
    let (head, body) = (
        "HTTP/1.1 200",
        "HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\ncut",
    );
    for (response, deadline, expected) in [
        (head, HEAD_TIMEOUT * 2, FetchError::HeadTimeout),
        (head, HEAD_TIMEOUT / 2, FetchError::Deadline),
        (body, IDLE_TIMEOUT * 2, FetchError::IdleTimeout),
        (body, IDLE_TIMEOUT / 2, FetchError::Deadline),
    ] {
        let req = FetchRequest {
            total_deadline: after(deadline),
            ..get(&address)
        };
        let (answer, _, _node) = exchange(req, response).await;
        assert_eq!(answer.await.unwrap().unwrap_err(), expected, "{response}");
    }
}

/// A byte now and then keeps the idle time from running out, not the
/// deadline.
#[tokio::test(start_paused = true)]
async fn a_node_that_drips_ends_at_the_deadline() {
    let address = node();
    let req = FetchRequest {
        max_body: 1000,
        ..get(&address)
    };
    let head = "HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n";
    let (answer, _, mut node) = exchange(req, head).await;
    let drip = async {
        loop {
            // check-allow(test-clock): paused clock spaces the bytes
            tokio::time::sleep(IDLE_TIMEOUT / 3).await;
            let _ = node.write_all(b"x").await;
        }
    };
    let failed = tokio::select! {
        answer = answer => answer.unwrap().unwrap_err(),
        () = drip => unreachable!(),
    };
    assert_eq!(failed, FetchError::Deadline);
}

/// The largest lease batch at 1 Mbit/s takes 70 seconds to send. The head's
/// 10 seconds do not run meanwhile.
#[tokio::test(start_paused = true)]
async fn a_large_body_at_the_minimum_rate_gets_its_answer() {
    const PER_SECOND: usize = 125_000;
    let address = node();
    let req = FetchRequest {
        method: Method::POST,
        body: Bytes::from(vec![0; MAX_REQUEST_BODY]),
        ..get(&address)
    };
    let (answer, _, mut node) = exchange(req, "").await;
    let mut left = MAX_REQUEST_BODY;
    while left > 0 {
        // check-allow(test-clock): paused clock simulates a slow link
        tokio::time::sleep(Duration::from_secs(1)).await;
        let mut second = vec![0; PER_SECOND.min(left)];
        left -= node.read_exact(&mut second).await.unwrap();
    }
    let response = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";
    node.write_all(response).await.unwrap();
    assert_eq!(answer.await.unwrap().unwrap().status, 200);
}

#[test]
fn a_deadline_allows_for_the_minimum_rate() {
    // The decision's example: 537 seconds for 64 MiB, and 20.
    let deadline = deadline_for_size(64 * 1024 * 1024);
    assert_eq!(deadline, Some(Duration::from_secs(557)));
    assert_eq!(deadline_for_size(1), Some(Duration::from_secs(21)));
    assert_eq!(deadline_for_size(u64::MAX), None);
}
