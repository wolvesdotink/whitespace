//! The reboot of a declared server, and how it ended.

use std::collections::HashMap;
use std::num::NonZeroU64;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use tokio::sync::Mutex;
use tokio::time::Instant;
use tracing::warn;
use utoipa::ToSchema;
use ws_core::{
    AppState, PROBLEM_JSON, Problem, StaffAction, StaffCaller, StaffLogEntry, StaffRequest,
    StaffResource, require,
};
use ws_hetzner::{Error as ProviderError, Hetzner};

use crate::config::Actions;
use crate::lists::{KeptServers, OpsServer, list};
use crate::problems::{
    ActionCode, ReadCode, extension, failure, internal, retry_after, seconds_until,
};
use crate::{FRESH_FOR, REBOOT_HOLD};

/// The answer of `POST /ops/servers/{id}/reboot`: the provider accepted
/// the reboot. The action runs on after the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
pub struct RebootAccepted {
    /// The provider's id of the action.
    pub action_id: u64,
    /// How far the action got when the provider answered.
    pub status: ActionStatus,
}

/// The status of an action at the provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActionStatus {
    /// Running.
    Running,
    /// Ended well.
    Success,
    /// Failed.
    Error,
    /// A status this version of the service does not know.
    Unrecognised,
}

impl From<ws_hetzner::ActionStatus> for ActionStatus {
    fn from(status: ws_hetzner::ActionStatus) -> Self {
        match status {
            ws_hetzner::ActionStatus::Running => ActionStatus::Running,
            ws_hetzner::ActionStatus::Success => ActionStatus::Success,
            ws_hetzner::ActionStatus::Error => ActionStatus::Error,
            ws_hetzner::ActionStatus::Unrecognised => ActionStatus::Unrecognised,
        }
    }
}

impl From<ws_hetzner::Action> for RebootAccepted {
    fn from(action: ws_hetzner::Action) -> Self {
        Self {
            action_id: action.id.get(),
            status: action.status.into(),
        }
    }
}

/// The answer of `GET /ops/servers/{id}/reboot/{action_id}`: how a reboot
/// stands at the provider now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct RebootRead {
    /// The provider's id of the action.
    pub action_id: u64,
    /// How far it got: `running` until it ends in `success` or `error`.
    pub status: ActionStatus,
    /// For `error`, the provider's fixed code for machines, such as
    /// `action_failed`, if it is 1 to 64 of `a` to `z`, `0` to `9` and
    /// `_`; null otherwise.
    pub error_code: Option<String>,
}

/// Whether the list shows `server` with a label `service`: a server the
/// service acts on.
fn declared(server: &OpsServer) -> bool {
    server.service.as_deref().is_some_and(|s| !s.is_empty())
}

/// What the provider answered to a reboot of one server.
type Rebooted = Result<RebootAccepted, ProviderError>;

/// How long the service keeps `outcome` and answers it again: an accepted
/// reboot for [`REBOOT_HOLD`], and so a failure after which the provider
/// may still have accepted the reboot (no answer, or one the client cannot
/// use), so that asking again does not reboot the server a second time. A
/// refusal, or an action that failed at once, for [`FRESH_FOR`], as a
/// failed read.
fn kept_for(outcome: &Rebooted) -> Duration {
    match outcome {
        Ok(accepted) if accepted.status != ActionStatus::Error => REBOOT_HOLD,
        Err(
            ProviderError::Unavailable
            | ProviderError::TimedOut
            | ProviderError::TooLarge
            | ProviderError::Malformed
            | ProviderError::UnexpectedStatus(_),
        ) => REBOOT_HOLD,
        Ok(_) | Err(_) => FRESH_FOR,
    }
}

/// Asks the provider for reboots, one at a time, and keeps each server's
/// last outcome for [`kept_for`]. It sits in the state as an extension.
pub(crate) struct Rebooter {
    hetzner: Arc<Hetzner>,
    kept: Arc<Mutex<HashMap<NonZeroU64, (Instant, Rebooted)>>>,
}

impl Rebooter {
    pub(crate) fn new(hetzner: &Arc<Hetzner>) -> Self {
        Self {
            hetzner: Arc::clone(hetzner),
            kept: Arc::default(),
        }
    }

    /// The kept outcome for `server`, or: the staff log's entry, then the
    /// provider's answer, which is kept. Each with when the service asks
    /// the provider for this server again. `Err` is the log's refusal.
    ///
    /// The work runs in a task of its own that holds the lock, so a caller
    /// who goes away cancels neither the entry nor the call, and the outcome
    /// is kept whoever waits for it.
    async fn reboot(
        &self,
        state: AppState,
        caller: StaffCaller,
        server: NonZeroU64,
    ) -> Result<Result<(Rebooted, Option<Instant>), Response>, tokio::task::JoinError> {
        let mut kept = Arc::clone(&self.kept).lock_owned().await;
        let hetzner = Arc::clone(&self.hetzner);
        tokio::spawn(async move {
            kept.retain(|_, (at, outcome)| at.elapsed() < kept_for(outcome));
            if let Some((at, outcome)) = kept.get(&server) {
                return Ok((*outcome, at.checked_add(kept_for(outcome))));
            }
            log_reboot(&state, caller, server).await?;
            let outcome = hetzner.reboot(server).await.map(RebootAccepted::from);
            if let Err(err) = &outcome {
                warn!(error = %err, "the provider accepted no reboot");
            }
            let at = Instant::now();
            let next = at.checked_add(kept_for(&outcome));
            kept.insert(server, (at, outcome));
            Ok((outcome, next))
        })
        .await
    }
}

/// Writes the staff log's entry for a reboot of `server` by `caller`, on a
/// transaction of its own that commits before the provider is asked.
async fn log_reboot(
    state: &AppState,
    caller: StaffCaller,
    server: NonZeroU64,
) -> Result<(), Response> {
    let log = state
        .staff_log()
        .ok_or_else(|| internal("the state has no staff log"))?;
    let entry = StaffLogEntry {
        action: StaffAction::ServerReboot,
        resource: StaffResource::Server(server.get().to_be_bytes()),
    };
    let database = |_| internal("the database took no staff log entry for a reboot");
    let mut tx = state.pool().begin().await.map_err(database)?;
    log.append(&mut tx, caller, entry)
        .await
        .map_err(IntoResponse::into_response)?;
    tx.commit().await.map_err(database)
}

#[utoipa::path(
    post,
    path = "/ops/servers/{id}/reboot",
    tag = "ops",
    params(("id" = String, Path, description = "The provider's id of the server, as the list gives it.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 202, description = "The provider accepted a graceful reboot: an ACPI request that the server's operating system must act on. The action runs on; the list's status shows the server stopping and starting. Each accepted request writes an entry `server_reboot` to the staff log before the provider is asked. Asking again within five minutes of an accepted reboot answers the same action, asks the provider nothing and writes no entry. One operator's request is enough: no second operator confirms.", body = RebootAccepted),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `operate_infrastructure` or was revoked before the log entry.", body = Problem, content_type = PROBLEM_JSON),
        (status = 403, description = "`missing_permission`: the signer does not hold `operate_infrastructure`. `actions_off`: the service only shows the servers, as `actions` in the answer of `GET /ops/servers` says.", body = Problem, content_type = PROBLEM_JSON),
        (status = 404, description = "`server_not_found`: the list, or the provider, has no server with this id.", body = Problem, content_type = PROBLEM_JSON),
        (status = 409, description = "`server_not_declared`: the server carries no label `service`, so nobody declared it in `infra/`. `server_busy`: the provider takes no action on the server now, because one already runs or the server is protected or unavailable; `Retry-After` says when the service asks again.", body = Problem, content_type = PROBLEM_JSON),
        (status = 502, description = "The provider gave no list, or accepted no reboot, with the codes of `GET /ops/servers` and `token_read_only`: an owner must replace the token with one that may write. After a failure the provider answered late or unclearly to, it may still have accepted the reboot; the list's status shows it. `Retry-After` says when the service asks the provider again.", body = Problem, content_type = PROBLEM_JSON),
    ),
)]
pub(crate) async fn reboot(
    State(state): State<AppState>,
    id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::OperateInfrastructure>,
) -> Result<Response, Response> {
    if *extension::<Actions>(&state)? == Actions::Off {
        return Err(ActionCode::ActionsOff.problem());
    }
    let rebooter = extension::<Rebooter>(&state)?;
    let server = id
        .ok()
        .and_then(|Path(id)| id.parse::<NonZeroU64>().ok())
        .ok_or_else(|| ActionCode::ServerNotFound.problem())?;
    let list = list::<KeptServers>(&state).await?;
    let found = list
        .servers
        .iter()
        .find(|s| s.id == server.get())
        .ok_or_else(|| ActionCode::ServerNotFound.problem())?;
    if !declared(found) {
        return Err(ActionCode::ServerNotDeclared.problem());
    }
    let (rebooted, next_call) = rebooter
        .reboot(state.clone(), staff.caller(), server)
        .await
        .map_err(|err| internal(&format!("the reboot failed: {err}")))??;
    let accepted = rebooted.map_err(|error| failure(error, true, next_call))?;
    Ok((StatusCode::ACCEPTED, Json(accepted)).into_response())
}

/// What a read of a reboot of one server gave: the reboot, or why not, with
/// [`ProviderError::NotFound`] also for an action that is not a reboot of
/// that server.
type ReadOutcome = Result<RebootRead, ProviderError>;

/// What [`RebootReader::read`] answers, each with when the service asks the
/// provider for this server again.
enum Kept {
    /// The outcome of a read of the action asked for.
    Outcome(ReadOutcome, Option<Instant>),
    /// The service read another action of this server too recently.
    TooSoon(Option<Instant>),
}

/// Reads reboots, one read at a time, and keeps each server's last read,
/// with its action id, for [`FRESH_FOR`]. It sits in the state as an
/// extension. Only a declared server of the list gets an entry, so the
/// entries are at most the list's servers, each some hundred bytes.
pub(crate) struct RebootReader {
    hetzner: Arc<Hetzner>,
    kept: Arc<Mutex<HashMap<NonZeroU64, KeptRead>>>,
}

/// When a read was made, of which action, and what it gave.
type KeptRead = (Instant, NonZeroU64, ReadOutcome);

impl RebootReader {
    pub(crate) fn new(hetzner: &Arc<Hetzner>) -> Self {
        Self {
            hetzner: Arc::clone(hetzner),
            kept: Arc::default(),
        }
    }

    /// How the reboot `action` of `server` stands: the kept read of the
    /// server if it is younger than [`FRESH_FOR`] and of this action,
    /// [`Kept::TooSoon`] if it is of another action, else the provider's
    /// answer, which is kept. So the provider sees at most one read per
    /// server a minute, whichever ids a caller names.
    ///
    /// The read runs in a task of its own that holds the lock, so a caller
    /// who goes away cancels nothing.
    async fn read(
        &self,
        server: NonZeroU64,
        action: NonZeroU64,
    ) -> Result<Kept, tokio::task::JoinError> {
        let mut kept = Arc::clone(&self.kept).lock_owned().await;
        let hetzner = Arc::clone(&self.hetzner);
        tokio::spawn(async move {
            kept.retain(|_, (at, _, _)| at.elapsed() < FRESH_FOR);
            if let Some((at, id, outcome)) = kept.get(&server) {
                let next = at.checked_add(FRESH_FOR);
                return if *id == action {
                    Kept::Outcome(outcome.clone(), next)
                } else {
                    Kept::TooSoon(next)
                };
            }
            let outcome = match hetzner.read_reboot(action).await {
                Ok(reboot) if reboot.server == server => Ok(RebootRead {
                    action_id: action.get(),
                    status: reboot.status.into(),
                    error_code: reboot.error_code,
                }),
                Ok(_) => Err(ProviderError::NotFound),
                Err(error) => Err(error),
            };
            if let Err(err) = &outcome
                && *err != ProviderError::NotFound
            {
                warn!(error = %err, "no read of a reboot");
            }
            let at = Instant::now();
            kept.insert(server, (at, action, outcome.clone()));
            Kept::Outcome(outcome, at.checked_add(FRESH_FOR))
        })
        .await
    }
}

#[utoipa::path(
    get,
    path = "/ops/servers/{id}/reboot/{action_id}",
    tag = "ops",
    params(
        ("id" = String, Path, description = "The provider's id of the server, as the list gives it."),
        ("action_id" = String, Path, description = "The provider's id of the action, as `POST /ops/servers/{id}/reboot` answered it."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "How the reboot stands at the provider, as it answered at most 60 seconds ago: `running`, or how it ended, `success` or `error` with the provider's code if it has the form of one. Reads nothing but the action and changes nothing; writes no staff log entry.", body = RebootRead),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = PROBLEM_JSON),
        (status = 403, description = "`missing_permission`: the signer does not hold `operate_infrastructure`.", body = Problem, content_type = PROBLEM_JSON),
        (status = 404, description = "`action_not_found`: the list shows no server with this id and a label `service`, or the provider has no action with this id that is a reboot of that server alone.", body = Problem, content_type = PROBLEM_JSON),
        (status = 429, description = "`read_too_soon`: the service read another action of this server less than 60 seconds ago; `Retry-After` says when it asks the provider again.", body = Problem, content_type = PROBLEM_JSON),
        (status = 502, description = "The provider gave no list, or no answer to the read, with the codes of `GET /ops/servers` but `servers_changed` for the read. `Retry-After` says when the service asks the provider again, or when the provider's budget is full again if later.", body = Problem, content_type = PROBLEM_JSON),
    ),
)]
pub(crate) async fn reboot_read(
    State(state): State<AppState>,
    ids: Result<Path<(String, String)>, PathRejection>,
    _staff: StaffRequest<require::OperateInfrastructure>,
) -> Result<Response, Response> {
    let reader = extension::<RebootReader>(&state)?;
    let not_found = || ReadCode::ActionNotFound.problem();
    let parse = |id: String| id.parse::<NonZeroU64>().ok();
    let (server, action) = ids
        .ok()
        .and_then(|Path((server, action))| Some((parse(server)?, parse(action)?)))
        .ok_or_else(not_found)?;
    let list = list::<KeptServers>(&state).await?;
    if !list
        .servers
        .iter()
        .any(|s| s.id == server.get() && declared(s))
    {
        return Err(not_found());
    }
    let kept = reader
        .read(server, action)
        .await
        .map_err(|err| internal(&format!("the read of a reboot failed: {err}")))?;
    match kept {
        Kept::Outcome(Ok(read), _) => Ok(Json(read).into_response()),
        Kept::Outcome(Err(ProviderError::NotFound), _) => Err(not_found()),
        Kept::Outcome(Err(error), next_call) => Err(failure(error, false, next_call)),
        Kept::TooSoon(next_call) => Err(retry_after(
            ReadCode::ReadTooSoon.problem(),
            seconds_until(next_call),
        )),
    }
}
