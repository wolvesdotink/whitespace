//! Liveness and readiness endpoints for load balancers and orchestrators.

use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Serialize;
use tracing::warn;
use utoipa::ToSchema;
use ws_core::{AppState, Problem};

/// How long the readiness check waits for the database. Short, because a
/// probe that hangs is no better than one that fails.
const READY_TIMEOUT: Duration = Duration::from_secs(2);

/// The body of a successful health check.
#[derive(Debug, Serialize, ToSchema)]
pub struct Health {
    /// Always `ok`.
    #[schema(example = "ok")]
    status: &'static str,
}

impl Health {
    fn ok() -> Json<Self> {
        Json(Self { status: "ok" })
    }
}

/// Liveness: the process is up and serving HTTP.
///
/// Checks nothing else, so a database outage does not get the process
/// restarted.
#[utoipa::path(
    get,
    path = "/healthz",
    tag = "health",
    responses((status = 200, description = "The process is up.", body = Health)),
)]
pub async fn healthz() -> Json<Health> {
    Health::ok()
}

/// Readiness: the process can serve requests because the database answers.
#[utoipa::path(
    get,
    path = "/readyz",
    tag = "health",
    responses(
        (status = 200, description = "The database answers.", body = Health),
        (
            status = 503,
            description = "The database does not answer.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
pub async fn readyz(State(state): State<AppState>) -> Result<Json<Health>, Problem> {
    let check = sqlx::query("SELECT 1").execute(state.pool());
    let detail = match tokio::time::timeout(READY_TIMEOUT, check).await {
        Ok(Ok(_)) => return Ok(Health::ok()),
        Ok(Err(err)) => {
            warn!(error = %err, "readiness check failed");
            "The database is not reachable."
        }
        Err(_) => {
            warn!("readiness check timed out");
            "The database did not answer in time."
        }
    };
    Err(Problem::new(StatusCode::SERVICE_UNAVAILABLE).with_detail(detail))
}
