//! What the hub asks a node: the check at connect time, which is checks 3
//! and 4 of "The hub's checks" in `docs/decisions/0005-connect-a-node.md`,
//! the daily one, an object to scan, an object to keep, and a lease.

use std::time::Duration;

use bytes::Bytes;
use hyper::Method;
use tokio::time::Instant;
use ws_protocol::http::{GRANT_HEADER, LeaseBatch, LeaseResult, ProviderDescription};
use ws_protocol::limits::{
    MAX_ACKNOWLEDGEMENT_LEN, MAX_EXTENSION_LIST_LEN, MAX_GRANT_LIFETIME_SECS, MAX_PROTOCOL_VERSIONS,
};
use ws_protocol::{ContentId, ObjectState, ProviderId};

use crate::address::CheckedAddress;
use crate::pieces::Pieces;
use crate::request::{Answer, FetchError, FetchRequest, Fetcher, after, deadline_for_size};
use crate::trial::{Trial, lease_result};

#[cfg(test)]
mod tests;

/// The deadline of the whole check, whatever the node does: the connect
/// attempt's in the decision, inside the hub's request timeout.
pub const NODE_CHECK_TIME: Duration = Duration::from_secs(20);

/// The size of the object the check uploads. Any size shows the same.
const OBJECT_LEN: usize = 1024;

/// The largest error body the check reads, by the decision's rule 5.
const MAX_ERROR_BODY: usize = 4096;

/// The longest description: section 3.2 of the binding.
const MAX_DESCRIPTION: usize = 1 + 32 + 1 + MAX_PROTOCOL_VERSIONS + 8 + 2 + MAX_EXTENSION_LIST_LEN;

/// The longest answer to a batch of one lease: section 6.3 of the binding.
const MAX_LEASE_ANSWER: usize = 3 + 3 + MAX_ACKNOWLEDGEMENT_LEN + MAX_EXTENSION_LIST_LEN;

/// A step of the upload check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The upload under the hub's grant.
    Upload,
    /// The lease, whose answer reports the object present.
    Lease,
    /// The read of the same bytes.
    ReadBack,
}

/// Why a node did not pass. Each variant but the last two is one of the
/// messages of "The connect flow" in the decision.
///
/// What the person gets to see is the variant. The [`FetchError`] inside
/// is for the hub's own log: it tells whether a name resolves inside the
/// hub's network, so the text of the error leaves it out.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NodeCheckError {
    /// "The address is not reachable."
    #[error("the address is not reachable")]
    Unreachable(FetchError),
    /// "The provider id does not match the node at this address." What
    /// answers there is another provider, does not speak version 1, or is
    /// no provider at all. Nothing but `GET /provider` was sent.
    #[error("the address does not answer as the provider")]
    WrongProvider,
    /// "The node does not trust this hub. Run the command above on the
    /// node again." The node refused the hub's key or the account, and the
    /// command settles both.
    #[error("the node does not serve this account for this hub")]
    NotTrusted,
    /// "The upload check failed."
    #[error("the upload check failed")]
    Failed(Step),
    /// Every fetch slot of the hub is taken. A later attempt may pass.
    #[error("the hub checks too many nodes at once")]
    Busy,
    /// The hub itself failed, with this code. It says nothing about the
    /// node.
    #[error("the hub cannot check a node")]
    Hub(&'static str),
}

/// Checks that the node at `address` is the provider of `trial` and takes
/// its account's uploads: it reads the description, uploads a small random
/// object under a grant, delivers a lease of one hour and reads the object
/// back. The object goes with its upload hold.
///
/// It ends within [`NODE_CHECK_TIME`]. A caller holds no transaction and
/// no lock meanwhile.
///
/// # Errors
///
/// The [`NodeCheckError`] of the first step that failed.
pub async fn check_node(
    fetcher: &Fetcher,
    address: &CheckedAddress,
    trial: &Trial<'_>,
) -> Result<(), NodeCheckError> {
    let node = Node {
        fetcher,
        address,
        deadline: after(NODE_CHECK_TIME),
    };
    let signing = |_| NodeCheckError::Hub("signing");
    node.confirm(trial.provider).await?;

    let object = ws_crypto::random_bytes::<OBJECT_LEN>()
        .map_err(|_| NodeCheckError::Hub("random_source"))?;
    let id = ContentId::of(&object);
    let headers = [
        (GRANT_HEADER.into(), trial.grant(&object).map_err(signing)?),
        content_type("application/octet-stream"),
    ];
    let upload = FetchRequest {
        method: Method::POST,
        headers: &headers,
        body: Bytes::copy_from_slice(&object),
        ..node.request("/v1/uploads", MAX_ERROR_BODY)
    };
    let answer = node.send(upload, Some(Step::Upload)).await?;
    if answer.status != 204 {
        return Err(refused(&answer, Step::Upload));
    }

    let batch = trial.lease(id).map_err(signing)?;
    match node.lease(&batch).await? {
        LeaseResult::Acknowledged(ack) if ack.states() == [ObjectState::Present] => {}
        LeaseResult::Refused(code) => return Err(by_code(code.as_str(), Step::Lease)),
        LeaseResult::Acknowledged(_) => return Err(NodeCheckError::Failed(Step::Lease)),
    }

    let path = format!("/v1/objects/{}", id.to_text());
    let read = node.request(&path, OBJECT_LEN);
    let answer = node.send(read, Some(Step::ReadBack)).await?;
    if answer.status != 200 || answer.body[..] != object {
        return Err(NodeCheckError::Failed(Step::ReadBack));
    }
    Ok(())
}

/// Checks that the node at `address` still answers as `provider`, with one
/// `GET /provider` within [`NODE_CHECK_TIME`]: the daily check of a
/// connected node.
///
/// # Errors
///
/// The [`NodeCheckError`] of what failed. For a name that now leads to an
/// address that is not global it holds [`FetchError::AddressNotGlobal`].
pub async fn confirm_provider(
    fetcher: &Fetcher,
    address: &CheckedAddress,
    provider: ProviderId,
) -> Result<(), NodeCheckError> {
    let node = Node {
        fetcher,
        address,
        deadline: after(NODE_CHECK_TIME),
    };
    node.confirm(provider).await
}

/// What a node answered for an object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeObject {
    /// Bytes of the size asked for. Nobody checked them against the id.
    Bytes(Bytes),
    /// The node holds no such object.
    Absent,
    /// The node serves more or fewer bytes.
    OtherSize,
}

/// Fetches the object `id` of `size` bytes from the node at `address`, within
/// the time that the size takes at 1 Mbit/s ([`deadline_for_size`]).
///
/// # Errors
///
/// The [`NodeCheckError`] of what failed.
pub async fn fetch_object(
    fetcher: &Fetcher,
    address: &CheckedAddress,
    id: ContentId,
    size: u64,
) -> Result<NodeObject, NodeCheckError> {
    let too_large = |_| NodeCheckError::Hub("object_size");
    let max_body = usize::try_from(size).map_err(too_large)?;
    let node = Node {
        fetcher,
        address,
        deadline: after(deadline_for_size(size).unwrap_or(NODE_CHECK_TIME)),
    };
    let path = format!("/v1/objects/{}", id.to_text());
    let answer = match fetcher.fetch(&node.request(&path, max_body)).await {
        Err(FetchError::TooLarge(200)) => return Ok(NodeObject::OtherSize),
        answer => answer.map_err(|error| failed(None, error))?,
    };
    match answer.status {
        200 if answer.body.len() == max_body => Ok(NodeObject::Bytes(answer.body)),
        200 => Ok(NodeObject::OtherSize),
        404 => Ok(NodeObject::Absent),
        _ => Err(NodeCheckError::Unreachable(FetchError::Unavailable)),
    }
}

/// What a node did with an object that the hub sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upload {
    /// It holds the object.
    Stored,
    /// It takes no more now: the account is over its bytes there, or over
    /// another limit. The protocol tells no difference.
    NoMore,
}

/// Uploads the object that `body` brings to the node at `address`, under
/// `grant`, the value of the `Whitespace-Grant` header. The node checks the
/// bytes against the grant. It ends within the time that the size takes at
/// 1 Mbit/s ([`deadline_for_size`]), and within the hour that a grant is good
/// for.
///
/// # Errors
///
/// The [`NodeCheckError`] of what failed.
pub async fn upload_object(
    fetcher: &Fetcher,
    address: &CheckedAddress,
    grant: String,
    body: Pieces,
) -> Result<Upload, NodeCheckError> {
    let time = deadline_for_size(body.left()).unwrap_or(Duration::MAX);
    let node = Node {
        fetcher,
        address,
        deadline: after(time.min(Duration::from_secs(MAX_GRANT_LIFETIME_SECS))),
    };
    let headers = [
        (GRANT_HEADER.into(), grant),
        content_type("application/octet-stream"),
    ];
    let request = FetchRequest {
        headers: &headers,
        ..node.request("/v1/uploads", MAX_ERROR_BODY)
    };
    let answer = fetcher.upload(&request, body).await;
    let answer = answer.map_err(|error| failed(Some(Step::Upload), error))?;
    match (answer.status, problem_code(&answer).as_str()) {
        (204, _) => Ok(Upload::Stored),
        (429, "rate_limited") => Ok(Upload::NoMore),
        (_, code) => Err(by_code(code, Step::Upload)),
    }
}

/// Delivers the lease `envelope` to the node at `address` within
/// [`NODE_CHECK_TIME`]. The caller checks an acknowledgement against the
/// lease.
///
/// # Errors
///
/// The [`NodeCheckError`] of what failed. The node may have applied the lease
/// all the same.
pub async fn deliver_lease(
    fetcher: &Fetcher,
    address: &CheckedAddress,
    envelope: Vec<u8>,
) -> Result<LeaseResult, NodeCheckError> {
    let batch = LeaseBatch::new(vec![envelope]).map_err(|_| NodeCheckError::Hub("lease"))?;
    let node = Node {
        fetcher,
        address,
        deadline: after(NODE_CHECK_TIME),
    };
    node.lease(&batch).await
}

fn content_type(value: &str) -> (String, String) {
    ("Content-Type".into(), value.into())
}

/// The node under check and when the check ends.
struct Node<'a> {
    fetcher: &'a Fetcher,
    address: &'a CheckedAddress,
    deadline: Instant,
}

impl<'a> Node<'a> {
    /// A `GET` of `path` that reads at most `max_body` bytes.
    fn request(&self, path: &'a str, max_body: usize) -> FetchRequest<'a> {
        FetchRequest {
            address: self.address,
            method: Method::GET,
            path,
            headers: &[],
            body: Bytes::new(),
            max_body,
            total_deadline: self.deadline,
        }
    }

    /// Checks that the node describes itself as `provider`, version 1.
    async fn confirm(&self, provider: ProviderId) -> Result<(), NodeCheckError> {
        let request = self.request("/provider", MAX_DESCRIPTION);
        let answer = self.send(request, None).await?;
        // A proxy answers so for a node that does not run.
        if matches!(answer.status, 502..=504) {
            return Err(NodeCheckError::Unreachable(FetchError::Unavailable));
        }
        let description = ProviderDescription::from_bytes(&answer.body);
        let is_the_provider = answer.status == 200
            && description.is_ok_and(|it| it.provider() == provider && it.versions().contains(&1));
        if is_the_provider {
            Ok(())
        } else {
            Err(NodeCheckError::WrongProvider)
        }
    }

    /// Delivers the one lease of `batch`.
    async fn lease(&self, batch: &LeaseBatch) -> Result<LeaseResult, NodeCheckError> {
        let body = batch.to_bytes().map_err(|_| NodeCheckError::Hub("lease"))?;
        let request = FetchRequest {
            method: Method::POST,
            headers: &[content_type("application/vnd.whitespace.lease-batch")],
            body: body.into(),
            ..self.request("/v1/leases", MAX_LEASE_ANSWER)
        };
        let answer = self.send(request, Some(Step::Lease)).await?;
        if answer.status != 200 {
            return Err(refused(&answer, Step::Lease));
        }
        lease_result(&answer.body, batch).map_err(|_| NodeCheckError::Failed(Step::Lease))
    }

    /// Sends `request` for `step`, or for the description.
    async fn send(
        &self,
        request: FetchRequest<'_>,
        step: Option<Step>,
    ) -> Result<Answer, NodeCheckError> {
        let answer = self.fetcher.fetch(&request).await;
        answer.map_err(|error| failed(step, error))
    }
}

/// Whose fault `error` is, for a request of `step`, or for one of the
/// description or an object.
fn failed(step: Option<Step>, error: FetchError) -> NodeCheckError {
    use FetchError as E;
    match (step, &error) {
        (_, E::NoSlot) => NodeCheckError::Busy,
        (
            _,
            E::InvalidRequest
            | E::NoRoots
            | E::TlsSetup
            | E::HubAddress
            | E::NoProcess
            | E::BodyCut,
        ) => NodeCheckError::Hub(error.code()),
        // The name can lead elsewhere from one step to the next.
        (
            _,
            E::NameNotResolved
            | E::AddressNotGlobal
            | E::TooManyAddresses
            | E::ConnectTimeout
            | E::Tls,
        )
        | (None, E::HeadTimeout | E::IdleTimeout | E::Deadline | E::Unavailable) => {
            NodeCheckError::Unreachable(error)
        }
        (None, E::Encoded(_) | E::TooLarge(_)) => NodeCheckError::WrongProvider,
        (
            Some(step),
            E::HeadTimeout
            | E::IdleTimeout
            | E::Deadline
            | E::Unavailable
            | E::Encoded(_)
            | E::TooLarge(_),
        ) => NodeCheckError::Failed(step),
    }
}

/// What a refusal of a whole request says: its problem code (binding
/// section 9), if it has one.
fn refused(answer: &Answer, step: Step) -> NodeCheckError {
    by_code(&problem_code(answer), step)
}

/// The problem code in the body of `answer`, or nothing.
fn problem_code(answer: &Answer) -> String {
    let problem = serde_json::from_slice::<serde_json::Value>(&answer.body).unwrap_or_default();
    let code = problem.get("code").and_then(serde_json::Value::as_str);
    code.unwrap_or_default().to_owned()
}

fn by_code(code: &str, step: Step) -> NodeCheckError {
    match code {
        "wrong_signer" | "account_not_served" => NodeCheckError::NotTrusted,
        _ => NodeCheckError::Failed(step),
    }
}
