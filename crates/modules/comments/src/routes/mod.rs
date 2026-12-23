//! The HTTP routes of the comments module, mounted under `/comments`.
//!
//! Sending, deleting and reading one's own comments are signed, and act or
//! read for the account that signed. So are hiding a comment under one's
//! own post, showing it again, pinning one, and listing what one hid. Reading the published comments of a
//! post is not signed: they are public, as posts are, and an unsigned read
//! carries no account or device, so nothing links a reader to what it
//! read.
//!
//! A page of comments carries, in `directory`, the answers of the key
//! directory a viewer or the writer needs to verify them (section 9 of
//! docs/protocol/comments.md), from the [`HubDirectory`] of the app state,
//! once per answer.

mod bodies;
mod parse;
mod read;
mod write;

use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderValue, header};
use axum::middleware::map_response;
use axum::response::Response;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AccountStanding, AppState, ContentCases, HubDirectory, HubRecordSigner, KeyDirectory,
    LimitClass, PublishedPosts, limited, open_to_closed,
};
use ws_protocol::limits::MAX_ENVELOPE_LEN;

use crate::error::Failure;

pub use bodies::{
    Appeal, CommentDirectory, CommentPage, CommentReason, CommentState, MyComments, NewComment,
    OwnComment, PublishedComment, WithheldComment,
};
pub use parse::{DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT};

/// The largest body the module reads: the JSON of a comment with the
/// largest envelope the protocol allows, in base64url, and room for the
/// member names and the id of the comment it replaces.
pub const BODY_LIMIT_BYTES: usize = MAX_ENVELOPE_LEN.div_ceil(3) * 4 + 160;

/// `Cache-Control` of every answer of the module. A deleted comment must
/// stop being served at once, so no cache may keep one.
pub const NO_STORE: &str = "no-store";

/// The routes.
pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        // Rate limit classes, see the README.
        .routes(limited(
            LimitClass::CommentWrite,
            routes!(write::put_comment, write::delete_comment),
        ))
        .routes(limited(LimitClass::AccountRead, routes!(read::get_comment)))
        .routes(open_to_closed(limited(
            LimitClass::AccountRead,
            routes!(read::get_withheld),
        )))
        .routes(limited(LimitClass::AccountRead, routes!(read::list_mine)))
        .routes(limited(
            LimitClass::PostRead,
            routes!(read::list_post_comments),
        ))
        .routes(limited(
            LimitClass::CommentHide,
            routes!(write::hide_comment, write::show_comment),
        ))
        .routes(limited(
            LimitClass::CommentHide,
            routes!(write::pin_comment, write::unpin_comment),
        ))
        .routes(limited(LimitClass::AccountRead, routes!(read::list_hidden)))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(read::list_project_comments),
        ))
        .routes(limited(
            LimitClass::CommentHide,
            routes!(write::close_comments, write::open_comments),
        ))
        .layer(DefaultBodyLimit::max(BODY_LIMIT_BYTES))
        .layer(map_response(no_store))
}

async fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(NO_STORE));
    response
}

fn directory(state: &AppState) -> Result<&dyn KeyDirectory, Failure> {
    state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))
}

fn standing(state: &AppState) -> Result<&dyn AccountStanding, Failure> {
    state
        .account_standing()
        .ok_or(Failure::Internal("the app has no account standing"))
}

fn cases(state: &AppState) -> Result<&dyn ContentCases, Failure> {
    state.content_cases().ok_or(Failure::Internal(
        "the app cannot tell which comments a case needs",
    ))
}

fn hub(state: &AppState) -> Result<&dyn HubDirectory, Failure> {
    state
        .hub_directory()
        .ok_or(Failure::Internal("the app has no key directory that signs"))
}

fn posts(state: &AppState) -> Result<&dyn PublishedPosts, Failure> {
    state
        .published_posts()
        .ok_or(Failure::Internal("the app has no published posts"))
}

fn media_key(state: &AppState) -> Result<&dyn HubRecordSigner, Failure> {
    state
        .record_signer()
        .ok_or(Failure::Internal("the app has no signer of records"))
}
