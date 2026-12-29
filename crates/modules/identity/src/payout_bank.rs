//! The mail about another bank account for payouts: section 7 of
//! `docs/decisions/0006-money.md`. Whoever has the login at the payment provider
//! can name their own, so the recipient hears of it outside the app too, and of
//! an organisation each owner.

use ws_core::{
    AppState, Delivery, Event, LookupError, PayoutBankChanged, Subscription,
    loggable_database_error,
};
use ws_protocol::UnixTime;

use crate::env::Env;
use crate::error::Failure;
use crate::store::emails::{Notice, tell_of_payout_bank};

/// The handler of `payments.payout_bank_changed`.
pub(crate) fn tell(env: Env) -> Subscription {
    Subscription::new(
        "mail_payout_bank",
        move |state: AppState, delivery: Delivery<PayoutBankChanged>| {
            let env = env.clone();
            async move {
                let told = tell_all(&env, &state, &delivery.event).await;
                told.map_err(|failure| match failure {
                    Failure::Database(error) => loggable_database_error(&error).into(),
                    failure => format!("{failure:?}").into(),
                })
            }
        },
    )
}

async fn tell_all(env: &Env, state: &AppState, event: &PayoutBankChanged) -> Result<(), Failure> {
    let [account] = event.accounts()[..] else {
        return Err(Failure::Internal("the event names nobody"));
    };
    let missing = Failure::Internal("the handler state has no organisations");
    let pages = state.published_organisations().ok_or(missing)?;
    let conn = &mut *state.pool().acquire().await?;
    let owners = pages.owners(conn, account.as_bytes()).await;
    let owners = owners.map_err(|error| match error {
        LookupError::Database(error) => Failure::Database(error),
        _ => Failure::Internal("the organisations gave no owners"),
    })?;
    // Nobody owns a person.
    let (told, notice) = if owners.is_empty() {
        (vec![account], Notice::PayoutBank)
    } else {
        (owners, Notice::OrganisationPayoutBank)
    };
    let times = (UnixTime::from_secs(event.since), event.opens_at);
    tell_of_payout_bank(state.pool(), env, &told, notice, times).await
}
