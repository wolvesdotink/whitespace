//! The storage nodes people connect: the steps of a connect. Decision 0005
//! (`docs/decisions/0005-connect-a-node.md`) gives the rules, the crate
//! README what a person sees.

use std::future::Future;
use std::num::NonZeroU32;
use std::pin::Pin;
use std::sync::Arc;

use tracing::info;
use ws_core::AppState;
use ws_crypto::VerifyingKey;
use ws_fetch::{CheckedAddress, FetchError, Fetcher, NodeCheckError, Slots, Trial, check_node};
use ws_protocol::{AccountId, KeyId};

use crate::RenewError;
use crate::error::{Code, Failure};
use crate::hosted::HostedMedia;
use crate::store::nodes::{self as store, ConnectedNode, Start};

/// How many requests to nodes run at once. None of these answers is larger
/// than a lease batch's, so the memory is small.
const FETCH_SLOTS: NonZeroU32 = NonZeroU32::new(32).unwrap();

/// How many of them go to one name.
const FETCH_SLOTS_PER_NODE: NonZeroU32 = NonZeroU32::new(2).unwrap();

/// What a node answered to a check.
pub type NodeFuture<'a> = Pin<Box<dyn Future<Output = Result<(), NodeCheckError>> + Send + 'a>>;

/// The way to a node, as the module uses it. [`Fetcher`] implements it.
pub trait NodeAccess: Send + Sync + 'static {
    /// [`ws_fetch::check_node`].
    fn check<'a>(&'a self, address: &'a CheckedAddress, trial: Trial<'a>) -> NodeFuture<'a>;
}

impl NodeAccess for Fetcher {
    fn check<'a>(&'a self, address: &'a CheckedAddress, trial: Trial<'a>) -> NodeFuture<'a> {
        Box::pin(async move { check_node(self, address, &trial).await })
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
    /// Nodes of the hub with this root key, reached with a [`Fetcher`].
    ///
    /// # Errors
    ///
    /// The error of [`Fetcher::new`], such as a system without certificate
    /// roots.
    pub fn new(hub_root: &VerifyingKey) -> Result<Self, FetchError> {
        let slots = Slots::new(FETCH_SLOTS, FETCH_SLOTS_PER_NODE);
        Ok(Self::with_access(hub_root, Arc::new(Fetcher::new(slots)?)))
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

/// Removes the records of nodes that nothing needs any more: no account
/// uploads there, no live manifest names the node, and no connect code can
/// come back. The binary calls this every
/// [`RENEW_INTERVAL_SECS`](crate::RENEW_INTERVAL_SECS).
///
/// # Errors
///
/// A [`RenewError`] if the app has no key directory or the database fails.
pub async fn drop_unused_nodes(state: &AppState) -> Result<(), RenewError> {
    let dropped =
        async { store::drop_unused(state.pool(), crate::routes::directory(state)?).await };
    dropped
        .await
        .map_err(|failure| RenewError(format!("{failure:?}")))
}
