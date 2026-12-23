//! What a moderation case does to a profile and reads of it.

use std::sync::Arc;

use sqlx::PgConnection;
use ws_core::{
    HeldProfile, LookupError, LookupFuture, ProfileField, ProfileWords, PublishedProfiles,
};
use ws_protocol::AccountId;

use super::{hold, load_profile, load_shown, lock_account, read_clock, removed_fields};
use crate::clock::SystemClock;
use crate::env::Env;
use crate::error::Failure;

/// The module's [`PublishedProfiles`].
pub struct ProfileRecords {
    env: Env,
}

impl ProfileRecords {
    /// The profiles, reading the system time from the operating system.
    pub fn new() -> Self {
        Self {
            env: Env::new(Arc::new(SystemClock)),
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
        Failure::SignInRequired | Failure::Refused(_) => {
            LookupError::Internal("a profile lookup was refused")
        }
    }
}

impl PublishedProfiles for ProfileRecords {
    fn sent_at<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<i64>> {
        let sent =
            sqlx::query_scalar("SELECT updated_at FROM profiles.profiles WHERE account = $1");
        let id = account.as_bytes();
        Box::pin(async move { Ok(sent.bind(id.to_vec()).fetch_optional(conn).await?) })
    }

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
            Ok(shown.map(|profile| profile.words()))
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
            let words = profile.words();
            let withheld = removed_fields(conn, account, &words)
                .await
                .map_err(lookup_error)?
                .into_iter()
                .map(|(field, _)| field)
                .collect();
            Ok(Some(HeldProfile { words, withheld }))
        })
    }

    fn withhold<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        words: &'a ProfileWords,
        fields: &'a [ProfileField],
        case_id: [u8; 16],
    ) -> LookupFuture<'a, Vec<ProfileField>> {
        Box::pin(async move {
            lock_account(conn, account, false)
                .await
                .map_err(lookup_error)?;
            let Some(profile) = load_profile(conn, account).await.map_err(lookup_error)? else {
                return Ok(Vec::new());
            };
            let now = profile.words();
            let mut withheld = Vec::new();
            for &field in fields {
                let Some(value) = words
                    .of(field)
                    .filter(|&value| now.of(field) == Some(value))
                else {
                    continue;
                };
                sqlx::query(
                    "INSERT INTO profiles.removed_values (account, field, value, removed_by)
                     VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
                )
                .bind(&account.as_bytes()[..])
                .bind(field.as_str())
                .bind(value)
                .bind(&case_id[..])
                .execute(&mut *conn)
                .await?;
                withheld.push(field);
            }
            Ok(withheld)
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
            let lifted: Vec<(String, String)> = sqlx::query_as(
                "DELETE FROM profiles.removed_values WHERE account = $1 AND removed_by = $2
                 RETURNING field, value",
            )
            .bind(&account.as_bytes()[..])
            .bind(&case_id[..])
            .fetch_all(&mut *conn)
            .await?;
            let profile = load_profile(conn, account).await.map_err(lookup_error)?;
            let used = profile.map(|profile| profile.handle);
            for (field, value) in lifted {
                if field == ProfileField::Handle.as_str() && used.as_ref() != Some(&value) {
                    let now = read_clock(conn, &self.env).await.map_err(lookup_error)?;
                    hold(conn, &value, now).await.map_err(lookup_error)?;
                }
            }
            Ok(())
        })
    }
}
