//! The HTTP routes of the people of a request's message thread.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AppState, LimitClass, PathId, PathIds, Problem, SignedRequest, hex, limited, no_query,
    organisation_query, path_ids,
};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::routes::ORGANISATION;
use crate::terms_routes::{CollaborationSide, request_id};
use crate::thread;

/// The routes, none of which has a body.
pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(
            LimitClass::AccountRead,
            routes!(read_collaboration_thread),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(name_for_collaboration_thread),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(unname_for_collaboration_thread),
        ))
}

/// Somebody who belongs to the message thread of a request.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationThreadPerson {
    /// The account, 32 lowercase hex digits.
    pub account: String,
    /// The side it belongs to.
    pub side: CollaborationSide,
    /// Whether an owner or admin of the caller's side added it, who can take
    /// that back. Absent when false, and for the other side.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub named: bool,
    /// Whether it left the group by itself, so nobody brings it back. Absent
    /// when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub left: bool,
}

/// The message thread of an accepted request.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationThread {
    /// Whether its people can write to each other now. It names no reason.
    pub open: bool,
    /// The group that carries it, 64 lowercase hex digits. Null until a device
    /// of one of its people creates it.
    pub group: Option<String>,
    /// Who belongs to it, on both sides, by account id. Every device in the
    /// group adds those who are missing.
    pub people: Vec<CollaborationThreadPerson>,
    /// The side the caller reads it for.
    pub side: CollaborationSide,
    /// Who of that side would belong to it, but hides being a member and did
    /// not say that they take part, 32 lowercase hex digits each. The owners
    /// and admins read all of them, everybody else at most themselves, and the
    /// other side none.
    pub waiting: Vec<String>,
}

/// The message thread of a request.
///
/// For each person who belongs to it: a side that is a person, and of an
/// organisation its owners, its admins and the members they added. Whoever of
/// them hides being a member belongs to it only once they said that they take
/// part. They read it before that too.
#[utoipa::path(
    get,
    path = "/requests/{id}/thread",
    tag = "collaborations",
    params(("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The thread.", body = CollaborationThread),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, also for whoever is not one of those people.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn read_collaboration_thread(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<CollaborationThread>, Failure> {
    let request = request_id(path)?;
    no_query::<Code>(&signed)?;
    let (thread, own, group) = thread::read(&state, &signed, &request).await?;
    let waiting = thread.waiting.iter();
    let waiting = waiting.map(|person| hex(person.account.as_bytes()));
    let left = group.as_ref().map(|group| &group.left[..]);
    let left = left.unwrap_or_default();
    let people = thread.people.into_iter();
    let people = people.map(|person| CollaborationThreadPerson {
        account: hex(person.account.as_bytes()),
        side: person.side.into(),
        named: person.named && person.side == own,
        left: left.contains(&person.account),
    });
    Ok(Json(CollaborationThread {
        open: thread.open,
        people: people.collect(),
        group: group.map(|group| hex(&group.group_id)),
        side: own.into(),
        waiting: waiting.collect(),
    }))
}

fn named(path: PathIds) -> Result<([u8; 16], AccountId), Failure> {
    let (request, account) = path_ids(path)?;
    Ok((request, AccountId::from_bytes(account)))
}

/// Add a member of the organisation to the thread, or take part oneself.
///
/// An owner or admin adds a member, for as long as the membership lasts. The
/// owners and admins belong to it anyway. Whoever hides being a member belongs
/// to it only once they sent this with their own account: an owner, an admin,
/// or a member who was added.
#[utoipa::path(
    put,
    path = "/requests/{id}/thread/people/{account}",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("account" = String, Path, description = "The member, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "It is said. Whoever hides being a member may still stand under `waiting`."),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, also for a member who takes part and was not added. `organisation_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`thread_people_limit_reached`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`not_a_member`, also for a side that is a person.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn name_for_collaboration_thread(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let (request, person) = named(path)?;
    organisation_query::<Code>(&signed)?;
    thread::say(&state, &signed, &request, &person, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Take back that a member was added to the thread, or that one takes part.
///
/// An owner or admin takes out a member who is neither, also from the group,
/// and what they said themselves ends too. With one's own account it takes back
/// only that, which changes nothing for whoever does not hide being a member.
/// Succeeds when there is nothing to take back.
#[utoipa::path(
    delete,
    path = "/requests/{id}/thread/people/{account}",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("account" = String, Path, description = "The member, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "It is taken back."),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn unname_for_collaboration_thread(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let (request, person) = named(path)?;
    organisation_query::<Code>(&signed)?;
    thread::say(&state, &signed, &request, &person, false).await?;
    Ok(StatusCode::NO_CONTENT)
}
