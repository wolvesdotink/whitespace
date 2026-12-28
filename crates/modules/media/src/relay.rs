//! The relay: a photo on somebody's own computer, and what a player streams of a
//! video or a sound there, reach their viewers through the hub, so whoever runs
//! the computer never sees a viewer's address. "The
//! relay" in decision 0005 (`docs/decisions/0005-connect-a-node.md`) gives the
//! rules and why.
//!
//! The hub answers each viewer by the rules of the post or the story first.
//! Only then do viewers share: those who ask while a file is on its way get
//! the same copy. No copy outlives the answers it is sent in, and no log line
//! here names a file.
//!
//! A player asks for one piece after the other. What is said below of a photo
//! holds for a piece too, but each kind has slots and memory of its own
//! ([`Lane`]).

use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use axum::body::{Body, Bytes};
use futures_util::stream;
use sqlx::PgConnection;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::{Instant, timeout, timeout_at};
use tracing::info;
use ws_core::{AppState, Reader, read_as_member};
use ws_fetch::{CheckedAddress, Egress, FetchError, Fetcher, NodeObject, Slots, check_address};
use ws_protocol::{AccountId, ContentId, MediaType, ProviderId};

use crate::error::{Code, Failure};
use crate::nodes::NodeAccess;
use crate::store::relay as store;

/// How many files the hub fetches for viewers at once, photos and pieces of
/// videos and sounds each. They are apart from
/// the slots of [`Nodes`](crate::Nodes), so a viewer never holds up a
/// publication, a lease or a check.
const FETCH_SLOTS: NonZeroU32 = NonZeroU32::new(64).unwrap();

/// How many requests to nodes a [`Relay`] has under way at most.
pub const RELAY_FETCHES: u32 = 2 * FETCH_SLOTS.get();

/// How many of them from one node.
const FETCH_SLOTS_PER_NODE: NonZeroU32 = NonZeroU32::new(4).unwrap();

/// How long a node has for a file, with the wait for a slot: less than the
/// hub's request timeout, so that the viewer hears what happened.
const FETCH_TIME: Duration = Duration::from_secs(20);

/// The memory for the files of one [`Lane`] that are fetched or sent, in units
/// of [`UNIT`] bytes: 256 MiB. A piece has at most 32 of them
/// ([`ws_video::MAX_SEGMENT_BYTES`]).
const UNITS: usize = 256;
const UNIT: u64 = 1 << 20;

/// The part of a photo that waits for the viewer's connection at once.
const PART: usize = 64 * 1024;

/// How long a viewer may take none of a photo that waits for them.
const STALLED: Duration = Duration::from_secs(30);

/// How many bytes a second a viewer takes at least, over the whole photo and
/// beyond [`STALLED`].
const SLOWEST: u64 = 64 * 1024;

/// The relay. The binary puts one into the [`AppState`] if the operator turned
/// it on. Without it both routes answer `relay_off`.
#[derive(Clone)]
pub struct Relay(Arc<Inner>);

struct Inner {
    photos: Lane,
    recordings: Lane,
    /// The photos on their way, each as long as a viewer waits for it.
    coming: Mutex<HashMap<(ProviderId, ContentId), Weak<Coming>>>,
    /// The bytes sent since [`write_relayed`] last took them, by author.
    sent: Mutex<BTreeMap<AccountId, u64>>,
}

/// What the relay has for one kind of file, so that people who watch videos
/// never take the place of those who look at photos.
struct Lane {
    access: Arc<dyn NodeAccess>,
    room: Arc<Semaphore>,
}

impl Lane {
    fn new(access: Arc<dyn NodeAccess>) -> Self {
        let room = Arc::new(Semaphore::new(UNITS));
        Self { access, room }
    }
}

/// A photo on its way. The fetch ends with the last viewer who waits.
struct Coming {
    outcome: watch::Receiver<Option<Outcome>>,
    _fetch: JoinSet<()>,
}

type Outcome = Result<Arc<Photo>, Missing>;

/// A photo the hub checked, and the memory it takes.
struct Photo {
    bytes: Vec<u8>,
    _room: OwnedSemaphorePermit,
}

/// Why there is no photo to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Missing {
    /// The node does not hold it, or holds something else.
    Gone,
    /// The node did not answer in time, or the hub has no slot or no room.
    NotNow,
}

impl From<Missing> for Failure {
    fn from(missing: Missing) -> Self {
        match missing {
            Missing::Gone => not_found(),
            Missing::NotNow => Self::refuse(
                Code::Unavailable,
                "The hub cannot bring this file now. Try again shortly.",
            ),
        }
    }
}

/// The one answer to whatever this reader does not get, so that it tells
/// nobody which posts, stories and files exist.
pub(crate) fn not_found() -> Failure {
    Failure::refuse(Code::NotFound, "The hub has no such file for this reader.")
}

/// Where a photo is and what it is, from the manifest the hub verified.
pub(crate) struct Source {
    pub(crate) provider: ProviderId,
    pub(crate) base_url: String,
    pub(crate) size: u64,
    pub(crate) media_type: MediaType,
}

/// A photo ready to send.
pub(crate) struct Relayed {
    pub(crate) size: u64,
    pub(crate) media_type: MediaType,
    pub(crate) body: Body,
}

/// Who asks for a photo.
pub(crate) enum Viewer {
    /// Somebody the hub does not know.
    Unknown(Reader),
    /// The person who signed the request.
    Person(AccountId),
}

impl Relay {
    /// A relay that reaches nodes with [`Fetcher`]s of its own over `egress`.
    ///
    /// # Errors
    ///
    /// The error of [`Fetcher::new`], such as a system without certificate
    /// roots.
    pub fn new(egress: &Egress) -> Result<Self, FetchError> {
        let photos = Slots::new(FETCH_SLOTS, FETCH_SLOTS_PER_NODE);
        let recordings = Slots::new(FETCH_SLOTS, FETCH_SLOTS_PER_NODE);
        let lane = |slots| Ok(Lane::new(Arc::new(Fetcher::new(slots, egress)?)));
        Ok(Self::with_lanes(lane(photos)?, lane(recordings)?))
    }

    /// The same, reached through `access`.
    pub fn with_access(access: Arc<dyn NodeAccess>) -> Self {
        Self::with_lanes(Lane::new(Arc::clone(&access)), Lane::new(access))
    }

    fn with_lanes(photos: Lane, recordings: Lane) -> Self {
        Self(Arc::new(Inner {
            photos,
            recordings,
            coming: Mutex::default(),
            sent: Mutex::default(),
        }))
    }

    /// The photo `id` from its `source`, together with everybody who asks for
    /// it meanwhile.
    async fn fetch(&self, id: ContentId, source: &Source) -> Outcome {
        let address = check_address(&source.base_url).map_err(|_| Missing::NotNow)?;
        let coming = self.coming(id, source, address);
        let mut outcome = coming.outcome.clone();
        let ended = outcome.wait_for(Option::is_some).await;
        ended.map_or(Err(Missing::NotNow), |ended| {
            ended.clone().unwrap_or(Err(Missing::NotNow))
        })
    }

    fn coming(&self, id: ContentId, source: &Source, address: CheckedAddress) -> Arc<Coming> {
        let mut all = self.0.coming.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|_, coming| coming.strong_count() > 0);
        let key = (source.provider, id);
        if let Some(coming) = all.get(&key).and_then(Weak::upgrade) {
            return coming;
        }
        let (sender, outcome) = watch::channel(None);
        let (inner, provider, size) = (Arc::clone(&self.0), source.provider, source.size);
        let photo = source.media_type.is_image();
        let mut fetch = JoinSet::new();
        fetch.spawn(async move {
            let lane = if photo {
                &inner.photos
            } else {
                &inner.recordings
            };
            let photo = lane.file(provider, &address, id, size).await;
            sender.send_replace(Some(photo));
        });
        let coming = Arc::new(Coming {
            outcome,
            _fetch: fetch,
        });
        all.insert(key, Arc::downgrade(&coming));
        coming
    }

    /// `photo` as the body of an answer, sent as fast as the viewer takes it.
    /// What they took counts for `author`.
    fn body(&self, author: AccountId, photo: Arc<Photo>) -> Body {
        let (sender, mut parts) = mpsc::channel::<Result<Bytes, std::io::Error>>(1);
        let relay = self.clone();
        tokio::spawn(async move {
            let size = u64::try_from(photo.bytes.len()).unwrap_or(u64::MAX);
            let whole = Duration::from_secs(size.div_ceil(SLOWEST));
            let end = Instant::now() + STALLED + whole;
            for part in photo.bytes.chunks(PART) {
                // A copy, so that a part the connection still holds does not
                // hold the photo.
                let sent = sender.send(Ok(Bytes::copy_from_slice(part)));
                let by = end.min(Instant::now() + STALLED);
                if !matches!(timeout_at(by, sent).await, Ok(Ok(()))) {
                    // The body ends early, and with it the connection.
                    return;
                }
                relay.count(author, part.len());
            }
        });
        Body::from_stream(stream::poll_fn(move |context| parts.poll_recv(context)))
    }

    fn sent(&self) -> std::sync::MutexGuard<'_, BTreeMap<AccountId, u64>> {
        self.0.sent.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn count(&self, author: AccountId, bytes: usize) {
        let mut sent = self.sent();
        let total = sent.entry(author).or_default();
        *total = total.saturating_add(u64::try_from(bytes).unwrap_or(u64::MAX));
    }
}

impl Lane {
    async fn file(
        &self,
        provider: ProviderId,
        address: &CheckedAddress,
        id: ContentId,
        size: u64,
    ) -> Outcome {
        let units = u32::try_from(size.div_ceil(UNIT)).unwrap_or(u32::MAX);
        let room = Arc::clone(&self.room).try_acquire_many_owned(units);
        let room = room.map_err(|_| Missing::NotNow)?;
        let answer = timeout(FETCH_TIME, self.access.fetch(address, id, size)).await;
        let (why, missing) = match answer {
            Ok(Ok(NodeObject::Bytes(bytes))) if ContentId::of(&bytes) == id => {
                return Ok(Arc::new(Photo {
                    bytes: bytes.into(),
                    _room: room,
                }));
            }
            Ok(Ok(NodeObject::Bytes(_))) => ("other bytes".to_owned(), Missing::Gone),
            Ok(Ok(NodeObject::OtherSize)) => ("another size".to_owned(), Missing::Gone),
            Ok(Ok(NodeObject::Absent)) => ("nothing".to_owned(), Missing::Gone),
            Ok(Err(error)) => (format!("{error:?}"), Missing::NotNow),
            Err(_) => ("too slow".to_owned(), Missing::NotNow),
        };
        info!(?provider, %why, "media: a node did not bring a file");
        Err(missing)
    }
}

/// The photo or the piece `file` of the post or the story `content` for
/// `viewer`. The hub holds no database connection while it asks the node.
pub(crate) async fn relayed(
    state: &AppState,
    content: ContentId,
    file: ContentId,
    viewer: Viewer,
) -> Result<Relayed, Failure> {
    let relay = state.extension::<Relay>().ok_or(Failure::refuse(
        Code::RelayOff,
        "This hub does not relay media. Load it from its provider.",
    ))?;
    let mut conn = state.pool().acquire().await?;
    let (author, manifest) = shown_manifest(state, &mut conn, &content, &viewer).await?;
    let source = store::source(&mut conn, &manifest, &file).await?;
    let source = source.ok_or_else(not_found)?;
    drop(conn);
    let bytes = relay.fetch(file, &source).await?;
    Ok(Relayed {
        size: source.size,
        media_type: source.media_type,
        body: relay.body(author, bytes),
    })
}

/// The author and the manifest of `content`, a post, a story or a draft that
/// `viewer` reads now. Any other content is [`not_found`].
pub(crate) async fn shown_manifest(
    state: &AppState,
    conn: &mut PgConnection,
    content: &ContentId,
    viewer: &Viewer,
) -> Result<(AccountId, ContentId), Failure> {
    let author = author(state, conn, content, viewer).await?;
    let users = state
        .manifest_users()
        .ok_or(Failure::Internal("the app has no manifest users"))?;
    let manifest = users.content_manifest(conn, content).await?;
    Ok((author, manifest.ok_or_else(not_found)?))
}

/// The account of `content`, a post, a story or a draft that `viewer` reads now.
async fn author(
    state: &AppState,
    conn: &mut PgConnection,
    content: &ContentId,
    viewer: &Viewer,
) -> Result<AccountId, Failure> {
    let person = match viewer {
        Viewer::Unknown(_) => None,
        Viewer::Person(person) => Some(person),
    };
    let ids = std::slice::from_ref(content);
    let posts = state
        .published_posts()
        .ok_or(Failure::Internal("the app has no published posts"))?;
    let found = posts.post_accounts(conn, ids, person).await?;
    let author = match found.first() {
        Some((_, author)) => *author,
        None => {
            let stories = state
                .published_stories()
                .ok_or(Failure::Internal("the app has no published stories"))?;
            let live = stories.live_among(conn, ids).await?;
            match live.first() {
                Some((_, story)) => {
                    if let Some(project) = story.project {
                        let pages = state.pages();
                        let read = read_as_member(&pages, conn, person, &[project]).await?;
                        if read.is_empty() {
                            return Err(not_found());
                        }
                    }
                    story.author
                }
                None => {
                    let drafts = state.collaboration_drafts().zip(person);
                    let (drafts, person) = drafts.ok_or_else(not_found)?;
                    let author = drafts.draft_author(state, conn, content, person).await?;
                    author.ok_or_else(not_found)?
                }
            }
        }
    };
    let standing = crate::routes::standing(state)?;
    if !standing.hidden(conn, &[author]).await?.is_empty() {
        return Err(not_found());
    }
    if let Viewer::Unknown(reader) = viewer
        && !reader.may_read(conn, &author).await?
    {
        return Err(Failure::SignInRequired);
    }
    Ok(author)
}

/// Writes how many bytes the relay sent of each author's files since the last
/// call, all in one transaction, so that no row says when somebody looked at
/// one. `ws-api` calls it every [`ws_core::VIEW_WRITE_INTERVAL`] and when it
/// stops. What it fails to write is lost, as with views.
///
/// # Errors
///
/// A description fit for a log, which names no account.
pub async fn write_relayed(state: &AppState) -> Result<(), String> {
    let Some(relay) = state.extension::<Relay>() else {
        return Ok(());
    };
    let sent = std::mem::take(&mut *relay.sent());
    if sent.is_empty() {
        return Ok(());
    }
    let metered = match crate::derivation::hub(state) {
        Ok(hub) => store::meter(&hub, "media_relay", sent).await,
        Err(failure) => Err(failure),
    };
    metered.map_err(|failure| format!("{failure:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use axum::body::HttpBody;
    use ws_fetch::{Pieces, Trial, Upload};
    use ws_protocol::http::LeaseResult;

    use crate::nodes::NodeFuture;

    /// A node that sends every photo as zeros, or never answers.
    #[derive(Default)]
    struct Zeros {
        asked: AtomicUsize,
        silent: AtomicBool,
    }

    impl NodeAccess for Zeros {
        fn check<'a>(&'a self, _: &'a CheckedAddress, _: Trial<'a>) -> NodeFuture<'a> {
            panic!("the relay checks no node")
        }

        fn confirm<'a>(&'a self, _: &'a CheckedAddress, _: ProviderId) -> NodeFuture<'a> {
            panic!("the relay checks no node")
        }

        fn fetch<'a>(
            &'a self,
            _: &'a CheckedAddress,
            _: ContentId,
            size: u64,
        ) -> NodeFuture<'a, NodeObject> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            let size = usize::try_from(size).unwrap();
            Box::pin(async move {
                if self.silent.load(Ordering::SeqCst) {
                    std::future::pending::<()>().await;
                }
                Ok(NodeObject::Bytes(vec![0; size].into()))
            })
        }

        fn upload<'a>(
            &'a self,
            _: &'a CheckedAddress,
            _: String,
            _: Pieces,
        ) -> NodeFuture<'a, Upload> {
            panic!("the relay sends nothing")
        }

        fn lease<'a>(&'a self, _: &'a CheckedAddress, _: Vec<u8>) -> NodeFuture<'a, LeaseResult> {
            panic!("the relay leases nothing")
        }
    }

    /// A photo of zeros and where it is.
    fn zeros(size: usize) -> (ContentId, Source) {
        let source = Source {
            provider: ProviderId::from_bytes([1; 32]),
            base_url: "https://node.example.org".to_owned(),
            size: u64::try_from(size).unwrap(),
            media_type: MediaType::Png,
        };
        (ContentId::of(&vec![0; size]), source)
    }

    /// The size of the next part of `body`.
    async fn next(body: &mut Body) -> Option<usize> {
        let mut body = std::pin::Pin::new(body);
        let part = std::future::poll_fn(|context| body.as_mut().poll_frame(context));
        Some(part.await?.unwrap().into_data().unwrap().len())
    }

    #[tokio::test(start_paused = true)]
    async fn viewers_share_a_photo_on_its_way_and_no_copy_stays() {
        let node = Arc::new(Zeros::default());
        let relay = Relay::with_access(node.clone());
        let (id, source) = zeros(1000);
        let ask = || relay.fetch(id, &source);
        let (first, second) = tokio::join!(ask(), ask());
        assert!(Arc::ptr_eq(&first.unwrap(), &second.unwrap()));
        assert_eq!(node.asked.load(Ordering::SeqCst), 1);
        assert_eq!(relay.0.photos.room.available_permits(), UNITS);
        drop(ask().await.unwrap());
        assert_eq!(node.asked.load(Ordering::SeqCst), 2);

        // Those who watch videos take no room of those who look at photos.
        let watched = Arc::clone(&relay.0.recordings.room);
        let watched = watched.try_acquire_many_owned(256).unwrap();
        let piece = Source {
            media_type: MediaType::Mp4,
            ..zeros(1000).1
        };
        let refused = relay.fetch(id, &piece).await;
        assert!(matches!(refused, Err(Missing::NotNow)));
        drop(ask().await.unwrap());
        drop(watched);
        drop(relay.fetch(id, &piece).await.unwrap());
        assert_eq!(node.asked.load(Ordering::SeqCst), 4);

        // A silent node holds a viewer for a while, and nothing once they left.
        node.silent.store(true, Ordering::SeqCst);
        let started = Instant::now();
        assert!(matches!(ask().await, Err(Missing::NotNow)));
        assert_eq!(started.elapsed(), FETCH_TIME);
        assert!(timeout(Duration::from_secs(1), ask()).await.is_err());
        tokio::task::yield_now().await;
        assert_eq!(relay.0.photos.room.available_permits(), UNITS);
    }

    /// The memory of the relay is what bounds it, so whoever stops reading, or
    /// reads a part just before each deadline, gives it back.
    #[tokio::test(start_paused = true)]
    async fn a_viewer_who_takes_a_photo_too_slowly_is_left() {
        let relay = Relay::with_access(Arc::new(Zeros::default()));
        let author = AccountId::from_bytes([7; 16]);
        let size = usize::try_from(UNIT).unwrap();
        let (id, source) = zeros(size);
        // Others hold the rest, so there is room for one more.
        let room = Arc::clone(&relay.0.photos.room);
        let _others = room.try_acquire_many(255).unwrap();
        for wait in [STALLED * 2, STALLED - Duration::from_secs(1)] {
            let photo = relay.fetch(id, &source).await.unwrap();
            let mut body = relay.body(author, photo);
            let refused = relay.fetch(id, &source).await;
            assert!(matches!(refused, Err(Missing::NotNow)));
            let mut taken = 0;
            while let Some(part) = next(&mut body).await {
                taken += part;
                tokio::time::sleep(wait).await;
            }
            assert!(taken < size, "{wait:?}");
            assert_eq!(room.available_permits(), 1, "{wait:?}");
        }

        // One who reads gets all of it, and those bytes count.
        relay.sent().clear();
        let photo = relay.fetch(id, &source).await.unwrap();
        let mut body = relay.body(author, photo);
        while next(&mut body).await.is_some() {}
        assert_eq!(relay.sent().get(&author), Some(&source.size));
    }
}
