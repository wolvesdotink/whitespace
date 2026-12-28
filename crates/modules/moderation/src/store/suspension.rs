//! The end of a suspension before its time.

use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};
use ws_core::{
    StaffAction, StaffCaller, StaffId, StaffLog, StaffLogEntry, StaffResource, SuspensionEnded,
};

use super::decisions::{Decided, Restrictions, decision_of};
use super::{Written, author, begin, id16};
use crate::error::{Code, Failure};
use crate::{SuspensionEnd, hex};

/// How a moderator ended the suspension of a decision's row, and who, if one did.
pub(super) fn ended(row: &PgRow) -> Result<Option<(SuspensionEnd, StaffId)>, Failure> {
    let Some(ended_at) = row.try_get("suspension_ended_at")? else {
        return Ok(None);
    };
    let reasons = row.try_get("suspension_end_reasons")?;
    let staff = StaffId::from_bytes(id16(row.try_get("suspension_end_staff")?)?);
    Ok(Some((SuspensionEnd { ended_at, reasons }, staff)))
}

/// Lifts the suspension that the decision of `case_id` made, stores its end
/// at a reading of the hub clock under all locks but the staff log's, publishes [`SuspensionEnded`] and logs it for `caller`, on one transaction.
/// Answers the decision as it is if the caller ended it before with the same
/// reasons, and refuses with `suspension_not_running` whatever else does not
/// run, also when the account is deleted or closed.
pub(crate) async fn end_suspension(
    pool: &PgPool,
    with: &Restrictions<'_>,
    log: &dyn StaffLog,
    caller: StaffCaller,
    case_id: [u8; 16],
    reasons: String,
) -> Result<Written<Decided>, Failure> {
    let mut tx = begin(pool).await?;
    let account: Option<Option<Vec<u8>>> = sqlx::query_scalar(
        "SELECT c.author FROM moderation.cases c JOIN moderation.decisions d USING (case_id)
         WHERE case_id = $1 FOR UPDATE",
    )
    .bind(&case_id[..])
    .fetch_optional(&mut *tx)
    .await?;
    let (Some(account), Some(mut decided)) = (account, decision_of(&mut tx, case_id).await?) else {
        return Err(Failure::refuse(
            Code::CaseNotFound,
            "No decided case has this id.",
        ));
    };
    let not_running = || {
        Failure::refuse(
            Code::SuspensionNotRunning,
            "This decision has no suspension that still runs.",
        )
    };
    if let Some((earlier, staff)) = &decided.suspension_end
        && (*staff, &earlier.reasons) == (caller.staff(), &reasons)
    {
        return Ok(Written::Existing(decided));
    }
    let account = author(account)?.ok_or_else(not_running)?;
    // A reversal under way holds this row, and a closing or a deletion of the
    // account its keys. What they did shows after the wait.
    sqlx::query(
        "SELECT FROM moderation.complaints WHERE case_id = $1 AND party = 'author' FOR SHARE",
    )
    .bind(&case_id[..])
    .execute(&mut *tx)
    .await?;
    let reversed: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT FROM moderation.reversals WHERE case_id = $1)")
            .bind(&case_id[..])
            .fetch_one(&mut *tx)
            .await?;
    let exists = with.suspension.lock(&mut tx, &account).await?;
    with.suspension.lift(&mut tx, case_id).await?;
    let now = i64::try_from(with.directory.hub_clock(&mut tx).await?.as_secs())
        .map_err(|_| Failure::Internal("the hub clock is no time"))?;
    let (until, _) = decided.decision.ruling.sanction_columns();
    let running = decided.suspension_end.is_none() && until.is_some_and(|until| until > now);
    let closed = !with.standing.hidden(&mut tx, &[account]).await?.is_empty();
    if !exists || !running || reversed || closed {
        return Err(not_running());
    }
    let ended_at = now.max(decided.decided_at);
    sqlx::query(
        "UPDATE moderation.decisions SET suspension_ended_at = $2, suspension_end_reasons = $3,
             suspension_end_staff = $4 WHERE case_id = $1",
    )
    .bind(&case_id[..])
    .bind(ended_at)
    .bind(&reasons)
    .bind(&caller.staff().as_bytes()[..])
    .execute(&mut *tx)
    .await?;
    let event = SuspensionEnded {
        case_id: hex(&case_id),
        account: hex(account.as_bytes()),
    };
    ws_core::publish(&mut tx, &event)
        .await
        .map_err(|_| Failure::Internal("publishing an event failed"))?;
    let entry = StaffLogEntry {
        action: StaffAction::SuspensionEnd,
        resource: StaffResource::Case(case_id),
    };
    log.append(&mut tx, caller, entry).await?;
    tx.commit().await?;
    decided.suspension_end = Some((SuspensionEnd { ended_at, reasons }, caller.staff()));
    Ok(Written::New(decided))
}
