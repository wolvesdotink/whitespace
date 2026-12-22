//! The routes of the staff module, mounted under `/staff`.

use std::collections::BTreeSet;

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AppState, LimitClass, Permission, Problem, ReadingPass, StaffAction, StaffId, StaffRequest,
    limited, require,
};
use ws_crypto::VerifyingKey;
use ws_protocol::KeyId;

use crate::error::{Code, Failure};
use crate::store::{self, Change};
use crate::{Role, log, parse_staff_key};

pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::Staff, routes!(me)))
        .routes(limited(LimitClass::Staff, routes!(staff_reading_pass)))
        .routes(limited(LimitClass::Staff, routes!(members, enrol)))
        .routes(limited(LimitClass::Staff, routes!(revoke_member)))
        .routes(limited(LimitClass::Staff, routes!(set_roles)))
        .routes(limited(LimitClass::Staff, routes!(add_key)))
        .routes(limited(LimitClass::Staff, routes!(revoke_key)))
        .routes(limited(LimitClass::Staff, routes!(read_log)))
}

/// Who signed a staff request: what the admin app draws its navigation
/// from.
#[derive(Debug, Serialize, ToSchema)]
pub struct Me {
    /// The staff id, 32 lowercase hex digits.
    pub staff: String,
    /// The roles the staff member holds, in role order.
    pub roles: Vec<Role>,
    /// The permissions those roles hold together, in permission order.
    pub permissions: Vec<Permission>,
}

/// The body of an enrolment.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewMember {
    /// The new member's staff key, which they made on their own device: the
    /// encoded ML-DSA-65 verifying key in base64url without padding.
    pub key: String,
    /// The roles they get.
    pub roles: Vec<Role>,
}

/// The answer to an enrolment.
#[derive(Debug, Serialize, ToSchema)]
pub struct Enrolled {
    /// The staff id of the member, 32 lowercase hex digits.
    pub staff: String,
}

/// The body that sets a member's roles.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Roles {
    /// Every role the member holds from now on.
    pub roles: Vec<Role>,
}

/// The body that adds a staff key to a member.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewKey {
    /// The staff key, encoded as in an enrolment.
    pub key: String,
}

/// The answer to adding a staff key.
#[derive(Debug, Serialize, ToSchema)]
pub struct KeyAdded {
    /// The key id of the key, 64 lowercase hex digits.
    pub key_id: String,
}

/// The staff members.
#[derive(Debug, Serialize, ToSchema)]
pub struct MemberList {
    /// Every member, revoked ones too, in the order they were enrolled.
    pub members: Vec<Member>,
}

/// A staff member. The hub stores no name or other personal data of
/// staff.
#[derive(Debug, Serialize, ToSchema)]
pub struct Member {
    /// The staff id, 32 lowercase hex digits.
    pub staff: String,
    /// The roles, in role order.
    pub roles: Vec<Role>,
    /// When the member was enrolled, in seconds since the Unix epoch.
    pub enrolled_at: i64,
    /// When the member was revoked, or null.
    pub revoked_at: Option<i64>,
    /// The member's staff keys, in the order they were enrolled.
    pub keys: Vec<ListedKey>,
}

/// A staff key of a member.
#[derive(Debug, Serialize, ToSchema)]
pub struct ListedKey {
    /// The key id, 64 lowercase hex digits.
    pub key_id: String,
    /// When the key was enrolled, in seconds since the Unix epoch.
    pub enrolled_at: i64,
    /// When the key was revoked, or null.
    pub revoked_at: Option<i64>,
}

/// A page of the staff log.
#[derive(Debug, Serialize, ToSchema)]
pub struct LogPage {
    /// Up to 100 entries, newest first.
    pub entries: Vec<LogEntry>,
    /// The hash of the newest entry of the log, 64 lowercase hex digits,
    /// or null while the log is empty.
    pub head: Option<String>,
}

/// An entry of the staff log.
#[derive(Debug, Serialize, ToSchema)]
pub struct LogEntry {
    /// The entry's place in the chain, from 1.
    pub seq: i64,
    /// When the hub wrote it, in seconds since the Unix epoch.
    pub at: i64,
    /// The staff id of who acted, or null for the hub itself.
    pub actor: Option<String>,
    /// What they did.
    pub action: StaffAction,
    /// The staff id or the key id the action was done to, in hex.
    pub resource: String,
    /// The hash of the entry, 64 lowercase hex digits.
    pub hash: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `N` bytes from `2 * N` lowercase hex digits.
fn parse_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    if !rest.is_empty() || pairs.len() != N {
        return None;
    }
    let digit = |b: u8| {
        if b.is_ascii_uppercase() {
            None
        } else {
            char::from(b).to_digit(16)
        }
    };
    let mut bytes = [0; N];
    for (byte, &[high, low]) in bytes.iter_mut().zip(pairs) {
        let value = digit(high)?.checked_mul(16)?.checked_add(digit(low)?)?;
        *byte = u8::try_from(value).ok()?;
    }
    Some(bytes)
}

fn malformed() -> Problem {
    Failure::Refused(Code::Malformed).into()
}

/// A path parameter as axum extracted it or failed to, so that a
/// malformed one is refused only after the signature check.
type PathParam = Result<Path<String>, PathRejection>;

fn path_hex<const N: usize>(path: PathParam) -> Result<[u8; N], Problem> {
    path.ok()
        .and_then(|Path(text)| parse_hex(&text))
        .ok_or_else(malformed)
}

fn key(text: &str) -> Result<VerifyingKey, Problem> {
    parse_staff_key(text).ok_or_else(|| malformed().with_pointer("/key"))
}

const REFUSED: &str =
    "`not_staff`, `not_yet_valid`, `expired`, `replayed`: as for `GET /staff/me`.";

/// The signer's staff id, roles and permissions.
#[utoipa::path(
    get,
    path = "/me",
    tag = "staff",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The signer's staff id, roles and permissions.", body = Me),
        (
            status = 401,
            description = "`not_staff`: the request is not signed by a current staff key, \
                           one answer whatever the reason. `not_yet_valid`, `expired`: the \
                           signature's time is outside the clock skew. `replayed`: the hub \
                           accepted this request already.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn me(
    State(state): State<AppState>,
    staff: StaffRequest<require::AnyStaff>,
) -> Result<Json<Me>, Problem> {
    let id = staff.caller().staff();
    let roles = store::roles(state.pool(), id).await?;
    let permissions: BTreeSet<Permission> = roles
        .iter()
        .flat_map(|role| role.permissions().iter().copied())
        .collect();
    Ok(Json(Me {
        staff: hex(id.as_bytes()),
        roles,
        permissions: permissions.into_iter().collect(),
    }))
}

/// A reading pass, as `GET /identity/reading-pass` gives an account.
/// Requires `moderate`.
///
/// A moderator reads the post of a case through the public route, and
/// staff have no account that could fetch a pass.
#[utoipa::path(
    get,
    path = "/reading-pass",
    tag = "staff",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The pass of this hour.", body = ReadingPass),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`missing_permission`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn staff_reading_pass(
    State(state): State<AppState>,
    _staff: StaffRequest<require::Moderate>,
) -> Result<Json<ReadingPass>, Problem> {
    let access = state
        .reading_access()
        .ok_or(Failure::Internal("the app has no reading access"))?;
    let mut conn = state.pool().acquire().await.map_err(Failure::from)?;
    let pass = access
        .reading_pass(&mut conn)
        .await
        .map_err(Failure::from)?;
    Ok(Json(pass))
}

/// Every staff member with their roles and keys. Requires `manage_staff`.
#[utoipa::path(
    get,
    path = "/members",
    tag = "staff",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "Every staff member.", body = MemberList),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`missing_permission`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn members(
    State(state): State<AppState>,
    _staff: StaffRequest<require::ManageStaff>,
) -> Result<Json<MemberList>, Problem> {
    let members = store::members(state.pool())
        .await?
        .into_iter()
        .map(|member| Member {
            staff: hex(member.staff.as_bytes()),
            roles: member.roles,
            enrolled_at: member.enrolled_at,
            revoked_at: member.revoked_at,
            keys: member
                .keys
                .into_iter()
                .map(|key| ListedKey {
                    key_id: hex(&key.key_id),
                    enrolled_at: key.enrolled_at,
                    revoked_at: key.revoked_at,
                })
                .collect(),
        })
        .collect();
    Ok(Json(MemberList { members }))
}

/// Enrols a staff member with one staff key and a set of roles. Enrolling
/// a current key again answers its member and changes nothing. Requires
/// `manage_staff`.
#[utoipa::path(
    post,
    path = "/members",
    tag = "staff",
    security(("whitespace_signature" = [])),
    request_body = NewMember,
    responses(
        (status = 200, description = "The member's staff id.", body = Enrolled),
        (status = 400, description = "`malformed`: the body or its key does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`missing_permission`.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`key_unavailable`: the key was revoked.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn enrol(
    State(state): State<AppState>,
    staff: StaffRequest<require::ManageStaff>,
) -> Result<Json<Enrolled>, Problem> {
    let body: NewMember = staff.json()?;
    let key = key(&body.key)?;
    let roles = body.roles.into_iter().collect();
    let id = Change(staff.caller())
        .enrol(state.pool(), &key, &roles)
        .await?;
    Ok(Json(Enrolled {
        staff: hex(id.as_bytes()),
    }))
}

/// Revokes a staff member with all their keys, at once. Revoking them
/// again changes nothing. Requires `manage_staff`.
#[utoipa::path(
    delete,
    path = "/members/{staff}",
    tag = "staff",
    security(("whitespace_signature" = [])),
    params(("staff" = String, Path, description = "The staff id, 32 lowercase hex digits.")),
    responses(
        (status = 204, description = "The member is revoked."),
        (status = 400, description = "`malformed`: the staff id does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`missing_permission`.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`: no member has this staff id.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`last_owner`: no current owner would remain.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn revoke_member(
    State(state): State<AppState>,
    path: PathParam,
    staff: StaffRequest<require::ManageStaff>,
) -> Result<StatusCode, Problem> {
    let member = StaffId::from_bytes(path_hex(path)?);
    Change(staff.caller())
        .revoke_member(state.pool(), member)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Sets every role of a staff member, effective for their next request.
/// Requires `manage_staff`.
#[utoipa::path(
    put,
    path = "/members/{staff}/roles",
    tag = "staff",
    security(("whitespace_signature" = [])),
    params(("staff" = String, Path, description = "The staff id, 32 lowercase hex digits.")),
    request_body = Roles,
    responses(
        (status = 204, description = "The member holds exactly these roles."),
        (status = 400, description = "`malformed`: the staff id or the body does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`missing_permission`.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`: no member has this staff id.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`member_revoked`: the member is revoked. `last_owner`: no current owner would remain.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn set_roles(
    State(state): State<AppState>,
    path: PathParam,
    staff: StaffRequest<require::ManageStaff>,
) -> Result<StatusCode, Problem> {
    let member = StaffId::from_bytes(path_hex(path)?);
    let body: Roles = staff.json()?;
    let roles = body.roles.into_iter().collect();
    Change(staff.caller())
        .set_roles(state.pool(), member, &roles)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Adds a staff key to a member: a second device, or a replacement.
/// Adding a key the member holds already changes nothing. Requires
/// `manage_staff`.
#[utoipa::path(
    post,
    path = "/members/{staff}/keys",
    tag = "staff",
    security(("whitespace_signature" = [])),
    params(("staff" = String, Path, description = "The staff id, 32 lowercase hex digits.")),
    request_body = NewKey,
    responses(
        (status = 200, description = "The key id of the key.", body = KeyAdded),
        (status = 400, description = "`malformed`: the staff id, the body or its key does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`missing_permission`.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`: no member has this staff id.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`member_revoked`: the member is revoked. `key_unavailable`: the key belongs to another member or was revoked.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn add_key(
    State(state): State<AppState>,
    path: PathParam,
    staff: StaffRequest<require::ManageStaff>,
) -> Result<Json<KeyAdded>, Problem> {
    let member = StaffId::from_bytes(path_hex(path)?);
    let body: NewKey = staff.json()?;
    let key = key(&body.key)?;
    let key_id = Change(staff.caller())
        .add_key(state.pool(), member, &key)
        .await?;
    Ok(Json(KeyAdded {
        key_id: hex(key_id.as_bytes()),
    }))
}

/// Revokes a staff key, at once. Revoking it again changes nothing.
/// Requires `manage_staff`.
#[utoipa::path(
    delete,
    path = "/keys/{key_id}",
    tag = "staff",
    security(("whitespace_signature" = [])),
    params(("key_id" = String, Path, description = "The key id, 64 lowercase hex digits.")),
    responses(
        (status = 204, description = "The key is revoked."),
        (status = 400, description = "`malformed`: the key id does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`missing_permission`.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`: no staff key has this key id.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`last_owner`: no current owner would remain.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn revoke_key(
    State(state): State<AppState>,
    path: PathParam,
    staff: StaffRequest<require::ManageStaff>,
) -> Result<StatusCode, Problem> {
    let key_id = KeyId::from_bytes(path_hex(path)?);
    Change(staff.caller())
        .revoke_key(state.pool(), &key_id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A page of the staff log, newest first, with the hash of the newest
/// entry. Requires `read_staff_log`.
#[utoipa::path(
    get,
    path = "/log",
    tag = "staff",
    security(("whitespace_signature" = [])),
    params(("before" = Option<i64>, Query, description = "Only entries with a smaller seq: the seq of the last entry of the page before.")),
    responses(
        (status = 200, description = "Up to 100 entries, newest first.", body = LogPage),
        (status = 400, description = "`malformed`: the query does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`missing_permission`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn read_log(
    State(state): State<AppState>,
    staff: StaffRequest<require::ReadStaffLog>,
) -> Result<Json<LogPage>, Problem> {
    let mut values = staff.query_values(b"before");
    let before = match (values.next(), values.next()) {
        (None, None) => None,
        (Some(value), None) => Some(
            std::str::from_utf8(value)
                .ok()
                .filter(|text| text.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|text| text.parse::<i64>().ok())
                .ok_or_else(malformed)?,
        ),
        _ => return Err(malformed()),
    };
    let (entries, head) = log::page(state.pool(), before).await?;
    let entries = entries
        .into_iter()
        .map(|entry| {
            Ok(LogEntry {
                seq: entry.seq,
                at: entry.at,
                actor: entry.actor.as_deref().map(hex),
                action: log::action(&entry.action)?,
                resource: hex(&entry.resource),
                hash: hex(&entry.hash),
            })
        })
        .collect::<Result<_, Failure>>()?;
    Ok(Json(LogPage {
        entries,
        head: head.as_deref().map(hex),
    }))
}
