//! What the identity and the organisations module ask each other about the
//! account of an organisation: section 20 of `docs/protocol/identity.md`.

use std::any::Any;
use std::pin::Pin;

use sqlx::{PgConnection, Postgres, Transaction};
use ws_protocol::{AccountId, KeyId, UnixTime};

use crate::{Caller, LookupFuture, Problem};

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
    /// Locks the row of the organisation, shared. Every change of a role and
    /// every removal takes it exclusively, so the role does not end before
    /// the caller commits. Call it at `READ COMMITTED`, after the locks of
    /// accounts and device keys, and before any reading of the hub clock.
    fn acts_for<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        person: &'a AccountId,
        organisation: &'a AccountId,
        role: ActingRole,
    ) -> LookupFuture<'a, bool>;
}

/// In the [`AppState`](crate::AppState) of a hub whose organisations have a
/// voice ([`with_extension`](crate::AppState::with_extension)). No hub
/// installs it before step 18 of `docs/decisions/0007-organisation-voice.md`.
/// Without it, no route lets an organisation get or change a voice key, and
/// nobody can follow an organisation.
#[derive(Debug, Clone, Copy)]
pub struct VoicesOpen;

/// A future returned by the methods of [`OrganisationAccounts`]. Its problem
/// is the answer for the caller of the route, and the transaction must then
/// not commit.
pub type OrganisationFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, Problem>> + Send + 'a>>;

/// The accounts of organisations, which the identity module holds.
///
/// Every method runs in the caller's transaction, at `READ COMMITTED`. The
/// caller has checked that the person who asks, `owner`, is one of the
/// organisation, under the lock of the organisation's row and of that
/// person's account. An approval ends with the device that `owner` signed with.
///
/// [`reserve`](Self::reserve), [`approve`](Self::approve),
/// [`revoke`](Self::revoke) and [`end`](Self::end) read the hub clock, whose
/// lock is the last of a transaction: the caller takes all of its own first.
///
/// A deleted account is refused with `account_deleted`, apart from
/// [`end`](Self::end).
pub trait OrganisationAccounts: Any + Send + Sync + 'static {
    /// Refuses with `device_too_new` the key `device` of an owner while it is
    /// new (section 9.7 of the identity protocol). Takes no lock. Asked before
    /// every act of an owner on the account, before the role of owner in an
    /// organisation is given or taken away, and before a project is handed
    /// over, archived or announced as public: otherwise a thief on a new device
    /// makes themself the owner, whose own device is not new, or decides what
    /// nobody can take back.
    fn refuse_new_device<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        device: KeyId,
    ) -> OrganisationFuture<'a, ()>;

    /// Locks the account of `organisation` with its keys, or its id while it
    /// has no account, until the transaction ends. Call it before every
    /// other lock of the transaction, and for several organisations in the
    /// order of their ids. The other methods take the same lock.
    fn lock_organisation<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        organisation: &'a AccountId,
    ) -> OrganisationFuture<'a, ()>;

    /// Reserves an account for `organisation` with the encoded `root_key`, and approves
    /// the voice key `key_id` as its first, for `owner`. The enrolment of
    /// that key creates the account. Takes the place of an earlier
    /// reservation. Returns when it ends.
    ///
    /// Refuses with `account_exists` if there is an account, and with
    /// `malformed` or `unsupported_algorithm` a key that is no ML-DSA-87 key.
    fn reserve<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        organisation: &'a AccountId,
        root_key: &'a [u8],
        key_id: KeyId,
        owner: &'a Caller,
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
        owner: &'a Caller,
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
