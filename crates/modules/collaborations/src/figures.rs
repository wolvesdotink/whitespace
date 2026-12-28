//! The figures of a request and of a part. The hub takes them once, and nothing
//! changes them afterwards: those that a sender attaches in the transaction that
//! stores the request, and those of a part when its terms say so or its author
//! shares them.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::ToSchema;
use ws_core::{AppState, KeyDirectory, SignedRequest, begin_write, hex};
use ws_protocol::figures::FiguresRecord;
use ws_protocol::terms::Terms;
use ws_protocol::{AccountId, ContentId, UnixTime};

use crate::drafts::{DAY, Draft, PartKey, draft_not_found, keys, read_id, stamp};
use crate::error::{Code, Failure};
use crate::store::Others;
use crate::terms::{Party, account_of, held, read_side};

/// The most posts whose figures go with one request.
const POSTS_MAX: usize = 3;

/// Which figures the caller attaches to a request.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct RequestFiguresInput {
    /// Whether to attach how many accounts follow the caller.
    #[serde(default)]
    pub followers: bool,
    /// Up to 3 posts of the caller that everyone reads, each once. How often
    /// each was liked and viewed goes with the request.
    #[serde(default)]
    pub post_ids: Vec<String>,
}

/// The figures of the side that sent the request, as they were when it did. The
/// hub wrote them.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RequestFigures {
    /// How many accounts followed it. Absent if it did not attach that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub followers: Option<u64>,
    /// The posts it chose, in its order.
    pub posts: Vec<PostFigures>,
}

/// How often one post was liked and viewed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PostFigures {
    /// The post, 66 lowercase hex digits. Its author may have deleted it since.
    pub post_id: String,
    /// How many accounts liked it.
    pub likes: u64,
    /// How often it was viewed.
    pub views: u64,
}

/// What a sender chose, checked for its form.
pub(crate) struct Chosen {
    followers: bool,
    posts: Vec<ContentId>,
}

impl RequestFiguresInput {
    /// The choice, or `None` if it holds nothing.
    pub(crate) fn chosen(&self) -> Result<Option<Chosen>, Failure> {
        let malformed = || {
            Failure::refuse(
                Code::Malformed,
                "post_ids holds up to 3 post ids of 66 lowercase hex digits, each once.",
            )
        };
        if self.post_ids.len() > POSTS_MAX {
            return Err(malformed());
        }
        let mut posts = Vec::new();
        for id in &self.post_ids {
            let post = ContentId::from_text(id).map_err(|_| malformed())?;
            if posts.contains(&post) {
                return Err(malformed());
            }
            posts.push(post);
        }
        let followers = self.followers;
        Ok((followers || !posts.is_empty()).then_some(Chosen { followers, posts }))
    }
}

/// The figures of `sender` that it chose, as they are now.
pub(crate) async fn take(
    state: &AppState,
    conn: &mut PgConnection,
    sender: &AccountId,
    chosen: &Chosen,
) -> Result<RequestFigures, Failure> {
    let graph = Others::of(state)?.graph;
    let published = state.published_posts().ok_or(NO_POSTS)?;
    let ids = &chosen.posts;
    let followers = if chosen.followers {
        Some(graph.follower_count(conn, sender).await?)
    } else {
        None
    };
    let accounts = published.post_accounts(conn, ids, None).await?;
    let of_caller = ids.iter().all(|post| accounts.contains(&(*post, *sender)));
    let posts = now_of(state, conn, sender, ids).await?;
    if !of_caller || posts.len() < ids.len() {
        return Err(Failure::refuse(
            Code::PostNotFound,
            "One of post_ids is no post of the caller that everyone reads.",
        ));
    }
    Ok(RequestFigures { followers, posts })
}

const NO_POSTS: Failure = Failure::Internal("the app has no published posts");

/// The likes and views of `posts` of `author` now, in their order, without the
/// posts that are deleted or withheld.
async fn now_of(
    state: &AppState,
    conn: &mut PgConnection,
    author: &AccountId,
    posts: &[ContentId],
) -> Result<Vec<PostFigures>, Failure> {
    let published = state.published_posts().ok_or(NO_POSTS)?;
    let graph = Others::of(state)?.graph;
    let likes = graph.like_totals(conn, author, posts).await?;
    let views = published.post_views(conn, author, posts).await?;
    let of = |numbers: &[(ContentId, u64)], post| {
        let mut numbers = numbers.iter();
        numbers.find_map(|(id, number)| (id == post).then_some(*number))
    };
    let figures = posts.iter().filter_map(|post| {
        Some(PostFigures {
            post_id: post.to_text(),
            // A post that nobody liked has no number.
            likes: of(&likes, post).unwrap_or_default(),
            views: of(&views, post)?,
        })
    });
    Ok(figures.collect())
}

/// For how many days after a part went live the worker looks whether it can take
/// its figures: its terms share them, and its post is there.
const LOOK_FOR: u64 = 60;
/// How many parts one round of the task reads at once.
const BATCH: i64 = 100;

/// The likes and views of a part, as the hub took them.
#[derive(Debug, Clone, Copy, Serialize)]
pub(crate) struct Figures {
    /// When, in seconds since the Unix epoch. The export has it beside these as
    /// `figures_at`.
    #[serde(skip)]
    pub(crate) taken_at: u64,
    likes: u64,
    views: u64,
}

impl Figures {
    /// The figures of the array of the three columns.
    pub(crate) fn from_row(row: [i64; 3]) -> Result<Self, Failure> {
        let read = |stored| {
            u64::try_from(stored).map_err(|_| Failure::Internal("a stored number is negative"))
        };
        let [taken_at, likes, views] = row;
        Ok(Self {
            taken_at: read(taken_at)?,
            likes: read(likes)?,
            views: read(views)?,
        })
    }
}

/// Adds to the drafts of the parts of `terms` what their readers get of the
/// figures: when the hub takes them, if `terms` share them, and the record.
pub(crate) async fn fill(
    state: &AppState,
    conn: &mut PgConnection,
    terms: &Terms,
    drafts: &mut HashMap<PartKey, Vec<Draft>>,
) -> Result<(), Failure> {
    let fields = terms.fields();
    for (key, part) in keys(terms).into_iter().zip(&fields.parts) {
        let author = account_of(&fields.sides, part.by);
        for draft in drafts.get_mut(&key).into_iter().flatten() {
            draft.figures_due = draft.figures_due.filter(|_| fields.shares_figures);
            if let Some(figures) = &draft.figures {
                draft.record = signed(state, conn, (draft.id, author), figures).await?;
            }
        }
    }
    Ok(())
}

/// `figures` of a draft of an account in a record that the hub signs now. Every
/// read gets a signature of the key of the day, so nothing has to be signed again
/// when that key changes. `None` while the key may not sign: the two sides read
/// their parts without it.
async fn signed(
    state: &AppState,
    conn: &mut PgConnection,
    (draft, account): (ContentId, AccountId),
    figures: &Figures,
) -> Result<Option<Vec<u8>>, Failure> {
    let signer = state
        .figures_signer()
        .ok_or(Failure::Internal("the app signs no figures"))?;
    let now = clock(state)?.peek_hub_clock(conn).await?;
    if let Err(why) = signer.check_signing(now) {
        tracing::error!(why, "collaborations: the hub media key cannot sign");
        return Ok(None);
    }
    let numbers = (figures.likes, figures.views);
    let taken_at = UnixTime::from_secs(figures.taken_at);
    let record = FiguresRecord::new(draft, account, numbers, taken_at);
    let record = signer.sign_figures(&record);
    let record = record.map_err(|_| Failure::Internal("signing figures failed"))?;
    Ok(Some(record.as_bytes().to_vec()))
}

fn clock(state: &AppState) -> Result<&dyn KeyDirectory, Failure> {
    state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))
}

/// Whether `terms` share the figures of the part `key`.
fn shares(terms: Option<(u32, Terms)>, key: &PartKey) -> bool {
    terms.is_some_and(|(_, terms)| terms.fields().shares_figures && keys(&terms).contains(key))
}

/// Writes the likes and views that `draft` of `author` has now, unless its part
/// has figures already. Returns false if the post is deleted or withheld.
async fn write(
    state: &AppState,
    conn: &mut PgConnection,
    author: &AccountId,
    draft: &ContentId,
) -> Result<bool, Failure> {
    let draft = std::slice::from_ref(draft);
    let figures = now_of(state, conn, author, draft).await?.pop();
    let (Some(figures), [draft]) = (figures, draft) else {
        return Ok(false);
    };
    let clock = clock(state)?;
    let now = clock.peek_hub_clock(conn).await?;
    store(conn, draft, (figures.likes, figures.views), now).await?;
    clock.hub_clock_at_least(conn, now).await?;
    Ok(true)
}

/// Writes the likes and views of `draft`, taken `now`, unless its part has
/// figures already.
async fn store(
    conn: &mut PgConnection,
    draft: &ContentId,
    (likes, views): (u64, u64),
    now: UnixTime,
) -> Result<(), Failure> {
    let stored = |number| {
        i64::try_from(number).map_err(|_| Failure::Internal("a number of figures is too large"))
    };
    sqlx::query(
        "UPDATE collaborations.drafts
         SET figures_due = NULL, figures_at = $2, likes = $3, views = $4
         WHERE content_id = $1 AND figures_at IS NULL",
    )
    .bind(&draft.to_bytes()[..])
    .bind(stamp(now)?)
    .bind(stored(likes)?)
    .bind(stored(views)?)
    .execute(conn)
    .await?;
    Ok(())
}

/// The story of a part and its draft, their request, its two sides, the one that
/// delivered it, and its part.
type Ran = (
    Vec<u8>,
    Vec<u8>,
    [u8; 16],
    [u8; 16],
    [u8; 16],
    i16,
    [u8; 32],
    i16,
);

/// [`ws_core::CollaborationDrafts::stories_ended`]. The terms that hold now
/// decide, and no later ones, since the hub has no number any more. It waits for
/// no request: a publication holds one while it waits for the clock, which the
/// caller has.
pub(crate) async fn take_last(
    state: &AppState,
    conn: &mut PgConnection,
    ended: &[(ContentId, Option<u64>)],
    now: UnixTime,
) -> Result<(), Failure> {
    let stories = ended.iter().map(|(story, _)| story.to_bytes().to_vec());
    let parts: Vec<Ran> = sqlx::query_as(
        "SELECT d.story_id, d.content_id, r.id, r.sender, r.recipient, d.side, d.part, d.nth
         FROM collaborations.drafts d JOIN collaborations.requests r ON r.id = d.request
         WHERE d.story_id = ANY($1) ORDER BY d.content_id FOR UPDATE OF d",
    )
    .bind(stories.collect::<Vec<_>>())
    .fetch_all(&mut *conn)
    .await?;
    for (story, draft, request, first, second, side, words, nth) in parts {
        sqlx::query(
            "UPDATE collaborations.drafts SET story_id = NULL, figures_due = NULL
             WHERE content_id = $1",
        )
        .bind(&draft)
        .execute(&mut *conn)
        .await?;
        let story = read_id(&story)?;
        let views = ended.iter().find(|(id, _)| *id == story);
        let Some(views) = views.and_then(|(_, views)| *views) else {
            continue;
        };
        if !shares(held(conn, &request).await?, &PartKey { words, nth }) {
            continue;
        }
        let sides = [first, second].map(AccountId::from_bytes);
        let author = account_of(&sides, read_side(side)?);
        let graph = Others::of(state)?.graph;
        let likes = graph.like_totals(conn, &author, &[story]).await?;
        // A story that nobody liked has no number.
        let likes = likes.first().map_or(0, |(_, likes)| *likes);
        store(conn, &read_id(&draft)?, (likes, views), now).await?;
    }
    Ok(())
}

/// The side that delivered `draft`, which is live, shares its figures with the
/// other side. While the terms share them anyway, the hub takes them at its time
/// and not at the best one.
pub(crate) async fn share(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
    draft: &ContentId,
) -> Result<(), Failure> {
    let tx = begin_write(state.pool()).await?;
    let mut party = Party::on(tx, state, signed, request).await?;
    let row: Option<([u8; 32], i16, bool, bool)> = sqlx::query_as(
        "SELECT part, nth, figures_due IS NOT NULL, figures_at IS NOT NULL
         FROM collaborations.drafts
         WHERE content_id = $1 AND request = $2 AND side = $3 AND live_at IS NOT NULL AND kind = 1",
    )
    .bind(&draft.to_bytes()[..])
    .bind(&request[..])
    .bind(i16::from(party.side.code()))
    .fetch_optional(&mut *party.tx)
    .await?;
    let (words, nth, due, taken) = row.ok_or_else(draft_not_found)?;
    if taken {
        return Ok(());
    }
    if due && shares(party.held().await?, &PartKey { words, nth }) {
        return Err(Failure::refuse(
            Code::FiguresAgreed,
            "The terms share the figures of this part. The hub takes them on the day it names.",
        ));
    }
    let author = party.account();
    if !write(state, &mut party.tx, &author, draft).await? {
        return Err(Failure::refuse(
            Code::PostNotFound,
            "The post of this part is deleted, or a moderator withholds it.",
        ));
    }
    party.tx.commit().await?;
    Ok(())
}

/// One round of the task: the figures of the posts that are due. One that fails
/// keeps no other one waiting: the round goes on, and fails at its end.
pub(crate) async fn take_due(state: &AppState) -> Result<(), Failure> {
    let pool = state.pool();
    let clock = clock(state)?;
    let mut failed = Ok(());
    let mut after = None;
    loop {
        let now = stamp(clock.peek_hub_clock(&mut *pool.acquire().await?).await?)?;
        let due: Vec<(i64, Vec<u8>)> = sqlx::query_as(
            "SELECT figures_due, content_id FROM collaborations.drafts
             WHERE figures_due <= $1 AND kind = 1
               AND ($2::bigint IS NULL OR (figures_due, content_id) > ($2, $3))
             ORDER BY figures_due, content_id LIMIT $4",
        )
        .bind(now)
        .bind(after.as_ref().map(|(at, _)| *at))
        .bind(after.as_ref().map(|(_, id): &(i64, Vec<u8>)| &id[..]))
        .bind(BATCH)
        .fetch_all(pool)
        .await?;
        let Some(last) = due.last() else {
            return failed;
        };
        after = Some(last.clone());
        for (_, draft) in due {
            let looked = look_at(state, clock, &draft).await;
            if looked.is_err() {
                let draft = hex(&draft);
                tracing::warn!(draft, "collaborations: taking figures failed");
                failed = looked;
            }
        }
    }
}

/// The request of a draft, its two sides, the one that delivered it, its part
/// and when it went live.
type Live = ([u8; 16], [u8; 16], [u8; 16], i16, [u8; 32], i16, i64);

/// Takes the figures of `draft` if the terms that hold share them and its post
/// is there. Otherwise it looks again a day later: a moderator may put the post
/// back, and the sides may agree on it still.
async fn look_at(state: &AppState, clock: &dyn KeyDirectory, draft: &[u8]) -> Result<(), Failure> {
    let mut tx = begin_write(state.pool()).await?;
    let live: Option<Live> = sqlx::query_as(
        "SELECT r.id, r.sender, r.recipient, d.side, d.part, d.nth, d.live_at
         FROM collaborations.requests r JOIN collaborations.drafts d ON d.request = r.id
         WHERE d.content_id = $1 AND d.live_at IS NOT NULL FOR NO KEY UPDATE OF r",
    )
    .bind(draft)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((request, first, second, side, words, nth, live_at)) = live else {
        return Ok(());
    };
    let sides = [first, second].map(AccountId::from_bytes);
    let author = account_of(&sides, read_side(side)?);
    let shared = shares(held(&mut tx, &request).await?, &PartKey { words, nth });
    if !shared || !write(state, &mut tx, &author, &read_id(draft)?).await? {
        let now = clock.peek_hub_clock(&mut tx).await?;
        let until = stamp(UnixTime::from_secs(LOOK_FOR * DAY))?.saturating_add(live_at);
        let next = stamp(now.saturating_add(DAY))?;
        sqlx::query(
            "UPDATE collaborations.drafts SET figures_due = $2
             WHERE content_id = $1 AND figures_due IS NOT NULL",
        )
        .bind(draft)
        .bind((next < until).then_some(next))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
