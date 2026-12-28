//! The routes of the sealed attachments of private messages,
//! `/media/attachments`. An organisation has no conversations, so they act for
//! the caller alone.

use super::*;
use crate::store::attachments::{self as records, AttachmentRequest};

/// What a grant for an attachment is for.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachmentBody {
    /// The conversation it is for, 64 lowercase hex digits. The hub stores it
    /// with the content id, to end the lease with the conversation. Without
    /// one the bytes are a part of a backup, see `PUT /media/backups`.
    pub group_id: Option<String>,
    /// The content id of the sealed bytes, 66 lowercase hex digits.
    pub content_id: String,
    /// The size of the sealed bytes, at most 100 MiB, and for a part of a
    /// backup 1 MiB.
    #[schema(minimum = 41, maximum = 104_857_600)]
    pub size: u64,
}

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::MediaGrant, routes!(post_attachment)))
        .routes(limited(
            LimitClass::MediaManifest,
            routes!(delete_attachment),
        ))
}

pub(super) fn no_query(signed: &SignedRequest) -> Result<(), Failure> {
    if signed.query_pairs().is_empty() {
        Ok(())
    } else {
        Err(malformed("This route takes no query."))
    }
}

/// Ask for an upload grant for an attachment of a private message.
///
/// The caller sealed the file (section 10 of docs/protocol/messaging.md), and
/// its device is in the conversation. The grant names media type 32 and the
/// hub's own storage, also for an account that uploads to a storage node of
/// its own. The hub keeps the sealed bytes with leases of 30 days, which it
/// renews until `DELETE /media/attachments/{content_id}`, the end of the
/// conversation or the deletion of the account. They count as stored by the
/// account until the last lease ends. An account gets a first grant for at
/// most 200 attachments in 24 hours. The same request again gives a new grant
/// for the same attachment.
///
/// A part of a backup has no `group_id`. The hub renews its leases while a
/// backup of the account names it, and signs a first grant for at most 500 in
/// 24 hours.
#[utoipa::path(
    post,
    path = "/attachments",
    tag = "media",
    request_body(content = AttachmentBody, description = "What the grant is for."),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The grant.", body = GrantView),
        (status = 400, description = "`malformed`: the body does not parse, or the content id belongs to an attachment of another conversation or to a part of a backup. `over_limit`: more than 100 MiB, or 1 MiB for a part. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`not_a_member`: the device is in no conversation with this id, or left it. `delisted`: the hub delisted this content id. `account_suspended`: the account may not send files.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`storage_full`: the attachment would take the account above the bytes it may store.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account while the request ran.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
        (status = 429, description = "`rate_limited`: the account is at its limit of concurrent uploads, of unexpired grants or of attachments or parts in 24 hours.", body = Problem, content_type = "application/problem+json", headers(("Retry-After" = String, description = "Seconds to wait before asking again."))),
        (status = 503, description = "`hosted_storage_off`: the hub runs without hosted storage. `unavailable`: the hosted provider is not ready, with `Retry-After`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn post_attachment(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<GrantView>, Failure> {
    no_query(&signed)?;
    let body: AttachmentBody = serde_json::from_slice(signed.body()).map_err(|_| {
        malformed("The body is not a JSON object with content_id, size and maybe group_id.")
    })?;
    let group = |id: String| {
        text::parse_hex(id.as_bytes())
            .ok_or_else(|| malformed("group_id is 64 lowercase hex digits."))
    };
    let request = AttachmentRequest {
        group: body.group_id.map(group).transpose()?,
        object: text::parse_content_id(&body.content_id)
            .ok_or_else(|| malformed("content_id is 66 lowercase hex digits."))?,
        size: body.size,
    };
    let hosted = hosted(&state)?;
    let caller = signed.caller();
    let caller = (caller.account(), caller.key_id());
    let issued = records::attach(&state, hosted, caller, request).await?;
    Ok(Json(GrantView {
        grant: text::base64(&issued.envelope),
        grant_id: text::hex(issued.id.as_bytes()),
        provider_id: text::hex(issued.provider.as_bytes()),
        location_id: text::hex(issued.provider.as_bytes()),
        own_node: false,
        parts: true,
        base_url: hosted.base_url().to_owned(),
        expires_at: issued.expires_at.as_secs(),
    }))
}

/// End an attachment of a private message.
///
/// The uploader's app asks for it, such as when the person deletes the message
/// for everybody. The hub renews its lease no more, and the bytes go when the
/// last one ends, at most 30 days later. Also after the account left the
/// conversation. Idempotent until the bytes are gone. An unknown attachment and
/// one of another account get the same 404.
#[utoipa::path(
    delete,
    path = "/attachments/{content_id}",
    tag = "media",
    params(("content_id" = String, Path, description = "The content id of the sealed bytes, 66 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The hub renews the lease no more."),
        (status = 400, description = "`malformed`: the content id does not parse, or the request has a query or a body. Or the signature header does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`attachment_not_found`: the hub keeps no attachment of the caller with this id.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account while the request ran.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is larger than any body this module reads.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn delete_attachment(
    State(state): State<AppState>,
    content_id: PathParam,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    no_query(&signed)?;
    no_body(signed.body())?;
    let object = content_id
        .ok()
        .and_then(|Path(text)| text::parse_content_id(&text))
        .ok_or_else(|| malformed("A content id is 66 lowercase hex digits."))?;
    records::end(&state, &signed.caller().account(), &object).await?;
    Ok(StatusCode::NO_CONTENT)
}
