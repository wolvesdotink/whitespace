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
