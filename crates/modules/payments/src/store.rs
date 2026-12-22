//! The tables, and the one way anything enters them.
//!
//! # Locks
//!
//! [`apply`] is one transaction at `READ COMMITTED`. It stores the event's
//! id, then locks the payment's row, then reads the payment's entries,
//! claims and intents, so it sees everything the last holder of the lock
//! wrote. If it answers [`Outcome::Waits`], the transaction rolls back. A
//! payout and a balance transaction belong to no payment: the unique index
//! of the ledger alone lets each in once.

use sqlx::types::Json;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use tracing::warn;
use uuid::Uuid;
use ws_core::{
    BalanceTransaction, BalanceTransactionKind, Charge, CommissionRate, Dispute, LookupError,
    Money, Payout, PayoutStatus, Refund, Transfer, TransferId, WebhookEventId,
    loggable_database_error,
};
use ws_protocol::{AccountId, UnixTime};

use crate::book::{Book, Entry};
use crate::words::{Account, Kind};

/// Why the module could not do its work. Nothing was written.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The database failed.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// The commission rate could not be read.
    #[error("commission rate: {0}")]
    Rate(#[from] LookupError),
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
            Self::Internal(what) => (*what).to_owned(),
        }
    }
}

/// Who a payment is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recipient {
    /// A person.
    Account(AccountId),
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
    /// Staff pay the supporter of this failed refund in another way. Pass it
    /// before they do: when a dispute gave the supporter the money since,
    /// nothing is entered and `staff` says so.
    RefundSettled(Refund),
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
            Self::Refund(refund) | Self::RefundSettled(refund) => refund.charge_id.as_str(),
            Self::Dispute(dispute) => dispute.charge_id.as_str(),
        }
    }
}

/// What [`apply`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The ledger holds what the object asks for.
    Applied {
        /// The payment's transfers that have to be reversed at the provider
        /// and are not yet, those the provider refused to reverse included.
        reverse: Vec<TransferId>,
        /// Why staff must look at it, for the log.
        staff: Option<&'static str>,
    },
    /// The hub acted on the event before.
    Repeated,
    /// The hub knows no settled charge for the object yet. Nothing is
    /// stored, the event's id included: read the object again later.
    Waits,
}

impl Outcome {
    const fn of(staff: Option<&'static str>) -> Self {
        Self::Applied {
            reverse: Vec::new(),
            staff,
        }
    }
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
    let payee: Option<Uuid> = match recipient {
        Recipient::Platform => None,
        Recipient::Account(account) => sqlx::query_scalar(
            "INSERT INTO payments.payees (account) VALUES ($1) \
             ON CONFLICT (account) DO UPDATE SET account = EXCLUDED.account RETURNING payee",
        )
        .bind(&account.as_bytes()[..])
        .fetch_one(&mut *conn)
        .await
        .map(Some)?,
    };
    let same = sqlx::query_scalar(
        "INSERT INTO payments.payments AS p (id, payee, amount, currency, opened_at) \
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT (id) DO UPDATE SET id = EXCLUDED.id \
         RETURNING p.payee IS NOT DISTINCT FROM $2 AND p.amount = $3 AND p.currency = $4",
    )
    .bind(id)
    .bind(payee)
    .bind(minor(amount)?)
    .bind(amount.currency().code())
    .bind(seconds(now))
    .fetch_one(conn)
    .await?;
    Ok(same)
}

/// Brings the ledger and the transfer intents of a payment to what `seen`
/// says. It converges: any number of calls in any order lead to a ledger
/// that agrees with the provider.
///
/// `event` is the provider's event that led to the read, if one did: its id
/// is stored in the same transaction. A charge that is entered now takes the
/// commission rate from `rates`.
pub async fn apply(
    pool: &PgPool,
    rates: &dyn CommissionRate,
    event: Option<&WebhookEventId>,
    seen: &Seen,
    now: UnixTime,
) -> Result<Outcome, Error> {
    let now = seconds(now);
    let Some(mut tx) = begin(pool, event, now).await? else {
        return Ok(Outcome::Repeated);
    };
    let is_charge = matches!(seen, Seen::Charge(_));
    // A charge id is never a UUID, so a name fits one of the two.
    let locked: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM payments.payments WHERE id = $1 OR charge_id = $2 FOR UPDATE",
    )
    .bind(seen.payment().parse::<Uuid>().ok())
    .bind(seen.payment())
    .fetch_optional(&mut *tx)
    .await?;
    let Some(id) = locked else {
        return Ok(if is_charge {
            let event = event.map(WebhookEventId::as_str);
            warn!(event, "payments: a charge is for no payment of the hub");
            Outcome::of(Some("the charge is for no payment of the hub"))
        } else {
            Outcome::Waits
        });
    };
    let mut book = load(&mut tx, id).await?;
    if !is_charge && !book.is_charged() {
        return Ok(Outcome::Waits);
    }
    let entered = book.entries.len();
    book.see(seen, rates.rate(&mut tx).await?, now);
    save(&mut tx, id, &book, entered, now).await?;
    tx.commit().await?;
    if let Some(why) = book.staff {
        warn!(payment = %id, why, "payments: staff must look at a payment");
    }
    let reverse = book.to_reverse().map(|id| TransferId::new(id.to_owned()));
    Ok(Outcome::Applied {
        reverse: reverse.collect(),
        staff: book.staff,
    })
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
    let Some(mut tx) = begin(pool, event, now).await? else {
        return Ok(Outcome::Repeated);
    };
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
    Ok(Outcome::of(None))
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
        | Of::ConnectedReserve => return Ok(Outcome::of(None)),
        Of::Other(_) => {
            return Ok(Outcome::of(Some("the balance moved for an unknown reason")));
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
    Ok(Outcome::of(None))
}

/// The database's clock: one clock for every process of the hub.
pub(crate) async fn clock(pool: &PgPool) -> Result<UnixTime, sqlx::Error> {
    let query = "SELECT extract(epoch FROM now())::bigint";
    let now: i64 = sqlx::query_scalar(query).fetch_one(pool).await?;
    Ok(UnixTime::from_secs(now.unsigned_abs()))
}

/// A time as the tables hold it.
fn seconds(time: UnixTime) -> i64 {
    i64::try_from(time.as_secs()).unwrap_or(i64::MAX)
}

/// An amount as the tables hold it.
fn minor(amount: Money) -> Result<i64, Error> {
    i64::try_from(amount.amount()).map_err(|_| Error::Internal("an amount is too large"))
}

/// Begins a transaction that stores the event's id, or answers `None` if the
/// hub acted on the event before.
async fn begin(
    pool: &PgPool,
    event: Option<&WebhookEventId>,
    now: i64,
) -> Result<Option<Transaction<'static, Postgres>>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    let Some(event) = event else {
        return Ok(Some(tx));
    };
    let stored = sqlx::query(
        "INSERT INTO payments.events (id, received_at) VALUES ($1, $2) ON CONFLICT DO NOTHING",
    )
    .bind(event.as_str())
    .bind(now)
    .execute(&mut *tx)
    .await?;
    Ok((stored.rows_affected() == 1).then_some(tx))
}

/// Reads the book of a payment the caller locked in an earlier statement:
/// one that waits for the lock itself would still read what was there
/// before.
async fn load(conn: &mut PgConnection, id: Uuid) -> Result<Book, sqlx::Error> {
    let Json(book) = sqlx::query_scalar(
        "SELECT to_jsonb(p) || jsonb_build_object( \
             'entries', (SELECT coalesce(jsonb_agg(e ORDER BY e.id), '[]') \
                 FROM payments.entries e WHERE e.payment_id = p.id), \
             'claims', (SELECT coalesce(jsonb_object_agg(c.id, c.stage), '{}') \
                 FROM payments.claims c WHERE c.payment_id = p.id), \
             'intents', (SELECT coalesce(jsonb_agg(i ORDER BY i.id), '[]') \
                 FROM payments.transfer_intents i WHERE i.payment_id = p.id)) \
         FROM payments.payments p WHERE p.id = $1",
    )
    .bind(id)
    .fetch_one(conn)
    .await?;
    Ok(book)
}

/// Writes the book back: the entries after the first `entered`, and the
/// rest as it is now.
async fn save(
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
    sqlx::query("UPDATE payments.payments SET charge_id = $2 WHERE id = $1")
        .bind(id)
        .bind(&book.charge_id)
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
             (id, payment_id, amount, state, due_at, transfer_id) \
         SELECT id, $2, amount, state, due_at, transfer_id \
         FROM jsonb_populate_recordset(NULL::payments.transfer_intents, $1) \
         ON CONFLICT (id) DO UPDATE \
             SET state = EXCLUDED.state, transfer_id = EXCLUDED.transfer_id",
    )
    .bind(Json(&book.intents))
    .bind(id)
    .execute(conn)
    .await?;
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
