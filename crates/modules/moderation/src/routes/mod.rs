//! The HTTP routes of the moderation module: the report route, which an
//! account signs, those for a report without an account, and the staff
//! routes under `/moderation`, which require the permission `moderate`.

mod bodies;
mod crime;
mod information;
mod open;
mod orders;
mod parse;
mod people;
mod staff;
mod transparency;

use axum::Json;
use axum::extract::DefaultBodyLimit;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AccountStanding, AppState, CollaborationRequests, LimitClass, ProfileWords, PublishedComments,
    PublishedPosts, PublishedProfiles, PublishedStories, StaffLog, limited, open_to_closed,
};

use crate::error::Failure;
use crate::hex;
use crate::store::{self, Named, PageOf, PageSources, Written};

pub use bodies::{
    AppealReceived, AuthorRecord, CaseComment, CaseCommentState, CaseDirectory, CaseList,
    CaseMessage, CaseMessages, CaseOrganisation, CaseOrganisationState, CasePictures, CasePost,
    CasePostState, CaseProfile, CaseProfileState, CaseProfileWords, CaseProject, CaseRequest,
    CaseRequestState, CaseStory, CaseStoryState, CaseSummary, CaseView, ComplaintDecisionView,
    ComplaintList, ComplaintReceived, ComplaintSummary, ComplaintView, Contact, ContentRef,
    CountedRemoval, DecisionView, HeldEntry, HeldList, KnownImageView, NewAppeal, NewComplaint,
    NewComplaintDecision, NewDecision, NewOpenComplaint, NewRemoval, NewReport, NewSuspensionEnd,
    NewTakeBack, OtherRead, OwnMessagesReport, OwnOrganisationReport, OwnProfileReport,
    OwnProjectReport, OwnReport, OwnReportDecision, OwnReportList, OwnRequestReport,
    OwnStoryReport, ReplacingRemoval, ReportCode, ReportReceived, ReportView, ReportedMessage,
    ReporterRecord, ReviewStatement, Statement, StatementList, StatementMessage, StatementOrder,
    StatementOrganisation, StatementProject, StatementReview, SuspensionEnd, TakenBack, Unfounded,
};
pub use crime::{CrimeReport, CrimeReportView};
pub use information::{
    Disclosure, DisclosureList, InformationGiven, InformationOrder, InformationOrderList,
    InformationOrderView, NewInformationOrder,
};
pub use orders::{
    NamedContent, NewOrder, NewOrderEnd, NewSilence, Order, OrderAnswer, OrderList, OrderView,
    OrderedContent,
};
pub use parse::EXPLANATION_MAX_CHARS;
pub(crate) use people::{review_view, statement_view};
pub use transparency::{TransparencyDraft, TransparencyYear, TransparencyYears};

/// The routes, with their rate limit classes: a report, an appeal and a
/// complaint are `report`, a budget per account, so one person cannot
/// flood the queue; the staff routes are `staff`, spent against the
/// client address as every staff route; the author's statements, what of
/// theirs waits for a check, what authorities got about them and the reporter's
/// reports are `account_read`,
/// as every signed read of the caller's own records. A report without an account is `open_report`, spent
/// against the client address, and so is a complaint with its code, which a
/// moderator reads too; the read by the code is `post_read`, as other
/// unsigned reads by an id. The published transparency numbers are
/// `cost_read`, a public page read once as it opens.
pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::Report, routes!(people::post_report)))
        .merge(
            OpenApiRouter::default()
                .routes(limited(
                    LimitClass::OpenReport,
                    routes!(open::post_open_report),
                ))
                .routes(limited(
                    LimitClass::OpenReport,
                    routes!(open::post_open_complaint),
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
        .routes(limited(LimitClass::Staff, routes!(staff::get_case_image)))
        .routes(limited(LimitClass::Staff, routes!(staff::get_case_preview)))
        .routes(limited(LimitClass::Staff, routes!(staff::get_case_comment)))
        .routes(limited(LimitClass::Staff, routes!(staff::get_case_story)))
        .routes(limited(LimitClass::Staff, routes!(staff::get_case_profile)))
        .routes(limited(
            LimitClass::Staff,
            routes!(staff::get_case_organisation),
        ))
        .routes(limited(LimitClass::Staff, routes!(staff::get_case_project)))
        .routes(limited(LimitClass::Staff, routes!(staff::get_case_request)))
        .routes(limited(
            LimitClass::Staff,
            routes!(staff::get_case_messages),
        ))
        .routes(limited(
            LimitClass::Staff,
            routes!(staff::get_case_message_photo),
        ))
        .routes(limited(LimitClass::Staff, routes!(staff::decide_case)))
        .routes(limited(LimitClass::Staff, routes!(staff::end_suspension)))
        .routes(limited(LimitClass::Staff, routes!(staff::take_back)))
        .routes(limited(LimitClass::Staff, routes!(staff::tell_author)))
        .routes(open_to_closed(limited(
            LimitClass::AccountRead,
            routes!(people::list_statements),
        )))
        .routes(open_to_closed(limited(
            LimitClass::AccountRead,
            routes!(people::list_held),
        )))
        .routes(open_to_closed(limited(
            LimitClass::AccountRead,
            routes!(people::list_own_reports),
        )))
        .routes(open_to_closed(limited(
            LimitClass::Report,
            routes!(people::post_complaint),
        )))
        .routes(limited(
            LimitClass::Staff,
            routes!(orders::list_orders, orders::enter_order),
        ))
        .routes(limited(LimitClass::Staff, routes!(orders::answer_order)))
        .routes(limited(LimitClass::Staff, routes!(orders::set_silence)))
        .routes(limited(LimitClass::Staff, routes!(orders::end_order)))
        .routes(limited(
            LimitClass::Staff,
            routes!(crime::note_crime_report),
        ))
        .routes(limited(
            LimitClass::Staff,
            routes!(
                information::list_information,
                information::enter_information
            ),
        ))
        .routes(limited(
            LimitClass::Staff,
            routes!(information::answer_information),
        ))
        .routes(limited(
            LimitClass::Staff,
            routes!(information::silence_information),
        ))
        .routes(limited(
            LimitClass::Staff,
            routes!(information::tell_information),
        ))
        .routes(open_to_closed(limited(
            LimitClass::AccountRead,
            routes!(information::list_disclosures),
        )))
        .routes(limited(LimitClass::Staff, routes!(staff::list_complaints)))
        .routes(limited(LimitClass::Staff, routes!(staff::decide_complaint)))
        .routes(limited(
            LimitClass::CostRead,
            routes!(transparency::list_years),
        ))
        .routes(limited(
            LimitClass::Staff,
            routes!(transparency::get_year, transparency::publish_year),
        ))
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

fn pages(state: &AppState) -> Result<PageSources<'_>, Failure> {
    Ok(PageSources {
        organisations: wired(
            state.published_organisations(),
            "the app has no published organisations",
        )?,
        projects: wired(
            state.published_projects(),
            "the app has no published projects",
        )?,
    })
}

fn requests(state: &AppState) -> Result<&dyn CollaborationRequests, Failure> {
    wired(
        state.collaboration_requests(),
        "the app has no requests to work together",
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
        pages: pages(state)?,
        pictures: state.page_pictures(),
        read: state.pages(),
        requests: requests(state)?,
        standing: standing(state)?,
        conversations: state.conversations(),
        checker: state.message_checker(),
        attachments: state.message_attachments(),
    })
}

pub(crate) fn restrictions(state: &AppState) -> Result<store::Restrictions<'_>, Failure> {
    Ok(store::Restrictions {
        state,
        posts: posts(state)?,
        comments: comments(state)?,
        stories: stories(state)?,
        profiles: profiles(state)?,
        pages: pages(state)?,
        pictures: state.page_pictures(),
        requests: requests(state)?,
        drafts: state.collaboration_drafts(),
        manifests: state.manifest_records(),
        delisting: wired(state.media_delisting(), "the app has no delist list")?,
        attachments: state.message_attachments(),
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
        goal: words.goal,
        links: words.links,
        title: words.title,
        legal_notice: words.legal_notice,
    }
}

fn content_ref(content: &store::Content) -> ContentRef {
    let mut named = ContentRef {
        kind: content.named.kind(),
        author: content.author.map(|author| hex(author.as_bytes())),
        post_id: None,
        comment_id: None,
        story_id: None,
        organisation_id: None,
        project_id: None,
        collaboration_request_id: None,
    };
    match &content.named {
        Named::Post(id) => named.post_id = Some(id.to_text()),
        Named::Comment {
            comment_id,
            post_id,
        } => {
            named.post_id = Some(post_id.to_text());
            named.comment_id = Some(comment_id.to_text());
        }
        Named::Story(id) => named.story_id = Some(id.to_text()),
        Named::Profile(_) | Named::Messages(_) => {}
        Named::Page { of, id, .. } => match of {
            PageOf::Organisation => named.organisation_id = Some(hex(id)),
            PageOf::Project => named.project_id = Some(hex(id)),
        },
        Named::Request { id, .. } => named.collaboration_request_id = Some(hex(id)),
    }
    named
}
