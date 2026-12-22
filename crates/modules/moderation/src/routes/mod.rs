//! The HTTP routes of the moderation module: the report route, which an
//! account signs, those for a report without an account, and the staff
//! routes under `/moderation`, which require the permission `moderate`.

mod bodies;
mod open;
mod parse;
mod people;
mod staff;

use axum::Json;
use axum::extract::DefaultBodyLimit;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AccountStanding, AppState, LimitClass, ProfileWords, PublishedComments, PublishedPosts,
    PublishedProfiles, PublishedStories, StaffLog, limited, open_to_closed,
};

use crate::error::Failure;
use crate::hex;
use crate::store::{self, Named, Written};

pub use bodies::{
    AppealReceived, AuthorRecord, CaseComment, CaseCommentState, CaseDirectory, CaseList, CasePost,
    CasePostState, CaseProfile, CaseProfileState, CaseProfileWords, CaseStory, CaseStoryState,
    CaseSummary, CaseView, ComplaintDecisionView, ComplaintList, ComplaintReceived,
    ComplaintSummary, ComplaintView, Contact, ContentRef, CountedRemoval, DecisionView, NewAppeal,
    NewComplaint, NewComplaintDecision, NewDecision, NewRemoval, NewReport, OtherRead,
    OwnProfileReport, OwnReport, OwnReportDecision, OwnReportList, OwnStoryReport,
    ReplacingRemoval, ReportCode, ReportReceived, ReportView, Statement, StatementList,
};
pub use parse::EXPLANATION_MAX_CHARS;

/// The routes, with their rate limit classes: a report, an appeal and a
/// complaint are `report`, a budget per account, so one person cannot
/// flood the queue; the staff routes are `staff`, spent against the
/// client address as every staff route; the author's statements and the
/// reporter's reports are `account_read`, as every signed read of the
/// caller's own records. A report without an account is `open_report`, spent
/// against the client address; the read by its code is `post_read`, as
/// other unsigned reads by an id.
pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::Report, routes!(people::post_report)))
        .merge(
            OpenApiRouter::default()
                .routes(limited(
                    LimitClass::OpenReport,
                    routes!(open::post_open_report),
                ))
                .layer(DefaultBodyLimit::max(open::REPORT_BODY_LIMIT)),
        )
        .merge(
            OpenApiRouter::default()
                .routes(limited(
                    LimitClass::PostRead,
                    routes!(open::read_open_report),
                ))
                .layer(DefaultBodyLimit::max(open::CODE_BODY_LIMIT)),
        )
        .routes(limited(LimitClass::Report, routes!(people::post_appeal)))
        .routes(limited(LimitClass::Staff, routes!(staff::list_cases)))
        .routes(limited(LimitClass::Staff, routes!(staff::get_case)))
        .routes(limited(LimitClass::Staff, routes!(staff::get_case_post)))
        .routes(limited(LimitClass::Staff, routes!(staff::get_case_comment)))
        .routes(limited(LimitClass::Staff, routes!(staff::get_case_story)))
        .routes(limited(LimitClass::Staff, routes!(staff::get_case_profile)))
        .routes(limited(LimitClass::Staff, routes!(staff::decide_case)))
        .routes(open_to_closed(limited(
            LimitClass::AccountRead,
            routes!(people::list_statements),
        )))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(people::list_own_reports),
        ))
        .routes(open_to_closed(limited(
            LimitClass::Report,
            routes!(people::post_complaint),
        )))
        .routes(limited(LimitClass::Staff, routes!(staff::list_complaints)))
        .routes(limited(LimitClass::Staff, routes!(staff::decide_complaint)))
}

fn wired<'a, T: ?Sized>(found: Option<&'a T>, what: &'static str) -> Result<&'a T, Failure> {
    found.ok_or(Failure::Internal(what))
}

fn posts(state: &AppState) -> Result<&dyn PublishedPosts, Failure> {
    wired(state.published_posts(), "the app has no published posts")
}

fn comments(state: &AppState) -> Result<&dyn PublishedComments, Failure> {
    wired(
        state.published_comments(),
        "the app has no published comments",
    )
}

fn stories(state: &AppState) -> Result<&dyn PublishedStories, Failure> {
    wired(
        state.published_stories(),
        "the app has no published stories",
    )
}

fn profiles(state: &AppState) -> Result<&dyn PublishedProfiles, Failure> {
    wired(
        state.published_profiles(),
        "the app has no published profiles",
    )
}

fn standing(state: &AppState) -> Result<&dyn AccountStanding, Failure> {
    wired(state.account_standing(), "the app has no account standing")
}

fn staff_log(state: &AppState) -> Result<&dyn StaffLog, Failure> {
    wired(state.staff_log(), "the app has no staff log")
}

fn reporting(state: &AppState) -> Result<store::Reporting<'_>, Failure> {
    Ok(store::Reporting {
        posts: posts(state)?,
        comments: comments(state)?,
        stories: stories(state)?,
        profiles: profiles(state)?,
        standing: standing(state)?,
    })
}

fn restrictions(state: &AppState) -> Result<store::Restrictions<'_>, Failure> {
    Ok(store::Restrictions {
        posts: posts(state)?,
        comments: comments(state)?,
        stories: stories(state)?,
        profiles: profiles(state)?,
        delisting: wired(state.media_delisting(), "the app has no delist list")?,
        standing: standing(state)?,
        blocks: wired(state.block_check(), "the app has no block check")?,
        suspension: wired(
            state.account_suspension(),
            "the app has no account suspension",
        )?,
        directory: wired(state.key_directory(), "the app has no key directory")?,
    })
}

/// 201 for what the hub took now, 200 for the first of a repeat.
fn answer<T, V: Serialize>(written: Written<T>, view: impl FnOnce(T) -> V) -> Response {
    let (status, held) = match written {
        Written::New(new) => (StatusCode::CREATED, new),
        Written::Existing(old) => (StatusCode::OK, old),
    };
    (status, Json(view(held))).into_response()
}

const PROBLEM: &str = "application/problem+json";

fn words_view(words: ProfileWords) -> CaseProfileWords {
    CaseProfileWords {
        handle: words.handle,
        display_name: words.display_name,
        bio: words.bio,
    }
}

fn content_ref(content: &store::Content) -> ContentRef {
    let (post_id, comment_id, story_id) = match content.named {
        Named::Post(id) => (Some(id), None, None),
        Named::Comment {
            comment_id,
            post_id,
        } => (Some(post_id), Some(comment_id), None),
        Named::Story(id) => (None, None, Some(id)),
        Named::Profile(_) => (None, None, None),
    };
    ContentRef {
        kind: content.named.kind(),
        author: content.author.map(|author| hex(author.as_bytes())),
        post_id: post_id.map(|id| id.to_text()),
        comment_id: comment_id.map(|id| id.to_text()),
        story_id: story_id.map(|id| id.to_text()),
    }
}
