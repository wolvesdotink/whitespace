//! The payouts from the accounts of payees at the provider to their banks:
//! section 8 of `docs/decisions/0006-money.md`. The README says when money
//! leaves and what keeps it.
//!
//! The provider's balance is the truth and the hub keeps no second one. A
//! step claims a payee for [`LEASE`] seconds, reads the account, its payouts
//! and its balance, and decides anew from those and the payee's payments.
//! One that dies, or gets no certain answer, leaves the payee to the next,
//! which finds the payout or makes the same call under the same key.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use sqlx::types::Json as Jsonb;
use sqlx::{PgConnection, PgPool};
use tracing::warn;
use utoipa::ToSchema;
use uuid::Uuid;
use ws_core::{
    AccountStatus, AppState, BalanceOwner, ConnectedAccountId, Money, Payout, PayoutBankChanged,
    PayoutFailed, PayoutStatus, Problem, ProviderError, SignedRequest, begin_read_as, hex,
    organisation_query, publish,
};
use ws_protocol::{AccountId, UnixTime};

use crate::error::{Code, Failure};
use crate::onboarding::{NotItsOwner, Refusals, service, standing};
use crate::recipients;
use crate::share::CURRENCY;
use crate::store::{Error, begin, book, change, seconds};
use crate::transfers::{DAY, LEASE, ask};
use crate::words::PayoutWait;
use crate::{PaymentService, log_word};

/// How many seconds after a payment its money leaves for the bank, however
/// little it is. The provider wants it gone within 90 days of the charge, so
/// the worker can stand still for two weeks.
const PAY_BY: i64 = 75 * DAY;

/// How many seconds after a payment staff see that its money is still there.
pub(crate) const TELL_STAFF: i64 = 80 * DAY;

/// The same for a part of signed terms, whose money can be released until the
/// 83rd day and then leaves at once.
pub(crate) const TELL_OF_PART: i64 = 87 * DAY;

/// How many seconds after a payment its money leaves although staff hold it
/// back. They see it from [`TELL_STAFF`] on, and the worker can stand still for
/// three days before the provider's 90 end.
const HELD_UNTIL: i64 = 87 * DAY;

/// The least the provider pays out, in euro cents.
const LEAST: i64 = 100;

/// For how many seconds after a payment a step looks at the account each day,
/// and for how many back it looks for payouts. A payment that is undecided or
/// has to go back counts for longer.
const LOOK_BACK: i64 = 100 * DAY;

/// How many seconds nothing goes to a bank account that is new to the hub.
/// Whoever gets into the recipient's login at the provider can name their own,
/// and the recipient has this long to find out.
const NEW_BANK: i64 = 14 * DAY;

/// How many payouts the caller reads, the newest first.
const SHOWN: i64 = 100;

/// A payee the worker has claimed.
#[derive(Deserialize)]
struct Turn {
    payee: Uuid,
    connected_account: String,
    suspended: bool,
    /// When this month and the next one begin, in UTC.
    month: i64,
    next_month: i64,
}

/// Why money waits, and when it leaves at the latest if that is certain.
type Wait = (PayoutWait, Option<i64>);

/// What a look leaves for the next one: when that is, why money waits, and
/// the oldest payment of which some is there.
type Found = (Option<i64>, Option<Wait>, Option<Uuid>);

/// Looks at the account of the payee who has waited longest, and pays it out
/// if its time has come. Answers `false` if none waits. `now` is the
/// database's time when the step begins.
pub async fn payout_step(
    pool: &PgPool,
    service: &PaymentService,
    now: UnixTime,
) -> Result<bool, Error> {
    let until = seconds(now).saturating_add(LEASE);
    let turn: Option<Jsonb<Turn>> = sqlx::query_scalar(
        "UPDATE payments.payees y SET payout_try = $2 WHERE payee = ( \
             SELECT payee FROM payments.payees \
             WHERE payout_try <= $1 AND connected_account IS NOT NULL \
             ORDER BY payout_try LIMIT 1 FOR UPDATE SKIP LOCKED) \
         RETURNING to_jsonb(y) || jsonb_build_object( \
             'month', extract(epoch FROM date_trunc('month', to_timestamp($1), 'UTC'))::bigint, \
             'next_month', extract(epoch FROM (date_trunc('month', to_timestamp($1), 'UTC') \
                 AT TIME ZONE 'UTC' + interval '1 month') AT TIME ZONE 'UTC')::bigint)",
    )
    .bind(seconds(now))
    .bind(until)
    .fetch_optional(pool)
    .await?;
    let Some(Jsonb(turn)) = turn else {
        return Ok(false);
    };
    let Some((look_at, wait, oldest)) = look(pool, service, &turn, now).await? else {
        return Ok(true);
    };
    // Whoever set another time since then has something new to look at. Staff
    // are told of money that waits also once no payment explains it any more.
    sqlx::query(
        "UPDATE payments.payees SET payout_try = $3, payout_wait = $4::jsonb #>> '{}', \
             payout_at = $5, payout_oldest = coalesce($6, CASE WHEN $4::jsonb <> 'null' THEN \
                 coalesce(payout_oldest, (SELECT payment_id FROM payments.transfer_intents i \
                     WHERE i.payee = $1 AND transfer_id IS NOT NULL \
                     ORDER BY sent_at DESC LIMIT 1)) END) \
         WHERE payee = $1 AND payout_try = $2",
    )
    .bind(turn.payee)
    .bind(until)
    .bind(look_at)
    .bind(Jsonb(wait.map(|(why, _)| why)))
    .bind(wait.and_then(|(_, at)| at))
    .bind(oldest)
    .execute(pool)
    .await?;
    Ok(true)
}

/// Answers `None` to leave the payee to the step after this claim.
async fn look(
    pool: &PgPool,
    service: &PaymentService,
    turn: &Turn,
    time: UnixTime,
) -> Result<Option<Found>, Error> {
    let (provider, now) = (&*service.provider, seconds(time));
    let tomorrow = now.saturating_add(DAY);
    let id = ConnectedAccountId::new(turn.connected_account.clone());
    let account = match ask(provider.read_connected_account(&id)).await {
        // It left the platform, and nobody here sees what is in it.
        Err(ProviderError::NotFound) => {
            return Ok(Some((
                Some(tomorrow),
                Some((PayoutWait::Account, None)),
                None,
            )));
        }
        read => read?,
    };
    // Before anything that can end this look: the wait runs from here, and
    // whoever is told has all of it.
    let Some(opens_at) = know_bank(pool, turn, account.bank.as_deref(), now).await? else {
        return Ok(None);
    };
    let owner = BalanceOwner::Connected(id);
    let since = now.saturating_sub(LOOK_BACK);
    for payout in ask(provider.list_payouts(&owner, since)).await? {
        store(pool, turn.payee, &payout, account.bank.as_deref()).await?;
    }
    // The balance is read before the payments. The other way round, it could
    // hold money of a payment that this look takes for settled.
    let balance = ask(provider.read_available_balance(&owner, CURRENCY)).await?;
    let Some(held) = hold(pool, turn.payee, balance, time).await? else {
        return Ok(None);
    };
    let (made, is_returned, is_paid): (i64, bool, bool) = sqlx::query_as(
        "SELECT count(*), coalesce(bool_or(status = 'failed' AND bank = $3), false), \
             coalesce(bool_or(made_at >= $2 AND status <> 'failed'), false) \
         FROM payments.payouts WHERE payee = $1",
    )
    .bind(turn.payee)
    .bind(turn.month)
    .bind(&account.bank)
    .fetch_one(pool)
    .await?;

    let own = balance.saturating_sub(held.firm);
    let (opened_at, oldest) = held.oldest(own).unzip();
    let oldest = held.stuck.or(oldest);
    // Money that no payment explains has waited long enough.
    let after = |time| opened_at.map_or(now, |at: i64| at.saturating_add(time));
    let (by, held_until) = (after(PAY_BY), after(HELD_UNTIL));
    let spare = own.saturating_sub(held.refused);
    let enough = i64::from(service.payout_from);
    use PayoutWait as Why;
    let wait = if balance <= 0 {
        return Ok(Some((held.is_recent.then_some(tomorrow), None, None)));
    } else if own <= 0 {
        Some((Why::Disputed, None))
    } else if account.status != AccountStatus::Enabled || account.bank.is_none() {
        Some((Why::Account, None))
    } else if is_returned {
        Some((Why::Bank, None))
    } else if own < LEAST {
        Some((Why::Small, None))
    } else if turn.suspended && held_until > now {
        Some((Why::Held, Some(held_until)))
    } else if by <= now {
        None
    } else if spare < enough && held.refused > 0 {
        Some((Why::Disputed, None))
    } else if spare < enough {
        Some((Why::Sum, Some(by)))
    } else if is_paid {
        Some((Why::Month, Some(by.min(turn.next_month))))
    } else {
        None
    };
    // Nothing comes before this one, not even the day by which money has to
    // leave.
    let is_sooner = wait.is_none_or(|(_, at)| at.is_some_and(|at| at < opens_at));
    let wait = if opens_at > now && is_sooner {
        Some((Why::NewBank, Some(opens_at)))
    } else {
        wait
    };
    if let Some((_, at)) = wait {
        // Not a day after the time the recipient reads.
        let look_at = at.map_or(tomorrow, |at| at.min(tomorrow));
        return Ok(Some((Some(look_at), wait, oldest)));
    }

    // Read last, for the reason `share_step` gives.
    let is_ours = "SELECT payout_try = $2 FROM payments.payees WHERE payee = $1";
    let is_ours = sqlx::query_scalar(is_ours).bind(turn.payee);
    let is_ours = is_ours.bind(now.saturating_add(LEASE)).fetch_one(pool);
    let is_ours: Option<bool> = is_ours.await?;
    if is_ours != Some(true) {
        return Ok(None);
    }
    // A payout the hub knows makes the next one another call.
    let key = format!("payout-{}-{made}", turn.payee);
    let amount = if by <= now { own } else { spare };
    let amount = Money::new(amount.unsigned_abs(), CURRENCY);
    let bank = account.bank.as_deref();
    match ask(provider.create_payout(&owner, bank, &amount, &key)).await {
        Ok(payout) => {
            store(pool, turn.payee, &payout, account.bank.as_deref()).await?;
            Ok(Some((Some(now), None, None)))
        }
        // The key keeps its answer for a day, from a call within the lease.
        Err(error @ (ProviderError::Refused(_) | ProviderError::IdempotencyConflict)) => {
            let error = log_word(&error);
            warn!(error, "payments: the provider made no payout to a payee");
            let look_at = Some(tomorrow.saturating_add(LEASE));
            Ok(Some((look_at, Some((Why::Account, None)), oldest)))
        }
        Err(error) => Err(error.into()),
    }
}

/// Stores `bank`, to which the provider would pay out now, and answers when the
/// first payout can go there. One that is new to the hub waits from `now` on,
/// also one that was there before, and whoever gets the money is told in the
/// same transaction. Answers `None` if the payee is another step's by now, which
/// read the account later.
async fn know_bank(
    pool: &PgPool,
    turn: &Turn,
    bank: Option<&str>,
    now: i64,
) -> Result<Option<i64>, Error> {
    let mut tx = begin(pool).await?;
    let known: Option<(Option<String>, Option<i64>, Option<String>)> = sqlx::query_as(
        "SELECT bank, bank_since, encode(account, 'hex') FROM payments.payees \
         WHERE payee = $1 AND payout_try = $2 FOR UPDATE",
    )
    .bind(turn.payee)
    .bind(now.saturating_add(LEASE))
    .fetch_optional(&mut *tx)
    .await?;
    let Some((known, since, recipient)) = known else {
        return Ok(None);
    };
    if bank.is_none() || known.as_deref() == bank {
        let since = since.unwrap_or(now);
        return Ok(Some(since.saturating_add(NEW_BANK)));
    }
    sqlx::query("UPDATE payments.payees SET bank = $2, bank_since = $3 WHERE payee = $1")
        .bind(turn.payee)
        .bind(bank)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    let opens_at = now.saturating_add(NEW_BANK);
    // Nobody is left to tell once the account is deleted.
    if let Some(recipient) = recipient {
        let told = PayoutBankChanged {
            recipient,
            since: now.unsigned_abs(),
            opens_at: opens_at.unsigned_abs(),
        };
        let told = publish(&mut tx, &told).await;
        told.map_err(|_| Error::Internal("publishing an event failed"))?;
    }
    tx.commit().await?;
    Ok(Some(opens_at))
}

/// What the payee's payments say of the balance.
#[derive(Default)]
struct Held {
    /// What stays, whatever the time: it is undecided or about to go back.
    firm: i64,
    /// What stays until money has to leave: the hub asks for it each day, but
    /// the money it was has left.
    refused: i64,
    /// When each payment was opened, and what of it can leave. The first one
    /// could not leave for longest, because it came or was decided last.
    free: Vec<(i64, Uuid, i64)>,
    /// Whether there are payments whose money may be on its way there.
    is_recent: bool,
    /// The oldest payment whose money the hub is taking back because it is
    /// undecided at its time.
    stuck: Option<Uuid>,
}

impl Held {
    /// The oldest payment of which `balance` holds something, after its time:
    /// a payout took all that could leave then. `None` if the payments explain
    /// less.
    fn oldest(&self, balance: i64) -> Option<(i64, Uuid)> {
        let mut left = balance;
        let there = self.free.iter().take_while(|(_, _, amount)| {
            let is_there = left > 0;
            left = left.saturating_sub(*amount);
            is_there
        });
        let there = there.filter(|(_, _, amount)| *amount > 0);
        let oldest = there.map(|(opened_at, id, _)| (*opened_at, *id)).min();
        oldest.filter(|_| left <= 0)
    }
}

/// Adds up what has to stay of `balance`. Takes back what is still undecided
/// when it would have to leave. Answers `None` while the hub does not know
/// what became of a transfer: `balance` may hold it.
async fn hold(
    pool: &PgPool,
    payee: Uuid,
    balance: i64,
    time: UnixTime,
) -> Result<Option<Held>, Error> {
    let now = seconds(time);
    let is_open = "SELECT EXISTS (SELECT FROM payments.transfer_intents \
                   WHERE payee = $1 AND state = 'sent')";
    if sqlx::query_scalar(is_open)
        .bind(payee)
        .fetch_one(pool)
        .await?
    {
        return Ok(None);
    }
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT p.id FROM payments.transfer_intents i JOIN payments.payments p ON p.id = payment_id \
         WHERE i.payee = $1 AND transfer_id IS NOT NULL \
             AND (reverse_from IS NOT NULL OR greatest(opened_at, sent_at, held_at) > $2 \
                 OR give_back OR no_refund = 'refused' OR EXISTS (SELECT FROM payments.claims \
                     WHERE payment_id = p.id \
                         AND stage IN ('pending', 'failed', 'inquiry', 'open', 'lost'))) \
         GROUP BY p.id ORDER BY max(greatest(sent_at, held_at)) DESC, p.id DESC",
    )
    .bind(payee)
    .bind(now.saturating_sub(LOOK_BACK))
    .fetch_all(pool)
    .await?;
    let mut held = Held {
        is_recent: !ids.is_empty(),
        ..Held::default()
    };
    for id in ids {
        let book = book(&mut *pool.acquire().await?, id).await?;
        let sent = book.sent(payee, now);
        let is_late = book.opened_at <= now.saturating_sub(PAY_BY);
        // Once its own money has left, that of others does not wait past here.
        if !is_late || sent.undecided <= balance.saturating_sub(held.firm) {
            if is_late && sent.undecided > 0 {
                change(pool, id, time, |book, now| book.recall(payee, now)).await?;
                held.stuck = Some(id);
            }
            held.firm = held.firm.saturating_add(sent.undecided);
        }
        held.firm = held.firm.saturating_add(sent.goes_back);
        held.refused = held.refused.saturating_add(sent.refused);
        let stays = [sent.undecided, sent.goes_back, sent.refused];
        if stays.iter().any(|amount| *amount > 0) {
            let hold = "UPDATE payments.transfer_intents SET held_at = $3 \
                        WHERE payment_id = $1 AND payee = $2";
            let hold = sqlx::query(hold).bind(id).bind(payee).bind(now);
            hold.execute(pool).await?;
        }
        let free = stays.into_iter().fold(sent.all, i64::saturating_sub);
        held.free.push((book.opened_at, id, free));
    }
    Ok(Some(held))
}

/// Stores what the provider says of a payout, and tells the payee once if
/// their bank returned it. `bank` is where the account's payouts go now.
async fn store(
    pool: &PgPool,
    payee: Uuid,
    payout: &Payout,
    bank: Option<&str>,
) -> Result<(), Error> {
    let amount = i64::try_from(payout.amount.amount());
    let amount = amount.map_err(|_| Error::Internal("an amount is too large"))?;
    if payout.amount.currency() != CURRENCY {
        return Ok(());
    }
    // One that failed before the hub knew it may have gone to another bank.
    let bank = bank.filter(|_| payout.status != PayoutStatus::Failed);
    let mut tx = begin(pool).await?;
    let changed: Option<(Uuid, bool)> = sqlx::query_as(
        "INSERT INTO payments.payouts AS p (payout, payee, amount, status, bank, made_at) \
         VALUES ($1, $2, $3, $4::jsonb #>> '{}', $5, $6) \
         ON CONFLICT (payout) DO UPDATE SET status = EXCLUDED.status \
             WHERE p.status NOT IN (EXCLUDED.status, 'failed') \
         RETURNING id, status = 'failed'",
    )
    .bind(payout.id.as_str())
    .bind(payee)
    .bind(amount)
    .bind(Jsonb(payout.status))
    .bind(bank)
    .bind(payout.created_at)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((id, true)) = changed {
        let recipient = "SELECT encode(account, 'hex') FROM payments.payees \
                         WHERE payee = $1 AND account IS NOT NULL";
        let recipient = sqlx::query_scalar(recipient).bind(payee);
        if let Some(recipient) = recipient.fetch_optional(&mut *tx).await? {
            let payout = hex(id.as_bytes());
            let told = publish(&mut tx, &PayoutFailed { payout, recipient }).await;
            told.map_err(|_| Error::Internal("publishing an event failed"))?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Has the worker look at a connected account now: it changed, or one of the
/// transfers to it or of its payouts did.
pub(crate) async fn look_at(
    conn: &mut PgConnection,
    id: &ConnectedAccountId,
) -> Result<(), sqlx::Error> {
    let look = "UPDATE payments.payees SET payout_try = 0 WHERE connected_account = $1";
    let look = sqlx::query(look).bind(id.as_str());
    look.execute(conn).await.map(|_| ())
}

/// What leaves the caller's account at the provider for their bank.
#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct PayoutList {
    /// Why money there is not on its way yet. `null` if none is there.
    next: Option<NextPayout>,
    /// From how many euro cents on it leaves within the month.
    #[serde(default)]
    #[schema(required)]
    enough: u32,
    /// Since when the hub knows the bank account that money goes to now, and
    /// from when on money can go there, 14 days later, in Unix seconds. `null`
    /// until the provider has one.
    #[serde(default)]
    #[schema(required)]
    bank: Option<PayoutBank>,
    /// The 100 newest payouts, the newest first.
    pub(crate) payouts: Vec<PayoutView>,
}

#[derive(Serialize, Deserialize, ToSchema)]
struct PayoutBank {
    since: i64,
    opens_at: i64,
}

#[derive(Serialize, Deserialize, ToSchema)]
struct NextPayout {
    wait: PayoutWait,
    /// When it leaves at the latest, in Unix seconds, or for `new_bank` the
    /// time before which it does not. `null` while something has to change
    /// first.
    at: Option<i64>,
}

/// One payout to the caller's bank.
#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct PayoutView {
    /// 32 lowercase hex digits. A notification of a returned payout names it.
    id: String,
    /// In euro cents.
    amount: i64,
    /// When it was made, in Unix seconds.
    made_at: i64,
    status: PayoutStatus,
}

/// What the payee `account` reads, with at most `limit` payouts.
pub(crate) async fn list(
    conn: &mut PgConnection,
    account: &AccountId,
    limit: Option<i64>,
) -> Result<Option<PayoutList>, sqlx::Error> {
    let list = "SELECT jsonb_build_object('next', CASE WHEN payout_wait IS NOT NULL THEN \
                        jsonb_build_object('wait', payout_wait, 'at', payout_at) END, \
                    'bank', CASE WHEN bank IS NOT NULL THEN \
                        jsonb_build_object('since', bank_since, 'opens_at', bank_since + $3) END, \
                    'payouts', (SELECT coalesce(jsonb_agg(p), '[]') FROM ( \
                        SELECT replace(id::text, '-', '') AS id, amount, made_at, status FROM payments.payouts \
                        WHERE payee = y.payee ORDER BY made_at DESC, payout DESC LIMIT $2) p)) \
                FROM payments.payees y WHERE account = $1";
    let list = sqlx::query_scalar(list).bind(&account.as_bytes()[..]);
    let list = list.bind(limit).bind(NEW_BANK);
    let list = list.fetch_optional(conn).await?;
    Ok(list.map(|Jsonb(list)| list))
}

/// The payouts to the caller's bank, or to that of an organisation of theirs,
/// and when the next one leaves.
///
/// Only the account itself reads them, and the owners of an organisation.
#[utoipa::path(
    get, path = "/payouts", tag = "payments",
    params(("organisation" = Option<String>, Query, description = "The organisation, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The payouts.", body = PayoutList),
        (status = 503, description = "`payments_off`: the hub has no payment provider.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
        NotItsOwner,
    ),
)]
pub(crate) async fn list_payouts(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<PayoutList>, Failure> {
    let enough = service(&state)?.payout_from;
    organisation_query::<Code>(&signed)?;
    let account = recipients::reading(&state, &signed).await?;
    let mut tx = begin_read_as::<Code>(state.pool(), standing(&state)?, &account).await?;
    let list = list(&mut tx, &account, Some(SHOWN)).await?;
    let nothing = || PayoutList {
        next: None,
        enough,
        bank: None,
        payouts: Vec::new(),
    };
    let list = list.unwrap_or_else(nothing);
    Ok(Json(PayoutList { enough, ..list }))
}
