//! Sends the mails that wait: section 7 of
//! `docs/decisions/0016-sign-in.md`.
//!
//! A worker claims a mail by moving its next try two minutes ahead, commits,
//! hands it to the provider and deletes the row. So no transaction waits for
//! the provider, and two workers never hold one mail at once. A worker that
//! dies in between leaves a mail that goes out a second time, as the same one:
//! with its id, its code and its time.

use std::num::NonZeroU32;
use std::time::{Duration, UNIX_EPOCH};

use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use ws_core::{AppState, CancellationToken, Mail, TaskExit};
use ws_protocol::UnixTime;

use crate::email_key::{Address, EmailKey, Purpose};
use crate::env::Env;
use crate::error::Failure;
use crate::mail_texts::{Message, words};
use crate::store::emails::{CODE_SECS, DAY, HOUR, Notice, row_id};
use crate::store::recoveries::Attempt;
use crate::store::{begin, from_db, peek_hub_clock, to_db};

/// How many codes the hub sends on a day at most. The mails that say that an
/// address opens no way back get a tenth of it for themselves. Notices have no
/// ceiling here, or a flood of codes would keep the one about a thief from its
/// owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MailsPerDay(pub NonZeroU32);

impl Default for MailsPerDay {
    /// 1000.
    fn default() -> Self {
        Self(NonZeroU32::MIN.saturating_add(999))
    }
}

/// Where the web app is, such as `https://app.example.org`, for the page that
/// stops a way back. Without it such a mail waits, and the log says so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppUrl(pub String);

/// Longer than a provider may take for one mail.
const CLAIM_SECS: u64 = 120;
/// How long a mail waits after each failed try, and after all later ones.
/// The last one of a mail that holds an hour is due after 51 minutes.
const PAUSES: [u64; 6] = [60, 300, 900, 900, 900, HOUR];
/// How often the worker looks for a mail.
const LOOK: Duration = Duration::from_secs(5);
/// How many days the hub remembers what it sent.
const DAYS_KEPT: u64 = 30;
const CODE: &str = "code";
/// Of the mails that say that no account has an address, or that it opens no way
/// back.
const NO_WAY: &str = "no_way";

/// Sends what waits until `shutdown`. Without the key or a provider there is
/// nothing to do.
pub(crate) async fn run(env: Env, state: AppState, shutdown: CancellationToken) -> TaskExit {
    if env.email_key().is_none() || state.mail_sender().is_none() {
        return TaskExit::NothingToRun;
    }
    loop {
        // A stop waits for the mail that is under way. The provider may have it
        // already, and the person would get it a second time.
        while !shutdown.is_cancelled() {
            match send_next(&state, &env).await {
                Ok(true) => {}
                Ok(false) => break,
                Err(failure) => {
                    warn(&failure);
                    break;
                }
            }
        }
        tokio::select! {
            () = shutdown.cancelled() => return TaskExit::ShutDown,
            () = tokio::time::sleep(LOOK) => {}
        }
    }
}

fn warn(failure: &Failure) {
    match failure {
        Failure::Database(error) => tracing::warn!(
            error = %ws_core::loggable_database_error(error),
            "identity: sending mails failed"
        ),
        failure => tracing::warn!(?failure, "identity: sending mails failed"),
    }
}

/// Deletes what is over: mails at their end, addresses of codes that nobody
/// used in time, and what only the limits of a day needed. Each step commits alone,
/// so it holds no rows that another transaction takes in another order.
pub(crate) async fn delete_expired(pool: &PgPool, env: &Env) -> Result<(), Failure> {
    let clock = peek_hub_clock(&mut *pool.acquire().await?, env).await?;
    let clock = clock.as_secs();
    let (now, today) = (to_db(clock)?, clock / DAY);
    sqlx::query(
        "WITH gone AS (DELETE FROM identity.mails WHERE ends_at <= $1 RETURNING kind)
         INSERT INTO identity.mail_days AS held (day, kind, dropped)
         SELECT $2, kind, count(*) FROM gone GROUP BY kind
         ON CONFLICT (day, kind) DO UPDATE SET dropped = held.dropped + excluded.dropped",
    )
    .bind(now)
    .bind(to_db(today)?)
    .execute(pool)
    .await?;
    for (statement, before) in [
        (
            "UPDATE identity.email_codes SET sealed = NULL
             WHERE sealed IS NOT NULL AND asked_at <= $1",
            clock.saturating_sub(CODE_SECS),
        ),
        (
            "DELETE FROM identity.email_codes WHERE asked_at <= $1",
            clock.saturating_sub(DAY),
        ),
        (
            "DELETE FROM identity.mail_days WHERE day < $1",
            today.saturating_sub(DAYS_KEPT),
        ),
    ] {
        sqlx::query(statement)
            .bind(to_db(before)?)
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// A mail that a worker holds until its claim ends.
struct Claimed {
    id: [u8; 16],
    /// What it counts as.
    kind: &'static str,
    address: Address,
    subject: &'static str,
    text: String,
    written_at: u64,
    tries: i32,
}

type Row = (
    Vec<u8>,
    String,
    Option<Vec<u8>>,
    Vec<u8>,
    Vec<u8>,
    i64,
    i32,
    Option<i64>,
);

/// Sends the next mail, if one is due. Says whether to look for another.
pub(crate) async fn send_next(state: &AppState, env: &Env) -> Result<bool, Failure> {
    let (Some(key), Some(sender)) = (env.email_key(), state.mail_sender()) else {
        return Ok(false);
    };
    let pool = state.pool();
    let mut tx = begin(pool).await?;
    let clock = peek_hub_clock(&mut tx, env).await?;
    // Notices first: a code can be asked for again.
    let row: Option<Row> = sqlx::query_as(
        "UPDATE identity.mails SET tries = tries + 1, next_try_at = $2
         WHERE id = (SELECT id FROM identity.mails WHERE next_try_at <= $1 AND ends_at > $1
                     ORDER BY kind = 'code', next_try_at LIMIT 1 FOR UPDATE SKIP LOCKED)
         RETURNING id, kind, code, bound_to, sealed, happened_at, tries, opens_at",
    )
    .bind(to_db(clock.as_secs())?)
    .bind(to_db(clock.as_secs().saturating_add(CLAIM_SECS))?)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        return Ok(false);
    };
    let id = row.0.clone();
    let per_day = state
        .extension::<MailsPerDay>()
        .copied()
        .unwrap_or_default();
    let app = state.extension::<AppUrl>();
    let claimed = match write(&mut tx, row, (key, app), per_day, clock).await {
        // This worker cannot write it: it has another key, or it is older than
        // the program that asked for the mail. The claim stays, so the mail
        // waits and the others go on. At its end it counts as dropped.
        Err(failure @ Failure::Internal(_)) => {
            tx.commit().await?;
            warn(&failure);
            return Ok(true);
        }
        written => written?,
    };
    if claimed.is_none() {
        delete(&mut tx, &id).await?;
    }
    tx.commit().await?;
    let Some(mail) = claimed else {
        return Ok(true);
    };

    let sent = sender
        .send(Mail {
            to: &mail.address.sent_to(),
            subject: mail.subject,
            text: &mail.text,
            id: mail.id,
            written_at: UNIX_EPOCH
                .checked_add(Duration::from_secs(mail.written_at))
                .unwrap_or(UNIX_EPOCH),
        })
        .await;
    let mut tx = begin(pool).await?;
    match sent {
        Ok(()) => {
            delete(&mut tx, &id).await?;
            count(&mut tx, mail.kind, Count::Sent, clock).await?;
        }
        Err(error) => {
            tracing::warn!(kind = mail.kind, tries = mail.tries, %error, "a mail did not go out");
            let tries = usize::try_from(mail.tries).unwrap_or(usize::MAX);
            let pause = PAUSES.get(tries.saturating_sub(1)).copied().unwrap_or(HOUR);
            let now = peek_hub_clock(&mut tx, env).await?.as_secs();
            sqlx::query("UPDATE identity.mails SET next_try_at = $2 WHERE id = $1")
                .bind(&id)
                .bind(to_db(now.saturating_add(pause))?)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    Ok(true)
}

async fn delete(conn: &mut PgConnection, id: &[u8]) -> Result<(), Failure> {
    sqlx::query("DELETE FROM identity.mails WHERE id = $1")
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}

enum Count {
    Sent,
    HeldBack,
}

async fn count(
    conn: &mut PgConnection,
    kind: &str,
    what: Count,
    clock: UnixTime,
) -> Result<(), Failure> {
    let (sent, held_back) = match what {
        Count::Sent => (1, 0),
        Count::HeldBack => (0, 1),
    };
    sqlx::query(
        "INSERT INTO identity.mail_days AS held (day, kind, sent, held_back)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (day, kind) DO UPDATE
         SET sent = held.sent + excluded.sent, held_back = held.held_back + excluded.held_back",
    )
    .bind(to_db(clock.as_secs() / DAY)?)
    .bind(kind)
    .bind(sent)
    .bind(held_back)
    .execute(conn)
    .await?;
    Ok(())
}

/// Writes the mail of `row`, or says that none goes out: its code is over, the
/// address heard today that it opens no way back, or the ceiling is reached.
async fn write(
    conn: &mut PgConnection,
    (id, kind, code, bound_to, sealed, happened_at, tries, opens_at): Row,
    (key, app): (&EmailKey, Option<&AppUrl>),
    per_day: MailsPerDay,
    clock: UnixTime,
) -> Result<Option<Claimed>, Failure> {
    let address = key.open(&sealed, &bound_to).ok_or(Failure::Internal(
        "a mail does not open with the key of this hub",
    ))?;
    let at = |secs: i64| {
        OffsetDateTime::from_unix_timestamp(secs)
            .map_err(|_| Failure::Internal("a time that no calendar has"))
    };
    let language = address.language();
    let (kind, (subject, text)) = if let Some(code) = code {
        let Some((purpose, search)) = open_code(conn, &code).await? else {
            return Ok(None);
        };
        let mut way_back = None;
        let (kind, purpose) = match purpose {
            Purpose::Confirm | Purpose::Finish => (CODE, Some(purpose)),
            Purpose::WayBack => {
                way_back = opens_way_back(conn, &search).await?;
                if way_back == Some(true) {
                    (CODE, Some(Purpose::WayBack))
                } else if tell_no_way(conn, &code, &search, clock).await? {
                    (NO_WAY, None)
                } else {
                    no_code_went_out(conn, &code).await?;
                    return Ok(None);
                }
            }
        };
        if tries == 1 && !begin_under_ceiling(conn, kind, per_day, clock).await? {
            count(conn, kind, Count::HeldBack, clock).await?;
            // Nobody got it: it confirms nothing, and nobody was told anything.
            no_code_went_out(conn, &code).await?;
            return Ok(None);
        }
        let until = at(happened_at.saturating_add(to_db(CODE_SECS)?))?;
        let row = row_id(&code)?;
        let text = match purpose {
            None if way_back.is_some() => words(Message::NoWayBack, language),
            None => words(Message::NoAccount, language),
            Some(purpose) => {
                let code = &key.code(purpose, &row);
                words(
                    match purpose {
                        Purpose::Confirm => Message::Confirm { code, until },
                        Purpose::WayBack => Message::WayBack { code, until },
                        Purpose::Finish => Message::Finish { code, until },
                    },
                    language,
                )
            }
        };
        (kind, text)
    } else {
        let notice = Notice::of_kind(&kind).ok_or(Failure::Internal("a mail of no kind"))?;
        let when = at(happened_at)?;
        let link;
        let message = match notice {
            Notice::NewDevice => Message::NewDevice(when),
            Notice::NewRootKey => Message::NewRootKey(when),
            Notice::AddressChanged => Message::AddressChanged(when),
            Notice::AddressRemoved => Message::AddressRemoved(when),
            Notice::WayBackOn => Message::WayBackOn(when),
            Notice::WayBackOff => Message::WayBackOff(when),
            Notice::AccountDeleted => Message::AccountDeleted(when),
            Notice::WayBackRuns | Notice::WayBackReady => {
                let app = app.ok_or(Failure::Internal("the hub has no address of its web app"))?;
                let Some((attempt, started_at)) = attempt_of(conn, &id).await? else {
                    return Ok(None);
                };
                let times = Attempt {
                    started_at: from_db(started_at)?,
                };
                link = format!("{}/stop#{}", app.0, key.stop_token(&attempt));
                let (began, link) = (at(started_at)?, &*link);
                if notice == Notice::WayBackRuns {
                    let opens = at(to_db(times.opens_at())?)?;
                    Message::WayBackRuns { began, opens, link }
                } else {
                    let ends = at(to_db(times.ends_at())?)?;
                    Message::WayBackReady { began, ends, link }
                }
            }
            Notice::WayBackStopped => Message::WayBackStopped(when),
            Notice::WayBackLapsed => Message::WayBackLapsed(when),
            Notice::WayBackDone => Message::WayBackDone(when),
            Notice::PayoutBank | Notice::OrganisationPayoutBank => {
                let opens = opens_at.ok_or(Failure::Internal("a mail without its time"))?;
                Message::PayoutBank {
                    found: when,
                    opens: at(opens)?,
                    of_organisation: notice == Notice::OrganisationPayoutBank,
                }
            }
        };
        (notice.kind(), words(message, language))
    };
    Ok(Some(Claimed {
        id: row_id(&id)?,
        kind,
        address,
        subject,
        text,
        written_at: u64::try_from(happened_at).unwrap_or(0),
        tries,
    }))
}

/// The id of the attempt that the mail `id` tells of, and when it began.
async fn attempt_of(
    conn: &mut PgConnection,
    id: &[u8],
) -> Result<Option<([u8; 16], i64)>, Failure> {
    let row: Option<(Vec<u8>, i64)> = sqlx::query_as(
        "SELECT r.id, r.started_at FROM identity.mails m
         JOIN identity.recoveries r ON r.id = m.recovery WHERE m.id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?;
    row.map(|(attempt, at)| Ok((row_id(&attempt)?, at)))
        .transpose()
}

/// What the code of the row `id` is for, and the keyed hash of its address.
/// `None` if it does not count any more.
async fn open_code(
    conn: &mut PgConnection,
    id: &[u8],
) -> Result<Option<(Purpose, Vec<u8>)>, Failure> {
    let row: Option<(bool, bool, Vec<u8>)> = sqlx::query_as(
        "SELECT account IS NOT NULL, recovery IS NOT NULL, search FROM identity.email_codes
         WHERE id = $1 AND sealed IS NOT NULL",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(|(signed, finishes, search)| {
        let purpose = match (signed, finishes) {
            (false, _) => Purpose::WayBack,
            (true, false) => Purpose::Confirm,
            (true, true) => Purpose::Finish,
        };
        (purpose, search)
    }))
}

/// Whether the address opens the way back into an account. `None` if no account
/// has it.
async fn opens_way_back(conn: &mut PgConnection, search: &[u8]) -> Result<Option<bool>, Failure> {
    let known = "SELECT bool_or(COALESCE(way_back, false))
         FROM identity.emails LEFT JOIN identity.recovery_consents USING (account)
         WHERE search = $1";
    Ok(sqlx::query_scalar(known)
        .bind(search)
        .fetch_one(conn)
        .await?)
}

/// Whether the mail of the row `id` may say that the address opens no way back:
/// once in a day.
async fn tell_no_way(
    conn: &mut PgConnection,
    id: &[u8],
    search: &[u8],
    clock: UnixTime,
) -> Result<bool, Failure> {
    let told = sqlx::query(
        "UPDATE identity.email_codes SET unknown = true WHERE id = $1 AND NOT EXISTS (
             SELECT 1 FROM identity.email_codes
             WHERE account IS NULL AND search = $2 AND unknown AND id <> $1 AND asked_at > $3)",
    )
    .bind(id)
    .bind(search)
    .bind(to_db(clock.as_secs().saturating_sub(DAY))?)
    .execute(conn)
    .await?;
    Ok(told.rows_affected() > 0)
}

/// Ends the code of the row `id`, which no mail brought to anybody.
async fn no_code_went_out(conn: &mut PgConnection, id: &[u8]) -> Result<(), Failure> {
    sqlx::query("UPDATE identity.email_codes SET sealed = NULL, unknown = false WHERE id = $1")
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}

/// Counts a mail that begins, unless the ceiling of the day is reached.
async fn begin_under_ceiling(
    conn: &mut PgConnection,
    kind: &str,
    per_day: MailsPerDay,
    clock: UnixTime,
) -> Result<bool, Failure> {
    let ceiling = if kind == NO_WAY {
        (per_day.0.get() / 10).max(1)
    } else {
        per_day.0.get()
    };
    let begun = sqlx::query(
        "INSERT INTO identity.mail_days AS held (day, kind, begun) VALUES ($1, $2, 1)
         ON CONFLICT (day, kind) DO UPDATE SET begun = held.begun + 1 WHERE held.begun < $3",
    )
    .bind(to_db(clock.as_secs() / DAY)?)
    .bind(kind)
    .bind(i32::try_from(ceiling).unwrap_or(i32::MAX))
    .execute(conn)
    .await?;
    Ok(begun.rows_affected() > 0)
}
