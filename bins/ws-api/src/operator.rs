//! What the operator does on the hub's server for one account whose keys
//! are lost: export it to a file, or delete it. `ws-api --export-account`
//! and `ws-api --delete-account` call these; no route does. Both use the
//! account's own export and deletion, and write who asked for it to the
//! staff log. The guide is in `docs/deploy.md`.

use std::fmt;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use sqlx::{PgConnection, PgPool};
use ws_core::{
    AppState, Problem, StaffAction, StaffId, StaffLogEntry, StaffResource, day_of, format_day, hex,
    loggable_database_error, parse_hex,
};
use ws_identity::operator as identity;
use ws_profiles::Holder;
use ws_profiles::fields::Handle;
use ws_protocol::identity::Audience;
use ws_protocol::{AccountId, UnixTime};

/// Who runs a command, as they say themselves, and why.
#[derive(Debug, Clone)]
pub struct Order {
    owner: StaffId,
    reason: String,
}

impl Order {
    /// Reads the staff id of the owner who runs the command, and the
    /// reason: one line of at most 200 characters.
    ///
    /// # Errors
    ///
    /// What is wrong with them, for the operator.
    pub fn parse(owner: &str, reason: &str) -> Result<Self, String> {
        let owner = parse_hex(owner.as_bytes())
            .map(StaffId::from_bytes)
            .ok_or("--by takes your staff id, 32 lowercase hex digits")?;
        let reason = reason.trim().to_owned();
        if !(1..=200).contains(&reason.chars().count()) || reason.contains(char::is_control) {
            return Err(
                "--reason takes one line of 1 to 200 characters, and nothing about the person"
                    .to_owned(),
            );
        }
        Ok(Self { owner, reason })
    }

    async fn log(
        &self,
        conn: &mut PgConnection,
        action: StaffAction,
        subject: &Subject,
    ) -> Result<(), String> {
        let resource = StaffResource::Account(subject.account);
        let entry = StaffLogEntry { action, resource };
        let seq = ws_staff::log_on_server(conn, self.owner, entry)
            .await
            .map_err(database)?
            .ok_or(
                "--by names no current owner of this hub, so nothing was done. docs/deploy.md \
                 says how to enrol one (\"Enrol the first owner\")",
            )?;
        identity::give_reason(conn, seq, &self.reason)
            .await
            .map_err(database)
    }
}

/// The account a command is about, as the operator sees it before acting.
#[derive(Debug, Clone)]
pub struct Subject {
    account: AccountId,
    recorded_at: i64,
    holder: Option<Holder>,
}

impl Subject {
    /// Finds the account by its id or by the handle it has now.
    ///
    /// # Errors
    ///
    /// Why there is none, for the operator.
    pub async fn find(pool: &PgPool, named: &str) -> Result<Self, String> {
        // A handle has at most 30 characters, so none reads as an id.
        let (account, holder) = match parse_hex(named.as_bytes()).map(AccountId::from_bytes) {
            Some(account) => (account, ws_profiles::holder(pool, Ok(&account)).await),
            None => {
                let handle = Handle::parse(named).map_err(|err| err.detail().to_owned())?;
                let holder = ws_profiles::holder(pool, Err(&handle)).await;
                let holder = holder
                    .map_err(database)?
                    .ok_or("no account has this handle now")?;
                (holder.account, Ok(Some(holder)))
            }
        };
        Ok(Self {
            account,
            recorded_at: identity::recorded_at(pool, &account)
                .await
                .map_err(database)?
                .ok_or("the hub holds no account with this id")?,
            holder: holder.map_err(database)?,
        })
    }

    /// What the operator types to confirm: the handle, or the account id
    /// of an account without a profile.
    pub fn confirmation(&self) -> String {
        match &self.holder {
            Some(holder) => holder.handle.clone(),
            None => hex(self.account.as_bytes()),
        }
    }
}

impl fmt::Display for Subject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let day = |at: i64| format_day(day_of(UnixTime::from_secs(at.unsigned_abs())));
        writeln!(f, "Account: {}", hex(self.account.as_bytes()))?;
        writeln!(f, "Made on: {}", day(self.recorded_at))?;
        match &self.holder {
            Some(holder) => write!(
                f,
                "Handle:  {}, held since {} (another account may have had it before)\nName:    {:?}",
                holder.handle,
                day(holder.since),
                holder.display_name
            ),
            None => write!(f, "Handle:  none, the account has no profile"),
        }
    }
}

/// Writes the account's own export, in the clear, to the new file `path`,
/// which only the user who runs the command can read. The log entry commits
/// first, so the log can name an export that failed, never miss one. A
/// failed export leaves no file.
///
/// # Errors
///
/// What went wrong, for the operator, also if `path` exists.
pub async fn export(
    pool: &PgPool,
    audience: &Audience,
    subject: &Subject,
    order: &Order,
    path: &Path,
) -> Result<(), String> {
    let file = |err: std::io::Error| format!("cannot write {}: {err}", path.display());
    let sections = ws_app::registry()
        .map_err(|err| err.to_string())?
        .account_exports();
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(file)?;
    let written = async {
        let mut tx = pool.begin().await.map_err(database)?;
        order
            .log(&mut tx, StaffAction::AccountExport, subject)
            .await?;
        tx.commit().await.map_err(database)?;
        let state = AppState::new(pool.clone())
            .with_block_check(ws_social::SocialBlockCheck::new())
            .with_account_exports(sections);
        let mut chunks = identity::export_unsealed(state, audience, subject.account)
            .await
            .map_err(say)?;
        while let Some(chunk) = chunks.recv().await {
            out.write_all(&chunk.bytes).map_err(file)?;
            if chunk.last {
                return out.sync_all().map_err(file);
            }
        }
        Err("the export stopped before its end".to_owned())
    }
    .await;
    written.map_err(|why| match std::fs::remove_file(path) {
        Ok(()) => why,
        Err(err) => format!("{why}. The file is still there ({err}): delete it"),
    })
}

/// Deletes the account as its own deletion does, in one transaction with
/// the log entry. The worker then removes what the modules hold.
///
/// # Errors
///
/// What went wrong, for the operator. Then nothing was deleted.
pub async fn delete(pool: &PgPool, subject: &Subject, order: &Order) -> Result<(), String> {
    let mut tx = identity::delete_unsigned(pool, &subject.account)
        .await
        .map_err(say)?
        .ok_or("the account is gone already")?;
    order
        .log(&mut tx, StaffAction::AccountDelete, subject)
        .await?;
    tx.commit().await.map_err(database)
}

fn say(problem: Problem) -> String {
    problem
        .detail()
        .unwrap_or_else(|| problem.title())
        .to_owned()
}

fn database(err: sqlx::Error) -> String {
    format!("the database failed: {}", loggable_database_error(&err))
}
