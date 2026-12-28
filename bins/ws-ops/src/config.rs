//! The settings of `ws-ops`, read once at start. The README lists them
//! with their defaults.

use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;

use axum::http::{HeaderValue, Uri};
use ws_app::config::{CommonConfig, ConfigError, Vars};
use ws_hetzner::Token;
use ws_protocol::KeyId;
use ws_protocol::identity::Audience;
use zeroize::Zeroize;

const ADDR: &str = "WS_OPS_ADDR";
const TOKEN_FILE: &str = "WS_OPS_HETZNER_TOKEN_FILE";
const ADMIN_ORIGIN: &str = "WS_OPS_ADMIN_ORIGIN";
const ROOT_KEY_FILE: &str = "WS_HUB_ROOT_KEY_FILE";
const ACTIONS: &str = "WS_OPS_ACTIONS";

/// The longest token file read. A Hetzner Cloud token is 64 characters.
const MAX_TOKEN_FILE: u64 = 1024;

/// Whether the service acts on servers, or only shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actions {
    /// It shows them, and refuses each action before it does anything for it.
    Off,
    /// It reboots a declared server when an operator asks.
    On,
}

/// The settings.
#[derive(Debug)]
pub struct Config {
    /// The database and logging settings the hub reads too.
    pub common: CommonConfig,
    /// `WS_OPS_ADDR`: the address to listen on.
    pub addr: SocketAddr,
    /// The audience staff requests name: the key id of the hub root key in
    /// `WS_HUB_ROOT_KEY_FILE`, the hub's own.
    pub audience: Audience,
    /// The provider's token, from the file `WS_OPS_HETZNER_TOKEN_FILE`
    /// names.
    pub token: Token,
    /// `WS_OPS_ADMIN_ORIGIN`: the one origin whose pages may call the
    /// service, or `None`, and then no page may.
    pub admin_origin: Option<HeaderValue>,
    /// `WS_OPS_ACTIONS`: whether the service acts on servers.
    pub actions: Actions,
}

impl Config {
    /// Default for `WS_OPS_ADDR`: loopback, so the service faces no
    /// network until a deployment puts a proxy in front of it.
    pub const DEFAULT_ADDR: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8090);

    /// Reads every setting through `vars`.
    ///
    /// # Errors
    ///
    /// The first setting that is missing or wrong. No error holds a word
    /// of the token file.
    pub fn from_vars(vars: &Vars<'_>) -> Result<Self, ConfigError> {
        Ok(Self {
            common: CommonConfig::from_vars(vars)?,
            addr: vars.parse(ADDR, Self::DEFAULT_ADDR, |value| {
                value
                    .parse()
                    .map_err(|_| "is not a socket address such as 127.0.0.1:8090".to_owned())
            })?,
            audience: audience(vars)?,
            token: token(vars)?,
            admin_origin: vars.parse(ADMIN_ORIGIN, None, |value| origin(value).map(Some))?,
            actions: vars.parse(ACTIONS, Actions::Off, actions)?,
        })
    }
}

fn error(var: &'static str, reason: impl Into<String>) -> ConfigError {
    ConfigError {
        var,
        reason: reason.into(),
    }
}

fn audience(vars: &Vars<'_>) -> Result<Audience, ConfigError> {
    let path = vars.get(ROOT_KEY_FILE).ok_or_else(|| {
        error(
            ROOT_KEY_FILE,
            "is not set. Set it to the path of the hub root public key, the hub's own file",
        )
    })?;
    let key = ws_directory::read_root_key(Path::new(&path))
        .map_err(|err| error(ROOT_KEY_FILE, err.to_string()))?;
    Ok(Audience::from_bytes(*KeyId::of(&key).as_bytes()))
}

/// The token from its file, with every carriage return and line feed at
/// its end dropped and nothing else trimmed. A space or a tab left in it
/// can only be a mistake, and stops the start. The file's content never
/// reaches an error.
fn token(vars: &Vars<'_>) -> Result<Token, ConfigError> {
    let path = vars.get(TOKEN_FILE).ok_or_else(|| {
        error(
            TOKEN_FILE,
            "is not set. Set it to the path of a file that holds the API token of the \
             Hetzner Cloud project, and nothing else",
        )
    })?;
    let mut text = String::new();
    let read = std::fs::File::open(&path)
        .and_then(|file| {
            file.take(MAX_TOKEN_FILE.saturating_add(1))
                .read_to_string(&mut text)
        })
        .map_err(|err| error(TOKEN_FILE, format!("cannot read {path}: {err}")));
    let token = read.and_then(|len| {
        let fits = u64::try_from(len).is_ok_and(|len| len <= MAX_TOKEN_FILE);
        let trimmed = text.trim_end_matches(['\r', '\n']);
        let token = Token::new(trimmed)
            .ok()
            .filter(|_| fits && !trimmed.contains([' ', '\t']));
        token.ok_or_else(|| {
            error(
                TOKEN_FILE,
                format!(
                    "{path} holds no token: it is empty, longer than {MAX_TOKEN_FILE} bytes, \
                     or holds a space, a tab or a character an HTTP header cannot carry"
                ),
            )
        })
    });
    text.zeroize();
    token
}

fn actions(value: &str) -> Result<Actions, String> {
    match value {
        "on" => Ok(Actions::On),
        "off" => Ok(Actions::Off),
        _ => Err("is neither on nor off".to_owned()),
    }
}

/// An origin such as `https://admin.example.org`: a scheme, a host and a
/// port if not the default, and nothing else.
fn origin(value: &str) -> Result<HeaderValue, String> {
    let refused = || "is not an origin such as https://admin.example.org".to_owned();
    let uri: Uri = value.parse().map_err(|_| refused())?;
    let plain = matches!(uri.scheme_str(), Some("https" | "http"))
        && uri.authority().is_some_and(|a| !a.as_str().contains('@'))
        && uri.path_and_query().is_none_or(|p| p.as_str() == "/")
        && !value.ends_with('/');
    if !plain {
        return Err(refused());
    }
    HeaderValue::from_str(value).map_err(|_| refused())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_file_that_holds_no_token_stops_the_start_without_its_content() {
        let dir = std::env::temp_dir().join(format!("ws-ops-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|err| panic!("{err}"));
        for (label, content, expected) in [
            (
                "a line break inside",
                "secret-one\nsecret-two\n",
                "holds no token",
            ),
            ("empty", "\n", "holds no token"),
            ("too long", &"x".repeat(2000), "holds no token"),
            ("a control character", "secret-\u{0}", "holds no token"),
            ("a space at the end", "secret-token \n", "holds no token"),
        ] {
            let path = dir.join(label.replace(' ', "-"));
            std::fs::write(&path, content).unwrap_or_else(|err| panic!("{err}"));
            let file = path.display().to_string();
            let vars = Vars::new(|name| (name == TOKEN_FILE).then(|| file.clone()));
            let message = token(&vars).map(|_| ()).unwrap_err().to_string();
            assert!(message.contains(expected), "{label}: {message}");
            assert!(
                !message.contains("secret") && !message.contains("xxx"),
                "{label}: {message}"
            );
        }
        let missing = Vars::new(|_| None);
        assert!(
            token(&missing)
                .map(|_| ())
                .unwrap_err()
                .to_string()
                .starts_with("WS_OPS_HETZNER_TOKEN_FILE: is not set")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_admin_origin_is_a_bare_origin() {
        for (value, ok) in [
            ("https://admin.example.org", true),
            ("http://127.0.0.1:8081", true),
            ("https://admin.example.org/", false),
            ("https://admin.example.org/path", false),
            ("https://user@admin.example.org", false),
            ("admin.example.org", false),
            ("ftp://admin.example.org", false),
        ] {
            assert_eq!(origin(value).is_ok(), ok, "{value}");
        }
    }
}
