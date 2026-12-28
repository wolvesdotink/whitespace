//! What other modules ask about requests: the notifications module where an
//! account stands, the moderation module for the words a case is about, and the
//! messaging module who belongs to a thread.

use sqlx::PgConnection;
use time::OffsetDateTime;
use ws_core::{
    AccountStanding, AppState, BlockCheck, CollaborationRequests, HeldRequest, LookupError,
    LookupFuture, ReportedRequest, RequestPlace, RequestTermsWords, RequestWords, ThreadPeople,
};
use ws_protocol::AccountId;
use ws_protocol::terms::Side;

use crate::error::Failure;
use crate::store::{id, places};
use crate::submitted::Submitted;
use crate::terms::{read_number, stored};
use crate::thread::{offered, thread};

/// The module's [`CollaborationRequests`], for the app state.
#[derive(Debug, Clone, Copy, Default)]
pub struct RequestRecords;

pub(crate) fn lookup(failure: Failure) -> LookupError {
    match failure {
        Failure::Database(err) => LookupError::Database(err),
        Failure::Busy => LookupError::Busy,
        Failure::Internal(what) => LookupError::Internal(what),
        Failure::Refused { .. } | Failure::Suspended(_) | Failure::Answered(_) => {
            LookupError::Internal("a read of requests was refused")
        }
    }
}

impl CollaborationRequests for RequestRecords {
    fn request_places<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        standing: &'a dyn AccountStanding,
        blocks: &'a dyn BlockCheck,
        account: &'a AccountId,
        ids: &'a [[u8; 16]],
    ) -> LookupFuture<'a, Vec<([u8; 16], RequestPlace)>> {
        Box::pin(async move {
            let places = places(conn, (standing, blocks), account, ids).await;
            places.map_err(lookup)
        })
    }

    fn reported_request<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
        reporter: &'a AccountId,
        lock: bool,
    ) -> LookupFuture<'a, Option<ReportedRequest>> {
        Box::pin(async move {
            let reported = reported(conn, request, reporter, lock).await;
            reported.map_err(lookup)
        })
    }

    fn held_request<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
        author: &'a AccountId,
    ) -> LookupFuture<'a, Option<HeldRequest>> {
        Box::pin(async move { held(conn, request, author).await.map_err(lookup) })
    }

    fn withhold_request<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
        case_id: [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let withheld = sqlx::query(
                "UPDATE collaborations.requests
                 SET removed_by = array_append(array_remove(removed_by, $2), $2)
                 WHERE id = $1",
            )
            .bind(&request[..])
            .bind(&case_id[..])
            .execute(conn)
            .await?;
            Ok(withheld.rows_affected() == 1)
        })
    }

    fn lift_request<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            sqlx::query(
                "UPDATE collaborations.requests SET removed_by = array_remove(removed_by, $2)
                 WHERE id = $1",
            )
            .bind(&request[..])
            .bind(&case_id[..])
            .execute(conn)
            .await?;
            Ok(())
        })
    }

    fn thread_people<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
    ) -> LookupFuture<'a, ThreadPeople> {
        Box::pin(async move {
            let thread = thread(state, conn, request).await.map_err(lookup)?;
            Ok(
                thread.map_or_else(ThreadPeople::default, |thread| ThreadPeople {
                    accounts: thread.people.iter().map(|person| person.account).collect(),
                    open: thread.open,
                }),
            )
        })
    }

    fn offered_threads<'a>(
        &'a self,
        state: &'a AppState,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        ids: &'a [[u8; 16]],
    ) -> LookupFuture<'a, Vec<([u8; 16], AccountId)>> {
        Box::pin(async move { offered(state, conn, account, ids).await.map_err(lookup) })
    }
}

/// The sender, the title, the brief and the time of a request, and who was
/// asked.
type RequestRow = ([u8; 16], [u8; 16], String, String, OffsetDateTime);

/// For [`CollaborationRequests::reported_request`]. Whoever writes a version
/// waits for the lock too, since it locks the request.
async fn reported(
    conn: &mut PgConnection,
    request: &[u8; 16],
    reporter: &AccountId,
    lock: bool,
) -> Result<Option<ReportedRequest>, Failure> {
    macro_rules! select {
        ($lock:literal) => {
            sqlx::query_as(concat!(
                "SELECT sender, recipient, title, brief, sent_at FROM collaborations.requests
                 WHERE id = $1 AND (sender = $2 OR recipient = $2) AND removed_by = '{}'",
                $lock
            ))
        };
    }
    let query = if lock {
        select!(" FOR SHARE")
    } else {
        select!("")
    };
    let row: Option<RequestRow> = query
        .bind(&request[..])
        .bind(id(reporter))
        .fetch_optional(&mut *conn)
        .await?;
    let Some((sender, recipient, title, brief, sent_at)) = row else {
        return Ok(None);
    };
    let [sender, recipient] = [sender, recipient].map(AccountId::from_bytes);
    let (author, side) = if recipient == *reporter {
        (sender, Side::First)
    } else {
        (recipient, Side::Second)
    };
    let newest: Option<(i32, OffsetDateTime, String, Vec<u8>)> = sqlx::query_as(
        "SELECT number, written_at, note, terms FROM collaborations.terms
         WHERE request = $1 AND side = $2 ORDER BY number DESC LIMIT 1",
    )
    .bind(&request[..])
    .bind(i16::from(side.code()))
    .fetch_optional(&mut *conn)
    .await?;
    let (terms, terms_at) = match newest {
        Some((number, written_at, note, bytes)) => {
            let terms = stored(&bytes)?;
            let fields = terms.fields();
            let words = RequestTermsWords {
                number: read_number(number)?,
                title: fields.title.clone(),
                agreed: fields.agreed.clone(),
                parts: fields.parts.iter().map(|part| part.shows.clone()).collect(),
                note,
            };
            (Some(words), Some(written_at))
        }
        None => (None, None),
    };
    let (title, brief, sent_at) = match side {
        Side::First => (title, brief, Some(sent_at)),
        Side::Second => (String::new(), String::new(), None),
    };
    let said = said_of_drafts(conn, request, side).await?;
    let written_at = terms_at.max(sent_at).map(OffsetDateTime::unix_timestamp);
    Ok(written_at.max(said.at).map(|written_at| ReportedRequest {
        author,
        words: RequestWords {
            title,
            brief,
            terms,
            drafts: said.drafts,
            answers: said.answers,
        },
        written_at,
    }))
}

/// What a side said in its drafts, to those of the other one, and in an objection.
#[derive(Default)]
struct Said {
    drafts: Vec<String>,
    answers: Vec<String>,
    /// When it said the last of it, in seconds since the Unix epoch.
    at: Option<i64>,
}

/// The kind of a draft with its envelope, or another text, and when it was said.
type SaidRow = (i16, Option<Vec<u8>>, Option<String>, i64);

/// A live draft of a post is that post, which has reports of its own, and the hub
/// keeps none here. That of a story is here after the story ended.
async fn said_of_drafts(
    conn: &mut PgConnection,
    request: &[u8; 16],
    side: Side,
) -> Result<Said, Failure> {
    let rows: Vec<SaidRow> = sqlx::query_as(
        "SELECT kind, envelope, NULL, submitted_at FROM collaborations.drafts
         WHERE request = $1 AND side = $2 AND envelope IS NOT NULL
         UNION ALL
         SELECT kind, NULL, note, answered_at FROM collaborations.drafts
         WHERE request = $1 AND side <> $2 AND note IS NOT NULL
         UNION ALL
         SELECT 0::smallint, NULL, text, objected_at FROM collaborations.objections
         WHERE request = $1 AND side = $2 AND text IS NOT NULL
         UNION ALL
         SELECT 0::smallint, NULL, statement, stated_at FROM collaborations.objections
         WHERE request = $1 AND side <> $2 AND statement IS NOT NULL
         ORDER BY 4, 2, 3",
    )
    .bind(&request[..])
    .bind(i16::from(side.code()))
    .fetch_all(conn)
    .await?;
    let mut said = Said::default();
    for (kind, envelope, note, at) in rows {
        said.at = said.at.max(Some(at));
        if let Some(envelope) = envelope {
            let draft = Submitted::stored(kind, &envelope, None)?;
            said.drafts.push(draft.words()?);
        }
        said.answers.extend(note);
    }
    Ok(said)
}

/// For [`CollaborationRequests::held_request`].
async fn held(
    conn: &mut PgConnection,
    request: &[u8; 16],
    author: &AccountId,
) -> Result<Option<HeldRequest>, Failure> {
    let row: Option<(bool, Option<i32>)> = sqlx::query_as(
        "SELECT removed_by <> '{}',
                (SELECT max(number) FROM collaborations.terms
                 WHERE request = $1 AND side = CASE WHEN sender = $2 THEN 1 ELSE 2 END)
         FROM collaborations.requests WHERE id = $1",
    )
    .bind(&request[..])
    .bind(id(author))
    .fetch_optional(conn)
    .await?;
    row.map(|(withheld, newest)| {
        Ok(HeldRequest {
            newest: newest.map(read_number).transpose()?,
            withheld,
        })
    })
    .transpose()
}
