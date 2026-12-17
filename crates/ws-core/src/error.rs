//! The error type shared by everything in this crate.

/// Errors returned by ws-core.
///
/// Configuration errors (names, duplicates, migration lists) are programming
/// mistakes and show up at startup. Database errors can happen at any time.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A module or handler name is not a valid identifier.
    #[error("invalid name {name:?}: {reason}")]
    InvalidName {
        /// The rejected name.
        name: String,
        /// Why it was rejected.
        reason: &'static str,
    },

    /// An event topic is not valid.
    #[error("invalid topic {topic:?}: {reason}")]
    InvalidTopic {
        /// The rejected topic.
        topic: String,
        /// Why it was rejected.
        reason: &'static str,
    },

    /// Two modules share a name.
    #[error("module {0:?} is registered twice")]
    DuplicateModule(String),

    /// A module subscribes the same handler name to the same topic twice.
    #[error("module {module:?} subscribes handler {handler:?} to topic {topic:?} twice")]
    DuplicateSubscription {
        /// The module that owns the subscriptions.
        module: String,
        /// The handler name.
        handler: String,
        /// The topic.
        topic: String,
    },

    /// A module's list of migrations is malformed, for example versions that
    /// do not strictly increase.
    #[error("invalid migrations for module {module:?}: {reason}")]
    InvalidMigrations {
        /// The module.
        module: String,
        /// What is wrong.
        reason: String,
    },

    /// An applied migration's SQL changed after it ran.
    #[error("migration {version} of module {module:?} changed after it was applied")]
    ChecksumMismatch {
        /// The module.
        module: String,
        /// The migration version.
        version: i64,
    },

    /// The database records a migration that the code no longer contains.
    #[error("migration {version} of module {module:?} was applied but is missing from the code")]
    MissingMigration {
        /// The module.
        module: String,
        /// The migration version.
        version: i64,
    },

    /// The code holds a migration that the database has not applied yet.
    #[error("migration {version} of module {module:?} is not applied to the database yet")]
    PendingMigration {
        /// The module.
        module: String,
        /// The first version not applied.
        version: i64,
    },

    /// A pending migration has a lower version than one already applied.
    #[error(
        "migration {version} of module {module:?} is pending but version {applied} is already applied"
    )]
    MigrationOutOfOrder {
        /// The module.
        module: String,
        /// The pending version.
        version: i64,
        /// The highest applied version.
        applied: i64,
    },

    /// A migration's SQL failed. Its transaction was rolled back.
    #[error("migration {version} of module {module:?} failed: {source}")]
    MigrationFailed {
        /// The module.
        module: String,
        /// The migration version.
        version: i64,
        /// The database error.
        #[source]
        source: sqlx::Error,
    },

    /// A dispatcher setting is out of range.
    #[error("invalid dispatcher config: {0}")]
    InvalidConfig(&'static str),

    /// An event payload did not match its topic.
    #[error("event has topic {actual:?}, expected {expected:?}")]
    TopicMismatch {
        /// The topic the caller asked for.
        expected: &'static str,
        /// The topic stored with the event.
        actual: String,
    },

    /// An event could not be turned into JSON or back.
    #[error("event payload: {0}")]
    Payload(#[from] serde_json::Error),

    /// Any other database error.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
}

/// What a log line may say about a database error: its kind, and for an
/// error the server returned, its SQLSTATE and the constraint it names.
///
/// A database message can quote the values of a statement, such as an
/// account id or a handle, and logs outlive an account deletion. So the
/// text never includes the message, the detail or the values.
pub fn loggable_database_error(error: &sqlx::Error) -> String {
    match error {
        sqlx::Error::Database(err) => {
            let code = err
                .code()
                .map_or_else(|| "none".into(), |code| code.into_owned());
            match err.constraint() {
                Some(constraint) => {
                    format!("database error, SQLSTATE {code}, constraint {constraint}")
                }
                None => format!("database error, SQLSTATE {code}"),
            }
        }
        sqlx::Error::PoolTimedOut => "timed out waiting for a database connection".to_owned(),
        sqlx::Error::PoolClosed => "the database pool is closed".to_owned(),
        sqlx::Error::Io(err) => format!("database connection error ({:?})", err.kind()),
        sqlx::Error::Tls(_) => "database TLS error".to_owned(),
        sqlx::Error::Protocol(_) => "database protocol error".to_owned(),
        sqlx::Error::RowNotFound => "no row".to_owned(),
        sqlx::Error::ColumnDecode { index, .. } => format!("cannot decode column {index}"),
        _ => "other database client error".to_owned(),
    }
}

/// What a log line may say about an [`Error`]: a database error as
/// [`loggable_database_error`] gives it, a failed migration by its module
/// and version with its database error given that way, and an event
/// payload error without the payload. The other errors name only modules,
/// handlers, topics, versions and settings, and keep their own text.
pub fn loggable_error(error: &Error) -> String {
    match error {
        Error::Database(err) => loggable_database_error(err),
        Error::MigrationFailed {
            module,
            version,
            source,
        } => format!(
            "migration {version} of module {module:?} failed: {}",
            loggable_database_error(source)
        ),
        Error::Payload(_) => "event payload error".to_owned(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loggable_error_quotes_no_database_message() {
        let error = Error::Database(sqlx::Error::Protocol("value 00112233 is wrong".to_owned()));
        assert_eq!(loggable_error(&error), "database protocol error");
        let failed = Error::MigrationFailed {
            module: "posts".to_owned(),
            version: 2,
            source: sqlx::Error::Protocol("value 00112233 is wrong".to_owned()),
        };
        assert_eq!(
            loggable_error(&failed),
            "migration 2 of module \"posts\" failed: database protocol error"
        );
        let payload = serde_json::from_str::<u8>("\"00112233\"").map(|_| ());
        if let Err(err) = payload {
            assert_eq!(loggable_error(&Error::Payload(err)), "event payload error");
        }
    }

    #[test]
    fn a_loggable_database_error_quotes_no_message() {
        let error = sqlx::Error::Protocol("value 00112233 is wrong".to_owned());
        let text = loggable_database_error(&error);
        assert!(!text.contains("00112233"), "{text}");
        assert_eq!(
            loggable_database_error(&sqlx::Error::PoolTimedOut),
            "timed out waiting for a database connection"
        );
    }
}
