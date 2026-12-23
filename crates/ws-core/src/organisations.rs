//! What the identity and the organisations module ask each other about the
//! account of an organisation: section 20 of `docs/protocol/identity.md`.

use std::any::Any;
use std::pin::Pin;

use sqlx::{PgConnection, Postgres, Transaction};
use ws_crypto::VerifyingKey;
use ws_protocol::{AccountId, KeyId, UnixTime};

use crate::{LookupFuture, Problem};

/// The least role in an organisation that an act for it needs. Each includes
/// the ones before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ActingRole {
    /// Publishes in the organisation's voice.
    Editor,
    /// Also passes on the voice key.
    Admin,
    /// Also decides which voice key counts, and ends the organisation.
    Owner,
}

/// Who may act for an organisation.
pub trait ActsFor: Any + Send + Sync + 'static {
    /// Whether `person` holds at least `role` in `organisation` now. False
    /// for an organisation or a person the hub does not know.
    ///
    /// Locks the row of the organisation and then the membership, shared, so
    /// neither ends before the caller commits. Call it at `READ COMMITTED`,
    /// after the locks of accounts and device keys, and before any reading
    /// of the hub clock.
    fn acts_for<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        person: &'a AccountId,
        organisation: &'a AccountId,
        role: ActingRole,
    ) -> LookupFuture<'a, bool>;
}

/// A future returned by the methods of [`OrganisationAccounts`]. Its problem
/// is the answer for the caller of the route, and the transaction must then
/// not commit.
pub type OrganisationFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, Problem>> + Send + 'a>>;

/// The accounts of organisations, which the identity module holds.
///
/// Every method runs in the caller's transaction, at `READ COMMITTED`. The
/// caller has checked that the person who asks is an owner of the
/// organisation, under the lock of the organisation's row and of that
/// person's account.
///
/// [`reserve`](Self::reserve), [`approve`](Self::approve),
/// [`revoke`](Self::revoke) and [`end`](Self::end) read the hub clock, whose
/// lock is the last of a transaction: the caller takes all of its own first.
///
/// A deleted account is refused with `account_deleted`, apart from
/// [`end`](Self::end).
pub trait OrganisationAccounts: Any + Send + Sync + 'static {
    /// Locks the account of `organisation` with its keys, or its id while it
    /// has no account, until the transaction ends. Call it before every
    /// other lock of the transaction, and for several organisations in the
    /// order of their ids. The other methods take the same lock.
    fn lock_organisation<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        organisation: &'a AccountId,
    ) -> OrganisationFuture<'a, ()>;

    /// Reserves an account for `organisation` with `root_key`, and approves
    /// the voice key `key_id` as its first, for `owner`. The enrolment of
    /// that key creates the account. Takes the place of an earlier
    /// reservation. Returns when it ends.
    ///
    /// Refuses with `account_exists` if there is an account.
    fn reserve<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        organisation: &'a AccountId,
        root_key: &'a VerifyingKey,
        key_id: KeyId,
        owner: &'a AccountId,
    ) -> OrganisationFuture<'a, UnixTime>;

    /// Approves the voice key `key_id` in place of `replaces`, for `owner`.
    /// Its enrolment makes it the current one, and `replaces` works until it
    /// is revoked. Takes the place of an earlier approval. Returns when it
    /// ends.
    ///
    /// Refuses with `voice_key_replaced` if `replaces` is not the current
    /// voice key, and with `unknown_account` without an account.
    fn approve<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        organisation: &'a AccountId,
        key_id: KeyId,
        replaces: KeyId,
        owner: &'a AccountId,
    ) -> OrganisationFuture<'a, UnixTime>;

    /// Records the device revocation `envelope`, signed by the root key of
    /// `organisation`, and publishes [`DeviceRevoked`](crate::DeviceRevoked).
    /// Returns when the hub first recorded one for that key.
    ///
    /// Refuses with the codes of section 9.1 of the identity protocol, and
    /// with `last_voice_key` for the current voice key.
    fn revoke<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        organisation: &'a AccountId,
        envelope: &'a [u8],
    ) -> OrganisationFuture<'a, UnixTime>;

    /// Ends `organisation`: deletes its account and what was reserved, and
    /// publishes [`AccountDeleted`](crate::AccountDeleted), so every module
    /// erases what it holds under this id. Also for an organisation that
    /// never had an account. The id never gets one again. Does nothing the
    /// second time.
    fn end<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        organisation: &'a AccountId,
    ) -> OrganisationFuture<'a, ()>;
}
