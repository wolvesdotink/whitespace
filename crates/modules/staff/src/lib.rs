//! The staff module: the people who run the platform, their staff keys and
//! roles, and the verifier of staff requests.
//!
//! Staff are not accounts. A staff member signs every request with a staff
//! key, as `docs/protocol/staff.md` describes, and holds roles; a [`Role`]
//! is a named set of [`Permission`]s, and [`Role::permissions`] is the one
//! place that maps them. [`StaffVerifier`] implements
//! [`ws_core::StaffRequestVerifier`], so a route of any module requires a
//! staff request with a [`ws_core::StaffRequest`] and never depends on
//! this crate.
//!
//! The first owner comes from a setting of the hub, applied at start with
//! [`enrol_first_owner`]. The README says why. Owners enrol the others,
//! give and take roles and revoke through the routes, and every such
//! change writes an entry to the staff log, a hash chain that [`Log`]
//! appends to and [`check_log`] checks.
//!
//! # Routes
//!
//! | Route | What it does |
//! |---|---|
//! | `GET /staff/me` | The signer's staff id, roles and permissions |
//! | `GET /staff/members`, `POST /staff/members` | List and enrol staff |
//! | `PUT /staff/members/{staff}/roles` | Set a member's roles |
//! | `POST /staff/members/{staff}/keys` | Add a staff key to a member |
//! | `DELETE /staff/members/{staff}`, `DELETE /staff/keys/{key_id}` | Revoke a member or a key |
//! | `GET /staff/log` | Read the staff log |

// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]

mod error;
mod log;
mod routes;
mod store;
mod verifier;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use ws_core::{AppState, Migration, Module, Permission};
use ws_crypto::{SignatureAlgorithm, VerifyingKey};

pub use error::Code;
pub use log::{Chain, Log, log_on_server};
pub use routes::{
    Enrolled, KeyAdded, ListedKey, LogEntry, LogPage, Me, Member, MemberList, NewKey, NewMember,
    Roles,
};
pub use store::FirstOwner;
pub use verifier::StaffVerifier;

/// A role: a named set of permissions, the roles of the plan's
/// "Administration and moderation".
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Runs the platform: holds every permission.
    Owner,
    /// Works the moderation queue.
    Moderator,
    /// Runs the infrastructure.
    Operator,
    /// Enters costs, and acts on payments: refunds them, holds back transfers
    /// to a recipient, and notes a failed refund as paid.
    Finance,
    /// Reads the staff log.
    Auditor,
    /// Chooses the posts of the collections in Explore.
    Curator,
}

impl Role {
    /// Every role.
    pub(crate) const ALL: [Self; 6] = [
        Role::Owner,
        Role::Moderator,
        Role::Operator,
        Role::Finance,
        Role::Auditor,
        Role::Curator,
    ];

    /// The role as the database stores it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Role::Owner => "owner",
            Role::Moderator => "moderator",
            Role::Operator => "operator",
            Role::Finance => "finance",
            Role::Auditor => "auditor",
            Role::Curator => "curator",
        }
    }

    /// The role stored as `text`, if it is one.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.as_str() == text)
    }

    /// The permissions the role holds. The one place that maps roles to
    /// permissions.
    pub const fn permissions(self) -> &'static [Permission] {
        match self {
            Role::Owner => Permission::ALL,
            Role::Moderator => &[Permission::Moderate],
            Role::Operator => &[Permission::OperateInfrastructure],
            Role::Finance => &[Permission::EnterCosts],
            Role::Auditor => &[Permission::ReadStaffLog],
            Role::Curator => &[Permission::Curate],
        }
    }
}

/// The staff module.
#[derive(Debug, Default)]
pub struct Staff;

impl Staff {
    /// The module.
    pub fn new() -> Self {
        Self
    }
}

impl Module for Staff {
    fn name(&self) -> &'static str {
        "staff"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![
            Migration::new(1, "staff", include_str!("../migrations/0001_staff.sql")),
            Migration::new(2, "log", include_str!("../migrations/0002_log.sql")),
            Migration::new(3, "curator", include_str!("../migrations/0003_curator.sql")),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router()
    }
}

/// A staff key from its text form: the encoded ML-DSA-65 verifying key in
/// base64url without padding, the encoding of an account's device key.
pub fn parse_staff_key(text: &str) -> Option<VerifyingKey> {
    let bytes = URL_SAFE_NO_PAD.decode(text).ok()?;
    VerifyingKey::from_bytes(&bytes)
        .ok()
        .filter(|key| key.algorithm() == SignatureAlgorithm::MlDsa65)
}

/// Enrols the holder of `key` as the first owner, if the hub has no staff
/// member yet, and writes the entry without an actor to the staff log. It
/// converges: run again with the same key, it finds the key and changes
/// nothing; once any staff member exists, it enrols nobody.
///
/// # Errors
///
/// The database error.
pub async fn enrol_first_owner(
    pool: &PgPool,
    key: &VerifyingKey,
) -> Result<FirstOwner, sqlx::Error> {
    store::enrol_first_owner(pool, key)
        .await
        .map_err(store::database)
}

/// Checks the staff log's hash chain from its first entry: the hash of
/// the newest entry, or the first entry that does not fit.
///
/// # Errors
///
/// The database error.
pub async fn check_log(pool: &PgPool) -> Result<Chain, sqlx::Error> {
    log::check(pool).await
}
