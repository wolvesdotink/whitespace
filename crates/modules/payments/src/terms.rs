//! Whether a person can support somebody, and on which terms.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::State;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AppState, LimitClass, PathId, Problem, SignedRequest, begin_read_as, hex, limited, no_query,
    path_id,
};
use ws_protocol::AccountId;

use crate::PaymentService;
use crate::error::{Code, Failure};
use crate::onboarding::{Refusals, service, standing};
use crate::recipients::takes_from;
use crate::support::MINIMUM;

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
    OpenApiRouter::default().routes(limited(LimitClass::AccountRead, routes!(read_recipient)))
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
}

/// Read whether an account can be supported.
///
/// `can_receive` is one answer for an unknown, deleted or closed account, the
/// caller's own, one that cannot receive money, an organisation whose page is not
/// public or that the caller owns, and one with a block in either direction.
/// Nobody can support an organisation each month yet. A recipient who reached the limit of a day still counts as able.
#[utoipa::path(
    get, path = "/recipients/{account}", tag = "payments",
    params(("account" = String, Path, description = "The account, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The answer and the terms.", body = RecipientView),
        (status = 503, description = "`payments_off`: the hub has no payment provider, or no \
            terms for supporters.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
    ),
)]
async fn read_recipient(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<RecipientView>, Failure> {
    let (service, _) = giving(&state)?;
    no_query::<Code>(&signed)?;
    let recipient = path_id(path, "An account id is 32 lowercase hex digits.")?;
    let recipient = AccountId::from_bytes(recipient);
    let caller = signed.caller().account();
    let missing = Failure::Internal("the app has no block check");
    let blocks = state.block_check().ok_or(missing)?;
    let standing = standing(&state)?;
    let mut tx = begin_read_as::<Code>(state.pool(), standing, &caller).await?;
    let enabled: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM payments.payees \
             WHERE account = $1 AND state = 'enabled' AND NOT suspended)",
    )
    .bind(&recipient.as_bytes()[..])
    .fetch_one(&mut *tx)
    .await?;
    let can_receive = enabled
        && takes_from(&state, &mut tx, &caller, &recipient).await?
        && !blocks.blocked_between(&mut tx, &caller, &recipient).await?;
    Ok(Json(RecipientView {
        can_receive,
        minimum: MINIMUM,
        maximum: service.giver_cap,
        commission_basis_points: service.rates.rate(&mut tx).await?.value(),
    }))
}
