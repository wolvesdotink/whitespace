//! The routes of the staff module, mounted under `/staff`.

use std::collections::BTreeSet;

use axum::Json;
use axum::extract::State;
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{AppState, LimitClass, Permission, Problem, StaffRequest, limited, require};

use crate::{Role, store};

pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default().routes(limited(LimitClass::Staff, routes!(me)))
}

/// Who signed a staff request: what the admin app draws its navigation
/// from.
#[derive(Debug, Serialize, ToSchema)]
pub struct Me {
    /// The staff id, 32 lowercase hex digits.
    pub staff: String,
    /// The roles the staff member holds, in role order.
    pub roles: Vec<Role>,
    /// The permissions those roles hold together, in permission order.
    pub permissions: Vec<Permission>,
}

/// The signer's staff id, roles and permissions.
#[utoipa::path(
    get,
    path = "/me",
    tag = "staff",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The signer's staff id, roles and permissions.", body = Me),
        (
            status = 401,
            description = "`not_staff`: the request is not signed by a current staff key, \
                           one answer whatever the reason. `not_yet_valid`, `expired`: the \
                           signature's time is outside the clock skew. `replayed`: the hub \
                           accepted this request already.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn me(
    State(state): State<AppState>,
    staff: StaffRequest<require::AnyStaff>,
) -> Result<Json<Me>, Problem> {
    let id = staff.caller().staff();
    let roles = store::roles(state.pool(), id).await?;
    let permissions: BTreeSet<Permission> = roles
        .iter()
        .flat_map(|role| role.permissions().iter().copied())
        .collect();
    Ok(Json(Me {
        staff: id.as_bytes().iter().map(|b| format!("{b:02x}")).collect(),
        roles,
        permissions: permissions.into_iter().collect(),
    }))
}
