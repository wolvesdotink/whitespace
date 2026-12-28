//! What the fund of a project is for and what it was spent on, as its owner
//! says it. The payments module pays the fund to the owner, and shows these
//! words to whoever reads how the project's money is divided. The hub checks
//! none of them against the money.

use sqlx::PgConnection;
use time::Date;
use ws_core::{FundEntry, FundRecord, hex};
use ws_protocol::AccountId;

use crate::acting::Acting;
use crate::error::{Code, Failure};
use crate::store::{EXPORT_PAGE, begin_as_owner, id};

/// The most entries of one project.
const ENTRY_LIMIT: i64 = 500;
/// The most of them within 24 hours. No entry goes away, so a mistake or a
/// stolen phone must not use them all up.
const DAILY_LIMIT: i64 = 100;

/// What the owner says the money went to.
pub(crate) struct Entry {
    /// Drawn by the client.
    pub(crate) id: [u8; 16],
    pub(crate) spent_on: Date,
    pub(crate) amount: i64,
    pub(crate) words: String,
}

/// The record of `project`, the newest day first.
pub(crate) async fn read(
    conn: &mut PgConnection,
    project: &[u8; 16],
) -> Result<FundRecord, sqlx::Error> {
    let purpose: Option<String> =
        sqlx::query_scalar("SELECT fund_purpose FROM projects.projects WHERE id = $1")
            .bind(&project[..])
            .fetch_optional(&mut *conn)
            .await?;
    let entries: Vec<([u8; 16], Date, i64, Option<String>)> = sqlx::query_as(
        "SELECT id, spent_on, amount, words FROM projects.fund_entries
         WHERE project = $1 ORDER BY spent_on DESC, written_at DESC, id",
    )
    .bind(&project[..])
    .fetch_all(conn)
    .await?;
    let entry = |(id, spent_on, amount, words): ([u8; 16], Date, _, _)| FundEntry {
        id: hex(&id),
        spent_on: spent_on.to_string(),
        amount,
        words,
    };
    Ok(FundRecord {
        purpose: purpose.unwrap_or_default(),
        entries: entries.into_iter().map(entry).collect(),
    })
}

/// The owner says what the fund is for, unless it says something else than
/// `replaced` by now.
pub(crate) async fn set_purpose(
    acting: &Acting<'_>,
    project: &[u8; 16],
    purpose: &str,
    replaced: &str,
) -> Result<FundRecord, Failure> {
    let (mut tx, ..) = begin_as_owner(acting, project).await?;
    // The new words may stand already, after an answer that was lost.
    let set = sqlx::query(
        "UPDATE projects.projects SET fund_purpose = $2
         WHERE id = $1 AND fund_purpose IN ($2, $3)",
    )
    .bind(&project[..])
    .bind(purpose)
    .bind(replaced)
    .execute(&mut *tx)
    .await?;
    if set.rows_affected() == 0 {
        return Err(Failure::refuse(
            Code::WordsChanged,
            "What the fund is for changed since the caller read it.",
        ));
    }
    let record = read(&mut tx, project).await?;
    tx.commit().await?;
    Ok(record)
}

/// The owner adds an entry. A repeat with the same id adds nothing and
/// compares nothing: the answer shows what stands. The day has
/// begun somewhere on earth.
pub(crate) async fn add(
    acting: &Acting<'_>,
    project: &[u8; 16],
    entry: &Entry,
) -> Result<FundRecord, Failure> {
    let (mut tx, caller, _) = begin_as_owner(acting, project).await?;
    let (is_known, is_full, is_later): (bool, bool, bool) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM projects.fund_entries WHERE project = $1 AND id = $2),
                (SELECT count(*) >= $3 OR
                        count(*) FILTER (WHERE written_at > now() - interval '24 hours') >= $5
                 FROM projects.fund_entries WHERE project = $1),
                $4 > (now() AT TIME ZONE 'Etc/GMT-14')::date",
    )
    .bind(&project[..])
    .bind(&entry.id[..])
    .bind(ENTRY_LIMIT)
    .bind(entry.spent_on)
    .bind(DAILY_LIMIT)
    .fetch_one(&mut *tx)
    .await?;
    if !is_known {
        if is_later {
            return Err(Failure::refuse(
                Code::Malformed,
                "The day is in the future.",
            ));
        }
        if is_full {
            return Err(Failure::refuse(
                Code::EntryLimitReached,
                "The project has as many entries as it can for now.",
            ));
        }
        sqlx::query(
            "INSERT INTO projects.fund_entries (project, id, spent_on, amount, words, written_by)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(&project[..])
        .bind(&entry.id[..])
        .bind(entry.spent_on)
        .bind(entry.amount)
        .bind(&entry.words)
        .bind(id(&caller))
        .execute(&mut *tx)
        .await?;
    }
    let record = read(&mut tx, project).await?;
    tx.commit().await?;
    Ok(record)
}

/// The owner takes an entry back: its words go, and everybody sees that it
/// was there. A repeat changes nothing.
pub(crate) async fn take_back(
    acting: &Acting<'_>,
    project: &[u8; 16],
    entry: &[u8; 16],
) -> Result<FundRecord, Failure> {
    let (mut tx, ..) = begin_as_owner(acting, project).await?;
    sqlx::query("UPDATE projects.fund_entries SET words = NULL WHERE project = $1 AND id = $2")
        .bind(&project[..])
        .bind(&entry[..])
        .execute(&mut *tx)
        .await?;
    let record = read(&mut tx, project).await?;
    tx.commit().await?;
    Ok(record)
}

/// An entry of the export: the project, its id, the day, the amount and what for.
type Exported = ([u8; 16], [u8; 16], Date, i64, Option<String>);

/// One page of the entries that `account` wrote, after the project and the id
/// `after`.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: Option<([u8; 16], [u8; 16])>,
) -> Result<Vec<Exported>, sqlx::Error> {
    let (project, entry) = after.unwrap_or_default();
    sqlx::query_as(
        "SELECT project, id, spent_on, amount, words FROM projects.fund_entries
         WHERE written_by = $1 AND (project, id) > ($2, $3) ORDER BY project, id LIMIT $4",
    )
    .bind(id(account))
    .bind(&project[..])
    .bind(&entry[..])
    .bind(EXPORT_PAGE)
    .fetch_all(conn)
    .await
}
