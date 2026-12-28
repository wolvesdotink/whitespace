//! The routes an account signs: reports, appeals, statements and complaints.

use axum::Json;
use axum::extract::State;
use axum::response::Response;
use ws_core::{
    ActingRole, AppState, Problem, ReviewDecision, ReviewVerdict, ShowsImage, SignedRequest,
    acting_account_on, begin_write, contesting_account, parse_hex, reading_account, reading_member,
};
use ws_protocol::{AccountId, ContentId};

use super::bodies::{
    AppealReceived, ComplaintReceived, HeldEntry, HeldList, NewAppeal, NewComplaint, NewReport,
    OwnMessagesReport, OwnOrganisationReport, OwnProfileReport, OwnProjectReport, OwnReport,
    OwnReportDecision, OwnReportList, OwnRequestReport, OwnStoryReport, ReplacingRemoval,
    ReportReceived, ReviewStatement, Statement, StatementList, StatementMessage,
    StatementOrganisation, StatementProject, StatementReview,
};
use super::parse::{
    malformed, next_cursor, organisation_query, parse_complaint, parse_report, read_time_cursor,
    time_cursor,
};
use super::{
    PROBLEM, answer, comments, content_ref, pages, posts, reporting, standing, stories, wired,
    words_view,
};
use crate::error::Failure;
use crate::store::{self, Named, OwnDecision, PageOf, Person, Reported, Verdict};
use crate::{Ground, Outcome, ReviewOutcome, hex};

/// Report a post, a comment, a story, a profile, an organisation, a project, a
/// request to work together or messages.
///
/// The signed-in caller tells the platform that a published post, a comment
/// others can see under it, a live story, the profile of an account, or the
/// public page of an organisation or a project is illegal or breaks the guideline. A report
/// of a profile or an organisation is about the words it shows when the hub
/// takes the report: once its owner changes them, a report opens a case of its
/// own. The same holds for a report of a request to work together, which is
/// about what the other side wrote in it, in whatever state it is; only its two
/// sides can send one. If a side is an organisation, an owner or an admin
/// sends it with `organisation`, and it is the organisation's: it reads the
/// report, its outcome and its complaint. A report of illegal content is a notice of
/// article 16 of the Digital Services Act: it states good faith and, outside child sexual abuse
/// material, gives the reporter's name and email address. The report opens a
/// case for the content, or joins its open case. The answer is the reporter's
/// confirmation. Reporting the same content again while its case is open
/// answers the first report and changes nothing. Nobody but staff who moderate
/// learns of a report.
///
/// A report of messages is one by a member of their conversation. It hands over
/// 1 to 20 messages of one other account, each with the evidence that the
/// reporter's device kept, against which the hub checks who sent it, what it
/// says and when it came. One that fails refuses the whole report.
#[utoipa::path(
    post,
    path = "/reports",
    tag = "moderation",
    params(("organisation" = Option<String>, Query, description = "The id of the organisation to report a request to work together for, 32 lowercase hex digits.")),
    request_body = NewReport,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The hub took the report now.", body = ReportReceived),
        (status = 200, description = "The caller reported this content in its open case before: the first report, unchanged.", body = ReportReceived),
        (status = 400, description = "`malformed`: the body is not JSON of this shape, names an unknown category or ground, names no content or two, or an id does not parse. Or the query holds anything but one `organisation`, or names one for a report of anything but a request to work together. Or the signature header does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`reports_set_aside`: a moderator found reports of this account manifestly unfounded, warned it, and set its reports aside until the time in the member `until`. A report in the category `child_sexual_abuse`, `violence_or_threat` or `self_harm` still goes through.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`post_not_found`: no published post has this id. `comment_not_found`, for a report of a comment: no comment that others can see has this id under this post. `story_not_found`, for a report of a story: no live story has this id, the same for one that ended, was deleted or is withheld. `profile_not_found`, for a report of a profile: no account with this id shows a profile, the same for an account without one, a deleted one, one that never was and one whose profile is withheld. `organisation_not_found`, for a report of an organisation: no organisation with this id has a public page, the same for an unverified one, one whose page a moderator removed, one that closed and one that never was. The same code for the query `organisation`: the caller is no owner or admin of an organisation with this id that has a voice key. `project_not_found`, for a report of a project: no project with this id has a public page. `request_not_found`, for a report of a request to work together: the caller is no side of a request with this id, or the other side wrote nothing in it, or a moderator removed it. `conversation_not_found`, for a report of messages: the caller is not in a conversation with this id, or the account that sent them is deleted. Content of an account a moderator's decision closed answers as content that is not there, but for a request.", body = Problem, content_type = PROBLEM),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_report`: a member breaks a rule; `pointer` names it. The explanation is empty, too long or holds control characters; good faith is missing or false on an illegal report, or given on another; a name and email address are missing or malformed on an illegal report outside child sexual abuse, or given on another. Or the report has no messages or more than 20, or they are the caller's own (`/account`), or one of them, such as `/messages/3`, is not what its tag proves, is no text or stands there twice.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn post_report(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    let for_organisation = organisation_query(&signed)?;
    let body: NewReport = signed.json()?;
    if body.request_id.is_some() {
        return Err(malformed(
            "Only a report without an account has a request_id.",
        ));
    }
    let report = parse_report(body)?;
    if for_organisation && !matches!(report.named, Reported::Request(_)) {
        return Err(malformed(
            "An organisation reports a request to work together and nothing else.",
        ));
    }
    let with = reporting(&state)?;
    let mut tx = begin_write(state.pool()).await?;
    let mut others = Vec::new();
    let named = signed.query_values(b"organisation").next();
    if let (Reported::Request(id), Some(organisation)) = (&report.named, named.and_then(parse_hex))
    {
        // The other side, whose account is locked together with the two that
        // act. It never changes, and a stranger is refused before they learn it.
        let organisation = AccountId::from_bytes(organisation);
        let read = with
            .requests
            .reported_request(&mut tx, id, &organisation, false);
        others.extend(read.await?.map(|request| request.author));
    }
    let role = ActingRole::Admin;
    let reporter = acting_account_on(&state, &mut tx, &signed, role, &others).await?;
    let written = store::report(tx, with, &Person::Account(reporter), &report).await?;
    Ok(answer(written, |received| ReportReceived {
        report_id: hex(&received.report_id),
        received_at: received.received_at,
        code: None,
    }))
}

/// Appeal what the review decided of a comment.
///
/// The writer of a comment in `held`, `rephrase` or `unreviewable` state asks
/// that a person decides about it. The appeal opens a case that a moderator
/// reads and decides. One appeal per comment: appealing again answers the
/// first, unchanged. The rate limit class is `report`.
#[utoipa::path(
    post,
    path = "/appeals",
    tag = "moderation",
    request_body = NewAppeal,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The hub took the appeal now.", body = AppealReceived),
        (status = 200, description = "The caller appealed this comment before: the first case, unchanged.", body = AppealReceived),
        (status = 400, description = "`malformed`: the body is not JSON of this shape, or the comment id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`comment_not_found`: no comment of this account that the review did not publish has this id.", body = Problem, content_type = PROBLEM),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn post_appeal(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    if !signed.query_pairs().is_empty() {
        return Err(malformed("This route takes no query."));
    }
    let body: NewAppeal = signed.json()?;
    let comment_id = ContentId::from_text(&body.comment_id)
        .map_err(|_| malformed("comment_id is 66 lowercase hex digits."))?;
    let written = store::appeal(
        state.pool(),
        comments(&state)?,
        standing(&state)?,
        &signed.caller().account(),
        &comment_id,
    )
    .await?;
    Ok(answer(written, |received| AppealReceived {
        case_id: hex(&received.case_id),
        received_at: received.received_at,
    }))
}

/// `statement` as its reader gets it, from the route and in the export.
pub(crate) fn statement_view(statement: store::Statement) -> Statement {
    let request = match &statement.content.named {
        Named::Request { words, .. } => words.clone(),
        _ => None,
    };
    let (organisation, project) = match &statement.content.named {
        Named::Page { of, words, .. } => {
            let (name, description) = (words.name.clone(), words.description.clone());
            let (links, website) = (words.links.clone(), words.website.clone());
            match of {
                PageOf::Organisation => {
                    let words = StatementOrganisation {
                        name,
                        description,
                        links,
                        website,
                    };
                    (Some(words), None)
                }
                PageOf::Project => {
                    let words = StatementProject {
                        name,
                        description,
                        links,
                    };
                    (None, Some(words))
                }
            }
        }
        Named::Post(_)
        | Named::Comment { .. }
        | Named::Story(_)
        | Named::Profile(_)
        | Named::Request { .. }
        | Named::Messages(_) => (None, None),
    };
    let decided = statement.decided;
    let (outcome, ground, law, rule) = decided.decision.ruling.columns();
    let (suspended_until, account_closed) = decided.decision.ruling.sanction_columns();
    let media_delisted = decided.delisted();
    Statement {
        case_id: hex(&statement.case_id),
        content: content_ref(&statement.content),
        // The hub publishes a story at the time it receives it.
        published_at: statement
            .sent_at
            .filter(|_| matches!(statement.content.named, Named::Story(_))),
        profile: statement.content.words().cloned().map(words_view),
        organisation,
        project,
        request,
        withheld_nothing: outcome == Outcome::Removed && !decided.withheld.any,
        withheld_fields: match statement.content.named {
            Named::Page { .. } => decided.decision.fields,
            Named::Post(_)
            | Named::Comment { .. }
            | Named::Story(_)
            | Named::Profile(_)
            | Named::Request { .. }
            | Named::Messages(_) => decided.withheld.fields,
        },
        topic: decided.decision.ruling.topic().map(str::to_owned),
        area: decided.decision.ruling.area_view(),
        messages: statement
            .messages
            .into_iter()
            .map(statement_message)
            .collect(),
        outcome,
        reach: decided.reach,
        ends_at: decided.ends_at,
        suspended_until,
        suspension_end: decided.suspension_end.map(|(end, _)| end),
        counted_removals: decided.counted_removals,
        account_closed,
        taken_back: decided.taken_back.map(|(taken_back, _)| taken_back),
        decided_at: decided.decided_at,
        started_by: decided.started_by,
        automated: decided.automated,
        ground,
        law: law.map(str::to_owned),
        rule,
        explanation: decided.decision.explanation,
        media_delisted,
        terrorist: decided.decision.ruling.terrorist(),
        kept_until: statement.kept_until,
        complaint: statement.complaint,
        reversed_at: statement.reversed_at,
        orders: statement.orders,
        review: statement.review.map(|review| outcome_view(&review)),
    }
}

fn outcome_view(review: &ReviewDecision) -> StatementReview {
    let (outcome, reason) = match review.verdict {
        ReviewVerdict::Held(reason) => (ReviewOutcome::Held, Some(reason)),
        ReviewVerdict::Rephrase(reason) => (ReviewOutcome::Rephrase, Some(reason)),
        ReviewVerdict::Unreviewable => (ReviewOutcome::Unreviewable, None),
    };
    StatementReview {
        outcome,
        reason: reason.map(|reason| reason.code().to_owned()),
        decided_at: review.position.0,
    }
}

/// `review` as its reader gets it, from the route and in the export.
pub(crate) fn review_view(review: &store::Review) -> ReviewStatement {
    ReviewStatement {
        comment_id: review.decision.comment_id.to_text(),
        post_id: review.decision.post_id.map(|id| id.to_text()),
        review: outcome_view(&review.decision),
        complaint: review.complaint.clone(),
    }
}

fn statement_message(message: store::CaseMessage) -> StatementMessage {
    StatementMessage {
        received_at: message.received_at,
        text: message.text,
        photo: message.photo.is_some(),
    }
}

/// The statements of reasons about the caller's own content, or about what an
/// organisation published.
///
/// With `organisation` an owner or an admin of an organisation that has a voice
/// key reads the statements about its page and what it published in its own
/// name. Every other member reads there those about the posts and stories they published
/// themselves, and complains about none: they are the organisation's.
/// Until it has a key, its owners read those about its page among their own.
///
/// Each decision of a moderator that restricts content the caller wrote,
/// newest first: today a removal that withheld a post, a comment, a story or
/// the page of an organisation, one of what the caller wrote in a request to work
/// together, one from the caller's
/// profile, a warning for messages the caller sent, or one that suspended the caller until `suspended_until` or closed
/// their account, the statements about each kind but posts in a list of
/// their own. A statement about a profile gives the words the case is about,
/// and which of them the decision removed, if any. The comments of the caller
/// that the review did not publish stand in `review_statements`, each until a
/// moderator decided its appeal. A statement says which content, what was decided, how far it reaches
/// and until when, when, what started the case and that a person decided, the
/// ground with the law or the guideline rule, the moderator's explanation,
/// whether the media of the post or the story, or the photos of the messages,
/// were delisted, and whether the
/// platform takes a complaint about it. It never says who reported, how often,
/// or what a report said, and never names the moderator. A decision of no
/// action is not listed. Reading writes nothing. Pass `cursor` from the last
/// page for the next.
#[utoipa::path(
    get,
    path = "/statements",
    tag = "moderation",
    params(
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose statements to read, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "A page of the statements, newest first.", body = StatementList),
        (status = 400, description = "`malformed`: more than one `cursor` or `organisation`, or one that is no id. `invalid_cursor`: the cursor is malformed. Or the signature header does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`organisation_not_found`: the caller is no member of an organisation with this id that has a voice key.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn list_statements(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<StatementList>, Failure> {
    let after = read_time_cursor(&signed)?;
    let (account, member) = reading_member(&state, &signed, ActingRole::Admin).await?;
    let member = match &member {
        Some(member) => Some((member, posts(&state)?, stories(&state)?)),
        None => None,
    };
    let (pages, standing) = (pages(&state)?, standing(&state)?);
    let comments = comments(&state)?;
    let page = store::statements(
        state.pool(),
        pages,
        standing,
        comments,
        &account,
        member,
        after,
    )
    .await?;
    let mut list = StatementList {
        statements: Vec::new(),
        comment_statements: Vec::new(),
        story_statements: Vec::new(),
        profile_statements: Vec::new(),
        organisation_statements: Vec::new(),
        project_statements: Vec::new(),
        message_statements: Vec::new(),
        request_statements: Vec::new(),
        review_statements: page.reviews.iter().map(review_view).collect(),
        next_cursor: page.next.map(time_cursor),
    };
    for statement in page.statements {
        match statement.content.named {
            Named::Post(_) => &mut list.statements,
            Named::Comment { .. } => &mut list.comment_statements,
            Named::Story(_) => &mut list.story_statements,
            Named::Profile(_) => &mut list.profile_statements,
            Named::Page { of, .. } => match of {
                PageOf::Organisation => &mut list.organisation_statements,
                PageOf::Project => &mut list.project_statements,
            },
            Named::Request { .. } => &mut list.request_statements,
            Named::Messages(_) => &mut list.message_statements,
        }
        .push(statement_view(statement));
    }
    Ok(Json(list))
}

/// The caller's posts, stories and picture that wait for a person's check.
///
/// The hub shows such a post, story or picture to nobody until a person looked
/// at it.
/// The list says since when, and not why. It also holds one whose removal the
/// caller cannot read yet. It leaves out what the caller deleted
/// or replaced and a story that ended. What a person then removed has a statement at
/// `GET /moderation/statements`. Reading writes nothing.
///
/// With `organisation` its owners and admins read what waits of the
/// organisation, and every other member what they published themselves.
#[utoipa::path(
    get,
    path = "/held",
    tag = "moderation",
    params(("organisation" = Option<String>, Query, description = "The id of the organisation whose posts and stories to read, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "What waits, the last one first.", body = HeldList),
        (status = 400, description = "`malformed`: more than one `organisation`, or one that is no id. Or the signature header does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`organisation_not_found`: the caller is no member of an organisation with this id that has a voice key.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn list_held(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<HeldList>, Failure> {
    let (account, member) = reading_member(&state, &signed, ActingRole::Admin).await?;
    let manifests = wired(state.manifest_records(), "the app has no manifest records")?;
    let sources = (posts(&state)?, stories(&state)?);
    let (pool, pictures) = (state.pool(), state.page_pictures());
    let held = store::held(
        pool,
        sources,
        pictures,
        manifests,
        &account,
        member.as_ref(),
    )
    .await?;
    let held = held.into_iter().map(|(content, since)| {
        let mut entry = HeldEntry {
            post_id: None,
            story_id: None,
            picture: None,
            since,
        };
        let (named, id) = match content {
            ShowsImage::Post(id) => (&mut entry.post_id, id),
            ShowsImage::Story(id) => (&mut entry.story_id, id),
            ShowsImage::Picture(id) => (&mut entry.picture, id),
        };
        *named = Some(id.to_text());
        entry
    });
    Ok(Json(HeldList {
        held: held.collect(),
    }))
}

fn own_decision_view(decision: OwnDecision) -> OwnReportDecision {
    let (outcome, ground) = verdict_columns(decision.verdict);
    OwnReportDecision {
        decided_at: decision.decided_at,
        outcome,
        ground,
        automated: decision.automated,
        complaint: decision.complaint,
        reversed_at: decision.reversed_at,
        replaced_by: decision.replaced_by.map(|replacement| {
            let (outcome, ground) = verdict_columns(replacement.verdict);
            ReplacingRemoval {
                outcome,
                ground,
                decided_at: replacement.decided_at,
                reversed_at: replacement.reversed_at,
            }
        }),
        unfounded: decision.unfounded,
    }
}

fn verdict_columns(verdict: Verdict) -> (Outcome, Option<Ground>) {
    match verdict {
        Verdict::NoAction => (Outcome::NoAction, None),
        Verdict::Removed(ground) => (Outcome::Removed, Some(ground)),
        Verdict::TopicRemoved(ground) => (Outcome::TopicRemoved, Some(ground)),
        Verdict::AreaRemoved(ground) => (Outcome::AreaRemoved, Some(ground)),
        Verdict::MarkedAsAd(ground) => (Outcome::MarkedAsAd, Some(ground)),
        Verdict::Warned(ground) => (Outcome::Warned, Some(ground)),
    }
}

/// The reports the caller sent, and what became of each.
///
/// Each report the caller sent, newest first, with its id and the time
/// the hub received it, as the confirmation gave them, what the caller
/// said is wrong, the post it named,
/// the comment and the post it stands under, the story, the account whose
/// profile or messages it named, or the organisation, the reports of each kind but posts in a list of their own,
/// and the decision of its case once a moderator decided it: when, no
/// action, removed, only its topic or its place taken off or marked as an advertisement, for a removal whether as illegal or as against the
/// guideline, that a person decided, and whether the platform takes a
/// complaint about it. It never names the author of a post, a comment or a
/// story, the words a profile or an organisation had, another report
/// or how many there are, the moderator, or the case. Reading writes
/// nothing. Pass `cursor` from the last page for the next.
#[utoipa::path(
    get,
    path = "/reports",
    tag = "moderation",
    params(
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before."),
        ("organisation" = Option<String>, Query, description = "The id of the organisation whose reports to read, 32 lowercase hex digits. The caller is one of its owners or admins."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "A page of the caller's reports, or of those of the organisation, newest first.", body = OwnReportList),
        (status = 400, description = "`malformed`: more than one `cursor` or `organisation`, or one that is no id. `invalid_cursor`: the cursor is malformed. Or the signature header does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`organisation_not_found`: the caller is no owner or admin of an organisation with this id that has a voice key.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn list_own_reports(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<OwnReportList>, Failure> {
    let after = read_time_cursor(&signed)?;
    let reporter = Person::Account(reading_account(&state, &signed, ActingRole::Admin).await?);
    let page = store::own_reports(state.pool(), &reporter, after).await?;
    Ok(Json(report_list(page)))
}

/// A page of reports as their reporter reads it.
pub(super) fn report_list(page: Vec<store::OwnReport>) -> OwnReportList {
    let next_cursor = next_cursor(&page, |last| {
        time_cursor((last.received.received_at, last.received.report_id))
    });
    let mut list = OwnReportList {
        reports: Vec::new(),
        comment_reports: Vec::new(),
        story_reports: Vec::new(),
        profile_reports: Vec::new(),
        organisation_reports: Vec::new(),
        project_reports: Vec::new(),
        request_reports: Vec::new(),
        message_reports: Vec::new(),
        next_cursor,
    };
    for report in page {
        let report_id = hex(&report.received.report_id);
        let received_at = report.received.received_at;
        let category = report.category;
        let decision = report.decision.map(own_decision_view);
        let (reports, post_id, comment_id) = match report.content.named {
            Named::Post(id) => (&mut list.reports, id, None),
            Named::Comment {
                comment_id,
                post_id,
            } => (
                &mut list.comment_reports,
                post_id,
                Some(comment_id.to_text()),
            ),
            Named::Story(id) => {
                list.story_reports.push(OwnStoryReport {
                    report_id,
                    received_at,
                    category,
                    story_id: id.to_text(),
                    decision,
                });
                continue;
            }
            Named::Profile(_) => {
                let account = report.content.author;
                list.profile_reports.push(OwnProfileReport {
                    report_id,
                    received_at,
                    category,
                    account: account.map(|account| hex(account.as_bytes())),
                    decision,
                });
                continue;
            }
            Named::Messages(_) => {
                let account = report.content.author;
                list.message_reports.push(OwnMessagesReport {
                    report_id,
                    received_at,
                    category,
                    account: account.map(|account| hex(account.as_bytes())),
                    decision,
                });
                continue;
            }
            Named::Page { of, id, .. } => {
                match of {
                    PageOf::Organisation => list.organisation_reports.push(OwnOrganisationReport {
                        report_id,
                        received_at,
                        category,
                        organisation_id: hex(&id),
                        decision,
                    }),
                    PageOf::Project => list.project_reports.push(OwnProjectReport {
                        report_id,
                        received_at,
                        category,
                        project_id: hex(&id),
                        decision,
                    }),
                }
                continue;
            }
            Named::Request { id, .. } => {
                list.request_reports.push(OwnRequestReport {
                    report_id,
                    received_at,
                    category,
                    collaboration_request_id: hex(&id),
                    decision,
                });
                continue;
            }
        };
        reports.push(OwnReport {
            report_id,
            received_at,
            category,
            post_id: post_id.to_text(),
            comment_id,
            decision,
        });
    }
    list
}

/// Complain about a decision.
///
/// The author of a decision's content contests it by the `case_id` of its
/// statement of reasons; a reporter contests the decision of their
/// report's case by the `report_id`. The hub takes a complaint at any
/// time after the decision. The answer is the complainant's confirmation.
/// Complaining again about the same decision answers the first complaint
/// and changes nothing. Staff who moderate read the complaint with the
/// case, nobody else learns of it, and a moderator decides it once; the
/// complainant reads the outcome in `complaint`. With `organisation` an owner
/// or an admin complains for an organisation that has a voice key, by a
/// `case_id` of its statements: it has one complaint for each decision, which
/// all of them read, and the hub does not record who sent it.
#[utoipa::path(
    post,
    path = "/complaints",
    tag = "moderation",
    params(("organisation" = Option<String>, Query, description = "The id of the organisation to complain for, 32 lowercase hex digits.")),
    request_body = NewComplaint,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The hub took the complaint now.", body = ComplaintReceived),
        (status = 200, description = "The caller, or somebody for the organisation, complained about this decision before: the first complaint, unchanged. The text of this one is dropped.", body = ComplaintReceived),
        (status = 400, description = "`malformed`: the body is not JSON of this shape, names both or neither of `case_id` and `report_id`, or an id does not parse. Or the query holds anything but one `organisation`. Or the signature header does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`decision_not_found`: no decision with this id is the caller's to contest. The same for an id that does not exist, an undecided case, and a decision of someone else. `organisation_not_found`: the caller is no owner or admin of an organisation with this id that has a voice key.", body = Problem, content_type = PROBLEM),
        (status = 409, description = "`decision_taken_back`: staff took the author's decision back, so nothing is left to contest.", body = Problem, content_type = PROBLEM),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_complaint`: the explanation is empty, too long or holds control characters; `pointer` is `/explanation`.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn post_complaint(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    organisation_query(&signed)?;
    let (contested, explanation) = parse_complaint(signed.json()?)?;
    let mut tx = begin_write(state.pool()).await?;
    let complainant = contesting_account(&state, &mut tx, &signed, ActingRole::Admin).await?;
    let written = store::complain(
        tx,
        standing(&state)?,
        pages(&state)?,
        &complainant,
        contested,
        &explanation,
    )
    .await?;
    Ok(answer(written, complaint_received))
}

/// The confirmation of a complaint.
pub(super) fn complaint_received(lodged: store::Lodged) -> ComplaintReceived {
    ComplaintReceived {
        complaint_id: hex(&lodged.complaint_id),
        received_at: lodged.received_at,
    }
}
