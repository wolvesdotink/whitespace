//! The tables, and the one way anything enters them.
//!
//! # Locks
//!
//! [`apply`] and [`change`] are one transaction at `READ COMMITTED` each.
//! `apply` stores the event's id, then locks the payment's row, then reads the payment's entries,
//! claims and intents, so it sees everything the last holder of the lock
//! wrote. If it answers [`Outcome::Waits`], the transaction rolls back. A
//! payout and a balance transaction belong to no payment: the unique index
//! of the ledger alone lets each in once.

use std::collections::BTreeSet;

use serde::Deserialize;
use sqlx::types::Json;
use sqlx::{Connection, PgConnection, PgExecutor, PgPool, Postgres, Transaction};
use tracing::warn;
use uuid::Uuid;
use ws_core::{
    AppState, BalanceTransaction, BalanceTransactionKind, BasisPoints, Charge, CollaborationChange,
    CollaborationChanged, Dispute, LookupError, Money, Payout, PayoutStatus, ProviderError, Refund,
    SupportReceived, SupportWentBack, Transfer, WebhookEventId, hex, loggable_database_error,
    publish,
};
use ws_protocol::{AccountId, UnixTime};

use crate::book::{Book, Entry, GIVE_UP, PART_GIVE_UP, REVERSE_FOR};
use crate::parts;
use crate::payees::payees_of;
use crate::payouts::{self, TELL_OF_PART, TELL_STAFF};
use crate::split::in_force;
use crate::words::{Account, Kind, State};
use crate::{PaymentService, log_word};

/// Why the module could not do its work. Nothing was written.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The database failed.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// The commission rate could not be read.
    #[error("commission rate: {0}")]
    Rate(#[from] LookupError),
    /// The provider gave no answer to work with.
    #[error("provider: {0}")]
    Provider(#[from] ProviderError),
    /// The stored records contradict each other.
    #[error("{0}")]
    Internal(&'static str),
}

impl Error {
    /// What the log may say of it: no value of a statement.
    pub(crate) fn loggable(&self) -> String {
        match self {
            Self::Database(error) | Self::Rate(LookupError::Database(error)) => {
                loggable_database_error(error)
            }
            Self::Rate(_) => "the commission rate could not be read".to_owned(),
            Self::Provider(error) => format!("provider: {}", log_word(error)),
            Self::Internal(what) => (*what).to_owned(),
        }
    }
}

/// Who a payment is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recipient {
    /// A person.
    Account(AccountId),
    /// A project, whose members and fund share it.
    Project([u8; 16]),
    /// The platform itself: no commission and no transfer.
    Platform,
}

/// What the caller read from the provider, or did there.
///
/// Read the object outside any transaction, and call [`apply`] after. Of two
/// calls the older read may come last: it changes nothing the newer one did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seen {
    /// A charge.
    Charge(Charge),
    /// A transfer, with its reversal if there is one.
    Transfer(Transfer),
    /// The provider refused to reverse this transfer.
    ReversalRefused(Transfer),
    /// A refund.
    Refund(Refund),
    /// A dispute or an inquiry.
    Dispute(Dispute),
}

impl Seen {
    /// What names the payment: its id, which the hub gave the charge as
    /// `transfer_group`, or the charge.
    fn payment(&self) -> &str {
        match self {
            Self::Charge(charge) => charge.transfer_group.as_deref().unwrap_or_default(),
            Self::Transfer(transfer) | Self::ReversalRefused(transfer) => &transfer.transfer_group,
            Self::Refund(refund) => refund.charge_id.as_str(),
            Self::Dispute(dispute) => dispute.charge_id.as_str(),
        }
    }
}

/// What [`apply`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The ledger holds what the object asks for.
    Applied {
        /// Why staff must look at it. The log and [`needs_staff`] say so too.
        staff: Option<&'static str>,
    },
    /// The hub acted on the event before.
    Repeated,
    /// The hub knows no settled charge for the object yet. Nothing is
    /// stored, the event's id included: read the object again later.
    Waits,
}

/// Stores the payment `id` of `amount`, before its checkout exists. A repeat
/// changes nothing. Answers `false` if the id stands for another payment.
///
/// It runs on the caller's transaction, in which the caller has checked the
/// amount and locked the recipient's standing.
pub async fn open_payment(
    conn: &mut PgConnection,
    id: Uuid,
    recipient: Recipient,
    amount: Money,
    now: UnixTime,
) -> Result<bool, Error> {
    let project = match recipient {
        Recipient::Project(project) => Some(Uuid::from_bytes(project)),
        Recipient::Account(_) | Recipient::Platform => None,
    };
    let payee: Option<Uuid> = match recipient {
        Recipient::Project(_) | Recipient::Platform => None,
        Recipient::Account(account) => {
            let payees = payees_of(&mut *conn, &[account]).await?;
            payees.first().map(|(_, payee)| *payee)
        }
    };
    let same = sqlx::query_scalar(
        "INSERT INTO payments.payments AS p (id, payee, amount, currency, opened_at, project) \
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (id) DO UPDATE SET id = EXCLUDED.id \
         RETURNING p.payee IS NOT DISTINCT FROM $2 AND p.amount = $3 AND p.currency = $4 \
             AND p.project IS NOT DISTINCT FROM $6",
    )
    .bind(id)
    .bind(payee)
    .bind(minor(amount)?)
    .bind(amount.currency().code())
    .bind(seconds(now))
    .bind(project)
    .fetch_one(conn)
    .await?;
    Ok(same)
}

/// The 100 oldest payments staff must look at, or `only` one, each with a
/// reason: what [`apply`] could not decide, a transfer the provider refused,
/// one it refused to reverse until the hub stopped asking, money the payee
/// cannot receive although they keep a part of it, and money that is still in
/// their account at the provider shortly before it must have left.
pub async fn needs_staff(
    conn: &mut PgConnection,
    only: Option<Uuid>,
    now: UnixTime,
) -> Result<Vec<(Uuid, String)>, Error> {
    let cases = sqlx::query_as(
        "SELECT id, why FROM payments.payments JOIN ( \
             SELECT id, staff AS why FROM payments.payments WHERE staff IS NOT NULL \
             UNION SELECT payment_id, 'transfer_refused' \
                 FROM payments.transfer_intents WHERE state = 'failed' \
             UNION SELECT payment_id, 'reversal_refused' \
                 FROM payments.transfer_intents WHERE reverse_from <= $1 \
             UNION SELECT payment_id, 'waits_for_payee' FROM payments.transfer_intents \
                 WHERE state = 'scheduled' AND due_at <= CASE WHEN payment_id IN ( \
                     SELECT payment FROM payments.parts) THEN $5 ELSE $3 END \
             UNION SELECT id, 'waits_for_payout' FROM payments.payments \
                 JOIN payments.payees ON payout_oldest = id \
                 WHERE opened_at <= CASE WHEN NOT suspended \
                     AND id IN (SELECT payment FROM payments.parts) \
                         THEN $6 ELSE $4 END) told USING (id) \
         WHERE $2 IS NULL OR id = $2 ORDER BY opened_at, id, why LIMIT 100",
    )
    .bind(seconds(now).saturating_sub(REVERSE_FOR))
    .bind(only)
    .bind(seconds(now).saturating_sub(GIVE_UP))
    .bind(seconds(now).saturating_sub(TELL_STAFF))
    .bind(seconds(now).saturating_sub(PART_GIVE_UP))
    .bind(seconds(now).saturating_sub(TELL_OF_PART))
    .fetch_all(conn)
    .await?;
    Ok(cases)
}

/// Brings the ledger and the transfer intents of a payment to what `seen`
/// says. It converges: any number of calls in any order lead to a ledger
/// that agrees with the provider.
///
/// `event` is the provider's event that led to the read, if one did: its id
/// is stored in the same transaction. A charge that is entered now takes the
/// commission rate from `service`, or for a part of signed terms the rate in
/// them, and one the hub first hears of the members of its project. The first
/// charge for such a part is an error here: only the webhook and the worker
/// know the terms.
pub async fn apply(
    pool: &PgPool,
    service: &PaymentService,
    event: Option<&WebhookEventId>,
    seen: &Seen,
    now: UnixTime,
) -> Result<Outcome, Error> {
    enter(pool, None, service, event, seen, now, false).await
}

/// Does what [`apply`] does. `is_again` says that nothing led to the read but
/// the time. Then one that changes nothing does not reopen a case that staff
/// closed: they know what it says. The first charge for a part of signed terms
/// needs the `state`, which knows whether the part can still be paid.
pub(crate) async fn enter(
    pool: &PgPool,
    state: Option<&AppState>,
    service: &PaymentService,
    event: Option<&WebhookEventId>,
    seen: &Seen,
    now: UnixTime,
    is_again: bool,
) -> Result<Outcome, Error> {
    let now = seconds(now);
    let mut tx = begin(pool).await?;
    if !is_new(&mut tx, event, now).await? {
        return Ok(Outcome::Repeated);
    }
    if let Seen::Transfer(transfer) = seen {
        // Before the payment's lock, as support and staff lock the two.
        payouts::look_at(&mut tx, &transfer.destination).await?;
    }
    let is_charge = matches!(seen, Seen::Charge(_));
    // Before the payment's lock, for the order of locks in the README.
    let is_off = is_charge && parts::off(state, &mut tx, seen.payment()).await?;
    let Some((id, mut book)) = lock(&mut tx, seen.payment()).await? else {
        return Ok(if is_charge {
            let event = event.map(WebhookEventId::as_str);
            warn!(event, "payments: a charge is for no payment of the hub");
            Outcome::Applied {
                staff: Some("no_payment"),
            }
        } else {
            Outcome::Waits
        });
    };
    if !is_charge && !book.is_charged() {
        return Ok(Outcome::Waits);
    }
    // Who belongs to the project when the hub first hears of the charge counts,
    // also when the fee comes later.
    let is_first = !book.is_charged() && book.split.is_none();
    if let (Seen::Charge(charge), Some(project), true) = (seen, book.project, is_first) {
        book.split = in_force(&mut tx, service, project, charge.created_at).await?;
    }
    let is_off = is_off && book.charge_id.is_none();
    if let Some(part) = &mut book.part {
        part.is_off = is_off;
    }
    let entered = book.entries.len();
    let (was_charged, had_gone) = (book.is_charged(), book.is_returned());
    let before = is_again.then(|| book.state());
    let rate = match &book.part {
        Some(part) => BasisPoints::new(part.commission_rate)
            .ok_or(Error::Internal("a commission is above the whole"))?,
        None => service.rates.rate(&mut tx).await?,
    };
    book.see(seen, rate, now);
    if book.staff.is_some() && before == Some(book.state()) {
        let closed = "SELECT EXISTS (SELECT FROM payments.staff_actions \
                      WHERE payment = $1 AND action = 'close_case')";
        let closed = sqlx::query_scalar(closed).bind(id).fetch_one(&mut *tx);
        if closed.await? {
            book.staff = None;
        }
    }
    save(&mut tx, id, &book, entered, now).await?;
    if is_off && book.charge_id.is_some() {
        // The part can be paid again, for what the terms say now. No month
        // follows the first one of a partnership. Two statements, so the rows are
        // locked in the order of a deletion.
        let page = "UPDATE payments.parts SET ended = true WHERE payment = $1";
        sqlx::query(page).bind(id).execute(&mut *tx).await?;
        let end = "UPDATE payments.monthly \
                   SET ended_at = $2, end_reason = 'not_renewed', next_try = 0 \
                   WHERE id = $1 AND ended_at IS NULL";
        let end = sqlx::query(end).bind(id).bind(now);
        end.execute(&mut *tx).await?;
    }
    let is_part = book.part.is_some();
    if book.is_charged() && !was_charged && !book.give_back {
        if is_part {
            tell_of_part(&mut tx, id, CollaborationChange::PartPaid).await?;
        } else {
            tell_recipients(&mut tx, service, id, &book).await?;
        }
    }
    if book.is_returned() && !had_gone {
        if is_part {
            tell_of_part(&mut tx, id, CollaborationChange::PartReturned).await?;
        } else {
            tell_of_return(&mut tx, service, id, &book).await?;
        }
    }
    tx.commit().await?;
    if let Some(why) = book.staff {
        warn!(payment = %id, why, "payments: staff must look at a payment");
    }
    Ok(Outcome::Applied { staff: book.staff })
}

/// Publishes to everybody who gets something of the payment `id` that it came:
/// its payee, or of a project each member with a part and, if the fund has one,
/// the owner. Everybody told finds the payment in their list. An organisation is
/// not told of its part of a project's money, or of the fund: its editors read
/// what it is told, and the money of a project is for its owners alone.
async fn tell_recipients(
    tx: &mut Transaction<'_, Postgres>,
    service: &PaymentService,
    id: Uuid,
    book: &Book,
) -> Result<(), Error> {
    let accounts = "SELECT encode(account, 'hex') FROM payments.payees \
                    WHERE payee = ANY($1) AND account IS NOT NULL \
                        AND NOT (organisation AND $2) ORDER BY payee";
    let accounts = sqlx::query_scalar(accounts).bind(book.payees());
    let accounts = accounts.bind(book.project.is_some());
    let accounts: Vec<String> = accounts.fetch_all(&mut **tx).await?;
    let mut recipients: BTreeSet<String> = accounts.into_iter().collect();
    if let Some(project) = book.project.filter(|_| book.has_fund()) {
        let team = service.projects.members(tx, project.as_bytes()).await?;
        let owner = team.iter().filter(|m| m.owner && !m.is_organisation);
        recipients.extend(owner.map(|owner| hex(owner.account.as_bytes())));
    }
    for recipient in recipients {
        let payment = hex(id.as_bytes());
        let told = publish(tx, &SupportReceived { payment, recipient }).await;
        told.map_err(|_| Error::Internal("publishing an event failed"))?;
    }
    Ok(())
}

/// Publishes to the giver of the payment `id`, and to everyone who has it in
/// their list of what they got, that its money went back. Whoever is both hears
/// it as the giver. An organisation is not told of a project's money, as in
/// [`tell_recipients`].
async fn tell_of_return(
    tx: &mut Transaction<'_, Postgres>,
    service: &PaymentService,
    id: Uuid,
    book: &Book,
) -> Result<(), Error> {
    let (payees, fund_waits) = book.recipients();
    let mut owner = None;
    if let Some(project) = fund_waits {
        let team = service.projects.members(tx, project.as_bytes()).await?;
        owner = team.into_iter().find(|m| m.owner && !m.is_organisation);
    }
    let accounts: Vec<(String, bool)> = sqlx::query_as(
        "SELECT encode(account, 'hex'), giver IS NOT NULL FROM payments.payees \
         LEFT JOIN payments.support ON payment = $1 AND giver = payee \
         WHERE account IS NOT NULL \
             AND (giver IS NOT NULL OR payee = ANY($2) OR account = $3) \
             AND NOT (organisation AND $4) ORDER BY payee",
    )
    .bind(id)
    .bind(payees)
    .bind(owner.map(|owner| owner.account.as_bytes().to_vec()))
    .bind(book.project.is_some())
    .fetch_all(&mut **tx)
    .await?;
    for (account, is_giver) in accounts {
        let went_back = SupportWentBack {
            payment: hex(id.as_bytes()),
            account,
            is_giver,
        };
        let told = publish(tx, &went_back).await;
        told.map_err(|_| Error::Internal("publishing an event failed"))?;
    }
    Ok(())
}

/// Publishes what became of the payment `id` for a part: to whoever delivers it
/// that it is paid, and to both sides that the money went back. Whoever delivers
/// does not hear of a charge that went straight back, since the part was never
/// paid for them.
async fn tell_of_part(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    change: CollaborationChange,
) -> Result<(), Error> {
    let sides: Vec<(String, String)> = sqlx::query_as(
        "SELECT encode(request, 'hex'), encode(account, 'hex') \
         FROM payments.parts JOIN payments.payments p ON p.id = payment \
         JOIN payments.payees y ON y.payee = p.payee AND NOT ended OR y.payee = giver AND $2 \
         WHERE p.id = $1 AND account IS NOT NULL ORDER BY y.payee",
    )
    .bind(id)
    .bind(change == CollaborationChange::PartReturned)
    .fetch_all(&mut **tx)
    .await?;
    for (request, account) in sides {
        let changed = CollaborationChanged {
            request,
            account,
            change,
        };
        let told = publish(tx, &changed).await;
        told.map_err(|_| Error::Internal("publishing an event failed"))?;
    }
    Ok(())
}

/// Changes a payment's book under its lock and stores it. Answers what
/// `with` answered.
pub(crate) async fn change<T>(
    pool: &PgPool,
    payment: Uuid,
    now: UnixTime,
    with: impl FnOnce(&mut Book, i64) -> T,
) -> Result<T, Error> {
    let mut tx = begin(pool).await?;
    let answer = change_in(&mut tx, payment, now, with).await?;
    tx.commit().await?;
    Ok(answer)
}

/// Does what [`change`] does in the caller's transaction, which has to be at
/// `READ COMMITTED`. Tells both sides of a part if it ends one of whose money a
/// dispute took some before: no refund follows that would tell them.
pub(crate) async fn change_in<T>(
    conn: &mut PgConnection,
    payment: Uuid,
    now: UnixTime,
    with: impl FnOnce(&mut Book, i64) -> T,
) -> Result<T, Error> {
    let now = seconds(now);
    let (id, mut book) = lock(conn, &payment.to_string())
        .await?
        .ok_or(Error::Internal("an intent has no payment"))?;
    let entered = book.entries.len();
    let had_gone = book.is_returned();
    let answer = with(&mut book, now);
    save(conn, id, &book, entered, now).await?;
    if book.part.is_some() && book.is_returned() && !had_gone {
        let mut tx = conn.begin().await?;
        tell_of_part(&mut tx, id, CollaborationChange::PartReturned).await?;
        tx.commit().await?;
    }
    Ok(answer)
}

/// An intent the worker has claimed.
#[derive(Debug, Deserialize)]
pub(crate) struct Claimed {
    pub(crate) id: Uuid,
    pub(crate) payment_id: Uuid,
    pub(crate) state: State,
    /// The transfer the provider confirmed.
    pub(crate) transfer_id: Option<String>,
    /// The payee's connected account.
    pub(crate) connected_account: Option<String>,
    /// The project whose fund the intent pays, if it pays one.
    pub(crate) fund_of: Option<Uuid>,
}

/// Claims the intent that has waited longest for the worker, and keeps every
/// worker from it for `lease` seconds. It is one statement, so no lock
/// outlives it.
pub(crate) async fn claim(
    pool: &PgPool,
    now: UnixTime,
    lease: i64,
) -> Result<Option<Claimed>, Error> {
    let now = seconds(now);
    let claimed: Option<Json<Claimed>> = sqlx::query_scalar(
        "UPDATE payments.transfer_intents i SET next_try = $1 + $2 \
         FROM payments.payments p, payments.transfer_intents mine \
         LEFT JOIN payments.payees y USING (payee) \
         WHERE p.id = i.payment_id AND mine.id = i.id AND i.id = ( \
             SELECT id FROM payments.transfer_intents \
             WHERE next_try <= $1 AND (state IN ('scheduled', 'sent') OR reverse_from > $3) \
             ORDER BY next_try LIMIT 1 FOR UPDATE SKIP LOCKED) \
         RETURNING to_jsonb(i) || jsonb_build_object( \
             'connected_account', y.connected_account, \
             'fund_of', CASE WHEN i.fund THEN p.project END)",
    )
    .bind(now)
    .bind(lease)
    .bind(now.saturating_sub(REVERSE_FOR))
    .fetch_optional(pool)
    .await?;
    Ok(claimed.map(|Json(claimed)| claimed))
}

/// Lets the worker leave an intent alone for `wait` seconds.
pub(crate) async fn postpone(
    pool: &PgPool,
    id: Uuid,
    now: UnixTime,
    wait: i64,
) -> Result<(), Error> {
    sqlx::query("UPDATE payments.transfer_intents SET next_try = $2 WHERE id = $1")
        .bind(id)
        .bind(seconds(now).saturating_add(wait))
        .execute(pool)
        .await?;
    Ok(())
}

/// Enters a payout of the platform's own balance, never one of a connected
/// account, and its money back when it failed. `event` is as for [`apply`].
pub async fn apply_platform_payout(
    pool: &PgPool,
    event: Option<&WebhookEventId>,
    payout: &Payout,
    now: UnixTime,
) -> Result<Outcome, Error> {
    let now = seconds(now);
    let mut tx = begin(pool).await?;
    if !is_new(&mut tx, event, now).await? {
        return Ok(Outcome::Repeated);
    }
    let amount = minor(payout.amount)?;
    let (bank, balance) = (Account::PlatformBank, Account::ProviderBalance);
    let id = payout.id.as_str();
    let left = Entry::new(Kind::PlatformPayout, id, (bank, balance), amount);
    let back = Entry::new(Kind::PlatformPayoutFailed, id, (balance, bank), amount);
    let entries: &[&Entry] = match payout.status {
        PayoutStatus::Failed => &[&left, &back],
        PayoutStatus::InTransit | PayoutStatus::Paid => &[&left],
    };
    let currency = payout.amount.currency().code();
    insert(&mut tx, None, currency, entries, now).await?;
    tx.commit().await?;
    Ok(Outcome::Applied { staff: None })
}

/// Enters a movement of the platform's balance that names no other object:
/// a fee, a negative balance or a top-up. One of a charge, a refund, a
/// transfer, a dispute or a payout enters nothing: that object does.
pub async fn apply_balance_transaction(
    pool: &PgPool,
    moved: &BalanceTransaction,
    now: UnixTime,
) -> Result<Outcome, Error> {
    use BalanceTransactionKind as Of;
    let (kind, other) = match &moved.kind {
        Of::Fee => (Kind::ProviderFee, Account::FeesPlatform),
        Of::NegativeBalance => (Kind::NegativeBalance, Account::Losses),
        Of::TopUp => (Kind::TopUp, Account::PlatformBank),
        // Their objects enter them, and a reserve stays the platform's.
        Of::Charge
        | Of::Refund
        | Of::Transfer
        | Of::TransferReversal
        | Of::Dispute
        | Of::Payout
        | Of::ConnectedReserve => return Ok(Outcome::Applied { staff: None }),
        Of::Other(_) => {
            return Ok(Outcome::Applied {
                staff: Some("unknown_movement"),
            });
        }
    };
    let change = moved.amount.saturating_sub(moved.fee);
    let accounts = if change < 0 {
        (other, Account::ProviderBalance)
    } else {
        (Account::ProviderBalance, other)
    };
    if change != 0 {
        let entry = Entry::new(kind, moved.id.as_str(), accounts, change.saturating_abs());
        let conn = &mut *pool.acquire().await?;
        insert(conn, None, moved.currency.code(), &[&entry], seconds(now)).await?;
    }
    Ok(Outcome::Applied { staff: None })
}

/// The database's clock: one clock for every process of the hub.
pub(crate) async fn clock(conn: impl PgExecutor<'_>) -> Result<UnixTime, sqlx::Error> {
    let query = "SELECT floor(extract(epoch FROM now()))::bigint";
    let now: i64 = sqlx::query_scalar(query).fetch_one(conn).await?;
    Ok(UnixTime::from_secs(now.unsigned_abs()))
}

/// A time as the tables hold it.
pub(crate) fn seconds(time: UnixTime) -> i64 {
    i64::try_from(time.as_secs()).unwrap_or(i64::MAX)
}

/// An amount as the tables hold it.
fn minor(amount: Money) -> Result<i64, Error> {
    i64::try_from(amount.amount()).map_err(|_| Error::Internal("an amount is too large"))
}

/// Begins a transaction in which a statement sees what the last holder of a
/// lock wrote.
pub(crate) async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Stores the event's id. Answers `false` if the hub acted on the event
/// before.
async fn is_new(
    conn: &mut PgConnection,
    event: Option<&WebhookEventId>,
    now: i64,
) -> Result<bool, sqlx::Error> {
    let Some(event) = event else {
        return Ok(true);
    };
    let stored = sqlx::query(
        "INSERT INTO payments.events (id, received_at) VALUES ($1, $2) ON CONFLICT DO NOTHING",
    )
    .bind(event.as_str())
    .bind(now)
    .execute(conn)
    .await?;
    Ok(stored.rows_affected() == 1)
}

/// Locks the payment that `name` names, its id or its charge, and reads its
/// book. The read is a statement after the lock: one that waits for the lock
/// itself would still read what was there before.
pub(crate) async fn lock(
    conn: &mut PgConnection,
    name: &str,
) -> Result<Option<(Uuid, Book)>, sqlx::Error> {
    // A charge id is never a UUID, so a name fits one of the two.
    let locked: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM payments.payments WHERE id = $1 OR charge_id = $2 FOR UPDATE",
    )
    .bind(name.parse::<Uuid>().ok())
    .bind(name)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(id) = locked else {
        return Ok(None);
    };
    Ok(Some((id, book(conn, id).await?)))
}

/// Reads the book of a payment that exists.
pub(crate) async fn book(conn: &mut PgConnection, id: Uuid) -> Result<Book, sqlx::Error> {
    let Json(book) = sqlx::query_scalar(
        "SELECT to_jsonb(p) || jsonb_build_object( \
             'entries', (SELECT coalesce(jsonb_agg(e ORDER BY e.id), '[]') \
                 FROM payments.entries e WHERE e.payment_id = p.id), \
             'claims', (SELECT coalesce(jsonb_object_agg(c.id, c.stage), '{}') \
                 FROM payments.claims c WHERE c.payment_id = p.id), \
             'intents', (SELECT coalesce(jsonb_agg(to_jsonb(i) || jsonb_build_object( \
                     'left', r.deleted_at, 'suspended', h.project IS NOT NULL \
                         OR coalesce(r.suspended, false), \
                     'enabled', CASE WHEN r.payee IS NOT NULL \
                         THEN r.state IS NOT DISTINCT FROM 'enabled' END) \
                     ORDER BY i.id), '[]') \
                 FROM payments.transfer_intents i LEFT JOIN payments.payees r USING (payee) \
                 WHERE i.payment_id = p.id), \
             'part', (SELECT to_jsonb(s) FROM payments.parts s WHERE s.payment = p.id), \
             'giver_left', (SELECT y.deleted_at FROM ( \
                     SELECT giver FROM payments.support WHERE payment = p.id \
                     UNION ALL SELECT giver FROM payments.parts WHERE payment = p.id) s \
                 JOIN payments.payees y ON y.payee = s.giver), \
             'stopped_at', (SELECT m.ended_at FROM payments.months s \
                 JOIN payments.monthly m ON m.id = s.monthly WHERE s.payment = p.id), \
             'payee_left', y.deleted_at, 'suspended', CASE WHEN p.project IS NULL \
                 THEN y.suspended ELSE h.project IS NOT NULL END) \
         FROM payments.payments p LEFT JOIN payments.payees y USING (payee) \
         LEFT JOIN payments.held_projects h ON h.project = p.project WHERE p.id = $1",
    )
    .bind(id)
    .fetch_one(conn)
    .await?;
    Ok(book)
}

/// Writes the book back: the entries after the first `entered`, and the
/// rest as it is now.
pub(crate) async fn save(
    conn: &mut PgConnection,
    id: Uuid,
    book: &Book,
    entered: usize,
    now: i64,
) -> Result<(), Error> {
    let new: Vec<&Entry> = book.entries.iter().skip(entered).collect();
    if insert(conn, Some(id), &book.currency, &new, now).await? != new.len() {
        return Err(Error::Internal("the ledger has an entry its payment lacks"));
    }
    // A later read can find nothing to tell, but only staff know whether an
    // earlier reason is dealt with.
    sqlx::query(
        "UPDATE payments.payments SET charge_id = $2, staff = coalesce($3, $5), \
             give_back = $4, no_refund = $6::jsonb #>> '{}', split = $7, \
             back_reason = $8::jsonb #>> '{}' \
         WHERE id = $1",
    )
    .bind(id)
    .bind(&book.charge_id)
    .bind(book.staff)
    .bind(book.give_back)
    .bind(&book.case)
    .bind(Json(book.no_refund))
    .bind(book.split.as_ref().map(Json))
    .bind(Json(book.back_reason))
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO payments.claims (id, payment_id, stage) \
         SELECT key, $2, value FROM jsonb_each_text($1) \
         ON CONFLICT (id) DO UPDATE SET stage = EXCLUDED.stage",
    )
    .bind(Json(&book.claims))
    .bind(id)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO payments.transfer_intents \
             (id, payment_id, amount, state, attempt, sent_at, due_at, next_try, transfer_id, \
              reverse_from, let_go, payee, fund, recalled) \
         SELECT id, $2, amount, state, attempt, sent_at, due_at, due_at, transfer_id, \
              reverse_from, let_go, payee, fund, recalled \
         FROM jsonb_populate_recordset(NULL::payments.transfer_intents, $1) \
         ON CONFLICT (id) DO UPDATE SET (state, attempt, sent_at, transfer_id, reverse_from, let_go, recalled) = \
             (EXCLUDED.state, EXCLUDED.attempt, EXCLUDED.sent_at, EXCLUDED.transfer_id, \
              EXCLUDED.reverse_from, EXCLUDED.let_go, EXCLUDED.recalled)",
    )
    .bind(Json(&book.intents))
    .bind(id)
    .execute(&mut *conn)
    .await?;
    if let Some(part) = &book.part {
        let part_of = "UPDATE payments.parts SET stage = $2::jsonb #>> '{}', live_at = $3, \
                           asks_since = $4, asked_days = $5 \
                       WHERE payment = $1";
        let part_of = sqlx::query(part_of).bind(id).bind(Json(part.stage));
        let part_of = part_of.bind(part.live_at).bind(part.asks_since);
        part_of.bind(part.asked_days).execute(conn).await?;
    }
    Ok(())
}

/// Adds entries and answers how many the ledger did not have.
async fn insert(
    conn: &mut PgConnection,
    payment: Option<Uuid>,
    currency: &str,
    entries: &[&Entry],
    now: i64,
) -> Result<usize, Error> {
    let added = sqlx::query(
        "INSERT INTO payments.entries \
             (id, kind, object_id, debit_account, credit_account, amount, parent, \
              commission_rate, payment_id, currency, entered_at) \
         SELECT id, kind, object_id, debit_account, credit_account, amount, parent, \
              commission_rate, $2, $3, $4 \
         FROM jsonb_populate_recordset(NULL::payments.entries, $1) \
         ON CONFLICT (kind, object_id, debit_account, credit_account) DO NOTHING",
    )
    .bind(Json(entries))
    .bind(payment)
    .bind(currency)
    .bind(now)
    .execute(conn)
    .await?;
    usize::try_from(added.rows_affected()).map_err(|_| Error::Internal("too many entries"))
}
