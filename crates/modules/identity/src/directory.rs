//! The hub's records of device keys and its clock, for other modules:
//! the identity module's implementation of [`ws_core::KeyDirectory`] and
//! [`ws_core::KeyRecords`].

use std::sync::Arc;

use sqlx::PgConnection;
use ws_core::{
    DeviceKeyRecord, KeyDirectory, KeyRecords, LookupError, LookupFuture, RecordedDevice,
    RecordedRootKey,
};
use ws_protocol::{AccountId, KeyId, UnixTime};

use crate::clock::{Clock, SystemClock};
use crate::env::Env;
use crate::error::Failure;
use crate::store::{self, KeyStanding};

/// The identity module's [`KeyDirectory`] and [`KeyRecords`]. Put it into
/// the app state with
/// [`AppState::with_key_directory`](ws_core::AppState::with_key_directory)
/// and [`AppState::with_key_records`](ws_core::AppState::with_key_records).
///
/// - [`KeyRecords::lock_recorded_devices`] takes the same shared lock on
///   each key as [`KeyDirectory::lock_device_key`]. Like
///   [`KeyRecords::recorded_devices`], which takes none, it reads the
///   certificates and the revocations exactly as received.
/// - [`KeyDirectory::lock_device_key`] takes a shared lock on the key's
///   row. The recording of a revocation or sign-out takes an exclusive
///   lock on the same row first and reads the hub clock after it holds it.
///   So a revocation either is recorded before the caller locks the key,
///   and the caller sees it, or waits until the caller commits and then
///   records an R at or after every hub clock reading the caller took.
/// - [`KeyDirectory::hub_clock`] is the hub clock of section 11 of
///   `docs/protocol/identity.md`, the same one that dates revocations, so
///   a time another module records compares with R.
/// - [`KeyDirectory::peek_hub_clock`] reads the same clock without storing
///   it and without the clock row's lock, and
///   [`KeyDirectory::hub_clock_at_least`] stores a reading no earlier than
///   a peeked one.
///
/// It also implements [`ws_core::ReadingAccess`], [`ws_core::AccountCount`],
/// [`ws_core::AccountSuspension`] and [`ws_core::AccountStanding`]: its
/// shared lock on an account row conflicts with the deletion of the account,
/// which locks the row first.
///
/// Locks are taken in the module's order: account rows, then device key
/// rows, then the clock row.
pub struct IdentityDirectory {
    env: Env,
}

impl IdentityDirectory {
    /// The directory, reading the system time from the operating system.
    pub fn new() -> Self {
        Self::with_clock(Arc::new(SystemClock))
    }

    /// The directory, reading the system time from `clock`. For tests.
    pub fn with_clock(clock: Arc<dyn Clock>) -> Self {
        Self {
            env: Env::new(clock),
        }
    }

    pub(crate) fn env(&self) -> &Env {
        &self.env
    }
}

impl Default for IdentityDirectory {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for IdentityDirectory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdentityDirectory").finish_non_exhaustive()
    }
}

pub(crate) fn lookup_error(failure: Failure) -> LookupError {
    match failure {
        Failure::Database(err) => LookupError::Database(err),
        Failure::Internal(what) => LookupError::Internal(what),
        Failure::Refused(_) | Failure::RateLimited(_) | Failure::Suspended(_) => {
            LookupError::Internal("a lookup was refused")
        }
        Failure::HubKeyUnusable(why) => LookupError::HubKeyUnusable(why),
    }
}

fn record((account, key, revoked_at): KeyStanding) -> DeviceKeyRecord {
    DeviceKeyRecord {
        account,
        key,
        revoked_at,
    }
}

impl KeyDirectory for IdentityDirectory {
    fn lock_device_key<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        key_id: &'a KeyId,
    ) -> LookupFuture<'a, Option<DeviceKeyRecord>> {
        Box::pin(async move {
            store::lock_key_standing(conn, key_id, &self.env)
                .await
                .map(|standing| standing.map(record))
                .map_err(lookup_error)
        })
    }

    fn lock_publishing_key<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        caller: &'a AccountId,
        key_id: &'a KeyId,
    ) -> LookupFuture<'a, Option<DeviceKeyRecord>> {
        Box::pin(async move {
            let standing = self.lock_device_key(&mut *conn, key_id).await?;
            if standing.as_ref().is_some_and(|key| key.account == *caller) {
                let now = self.peek_hub_clock(&mut *conn).await?;
                let suspended = store::suspended(conn, caller, now).await;
                if suspended.map_err(lookup_error)?.is_some() {
                    return Err(LookupError::Busy);
                }
            }
            Ok(standing)
        })
    }

    fn device_keys<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        key_ids: &'a [KeyId],
    ) -> LookupFuture<'a, Vec<(KeyId, DeviceKeyRecord)>> {
        Box::pin(async move {
            store::key_standings(conn, key_ids)
                .await
                .map(|rows| rows.into_iter().map(|(id, s)| (id, record(s))).collect())
                .map_err(lookup_error)
        })
    }

    fn hub_clock<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, UnixTime> {
        Box::pin(async move {
            store::hub_clock(conn, &self.env)
                .await
                .map_err(lookup_error)
        })
    }

    fn peek_hub_clock<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, UnixTime> {
        Box::pin(async move {
            store::peek_hub_clock(conn, &self.env)
                .await
                .map_err(lookup_error)
        })
    }

    fn hub_clock_at_least<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        floor: UnixTime,
    ) -> LookupFuture<'a, UnixTime> {
        Box::pin(async move {
            store::hub_clock_at_least(conn, &self.env, floor)
                .await
                .map_err(lookup_error)
        })
    }
}

impl ws_core::AccountStanding for IdentityDirectory {
    fn lock_standing<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [ws_protocol::AccountId],
    ) -> LookupFuture<'a, Vec<ws_core::Standing>> {
        Box::pin(async move {
            store::lock_standing(conn, accounts)
                .await
                .map_err(lookup_error)
        })
    }

    fn deleted<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [ws_protocol::AccountId],
    ) -> LookupFuture<'a, Vec<ws_protocol::AccountId>> {
        Box::pin(async move {
            store::deleted_among(conn, accounts)
                .await
                .map_err(lookup_error)
        })
    }

    fn hidden<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [ws_protocol::AccountId],
    ) -> LookupFuture<'a, Vec<ws_protocol::AccountId>> {
        Box::pin(async move {
            store::hidden_among(conn, accounts)
                .await
                .map_err(lookup_error)
        })
    }

    fn barred<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [ws_protocol::AccountId],
    ) -> LookupFuture<'a, Vec<ws_protocol::AccountId>> {
        Box::pin(async move {
            let now = store::peek_hub_clock(&mut *conn, &self.env)
                .await
                .map_err(lookup_error)?;
            store::barred_among(conn, accounts, now)
                .await
                .map_err(lookup_error)
        })
    }

    fn is_organisation<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let found = store::is_organisation(conn, account).await;
            found.map_err(lookup_error)
        })
    }
}

impl ws_core::AccountSuspension for IdentityDirectory {
    fn lock<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let locked = store::lock_to_suspend(conn, account).await;
            locked.map_err(lookup_error)
        })
    }

    fn suspend<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        case_id: [u8; 16],
        ends_at: Option<UnixTime>,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let suspended = store::suspend(conn, account, case_id, ends_at, self.env()).await;
            suspended.map_err(lookup_error)
        })
    }

    fn lift<'a>(&'a self, conn: &'a mut PgConnection, case_id: [u8; 16]) -> LookupFuture<'a, ()> {
        Box::pin(async move { store::lift(conn, case_id).await.map_err(lookup_error) })
    }
}

impl ws_core::AccountCount for IdentityDirectory {
    fn count_accounts<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, u64> {
        Box::pin(async move {
            store::count_accounts(conn, None)
                .await
                .map_err(lookup_error)
        })
    }

    fn count_among<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, u64> {
        Box::pin(async move {
            store::count_accounts(conn, Some(accounts))
                .await
                .map_err(lookup_error)
        })
    }
}

impl KeyRecords for IdentityDirectory {
    fn recorded_devices<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        key_ids: &'a [KeyId],
    ) -> LookupFuture<'a, Vec<(KeyId, RecordedDevice)>> {
        Box::pin(async move {
            store::recorded_devices(conn, key_ids)
                .await
                .map_err(lookup_error)
        })
    }

    fn lock_recorded_devices<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        key_ids: &'a [KeyId],
    ) -> LookupFuture<'a, Vec<(KeyId, RecordedDevice)>> {
        Box::pin(async move {
            store::lock_recorded_devices(conn, key_ids)
                .await
                .map_err(lookup_error)
        })
    }

    fn account_device_keys<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<Vec<KeyId>>> {
        Box::pin(async move {
            store::account_device_keys(conn, account)
                .await
                .map_err(lookup_error)
        })
    }

    fn root_key<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<RecordedRootKey>> {
        Box::pin(async move {
            let found = store::recorded_root_keys(conn, std::slice::from_ref(account)).await;
            Ok(found
                .map_err(lookup_error)?
                .pop()
                .map(|(_, root_key)| root_key))
        })
    }

    fn lock_root_keys<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<(AccountId, RecordedRootKey)>> {
        Box::pin(async move {
            store::lock_recorded_root_keys(conn, accounts)
                .await
                .map_err(lookup_error)
        })
    }
}
