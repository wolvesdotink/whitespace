//! The rows of `notifications.notifications`, and the transactions that
//! write and read them.
//!
//! A write takes, in this order: the account's standing through
//! [`AccountStanding::lock_standing`], then the advisory lock of the
//! account. So a deletion either committed before and the write adds
//! nothing, or waits for the write and its handler removes the row; and
//! two writes for one account commit in the order of their `seq`.

use sqlx::{PgConnection, PgPool};
use ws_core::{AccountStanding, Standing};
use ws_protocol::AccountId;

use crate::error::Failure;

/// The first key of every advisory lock of this module, "ntfy" in ASCII.
const LOCK_CLASS: i32 = 0x6e74_6679;

/// How many notifications of an account the hub keeps, the newest by
/// `seq`. Ten pages: a list nobody reads to its end, and a bound on the
/// rows of an account once later kinds come more often than removals.
pub const KEPT: i64 = 500;

/// How many notifications one page of the route holds.
pub const PAGE: i64 = 50;

/// How many rows one read of the export takes.
pub(crate) const BATCH: i64 = 100;

/// What a notification points to, as the table stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Subject {
    /// A decision in the case with this id removed one of the account's
    /// posts.
    PostRemoved([u8; 16]),
    /// A decision closed the case of the account's report with this id.
    ReportDecided([u8; 16]),
    /// A decision in the case with this id removed one of the account's
    /// comments.
    CommentRemoved([u8; 16]),
    /// A moderator decided the complaint with this id.
    ComplaintDecided([u8; 16]),
    /// A decision in the case with this id removed one of the account's
    /// stories.
    StoryRemoved([u8; 16]),
    /// A decision in the case with this id removed the account's profile.
    ProfileRemoved([u8; 16]),
    /// A decision in the case with this id removed the page of an
    /// organisation the account owned then.
    OrganisationRemoved([u8; 16]),
    /// A decision in the case with this id suspended the account.
    AccountSuspended([u8; 16]),
    /// A decision in the case with this id closed the account.
    AccountClosed([u8; 16]),
}

impl Subject {
    const fn kind(self) -> &'static str {
        match self {
            Self::PostRemoved(_) => "post_removed",
            Self::ReportDecided(_) => "report_decided",
            Self::CommentRemoved(_) => "comment_removed",
            Self::ComplaintDecided(_) => "complaint_decided",
            Self::StoryRemoved(_) => "story_removed",
            Self::ProfileRemoved(_) => "profile_removed",
            Self::OrganisationRemoved(_) => "organisation_removed",
            Self::AccountSuspended(_) => "account_suspended",
            Self::AccountClosed(_) => "account_closed",
        }
    }

    fn id(&self) -> &[u8] {
        match self {
            Self::PostRemoved(id)
            | Self::ReportDecided(id)
            | Self::CommentRemoved(id)
            | Self::ComplaintDecided(id)
            | Self::StoryRemoved(id)
            | Self::ProfileRemoved(id)
            | Self::OrganisationRemoved(id)
            | Self::AccountSuspended(id)
            | Self::AccountClosed(id) => id,
        }
    }

    fn from_row(kind: &str, id: Vec<u8>) -> Result<Self, Failure> {
        let make = match kind {
            "post_removed" => Self::PostRemoved,
            "report_decided" => Self::ReportDecided,
            "comment_removed" => Self::CommentRemoved,
            "complaint_decided" => Self::ComplaintDecided,
            "story_removed" => Self::StoryRemoved,
            "profile_removed" => Self::ProfileRemoved,
            "organisation_removed" => Self::OrganisationRemoved,
            "account_suspended" => Self::AccountSuspended,
            "account_closed" => Self::AccountClosed,
            _ => return Err(Failure::Internal("a stored kind is unknown")),
        };
        <[u8; 16]>::try_from(id)
            .map(make)
            .map_err(|_| Failure::Internal("a stored id is not 16 bytes"))
    }
}

/// A stored notification.
#[derive(Debug, Clone)]
pub(crate) struct Stored {
    pub(crate) seq: i64,
    pub(crate) subject: Subject,
    pub(crate) made_at: i64,
}

type Row = (i64, String, Vec<u8>, i64);

fn stored(rows: Vec<Row>) -> Result<Vec<Stored>, Failure> {
    rows.into_iter()
        .map(|(seq, kind, id, made_at)| {
            Ok(Stored {
                seq,
                subject: Subject::from_row(&kind, id)?,
                made_at,
            })
        })
        .collect()
}

/// Adds the notification of `subject` for `account`, made at `made_at`,
/// unless the account has it already or is not an active account, and
/// removes the account's rows beyond the newest [`KEPT`]. Returns whether
/// it added a row.
pub(crate) async fn add(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: &AccountId,
    subject: Subject,
    made_at: i64,
) -> Result<bool, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    let standings = standing
        .lock_standing(&mut tx, std::slice::from_ref(account))
        .await?;
    if standings != [Standing::Active] {
        tx.commit().await?;
        return Ok(false);
    }
    let [a, b, c, d, ..] = *account.as_bytes();
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(LOCK_CLASS)
        .bind(i32::from_be_bytes([a, b, c, d]))
        .execute(&mut *tx)
        .await?;
    let added = sqlx::query(
        "INSERT INTO notifications.notifications (account, seq, kind, subject, made_at)
         SELECT $1, coalesce(max(seq), 0) + 1, $2, $3, $4
         FROM notifications.notifications WHERE account = $1
         ON CONFLICT (account, kind, subject) DO NOTHING",
    )
    .bind(account.as_bytes().as_slice())
    .bind(subject.kind())
    .bind(subject.id())
    .bind(made_at)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    sqlx::query(
        "DELETE FROM notifications.notifications
         WHERE account = $1 AND seq <= (
             SELECT max(seq) FROM notifications.notifications WHERE account = $1) - $2",
    )
    .bind(account.as_bytes().as_slice())
    .bind(KEPT)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(added == 1)
}

/// Up to [`PAGE`] notifications of `account` with a `seq` above
/// `newer_than` and below `older_than`, newest first.
pub(crate) async fn page(
    pool: &PgPool,
    account: &AccountId,
    newer_than: i64,
    older_than: Option<i64>,
) -> Result<Vec<Stored>, Failure> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT seq, kind, subject, made_at FROM notifications.notifications
         WHERE account = $1 AND seq > $2 AND seq < $3
         ORDER BY seq DESC LIMIT $4",
    )
    .bind(account.as_bytes().as_slice())
    .bind(newer_than)
    .bind(older_than.unwrap_or(i64::MAX))
    .bind(PAGE)
    .fetch_all(pool)
    .await?;
    stored(rows)
}

/// Up to [`BATCH`] notifications of `account` with a `seq` above `after`,
/// oldest first, on the export's connection.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: i64,
) -> Result<Vec<Stored>, Failure> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT seq, kind, subject, made_at FROM notifications.notifications
         WHERE account = $1 AND seq > $2 ORDER BY seq LIMIT $3",
    )
    .bind(account.as_bytes().as_slice())
    .bind(after)
    .bind(BATCH)
    .fetch_all(conn)
    .await?;
    stored(rows)
}

/// Removes every notification of `account`, at most [`KEPT`] rows, and the
/// push targets of its devices, locked in device order like every step that
/// takes several. A second run finds nothing.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    sqlx::query("DELETE FROM notifications.notifications WHERE account = $1")
        .bind(account.as_bytes().as_slice())
        .execute(pool)
        .await?;
    sqlx::query(
        "DELETE FROM notifications.push_targets WHERE device = ANY(ARRAY(
             SELECT device FROM notifications.push_targets
             WHERE account = $1 ORDER BY device FOR UPDATE))",
    )
    .bind(account.as_bytes().as_slice())
    .execute(pool)
    .await?;
    Ok(())
}
