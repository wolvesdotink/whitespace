//! Who acts in a project: a person, or an organisation through a person.

use sqlx::{PgConnection, Postgres, Transaction};
use ws_core::{
    AccountStanding, ActingRole, AppState, BlockCheck, PageKind, PageStanding, SignedRequest,
    Standing, acting_account_on, begin_read_as, begin_write, reading_account,
};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};

/// A request of the module. It acts for the person who signed it, or for the
/// organisation that its signed parameter `organisation` names and that the
/// signer is an owner or admin of. An organisation has no key that signs
/// requests, so a person stands behind each of its acts.
pub(crate) struct Acting<'a> {
    state: &'a AppState,
    pub(crate) standing: &'a dyn AccountStanding,
    pub(crate) signed: &'a SignedRequest,
}

type Tx = Transaction<'static, Postgres>;

impl<'a> Acting<'a> {
    pub(crate) fn new(state: &'a AppState, signed: &'a SignedRequest) -> Result<Self, Failure> {
        Ok(Self {
            state,
            standing: standing(state)?,
            signed,
        })
    }

    /// Begins a writing transaction and returns the account that acts. It is
    /// not deleted, and the signer's role in an organisation does not end,
    /// before the transaction does.
    pub(crate) async fn begin_write(&self) -> Result<(Tx, AccountId), Failure> {
        let (tx, account, _) = self.begin_write_on(&self.signed.caller().account()).await?;
        Ok((tx, account))
    }

    /// As [`begin_write`](Self::begin_write), with `other` locked too, whose
    /// standing it returns.
    pub(crate) async fn begin_write_on(
        &self,
        other: &AccountId,
    ) -> Result<(Tx, AccountId, Standing), Failure> {
        let mut tx = begin_write(self.state.pool()).await?;
        let role = ActingRole::Admin;
        let account = acting_account_on(self.state, &mut tx, self.signed, role, &[*other]).await?;
        let accounts = [account, *other];
        let standings = self.standing.lock_standing(&mut tx, &accounts).await?;
        match standings.as_slice() {
            [Standing::Deleted, _] => Err(Failure::refuse(
                Code::AccountDeleted,
                "The hub deleted this account.",
            )),
            [_, other] => Ok((tx, account, *other)),
            _ => Err(Failure::Internal("a standing for each account is missing")),
        }
    }

    /// Begins a reading transaction and returns the account that reads.
    pub(crate) async fn begin_read(&self) -> Result<(Tx, AccountId), Failure> {
        let account = reading_account(self.state, self.signed, ActingRole::Admin).await?;
        let tx = begin_read_as::<Code>(self.state.pool(), self.standing, &account).await?;
        Ok((tx, account))
    }

    /// Refuses a device of the signer that is new, for an owner's act that
    /// nobody can take back.
    pub(crate) async fn refuse_new_device(&self, tx: &mut Tx) -> Result<(), Failure> {
        let accounts = self.state.organisation_accounts().ok_or(Failure::Internal(
            "the app holds no accounts of organisations",
        ))?;
        let device = self.signed.caller().key_id();
        Ok(accounts.refuse_new_device(tx, device).await?)
    }

    /// Tells the posts of the account in the private `project` that it `left`, or
    /// is back. A hub without posts has none to tell.
    pub(crate) async fn note_left(
        &self,
        tx: &mut Tx,
        project: &[u8; 16],
        account: &AccountId,
        left: bool,
    ) -> Result<(), Failure> {
        if let Some(posts) = self.state.published_posts() {
            posts.author_left(tx, project, account, left).await?;
        }
        Ok(())
    }

    pub(crate) fn blocks(&self) -> Result<&'a dyn BlockCheck, Failure> {
        let blocks = self.state.block_check();
        blocks.ok_or(Failure::Internal("the app has no block check"))
    }

    /// The kind of the account that acts, as a member.
    pub(crate) fn kind(&self, account: &AccountId) -> i16 {
        i16::from(*account != self.signed.caller().account())
    }

    /// Whether the page of `organisation` is public.
    pub(crate) async fn is_public(
        &self,
        conn: &mut PgConnection,
        organisation: &AccountId,
    ) -> Result<bool, Failure> {
        let public = public_organisations(self.state, conn, &[*organisation]).await?;
        Ok(public.contains(organisation))
    }

    /// Refuses an organisation whose page is not public, which owns and joins
    /// no project.
    pub(crate) async fn refuse_unverified(
        &self,
        conn: &mut PgConnection,
        organisation: &AccountId,
    ) -> Result<(), Failure> {
        if self.is_public(conn, organisation).await? {
            return Ok(());
        }
        Err(Failure::refuse(
            Code::PageNotPublic,
            "An organisation owns and joins projects while its page is public.",
        ))
    }
}

/// Those of `accounts` that are organisations with a public page.
pub(crate) async fn public_organisations(
    state: &AppState,
    conn: &mut PgConnection,
    accounts: &[AccountId],
) -> Result<Vec<AccountId>, Failure> {
    let mut public = Vec::new();
    for pages in state.pages() {
        if pages.kind() == PageKind::Organisation {
            let known = pages.known(conn, accounts).await?;
            let shown = known.iter().filter(|(_, s)| *s == PageStanding::Shown);
            public.extend(shown.map(|(id, _)| *id));
        }
    }
    Ok(public)
}

/// How the hub knows whether an account was deleted.
pub(crate) fn standing(state: &AppState) -> Result<&dyn AccountStanding, Failure> {
    let standing = state.account_standing();
    standing.ok_or(Failure::Internal("the app has no account standing"))
}
