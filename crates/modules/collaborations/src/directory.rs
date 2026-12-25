//! The table of the directory: who stands in it, and the band of their
//! followers, which others read here and nowhere else.
//!
//! The band is stored and taken once a month, never at a read. Whoever joins
//! or changes an entry holds the account's standing, so a deletion that comes
//! after sees the row.

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use utoipa::ToSchema;
use ws_core::{AppState, FollowGraph, FollowerBand, SignedRequest, Topic, begin_write};
use ws_protocol::AccountId;

use crate::error::Failure;
use crate::store::{Others, id, reading, writing};

/// How many entries one transaction gives a new band.
const BAND_BATCH: i64 = 500;

/// Which work somebody in the directory looks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DirectoryWork {
    /// Paid work.
    Paid,
    /// Work without a price.
    Unpaid,
    /// Either.
    Both,
}

impl DirectoryWork {
    const fn stored(self) -> i16 {
        match self {
            Self::Paid => 1,
            Self::Unpaid => 2,
            Self::Both => 3,
        }
    }

    fn read(stored: i16) -> Result<Self, Failure> {
        match stored {
            1 => Ok(Self::Paid),
            2 => Ok(Self::Unpaid),
            3 => Ok(Self::Both),
            _ => Err(Failure::Internal("an entry looks for unknown work")),
        }
    }
}

/// What a person says of themselves in the directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DirectoryWords {
    /// 1 to 3 topics, each once.
    pub topics: Vec<Topic>,
    /// 1 to 5 languages they work in, each once: a code of 2 or 3 lowercase
    /// letters, such as `de`.
    #[schema(example = json!(["de", "en"]))]
    pub languages: Vec<String>,
    /// Which work they look for.
    pub work: DirectoryWork,
}

/// The columns of an entry without its account.
type Row = (Vec<String>, Vec<String>, i16, i16);

fn band_from_db(stored: i16) -> Result<FollowerBand, Failure> {
    let at = usize::try_from(stored).ok();
    at.and_then(|at| FollowerBand::ALL.get(at).copied())
        .ok_or(Failure::Internal("an entry has an unknown band"))
}

fn band_to_db(band: FollowerBand) -> Result<i16, Failure> {
    let at = FollowerBand::ALL.iter().position(|each| *each == band);
    at.and_then(|at| i16::try_from(at).ok())
        .ok_or(Failure::Internal("a band is not among the bands"))
}

/// An entry from its row. A word that left the list of topics is left out.
fn from_row(
    (topics, languages, work, band): Row,
) -> Result<(DirectoryWords, FollowerBand), Failure> {
    let words = DirectoryWords {
        topics: topics.iter().filter_map(|t| Topic::from_word(t)).collect(),
        languages,
        work: DirectoryWork::read(work)?,
    };
    Ok((words, band_from_db(band)?))
}

/// The entry of `account` and its band, if it stands in the directory.
pub(crate) async fn entry(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<(DirectoryWords, FollowerBand)>, Failure> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT topics, languages, work, band FROM collaborations.directory WHERE account = $1",
    )
    .bind(id(account))
    .fetch_optional(conn)
    .await?;
    row.map(from_row).transpose()
}

async fn band_now(
    conn: &mut PgConnection,
    graph: &dyn FollowGraph,
    account: &AccountId,
) -> Result<FollowerBand, Failure> {
    let bands = graph.follower_bands(conn, std::slice::from_ref(account));
    let band = bands.await?.first().copied();
    band.ok_or(Failure::Internal("an account without a band"))
}

/// What the caller says in the directory, and the band that others read there,
/// or would read if the caller joined now.
pub(crate) async fn own(
    state: &AppState,
    signed: &SignedRequest,
) -> Result<(Option<DirectoryWords>, FollowerBand), Failure> {
    let graph = Others::of(state)?.graph;
    let (mut tx, caller) = reading(state, signed).await?;
    match entry(&mut tx, &caller).await? {
        Some((words, band)) => Ok((Some(words), band)),
        None => Ok((None, band_now(&mut tx, graph, &caller).await?)),
    }
}

/// Puts the caller into the directory, or changes what they say there, which
/// leaves the band as it is until its next round.
pub(crate) async fn join(
    state: &AppState,
    signed: &SignedRequest,
    words: &DirectoryWords,
) -> Result<(DirectoryWords, FollowerBand), Failure> {
    let graph = Others::of(state)?.graph;
    let (mut tx, caller) = writing(state, signed).await?;
    let band = band_now(&mut tx, graph, &caller).await?;
    let topics: Vec<&str> = words.topics.iter().map(|topic| topic.as_str()).collect();
    let row: Row = sqlx::query_as(
        "INSERT INTO collaborations.directory
             (account, topics, languages, work, band, band_month)
         VALUES ($1, $2, $3, $4, $5, date_trunc('month', now() AT TIME ZONE 'utc'))
         ON CONFLICT (account) DO UPDATE SET topics = excluded.topics,
             languages = excluded.languages, work = excluded.work
         RETURNING topics, languages, work, band",
    )
    .bind(id(&caller))
    .bind(&topics)
    .bind(&words.languages)
    .bind(words.work.stored())
    .bind(band_to_db(band)?)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    from_row(row)
}

/// Takes the caller out of the directory.
pub(crate) async fn leave(state: &AppState, signed: &SignedRequest) -> Result<(), Failure> {
    let (mut tx, caller) = writing(state, signed).await?;
    remove(&mut tx, &caller).await?;
    tx.commit().await?;
    Ok(())
}

/// Removes the entry of `account`, if there is one.
pub(crate) async fn remove(conn: &mut PgConnection, account: &AccountId) -> Result<(), Failure> {
    sqlx::query("DELETE FROM collaborations.directory WHERE account = $1")
        .bind(id(account))
        .execute(conn)
        .await?;
    Ok(())
}

/// Gives every entry whose band is of an earlier month the band of now, in
/// batches. Of two rounds at once the second finds nothing left to do.
pub(crate) async fn take_bands(pool: &PgPool, graph: &dyn FollowGraph) -> Result<(), Failure> {
    loop {
        let mut tx = begin_write(pool).await?;
        let due: Vec<[u8; 16]> = sqlx::query_scalar(
            "SELECT account FROM collaborations.directory
             WHERE band_month < date_trunc('month', now() AT TIME ZONE 'utc')
             ORDER BY account LIMIT $1 FOR UPDATE",
        )
        .bind(BAND_BATCH)
        .fetch_all(&mut *tx)
        .await?;
        if due.is_empty() {
            return Ok(());
        }
        let accounts: Vec<_> = due.iter().copied().map(AccountId::from_bytes).collect();
        let bands = graph.follower_bands(&mut tx, &accounts).await?;
        let bands = bands.into_iter().map(band_to_db);
        sqlx::query(
            "UPDATE collaborations.directory d
             SET band = t.band, band_month = date_trunc('month', now() AT TIME ZONE 'utc')
             FROM unnest($1::bytea[], $2::smallint[]) t (account, band)
             WHERE d.account = t.account",
        )
        .bind(due.iter().map(|id| &id[..]).collect::<Vec<_>>())
        .bind(bands.collect::<Result<Vec<_>, _>>()?)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
    }
}
