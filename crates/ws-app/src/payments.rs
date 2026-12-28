//! The payment provider and the limits that the settings name.

use std::fmt;
use std::sync::Arc;

use tracing::{info, warn};
use ws_core::{AppState, ShareOffers};
use ws_payments::{GoalWordSources, PaymentService, SupportKind};
use ws_stripe::{Mode, SecretKey, SetupError, Stripe, WebhookSecret};
use zeroize::Zeroizing;

use crate::config::{ConfigError, Vars};
use crate::legal::{LEGAL_TEXTS_DIR, LegalDocument, LegalLanguage, LegalTexts};

const KEY: &str = "WS_STRIPE_KEY";
const WEBHOOK_SECRETS: &str = "WS_STRIPE_WEBHOOK_SECRETS";
const LIVE: &str = "WS_STRIPE_LIVE";
const APP_URL: &str = "WS_PAYMENTS_APP_URL";
const GIVER_CAP: &str = "WS_PAYMENTS_GIVER_CAP_CENTS";
const RECIPIENT_CAP: &str = "WS_PAYMENTS_RECIPIENT_CAP_CENTS";
const RESERVE: &str = "WS_PAYMENTS_RESERVE_CENTS";
const PAYOUT_FROM: &str = "WS_PAYMENTS_PAYOUT_FROM_CENTS";
const ALSO: &str = "WS_PAYMENTS_ALSO";

/// The most euro cents that a limit can be: a million euros.
const MOST: u32 = 100_000_000;

/// What this hub needs to take payments, or nothing on a hub that takes none.
pub struct Payments(Option<On>);

struct On {
    provider: Stripe,
    /// Whether one webhook secret is all there is.
    one_secret: bool,
    mode: Mode,
    /// The web app, to which the provider sends browsers back.
    app: String,
    limits: Limits,
    also: Vec<SupportKind>,
}

/// In euro cents, as [`PaymentService`] says.
struct Limits {
    giver_cap: u32,
    recipient_cap: u32,
    platform_reserve: u32,
    payout_from: u32,
}

impl Payments {
    /// Reads the settings. Without `WS_STRIPE_KEY` the hub takes no payments.
    /// With it, `texts` have to hold the terms for supporters: without them
    /// nobody could give, and the worker would charge no month of a support.
    ///
    /// # Errors
    ///
    /// If those terms are missing, if only a part of the settings is there, or one it cannot use, and if
    /// the key and `WS_STRIPE_LIVE` do not agree whether money moves. No error
    /// quotes a value of the provider's.
    pub fn from_vars(vars: &Vars<'_>, texts: Option<&LegalTexts>) -> Result<Self, ConfigError> {
        let limits = Limits {
            giver_cap: vars.integer(GIVER_CAP, 25_000, 200..=MOST)?,
            recipient_cap: vars.integer(RECIPIENT_CAP, 100_000, 200..=MOST)?,
            platform_reserve: vars.integer(RESERVE, 50_000, 0..=MOST)?,
            payout_from: vars.integer(PAYOUT_FROM, 2_500, 100..=MOST)?,
        };
        let also = also(vars)?;
        let wanted = match vars.get(LIVE).as_deref() {
            None | Some("off") => Mode::Test,
            Some("on") => Mode::Live,
            Some(_) => return Err(refused(LIVE, "is neither `on` nor `off`")),
        };
        let secrets = vars.get(WEBHOOK_SECRETS).map(Zeroizing::new);
        let app = vars.get(APP_URL);
        let Some(key) = vars.get(KEY).map(Zeroizing::new) else {
            let is_begun = secrets.is_some() || app.is_some() || wanted == Mode::Live;
            return if is_begun {
                Err(refused(
                    KEY,
                    "is not set, and other settings of payments are",
                ))
            } else {
                Ok(Self(None))
            };
        };
        let key = SecretKey::new(&key).map_err(|err| refused(KEY, &err.to_string()))?;
        let mode = key.mode();
        match (mode, wanted) {
            (Mode::Live, Mode::Test) => {
                let reason =
                    "is a live key, which moves real money, and WS_STRIPE_LIVE is not `on`";
                return Err(refused(KEY, reason));
            }
            (Mode::Test, Mode::Live) => {
                return Err(refused(KEY, "is a test key, and WS_STRIPE_LIVE is `on`"));
            }
            (Mode::Live, Mode::Live) | (Mode::Test, Mode::Test) => {}
        }
        let needs = |var| refused(var, "is not set, and payments need it");
        let secrets = secrets.ok_or_else(|| needs(WEBHOOK_SECRETS))?;
        let secrets = secrets.split(',').map(WebhookSecret::new);
        let secrets = secrets.collect::<Result<Vec<_>, SetupError>>();
        let secrets = secrets.map_err(|err| refused(WEBHOOK_SECRETS, &err.to_string()))?;
        let one_secret = secrets.len() == 1;
        let app = app.ok_or_else(|| needs(APP_URL))?;
        if !is_origin(&app, mode) {
            let reason = "is not `https://` and a host, without a path or a slash at the end";
            return Err(refused(APP_URL, reason));
        }
        let terms = |texts: &LegalTexts| {
            let found = texts.find(LegalDocument::Support, LegalLanguage::En);
            found.is_some()
        };
        if !texts.is_some_and(terms) {
            let reason = "has no support.en.md or support.de.md, and payments need one";
            return Err(refused(LEGAL_TEXTS_DIR, reason));
        }
        let provider = Stripe::new(key, secrets);
        let provider = provider.map_err(|err: SetupError| refused(KEY, &err.to_string()))?;
        Ok(Self(Some(On {
            provider,
            one_secret,
            mode,
            app,
            limits,
            also,
        })))
    }

    /// Whether there is a provider, so that the hub takes payments.
    pub fn is_on(&self) -> bool {
        self.0.is_some()
    }

    /// Adds the [`PaymentService`] to `state`, if there is a provider.
    pub fn install(self, state: AppState) -> AppState {
        let Some(On {
            provider,
            one_secret,
            mode,
            app,
            limits,
            also,
        }) = self.0
        else {
            return state;
        };
        match mode {
            Mode::Live => info!("this hub takes payments"),
            Mode::Test => warn!("this hub takes payments with a test key: no money moves"),
        }
        if one_secret {
            warn!(
                "{WEBHOOK_SECRETS} holds one secret, and Stripe signs with one for each of the \
                 two endpoints: the events of the other are refused"
            );
        }
        let service = PaymentService {
            provider: Arc::new(provider),
            rates: Arc::new(ws_costs::StoredRate),
            projects: Arc::new(ws_projects::MemberRecords),
            goal_words: goal_words(),
            onboarding_page: format!("{app}/from-provider/receiving"),
            support_page: format!("{app}/from-provider/support"),
            giver_cap: limits.giver_cap,
            recipient_cap: limits.recipient_cap,
            platform_reserve: limits.platform_reserve,
            payout_from: limits.payout_from,
            also,
        };
        let shares = ShareOffers(Arc::new(service.clone()));
        state.with_extension(shares).with_extension(service)
    }
}

impl fmt::Debug for Payments {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mode = self.0.as_ref().map(|on| on.mode);
        f.debug_tuple("Payments").field(&mode).finish()
    }
}

/// Who keeps the words of the goals of people, organisations and projects.
pub fn goal_words() -> GoalWordSources {
    GoalWordSources {
        people: Arc::new(ws_profiles::ProfileRecords::new(ws_moderation::Cases)),
        organisations: Arc::new(ws_organisations::GOALS),
        projects: Arc::new(ws_projects::GOALS),
    }
}

/// What the operator opened besides one gift to a person, by its names.
fn also(vars: &Vars<'_>) -> Result<Vec<SupportKind>, ConfigError> {
    let names = vars.get(ALSO).unwrap_or_default();
    let names = names.split(',').filter(|name| !name.is_empty());
    let kind = |name| {
        SupportKind::ALL
            .into_iter()
            .find(|kind| kind.name() == name)
    };
    let reason = "holds something else than `organisations`, `projects`, `monthly`, `goals`, \
                  `platform` and `supporters` with commas";
    names
        .map(|name| kind(name).ok_or_else(|| refused(ALSO, reason)))
        .collect()
}

fn refused(var: &'static str, reason: &str) -> ConfigError {
    ConfigError {
        var,
        reason: reason.to_owned(),
    }
}

/// Whether `url` is a scheme and a host, and nothing after it. A test may run
/// on this machine, where nothing has a certificate.
fn is_origin(url: &str, mode: Mode) -> bool {
    let local = (mode == Mode::Test).then(|| url.strip_prefix("http://"));
    let host = url.strip_prefix("https://").or(local.flatten());
    let is_fine = |byte: u8| byte.is_ascii_alphanumeric() || b".-:".contains(&byte);
    host.is_some_and(|host| !host.is_empty() && host.bytes().all(is_fine))
}

#[cfg(test)]
mod tests {
    use sqlx::PgPool;
    use sqlx::postgres::PgConnectOptions;

    use super::*;

    const APP: &str = "https://app.example.org";
    const TEST_KEY: &str = "sk_test_made_up";
    const LIVE_KEY: &str = "rk_live_made_up";
    const SECRETS: &str = "whsec_made_up,whsec_made_up_too";

    const TEXTS: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../apps/mobile/e2e/support/legal-texts"
    );

    /// Reads `set` beside a folder of texts, unless `set` names another.
    fn read(set: &[(&'static str, &str)]) -> Result<Payments, ConfigError> {
        let vars = Vars::new(|name| {
            let mut all = set.iter().chain([&(LEGAL_TEXTS_DIR, TEXTS)]);
            all.find(|(var, _)| *var == name)
                .map(|(_, value)| (*value).to_owned())
        });
        Payments::from_vars(&vars, LegalTexts::from_vars(&vars)?.as_ref())
    }

    #[tokio::test]
    async fn a_hub_takes_payments_only_with_a_key_and_all_it_needs() {
        let state = || AppState::new(PgPool::connect_lazy_with(PgConnectOptions::new()));
        let off = read(&[]).unwrap().install(state());
        assert!(off.extension::<PaymentService>().is_none());
        for (key, live) in [(TEST_KEY, "off"), (LIVE_KEY, "on")] {
            let all = [
                (KEY, key),
                (LIVE, live),
                (WEBHOOK_SECRETS, SECRETS),
                (APP_URL, APP),
                (GIVER_CAP, "300"),
                (ALSO, "platform,monthly"),
            ];
            let on = read(&all).unwrap().install(state());
            let service = on.extension::<PaymentService>().unwrap();
            assert_eq!(service.support_page, format!("{APP}/from-provider/support"));
            assert!(on.extension::<ShareOffers>().is_some());
            assert_eq!((service.giver_cap, service.payout_from), (300, 2_500));
            assert_eq!(service.also, [SupportKind::Platform, SupportKind::Monthly]);
        }
    }

    #[test]
    fn a_wrong_or_missing_setting_stops_the_start_and_is_not_shown() {
        let key = (KEY, TEST_KEY);
        let (secrets, app) = ((WEBHOOK_SECRETS, SECRETS), (APP_URL, APP));
        for (set, var) in [
            // The two that would move money, or seem to, against the word of
            // the operator.
            (vec![(KEY, LIVE_KEY), secrets, app], KEY),
            (vec![(KEY, LIVE_KEY), (LIVE, "off"), secrets, app], KEY),
            (vec![key, (LIVE, "on"), secrets, app], KEY),
            (vec![(LIVE, "on")], KEY),
            (vec![secrets], KEY),
            (vec![app], KEY),
            (vec![(KEY, "pk_test_made_up"), secrets, app], KEY),
            (vec![key, (LIVE, "made_up"), secrets, app], LIVE),
            (vec![key, app], WEBHOOK_SECRETS),
            (
                vec![key, (WEBHOOK_SECRETS, "made_up"), app],
                WEBHOOK_SECRETS,
            ),
            (vec![key, secrets], APP_URL),
            (vec![key, secrets, (APP_URL, "https://a.example/")], APP_URL),
            (vec![key, secrets, (APP_URL, "app.example.org")], APP_URL),
            (
                vec![
                    (KEY, LIVE_KEY),
                    (LIVE, "on"),
                    secrets,
                    (APP_URL, "http://app.example.org"),
                ],
                APP_URL,
            ),
            (vec![(RECIPIENT_CAP, "199")], RECIPIENT_CAP),
            (vec![(ALSO, "projects,made_up")], ALSO),
            (
                vec![key, secrets, app, (LEGAL_TEXTS_DIR, "none")],
                LEGAL_TEXTS_DIR,
            ),
        ] {
            let err = read(&set).expect_err(var);
            assert_eq!(err.var, var, "{err}");
            assert!(!err.to_string().contains("made_up"), "{err}");
        }
    }
}
