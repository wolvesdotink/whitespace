//! What the identity and the organisations module ask each other about the
//! account of an organisation: section 20 of `docs/protocol/identity.md`.

use std::any::Any;
use std::pin::Pin;

use axum::http::StatusCode;
use sqlx::{PgConnection, Postgres, Transaction};
use time::OffsetDateTime;
use tracing::error;
use ws_protocol::{AccountId, KeyId, UnixTime};

use crate::transaction::deleted;
use crate::{
    AppState, Caller, Failure, LookupError, LookupFuture, PageKind, PageStanding, Problem,
    RefusalCode, SignedRequest, Standing, begin_read_as, begin_write, loggable_database_error,
    parse_hex,
};

/// The least role in an organisation that an act for it needs. Each includes
/// the ones before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ActingRole {
    /// Belongs to the organisation: reads what only its members see.
    Member,
    /// Publishes in the organisation's voice.
    Editor,
    /// Also passes on the voice key.
    Admin,
    /// Also decides which voice key counts, and ends the organisation.
    Owner,
}

/// Somebody who belongs to an organisation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrganisationMember {
    /// Their account.
    pub account: AccountId,
    /// Their role.
    pub role: ActingRole,
    /// When this membership began. Somebody who leaves and joins has a new one.
    pub joined_at: OffsetDateTime,
    /// Whether they hide it: then only they, the owners and the admins may
    /// learn of it.
    pub hidden: bool,
}

/// Who may act for an organisation.
pub trait ActsFor: Any + Send + Sync + 'static {
    /// As [`acts_for`](Self::acts_for) without a lock, so the role can end at
    /// once. Asked first, so that a stranger who names an organisation waits
    /// for nobody and locks nothing.
    fn holds_role<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        person: &'a AccountId,
        organisation: &'a AccountId,
        role: ActingRole,
    ) -> LookupFuture<'a, bool>;

    /// Whether `person` holds at least `role` in `organisation` now. False
    /// for an organisation or a person the hub does not know.
    ///
    /// Locks the row of the organisation, shared. Every change of a role and
    /// every removal takes it exclusively, so the role does not end before
    /// the caller commits. Call it at `READ COMMITTED`, after the locks of
    /// accounts, and before any reading of the hub clock.
    fn acts_for<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        person: &'a AccountId,
        organisation: &'a AccountId,
        role: ActingRole,
    ) -> LookupFuture<'a, bool>;

    /// Everybody who holds at least `role` in `organisation`. Takes no lock:
    /// the caller holds the organisation's row by [`acts_for`](Self::acts_for).
    fn holders<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        organisation: &'a AccountId,
        role: ActingRole,
    ) -> LookupFuture<'a, Vec<AccountId>>;

    /// Everybody who belongs to `organisation`, in one snapshot. Takes no lock.
    fn members<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        organisation: &'a AccountId,
    ) -> LookupFuture<'a, Vec<OrganisationMember>>;
}

/// Whose data a route that answers "my" data serves: the caller's own, or with
/// the signed query parameter `organisation` that organisation's, if the caller
/// holds at least `role` in it and it has an account of its own.
///
/// Neither the caller's nor the organisation's account is deleted, and the role
/// does not end, before the transaction on `conn` does. Call it at `READ
/// COMMITTED`, before any lock of the caller's own but an advisory one that
/// nobody waits for while they hold an account.
///
/// # Errors
///
/// 400 `malformed` for a parameter that is sent twice or is no id. 404
/// `organisation_not_found` alike for an id nothing has, an organisation
/// without an account and a caller without the role, so that the answer tells
/// a stranger nothing. 403 for a suspended person who names an organisation,
/// also on a route that lets them take back what is their own.
pub async fn acting_account(
    state: &AppState,
    conn: &mut PgConnection,
    signed: &SignedRequest,
    role: ActingRole,
) -> Result<AccountId, Problem> {
    acting_account_on(state, conn, signed, role, &[]).await
}

/// As [`acting_account`], for an act on the accounts `others`, whose standing
/// it locks in the same statement: with the accounts locked one after the
/// other, a deletion of two of them could wait for this and this for it.
///
/// Locks nothing without the parameter.
///
/// # Errors
///
/// Those of [`acting_account`].
pub async fn acting_account_on(
    state: &AppState,
    conn: &mut PgConnection,
    signed: &SignedRequest,
    role: ActingRole,
    others: &[AccountId],
) -> Result<AccountId, Problem> {
    let account = acting(state, conn, signed, role, others).await?;
    refuse_suspended_for(signed, &account)?;
    Ok(account)
}

fn refuse_suspended_for(signed: &SignedRequest, account: &AccountId) -> Result<(), Problem> {
    if *account == signed.caller().account() {
        return Ok(());
    }
    Ok(signed.caller().refuse_suspended()?)
}

/// As [`acting_account`], also for a suspended person: an organisation
/// whose only owner is suspended can still contest a decision about it.
///
/// # Errors
///
/// Those of [`acting_account`] but the 403.
pub async fn contesting_account(
    state: &AppState,
    conn: &mut PgConnection,
    signed: &SignedRequest,
    role: ActingRole,
) -> Result<AccountId, Problem> {
    acting(state, conn, signed, role, &[]).await
}

async fn acting(
    state: &AppState,
    conn: &mut PgConnection,
    signed: &SignedRequest,
    role: ActingRole,
    others: &[AccountId],
) -> Result<AccountId, Problem> {
    let caller = signed.caller().account();
    let mut named = signed.query_values(b"organisation");
    let organisation = match (named.next(), named.next()) {
        (None, _) => return Ok(caller),
        (Some(id), None) => parse_hex(id).map(AccountId::from_bytes),
        (Some(_), Some(_)) => None,
    };
    let organisation = organisation.ok_or_else(|| {
        Problem::new(StatusCode::BAD_REQUEST)
            .with_code("malformed")
            .with_detail("The query names one organisation, by 32 lowercase hex digits.")
    })?;
    match may_act(state, conn, &caller, &organisation, role, others).await {
        Ok(true) => Ok(organisation),
        Ok(false) => Err(acts_for_none()),
        Err(err) => Err(failed(&err)),
    }
}

/// The 404 `organisation_not_found` for a caller who does not act for the
/// organisation they name, whatever the reason.
pub fn acts_for_none() -> Problem {
    Problem::new(StatusCode::NOT_FOUND)
        .with_code("organisation_not_found")
        .with_detail("The caller acts for no organisation with this id.")
}

/// Whether `person` acts for `account` in `project`: they are that account, an
/// owner or admin of that organisation, or a member that it named for this
/// project. Takes no lock: with the organisation locked by an act for it and the
/// project by [`ProjectPlaces`](crate::ProjectPlaces), the answer holds until the
/// caller's transaction ends.
///
/// # Errors
///
/// [`LookupError`] when the database fails or the app has no organisations.
pub async fn acts_in(
    state: &AppState,
    conn: &mut PgConnection,
    person: &AccountId,
    account: &AccountId,
    project: &[u8; 16],
) -> Result<bool, LookupError> {
    if person == account {
        return Ok(true);
    }
    let missing = LookupError::Internal("the app does not know who acts for an organisation");
    let roles = state.acts_for().ok_or(missing)?;
    let holds = roles.holds_role(conn, person, account, ActingRole::Admin);
    if holds.await? {
        return Ok(true);
    }
    let Some(places) = state.project_places() else {
        return Ok(false);
    };
    Ok(places.named(conn, project, account, person).await?
        && roles
            .holds_role(conn, person, account, ActingRole::Member)
            .await?)
}

/// As [`acting_account`], for a route that reads alone: with the parameter on
/// a transaction of its own, so the role holds as of that check, and without
/// it on none. A suspended person reads too.
///
/// # Errors
///
/// Those of [`acting_account`] but the 403.
pub async fn reading_account(
    state: &AppState,
    signed: &SignedRequest,
    role: ActingRole,
) -> Result<AccountId, Problem> {
    if signed.query_values(b"organisation").next().is_none() {
        return Ok(signed.caller().account());
    }
    let begun = begin_write(state.pool()).await;
    let mut tx = begun.map_err(|err| failed(&err.into()))?;
    acting(state, &mut tx, signed, role, &[]).await
}

/// As [`reading_account`] for every member, and whose posts of it alone the
/// caller may read about: with a role below `role` those they published
/// themselves.
///
/// # Errors
///
/// Those of [`reading_account`].
pub async fn reading_member(
    state: &AppState,
    signed: &SignedRequest,
    role: ActingRole,
) -> Result<(AccountId, Option<AccountId>), Problem> {
    let account = reading_account(state, signed, ActingRole::Member).await?;
    match reading_account(state, signed, role).await {
        Ok(_) => Ok((account, None)),
        Err(problem) if problem.status() == StatusCode::NOT_FOUND => {
            Ok((account, Some(signed.caller().account())))
        }
        Err(problem) => Err(problem),
    }
}

/// Begins a writing transaction of the [`acting_account`], which acts on
/// `other`: both are locked against deletion until its end, and so is the role.
/// Returns the account and the standing of `other`. Refuses a deleted one that
/// acts.
///
/// # Errors
///
/// Those of [`acting_account`], and 410 `account_deleted`.
pub async fn begin_acting_on<C: RefusalCode>(
    state: &AppState,
    signed: &SignedRequest,
    role: ActingRole,
    other: &AccountId,
) -> Result<(Transaction<'static, Postgres>, AccountId, Standing), Failure<C>> {
    let (tx, account, standing) = begin_taking_back_on(state, signed, role, other).await?;
    refuse_suspended_for(signed, &account)?;
    Ok((tx, account, standing))
}

/// As [`begin_acting_on`], also for a suspended person: for an act by which
/// they take back what they said themselves, and for no other.
///
/// # Errors
///
/// Those of [`begin_acting_on`] but the 403.
pub async fn begin_taking_back_on<C: RefusalCode>(
    state: &AppState,
    signed: &SignedRequest,
    role: ActingRole,
    other: &AccountId,
) -> Result<(Transaction<'static, Postgres>, AccountId, Standing), Failure<C>> {
    let mut tx = begin_write(state.pool()).await?;
    let account = acting(state, &mut tx, signed, role, &[*other]).await?;
    let Some(standing) = state.account_standing() else {
        return Err(Failure::Internal("the app has no account standing"));
    };
    let accounts = [account, *other];
    let standings = standing.lock_standing(&mut tx, &accounts).await?;
    match standings.as_slice() {
        [Standing::Deleted, _] => Err(deleted()),
        [_, other] => Ok((tx, account, *other)),
        _ => Err(Failure::Internal("a standing for each account is missing")),
    }
}

/// Begins a reading transaction of the [`reading_account`]: every query in it
/// sees one snapshot.
///
/// # Errors
///
/// Those of [`reading_account`], and 410 `account_deleted`.
pub async fn begin_reading<C: RefusalCode>(
    state: &AppState,
    signed: &SignedRequest,
    role: ActingRole,
) -> Result<(Transaction<'static, Postgres>, AccountId), Failure<C>> {
    let account = reading_account(state, signed, role).await?;
    let Some(standing) = state.account_standing() else {
        return Err(Failure::Internal("the app has no account standing"));
    };
    let tx = begin_read_as::<C>(state.pool(), standing, &account).await?;
    Ok((tx, account))
}

/// Those of `accounts` that are organisations whose page everybody reads now,
/// and which may so begin something: none without [`VoicesOpen`]. Locks nothing.
///
/// # Errors
///
/// [`LookupError`] when the database fails.
pub async fn public_organisations(
    state: &AppState,
    conn: &mut PgConnection,
    accounts: &[AccountId],
) -> Result<Vec<AccountId>, LookupError> {
    let mut public = Vec::new();
    for pages in state.open_pages() {
        if pages.kind() == PageKind::Organisation {
            let known = pages.known(conn, accounts).await?;
            let shown = known.iter().filter(|(_, s)| *s == PageStanding::Shown);
            public.extend(shown.map(|(id, _)| *id));
        }
    }
    Ok(public)
}

fn failed(error: &LookupError) -> Problem {
    if let LookupError::Database(err) = error {
        error!(error = %loggable_database_error(err), "acting for an organisation: database error");
        return Problem::new(StatusCode::SERVICE_UNAVAILABLE)
            .with_detail("The database did not answer.");
    }
    error!(%error, "acting for an organisation: internal error");
    Problem::new(StatusCode::INTERNAL_SERVER_ERROR)
}

/// Whether `caller` holds at least `role` in `organisation`, which has an
/// account of its own, for a route that learns the organisation from what the
/// caller sent. Locks as [`acting_account_on`], and nothing for a stranger.
///
/// # Errors
///
/// [`LookupError`] when the database fails or the app has no organisations.
pub async fn may_act(
    state: &AppState,
    conn: &mut PgConnection,
    caller: &AccountId,
    organisation: &AccountId,
    role: ActingRole,
    others: &[AccountId],
) -> Result<bool, LookupError> {
    if !may_act_unheld(state, conn, caller, organisation, role, others).await? {
        return Ok(false);
    }
    let roles = state.acts_for().ok_or(NO_ROLES)?;
    roles.acts_for(conn, caller, organisation, role).await
}

const NO_ROLES: LookupError =
    LookupError::Internal("the app does not know who acts for an organisation");

/// As [`may_act`] without a lock on the organisation's row, for an act that
/// then holds that row alone: of two that share it and want it alone, each
/// waits for the other. The role can end until the row is held, so ask
/// [`ActsFor::holds_role`] again after that.
///
/// # Errors
///
/// Those of [`may_act`].
pub async fn may_act_unheld(
    state: &AppState,
    conn: &mut PgConnection,
    caller: &AccountId,
    organisation: &AccountId,
    role: ActingRole,
    others: &[AccountId],
) -> Result<bool, LookupError> {
    let (Some(standing), Some(roles)) = (state.account_standing(), state.acts_for()) else {
        return Err(NO_ROLES);
    };
    if !roles.holds_role(conn, caller, organisation, role).await? {
        return Ok(false);
    }
    let accounts = [&[*caller, *organisation], others].concat();
    let standings = standing.lock_standing(conn, &accounts).await?;
    Ok(standings.starts_with(&[Standing::Active, Standing::Organisation]))
}

/// In the [`AppState`](crate::AppState) of a hub whose organisations have a
/// voice ([`with_extension`](crate::AppState::with_extension)), and of its
/// worker: `ws-app` installs it in both if the operator sets
/// `WS_OPEN_VOICES=on`. Without it, no route lets an organisation get or change a voice key, and
/// nobody can follow an organisation.
#[derive(Debug, Clone, Copy)]
pub struct VoicesOpen;

/// A future returned by the methods of [`OrganisationAccounts`]. Its problem
/// is the answer for the caller of the route, and the transaction must then
/// not commit.
pub type OrganisationFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, Problem>> + Send + 'a>>;

/// What [`OrganisationAccounts::change_root_key`] recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootKeyChanged {
    /// When the hub first recorded the change.
    pub recorded_at: UnixTime,
    /// Whether this call recorded it.
    pub new: bool,
    /// For a replacement, which the new root key signed alone, the code of the
    /// new root key (section 20.5 of the identity protocol). `None` for a
    /// planned change, which the old one signed too.
    pub replacement: Option<String>,
}

/// The accounts of organisations, which the identity module holds.
///
/// Every method runs in the caller's transaction, at `READ COMMITTED`. The
/// caller has checked that the person who asks, `owner`, is one of the
/// organisation, under the lock of the organisation's row and of that
/// person's account. An approval ends with the device that `owner` signed with.
///
/// [`reserve`](Self::reserve), [`approve`](Self::approve),
/// [`revoke`](Self::revoke), [`change_root_key`](Self::change_root_key) and
/// [`end`](Self::end) read the hub clock, whose
/// lock is the last of a transaction: the caller takes all of its own first.
///
/// A deleted account is refused with `account_deleted`, apart from
/// [`end`](Self::end).
pub trait OrganisationAccounts: Any + Send + Sync + 'static {
    /// Refuses with `device_too_new` the key `device` of a caller while it is
    /// new (section 9.7 of the identity protocol). Takes no lock. Asked
    /// before every act of an owner on the account, before somebody becomes
    /// owner or admin of an organisation or an owner stops being one, and before
    /// a project is handed over, archived or announced as public: otherwise a
    /// thief on a new device gives the role to an account of their own, whose
    /// device is not new, or decides what nobody can take back.
    /// Asked for the same reason before the backup of another device of the
    /// caller is deleted, and before anybody decides where money goes.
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

    /// Records `envelope`, a root key change or a replacement of the root key of
    /// `organisation`, for `owner`. A repeat answers with the first time.
    ///
    /// The caller answers for what the envelope cannot show: that the
    /// website of the organisation holds the code of a replacement.
    ///
    /// Refuses with the codes of sections 9.6 and 20.6 of the identity
    /// protocol, and with `voice_key_replaced` if the change does not keep the
    /// current voice key alone or does not name every other one.
    fn change_root_key<'a>(
        &'a self,
        state: &'a AppState,
        tx: &'a mut Transaction<'static, Postgres>,
        organisation: &'a AccountId,
        envelope: &'a [u8],
        owner: &'a Caller,
    ) -> OrganisationFuture<'a, RootKeyChanged>;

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

    /// Deletes the keys of `organisation` that were shared with the devices of
    /// `person` and that somebody with `role` may not hold: with `Member`, also
    /// for whoever leaves, all of them. Call it in the transaction that lowers
    /// or ends the role, after it changed the organisation's row under its
    /// lock, so that nobody shares one with them meanwhile.
    fn end_shares<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        organisation: &'a AccountId,
        person: &'a AccountId,
        role: ActingRole,
    ) -> OrganisationFuture<'a, ()>;
}
