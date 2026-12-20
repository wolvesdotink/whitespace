//! Configuration from environment variables.
//!
//! Each binary describes its settings as one typed struct and reads it with
//! [`Vars`]. Parsing checks every value up front, so a process with a bad
//! setting stops at startup with a message that names the variable and says
//! what it accepts. An unset or empty variable takes its default.
//!
//! The settings both processes share are in [`CommonConfig`]:
//!
//! | Variable | Default | Meaning |
//! |---|---|---|
//! | `DATABASE_URL` | required | Postgres URL |
//! | `WS_DATABASE_POOL_SIZE` | 10 | Maximum pool connections, 1 to 1000 |
//! | `WS_LOG_FORMAT` | `text` | `text` or `json` |
//! | `RUST_LOG` | `info` | Log filter in `tracing-subscriber` syntax |
//!
//! The worker reads the settings of the comment reviewer with
//! [`comment_reviewer`].

use std::fmt;
use std::ops::RangeInclusive;
use std::str::FromStr;

use sqlx::postgres::PgConnectOptions;
use tracing_subscriber::EnvFilter;
use ws_reviewer_http::{HttpReviewer, InvalidSetting};

/// A configuration value that is missing or invalid.
///
/// The message names the variable. It quotes the rejected value, except for
/// secrets such as `DATABASE_URL`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{var}: {reason}")]
pub struct ConfigError {
    /// The environment variable.
    pub var: &'static str,
    /// What is wrong and what the variable accepts.
    pub reason: String,
}

impl ConfigError {
    fn new(var: &'static str, reason: impl Into<String>) -> Self {
        Self {
            var,
            reason: reason.into(),
        }
    }
}

/// A source of configuration variables.
///
/// [`Vars::from_process`] reads the process environment. Tests pass their
/// own lookup to [`Vars::new`], so they never change the environment of the
/// test process.
pub struct Vars<'a> {
    lookup: Lookup<'a>,
}

type Lookup<'a> = Box<dyn Fn(&str) -> Option<String> + 'a>;

impl<'a> Vars<'a> {
    /// Reads variables through `lookup`.
    pub fn new(lookup: impl Fn(&str) -> Option<String> + 'a) -> Self {
        Self {
            lookup: Box::new(lookup),
        }
    }

    /// Reads variables from the process environment. A value that is not
    /// valid Unicode is read lossily and then fails validation. A valid
    /// value is returned in the buffer it was read into, so this function
    /// leaves no second copy of a secret behind.
    pub fn from_process() -> Vars<'static> {
        Vars::new(|name| {
            std::env::var_os(name).map(|value| {
                value
                    .into_string()
                    .unwrap_or_else(|value| value.to_string_lossy().into_owned())
            })
        })
    }

    /// The value of `name`, or `None` if it is unset or empty.
    pub fn get(&self, name: &str) -> Option<String> {
        (self.lookup)(name).filter(|value| !value.is_empty())
    }

    /// Parses `name` with `parse`, or returns `default` if it is unset.
    ///
    /// The error from `parse` becomes the reason, after the quoted value.
    pub fn parse<T>(
        &self,
        name: &'static str,
        default: T,
        parse: impl FnOnce(&str) -> Result<T, String>,
    ) -> Result<T, ConfigError> {
        match self.get(name) {
            None => Ok(default),
            Some(value) => parse(&value)
                .map_err(|reason| ConfigError::new(name, format!("{value:?} {reason}"))),
        }
    }

    /// Reads `name` as a whole number in `range`, or returns `default` if it
    /// is unset.
    pub fn integer<T>(
        &self,
        name: &'static str,
        default: T,
        range: RangeInclusive<T>,
    ) -> Result<T, ConfigError>
    where
        T: FromStr + PartialOrd + fmt::Display,
    {
        self.parse(name, default, |value| {
            value
                .parse::<T>()
                .ok()
                .filter(|n| range.contains(n))
                .ok_or_else(|| {
                    format!(
                        "is not a whole number from {} to {}",
                        range.start(),
                        range.end()
                    )
                })
        })
    }
}

/// How log lines are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogFormat {
    /// Human-readable lines, for development.
    #[default]
    Text,
    /// One JSON object per line, for log collectors.
    Json,
}

impl FromStr for LogFormat {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "text" => Ok(Self::Text),
            "json" => Ok(Self::Json),
            _ => Err("is not a log format, use \"text\" or \"json\"".to_owned()),
        }
    }
}

/// A validated Postgres URL.
///
/// The URL usually holds a password, so neither `Debug` nor any error from
/// this module ever shows it.
#[derive(Clone)]
pub struct DatabaseUrl(PgConnectOptions);

impl DatabaseUrl {
    /// Checks that `url` is a Postgres URL: `postgres://` or
    /// `postgresql://` followed by what libpq accepts.
    pub fn parse(url: &str) -> Result<Self, ConfigError> {
        let invalid = || ConfigError::new(DATABASE_URL, "is not a valid Postgres URL");
        // sqlx ignores the scheme, so a URL meant for another database
        // would otherwise pass.
        if !(url.starts_with("postgres://") || url.starts_with("postgresql://")) {
            return Err(invalid());
        }
        // sqlx's parse error can quote the URL, so it is not passed on.
        PgConnectOptions::from_str(url)
            .map(Self)
            .map_err(|_| invalid())
    }

    /// The connection options the URL describes.
    ///
    /// Crate-private because the `Debug` output of the options shows the
    /// password. Other crates connect through [`crate::connect`].
    pub(crate) fn connect_options(&self) -> PgConnectOptions {
        self.0.clone()
    }
}

impl fmt::Debug for DatabaseUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DatabaseUrl(<redacted>)")
    }
}

const DATABASE_URL: &str = "DATABASE_URL";

/// The settings the API server and the worker share.
#[derive(Debug, Clone)]
pub struct CommonConfig {
    /// `DATABASE_URL`. Required.
    pub database_url: DatabaseUrl,
    /// `WS_DATABASE_POOL_SIZE`: maximum pool connections, 1 to 1000.
    pub pool_size: u32,
    /// `WS_LOG_FORMAT`: `text` or `json`.
    pub log_format: LogFormat,
    /// `RUST_LOG`: the log filter, checked to be valid.
    pub log_filter: String,
}

impl CommonConfig {
    /// Default for `WS_DATABASE_POOL_SIZE`.
    pub const DEFAULT_POOL_SIZE: u32 = 10;
    /// Default for `RUST_LOG`.
    pub const DEFAULT_LOG_FILTER: &str = "info";

    /// Reads and checks the shared settings.
    pub fn from_vars(vars: &Vars<'_>) -> Result<Self, ConfigError> {
        let database_url = vars
            .get(DATABASE_URL)
            .ok_or_else(|| ConfigError::new(DATABASE_URL, "is not set"))?;
        Ok(Self {
            database_url: DatabaseUrl::parse(&database_url)?,
            pool_size: vars.integer("WS_DATABASE_POOL_SIZE", Self::DEFAULT_POOL_SIZE, 1..=1000)?,
            log_format: vars.parse("WS_LOG_FORMAT", LogFormat::default(), str::parse)?,
            log_filter: vars.parse("RUST_LOG", Self::DEFAULT_LOG_FILTER.to_owned(), |value| {
                match EnvFilter::try_new(value) {
                    Ok(_) => Ok(value.to_owned()),
                    Err(err) => Err(format!("is not a valid log filter: {err}")),
                }
            })?,
        })
    }
}

const REVIEWER_URL: &str = "WS_REVIEWER_URL";
const REVIEWER_MODEL: &str = "WS_REVIEWER_MODEL";
const REVIEWER_TOKEN: &str = "WS_REVIEWER_TOKEN";

/// The comment reviewer that `WS_REVIEWER_URL`, `WS_REVIEWER_MODEL` and
/// `WS_REVIEWER_TOKEN` name, or `None` without `WS_REVIEWER_URL`, so that
/// comments wait. The other two are read only with it.
///
/// # Errors
///
/// If the URL is not a plain `http` URL with a host, the model is not
/// set, or the token cannot go in a header. No error quotes the URL, which
/// may hold a password, or the token.
pub fn comment_reviewer(vars: &Vars<'_>) -> Result<Option<HttpReviewer>, ConfigError> {
    let Some(base) = vars.get(REVIEWER_URL) else {
        return Ok(None);
    };
    let model = vars
        .get(REVIEWER_MODEL)
        .ok_or_else(|| ConfigError::new(REVIEWER_MODEL, "is not set, and the reviewer needs it"))?;
    let token = vars.get(REVIEWER_TOKEN);
    HttpReviewer::new(&base, &model, token.as_deref())
        .map(Some)
        .map_err(|err| {
            let var = match err {
                InvalidSetting::Base => REVIEWER_URL,
                InvalidSetting::Token => REVIEWER_TOKEN,
            };
            ConfigError::new(var, err.to_string())
        })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    // Written in pieces so the secret scanner in CI does not take this made-up
    // URL for a credential.
    const URL: &str = concat!("postgres://app:", "hunter2", "@db.internal:5432/whitespace");

    fn vars(pairs: &[(&str, &str)]) -> Vars<'static> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Vars::new(move |name| map.get(name).cloned())
    }

    fn error(pairs: &[(&str, &str)]) -> ConfigError {
        match CommonConfig::from_vars(&vars(pairs)) {
            Ok(config) => panic!("expected an error, got {config:?}"),
            Err(err) => err,
        }
    }

    #[test]
    fn defaults() -> Result<(), ConfigError> {
        let config = CommonConfig::from_vars(&vars(&[("DATABASE_URL", URL)]))?;
        assert_eq!(config.pool_size, 10);
        assert_eq!(config.log_format, LogFormat::Text);
        assert_eq!(config.log_filter, "info");
        let options = config.database_url.connect_options();
        assert_eq!(options.get_host(), "db.internal");
        assert_eq!(options.get_database(), Some("whitespace"));
        Ok(())
    }

    #[test]
    fn empty_values_count_as_unset() -> Result<(), ConfigError> {
        let config = CommonConfig::from_vars(&vars(&[
            ("DATABASE_URL", URL),
            ("WS_DATABASE_POOL_SIZE", ""),
            ("WS_LOG_FORMAT", ""),
        ]))?;
        assert_eq!(config.pool_size, 10);
        assert_eq!(config.log_format, LogFormat::Text);
        assert_eq!(
            error(&[("DATABASE_URL", "")]).to_string(),
            "DATABASE_URL: is not set"
        );
        Ok(())
    }

    #[test]
    fn reads_every_setting() -> Result<(), ConfigError> {
        let config = CommonConfig::from_vars(&vars(&[
            ("DATABASE_URL", URL),
            ("WS_DATABASE_POOL_SIZE", "1000"),
            ("WS_LOG_FORMAT", "json"),
            ("RUST_LOG", "warn,ws_api=debug"),
        ]))?;
        assert_eq!(config.pool_size, 1000);
        assert_eq!(config.log_format, LogFormat::Json);
        assert_eq!(config.log_filter, "warn,ws_api=debug");
        Ok(())
    }

    #[test]
    fn rejects_invalid_values_with_a_useful_message() {
        let cases = [
            (
                "DATABASE_URL",
                "not a url",
                "DATABASE_URL: is not a valid Postgres URL",
            ),
            (
                "DATABASE_URL",
                "mysql://db/whitespace",
                "DATABASE_URL: is not a valid Postgres URL",
            ),
            (
                "WS_DATABASE_POOL_SIZE",
                "0",
                "WS_DATABASE_POOL_SIZE: \"0\" is not a whole number from 1 to 1000",
            ),
            (
                "WS_DATABASE_POOL_SIZE",
                "1001",
                "WS_DATABASE_POOL_SIZE: \"1001\" is not a whole number from 1 to 1000",
            ),
            (
                "WS_DATABASE_POOL_SIZE",
                "ten",
                "WS_DATABASE_POOL_SIZE: \"ten\" is not a whole number from 1 to 1000",
            ),
            (
                "WS_LOG_FORMAT",
                "yaml",
                "WS_LOG_FORMAT: \"yaml\" is not a log format, use \"text\" or \"json\"",
            ),
        ];
        for (var, value, message) in cases {
            let mut pairs = vec![("DATABASE_URL", URL)];
            pairs.retain(|(k, _)| *k != var);
            pairs.push((var, value));
            let err = error(&pairs);
            assert_eq!(err.var, var);
            assert_eq!(err.to_string(), message);
        }

        let err = error(&[("DATABASE_URL", URL), ("RUST_LOG", "ws_api=loud")]);
        assert_eq!(err.var, "RUST_LOG");
        assert!(
            err.to_string()
                .starts_with("RUST_LOG: \"ws_api=loud\" is not a valid log filter"),
            "{err}"
        );
    }

    #[test]
    fn reads_the_comment_reviewer_and_refuses_what_it_cannot_use() {
        let token = "t0ken-of-the-model-server";
        let url = "http://127.0.0.1:8000";
        let reviewer = |pairs: &[(&str, &str)]| comment_reviewer(&vars(pairs));
        assert!(matches!(reviewer(&[]), Ok(None)));
        assert!(matches!(reviewer(&[(REVIEWER_MODEL, "m")]), Ok(None)));
        assert!(matches!(
            reviewer(&[
                (REVIEWER_URL, url),
                (REVIEWER_MODEL, "m"),
                (REVIEWER_TOKEN, token),
            ]),
            Ok(Some(_))
        ));

        let with_password = concat!("http://app:", "hunter2", "@model.internal");
        let bad_token = "t0ken\nwith a line break";
        let cases = [
            (vec![(REVIEWER_URL, url)], REVIEWER_MODEL),
            (vec![(REVIEWER_URL, "https://model.internal")], REVIEWER_URL),
            (vec![(REVIEWER_URL, "model.internal:8000")], REVIEWER_URL),
            (vec![(REVIEWER_URL, with_password)], REVIEWER_URL),
            (
                vec![(REVIEWER_URL, "http://model.internal:99999")],
                REVIEWER_URL,
            ),
            (
                vec![(REVIEWER_URL, "http://model.internal/#part")],
                REVIEWER_URL,
            ),
            (
                vec![(REVIEWER_URL, "http://model.internal/?key=1")],
                REVIEWER_URL,
            ),
            (
                vec![(REVIEWER_URL, url), (REVIEWER_TOKEN, bad_token)],
                REVIEWER_TOKEN,
            ),
        ];
        for (mut pairs, var) in cases {
            if var != REVIEWER_MODEL {
                pairs.push((REVIEWER_MODEL, "m"));
            }
            let err = match reviewer(&pairs) {
                Ok(read) => panic!("{pairs:?}: expected an error, got {read:?}"),
                Err(err) => err,
            };
            assert_eq!(err.var, var, "{pairs:?}");
            let shown = format!("{err} {err:?}");
            assert!(
                !shown.contains("hunter2") && !shown.contains("t0ken"),
                "{shown}"
            );
        }
    }

    /// The root README lists the worker's own settings in the settings
    /// table, with `ws-worker` in the column "Used by".
    #[test]
    fn the_readme_lists_every_setting_of_the_reviewer_and_no_other() {
        const README: &str = include_str!("../../../README.md");
        let mut documented: Vec<&str> = README
            .lines()
            .filter_map(|line| {
                let cells: Vec<&str> = line.split('|').map(str::trim).collect();
                (cells.get(3) == Some(&"ws-worker"))
                    .then(|| cells.get(1)?.strip_prefix('`')?.strip_suffix('`'))?
            })
            .collect();
        documented.sort_unstable();
        let asked = std::cell::RefCell::new(Vec::new());
        let all = |name: &str| {
            asked.borrow_mut().push(name.to_owned());
            Some(
                if name == REVIEWER_URL {
                    "http://127.0.0.1:8000"
                } else {
                    "x"
                }
                .to_owned(),
            )
        };
        assert!(matches!(comment_reviewer(&Vars::new(all)), Ok(Some(_))));
        let mut asked = asked.into_inner();
        asked.sort_unstable();
        assert_eq!(documented, asked);
    }

    #[test]
    fn requires_a_database_url() {
        assert_eq!(error(&[]).to_string(), "DATABASE_URL: is not set");
    }

    #[test]
    fn never_shows_the_database_url() {
        let invalid = concat!("postgres://app:", "hunter2", "@db:notaport/whitespace");
        let err = error(&[("DATABASE_URL", invalid)]);
        assert!(!format!("{err} {err:?}").contains("hunter2"), "{err:?}");

        let config = CommonConfig::from_vars(&vars(&[("DATABASE_URL", URL)]))
            .unwrap_or_else(|err| panic!("{err}"));
        let debug = format!("{config:?} {:?}", config.database_url);
        assert!(!debug.contains("hunter2"), "{debug}");
        assert!(!debug.contains("db.internal"), "{debug}");
        assert!(debug.contains("<redacted>"), "{debug}");
    }
}
