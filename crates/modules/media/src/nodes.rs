//! The storage nodes people connect: the steps of a connect, the daily check
//! of every connected node, and the renewal of the leases at nodes. Decision 0005
//! (`docs/decisions/0005-connect-a-node.md`) gives the rules, the crate
//! README what a person sees.

use std::collections::HashMap;
use std::future::Future;
use std::num::NonZeroU32;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;
use tracing::{error, info, warn};
use ws_core::AppState;
use ws_crypto::VerifyingKey;
use ws_fetch::{
    CheckedAddress, Egress, FetchError, Fetcher, NodeCheckError, NodeObject, Pieces, Slots, Trial,
    Upload, check_address, check_node, confirm_provider, deliver_lease, fetch_object,
    upload_object,
};
use ws_protocol::http::LeaseResult;
use ws_protocol::{
    AccountId, ContentId, KeyId, Manifest, ObjectEntry, ProviderId, SignedLease, UnixTime,
};

use crate::acting::Acting;
use crate::env::Env;
use crate::error::{Code, Failure};
use crate::hosted::{Fetched, HostedMedia};
use crate::keys::GrantKey;
use crate::store::nodes::{self as store, ConnectedNode, DueNode, Found, Start};
use crate::store::publish::gather;
use crate::store::{Due, RENEW_BATCH, RenewReport, renew_due};
use crate::video::VIDEO_TYPES;
use crate::{RENEW_INTERVAL_SECS, RenewError, text};

/// How many requests to nodes run at once. The daily check and the renewals
/// use at most 8 of them each. Objects to scan can take the others, and then a
/// connect waits for one.
const FETCH_SLOTS: NonZeroU32 = NonZeroU32::new(32).unwrap();

/// How many of them go to one name.
const FETCH_SLOTS_PER_NODE: NonZeroU32 = NonZeroU32::new(2).unwrap();

/// How many files the hub sends to nodes at once, apart from
/// [`FETCH_SLOTS`]: a large one to a slow line holds its slot for an hour.
const SEND_SLOTS: NonZeroU32 = NonZeroU32::new(32).unwrap();

/// How many requests to nodes [`Nodes`] has under way at most.
pub const NODE_FETCHES: u32 = FETCH_SLOTS.get() + SEND_SLOTS.get();

/// The memory for objects from nodes that are fetched or wait for their scan,
/// in units of [`UNIT`] bytes: 512 MiB.
const UNITS: usize = 512;
const UNIT: u64 = 1 << 20;

/// How long a registration waits for the objects of its manifest before it
/// answers `scan_pending`: with the lease after it, inside the request
/// timeout.
const PATIENCE: Duration = Duration::from_secs(5);

/// When the app asks again. A registration may take a request each 20 seconds
/// for long, by its rate limit class, and this and [`PATIENCE`] stay within
/// what an object at the slowest rate takes.
const ASK_AGAIN_SECS: u64 = 10;

/// How long a job's outcome waits for the app to ask. After that the next
/// registration starts afresh: a failure then says nothing about the node now.
const KEPT: Duration = Duration::from_secs(120);

/// At how many nodes the hub renews leases at once.
const RENEWING_NODES: usize = 8;

/// How long one pass renews leases at one node. A slow node with many gets
/// the rest in the next pass, those that end first before the others.
const RENEW_TIME: Duration = Duration::from_secs(RENEW_INTERVAL_SECS);

/// What a node answered.
pub type NodeFuture<'a, T = ()> =
    Pin<Box<dyn Future<Output = Result<T, NodeCheckError>> + Send + 'a>>;

/// The way to a node, as the module uses it. [`Fetcher`] implements it.
pub trait NodeAccess: Send + Sync + 'static {
    /// [`ws_fetch::check_node`], at connect time.
    fn check<'a>(&'a self, address: &'a CheckedAddress, trial: Trial<'a>) -> NodeFuture<'a>;

    /// [`ws_fetch::confirm_provider`], once a day after that.
    fn confirm<'a>(&'a self, address: &'a CheckedAddress, provider: ProviderId) -> NodeFuture<'a>;

    /// [`ws_fetch::fetch_object`].
    fn fetch<'a>(
        &'a self,
        address: &'a CheckedAddress,
        id: ContentId,
        size: u64,
    ) -> NodeFuture<'a, NodeObject>;

    /// [`ws_fetch::upload_object`].
    fn upload<'a>(
        &'a self,
        address: &'a CheckedAddress,
        grant: String,
        body: Pieces,
    ) -> NodeFuture<'a, Upload>;

    /// [`ws_fetch::deliver_lease`].
    fn lease<'a>(
        &'a self,
        address: &'a CheckedAddress,
        envelope: Vec<u8>,
    ) -> NodeFuture<'a, LeaseResult>;
}

impl NodeAccess for Fetcher {
    fn check<'a>(&'a self, address: &'a CheckedAddress, trial: Trial<'a>) -> NodeFuture<'a> {
        Box::pin(async move { check_node(self, address, &trial).await })
    }

    fn confirm<'a>(&'a self, address: &'a CheckedAddress, provider: ProviderId) -> NodeFuture<'a> {
        Box::pin(confirm_provider(self, address, provider))
    }

    fn fetch<'a>(
        &'a self,
        address: &'a CheckedAddress,
        id: ContentId,
        size: u64,
    ) -> NodeFuture<'a, NodeObject> {
        Box::pin(fetch_object(self, address, id, size))
    }

    fn upload<'a>(
        &'a self,
        address: &'a CheckedAddress,
        grant: String,
        body: Pieces,
    ) -> NodeFuture<'a, Upload> {
        Box::pin(upload_object(self, address, grant, body))
    }

    fn lease<'a>(
        &'a self,
        address: &'a CheckedAddress,
        envelope: Vec<u8>,
    ) -> NodeFuture<'a, LeaseResult> {
        Box::pin(deliver_lease(self, address, envelope))
    }
}

/// The way to people's storage nodes. The binary puts one into the
/// [`AppState`]. Nobody connects a node without it, nor before
/// [`Nodes::with_uploads`].
#[derive(Clone)]
pub struct Nodes {
    hub_root: KeyId,
    access: Arc<dyn NodeAccess>,
    /// The same way, with the slots for what the hub sends.
    sending: Arc<dyn NodeAccess>,
    uploads: bool,
    patience: Duration,
    room: Arc<Semaphore>,
    jobs: Arc<Mutex<HashMap<(AccountId, Work), Job>>>,
}

/// What a [`Job`] does. An account has one of each at a time, so its photos
/// never wait for a video, which can take hours on a slow line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Work {
    /// Fetches and scans the photos of a manifest that has nothing else.
    Photos,
    /// The same for one with a video or a file of sound, and sends these.
    Recordings,
    /// Sends what a player streams of the videos of a registered manifest.
    Pieces,
}

/// The work for the registration of one manifest at a node, which goes on when
/// the request ends.
struct Job {
    manifest: ContentId,
    outcome: watch::Receiver<Option<(Instant, Result<(), Refusal>)>>,
}

/// The code, detail and objects of a [`Failure::Refused`].
type Refusal = (Code, &'static str, Vec<ContentId>);

impl Job {
    fn runs(&self) -> bool {
        self.outcome.has_changed().is_ok()
    }

    /// Whether its outcome came too long ago, or never came.
    fn is_stale(&self) -> bool {
        let outcome = self.outcome.borrow();
        !self.runs() && outcome.as_ref().is_none_or(|(at, _)| at.elapsed() >= KEPT)
    }
}

impl Nodes {
    /// Nodes of the hub with this root key, reached with a [`Fetcher`] over
    /// `egress`.
    ///
    /// # Errors
    ///
    /// The error of [`Fetcher::new`], such as a system without certificate
    /// roots.
    pub fn new(hub_root: &VerifyingKey, egress: &Egress) -> Result<Self, FetchError> {
        let fetching = Slots::new(FETCH_SLOTS, FETCH_SLOTS_PER_NODE);
        let sending = Slots::new(SEND_SLOTS, FETCH_SLOTS_PER_NODE);
        let mut nodes = Self::with_access(hub_root, Arc::new(Fetcher::new(fetching, egress)?));
        nodes.sending = Arc::new(Fetcher::new(sending, egress)?);
        Ok(nodes)
    }

    /// The same, reached through `access`.
    pub fn with_access(hub_root: &VerifyingKey, access: Arc<dyn NodeAccess>) -> Self {
        Self {
            hub_root: KeyId::of(hub_root),
            sending: Arc::clone(&access),
            access,
            uploads: false,
            patience: PATIENCE,
            room: Arc::new(Semaphore::new(UNITS)),
            jobs: Arc::default(),
        }
    }

    /// The same, open: people connect nodes, and the new uploads of an account
    /// that did go to its node. What is at nodes already is renewed and served
    /// either way, and an account that has a node can give it a new address.
    pub fn with_uploads(mut self) -> Self {
        self.uploads = true;
        self
    }

    /// Whether [`Nodes::with_uploads`] opened them.
    pub fn is_open(&self) -> bool {
        self.uploads
    }

    /// The same, with registrations that wait `patience` for a node before they
    /// answer `scan_pending`, instead of 5 seconds. For tests, which must not
    /// depend on how fast the machine is.
    pub fn with_patience(mut self, patience: Duration) -> Self {
        self.patience = patience;
        self
    }

    fn jobs(&self) -> std::sync::MutexGuard<'_, HashMap<(AccountId, Work), Job>> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `work` for the registration of `manifest` by the account of `job`,
    /// unless it runs already, and waits its patience for the outcome.
    pub(crate) async fn once(
        &self,
        job: (AccountId, Work),
        manifest: ContentId,
        work: impl Future<Output = Result<(), Failure>> + Send + 'static,
    ) -> Result<(), Failure> {
        let mut outcome = {
            let mut jobs = self.jobs();
            jobs.retain(|_, job| !job.is_stale());
            match jobs.get(&job) {
                Some(job) if job.manifest == manifest => job.outcome.clone(),
                Some(job) if job.runs() => return Err(pending(Vec::new())),
                _ => {
                    let (sender, outcome) = watch::channel(None);
                    tokio::spawn(async move {
                        let outcome = work.await.map_err(refusal_of);
                        sender.send_replace(Some((Instant::now(), outcome)));
                    });
                    let running = Job {
                        manifest,
                        outcome: outcome.clone(),
                    };
                    jobs.insert(job, running);
                    outcome
                }
            }
        };
        let ended = outcome.wait_for(Option::is_some);
        let Ok(ended) = tokio::time::timeout(self.patience, ended).await else {
            return Err(pending(Vec::new()));
        };
        let ended = ended.map(|ended| ended.clone()).ok().flatten();
        let mut jobs = self.jobs();
        if jobs.get(&job).is_some_and(|job| job.manifest == manifest) {
            jobs.remove(&job);
        }
        let (_, ended) = ended.ok_or(Failure::Internal("the job of a registration ended"))?;
        ended.map_err(|(code, detail, objects)| Failure::about(code, detail, objects))
    }
}

/// The answer while the hub still works on what is at a node or goes there.
pub(crate) fn pending(objects: Vec<ContentId>) -> Failure {
    Failure::Refused {
        code: Code::ScanPending,
        detail: "The hub still checks these files, or sends them to the node. Wait and ask \
                 again; upload nothing again.",
        objects,
        retry_after: ASK_AGAIN_SECS,
    }
}

/// What a person learns of `failure`, which the log keeps if it is the hub's.
fn refusal_of(failure: Failure) -> Refusal {
    match failure {
        Failure::Refused {
            code,
            detail,
            objects,
            ..
        } => (code, detail, objects),
        failure => {
            error!(?failure, "media: a registration at a node failed");
            let detail = "The hub could not check these files. Try again shortly.";
            (Code::Unavailable, detail, Vec::new())
        }
    }
}

/// The node `account` uploads to, or `None` for hosted storage.
pub(crate) async fn target(state: &AppState, account: &AccountId) -> Result<Option<Node>, Failure> {
    let Some(nodes) = state.extension::<Nodes>().filter(|nodes| nodes.is_open()) else {
        return Ok(None);
    };
    let mut conn = state.pool().acquire().await?;
    let target = store::target(&mut conn, account).await?;
    Ok(target.map(|(provider, base_url, suspended)| Node {
        nodes: nodes.clone(),
        provider,
        base_url,
        suspended,
    }))
}

/// The node that holds the manifest `manifest_id`, or `None` for one at the
/// hosted provider. With `waiting`, only if a video or a file of sound of it
/// has no derivation yet.
pub(crate) async fn holder(
    nodes: Option<&Nodes>,
    pool: &sqlx::PgPool,
    manifest_id: &ContentId,
    waiting: bool,
) -> Result<Option<Node>, Failure> {
    let found = store::holder(pool, manifest_id, waiting).await?;
    let Some((provider, base_url, suspended)) = found else {
        return Ok(None);
    };
    // A binary that lost its way to the nodes sends nothing there.
    Ok(Some(Node {
        nodes: nodes.cloned().ok_or_else(silent)?,
        provider,
        base_url,
        suspended,
    }))
}

/// A connected node and the way to it.
#[derive(Clone)]
pub(crate) struct Node {
    pub(crate) nodes: Nodes,
    pub(crate) provider: ProviderId,
    pub(crate) base_url: String,
    suspended: bool,
}

impl Node {
    /// Where the node is, unless it is suspended or a rule of the hub became
    /// stricter since it connected.
    pub(crate) fn address(&self) -> Result<CheckedAddress, Failure> {
        let address = check_address(&self.base_url).ok();
        address.filter(|_| !self.suspended).ok_or_else(silent)
    }

    /// Runs [`gather`] for `manifest` in a job that outlives the request.
    /// Answers `scan_pending` while it goes on.
    pub(crate) async fn gathered(
        &self,
        state: &AppState,
        manifest: &Manifest,
        manifest_id: ContentId,
    ) -> Result<(), Failure> {
        let (state, node, objects) = (state.clone(), self.clone(), manifest.clone());
        let types = manifest.objects().iter().map(ObjectEntry::media_type);
        let kind = if types.into_iter().any(|kind| VIDEO_TYPES.contains(&kind)) {
            Work::Recordings
        } else {
            Work::Photos
        };
        let work = async move {
            let hub = crate::derivation::hub(&state)?;
            gather(&hub, &node, &objects, &manifest_id).await
        };
        let job = (manifest.account(), kind);
        self.nodes.once(job, manifest_id, work).await
    }

    /// Waits until the hub has room for an object of `size` bytes, and holds
    /// it until the result is dropped.
    pub(crate) async fn room_for(&self, size: u64) -> Result<OwnedSemaphorePermit, Failure> {
        let units = u32::try_from(size.div_ceil(UNIT)).unwrap_or(u32::MAX);
        let room = Arc::clone(&self.nodes.room).acquire_many_owned(units).await;
        room.map_err(|_| Failure::Internal("the room for objects was closed"))
    }

    /// Fetches the object `id` of `size` bytes and verifies it.
    pub(crate) async fn fetch(&self, id: ContentId, size: u64) -> Result<Fetched, Failure> {
        let address = self.address()?;
        let object = self.nodes.access.fetch(&address, id, size).await;
        Ok(match object.map_err(|error| self.failed(&error))? {
            NodeObject::Bytes(bytes) if ContentId::of(&bytes) == id => {
                Fetched::Verified(bytes.into())
            }
            NodeObject::Bytes(_) => Fetched::HashMismatch,
            NodeObject::Absent => Fetched::Absent,
            NodeObject::OtherSize => Fetched::SizeMismatch,
        })
    }

    /// Uploads the object that `body` brings, under `grant`, an envelope that
    /// the hub signed for this node.
    pub(crate) async fn upload(&self, grant: &[u8], body: Pieces) -> Result<(), Failure> {
        let address = self.address()?;
        let grant = text::base64(grant);
        let stored = self.nodes.sending.upload(&address, grant, body).await;
        match stored.map_err(|error| self.failed(&error))? {
            Upload::Stored => Ok(()),
            Upload::NoMore => Err(full()),
        }
    }

    /// Delivers `lease`, which `key` signed at `issued_at` for this node, and
    /// returns the objects the node reports absent. Over HTTP the lease applies
    /// to every object it lists, absent ones too. The caller holds no lock and
    /// no connection meanwhile.
    pub(crate) async fn deliver(
        &self,
        key: &GrantKey,
        lease: &SignedLease,
        issued_at: UnixTime,
    ) -> Result<Vec<ContentId>, Failure> {
        let verified = lease
            .verify(key.verifying_key(), &self.provider, issued_at)
            .map_err(|_| Failure::Internal("the hub's own lease does not verify"))?;
        let address = self.address()?;
        let envelope = lease.as_bytes().to_vec();
        let answer = self.nodes.access.lease(&address, envelope).await;
        match answer.map_err(|error| self.failed(&error))? {
            LeaseResult::Acknowledged(ack) => ack.absent(&verified).map_err(|error| {
                warn!(provider = ?self.provider, %error, "media: a node's acknowledgement does not check");
                silent()
            }),
            LeaseResult::Refused(code) => {
                warn!(provider = ?self.provider, %code, "media: a node refused a lease");
                Err(match code.as_str() {
                    "storage_full" => full(),
                    "wrong_signer" | "account_not_served" => not_served(),
                    _ => silent(),
                })
            }
        }
    }

    /// What a person learns of `error`: never why the hub cannot reach a node.
    fn failed(&self, error: &NodeCheckError) -> Failure {
        warn!(provider = ?self.provider, ?error, "media: a node did not do what the hub asked");
        match error {
            NodeCheckError::NotTrusted => not_served(),
            NodeCheckError::Busy | NodeCheckError::Hub(_) => Failure::refuse(
                Code::Unavailable,
                "The hub cannot reach storage nodes now. Try again shortly.",
            ),
            NodeCheckError::Unreachable(_)
            | NodeCheckError::WrongProvider
            | NodeCheckError::Failed(_) => silent(),
        }
    }
}

/// The refusal for a node that does not answer, answers nonsense, or is
/// suspended: the hub does not say which.
pub(crate) fn silent() -> Failure {
    Failure::refuse(
        Code::NodeUnreachable,
        "The hub cannot use the node of this account now.",
    )
}

fn full() -> Failure {
    Failure::refuse(
        Code::NodeFull,
        "The node of this account takes no more now.",
    )
}

fn not_served() -> Failure {
    Failure::refuse(
        Code::NodeRefused,
        "The node does not serve this account for this hub.",
    )
}

/// Renews the leases at nodes that are due, at half their term, at
/// [`RENEWING_NODES`] nodes at once: nodes that passed their last check
/// first, so that silent ones hold up nobody. The first request a node does
/// not answer ends its pass, and the next pass tries again. Skips a suspended
/// node. The binary calls this every
/// [`RENEW_INTERVAL_SECS`], in a task of its own. Several
/// processes may call it at once.
///
/// # Errors
///
/// A [`RenewError`] if the app has no key directory or the database fails.
pub async fn renew_node_leases(state: &AppState) -> Result<(), RenewError> {
    run_renewals(state, |_| Ok(Due::ByClock))
        .await
        .map_err(|failure| RenewError(format!("{failure:?}")))
}

/// What [`renew_reversed`](crate::renew_reversed) does, for the leases at
/// nodes, in a task of its own, since a slow node would hold up the others.
///
/// # Errors
///
/// As [`renew_node_leases`].
pub async fn renew_reversed_at_nodes(state: &AppState) -> Result<(), RenewError> {
    run_renewals(state, Due::by_reversal)
        .await
        .map_err(|failure| RenewError(format!("{failure:?}")))
}

async fn run_renewals(
    state: &AppState,
    which: fn(&AppState) -> Result<Due<'_>, Failure>,
) -> Result<(), Failure> {
    let (Some(nodes), Some(hosted)) =
        (state.extension::<Nodes>(), state.extension::<HostedMedia>())
    else {
        return Ok(());
    };
    let directory = crate::routes::directory(state)?;
    let due = store::due_leases(state.pool(), directory, which(state)?).await?;
    let mut due = due.into_iter().map(|(provider, base_url)| Node {
        nodes: nodes.clone(),
        provider,
        base_url,
        suspended: false,
    });
    let mut passes = JoinSet::new();
    loop {
        while passes.len() < RENEWING_NODES
            && let Some(node) = due.next()
        {
            let (state, hosted) = (state.clone(), hosted.clone());
            passes.spawn(async move {
                let directory = crate::routes::directory(&state)?;
                let env = Env::default();
                let pass = renew_due(
                    state.pool(),
                    directory,
                    &hosted,
                    Some(&node),
                    which(&state)?,
                    RENEW_BATCH,
                    &env,
                );
                match tokio::time::timeout(RENEW_TIME, pass).await {
                    Ok(report) => log_pass(&node, &report?),
                    Err(_) => warn!(provider = ?node.provider, "media: a node is slow to renew"),
                }
                Ok::<_, Failure>(())
            });
        }
        let Some(done) = passes.join_next().await else {
            return Ok(());
        };
        done.map_err(|_| Failure::Internal("a pass of a node ended"))??;
    }
}

fn log_pass(node: &Node, report: &RenewReport) {
    if *report != RenewReport::default() {
        info!(provider = ?node.provider, ?report, "media: renewed the leases at a node");
    }
}

/// The refusal for a node that did not pass, and whether the attempt counts
/// against the daily limit: only a failure that is the node's does. The
/// refusal is the same whatever the [`FetchError`] inside says.
fn refusal(error: &NodeCheckError) -> (Failure, bool) {
    let (code, detail, counts) = match error {
        NodeCheckError::Unreachable(_) => (
            Code::NodeUnreachable,
            "The hub cannot reach the node's address.",
            true,
        ),
        NodeCheckError::WrongProvider => (
            Code::NodeMismatch,
            "The address does not answer as the node that signed the code.",
            true,
        ),
        NodeCheckError::NotTrusted => (
            Code::NodeRefused,
            "The node does not serve this account for this hub.",
            true,
        ),
        NodeCheckError::Failed(_) => (
            Code::NodeCheckFailed,
            "The node did not take, keep and return a test object.",
            true,
        ),
        NodeCheckError::Busy | NodeCheckError::Hub(_) => (
            Code::Unavailable,
            "The hub cannot check a node now. Try again shortly.",
            false,
        ),
    };
    (Failure::refuse(code, detail), counts)
}

/// Connects the node of a connect code to the account `acting` names: checks the code,
/// checks the node while it holds no lock and no database connection, and
/// records it after it checked again under the locks.
pub(crate) async fn connect(
    acting: &Acting<'_>,
    hosted: &HostedMedia,
    code: &str,
) -> Result<ConnectedNode, Failure> {
    let state = acting.state;
    let nodes = state.extension::<Nodes>().ok_or(Failure::refuse(
        Code::Unavailable,
        "This hub cannot reach storage nodes now.",
    ))?;
    let directory = crate::routes::directory(state)?;
    let start = store::start_connect(acting, directory, &nodes.hub_root, nodes.is_open(), code);
    let attempt = match start.await? {
        Start::Connected(node) => return Ok(node),
        Start::Check(attempt) => attempt,
    };
    let trial = Trial {
        grant_key: hosted.grant_key.signing_key(),
        provider: attempt.provider,
        account: acting.account,
        now: attempt.started_at,
    };
    let (failure, counts) = match nodes.access.check(&attempt.address, trial).await {
        Ok(()) => match store::finish_connect(acting, directory, &attempt).await {
            Ok(node) => return Ok(node),
            Err(failure) => (failure, false),
        },
        Err(error) => {
            info!(provider = ?attempt.provider, ?error, "media: a node did not pass its check");
            refusal(&error)
        }
    };
    store::end_connect(state.pool(), &attempt, counts).await?;
    Err(failure)
}

/// Checks every connected node whose check is due, and removes the records
/// of nodes nothing needs any more. A node that fails stays connected: its
/// owner sees since when it has not answered. The binary calls this every
/// [`RENEW_INTERVAL_SECS`](crate::RENEW_INTERVAL_SECS), in a task of its
/// own, so that slow nodes never hold up a renewal. Several processes may
/// call it at once.
///
/// # Errors
///
/// A [`RenewError`] if the app has no key directory or the database fails.
pub async fn check_nodes(state: &AppState) -> Result<(), RenewError> {
    run_checks(state)
        .await
        .map_err(|failure| RenewError(format!("{failure:?}")))
}

async fn run_checks(state: &AppState) -> Result<(), Failure> {
    let directory = crate::routes::directory(state)?;
    store::drop_unused(state.pool(), directory).await?;
    let Some(nodes) = state.extension::<Nodes>() else {
        return Ok(());
    };
    loop {
        let due = store::take_due(state.pool(), directory).await?;
        if due.is_empty() {
            return Ok(());
        }
        let mut checks = JoinSet::new();
        for node in due {
            let access = Arc::clone(&nodes.access);
            checks.spawn(async move { (check(access.as_ref(), &node).await, node) });
        }
        while let Some(done) = checks.join_next().await {
            let (found, node) = done.map_err(|_| Failure::Internal("a check of a node ended"))?;
            if let Some(found) = found {
                store::record_check(state.pool(), directory, &node, found).await?;
            }
        }
    }
}

/// What a check of `node` finds, or `None` if the hub could not make it.
async fn check(access: &dyn NodeAccess, node: &DueNode) -> Option<Found> {
    let result = match check_address(&node.base_url) {
        Ok(address) => access.confirm(&address, node.provider).await,
        // A rule of the hub became stricter since the node connected.
        Err(_) => Err(NodeCheckError::Unreachable(FetchError::AddressNotGlobal)),
    };
    let error = match result {
        Ok(()) => return Some(Found::Answered),
        Err(error) => error,
    };
    warn!(provider = ?node.provider, ?error, "media: a connected node did not pass its check");
    match error {
        NodeCheckError::Busy | NodeCheckError::Hub(_) => None,
        NodeCheckError::Unreachable(FetchError::AddressNotGlobal) => Some(Found::Forbidden),
        NodeCheckError::Unreachable(_)
        | NodeCheckError::WrongProvider
        | NodeCheckError::NotTrusted
        | NodeCheckError::Failed(_) => Some(Found::Silent),
    }
}
