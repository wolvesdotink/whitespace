//! Whether a person can support somebody, and on which terms.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::State;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};
use utoipa::{IntoResponses, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;
use ws_core::{
    AppState, LimitClass, PathId, Problem, SignedRequest, begin_read_as, hex, limited, no_query,
    path_id,
};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::onboarding::{Refusals, opened, service, standing};
use crate::recipients::takes_first;
use crate::split::{NOT_A_PROJECT, SupportSplit, for_supporters};
use crate::support::MINIMUM;
use crate::supporters;
use crate::{PaymentService, Recipient, SupportKind};

/// The operator's texts for people who give money, by their version, which is
/// the SHA-256 of the text. The binary puts them into the [`AppState`]. A hub
/// without this extension takes no support.
#[derive(Debug, Clone)]
pub struct SupportTerms(BTreeMap<String, String>);

impl SupportTerms {
    /// `bodies` are those of the answers to `GET /legal/support/{language}`.
    pub fn new(bodies: impl IntoIterator<Item = String>) -> Self {
        let versioned = |body: String| (hex(&Sha256::digest(&body)), body);
        Self(bodies.into_iter().map(versioned).collect())
    }

    /// Whether a text has this version now.
    pub(crate) fn serves(&self, version: &str) -> bool {
        self.0.contains_key(version)
    }

    /// Stores the text of this version, to which somebody agrees, for good.
    /// Answers whether there is one now.
    pub(crate) async fn keep(&self, pool: &PgPool, version: &str) -> Result<bool, sqlx::Error> {
        let Some(text) = self.0.get(version) else {
            return Ok(false);
        };
        let keep = "INSERT INTO payments.terms_texts VALUES ($1, $2) ON CONFLICT DO NOTHING";
        let keep = sqlx::query(keep).bind(version).bind(text);
        keep.execute(pool).await?;
        Ok(true)
    }
}

/// What a hub needs to take support: the provider, and the terms to agree to.
pub(crate) fn giving(state: &AppState) -> Result<(&PaymentService, &SupportTerms), Failure> {
    let detail = "This hub has no terms for supporters.";
    let terms = state.extension::<SupportTerms>();
    let terms = terms.ok_or(Failure::refuse(Code::PaymentsOff, detail))?;
    Ok((service(state)?, terms))
}

pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::AccountRead, routes!(read_recipient)))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(read_project_terms),
        ))
        .routes(limited(LimitClass::CostRead, routes!(read_platform)))
}

/// Whether the caller can support an account now, and on which terms.
#[derive(Serialize, ToSchema)]
struct RecipientView {
    /// Whether the caller can support this account. `false` never says why.
    can_receive: bool,
    /// The smallest amount in euro cents.
    minimum: u32,
    /// The most an account can give in 24 hours, in euro cents.
    maximum: u32,
    /// The commission a payment made now carries, in hundredths of a percent.
    commission_basis_points: u16,
    /// Whether the hub lets the caller give the same amount each month.
    monthly: bool,
    /// Whether everybody reads who supports this recipient, of those who
    /// choose `public`. Without it a client does not offer that choice.
    supporters_shown: bool,
}

/// The same for a project, and who gets the money.
#[derive(Serialize, ToSchema)]
struct ProjectTermsView {
    #[serde(flatten)]
    terms: RecipientView,
    /// How the money is divided now. `null` while the caller cannot support the
    /// project, and if its owner hides the split from supporters.
    split: Option<SupportSplit>,
}

/// What both routes answer without a provider.
#[derive(IntoResponses)]
#[expect(dead_code, reason = "it only describes the answers")]
enum NoTerms {
    /// `payments_off`: the hub has no payment provider, or no terms for
    /// supporters.
    #[response(status = 503, content_type = "application/problem+json")]
    Off(Problem),
}

/// Read whether an account can be supported.
///
/// `can_receive` is one answer for an unknown, deleted or closed account, the
/// caller's own, one that cannot receive money, an organisation whose page is not
/// public or that the caller owns, and one with a block in either direction.
/// A recipient who reached the limit of a day still counts as able.
#[utoipa::path(
    get, path = "/recipients/{account}", tag = "payments",
    params(("account" = String, Path, description = "The account, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The answer and the terms.", body = RecipientView),
        NoTerms,
        Refusals,
    ),
)]
async fn read_recipient(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<RecipientView>, Failure> {
    let recipient = path_id(path, "An account id is 32 lowercase hex digits.")?;
    let recipient = Recipient::Account(AccountId::from_bytes(recipient));
    let (_, terms) = terms(&state, &signed, recipient).await?;
    Ok(Json(terms))
}

/// Read whether a project can be supported, and how its money is divided.
///
/// `can_receive` is one answer for a project that is unknown, not public,
/// removed by a moderator or archived, whose owner cannot receive money or has
/// a closed account or has not said what the fund is for that gets a share, that
/// the caller belongs to, and with one of whose members
/// there is a block in either direction.
#[utoipa::path(
    get, path = "/projects/{id}/terms", tag = "payments",
    params(("id" = String, Path, description = "The project, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The answer, the terms and the split.", body = ProjectTermsView),
        NoTerms,
        Refusals,
    ),
)]
async fn read_project_terms(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<ProjectTermsView>, Failure> {
    let project = path_id(path, NOT_A_PROJECT)?;
    let (mut tx, terms) = terms(&state, &signed, Recipient::Project(project)).await?;
    let split = if terms.can_receive {
        let project = Uuid::from_bytes(project);
        for_supporters(&state, &mut tx, service(&state)?, project).await?
    } else {
        None
    };
    Ok(Json(ProjectTermsView { terms, split }))
}

/// On which terms anybody with an account can support the platform.
#[derive(Serialize, ToSchema)]
struct PlatformTermsView {
    /// The smallest amount in euro cents.
    minimum: u32,
    /// The most an account can give in 24 hours, in euro cents.
    maximum: u32,
    /// Whether the hub lets somebody give it the same amount each month.
    monthly: bool,
}

/// Read whether the platform itself can be supported.
///
/// The same for everybody and without a signature, as the cost page is, which
/// shows it. Such a payment carries no commission.
#[utoipa::path(
    get, path = "/platform", tag = "payments",
    responses(
        (status = 200, description = "It can, on these terms.", body = PlatformTermsView),
        (status = 503, description = "`payments_off`: the hub has no payment provider or no \
            terms for supporters, or is not open for support to the platform.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn read_platform(State(state): State<AppState>) -> Result<Json<PlatformTermsView>, Failure> {
    giving(&state)?;
    let service = opened(&state, SupportKind::Platform)?;
    Ok(Json(PlatformTermsView {
        minimum: MINIMUM,
        maximum: service.giver_cap,
        monthly: service.opens(SupportKind::Monthly),
    }))
}

/// The terms for the caller, and the transaction that read them.
async fn terms(
    state: &AppState,
    signed: &SignedRequest,
    recipient: Recipient,
) -> Result<(Transaction<'static, Postgres>, RecipientView), Failure> {
    let (service, _) = giving(state)?;
    no_query::<Code>(signed)?;
    let caller = signed.caller().account();
    let mut tx = begin_read_as::<Code>(state.pool(), standing(state)?, &caller).await?;
    let (_, can_receive) = takes_first(state, service, &mut tx, &caller, recipient).await?;
    let terms = RecipientView {
        can_receive,
        minimum: MINIMUM,
        maximum: service.giver_cap,
        commission_basis_points: service.rates.rate(&mut tx).await?.value(),
        monthly: service.opens(SupportKind::Monthly),
        supporters_shown: supporters::is_shown(&mut tx, service, recipient).await? == Some(true),
    };
    Ok((tx, terms))
}
