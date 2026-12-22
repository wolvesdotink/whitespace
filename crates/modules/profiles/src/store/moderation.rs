//! What a moderation case does to a profile and reads of it.

use std::sync::Arc;

use sqlx::PgConnection;
use ws_core::{HeldProfile, LookupError, LookupFuture, ProfileWords, PublishedProfiles};
use ws_protocol::AccountId;

use super::{HOLD_SECS, Profile, load_profile, load_shown, lock_account, read_clock, to_db};
use crate::clock::{Clock, SystemClock};
use crate::env::Env;
use crate::error::Failure;

/// The module's [`PublishedProfiles`].
pub struct ProfileRecords {
    env: Env,
}

impl ProfileRecords {
    /// The profiles, reading the system time from the operating system.
    pub fn new() -> Self {
        Self::with_clock(Arc::new(SystemClock))
    }

    /// The profiles, reading the system time from `clock`. For tests.
    pub fn with_clock(clock: Arc<dyn Clock>) -> Self {
        Self {
            env: Env::new(clock),
        }
    }
}

impl Default for ProfileRecords {
    fn default() -> Self {
        Self::new()
    }
}

fn lookup_error(failure: Failure) -> LookupError {
    match failure {
        Failure::Database(err) => LookupError::Database(err),
        Failure::Internal(what) => LookupError::Internal(what),
        Failure::Refused(_) => LookupError::Internal("a profile lookup was refused"),
    }
}

fn words(profile: Profile) -> ProfileWords {
    ProfileWords {
        handle: profile.handle,
        display_name: profile.display_name,
        bio: profile.bio,
    }
}

impl PublishedProfiles for ProfileRecords {
    fn lock_shown<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<ProfileWords>> {
        Box::pin(async move {
            // Every write of the profile locks this row first.
            sqlx::query("SELECT 1 FROM profiles.accounts WHERE account = $1 FOR SHARE")
                .bind(&account.as_bytes()[..])
                .execute(&mut *conn)
                .await?;
            let shown = load_shown(conn, account).await.map_err(lookup_error)?;
            Ok(shown.map(words))
        })
    }

    fn held_profile<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<HeldProfile>> {
        Box::pin(async move {
            let Some(profile) = load_profile(conn, account).await.map_err(lookup_error)? else {
                return Ok(None);
            };
            let withheld = sqlx::query_scalar(
                "SELECT removed_by IS NOT NULL FROM profiles.handles WHERE handle = $1",
            )
            .bind(&profile.handle)
            .fetch_optional(&mut *conn)
            .await?;
            Ok(Some(HeldProfile {
                words: words(profile),
                withheld: withheld.unwrap_or(false),
            }))
        })
    }

    fn withhold<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        words: &'a ProfileWords,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            lock_account(conn, account, false)
                .await
                .map_err(lookup_error)?;
            let withheld = sqlx::query(
                "UPDATE profiles.handles h SET removed_by = coalesce(h.removed_by, $5)
                 FROM profiles.profiles p
                 WHERE p.account = $1 AND h.handle = p.handle AND p.handle = $2
                   AND p.display_name = $3 AND p.bio IS NOT DISTINCT FROM $4",
            )
            .bind(&account.as_bytes()[..])
            .bind(&words.handle)
            .bind(&words.display_name)
            .bind(&words.bio)
            .bind(&case_id[..])
            .execute(&mut *conn)
            .await?;
            Ok(withheld.rows_affected() > 0)
        })
    }

    fn lift<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            lock_account(conn, account, false)
                .await
                .map_err(lookup_error)?;
            let now = read_clock(conn, &self.env).await.map_err(lookup_error)?;
            let hold_until = to_db(now.saturating_add(HOLD_SECS)).map_err(lookup_error)?;
            sqlx::query(
                "UPDATE profiles.handles h
                 SET removed_by = NULL,
                     held_until = CASE WHEN EXISTS (
                         SELECT 1 FROM profiles.profiles p WHERE p.handle = h.handle
                     ) THEN NULL ELSE $3 END
                 WHERE h.account = $1 AND h.removed_by = $2",
            )
            .bind(&account.as_bytes()[..])
            .bind(&case_id[..])
            .bind(hold_until)
            .execute(&mut *conn)
            .await?;
            Ok(())
        })
    }
}
