//! Which parts are open, and what becomes of a draft that goes live.

use std::collections::HashMap;

use sqlx::{Connection, PgConnection, Postgres, Transaction};
use ws_core::{
    AppState, ContentCases, DraftStanding, GoesLive, LookupError, ManifestReleased, OBJECT_FOR,
    PartLive, PartStage, begin_write, hex, publish,
};
use ws_protocol::limits::STORY_LIFETIME_SECS;
use ws_protocol::story::SignedStory;
use ws_protocol::terms::{PartKind, Side};
use ws_protocol::{AccountId, ContentId, UnixTime};

use crate::answers::Answer;
use crate::drafts::{DAY, PartKey, keys, part_of, read_id, stamp};
use crate::error::Failure;
use crate::moderation::lookup;
use crate::objections::WAITS_FOR;
use crate::prices;
use crate::store::{Others, announce, id, published};
use crate::submitted::Submitted;
use crate::terms::{held, read_side};

/// For how many days after an approval a part stays open when its last day is
/// over: the time to publish what was approved. The app repeats it in `parts.ts`,
/// and in the sentences `collaborations.money.*`.
const DAYS_TO_PUBLISH: u64 = 3;
/// How many days after the last day of its part the hub forgets the post of a
/// draft that did not go live. No answer is outstanding by then.
const FORGET_AFTER: u64 = 60;
/// For how many days after a story ran the hub keeps its approved draft: 7 until
/// the part is done, and then as long as other modules keep what a case needs.
const KEEP_STORIES: u64 = 7 + 184;
/// How many days after a post went live as a part the hub takes its figures, if
/// the terms share them.
const FIGURES_AFTER: u64 = 7;
/// How many drafts one transaction forgets.
const BATCH: i64 = 100;

/// [`ws_core::CollaborationDrafts::lock_draft`].
pub(crate) async fn lock_draft(
    conn: &mut PgConnection,
    draft: &ContentId,
) -> Result<DraftStanding, Failure> {
    let draft = draft.to_bytes();
    let request: Option<([u8; 16], bool)> = sqlx::query_as(
        "SELECT id, removed_by <> '{}' FROM collaborations.requests
         WHERE id = (SELECT request FROM collaborations.drafts WHERE content_id = $1)
         FOR NO KEY UPDATE",
    )
    .bind(&draft[..])
    .fetch_optional(&mut *conn)
    .await?;
    let Some((request, removed)) = request else {
        return Ok(DraftStanding::NoDraft);
    };
    // The newest of its part, read under the lock.
    let approved: Option<([u8; 32], i16, i64)> = sqlx::query_as(
        "SELECT part, nth, submitted_at FROM collaborations.drafts d
         WHERE content_id = $1 AND answer IN ($2, $3) AND NOT EXISTS (
             SELECT 1 FROM collaborations.drafts later
             WHERE later.request = d.request AND later.part = d.part AND later.nth = d.nth
               AND later.number > d.number)",
    )
    .bind(&draft[..])
    .bind(Answer::Approved as i16)
    .bind(Answer::BySilence as i16)
    .fetch_optional(&mut *conn)
    .await?;
    let approved = approved.filter(|_| !removed);
    let Some((words, nth, submitted_at)) = approved else {
        return Ok(DraftStanding::NotApproved);
    };
    let terms = held(conn, &request).await?;
    let agreed = terms.is_some_and(|(_, terms)| keys(&terms).contains(&PartKey { words, nth }));
    Ok(if agreed {
        let received = u64::try_from(submitted_at)
            .map_err(|_| Failure::Internal("a stored time is negative"))?;
        DraftStanding::Approved(UnixTime::from_secs(received))
    } else {
        DraftStanding::NotApproved
    })
}

/// [`ws_core::CollaborationDrafts::lock_story`].
pub(crate) async fn lock_story(
    conn: &mut PgConnection,
    story: &SignedStory,
    mentioned: Option<&AccountId>,
    draft: Option<&ContentId>,
) -> Result<bool, Failure> {
    let Some(draft) = draft else {
        // Only one without media can be both.
        return Ok(lock_draft(conn, &story.content_id()).await? == DraftStanding::NoDraft);
    };
    if !matches!(lock_draft(conn, draft).await?, DraftStanding::Approved(_)) {
        return Ok(false);
    }
    let approved: Option<(i16, Vec<u8>, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT kind, envelope, mention FROM collaborations.drafts
         WHERE content_id = $1 AND envelope IS NOT NULL AND live_at IS NULL",
    )
    .bind(&draft.to_bytes()[..])
    .fetch_optional(conn)
    .await?;
    let Some((kind, envelope, mention)) = approved else {
        return Ok(false);
    };
    let Submitted::Story(approved, opening) =
        Submitted::stored(kind, &envelope, mention.as_deref())?
    else {
        return Ok(false);
    };
    let (Ok(approved), Ok(story)) = (approved.read_stored(), story.read_stored()) else {
        return Ok(false);
    };
    Ok(story.shows_the_same(&approved)
        && opening.map(|opening| opening.account()).as_ref() == mentioned)
}

/// [`ws_core::CollaborationDrafts::draft_goes_live`]. A post names the manifest
/// from now on, so nobody releases it. The draft of a story stays, since the
/// story ends, but not whom it mentions: the mentioned person can take their name
/// out of the story, and only there. The post or the story keeps who paid, since
/// this record goes before it.
/// The hub looks after a part with a price, see [`watch`](crate::shown::watch), and
/// tells the side that paid. It tells of one it withholds alike.
pub(crate) async fn go_live(
    state: &AppState,
    conn: &mut PgConnection,
    draft: &ContentId,
    story: Option<&ContentId>,
    at: UnixTime,
    is_withheld: bool,
) -> Result<GoesLive, Failure> {
    let draft = draft.to_bytes();
    let (request, words, nth): ([u8; 16], [u8; 32], i16) = sqlx::query_as(
        "SELECT request, part, nth FROM collaborations.drafts WHERE content_id = $1",
    )
    .bind(&draft[..])
    .fetch_one(&mut *conn)
    .await?;
    let key = PartKey { words, nth };
    let (_, terms) = held(conn, &request)
        .await?
        .ok_or(Failure::Internal("a part goes live without terms"))?;
    let is_paid = part_of(&terms, &key).is_some_and(|part| part.price.is_some());
    if is_paid && !prices::go_live(state, conn, &request, key, at, is_withheld).await? {
        return Ok(GoesLive::NotPaid);
    }
    // The numbers of a story are final at its end, and gone afterwards.
    let figures_after = match story {
        Some(_) => STORY_LIFETIME_SECS,
        None => FIGURES_AFTER * DAY,
    };
    sqlx::query(
        "UPDATE collaborations.drafts SET live_at = $2, figures_due = $4, story_id = $5,
             envelope = CASE WHEN kind = $3 THEN envelope END,
             manifest_id = CASE WHEN kind = $3 THEN manifest_id END,
             mention = NULL, is_watched = $6, gone_at = CASE WHEN $7 THEN $2 END
         WHERE content_id = $1",
    )
    .bind(&draft[..])
    .bind(stamp(at)?)
    .bind(i16::from(PartKind::Story.code()))
    .bind(stamp(at.saturating_add(figures_after))?)
    .bind(story.map(|story| story.to_bytes().to_vec()))
    .bind(is_paid)
    .bind(is_paid && is_withheld)
    .execute(&mut *conn)
    .await?;
    let payment = terms.fields().payment.filter(|_| is_paid);
    let paid_by = payment.map(|payment| terms.account(payment.payer));
    if let Some(payer) = paid_by {
        let live = PartLive {
            request: hex(&request),
            part: hex(&key.of_money()),
            account: hex(payer.as_bytes()),
            object_until: stamp(at)?.saturating_add(OBJECT_FOR),
        };
        // A part of the caller's transaction, as an event needs one.
        let mut tx = conn.begin().await?;
        announce(&mut tx, &live).await?;
        tx.commit().await?;
    }
    Ok(GoesLive::Live { paid_by })
}

/// For each part of `request` with a draft: whether the newest one is live, and
/// whether it keeps the part open after its last day, because it waits for an
/// answer or was approved in the last days.
pub(crate) async fn newest_drafts(
    conn: &mut PgConnection,
    request: &[u8; 16],
    now: UnixTime,
) -> Result<HashMap<PartKey, (bool, bool)>, Failure> {
    let lately = stamp(now)?.saturating_sub(stamp(UnixTime::from_secs(DAYS_TO_PUBLISH * DAY))?);
    let newest: Vec<([u8; 32], i16, bool, bool)> = sqlx::query_as(
        "SELECT DISTINCT ON (part, nth) part, nth, live_at IS NOT NULL,
                CASE WHEN answer IS NULL THEN envelope IS NOT NULL
                     ELSE answer IN ($2, $3) AND answered_at > $4 END
         FROM collaborations.drafts WHERE request = $1 ORDER BY part, nth, number DESC",
    )
    .bind(&request[..])
    .bind(Answer::Approved as i16)
    .bind(Answer::BySilence as i16)
    .bind(lately)
    .fetch_all(conn)
    .await?;
    let newest = newest.into_iter();
    Ok(newest
        .map(|(words, nth, live, holds)| (PartKey { words, nth }, (live, holds)))
        .collect())
}

/// [`ws_core::CollaborationDrafts::has_open_part`]. A part is open until it is
/// live, its last day is over, or its money went back or is a matter of an
/// objection, and beyond that day while a draft waits, or was approved in the
/// last days. Where the two sides cannot act on the request any more, because of
/// a block, a closed or deleted account or a decision, no part holds anybody in
/// the project.
pub(crate) async fn has_open_part(
    state: &AppState,
    conn: &mut PgConnection,
    project: &[u8; 16],
    account: Option<&AccountId>,
) -> Result<bool, Failure> {
    let request: Option<([u8; 16], [u8; 16], [u8; 16])> = sqlx::query_as(
        "SELECT id, sender, recipient FROM collaborations.requests
         WHERE project = $1 AND removed_by = '{}' AND ($2::bytea IS NULL OR $2 IN (sender, recipient))
         FOR SHARE",
    )
    .bind(&project[..])
    .bind(account.map(id))
    .fetch_optional(&mut *conn)
    .await?;
    let Some((request, sender, recipient)) = request else {
        return Ok(false);
    };
    let sides = [sender, recipient].map(AccountId::from_bytes);
    let [first, second] = &sides;
    let others = Others::of(state)?;
    if !others.standing.hidden(conn, &sides).await?.is_empty()
        || others.blocks.blocked_between(conn, first, second).await?
    {
        return Ok(false);
    }
    let Some((_, terms)) = held(conn, &request).await? else {
        return Ok(false);
    };
    let directory = state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))?;
    let now = directory.peek_hub_clock(conn).await?;
    let newest = newest_drafts(conn, &request, now).await?;
    let stages = prices::stages(state, conn, &request, &terms).await?;
    let today = now.as_secs() / DAY;
    let mut parts = keys(&terms).into_iter().zip(&terms.fields().parts);
    Ok(parts.any(|(key, part)| {
        let (live, holds) = newest.get(&key).copied().unwrap_or_default();
        let paid = stages.get(&key.of_money()).filter(|_| part.price.is_some());
        let is_over = live || paid.is_some_and(|paid| paid.stage != PartStage::Waits);
        !is_over && (holds || prices::last_day(part, paid, now) >= today)
    }))
}

/// Whether a removal of `story`, the one that ran a draft, stands. Then nobody
/// gets the media of the draft.
pub(crate) async fn is_removed(
    conn: &mut PgConnection,
    cases: &dyn ContentCases,
    story: Option<Vec<u8>>,
) -> Result<bool, LookupError> {
    let Some(story) = story else {
        return Ok(false);
    };
    let story = read_id(&story).map_err(lookup)?;
    cases.story_removed(conn, &story).await
}

/// [`ws_core::CollaborationDrafts::story_removal_changed`].
pub(crate) async fn story_removal_changed(
    tx: &mut Transaction<'static, Postgres>,
    story: &ContentId,
) -> Result<bool, Failure> {
    let draft: Option<(Vec<u8>, [u8; 16])> = sqlx::query_as(
        "SELECT d.manifest_id, CASE d.side WHEN 1 THEN r.sender ELSE r.recipient END
         FROM collaborations.drafts d JOIN collaborations.requests r ON r.id = d.request
         WHERE d.story_id = $1 AND d.manifest_id IS NOT NULL",
    )
    .bind(&story.to_bytes()[..])
    .fetch_optional(&mut **tx)
    .await?;
    let Some((manifest, account)) = draft else {
        return Ok(false);
    };
    let event = ManifestReleased {
        manifest_id: read_id(&manifest)?.to_text(),
        account: hex(&account),
    };
    published(publish(tx, &event).await)?;
    Ok(true)
}

/// [`ws_core::CollaborationDrafts::request_removal_changed`].
pub(crate) async fn request_removal_changed(
    tx: &mut Transaction<'static, Postgres>,
    request: &[u8; 16],
) -> Result<(), Failure> {
    let drafts: Vec<(Vec<u8>, [u8; 16])> = sqlx::query_as(
        "SELECT d.manifest_id, CASE d.side WHEN 1 THEN r.sender ELSE r.recipient END
         FROM collaborations.drafts d JOIN collaborations.requests r ON r.id = d.request
         WHERE d.request = $1 AND d.manifest_id IS NOT NULL",
    )
    .bind(&request[..])
    .fetch_all(&mut **tx)
    .await?;
    for (manifest, account) in drafts {
        let event = ManifestReleased {
            manifest_id: read_id(&manifest)?.to_text(),
            account: hex(&account),
        };
        published(publish(tx, &event).await)?;
    }
    Ok(())
}

/// The two sides of a request, the one whose draft it is, and its manifest.
type Forgotten = ([u8; 16], [u8; 16], i16, Option<Vec<u8>>);

/// Forgets the content of old drafts that did not go live and of stories that
/// ran long ago, and releases their manifests. One to which the side that paid
/// objected stays while staff can decide.
pub(crate) async fn forget_old_drafts(state: &AppState) -> Result<(), Failure> {
    let directory = state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))?;
    loop {
        let mut tx = begin_write(state.pool()).await?;
        let now = directory.peek_hub_clock(&mut tx).await?.as_secs();
        let ran = UnixTime::from_secs(now.saturating_sub(KEEP_STORIES * DAY));
        let since = UnixTime::from_secs(now.saturating_sub(WAITS_FOR));
        let today = now / DAY;
        let before = i64::try_from(today.saturating_sub(FORGET_AFTER)).unwrap_or(i64::MAX);
        let forgotten: Vec<Forgotten> = sqlx::query_as(
            "UPDATE collaborations.drafts d SET envelope = NULL, manifest_id = NULL, mention = NULL
             FROM (SELECT content_id, manifest_id FROM collaborations.drafts
                   WHERE envelope IS NOT NULL
                     AND CASE WHEN live_at IS NULL THEN last_day < $1 ELSE live_at <= $3 END
                     AND (answer IS DISTINCT FROM $4 OR NOT EXISTS (
                         SELECT FROM collaborations.objections o
                         WHERE o.request = drafts.request AND decided_at IS NULL
                           AND objected_at > $5))
                   ORDER BY content_id LIMIT $2 FOR UPDATE SKIP LOCKED) old,
                  collaborations.requests r
             WHERE d.content_id = old.content_id AND r.id = d.request
             RETURNING r.sender, r.recipient, d.side, old.manifest_id",
        )
        .bind(before)
        .bind(BATCH)
        .bind(stamp(ran)?)
        .bind(Answer::Objected as i16)
        .bind(stamp(since)?)
        .fetch_all(&mut *tx)
        .await?;
        if forgotten.is_empty() {
            return Ok(());
        }
        for (first, second, side, manifest) in forgotten {
            let Some(manifest) = manifest else {
                continue;
            };
            let account = match read_side(side)? {
                Side::First => first,
                Side::Second => second,
            };
            let event = ManifestReleased {
                manifest_id: read_id(&manifest)?.to_text(),
                account: hex(&account),
            };
            published(publish(&mut tx, &event).await)?;
        }
        tx.commit().await?;
    }
}
