//! Whose money a request is about, and who can get new money: a person, an
//! organisation for which its owners act, or a project. docs/PLAN.md, "Organisations", gives
//! its money to the owners, so no other member reads or starts anything here.

use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;
use ws_core::{
    ActingRole, AppState, Delivery, Event, FormerOwnerLogin, OwnerLeft, PageStanding,
    SignedRequest, Subscription, acting_account, begin_write, lock_caller, publish,
    reading_account,
};
use ws_protocol::AccountId;

use crate::error::Failure;
use crate::onboarding::standing;
use crate::{PaymentService, Recipient, SupportKind, payees};

/// The account whose money the request reads: the caller's, or that of the
/// organisation it names, if the caller owns it now.
pub(crate) async fn reading(
    state: &AppState,
    signed: &SignedRequest,
) -> Result<AccountId, Failure> {
    Ok(reading_account(state, signed, ActingRole::Owner).await?)
}

/// Begins a transaction that sets up how money reaches this account. The
/// caller owns the organisation until its end, and signed on a device that is
/// not new: whoever sets up can name the bank.
pub(crate) async fn begin(
    state: &AppState,
    signed: &SignedRequest,
) -> Result<(Transaction<'static, Postgres>, AccountId), Failure> {
    let caller = signed.caller();
    let mut tx = begin_write(state.pool()).await?;
    let account = acting_account(state, &mut tx, signed, ActingRole::Owner).await?;
    if account == caller.account() {
        lock_caller(&mut tx, standing(state)?, &account).await?;
    } else {
        let missing = Failure::Internal("the app has no accounts of organisations");
        let accounts = state.organisation_accounts().ok_or(missing)?;
        accounts.refuse_new_device(&mut tx, caller.key_id()).await?;
    }
    Ok((tx, account))
}

/// The handler of `organisations.owner_left`: has the owners who remain told
/// that a login at the provider may still work, once somebody began to set up
/// how the organisation receives money.
pub(crate) fn tell_of_login() -> Subscription {
    let handler = |state: AppState, delivery: Delivery<OwnerLeft>| async move {
        let [account] = delivery.event.accounts()[..] else {
            return Err("the event names no organisation".into());
        };
        let organisation = delivery.event.organisation;
        let told = async {
            let mut tx = begin_write(state.pool()).await?;
            if payees::find(&mut tx, &account).await?.is_some() {
                let told = publish(&mut tx, &FormerOwnerLogin { organisation }).await;
                told.map_err(|_| Failure::Internal("publishing an event failed"))?;
            }
            tx.commit().await?;
            Ok(())
        };
        told.await.map_err(Failure::into_handler_error)
    };
    Subscription::new("tell_of_former_owner", handler)
}

/// Who owns `account` if it can get new money, and `None` if it cannot: a
/// moderator closed it, or it is an organisation whose page is not public.
/// Nobody owns a person.
///
/// Ask it under the lock of the payee's row. The handlers in
/// [`closing`](crate::closing) wait for that lock, so a decision that this
/// does not see yet finds the payment.
pub(crate) async fn owners_if_open(
    state: &AppState,
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<Vec<AccountId>>, Failure> {
    let standing = standing(state)?;
    let is_hidden = !standing.hidden(conn, &[*account]).await?.is_empty();
    let Some(pages) = state.published_organisations().filter(|_| !is_hidden) else {
        return Ok((!is_hidden).then(Vec::new));
    };
    let Some(page) = pages.held_page(conn, account.as_bytes()).await? else {
        return Ok(Some(Vec::new()));
    };
    let owners = pages.owners(conn, account.as_bytes()).await?;
    let closed = standing.hidden(conn, &owners).await?;
    let is_public = page.standing == PageStanding::Shown && closed.len() < owners.len();
    Ok(is_public.then_some(owners))
}

/// A recipient that takes new money.
pub(crate) struct Open {
    /// Whether it can be given now: the provider pays them, and staff hold
    /// back nothing of theirs.
    pub(crate) able: bool,
    /// Who reads who gave.
    pub(crate) readers: Vec<AccountId>,
    /// Whose own gift it would be.
    own: Vec<AccountId>,
}

/// What `recipient` is, or `None` if it takes no new money. A hub can be closed
/// for organisations and for projects.
///
/// Of a project its owner has to be able to receive, who gets the fund and with
/// it whatever else nobody gets. The platform always can.
pub(crate) async fn open_to(
    state: &AppState,
    service: &PaymentService,
    conn: &mut PgConnection,
    recipient: Recipient,
) -> Result<Option<Open>, Failure> {
    let (payee, readers, own, project) = match recipient {
        Recipient::Account(account) => {
            let Some(mut own) = owners_if_open(state, conn, &account).await? else {
                return Ok(None);
            };
            if !own.is_empty() && !service.opens(SupportKind::Organisations) {
                return Ok(None);
            }
            own.push(account);
            (account, vec![account], own, None)
        }
        Recipient::Project(project) => {
            if !service.opens(SupportKind::Projects) {
                return Ok(None);
            }
            let team = service.projects.members(conn, &project).await?;
            let Some(owner) = team.iter().find(|m| m.owner).map(|m| m.account) else {
                return Ok(None);
            };
            let closed = standing(state)?.hidden(conn, &[owner]).await?;
            if !closed.is_empty() || !service.projects.is_open(conn, &project).await? {
                return Ok(None);
            }
            let team: Vec<_> = team.iter().map(|member| member.account).collect();
            (owner, team.clone(), team, Some(Uuid::from_bytes(project)))
        }
        Recipient::Platform => {
            return Ok(Some(Open {
                able: true,
                readers: Vec::new(),
                own: Vec::new(),
            }));
        }
    };
    let able = "SELECT EXISTS (SELECT FROM payments.payees \
                    WHERE account = $1 AND state = 'enabled' AND NOT suspended) \
                AND NOT EXISTS (SELECT FROM payments.held_projects WHERE project = $2)";
    let able = sqlx::query_scalar(able).bind(&payee.as_bytes()[..]);
    let able = able.bind(project).fetch_one(conn).await?;
    Ok(Some(Open { able, readers, own }))
}

/// Whether `recipient` takes new money from `giver`, and if so whether they can
/// be given it now: they are able to get it, and no block is in between.
///
/// Nobody can give to themself, and an owner's gift to their organisation or a
/// member's to their project would be one. A block counts with each member of a
/// project, since all of them read who gave.
pub(crate) async fn takes(
    state: &AppState,
    service: &PaymentService,
    conn: &mut PgConnection,
    giver: &AccountId,
    recipient: Recipient,
) -> Result<(bool, bool), Failure> {
    let open = open_to(state, service, conn, recipient).await?;
    let Some(open) = open.filter(|open| !open.own.contains(giver)) else {
        return Ok((false, false));
    };
    let missing = Failure::Internal("the app has no block check");
    let blocks = state.block_check().ok_or(missing)?;
    let mut able = open.able;
    for side in open.readers {
        able = able && !blocks.blocked_between(conn, giver, &side).await?;
    }
    Ok((true, able))
}
