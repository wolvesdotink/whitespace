//! The table of the directory: who stands in it, and the band of their
//! followers, which others read here and nowhere else.
//!
//! The band is stored and taken once a month, never at a read. Whoever joins
//! or changes an entry holds the account's standing, so a deletion that comes
//! after sees the row.

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use time::{Duration, OffsetDateTime};
use utoipa::ToSchema;
use ws_core::{
    AppState, FollowGraph, FollowerBand, Page, Position, RefusalCode, SignedRequest, Standing,
    Topic, begin_write, one_more,
};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::store::{Others, RequestsFrom, Sender, id, may_send_among, reading, writing};

/// How many entries one transaction gives a new band.
const BAND_BATCH: i64 = 500;

/// The most entries that one query of the list reads.
const MAX_BATCH: i64 = 1000;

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

/// The start of the cursors of the list.
pub(crate) const CURSOR: char = 'd';

/// Whom a reader looks for. A field without a value takes everybody.
#[derive(Debug, Clone, Default)]
pub(crate) struct Wanted {
    pub(crate) topic: Option<Topic>,
    pub(crate) language: Option<String>,
    /// Also finds who looks for both.
    pub(crate) work: Option<DirectoryWork>,
    pub(crate) band: Option<FollowerBand>,
}

/// Somebody in the list, and where they stand in it today.
#[derive(Debug, Clone)]
pub(crate) struct Listed {
    pub(crate) account: AccountId,
    pub(crate) words: DirectoryWords,
    pub(crate) band: FollowerBand,
    place: [u8; 16],
}

/// Up to `limit` entries after `after`, in the order of `day`, which is the
/// same for every reader. Without people who take requests from nobody.
async fn batch(
    conn: &mut PgConnection,
    wanted: &Wanted,
    day: OffsetDateTime,
    after: Option<[u8; 16]>,
    limit: i64,
) -> Result<Vec<Listed>, Failure> {
    type Found = ([u8; 16], Vec<String>, Vec<String>, i16, i16, [u8; 16]);
    let rows: Vec<Found> = sqlx::query_as(
        "SELECT d.account, d.topics, d.languages, d.work, d.band, p.place
         FROM collaborations.directory d CROSS JOIN collaborations.directory_key k
         CROSS JOIN LATERAL (SELECT substring(
             sha256(uuid_send(k.key) || int8send($1) || d.account) FOR 16)) p (place)
         WHERE ($2::text IS NULL OR $2 = ANY(d.topics))
           AND ($3::text IS NULL OR $3 = ANY(d.languages))
           AND ($4::smallint IS NULL OR d.work IN ($4, 3))
           AND ($5::smallint IS NULL OR d.band = $5)
           AND ($6::bytea IS NULL OR p.place > $6)
           AND NOT EXISTS (SELECT 1 FROM collaborations.sides s
                           WHERE s.account = d.account AND s.requests_from = $7)
         ORDER BY p.place LIMIT $8",
    )
    .bind(day.unix_timestamp())
    .bind(wanted.topic.map(Topic::as_str))
    .bind(&wanted.language)
    .bind(wanted.work.map(DirectoryWork::stored))
    .bind(wanted.band.map(band_to_db).transpose()?)
    .bind(after.map(|place| place.to_vec()))
    .bind(RequestsFrom::Nobody.stored())
    .bind(limit)
    .fetch_all(conn)
    .await?;
    let listed = |(account, topics, languages, work, band, place): Found| {
        let (words, band) = from_row((topics, languages, work, band))?;
        Ok(Listed {
            account: AccountId::from_bytes(account),
            words,
            band,
            place,
        })
    };
    rows.into_iter().map(listed).collect()
}

/// One page of the directory for the caller, in the order of today, or of the
/// day of `after`. Leaves out whom the caller blocks or is blocked by, who is
/// deleted, closed or suspended, and whose profile nobody is shown. Reads on
/// until the page is full, as the lists of requests do. Also answers whom of the
/// page the caller may send a request.
pub(crate) async fn page(
    state: &AppState,
    signed: &SignedRequest,
    wanted: &Wanted,
    after: Option<Position>,
    limit: usize,
) -> Result<(Page<Listed>, Vec<AccountId>), Failure> {
    let others = Others::of(state)?;
    let profiles = state
        .published_profiles()
        .ok_or(Failure::Internal("the app has no published profiles"))?;
    let (mut tx, caller) = reading(state, signed).await?;
    let today: OffsetDateTime = sqlx::query_scalar("SELECT date_trunc('day', now(), 'UTC')")
        .fetch_one(&mut *tx)
        .await?;
    // Whoever reads on past midnight stays in the order they began with.
    let day = after.map_or(today, |(day, _)| day);
    if day != today && day.checked_add(Duration::DAY) != Some(today) {
        return Err(Failure::refuse(
            Code::INVALID_CURSOR,
            "cursor is of an earlier day.",
        ));
    }
    let mut after = after.map(|(_, place)| place);
    let mut size = one_more(limit);
    let mut shown = Vec::new();
    loop {
        let found = batch(&mut tx, wanted, day, after, size).await?;
        let full = i64::try_from(found.len()).is_ok_and(|len| len == size);
        after = found.last().map(|last| last.place);
        let ids: Vec<_> = found.iter().map(|listed| listed.account).collect();
        let barred = others.standing.barred(&mut tx, &ids).await?;
        let blocked = others.blocks.blocked_among(&mut tx, &caller, &ids).await?;
        let public = profiles.shown_among(&mut tx, &ids).await?;
        shown.extend(found.into_iter().filter(|Listed { account, .. }| {
            public.contains(account) && !barred.contains(account) && !blocked.contains(account)
        }));
        if shown.len() > limit || !full {
            break;
        }
        size = size.saturating_mul(2).min(MAX_BATCH);
    }
    let page = Page::new(shown, limit, CURSOR, |listed| (day, listed.place));
    // The hub shows every one of them, and all are people.
    let people = page.items.iter().map(|p| (p.account, Standing::Active));
    let people: Vec<_> = people.collect();
    let sender = Sender::new(signed, caller);
    let reachable = may_send_among(&mut tx, state, &sender, &people).await?;
    Ok((page, reachable))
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
