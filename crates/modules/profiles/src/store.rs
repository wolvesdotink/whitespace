//! The module's records: profiles, handles, the accounts that own them and
//! the module clock. Every query of the module lives here.
//!
//! # Isolation
//!
//! Every transaction that writes runs at `READ COMMITTED`, set explicitly
//! by [`begin`], whatever the database's default is. The locking below
//! relies on it: after a statement waited for a row lock, the next
//! statement must see what the lock holder committed. At `REPEATABLE READ`
//! a transaction keeps the snapshot it took before it waited, so a second
//! change of the same account could miss the first.
//!
//! # Locking
//!
//! A statement that waits for a row lock reads nothing but that row. At
//! `READ COMMITTED` a statement takes its snapshot when it starts. If it
//! then waits for a lock, Postgres reads the newest version of the locked
//! row once the wait ends, but it does not read joined rows, subqueries or
//! other rows again. So the state a lock protects, such as the account's
//! profile, is read in a later statement, which takes a new snapshot after
//! the lock is held.
//!
//! Every write takes its locks in one order:
//!
//! 0. The account's standing, through [`ws_core::AccountStanding`]: a
//!    shared lock on the identity module's row of the account, which the
//!    deletion of the account locks first. A write by a deleted account is
//!    refused with `account_deleted`.
//! 1. The account's row in `accounts`, inserted first if it is missing.
//!    So the writes of one account happen one after the other.
//! 2. The handle locks: a transaction-scoped advisory lock for each handle
//!    whose row it may create, release or delete, in the order of their
//!    keys, see [`lock_handles`]. So one handle has one writer at a time.
//!    A row that a writer saw stays as it was until that writer ends, and
//!    no other writer inserts a row for the handle meanwhile. Two handles
//!    whose keys collide only wait for each other.
//! 3. The rows in `handles` it will change, in the sorted order of their
//!    handles: the profile's current handle, and the handle it takes. A
//!    handle that has no row yet is inserted, and the inserted row is the
//!    lock. Under the handle lock the insert either inserts or finds a row
//!    that stays, so claiming a handle needs no retry.
//! 4. Rows of ended holds, for cleanup. The cleanup locks their rows with
//!    `SKIP LOCKED` and then only tries their handle locks, so it never
//!    waits. It deletes the rows whose handle lock it got, and keeps the
//!    other rows locked until it ends, see [`clean_up`].
//! 5. The clock row, which [`module_clock`] locks before it samples the
//!    system time.
//!
//! A moderation decision, through [`crate::ProfileRecords`], takes step 0
//! or none, then step 1, which guards the account's rows in
//! `removed_values`, and a reversal the row of one handle. It creates and
//! deletes no handle, so it needs no handle lock, and it does not lock the
//! clock row.
//!
//! The handler of an account deletion, [`erase`], takes steps 1 to 5 in
//! the same order. It takes no step 0: the deletion committed before the
//! handler ran, so the identity row is gone.
//!
//! So no two transactions of this module wait for each other in a cycle,
//! and none waits for the deletion of an account in the identity module
//! while it holds a lock of this module: step 0 comes first, and the
//! deletion takes no lock of this module.
//!
//! # Account deletion
//!
//! Nothing lands after a deletion: a write either took the standing lock
//! before the deletion, and the deletion waited until the write committed,
//! so [`erase`] sees and removes what it wrote; or it came after, saw the
//! account deleted and wrote nothing. A public read asks whether the
//! account was deleted and finds nothing for a deleted one, also before
//! [`erase`] ran.
//! Each waits only for a lock that comes after every lock it holds in
//! this order, with one exception: a write in step 2 or 3 may wait for a
//! handle lock or a row that a cleanup took in step 4. In step 2 it waits
//! for the handle lock of a row the cleanup deletes. In step 3 a claim
//! waits for the row of an ended hold that the cleanup locked and then
//! skipped, because the claim holds its handle lock. That wait ends: the
//! cleanup only tries locks, after its cleanup it waits for nothing but
//! the clock row, and a transaction that holds the clock row waits for
//! nothing more.
//! The clock is read after every lock is held, because a reading taken
//! before a wait is stale once the wait ends. Every time check then
//! compares that one reading with what the locked rows hold.
//!
//! # Time
//!
//! The module clock is the larger of the system time and the largest value
//! stored so far, so it never goes back. If the system clock goes back, a
//! hold or the change limit lasts longer by that much, never shorter, and
//! no recorded time is earlier than one recorded before it.
//!
//! A write takes one reading and uses it for every decision and for its
//! answer. A read, such as `GET /profiles/me`, takes the larger of the
//! system time and the stored value without storing it, see
//! [`read_clock`].

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    AccountStanding, AppState, ContentCases, ProfileField, ProfileWords, Reader, Standing, publish,
    told_among,
};
use ws_protocol::AccountId;

use crate::env::Env;
use crate::error::{Code, Failure};
use crate::events::{ProfileCreated, ProfileDeleted, ProfileUpdated};
use crate::fields::{Bio, DisplayName, Field, Handle};
use crate::hooks::hook;
use crate::reserved::is_reserved;
use crate::text;

mod moderation;
mod search;

pub use moderation::ProfileRecords;
pub(crate) use search::{
    DEFAULT_SEARCH_PAGE, MAX_SEARCH_PAGE, SearchCursor, SearchSort, refused_query, search,
};
#[cfg(test)]
pub(crate) use search::{HANDLE_ORDER_SQL, NEWEST_ORDER_SQL};

/// How long a handle stays held for its account after the account gave it
/// up: 30 days.
pub const HOLD_SECS: u64 = 30 * 86_400;

/// How long an account waits after a handle change before the next one:
/// 14 days.
pub const HANDLE_CHANGE_INTERVAL_SECS: u64 = 14 * 86_400;

/// How many rows of ended holds one write deletes at most.
const CLEANUP_BATCH: i64 = 100;

/// How many pages of ended holds one cleanup looks at at most, when it
/// skipped rows whose handle another write holds. See [`clean_up`].
const CLEANUP_PAGES: usize = 4;

/// The first key of every advisory lock of this module. The second key is
/// [`handle_key`] of a handle. Other code that uses two-key advisory locks
/// picks another first key. Locks with one 64-bit key never meet these.
pub(crate) const HANDLE_LOCK_CLASS: i32 = 0x7072_6f66;

/// A stored profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Profile {
    pub(crate) account: AccountId,
    pub(crate) handle: String,
    pub(crate) display_name: String,
    pub(crate) bio: Option<String>,
    pub(crate) goal: Option<String>,
    /// Whether the owner lets others see the goal.
    pub(crate) goal_public: bool,
    /// The links, one to a line.
    pub(crate) links: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) legal_notice: Option<String>,
    pub(crate) created_at: u64,
    pub(crate) updated_at: u64,
}

impl Profile {
    fn words(&self) -> ProfileWords {
        ProfileWords {
            handle: self.handle.clone(),
            display_name: self.display_name.clone(),
            bio: self.bio.clone(),
            goal: self.goal.clone(),
            links: self.links.clone(),
            title: self.title.clone(),
            legal_notice: self.legal_notice.clone(),
        }
    }

    pub(crate) fn links(&self) -> Vec<String> {
        let links = self.links.iter().flat_map(|links| links.lines());
        links.map(str::to_owned).collect()
    }
}

/// A handle held for its account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) handle: String,
    pub(crate) held_until: u64,
}

/// A profile with what only its account sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnProfile {
    pub(crate) profile: Profile,
    /// When the account may change its handle again, if that is later
    /// than now.
    pub(crate) next_handle_change_at: Option<u64>,
    /// The handles held for the account, by the end of their hold.
    pub(crate) held: Vec<Held>,
    /// What a decision withholds and the account may know of, see [`Removed`].
    pub(crate) removed: Vec<(ProfileField, Vec<u8>)>,
}

/// What to save, valid in every field. A field that is `None` stays as it
/// is; a bio, title or legal notice of `Some(None)` is none, and no links are an
/// empty list.
#[derive(Debug, Clone)]
pub(crate) struct NewProfile {
    pub(crate) handle: Option<Handle>,
    pub(crate) display_name: Option<DisplayName>,
    pub(crate) bio: Option<Option<Bio>>,
    pub(crate) links: Option<Vec<String>>,
    pub(crate) title: Option<Option<String>>,
    pub(crate) legal_notice: Option<Option<String>>,
}

impl NewProfile {
    /// Whether this names what the profile says in `field`.
    fn sets(&self, field: ProfileField) -> bool {
        match field {
            ProfileField::Handle => self.handle.is_some(),
            ProfileField::DisplayName => self.display_name.is_some(),
            ProfileField::Bio => self.bio.is_some(),
            ProfileField::Links => self.links.is_some(),
            ProfileField::Title => self.title.is_some(),
            ProfileField::LegalNotice => self.legal_notice.is_some(),
            ProfileField::Goal | ProfileField::Picture => false,
        }
    }

    /// What the profile says once this is saved over `current`, or `None`
    /// when a first profile lacks its handle or display name.
    fn over(&self, current: Option<&Profile>) -> Option<ProfileWords> {
        let handle = self.handle.as_ref().map(Handle::as_str);
        let display_name = self.display_name.as_ref().map(DisplayName::as_str);
        Some(ProfileWords {
            handle: handle
                .or(current.map(|now| now.handle.as_str()))?
                .to_owned(),
            display_name: display_name
                .or(current.map(|now| now.display_name.as_str()))?
                .to_owned(),
            bio: match &self.bio {
                Some(bio) => bio.as_ref().map(|bio| bio.as_str().to_owned()),
                None => current.and_then(|now| now.bio.clone()),
            },
            goal: current.and_then(|now| now.goal.clone()),
            links: match &self.links {
                Some(links) => (!links.is_empty()).then(|| links.join("\n")),
                None => current.and_then(|now| now.links.clone()),
            },
            title: match &self.title {
                Some(title) => title.clone(),
                None => current.and_then(|now| now.title.clone()),
            },
            legal_notice: match &self.legal_notice {
                Some(notice) => notice.clone(),
                None => current.and_then(|now| now.legal_notice.clone()),
            },
        })
    }

    /// Whether the request names `field`.
    fn names(&self, field: ProfileField) -> bool {
        match field {
            ProfileField::Handle => self.handle.is_some(),
            ProfileField::DisplayName => self.display_name.is_some(),
            ProfileField::Bio => self.bio.is_some(),
            ProfileField::Goal | ProfileField::Picture => false,
            ProfileField::Links => self.links.is_some(),
            ProfileField::Title => self.title.is_some(),
            ProfileField::LegalNotice => self.legal_notice.is_some(),
        }
    }
}

/// What [`put`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Saved {
    /// The account had no profile, and now has one.
    Created,
    /// The profile changed.
    Updated,
    /// The profile already was exactly this.
    Unchanged,
}

pub(crate) fn lookup_failure(error: ws_core::LookupError) -> Failure {
    match error {
        ws_core::LookupError::Database(err) => Failure::Database(err),
        ws_core::LookupError::Internal(what) => Failure::Internal(what),
        // Neither the account standing nor a lookup of pictures signs
        // anything or has a work limit.
        ws_core::LookupError::HubKeyUnusable(_) => {
            Failure::Internal("a lookup found a hub key unusable")
        }
        ws_core::LookupError::Busy => Failure::Internal("a lookup was busy"),
    }
}

/// Step 0 of the lock order: locks the account's standing, and refuses a
/// deleted account.
async fn lock_standing(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
) -> Result<(), Failure> {
    let standings = standing
        .lock_standing(conn, std::slice::from_ref(account))
        .await
        .map_err(lookup_failure)?;
    if standings.contains(&Standing::Deleted) {
        return Err(Failure::refuse(
            Code::AccountDeleted,
            "The hub deleted this account.",
        ));
    }
    Ok(())
}

/// Whether the hub deleted `account`, without locking.
async fn is_deleted(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
) -> Result<bool, Failure> {
    let deleted = standing
        .deleted(conn, std::slice::from_ref(account))
        .await
        .map_err(lookup_failure)?;
    Ok(!deleted.is_empty())
}

/// Whether nobody is shown what `account` published: the hub deleted it, or
/// a moderator's decision closed it. Locks nothing.
async fn is_hidden(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
) -> Result<bool, Failure> {
    let hidden = standing.hidden(conn, std::slice::from_ref(account)).await;
    Ok(!hidden.map_err(lookup_failure)?.is_empty())
}

fn to_db(secs: u64) -> Result<i64, Failure> {
    i64::try_from(secs).map_err(|_| Failure::Internal("time beyond the range of the database"))
}

fn from_db(secs: i64) -> Result<u64, Failure> {
    u64::try_from(secs).map_err(|_| Failure::Internal("negative time in the database"))
}

/// Begins a writing transaction at `READ COMMITTED`, see the module docs.
async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Begins a reading transaction: one snapshot for every query in it.
async fn begin_read(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Reads the module clock: the larger of the system time from `env` and
/// the largest value stored so far. A caller that holds locks calls this
/// after it took them all. The reading is stored in the same transaction.
///
/// It locks the clock row first, with a `SELECT ... FOR UPDATE` that reads
/// only that row, and samples the system time only once it holds the lock.
/// A sample taken before a wait would be stale when the wait ends: another
/// writer may hold the row for a while, and a hold or the change limit may
/// end in the meantime. Then it stores the reading if the system time is
/// ahead. The row stays locked until the transaction ends, so writes pass
/// the clock one after the other, and a reading is never below a value
/// that was committed before it was taken.
pub(crate) async fn module_clock(conn: &mut PgConnection, env: &Env) -> Result<u64, Failure> {
    let stored: i64 = sqlx::query_scalar("SELECT value FROM profiles.clock FOR UPDATE")
        .fetch_one(&mut *conn)
        .await?;
    let system = to_db(env.now().as_secs())?;
    if system <= stored {
        return from_db(stored);
    }
    sqlx::query("UPDATE profiles.clock SET value = $1")
        .bind(system)
        .execute(&mut *conn)
        .await?;
    from_db(system)
}

/// The module clock for a read: the larger of the system time and the
/// stored value, and nothing is stored. A read acts on nothing, so it need
/// not be durable.
///
/// It is never below the stored value, so a read never shows a hold or the
/// change limit as still running when the stored clock already says it
/// ended. That would contradict the next write, which reads at least the
/// stored value. When the system time is ahead of the stored value, the
/// read may show a hold or the limit as ended a little earlier than a
/// write would see it, if the system time then goes back before that
/// write. Only storing every read would close that gap, and a read must
/// not write.
async fn read_clock(conn: &mut PgConnection, env: &Env) -> Result<u64, Failure> {
    let system = to_db(env.now().as_secs())?;
    let value: i64 = sqlx::query_scalar("SELECT GREATEST(value, $1) FROM profiles.clock")
        .bind(system)
        .fetch_one(&mut *conn)
        .await?;
    from_db(value)
}

type ProfileRow = (
    Vec<u8>,
    String,
    String,
    Option<String>,
    Option<String>,
    bool,
    Option<String>,
    Option<String>,
    Option<String>,
    i64,
    i64,
);

/// Whether a decision removed the value the profile has in the column
/// `$field`.
macro_rules! removed {
    ($field:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM profiles.removed_values removed
                     WHERE removed.account = profiles.account
                       AND removed.field = '",
            $field,
            "' AND removed.value = profiles.",
            $field,
            ")"
        )
    };
}
pub(crate) use removed;

/// The columns of every read that shows a profile to others, from a table
/// named `profiles`: the handle in place of a removed display name, and no
/// bio, goal, links, title or legal notice in place of removed or hidden ones.
macro_rules! shown_columns {
    () => {
        concat!(
            "profiles.account, profiles.handle, CASE WHEN ",
            removed!("display_name"),
            " THEN profiles.handle ELSE profiles.display_name END, CASE WHEN ",
            removed!("bio"),
            " THEN NULL ELSE profiles.bio END, CASE WHEN profiles.goal_public AND NOT ",
            removed!("goal"),
            " THEN profiles.goal END, profiles.goal_public, CASE WHEN NOT ",
            removed!("links"),
            " THEN profiles.links END, CASE WHEN NOT ",
            removed!("title"),
            " THEN profiles.title END, CASE WHEN NOT ",
            removed!("legal_notice"),
            " THEN profiles.legal_notice END, profiles.created_at, profiles.updated_at"
        )
    };
}
pub(crate) use shown_columns;

/// The condition of every read that shows a profile to others: no decision
/// removed its handle.
macro_rules! shown {
    () => {
        concat!("NOT ", removed!("handle"))
    };
}
pub(crate) use shown;

/// A query for the profile as others see it, if they do, where `$where`.
macro_rules! select_shown {
    ($where:literal) => {
        concat!(
            "SELECT ",
            shown_columns!(),
            " FROM profiles.profiles WHERE ",
            $where,
            " AND ",
            shown!()
        )
    };
}

fn profile_from_row(row: ProfileRow) -> Result<Profile, Failure> {
    let (
        account,
        handle,
        display_name,
        bio,
        goal,
        goal_public,
        links,
        title,
        legal_notice,
        created_at,
        updated_at,
    ) = row;
    Ok(Profile {
        account: text::account_from_db(&account)?,
        handle,
        display_name,
        bio,
        goal,
        goal_public,
        links,
        title,
        legal_notice,
        created_at: from_db(created_at)?,
        updated_at: from_db(updated_at)?,
    })
}

/// The profile of `account` as its owner wrote it, withheld or not.
async fn load_profile(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<Profile>, Failure> {
    let row: Option<ProfileRow> = sqlx::query_as(
        "SELECT account, handle, display_name, bio, goal, goal_public, links, title,
                legal_notice, created_at, updated_at
         FROM profiles.profiles WHERE account = $1",
    )
    .bind(&account.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    row.map(profile_from_row).transpose()
}

/// Those fields of `words` that a decision removed from `account`, in
/// order, each with every case that did, by its id.
async fn removals(
    conn: &mut PgConnection,
    account: &AccountId,
    words: &ProfileWords,
) -> Result<Vec<(ProfileField, Vec<u8>)>, Failure> {
    let rows: Vec<(String, Vec<u8>)> = sqlx::query_as(
        "SELECT field, removed_by FROM profiles.removed_values
         WHERE account = $1
           AND value = CASE field WHEN 'handle' THEN $2 WHEN 'display_name' THEN $3
                                  WHEN 'bio' THEN $4 WHEN 'goal' THEN $5
                                  WHEN 'links' THEN $6 WHEN 'title' THEN $7 ELSE $8 END
         ORDER BY field, removed_by",
    )
    .bind(&account.as_bytes()[..])
    .bind(&words.handle)
    .bind(&words.display_name)
    .bind(&words.bio)
    .bind(&words.goal)
    .bind(&words.links)
    .bind(&words.title)
    .bind(&words.legal_notice)
    .fetch_all(&mut *conn)
    .await?;
    let mut removed = rows
        .into_iter()
        .map(|(field, case_id)| Some((ProfileField::parse(&field)?, case_id)))
        .collect::<Option<Vec<_>>>()
        .ok_or(Failure::Internal("a removed value of an unknown field"))?;
    removed.sort_unstable();
    Ok(removed)
}

/// The [`removals`] of `words` as others meet them, each field once.
async fn removed_fields(
    conn: &mut PgConnection,
    account: &AccountId,
    words: &ProfileWords,
) -> Result<Vec<(ProfileField, Vec<u8>)>, Failure> {
    let mut removed = removals(conn, account, words).await?;
    removed.dedup_by_key(|(field, _)| *field);
    Ok(removed)
}

/// What decisions removed from a profile, as its account may know of it.
#[derive(Debug, Clone, Default)]
struct Removed {
    /// The fields whose removal it may know of, each once, with the case. When
    /// several cases removed one value, that with the smallest id stands for them.
    told: Vec<(ProfileField, Vec<u8>)>,
    /// Those whose removal it may not know of yet
    /// ([`ContentCases::told`]). To the account they are as to everybody.
    silent: Vec<ProfileField>,
}

/// What decisions removed of `words` from `account`. Without `cases` the account
/// may know of each.
async fn removed_from(
    conn: &mut PgConnection,
    cases: Option<&dyn ContentCases>,
    account: &AccountId,
    words: &ProfileWords,
) -> Result<Removed, Failure> {
    let mut removed = Removed::default();
    for (field, case) in removals(conn, account, words).await? {
        let case_id = <[u8; 16]>::try_from(&case[..])
            .map_err(|_| Failure::Internal("a case id is not 16 bytes"))?;
        let told = match cases {
            Some(cases) => cases.told(conn, case_id).await.map_err(lookup_failure)?,
            None => true,
        };
        if told {
            removed.told.push((field, case));
        } else {
            removed.silent.push(field);
        }
    }
    removed.told.dedup_by_key(|(field, _)| *field);
    removed.silent.dedup();
    let Removed { told, silent } = &mut removed;
    silent.retain(|field| !told.iter().any(|(named, _)| named == field));
    Ok(removed)
}

/// Whether the handle is among the [`removed_fields`] of a profile, so that
/// no public read shows it.
fn withholds_handle(removed: &[(ProfileField, Vec<u8>)]) -> bool {
    removed
        .iter()
        .any(|(field, _)| *field == ProfileField::Handle)
}

/// The profile whose handle is `handle`, or `None`. A held handle belongs
/// to no profile, so it finds nothing, exactly like a handle never used.
/// Neither does the handle of a withheld profile, of a closed account, or of a
/// deleted account, also before [`erase`] removed its profile.
pub(crate) async fn by_handle(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    reader: &Reader,
    handle: &Handle,
) -> Result<Option<Profile>, Failure> {
    let mut conn = pool.acquire().await?;
    let row: Option<ProfileRow> = sqlx::query_as(select_shown!("profiles.handle = $1"))
        .bind(handle.as_str())
        .fetch_optional(&mut *conn)
        .await?;
    let Some(profile) = row.map(profile_from_row).transpose()? else {
        return Ok(None);
    };
    if is_hidden(&mut conn, standing, &profile.account).await? {
        return Ok(None);
    }
    open_to(&mut conn, reader, profile).await.map(Some)
}

/// The profile of `account`, or `None`, also for a withheld profile and a
/// closed or deleted account.
pub(crate) async fn by_account(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    reader: &Reader,
    account: &AccountId,
) -> Result<Option<Profile>, Failure> {
    let mut found = by_accounts(pool, standing, reader, std::slice::from_ref(account)).await?;
    if found.closed.is_empty() {
        Ok(found.shown.pop())
    } else {
        Err(Failure::SignInRequired)
    }
}

/// The profiles of several accounts, as one reader gets them.
#[derive(Debug, Default)]
pub(crate) struct Found {
    /// Those the reader gets, in no particular order.
    pub(crate) shown: Vec<Profile>,
    /// The accounts that keep their profile for people who are signed in.
    pub(crate) closed: Vec<AccountId>,
}

/// The profiles of `accounts`. One without a profile, with a withheld one, and
/// one that is closed or deleted is in neither list.
pub(crate) async fn by_accounts(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    reader: &Reader,
    accounts: &[AccountId],
) -> Result<Found, Failure> {
    let mut conn = pool.acquire().await?;
    let hidden = standing.hidden(&mut conn, accounts).await;
    let hidden = hidden.map_err(lookup_failure)?;
    let ids = accounts.iter().filter(|account| !hidden.contains(account));
    let ids: Vec<&[u8]> = ids.map(|account| &account.as_bytes()[..]).collect();
    let rows: Vec<ProfileRow> = sqlx::query_as(select_shown!("profiles.account = ANY($1)"))
        .bind(&ids)
        .fetch_all(&mut *conn)
        .await?;
    let mut shown = rows
        .into_iter()
        .map(profile_from_row)
        .collect::<Result<Vec<_>, _>>()?;
    let found: Vec<AccountId> = shown.iter().map(|profile| profile.account).collect();
    let closed = reader.closed_to(&mut conn, &found).await;
    let closed = closed.map_err(lookup_failure)?;
    shown.retain(|profile| !closed.contains(&profile.account));
    Ok(Found { shown, closed })
}

/// `profile`, or `sign_in_required` if its account keeps it from `reader`.
async fn open_to(
    conn: &mut PgConnection,
    reader: &Reader,
    profile: Profile,
) -> Result<Profile, Failure> {
    let open = reader.may_read(conn, &profile.account).await;
    if open.map_err(lookup_failure)? {
        Ok(profile)
    } else {
        Err(Failure::SignInRequired)
    }
}

/// The profile of `account` as others see it, if they do.
async fn load_shown(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<Profile>, Failure> {
    let row: Option<ProfileRow> = sqlx::query_as(select_shown!("profiles.account = $1"))
        .bind(&account.as_bytes()[..])
        .fetch_optional(&mut *conn)
        .await?;
    row.map(profile_from_row).transpose()
}

/// What identifies the holder of a profile to the operator on the hub's
/// server, also while a decision withholds the profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    /// The account.
    pub account: AccountId,
    /// Its handle.
    pub handle: String,
    /// Its display name.
    pub display_name: String,
    /// Since when the account holds the handle, in seconds since the Unix
    /// epoch. Another account may have held it before.
    pub since: i64,
}

/// The holder of the profile with the handle or of the account `named`, or
/// `None`. A held handle finds nothing.
///
/// # Errors
///
/// The database error.
pub async fn holder(
    pool: &PgPool,
    named: Result<&AccountId, &Handle>,
) -> Result<Option<Holder>, sqlx::Error> {
    let row: Option<(Vec<u8>, String, String, i64)> = sqlx::query_as(
        "SELECT account, handle, display_name,
                greatest(profiles.created_at, accounts.handle_changed_at)
         FROM profiles.profiles JOIN profiles.accounts USING (account)
         WHERE account = $1 OR handle = $2",
    )
    .bind(named.ok().map(|account| &account.as_bytes()[..]))
    .bind(named.err().map(Handle::as_str))
    .fetch_optional(pool)
    .await?;
    Ok(row.and_then(|(account, handle, display_name, since)| {
        Some(Holder {
            account: AccountId::from_bytes(account.try_into().ok()?),
            handle,
            display_name,
            since,
        })
    }))
}

/// The profile of `account` with what only the account sees, or `None`. What a
/// decision removed that it may not know of yet is as everybody reads it: a
/// profile without its handle is not found, and any other field is empty.
pub(crate) async fn own(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    cases: Option<&dyn ContentCases>,
    account: &AccountId,
    env: &Env,
) -> Result<Option<OwnProfile>, Failure> {
    let mut tx = begin_read(pool).await?;
    if is_deleted(&mut tx, standing, account).await? {
        return Ok(None);
    }
    let now = read_clock(&mut tx, env).await?;
    let own = load_own(&mut tx, cases, account, now).await?;
    tx.commit().await?;
    Ok(own
        .filter(|(_, silent)| !silent.contains(&ProfileField::Handle))
        .map(|(mut own, silent)| {
            own.profile.leave_out(&silent);
            own
        }))
}

impl Profile {
    /// Takes `fields` out as everybody reads the profile, all but the handle.
    fn leave_out(&mut self, fields: &[ProfileField]) {
        for field in fields {
            match field {
                ProfileField::DisplayName => self.display_name.clone_from(&self.handle),
                ProfileField::Bio => self.bio = None,
                ProfileField::Links => self.links = None,
                ProfileField::Title => self.title = None,
                ProfileField::LegalNotice => self.legal_notice = None,
                // The last two are not among what this module answers of a profile.
                ProfileField::Handle | ProfileField::Goal | ProfileField::Picture => {}
            }
        }
    }
}

/// [`own`] inside a transaction that already runs, with the clock reading
/// `now`, as the account wrote it, and the fields whose removal it may not know
/// of yet. A write passes the reading it decided with, so its answer shows
/// the state its decision saw, never one from a later reading.
async fn load_own(
    conn: &mut PgConnection,
    cases: Option<&dyn ContentCases>,
    account: &AccountId,
    now: u64,
) -> Result<Option<(OwnProfile, Vec<ProfileField>)>, Failure> {
    let Some(profile) = load_profile(conn, account).await? else {
        return Ok(None);
    };
    let changed_at: Option<i64> =
        sqlx::query_scalar("SELECT handle_changed_at FROM profiles.accounts WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_one(&mut *conn)
            .await?;
    let removed = removed_from(conn, cases, account, &profile.words()).await?;
    let next_handle_change_at = changed_at
        .map(from_db)
        .transpose()?
        .map(|at| at.saturating_add(HANDLE_CHANGE_INTERVAL_SECS))
        .filter(|&next| next > now && !withholds_handle(&removed.told));
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT handle, held_until FROM profiles.handles
         WHERE account = $1 AND held_until > $2
         ORDER BY held_until, handle",
    )
    .bind(&account.as_bytes()[..])
    .bind(to_db(now)?)
    .fetch_all(&mut *conn)
    .await?;
    let held = rows
        .into_iter()
        .map(|(handle, held_until)| {
            Ok(Held {
                handle,
                held_until: from_db(held_until)?,
            })
        })
        .collect::<Result<_, Failure>>()?;
    let own = OwnProfile {
        profile,
        next_handle_change_at,
        held,
        removed: removed.told,
    };
    Ok(Some((own, removed.silent)))
}

/// Locks the account's row, inserting it first if it is missing. Returns
/// whether this call inserted it, and the account's last handle change.
///
/// The `SELECT ... FOR UPDATE` reads only the row it locks.
async fn lock_account(
    conn: &mut PgConnection,
    account: &AccountId,
    insert: bool,
) -> Result<Option<(bool, Option<i64>)>, Failure> {
    let id = &account.as_bytes()[..];
    let inserted = if insert {
        sqlx::query("INSERT INTO profiles.accounts (account) VALUES ($1) ON CONFLICT DO NOTHING")
            .bind(id)
            .execute(&mut *conn)
            .await?
            .rows_affected()
            == 1
    } else {
        false
    };
    let row: Option<Option<i64>> = sqlx::query_scalar(
        "SELECT handle_changed_at FROM profiles.accounts WHERE account = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.map(|changed_at| (inserted, changed_at)))
}

/// The second key of the advisory lock of `handle`: its 32-bit FNV-1a hash.
/// The key only has to be the same for the same handle. When two handles
/// share a key, their writers wait for each other, which is safe.
pub(crate) fn handle_key(handle: &str) -> i32 {
    let hash = handle.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    i32::from_ne_bytes(hash.to_ne_bytes())
}

/// Takes the advisory locks of `handles` for the rest of the transaction,
/// in the order of their keys, so two writers that need the same two
/// handles never wait for each other in a cycle. Every path that creates,
/// releases or deletes a handle row takes the lock of that handle first,
/// except the cleanup, which only tries it, see [`clean_up`].
async fn lock_handles(conn: &mut PgConnection, handles: &[&str]) -> Result<(), Failure> {
    let mut keys: Vec<i32> = handles.iter().map(|handle| handle_key(handle)).collect();
    keys.sort_unstable();
    keys.dedup();
    for key in keys {
        sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
            .bind(HANDLE_LOCK_CLASS)
            .bind(key)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// Locks the row of a handle that the account holds or uses.
async fn lock_handle(conn: &mut PgConnection, handle: &str) -> Result<(), Failure> {
    sqlx::query("SELECT 1 FROM profiles.handles WHERE handle = $1 FOR UPDATE")
        .bind(handle)
        .fetch_optional(&mut *conn)
        .await?
        .map(drop)
        .ok_or(Failure::Internal("the profile's handle has no row"))
}

/// The cases that removed `handle` from the account `owner`.
async fn removals_of_handle(
    conn: &mut PgConnection,
    owner: &[u8],
    handle: &str,
) -> Result<Vec<Vec<u8>>, Failure> {
    Ok(sqlx::query_scalar(
        "SELECT removed_by FROM profiles.removed_values
         WHERE account = $1 AND field = 'handle' AND value = $2",
    )
    .bind(owner)
    .bind(handle)
    .fetch_all(&mut *conn)
    .await?)
}

/// The row of a handle a write wants to take, locked.
enum Claim {
    /// The handle had no row. This transaction inserted one for the
    /// account, and the inserted row is the lock.
    Inserted,
    /// The handle has a row, now locked: who owns it, and until when it is
    /// held, or `None` if it is in use or a decision removed it.
    Existing {
        owner: Option<Vec<u8>>,
        held_until: Option<i64>,
    },
}

/// Inserts the row of `handle` for `account`, or locks the row that
/// exists. The caller holds the handle's advisory lock, see
/// [`lock_handles`], so no other write inserts or deletes the row between
/// the two statements. The lock statement reads only the row it locks.
async fn claim_handle(
    conn: &mut PgConnection,
    handle: &str,
    account: &AccountId,
    env: &Env,
) -> Result<Claim, Failure> {
    let inserted = sqlx::query(
        "INSERT INTO profiles.handles (handle, account, held_until) VALUES ($1, $2, NULL)
         ON CONFLICT (handle) DO NOTHING",
    )
    .bind(handle)
    .bind(&account.as_bytes()[..])
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if inserted == 1 {
        return Ok(Claim::Inserted);
    }
    hook!(env, ClaimConflicted);
    let row: Option<(Option<Vec<u8>>, Option<i64>)> = sqlx::query_as(
        "SELECT account, held_until FROM profiles.handles WHERE handle = $1 FOR UPDATE",
    )
    .bind(handle)
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|(owner, held_until)| Claim::Existing { owner, held_until })
        .ok_or(Failure::Internal("a handle row vanished under its lock"))
}

/// Deletes up to [`CLEANUP_BATCH`] rows of holds that ended by the stored
/// clock value, except the rows of `keep`, which this transaction locked.
/// An ended hold still links an old handle to its account, so it does not
/// stay longer than it has to.
///
/// The stored value is read before the write samples its own reading in
/// [`module_clock`], so a hold that ends between the two is left for a
/// later write.
///
/// It never waits. It locks the rows of ended holds in the order of their
/// end and handle with `SKIP LOCKED`, so rows that another transaction
/// locked, such as rows another cleanup is deleting, do not fill the
/// batch. Then it tries the advisory lock of each handle. It skips a
/// handle whose lock another write holds, since that write may have seen
/// the row and count on it, and keeps that row locked until it ends. If it
/// skipped rows of a full page, it pages on after the last row, at most
/// [`CLEANUP_PAGES`] pages in all. If other writes hold the handle lock of
/// every row on all of these pages, this cleanup deletes nothing and the
/// next one starts at the same rows. This requires other transactions to
/// hold the advisory lock keys for all rows on those pages, and those
/// locks are released when the transactions end.
///
/// A row it locked stays as it was: every write that changes a handle row
/// locks it first. When Postgres locks a row that changed after the
/// statement began, it checks the conditions again on the new version, so
/// a hold that was taken over in the meantime is not deleted.
async fn clean_up(conn: &mut PgConnection, keep: &[&str]) -> Result<(), Failure> {
    let keep: Vec<String> = keep.iter().map(|&handle| handle.to_owned()).collect();
    let stored: i64 = sqlx::query_scalar("SELECT value FROM profiles.clock")
        .fetch_one(&mut *conn)
        .await?;
    let mut after: Option<(i64, String)> = None;
    let mut left = CLEANUP_BATCH;
    for _ in 0..CLEANUP_PAGES {
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT handle, held_until FROM profiles.handles
             WHERE held_until <= $1 AND NOT (handle = ANY($2))
               AND ($3::bigint IS NULL OR (held_until, handle) > ($3, $4::text))
             ORDER BY held_until, handle
             LIMIT $5
             FOR UPDATE SKIP LOCKED",
        )
        .bind(stored)
        .bind(&keep)
        .bind(after.as_ref().map(|(until, _)| *until))
        .bind(after.as_ref().map(|(_, handle)| handle.as_str()))
        .bind(left)
        .fetch_all(&mut *conn)
        .await?;
        let Some((last, until)) = rows.last() else {
            return Ok(());
        };
        let full = i64::try_from(rows.len()).is_ok_and(|n| n == left);
        after = Some((*until, last.clone()));
        let handles: Vec<String> = rows.into_iter().map(|(handle, _)| handle).collect();
        let keys: Vec<i32> = handles.iter().map(|handle| handle_key(handle)).collect();
        let free: Vec<String> = sqlx::query_scalar(
            "SELECT c.handle FROM unnest($1::text[], $2::int4[]) AS c (handle, key)
             WHERE pg_try_advisory_xact_lock($3, c.key)",
        )
        .bind(&handles)
        .bind(&keys)
        .bind(HANDLE_LOCK_CLASS)
        .fetch_all(&mut *conn)
        .await?;
        if !free.is_empty() {
            sqlx::query("DELETE FROM profiles.handles WHERE handle = ANY($1)")
                .bind(&free)
                .execute(&mut *conn)
                .await?;
        }
        let skipped = free.len() < handles.len();
        left -= i64::try_from(free.len())
            .map_err(|_| Failure::Internal("a cleanup page beyond the range of i64"))?;
        if !full || !skipped || left <= 0 {
            return Ok(());
        }
    }
    Ok(())
}

fn too_soon(next: u64) -> Failure {
    let mut failure = Failure::refuse(
        Code::HandleChangeTooSoon,
        format!(
            "The handle changed less than 14 days ago. It can change again at {next} seconds \
             since the Unix epoch, see Retry-After."
        ),
    )
    .at(Field::Handle.pointer());
    if let Failure::Refused(refusal) = &mut failure {
        refusal.retry_at = Some(next);
    }
    failure
}

/// Refuses to save a value that a decision removed from this account.
fn removed_refusal(field: ProfileField) -> Failure {
    let (code, detail, field) = match field {
        ProfileField::Handle => (
            Code::HandleRemoved,
            "A moderation decision removed this handle. Take another handle.",
            Field::Handle,
        ),
        ProfileField::DisplayName => (
            Code::ValueRemoved,
            "A moderation decision removed this display name. Choose another one.",
            Field::DisplayName,
        ),
        // No request to this module names a goal or a picture.
        ProfileField::Bio | ProfileField::Goal | ProfileField::Picture => (
            Code::ValueRemoved,
            "A moderation decision removed this bio. Write another one, or none.",
            Field::Bio,
        ),
        ProfileField::Links => (
            Code::ValueRemoved,
            "A moderation decision removed these links. Save others, or none.",
            Field::Links,
        ),
        ProfileField::Title => (
            Code::ValueRemoved,
            "A moderation decision removed this title. Save another one, or none.",
            Field::Title,
        ),
        ProfileField::LegalNotice => (
            Code::ValueRemoved,
            "A moderation decision removed this legal notice. Save another one, or none.",
            Field::LegalNotice,
        ),
    };
    Failure::refuse(code, detail).at(field.pointer())
}

/// Creates the profile of `account` or changes the fields that `new`
/// names. Returns what changed and the profile as its account sees it.
///
/// A handle other than the profile's current one is a handle change. It
/// is refused if the handle is reserved, in use by another account, or
/// held for another account, or if the account changed its handle less
/// than [`HANDLE_CHANGE_INTERVAL_SECS`] ago. The first handle an account
/// ever takes is not a change. A change holds the old handle for the
/// account for [`HOLD_SECS`].
///
/// A value that a decision removed is refused to its owner, also while the
/// profile still has it. A field that `new` leaves out is never refused, so
/// a removed value does not stop the owner from saving another field. The
/// owner replaces a removed handle however recent the last change is. Of a
/// removal that the owner may not know of yet nothing here tells: the same call
/// gets the answer it got before, and what they save stays withheld.
///
/// Publishes `profiles.profile_created` or `profiles.profile_updated` in
/// the same transaction. A refusal rolls everything back, so it leaves
/// nothing behind, no event either.
pub(crate) async fn put(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    cases: Option<&dyn ContentCases>,
    account: &AccountId,
    new: &NewProfile,
    env: &Env,
) -> Result<(Saved, OwnProfile), Failure> {
    let mut tx = begin(pool).await?;
    lock_standing(&mut tx, standing, account).await?;
    let (first, changed_at) = lock_account(&mut tx, account, true)
        .await?
        .ok_or(Failure::Internal("an inserted account row is missing"))?;
    hook!(env, AccountLocked);
    let current = load_profile(&mut tx, account).await?;
    let words = new.over(current.as_ref()).ok_or_else(|| {
        Failure::refuse(
            Code::Malformed,
            "A first profile needs a handle and a display name.",
        )
    })?;
    let removed = removed_from(&mut tx, cases, account, &words).await?;
    if let Some((field, _)) = removed.told.iter().find(|(field, _)| new.names(*field)) {
        return Err(removed_refusal(*field));
    }
    let target = words.handle.as_str();
    let current_handle = current.as_ref().map(|profile| profile.handle.as_str());
    let is_change = current_handle != Some(target);
    if is_change && is_reserved(target) {
        return Err(Failure::refuse(
            Code::HandleReserved,
            "This handle is reserved. Nobody can take it.",
        )
        .at(Field::Handle.pointer()));
    }

    // Lock the handles by key, then their rows in sorted order, see the
    // module docs.
    let mut rows: Vec<&str> = [Some(target), current_handle.filter(|&h| h != target)]
        .into_iter()
        .flatten()
        .collect();
    lock_handles(&mut tx, &rows).await?;
    rows.sort_unstable();
    let mut claim = None;
    let withheld = match current_handle {
        Some(handle) => {
            let by = removals_of_handle(&mut tx, &account.as_bytes()[..], handle).await?;
            match cases {
                Some(_) => {
                    let told = told_among(cases, &mut tx, by).await;
                    !told.map_err(lookup_failure)?.is_empty()
                }
                None => !by.is_empty(),
            }
        }
        None => false,
    };
    for &handle in &rows {
        if handle == target {
            claim = Some(claim_handle(&mut tx, handle, account, env).await?);
        } else {
            lock_handle(&mut tx, handle).await?;
        }
    }
    let claim = claim.ok_or(Failure::Internal("the target handle was not claimed"))?;
    clean_up(&mut tx, &rows).await?;
    let now = module_clock(&mut tx, env).await?;
    hook!(env, ClockRead);

    let id = &account.as_bytes()[..];
    if is_change
        && !first
        && !withheld
        && let Some(at) = changed_at
    {
        let next = from_db(at)?.saturating_add(HANDLE_CHANGE_INTERVAL_SECS);
        if now < next {
            return Err(too_soon(next));
        }
    }
    if let Claim::Existing { owner, held_until } = &claim {
        // A hold whose account the hub deleted has no owner, and counts as
        // another account's hold.
        if owner.as_deref() == Some(id) {
            if !is_change && held_until.is_some() {
                return Err(Failure::Internal("the profile's handle is marked held"));
            }
        } else {
            let removed = match owner {
                Some(owner) => !removals_of_handle(&mut tx, owner, target).await?.is_empty(),
                None => false,
            };
            match held_until {
                None if !removed => {
                    return Err(Failure::refuse(
                        Code::HandleTaken,
                        "Another profile uses this handle.",
                    )
                    .at(Field::Handle.pointer()));
                }
                Some(until) if from_db(*until)? <= now => {}
                // Held, or removed by a decision. No public read shows the
                // profile then, so "taken" would tell of the decision.
                _ => {
                    return Err(Failure::refuse(
                        Code::HandleHeld,
                        "This handle was given up recently and is held for its former \
                         account. Try another one.",
                    )
                    .at(Field::Handle.pointer()));
                }
            }
        }
    }

    let at = to_db(now)?;
    if is_change {
        // Take the handle: a new row, an ended hold of another account, or
        // a hold of this account.
        sqlx::query(
            "UPDATE profiles.handles SET account = $2, held_until = NULL WHERE handle = $1",
        )
        .bind(target)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        if !first {
            sqlx::query("UPDATE profiles.accounts SET handle_changed_at = $2 WHERE account = $1")
                .bind(id)
                .bind(at)
                .execute(&mut *tx)
                .await?;
        }
    }
    let bio = words.bio.as_deref();
    let saved = match &current {
        None => {
            sqlx::query(
                "INSERT INTO profiles.profiles
                     (account, handle, display_name, bio, links, title, legal_notice,
                      created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $6, $7, $8, $5, $5)",
            )
            .bind(id)
            .bind(target)
            .bind(&words.display_name)
            .bind(bio)
            .bind(at)
            .bind(&words.links)
            .bind(&words.title)
            .bind(&words.legal_notice)
            .execute(&mut *tx)
            .await?;
            let mut changed = vec![ProfileField::Handle, ProfileField::DisplayName];
            if bio.is_some() {
                changed.push(ProfileField::Bio);
            }
            if words.links.is_some() {
                changed.push(ProfileField::Links);
            }
            if words.title.is_some() {
                changed.push(ProfileField::Title);
            }
            if words.legal_notice.is_some() {
                changed.push(ProfileField::LegalNotice);
            }
            publish(
                &mut tx,
                &ProfileCreated {
                    account: text::hex(account.as_bytes()),
                    handle: target.to_owned(),
                    changed,
                },
            )
            .await
            .map_err(publish_failed)?;
            Saved::Created
        }
        Some(old) => {
            let mut changed = Vec::new();
            if is_change {
                changed.push(ProfileField::Handle);
            }
            if old.display_name != words.display_name {
                changed.push(ProfileField::DisplayName);
            }
            if old.bio.as_deref() != bio {
                changed.push(ProfileField::Bio);
            }
            if old.links != words.links {
                changed.push(ProfileField::Links);
            }
            if old.title != words.title {
                changed.push(ProfileField::Title);
            }
            if old.legal_notice != words.legal_notice {
                changed.push(ProfileField::LegalNotice);
            }
            if changed.is_empty() {
                Saved::Unchanged
            } else {
                sqlx::query(
                    "UPDATE profiles.profiles
                     SET handle = $2, display_name = $3, bio = $4, updated_at = $5, links = $6,
                         title = $7, legal_notice = $8
                     WHERE account = $1",
                )
                .bind(id)
                .bind(target)
                .bind(&words.display_name)
                .bind(bio)
                .bind(at)
                .bind(&words.links)
                .bind(&words.title)
                .bind(&words.legal_notice)
                .execute(&mut *tx)
                .await?;
                if is_change {
                    hold(&mut tx, &old.handle, now).await?;
                }
                publish(
                    &mut tx,
                    &ProfileUpdated {
                        account: text::hex(account.as_bytes()),
                        // Named only if the public routes show it.
                        handle: (!withholds_handle(&removed.told)
                            && !removed.silent.contains(&ProfileField::Handle))
                        .then(|| target.to_owned()),
                        changed,
                    },
                )
                .await
                .map_err(publish_failed)?;
                Saved::Updated
            }
        }
    };
    let (mut own, mut silent) = load_own(&mut tx, cases, account, now)
        .await?
        .ok_or(Failure::Internal("a saved profile is missing"))?;
    // The words they sent are theirs to read again, the others as a read shows them.
    silent.retain(|field| !new.sets(*field));
    own.profile.leave_out(&silent);
    if saved != Saved::Unchanged {
        hook!(env, ChangeRecorded);
    }
    tx.commit().await?;
    Ok((saved, own))
}

/// Marks `handle` held for its account until `now` plus [`HOLD_SECS`]. A
/// removed handle stays as it is: taken, with no end.
async fn hold(conn: &mut PgConnection, handle: &str, now: u64) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE profiles.handles SET held_until = $2
         WHERE handle = $1
           AND NOT EXISTS (SELECT 1 FROM profiles.removed_values removed
                           WHERE removed.account = handles.account
                             AND removed.field = 'handle' AND removed.value = $1)",
    )
    .bind(handle)
    .bind(to_db(now.saturating_add(HOLD_SECS))?)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

fn publish_failed(error: ws_core::Error) -> Failure {
    match error {
        ws_core::Error::Database(err) => Failure::Database(err),
        _ => Failure::Internal("an event could not be published"),
    }
}

/// Deletes the profile of `account` and holds its handle for the account
/// for [`HOLD_SECS`], as a handle change would. Ends its picture and publishes
/// `profiles.profile_deleted` in the same transaction. Returns `false` if
/// the account has no profile.
pub(crate) async fn delete(
    state: &AppState,
    standing: &dyn AccountStanding,
    account: &AccountId,
    env: &Env,
) -> Result<bool, Failure> {
    let mut tx = begin(state.pool()).await?;
    lock_standing(&mut tx, standing, account).await?;
    if lock_account(&mut tx, account, false).await?.is_none() {
        return Ok(false);
    }
    hook!(env, AccountLocked);
    let Some(profile) = load_profile(&mut tx, account).await? else {
        return Ok(false);
    };
    lock_handles(&mut tx, &[profile.handle.as_str()]).await?;
    lock_handle(&mut tx, &profile.handle).await?;
    clean_up(&mut tx, &[profile.handle.as_str()]).await?;
    let now = module_clock(&mut tx, env).await?;
    sqlx::query("DELETE FROM profiles.profiles WHERE account = $1")
        .bind(&account.as_bytes()[..])
        .execute(&mut *tx)
        .await?;
    hold(&mut tx, &profile.handle, now).await?;
    if let Some(pictures) = state.page_pictures() {
        let ended = pictures.end(&mut tx, account).await;
        ended.map_err(lookup_failure)?;
    }
    publish(
        &mut tx,
        &ProfileDeleted {
            account: text::hex(account.as_bytes()),
        },
    )
    .await
    .map_err(publish_failed)?;
    hook!(env, ChangeRecorded);
    tx.commit().await?;
    Ok(true)
}

/// Removes what the module keeps about a deleted account: its profile, its
/// row in `accounts`, and its link to every handle. Each handle it used or
/// held becomes a hold for no account: the profile's handle and a removed
/// one for [`HOLD_SECS`] from now, a held handle until its hold ends. A hold
/// that ended goes. Publishes nothing.
///
/// Idempotent: once the account's row is gone, it finds nothing to do.
/// Takes the locks of the module's order, steps 1 to 5.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId, env: &Env) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    if lock_account(&mut tx, account, false).await?.is_none() {
        return Ok(());
    }
    let id = &account.as_bytes()[..];
    let handles: Vec<String> =
        sqlx::query_scalar("SELECT handle FROM profiles.handles WHERE account = $1")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
    let mut rows: Vec<&str> = handles.iter().map(String::as_str).collect();
    lock_handles(&mut tx, &rows).await?;
    rows.sort_unstable();
    for &handle in &rows {
        lock_handle(&mut tx, handle).await?;
    }
    clean_up(&mut tx, &rows).await?;
    let now = to_db(module_clock(&mut tx, env).await?)?;
    let hold_until = to_db(from_db(now)?.saturating_add(HOLD_SECS))?;
    sqlx::query("DELETE FROM profiles.profiles WHERE account = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM profiles.handles WHERE account = $1 AND held_until <= $2")
        .bind(id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE profiles.handles
         SET account = NULL, held_until = coalesce(held_until, $2)
         WHERE account = $1",
    )
    .bind(id)
    .bind(hold_until)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM profiles.removed_values WHERE account = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM profiles.accounts WHERE account = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

// The account export.

/// How many held handles one export query reads at most.
const EXPORT_PAGE: i64 = 100;

/// The account's row in `accounts`: when it last changed its handle.
pub(crate) async fn export_account(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<Option<u64>>, Failure> {
    let row: Option<Option<i64>> =
        sqlx::query_scalar("SELECT handle_changed_at FROM profiles.accounts WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_optional(&mut *conn)
            .await?;
    row.map(|at| at.map(from_db).transpose()).transpose()
}

/// The account's profile, if it has one.
pub(crate) async fn export_profile(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<Profile>, Failure> {
    load_profile(conn, account).await
}

/// One page of the handles held for the account, ended or not, after the
/// handle `after`, in handle order.
pub(crate) async fn export_holds(
    conn: &mut PgConnection,
    account: &AccountId,
    after: &str,
) -> Result<Vec<Held>, Failure> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT handle, held_until FROM profiles.handles
         WHERE account = $1 AND held_until IS NOT NULL AND handle > $2
         ORDER BY handle LIMIT $3",
    )
    .bind(&account.as_bytes()[..])
    .bind(after)
    .bind(EXPORT_PAGE)
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(|(handle, held_until)| {
            Ok(Held {
                handle,
                held_until: from_db(held_until)?,
            })
        })
        .collect()
}

/// The values that decisions removed from the account, each as field, value
/// and case: one row at most for a field and a case.
pub(crate) async fn export_removed_values(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Vec<(String, String, Vec<u8>)>, Failure> {
    Ok(sqlx::query_as(
        "SELECT field, value, removed_by FROM profiles.removed_values
         WHERE account = $1 ORDER BY field, removed_by",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(&mut *conn)
    .await?)
}

/// [`EXPORT_PAGE`] as a length.
pub(crate) fn export_page_len() -> usize {
    usize::try_from(EXPORT_PAGE).unwrap_or(usize::MAX)
}
