//! A hub that relays photos from a node, and that node.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use sqlx::PgPool;
use tokio::sync::{Notify, Semaphore};
use ws_api::config::{Limits, RateLimits};
use ws_api::hosted::Hosted;
use ws_fetch::{CheckedAddress, FetchError, NodeCheckError, NodeObject, Pieces, Trial, Upload};
use ws_media::{NodeAccess, NodeFuture, Relay};
use ws_protocol::http::LeaseResult;
use ws_protocol::{ContentId, ProviderId};

use super::devices::Setup;

/// The path of the relay after what the hub serves everybody, for `photo` of
/// the post or the story `content`.
pub fn path(content: &str, photo: &[u8]) -> String {
    let photo = ContentId::of(photo).to_text();
    format!("/media/relay/{content}/v1/objects/{photo}")
}

/// The path of the hub's preview of `photo` in the post or the story `content`.
pub fn preview_path(content: &str, photo: &[u8]) -> String {
    let photo = ContentId::of(photo).to_text();
    format!("/media/previews/{content}/{photo}")
}

/// What the node answers for one photo.
#[derive(Clone)]
pub enum Answer {
    Bytes(Vec<u8>),
    Absent,
    Silence,
}

/// The node every photo of [`move_photos`] is at.
#[derive(Default)]
pub struct PhotoNode {
    answers: Mutex<HashMap<ContentId, Answer>>,
    asked: AtomicUsize,
    /// While set, a request waits for a permit after it said that it came.
    held: Mutex<Option<Arc<(Notify, Semaphore)>>>,
}

impl PhotoNode {
    pub fn set(&self, photo: &[u8], answer: Answer) {
        let id = ContentId::of(photo);
        self.answers.lock().unwrap().insert(id, answer);
    }

    pub fn hold(&self, photo: &[u8]) {
        self.set(photo, Answer::Bytes(photo.to_vec()));
    }

    /// How often it was asked for a photo.
    pub fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }

    /// Runs `act` while the node holds the next request it gets.
    pub async fn during(&self, act: impl Future<Output = ()>) {
        let gate = Arc::new((Notify::new(), Semaphore::new(0)));
        *self.held.lock().unwrap() = Some(gate.clone());
        gate.0.notified().await;
        *self.held.lock().unwrap() = None;
        act.await;
        gate.1.add_permits(1);
    }
}

impl NodeAccess for PhotoNode {
    fn check<'a>(&'a self, _: &'a CheckedAddress, _: Trial<'a>) -> NodeFuture<'a> {
        panic!("the relay checks no node")
    }

    fn confirm<'a>(&'a self, _: &'a CheckedAddress, _: ProviderId) -> NodeFuture<'a> {
        panic!("the relay checks no node")
    }

    fn fetch<'a>(
        &'a self,
        address: &'a CheckedAddress,
        id: ContentId,
        _: u64,
    ) -> NodeFuture<'a, NodeObject> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let held = self.held.lock().unwrap().clone();
        Box::pin(async move {
            assert_eq!(address.name(), "node.example.org");
            if let Some(gate) = held {
                gate.0.notify_one();
                gate.1.acquire().await.unwrap().forget();
            }
            let answer = self.answers.lock().unwrap().get(&id).cloned();
            match answer {
                Some(Answer::Bytes(bytes)) => Ok(NodeObject::Bytes(bytes.into())),
                Some(Answer::Silence) => Err(NodeCheckError::Unreachable(FetchError::Deadline)),
                Some(Answer::Absent) | None => Ok(NodeObject::Absent),
            }
        })
    }

    fn upload<'a>(&'a self, _: &'a CheckedAddress, _: String, _: Pieces) -> NodeFuture<'a, Upload> {
        panic!("the relay sends nothing")
    }

    fn lease<'a>(&'a self, _: &'a CheckedAddress, _: Vec<u8>) -> NodeFuture<'a, LeaseResult> {
        panic!("the relay leases nothing")
    }
}

/// Has the hub of `setup` relay photos from `node`.
pub fn relay_from(setup: &mut Setup, hosted: &Hosted, node: Arc<PhotoNode>) {
    let state = setup.state.clone();
    setup.state = state.with_extension(Relay::with_access(node));
    let limits = Limits {
        rate: RateLimits::off(),
        ..Limits::default()
    };
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let app = ws_api::app(&registry, setup.state.clone(), limits);
    let app = app.unwrap_or_else(|err| panic!("{err}"));
    setup.app = ws_api::mount_storage(app, hosted.router.clone());
}

/// Gives `photo` a preview: `small`, which the provider holds.
pub async fn give_preview(pool: &PgPool, photo: &[u8], small: &[u8]) {
    let [original, id] = [photo, small].map(|bytes| ContentId::of(bytes).to_bytes().to_vec());
    let given = sqlx::query(
        "INSERT INTO media.previews (original, content_id, size, waits_until)
         VALUES ($1, $2, $3, 0)",
    );
    let given = given.bind(original).bind(id);
    let given = given.bind(i64::try_from(small.len()).unwrap());
    given
        .execute(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
}

/// Records every photo registered so far as one at the node.
pub async fn move_photos(pool: &PgPool) {
    let moved = sqlx::raw_sql(
        "INSERT INTO media.delist_feeds VALUES (decode(repeat('6e', 32), 'hex'))
         ON CONFLICT DO NOTHING;
         INSERT INTO media.nodes
             (provider_id, identity_key, base_url, issued_at, answered_at, check_at)
         VALUES (decode(repeat('6e', 32), 'hex'), decode(repeat('00', 1953), 'hex'),
                 'https://node.example.org', 0, 0, 0)
         ON CONFLICT DO NOTHING;
         UPDATE media.leases SET provider_id = decode(repeat('6e', 32), 'hex')",
    );
    moved
        .execute(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
}
