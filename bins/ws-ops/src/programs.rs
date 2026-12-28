//! The hub's programs, on which host and in which version each runs.

use axum::Json;
use axum::extract::State;
use axum::response::Response;
use serde::Serialize;
use time::OffsetDateTime;
use utoipa::ToSchema;
use ws_core::{
    AppState, PROBLEM_JSON, Problem, Program, SeenProgram, StaffRequest, loggable_database_error,
    require, running_programs,
};

use crate::problems::{extension, internal};

/// One program of the platform, as an operator sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct OpsProgram {
    /// Its name: `ws-api`, `ws-ops` or `ws-worker`.
    pub name: String,
    /// The name of the server it runs on.
    pub host: String,
    /// The version of its release, such as `20261224-0123456789ab`, with
    /// `-modified` at its end if a file differed from the commit. Null for a
    /// program that `deploy/release.sh` did not build.
    pub version: Option<String>,
    /// When it started, in seconds since the Unix epoch.
    pub started: i64,
    /// When it last reported, in seconds since the Unix epoch.
    pub last_seen: i64,
    /// Whether it has not reported for more than three minutes. It reports
    /// every minute, so it is stopped or cannot reach the database.
    pub silent: bool,
}

/// The answer of `GET /ops/programs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ProgramList {
    /// The programs that reported in the last 30 days, by name and host.
    pub programs: Vec<OpsProgram>,
}

impl From<SeenProgram> for OpsProgram {
    fn from(program: SeenProgram) -> Self {
        Self {
            name: program.name,
            host: program.host,
            version: program.version,
            started: program.started.unix_timestamp(),
            last_seen: program.last_seen.unix_timestamp(),
            silent: program.silent,
        }
    }
}

#[utoipa::path(
    get,
    path = "/ops/programs",
    tag = "ops",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The hub, its worker and this service, by name and host, each with the version it runs. The service that converts videos has no database and is not among them.", body = ProgramList),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = PROBLEM_JSON),
        (status = 403, description = "`missing_permission`: the signer does not hold `operate_infrastructure`.", body = Problem, content_type = PROBLEM_JSON),
    ),
)]
pub(crate) async fn programs(
    State(state): State<AppState>,
    _staff: StaffRequest<require::OperateInfrastructure>,
) -> Result<Json<ProgramList>, Response> {
    let this = extension::<Program>(&state)?.clone();
    let seen = running_programs(state.pool())
        .await
        .map_err(|err| internal(&loggable_database_error(&err)))?;
    let mut programs: Vec<_> = seen.into_iter().map(OpsProgram::from).collect();
    // Its login may not write the table, and it answers, so it runs.
    programs.push(OpsProgram::from(SeenProgram {
        name: this.name.to_owned(),
        host: this.host,
        version: this.version.map(str::to_owned),
        started: this.started,
        last_seen: OffsetDateTime::now_utc(),
        silent: false,
        open_parts: None,
    }));
    programs.sort_by(|a, b| (&a.name, &a.host).cmp(&(&b.name, &b.host)));
    Ok(Json(ProgramList { programs }))
}
