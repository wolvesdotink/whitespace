//! When a removal is told to those it concerns: at once, or later for one of a
//! known picture (`docs/decisions/0010-known-images.md`) and for one that an
//! authority forbids to tell of (`docs/decisions/0009-orders-of-authorities.md`).

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    CommentRemoved, OrganisationRemoved, PictureRemoved, PostRemoved, ProfileRemoved,
    ProjectRemoved, RequestRemoved, StaffAction, StaffCaller, StaffLog, StaffLogEntry,
    StaffResource, StoryRemoved, publish, publish_all,
};
use ws_protocol::AccountId;

use super::cases::COMPLAINT_SECS;
use super::decisions::{Restrictions, decision_of, tell_reporters};
use super::fallen::tell_fallen;
use super::orders::one;
use super::taken_back::tell_taken_back;
use super::unfounded::lift_of_removed;
use super::{Content, Named, PageOf, Which, begin, case_content, db_now, id16, orders};
use crate::error::{Code, Failure};
use crate::{NOTICE_WAITS_SECS, OrderKind, OrderView, hex};

/// The longest silence of an order against terrorist content, and by how much
/// it can be made longer, once: six weeks (article 11(3) of Regulation (EU)
/// 2021/784).
const TERRORIST_SILENCE_SECS: i64 = 42 * 86_400;

/// How far ahead the silence of any other order ends at most, so that somebody
/// asks the authority again.
pub(super) const SILENCE_SECS: i64 = 184 * 86_400;

/// Until when an authority forbids to tell of the case `case_id`, if one does:
/// the latest end of the orders that name its content. One that was over before
/// the decision says nothing of it.
pub(super) async fn silence(
    conn: &mut PgConnection,
    case_id: [u8; 16],
) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT max(o.silent_until)
         FROM moderation.ordered n JOIN moderation.orders o USING (order_id)
         WHERE n.case_id = $1 AND NOT o.not_an_order AND (o.holds OR n.rests IS NOT NULL)
           AND o.silent_until > extract(epoch FROM now())",
    )
    .bind(&case_id[..])
    .fetch_one(conn)
    .await
}

/// Refuses an end `until` of the silence of an order of `kind`, received at
/// `received_at`, that lies later than the law or the hub allows. `running` is
/// the end it has, if somebody makes it longer.
pub(super) fn refuse_silence(
    kind: OrderKind,
    received_at: i64,
    running: Option<i64>,
    until: i64,
    now: i64,
) -> Result<(), Failure> {
    let (latest, detail) = match kind {
        OrderKind::Terrorist => (
            running
                .unwrap_or(received_at)
                .saturating_add(TERRORIST_SILENCE_SECS),
            "Silence about terrorist content ends at most 42 days after the order, and once 42 \
             days later.",
        ),
        OrderKind::Content => (
            now.saturating_add(SILENCE_SECS),
            "Silence ends at most 184 days from now. Ask the authority again before it does.",
        ),
    };
    if until > latest {
        return Err(Failure::invalid_order("/silent_until", detail));
    }
    Ok(())
}

/// Sets the end of the silence of the order `order_id` to `until`, which the
/// authority wrote with `reference`: later, or earlier, and a time that is over
/// ends it now. [`tell_due`] tells everybody then. Refuses it once the silence
/// ended, and for an order without one once that ended, or once a case of it is
/// decided, since that was told.
/// Writes `order_silence` to the staff log unless nothing changes.
pub(crate) async fn set_silence(
    pool: &PgPool,
    log: &dyn StaffLog,
    caller: StaffCaller,
    order_id: [u8; 16],
    (until, reference): (i64, &str),
) -> Result<OrderView, Failure> {
    let mut tx = begin(pool).await?;
    let found: Option<(bool, bool, Option<i64>, bool)> = sqlx::query_as(
        "SELECT not_an_order, ended IS NOT NULL, silent_until, silence_extended
         FROM moderation.orders WHERE order_id = $1 FOR UPDATE",
    )
    .bind(&order_id[..])
    .fetch_optional(&mut *tx)
    .await?;
    let (no_order, ended, running, extended) = found.ok_or(Failure::refuse(
        Code::OrderNotFound,
        "No order has this id.",
    ))?;
    // A decision and the end of the silence hold these rows, in one order with
    // the entry of another order.
    sqlx::query(
        "SELECT FROM moderation.cases
         WHERE case_id IN (SELECT case_id FROM moderation.ordered WHERE order_id = $1)
         ORDER BY case_id FOR NO KEY UPDATE",
    )
    .bind(&order_id[..])
    .execute(&mut *tx)
    .await?;
    let (decided, told): (bool, bool) = sqlx::query_as(
        "SELECT count(*) > 0, coalesce(bool_or(d.silent AND NOT d.silenced), false)
         FROM moderation.ordered n JOIN moderation.decisions d USING (case_id)
         WHERE n.order_id = $1",
    )
    .bind(&order_id[..])
    .fetch_one(&mut *tx)
    .await?;
    let now = db_now(&mut tx).await?;
    let held = one(orders(&mut tx, Which::One(&order_id)).await?)?;
    if running == Some(until) && held.silence_reference.as_deref() == Some(reference) {
        return Ok(held);
    }
    let over = match running {
        Some(end) => told || decided && end <= now,
        None => decided || ended,
    };
    let refused = |detail| Err(Failure::invalid_order("/silent_until", detail));
    if no_order || over {
        return refused("This order keeps nothing silent: it is over, or everybody can be told.");
    }
    if until < now.saturating_sub(86_400) {
        return refused("Silence ends today or later.");
    }
    let longer = running.is_none_or(|end| until > end);
    if longer {
        if extended && held.order.kind == OrderKind::Terrorist {
            return refused("Silence about terrorist content can be made longer once.");
        }
        let received_at = held.order.received_at;
        refuse_silence(held.order.kind, received_at, running, until, now)?;
    }
    sqlx::query(
        "UPDATE moderation.orders
         SET silent_until = $2, silence_reference = $3, silence_extended = $4
         WHERE order_id = $1",
    )
    .bind(&order_id[..])
    .bind(until)
    .bind(reference)
    .bind(extended || longer && running.is_some())
    .execute(&mut *tx)
    .await?;
    let entry = StaffLogEntry {
        action: StaffAction::OrderSilence,
        resource: StaffResource::Order(order_id),
    };
    log.append(&mut tx, caller, entry).await?;
    let view = one(orders(&mut tx, Which::One(&order_id)).await?)?;
    tx.commit().await?;
    Ok(view)
}

/// Lets the author of the removal of the case `case_id` read it, which nobody
/// told them of: for the owner `by`, whom the staff log names, and only one of
/// a known picture, or since the time is over. Its reporters read then what an
/// authority kept from them, and what an earlier decision said of unfounded
/// reports of the content is lifted, unless the removal no longer holds. What the case keeps stays from now on for as long
/// as they can contest it. Changes nothing if they read it already. While an
/// authority forbids it, an owner is refused, and the end of the time does
/// nothing.
pub(crate) async fn tell(
    pool: &PgPool,
    with: &Restrictions<'_>,
    by: Option<(&dyn StaffLog, StaffCaller)>,
    case_id: [u8; 16],
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    // An account deletion took the author off first, or waits for the event.
    sqlx::query("SELECT 1 FROM moderation.cases WHERE case_id = $1 FOR UPDATE")
        .bind(&case_id[..])
        .execute(&mut *tx)
        .await?;
    let decided = decision_of(&mut tx, case_id).await?;
    let known = |matched: Option<bool>| by.is_none() || matched == Some(true);
    let Some(decided) = decided.filter(|decided| known(decided.decision.matched)) else {
        return Err(Failure::refuse(
            Code::CaseNotFound,
            "No removal of a known picture has this case id.",
        ));
    };
    if decided.untold_until.is_none() {
        return Ok(());
    }
    if silence(&mut tx, case_id).await?.is_some() {
        return match by {
            Some(_) => Err(Failure::refuse(
                Code::OrderSilent,
                "An authority forbids to tell the author. The case says until when.",
            )),
            None => Ok(()),
        };
    }
    let (content, _) = case_content(&mut tx, case_id).await?;
    let (silent, told_at, fell): (bool, i64, bool) = sqlx::query_as(
        "UPDATE moderation.decisions
         SET told_at = greatest(decided_at, floor(extract(epoch FROM now()))::bigint)
         WHERE case_id = $1 RETURNING silent, told_at, fell_at IS NOT NULL",
    )
    .bind(&case_id[..])
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("UPDATE moderation.preserved SET until = greatest(until, $2) WHERE case_id = $1")
        .bind(&case_id[..])
        .bind(told_at.saturating_add(COMPLAINT_SECS))
        .execute(&mut *tx)
        .await?;
    let taken_back = decided.taken_back.is_some();
    if fell {
        tell_fallen(&mut tx, with, case_id, &content).await?;
    } else if taken_back {
        tell_taken_back(&mut tx, with, case_id, &content, &decided).await?;
    } else if decided.withheld.any {
        let told = match &content.named {
            Named::Page { of, id, .. } => with.whom_to_tell(&mut tx, *of, id).await?,
            Named::Post(_)
            | Named::Comment { .. }
            | Named::Story(_)
            | Named::Profile(_)
            | Named::Request { .. }
            | Named::Messages(_) => Vec::new(),
        };
        let removal = Removal {
            case_id,
            content: &content,
            account: content.author.map(|author| hex(author.as_bytes())),
            told: &told,
            picture_alone: !decided.withheld.fields.is_empty(),
            delists: decided.decision.ruling.delists_media(),
        };
        // What the event of a post says without an account is out already.
        if removal.account.is_some() || !told.is_empty() {
            publish_removal(&mut tx, removal).await?;
        }
    }
    if silent {
        if !fell && !taken_back {
            lift_of_removed(&mut tx, &case_id).await?;
        }
        tell_reporters(&mut tx, case_id).await?;
    }
    if let Some((log, caller)) = by {
        let entry = StaffLogEntry {
            action: StaffAction::MatchTell,
            resource: StaffResource::Case(case_id),
        };
        log.append(&mut tx, caller, entry).await?;
    }
    Ok(tx.commit().await?)
}

/// [`tell`] for each removal whose time is over: one of a known picture after
/// [`NOTICE_WAITS_SECS`], and every one once no authority forbids it.
pub(crate) async fn tell_due(pool: &PgPool, with: &Restrictions<'_>) -> Result<(), Failure> {
    let due: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT case_id FROM moderation.decisions d
         WHERE untold
           AND (matched IS NOT TRUE
                OR decided_at <= floor(extract(epoch FROM now()))::bigint - $1)
           AND NOT EXISTS (SELECT FROM moderation.ordered n
                           JOIN moderation.orders o USING (order_id)
                           WHERE n.case_id = d.case_id AND NOT o.not_an_order
                             AND n.rests IS NOT NULL AND o.silent_until > extract(epoch FROM now()))",
    )
    .bind(NOTICE_WAITS_SECS)
    .fetch_all(pool)
    .await?;
    for case_id in due {
        tell(pool, with, None, id16(case_id)?).await?;
    }
    Ok(())
}

/// For [`ws_core::ContentCases::told`].
pub(crate) async fn told(conn: &mut PgConnection, case_id: [u8; 16]) -> Result<bool, sqlx::Error> {
    let sql = "SELECT NOT EXISTS (SELECT FROM moderation.cases
                                  WHERE case_id = $1 AND state = 'open')
                      AND NOT EXISTS (SELECT FROM moderation.decisions
                                      WHERE case_id = $1 AND untold)";
    let told = sqlx::query_scalar(sql).bind(&case_id[..]);
    told.fetch_one(conn).await
}

/// A removal that withheld content, and whom to tell of it.
pub(super) struct Removal<'a> {
    pub(super) case_id: [u8; 16],
    pub(super) content: &'a Content,
    /// The author, in hex, unless their account is gone or they may not read it.
    pub(super) account: Option<String>,
    /// For a page, as [`Restrictions::whom_to_tell`] says.
    pub(super) told: &'a [AccountId],
    /// Whether it withheld the picture of a page and nothing else of it.
    pub(super) picture_alone: bool,
    pub(super) delists: bool,
}

/// Publishes the event of `removal` for each account to tell. That of a post or
/// a story goes out without one too, since it ends more than a silence about it.
pub(super) async fn publish_removal(
    tx: &mut Transaction<'static, Postgres>,
    removal: Removal<'_>,
) -> Result<(), Failure> {
    let case_id = hex(&removal.case_id);
    let told = removal.told.iter().map(|to| hex(to.as_bytes()));
    let delist_media = removal.delists;
    match (&removal.content.named, removal.account) {
        (Named::Post(post_id), account) => {
            let event = PostRemoved {
                case_id,
                post_id: post_id.to_text(),
                account,
                delist_media,
            };
            publish(tx, &event).await.map(drop)
        }
        (Named::Story(_), account) => {
            let event = StoryRemoved {
                case_id,
                account,
                delist_media,
            };
            publish(tx, &event).await.map(drop)
        }
        // Whoever ends something with a page, such as its support, goes on while
        // only the picture is gone.
        (Named::Page { .. }, _) if removal.picture_alone => {
            let told = told.map(|account| PictureRemoved {
                case_id: case_id.clone(),
                account,
            });
            publish_all(tx, &told.collect::<Vec<_>>()).await.map(drop)
        }
        (Named::Page { of, .. }, _) => match of {
            PageOf::Organisation => {
                let told = told.map(|account| OrganisationRemoved {
                    case_id: case_id.clone(),
                    account,
                });
                publish_all(tx, &told.collect::<Vec<_>>()).await.map(drop)
            }
            PageOf::Project => {
                let told = told.map(|account| ProjectRemoved {
                    case_id: case_id.clone(),
                    account,
                });
                publish_all(tx, &told.collect::<Vec<_>>()).await.map(drop)
            }
        },
        (Named::Profile(_), Some(account)) => {
            let event = ProfileRemoved { case_id, account };
            publish(tx, &event).await.map(drop)
        }
        (Named::Request { .. }, Some(account)) => {
            let event = RequestRemoved { case_id, account };
            publish(tx, &event).await.map(drop)
        }
        (Named::Comment { .. }, Some(writer)) => {
            let event = CommentRemoved { case_id, writer };
            publish(tx, &event).await.map(drop)
        }
        // No removal withholds messages.
        (Named::Messages(_), _)
        | (Named::Profile(_) | Named::Request { .. } | Named::Comment { .. }, None) => Ok(()),
    }
    .map_err(|_| Failure::Internal("publishing an event failed"))
}
