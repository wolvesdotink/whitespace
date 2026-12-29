//! What people read: their own comments, and the pages of a post.

use sqlx::{PgConnection, PgPool};
use ws_core::{
    AccountStanding, ContentCases, HubDirectory, KeyDirectory, Pages, PublishedPosts, Reader,
    read_as_member,
};
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime};

use super::{
    Commenters, Own, OwnRow, State, account_deleted, begin_read, comment_not_found, commenters,
    own, own_of,
};
use crate::error::Failure;
use crate::text;

/// A published comment a viewer may verify: its envelope and record, and
/// the keys a viewer needs directory answers for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shown {
    pub(crate) comment_id: ContentId,
    pub(crate) account: AccountId,
    pub(crate) envelope: Vec<u8>,
    pub(crate) record: Vec<u8>,
    pub(crate) signer_key_id: KeyId,
    pub(crate) media_key_id: KeyId,
    pub(crate) received_at: UnixTime,
    pub(crate) published_at: UnixTime,
    pub(crate) position: u64,
    /// It was sent while the post stood in a private project, whose members
    /// alone read it.
    pub(crate) members_only: bool,
}

/// One page of the published comments of a post.
#[derive(Debug, Clone, Default)]
pub(crate) struct Page {
    pub(crate) comments: Vec<Shown>,
    /// The first comment after the page that the hub may serve, if the
    /// list goes on.
    pub(crate) following: Option<Shown>,
    /// The position after which the next page goes on, if the list does.
    pub(crate) next: Option<u64>,
    /// The comment the post's author pinned, on the first page of the
    /// published ones, wherever it stands in the list.
    pub(crate) pinned: Option<Shown>,
    /// Whose new comments the post takes, with its published ones.
    pub(crate) commenters: Commenters,
}

impl Page {
    /// Every comment the answer holds.
    pub(crate) fn sent(&self) -> impl Iterator<Item = &Shown> {
        self.comments.iter().chain(&self.pinned)
    }
}

/// The comment `id` of `account` as its writer sees it, in any state but
/// deleted and withheld.
pub(crate) async fn read_own(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: &AccountId,
    id: &ContentId,
) -> Result<Own, Failure> {
    let mut tx = begin_read(pool).await?;
    if !standing
        .deleted(&mut tx, std::slice::from_ref(account))
        .await?
        .is_empty()
    {
        return Err(account_deleted());
    }
    let found = own_of(&mut tx, account, id).await?;
    tx.commit().await?;
    found
        .filter(|own| own.state != State::Withheld)
        .ok_or_else(comment_not_found)
}

/// What a withheld comment was before the decision of a case withheld it.
pub(crate) struct Before {
    pub(crate) case_id: [u8; 16],
    state: State,
    record: Option<Vec<u8>>,
}

impl Before {
    /// The withheld comment `own` in the state it had.
    pub(crate) fn of(self, own: Own) -> Own {
        Own {
            state: self.state,
            record: self.record.filter(|_| self.state == State::Published),
            ..own
        }
    }
}

/// What the comment `id` was before a decision withheld it, if one does and its
/// writer or its post did not delete it.
pub(crate) async fn before_withheld(
    conn: &mut PgConnection,
    id: &ContentId,
) -> Result<Option<Before>, Failure> {
    let row: Option<(Vec<u8>, Option<bool>, _)> = sqlx::query_as(
        "SELECT withheld_by, withheld_hidden, record FROM comments.comments
         WHERE comment_id = $1 AND withheld_by IS NOT NULL AND kept_as IS NULL",
    )
    .bind(&id.to_bytes()[..])
    .fetch_optional(conn)
    .await?;
    row.map(|(case_id, hidden, record)| {
        Ok(Before {
            case_id: <[u8; 16]>::try_from(case_id)
                .map_err(|_| Failure::Internal("a stored case id is not 16 bytes"))?,
            state: match hidden {
                Some(true) => State::Hidden,
                Some(false) | None => State::Published,
            },
            record,
        })
    })
    .transpose()
}

/// The withheld comment `id` of `account`, with the case whose decision
/// withholds it, or `comment_not_found` for any other comment id and while its
/// writer may not know of the case.
pub(crate) async fn read_withheld(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    cases: &dyn ContentCases,
    account: &AccountId,
    id: &ContentId,
) -> Result<(Own, [u8; 16]), Failure> {
    let mut tx = begin_read(pool).await?;
    if !standing
        .deleted(&mut tx, std::slice::from_ref(account))
        .await?
        .is_empty()
    {
        return Err(account_deleted());
    }
    let found = own_of(&mut tx, account, id).await?;
    let case = before_withheld(&mut tx, id).await?.map(|was| was.case_id);
    let told = match case {
        Some(case) => cases.told(&mut tx, case).await?,
        None => false,
    };
    tx.commit().await?;
    match (found, case) {
        (Some(own), Some(case)) if own.state == State::Withheld && told => Ok((own, case)),
        _ => Err(comment_not_found()),
    }
}

/// A place in the writer's list: the receipt time and the comment id of
/// the last comment a page served.
pub(crate) type MinePlace = (UnixTime, ContentId);

/// The query of a page of the writer's list, as a literal: the rows for which
/// `$which` holds.
macro_rules! mine_query {
    ($which:literal) => {
        concat!(
            "SELECT ",
            own_columns!(),
            " FROM comments.comments
             WHERE account = $1 AND ",
            $which,
            " AND (received_at, comment_id) < ($2, $3)
             ORDER BY received_at DESC, comment_id DESC
             LIMIT $4"
        )
    };
}

/// One page of the comments of `account` that are not published or
/// deleted, or of all that `device` signed and that are neither deleted nor
/// withheld, newest first, below `before`, with the place of the last one
/// if the list goes on.
pub(crate) async fn mine(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: &AccountId,
    device: Option<KeyId>,
    before: Option<MinePlace>,
    limit: u32,
) -> Result<(Vec<Own>, Option<MinePlace>), Failure> {
    let mut tx = begin_read(pool).await?;
    if !standing
        .deleted(&mut tx, std::slice::from_ref(account))
        .await?
        .is_empty()
    {
        return Err(account_deleted());
    }
    let (at, id) = match before {
        Some((at, id)) => (text::u64_to_db(at.as_secs())?, id.to_bytes().to_vec()),
        // Above every row: no time reaches the largest bigint.
        None => (i64::MAX, vec![0xff; 33]),
    };
    let sql = match device {
        None => mine_query!("state IN ('waiting', 'rephrase', 'held', 'unreviewable', 'hidden')"),
        Some(_) => mine_query!("state NOT IN ('deleted', 'withheld') AND signer_key_id = $5"),
    };
    let mut query = sqlx::query_as(sql)
        .bind(&account.as_bytes()[..])
        .bind(at)
        .bind(id)
        .bind(i64::from(limit).saturating_add(1));
    if let Some(device) = &device {
        query = query.bind(&device.as_bytes()[..]);
    }
    let rows: Vec<OwnRow> = query.fetch_all(&mut *tx).await?;
    tx.commit().await?;
    let mut list = Vec::with_capacity(rows.len());
    for row in rows {
        if let Some(view) = own(row)? {
            list.push(view);
        }
    }
    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let next = if list.len() > take {
        list.truncate(take);
        list.last().map(|last| (last.received_at, last.comment_id))
    } else {
        None
    };
    Ok((list, next))
}

/// The columns of a [`ShownRow`], as a literal.
macro_rules! shown_columns {
    () => {
        "comment_id, account, envelope, record, signer_key_id, media_key_id,
         received_at, published_at, position, project IS NOT NULL"
    };
}

/// The query of one batch of a page of the comments of a post in the
/// state `$state`, as a literal: those for everyone who reads the post, and
/// those for the members of the projects `$4`.
macro_rules! page_query {
    ($state:literal) => {
        concat!(
            "SELECT ",
            shown_columns!(),
            " FROM comments.comments
             WHERE post_id = $1 AND state = '",
            $state,
            "' AND position > $2 AND (project IS NULL OR project = ANY($4))
             ORDER BY position
             LIMIT $3"
        )
    };
}

/// The largest batch a page reads at once.
const MAX_BATCH: i64 = 400;

/// After how many comments a page ends, however few of them it holds.
const MAX_ROWS: i64 = 1000;

type ShownRow = (
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    i64,
    i64,
    i64,
    bool,
);

fn shown(row: ShownRow) -> Result<Shown, Failure> {
    let (
        comment_id,
        account,
        envelope,
        record,
        signer,
        media,
        received_at,
        published_at,
        position,
        members_only,
    ) = row;
    Ok(Shown {
        comment_id: text::id_from_db(&comment_id)?,
        account: text::account_from_db(&account)?,
        envelope,
        record,
        signer_key_id: text::key_id_from_db(&signer)?,
        media_key_id: text::key_id_from_db(&media)?,
        received_at: UnixTime::from_secs(text::u64_from_db(received_at)?),
        published_at: UnixTime::from_secs(text::u64_from_db(published_at)?),
        position: text::u64_from_db(position)?,
        members_only,
    })
}

/// Whether the hub may serve a comment of `account` received at
/// `received_at`, signed by the key whose record is `standing`: the key
/// acts for the account, and no revocation is recorded at or before the
/// receipt time (section 12 of the comments protocol).
pub(crate) fn may_serve(
    standing: Option<(&AccountId, Option<UnixTime>)>,
    account: &AccountId,
    received_at: UnixTime,
) -> bool {
    standing.is_some_and(|(key_account, revoked_at)| {
        key_account == account && revoked_at.is_none_or(|r| r > received_at)
    })
}

/// The comments of `rows` the hub may serve, in their order: the writer
/// is not deleted or closed and does not keep them from `reader`, and its
/// signing key may serve them by [`may_serve`] and is named by no hub key certificate this process loaded.
async fn servable(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    standing: &dyn AccountStanding,
    reader: &Reader,
    mut rows: Vec<Shown>,
) -> Result<Vec<Shown>, Failure> {
    let mut writers: Vec<AccountId> = rows.iter().map(|row| row.account).collect();
    writers.sort_unstable();
    writers.dedup();
    let hidden = standing.hidden(conn, &writers).await?;
    let closed = reader.closed_to(conn, &writers).await?;
    rows.retain(|row| !hidden.contains(&row.account) && !closed.contains(&row.account));
    if rows.is_empty() {
        return Ok(rows);
    }
    let mut signers: Vec<KeyId> = rows.iter().map(|row| row.signer_key_id).collect();
    signers.sort_unstable();
    signers.dedup();
    let standings = directory.device_keys(conn, &signers).await?;
    let hub_keys = hub.certified_hub_keys(&signers);
    let standing_of = |id: &KeyId| {
        standings
            .iter()
            .find(|(key, _)| key == id && !hub_keys.contains(id))
            .map(|(_, record)| (&record.account, record.revoked_at))
    };
    Ok(rows
        .into_iter()
        .filter(|row| {
            may_serve(
                standing_of(&row.signer_key_id),
                &row.account,
                row.received_at,
            )
        })
        .collect())
}

/// The collaborators of a read of published comments.
#[derive(Clone, Copy)]
pub(crate) struct Readers<'a> {
    pub(crate) directory: &'a dyn KeyDirectory,
    pub(crate) hub: &'a dyn HubDirectory,
    pub(crate) posts: &'a dyn PublishedPosts,
    pub(crate) standing: &'a dyn AccountStanding,
    pub(crate) reader: &'a Reader,
    /// The person who signed the request, who reads the posts of their
    /// projects.
    pub(crate) member: Option<&'a AccountId>,
    pub(crate) pages: &'a [&'a dyn Pages],
}

/// Which comments of a post a page lists.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Listed {
    /// The published ones, for everyone who reads the post.
    Published,
    /// The hidden ones, for the post's author, who signed the request.
    HiddenFor(AccountId),
}

/// One page of the comments of `post_id` that `listed` names, oldest
/// first, after the position `after`, or `None` if the hub serves no such
/// post to the reader: it never published it, deleted it, or deleted its
/// account, a moderator closed that, or it is in a project that is not public
/// and that the `member` is not in. For [`Listed::HiddenFor`] also `None` when
/// the post is another account's, and `account_deleted` when the caller is
/// deleted. Fails with `sign_in_required` when the post's author keeps it from
/// the reader. A comment sent while the post stood in a private project is there
/// for a `member` of that project alone.
///
/// A page reads on past comments it may not serve until it holds `limit`
/// comments and the one after them, or the comments end. So an answer
/// with a withheld comment equals the answer with that comment deleted,
/// and a cursor names a comment that the page holds. After [`MAX_ROWS`] comments
/// it ends, so that no request reads them all where thousands may not be
/// served: the page then can be short or empty, and its cursor holds the
/// position it came to.
pub(crate) async fn page(
    pool: &PgPool,
    with: &Readers<'_>,
    post_id: &ContentId,
    listed: Listed,
    after: u64,
    limit: u32,
) -> Result<Option<Page>, Failure> {
    let Readers {
        directory,
        hub,
        posts,
        standing,
        reader,
        member,
        pages,
    } = *with;
    let mut tx = begin_read(pool).await?;
    // The state is a literal in each query, so the planner can use the
    // partial index of published comments.
    let query = match listed {
        Listed::Published => page_query!("published"),
        Listed::HiddenFor(caller) => {
            if !standing
                .deleted(&mut tx, std::slice::from_ref(&caller))
                .await?
                .is_empty()
            {
                return Err(account_deleted());
            }
            page_query!("hidden")
        }
    };
    let accounts = posts
        .post_accounts(&mut tx, std::slice::from_ref(post_id), member)
        .await?;
    let Some((_, author)) = accounts.first() else {
        return Ok(None);
    };
    if matches!(listed, Listed::HiddenFor(caller) if caller != *author) {
        return Ok(None);
    }
    if !standing
        .hidden(&mut tx, std::slice::from_ref(author))
        .await?
        .is_empty()
    {
        return Ok(None);
    }
    if !reader.may_read(&mut tx, author).await? {
        return Err(Failure::SignInRequired);
    }
    let projects: Vec<Vec<u8>> = match member {
        Some(_) => {
            sqlx::query_scalar(
                "SELECT DISTINCT project FROM comments.comments
                 WHERE post_id = $1 AND project IS NOT NULL",
            )
            .bind(&post_id.to_bytes()[..])
            .fetch_all(&mut *tx)
            .await?
        }
        None => Vec::new(),
    };
    let projects = projects.iter().map(|id| text::account_from_db(id));
    let projects: Vec<AccountId> = projects.collect::<Result<_, _>>()?;
    let read_there = read_as_member(pages, &mut tx, member, &projects).await?;
    let read_there: Vec<Vec<u8>> = read_there.iter().map(|id| id.as_bytes().to_vec()).collect();
    let commenters = match listed {
        Listed::Published => commenters(&mut tx, post_id).await?,
        Listed::HiddenFor(_) => Commenters::Everyone,
    };
    let mut pinned: Vec<Shown> = Vec::new();
    if matches!(listed, Listed::Published) && after == 0 {
        let row: Option<ShownRow> = sqlx::query_as(concat!(
            "SELECT ",
            shown_columns!(),
            " FROM comments.comments
             WHERE comment_id = (SELECT comment_id FROM comments.pins WHERE post_id = $1)
               AND (project IS NULL OR project = ANY($2))"
        ))
        .bind(&post_id.to_bytes()[..])
        .bind(&read_there)
        .fetch_optional(&mut *tx)
        .await?;
        let rows = row.map(shown).transpose()?.into_iter().collect();
        pinned = servable(&mut tx, directory, hub, standing, reader, rows).await?;
    }
    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut above = text::u64_to_db(after)?;
    let mut batch = i64::from(limit).saturating_add(1);
    let mut read = 0_i64;
    let mut kept: Vec<Shown> = Vec::with_capacity(take.saturating_add(1));
    let stopped = loop {
        let rows: Vec<ShownRow> = sqlx::query_as(query)
            .bind(&post_id.to_bytes()[..])
            .bind(above)
            .bind(batch)
            .bind(&read_there)
            .fetch_all(&mut *tx)
            .await?;
        read = read.saturating_add(batch);
        let ended = i64::try_from(rows.len()).unwrap_or(i64::MAX) < batch;
        let rows: Vec<Shown> = rows.into_iter().map(shown).collect::<Result<_, _>>()?;
        if let Some(last) = rows.last() {
            above = text::u64_to_db(last.position)?;
        }
        kept.extend(servable(&mut tx, directory, hub, standing, reader, rows).await?);
        if kept.len() > take || ended {
            break None;
        }
        if read >= MAX_ROWS {
            break Some(text::u64_from_db(above)?);
        }
        batch = batch.saturating_mul(2).min(MAX_BATCH);
    };
    tx.commit().await?;
    let following = if kept.len() > take {
        kept.truncate(take.saturating_add(1));
        kept.pop()
    } else {
        None
    };
    let last = following.as_ref().and(kept.last());
    Ok(Some(Page {
        next: last.map(|last| last.position).or(stopped),
        comments: kept,
        following,
        pinned: pinned.pop(),
        commenters,
    }))
}
