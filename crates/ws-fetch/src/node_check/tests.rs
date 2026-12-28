//! The check through the real fetcher, over TLS, to a fake node in memory.

use std::net::{IpAddr, SocketAddr};
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use tokio_rustls::{TlsAcceptor, TlsConnector};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::ObjectState::Absent;
use ws_protocol::http::{LeaseBatch, LeaseBatchAnswer, ProblemCode};
use ws_protocol::{AccountId, LeaseAcknowledgement, ProviderId, SignedLease, UnixTime};

use super::*;
use crate::process::serve_with;
use crate::request::{Connection, Direct, IoFuture, Network};
use crate::{Egress, Slots, check_address};

const NAME: &str = "node.example.com";
const NOW: UnixTime = UnixTime::from_secs(1_700_000_000);
const PROVIDER: ProviderId = ProviderId::from_bytes([7; 32]);

/// What a node answers to the request body it gets at the path that starts
/// with the first member, in place of the right answer.
type Fault = (&'static str, Wrong);
type Wrong = fn(&[u8]) -> (u16, Vec<u8>);

/// A node that serves its description, takes any upload and lease, and
/// serves the last object it took, `pause` after each request.
struct FakeNode {
    addr: IpAddr,
    fault: Option<Fault>,
    pause: Duration,
    /// The paths it was asked for.
    asked: Mutex<Vec<String>>,
    object: Mutex<Vec<u8>>,
    /// It reads no body while a test holds this.
    door: tokio::sync::Mutex<()>,
    tls: TlsAcceptor,
}

fn problem(code: &str) -> (u16, Vec<u8>) {
    let status = if code == "rate_limited" { 429 } else { 403 };
    (status, format!(r#"{{"code":"{code}"}}"#).into_bytes())
}

fn description(provider: u8, version: u8) -> (u16, Vec<u8>) {
    let provider = ProviderId::from_bytes([provider; 32]);
    let description = ProviderDescription::new(provider, vec![version], 1, 1).unwrap();
    (200, description.to_bytes().unwrap())
}

fn grant_key() -> SigningKey {
    SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[0x0e; 32])
}

/// The answer to the batch in `body` that accepts its lease and reports the
/// object as `state`.
fn accepted(body: &[u8], state: ObjectState) -> (u16, Vec<u8>) {
    let batch = LeaseBatch::from_bytes(body).unwrap();
    let key = grant_key();
    let lease = SignedLease::from_bytes(&batch.leases()[0]).unwrap();
    let lease = lease.verify(key.verifying_key(), &PROVIDER, NOW).unwrap();
    let ack = LeaseAcknowledgement::new(&lease, vec![state]).unwrap();
    let answer = LeaseBatchAnswer::new(vec![LeaseResult::Acknowledged(ack)]);
    (200, answer.unwrap().to_bytes().unwrap())
}

fn refusal(code: &str) -> (u16, Vec<u8>) {
    let refused = LeaseResult::Refused(ProblemCode::new(code).unwrap());
    let answer = LeaseBatchAnswer::new(vec![refused]).unwrap();
    (200, answer.to_bytes().unwrap())
}

impl FakeNode {
    async fn answer(&self, request: Request<Incoming>) -> (u16, Vec<u8>) {
        let path = request.uri().path().to_owned();
        self.asked.lock().unwrap().push(path.clone());
        drop(self.door.lock().await);
        let body = request.into_body().collect().await.unwrap().to_bytes();
        // check-allow(test-clock): the paused clock gives each answer its time
        tokio::time::sleep(self.pause).await;
        if let Some((at, answer)) = self.fault
            && path.starts_with(at)
        {
            return answer(&body);
        }
        match path.as_str() {
            "/provider" => description(7, 1),
            "/v1/uploads" => {
                *self.object.lock().unwrap() = body.to_vec();
                (204, vec![])
            }
            "/v1/leases" => accepted(&body, ObjectState::Present),
            _ => {
                let object = self.object.lock().unwrap().clone();
                assert!(path.ends_with(&ContentId::of(&object).to_text()));
                (200, object)
            }
        }
    }
}

impl Network for Arc<FakeNode> {
    fn resolve<'a>(&'a self, _name: &'a str) -> IoFuture<'a, Vec<IpAddr>> {
        Box::pin(async { Ok(vec![self.addr]) })
    }

    fn connect(&self, _addr: SocketAddr) -> IoFuture<'_, Box<dyn Connection>> {
        let node = Arc::clone(self);
        let (hub, stream) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            let Ok(stream) = node.tls.accept(stream).await else {
                return;
            };
            let service = service_fn(async |request| {
                let (status, body) = node.answer(request).await;
                let response = Response::builder()
                    .status(status)
                    .body(Full::new(Bytes::from(body)));
                Ok::<_, std::convert::Infallible>(response.unwrap())
            });
            let http = hyper::server::conn::http1::Builder::new();
            let _ = http.serve_connection(TokioIo::new(stream), service).await;
        });
        Box::pin(async { Ok(Box::new(hub) as Box<_>) })
    }
}

/// Checks a node at `addr` with `fault`, and returns the paths it was asked
/// for.
async fn check(
    addr: &str,
    fault: Option<Fault>,
    pause: Duration,
) -> (Result<(), NodeCheckError>, Vec<String>) {
    check_from(addr, fault, pause, false).await
}

/// A node at `addr` with `fault`, and the way to it.
fn fake(
    addr: &str,
    fault: Option<Fault>,
    pause: Duration,
) -> (Arc<FakeNode>, impl Fn() -> Direct + Send + Sync + 'static) {
    let issued = rcgen::generate_simple_self_signed([NAME.to_owned()]).unwrap();
    let key = rustls::pki_types::PrivateKeyDer::try_from(issued.signing_key.serialize_der());
    let crypto = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let server = rustls::ServerConfig::builder_with_provider(Arc::clone(&crypto))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![issued.cert.der().clone()], key.unwrap())
        .unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(issued.cert.der().clone()).unwrap();
    let client = rustls::ClientConfig::builder_with_provider(crypto)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();

    let node = Arc::new(FakeNode {
        addr: addr.parse().unwrap(),
        fault,
        pause,
        asked: Mutex::default(),
        object: Mutex::default(),
        door: tokio::sync::Mutex::default(),
        tls: TlsAcceptor::from(Arc::new(server)),
    });
    let tls = TlsConnector::from(Arc::new(client));
    let at = Arc::clone(&node);
    let direct = move || Direct::on(Box::new(Arc::clone(&at)), tls.clone());
    (node, direct)
}

/// The same check, `confined` to a fetch process on a socket of its own.
async fn check_from(
    addr: &str,
    fault: Option<Fault>,
    pause: Duration,
    confined: bool,
) -> (Result<(), NodeCheckError>, Vec<String>) {
    let grant_key = grant_key();
    let (node, direct) = fake(addr, fault, pause);
    let socket = std::env::temp_dir().join(format!("ws-fetch-{}.sock", std::process::id()));
    let fetcher = fetcher(direct, confined.then_some(&socket));
    let trial = Trial {
        grant_key: &grant_key,
        provider: PROVIDER,
        account: AccountId::from_bytes([1; 16]),
        now: NOW,
    };
    let checked = check_node(&fetcher, &address(), &trial).await;
    if confined {
        std::fs::remove_file(socket).unwrap();
    }
    let asked = node.asked.lock().unwrap().clone();
    (checked, asked)
}

fn address() -> CheckedAddress {
    check_address(&format!("https://{NAME}")).unwrap()
}

/// A fetcher that connects with `direct`, through a fetch process at `socket`
/// if there is one.
fn fetcher(
    direct: impl Fn() -> Direct + Send + Sync + 'static,
    socket: Option<&std::path::PathBuf>,
) -> Fetcher {
    let slots = Slots::new(NonZeroU32::MIN, NonZeroU32::MIN);
    if let Some(socket) = socket {
        let listener = tokio::net::UnixListener::bind(socket).unwrap();
        tokio::spawn(async move {
            while let Ok((hub, _)) = listener.accept().await {
                let _ = serve_with(hub, || Ok(direct())).await;
            }
        });
        Fetcher::new(slots, &Egress::Process(socket.clone())).unwrap()
    } else {
        Fetcher::with_direct(direct(), slots)
    }
}

const GLOBAL: &str = "93.184.216.34";

#[tokio::test(start_paused = true)]
async fn a_node_passes_or_the_step_that_failed_is_named() {
    use NodeCheckError::{Failed, NotTrusted, Unreachable, WrongProvider};
    use Step::{Lease, ReadBack, Upload};
    let (checked, _) = check(GLOBAL, None, Duration::ZERO).await;
    assert_eq!(checked, Ok(()));

    let faults: [(&str, Wrong, _); 11] = [
        (
            "/provider",
            |_| (502, Vec::new()),
            Unreachable(FetchError::Unavailable),
        ),
        ("/provider", |_| description(8, 1), WrongProvider),
        ("/provider", |_| description(7, 2), WrongProvider),
        ("/v1/uploads", |_| problem("wrong_signer"), NotTrusted),
        ("/v1/uploads", |_| problem("account_not_served"), NotTrusted),
        ("/v1/uploads", |_| problem("expired"), Failed(Upload)),
        ("/v1/leases", |_| refusal("wrong_signer"), NotTrusted),
        ("/v1/leases", |_| refusal("storage_full"), Failed(Lease)),
        ("/v1/leases", |b| accepted(b, Absent), Failed(Lease)),
        ("/v1/objects/", |_| (200, vec![0; 9]), Failed(ReadBack)),
        ("/v1/objects/", |_| problem("busy"), Failed(ReadBack)),
    ];
    for (i, (path, answer, expected)) in faults.into_iter().enumerate() {
        let (checked, asked) = check(GLOBAL, Some((path, answer)), Duration::ZERO).await;
        assert_eq!(checked, Err(expected), "fault {i}");
        // Nothing follows the step that failed. Above all, a host that is
        // not the provider gets no grant and no body.
        assert!(asked.last().unwrap().starts_with(path), "fault {i}");
    }
}

/// A name that leads into the hub's own network reads like one that leads
/// nowhere.
#[tokio::test(start_paused = true)]
async fn an_address_in_the_hubs_network_is_not_told() {
    let (checked, asked) = check("10.0.0.1", None, Duration::ZERO).await;
    let error = checked.unwrap_err();
    assert_eq!(
        error,
        NodeCheckError::Unreachable(FetchError::AddressNotGlobal)
    );
    assert_eq!(error.to_string(), "the address is not reachable");
    assert!(asked.is_empty());
}

/// On the real clock: a paused one runs ahead of a socket. The process
/// takes requests with a grant and a body, returns the bytes of an object,
/// and tells its refusals as the fetcher of the hub does.
#[tokio::test]
async fn a_node_is_checked_through_the_fetch_process() {
    let (checked, asked) = check_from(GLOBAL, None, Duration::ZERO, true).await;
    assert_eq!((checked, asked.len()), (Ok(()), 4));
    let (checked, asked) = check_from("10.0.0.1", None, Duration::ZERO, true).await;
    let refused = NodeCheckError::Unreachable(FetchError::AddressNotGlobal);
    assert_eq!((checked, asked.len()), (Err(refused), 0));
}

/// Each answer comes within its own time, and the third would end after
/// the deadline.
#[tokio::test(start_paused = true)]
async fn all_steps_share_one_deadline() {
    let start = Instant::now();
    let (checked, _) = check(GLOBAL, None, Duration::from_secs(9)).await;
    assert_eq!(checked, Err(NodeCheckError::Failed(Step::Lease)));
    assert_eq!(start.elapsed(), Duration::from_secs(20));
}

/// A node that lies about a size is no silent one, and its bytes past the
/// size are not read.
#[tokio::test(start_paused = true)]
async fn an_object_is_there_or_gone_or_of_another_size() {
    use NodeObject::{Absent, Bytes, OtherSize};
    let id = ContentId::of(&[7; 9]);
    let silent = NodeCheckError::Unreachable(FetchError::Unavailable);
    let answers: [(Wrong, _); 5] = [
        (|_| (200, vec![7; 9]), Ok(Bytes(vec![7; 9].into()))),
        (|_| (200, vec![7; 8]), Ok(OtherSize)),
        (|_| (200, vec![7; 10]), Ok(OtherSize)),
        (|_| (404, Vec::new()), Ok(Absent)),
        (|_| (503, Vec::new()), Err(silent)),
    ];
    let address = check_address(&format!("https://{NAME}")).unwrap();
    for (answer, expected) in answers {
        let (_, direct) = fake(GLOBAL, Some(("/v1/objects/", answer)), Duration::ZERO);
        let slots = Slots::new(NonZeroU32::MIN, NonZeroU32::MIN);
        let fetcher = Fetcher::with_direct(direct(), slots);
        assert_eq!(fetch_object(&fetcher, &address, id, 9).await, expected);
    }
}

/// Sends pieces of 64 KiB, each of its own byte, until `count` went or the way
/// is full, and returns how many went.
async fn fill(to: &tokio::sync::mpsc::Sender<Bytes>, first: u8, count: u8) -> u8 {
    for piece in first..count {
        let mut waits = 0;
        while to.capacity() == 0 {
            waits += 1;
            if waits > 1000 {
                return piece;
            }
            tokio::task::yield_now().await;
        }
        to.send(vec![piece; 64 * 1024].into()).await.unwrap();
    }
    count
}

/// Neither the hub nor its fetch process holds more than a little of a file
/// that a node takes slowly.
#[tokio::test]
async fn a_large_object_is_never_in_memory_whole() {
    const COUNT: u8 = 200;
    let (node, direct) = fake(GLOBAL, None, Duration::ZERO);
    let socket = std::env::temp_dir().join(format!("ws-fetch-{}.up", std::process::id()));
    let fetcher = fetcher(direct, Some(&socket));
    let (to, from) = tokio::sync::mpsc::channel(1);
    let body = Pieces::new(u64::from(COUNT) * 64 * 1024, from);
    let door = node.door.lock().await;
    let sent = async {
        let went = fill(&to, 0, COUNT).await;
        assert!(went < COUNT / 4, "{went} pieces wait for the node");
        drop(door);
        for piece in went..COUNT {
            to.send(vec![piece; 64 * 1024].into()).await.unwrap();
        }
    };
    let address = address();
    let upload = upload_object(&fetcher, &address, "grant".into(), body);
    let ((), answer) = tokio::join!(sent, upload);
    std::fs::remove_file(socket).unwrap();
    assert_eq!(answer, Ok(Upload::Stored));
    let expected: Vec<u8> = (0..COUNT)
        .flat_map(|piece| vec![piece; 64 * 1024])
        .collect();
    assert!(*node.object.lock().unwrap() == expected);
}

/// A node that takes nothing holds a slot for half a minute, not for the hour
/// that a large file may take.
#[tokio::test(start_paused = true)]
async fn an_upload_that_fails_names_whose_fault_it_is() {
    let failed = NodeCheckError::Failed(Step::Upload);
    let cases: [(Option<Wrong>, u64, _); 6] = [
        // Over the bytes of the account or another limit (HTTP binding,
        // section 5.4).
        (Some(|_| problem("rate_limited")), 1, Ok(Upload::NoMore)),
        (
            Some(|_| problem("wrong_signer")),
            1,
            Err(NodeCheckError::NotTrusted),
        ),
        (Some(|_| problem("delisted")), 1, Err(failed.clone())),
        (None, 0, Err(NodeCheckError::Hub("body_cut"))),
        (None, u64::from(u16::MAX), Err(failed)),
        // Over 1 GiB.
        (
            None,
            (1 << 20) + 1,
            Err(NodeCheckError::Hub("invalid_request")),
        ),
    ];
    for (i, (fault, pieces, expected)) in cases.into_iter().enumerate() {
        let fault = fault.map(|fault| ("/v1/uploads", fault));
        let (node, direct) = fake(GLOBAL, fault, Duration::ZERO);
        let _shut = (pieces > 1).then(|| node.door.try_lock().unwrap());
        let (to, from) = tokio::sync::mpsc::channel(1);
        tokio::spawn(async move {
            for _ in 0..pieces {
                if to.send(Bytes::from_static(&[0; 1024])).await.is_err() {
                    return;
                }
            }
        });
        let body = Pieces::new(pieces.max(1) * 1024, from);
        let start = Instant::now();
        let fetcher = fetcher(direct, None);
        let answer = upload_object(&fetcher, &address(), "grant".into(), body).await;
        assert_eq!(answer, expected, "case {i}");
        assert!(start.elapsed() < NODE_CHECK_TIME * 2, "case {i}");
    }
}

/// A node that took everything and then says nothing gives its slot back,
/// before the time that the size allows is over.
#[tokio::test(start_paused = true)]
async fn an_upload_waits_three_minutes_for_its_answer() {
    const COUNT: u8 = 255;
    const PIECE: usize = 256 * 1024;
    let (_, direct) = fake(GLOBAL, None, Duration::from_secs(3600));
    let (to, from) = tokio::sync::mpsc::channel(1);
    let send = async {
        for _ in 0..COUNT {
            to.send(vec![0; PIECE].into()).await.unwrap();
        }
    };
    let size = u64::from(COUNT) * PIECE as u64;
    let start = Instant::now();
    let fetcher = fetcher(direct, None);
    let address = address();
    let upload = upload_object(&fetcher, &address, "grant".into(), Pieces::new(size, from));
    let ((), answer) = tokio::join!(send, upload);
    assert_eq!(answer, Err(NodeCheckError::Failed(Step::Upload)));
    assert!(start.elapsed() < Duration::from_secs(200));
}

/// So nobody reads a piece of a file that waits behind another one.
#[tokio::test]
async fn an_upload_without_a_slot_asks_for_no_piece() {
    let (node, direct) = fake(GLOBAL, None, Duration::ZERO);
    let _shut = node.door.lock().await;
    let (fetcher, address) = (fetcher(direct, None), address());
    let ways = [0, 1].map(|_| tokio::sync::mpsc::channel(1));
    let [(_first, one), (_second, other)] = ways;
    let [one, other] = [one, other].map(|from| Pieces::new(1024, from));
    let wanted = [one.wanted(), other.wanted()];
    let uploads = async {
        tokio::join!(
            upload_object(&fetcher, &address, "grant".into(), one),
            upload_object(&fetcher, &address, "grant".into(), other),
        )
    };
    let asked = async {
        while wanted[0].available_permits() == 0 {
            tokio::task::yield_now().await;
        }
    };
    tokio::select! {
        biased;
        _ = uploads => panic!("the node took nothing yet"),
        () = asked => {}
    }
    assert_eq!(wanted[1].available_permits(), 0);
}
