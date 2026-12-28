//! Which programs run on this database, on which host and in which version.
//!
//! The hub and the worker each keep one row in `ws_core.programs`, by
//! [`Program::keep_reporting`]. `ws-ops` answers operators with
//! [`running_programs`], so that after an update they see whether every
//! server runs the same version. A row names a program and a server and
//! nothing of a person. It also holds which closed parts of the product the
//! program's settings open, so that two programs which have to agree on that
//! can see it.

use std::convert::Infallible;
use std::time::Duration;

use sqlx::{PgPool, Row as _};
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
    /// The settings that open a closed part of the product, those that are on.
    pub open_parts: Vec<&'static str>,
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
    /// The settings that open a closed part of the product, those that are on.
    /// `None` if the release it runs is from before the first one.
    pub open_parts: Option<Vec<String>>,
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
            INSERT INTO ws_core.programs (name, host, version, started, last_seen, open_parts)
            VALUES ($1, $2, $3, $4, now(), $5)
            ON CONFLICT (name, host) DO UPDATE
                SET version = excluded.version, started = excluded.started,
                    last_seen = excluded.last_seen, open_parts = excluded.open_parts",
        )
        .bind(self.name)
        .bind(&self.host)
        .bind(self.version)
        .bind(self.started)
        .bind(&self.open_parts)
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
    let rows = sqlx::query(
        "SELECT name, host, version, started, last_seen,
                last_seen < now() - interval '3 minutes' AS silent, open_parts
            FROM ws_core.programs ORDER BY name, host",
    )
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(SeenProgram {
                name: row.try_get("name")?,
                host: row.try_get("host")?,
                version: row.try_get("version")?,
                started: row.try_get("started")?,
                last_seen: row.try_get("last_seen")?,
                silent: row.try_get("silent")?,
                open_parts: row.try_get("open_parts")?,
            })
        })
        .collect()
}
