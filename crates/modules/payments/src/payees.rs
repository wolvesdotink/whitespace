//! What the hub keeps about someone who receives money, a person or an
//! organisation: the row of
//! `payments.payees`, its part of the account export, and its deletion.
//!
//! Once the row exists, every write but the deletion names the payee or the
//! connected account, so none brings a deleted name back.

use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::types::Json;
use sqlx::{Error, PgConnection, PgPool};
use uuid::Uuid;
use ws_core::{
    AccountDeleted, AccountExport, AccountStanding, AccountStatus, AppState, BlockCheck,
    ConnectedAccountId, Delivery, ExportError, ExportFuture, ExportSink, Subscription,
    loggable_database_error,
};
use ws_protocol::{AccountId, UnixTime};

use crate::book::{NOT_MADE, SAME_KEY};
use crate::lists::ReceivedView;
use crate::monthly;
use crate::parts::{self, PartPaymentView};
use crate::payouts;
use crate::store::seconds;
use crate::support::{self, Side, Support, SupportView};
use crate::years;

/// How many payments the export reads at once.
const EXPORT_PAGE: i64 = 100;

/// Each share an account had in the splits of projects, from when until when. A
/// split that changes nothing for them makes none.
const SHARES: &str = "WITH states AS ( \
         SELECT project, version, since, CASE WHEN shares ? payee::text THEN \
             shares -> payee::text || jsonb_build_object('of', fund + \
                 (SELECT sum((value ->> 'share')::bigint) FROM jsonb_each(shares))) END AS mine \
         FROM payments.payees CROSS JOIN payments.splits s \
         WHERE account = $1 AND EXISTS (SELECT FROM payments.splits o \
             WHERE o.project = s.project AND o.shares ? payee::text)), \
     changes AS (SELECT * FROM (SELECT *, lag(mine) OVER w AS earlier FROM states \
             WINDOW w AS (PARTITION BY project ORDER BY version)) c \
         WHERE mine IS DISTINCT FROM earlier) \
     SELECT data FROM (SELECT project, version, mine, mine || jsonb_build_object( \
             'project', replace(project::text, '-', ''), 'since', since, \
             'until', lead(since) OVER (PARTITION BY project ORDER BY version)) AS data \
         FROM changes) d WHERE mine IS NOT NULL ORDER BY project, version";

/// The row of a person who made the statement, or of an organisation for which
/// an owner did.
#[derive(Deserialize)]
pub(crate) struct Payee {
    pub(crate) payee: Uuid,
    pub(crate) stated_at: i64,
    words: i32,
    pub(crate) country: String,
    /// The statement says it. The row of an organisation that only has a share
    /// or paid for a part, without one, still says `false`.
    pub(crate) organisation: bool,
    pub(crate) attempt: i32,
    pub(crate) connected_account: Option<String>,
    pub(crate) state: AccountStatus,
    total_public: Option<bool>,
    /// All goals, the oldest first. Only [`find`] reads them.
    #[serde(default)]
    goals: serde_json::Value,
    /// Whether everybody may read who supports them. Only [`find`] reads it.
    #[serde(default)]
    pub(crate) supporters_shown: bool,
}

/// The row of `account`, if somebody made the statement.
pub(crate) async fn find(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<Payee>, Error> {
    let row = "SELECT to_jsonb(p) || jsonb_build_object('goals', ( \
                   SELECT coalesce(jsonb_agg(to_jsonb(g) - '{payee,project,set_by}'::text[] ORDER BY set_at, id), '[]') \
                   FROM payments.goals g WHERE g.payee = p.payee), \
                   'supporters_shown', EXISTS ( \
                       SELECT FROM payments.supporter_lists WHERE recipient = p.payee)) \
               FROM payments.payees p \
               WHERE account = $1 AND stated_at IS NOT NULL";
    let row = sqlx::query_scalar(row).bind(&account.as_bytes()[..]);
    Ok(row.fetch_optional(conn).await?.map(|Json(payee)| payee))
}

/// The payee of each account, who get a row if they have none. The caller has
/// locked their standing, so none of them is deleted.
pub(crate) async fn payees_of(
    conn: &mut PgConnection,
    accounts: &[AccountId],
) -> Result<Vec<(AccountId, Uuid)>, Error> {
    let rows: Vec<([u8; 16], Uuid)> = sqlx::query_as(
        "INSERT INTO payments.payees AS p (account) \
         SELECT account FROM unnest($1::bytea[]) AS account ORDER BY account \
         ON CONFLICT (account) DO UPDATE SET account = EXCLUDED.account \
         RETURNING account, payee",
    )
    .bind(
        accounts
            .iter()
            .map(|a| a.as_bytes().to_vec())
            .collect::<Vec<_>>(),
    )
    .fetch_all(conn)
    .await?;
    let rows = rows.into_iter();
    Ok(rows
        .map(|(account, payee)| (AccountId::from_bytes(account), payee))
        .collect())
}

/// Stores the statement for `account`, of which the first one stays: the
/// version of the words, the country, and for an organisation who made it.
pub(crate) async fn store_statement(
    conn: &mut PgConnection,
    account: &AccountId,
    (words, country, by): (i32, &str, Option<AccountId>),
) -> Result<Payee, Error> {
    let row = "INSERT INTO payments.payees AS p \
                   (account, stated_at, words, country, stated_by, organisation) \
               VALUES ($1, extract(epoch FROM now())::bigint, $2, $3, $4, $4 IS NOT NULL) \
               ON CONFLICT (account) DO UPDATE SET \
                   stated_by = CASE WHEN p.stated_at IS NULL THEN EXCLUDED.stated_by \
                       ELSE p.stated_by END, \
                   organisation = EXCLUDED.organisation, \
                   stated_at = coalesce(p.stated_at, EXCLUDED.stated_at), \
                   words = coalesce(p.words, EXCLUDED.words), \
                   country = coalesce(p.country, EXCLUDED.country) \
               RETURNING to_jsonb(p)";
    let row = sqlx::query_scalar(row).bind(&account.as_bytes()[..]);
    let row = row.bind(words).bind(country);
    let row = row.bind(by.map(|by| by.as_bytes().to_vec()));
    let Json(payee) = row.fetch_one(conn).await?;
    Ok(payee)
}

/// Lets the caller ask the provider for an account in the attempt it answers,
/// but not while it is open what became of the last call. The windows are those
/// of a transfer. The caller read `now`, then found no account of this payee.
pub(crate) async fn begin_attempt(
    pool: &PgPool,
    payee: &Payee,
    now: UnixTime,
) -> Result<Option<i32>, Error> {
    let now = seconds(now);
    let begin = "UPDATE payments.payees SET \
                     attempt = CASE WHEN asked_at > $3 THEN attempt ELSE attempt + 1 END, \
                     asked_at = CASE WHEN asked_at > $3 THEN asked_at ELSE $5 END \
                 WHERE payee = $1 AND asked_at <= $5 \
                     AND (asked_at > $3 OR (asked_at <= $4 AND attempt = $2)) \
                 RETURNING attempt";
    let begin = sqlx::query_scalar(begin).bind(payee.payee);
    let begin = begin.bind(payee.attempt).bind(now.saturating_sub(SAME_KEY));
    let begin = begin.bind(now.saturating_sub(NOT_MADE)).bind(now);
    begin.fetch_optional(pool).await
}

/// Stores the connected account of a payee who has none, and answers the one
/// they have now. `status` is what the provider said of an account it already
/// had: the hub did not know the account when the provider told it of changes.
pub(crate) async fn connect(
    pool: &PgPool,
    payee: Uuid,
    connected: &ConnectedAccountId,
    status: AccountStatus,
) -> Result<ConnectedAccountId, Error> {
    let store = "UPDATE payments.payees SET connected_account = coalesce(connected_account, $2), \
                     state = CASE WHEN connected_account IS NULL THEN $3::jsonb #>> '{}' \
                             ELSE state END \
                 WHERE payee = $1 RETURNING connected_account";
    let store = sqlx::query_scalar(store).bind(payee);
    let stored = store
        .bind(connected.as_str())
        .bind(Json(status))
        .fetch_one(pool)
        .await?;
    Ok(ConnectedAccountId::new(stored))
}

/// Begins a read of a connected account at the provider. Answers its number,
/// or `None` for an account the hub does not know.
pub(crate) async fn begin_read(
    pool: &PgPool,
    connected: &ConnectedAccountId,
) -> Result<Option<i64>, Error> {
    let begin = "UPDATE payments.payees SET reads = reads + 1 WHERE connected_account = $1 \
                 RETURNING reads";
    let begin = sqlx::query_scalar(begin).bind(connected.as_str());
    begin.fetch_optional(pool).await
}

/// Stores what the read `number` answered, unless one that began later has.
pub(crate) async fn end_read(
    pool: &PgPool,
    connected: &ConnectedAccountId,
    number: i64,
    state: AccountStatus,
) -> Result<(), Error> {
    let end = "UPDATE payments.payees SET state = $3::jsonb #>> '{}', state_read = $2 \
               WHERE connected_account = $1 AND state_read < $2";
    let end = sqlx::query(end).bind(connected.as_str()).bind(number);
    end.bind(Json(state)).execute(pool).await.map(|_| ())
}

/// The handler of `identity.account_deleted`: takes the account off its row,
/// and hands to the worker, which can wait for the provider, its payments that
/// are still open and those for parts it was to deliver that are not live.
pub(crate) fn erase_on_deletion() -> Subscription {
    let handler = |state: AppState, delivery: Delivery<AccountDeleted>| async move {
        let account = delivery
            .event
            .account_id()
            .ok_or("the event names nobody")?;
        // The event can arrive late, and what fell due meanwhile was not due
        // when the person left. The rows are locked in the same order as by a
        // closing, so the two cannot deadlock.
        let erase = "WITH stated AS (UPDATE payments.payees SET stated_by = NULL \
                         WHERE stated_by = $1), \
                     gone AS (UPDATE payments.payees \
                         SET account = NULL, stated_by = NULL, deleted_at = $2 \
                         WHERE account = $1 RETURNING payee), \
                     goal AS (UPDATE payments.goals SET ended_at = $2 \
                         WHERE ended_at IS NULL AND payee IN (SELECT payee FROM gone)), \
                     setter AS (UPDATE payments.goals SET set_by = NULL WHERE set_by = $1), \
                     list AS (DELETE FROM payments.supporter_lists \
                         WHERE recipient IN (SELECT payee FROM gone)), \
                     open AS (SELECT payment FROM payments.support s \
                         JOIN payments.payments p ON p.id = payment \
                         WHERE charge_id IS NULL AND NOT ended AND payment IN ( \
                             SELECT payment FROM payments.support JOIN gone ON giver = payee \
                             UNION ALL SELECT id FROM payments.payments JOIN gone USING (payee)) \
                         ORDER BY payment FOR UPDATE OF s), \
                     parts AS (SELECT payment FROM payments.parts s \
                         JOIN payments.payments p ON p.id = payment \
                         WHERE charge_id IS NULL AND NOT ended AND EXISTS ( \
                             SELECT FROM gone WHERE gone.payee IN (giver, p.payee)) \
                         ORDER BY payment FOR UPDATE OF s), \
                     part AS (UPDATE payments.parts s SET next_try = 0 FROM parts \
                         WHERE s.payment = parts.payment), \
                     undone AS (UPDATE payments.transfer_intents SET next_try = 0 \
                         WHERE state = 'held' AND payment_id IN ( \
                             SELECT id FROM payments.payments JOIN gone USING (payee) \
                             JOIN payments.parts ON payment = id AND live_at IS NULL)), \
                     monthly AS (SELECT id FROM payments.monthly \
                         WHERE ended_at IS NULL AND id IN ( \
                             SELECT monthly FROM payments.months JOIN gone ON giver = payee \
                             UNION ALL SELECT id FROM payments.payments JOIN gone USING (payee)) \
                         ORDER BY id FOR UPDATE), \
                     months AS (UPDATE payments.monthly m SET next_try = 0 FROM monthly \
                         WHERE m.id = monthly.id) \
                     UPDATE payments.support s SET next_try = 0 FROM open \
                     WHERE s.payment = open.payment";
        let erase = sqlx::query(erase).bind(&account.as_bytes()[..]);
        let erase = erase.bind(delivery.occurred_at.unix_timestamp());
        let erased = erase.execute(state.pool()).await.map(|_| ());
        erased.map_err(|error| loggable_database_error(&error).into())
    };
    Subscription::new("erase_payee", handler)
}

/// The section `payments` of the account export, see the README.
pub(crate) struct PaymentsExport;

impl AccountExport for PaymentsExport {
    fn section(&self) -> &'static str {
        "payments"
    }

    fn export<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        standing: &'a dyn AccountStanding,
        _: Option<&'a dyn BlockCheck>,
        account: &'a AccountId,
        sink: &'a mut ExportSink,
    ) -> ExportFuture<'a> {
        Box::pin(async move {
            if let Some(payee) = find(conn, account).await? {
                let data = json!({
                    "stated_at": payee.stated_at, "words": payee.words, "country": payee.country,
                    "connected_account": payee.connected_account, "state": payee.state,
                    "total_public": payee.total_public, "goals": payee.goals,
                    "supporters_shown": payee.supporters_shown,
                });
                sink.record("recipient", &data).await?;
            }
            // A member of a project can be owed a part before they set up receiving.
            for year in years::years(conn, account).await? {
                sink.record("received_year", &year).await?;
            }
            let stated: Vec<Json<Value>> = sqlx::query_scalar(
                "SELECT jsonb_build_object('organisation', encode(account, 'hex'), \
                     'stated_at', stated_at, 'words', words, 'country', country) \
                 FROM payments.payees WHERE stated_by = $1 ORDER BY stated_at, payee",
            )
            .bind(&account.as_bytes()[..])
            .fetch_all(&mut *conn)
            .await?;
            for Json(stated) in stated {
                sink.record("organisation_statement", &stated).await?;
            }
            monthly::export(conn, standing, account, EXPORT_PAGE, sink).await?;
            for payout in payouts::list(conn, account, None)
                .await?
                .into_iter()
                .flat_map(|l| l.payouts)
            {
                sink.record("payout", &json!(payout)).await?;
            }
            let shares: Vec<Json<Value>> = sqlx::query_scalar(SHARES)
                .bind(&account.as_bytes()[..])
                .fetch_all(&mut *conn)
                .await?;
            for Json(share) in shares {
                sink.record("project_share", &share).await?;
            }
            // What became of the goal belongs to the project, which they can have left.
            let goals: Vec<Json<Value>> = sqlx::query_scalar(
                "SELECT jsonb_build_object('project', replace(project::text, '-', ''), 'id', id, \
                     'amount', amount, 'set_at', set_at) \
                 FROM payments.goals WHERE set_by = $1 ORDER BY set_at, id",
            )
            .bind(&account.as_bytes()[..])
            .fetch_all(&mut *conn)
            .await?;
            for Json(goal) in goals {
                sink.record("project_goal", &goal).await?;
            }
            for side in [Side::Gave, Side::Got(&[])] {
                let mut after = None;
                loop {
                    let from = (after, None);
                    let page = support::list(conn, standing, (account, side), from, EXPORT_PAGE);
                    let page = page.await?;
                    let Some(last) = page.last() else {
                        break;
                    };
                    after = Some(last.position());
                    for support in page {
                        export_support(conn, side, support, sink).await?;
                    }
                }
            }
            let mut after = None;
            loop {
                let page = parts::list(conn, standing, account, after, EXPORT_PAGE).await?;
                let Some(last) = page.last() else {
                    break;
                };
                after = Some(last.position());
                for part in page {
                    let payment = PartPaymentView::of(part, conn).await?;
                    sink.record("part_payment", &payment).await?;
                }
            }
            Ok(())
        })
    }
}

/// Writes a payment for the side that asked: what its list answers, and for
/// the giver also the version of the words they stated.
async fn export_support(
    conn: &mut PgConnection,
    side: Side<'_>,
    support: Support,
    sink: &mut ExportSink,
) -> Result<(), ExportError> {
    let (currency, words) = (support.currency.clone(), support.words);
    if side == Side::Gave {
        let payment = SupportView::of(support, conn).await?;
        let data = json!({"currency": currency, "words": words, "payment": payment});
        sink.record("support_given", &data).await
    } else {
        let payment = ReceivedView::of(support, &[], conn).await?;
        let data = json!({"currency": currency, "payment": payment});
        sink.record("support_received", &data).await
    }
}
