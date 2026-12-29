//! Who acts in a project: a person, or an organisation through a person.

use sqlx::{PgConnection, Postgres, Transaction};
use time::OffsetDateTime;
use ws_core::{
    AccountStanding, ActingRole, AppState, BlockCheck, LookupError, ShareOffers, SignedRequest,
    Standing, acts_for_none, acts_in, begin_acting_on, begin_reading, begin_taking_back_on,
    public_organisations,
};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::store::{ROLE_ADMIN, lock_to_change};

/// A request of the module. It acts for the person who signed it, or for the
/// organisation that its signed parameter `organisation` names and that the
/// signer is an owner or admin of, or was named by for this one project
/// ([`crate::named`]). An organisation has no key that signs requests, so a
/// person stands behind each of its acts.
pub(crate) struct Acting<'a> {
    state: &'a AppState,
    pub(crate) standing: &'a dyn AccountStanding,
    pub(crate) signed: &'a SignedRequest,
}

type Tx = Transaction<'static, Postgres>;

/// The account that acts in one project, and who stands behind it.
pub(crate) struct Actor {
    pub(crate) account: AccountId,
    /// Whether the signer is a member below admin whom the organisation named.
    /// They do what an admin of the project does, and end nothing for it.
    pub(crate) named: bool,
}

impl Actor {
    /// What the signer may do where the account has `role`.
    pub(crate) fn role(&self, role: i16) -> i16 {
        if self.named {
            role.min(ROLE_ADMIN)
        } else {
            role
        }
    }
}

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
        begin_acting_on(self.state, self.signed, ActingRole::Admin, other).await
    }

    /// As [`begin_write_on`](Self::begin_write_on) for an act in `project`, also
    /// for whom the organisation named there. [`lock`](Self::lock) asks again.
    pub(crate) async fn begin_write_on_in(
        &self,
        project: &[u8; 16],
        other: &AccountId,
    ) -> Result<(Tx, Actor, Standing), Failure> {
        let begun = begin_acting_on(self.state, self.signed, ActingRole::Member, other);
        let (mut tx, account, standing) = begun.await?;
        let actor = self.actor(&mut tx, account, project).await?;
        Ok((tx, actor, standing))
    }

    /// As [`begin_write_on_in`](Self::begin_write_on_in), on nobody.
    pub(crate) async fn begin_write_in(&self, project: &[u8; 16]) -> Result<(Tx, Actor), Failure> {
        let person = self.signed.caller().account();
        let (tx, actor, _) = self.begin_write_on_in(project, &person).await?;
        Ok((tx, actor))
    }

    /// Begins the act by which `person` acts for the organisation in a project no
    /// more: of an owner or admin, or of that person, also while suspended.
    pub(crate) async fn begin_taking_name_back(
        &self,
        person: &AccountId,
    ) -> Result<(Tx, AccountId), Failure> {
        let (tx, organisation, _) = if self.signed.caller().account() == *person {
            begin_taking_back_on(self.state, self.signed, ActingRole::Member, person).await?
        } else {
            begin_acting_on(self.state, self.signed, ActingRole::Admin, person).await?
        };
        Ok((tx, organisation))
    }

    /// Begins a reading transaction and returns the account that reads.
    pub(crate) async fn begin_read(&self) -> Result<(Tx, AccountId), Failure> {
        begin_reading(self.state, self.signed, ActingRole::Admin).await
    }

    /// As [`begin_read`](Self::begin_read) of `project`, also for whom the
    /// organisation named there.
    pub(crate) async fn begin_read_in(&self, project: &[u8; 16]) -> Result<(Tx, Actor), Failure> {
        let begun = begin_reading(self.state, self.signed, ActingRole::Member);
        let (mut tx, account) = begun.await?;
        let actor = self.actor(&mut tx, account, project).await?;
        Ok((tx, actor))
    }

    /// The `account` that the signer acts for in `project`, or the refusal for
    /// whoever does not.
    async fn actor(
        &self,
        conn: &mut PgConnection,
        account: AccountId,
        project: &[u8; 16],
    ) -> Result<Actor, Failure> {
        let person = self.signed.caller().account();
        if !acts_in(self.state, conn, &person, &account, project).await? {
            return Err(acts_for_none().into());
        }
        let named = person != account
            && !self
                .holds(conn, &person, &account, ActingRole::Admin)
                .await?;
        Ok(Actor { account, named })
    }

    /// Whether `person` holds at least `role` in `organisation`. Locks nothing.
    pub(crate) async fn holds(
        &self,
        conn: &mut PgConnection,
        person: &AccountId,
        organisation: &AccountId,
        role: ActingRole,
    ) -> Result<bool, Failure> {
        let missing = LookupError::Internal("the app does not know who acts for an organisation");
        let acts_for = self.state.acts_for().ok_or(missing)?;
        Ok(acts_for
            .holds_role(conn, person, organisation, role)
            .await?)
    }

    /// When `person` joined `organisation`, if they belong to it. Locks nothing.
    pub(crate) async fn joined_at(
        &self,
        conn: &mut PgConnection,
        person: &AccountId,
        organisation: &AccountId,
    ) -> Result<Option<OffsetDateTime>, Failure> {
        let missing = LookupError::Internal("the app does not know who acts for an organisation");
        let acts_for = self.state.acts_for().ok_or(missing)?;
        let members = acts_for.members(conn, organisation).await?;
        let member = members.into_iter().find(|member| member.account == *person);
        Ok(member.map(|member| member.joined_at))
    }

    /// [`lock_to_change`] for `actor`. The role of a person who was named is an
    /// admin's at most, and `None` if the name was taken back meanwhile.
    pub(crate) async fn lock(
        &self,
        conn: &mut PgConnection,
        project: &[u8; 16],
        actor: &Actor,
    ) -> Result<Option<(String, i16)>, Failure> {
        let Some((name, role)) = lock_to_change(conn, project, &actor.account).await? else {
            return Ok(None);
        };
        if !actor.named {
            return Ok(Some((name, role)));
        }
        let person = self.signed.caller().account();
        let still = acts_in(self.state, conn, &person, &actor.account, project).await?;
        Ok(still.then_some((name, actor.role(role))))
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

    /// Whether `account` gets a share of the project's money, which its owner
    /// gets once they are no member.
    pub(crate) async fn has_share(
        &self,
        tx: &mut Tx,
        project: &[u8; 16],
        account: &AccountId,
    ) -> Result<bool, Failure> {
        let Some(ShareOffers(shares)) = self.state.extension() else {
            return Ok(false);
        };
        Ok(shares.has_share(tx, account, project).await?)
    }

    /// Refuses to end the membership of `account`, or without one to archive the
    /// project, while a part of its collaboration is open. The caller holds the
    /// project's row.
    pub(crate) async fn refuse_open_part(
        &self,
        tx: &mut Tx,
        project: &[u8; 16],
        account: Option<&AccountId>,
    ) -> Result<(), Failure> {
        let Some(drafts) = self.state.collaboration_drafts() else {
            return Ok(());
        };
        if drafts
            .has_open_part(self.state, tx, project, account)
            .await?
        {
            return Err(Failure::refuse(
                Code::PartOpen,
                "A part of the collaboration is open, so its two sides stay and the project goes on.",
            ));
        }
        Ok(())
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
    /// no project, and invites nobody, whom the invitation would show its name.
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
            "An organisation owns and joins projects, and invites to them, while its page is public.",
        ))
    }
}

/// How the hub knows whether an account was deleted.
pub(crate) fn standing(state: &AppState) -> Result<&dyn AccountStanding, Failure> {
    let standing = state.account_standing();
    standing.ok_or(Failure::Internal("the app has no account standing"))
}
