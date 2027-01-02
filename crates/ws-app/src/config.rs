//! Configuration from environment variables.
//!
//! The types and the shared settings live in [`ws_process::config`] and are
//! re-exported here, so every binary reaches them through the same path.
//! This module adds the settings of the comment reviewer, of the hub's
//! emails and of the time a reporter's contact data stays, which only the
//! worker reads, and those of the push senders, which both processes read.

pub use ws_process::config::*;

use std::num::NonZeroU32;

use ws_core::{AppState, MAX_REVIEWS_AT_ONCE};
pub use ws_fetch::Egress;
use ws_identity::{AppUrl, EmailKey, MailsPerDay};
use ws_mail::Smtp;
pub use ws_moderation::ContactRetention;
use ws_phone_push::{ApplePush, GooglePush};
use ws_reviewer_http::{HttpReviewer, InvalidSetting};
use ws_web_push::WebPush;
use zeroize::Zeroizing;

const REVIEWER_URL: &str = "WS_REVIEWER_URL";
const REVIEWER_MODEL: &str = "WS_REVIEWER_MODEL";
const REVIEWER_TOKEN: &str = "WS_REVIEWER_TOKEN";
const REVIEWER_CONCURRENCY: &str = "WS_REVIEWER_CONCURRENCY";
const REPORTER_CONTACT_DAYS: &str = "WS_REPORTER_CONTACT_DAYS";
const EMAIL_KEY: &str = "WS_HUB_EMAIL_KEY";
const MAIL_PER_DAY: &str = "WS_MAIL_PER_DAY";
const MAIL_APP_URL: &str = "WS_MAIL_APP_URL";
const WEB_PUSH_KEY: &str = "WS_WEB_PUSH_KEY";
const WEB_PUSH_CONTACT: &str = "WS_WEB_PUSH_CONTACT";

/// The comment reviewer that `WS_REVIEWER_URL`, `WS_REVIEWER_MODEL` and
/// `WS_REVIEWER_TOKEN` name, asked for `WS_REVIEWER_CONCURRENCY` reviews
/// at once, or `None` without `WS_REVIEWER_URL`, so that comments wait. The
/// others are read only with it.
///
/// # Errors
///
/// If the URL is not a plain `http` URL with a host, the model is not
/// set, the token cannot go in a header, or the concurrency is not 1 to
/// [`MAX_REVIEWS_AT_ONCE`]. No error quotes the URL, which may hold a
/// password, or the token.
pub fn comment_reviewer(vars: &Vars<'_>) -> Result<Option<HttpReviewer>, ConfigError> {
    let Some(base) = vars.get(REVIEWER_URL) else {
        return Ok(None);
    };
    let model = vars.get(REVIEWER_MODEL).ok_or_else(|| ConfigError {
        var: REVIEWER_MODEL,
        reason: "is not set, and the reviewer needs it".to_owned(),
    })?;
    let token = vars.get(REVIEWER_TOKEN);
    let at_once = vars.integer(
        REVIEWER_CONCURRENCY,
        MAX_REVIEWS_AT_ONCE,
        1..=MAX_REVIEWS_AT_ONCE,
    )?;
    HttpReviewer::new(&base, &model, token.as_deref())
        .map(|reviewer| Some(reviewer.with_at_once(at_once)))
        .map_err(|err| {
            let var = match err {
                InvalidSetting::Base => REVIEWER_URL,
                InvalidSetting::Token => REVIEWER_TOKEN,
            };
            ConfigError {
                var,
                reason: err.to_string(),
            }
        })
}

/// How long a reporter's name and email address stay after the last decision,
/// from `WS_REPORTER_CONTACT_DAYS`.
///
/// # Errors
///
/// If it is not a number of days within the limits of [`ContactRetention`].
pub fn contact_retention(vars: &Vars<'_>) -> Result<ContactRetention, ConfigError> {
    let limits = ContactRetention::MIN_DAYS..=ContactRetention::MAX_DAYS;
    let days = vars.integer(REPORTER_CONTACT_DAYS, ContactRetention::MIN_DAYS, limits)?;
    Ok(ContactRetention::from_days(days).unwrap_or_default())
}

/// `WS_FETCH_SOCKET`: the socket of the process that fetches from the
/// addresses strangers name (`ws-fetch`), or this process itself without it.
pub fn egress(vars: &Vars<'_>) -> Egress {
    vars.get("WS_FETCH_SOCKET")
        .map_or(Egress::Own, |path| Egress::Process(path.into()))
}

/// The senders of pushes this hub has settings for, each on its own. The
/// worker sends with them. The API server checks addresses with them, and
/// refuses a device of a kind without one.
#[derive(Debug)]
pub struct PushSenders {
    web: Option<WebPush>,
    distributors: Option<WebPush>,
    apple: Option<ApplePush>,
    google: Option<GooglePush>,
}

impl PushSenders {
    /// Reads the settings of every sender.
    ///
    /// # Errors
    ///
    /// If a sender has only a part of its settings, or one it cannot use.
    /// No error quotes a value.
    pub fn from_vars(vars: &Vars<'_>) -> Result<Self, ConfigError> {
        let refused = |err: ws_phone_push::InvalidSetting| ConfigError {
            var: err.var,
            reason: err.reason.to_owned(),
        };
        let apple = ApplePush::from_vars(|var| vars.get(var)).map_err(refused)?;
        let google = GooglePush::from_vars(|var| vars.get(var)).map_err(refused)?;
        let (web, distributors) = web_push(vars)?.unzip();
        Ok(Self {
            web,
            distributors,
            apple,
            google,
        })
    }

    /// Adds the senders to `state`, and logs which there are.
    pub fn install(self, mut state: AppState) -> AppState {
        tracing::info!(
            browsers_and_distributors = self.web.is_some(),
            iphones = self.apple.is_some(),
            androids = self.google.is_some(),
            "which devices this hub can wake"
        );
        for sender in [self.web, self.distributors].into_iter().flatten() {
            state = state.with_push_provider(sender);
        }
        if let Some(apple) = self.apple {
            state = state.with_push_provider(apple);
        }
        if let Some(google) = self.google {
            state = state.with_push_provider(google);
        }
        state
    }
}

/// What the hub needs to write emails. Only the worker does.
#[derive(Debug)]
pub struct Emails {
    /// Hands the mails to the provider.
    pub sender: Smtp,
    /// Opens the addresses.
    pub key: EmailKey,
    /// The most codes in a day.
    pub per_day: MailsPerDay,
    /// Where the page is that stops a way back.
    pub app: AppUrl,
}

/// The settings of the hub's emails, or `None` without any setting of the
/// provider.
///
/// # Errors
///
/// If only a part of them is there, or one cannot be used. No error quotes a
/// value.
pub fn emails(vars: &Vars<'_>) -> Result<Option<Emails>, ConfigError> {
    let sender = Smtp::from_vars(|var| vars.get(var)).map_err(|err| ConfigError {
        var: err.var,
        reason: err.reason.to_owned(),
    })?;
    let Some(sender) = sender else {
        let mut others = [MAIL_PER_DAY, MAIL_APP_URL].into_iter();
        return match others.find(|var| vars.get(var).is_some()) {
            None => Ok(None),
            Some(var) => Err(ConfigError {
                var,
                reason: "is set, and the provider's settings are not".to_owned(),
            }),
        };
    };
    let key = email_key(vars)?.ok_or_else(|| ConfigError {
        var: EMAIL_KEY,
        reason: "is not set, and the WS_MAIL_ settings are".to_owned(),
    })?;
    let app = vars.get(MAIL_APP_URL);
    let is_app = |url: &String| url.strip_prefix("https://").is_some_and(is_host);
    let app = app.filter(is_app).ok_or_else(|| ConfigError {
        var: MAIL_APP_URL,
        reason: "is not `https://` and a host, without a path or a slash at the end".to_owned(),
    })?;
    let MailsPerDay(default) = MailsPerDay::default();
    Ok(Some(Emails {
        sender,
        key,
        per_day: MailsPerDay(vars.integer(MAIL_PER_DAY, default, NonZeroU32::MIN..=A_MILLION)?),
        app: AppUrl(app),
    }))
}

/// The key of the email addresses, or `None` on a hub that takes none. The API
/// reads it alone, the worker with [`emails`].
///
/// # Errors
///
/// If it cannot be used. The error does not quote it.
pub fn email_key(vars: &Vars<'_>) -> Result<Option<EmailKey>, ConfigError> {
    let Some(key) = vars.get(EMAIL_KEY).map(Zeroizing::new) else {
        return Ok(None);
    };
    let key = ws_core::parse_hex(key.as_bytes())
        .map(Zeroizing::new)
        .ok_or_else(|| ConfigError {
            var: EMAIL_KEY,
            reason: "is not 64 lowercase hex digits".to_owned(),
        })?;
    Ok(Some(EmailKey::from_random_bytes(&key)))
}

/// Whether this is a host, perhaps with a port, and nothing after it.
pub(crate) fn is_host(text: &str) -> bool {
    let is_fine = |byte: u8| byte.is_ascii_alphanumeric() || b".-:".contains(&byte);
    !text.is_empty() && text.bytes().all(is_fine)
}

const A_MILLION: NonZeroU32 = NonZeroU32::MIN.saturating_add(999_999);

/// The senders of web pushes to browsers and to distributors, with the key
/// and the contact that `WS_WEB_PUSH_KEY` and `WS_WEB_PUSH_CONTACT` name, or
/// `None` without either. The second sends over [`egress`].
///
/// # Errors
///
/// If one is set without the other, the key is not 64 lowercase hex digits
/// of a private key of P-256, or the contact is not a `mailto:` or
/// `https://` address. No error quotes the key.
fn web_push(vars: &Vars<'_>) -> Result<Option<(WebPush, WebPush)>, ConfigError> {
    let refused = |var, reason: &str| ConfigError {
        var,
        reason: reason.to_owned(),
    };
    let key = vars.get(WEB_PUSH_KEY).map(Zeroizing::new);
    let (key, contact) = match (key, vars.get(WEB_PUSH_CONTACT)) {
        (None, None) => return Ok(None),
        (Some(key), Some(contact)) => (key, contact),
        (Some(_), None) => {
            let reason = "is not set, and the push services ask for it";
            return Err(refused(WEB_PUSH_CONTACT, reason));
        }
        (None, Some(_)) => {
            let reason = "is not set, and WS_WEB_PUSH_CONTACT is";
            return Err(refused(WEB_PUSH_KEY, reason));
        }
    };
    let key = ws_core::parse_hex(key.as_bytes())
        .map(Zeroizing::new)
        .ok_or_else(|| refused(WEB_PUSH_KEY, "is not 64 lowercase hex digits"))?;
    let senders = || {
        Ok((
            WebPush::new(&key, &contact)?,
            WebPush::for_distributors(&key, &contact, egress(vars))?,
        ))
    };
    senders().map(Some).map_err(|err| {
        let var = match err {
            ws_web_push::InvalidSetting::Key => WEB_PUSH_KEY,
            ws_web_push::InvalidSetting::Contact => WEB_PUSH_CONTACT,
        };
        refused(var, &err.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ws_core::CommentReviewer as _;

    /// A made-up key for these tests only.
    const EMAIL: &str = "e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3";

    fn vars(pairs: &[(&str, &str)]) -> Vars<'static> {
        let map: std::collections::HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Vars::new(move |name| map.get(name).cloned())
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
            (
                vec![(REVIEWER_URL, url), (REVIEWER_CONCURRENCY, "0")],
                REVIEWER_CONCURRENCY,
            ),
            (
                vec![(REVIEWER_URL, url), (REVIEWER_CONCURRENCY, "11")],
                REVIEWER_CONCURRENCY,
            ),
        ];
        for (at_once, expected) in [(None, 10), (Some("1"), 1), (Some("10"), 10)] {
            let mut pairs = vec![(REVIEWER_URL, url), (REVIEWER_MODEL, "m")];
            pairs.extend(at_once.map(|n| (REVIEWER_CONCURRENCY, n)));
            let read = reviewer(&pairs).unwrap().unwrap();
            assert_eq!(read.at_once(), expected, "{at_once:?}");
        }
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

    #[test]
    fn reads_web_push_and_refuses_a_part_of_it_or_a_bad_key() {
        let (key, zero) = ("07".repeat(32), "00".repeat(32));
        let (key, contact) = (Some(key.as_str()), Some("mailto:push@example.org"));
        let sender = |key: Option<&str>, contact: Option<&str>| {
            let named = [(WEB_PUSH_KEY, key), (WEB_PUSH_CONTACT, contact)];
            let set = named.into_iter().filter_map(|(name, v)| Some((name, v?)));
            web_push(&vars(&set.collect::<Vec<_>>()))
        };
        assert!(matches!(sender(None, None), Ok(None)));
        assert!(matches!(sender(key, contact), Ok(Some(_))));
        for (key, contact, var) in [
            (key, None, WEB_PUSH_CONTACT),
            (key, Some("me"), WEB_PUSH_CONTACT),
            (None, contact, WEB_PUSH_KEY),
            (Some("0707"), contact, WEB_PUSH_KEY),
            (Some(zero.as_str()), contact, WEB_PUSH_KEY),
        ] {
            let err = sender(key, contact).expect_err(var);
            assert_eq!(err.var, var);
            assert!(!err.to_string().contains("0707"), "{err}");
        }
    }

    #[test]
    fn contact_data_never_goes_while_a_complaint_must_be_possible() {
        let read = |days: &str| contact_retention(&vars(&[(REPORTER_CONTACT_DAYS, days)]));
        assert_eq!(
            contact_retention(&vars(&[])).ok(),
            ContactRetention::from_days(184)
        );
        assert_eq!(read("365").ok(), ContactRetention::from_days(365));
        for days in ["183", "0", "3651", "a year"] {
            assert!(read(days).is_err(), "{days}");
        }
    }

    #[test]
    fn emails_need_the_key_of_the_addresses() {
        let provider = [
            ("WS_MAIL_HOST", "mail.example.org"),
            ("WS_MAIL_USER", "hub"),
            ("WS_MAIL_PASSWORD", "x"),
            ("WS_MAIL_FROM", "hub@example.org"),
        ];
        let app = (MAIL_APP_URL, "https://app.example.org");
        let with = |more: &[(&str, &str)]| emails(&vars(&[&provider, more].concat()));
        let key_alone = vars(&[(EMAIL_KEY, EMAIL)]);
        assert!(matches!(emails(&key_alone), Ok(None)));
        assert!(matches!(email_key(&key_alone), Ok(Some(_))));
        for alone in [(MAIL_PER_DAY, "10"), app] {
            assert_eq!(emails(&vars(&[alone])).unwrap_err().var, alone.0);
        }
        let read = with(&[(EMAIL_KEY, EMAIL), app]).unwrap().unwrap();
        assert_eq!((read.per_day.0.get(), &*read.app.0), (1000, app.1));
        let short = &EMAIL[1..];
        for (more, var) in [
            (vec![], EMAIL_KEY),
            (vec![(EMAIL_KEY, short)], EMAIL_KEY),
            (vec![(EMAIL_KEY, EMAIL)], MAIL_APP_URL),
            (
                vec![(EMAIL_KEY, EMAIL), (MAIL_APP_URL, "http://app.example.org")],
                MAIL_APP_URL,
            ),
            (
                vec![
                    (EMAIL_KEY, EMAIL),
                    (MAIL_APP_URL, "https://app.example.org/"),
                ],
                MAIL_APP_URL,
            ),
            (
                vec![(EMAIL_KEY, EMAIL), app, (MAIL_PER_DAY, "0")],
                MAIL_PER_DAY,
            ),
        ] {
            let err = with(&more).unwrap_err();
            assert_eq!(err.var, var);
            assert!(!err.to_string().contains(short), "{err}");
        }
    }

    /// The root README lists the worker's own settings in the settings
    /// table, with `ws-worker` in the column "Used by".
    #[test]
    fn the_readme_lists_every_setting_of_the_worker_alone_and_no_other() {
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
                match name {
                    REVIEWER_URL => "http://127.0.0.1:8000",
                    REVIEWER_CONCURRENCY => "1",
                    REPORTER_CONTACT_DAYS => "365",
                    "WS_MAIL_PORT" => "587",
                    MAIL_PER_DAY => "1",
                    MAIL_APP_URL => "https://app.example.org",
                    EMAIL_KEY => EMAIL,
                    "WS_MAIL_FROM" => "hub@example.org",
                    _ => "x",
                }
                .to_owned(),
            )
        };
        let all = Vars::new(all);
        assert!(matches!(comment_reviewer(&all), Ok(Some(_))));
        assert!(contact_retention(&all).is_ok());
        assert!(matches!(emails(&all), Ok(Some(_))));
        drop(all);
        let mut asked = asked.into_inner();
        // The API reads it too.
        asked.retain(|name| name != EMAIL_KEY);
        asked.sort_unstable();
        assert_eq!(documented, asked);
    }
}
