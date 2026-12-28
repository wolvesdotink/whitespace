//! The section `collaborations` of the account export and the handler of an
//! account deletion.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use ws_core::{
    AccountDeleted, AccountExport, AccountStanding, AppState, BlockCheck, Delivery, ExportError,
    ExportFuture, ExportSink, Failure, FollowerBand, Subscription, hex,
};
use ws_protocol::AccountId;
use ws_protocol::terms::{PartKind, Side, Terms};

use crate::directory::{self, DirectoryWords};
use crate::drafts;
use crate::drafts_routes::{CollaborationDraft, draft_view};
use crate::figures::Figures;
use crate::objections;
use crate::objections_routes::{CollaborationObjection, objection_view};
use crate::partnership;
use crate::partnership_routes::CollaborationMonthPost;
use crate::routes::{EndedCollaborationRequest, RequestsFromSetting, view};
use crate::store::{self, List, RequestState};
use crate::terms;
use crate::terms_routes::{CollaborationSide, CollaborationVersion, version_view};
use crate::thread;

/// How many requests the export reads at once.
const EXPORT_BATCH: i64 = 100;

/// Writes the setting, if the account chose one, its entry in the directory,
/// every request it sent, and of those it received the ones its own lists
/// show, each followed by the versions of its terms, what became of its
/// partnership, the drafts and the objections, and the names of members for a
/// thread: the account's own, and those that it gave.
pub(crate) struct CollaborationsExport;

/// The entry in the directory in the export.
#[derive(Serialize)]
struct DirectoryRecord {
    #[serde(flatten)]
    words: DirectoryWords,
    /// The band that others read.
    band: FollowerBand,
}

/// What was said about a member of an organisation and the thread of a request:
/// that an owner or admin added them, and that they take part themselves.
#[derive(Serialize)]
struct ThreadName {
    request: String,
    organisation: String,
    account: String,
    named: bool,
    agreed: bool,
}

/// One version of the terms in the export.
#[derive(Serialize)]
struct TermsRecord {
    /// The request.
    request: String,
    /// What the bytes in `terms` say.
    contents: Value,
    #[serde(flatten)]
    version: CollaborationVersion,
}

/// That a side ended a partnership, in the export.
#[derive(Serialize)]
struct PartnershipEnd {
    /// The request.
    request: String,
    /// The number of the version that a side ended.
    number: i32,
    /// The side.
    by: CollaborationSide,
    /// In seconds since the Unix epoch.
    ended_at: i64,
}

/// What counts for a partnership, in the export.
#[derive(Serialize)]
struct PartnershipPost {
    /// The request.
    request: String,
    #[serde(flatten)]
    post: CollaborationMonthPost,
}

/// One draft in the export.
#[derive(Serialize)]
struct DraftRecord {
    /// The request.
    request: String,
    /// The side that submitted it.
    by: CollaborationSide,
    /// The last day of its part, in days since 1970-01-01.
    last_day: i32,
    #[serde(flatten)]
    draft: CollaborationDraft,
    /// The likes and views of its part, if the hub took them.
    #[serde(skip_serializing_if = "Option::is_none")]
    figures: Option<Figures>,
    /// What that post or story says in words, as long as `envelope` is there.
    #[serde(skip_serializing_if = "Option::is_none")]
    words: Option<Vec<String>>,
    /// The signed post or story, in base64url without padding, if the account
    /// submitted it and the hub still holds it.
    #[serde(skip_serializing_if = "Option::is_none")]
    envelope: Option<String>,
    /// The opening of whom that story mentions, as `PUT /stories/{story_id}`
    /// takes it, until the part runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    mention: Option<String>,
}

/// One objection to a part in the export.
#[derive(Serialize)]
struct ObjectionRecord {
    /// The request.
    request: String,
    /// The key of the part, as `GET /payments/parts` has it.
    part: String,
    /// The side that objected.
    by: CollaborationSide,
    #[serde(flatten)]
    objection: CollaborationObjection,
}

/// What the signed bytes of `terms` say, with the names that the body of
/// `POST /collaborations/requests/{id}/terms` has for it, and the commission.
fn contents(terms: &[u8]) -> Result<Value, ExportError> {
    let terms =
        Terms::from_bytes(terms).map_err(|_| ExportError::Internal("stored terms do not parse"))?;
    let terms = terms.fields();
    let side = |side: Side| CollaborationSide::from(side);
    let parts = terms.parts.iter().map(|part| {
        json!({
            "kind": match part.kind {
                PartKind::Post => "post",
                PartKind::Story => "story",
            },
            "by": side(part.by),
            "last_day": part.last_day,
            "shows": part.shows,
            "price": part.price,
        })
    });
    let paid = terms.payment.map(|paid| (paid.payer, paid.commission_rate));
    let paid = paid.or(terms
        .monthly
        .map(|month| (month.payer, month.commission_rate)));
    Ok(json!({
        "owner": side(terms.owner),
        "answer_days": terms.answer_days,
        "change_rounds": terms.change_rounds,
        "public_days": terms.public_days,
        "shares_figures": terms.shares_figures,
        "title": terms.title,
        "agreed": terms.agreed,
        "parts": parts.collect::<Vec<_>>(),
        "payer": paid.map(|(payer, _)| side(payer)),
        "commission_rate": paid.map(|(_, rate)| rate),
        "monthly": terms.monthly.map(|month| {
            json!({ "fee": month.fee, "last_start": month.last_start })
        }),
    }))
}

async fn write(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    blocks: Option<&dyn BlockCheck>,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let blocks = blocks.ok_or(ExportError::Internal("the app has no block check"))?;
    if let Some(requests_from) = store::chosen(conn, account).await? {
        sink.record("setting", &RequestsFromSetting { requests_from })
            .await?;
    }
    if let Some((words, band)) = directory::entry(conn, account).await? {
        sink.record("directory_entry", &DirectoryRecord { words, band })
            .await?;
    }
    for (list, kind) in [
        (List::Sent, "request_sent"),
        (List::Received, "request_received"),
        // As its own list has them: more would tell a block from a withdrawal.
        (List::Ended, "request_ended"),
    ] {
        let mut after = None;
        loop {
            let all = list == List::Sent;
            let (requests, next) = store::batch(
                conn,
                (standing, blocks),
                account,
                list,
                after,
                EXPORT_BATCH,
                all,
            )
            .await?;
            for request in requests {
                if list == List::Ended {
                    let ended = EndedCollaborationRequest::of(request);
                    sink.record(kind, &ended).await?;
                    continue;
                }
                let (id, state) = (request.id, request.state);
                sink.record(kind, &view(list, request)).await?;
                if state != RequestState::Accepted {
                    continue;
                }
                let terms = terms::versions(conn, standing, account, &id, true).await?;
                let (side, hides) = (terms.side, terms.removed || terms.other_gone);
                for version in terms.versions {
                    let record = TermsRecord {
                        request: hex(&id),
                        contents: contents(&version.terms)?,
                        version: version_view(version),
                    };
                    sink.record("terms", &record).await?;
                }
                for (number, by, ended_at) in partnership::ends(conn, &id).await? {
                    let end = PartnershipEnd {
                        request: hex(&id),
                        number,
                        by: by.into(),
                        ended_at,
                    };
                    sink.record("partnership_end", &end).await?;
                }
                if partnership::is_shown(conn, &id, account).await? {
                    let page = json!({ "request": hex(&id) });
                    sink.record("partnership_on_page", &page).await?;
                }
                for post in partnership::all_counted(conn, &id).await? {
                    let post = PartnershipPost {
                        request: hex(&id),
                        post: CollaborationMonthPost::from(&post),
                    };
                    sink.record("partnership_post", &post).await?;
                }
                for draft in drafts::exported(conn, account, &id).await? {
                    let draft = DraftRecord {
                        request: hex(&id),
                        by: draft.by.into(),
                        last_day: draft.last_day,
                        figures: draft.draft.figures,
                        draft: draft_view(draft.draft),
                        words: draft.words,
                        envelope: draft.envelope.map(|bytes| URL_SAFE_NO_PAD.encode(bytes)),
                        mention: draft.mention.map(|bytes| URL_SAFE_NO_PAD.encode(bytes)),
                    };
                    sink.record("draft", &draft).await?;
                }
                for objection in objections::of(conn, &id).await?.into_values() {
                    let objection = if hides {
                        objection.without_other(side)
                    } else {
                        objection
                    };
                    let objection = ObjectionRecord {
                        request: hex(&id),
                        part: hex(&objection.part),
                        by: objection.by.into(),
                        objection: objection_view(objection, None),
                    };
                    sink.record("objection", &objection).await?;
                }
            }
            after = next;
            if after.is_none() {
                break;
            }
        }
    }
    for (request, organisation, account, named, agreed) in thread::names(conn, account).await? {
        let [request, organisation, account] = [request, organisation, account].map(|id| hex(&id));
        let name = ThreadName {
            request,
            organisation,
            account,
            named,
            agreed,
        };
        sink.record("named_for_thread", &name).await?;
    }
    Ok(())
}

impl AccountExport for CollaborationsExport {
    fn section(&self) -> &'static str {
        "collaborations"
    }

    fn export<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        standing: &'a dyn AccountStanding,
        blocks: Option<&'a dyn BlockCheck>,
        account: &'a AccountId,
        sink: &'a mut ExportSink,
    ) -> ExportFuture<'a> {
        Box::pin(write(conn, standing, blocks, account, sink))
    }
}

/// The handler of `identity.account_deleted`: [`store::erase`].
pub(crate) fn erase_on_deletion() -> Subscription {
    Subscription::new(
        "erase_collaboration_requests",
        move |state: AppState, delivery: Delivery<AccountDeleted>| async move {
            let account = delivery
                .event
                .account_id()
                .ok_or("the deletion event names no account")?;
            store::erase(&state, &account)
                .await
                .map_err(Failure::into_handler_error)
        },
    )
}
