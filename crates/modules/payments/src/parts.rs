//! How an organisation pays for a part of signed terms or for a month of a
//! partnership, and who reads that payment. Its money waits on the platform's
//! balance until [`move_part`] or the time lets it go or gives it back.
//! Sections 6, 8 and 9 of `docs/decisions/0011-collaborations.md`.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use sqlx::types::Json as Jsonb;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;
use ws_core::{
    AccountStanding, ActingRole, AgreedParts, AgreedWork, Agreements, AppState, CheckoutId,
    CheckoutState, CollaborationChange, CollaborationChanged, Currency, LimitClass, LookupError,
    LookupFuture, Money, MonthMoney, NextMonth, OBJECT_FOR, Page, PaidMonth, PaidMonths, PaidPart,
    PaidWorkOpen, PartMoney, PartName, PartStage, PartToPay, Position, Problem, SignedRequest,
    Standing, begin_acting_on, begin_read_as, hex, limited, one_more, organisation_page_query,
    organisation_query, parse_hex, publish,
};
use ws_protocol::limits::{MAX_TERMS_PRICE, MIN_TERMS_PRICE};
use ws_protocol::{AccountId, UnixTime};

use crate::PaymentService;
use crate::book::Book;
use crate::closing::expire;
use crate::error::{Code, Failure};
use crate::onboarding::{NotItsOwner, Refusals, service, standing};
use crate::payees::payees_of;
use crate::recipients::{owners_if_open, reading};
use crate::store::{self, Error, Recipient, change_in, clock, open_payment, seconds};
use crate::support::{self, OPEN_FOR, hide_deleted, new_session, unavailable};
use crate::transfers::{ASK_AGAIN, ask};
use crate::words::{Kind, SupportState};

/// The smallest and the largest price of a part in cents: section 4 of the
/// decision.
const PRICES: std::ops::RangeInclusive<u32> = MIN_TERMS_PRICE..=MAX_TERMS_PRICE;

/// How many cents one payer can have in parts whose money the hub holds, with
/// the pages that are open. A charge that goes back costs the platform the
/// provider's fee, and this bounds what one payer can cost at once.
const MOST_HELD: i64 = 1_000_000;

pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::SupportWrite, routes!(pay)))
        .routes(limited(LimitClass::AccountRead, routes!(list_parts)))
}

/// The part to pay for, as the payer reads it in the terms.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct PartInput {
    /// The request that the terms belong to, 32 lowercase hex digits.
    request: String,
    /// The version of the terms that both sides signed.
    version: i32,
    /// The place of the part in it, from 0. Absent for a partnership: the
    /// organisation pays its first month, and the hub asks for each one after
    /// that until the partnership ends.
    index: Option<u16>,
}

#[derive(Serialize, ToSchema)]
struct PartCheckout {
    /// The payment, 32 lowercase hex digits.
    id: String,
    /// The provider's page to pay on, to open in a browser.
    url: String,
    /// Until when they can pay, in Unix seconds.
    expires_at: i64,
}

/// A payment for a part as either side reads it.
#[derive(Serialize, ToSchema)]
pub(crate) struct PartPaymentView {
    /// The payment, 32 lowercase hex digits.
    id: String,
    /// The request whose terms name the part, 32 lowercase hex digits.
    request: String,
    /// Which part it is, 64 lowercase hex digits, the same in each version of
    /// the terms. Each month of a partnership has one of its own.
    part: String,
    /// Whether it pays a month of a partnership.
    is_month: bool,
    /// Whether the reader pays. Otherwise they deliver the part.
    pays: bool,
    /// The account on the other side, 32 lowercase hex digits. `null` if it is
    /// deleted.
    other: Option<String>,
    /// The price in euro cents.
    amount: i64,
    /// The platform's commission, in euro cents. `null` until it is paid.
    commission: Option<i64>,
    /// The provider's fee, in euro cents, for whoever delivers.
    fee: Option<i64>,
    /// Neither side reads why money went back. Both read `disputed` while the
    /// payer's bank asks for it.
    state: SupportState,
    /// How much went back to the payer, in euro cents. `null` until it is paid,
    /// and while the payer's bank asks for the money.
    given_back: Option<i64>,
    /// When the payer asked for the page, in Unix seconds.
    opened_at: i64,
    /// Until when they can or could pay, in Unix seconds.
    expires_at: i64,
    /// When the hub entered the payment, in Unix seconds.
    paid_at: Option<i64>,
}

/// A payment for a part, with what it was for. The export has that with the terms.
#[derive(Serialize, ToSchema)]
struct ListedPartPayment {
    #[serde(flatten)]
    payment: PartPaymentView,
    /// The words both sides signed, in the newest version that has the part.
    /// `null` if nothing that both signed is left.
    work: Option<AgreedWork>,
}

#[derive(Serialize, ToSchema)]
struct PartPaymentList {
    /// The payments, the newest first.
    payments: Vec<ListedPartPayment>,
    /// The cursor of the next page, or `null` on the last one.
    next_cursor: Option<String>,
}

/// Pay for a part of signed terms.
///
/// An owner does it for the organisation that pays, on a device that is not
/// new. Answers the provider's page to pay on, to every owner and at each
/// repeat the same one, so nobody pays twice. The platform holds the money
/// until the part is done, or the month of a partnership.
#[utoipa::path(
    post, path = "/parts", tag = "payments",
    params(("organisation" = String, Query, description = "The organisation that pays, 32 lowercase hex digits.")),
    request_body = PartInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The page to pay on.", body = PartCheckout),
        (status = 403, description = "`paid_work_closed`: the hub is not open for paid work. \
            `device_too_new`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`part_not_found`: the organisation has no such part to pay \
            now. `organisation_not_found`: the caller owns no such organisation.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`part_paid`: it was paid, also if the money went back, or \
            a month of the partnership runs or is to follow. \
            `parts_limit_reached`: the hub holds as much of the payer as it takes. \
            `payer_not_set_up`: the provider has not checked the organisation that pays, or its \
            account there is not enabled any more. An owner sets it up at `/payments/onboarding`. \
            `cannot_receive`: it cannot be paid now. The hub does not say why.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`payments_off`: the hub has no payment provider. \
            `provider_unavailable`: it answered no page. Repeat the request.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
    ),
)]
async fn pay(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<PartCheckout>, Failure> {
    let refuse = |code, detail| Err(Failure::refuse(code, detail));
    let is_open = state.extension::<PaidWorkOpen>().is_some();
    let Some(Agreements(terms)) = state.extension::<Agreements>().filter(|_| is_open) else {
        return refuse(Code::PaidWorkClosed, "This hub is not open for paid work.");
    };
    let service = service(&state)?;
    let input = serde_json::from_slice::<PartInput>(signed.body()).ok();
    let part = input.and_then(|input| {
        Some(PartName {
            request: parse_hex(input.request.as_bytes())?,
            version: input.version,
            index: input.index,
        })
    });
    let Some(part) = part.filter(|_| organisation_query::<Code>(&signed).is_ok_and(|named| named))
    else {
        return refuse(
            Code::Malformed,
            "It takes a part, and the organisation that pays.",
        );
    };
    let pool = state.pool();
    // A session that ran out, or that asks for another price than the terms
    // that hold now, ends first. Then the part gets a new one.
    for _ in 0..2 {
        let stored = store(&state, &**terms, &signed, &part).await?;
        let (checkout, expires_at) = match stored.checkout {
            Some(checkout) => (checkout, stored.expires_at),
            None => begin(pool, service, &stored).await?,
        };
        let id = CheckoutId::new(checkout);
        let read = if stored.is_current {
            ask(service.provider.read_checkout(&id)).await
        } else {
            expire(&*service.provider, &id).await
        };
        match read.map_err(unavailable)?.state {
            CheckoutState::Open { url } if stored.is_current => {
                return Ok(Json(PartCheckout {
                    id: hex(stored.id.as_bytes()),
                    url,
                    expires_at,
                }));
            }
            CheckoutState::Unpaid | CheckoutState::Paid { .. } => return Err(paid()),
            CheckoutState::Expired => support::end(pool, &id).await?,
            // The provider did not end it. A charge in it goes back.
            CheckoutState::Open { .. } => break,
        }
    }
    refuse(Code::ProviderUnavailable, "Repeat it.")
}

fn paid() -> Failure {
    Failure::refuse(Code::PartPaid, "Somebody paid for this part.")
}

/// The payment for a part, or for a month of a partnership.
#[derive(Deserialize)]
struct Stored {
    id: Uuid,
    amount: u32,
    #[serde(rename = "checkout_id")]
    checkout: Option<String>,
    expires_at: i64,
    /// Whether it asks for what the terms say now.
    is_current: bool,
    is_paid: bool,
    /// The first month of a partnership, or `None` for a part.
    monthly: Option<Uuid>,
}

/// Stores the payment, or finds it stored.
///
/// It locks both accounts, the request and then the rows of both in this
/// schema. So of two owners who pay at once the second finds the payment of
/// the first, and what the payer has in parts stands until the commit. A
/// block, a closed account, a page that is not public and a recipient who
/// cannot receive answer alike, on either side. Only that the payer itself is
/// not set up has an answer of its own, which comes before those: so it says
/// nothing of the other side.
async fn store(
    state: &AppState,
    terms: &dyn AgreedParts,
    signed: &SignedRequest,
    name: &PartName,
) -> Result<Stored, Failure> {
    let refuse = |code, detail| Err(Failure::refuse(code, detail));
    let refused = || refuse(Code::CannotReceive, "It cannot be paid now.");
    let pool = state.pool();
    let now = clock(pool).await?;
    let delivers = terms
        .delivered_by(&mut *pool.acquire().await?, name)
        .await?;
    // Only an owner learns that there is no such part.
    let payee = delivers.unwrap_or(signed.caller().account());
    let owner = ActingRole::Owner;
    let (mut tx, payer, other) = begin_acting_on::<Code>(state, signed, owner, &payee).await?;
    let missing = Failure::Internal("the app has no accounts of organisations");
    let accounts = state.organisation_accounts().ok_or(missing)?;
    let device = signed.caller().key_id();
    accounts.refuse_new_device(&mut tx, device).await?;
    let to_pay = terms.to_pay(&mut tx, &payer, name).await?;
    let Some(part) = to_pay.filter(|_| delivers.is_some()) else {
        return refuse(Code::PartNotFound, "It has no such part to pay now.");
    };
    if !PRICES.contains(&part.price) {
        return Err(Failure::Internal("the price of a part is out of bounds"));
    }

    let rows = payees_of(&mut tx, &[payer, payee]).await?;
    let row = |of: AccountId| rows.iter().find(|(account, _)| *account == of);
    let (Some((_, giver)), Some((_, gets))) = (row(payer), row(payee)) else {
        return Err(Failure::Internal("an account has no row"));
    };
    let live = live(&mut tx, name, &part, (*giver, *gets), seconds(now)).await?;
    if live.as_ref().is_some_and(|live| live.is_paid) {
        return Err(paid());
    }
    if !is_checked(&mut tx, &payer).await? {
        return refuse(
            Code::PayerNotSetUp,
            "The provider has to check the payer first.",
        );
    }
    if !matches!(other, Standing::Active | Standing::Organisation)
        || !is_possible(state, &mut tx, &payer, &payee).await?
    {
        return refused();
    }

    if live.as_ref().is_some_and(|live| live.checkout.is_some()) {
        return live.ok_or(Failure::Internal("a payment has gone"));
    }
    // What was paid, and what can still be paid, as for the caps of support.
    let held = "SELECT coalesce(sum(amount), 0)::bigint FROM payments.parts \
                JOIN payments.payments p ON p.id = payment \
                WHERE giver = $1 AND NOT ended AND stage <> 'done' AND p.id IS DISTINCT FROM $2 \
                    AND (checkout_id IS NOT NULL OR charge_id IS NOT NULL OR expires_at > $3) \
                    AND NOT EXISTS (SELECT FROM payments.claims \
                        WHERE payment_id = p.id AND stage IN ('taken', 'lost'))";
    let held: i64 = sqlx::query_scalar(held)
        .bind(giver)
        .bind(live.as_ref().map(|live| live.id))
        .bind(seconds(now))
        .fetch_one(&mut *tx)
        .await?;
    if held.saturating_add(part.price.into()) > MOST_HELD {
        return refuse(Code::PartsLimitReached, "The hub holds enough of theirs.");
    }
    let expires_at = seconds(now).saturating_add(OPEN_FOR);
    // The provider answered no session. Nobody learns the address of one that a
    // request still waits for if its payment ends here.
    if let Some(live) = live {
        let again = "UPDATE payments.parts SET ended = NOT $2, next_try = NULL, \
                     expires_at = CASE WHEN $2 THEN $3 ELSE expires_at END WHERE payment = $1";
        let again = sqlx::query(again).bind(live.id).bind(live.is_current);
        again.bind(expires_at).execute(&mut *tx).await?;
        if live.is_current {
            begin_months(&mut tx, &live, &part, expires_at).await?;
            tx.commit().await?;
            return Ok(Stored { expires_at, ..live });
        }
    }
    let id = Uuid::now_v7();
    let amount = Money::new(part.price.into(), Currency::Eur);
    if !open_payment(&mut tx, id, Recipient::Account(payee), amount, now).await? {
        return Err(Failure::Internal("a new id stands for another payment"));
    }
    sqlx::query(
        "INSERT INTO payments.parts \
             (payment, giver, request, part, monthly, commission_rate, expires_at) \
         VALUES ($1, $2, $3, coalesce($4, decode(repeat('00', 16), 'hex') || uuid_send($1)), \
             CASE WHEN $4 IS NULL THEN $1 END, $5, $6)",
    )
    .bind(id)
    .bind(giver)
    .bind(&name.request[..])
    .bind(part.key.as_ref().map(|key| &key[..]))
    .bind(i32::from(part.commission.value()))
    .bind(expires_at)
    .execute(&mut *tx)
    .await?;
    let stored = Stored {
        id,
        amount: part.price,
        checkout: None,
        expires_at,
        is_current: true,
        is_paid: false,
        monthly: part.key.is_none().then_some(id),
    };
    begin_months(&mut tx, &stored, &part, expires_at).await?;
    tx.commit().await?;
    Ok(stored)
}

/// Has the worker look at the partnership that `stored` begins, if it does,
/// once its page is over.
async fn begin_months(
    conn: &mut PgConnection,
    stored: &Stored,
    part: &PartToPay,
    expires_at: i64,
) -> Result<(), sqlx::Error> {
    let begin = "INSERT INTO payments.monthly (id, next_try, commission_basis_points) \
                 SELECT $1, $2, $3 WHERE $1 IS NOT NULL \
                 ON CONFLICT (id) DO UPDATE SET next_try = EXCLUDED.next_try";
    let begin = sqlx::query(begin).bind(stored.monthly).bind(expires_at);
    let begin = begin.bind(i32::from(part.commission.value()));
    begin.execute(conn).await.map(|_| ())
}

/// Whether the provider checked who `payer` is and lets it do business, which it
/// has to before an organisation pays or receives money. Staff who hold back
/// what an organisation receives do not stop it from paying.
async fn is_checked(conn: &mut PgConnection, payer: &AccountId) -> Result<bool, sqlx::Error> {
    let checked = "SELECT EXISTS (SELECT FROM payments.payees \
                       WHERE account = $1 AND state = 'enabled')";
    let checked = sqlx::query_scalar(checked).bind(&payer.as_bytes()[..]);
    checked.fetch_one(conn).await
}

/// Whether `payer` can pay `payee` for work now: the provider pays the payee and
/// staff hold back nothing of theirs, both accounts are open, so is the page of
/// each organisation, and no block stands between them.
async fn is_possible(
    state: &AppState,
    conn: &mut PgConnection,
    payer: &AccountId,
    payee: &AccountId,
) -> Result<bool, Failure> {
    let able = "SELECT EXISTS (SELECT FROM payments.payees \
                    WHERE account = $1 AND state = 'enabled' AND NOT suspended)";
    let able: bool = sqlx::query_scalar(able)
        .bind(&payee.as_bytes()[..])
        .fetch_one(&mut *conn)
        .await?;
    let missing = Failure::Internal("the app has no block check");
    let blocks = state.block_check().ok_or(missing)?;
    Ok(able
        && owners_if_open(state, conn, payer).await?.is_some()
        && owners_if_open(state, conn, payee).await?.is_some()
        && !blocks.blocked_between(conn, payer, payee).await?)
}

/// What an organisation pays or would pay again, and for whom.
pub(crate) struct Asked {
    pub(crate) payer: AccountId,
    pub(crate) payee: AccountId,
    pub(crate) request: [u8; 16],
    /// The part, or `None` for a month.
    pub(crate) key: Option<[u8; 32]>,
    pub(crate) amount: i64,
    /// The commission in basis points.
    pub(crate) rate: i32,
    /// When the month begins, in Unix seconds.
    pub(crate) begins_at: i64,
}

impl Asked {
    /// Whether the terms ask for exactly this now, the provider lets the payer
    /// pay and the payee can be paid.
    /// Locks the request.
    pub(crate) async fn holds(
        &self,
        state: &AppState,
        conn: &mut PgConnection,
    ) -> Result<bool, Error> {
        let unknown = Error::Internal("the app has no signed terms");
        let Agreements(terms) = state.extension::<Agreements>().ok_or(unknown)?;
        let (payer, request) = (&self.payer, &self.request);
        let now = match &self.key {
            Some(key) => terms.still_to_pay(conn, payer, request, key),
            None => {
                let begins_at = UnixTime::from_secs(self.begins_at.unsigned_abs());
                terms.month(conn, payer, request, begins_at)
            }
        };
        let is_same = now.await.map_err(Failure::from)?.is_some_and(|(to, part)| {
            let asks = (i64::from(part.price), i32::from(part.commission.value()));
            to == self.payee && asks == (self.amount, self.rate)
        });
        Ok(is_same
            && is_checked(conn, payer).await?
            && is_possible(state, conn, payer, &self.payee).await?)
    }
}

/// Whether the hub first hears of a charge for the payment `name`, which is for
/// a part that nobody is to pay any more as its page asked: the terms, a side or
/// a block between them changed since. Then the charge goes back. The same for
/// the first month of a partnership. The worker asked the terms for each later
/// one minutes before its charge.
///
/// Locks the request. Without the terms it is an error, so the charge comes
/// again: nobody is to work for money that goes back.
pub(crate) async fn off(
    state: Option<&AppState>,
    conn: &mut PgConnection,
    name: &str,
) -> Result<bool, Error> {
    type Row = (
        Option<[u8; 16]>,
        Option<[u8; 16]>,
        [u8; 16],
        Option<[u8; 32]>,
        i64,
        i32,
        i64,
        bool,
    );
    let row: Option<Row> = sqlx::query_as(
        "SELECT g.account, y.account, request, CASE WHEN monthly IS NULL THEN part END, amount, \
             commission_rate::int, opened_at, ended OR stage = 'back' \
         FROM payments.parts JOIN payments.payments p ON p.id = payment \
         JOIN payments.payees g ON g.payee = giver JOIN payments.payees y ON y.payee = p.payee \
         WHERE p.id = $1 AND charge_id IS NULL AND (monthly IS NULL OR monthly = payment)",
    )
    .bind(name.parse::<Uuid>().ok())
    .fetch_optional(&mut *conn)
    .await?;
    let Some((payer, payee, request, key, amount, rate, begins_at, ended)) = row else {
        return Ok(false);
    };
    let (Some(payer), Some(payee), false) = (payer, payee, ended) else {
        return Ok(true);
    };
    let unknown = Error::Internal("nobody here knows the signed terms");
    let asked = Asked {
        payer: AccountId::from_bytes(payer),
        payee: AccountId::from_bytes(payee),
        request,
        key,
        amount,
        rate,
        begins_at,
    };
    Ok(!asked.holds(state.ok_or(unknown)?, conn).await?)
}

/// The payment of the part that is paid or can be. `giver` and `payee` are the
/// rows of who pays and who gets it now. For a partnership it is a page that is
/// open, or a month that is not over at `now` or that another may follow. A page
/// from before the partnership ended is not current: no month would follow it.
async fn live(
    conn: &mut PgConnection,
    name: &PartName,
    part: &PartToPay,
    (giver, payee): (Uuid, Uuid),
    now: i64,
) -> Result<Option<Stored>, sqlx::Error> {
    let live: Option<Jsonb<Stored>> = sqlx::query_scalar(
        "SELECT to_jsonb(s) || to_jsonb(p) || jsonb_build_object( \
             'is_paid', charge_id IS NOT NULL, \
             'is_current', (giver, payee, amount, commission_rate) = ($3, $4, $5, $6) \
                 AND m.ended_at IS NULL) \
         FROM payments.parts s JOIN payments.payments p ON p.id = payment \
             LEFT JOIN payments.monthly m ON m.id = s.monthly \
         WHERE s.request = $1 AND NOT s.ended AND CASE WHEN $2 IS NULL \
             THEN m.id IS NOT NULL AND (charge_id IS NULL OR m.ended_at IS NULL \
                 OR coalesce(s.ends_at > $7, true)) \
             ELSE s.part = $2 END \
         ORDER BY charge_id IS NULL LIMIT 1",
    )
    .bind(&name.request[..])
    .bind(part.key.as_ref().map(|key| &key[..]))
    .bind(giver)
    .bind(payee)
    .bind(i64::from(part.price))
    .bind(i32::from(part.commission.value()))
    .bind(now)
    .fetch_optional(conn)
    .await?;
    Ok(live.map(|Jsonb(live)| live))
}

/// Asks the provider for a session, and answers the one that counts with its
/// end: another request may have stored its own first.
async fn begin(
    pool: &PgPool,
    service: &PaymentService,
    stored: &Stored,
) -> Result<(String, i64), Failure> {
    let (id, amount, monthly) = (stored.id, stored.amount, stored.monthly.is_some());
    let made = new_session(service, id, amount, stored.expires_at, monthly).await?;
    let counts = "UPDATE payments.parts SET \
             expires_at = CASE WHEN checkout_id IS NULL THEN $3 ELSE expires_at END, \
             checkout_id = coalesce(checkout_id, $2) \
         WHERE payment = $1 AND NOT ended RETURNING checkout_id, expires_at";
    let counts = sqlx::query_as(counts).bind(stored.id).bind(made.as_str());
    let counts = counts.bind(stored.expires_at).fetch_optional(pool).await?;
    counts.ok_or(Failure::refuse(Code::ProviderUnavailable, "Repeat it."))
}

/// The payments for parts that the caller delivers, or that an organisation of
/// theirs pays for or delivers. Who delivers reads one once it is paid, but not
/// one that went straight back because the part was not to be paid any more.
#[utoipa::path(
    get, path = "/parts", tag = "payments",
    params(
        ("organisation" = Option<String>, Query, description = "An organisation the caller owns, whose list to read, 32 lowercase hex digits."),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before."),
        ("limit" = Option<u8>, Query, description = "How many payments at most, 1 to 100. 50 without it."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "A page of the payments.", body = PartPaymentList),
        (status = 503, description = "`payments_off`: the hub has no payment provider.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
        NotItsOwner,
    ),
)]
async fn list_parts(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<PartPaymentList>, Failure> {
    service(&state)?;
    let (after, limit) = organisation_page_query::<Code>(&signed, 'w')?;
    let account = reading(&state, &signed).await?;
    let standing = standing(&state)?;
    let mut tx = begin_read_as::<Code>(state.pool(), standing, &account).await?;
    let rows = list(&mut tx, standing, &account, after, one_more(limit)).await?;
    let page = Page::new(rows, limit, 'w', PartPayment::position);
    let named = |part: &PartPayment| {
        let key = parse_hex(part.part.as_bytes())?;
        let request = parse_hex(part.request.as_bytes())?;
        Some((request, (!part.is_month).then_some(key)))
    };
    let named: Option<Vec<_>> = page.items.iter().map(named).collect();
    let named = named.ok_or(Failure::Internal("a stored part has no key"))?;
    let works = match state.extension::<Agreements>() {
        Some(Agreements(terms)) => terms.work(&mut tx, &named).await?,
        None => vec![None; named.len()],
    };
    let mut payments = Vec::new();
    for (part, work) in page.items.into_iter().zip(works) {
        let payment = PartPaymentView::of(part, &mut tx).await?;
        payments.push(ListedPartPayment { payment, work });
    }
    Ok(Json(PartPaymentList {
        payments,
        next_cursor: page.next,
    }))
}

/// One payment for a part, for one of its sides.
#[derive(Deserialize)]
pub(crate) struct PartPayment {
    id: Uuid,
    request: String,
    part: String,
    is_month: bool,
    pays: bool,
    other: Option<String>,
    amount: i64,
    opened_at: i64,
    expires_at: i64,
    paid_at: Option<i64>,
    charge_id: Option<String>,
    checkout_id: Option<String>,
    ended: bool,
}

impl PartPayment {
    /// Where the next page of the list begins.
    pub(crate) fn position(&self) -> Position {
        let at = OffsetDateTime::from_unix_timestamp(self.opened_at);
        let at = at.unwrap_or(OffsetDateTime::UNIX_EPOCH);
        (at, *self.id.as_bytes())
    }
}

/// At most `limit` payments for parts that `account` pays for or delivers, the
/// newest first, and only what comes after the position.
pub(crate) async fn list(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
    after: Option<Position>,
    limit: i64,
) -> Result<Vec<PartPayment>, LookupError> {
    let rows: Vec<Jsonb<PartPayment>> = sqlx::query_scalar(
        "SELECT to_jsonb(s) || to_jsonb(p) || jsonb_build_object( \
             'request', encode(request, 'hex'), 'part', encode(part, 'hex'), \
             'is_month', s.monthly IS NOT NULL, \
             'paid_at', charge.entered_at, 'pays', giver = me.payee, \
             'other', encode(other.account, 'hex')) \
         FROM payments.payees me \
         JOIN payments.payments p ON p.payee = me.payee \
             OR p.id IN (SELECT payment FROM payments.parts WHERE giver = me.payee) \
         JOIN payments.parts s ON s.payment = p.id \
         JOIN payments.payees other \
             ON other.payee = CASE WHEN giver = me.payee THEN p.payee ELSE giver END \
         LEFT JOIN payments.entries charge ON charge.payment_id = p.id AND charge.kind = 'charge' \
         WHERE me.account = $1 AND (giver = me.payee OR charge.entered_at IS NOT NULL AND NOT ended) \
             AND ($2 IS NULL OR (p.opened_at, p.id) < ($2, $3)) \
         ORDER BY p.opened_at DESC, p.id DESC LIMIT $4",
    )
    .bind(&account.as_bytes()[..])
    .bind(after.map(|(at, _)| at.unix_timestamp()))
    .bind(after.map(|(_, id)| Uuid::from_bytes(id)))
    .bind(limit)
    .fetch_all(&mut *conn)
    .await?;
    let mut rows: Vec<PartPayment> = rows.into_iter().map(|Jsonb(row)| row).collect();
    let others = rows.iter_mut().map(|row| &mut row.other).collect();
    hide_deleted(conn, standing, others).await?;
    Ok(rows)
}

impl PartPaymentView {
    pub(crate) async fn of(
        part: PartPayment,
        conn: &mut PgConnection,
    ) -> Result<Self, sqlx::Error> {
        let book = match part.charge_id {
            Some(_) => Some(store::book(conn, part.id).await?),
            None => None,
        };
        let taken = |kind| part.paid_at.and(book.as_ref()).map(|book| book.taken(kind));
        let can_pay = !part.ended && part.checkout_id.is_some();
        Ok(Self {
            commission: taken(Kind::Commission),
            fee: taken(Kind::Fee).filter(|_| !part.pays),
            state: support::state(book.as_ref(), can_pay),
            given_back: part.paid_at.and(book.as_ref()).and_then(Book::given_back),
            id: hex(part.id.as_bytes()),
            request: part.request,
            part: part.part,
            is_month: part.is_month,
            pays: part.pays,
            other: part.other,
            amount: part.amount,
            opened_at: part.opened_at,
            expires_at: part.expires_at,
            paid_at: part.paid_at,
        })
    }
}

/// Moves the money of the part `part` of a request to where the part is now.
/// Answers `false` if it cannot go there, and then nothing changed: `Live`
/// needs money that is paid and that nobody asks back, `Waits` asks only whether
/// it is so of a part that waits, `Objected` comes within
/// seven days after `Live`, `Done` comes after one of the two, and what is `Done`
/// does not go `Back`. A repeat answers the same.
///
/// The caller has locked what stands before the payment in the README's order
/// of locks, in a transaction at `READ COMMITTED`. `now` is the database's time,
/// and `at` when the part went `Live`, if that is not now.
pub async fn move_part(
    conn: &mut PgConnection,
    (request, part): (&[u8; 16], &[u8; 32]),
    (to, at): (PartStage, Option<UnixTime>),
    now: UnixTime,
) -> Result<bool, Error> {
    let find = "SELECT payment FROM payments.parts WHERE request = $1 AND part = $2 AND NOT ended";
    let find = sqlx::query_scalar(find).bind(&request[..]).bind(&part[..]);
    let Some(id) = find.fetch_optional(&mut *conn).await? else {
        return Ok(to == PartStage::Back);
    };
    let at = at.map(seconds);
    let moved = change_in(conn, id, now, |book, now| {
        book.move_part(to, at.unwrap_or(now), now)
    });
    let moved = moved.await?;
    if moved && to == PartStage::Back {
        // The page of one that nobody paid yet ends.
        let end = "UPDATE payments.parts SET next_try = 0 FROM payments.payments \
                   WHERE id = payment AND payment = $1 AND charge_id IS NULL";
        sqlx::query(end).bind(id).execute(conn).await?;
    }
    Ok(moved)
}

/// The module's [`PartMoney`], for the app state.
#[derive(Debug, Clone, Copy, Default)]
pub struct PartPayments;

impl PartMoney for PartPayments {
    fn paid<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
    ) -> LookupFuture<'a, Vec<PaidPart>> {
        Box::pin(async move {
            let paid = "SELECT part, payment, account FROM payments.parts \
                        JOIN payments.payments p ON p.id = payment \
                        JOIN payments.payees y ON y.payee = giver \
                        WHERE request = $1 AND charge_id IS NOT NULL AND NOT ended";
            let paid = sqlx::query_as(paid).bind(&request[..]);
            let paid: Vec<([u8; 32], Uuid, Option<[u8; 16]>)> = paid.fetch_all(&mut *conn).await?;
            let mut parts = Vec::new();
            for (key, payment, payer) in paid {
                let book = store::book(&mut *conn, payment).await?;
                let asked = book.part.as_ref().map_or(0, |part| part.asked_days);
                parts.extend(book.part_stage().map(|(stage, asks_since)| PaidPart {
                    key,
                    payer: payer.map(AccountId::from_bytes),
                    stage,
                    until: book.part_until(),
                    asks_since,
                    asked_days: asked.unsigned_abs(),
                }));
            }
            Ok(parts)
        })
    }

    fn move_to<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
        key: &'a [u8; 32],
        to: PartStage,
        at: Option<UnixTime>,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let now = clock(&mut *conn).await?;
            let moved = move_part(conn, (request, key), (to, at), now).await;
            moved.map_err(|error| match error {
                Error::Database(error) => LookupError::Database(error),
                _ => LookupError::Internal("the money of a part cannot move"),
            })
        })
    }
}

/// The columns of a [`PaidMonth`] beside its stage: its payment and key, when
/// it began and ends, and when it went live. Then when what repeats ended, and
/// when its last charge failed.
type MonthRow = (
    Uuid,
    [u8; 32],
    i64,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
);

impl MonthMoney for PartPayments {
    fn months<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
    ) -> LookupFuture<'a, PaidMonths> {
        Box::pin(async move {
            let rows = "SELECT payment, part, opened_at, ends_at, live_at, m.ended_at, failed_at \
                        FROM payments.parts JOIN payments.payments p ON p.id = payment \
                        JOIN payments.monthly m ON m.id = monthly \
                        WHERE request = $1 AND charge_id IS NOT NULL AND NOT ended \
                        ORDER BY opened_at DESC, payment DESC LIMIT 24";
            let rows = sqlx::query_as(rows).bind(&request[..]);
            let rows: Vec<MonthRow> = rows.fetch_all(&mut *conn).await?;
            // While one that repeats goes on, nobody can begin another. So the
            // newest month says what follows.
            let next = rows.first().map(|row| match (row.5, row.6) {
                (Some(at), _) => NextMonth::Ended(at),
                (None, Some(_)) => NextMonth::Failed,
                (None, None) => NextMonth::Asked,
            });
            let mut months = Vec::new();
            for (payment, key, begins_at, ends_at, live_at, ..) in rows {
                let stage = store::book(&mut *conn, payment).await?.part_stage();
                months.extend(stage.map(|(stage, asks_since)| {
                    PaidMonth {
                        key,
                        begins_at,
                        ends_at,
                        confirm_by: live_at
                            .filter(|_| stage == PartStage::Live)
                            .map(|at| at.saturating_add(OBJECT_FOR)),
                        stage,
                        asks_since,
                    }
                }));
            }
            Ok(PaidMonths { months, next })
        })
    }

    fn end<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        request: &'a [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            let now = clock(&mut *conn).await?;
            // Two statements, so the rows are locked in the order of a deletion.
            let page = "UPDATE payments.parts SET next_try = 0 \
                        FROM payments.payments p WHERE p.id = payment AND request = $1 \
                            AND monthly IS NOT NULL AND charge_id IS NULL AND NOT ended";
            let page = sqlx::query(page).bind(&request[..]);
            page.execute(&mut *conn).await?;
            let end = "UPDATE payments.monthly \
                       SET ended_at = $2, end_reason = 'not_renewed', next_try = 0 \
                       WHERE ended_at IS NULL \
                           AND id IN (SELECT monthly FROM payments.parts \
                               WHERE request = $1 AND NOT ended)";
            let end = sqlx::query(end).bind(&request[..]).bind(seconds(now));
            end.execute(conn).await?;
            Ok(())
        })
    }
}

/// Publishes what became of the partnership of which `payment` is a month: to
/// the payer, and that it ended also to whoever delivers. A deleted account
/// hears of nothing.
pub(crate) async fn tell_of_month(
    tx: &mut Transaction<'_, Postgres>,
    payment: Uuid,
    change: CollaborationChange,
) -> Result<(), Error> {
    let sides: Vec<(String, String)> = sqlx::query_as(
        "SELECT encode(request, 'hex'), encode(account, 'hex') \
         FROM payments.parts JOIN payments.payments p ON p.id = payment \
         JOIN payments.payees y ON y.payee = giver OR $2 AND y.payee = p.payee \
         WHERE p.id = $1 AND account IS NOT NULL ORDER BY y.payee",
    )
    .bind(payment)
    .bind(change == CollaborationChange::PartnershipEnded)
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

/// Looks at the money of the part that has waited longest. Lets it go seven days
/// after the part went live without an objection or the month was over, which the payer hears then,
/// and gives it back if nothing let it go in time.
/// Answers `false` if none waits. `now` is the database's time when the step
/// begins.
pub async fn part_step(pool: &PgPool, now: UnixTime) -> Result<bool, Error> {
    let claimed: Option<Uuid> = sqlx::query_scalar(
        "UPDATE payments.transfer_intents SET next_try = $1 + $2 WHERE id = ( \
             SELECT id FROM payments.transfer_intents JOIN payments.parts ON payment = payment_id \
             WHERE state IN ('held', 'failed') AND transfer_intents.next_try <= $1 \
             ORDER BY transfer_intents.next_try LIMIT 1 \
             FOR UPDATE OF transfer_intents SKIP LOCKED) \
         RETURNING payment_id",
    )
    .bind(seconds(now))
    .bind(ASK_AGAIN)
    .fetch_optional(pool)
    .await?;
    if let Some(payment) = claimed {
        let mut tx = store::begin(pool).await?;
        let is_over = change_in(&mut tx, payment, now, Book::look_at_part).await?;
        if is_over {
            tell_of_month(&mut tx, payment, CollaborationChange::MonthOver).await?;
        }
        tx.commit().await?;
    }
    Ok(claimed.is_some())
}
