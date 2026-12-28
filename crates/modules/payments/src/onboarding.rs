//! How a person or an organisation sets up to receive money. The hub stores each step before the
//! call to the provider that follows from it, and holds no transaction during
//! a call. The README says why nobody gets two connected accounts.

use axum::Json;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::header;
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use tracing::warn;
use utoipa::{IntoResponses, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AccountHolder, AccountStanding, AccountStatus, AppState, ConnectedAccountId, LimitClass,
    PaidWorkOpen, PaymentProvider, Problem, ProviderError, SignedRequest, begin_read_as, limited,
    organisation_query,
};

use crate::error::{Code, Failure};
use crate::payees::{self, Payee};
use crate::recipients::{self, owners_if_open};
use crate::store::clock;
use crate::transfers::ask;
use crate::{
    PaymentService, SupportKind, books, cases, goals, lists, log_word, monthly, parts, split,
    support, supporters, terms, years,
};

/// The version of the words a person states now, for themself or for an
/// organisation. The README holds both.
const WORDS: i32 = 1;

/// The countries that section 7 of `docs/decisions/0006-money.md` opens.
const COUNTRIES: &str = "AT BE BG CA CH CY CZ DE DK EE ES FI FR GB GR HR HU IE IT LI LT LU LV MT \
                         NL NO PL PT RO SE SI SK US";

/// By how many seconds the provider's clock may be behind the hub's.
pub(crate) const CLOCK_MARGIN: i64 = 60 * 60;

pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::PaymentSetup, routes!(start)))
        .routes(limited(LimitClass::PaymentSetup, routes!(renew_link)))
        .routes(limited(LimitClass::AccountRead, routes!(read)))
        .merge(support::routes())
        .merge(terms::routes())
        .merge(lists::routes())
        .merge(cases::routes())
        .merge(books::routes())
        .merge(split::routes())
        .merge(monthly::routes())
        .merge(goals::routes())
        .merge(supporters::routes())
        .merge(years::routes())
        .merge(parts::routes())
        .layer(DefaultBodyLimit::max(4096)) // For a few members and a reason, or a goal.
        .layer(map_response(no_store))
}

async fn no_store(response: Response) -> impl IntoResponse {
    ([(header::CACHE_CONTROL, "no-store")], response)
}

/// What a person states before they or their organisation can receive money.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct StatementInput {
    /// The person is 18 or older. Only `true` is taken.
    adult: bool,
    /// They know that the law can ask for a legal notice. Only `true` is taken.
    legal_notice_read: bool,
    /// The version of the words the person read for both: 1.
    words: i32,
    /// Where the person lives or the organisation has its seat, ISO 3166-1
    /// alpha-2, such as `DE`.
    country: String,
    /// They may act for the organisation. `true` for one, and `false` or left
    /// out for the person themself.
    #[serde(default)]
    may_act: bool,
}

#[derive(Serialize, ToSchema)]
struct OnboardingLink {
    /// The address of the provider's pages for the caller, to open in a
    /// browser. It works once and for a few minutes: store it nowhere.
    url: String,
}

#[derive(Serialize, ToSchema)]
struct OnboardingView {
    /// Whether money can arrive, or what is missing. `null`: no statement yet.
    state: Option<AccountStatus>,
    /// Where a person or an organisation can receive money, ISO 3166-1 alpha-2.
    countries: Vec<&'static str>,
    /// Whether everybody reads who supports them, of those who chose it. `null`
    /// before the statement, and on a hub that is not open for such lists.
    supporters_shown: Option<bool>,
    /// Whether people can support them once the state is `enabled`. An
    /// organisation can also set up only to pay for work.
    takes_support: bool,
}

/// What every signed route can refuse.
#[derive(IntoResponses)]
#[expect(dead_code, reason = "it only describes the answers")]
pub(crate) enum Refusals {
    /// `malformed`.
    #[response(status = 400, content_type = "application/problem+json")]
    Malformed(Problem),
    /// The signature is missing or was refused.
    #[response(status = 401, content_type = "application/problem+json")]
    Signature(Problem),
    /// `account_deleted`.
    #[response(status = 410, content_type = "application/problem+json")]
    Deleted(Problem),
    /// The body is too large.
    #[response(status = 413, content_type = "application/problem+json")]
    TooLarge(Problem),
}

/// What a route about an organisation's money can refuse, too.
#[derive(IntoResponses)]
#[expect(dead_code, reason = "it only describes the answers")]
pub(crate) enum NotItsOwner {
    /// `organisation_not_found`: the caller owns no such organisation, or it
    /// has no voice key.
    #[response(status = 404, content_type = "application/problem+json")]
    Unknown(Problem),
}

/// Why a route that answers a link can answer none.
#[derive(IntoResponses)]
#[expect(dead_code, reason = "it only describes the answers")]
enum NoLink {
    /// `payments_off`: the hub has no payment provider, or is not open for an
    /// organisation that begins. `provider_unavailable`: it answered no link. A
    /// statement is stored: ask for a link later.
    #[response(status = 503, content_type = "application/problem+json")]
    Later(Problem),
}

/// Set up to receive money.
///
/// Stores the statement, creates the caller's account at the payment provider
/// and answers a link to its pages. A repeat keeps the first of both. An owner
/// does it for an organisation with a public page, on a device that is not new.
#[utoipa::path(
    post, path = "/onboarding", tag = "payments",
    params(("organisation" = Option<String>, Query, description = "The organisation to set up, 32 lowercase hex digits.")),
    request_body = StatementInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The statement is stored.", body = OnboardingLink),
        (status = 409, description = "`words_outdated`: the hub asks for other words. \
            `country_fixed`: the account is for another country. `cannot_receive`: the page of \
            the organisation is not public. Nothing was stored.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`device_too_new`: for an organisation.",
            body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`country_not_supported`. Nothing was stored.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
        NotItsOwner,
        NoLink,
    ),
)]
async fn start(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<OnboardingLink>, Failure> {
    let refuse = |code, detail| Err(Failure::refuse(code, detail));
    let service = service(&state)?;
    let input = serde_json::from_slice::<StatementInput>(signed.body()).ok();
    let Some(input) = input.filter(|input| input.adult && input.legal_notice_read) else {
        return refuse(Code::Malformed, "The body does not state both.");
    };
    if input.may_act != organisation_query::<Code>(&signed)? {
        return refuse(Code::Malformed, "It states for whom the person acts.");
    }
    if input.may_act {
        opened_for_organisations(&state)?;
    }
    if input.words != WORDS {
        return refuse(Code::WordsOutdated, "Show the current words first.");
    }
    if !COUNTRIES.split(' ').any(|country| country == input.country) {
        return refuse(Code::CountryNotSupported, "It is closed there.");
    }
    let (mut tx, account) = recipients::begin(&state, &signed).await?;
    if input.may_act && owners_if_open(&state, &mut tx, &account).await?.is_none() {
        return refuse(Code::CannotReceive, "Its page is not public.");
    }
    let by = input.may_act.then(|| signed.caller().account());
    let stated = (WORDS, &*input.country, by);
    let payee = payees::store_statement(&mut tx, &account, stated).await?;
    if payee.country != input.country {
        return refuse(Code::CountryFixed, "The account's country cannot change.");
    }
    tx.commit().await?;
    link(state.pool(), service, &payee).await
}

/// Ask for a new link to the provider's pages.
///
/// To go on after a link ran out, or because the provider asks for more, or to
/// correct the bank. An owner does it for an organisation, on a device that is
/// not new.
#[utoipa::path(
    post, path = "/onboarding/link", tag = "payments",
    params(("organisation" = Option<String>, Query, description = "The organisation, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The link.", body = OnboardingLink),
        (status = 409, description = "`not_started`: nobody has made the statement.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`device_too_new`: for an organisation.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
        NotItsOwner,
        NoLink,
    ),
)]
async fn renew_link(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<OnboardingLink>, Failure> {
    let service = service(&state)?;
    organisation_query::<Code>(&signed)?;
    let missing = Failure::refuse(Code::NotStarted, "It begins with the statement.");
    let (mut tx, account) = recipients::begin(&state, &signed).await?;
    let payee = payees::find(&mut tx, &account).await?.ok_or(missing)?;
    tx.commit().await?;
    link(state.pool(), service, &payee).await
}

/// Read whether the caller can receive money, or an organisation of theirs.
///
/// Only the account itself learns it, and the owners of an organisation. It is
/// what the provider last said.
#[utoipa::path(
    get, path = "/onboarding", tag = "payments",
    params(("organisation" = Option<String>, Query, description = "The organisation, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The state.", body = OnboardingView),
        (status = 503, description = "`payments_off`: the hub has no payment provider, or is \
            not open for an organisation that begins.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
        NotItsOwner,
    ),
)]
async fn read(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<OnboardingView>, Failure> {
    let service = service(&state)?;
    let is_organisation = organisation_query::<Code>(&signed)?;
    let account = recipients::reading(&state, &signed).await?;
    let mut tx = begin_read_as::<Code>(state.pool(), standing(&state)?, &account).await?;
    let found = payees::find(&mut tx, &account).await?;
    if is_organisation && found.is_none() {
        opened_for_organisations(&state)?;
    }
    let state = found.as_ref().map(|payee| payee.state);
    let listed = found.filter(|_| service.opens(SupportKind::Supporters));
    Ok(Json(OnboardingView {
        state,
        countries: COUNTRIES.split(' ').collect(),
        supporters_shown: listed.map(|payee| payee.supporters_shown),
        takes_support: !is_organisation || service.opens(SupportKind::Organisations),
    }))
}

pub(crate) fn service(state: &AppState) -> Result<&PaymentService, Failure> {
    let off = Failure::refuse(Code::PaymentsOff, "This hub takes no payments.");
    state.extension::<PaymentService>().ok_or(off)
}

/// The service of a hub that is open for `kind`. Any other answers as one
/// without a provider.
pub(crate) fn opened(state: &AppState, kind: SupportKind) -> Result<&PaymentService, Failure> {
    let off = Failure::refuse(Code::PaymentsOff, "This hub takes no such payments.");
    Some(service(state)?)
        .filter(|service| service.opens(kind))
        .ok_or(off)
}

/// The service of a hub on which an organisation can set up: it can receive
/// support there or pay for work, and before either the provider checks it.
fn opened_for_organisations(state: &AppState) -> Result<&PaymentService, Failure> {
    if state.extension::<PaidWorkOpen>().is_some() {
        return service(state);
    }
    opened(state, SupportKind::Organisations)
}

pub(crate) fn standing(state: &AppState) -> Result<&dyn AccountStanding, Failure> {
    let missing = Failure::Internal("the app has no account standing");
    state.account_standing().ok_or(missing)
}

/// The log does not say for whom the provider failed.
fn unavailable(error: ProviderError) -> Failure {
    let error = log_word(&error);
    warn!(error, "payments: the provider did not set up a recipient");
    Failure::refuse(Code::ProviderUnavailable, "Ask for a link later.")
}

/// A new link into the payee's own connected account.
async fn link(
    pool: &PgPool,
    service: &PaymentService,
    payee: &Payee,
) -> Result<Json<OnboardingLink>, Failure> {
    let (provider, page) = (&*service.provider, &service.onboarding_page);
    let connected = match &payee.connected_account {
        Some(id) => ConnectedAccountId::new(id.clone()),
        None => {
            let (id, status) = create(pool, provider, payee).await?;
            payees::connect(pool, payee.payee, &id, status).await?
        }
    };
    let url = ask(provider.create_account_link(&connected, page, page)).await;
    let url = url.map_err(unavailable)?;
    Ok(Json(OnboardingLink { url }))
}

/// Finds or creates the connected account of a payee who has none stored.
async fn create(
    pool: &PgPool,
    provider: &dyn PaymentProvider,
    payee: &Payee,
) -> Result<(ConnectedAccountId, AccountStatus), Failure> {
    let reference = payee.payee.to_string();
    let now = clock(pool).await?;
    if payee.attempt > 0 {
        let since = payee.stated_at.saturating_sub(CLOCK_MARGIN);
        let listed = ask(provider.list_connected_accounts(since)).await;
        let mut listed = listed.map_err(unavailable)?.into_iter();
        if let Some(found) = listed.find(|a| a.reference.as_ref() == Some(&reference)) {
            return Ok((found.id, found.status));
        }
    }
    let attempt = payees::begin_attempt(pool, payee, now).await?;
    let open = || unavailable(ProviderError::Transient("the last call".to_owned()));
    let attempt = attempt.ok_or_else(open)?;
    let key = format!("account-{reference}-{attempt}");
    let holder = if payee.organisation {
        AccountHolder::Organisation
    } else {
        AccountHolder::Person
    };
    let created = provider.create_connected_account(holder, &payee.country, &reference, &key);
    let created = ask(created).await.map_err(unavailable)?;
    Ok((created, AccountStatus::Pending))
}
