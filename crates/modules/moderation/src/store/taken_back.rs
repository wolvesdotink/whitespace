//! A decision that staff take back without a complaint, and what the end of a
//! decision gives its author back.

use sqlx::postgres::PgRow;
use sqlx::{PgPool, Postgres, Row, Transaction};
use ws_core::{
    DecisionTakenBack, Permission, StaffAction, StaffCaller, StaffId, StaffLog, StaffLogEntry,
    StaffResource, publish_all,
};

use super::decisions::{Decided, Restrictions, Ruling, decision_of};
use super::fallen::whom_it_concerns;
use super::known::{matched, refute};
use super::{Content, Named, Written, author, begin, case_content, db_now, id16};
use crate::error::{Code, Failure};
use crate::{TakenBack, hex};

/// When and why somebody took the decision of a row back, and who, if one did.
pub(super) fn taken_back(row: &PgRow) -> Result<Option<(TakenBack, StaffId)>, Failure> {
    let Some(taken_back_at) = row.try_get("taken_back_at")? else {
        return Ok(None);
    };
    let reasons = row.try_get("take_back_reasons")?;
    let staff = StaffId::from_bytes(id16(row.try_get("take_back_staff")?)?);
    let taken_back = TakenBack {
        taken_back_at,
        reasons,
    };
    Ok(Some((taken_back, staff)))
}

/// Undoes what the decision `ruling` of the case `case_id` did to `content`, for
/// a complaint that is right or for staff who take it back, and ends what it
/// kept. The suspension stands: its lock comes after that of the complaint. Locks
/// the content and then the case.
pub(super) async fn give_back(
    tx: &mut Transaction<'static, Postgres>,
    with: &Restrictions<'_>,
    content: &Content,
    case_id: [u8; 16],
    ruling: &Ruling,
) -> Result<(), Failure> {
    match (ruling, &content.named) {
        (Ruling::TopicRemoved(_, topic), Named::Post(id)) => {
            with.posts.give_topic(tx, id, topic).await?;
        }
        (Ruling::AreaRemoved(_, area), Named::Post(id)) => {
            with.posts.give_area(tx, id, area).await?;
        }
        (Ruling::MarkedAsAd, _) => {
            with.mark_as_ad(tx, content, false).await?;
        }
        _ => {
            with.lift(tx, content, case_id).await?;
            // An order that finds the removal standing starts the keeping under
            // this row.
            sqlx::query("SELECT 1 FROM moderation.cases WHERE case_id = $1 FOR UPDATE")
                .bind(&case_id[..])
                .execute(&mut **tx)
                .await?;
            let known = matched(tx, case_id).await?;
            refute(tx, with, case_id, &known).await?;
        }
    }
    Ok(())
}

/// Takes the decision of `case_id` back for `caller`: gives back what it took
/// from the author, as a right complaint does ([`give_back`]), stores `reasons`
/// for them, tells them unless they may not read of the decision yet, and writes
/// `decision_take_back` to the staff log, on one transaction. Answers the
/// decision as it is if the caller took it back before with the same reasons.
/// Refuses with `nothing_to_take_back` a decision that restricts nothing or no
/// longer holds, with `complaint_open` one that its author contests, with
/// `order_holds` one whose content an order of an authority names that holds, and
/// with `owner_only` whoever is no owner unless it is their own, about no
/// terrorist content or known picture, and no complaint of the author failed.
pub(crate) async fn take_back(
    pool: &PgPool,
    with: &Restrictions<'_>,
    log: &dyn StaffLog,
    caller: StaffCaller,
    case_id: [u8; 16],
    reasons: String,
) -> Result<Written<Decided>, Failure> {
    let mut tx = begin(pool).await?;
    let Some(made) = decision_of(&mut tx, case_id).await? else {
        return Err(Failure::refuse(
            Code::CaseNotFound,
            "No decided case has this id.",
        ));
    };
    let nothing = || {
        Failure::refuse(
            Code::NothingToTakeBack,
            "This decision restricts nothing, or it no longer holds.",
        )
    };
    let ruling = &made.decision.ruling;
    if !made.restricts() && made.decision.matched != Some(true) {
        return Err(nothing());
    }
    let (mut content, _) = case_content(&mut tx, case_id).await?;
    give_back(&mut tx, with, &content, case_id, ruling).await?;
    // Whoever complains, or enters an order, waits for these rows or committed
    // before the next statement.
    let locked =
        "SELECT c.author FROM moderation.cases c JOIN moderation.decisions d USING (case_id)
         WHERE case_id = $1 FOR UPDATE";
    let locked = sqlx::query_scalar(locked).bind(&case_id[..]);
    content.author = author(locked.fetch_one(&mut *tx).await?)?;
    let mut decided = decision_of(&mut tx, case_id)
        .await?
        .ok_or(Failure::Internal("a decision is gone"))?;
    if let Some((earlier, staff)) = &decided.taken_back
        && (*staff, &earlier.reasons) == (caller.staff(), &reasons)
    {
        return Ok(Written::Existing(decided));
    }
    let (reversed, open, upheld, ordered): (bool, bool, bool, bool) = sqlx::query_as(
        "SELECT EXISTS (SELECT FROM moderation.reversals WHERE case_id = $1),
                EXISTS (SELECT FROM moderation.complaints
                        WHERE case_id = $1 AND party = 'author' AND state = 'open'),
                EXISTS (SELECT FROM moderation.complaints
                        WHERE case_id = $1 AND party = 'author' AND outcome = 'upheld'),
                EXISTS (SELECT FROM moderation.ordered JOIN moderation.orders o USING (order_id)
                        WHERE case_id = $1 AND o.holds)",
    )
    .bind(&case_id[..])
    .fetch_one(&mut *tx)
    .await?;
    if reversed {
        return Err(nothing());
    }
    if open {
        return Err(Failure::refuse(
            Code::ComplaintOpen,
            "The author complained about this decision. Decide the complaint instead.",
        ));
    }
    if ordered {
        return Err(Failure::refuse(
            Code::OrderHolds,
            "An order of an authority names the content and holds.",
        ));
    }
    with.suspension.lift(&mut tx, case_id).await?;
    let taken_back_at = db_now(&mut tx).await?.max(decided.decided_at);
    sqlx::query(
        "UPDATE moderation.decisions
         SET taken_back_at = $2, take_back_reasons = $3, take_back_staff = $4
         WHERE case_id = $1",
    )
    .bind(&case_id[..])
    .bind(taken_back_at)
    .bind(&reasons)
    .bind(&caller.staff().as_bytes()[..])
    .execute(&mut *tx)
    .await?;
    // Of a decision that they may not read yet they read the end with it, later.
    if decided.untold_until.is_none() {
        tell_taken_back(&mut tx, with, case_id, &content, &decided).await?;
    }
    let entry = StaffLogEntry {
        action: StaffAction::DecisionTakeBack,
        resource: StaffResource::Case(case_id),
    };
    log.append(&mut tx, caller, entry).await?;
    let theirs = decided.staff == caller.staff()
        && !upheld
        && !decided.decision.ruling.terrorist()
        && decided.decision.matched != Some(true);
    if !theirs {
        // Ids are random, so nobody has this one.
        let nobody = StaffId::from_bytes([0; 16]);
        let owners = log.others_with(&mut tx, nobody, Permission::ManageStaff);
        if !owners.await?.contains(&caller.staff()) {
            return Err(Failure::refuse(
                Code::OwnerOnly,
                "Only an owner can take back this decision.",
            ));
        }
    }
    tx.commit().await?;
    let taken_back = TakenBack {
        taken_back_at,
        reasons,
    };
    decided.taken_back = Some((taken_back, caller.staff()));
    Ok(Written::New(decided))
}

/// Tells whom the decision `made` of the case `case_id` restricted that staff took
/// it back.
pub(super) async fn tell_taken_back(
    tx: &mut Transaction<'static, Postgres>,
    with: &Restrictions<'_>,
    case_id: [u8; 16],
    content: &Content,
    made: &Decided,
) -> Result<(), Failure> {
    if !made.restricts() {
        return Ok(());
    }
    let told = whom_it_concerns(tx, with, content).await?;
    let told = told.iter().map(|account| DecisionTakenBack {
        case_id: hex(&case_id),
        account: hex(account.as_bytes()),
    });
    publish_all(tx, &told.collect::<Vec<_>>())
        .await
        .map(drop)
        .map_err(|_| Failure::Internal("publishing an event failed"))
}
