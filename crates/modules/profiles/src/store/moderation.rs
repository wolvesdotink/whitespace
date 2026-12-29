//! What a moderation case does to a profile and reads of it, and the words of
//! a goal for the payments module.

use std::sync::Arc;

use sqlx::PgConnection;
use ws_core::{
    ContentCases, GoalWordRecords, GoalWords, GoalWordsRefused, HeldProfile, LookupError,
    LookupFuture, ProfileField, ProfileWords, PublishedProfiles,
};
use ws_protocol::AccountId;

use super::{
    Removed, hold, load_profile, load_shown, lock_account, module_clock, read_clock, removed,
    removed_fields, removed_from, shown, to_db,
};
use crate::clock::SystemClock;
use crate::env::Env;
use crate::error::Failure;
use crate::fields::Bio;

/// The module's [`PublishedProfiles`] and [`GoalWordRecords`].
pub struct ProfileRecords {
    env: Env,
    cases: Arc<dyn ContentCases>,
}

impl ProfileRecords {
    /// The profiles, reading the system time from the operating system. `cases`
    /// says of which removal the owner of a goal may know.
    pub fn new(cases: impl ContentCases) -> Self {
        Self {
            env: Env::new(Arc::new(SystemClock)),
            cases: Arc::new(cases),
        }
    }

    /// What decisions removed of `words` from `account`.
    async fn removed(
        &self,
        conn: &mut PgConnection,
        account: &AccountId,
        words: &ProfileWords,
    ) -> Result<Removed, LookupError> {
        removed_from(conn, Some(&*self.cases), account, words)
            .await
            .map_err(lookup_error)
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

    fn shown_among<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            let ids: Vec<&[u8]> = accounts.iter().map(|a| &a.as_bytes()[..]).collect();
            let shown: Vec<[u8; 16]> = sqlx::query_scalar(concat!(
                "SELECT account FROM profiles.profiles WHERE account = ANY($1) AND ",
                shown!()
            ))
            .bind(ids)
            .fetch_all(conn)
            .await?;
            Ok(shown.into_iter().map(AccountId::from_bytes).collect())
        })
    }

    fn handles_among<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<(AccountId, String)>> {
        Box::pin(async move {
            let ids: Vec<&[u8]> = accounts.iter().map(|a| &a.as_bytes()[..]).collect();
            let found: Vec<([u8; 16], String)> = sqlx::query_as(concat!(
                "SELECT account, handle FROM profiles.profiles WHERE account = ANY($1) AND ",
                shown!()
            ))
            .bind(ids)
            .fetch_all(conn)
            .await?;
            let found = found.into_iter();
            Ok(found
                .map(|(account, handle)| (AccountId::from_bytes(account), handle))
                .collect())
        })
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
        reported: Option<&'a ProfileWords>,
    ) -> LookupFuture<'a, Option<HeldProfile>> {
        Box::pin(async move {
            let Some(profile) = load_profile(conn, account).await.map_err(lookup_error)? else {
                return Ok(None);
            };
            let mut words = profile.words();
            // Nobody but the owner reads a goal they hide, except the words
            // a moderator has read in the case.
            let reported = reported.and_then(|words| words.goal.as_ref());
            words.goal = words
                .goal
                .filter(|goal| profile.goal_public || reported == Some(goal));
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

impl GoalWordRecords for ProfileRecords {
    fn read<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<GoalWords>> {
        Box::pin(async move {
            let Some(profile) = load_profile(conn, account).await.map_err(lookup_error)? else {
                return Ok(None);
            };
            let Removed { told, silent } = self.removed(conn, account, &profile.words()).await?;
            let removed = told.iter().any(|(field, _)| *field == ProfileField::Goal);
            let hides =
                |field: &ProfileField| matches!(field, ProfileField::Goal | ProfileField::Handle);
            Ok(profile.goal.map(|words| GoalWords {
                words,
                public: profile.goal_public,
                removed,
                shown: profile.goal_public
                    && !told.iter().any(|(field, _)| hides(field))
                    && !silent.iter().any(hides),
            }))
        })
    }

    fn save<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        goal: Option<(Option<&'a str>, bool)>,
    ) -> LookupFuture<'a, Result<(), GoalWordsRefused>> {
        Box::pin(async move {
            lock_account(conn, account, false)
                .await
                .map_err(lookup_error)?;
            let profile = load_profile(conn, account).await.map_err(lookup_error)?;
            let Some((new, public)) = goal else {
                sqlx::query(
                    "UPDATE profiles.profiles SET goal = NULL, goal_public = false
                     WHERE account = $1",
                )
                .bind(&account.as_bytes()[..])
                .execute(conn)
                .await?;
                return Ok(Ok(()));
            };
            let Some(profile) = profile else {
                let why = "The account has no profile.";
                return Ok(Err(GoalWordsRefused::Invalid(why)));
            };
            let mut words = profile.words();
            if let Some(new) = new {
                words.goal = match Bio::parse(new) {
                    Ok(new) => new.map(Bio::into_string),
                    Err(refused) => return Ok(Err(GoalWordsRefused::Invalid(refused.detail()))),
                };
            }
            if words.goal.is_none() {
                return Ok(Err(GoalWordsRefused::Invalid("Say what the goal is for.")));
            }
            let mut removed = self.removed(conn, account, &words).await?.told.into_iter();
            if new.is_some() && removed.any(|(field, _)| field == ProfileField::Goal) {
                return Ok(Err(GoalWordsRefused::Removed));
            }
            if (&words.goal, public) == (&profile.goal, profile.goal_public) {
                return Ok(Ok(()));
            }
            let now = module_clock(conn, &self.env).await.map_err(lookup_error)?;
            sqlx::query(
                "UPDATE profiles.profiles SET goal = $2, goal_public = $3, updated_at = $4
                 WHERE account = $1",
            )
            .bind(&account.as_bytes()[..])
            .bind(&words.goal)
            .bind(public)
            .bind(to_db(now).map_err(lookup_error)?)
            .execute(conn)
            .await?;
            Ok(Ok(()))
        })
    }
}
