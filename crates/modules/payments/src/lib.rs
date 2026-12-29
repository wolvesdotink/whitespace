//! The payments module: the record of money, in the Postgres schema
//! `payments`.
//!
//! [`open_payment`] stores a payment before the supporter pays, [`apply`]
//! brings it to what the provider says of one of its objects, and two more
//! functions enter what moves the platform's balance beside the payments.
//! `POST /payments/support` is how a person gives money to another,
//! `POST /payments/webhook` hears from the provider what changed, and a task
//! of the worker sends the transfers, makes the refunds, closes what the
//! deletion or the closing of an account left open, pays the platform's share
//! and what recipients got to their banks, and compares the ledger with the provider.
//! [`LedgerTotals`] answers what the cost page may show. See the README.

// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]

mod book;
mod books;
mod cases;
mod closing;
mod error;
mod goals;
mod lists;
mod monthly;
mod onboarding;
mod parts;
mod payees;
mod payouts;
mod recipients;
mod reconcile;
mod refunds;
mod share;
mod split;
mod store;
mod support;
mod supporters;
mod terms;
mod totals;
mod transfers;
mod webhook;
mod words;
mod years;

use std::sync::Arc;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{
    AccountExport, AccountSuspended, AppState, CommissionRate, GoalWordRecords, Migration, Module,
    OrganisationRemoved, PaymentProvider, ProjectMembers, ProviderError, Subscription, Task,
};

pub use book::INTENT_METADATA;
pub use closing::closing_step;
pub use monthly::monthly_step;
pub use parts::{PartPayments, move_part, part_step};
pub use payouts::payout_step;
pub use reconcile::reconcile_step;
pub use refunds::refund_step;
pub use share::share_step;
pub use store::{
    Error, Outcome, Recipient, Seen, apply, apply_balance_transaction, apply_platform_payout,
    needs_staff, open_payment,
};
pub use terms::SupportTerms;
pub use totals::LedgerTotals;
pub use transfers::transfer_step;

/// What a hub needs to take payments. The binary puts it into the
/// [`AppState`] with [`AppState::with_extension`]. Without one the hub takes
/// none: the webhook answers `payments_off` and the worker sends nothing.
///
/// No other module can name this type, so none can reach the provider.
#[derive(Clone)]
pub struct PaymentService {
    /// The payment provider.
    pub provider: Arc<dyn PaymentProvider>,
    /// What says which commission a charge carries: the costs module's
    /// `StoredRate`.
    pub rates: Arc<dyn CommissionRate>,
    /// Who belongs to a project and who owns it: the projects module's
    /// `MemberRecords`.
    pub projects: Arc<dyn ProjectMembers>,
    /// What goals are for, as those who set them say it.
    pub goal_words: GoalWordSources,
    /// Where the provider sends the browser back from setting up to receive
    /// money, the same for everybody.
    pub onboarding_page: String,
    /// The same after a payment, made or not.
    pub support_page: String,
    /// How many euro cents an account can give in 24 hours.
    pub giver_cap: u32,
    /// How many euro cents an account can get in 24 hours. Open sessions
    /// count, so one giver can use up a cap that is not well above theirs.
    pub recipient_cap: u32,
    /// How many euro cents of the platform's share stay on its balance at the
    /// provider, for disputes and refunds to come.
    pub platform_reserve: u32,
    /// From how many euro cents on a recipient's balance at the provider goes
    /// to their bank within the month.
    pub payout_from: u32,
    /// What is open besides one gift to a person, by the operator's word.
    /// Without it nothing of that kind begins. What came in before is still
    /// paid out, given back and read.
    pub also: Vec<SupportKind>,
}

/// Who keeps the words of whose goals.
#[derive(Clone)]
pub struct GoalWordSources {
    /// The profiles module's `ProfileRecords`.
    pub people: Arc<dyn GoalWordRecords>,
    /// The organisations module's `GOALS`.
    pub organisations: Arc<dyn GoalWordRecords>,
    /// The projects module's `GOALS`.
    pub projects: Arc<dyn GoalWordRecords>,
}

impl PaymentService {
    pub(crate) fn opens(&self, kind: SupportKind) -> bool {
        self.also.contains(&kind)
    }
}

/// A part of support with conditions of its own in decision 0006, so an
/// operator opens each by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupportKind {
    /// To an organisation, once or each month.
    Organisations,
    /// To a project, once or each month.
    Projects,
    /// The same amount each month, to anybody who can receive.
    Monthly,
    /// Goals that people, organisations and projects collect money for, with
    /// their bars.
    Goals,
    /// To the platform itself, once or each month.
    Platform,
    /// Lists that show everybody who supports a recipient.
    Supporters,
}

impl SupportKind {
    /// Every kind.
    pub const ALL: [Self; 6] = [
        Self::Organisations,
        Self::Projects,
        Self::Monthly,
        Self::Goals,
        Self::Platform,
        Self::Supporters,
    ];

    /// Its name in the operator's settings.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Organisations => "organisations",
            Self::Projects => "projects",
            Self::Monthly => "monthly",
            Self::Goals => "goals",
            Self::Platform => "platform",
            Self::Supporters => "supporters",
        }
    }
}

/// The payments module.
#[derive(Default)]
pub struct Payments;

impl Payments {
    /// The module.
    pub fn new() -> Self {
        Self
    }
}

impl Module for Payments {
    fn name(&self) -> &'static str {
        "payments"
    }

    fn migrations(&self) -> Vec<Migration> {
        let transfers = include_str!("../migrations/0002_transfers.sql");
        let onboarding = include_str!("../migrations/0003_onboarding.sql");
        let share = include_str!("../migrations/0007_platform_share.sql");
        let organisations = include_str!("../migrations/0015_organisations.sql");
        let reconciliation = include_str!("../migrations/0008_reconciliation.sql");
        vec![
            Migration::new(1, "ledger", include_str!("../migrations/0001_ledger.sql")),
            Migration::new(2, "transfers", transfers),
            Migration::new(3, "onboarding", onboarding),
            Migration::new(4, "totals", include_str!("../migrations/0004_totals.sql")),
            Migration::new(5, "support", include_str!("../migrations/0005_support.sql")),
            Migration::new(6, "refunds", include_str!("../migrations/0006_refunds.sql")),
            Migration::new(7, "platform_share", share),
            Migration::new(8, "reconciliation", reconciliation),
            Migration::new(9, "lists", include_str!("../migrations/0009_lists.sql")),
            Migration::new(10, "terms", include_str!("../migrations/0010_terms.sql")),
            Migration::new(11, "split", include_str!("../migrations/0011_split.sql")),
            Migration::new(
                12,
                "monthly",
                include_str!("../migrations/0012_monthly.sql"),
            ),
            Migration::new(
                13,
                "payouts",
                include_str!("../migrations/0013_payouts.sql"),
            ),
            Migration::new(14, "goals", include_str!("../migrations/0014_goals.sql")),
            Migration::new(15, "organisations", organisations),
            Migration::new(
                16,
                "projects",
                include_str!("../migrations/0016_projects.sql"),
            ),
            Migration::new(
                17,
                "project_holds",
                include_str!("../migrations/0017_project_holds.sql"),
            ),
            Migration::new(18, "years", include_str!("../migrations/0018_years.sql")),
            Migration::new(
                19,
                "supporters",
                include_str!("../migrations/0019_supporters.sql"),
            ),
            Migration::new(20, "parts", include_str!("../migrations/0020_parts.sql")),
            Migration::new(
                21,
                "part_stages",
                include_str!("../migrations/0021_part_stages.sql"),
            ),
            Migration::new(
                22,
                "live_parts",
                include_str!("../migrations/0022_live_parts.sql"),
            ),
            Migration::new(
                23,
                "objections",
                include_str!("../migrations/0023_objections.sql"),
            ),
            Migration::new(
                24,
                "partnerships",
                include_str!("../migrations/0024_partnerships.sql"),
            ),
            Migration::new(
                25,
                "bank_days",
                include_str!("../migrations/0025_bank_days.sql"),
            ),
            Migration::new(
                26,
                "month_ends",
                include_str!("../migrations/0026_month_ends.sql"),
            ),
            Migration::new(
                27,
                "page_goals",
                include_str!("../migrations/0027_page_goals.sql"),
            ),
            Migration::new(
                28,
                "payout_bank",
                include_str!("../migrations/0028_payout_bank.sql"),
            ),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        webhook::router().merge(onboarding::router())
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![
            payees::erase_on_deletion(),
            closing::end_on::<AccountSuspended>("end_support_of_closed"),
            closing::end_on::<OrganisationRemoved>("end_support_of_removed"),
            closing::end_of_projects(),
            recipients::tell_of_login(),
            goals::end_with_project(),
        ]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(payees::PaymentsExport))
    }

    fn tasks(&self) -> Vec<Task> {
        vec![transfers::task()]
    }
}

/// What the log says of a provider's error: its kind. The provider's text
/// can name a connected account or an amount.
pub(crate) const fn log_word(error: &ProviderError) -> &'static str {
    match error {
        ProviderError::Transient(_) => "no certain answer",
        ProviderError::Refused(_) => "refused",
        ProviderError::IdempotencyConflict => "the key stands for another call",
        ProviderError::NotFound => "not found",
    }
}
