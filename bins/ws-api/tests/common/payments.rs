//! Payments with the double of the provider.

use std::sync::Arc;

use ws_api::config::Limits;

use super::devices::Setup;

/// Turns payments on.
pub fn take_payments(setup: &mut Setup) {
    let service = ws_payments::PaymentService {
        provider: Arc::new(ws_core::payment_double::InMemoryProvider::new(b"secret")),
        rates: Arc::new(ws_costs::StoredRate),
        projects: Arc::new(ws_projects::MemberRecords),
        goal_words: Arc::new(ws_profiles::ProfileRecords::new(ws_moderation::Cases)),
        onboarding_page: String::new(),
        support_page: String::new(),
        giver_cap: 0,
        recipient_cap: 0,
        platform_reserve: 0,
        payout_from: 2500,
        also: vec![
            ws_payments::SupportKind::Goals,
            ws_payments::SupportKind::Supporters,
        ],
    };
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    setup.state = setup.state.clone().with_extension(service);
    let app = ws_api::app(&registry, setup.state.clone(), Limits::default());
    setup.app = app.unwrap_or_else(|err| panic!("{err}"));
}
