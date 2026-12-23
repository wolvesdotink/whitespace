//! The storage nodes people connect: the steps of a connect, and the daily
//! check of every connected node. Decision 0005
//! (`docs/decisions/0005-connect-a-node.md`) gives the rules, the crate
//! README what a person sees.

use std::future::Future;
use std::num::NonZeroU32;
use std::pin::Pin;
use std::sync::Arc;

use tokio::task::JoinSet;
use tracing::{info, warn};
use ws_core::AppState;
use ws_crypto::VerifyingKey;
use ws_fetch::{
    CheckedAddress, Egress, FetchError, Fetcher, NodeCheckError, Slots, Trial, check_address,
    check_node, confirm_provider,
};
use ws_protocol::{AccountId, KeyId, ProviderId};

use crate::RenewError;
use crate::error::{Code, Failure};
use crate::hosted::HostedMedia;
use crate::store::nodes::{self as store, ConnectedNode, DueNode, Found, Start};

/// How many requests to nodes run at once. The daily check uses at most 8
/// of them, so connects always find some. None of these answers is larger
/// than a lease batch's, so the memory is small.
const FETCH_SLOTS: NonZeroU32 = NonZeroU32::new(32).unwrap();

/// How many of them go to one name.
const FETCH_SLOTS_PER_NODE: NonZeroU32 = NonZeroU32::new(2).unwrap();

/// What a node answered to a check.
pub type NodeFuture<'a> = Pin<Box<dyn Future<Output = Result<(), NodeCheckError>> + Send + 'a>>;

/// The way to a node, as the module uses it. [`Fetcher`] implements it.
pub trait NodeAccess: Send + Sync + 'static {
    /// [`ws_fetch::check_node`], at connect time.
    fn check<'a>(&'a self, address: &'a CheckedAddress, trial: Trial<'a>) -> NodeFuture<'a>;

    /// [`ws_fetch::confirm_provider`], once a day after that.
    fn confirm<'a>(&'a self, address: &'a CheckedAddress, provider: ProviderId) -> NodeFuture<'a>;
}

impl NodeAccess for Fetcher {
    fn check<'a>(&'a self, address: &'a CheckedAddress, trial: Trial<'a>) -> NodeFuture<'a> {
        Box::pin(async move { check_node(self, address, &trial).await })
    }

    fn confirm<'a>(&'a self, address: &'a CheckedAddress, provider: ProviderId) -> NodeFuture<'a> {
        Box::pin(confirm_provider(self, address, provider))
    }
}

/// What the module needs to connect nodes. The binary puts one into the
/// [`AppState`]. Without it nobody can connect a node.
#[derive(Clone)]
pub struct Nodes {
    hub_root: KeyId,
    access: Arc<dyn NodeAccess>,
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
        let slots = Slots::new(FETCH_SLOTS, FETCH_SLOTS_PER_NODE);
        let fetcher = Fetcher::new(slots, egress)?;
        Ok(Self::with_access(hub_root, Arc::new(fetcher)))
    }

    /// The same, reached through `access`.
    pub fn with_access(hub_root: &VerifyingKey, access: Arc<dyn NodeAccess>) -> Self {
        Self {
            hub_root: KeyId::of(hub_root),
            access,
        }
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

/// Connects the node of a connect code to `account`: checks the code,
/// checks the node while it holds no lock and no database connection, and
/// records it after it checked again under the locks.
pub(crate) async fn connect(
    state: &AppState,
    hosted: &HostedMedia,
    account: AccountId,
    code: &str,
) -> Result<ConnectedNode, Failure> {
    let nodes = state.extension::<Nodes>().ok_or(Failure::refuse(
        Code::Unavailable,
        "This hub cannot reach storage nodes now.",
    ))?;
    let pool = state.pool();
    let directory = crate::routes::directory(state)?;
    let accounts = crate::routes::standing(state)?;
    let start = store::start_connect(pool, directory, accounts, &nodes.hub_root, account, code);
    let attempt = match start.await? {
        Start::Connected(node) => return Ok(node),
        Start::Check(attempt) => attempt,
    };
    let trial = Trial {
        grant_key: hosted.grant_key.signing_key(),
        provider: attempt.provider,
        account,
        now: attempt.started_at,
    };
    let (failure, counts) = match nodes.access.check(&attempt.address, trial).await {
        Ok(()) => match store::finish_connect(pool, directory, accounts, &attempt).await {
            Ok(node) => return Ok(node),
            Err(failure) => (failure, false),
        },
        Err(error) => {
            info!(provider = ?attempt.provider, ?error, "media: a node did not pass its check");
            refusal(&error)
        }
    };
    store::end_connect(pool, &attempt, counts).await?;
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
