//! Who supports a person, an organisation or a project, for everybody:
//! account ids alone, and only where both sides want it. The README says when
//! a name appears and what takes it off.

use axum::Json;
use axum::extract::{RawQuery, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;
use ws_core::{
    AppState, LimitClass, Page, PathId, Problem, Reader, SignedRequest, begin_write_as, hex,
    limited, no_query, one_more, path_id, sign_in_required, unsigned_page_query,
};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::onboarding::{Refusals, opened, service, standing};
use crate::recipients::{open_to, owned_by};
use crate::store::{clock, seconds};
use crate::{PaymentService, Recipient, SupportKind};

/// What the hub says of a path that names no recipient.
pub(crate) const NOT_A_RECIPIENT: &str = "An account or a project is 32 lowercase hex digits.";

pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::HandleLookup, routes!(read_supporters)))
        .routes(limited(LimitClass::ProfileWrite, routes!(show_supporters)))
        .routes(limited(LimitClass::ProfileWrite, routes!(leave_supporters)))
}

/// Whether everybody reads who supports a recipient.
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct SupporterListSetting {
    shown: bool,
}

#[derive(Serialize, ToSchema)]
struct SupporterList {
    /// The accounts, 32 lowercase hex digits each, by their id.
    accounts: Vec<String>,
    /// The cursor of the next page, or `null` on the last one.
    next_cursor: Option<String>,
}

/// Read who supports an account or a project.
///
/// Those who chose `public` and whose money arrived in an earlier month in
/// UTC. The list says no amount, no time and not how many they are, and its
/// order says nothing. Whoever shows what they publish only to people who are
/// signed in is left out without a reading pass.
#[utoipa::path(
    get, path = "/supporters/{recipient}", tag = "payments",
    params(
        ("recipient" = String, Path, description = "The account or the project, 32 lowercase hex digits."),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before."),
        ("limit" = Option<u8>, Query, description = "How many accounts at most, 1 to 100. 50 without it."),
    ),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "A page of the supporters.", body = SupporterList),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "`sign_in_required`: the account shows what it publishes \
            only to people who are signed in. `reading_pass_refused`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`nothing_shown`: the list is not shown, there is no such \
            recipient, or it can receive no money now. The hub does not say which.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`payments_off`: the hub has no payment provider, or is \
            not open for lists of supporters.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn read_supporters(
    State(state): State<AppState>,
    reader: Reader,
    path: PathId,
    RawQuery(query): RawQuery,
) -> Result<Response, Failure> {
    let service = opened(&state, SupportKind::Supporters)?;
    let id = path_id(path, NOT_A_RECIPIENT)?;
    let (after, limit) = unsigned_page_query::<Code>(query.as_deref(), 's')?;
    let now = seconds(clock(state.pool()).await?);
    let nothing = || Failure::refuse(Code::NothingShown, "There is nothing to see.");
    let conn = &mut *state.pool().acquire().await?;
    let find = "SELECT recipient, payee IS NULL FROM payments.supporter_lists \
                LEFT JOIN payments.payees ON payee = recipient \
                WHERE account = $1 OR payee IS NULL AND recipient = $2";
    let find = sqlx::query_as::<_, (Uuid, bool)>(find).bind(&id[..]);
    let found = find.bind(Uuid::from_bytes(id)).fetch_optional(&mut *conn);
    let (row, is_project) = found.await?.ok_or_else(nothing)?;
    let account = AccountId::from_bytes(id);
    let recipient = if is_project {
        Recipient::Project(id)
    } else {
        Recipient::Account(account)
    };
    let open = open_to(&state, service, conn, recipient).await?;
    let open = open.filter(|open| open.able).ok_or_else(nothing)?;
    if !reader.may_read(conn, &account).await? {
        return Ok(sign_in_required());
    }

    let missing = Failure::Internal("the app has no block check");
    let blocks = state.block_check().ok_or(missing)?;
    let mut shown = Vec::new();
    let mut after = after.map(|(_, id)| AccountId::from_bytes(id));
    loop {
        let found = supporters(conn, row, after, now, one_more(limit)).await?;
        let mut left_out = standing(&state)?.hidden(conn, &found).await?;
        left_out.extend(reader.closed_to(conn, &found).await?);
        for side in &open.readers {
            left_out.extend(blocks.blocked_among(conn, side, &found).await?);
        }
        after = found.last().copied();
        shown.extend(found.into_iter().filter(|who| !left_out.contains(who)));
        if after.is_none() || shown.len() > limit {
            break;
        }
    }
    let position = |who: &AccountId| (OffsetDateTime::UNIX_EPOCH, *who.as_bytes());
    let page = Page::new(shown, limit, 's', position);
    let accounts = page.items.iter().map(|who| hex(who.as_bytes())).collect();
    Ok(Json(SupporterList {
        accounts,
        next_cursor: page.next,
    })
    .into_response())
}

/// At most `limit` accounts after `after`, by their id, whose public gift to
/// this payee or project arrived before the month of `now` and did not go
/// back.
async fn supporters(
    conn: &mut PgConnection,
    recipient: Uuid,
    after: Option<AccountId>,
    now: i64,
    limit: i64,
) -> Result<Vec<AccountId>, sqlx::Error> {
    // A month of monthly support copies the choice of the first one, maybe
    // while the giver takes it back. So the first one's holds for all.
    let find = "SELECT DISTINCT g.account FROM payments.payments p \
         JOIN payments.support s ON s.payment = p.id \
         JOIN payments.support first ON first.payment = coalesce(s.monthly, s.payment) \
         JOIN payments.payees g ON g.payee = s.giver AND g.account IS NOT NULL \
         CROSS JOIN LATERAL (SELECT min(entered_at) FILTER (WHERE kind = 'transfer') AS arrived, \
                 sum(CASE WHEN kind IN ('refund', 'dispute') THEN amount \
                     WHEN kind = 'dispute_won' THEN -amount ELSE 0 END) AS back \
             FROM payments.entries WHERE payment_id = p.id) moved \
         WHERE (p.payee = $1 OR p.project = $1) AND first.visibility = 'public' \
             AND moved.arrived < extract(epoch FROM \
                 date_trunc('month', to_timestamp($3::bigint), 'UTC')) \
             AND moved.back < p.amount AND ($2 IS NULL OR g.account > $2) \
         ORDER BY g.account LIMIT $4";
    let find = sqlx::query_scalar::<_, [u8; 16]>(find).bind(recipient);
    let find = find
        .bind(after.map(|who| who.as_bytes().to_vec()))
        .bind(now);
    let found = find.bind(limit).fetch_all(conn).await?;
    Ok(found.into_iter().map(AccountId::from_bytes).collect())
}

/// Choose whether everybody reads who supports a recipient.
///
/// The caller chooses for themself, for an organisation they own or for a
/// project they own.
#[utoipa::path(
    put, path = "/supporters/{recipient}", tag = "payments",
    request_body = SupporterListSetting,
    params(("recipient" = String, Path, description = "The account or the project, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "What it is now.", body = SupporterListSetting),
        (status = 403, description = "`not_the_owner`: it is not the caller's, or there is no \
            such recipient.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`not_started`: nobody has set up how it receives money.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`payments_off`: the hub has no payment provider, or is \
            not open for lists of supporters, or for support to organisations and it is one. A \
            list can be hidden all the same.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
    ),
)]
async fn show_supporters(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<SupporterListSetting>, Failure> {
    let service = service(&state)?;
    no_query::<Code>(&signed)?;
    let id = path_id(path, NOT_A_RECIPIENT)?;
    let Ok(input) = serde_json::from_slice::<SupporterListSetting>(signed.body()) else {
        return Err(Failure::refuse(Code::Malformed, "The body says neither."));
    };
    let caller = signed.caller().account();
    let mut tx = begin_write_as::<Code>(state.pool(), standing(&state)?, &caller).await?;
    let (recipient, is_organisation) = owned(&state, service, &mut tx, &id, &caller).await?;
    let choose = if input.shown {
        opened(&state, SupportKind::Supporters)?;
        // One that is set up to pay for work has no supporters with that.
        if is_organisation {
            opened(&state, SupportKind::Organisations)?;
        }
        "INSERT INTO payments.supporter_lists VALUES ($1) ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM payments.supporter_lists WHERE recipient = $1"
    };
    sqlx::query(choose)
        .bind(recipient)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(input))
}

/// The payee of the caller or of an organisation they own, or a project of one
/// of them, and whether it is an organisation.
async fn owned(
    state: &AppState,
    service: &PaymentService,
    conn: &mut PgConnection,
    id: &[u8; 16],
    caller: &AccountId,
) -> Result<(Uuid, bool), Failure> {
    let owned = owned_by(state, conn, caller).await?;
    let is_own = |account: &[u8; 16]| account == caller.as_bytes() || owned.contains(account);
    if is_own(id) {
        let payee = "SELECT payee, organisation FROM payments.payees \
                     WHERE account = $1 AND stated_at IS NOT NULL";
        let payee = sqlx::query_as(payee).bind(&id[..]);
        let missing = Failure::refuse(Code::NotStarted, "It begins with the statement.");
        return payee.fetch_optional(conn).await?.ok_or(missing);
    }
    let team = service.projects.members(conn, id).await?;
    let is_own = team.iter().any(|m| m.owner && is_own(m.account.as_bytes()));
    let refused = Failure::refuse(Code::NotTheOwner, "The owner chooses it.");
    let project = (Uuid::from_bytes(*id), false);
    is_own.then_some(project).ok_or(refused)
}

/// Whether `recipient` lets everybody read who supports it, or `None` on a hub
/// that is not open for such lists.
pub(crate) async fn is_shown(
    conn: &mut PgConnection,
    service: &PaymentService,
    recipient: Recipient,
) -> Result<Option<bool>, sqlx::Error> {
    if !service.opens(SupportKind::Supporters) {
        return Ok(None);
    }
    let (account, project) = match recipient {
        Recipient::Account(account) => (Some(account.as_bytes().to_vec()), None),
        Recipient::Project(project) => (None, Some(Uuid::from_bytes(project))),
        Recipient::Platform => (None, None),
    };
    let shown = "SELECT EXISTS (SELECT FROM payments.supporter_lists \
                     LEFT JOIN payments.payees ON payee = recipient \
                     WHERE account = $1 OR recipient = $2)";
    let shown = sqlx::query_scalar(shown).bind(account).bind(project);
    shown.fetch_one(conn).await.map(Some)
}

/// Take the caller's name off the list of a recipient.
///
/// At once, and for everything they gave this recipient so far: each payment
/// becomes one of which the recipient alone learns, and so do the further
/// months of monthly support. A repeat changes nothing.
#[utoipa::path(
    delete, path = "/supporters/{recipient}", tag = "payments",
    params(("recipient" = String, Path, description = "The account or the project, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The name is not on it."),
        (status = 503, description = "`payments_off`: the hub has no payment provider.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
    ),
)]
async fn leave_supporters(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    service(&state)?;
    no_query::<Code>(&signed)?;
    let id = path_id(path, NOT_A_RECIPIENT)?;
    let caller = signed.caller().account();
    let mut tx = begin_write_as::<Code>(state.pool(), standing(&state)?, &caller).await?;
    let leave = "UPDATE payments.support SET visibility = 'recipient' \
         WHERE visibility = 'public' \
             AND giver = (SELECT payee FROM payments.payees WHERE account = $1) \
             AND payment IN (SELECT id FROM payments.payments LEFT JOIN payments.payees USING (payee) \
                 WHERE account = $2 OR project = $3)";
    let leave = sqlx::query(leave)
        .bind(&caller.as_bytes()[..])
        .bind(&id[..]);
    let leave = leave.bind(Uuid::from_bytes(id));
    leave.execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
