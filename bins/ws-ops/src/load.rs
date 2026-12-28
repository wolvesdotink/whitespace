//! The load of a server over its last 24 full hours: how many cores were
//! busy, on average and in the busiest hour, and how much it sent.

use std::collections::HashMap;
use std::num::NonZeroU64;
use std::sync::Arc;

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use time::OffsetDateTime;
use tokio::sync::Mutex;
use tokio::time::Instant;
use tracing::warn;
use utoipa::ToSchema;
use ws_core::{AppState, PROBLEM_JSON, Problem, StaffRequest, require};
use ws_hetzner::{Error as ProviderError, Hetzner, LOAD_HOURS, LoadHour};

use crate::FRESH_FOR;
use crate::lists::{KeptServers, list};
use crate::problems::{ActionCode, extension, failure, internal};

/// The answer of `GET /ops/servers/{id}/load`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, ToSchema)]
pub struct ServerLoad {
    /// When the 24 hours end: the last full hour, in seconds since the Unix
    /// epoch.
    pub until: i64,
    /// What the provider measured, or null if it has no numbers of any of
    /// the hours. That is no load of zero: the server can be new or off.
    pub measured: Option<MeasuredLoad>,
}

/// What the provider measured in the hours it has numbers of.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, ToSchema)]
pub struct MeasuredLoad {
    /// How many of the 24 hours have numbers, 1 to 24. The other members
    /// are about these alone.
    pub hours: u32,
    /// The cores that were busy, on average: 0.5 is half of one core.
    pub average_cores: f64,
    /// The cores that were busy in the busiest hour, on average.
    pub busiest_cores: f64,
    /// When the busiest hour starts, in seconds since the Unix epoch.
    pub busiest_from: i64,
    /// The bytes sent over the public interface.
    pub sent_bytes: f64,
}

/// The load that `hours` make, or `None` for none.
fn measured(hours: &[LoadHour]) -> Option<MeasuredLoad> {
    let busiest = hours.iter().max_by(|a, b| a.cores.total_cmp(&b.cores))?;
    let count = u32::try_from(hours.len()).ok()?;
    let total = |of: fn(&LoadHour) -> f64| hours.iter().fold(0.0, |sum, hour| sum + of(hour));
    Some(MeasuredLoad {
        hours: count,
        average_cores: total(|hour| hour.cores) / f64::from(count),
        busiest_cores: busiest.cores,
        busiest_from: busiest.start.unix_timestamp(),
        sent_bytes: total(|hour| hour.sent_bytes),
    })
}

/// When a read was made, and what it gave.
type KeptLoad = (Instant, Result<ServerLoad, ProviderError>);

/// Reads loads, one read at a time, and keeps each server's last outcome
/// for [`FRESH_FOR`]. It sits in the state as an extension. Only a server
/// of the list gets an entry, each some hundred bytes.
pub(crate) struct LoadReader {
    hetzner: Arc<Hetzner>,
    kept: Arc<Mutex<HashMap<NonZeroU64, KeptLoad>>>,
}

impl LoadReader {
    pub(crate) fn new(hetzner: &Arc<Hetzner>) -> Self {
        Self {
            hetzner: Arc::clone(hetzner),
            kept: Arc::default(),
        }
    }

    /// The outcome of a read of `server` at most [`FRESH_FOR`] old. The
    /// read runs in a task of its own that holds the lock, so a caller who
    /// goes away cancels nothing.
    async fn read(&self, server: NonZeroU64) -> Result<KeptLoad, tokio::task::JoinError> {
        let mut kept = Arc::clone(&self.kept).lock_owned().await;
        let hetzner = Arc::clone(&self.hetzner);
        tokio::spawn(async move {
            kept.retain(|_, (at, _)| at.elapsed() < FRESH_FOR);
            if let Some(load) = kept.get(&server) {
                return *load;
            }
            let outcome = read_day(&hetzner, server).await;
            if let Err(err) = &outcome
                && *err != ProviderError::NotFound
            {
                warn!(error = %err, "no load of a server");
            }
            let load = (Instant::now(), outcome);
            kept.insert(server, load);
            load
        })
        .await
    }
}

/// The load of `server` in the 24 hours that end with the last full one.
async fn read_day(hetzner: &Hetzner, server: NonZeroU64) -> Result<ServerLoad, ProviderError> {
    let until = OffsetDateTime::now_utc().truncate_to_hour();
    let from = until
        .checked_sub(time::Duration::hours(i64::from(LOAD_HOURS)))
        .ok_or(ProviderError::Malformed)?;
    let hours = hetzner.load(server, from).await?;
    Ok(ServerLoad {
        until: until.unix_timestamp(),
        measured: measured(&hours),
    })
}

#[utoipa::path(
    get,
    path = "/ops/servers/{id}/load",
    tag = "ops",
    params(("id" = String, Path, description = "The provider's id of the server, as the list gives it.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The load of the server in its last 24 full hours, as the provider answered at most 60 seconds ago. Changes nothing and writes no staff log entry.", body = ServerLoad),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = PROBLEM_JSON),
        (status = 403, description = "`missing_permission`: the signer does not hold `operate_infrastructure`.", body = Problem, content_type = PROBLEM_JSON),
        (status = 404, description = "`server_not_found`: the list shows no server with this id, or the provider has none.", body = Problem, content_type = PROBLEM_JSON),
        (status = 502, description = "The provider gave no list or no load, with the codes of `GET /ops/servers` but `servers_changed` for the load. `Retry-After` says when the service asks the provider again, or when the provider's budget is full again if later.", body = Problem, content_type = PROBLEM_JSON),
    ),
)]
pub(crate) async fn load(
    State(state): State<AppState>,
    id: Result<Path<String>, PathRejection>,
    _staff: StaffRequest<require::OperateInfrastructure>,
) -> Result<Response, Response> {
    let reader = extension::<LoadReader>(&state)?;
    let not_found = || ActionCode::ServerNotFound.problem();
    let server = id
        .ok()
        .and_then(|Path(id)| id.parse::<NonZeroU64>().ok())
        .ok_or_else(not_found)?;
    let list = list::<KeptServers>(&state).await?;
    if !list.servers.iter().any(|s| s.id == server.get()) {
        return Err(not_found());
    }
    let (at, outcome) = reader
        .read(server)
        .await
        .map_err(|err| internal(&format!("the read of a load failed: {err}")))?;
    match outcome {
        Ok(load) => Ok(Json(load).into_response()),
        Err(ProviderError::NotFound) => Err(not_found()),
        Err(error) => Err(failure(error, false, at.checked_add(FRESH_FOR))),
    }
}
