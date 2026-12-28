//! What the other side says to a draft: yes, a wish for changes, or nothing,
//! which is a yes after a reminder.

use ws_core::{
    ActingRole, ActsFor, AppState, CollaborationChange, KeyDirectory, SignedRequest, Standing,
    begin_write, hex,
};
use ws_protocol::terms::Side;
use ws_protocol::{AccountId, ContentId};

use crate::drafts::{DAY, PartKey, keys, stamp};
use crate::error::{Code, Failure};
use crate::store::{Others, tell};
use crate::terms::{Party, changed, held, read_side};

/// An answer as the table stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i16)]
pub(crate) enum Answer {
    /// The other side said yes.
    Approved = 1,
    /// It said nothing until the time was over.
    BySilence = 2,
    /// It asked for changes.
    Changes = 3,
    /// It could ask for no more changes and objected, so staff decide.
    Objected = 4,
}

impl Answer {
    /// The answer with the number `stored`.
    pub(crate) fn from_row(stored: i16) -> Result<Self, Failure> {
        let all = [
            Self::Approved,
            Self::BySilence,
            Self::Changes,
            Self::Objected,
        ];
        let mut all = all.into_iter();
        all.find(|answer| *answer as i16 == stored)
            .ok_or(Failure::Internal("a draft has an unknown answer"))
    }
}

/// How many drafts one round of the task reads at once.
const BATCH: i64 = 100;
/// After how many seconds the task looks again at a draft that waits: after its
/// reminder, or while the other side cannot answer.
const LATER: u64 = 3600;

fn no_longer_waits() -> Failure {
    Failure::refuse(
        Code::DraftChanged,
        "This draft no longer waits for an answer. Read the parts again.",
    )
}

/// The columns of a draft that an answer depends on.
type Row = ([u8; 32], i16, i16, Option<i16>, Option<String>, bool);

/// The other side of the draft `draft` approves it, or with `changes` asks for
/// changes in these words. An answer names the draft, so nobody approves one
/// they have not read. It is final: a repeat finds it, and another one is
/// refused.
pub(crate) async fn answer(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
    draft: &ContentId,
    changes: Option<&str>,
) -> Result<(), Failure> {
    let tx = begin_write(state.pool()).await?;
    let mut party = Party::on(tx, state, signed, request).await?;
    let row: Option<Row> = sqlx::query_as(
        "SELECT part, nth, side, answer, note, envelope IS NULL FROM collaborations.drafts
         WHERE content_id = $1 AND request = $2",
    )
    .bind(&draft.to_bytes()[..])
    .bind(&request[..])
    .fetch_optional(&mut *party.tx)
    .await?;
    let theirs = row.filter(|row| row.2 != i16::from(party.side.code()));
    let (words, nth, _, earlier, note, forgotten) = theirs.ok_or_else(|| {
        Failure::refuse(
            Code::DraftNotFound,
            "The other side submitted no such draft for this request.",
        )
    })?;
    if let Some(earlier) = earlier {
        let same = match Answer::from_row(earlier)? {
            Answer::Approved | Answer::BySilence => changes.is_none(),
            Answer::Changes => changes.is_some() && note.as_deref() == changes,
            Answer::Objected => false,
        };
        return if same { Ok(()) } else { Err(no_longer_waits()) };
    }
    let (_, terms) = party.held().await?.ok_or_else(changed)?;
    let key = PartKey { words, nth };
    if forgotten || !keys(&terms).contains(&key) {
        return Err(no_longer_waits());
    }
    if changes.is_some() {
        let rounds: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM collaborations.drafts
             WHERE request = $1 AND part = $2 AND nth = $3 AND answer = $4",
        )
        .bind(&request[..])
        .bind(&key.words[..])
        .bind(key.nth)
        .bind(Answer::Changes as i16)
        .fetch_one(&mut *party.tx)
        .await?;
        if rounds >= i64::from(terms.fields().change_rounds) {
            return Err(Failure::refuse(
                Code::NoRoundsLeft,
                "The sides agreed on no more rounds of changes for a part.",
            ));
        }
    }
    let (answer, change) = match changes {
        Some(_) => (Answer::Changes, CollaborationChange::ChangesAsked),
        None => (Answer::Approved, CollaborationChange::DraftApproved),
    };
    let now = party.directory.peek_hub_clock(&mut party.tx).await?;
    sqlx::query(
        "UPDATE collaborations.drafts SET answer = $2, answered_at = $3, note = $4
         WHERE content_id = $1",
    )
    .bind(&draft.to_bytes()[..])
    .bind(answer as i16)
    .bind(stamp(now)?)
    .bind(changes)
    .execute(&mut *party.tx)
    .await?;
    let clock = party.directory;
    clock.hub_clock_at_least(&mut party.tx, now).await?;
    party.commit(change).await
}

/// One round of the task: the reminder on the day before the time to answer a
/// draft is over, and the yes after it. A draft that fails keeps no other one
/// waiting: the round goes on, and fails at its end.
pub(crate) async fn answer_for_the_silent(state: &AppState) -> Result<(), Failure> {
    let others = Others::of(state)?;
    let directory = state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))?;
    let pool = state.pool();
    let mut after = None;
    let mut failed = Ok(());
    loop {
        let now = stamp(
            directory
                .peek_hub_clock(&mut *pool.acquire().await?)
                .await?,
        )?;
        let due: Vec<(i64, Vec<u8>, [u8; 16])> = sqlx::query_as(
            "SELECT due_at, content_id, request FROM collaborations.drafts
             WHERE answer IS NULL AND due_at <= $1 AND envelope IS NOT NULL
               AND ($2::bigint IS NULL OR (due_at, content_id) > ($2, $3))
             ORDER BY due_at, content_id LIMIT $4",
        )
        .bind(now)
        .bind(after.as_ref().map(|(at, _)| *at))
        .bind(after.as_ref().map(|(_, id): &(i64, Vec<u8>)| &id[..]))
        .bind(BATCH)
        .fetch_all(pool)
        .await?;
        let Some((at, last, _)) = due.last() else {
            return failed;
        };
        after = Some((*at, last.clone()));
        for (_, draft, request) in due {
            let looked = look_at(state, others, directory, &draft, &request).await;
            if looked.is_err() {
                let draft = hex(&draft);
                tracing::warn!(draft, "collaborations: looking at a draft failed");
                failed = looked;
            }
        }
    }
}

/// Whether `other`, one of the two `sides`, can still answer: neither side is
/// deleted, closed or behind a block, and a person of `other` is not suspended.
/// Locks both accounts and the block, as [`Party::on`] does.
async fn can_answer(
    tx: &mut sqlx::PgConnection,
    others: Others<'_>,
    acts_for: &dyn ActsFor,
    sides: &[AccountId; 2],
    other: &AccountId,
) -> Result<bool, Failure> {
    let standings = others.standing.lock_standing(tx, sides).await?;
    if standings.contains(&Standing::Deleted) {
        return Ok(false);
    }
    let [first, second] = sides;
    let blocked = others.blocks.lock_blocked_between(tx, first, second);
    if blocked.await?.contains(&true) || !others.standing.hidden(tx, sides).await?.is_empty() {
        return Ok(false);
    }
    let mut standings = sides.iter().zip(standings);
    let people = if standings.any(|(side, is)| side == other && is == Standing::Organisation) {
        // Without the lock of its row. A role that ends meanwhile counts here.
        acts_for.holders(tx, other, ActingRole::Admin).await?
    } else {
        vec![*other]
    };
    let barred = others.standing.barred(tx, &people).await?;
    Ok(people.iter().any(|person| !barred.contains(person)))
}

/// Reminds the other side of the draft `draft`, or takes its silence as a yes.
/// A draft that somebody answered meanwhile stays as it is.
///
/// Silence is a yes only after a reminder that was stored while the days ran,
/// a whole day before their end. Without one the days begin again. Whoever
/// cannot answer does not agree: then a reminder that was sent counts for
/// nothing.
async fn look_at(
    state: &AppState,
    others: Others<'_>,
    directory: &dyn KeyDirectory,
    draft: &[u8],
    request: &[u8; 16],
) -> Result<(), Failure> {
    let acts_for = state
        .acts_for()
        .ok_or(Failure::Internal("the app does not know who acts for whom"))?;
    let mut tx = begin_write(state.pool()).await?;
    let sides: Option<([u8; 16], [u8; 16], i16)> = sqlx::query_as(
        "SELECT r.sender, r.recipient, d.side
         FROM collaborations.requests r JOIN collaborations.drafts d ON d.request = r.id
         WHERE r.id = $1 AND d.content_id = $2",
    )
    .bind(&request[..])
    .bind(draft)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((sender, recipient, side)) = sides else {
        return Ok(());
    };
    let sides = [sender, recipient].map(AccountId::from_bytes);
    let [first, second] = sides;
    let (author, other) = match read_side(side)? {
        Side::First => (first, second),
        Side::Second => (second, first),
    };
    let can_answer = can_answer(&mut tx, others, acts_for, &sides, &other).await?;
    let removed: Option<bool> = sqlx::query_scalar(
        "SELECT removed_by <> '{}' FROM collaborations.requests WHERE id = $1 FOR NO KEY UPDATE",
    )
    .bind(&request[..])
    .fetch_optional(&mut *tx)
    .await?;
    let waiting: Option<([u8; 32], i16, i64, bool)> = sqlx::query_as(
        "SELECT part, nth, answer_by, reminded FROM collaborations.drafts
         WHERE content_id = $1 AND answer IS NULL",
    )
    .bind(draft)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((words, nth, answer_by, reminded)) = waiting else {
        return Ok(());
    };
    let terms = held(&mut tx, request).await?.map(|(_, terms)| terms);
    let terms = terms.filter(|terms| keys(terms).contains(&PartKey { words, nth }));
    let days = terms.map(|terms| u64::from(terms.fields().answer_days));
    let days = days.filter(|_| can_answer && removed == Some(false));

    let now = directory.peek_hub_clock(&mut tx).await?;
    let after = |secs: u64| stamp(now.saturating_add(secs));
    let is_over = answer_by <= stamp(now)?;
    // Until when it waits, when the worker looks again, and whether the
    // reminder counts.
    let waits = match days {
        None => Some((answer_by, after(LATER)?, false)),
        Some(_) if is_over && reminded => None,
        Some(days) if is_over => {
            let days = days.saturating_mul(DAY);
            let reminder = after(days.saturating_sub(DAY))?;
            Some((after(days)?, reminder, false))
        }
        Some(_) => {
            let until = if reminded {
                answer_by
            } else {
                answer_by.max(after(DAY)?)
            };
            Some((until, until.min(after(LATER)?), true))
        }
    };
    if let Some((answer_by, due_at, counts)) = waits {
        sqlx::query(
            "UPDATE collaborations.drafts SET answer_by = $2, due_at = $3, reminded = $4
             WHERE content_id = $1",
        )
        .bind(draft)
        .bind(answer_by)
        .bind(due_at)
        .bind(counts)
        .execute(&mut *tx)
        .await?;
        if counts && !reminded {
            tell(&mut tx, request, &other, CollaborationChange::AnswerDue).await?;
        }
    } else {
        sqlx::query(
            "UPDATE collaborations.drafts SET answer = $2, answered_at = $3 WHERE content_id = $1",
        )
        .bind(draft)
        .bind(Answer::BySilence as i16)
        .bind(stamp(now)?)
        .execute(&mut *tx)
        .await?;
        directory.hub_clock_at_least(&mut tx, now).await?;
        let change = CollaborationChange::DraftApproved;
        tell(&mut tx, request, &author, change).await?;
    }
    tx.commit().await?;
    Ok(())
}
