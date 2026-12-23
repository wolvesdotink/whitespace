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
    tls: TlsAcceptor,
}

fn problem(code: &str) -> (u16, Vec<u8>) {
    (403, format!(r#"{{"code":"{code}"}}"#).into_bytes())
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
) -> (Arc<FakeNode>, impl Fn() -> Direct + Send + 'static) {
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
    let slots = Slots::new(NonZeroU32::MIN, NonZeroU32::MIN);
    let socket = std::env::temp_dir().join(format!("ws-fetch-{}.sock", std::process::id()));
    let fetcher = if confined {
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        tokio::spawn(async move {
            while let Ok((hub, _)) = listener.accept().await {
                let _ = serve_with(hub, || Ok(direct())).await;
            }
        });
        Fetcher::new(slots, &Egress::Process(socket.clone())).unwrap()
    } else {
        Fetcher::with_direct(direct(), slots)
    };
    let trial = Trial {
        grant_key: &grant_key,
        provider: PROVIDER,
        account: AccountId::from_bytes([1; 16]),
        now: NOW,
    };
    let address = check_address(&format!("https://{NAME}")).unwrap();
    let checked = check_node(&fetcher, &address, &trial).await;
    if confined {
        std::fs::remove_file(socket).unwrap();
    }
    let asked = node.asked.lock().unwrap().clone();
    (checked, asked)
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
