//! The account a request acts for: the caller's, or an organisation's.

use sqlx::PgConnection;
use ws_core::{ActingRole, AppState, Problem, SignedRequest, acting_account, reading_account};
use ws_protocol::{AccountId, KeyId};

use crate::error::{Code, Failure};
use crate::hosted::HostedMedia;
use crate::routes::standing;
use crate::store::lock_standing;

/// A signed request and the account it acts for: the caller's, or with the
/// query `organisation` that organisation's, in which the caller holds `role`.
#[derive(Clone, Copy)]
pub(crate) struct Acting<'a> {
    pub(crate) state: &'a AppState,
    pub(crate) account: AccountId,
    signed: &'a SignedRequest,
    role: ActingRole,
}

impl<'a> Acting<'a> {
    /// Refuses every other query, and a caller without the role. The role can
    /// end at once after, so a write asks again with [`lock`](Self::lock), apart
    /// from the report of a scan, which only queues a check of bytes the
    /// organisation holds.
    pub(crate) async fn of(
        state: &'a AppState,
        signed: &'a SignedRequest,
        role: ActingRole,
    ) -> Result<Self, Failure> {
        let mut query = signed.query_pairs().iter();
        if query.any(|(name, _)| name != b"organisation") {
            return Err(Failure::refuse(
                Code::Malformed,
                "This route takes no query but `organisation`.",
            ));
        }
        Ok(Self {
            state,
            account: reading_account(state, signed, role).await?,
            signed,
            role,
        })
    }

    /// The key an upload grant names as the one that asked. For an
    /// organisation it is the hub grant key: whoever stores the object would
    /// learn from a device key which member uploaded it.
    pub(crate) fn asking_key(&self, hosted: &HostedMedia) -> KeyId {
        let caller = self.signed.caller();
        if self.account == caller.account() {
            caller.key_id()
        } else {
            hosted.grant_key.key_id()
        }
    }

    /// As [`lock_standing`] for the account, and for an organisation also
    /// keeps the role until the transaction on `conn` ends. A suspended person
    /// changes nothing for one, also where they may take back what is their
    /// own. What only an owner decides for one is refused to a new device.
    pub(crate) async fn lock(&self, conn: &mut PgConnection) -> Result<(), Failure> {
        let account = acting_account(self.state, conn, self.signed, self.role).await?;
        let caller = self.signed.caller();
        if account != caller.account() {
            caller.refuse_suspended().map_err(Problem::from)?;
        }
        if self.role == ActingRole::Owner && account != caller.account() {
            let accounts = self.state.organisation_accounts();
            let accounts = accounts.ok_or(Failure::Internal("the app has no organisations"))?;
            accounts.refuse_new_device(conn, caller.key_id()).await?;
        }
        lock_standing(conn, standing(self.state)?, &account).await
    }
}
