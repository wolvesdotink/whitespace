//! The moderation section of the account export, and the handler of an
//! account deletion.

use std::sync::Arc;

use serde_json::json;
use sqlx::PgConnection;
use ws_core::{
    AccountDeleted, AccountExport, AccountStanding, AppState, BlockCheck, Delivery, ExportError,
    ExportFuture, ExportSink, PublishedComments, PublishedPages, Subscription,
};
use ws_protocol::AccountId;

use crate::error::{Failure, loggable};
use crate::routes::{review_view, statement_view};
use crate::store::{self, Named, PageOf, PageSources};

/// Writes the account's own reports, by report id, then its own
/// complaints, by complaint id, each with what the account wrote, then
/// its appeals, by case id, each with its decision, then the words of its
/// profile in each case decided with a removal, by case id, then until when the
/// hub keeps a copy of what it removed as terrorist content, by case id, then
/// the removals whose decisions name it as an owner, by case id, then
/// the statements of reasons the account reads, newest first, in each page
/// those about the review of a comment last, then what authorities got about the
/// account, as far as an owner of the hub told it. The format is in the crate
/// README.
#[derive(Clone)]
pub(crate) struct ReportsExport {
    pub(crate) organisations: Arc<dyn PublishedPages>,
    pub(crate) projects: Arc<dyn PublishedPages>,
    pub(crate) comments: Arc<dyn PublishedComments>,
}

fn export_error(failure: Failure) -> ExportError {
    match failure {
        Failure::Database(err) => ExportError::Database(err),
        Failure::Internal(what) => ExportError::Internal(what),
        Failure::Refused { .. } | Failure::Problem(_) | Failure::Busy => {
            ExportError::Internal("a read of the export failed otherwise")
        }
    }
}

async fn write(
    conn: &mut PgConnection,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let mut after = Vec::new();
    loop {
        let page = store::export_page(conn, account, &after)
            .await
            .map_err(export_error)?;
        for (report, content) in &page {
            let (name, email) = report.contact.clone().unzip();
            let mut data = json!({
                "report_id": crate::hex(&report.report_id),
                "received_at": report.received_at,
                "category": report.category,
                "ground": report.ground,
                "explanation": report.explanation,
                "name": name,
                "email": email,
                "unfounded": report.unfounded,
            });
            let account = content.author.map(|account| crate::hex(account.as_bytes()));
            let ids = match &content.named {
                Named::Post(id) => vec![("post_id", Some(id.to_text()))],
                Named::Comment {
                    comment_id,
                    post_id,
                } => vec![
                    ("post_id", Some(post_id.to_text())),
                    ("comment_id", Some(comment_id.to_text())),
                ],
                Named::Story(id) => vec![("story_id", Some(id.to_text()))],
                Named::Profile(_) => vec![("account", account)],
                Named::Messages(_) => vec![("messages_of", account)],
                Named::Page { of, id, .. } => {
                    let name = match of {
                        PageOf::Organisation => "organisation_id",
                        PageOf::Project => "project_id",
                    };
                    vec![(name, Some(crate::hex(id)))]
                }
                Named::Request { id, .. } => {
                    vec![("collaboration_request_id", Some(crate::hex(id)))]
                }
            };
            if let Some(data) = data.as_object_mut() {
                data.extend(
                    ids.into_iter()
                        .map(|(name, id)| (name.to_owned(), id.into())),
                );
            }
            sink.record("report", &data).await?;
        }
        match page.last() {
            Some((report, _)) if i64::try_from(page.len()) == Ok(store::BATCH) => {
                after = report.report_id.to_vec();
            }
            _ => break,
        }
    }
    let mut after = Vec::new();
    loop {
        let page = store::export_complaints(conn, account, &after)
            .await
            .map_err(export_error)?;
        for (
            id,
            received_at,
            party,
            explanation,
            case_id,
            report_id,
            outcome,
            reasons,
            decided_at,
        ) in &page
        {
            let data = json!({
                "complaint_id": crate::hex(id),
                "received_at": received_at,
                "party": party,
                "case_id": case_id.as_deref().map(crate::hex),
                "report_id": report_id.as_deref().map(crate::hex),
                "explanation": explanation,
                "outcome": outcome,
                "reasons": reasons,
                "decided_at": decided_at,
            });
            sink.record("complaint", &data).await?;
        }
        match page.last() {
            Some(row) if i64::try_from(page.len()) == Ok(store::BATCH) => {
                after.clone_from(&row.0);
            }
            _ => break,
        }
    }
    let mut after = Vec::new();
    loop {
        let page = store::export_appeals(conn, account, &after)
            .await
            .map_err(export_error)?;
        for (case_id, opened_at, comment_id, post_id, outcome, explanation, decided_at) in &page {
            let data = json!({
                "case_id": crate::hex(case_id),
                "received_at": opened_at,
                "comment_id": crate::hex(comment_id),
                "post_id": crate::hex(post_id),
                "outcome": outcome,
                "explanation": explanation,
                "decided_at": decided_at,
            });
            sink.record("appeal", &data).await?;
        }
        match page.last() {
            Some(row) if i64::try_from(page.len()) == Ok(store::BATCH) => {
                after.clone_from(&row.0);
            }
            _ => break,
        }
    }
    let mut after = Vec::new();
    loop {
        let page = store::export_removed_profiles(conn, account, &after)
            .await
            .map_err(export_error)?;
        for (
            case_id,
            handle,
            display_name,
            bio,
            goal,
            links,
            title,
            legal_notice,
            picture,
            fields,
            decided_at,
        ) in &page
        {
            let data = json!({
                "case_id": crate::hex(case_id),
                "handle": handle,
                "display_name": display_name,
                "bio": bio,
                "goal": goal,
                "links": links,
                "title": title,
                "legal_notice": legal_notice,
                "picture": picture.as_deref().map(crate::hex),
                "removed_fields": fields,
                "decided_at": decided_at,
            });
            sink.record("removed_profile", &data).await?;
        }
        match page.last() {
            Some(row) if i64::try_from(page.len()) == Ok(store::BATCH) => {
                after.clone_from(&row.0);
            }
            _ => break,
        }
    }
    let mut after = Vec::new();
    loop {
        let page = store::export_preserved(conn, account, &after)
            .await
            .map_err(export_error)?;
        for (case_id, kind, until) in &page {
            let data = json!({"case_id": crate::hex(case_id), "kind": kind, "kept_until": until});
            sink.record("kept_removal", &data).await?;
        }
        match page.last() {
            Some(row) if i64::try_from(page.len()) == Ok(store::BATCH) => {
                after.clone_from(&row.0);
            }
            _ => break,
        }
    }
    let mut after = Vec::new();
    loop {
        let page = store::export_owned_removals(conn, account, &after)
            .await
            .map_err(export_error)?;
        for (case_id, kind, organisation, decided_at) in &page {
            let data = json!({
                "case_id": crate::hex(case_id),
                "kind": kind,
                "organisation_id": organisation.as_deref().map(crate::hex),
                "decided_at": decided_at,
            });
            sink.record("owned_removal", &data).await?;
        }
        match page.last() {
            Some(row) if i64::try_from(page.len()) == Ok(store::BATCH) => {
                after.clone_from(&row.0);
            }
            _ => return Ok(()),
        }
    }
}

async fn write_statements(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    sources: PageSources<'_>,
    comments: &dyn PublishedComments,
    account: &AccountId,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let mut after = None;
    loop {
        let page = store::export_statements(conn, sources, standing, comments, account, after)
            .await
            .map_err(export_error)?;
        for statement in page.statements {
            sink.record("statement", &statement_view(statement)).await?;
        }
        for review in &page.reviews {
            sink.record("review_statement", &review_view(review))
                .await?;
        }
        after = page.next;
        if after.is_none() {
            return Ok(());
        }
    }
}

impl AccountExport for ReportsExport {
    fn section(&self) -> &'static str {
        "moderation"
    }

    fn export<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        standing: &'a dyn AccountStanding,
        _blocks: Option<&'a dyn BlockCheck>,
        account: &'a AccountId,
        sink: &'a mut ExportSink,
    ) -> ExportFuture<'a> {
        let sources = PageSources {
            organisations: &*self.organisations,
            projects: &*self.projects,
        };
        Box::pin(async move {
            write(conn, account, sink).await?;
            write_statements(conn, standing, sources, &*self.comments, account, sink).await?;
            let mut written = 0;
            loop {
                let given = store::disclosures(conn, account, written).await;
                let given = given.map_err(export_error)?;
                if given.is_empty() {
                    return Ok(());
                }
                for disclosure in given {
                    sink.record("disclosure", &disclosure).await?;
                    written = written.saturating_add(1);
                }
            }
        })
    }
}

/// The handler of `identity.account_deleted`: takes the account off the
/// cases about its content, its reports and its complaints, which all stay,
/// without the words of its profile.
/// The name is older than the first and the last and stays, since
/// deliveries are kept by it.
pub(crate) fn unlink_on_deletion() -> Subscription {
    Subscription::new(
        "unlink_reporter",
        |state: AppState, delivery: Delivery<AccountDeleted>| async move {
            let account = delivery
                .event
                .account_id()
                .ok_or("the deletion event names no account")?;
            store::unlink(state.pool(), &account)
                .await
                .map_err(|failure| loggable(&failure).into())
        },
    )
}
