//! The routes that require `moderate`: the queue, the cases and the complaints.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderName, StatusCode, header};
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ws_core::{
    AppState, AreaView, CommentStanding, HeldContent, HeldPage, LookupError, ManifestRecords,
    PageStanding, PostStanding, Problem, ProfileField, StaffRequest, StoryStanding, require,
};
use ws_protocol::{ContentId, KeyId, UnixTime};

use super::bodies::{
    AuthorRecord, CaseComment, CaseCommentState, CaseDirectory, CaseList, CaseMessage,
    CaseMessages, CaseOrganisation, CaseOrganisationState, CasePictures, CasePost, CasePostState,
    CaseProfile, CaseProfileState, CaseProject, CaseRequest, CaseRequestState, CaseStory,
    CaseStoryState, CaseSummary, CaseView, ComplaintDecisionView, ComplaintList, ComplaintSummary,
    ComplaintView, Contact, CountedRemoval, DecisionView, KnownImageView, NewComplaintDecision,
    NewDecision, NewSuspensionEnd, NewTakeBack, OtherRead, ReportView,
};
use super::parse::{
    EXPLANATION_MAX_CHARS, bounded, case_id_of, cursor, invalid_cursor, malformed, next_cursor,
    one_cursor, parse_decision, parse_hex, parse_known, parse_removal, parse_unfounded,
    read_cursor,
};
use super::{
    PROBLEM, answer, comments, content_ref, pages, posts, profiles, requests, restrictions,
    staff_log, standing, stories, wired, words_view,
};
use crate::error::{Code, Failure};
use crate::hex;
use crate::store::{self, AFTER_URGENT, Decided, Earlier, NO_DEADLINE, NO_ORDER, PageOf};

fn decision_view(decided: Decided) -> DecisionView {
    let (taken_back, taken_back_by) = decided.taken_back.unzip();
    let (outcome, ground, law, rule) = decided.decision.ruling.columns();
    let (suspended_until, account_closed) = decided.decision.ruling.sanction_columns();
    DecisionView {
        outcome,
        ground,
        law: law.map(str::to_owned),
        rule,
        delist_media: decided.decision.ruling.delists_media(),
        terrorist: decided.decision.ruling.terrorist(),
        withheld: decided.withheld.any,
        fields: decided.decision.fields,
        messages: decided.decision.messages,
        withheld_fields: decided.withheld.fields,
        topic: decided.decision.ruling.topic().map(str::to_owned),
        area: decided.decision.ruling.area_view(),
        explanation: decided.decision.explanation,
        started_by: decided.started_by,
        automated: decided.automated,
        reach: decided.reach,
        ends_at: decided.ends_at,
        suspended_until,
        suspension_end: decided.suspension_end.map(|(end, _)| end),
        counted_removals: decided.counted_removals,
        account_closed,
        not_followed: decided.decision.ruling.not_followed(),
        matched: decided.decision.matched,
        untold_until: decided.untold_until,
        silent: decided.silent,
        fell_at: decided.fell_at,
        taken_back,
        taken_back_by: taken_back_by.map(|staff| hex(staff.as_bytes())),
        staff: hex(decided.staff.as_bytes()),
        decided_at: decided.decided_at,
    }
}

fn author_record(earlier: Earlier) -> AuthorRecord {
    AuthorRecord {
        after_illegal: earlier.after_illegal,
        after_suspension: earlier.after_suspension,
        after_removals: earlier.after_removals,
        removals: earlier
            .removals
            .into_iter()
            .map(|(ground, decided_at)| CountedRemoval { ground, decided_at })
            .collect(),
    }
}

/// The open cases. Requires `moderate`.
///
/// Cases that an order of an authority names come first, the nearest deadline
/// first. Then come those with a report of child sexual abuse, of violence or
/// a threat, or of self-harm, because a person's life or safety may depend on
/// it. Within these and within the others, those with a report that says
/// `illegal` come first, because a notice of illegal content must be handled
/// in a timely way, then the rest, oldest first. Pass `next_cursor` as
/// `cursor` for the next page, or `after_urgent` for the first page after
/// the ordered and the urgent cases.
#[utoipa::path(
    get,
    path = "/cases",
    tag = "moderation",
    params(("cursor" = Option<String>, Query, description = "The `next_cursor` or the `after_urgent` of a page.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "A page of open cases.", body = CaseList),
        (status = 400, description = "`malformed`: more than one `cursor`. `invalid_cursor`: the cursor is malformed.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn list_cases(
    State(state): State<AppState>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<CaseList>, Failure> {
    let after = one_cursor(staff.query_values(b"cursor"))?
        .map(read_cursor)
        .transpose()?;
    let (page, open_count, urgent_count) = store::queue(state.pool(), after).await?;
    let next_cursor = next_cursor(&page, |last| {
        cursor((last.due, last.urgent, last.illegal, last.seq))
    });
    let cases = page
        .iter()
        .map(|case| CaseSummary {
            case_id: hex(&case.case_id),
            content: content_ref(&case.content),
            started_by: case.started_by,
            opened_at: case.opened_at,
            report_count: case.reports,
            categories: case.categories.clone(),
            illegal: case.illegal,
            ordered: case.due != NO_ORDER,
            deadline_at: Some(case.due).filter(|due| *due < NO_DEADLINE),
        })
        .collect();
    Ok(Json(CaseList {
        cases,
        open_count,
        urgent_count,
        after_urgent: (urgent_count > 0).then(|| cursor(AFTER_URGENT)),
        next_cursor,
    }))
}

/// One case with its reports. Requires `moderate`.
///
/// Each report shows its category, ground, explanation and the time the
/// hub received it, and for an `illegal` report the name and email address
/// the reporter gave, until the hub clears them some time after the last
/// decision. No report names the reporter's account. The case names the
/// content; the routes below this one read it. Every read writes an entry
/// `case_read` to the staff log, and the answer says who else read the
/// case lately, and which earlier removals count against the author.
#[utoipa::path(
    get,
    path = "/cases/{case_id}",
    tag = "moderation",
    params(("case_id" = String, Path, description = "The case id, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The case.", body = CaseView),
        (status = 400, description = "`malformed`: the case id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the read's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case has this id.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn get_case(
    State(state): State<AppState>,
    case_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<CaseView>, Failure> {
    let case_id = case_id_of(case_id)?;
    let case = store::read_case(
        state.pool(),
        staff_log(&state)?,
        (profiles(&state)?, pages(&state)?.organisations),
        standing(&state)?,
        staff.caller(),
        case_id,
    )
    .await?
    .ok_or(Failure::refuse(Code::CaseNotFound, "No case has this id."))?;
    Ok(Json(CaseView {
        case_id: hex(&case.case_id),
        content: content_ref(&case.content),
        author_handle: case.author_handle,
        author_organisation: case.author_organisation,
        started_by: case.started_by,
        state: case.state,
        opened_at: case.opened_at,
        reports: case
            .reports
            .into_iter()
            .map(|report| ReportView {
                report_id: hex(&report.report_id),
                received_at: report.received_at,
                category: report.category,
                ground: report.ground,
                explanation: report.explanation,
                contact: report.contact.map(|(name, email)| Contact { name, email }),
                without_account: report.without_account,
                unfounded: report.unfounded,
                reporter_record: report.reporter,
            })
            .collect(),
        decision: case.decision.map(decision_view),
        complaints: case
            .complaints
            .into_iter()
            .map(|complaint| ComplaintView {
                complaint_id: hex(&complaint.complaint_id),
                party: complaint.party,
                received_at: complaint.received_at,
                explanation: complaint.explanation,
                without_account: complaint.without_account,
                unfounded: complaint.unfounded,
                decision: complaint.decided.map(complaint_decision_view),
            })
            .collect(),
        read_by_other: case.read_by_other.map(|(staff, read_at)| OtherRead {
            staff: hex(staff.as_bytes()),
            read_at,
        }),
        author_record: case.earlier.map(author_record),
        owner_removals: case.owner_removals,
        complaints_left_to: case
            .complaints_left_to
            .iter()
            .map(|staff| hex(staff.as_bytes()))
            .collect(),
        orders: case.orders,
        crime_reports: case.crime_reports,
        known_images: case
            .known_images
            .into_iter()
            .map(|image| KnownImageView {
                content_id: image.content_id.to_text(),
                list: image.known.list,
                category: image.known.category,
                exact: image.known.exact,
            })
            .collect(),
    }))
}

fn base64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// The directory answers for content that `signers` signed and whose record
/// `media_key` signed.
async fn directory(
    state: &AppState,
    signers: &[KeyId],
    media_key: KeyId,
) -> Result<CaseDirectory, Failure> {
    let hub = wired(
        state.hub_directory(),
        "the app has no key directory that signs",
    )?;
    let answers = hub
        .answers(state, signers, &[media_key])
        .await
        .map_err(|error| match error {
            LookupError::Busy => Failure::Busy,
            LookupError::HubKeyUnusable(_) => Failure::Problem(
                Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_code(ws_core::HUB_KEY_UNUSABLE)
                    .with_detail("The directory cannot answer with its keys now."),
            ),
            LookupError::Database(_) | LookupError::Internal(_) => Failure::from(error),
        })?;
    Ok(CaseDirectory {
        key_standings: answers.key_standings.iter().map(|b| base64(b)).collect(),
        hub_key_certificates: answers
            .hub_key_certificates
            .iter()
            .map(|b| base64(b))
            .collect(),
    })
}

/// What goes beside the signed bytes of `held`: its manifest, the objects of
/// it the hub delisted, and the directory answers to verify them all.
async fn beside<S>(
    state: &AppState,
    held: &HeldContent<S>,
) -> Result<(Option<String>, Vec<String>, CaseDirectory), Failure> {
    let manifest = held.manifest.as_ref();
    let mut signers = vec![held.signer_key_id];
    signers.extend(manifest.map(|m| m.signer_key_id));
    signers.dedup();
    let delisted = manifest.map_or(&[][..], |m| &m.delisted);
    Ok((
        manifest.map(|m| base64(&m.envelope)),
        delisted.iter().map(ContentId::to_text).collect(),
        directory(state, &signers, held.media_key_id).await?,
    ))
}

/// The post a case is about. Requires `moderate`.
///
/// The post as the hub holds it now, also while a removal withholds it, with
/// its signed bytes and the directory answers to verify them as for `GET
/// /posts/{post_id}`, or `gone` with nothing. `state` says what moderation
/// decisions left of it. The staff log holds an entry `case_read` of
/// this opening of the case before it answers.
#[utoipa::path(
    get,
    path = "/cases/{case_id}/post",
    tag = "moderation",
    params(("case_id" = String, Path, description = "The case id, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The post.", body = CasePost),
        (status = 400, description = "`malformed`: the case id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the read's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case has this id. `post_not_found`: the case is about no post, also when it is about a comment under one.", body = Problem, content_type = PROBLEM),
        (status = 503, description = "`hub_key_unusable`: the directory cannot answer with its keys now. `busy`: the directory reached its work limit; ask again.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn get_case_post(
    State(state): State<AppState>,
    case_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<CasePost>, Failure> {
    let case_id = case_id_of(case_id)?;
    let manifests = wired(state.manifest_records(), "the app has no manifest records")?;
    let (author, held) = store::read_case_post(
        state.pool(),
        staff_log(&state)?,
        (posts(&state)?, manifests),
        standing(&state)?,
        staff.caller(),
        case_id,
    )
    .await?;
    let mut post = CasePost {
        author: author.map(|author| hex(author.as_bytes())),
        state: CasePostState::Gone,
        topic: None,
        area: None,
        marked_as_ad: false,
        paid_by: None,
        post: None,
        record: None,
        manifest: None,
        delisted: Vec::new(),
        derivations: Vec::new(),
        directory: CaseDirectory::default(),
    };
    if let Some(held) = held {
        post.state = match held.standing {
            PostStanding::Published => CasePostState::Published,
            PostStanding::Withheld => CasePostState::Withheld,
            PostStanding::WithheldDeleted => CasePostState::WithheldDeleted,
            PostStanding::Deleted => CasePostState::Deleted,
        };
        post.topic.clone_from(&held.topic);
        post.area = held.area.map(AreaView::from);
        post.marked_as_ad = held.marked_as_ad;
        post.paid_by = held.paid_by.map(|payer| hex(payer.as_bytes()));
        post.post = Some(base64(&held.envelope));
        post.record = Some(base64(&held.record));
        if let Some(manifest) = &held.manifest {
            post.derivations = manifests.derivations(&state, manifest.id).await?;
        }
        (post.manifest, post.delisted, post.directory) = beside(&state, &held).await?;
    }
    Ok(Json(post))
}

/// The bytes of an image of the post or the story a case is about, of an
/// object the hub derived from its video or sound, or of the picture of the
/// page a case is about. Requires `moderate`.
///
/// Also of one that a removal withholds, that its author deleted or that
/// ended, whose images storage serves to nobody else. The caller checks the bytes against
/// the content id and the size in the manifest or the derivation. The staff
/// log holds an entry `case_read` of this opening of the case before it
/// answers.
///
/// A picture that a list of known pictures knows is answered only to
/// `known=true`, and each such request writes `match_view` to the staff log.
#[utoipa::path(
    get,
    path = "/cases/{case_id}/images/{content_id}",
    tag = "moderation",
    params(
        ("case_id" = String, Path, description = "The case id, 32 lowercase hex digits."),
        ("content_id" = String, Path, description = "The content id of the image, 66 lowercase hex digits."),
        ("known" = Option<bool>, Query, description = "`true`: the caller expects a picture that a list of known pictures knows, and covers it."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The image.", body = [u8], content_type = "application/octet-stream"),
        (status = 400, description = "`malformed`: the case id or the content id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the read's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case has this id. `image_not_found`: the hub holds no such image, no such derived object and no such picture of what the case is about, or delisted it.", body = Problem, content_type = PROBLEM),
        (status = 409, description = "`known_image`: a list of known pictures knows this one, by the case's `known_images`, and the request does not say `known=true`.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn get_case_image(
    State(state): State<AppState>,
    path: Result<Path<(String, String)>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<CaseMedia, Failure> {
    let bytes = match case_media(&state, path, &staff).await? {
        (manifests, Some(manifest), _, image) => {
            manifests.image_for_case(&state, manifest, image).await?
        }
        (_, None, held, image) if held.hold(&image) => match state.page_pictures() {
            Some(pictures) => pictures.for_case(&state, image).await?,
            None => None,
        },
        _ => None,
    };
    media_answer(bytes, "The hub holds no such image for this case.")
}

/// The small preview of a photo of the post or the story a case is about, whose
/// bytes are on a computer its author chose. Requires `moderate`.
///
/// The hub made it when the photo was published and shows it to nobody else.
/// The route asks nothing of that computer, so its owner does not learn of the
/// moderator. These are not the bytes the content id names: the caller cannot
/// check them, and says that they are a preview. The staff log holds an entry
/// `case_read` of this opening of the case before it answers.
///
/// A picture that a list of known pictures knows is answered only to
/// `known=true`, and each such request writes `match_view` to the staff log.
#[utoipa::path(
    get,
    path = "/cases/{case_id}/previews/{content_id}",
    tag = "moderation",
    params(
        ("case_id" = String, Path, description = "The case id, 32 lowercase hex digits."),
        ("content_id" = String, Path, description = "The content id of the photo, 66 lowercase hex digits."),
        ("known" = Option<bool>, Query, description = "`true`: the caller expects a picture that a list of known pictures knows, and covers it."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The preview, a WebP image.", body = [u8], content_type = "application/octet-stream"),
        (status = 400, description = "`malformed`: the case id or the content id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the read's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case has this id. `image_not_found`: the post or the story the case is about has no such photo, or the hub keeps no preview of it, as of every photo it holds itself, or delisted it.", body = Problem, content_type = PROBLEM),
        (status = 409, description = "`known_image`: a list of known pictures knows this one, by the case's `known_images`, and the request does not say `known=true`.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn get_case_preview(
    State(state): State<AppState>,
    path: Result<Path<(String, String)>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<CaseMedia, Failure> {
    let bytes = match case_media(&state, path, &staff).await? {
        (manifests, Some(manifest), _, photo) => {
            manifests.preview_for_case(&state, manifest, photo).await?
        }
        _ => None,
    };
    media_answer(bytes, "The hub keeps no such preview for this case.")
}

type CaseMedia = ([(HeaderName, &'static str); 1], Vec<u8>);

fn media_answer(bytes: Option<Vec<u8>>, missing: &'static str) -> Result<CaseMedia, Failure> {
    let bytes = bytes.ok_or_else(|| Failure::refuse(Code::ImageNotFound, missing))?;
    Ok(([(header::X_CONTENT_TYPE_OPTIONS, "nosniff")], bytes))
}

/// The manifest of the post or the story of the case in `path`, if it has one,
/// the pictures of its page and the content id beside the case, once the staff
/// log holds this opening of the case. Refuses a known picture that the query
/// does not say it expects.
async fn case_media<'a>(
    state: &'a AppState,
    path: Result<Path<(String, String)>, PathRejection>,
    staff: &StaffRequest<require::Moderate>,
) -> Result<
    (
        &'a dyn ManifestRecords,
        Option<ContentId>,
        store::CasePictures,
        ContentId,
    ),
    Failure,
> {
    let malformed = || {
        Failure::refuse(
            Code::Malformed,
            "The path holds a case id and a content id.",
        )
    };
    let Path((case_id, object)) = path.map_err(|_| malformed())?;
    let object = ContentId::from_text(&object).map_err(|_| malformed())?;
    let manifests = wired(state.manifest_records(), "the app has no manifest records")?;
    let (case_id, log) = (case_id_of(Ok(Path(case_id)))?, staff_log(state)?);
    let (manifest, held) = store::read_case_media(
        state.pool(),
        log,
        (posts(state)?, stories(state)?, manifests),
        state.page_pictures(),
        standing(state)?,
        staff.caller(),
        case_id,
    )
    .await?;
    let expected = staff.query_values(b"known").any(|value| value == b"true");
    let by = (log, staff.caller());
    store::expect_known(state.pool(), by, case_id, &object, expected).await?;
    let manifest = manifest.map(|manifest| manifest.id);
    Ok((manifests, manifest, held, object))
}

/// The comment a case names. Requires `moderate`.
///
/// The comment as the hub holds it now, published, hidden by the post's
/// author, withheld by a removal or deleted, with its signed bytes and the
/// directory answers to verify them as for the post's list, or `gone`
/// with no text. The hub keeps a comment that its writer deleted or that went
/// with its post as it keeps a deleted post. The staff log holds an entry
/// `case_read` of this opening of the case before it answers.
#[utoipa::path(
    get,
    path = "/cases/{case_id}/comment",
    tag = "moderation",
    params(("case_id" = String, Path, description = "The case id, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The comment.", body = CaseComment),
        (status = 400, description = "`malformed`: the case id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the read's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case has this id. `comment_not_found`: the case names no comment.", body = Problem, content_type = PROBLEM),
        (status = 503, description = "`hub_key_unusable`: the directory cannot answer with its keys now. `busy`: the directory reached its work limit; ask again.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn get_case_comment(
    State(state): State<AppState>,
    case_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<CaseComment>, Failure> {
    let case_id = case_id_of(case_id)?;
    let (writer, held) = store::read_case_comment(
        state.pool(),
        staff_log(&state)?,
        comments(&state)?,
        standing(&state)?,
        staff.caller(),
        case_id,
    )
    .await?;
    let writer = writer.map(|writer| hex(writer.as_bytes()));
    let Some(held) = held else {
        return Ok(Json(CaseComment {
            writer,
            state: CaseCommentState::Gone,
            reason: None,
            comment: None,
            record: None,
            published_at: None,
            directory: CaseDirectory::default(),
        }));
    };
    let directory = directory(&state, &[held.signer_key_id], held.media_key_id).await?;
    Ok(Json(CaseComment {
        writer,
        state: match held.standing {
            CommentStanding::Published => CaseCommentState::Published,
            CommentStanding::Hidden => CaseCommentState::Hidden,
            CommentStanding::Withheld => CaseCommentState::Withheld,
            CommentStanding::Held => CaseCommentState::Held,
            CommentStanding::Rephrase => CaseCommentState::Rephrase,
            CommentStanding::Unreviewable => CaseCommentState::Unreviewable,
            CommentStanding::Deleted => CaseCommentState::Deleted,
        },
        reason: held.reason,
        comment: Some(base64(&held.envelope)),
        record: Some(base64(&held.record)),
        published_at: held.published_at.map(UnixTime::as_secs),
        directory,
    }))
}

/// The story a case names. Requires `moderate`.
///
/// The story as the hub holds it now, live, withheld by a removal, ended or
/// deleted by its author, with its signed bytes and the directory answers to
/// verify them, or `gone` with nothing. The hub keeps an ended story for its
/// case alone, while the case is open, for 184 days after its decision and
/// while a complaint is open, and a deleted one as it keeps a deleted post.
/// It serves both nowhere else. The staff log holds an entry `case_read` of
/// this opening of the case before it answers.
#[utoipa::path(
    get,
    path = "/cases/{case_id}/story",
    tag = "moderation",
    params(("case_id" = String, Path, description = "The case id, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The story.", body = CaseStory),
        (status = 400, description = "`malformed`: the case id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the read's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case has this id. `story_not_found`: the case names no story.", body = Problem, content_type = PROBLEM),
        (status = 503, description = "`hub_key_unusable`: the directory cannot answer with its keys now. `busy`: the directory reached its work limit; ask again.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn get_case_story(
    State(state): State<AppState>,
    case_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<CaseStory>, Failure> {
    let case_id = case_id_of(case_id)?;
    let (author, held) = store::read_case_story(
        state.pool(),
        staff_log(&state)?,
        stories(&state)?,
        standing(&state)?,
        staff.caller(),
        case_id,
    )
    .await?;
    let author = author.map(|author| hex(author.as_bytes()));
    let Some((held, mention)) = held else {
        return Ok(Json(CaseStory {
            author,
            state: CaseStoryState::Gone,
            marked_as_ad: false,
            paid_by: None,
            story: None,
            record: None,
            manifest: None,
            mention: None,
            delisted: Vec::new(),
            derivations: Vec::new(),
            directory: CaseDirectory::default(),
        }));
    };
    let state_now = match held.standing {
        StoryStanding::Live => CaseStoryState::Live,
        StoryStanding::Withheld => CaseStoryState::Withheld,
        StoryStanding::Ended => CaseStoryState::Ended,
        StoryStanding::Deleted => CaseStoryState::Deleted,
    };
    let derivations = match &held.manifest {
        Some(manifest) => {
            wired(state.manifest_records(), "the app has no manifest records")?
                .derivations(&state, manifest.id)
                .await?
        }
        None => Vec::new(),
    };
    let (manifest, delisted, directory) = beside(&state, &held).await?;
    Ok(Json(CaseStory {
        author,
        state: state_now,
        marked_as_ad: held.marked_as_ad,
        paid_by: held.paid_by.map(|payer| hex(payer.as_bytes())),
        story: Some(base64(&held.envelope)),
        record: Some(base64(&held.record)),
        manifest,
        mention: mention.as_deref().map(base64),
        delisted,
        derivations,
        directory,
    }))
}

/// The profile a case names. Requires `moderate`.
///
/// The words the profile had when the case opened, which the case is about,
/// beside what it says now, or `gone` when the owner deleted it. Both go with
/// the deletion of the account. The staff log holds an entry `case_read` of this
/// opening of the case before it answers.
#[utoipa::path(
    get,
    path = "/cases/{case_id}/profile",
    tag = "moderation",
    params(("case_id" = String, Path, description = "The case id, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The profile.", body = CaseProfile),
        (status = 400, description = "`malformed`: the case id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the read's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case has this id. `profile_not_found`: the case names no profile.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn get_case_profile(
    State(state): State<AppState>,
    case_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<CaseProfile>, Failure> {
    let profile = store::read_case_profile(
        state.pool(),
        staff_log(&state)?,
        (profiles(&state)?, state.page_pictures()),
        standing(&state)?,
        staff.caller(),
        case_id_of(case_id)?,
    )
    .await?;
    Ok(Json(CaseProfile {
        pictures: pictures_view(&profile.pictures),
        account: profile.account.map(|account| hex(account.as_bytes())),
        state: match &profile.now {
            Some(held) if held.withheld.contains(&ProfileField::Handle) => {
                CaseProfileState::Withheld
            }
            Some(_) => CaseProfileState::Shown,
            None => CaseProfileState::Gone,
        },
        reported: profile.reported.map(words_view),
        withheld_fields: profile
            .now
            .as_ref()
            .map(|held| held.withheld.clone())
            .unwrap_or_default(),
        now: profile.now.map(|held| words_view(held.words)),
    }))
}

/// The organisation a case names. Requires `moderate`.
///
/// The words its public page had when the case opened, which the case is
/// about, beside what it says now, or `gone` once the organisation closed.
/// `state` says who reads the page now. The answer never says who belongs to
/// the organisation. The staff log holds an entry `case_read` of
/// this opening of the case before it answers.
#[utoipa::path(
    get,
    path = "/cases/{case_id}/organisation",
    tag = "moderation",
    params(("case_id" = String, Path, description = "The case id, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The organisation.", body = CaseOrganisation),
        (status = 400, description = "`malformed`: the case id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the read's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case has this id. `organisation_not_found`: the case names no organisation.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn get_case_organisation(
    State(state): State<AppState>,
    case_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<CaseOrganisation>, Failure> {
    let (id, reported, now, pictures) = store::read_case_page(
        state.pool(),
        staff_log(&state)?,
        (pages(&state)?, PageOf::Organisation),
        state.page_pictures(),
        staff.caller(),
        case_id_of(case_id)?,
    )
    .await?;
    Ok(Json(CaseOrganisation {
        organisation_id: hex(&id),
        state: page_state(now.as_ref()),
        pictures: pictures_view(&pictures),
        reported,
        now: now.map(|held| held.words),
    }))
}

fn pictures_view(pictures: &store::CasePictures) -> CasePictures {
    CasePictures {
        reported: pictures.reported.map(|picture| picture.to_text()),
        now: pictures.now.map(|held| held.picture.to_text()),
        removed: pictures.now.is_some_and(|held| held.removed_by.is_some()),
    }
}

fn page_state(now: Option<&HeldPage>) -> CaseOrganisationState {
    match now.map(|held| held.standing) {
        Some(PageStanding::Shown) => CaseOrganisationState::Shown,
        Some(PageStanding::Unverified) => CaseOrganisationState::Unverified,
        Some(PageStanding::Withheld) => CaseOrganisationState::Withheld,
        None => CaseOrganisationState::Gone,
    }
}

/// The project a case names. Requires `moderate`.
///
/// As for an organisation: the words its public page had when the case opened,
/// beside what it says now, or `gone` once the hub has no such project. The
/// answer never says who belongs to it.
#[utoipa::path(
    get,
    path = "/cases/{case_id}/project",
    tag = "moderation",
    params(("case_id" = String, Path, description = "The case id, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The project.", body = CaseProject),
        (status = 400, description = "`malformed`: the case id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the read's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case has this id. `project_not_found`: the case names no project.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn get_case_project(
    State(state): State<AppState>,
    case_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<CaseProject>, Failure> {
    let (id, reported, now, pictures) = store::read_case_page(
        state.pool(),
        staff_log(&state)?,
        (pages(&state)?, PageOf::Project),
        state.page_pictures(),
        staff.caller(),
        case_id_of(case_id)?,
    )
    .await?;
    Ok(Json(CaseProject {
        project_id: hex(&id),
        state: page_state(now.as_ref()),
        pictures: pictures_view(&pictures),
        reported,
        now: now.map(|held| held.words),
    }))
}

/// The request to work together a case names. Requires `moderate`.
///
/// The words that one side had written when the case opened, which the case is
/// about: the title and the brief, if it sent the request, and its newest terms
/// with their note. It can write other terms at any time, so the answer says
/// whether it did, and `state` whether a removal withholds the request or the
/// hub no longer has it. The answer never says who the other side is.
#[utoipa::path(
    get,
    path = "/cases/{case_id}/request",
    tag = "moderation",
    params(("case_id" = String, Path, description = "The case id, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The request.", body = CaseRequest),
        (status = 400, description = "`malformed`: the case id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the read's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case has this id. `request_not_found`: the case names no request to work together.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn get_case_request(
    State(state): State<AppState>,
    case_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<CaseRequest>, Failure> {
    let (id, reported, now) = store::read_case_request(
        state.pool(),
        staff_log(&state)?,
        requests(&state)?,
        standing(&state)?,
        staff.caller(),
        case_id_of(case_id)?,
    )
    .await?;
    let terms = reported.as_ref().and_then(|words| words.terms.as_ref());
    Ok(Json(CaseRequest {
        collaboration_request_id: hex(&id),
        state: match now {
            Some(held) if held.withheld => CaseRequestState::Withheld,
            Some(_) => CaseRequestState::Shown,
            None => CaseRequestState::Gone,
        },
        has_newer_terms: now.and_then(|held| held.newest) > terms.map(|terms| terms.number),
        reported,
    }))
}

/// The messages a case is about. Requires `moderate`.
///
/// The messages that the reporters handed over, each as its author sent it and
/// without its photo, in the order in which the hub took them. The hub checked who sent them, what
/// they say and when, and cannot see whether others lie between them. Empty
/// once their author's account is deleted, or 184 days after the decision while
/// no complaint is open. The staff log holds an entry `case_read` of this
/// opening of the case before it answers.
#[utoipa::path(
    get,
    path = "/cases/{case_id}/messages",
    tag = "moderation",
    params(("case_id" = String, Path, description = "The case id, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The messages.", body = CaseMessages),
        (status = 400, description = "`malformed`: the case id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the read's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case has this id. `messages_not_found`: the case names no messages.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn get_case_messages(
    State(state): State<AppState>,
    case_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<CaseMessages>, Failure> {
    let (sender, messages) = store::read_case_messages(
        state.pool(),
        staff_log(&state)?,
        standing(&state)?,
        staff.caller(),
        case_id_of(case_id)?,
    )
    .await?;
    let view = |message: store::CaseMessage| CaseMessage {
        message_id: hex(&message.id),
        received_at: message.received_at,
        replies_to: message.replies_to.map(|id| hex(&id)),
        replies_to_other: message.replies_to_other,
        replies_to_story: message.replies_to_story,
        text: message.text,
        photo: message
            .photo
            .and_then(|photo| photo.media_type.mime())
            .map(str::to_owned),
    };
    Ok(Json(CaseMessages {
        account: sender.map(|account| hex(account.as_bytes())),
        messages: messages.into_iter().map(view).collect(),
    }))
}

/// The photo of a message a case is about. Requires `moderate`.
///
/// The hub opens the sealed bytes that the sender uploaded with the key that
/// the reported message holds, for this answer alone, and keeps no opened
/// copy. Only the hub's own storage is asked, never a place the sender names.
/// The bytes are those the message names, and no scan has seen them: the
/// caller checks that they are an image of the type the message gives. Of an
/// AVIF the hub has checked that it holds one still picture in the form that
/// its apps write, and nothing else. The
/// staff log holds an entry `case_read` of this opening of the case before it
/// answers.
#[utoipa::path(
    get,
    path = "/cases/{case_id}/messages/{message_id}/photo",
    tag = "moderation",
    params(
        ("case_id" = String, Path, description = "The case id, 32 lowercase hex digits."),
        ("message_id" = String, Path, description = "The id of the message, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The photo.", body = [u8], content_type = "application/octet-stream"),
        (status = 400, description = "`malformed`: the case id or the message id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the read's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case has this id. `messages_not_found`: the case names no messages. `image_not_found`: the case has no such message with a photo, or the hub does not hold the photo, delisted it or cannot open it with what the message says, or it is an AVIF in another form than the apps write.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn get_case_message_photo(
    State(state): State<AppState>,
    path: Result<Path<(String, String)>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<([(HeaderName, &'static str); 1], Vec<u8>), Failure> {
    let ids = path.ok().and_then(|Path((case_id, message_id))| {
        parse_hex::<16>(case_id.as_bytes()).zip(parse_hex::<16>(message_id.as_bytes()))
    });
    let (case_id, message_id) =
        ids.ok_or_else(|| malformed("The path holds a case id and a message id."))?;
    let (_, messages) = store::read_case_messages(
        state.pool(),
        staff_log(&state)?,
        standing(&state)?,
        staff.caller(),
        case_id,
    )
    .await?;
    let named = messages.into_iter().find(|one| one.id == message_id);
    let named = named.and_then(|one| one.photo);
    let held = named.and_then(|photo| Some((photo.held?, photo.media_type)));
    let photo = match held {
        Some((held, media_type)) => {
            let attachments = wired(state.message_attachments(), "the app has no attachments")?;
            let sealed = attachments.sealed_for_case(&state, held.object, held.sealed_size());
            sealed
                .await?
                .and_then(|sealed| held.open(&sealed, media_type))
        }
        None => None,
    };
    let photo = photo.ok_or_else(|| {
        Failure::refuse(
            Code::ImageNotFound,
            "The hub holds no such photo for this case.",
        )
    })?;
    Ok(([(header::X_CONTENT_TYPE_OPTIONS, "nosniff")], photo))
}

/// Decide a case. Requires `moderate`.
///
/// The moderator decides no action, or that the content is no longer shown,
/// and gives what a statement of reasons holds: for a removal the ground and
/// the law or guideline rule it rests on, and for every outcome an explanation
/// for the person who will read it. The hub adds that a report started the
/// case, that a person decided, that the decision reaches the whole platform
/// with no end, who decided and when. The decision closes the case. A removal
/// stops the hub serving the content on every route from the answer on, to
/// anyone but a comment's writer; the hub keeps it, a story as `GET
/// /moderation/cases/{case_id}/story` says. A removal of illegal content with
/// `delist_media` also delists every object of the media of the post or the
/// story, for good and for every post that holds the same bytes: from the
/// answer on the hub issues no grant for them and names them delisted wherever
/// it serves their manifest, and its provider stops serving them shortly
/// after, also when the author's account is deleted in between. A comment and a
/// profile have no media, and `delist_media` on their cases is refused. A
/// removal of a profile names in `fields` what is at fault. A removed display
/// name, bio, goal, title or legal notice and removed links are shown to their
/// owner alone, with the handle in place of the name, and with a removed handle
/// the whole profile is, until its owner saves
/// another value. A removed picture is shown to nobody, and its page does not
/// take the same bytes again. A removal of a page of an organisation or a
/// project with `picture` in `fields` removes the picture and leaves the page. A removal of content its author or the account deletion
/// removed before, of a story that ended, or of fields that say other words
/// than the case is about still decides the case, and answers `withheld`
/// false: nothing is withheld or delisted. A story that was a part of a
/// collaboration withholds the photo or video of its draft too, also after its
/// end: then `withheld` is true.
///
/// `topic_removed` takes the `topic` off a post, by a rule of the guidelines, and
/// leaves the post: it answers `withheld` false, warns nobody and does nothing
/// to the account. The author cannot give the post this topic again until a
/// complaint reverses the decision or staff take it back, which gives it back
/// unless the post has another by then.
///
/// `area_removed` does the same with the place that a post is about, its `area`.
///
/// `marked_as_ad` leaves a post or a story and marks it as an advertisement
/// without its author's label, by the rule `unlabelled_ad`. Every read of it says
/// so, as the platform's word. It answers `withheld` false, warns nobody and
/// does nothing to the account. A complaint that reverses the decision takes the
/// mark off.
///
/// A case of messages takes `warned` in place of `removed`: the hub cannot take
/// a message back, and tells its author which of them, those named in
/// `messages`, broke the law or a rule. A warning suspends, closes and counts
/// as a removal does.
///
/// A removal with `suspend_until` also suspends the content's author, once
/// earlier removals warned them, until then: the hub refuses what would publish, follow or
/// upload, while the account reads, exports, contests and deletes as before.
/// What the author published stays. The suspension ends by itself, or at once
/// when their complaint reverses the decision or staff take it back. A removal with `close_account`
/// closes the author's account instead: nobody is shown its profile, posts,
/// comments and stories, and the account only signs in, reads and contests its
/// decisions, exports its data and is deleted, until a complaint reverses the
/// decision or staff take it back, which shows everything again. Each decision writes an entry
/// `case_decide` to the staff log, one that delists the media of content it
/// withheld also `media_delist`, one that suspends `account_suspend`, one that closes an account
/// `account_close` or, as grave, `account_close_grave`, and one
/// of a profile `handle_remove`, `display_name_remove`, `bio_remove`,
/// `goal_remove`, `links_remove`, `title_remove` or `legal_notice_remove` for each
/// field it withheld. A decision of no action can call reports manifestly
/// unfounded, with what follows for their reporters, and one that sets their
/// reports aside writes `reports_set_aside`. The same moderator sending the same decision again
/// gets the first, unchanged; any other decision of a closed case is refused.
#[utoipa::path(
    post,
    path = "/cases/{case_id}/decision",
    tag = "moderation",
    params(("case_id" = String, Path, description = "The case id, 32 lowercase hex digits.")),
    request_body = NewDecision,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The hub recorded the decision now.", body = DecisionView),
        (status = 200, description = "The caller sent this decision of this case before: the first, unchanged.", body = DecisionView),
        (status = 400, description = "`malformed`: the case id does not parse, or the body is not JSON of this shape or names an unknown outcome, ground or rule.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the decision's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case has this id.", body = Problem, content_type = PROBLEM),
        (status = 409, description = "`case_closed`: a moderator decided this case before, other than this. `case_changed`: the case has other `known_images` than the decision names; the case stays open. `cannot_publish`: an `appeal_upheld` decision on a comment that cannot be published now (the post or an account is gone, the post is not public now, the comment was deleted or replaced, its writer can no longer comment there, or comments are closed for the post); the case stays open. `no_prior_warning`: `suspend_until` with the ground `illegal` for an author without an earlier removal of illegal content that stands and without two earlier removals that count, decided at or before the opening of this case and before the author sent this content, see `AuthorRecord`; the case stays open. `no_repeated_breaches`: `suspend_until` with the ground `guideline` for an author without two earlier removals that count, decided the same way; the case stays open. `no_prior_suspension`: `close_account` as `after_suspension` for an author without an earlier suspension that stands and that no moderator ended early, decided the same way; the case stays open.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_decision`: a member breaks a rule; `pointer` names it. The explanation is empty, too long or holds control characters; `topic_removed` names no topic, or one that the post does not have, or an order of an authority names the post; `area_removed` the same of a place; `marked_as_ad` names another rule than `unlabelled_ad`, or a post or story that is gone, withheld or ended, or has the mark or its author's label, or another content, or an order names it; a removal lacks its ground, or its law or rule, or names the other one; no action names a ground, law or rule, or an order of an authority names the content and `not_followed` says no reason, or it says one and none does; the decision names `known_images` and a removal does not say `matched`, or says it is true for the guideline, or `matched` is sent on anything else; an order names the content and a removal is for the guideline or, where it is one against terrorist content, does not say `terrorist` or says `delist_media`; `messages` is sent on anything but a warning, or a warning names none or one that the case does not hold; a case of messages is decided with `removed`, or another with `warned`; `delist_media` is true on anything but a removal of illegal content, or on a comment's, a profile's or an organisation's case; `suspend_until` is sent on anything but a removal, is not 1 to 184 days from now, or the author's account is gone, or the case is about an organisation; `close_account` is sent on anything but a removal, as `grave` on a removal for the guideline, beside `suspend_until`, or the author's account is gone, or the case is about an organisation. `unfounded` is sent on anything but no action, names a report that is not one of this case with an account and outside the urgent categories, or a measure that its `reporter_record` does not offer. An appeal case takes `appeal_upheld` or `appeal_rejected`, not a report's outcomes, and the reverse.", body = Problem, content_type = PROBLEM),
        (status = 503, description = "`busy`: another case of the post or the story opened or ended meanwhile; ask again after `Retry-After`.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn decide_case(
    State(state): State<AppState>,
    case_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Response, Failure> {
    let case_id = case_id_of(case_id)?;
    let mut body: NewDecision = staff.json()?;
    let unfounded = parse_unfounded(&mut body)?;
    let known = parse_known(&mut body)?;
    let decision = parse_decision(body)?;
    let written = store::decide(
        state.pool(),
        &restrictions(&state)?,
        staff_log(&state)?,
        staff.caller(),
        case_id,
        (&decision, &unfounded, &known),
    )
    .await?;
    Ok(answer(written, decision_view))
}

/// End a suspension before its time. Requires `moderate`.
///
/// The author of the case's content gets a notification and reads the reasons
/// in the decision's statement. The rest of the decision stands, and so does a
/// suspension by another decision. Writes `suspension_end` to the staff log.
/// The same moderator sending the same reasons again gets the same answer.
#[utoipa::path(
    post,
    path = "/cases/{case_id}/suspension-end",
    tag = "moderation",
    params(("case_id" = String, Path, description = "The case id, 32 lowercase hex digits.")),
    request_body = NewSuspensionEnd,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The suspension ended now: the case's decision.", body = DecisionView),
        (status = 200, description = "The caller ended it before with these reasons: the case's decision, unchanged.", body = DecisionView),
        (status = 400, description = "`malformed`: the case id does not parse, or the body is not JSON of this shape.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no decided case has this id.", body = Problem, content_type = PROBLEM),
        (status = 409, description = "`suspension_not_running`: the decision has no suspension that still runs: it made none, or it is over, was ended or reversed before, or the account is closed or deleted.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_decision` at `/reasons`: the reasons are empty, too long or hold control characters.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn end_suspension(
    State(state): State<AppState>,
    case_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Response, Failure> {
    let case_id = case_id_of(case_id)?;
    let NewSuspensionEnd { reasons } = staff.json()?;
    check_reasons(&reasons)?;
    let (with, log) = (restrictions(&state)?, staff_log(&state)?);
    let written =
        store::end_suspension(state.pool(), &with, log, staff.caller(), case_id, reasons).await?;
    Ok(answer(written, decision_view))
}

/// Take a decision back without a complaint. Requires `moderate`.
///
/// Its author gets back what the decision took, as after a complaint that was
/// right, with a notification, and reads the reasons in the statement; of a
/// decision that they may not read yet, both later. Delisted media stays
/// delisted. The member who decided can take it back while the author did not
/// complain, and an owner every decision; one about terrorist content or a known
/// picture only an owner, and also one that a complaint left standing. Writes
/// `decision_take_back` to the staff log. The same member sending the same
/// reasons again gets the same answer.
#[utoipa::path(
    post,
    path = "/cases/{case_id}/take-back",
    tag = "moderation",
    params(("case_id" = String, Path, description = "The case id, 32 lowercase hex digits.")),
    request_body = NewTakeBack,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The decision holds no longer: the case's decision.", body = DecisionView),
        (status = 200, description = "The caller took it back before with these reasons: the case's decision, unchanged.", body = DecisionView),
        (status = 400, description = "`malformed`: the case id does not parse, or the body is not JSON of this shape.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`. `owner_only`: only an owner can take this decision back.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no decided case has this id.", body = Problem, content_type = PROBLEM),
        (status = 409, description = "`nothing_to_take_back`: the decision restricts nothing or no longer holds. `complaint_open`: the author complained, and nobody decided that yet. `order_holds`: an order of an authority names the content and holds.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_decision` at `/reasons`: the reasons are empty, too long or hold control characters.", body = Problem, content_type = PROBLEM),
        (status = 503, description = "`busy`: another case of the post or the story opened or ended meanwhile; ask again after `Retry-After`.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn take_back(
    State(state): State<AppState>,
    case_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Response, Failure> {
    let case_id = case_id_of(case_id)?;
    let NewTakeBack { reasons } = staff.json()?;
    check_reasons(&reasons)?;
    let (with, log) = (restrictions(&state)?, staff_log(&state)?);
    let written =
        store::take_back(state.pool(), &with, log, staff.caller(), case_id, reasons).await?;
    Ok(answer(written, decision_view))
}

/// Let the author read a removal that says `matched`. Requires `manage_staff`.
///
/// For when the police agree. The author gets a notification and the statement,
/// and can complain. The hub does the same by itself 28 days after the decision.
/// Writes `match_tell` to the staff log. Once they can read it, a repeat
/// changes nothing. While an authority forbids to tell them, nobody can.
#[utoipa::path(
    post,
    path = "/cases/{case_id}/notice",
    tag = "moderation",
    params(("case_id" = String, Path, description = "The case id, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The author can read the removal."),
        (status = 400, description = "`malformed`: the case id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `manage_staff`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case with this id has a removal that says `matched`.", body = Problem, content_type = PROBLEM),
        (status = 409, description = "`order_silent`: an authority forbids to tell the author.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn tell_author(
    State(state): State<AppState>,
    case_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::ManageStaff>,
) -> Result<StatusCode, Failure> {
    let (case_id, log) = (case_id_of(case_id)?, staff_log(&state)?);
    let with = restrictions(&state)?;
    store::tell(state.pool(), &with, Some((log, staff.caller())), case_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Refuses reasons that break the rule of an explanation.
fn check_reasons(reasons: &str) -> Result<(), Failure> {
    let detail = "The reasons are 1 to 2000 characters of plain text.";
    bounded(reasons, EXPLANATION_MAX_CHARS)
        .then_some(())
        .ok_or_else(|| Failure::invalid_decision("/reasons", detail))
}

fn complaint_decision_view(decided: store::ComplaintDecided) -> ComplaintDecisionView {
    ComplaintDecisionView {
        outcome: decided.outcome,
        reasons: decided.reasons,
        staff: hex(decided.staff.as_bytes()),
        same_moderator: decided.same_moderator,
        decided_at: decided.decided_at,
        removal_case_id: decided.removal_case.map(|case_id| hex(&case_id)),
    }
}

/// The open complaints. Requires `moderate`.
///
/// Each complaint not yet decided, oldest first: its id, the case whose
/// decision it contests with what that names, and who lodged it, the author
/// or a reporter, never a reporter's account. Read its text in the case,
/// which writes the staff log.
/// Pass `cursor` from the last page for the next.
#[utoipa::path(
    get,
    path = "/complaints",
    tag = "moderation",
    params(("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "A page of open complaints.", body = ComplaintList),
        (status = 400, description = "`malformed`: more than one `cursor`. `invalid_cursor`: the cursor is malformed.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn list_complaints(
    State(state): State<AppState>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<ComplaintList>, Failure> {
    let after = one_cursor(staff.query_values(b"cursor"))?
        .map(|value| parse_hex::<8>(value).ok_or_else(invalid_cursor))
        .transpose()?
        .map(i64::from_be_bytes);
    let page = store::open_complaints(state.pool(), after).await?;
    let next_cursor = next_cursor(&page, |last| hex(&last.seq.to_be_bytes()));
    let complaints = page
        .into_iter()
        .map(|complaint| ComplaintSummary {
            complaint_id: hex(&complaint.complaint_id),
            case_id: hex(&complaint.case_id),
            content: content_ref(&complaint.content),
            party: complaint.party,
            received_at: complaint.received_at,
        })
        .collect();
    Ok(Json(ComplaintList {
        complaints,
        next_cursor,
    }))
}

/// Decide a complaint. Requires `moderate`.
///
/// The moderator decides whether the decision the complaint contests
/// stands (`upheld`) or is reversed (`reversed`), and gives the reasons
/// the complainant reads. Reversing the author's complaint against a
/// removal serves the post again from the answer on, where it was served
/// before, and ends a suspension or closure of their account that the
/// decision made; media the removal delisted stays delisted, and a post its
/// author deleted while it was withheld is deleted instead. On a
/// comment's case it serves the comment again in its place, hidden if the
/// post's author had hidden it, unless its writer deleted it meanwhile. A
/// story is served again until it ends, and one that ended is not. A profile
/// is shown again unless its owner saved another or deleted it meanwhile.
/// Reversing a reporter's complaint against no action removes the content
/// with the `removal` it names, as a decision of a case
/// removes it: it decides the content's open case, or a new case closed
/// at once, whose id the answer gives; the author or the writer reads its
/// statement of reasons and can complain about it. A later reversal of
/// another complaint against the same decision names no removal and makes
/// none. A reporter's complaint against a removal can only be upheld in
/// this version, as can one against no action while another case's
/// removal of the content stands or once the removal an earlier complaint
/// made was reversed. Reversing a reporter's complaint also lifts what the
/// decision said of unfounded reports, and `unfounded_lifted` does that for the
/// complainant alone, while the decision stands. The contested
/// case and its decision stay as they are. Each decision writes an entry
/// `complaint_decide` to the staff log, after the entries of the removal's
/// decision. The same moderator sending the same decision again gets the
/// first, unchanged; any other decision of a decided complaint is refused.
/// Whoever made the contested decision is refused while another member can
/// decide the complaint; `complaints_left_to` of the case names who can.
#[utoipa::path(
    post,
    path = "/complaints/{complaint_id}/decision",
    tag = "moderation",
    params(("complaint_id" = String, Path, description = "The complaint id, 32 lowercase hex digits.")),
    request_body = NewComplaintDecision,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The hub recorded the decision now.", body = ComplaintDecisionView),
        (status = 200, description = "The caller sent this decision of this complaint before: the first, unchanged.", body = ComplaintDecisionView),
        (status = 400, description = "`malformed`: the complaint id does not parse, or the body is not JSON of this shape or names an unknown outcome.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the decision's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`complaint_not_found`: no complaint has this id.", body = Problem, content_type = PROBLEM),
        (status = 409, description = "`complaint_decided`: a moderator decided this complaint before, other than this. `own_decision`: the signer made the contested decision and another member can decide the complaint; nothing changes.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_decision`: a member breaks a rule; `pointer` names it. The reasons are empty, too long or hold control characters (`/reasons`); a member of the removal breaks a rule of a case's removal (`/removal/...`); the removal is missing on the first reversal of a reporter's complaint against no action, or sent with anything else (`/removal`); the removal of a comment, a profile or an organisation delists media (`/removal/delist_media`); `unfounded_lifted` on a complaint without `unfounded` (`/outcome`). `reversal_not_built`: this version cannot make the reversal: a reporter's complaint against a removal; a reporter's complaint against no action while another case's removal of the post or the comment stands or its open case has `known_images`, or once the removal an earlier complaint made on the same decision was reversed; nothing changes.", body = Problem, content_type = PROBLEM),
        (status = 503, description = "`busy`: the open case of the post or the comment changed on every attempt, or another case of the post or the story opened or ended meanwhile; ask again after `Retry-After`.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn decide_complaint(
    State(state): State<AppState>,
    complaint_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Response, Failure> {
    let complaint_id = complaint_id
        .ok()
        .and_then(|Path(text)| parse_hex::<16>(text.as_bytes()))
        .ok_or_else(|| malformed("A complaint id is 32 lowercase hex digits."))?;
    let body: NewComplaintDecision = staff.json()?;
    check_reasons(&body.reasons)?;
    let ruling = store::ComplaintRuling {
        outcome: body.outcome,
        reasons: body.reasons,
        removal: body.removal.map(parse_removal).transpose()?,
    };
    let written = store::decide_complaint(
        state.pool(),
        &restrictions(&state)?,
        staff_log(&state)?,
        staff.caller(),
        complaint_id,
        &ruling,
    )
    .await?;
    Ok(answer(written, complaint_decision_view))
}
