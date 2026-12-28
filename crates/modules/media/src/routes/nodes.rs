//! The routes of the storage node of a person or an organisation,
//! `/media/nodes`.

use ws_protocol::UnixTime;

use super::*;
use crate::nodes;
use crate::store::nodes::{self as records, ConnectedNode};

/// A connect code.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ConnectBody {
    /// The text `ws-node --connect` printed: section 6.7 of
    /// docs/protocol/storage.md. White space in it does not matter.
    pub code: String,
}

/// The storage node an account connected.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NodeView {
    /// The node's provider id, 64 lowercase hex digits.
    pub provider_id: String,
    /// The node's address.
    pub base_url: String,
    /// Since when the node is connected, by the hub clock, in seconds since
    /// the Unix epoch. A new address of the same node does not change it.
    pub connected_at: u64,
    /// When the node last answered a check of the hub. The hub checks once
    /// a day, and more often after a failure.
    pub answered_at: u64,
    /// Whether the node passed the hub's last check. A node that did not
    /// stays connected.
    pub answering: bool,
    /// When the last of the account's photos there ends, in seconds since
    /// the Unix epoch, if the node refused to keep one of them when the hub
    /// last asked. Others end before. Null while the node keeps them.
    #[schema(required)]
    pub refused_until: Option<u64>,
}

/// The caller's storage node.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OwnNodeView {
    /// The node, or null while the account has none and uses hosted
    /// storage only.
    #[schema(required)]
    pub node: Option<NodeView>,
}

fn view(node: ConnectedNode) -> NodeView {
    NodeView {
        provider_id: text::hex(node.provider.as_bytes()),
        base_url: node.base_url,
        connected_at: node.connected_at.as_secs(),
        answered_at: node.answered_at.as_secs(),
        answering: node.answering,
        refused_until: node.refused_until.map(UnixTime::as_secs),
    }
}

/// Connect a storage node.
///
/// The caller sends the connect code its node printed. The hub checks, in
/// this order:
///
/// 1. The code: the node's signature, that it names the caller's account
///    and this hub, that it is at most an hour old, and that the hub took
///    no newer one of this node. The code the account is connected by gets
///    the first answer again, without another check, while it is that young.
/// 2. That no other node is connected, and that the hub connects nodes, or
///    that this one is connected already.
/// 3. The address: HTTPS, a public DNS name, port 443.
/// 4. The limits: one connect an hour after hosted storage, one attempt at
///    a time, and 3 failed attempts a day.
/// 5. The node itself: that it answers as the provider that signed, takes a
///    small random object under a grant for the account, keeps it under a
///    lease and returns it. This takes at most 20 seconds.
///
/// A newer code of the connected node changes its address, for every
/// account on it. New photos then go to the node: `POST /media/grants` names
/// where each one goes.
#[utoipa::path(
    post,
    path = "/nodes",
    tag = "media",
    request_body(content = ConnectBody, description = "The connect code."),
    params(
        ("organisation" = Option<String>, Query, description = "Acts for this organisation, 32 lowercase hex digits, and not for the caller."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The node is connected.", body = NodeView),
        (
            status = 400,
            description = "`malformed`, `over_limit`, `unknown_version`, \
                           `unknown_critical_extension`, `unsupported_algorithm`, \
                           `wrong_structure_type`: the body or the code does not parse, as after \
                           an incomplete paste. Or the request has another query, or the signature \
                           header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 403,
            description = "`wrong_account`: the code is for another account. `wrong_audience`: \
                           it is for another hub. `wrong_signer`, `bad_signature`: the node's \
                           signature does not verify. `device_too_new`: an owner of an \
                           organisation signed in on this device less than 14 days ago. \
                           `nodes_closed`: this hub connects no new nodes now.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (status = 404, description = "`organisation_not_found`: the caller is no owner of an organisation with this id that has a voice key.", body = Problem, content_type = "application/problem+json"),
        (
            status = 409,
            description = "`node_conflict`: another node is connected, or the account's node \
                           changed while this one was checked. Disconnect it first.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account while the \
                           request ran.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 422,
            description = "`expired`: the code is older than an hour, or the hub took it or a \
                           newer one of this node before. `not_yet_valid`: the node's clock is \
                           more than 300 seconds ahead. `address_not_allowed`: the address is \
                           not HTTPS with a public DNS name on port 443. `node_unreachable`: \
                           nothing the hub can use answers there; the answer does not say why. \
                           `node_mismatch`: what answers is not the node that signed. \
                           `node_refused`: the node does not serve this account for this hub. \
                           `node_check_failed`: the test upload, lease or read failed.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 429,
            description = "`rate_limited`: an attempt of the account still runs, 3 attempts \
                           failed within a day, or the account connected a node less than an \
                           hour ago. `Retry-After` says when the next attempt may start.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = String, description = "Seconds to wait before asking again.")),
        ),
        (
            status = 503,
            description = "`hosted_storage_off`: the hub runs without hosted storage, and so \
                           without the key it signs grants with. `unavailable`: the hub cannot \
                           check a node now, with `Retry-After`; this counts as no attempt.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = String, description = "With `unavailable`: seconds to wait before asking again.")),
        ),
    ),
)]
async fn post_node(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<NodeView>, Failure> {
    let acting = Acting::of(&state, &signed, ActingRole::Owner).await?;
    let body: ConnectBody = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a JSON object with only a code member."))?;
    let node = nodes::connect(&acting, hosted(&state)?, &body.code).await?;
    Ok(Json(view(node)))
}

/// Read the caller's storage node.
///
/// Only the account that connected a node reads this. No route tells
/// anyone else which account uses a node, or how many do.
#[utoipa::path(
    get,
    path = "/nodes",
    tag = "media",
    params(
        ("organisation" = Option<String>, Query, description = "Acts for this organisation, 32 lowercase hex digits, and not for the caller."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The node, or null.", body = OwnNodeView),
        (
            status = 400,
            description = "`malformed`: the request has another query or a body. Or the signature \
                           header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (status = 404, description = "`organisation_not_found`: the caller is no owner or admin of an organisation with this id that has a voice key.", body = Problem, content_type = "application/problem+json"),
        (
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn get_node(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<OwnNodeView>, Failure> {
    let acting = Acting::of(&state, &signed, ActingRole::Admin).await?;
    no_body(signed.body())?;
    let mut conn = state.pool().acquire().await?;
    let node = records::connected(&mut conn, &acting.account).await?;
    Ok(Json(OwnNodeView {
        node: node.map(view),
    }))
}

/// Disconnect the caller's storage node.
///
/// New uploads go to hosted storage from then on. This deletes nothing and
/// moves nothing: media the node holds for the caller's posts stays there
/// and loads from there while the node serves it, and the hub goes on
/// renewing its leases while a post names it. When the node is switched
/// off, those posts show their placeholder. Idempotent: 204 also when no
/// node is connected.
#[utoipa::path(
    delete,
    path = "/nodes",
    tag = "media",
    params(
        ("organisation" = Option<String>, Query, description = "Acts for this organisation, 32 lowercase hex digits, and not for the caller."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "No node is connected any more."),
        (
            status = 400,
            description = "`malformed`: the request has another query or a body. Or the signature \
                           header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (status = 403, description = "`device_too_new`: an owner of an organisation signed in on this device less than 14 days ago.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no owner of an organisation with this id that has a voice key.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account while the request ran.", body = Problem, content_type = "application/problem+json"),
        (
            status = 413,
            description = "The body is larger than any body this module reads.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn delete_node(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let acting = Acting::of(&state, &signed, ActingRole::Owner).await?;
    no_body(signed.body())?;
    records::disconnect(&acting).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The routes, each in its rate limit class.
pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(
            LimitClass::MediaManifest,
            routes!(post_node, delete_node),
        ))
        .routes(limited(LimitClass::AccountRead, routes!(get_node)))
}
