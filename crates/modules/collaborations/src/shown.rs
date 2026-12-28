//! Whether everybody can still read what a paid draft became, while its money can
//! go either way.

use sqlx::{PgConnection, Postgres, Transaction};
use ws_core::{AppState, CollaborationChange, PageStanding, PartStage, begin_write, hex};
use ws_protocol::ContentId;
use ws_protocol::terms::PartKind;

use crate::drafts::{DAY, PartKey, read_id, stamp};
use crate::error::Failure;
use crate::prices;
use crate::store::{Others, tell};

/// How many parts one query names.
const BATCH: i64 = 100;

/// One round of the task. A part that fails keeps no other one waiting: the
/// round goes on, and fails at its end.
pub(crate) async fn watch(state: &AppState) -> Result<(), Failure> {
    let mut after = Vec::new();
    let mut failed = Ok(());
    loop {
        let shown: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT content_id FROM collaborations.drafts
             WHERE is_watched AND content_id > $1 ORDER BY content_id LIMIT $2",
        )
        .bind(&after)
        .bind(BATCH)
        .fetch_all(state.pool())
        .await?;
        let Some(last) = shown.last() else {
            return failed;
        };
        after.clone_from(last);
        for draft in shown {
            let looked = look_at(state, &draft).await;
            if looked.is_err() {
                let draft = hex(&draft);
                tracing::warn!(draft, "collaborations: looking at a live part failed");
                failed = looked;
            }
        }
    }
}

/// The request, the part, its kind, the story that shows it, and when it went
/// live.
type ShownRow = ([u8; 16], [u8; 32], i16, i16, Option<Vec<u8>>, i64);

/// Lets the seven days of a part begin once everybody can read what the hub
/// withheld as it was published, and gives its money back once nobody can bring
/// it back. Notes when what was public went, and tells the
/// side that paid. One withheld from the start is gone since then
/// ([`go_live`](crate::parts::go_live)), so nobody hears of it. It asks how things
/// are now, so it does not matter what happened in between.
async fn look_at(state: &AppState, draft: &[u8]) -> Result<(), Failure> {
    let mut tx = begin_write(state.pool()).await?;
    let row: Option<ShownRow> = sqlx::query_as(
        "SELECT request, part, nth, kind, story_id, live_at FROM collaborations.drafts
         WHERE content_id = $1 AND is_watched",
    )
    .bind(draft)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((request, words, nth, kind, story, live_at)) = row else {
        return Ok(());
    };
    let is_story = kind == i16::from(PartKind::Story.code());
    // A post has the id of its draft. No story that everybody can read has it, and
    // none that ended is read.
    let shown_as = read_id(story.as_deref().unwrap_or(draft))?;
    let is_public = is_public(state, &mut tx, is_story, &shown_as).await?;
    sqlx::query("SELECT 1 FROM collaborations.requests WHERE id = $1 FOR NO KEY UPDATE")
        .bind(&request[..])
        .execute(&mut *tx)
        .await?;
    // The request keeps every other change of these columns out. The end of a story
    // locks its draft while it has the clock, so nothing here waits with that lock.
    let gone: Option<Option<i64>> = sqlx::query_scalar(
        "SELECT gone_at FROM collaborations.drafts
         WHERE content_id = $1 AND is_watched",
    )
    .bind(draft)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(gone) = gone else {
        return Ok(());
    };
    let part = PartKey { words, nth };
    let key = part.of_money();
    let paid = prices::paid(state, &mut tx, &request).await?.remove(&key);
    let paid = paid.filter(|paid| !matches!(paid.stage, PartStage::Done | PartStage::Back));
    let Some(paid) = paid else {
        sqlx::query("UPDATE collaborations.drafts SET is_watched = false WHERE content_id = $1")
            .bind(draft)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(());
    };
    let directory = state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))?;
    // After the look at the story, whose end counts by the same clock.
    let now = directory.peek_hub_clock(&mut tx).await?;
    if paid.stage == PartStage::Waits && is_public {
        // Not while the bank asks for the money. Then the next round does.
        let money = prices::money(state)?;
        money
            .move_to(&mut tx, &request, &key, PartStage::Live, Some(now))
            .await?;
    }
    if !is_public && gone == Some(live_at) {
        let cases = state.content_cases();
        let cases = cases.ok_or(Failure::Internal("the app has no cases"))?;
        if cases.removed_for_good(&mut tx, &shown_as).await? {
            prices::give_back(state, &mut tx, &request, &[part]).await?;
        }
    }
    let now = stamp(now)?;
    if is_public != gone.is_none() && !has_ended(kind, live_at, now) {
        // The time of the publication says that nobody could read it from the start.
        let gone_at = now.max(live_at.saturating_add(1));
        sqlx::query("UPDATE collaborations.drafts SET gone_at = $2 WHERE content_id = $1")
            .bind(draft)
            .bind((!is_public).then_some(gone_at))
            .execute(&mut *tx)
            .await?;
        if let Some(payer) = paid.payer.filter(|_| !is_public) {
            tell(&mut tx, &request, &payer, CollaborationChange::PartGone).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// A draft of a deleted account: its request, the part and its kind, and when it
/// went live if [`look_at`] would still look at it and did not find it gone.
pub(crate) type Erased = ([u8; 16], [u8; 32], i16, i16, Option<i64>);

/// Tells the sides that paid for `drafts` that what was public is gone. With the
/// drafts goes what [`look_at`] would have told them by, but not their time to
/// object.
pub(crate) async fn tell_of_erased(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    drafts: Vec<Erased>,
) -> Result<(), Failure> {
    for (request, words, nth, kind, live_at) in drafts {
        let Some(live_at) = live_at else { continue };
        let key = PartKey { words, nth }.of_money();
        let paid = prices::paid(state, tx, &request).await?.remove(&key);
        let paid = paid.filter(|paid| paid.stage == PartStage::Live);
        let Some(payer) = paid.and_then(|paid| paid.payer) else {
            continue;
        };
        let directory = state
            .key_directory()
            .ok_or(Failure::Internal("the app has no key directory"))?;
        if !has_ended(kind, live_at, stamp(directory.peek_hub_clock(tx).await?)?) {
            tell(tx, &request, &payer, CollaborationChange::PartGone).await?;
        }
    }
    Ok(())
}

/// Whether what went live at `live_at` is a story whose day is over at `now`.
fn has_ended(kind: i16, live_at: i64, now: i64) -> bool {
    kind == i16::from(PartKind::Story.code()) && now.saturating_sub(live_at) >= DAY.cast_signed()
}

/// Whether everybody can read the post or the story `id`: it is there, a moderator
/// did not close the account of its author, and the page of an organisation is
/// public. The post or story neither goes nor comes back before the transaction
/// ends.
async fn is_public(
    state: &AppState,
    conn: &mut PgConnection,
    is_story: bool,
    id: &ContentId,
) -> Result<bool, Failure> {
    let author = if is_story {
        let stories = state.published_stories();
        let stories = stories.ok_or(Failure::Internal("the app has no stories"))?;
        let story = stories.lock_live(conn, id).await?;
        let story = story.filter(|story| story.project.is_none());
        story.map(|story| story.author)
    } else {
        let posts = state.published_posts();
        let posts = posts.ok_or(Failure::Internal("the app has no posts"))?;
        posts.lock_post(conn, id, None).await?
    };
    let Some(author) = author else {
        return Ok(false);
    };
    let standing = Others::of(state)?.standing;
    if !standing.hidden(conn, &[author]).await?.is_empty() {
        return Ok(false);
    }
    // The posts module asks this for its posts, and the stories module does not.
    for pages in state.pages() {
        let known = pages.known(conn, &[author]).await?;
        if known.iter().any(|(_, page)| *page != PageStanding::Shown) {
            return Ok(false);
        }
    }
    Ok(true)
}
