//! The transfer worker: it sends the transfer of each intent that is due,
//! finds out what became of a call without an answer, and takes back the
//! transfers of charges that were given back. Section 2 of
//! `docs/decisions/0006-money.md`, "Transfer intents".
//!
//! [`transfer_step`] works on one intent. It claims the intent for
//! [`LEASE`] seconds and holds no lock while it calls the provider. A step
//! that dies, or gets no certain answer, writes nothing more: the intent
//! comes up again when the lease runs out, and its state says what may have
//! happened. The README says why no order of this leads to two transfers.

use std::time::Duration;

use sqlx::PgPool;
use tracing::{info, warn};
use uuid::Uuid;
use ws_core::{
    AccountStatus, AppState, CancellationToken, ConnectedAccountId, Money, ProviderError,
    ProviderFuture, Task, TaskExit, Transfer, TransferReversal, day_of, format_day,
};
use ws_protocol::UnixTime;

use crate::book::{Book, INTENT_METADATA, Order};
use crate::closing::closing_step;
use crate::monthly::monthly_step;
use crate::parts::part_step;
use crate::payouts::payout_step;
use crate::reconcile::reconcile_step;
use crate::refunds::refund_step;
use crate::share::share_step;
use crate::store::{Error, Seen, apply, begin, book, change, claim, clock, postpone};
use crate::words::State;
use crate::{PaymentService, log_word};

/// How long one call to the provider may take.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// For how many seconds a claim keeps the other workers from an intent:
/// longer than the three calls of a step and its statements. It is also how
/// long an unknown outcome waits before the worker looks for it.
pub(crate) const LEASE: i64 = 5 * 60;

/// How many seconds pass before the worker asks again whether a payee can
/// receive transfers, and whether the time of a part is over.
pub(crate) const ASK_AGAIN: i64 = 60 * 60;

/// How many seconds pass before the worker asks again for a reversal or a
/// refund the provider refused, and over how many the caps of support count.
pub(crate) const DAY: i64 = 24 * 60 * 60;

/// How long the task waits when nothing is due.
const POLL_INTERVAL: Duration = Duration::from_secs(10);

/// Waits for the provider. No answer in time is an unknown outcome.
pub(crate) async fn ask<T>(call: ProviderFuture<'_, T>) -> Result<T, ProviderError> {
    let late = |_| ProviderError::Transient("no answer in time".to_owned());
    let answer = tokio::time::timeout(CALL_TIMEOUT, call).await;
    answer.map_err(late).flatten()
}

/// Does what the intent that has waited longest needs now. Answers `false`
/// if none needs anything.
///
/// `now` is the database's time when the step begins.
pub async fn transfer_step(
    pool: &PgPool,
    service: &PaymentService,
    now: UnixTime,
) -> Result<bool, Error> {
    let Some(claimed) = claim(pool, now, LEASE).await? else {
        return Ok(false);
    };
    let account = match (claimed.fund_of, claimed.state) {
        (Some(project), State::Scheduled) => hold_fund(pool, service, claimed.id, project).await?,
        _ => claimed.connected_account,
    };
    let step = Step {
        pool,
        service,
        now,
        account: account.map(ConnectedAccountId::new),
        intent: claimed.id,
        payment: claimed.payment_id,
    };
    match (claimed.state, claimed.transfer_id) {
        (State::Scheduled, _) => step.send().await?,
        (State::Sent, _) => step.look().await?,
        (_, Some(transfer)) => step.reverse(&transfer).await?,
        (State::Held | State::Confirmed | State::Failed | State::Cancelled, None) => {
            return Err(Error::Internal("the worker claimed an intent at rest"));
        }
    }
    Ok(true)
}

/// Makes whoever owns the project now the payee of its fund, or nobody if it
/// has no owner. Answers their connected account. A fund that is `sent` keeps
/// its payee: its attempt is a call to one account.
async fn hold_fund(
    pool: &PgPool,
    service: &PaymentService,
    intent: Uuid,
    project: Uuid,
) -> Result<Option<String>, Error> {
    let mut tx = begin(pool).await?;
    let members = service
        .projects
        .members(&mut tx, project.as_bytes())
        .await?;
    let owner = members.into_iter().find(|member| member.owner);
    let hold = "WITH owner AS (SELECT * FROM payments.payees WHERE account = $2) \
                UPDATE payments.transfer_intents SET payee = (SELECT payee FROM owner) \
                WHERE id = $1 AND state = 'scheduled' \
                RETURNING (SELECT connected_account FROM owner)";
    let hold = sqlx::query_scalar(hold).bind(intent);
    let hold = hold.bind(owner.map(|owner| owner.account.as_bytes().to_vec()));
    let account: Option<Option<String>> = hold.fetch_optional(&mut *tx).await?;
    tx.commit().await?;
    Ok(account.flatten())
}

/// One claimed intent.
struct Step<'a> {
    pool: &'a PgPool,
    service: &'a PaymentService,
    now: UnixTime,
    intent: Uuid,
    payment: Uuid,
    /// The payee's connected account.
    account: Option<ConnectedAccountId>,
}

impl Step<'_> {
    /// Sends a scheduled intent whose payee can receive.
    async fn send(&self) -> Result<(), Error> {
        // A hub restored from a backup does not know that it sent it, and the
        // provider may have forgotten the key.
        match self.made().await {
            Ok(None) => {}
            Ok(Some(transfer)) => return self.apply(Seen::Transfer(transfer)).await,
            Err(error) => return self.wait(&error),
        }
        let mut to = self.account.as_ref();
        if let Some(account) = to {
            match ask(self.service.provider.read_connected_account(account)).await {
                Ok(account) if account.status == AccountStatus::Enabled => {}
                Ok(_) | Err(ProviderError::NotFound) => to = None,
                Err(error) => return self.wait(&error),
            }
        }
        let send = |book: &mut Book, now| book.send(self.intent, to, now);
        let order = change(self.pool, self.payment, self.now, send).await?;
        if order.is_none() {
            return postpone(self.pool, self.intent, self.now, ASK_AGAIN).await;
        }
        self.call(order).await
    }

    /// Looks for the transfer of a `sent` intent.
    async fn look(&self) -> Result<(), Error> {
        match self.made().await {
            Ok(None) => {}
            Ok(Some(transfer)) => return self.apply(Seen::Transfer(transfer)).await,
            Err(error) => return self.wait(&error),
        }
        // The step's time is before the list, so the list is not older than
        // the book takes it for.
        let to = self.account.as_ref();
        let look = |book: &mut Book, now| book.not_listed(self.intent, to, now);
        let order = change(self.pool, self.payment, self.now, look).await?;
        self.call(order).await
    }

    /// Makes the call of an attempt that is stored as `sent`.
    async fn call(&self, order: Option<Order>) -> Result<(), Error> {
        let Some(order) = order else {
            return Ok(());
        };
        match ask(self.service.provider.create_transfer(&order.call)).await {
            Ok(transfer) => self.apply(Seen::Transfer(transfer)).await,
            Err(ProviderError::Refused(_) | ProviderError::NotFound) => {
                warn!(payment = %self.payment, "payments: the provider refused a transfer");
                let refused = |book: &mut Book, now| book.refused(&order, now);
                change(self.pool, self.payment, self.now, refused).await
            }
            Err(error @ (ProviderError::Transient(_) | ProviderError::IdempotencyConflict)) => {
                self.wait(&error)
            }
        }
    }

    /// Takes a transfer back, or finds that it went back.
    async fn reverse(&self, id: &str) -> Result<(), Error> {
        let listed = match self.transfers().await {
            Ok(listed) => listed,
            Err(error) => return self.wait(&error),
        };
        let Some(mut transfer) = listed.into_iter().find(|t| t.id.as_str() == id) else {
            return self.wait(&ProviderError::NotFound);
        };
        // What the ledger wants back, less what went back unseen.
        let part = |r: &TransferReversal| i64::try_from(r.amount.amount()).unwrap_or(i64::MAX);
        let parts = transfer.reversals.iter().map(part);
        let back = parts.fold(0, i64::saturating_add);
        let due = {
            let book = book(&mut *self.pool.acquire().await?, self.payment).await?;
            book.to_go_back(id).saturating_sub(back)
        };
        if let Ok(due @ 1..) = u64::try_from(due) {
            let amount = Money::new(due, transfer.amount.currency());
            // The part is in the key: another part is another call.
            let key = format!("reversal-{id}-{back}-{}", format_day(day_of(self.now)));
            let provider = &self.service.provider;
            match ask(provider.reverse_transfer(&transfer.id, amount, &key)).await {
                Ok(reversal) => transfer.reversals.push(reversal),
                Err(ProviderError::Refused(_) | ProviderError::NotFound) => {
                    info!(payment = %self.payment, "payments: the provider refused a reversal");
                    self.apply(Seen::ReversalRefused(transfer)).await?;
                    return postpone(self.pool, self.intent, self.now, DAY).await;
                }
                Err(error) => return self.wait(&error),
            }
        }
        self.apply(Seen::Transfer(transfer)).await
    }

    /// The transfer of this intent, if the provider made one.
    async fn made(&self) -> Result<Option<Transfer>, ProviderError> {
        let intent = (INTENT_METADATA.to_owned(), self.intent.to_string());
        let mut listed = self.transfers().await?.into_iter();
        Ok(listed.find(|transfer| transfer.metadata.contains(&intent)))
    }

    async fn transfers(&self) -> Result<Vec<Transfer>, ProviderError> {
        let group = self.payment.to_string();
        ask(self.service.provider.list_transfers(&group)).await
    }

    async fn apply(&self, seen: Seen) -> Result<(), Error> {
        let applied = apply(self.pool, self.service, None, &seen, self.now).await;
        applied.map(|_| ())
    }

    /// Leaves the intent as it is, to come up again after the lease.
    fn wait(&self, error: &ProviderError) -> Result<(), Error> {
        let (payment, error) = (self.payment, log_word(error));
        info!(%payment, error, "payments: a transfer waits for the provider");
        Ok(())
    }
}

/// The transfer worker, as a task of the worker. The same task makes the
/// refunds, gives back the money of parts whose time is over, closes what the
/// deletion or the closing of an account left open, renews and ends monthly
/// support, pays the platform's share and what payees got to their banks, and
/// compares the ledger with the provider.
pub(crate) fn task() -> Task {
    Task::new("transfers", run)
}

async fn run(state: AppState, shutdown: CancellationToken) -> TaskExit {
    let pool = state.pool();
    let Some(service) = state.extension::<PaymentService>() else {
        let any = sqlx::query_scalar("SELECT EXISTS (SELECT FROM payments.payments)");
        let any: Result<bool, _> = any.fetch_one(pool).await;
        if any.is_ok_and(|any| any) {
            warn!(
                "payments: this hub has payments, and this worker has no provider: none moves on"
            );
        }
        return TaskExit::NothingToRun;
    };
    loop {
        let step = async {
            let returned = part_step(pool, clock(pool).await?).await?;
            let sent = transfer_step(pool, service, clock(pool).await?).await?;
            let refunded = refund_step(pool, service, clock(pool).await?).await?;
            let closed = closing_step(&state, service, clock(pool).await?).await?;
            let paid = share_step(pool, service, clock(pool).await?).await?;
            let left = payout_step(pool, service, clock(pool).await?).await?;
            let compared = reconcile_step(&state, service, clock(pool).await?).await?;
            // The last, since a worker without the terms fails here each time.
            let renewed = monthly_step(&state, service, clock(pool).await?).await?;
            Ok::<_, Error>(
                returned || sent || refunded || closed || paid || left || compared || renewed,
            )
        };
        let step = tokio::select! {
            () = shutdown.cancelled() => return TaskExit::ShutDown,
            step = step => step,
        };
        match step {
            Ok(true) => continue,
            Ok(false) => {}
            Err(error) => warn!(error = %error.loggable(), "payments: a step of the worker failed"),
        }
        tokio::select! {
            () = shutdown.cancelled() => return TaskExit::ShutDown,
            () = tokio::time::sleep(POLL_INTERVAL) => {}
        }
    }
}
