//! Which programs run on this database, on which host and in which version.
//!
//! The hub and the worker each keep one row in `ws_core.programs`, by
//! [`Program::keep_reporting`]. `ws-ops` answers operators with
//! [`running_programs`], so that after an update they see whether every
//! server runs the same version. A row names a program and a server and
//! nothing of a person.

use std::convert::Infallible;
use std::time::Duration;

use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::time::MissedTickBehavior;
use tracing::warn;

use crate::loggable_database_error;

/// How often a program writes its row.
const REPORT_EVERY: Duration = Duration::from_secs(60);

/// A program of this process, as it reports itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// Its name, such as `ws-api`.
    pub name: &'static str,
    /// The name of the host it runs on.
    pub host: String,
    /// The version of the release it was built for, if it was built for one.
    pub version: Option<&'static str>,
    /// When it started, by the clock of its host.
    pub started: OffsetDateTime,
}

/// A program as [`running_programs`] finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenProgram {
    /// Its name, such as `ws-api`.
    pub name: String,
    /// The name of the host it runs on.
    pub host: String,
    /// The version of the release it was built for, if it was built for one.
    pub version: Option<String>,
    /// When it started, by the clock of its host.
    pub started: OffsetDateTime,
    /// When it last reported, by the database's clock.
    pub last_seen: OffsetDateTime,
    /// Whether it has not reported for more than three minutes, so it is
    /// stopped or cannot reach the database.
    pub silent: bool,
}

impl Program {
    /// Writes the program's row: it runs now. A program that started again on
    /// the same host takes the place of the one before. Rows of others that
    /// nobody renewed for 30 days go, such as those of a server given back.
    ///
    /// # Errors
    ///
    /// The database's.
    pub async fn report(&self, pool: &PgPool) -> Result<(), sqlx::Error> {
        sqlx::query(
            "WITH gone AS (
                DELETE FROM ws_core.programs
                WHERE last_seen < now() - interval '30 days' AND (name, host) <> ($1, $2)
            )
            INSERT INTO ws_core.programs (name, host, version, started, last_seen)
            VALUES ($1, $2, $3, $4, now())
            ON CONFLICT (name, host) DO UPDATE
                SET version = excluded.version, started = excluded.started,
                    last_seen = excluded.last_seen",
        )
        .bind(self.name)
        .bind(&self.host)
        .bind(self.version)
        .bind(self.started)
        .execute(pool)
        .await?;
        Ok(())
    }

    /// Writes the program's row now and every minute. A failure is logged,
    /// and the next minute tries again: a program never stops because nobody
    /// can see its version.
    pub async fn keep_reporting(self, pool: PgPool) -> Infallible {
        let mut interval = tokio::time::interval(REPORT_EVERY);
        interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            if let Err(err) = self.report(&pool).await {
                warn!(
                    error = %loggable_database_error(&err),
                    "the version of this program was not recorded"
                );
            }
        }
    }
}

/// Every program that reported in the last 30 days, by name and host.
///
/// # Errors
///
/// The database's.
pub async fn running_programs(pool: &PgPool) -> Result<Vec<SeenProgram>, sqlx::Error> {
    let rows: Vec<(
        String,
        String,
        Option<String>,
        OffsetDateTime,
        OffsetDateTime,
        bool,
    )> = sqlx::query_as(
        "SELECT name, host, version, started, last_seen,
                last_seen < now() - interval '3 minutes'
            FROM ws_core.programs ORDER BY name, host",
    )
    .fetch_all(pool)
    .await?;
    let programs = rows
        .into_iter()
        .map(
            |(name, host, version, started, last_seen, silent)| SeenProgram {
                name,
                host,
                version,
                started,
                last_seen,
                silent,
            },
        )
        .collect();
    Ok(programs)
}
