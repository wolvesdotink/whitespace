//! The parts of the product that stay closed until the operator opens them.
//!
//! The hub and the worker each read the same settings, because each asks for
//! itself whether a part is open. They have to say the same in both: a worker
//! that thinks paid work is closed asks for no further month of a partnership,
//! and one that thinks organisations have no voice passes the project of an
//! account that ended to none of them. So each program records what it opened,
//! and the worker does not run beside a hub that opened something else.

use std::sync::Arc;
use std::time::Duration;

use sqlx::PgPool;
use tokio::time::MissedTickBehavior;
use tracing::{info, warn};
use ws_core::{
    AppState, PaidWorkOpen, ProjectsOpen, SeenProgram, VoicesOpen, loggable_database_error,
    running_programs,
};

use crate::config::{ConfigError, Vars};
use crate::payments::Payments;

const VOICES: &str = "WS_OPEN_VOICES";
const PROJECTS: &str = "WS_OPEN_PROJECTS";
const PAID_WORK: &str = "WS_OPEN_PAID_WORK";

/// How often a running worker looks at what the hub opened.
const LOOK_EVERY: Duration = Duration::from_secs(10);

/// Which parts the settings open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenParts {
    voices: bool,
    projects: bool,
    paid_work: bool,
}

impl OpenParts {
    /// Reads the settings. What none of them opens stays closed.
    ///
    /// # Errors
    ///
    /// If one is neither `on` nor `off`, and if paid work is to open without
    /// what it needs: organisations with a voice, which pay, projects that can
    /// go public, which a paid part does to its project, and a provider in
    /// `payments`.
    pub fn from_vars(vars: &Vars<'_>, payments: &Payments) -> Result<Self, ConfigError> {
        let open = Self {
            voices: is_on(vars, VOICES)?,
            projects: is_on(vars, PROJECTS)?,
            paid_work: is_on(vars, PAID_WORK)?,
        };
        let missing = match open {
            Self {
                paid_work: false, ..
            } => None,
            Self { voices: false, .. } => Some("WS_OPEN_VOICES=on"),
            Self {
                projects: false, ..
            } => Some("WS_OPEN_PROJECTS=on"),
            _ => (!payments.is_on()).then_some("WS_STRIPE_KEY"),
        };
        match missing {
            Some(missing) => Err(ConfigError {
                var: PAID_WORK,
                reason: format!("is `on` and needs {missing} too"),
            }),
            None => Ok(open),
        }
    }

    /// Opens the parts in `state`, and logs which.
    pub fn install(self, mut state: AppState) -> AppState {
        info!(
            voices = self.voices,
            projects = self.projects,
            paid_work = self.paid_work,
            "which parts are open"
        );
        if self.voices {
            state = state.with_extension(VoicesOpen);
        }
        if self.projects {
            state = state.with_extension(ProjectsOpen);
        }
        if self.paid_work {
            state = state.with_extension(PaidWorkOpen(Arc::new(ws_costs::StoredRate)));
        }
        state
    }

    /// The settings that are on, always in the same order.
    pub fn names(self) -> Vec<&'static str> {
        let all = [
            (VOICES, self.voices),
            (PROJECTS, self.projects),
            (PAID_WORK, self.paid_work),
        ];
        let on = all.into_iter().filter(|(_, is_on)| *is_on);
        on.map(|(name, _)| name).collect()
    }

    /// What a hub that runs now opened differently, in words for the operator.
    /// A hub from before these settings had nothing to open and says nothing.
    ///
    /// # Errors
    ///
    /// The database's.
    pub async fn disagreement(self, pool: &PgPool) -> Result<Option<String>, sqlx::Error> {
        let own = self.names();
        let programs = running_programs(pool).await?;
        let differs = |hub: &SeenProgram| {
            let is_hub = hub.name == "ws-api" && !hub.silent;
            is_hub && hub.open_parts.as_ref().is_some_and(|open| *open != own)
        };
        let words = |hub: SeenProgram| {
            format!(
                "the hub on {} opened {} and this worker {}: give both the same settings and \
                 start both again",
                hub.host,
                listed(&hub.open_parts.unwrap_or_default()),
                listed(&own),
            )
        };
        Ok(programs.into_iter().find(differs).map(words))
    }

    /// Looks every ten seconds, and returns the first
    /// [`disagreement`](Self::disagreement).
    pub async fn until_a_hub_differs(self, pool: &PgPool) -> String {
        let mut interval = tokio::time::interval(LOOK_EVERY);
        interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            match self.disagreement(pool).await {
                Ok(Some(found)) => return found,
                Ok(None) => {}
                Err(err) => warn!(
                    error = %loggable_database_error(&err),
                    "nobody can tell whether the hub opened the same parts"
                ),
            }
        }
    }
}

fn is_on(vars: &Vars<'_>, var: &'static str) -> Result<bool, ConfigError> {
    vars.parse(var, false, |value| match value {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err("is not on or off".to_owned()),
    })
}

fn listed<T: AsRef<str>>(names: &[T]) -> String {
    let names: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
    match names.as_slice() {
        [] => "nothing".to_owned(),
        names => names.join(", "),
    }
}

#[cfg(test)]
mod tests {
    use sqlx::postgres::PgConnectOptions;

    use super::*;
    use crate::legal::LegalTexts;

    const TEXTS: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../apps/mobile/e2e/support/legal-texts"
    );
    const PROVIDER: [(&str, &str); 4] = [
        ("WS_STRIPE_KEY", "sk_test_made_up"),
        ("WS_STRIPE_WEBHOOK_SECRETS", "whsec_made_up"),
        ("WS_PAYMENTS_APP_URL", "https://app.example.org"),
        ("WS_API_LEGAL_TEXTS_DIR", TEXTS),
    ];

    fn read(set: &[(&str, &str)]) -> Result<OpenParts, ConfigError> {
        let vars = Vars::new(|name| {
            let found = set.iter().find(|(var, _)| *var == name);
            found.map(|(_, value)| (*value).to_owned())
        });
        let texts = LegalTexts::from_vars(&vars)?;
        OpenParts::from_vars(&vars, &Payments::from_vars(&vars, texts.as_ref())?)
    }

    /// Which of the three `set` opens in a state.
    fn opened(set: &[(&str, &str)]) -> [bool; 3] {
        let state = AppState::new(PgPool::connect_lazy_with(PgConnectOptions::new()));
        let state = read(set).unwrap().install(state);
        [
            state.extension::<VoicesOpen>().is_some(),
            state.extension::<ProjectsOpen>().is_some(),
            state.extension::<PaidWorkOpen>().is_some(),
        ]
    }

    #[tokio::test]
    async fn each_part_is_closed_until_its_own_setting_opens_it() {
        assert_eq!(opened(&[]), [false; 3]);
        assert_eq!(opened(&[(VOICES, "off"), (PROJECTS, "off")]), [false; 3]);
        assert_eq!(opened(&[(VOICES, "on")]), [true, false, false]);
        assert_eq!(opened(&[(PROJECTS, "on")]), [false, true, false]);
        let all = [(VOICES, "on"), (PROJECTS, "on"), (PAID_WORK, "on")];
        assert_eq!(opened(&[&all[..], &PROVIDER].concat()), [true; 3]);
    }

    #[test]
    fn paid_work_does_not_open_without_all_it_needs() {
        let [voices, projects, paid] = [(VOICES, "on"), (PROJECTS, "on"), (PAID_WORK, "on")];
        for (set, reason) in [
            (
                vec![paid, projects],
                "is `on` and needs WS_OPEN_VOICES=on too",
            ),
            (
                vec![paid, voices],
                "is `on` and needs WS_OPEN_PROJECTS=on too",
            ),
            (vec![(PAID_WORK, "yes")], "\"yes\" is not on or off"),
        ] {
            let err = read(&[&set[..], &PROVIDER].concat()).unwrap_err();
            assert_eq!(err.to_string(), format!("WS_OPEN_PAID_WORK: {reason}"));
        }
        let err = read(&[voices, projects, paid]).unwrap_err();
        let expected = "WS_OPEN_PAID_WORK: is `on` and needs WS_STRIPE_KEY too";
        assert_eq!(err.to_string(), expected);
    }
}
